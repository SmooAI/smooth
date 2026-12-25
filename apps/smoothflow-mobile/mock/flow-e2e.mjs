// End-to-end encryption of SmoothFlow frames, the daemon side, in node:crypto —
// so the mock flow server can pair a phone and speak ciphertext exactly like
// smooth-daemon does (smooth pearl th-d98fde; SMOODEV-3141). The reference is
// `crates/smooth-daemon/src/flow_e2e.rs`; `flow-e2e.test.mjs` asserts this file
// against the same vectors (`crates/smooth-daemon/tests/fixtures/flow-e2e-v1.json`) the Swift
// and Kotlin ports assert, so the four implementations cannot drift apart.
//
// X25519 + HKDF-SHA256 + ChaCha20-Poly1305 (12-byte nonce `[dir,0,0,0,u64 BE n]`,
// dir 0 phone→daemon, 1 daemon→phone, AAD "smoothflow-e2e/v1"). Keys/code are
// base64url (no padding); ct/salts are standard base64.
import { createCipheriv, createDecipheriv, createPrivateKey, createPublicKey, diffieHellman, hkdfSync, randomBytes } from 'node:crypto';

export const VERSION = 1;
export const AAD = Buffer.from('smoothflow-e2e/v1');
export const PAIR_INFO_PREFIX = Buffer.from('smoothflow-pair/v1');
export const SESSION_INFO = Buffer.from('smoothflow-session/v1');
export const DIR_PHONE_TO_DAEMON = 0;
export const DIR_DAEMON_TO_PHONE = 1;
export const SCHEME = 'smoothflow://pair';

// RFC 8410 DER prefixes so a raw 32-byte X25519 key becomes a KeyObject.
const PKCS8_PREFIX = Buffer.from('302e020100300506032b656e04220420', 'hex');
const SPKI_PREFIX = Buffer.from('302a300506032b656e032100', 'hex');

export const b64 = (b) => Buffer.from(b).toString('base64');
export const unb64 = (s) => Buffer.from(s, 'base64');
export const b64url = (b) => Buffer.from(b).toString('base64url');
export const unb64url = (s) => Buffer.from(s, 'base64url');
export const hex = (b) => Buffer.from(b).toString('hex');
export const unhex = (s) => Buffer.from(s, 'hex');

export function nonce(dir, n) {
    const out = Buffer.alloc(12);
    out[0] = dir;
    out.writeBigUInt64BE(BigInt(n), 4);
    return out;
}

/** ciphertext || 16-byte tag */
export function seal(key, dir, n, plaintext) {
    const c = createCipheriv('chacha20-poly1305', key, nonce(dir, n), { authTagLength: 16 });
    c.setAAD(AAD, { plaintextLength: plaintext.length });
    return Buffer.concat([c.update(plaintext), c.final(), c.getAuthTag()]);
}

/** Throws on a bad tag. */
export function open(key, dir, n, ciphertext) {
    if (ciphertext.length < 16) throw new Error('authentication failed');
    const d = createDecipheriv('chacha20-poly1305', key, nonce(dir, n), { authTagLength: 16 });
    d.setAAD(AAD, { plaintextLength: ciphertext.length - 16 });
    d.setAuthTag(ciphertext.subarray(ciphertext.length - 16));
    try {
        return Buffer.concat([d.update(ciphertext.subarray(0, ciphertext.length - 16)), d.final()]);
    } catch {
        throw new Error('authentication failed');
    }
}

export function x25519Public(secret) {
    const priv = createPrivateKey({ key: Buffer.concat([PKCS8_PREFIX, secret]), format: 'der', type: 'pkcs8' });
    return createPublicKey(priv).export({ format: 'der', type: 'spki' }).subarray(-32);
}

/** X25519 with the contributory check. */
export function x25519Shared(secret, peerPublic) {
    if (peerPublic.length !== 32) throw new Error('peer public key must be 32 bytes');
    const priv = createPrivateKey({ key: Buffer.concat([PKCS8_PREFIX, secret]), format: 'der', type: 'pkcs8' });
    const pub = createPublicKey({ key: Buffer.concat([SPKI_PREFIX, peerPublic]), format: 'der', type: 'spki' });
    let shared;
    try {
        shared = diffieHellman({ privateKey: priv, publicKey: pub });
    } catch {
        // OpenSSL refuses the all-zero result itself; say the same thing every port says.
        throw new Error('peer public key is a low-order point');
    }
    if (shared.every((b) => b === 0)) throw new Error('peer public key is a low-order point');
    return shared;
}

export const hkdf = (salt, ikm, info) => Buffer.from(hkdfSync('sha256', ikm, salt, info, 32));
export const derivePairingKey = (shared, code, pairingId) => hkdf(code, shared, Buffer.concat([PAIR_INFO_PREFIX, Buffer.from(pairingId)]));
export const deriveSessionKey = (pairingKey, phoneSalt, daemonSalt) => hkdf(Buffer.concat([phoneSalt, daemonSalt]), pairingKey, SESSION_INFO);

const enc = (s) => encodeURIComponent(s).replaceAll('!', '%21').replaceAll("'", '%27').replaceAll('(', '%28').replaceAll(')', '%29').replaceAll('*', '%2A');

export function buildLink({ pairingId, daemonDevice, daemonPublicKey, code, label }) {
    return `${SCHEME}?v=${VERSION}&p=${enc(pairingId)}&d=${enc(daemonDevice)}&k=${enc(b64url(daemonPublicKey))}&c=${enc(b64url(code))}&l=${enc(label)}`;
}

export function parseLink(raw) {
    const s = raw.trim();
    if (!s.startsWith(`${SCHEME}?`)) throw new Error('not a SmoothFlow pairing link');
    const fields = Object.fromEntries(
        s
            .slice(SCHEME.length + 1)
            .split('&')
            .filter((kv) => kv.includes('='))
            .map((kv) => {
                const i = kv.indexOf('=');
                return [kv.slice(0, i), decodeURIComponent(kv.slice(i + 1).replaceAll('+', ' '))];
            }),
    );
    if (Number(fields.v) !== VERSION) throw new Error(`unsupported pairing version ${fields.v}`);
    for (const k of ['p', 'd', 'k', 'c']) if (!fields[k]) throw new Error(`missing ${k}`);
    const daemonPublicKey = unb64url(fields.k);
    const code = unb64url(fields.c);
    if (daemonPublicKey.length !== 32) throw new Error('daemon public key must be 32 bytes');
    if (code.length !== 16) throw new Error('code must be 16 bytes');
    return { version: VERSION, pairingId: fields.p, daemonDevice: fields.d, daemonPublicKey, code, label: fields.l ?? '' };
}

export const errorFrame = (code, message) => ({ channel: 'flow', type: 'flow.error', ref: null, code, message });

/**
 * The daemon side of one pending pairing (a QR on screen). `complete(frame)`
 * checks a phone's `flow.pair` and returns `{ key, reply, label, platform }`.
 */
export function createDaemonPairing({ device, label, secret = randomBytes(32), code = randomBytes(16), pairingId = randomBytes(4).toString('hex') } = {}) {
    const daemonPublicKey = x25519Public(secret);
    const link = buildLink({ pairingId, daemonDevice: device, daemonPublicKey, code, label });
    return {
        pairingId,
        link,
        daemonPublicKey,
        complete(frame) {
            if (frame.type !== 'flow.pair' || frame.v !== VERSION) throw new Error('not a flow.pair frame');
            if (frame.pair !== pairingId) throw new Error('unknown pairing id');
            if (frame.n !== 1) throw new Error('pairing hello must use n=1');
            const phonePublicKey = unb64url(String(frame.pk ?? ''));
            const key = derivePairingKey(x25519Shared(secret, phonePublicKey), code, pairingId);
            const hello = JSON.parse(open(key, DIR_PHONE_TO_DAEMON, 1, unb64(String(frame.ct ?? ''))).toString('utf8'));
            if (hello.type !== 'flow.pair.hello') throw new Error('pairing hello has the wrong type');
            const plaintext = JSON.stringify({ type: 'flow.pair.ok', device, label, protocol: VERSION });
            const reply = { channel: 'flow', v: VERSION, type: 'flow.pair', n: 1, ct: b64(seal(key, DIR_DAEMON_TO_PHONE, 1, Buffer.from(plaintext))) };
            return { key, reply, label: String(hello.label ?? 'phone'), platform: String(hello.platform ?? ''), phonePublicKey };
        },
    };
}

/** The daemon side of one connection's session with a paired phone. */
export class DaemonSession {
    constructor(pairingKey, phoneSalt, daemonSalt = randomBytes(16)) {
        if (phoneSalt.length !== 16) throw new Error('phone salt must be 16 bytes');
        this.key = deriveSessionKey(pairingKey, phoneSalt, daemonSalt);
        this.openReply = { channel: 'flow', v: VERSION, type: 'flow.e2e.open', salt: b64(daemonSalt) };
        this.sendN = 0n;
        this.recvLast = 0n;
    }

    /** Seal a wire string (the frame JSON) → the wire data frame object. */
    seal(plaintext) {
        this.sendN += 1n;
        return { channel: 'flow', v: VERSION, n: Number(this.sendN), ct: b64(seal(this.key, DIR_DAEMON_TO_PHONE, this.sendN, Buffer.from(plaintext))) };
    }

    /** Open a phone data frame → plaintext string; throws on replay / bad tag. */
    open(frame) {
        const n = BigInt(frame.n ?? 0);
        if (n <= this.recvLast) throw new Error(`replayed or out-of-order frame (n=${n}, last=${this.recvLast})`);
        const pt = open(this.key, DIR_PHONE_TO_DAEMON, n, unb64(String(frame.ct ?? '')));
        this.recvLast = n;
        return pt.toString('utf8');
    }
}

/** The phone side, for tests and for driving a real daemon from a script. */
export function beginPhonePairing(link, { label, platform, secret = randomBytes(32) }) {
    const key = derivePairingKey(x25519Shared(secret, link.daemonPublicKey), link.code, link.pairingId);
    const hello = `{"type":"flow.pair.hello","label":${JSON.stringify(label)},"platform":${JSON.stringify(platform)}}`;
    const requestFrame = {
        channel: 'flow',
        v: VERSION,
        type: 'flow.pair',
        pair: link.pairingId,
        pk: b64url(x25519Public(secret)),
        n: 1,
        ct: b64(seal(key, DIR_PHONE_TO_DAEMON, 1, Buffer.from(hello))),
    };
    return {
        key,
        requestFrame,
        finish(frame) {
            if (frame.type === 'flow.error' && frame.code === 'pair_failed') throw new Error(frame.message ?? 'pairing failed');
            if (frame.type !== 'flow.pair' || frame.v !== VERSION) return null;
            const reply = JSON.parse(open(key, DIR_DAEMON_TO_PHONE, 1, unb64(String(frame.ct ?? ''))).toString('utf8'));
            if (reply.type !== 'flow.pair.ok') throw new Error('not flow.pair.ok');
            return { daemonDevice: reply.device, daemonLabel: reply.label, key };
        },
    };
}

export class PhoneSession {
    constructor(pairingKey, phoneSalt = randomBytes(16)) {
        this.pairingKey = pairingKey;
        this.phoneSalt = phoneSalt;
        this.openFrame = { channel: 'flow', v: VERSION, type: 'flow.e2e.open', salt: b64(phoneSalt) };
        this.key = null;
        this.sendN = 0n;
        this.recvLast = 0n;
    }

    handleOpen(frame) {
        this.key = deriveSessionKey(this.pairingKey, this.phoneSalt, unb64(frame.salt));
    }

    seal(plaintext) {
        this.sendN += 1n;
        return { channel: 'flow', v: VERSION, n: Number(this.sendN), ct: b64(seal(this.key, DIR_PHONE_TO_DAEMON, this.sendN, Buffer.from(plaintext))) };
    }

    open(frame) {
        const n = BigInt(frame.n ?? 0);
        if (n <= this.recvLast) throw new Error(`replayed or out-of-order frame (n=${n}, last=${this.recvLast})`);
        const pt = open(this.key, DIR_DAEMON_TO_PHONE, n, unb64(String(frame.ct ?? '')));
        this.recvLast = n;
        return pt.toString('utf8');
    }
}
