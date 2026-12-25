import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

import {
    DaemonSession,
    PhoneSession,
    beginPhonePairing,
    buildLink,
    createDaemonPairing,
    derivePairingKey,
    deriveSessionKey,
    hex,
    nonce,
    open,
    parseLink,
    seal,
    unb64,
    unb64url,
    unhex,
    x25519Public,
    x25519Shared,
} from './flow-e2e.mjs';
import { createMockFlowServer } from './server.mjs';

// The vectors smooth-daemon generated (crates/smooth-daemon/tests/fixtures);
// the iPhone app's FlowCryptoTests assert the same file.
const fx = JSON.parse(readFileSync(new URL('../../../crates/smooth-daemon/tests/fixtures/flow-e2e-v1.json', import.meta.url), 'utf8'));
const phoneSecret = unhex(fx.phone_secret_hex);
const daemonSecret = unhex(fx.daemon_secret_hex);
const code = unb64url(fx.code_b64url);

test('primitives + derivations match the daemon', () => {
    assert.equal(hex(nonce(0, 1)), '000000000000000000000001');
    assert.equal(hex(nonce(1, 0x0102030405060708n)), '010000000102030405060708');
    assert.equal(x25519Public(phoneSecret).toString('base64url'), fx.phone_public_b64url);
    assert.equal(x25519Public(daemonSecret).toString('base64url'), fx.daemon_public_b64url);
    const shared = x25519Shared(phoneSecret, unb64url(fx.daemon_public_b64url));
    assert.equal(hex(shared), fx.shared_secret_hex);
    assert.deepEqual(x25519Shared(daemonSecret, unb64url(fx.phone_public_b64url)), shared);
    assert.throws(() => x25519Shared(phoneSecret, Buffer.alloc(32)), /low-order/);
    const pairingKey = derivePairingKey(shared, code, fx.pairing_id);
    assert.equal(hex(pairingKey), fx.pairing_key_hex);
    assert.equal(hex(deriveSessionKey(pairingKey, unb64(fx.phone_salt_b64), unb64(fx.daemon_salt_b64))), fx.session_key_hex);
    // Seal is deterministic; open detects tampering.
    assert.equal(seal(pairingKey, 0, 1, Buffer.from(fx.hello.plaintext)).toString('base64'), fx.hello.ct_b64);
    const ct = unb64(fx.hello.ct_b64);
    assert.equal(open(pairingKey, 0, 1, ct).toString(), fx.hello.plaintext);
    assert.throws(() => open(pairingKey, 1, 1, ct));
    assert.throws(() => open(pairingKey, 0, 2, ct));
    const bad = Buffer.from(ct);
    bad[3] ^= 1;
    assert.throws(() => open(pairingKey, 0, 1, bad));
});

test('link round-trips and validates', () => {
    const link = parseLink(fx.qr_url);
    assert.equal(link.pairingId, fx.pairing_id);
    assert.equal(link.daemonDevice, fx.daemon_device);
    assert.equal(link.label, fx.daemon_label);
    assert.equal(
        buildLink({ pairingId: link.pairingId, daemonDevice: link.daemonDevice, daemonPublicKey: link.daemonPublicKey, code: link.code, label: link.label }),
        fx.qr_url,
    );
    assert.throws(() => parseLink('https://x/?v=1'));
    assert.throws(() => parseLink(fx.qr_url.replace('v=1', 'v=2')));
    assert.throws(() => parseLink(fx.qr_url.replace('&c=', '&c=short')));
    assert.equal(parseLink(`smoothflow://pair?v=1&p=x&d=d&k=${fx.daemon_public_b64url}&c=${fx.code_b64url}&l=Ada%27s%20Mac`).label, "Ada's Mac");
});

test('daemon side accepts the fixture phone frames and answers the fixture replies', () => {
    const daemon = createDaemonPairing({ device: fx.daemon_device, label: fx.daemon_label, secret: daemonSecret, code, pairingId: fx.pairing_id });
    assert.equal(daemon.link, fx.qr_url);
    const done = daemon.complete(fx.hello.wire);
    assert.equal(hex(done.key), fx.pairing_key_hex);
    assert.equal(done.label, "Brent's iPhone");
    assert.deepEqual(done.reply, fx.reply.wire);
    assert.throws(() => daemon.complete({ ...fx.hello.wire, pair: 'nope' }));
    assert.throws(() => daemon.complete({ ...fx.hello.wire, n: 2 }));
    const session = new DaemonSession(done.key, unb64(fx.open.phone_wire.salt), unb64(fx.daemon_salt_b64));
    assert.deepEqual(session.openReply, fx.open.daemon_wire);
    for (const f of fx.frames) {
        if (f.dir === 0) assert.equal(session.open(f.wire), f.plaintext);
        else assert.deepEqual(session.seal(f.plaintext), f.wire);
    }
    assert.throws(() => session.open(fx.frames[2].wire), /replayed/);
});

test('phone side produces the fixture frames', () => {
    const link = parseLink(fx.qr_url);
    const p = beginPhonePairing(link, { label: "Brent's iPhone", platform: 'ios', secret: phoneSecret });
    assert.deepEqual(p.requestFrame, fx.hello.wire);
    assert.equal(p.finish({ channel: 'flow', type: 'flow.hello' }), null);
    const pairing = p.finish(fx.reply.wire);
    assert.equal(pairing.daemonDevice, fx.daemon_device);
    assert.throws(() => p.finish({ channel: 'flow', type: 'flow.error', code: 'pair_failed', message: 'nope' }), /nope/);
    const s = new PhoneSession(pairing.key, unb64(fx.phone_salt_b64));
    assert.deepEqual(s.openFrame, fx.open.phone_wire);
    s.handleOpen(fx.open.daemon_wire);
    for (const f of fx.frames) {
        if (f.dir === 0) assert.deepEqual(s.seal(f.plaintext), f.wire);
        else assert.equal(s.open(f.wire), f.plaintext);
    }
});

// The mock server end to end: pair over the socket, open, then every frame
// both ways is ciphertext and plaintext is refused.
function connect(port) {
    const ws = new WebSocket(`ws://127.0.0.1:${port}/ws`);
    const queue = [];
    const waiters = [];
    ws.addEventListener('message', (e) => {
        const m = JSON.parse(e.data);
        const w = waiters.findIndex((x) => x.pred(m));
        if (w >= 0) waiters.splice(w, 1)[0].resolve(m);
        else queue.push(m);
    });
    const next = (pred, ms = 3000) => {
        const i = queue.findIndex(pred);
        if (i >= 0) return Promise.resolve(queue.splice(i, 1)[0]);
        return new Promise((resolve, reject) => {
            const t = setTimeout(() => reject(new Error('timeout waiting for frame')), ms);
            waiters.push({
                pred,
                resolve: (m) => {
                    clearTimeout(t);
                    resolve(m);
                },
            });
        });
    };
    return new Promise((resolve) => ws.addEventListener('open', () => resolve({ ws, next, send: (o) => ws.send(JSON.stringify(o)) })));
}

test('mock server pairs a phone and then speaks ciphertext only', async () => {
    const server = createMockFlowServer({ port: 0, host: '127.0.0.1', quiet: true });
    await server.listening;
    const c = await connect(server.port());
    await c.next((m) => m.type === 'flow.hello'); // plaintext until paired: the pre-pairing apps still work
    const link = parseLink(server.pairingLink());
    assert.equal(link.daemonDevice, 'daemon-mock00000000');
    // A bad scan is answered, not fatal, and the link stays valid.
    c.send({ ...beginPhonePairing({ ...link, code: Buffer.alloc(16) }, { label: 'x', platform: 'ios' }).requestFrame });
    assert.equal((await c.next((m) => m.type === 'flow.error')).code, 'pair_failed');
    assert.equal(server.pairingLink(), link.pairingId && server.pairingLink());
    // The real scan.
    const p = beginPhonePairing(link, { label: 'Test Phone', platform: 'android' });
    c.send(p.requestFrame);
    const pairing = p.finish(await c.next((m) => m.type === 'flow.pair'));
    assert.equal(pairing.daemonLabel, 'mock');
    assert.equal(server.pairings.size, 1);
    assert.notEqual(server.pairingLink(), link.url, 'the link rotates after a pair');
    // Open a session; from here the hello comes back sealed and plaintext is refused.
    const s = new PhoneSession(pairing.key);
    c.send(s.openFrame);
    s.handleOpen(await c.next((m) => m.type === 'flow.e2e.open'));
    c.send(s.seal(JSON.stringify({ channel: 'flow', type: 'flow.hello' })));
    const sealed = await c.next((m) => m.ct !== undefined);
    assert.equal(sealed.type, undefined, 'nothing readable in the clear');
    assert.equal(JSON.parse(s.open(sealed)).type, 'flow.hello');
    c.send({ channel: 'flow', type: 'flow.hello' });
    assert.equal((await c.next((m) => m.type === 'flow.error' && m.v === undefined)).code, 'e2e_required');
    // A replayed frame is refused.
    c.send(s.seal(JSON.stringify({ channel: 'flow', type: 'flow.snapshot', id: 'fs-d3e842aa' })));
    const screen = await c.next((m) => m.ct !== undefined);
    assert.equal(JSON.parse(s.open(screen)).type, 'flow.screen');
    c.send({ channel: 'flow', v: 1, n: 1, ct: 'AAAA' });
    assert.equal((await c.next((m) => m.type === 'flow.error')).code, 'e2e_bad_frame');
    c.ws.close();
    await server.close();
});

test('a second connection must open its own session; open without a pairing is refused', async () => {
    const server = createMockFlowServer({ port: 0, host: '127.0.0.1', quiet: true });
    await server.listening;
    const a = await connect(server.port());
    await a.next((m) => m.type === 'flow.hello');
    a.send({ channel: 'flow', v: 1, type: 'flow.e2e.open', salt: Buffer.alloc(16).toString('base64') });
    assert.equal((await a.next((m) => m.type === 'flow.error')).code, 'e2e_not_paired');
    a.send({ channel: 'flow', v: 1, n: 1, ct: 'AAAA' });
    assert.equal((await a.next((m) => m.type === 'flow.error')).code, 'e2e_not_open');
    a.ws.close();
    await server.close();
});

test('the fixture-derived link works against the mock when its material is pinned', async () => {
    const server = createMockFlowServer({
        port: 0,
        host: '127.0.0.1',
        quiet: true,
        pairing: { device: fx.daemon_device, label: fx.daemon_label, secret: daemonSecret, code, pairingId: fx.pairing_id },
    });
    await server.listening;
    assert.equal(server.pairingLink(), fx.qr_url);
    const c = await connect(server.port());
    c.send(fx.hello.wire);
    assert.deepEqual(await c.next((m) => m.type === 'flow.pair'), fx.reply.wire);
    c.ws.close();
    await server.close();
});
