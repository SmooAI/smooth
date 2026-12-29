// SmoothFlow Guard showing a made-up Mac's screen (SMOODEV-4327): the other side of
// apps/smoothflow/Guard/Shared/ScreenLink.swift, written on its own so that the two
// check each other. `screen.bin` is one whole picture from the Guard's own encoder.
import { createCipheriv, createDecipheriv, createHash, createPrivateKey, hkdfSync, randomUUID, sign } from 'node:crypto';
import { readFileSync } from 'node:fs';

import { half } from './vault.mjs';

const b64 = (b) => Buffer.from(b).toString('base64');
const bytes = (s) => Buffer.from(s ?? '', 'base64');
const sha = (b) => createHash('sha256').update(b).digest();
const seed = sha('smoothflow mock screen');
const picture = readFileSync(new URL('./screen.bin', import.meta.url));

function joined(what, ...parts) {
    return Buffer.concat(
        [`smoothflow-screen/1/${what}`, ...parts].flatMap((p) => {
            const b = Buffer.from(p);
            const n = Buffer.alloc(4);
            n.writeUInt32BE(b.length);
            return [n, b];
        }),
    );
}

/** Stands for the window an agent uses. */
const AGENT_WINDOW = 0xffffffff;

const nonce = (n) => {
    const b = Buffer.alloc(12);
    b.writeBigUInt64BE(BigInt(n), 4);
    return b;
};

export class Screen {
    constructor() {
        const id = half(seed);
        this.mac = id.getPublicKey();
        const [x, y] = [this.mac.subarray(1, 33), this.mac.subarray(33)].map((b) => b.toString('base64url'));
        this.signer = createPrivateKey({ format: 'jwk', key: { kty: 'EC', crv: 'P-256', d: seed.toString('base64url'), x, y } });
        this.tickets = new Set();
        this.phones = new Set();
        this.digits = null;
        this.looks = [];
        this.drew = 0;
        this.waiting = null;
        this.isUsable = true;
        /** What fingers and keys did, moves aside. */
        this.inputs = [];
        this.pointer = [960, 540];
        /** Agents that use the Mac, as in `Agents` in ScreenTalk.swift. */
        this.agents = { isHeld: false };
        /** What the phone said about them. */
        this.said = [];
        this.listeners = new Set();
    }

    /** What goes on changes; only phones that asked hear it. */
    goOn(change) {
        this.agents = Object.fromEntries(Object.entries({ ...this.agents, ...change }).filter(([, v]) => v != null));
        for (const tell of this.listeners) tell(this.agents);
    }

    /** For Home: names, and nothing to answer with. */
    get names() {
        const only = (v) => (v ? { agent: v.agent, app: v.app } : null);
        return { work: only(this.agents.work), question: only(this.agents.question), held: this.agents.isHeld };
    }

    hearAboutAgents(m) {
        this.said.push(m);
        const q = this.agents.question;
        if (m.answer && q && m.answer.question === q.id && !(q.isSensitive && m.answer.with === 'always')) {
            this.goOn({ question: null, ...(m.answer.with === 'no' ? {} : { work: { agent: q.agent, app: q.app } }) });
        }
        if (m.stopAgents) this.goOn({ work: null, window: null, isHeld: false });
        if (m.takeOver) this.goOn({ isHeld: true });
        if (m.handBack) this.goOn({ isHeld: false });
    }

    ticket() {
        const t = randomUUID();
        this.tickets.add(t);
        return { ticket: t };
    }

    /** The person at the Mac answers. */
    answer(yes) {
        this.waiting?.(yes);
        this.waiting = null;
    }

    get told() {
        return {
            digits: this.digits,
            looks: this.looks,
            drew: this.drew,
            inputs: this.inputs,
            pointer: this.pointer,
            waits: Boolean(this.waiting),
            agents: this.agents,
            said: this.said,
            listeners: this.listeners.size,
        };
    }

    take(ws, send, ticket) {
        if (!this.tickets.delete(ticket)) return (send(JSON.stringify({ error: 'This took too long. Try again.' })), ws.close());
        const once = half();
        let hash, signature, keys, reveal, timer;
        let [sent, received, number, live] = [0, 0, 0, false];
        const name = 'Mock Mac';
        const seal = (plain) => {
            const c = createCipheriv('chacha20-poly1305', keys.down, nonce(sent++), { authTagLength: 16 });
            send(Buffer.concat([c.update(plain), c.final(), c.getAuthTag()]));
        };
        const say = (m) => seal(Buffer.concat([Buffer.from([0]), Buffer.from(JSON.stringify(m))]));
        const show = (display) => {
            const p = Buffer.from(picture);
            p.writeUInt32BE(++number, 1);
            p.writeUInt32BE(display, 5);
            // The same picture, as large as the agent's window.
            if (display === AGENT_WINDOW) [0, 0, ...(this.agents.window?.size ?? [1, 1])].forEach((v, i) => p.writeFloatBE(v, 9 + 4 * i));
            seal(p);
        };
        const tell = (agents) => say({ agents: { _0: agents } });
        const start = () => {
            live = true;
            this.phones.add(b64(reveal.key));
            const size = [1920, 1080];
            const two = [
                { id: 1, name: 'Built-in Display', size, scale: 2 },
                { id: 2, name: 'Studio Display', size, scale: 2 },
            ];
            const all = { id: 0, name: 'All displays', size: [3840, 1080], scale: 2, origin: [0, 0] };
            const usable = [all, { ...two[0], origin: [0, 0] }, { ...two[1], origin: [1920, 0] }].map((d) => ({ ...d, takesInput: true, tellsAgents: true }));
            say({ displays: { _0: this.isUsable ? usable : two } });
            show(this.isUsable ? 0 : 1);
            if (this.isUsable) return say({ pointer: { display: 0, at: this.pointer } });
            let t = 0;
            timer = setInterval(() => {
                t += 0.02;
                say({ pointer: { display: 1, at: [960 + 700 * Math.sin(t / 2), 540 + 350 * Math.sin(t)] } });
            }, 33);
        };
        ws.on('close', () => {
            clearInterval(timer);
            this.listeners.delete(tell);
            // The question stays for a phone that left; a yes counts when it comes back.
            if (this.waiting?.ws === ws) this.waiting.isGone = true;
        });
        ws.on('message', (raw) => {
            try {
                if (!hash) {
                    hash = bytes(JSON.parse(raw.toString()).hash);
                    signature = sign('sha256', joined('offer', name, this.mac, once.getPublicKey(), hash), { key: this.signer, dsaEncoding: 'ieee-p1363' });
                    return send(Buffer.from(JSON.stringify({ name, mac: b64(this.mac), once: b64(once.getPublicKey()), signature: b64(signature) })));
                }
                if (!keys) {
                    const r = JSON.parse(raw.toString());
                    reveal = { phone: r.phone, name: r.name, key: bytes(r.key), once: bytes(r.once), salt: bytes(r.salt) };
                    if (!sha(joined('reveal', reveal.phone, reveal.name, reveal.key, reveal.once, reveal.salt)).equals(hash)) return ws.close();
                    const transcript = sha(joined('transcript', hash, name, this.mac, once.getPublicKey(), signature));
                    const both = Buffer.concat([once.computeSecret(reveal.key), once.computeSecret(reveal.once)]);
                    const key = (way) => Buffer.from(hkdfSync('sha256', both, transcript, `smoothflow-screen/1/${way}`, 32));
                    keys = { up: key('phone'), down: key('mac') };
                    const n = sha(joined('digits', transcript)).readBigUInt64BE(0) % 1_000_000n;
                    const d = String(n).padStart(6, '0');
                    this.digits = `${d.slice(0, 3)} ${d.slice(3)}`;
                    return;
                }
                const c = createDecipheriv('chacha20-poly1305', keys.up, nonce(received++), { authTagLength: 16 });
                c.setAuthTag(raw.subarray(-16));
                const m = JSON.parse(Buffer.concat([c.update(raw.subarray(0, -16)), c.final()]).toString());
                if (!live) {
                    if (!m.whole || this.waiting?.ws === ws) return ws.close();
                    if (this.phones.has(b64(reveal.key))) return start();
                    say({ asking: {} });
                    this.waiting = (yes) => {
                        if (yes && this.phones.add(b64(reveal.key)) && ws.readyState !== ws.OPEN) return;
                        if (yes) return start();
                        say({ ended: { _0: 'The person at the Mac said no.' } });
                        ws.close();
                    };
                    this.waiting.ws = ws;
                    return;
                }
                if (m.agents && !this.listeners.has(tell)) {
                    this.listeners.add(tell);
                    tell(this.agents);
                }
                if (this.listeners.has(tell) && (m.answer || m.stopAgents || m.takeOver || m.handBack)) this.hearAboutAgents(m);
                if (m.whole) show(this.looks.at(-1)?.display ?? (this.isUsable ? 0 : 1));
                // Only to look at.
                const isWatching = this.looks.at(-1)?.display === AGENT_WINDOW;
                if (m.point && !isWatching) {
                    this.pointer = m.point.at;
                    say({ pointer: m.point });
                }
                if (!isWatching && (m.button || m.scroll || m.type || m.key)) this.inputs.push(m);
                if (m.drew) this.drew = m.drew._0;
                if (m.look) {
                    const other = m.look._0.display !== (this.looks.at(-1)?.display ?? (this.isUsable ? 0 : 1));
                    this.looks.push(m.look._0);
                    if (other) show(m.look._0.display);
                }
            } catch {
                ws.close();
            }
        });
    }
}
