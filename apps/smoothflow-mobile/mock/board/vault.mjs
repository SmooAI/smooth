// SmoothFlow Guard, as the phone sees it (SMOODEV-4325): the other side of
// apps/smoothflow/Guard/Shared/PhoneApproval.swift, written on its own so that the
// two check each other. The keys are made up and only for the mock.
import {
    createCipheriv,
    createDecipheriv,
    createECDH,
    createHash,
    createHmac,
    createPrivateKey,
    hkdfSync,
    randomBytes,
    randomUUID,
    sign,
    timingSafeEqual,
} from 'node:crypto';

const seed = createHash('sha256').update('smoothflow mock vault').digest();
const b64 = (b) => Buffer.from(b).toString('base64');
const bytes = (s) => Buffer.from(s ?? '', 'base64');
const same = (a, b) => a.length === b.length && timingSafeEqual(a, b);

function joined(what, ...parts) {
    const out = [Buffer.from(`smooth-vault/phone/${what}/1`)];
    for (const p of parts) {
        const n = Buffer.alloc(4);
        n.writeUInt32BE(p.length);
        out.push(n, Buffer.from(p));
    }
    return Buffer.concat(out);
}

export const half = (secret) => {
    const k = createECDH('prime256v1');
    if (secret) k.setPrivateKey(secret);
    else k.generateKeys();
    return k;
};
const derive = (secret, salt, info) => Buffer.from(hkdfSync('sha256', secret, salt, info, 32));

export class Vault {
    constructor() {
        const id = half(seed);
        this.mac = id.getPublicKey();
        const [x, y] = [this.mac.subarray(1, 33), this.mac.subarray(33)];
        this.signer = createPrivateKey({
            format: 'jwk',
            key: { kty: 'EC', crv: 'P-256', d: seed.toString('base64url'), x: x.toString('base64url'), y: y.toString('base64url') },
        });
        this.secret = createHash('sha256').update('smoothflow mock code').digest();
        this.key = randomBytes(32);
        this.phone = null;
        this.open = [];
        this.log = [];
        this.waiting = [];
    }

    get link() {
        return `smoothflow://approvals?v=1&k=${this.mac.toString('base64url')}&s=${this.secret.toString('base64url')}&n=${encodeURIComponent('Mock Mac')}`;
    }

    /** An agent wants a login. */
    ask(agent = 'ivy', choices = [{ id: 'l1', title: 'GitHub', username: 'ada@example.test' }]) {
        this.open.push({ id: randomUUID().toUpperCase(), agent, site: 'github.com', choices, until: Math.floor(Date.now() / 1000) + 600, answer: half() });
        this.changed();
    }

    changed() {
        for (const go of this.waiting.splice(0)) go();
    }

    seal() {
        const once = half();
        this.half = once.getPublicKey();
        const key = derive(once.computeSecret(this.phone.key), this.phone.id, 'smooth-vault/phone/key/1');
        const iv = randomBytes(12);
        const c = createCipheriv('aes-256-gcm', key, iv);
        this.sealed = { iv, data: Buffer.concat([c.update(this.key), c.final()]), tag: c.getAuthTag() };
    }

    shown(q) {
        const said = {
            id: q.id,
            phone: this.phone.id,
            agent: q.agent,
            site: q.site,
            choices: q.choices,
            until: q.until,
            half: b64(this.half),
            answerTo: b64(q.answer.getPublicKey()),
        };
        const question = Buffer.from(JSON.stringify(said));
        const signature = sign('sha256', joined('question', question), { key: this.signer, dsaEncoding: 'ieee-p1363' });
        return { question: b64(question), signature: b64(signature) };
    }

    /** `[status, data]`, or a promise of it. */
    answer(w) {
        const no = (error) => [400, { error }];
        if (w.do === 'hello') {
            const h = w.hello;
            const right = createHmac('sha256', this.secret)
                .update(joined('hello', this.mac, Buffer.from(h.phone), Buffer.from(h.name), bytes(h.key)))
                .digest();
            if (!same(right, bytes(h.proof))) return no("that code isn't on your Mac's screen any more: show a new one");
            this.phone = { id: h.phone, key: bytes(h.key), name: h.name };
            this.seal();
            this.changed();
            return [200, { ok: true }];
        }
        if (w.do === 'questions') {
            const isIn = this.phone?.id === w.phone;
            const say = () => {
                const seen = [isIn ? b64(this.half) : '-', ...this.open.map((q) => q.id)].join(' ');
                return { connected: isIn, questions: isIn ? this.open.map((q) => this.shown(q)) : [], seen };
            };
            if (say().seen !== w.seen) return [200, say()];
            return new Promise((done) => {
                const t = setTimeout(() => done([200, say()]), 20_000);
                this.waiting.push(() => {
                    clearTimeout(t);
                    done([200, say()]);
                });
            });
        }
        const q = this.open.find((o) => o.id === w.question);
        if (!q || this.phone?.id !== w.phone) return no('that was already answered, or nobody waits for it any more');
        if (w.do === 'no') {
            const lasting = derive(this.secret, '', 'smooth-vault/phone/no/1');
            if (
                !same(
                    createHmac('sha256', lasting)
                        .update(joined('no', Buffer.from(q.id)))
                        .digest(),
                    bytes(w.proof),
                )
            )
                return no('this phone is not connected');
            this.finish(q, 'no');
            return [200, { ok: true }];
        }
        try {
            const [from, box, signed] = [bytes(w.sealed.from), bytes(w.sealed.box), bytes(w.signed)];
            const key = derive(q.answer.computeSecret(from), Buffer.concat([from, q.answer.getPublicKey()]), 'smooth-vault/phone/answer/1');
            const d = createDecipheriv('aes-256-gcm', key, box.subarray(0, 12));
            d.setAAD(createHash('sha256').update(signed).digest());
            d.setAuthTag(box.subarray(-16));
            const yes = JSON.parse(Buffer.concat([d.update(box.subarray(12, -16)), d.final()]));
            const v = createDecipheriv('aes-256-gcm', bytes(yes.key), this.sealed.iv);
            v.setAuthTag(this.sealed.tag);
            if (!same(Buffer.concat([v.update(this.sealed.data), v.final()]), this.key)) throw new Error('another key');
            this.seal();
            this.finish(q, `yes ${yes.choice}`);
            return [200, { ok: true }];
        } catch {
            return no('the question changed meanwhile: look at it again');
        }
    }

    finish(q, how) {
        this.open = this.open.filter((o) => o !== q);
        this.log.push(how);
        this.changed();
    }
}
