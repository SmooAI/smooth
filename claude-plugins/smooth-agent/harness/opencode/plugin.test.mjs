// Node smoke test for the smooth-agent OpenCode plugin (pearl th-cc50cd).
// Run: node smooth-agent.test.mjs — asserts the lifecycle without OpenCode:
// register on session.created, throttled working heartbeat, idle, offline,
// and the th-missing degrade path. No frameworks.
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';

import { SmoothAgent, flowHookToken, flowHooksUrl } from './plugin.js';

// SmoothFlow hooks (th-5c5457): a fake daemon captures what the plugin posts.
const posted = [];
const server = http.createServer((req, res) => {
    let body = '';
    req.on('data', (c) => (body += c));
    req.on('end', () => {
        posted.push({ url: req.url, token: req.headers['x-smooth-flow-hook-token'], body: JSON.parse(body) });
        res.writeHead(200, { 'content-type': 'application/json' });
        res.end('{}');
    });
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const addrFile = path.join(await fs.mkdtemp(path.join(os.tmpdir(), 'flow-addr-')), 'daemon.addr');
await fs.writeFile(addrFile, `127.0.0.1:${server.address().port}\n`);
process.env.SMOOTH_DAEMON_ADDR_FILE = addrFile;
process.env.SMOOTH_FLOW_ADDR_FILE = '/nonexistent/flow.addr'; // not this machine's own daemon
assert.equal(await flowHooksUrl(addrFile), `http://127.0.0.1:${server.address().port}/api/flow/hooks`);
assert.equal(await flowHooksUrl('/nonexistent/daemon.addr', '/nonexistent/flow.addr'), '', 'no daemon advertised ⇒ no URL, no throw');

// th-c103c1: flow.addr wins over daemon.addr (the SmoothFlow child daemon
// deliberately does not write daemon.addr), and $SMOOTH_FLOW_ADDR wins over both.
{
    const fs = await import('node:fs/promises');
    const os = await import('node:os');
    const path = await import('node:path');
    const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'flowaddr-'));
    const daemonAddr = path.join(dir, 'daemon.addr');
    const flowAddr = path.join(dir, 'flow.addr');
    await fs.writeFile(daemonAddr, '127.0.0.1:8788\n');
    assert.equal(await flowHooksUrl(daemonAddr, flowAddr), 'http://127.0.0.1:8788/api/flow/hooks', 'daemon.addr is the fallback');
    await fs.writeFile(flowAddr, '127.0.0.1:4400\n');
    assert.equal(await flowHooksUrl(daemonAddr, flowAddr), 'http://127.0.0.1:4400/api/flow/hooks', 'flow.addr wins');
    process.env.SMOOTH_FLOW_ADDR = '127.0.0.1:9999';
    assert.equal(await flowHooksUrl(daemonAddr, flowAddr), 'http://127.0.0.1:9999/api/flow/hooks', 'the env wins over both');
    delete process.env.SMOOTH_FLOW_ADDR;
}

// th-91d032: the launch's hook token comes from the file the engine names;
// only hex survives, and no file means no token.
{
    const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'flowtok-'));
    const tok = path.join(dir, 'fs-1.token');
    await fs.writeFile(tok, 'ab12\n"; evil\n');
    assert.equal(await flowHookToken(tok), 'ab12e', 'hex only');
    assert.equal(await flowHookToken(''), '', 'no file named ⇒ no token');
    assert.equal(await flowHookToken(path.join(dir, 'missing')), '', 'missing file ⇒ no token, no throw');
    await fs.writeFile(tok, 'c0ffee\n');
    process.env.SMOOTH_FLOW_HOOK_TOKEN_FILE = tok;
}

const calls = [];
let fail = false;
// Bun-shell stand-in: a tag function whose single interpolation is the argv array.
const $ = (_strings, args) => ({
    quiet: () => (fail ? Promise.reject(new Error('no th')) : (calls.push(args.join(' ')), Promise.resolve())),
});

const plugin = await SmoothAgent({ $, directory: '/Users/x/dev/My Repo' });
const sid = { sessionID: 'ses_abcd1234' };

await plugin['session.created'](sid);
assert.equal(calls.length, 1);
assert.match(calls[0], /^agent register --name oc-myrepo-1234 --harness opencode --pid \d+$/);

// Unknown session shapes are skipped, never crash.
await plugin['session.created']({});
await plugin['session.idle']({ sessionID: 'never-registered' });
assert.equal(calls.length, 1);

// tool activity → working, throttled to one call per window.
await plugin['tool.execute.before'](sid);
await plugin['tool.execute.before'](sid);
assert.equal(calls.length, 2);
assert.equal(calls[1], 'agent status --name oc-myrepo-1234 --status working');

await plugin['session.idle'](sid);
assert.equal(calls[2], 'agent status --name oc-myrepo-1234 --status idle');
// idle resets the throttle so the next activity re-marks working immediately.
await plugin['tool.execute.before'](sid);
assert.equal(calls[3], 'agent status --name oc-myrepo-1234 --status working');

await plugin['session.deleted'](sid);
assert.equal(calls[4], 'agent status --name oc-myrepo-1234 --status offline');
// After deletion the session is forgotten.
await plugin['tool.execute.before'](sid);
assert.equal(calls.length, 5);

// th failure degrades to silence, permanently, without throwing.
const plugin2 = await SmoothAgent({ $, directory: '/tmp/z' });
fail = true;
await plugin2['session.created']({ sessionID: 'ses_zzzz9999' });
fail = false;
const before = calls.length;
await plugin2['tool.execute.before']({ sessionID: 'ses_zzzz9999' });
assert.equal(calls.length, before, 'after one failure the plugin stays silent');

// The flow engine saw the same lifecycle as Claude Code hook events, with the
// harness name, the opencode session id and the cwd it must bind by.
await new Promise((r) => setTimeout(r, 200));
const events = posted.map((p) => p.body.event);
// Every tool call posts (the Chat tab wants each one); only the th-mail
// heartbeat above is throttled.
assert.deepEqual(events.slice(0, 6), ['SessionStart', 'PreToolUse', 'PreToolUse', 'Stop', 'PreToolUse', 'SessionEnd'], JSON.stringify(events));

// OpenCode ≥ 1.18: only the generic `event` hook fires. The bus shapes below
// are verbatim from a probe on 1.18.29; they must drive the same lifecycle.
const postedBefore = posted.length;
calls.length = 0;
const plugin3 = await SmoothAgent({ $, directory: '/Users/x/dev/bus' });
const bus = (type, properties) => plugin3.event({ event: { type, properties } });
const S = 'ses_bus00001';
await bus('session.created', { sessionID: S, info: { id: S, slug: 'jolly-garden', directory: '/Users/x/dev/bus' } });
await bus('session.created', { sessionID: S, info: { id: S } }); // duplicates are ignored
await bus('message.updated', { sessionID: S, info: { id: 'msg_u', role: 'user' } });
await bus('message.part.updated', { sessionID: S, part: { type: 'text', text: 'the prompt', messageID: 'msg_u' } });
await bus('session.status', { sessionID: S, status: { type: 'busy' } });
await bus('message.updated', { sessionID: S, info: { id: 'msg_a', role: 'assistant' } });
await bus('message.part.updated', { sessionID: S, part: { type: 'text', text: 'ok', messageID: 'msg_a' } });
await bus('session.status', { sessionID: S, status: { type: 'idle' } });
await bus('session.idle', { sessionID: S });
await bus('catalog.updated', {});
await bus('session.deleted', { sessionID: S });
await new Promise((r) => setTimeout(r, 200));
const busPosts = posted.slice(postedBefore);
assert.deepEqual(
    busPosts.map((p) => p.body.event),
    ['SessionStart', 'UserPromptSubmit', 'Stop', 'SessionEnd'],
    JSON.stringify(busPosts.map((p) => p.body.event)),
);
assert.equal(busPosts[2].body.payload.last_assistant_message, 'ok', "the Stop line carries the assistant's final text");
assert.equal(busPosts[0].body.cwd, '/Users/x/dev/bus');
assert.match(calls[0], /^agent register --name oc-bus-0001 --harness opencode/);
assert.equal(calls.at(-1), 'agent status --name oc-bus-0001 --status offline');
assert.equal(calls.length, 3, 'register, idle, offline — the bus path is the same lifecycle');

// SMOODEV-4268: an ask and its answer reach the engine, on a session it knows.
{
    const askedFrom = posted.length;
    const pluginAsk = await SmoothAgent({ $, directory: '/Users/x/dev/ask' });
    const ask = (type, properties) => pluginAsk.event({ event: { type, properties } });
    await ask('permission.asked', { sessionID: 'ses_unknown', permission: 'bash', patterns: ['ls'] });
    await ask('session.created', { sessionID: 'ses_ask00001' });
    await ask('permission.asked', { sessionID: 'ses_ask00001', permission: 'bash', patterns: ['mkdir a', 'touch b'] });
    await ask('permission.replied', { sessionID: 'ses_ask00001', reply: 'once' });
    await ask('question.asked', { sessionID: 'ses_ask00001', questions: [{ question: 'Which color?' }] });
    await ask('question.replied', { sessionID: 'ses_ask00001' });
    await ask('question.asked', { sessionID: 'ses_ask00001' });
    await ask('question.rejected', { sessionID: 'ses_ask00001' });
    await new Promise((r) => setTimeout(r, 200));
    const asks = posted.slice(askedFrom);
    assert.deepEqual(
        asks.map((p) => p.body.event),
        ['SessionStart', 'PermissionRequest', 'PostToolUse', 'Notification', 'PostToolUse', 'Notification', 'PostToolUse'],
        JSON.stringify(asks.map((p) => p.body.event)),
    );
    assert.deepEqual(asks[1].body.payload, { tool_name: 'bash', tool_input: { command: 'mkdir a touch b' } });
    assert.deepEqual(asks[3].body.payload, { notification_type: 'question', message: 'Which color?' });
    assert.equal(asks[5].body.payload.message, 'a question is waiting for you');
}
assert.ok(posted.every((p) => p.url === '/api/flow/hooks'));
assert.ok(
    posted.every((p) => p.token === 'c0ffee'),
    'every post carries the launch token',
);
const first = posted[0].body;
assert.equal(first.harness, 'opencode');
assert.equal(first.session_id, 'ses_abcd1234');
assert.equal(first.cwd, '/Users/x/dev/My Repo');
assert.deepEqual(posted[1].body.payload, { tool_name: 'tool', tool_input: {} });
server.close();

console.log('ok — smooth-agent opencode plugin lifecycle');
