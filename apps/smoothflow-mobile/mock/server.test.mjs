import assert from 'node:assert/strict';
// The mock's end of the contract the phone codecs are tested against
// (FlowFramesTests / ApprovalFlowTests on iOS, FlowFrameTest / ApprovalFlowTest
// on Android): hello on connect, approve → cleared attention, snapshot → screen,
// handoff → packet, unknown types ignored.
import { test } from 'node:test';

import { kept } from './board/files.mjs';
import { createMockFlowServer } from './server.mjs';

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
    const send = (o) => ws.send(JSON.stringify({ channel: 'flow', ...o }));
    return new Promise((resolve) => ws.addEventListener('open', () => resolve({ ws, next, send })));
}

test('hello, approve, snapshot, handoff, unknown', async () => {
    const server = createMockFlowServer({ port: 0, host: '127.0.0.1', quiet: true });
    await server.listening;
    const port = server.port();
    const c = await connect(port);
    try {
        const hello = await c.next((m) => m.type === 'flow.hello');
        assert.equal(hello.channel, 'flow');
        const replayed = await c.next((m) => m.type === 'flow.event' && m.kind === 'agent');
        assert.ok(replayed.text.length > 0, 'seeded chat history is replayed on connect');
        assert.equal(hello.daemon.machine_label, 'studio');
        // The picker fixture: engine order, one uninstalled with its reason, one hidden.
        assert.deepEqual(
            hello.harnesses.map((h) => h.name),
            ['claude', 'codex', 'opencode', 'th-code'],
        );
        assert.deepEqual(
            hello.harnesses.map((h) => h.order_index),
            [0, 1, 2, 3],
        );
        assert.equal(hello.harnesses.find((h) => h.name === 'opencode').installed, false);
        assert.match(hello.harnesses.find((h) => h.name === 'opencode').reason, /not found on PATH/);
        // th-51bf88: one degraded row, so a companion's "needs setup" badge is exercised.
        assert.equal(hello.harnesses.find((h) => h.name === 'codex').health.verdict, 'degraded');
        assert.equal(hello.harnesses.find((h) => h.name === 'claude').health, undefined);
        assert.equal(hello.harnesses.find((h) => h.name === 'th-code').hidden, true);
        assert.ok(hello.harnesses.filter((h) => h.name !== 'th-code').every((h) => !h.hidden));
        // th-741245: the phones group the list by project, shells last — the seed
        // spans two projects and carries a plain shell in one of them.
        const projects = new Set(hello.sessions.filter((s) => s.kind !== 'shell').map((s) => s.project.split('/').pop()));
        assert.deepEqual([...projects].sort(), ['smooai', 'smooth']);
        const shell = hello.sessions.find((s) => s.kind === 'shell');
        assert.ok(shell, 'seed has a plain shell');
        assert.equal(shell.id, 'fs-devshell');
        assert.equal(shell.state, 'working', 'the working filter shows every header at once in the UI tests');
        assert.equal(
            hello.sessions
                .find((s) => s.id === 'fs-1b8e05cc')
                .project.split('/')
                .pop(),
            'smooth',
        );
        const pending = hello.sessions.find((s) => s.state === 'needs_you');
        assert.ok(pending, 'seed has a needs_you session');
        assert.equal(pending.attention.reason, 'permission');
        assert.ok(pending.attention.request_id);

        // approve with a stale request id is refused, the real one clears the card
        c.send({ type: 'flow.approve', id: pending.id, request_id: 'nope', decision: 'allow' });
        const err = await c.next((m) => m.type === 'flow.error');
        assert.equal(err.code, 'stale_request');
        c.send({ type: 'flow.approve', id: pending.id, request_id: pending.attention.request_id, decision: 'allow' });
        const updated = await c.next((m) => m.type === 'flow.session' && m.session.id === pending.id);
        assert.equal(updated.session.state, 'working');
        assert.equal(updated.session.attention, null);
        const att = await c.next((m) => m.type === 'flow.attention' && m.id === pending.id);
        assert.equal(att.attention, null);
        const tool = await c.next((m) => m.type === 'flow.event' && m.id === pending.id && m.kind === 'tool' && m.text.includes('Bash'));
        assert.equal(tool.kind, 'tool');

        c.send({ type: 'flow.snapshot', id: pending.id });
        const screen = await c.next((m) => m.type === 'flow.screen');
        assert.equal(screen.cols, 80);
        assert.ok(screen.text.includes(pending.title));

        c.send({ type: 'flow.input', id: pending.id, data_b64: Buffer.from('ls\r').toString('base64') });
        const out = await c.next((m) => m.type === 'flow.output');
        assert.equal(Buffer.from(out.data_b64, 'base64').toString(), 'ls\r');
        assert.ok(Buffer.from(out.data_b64, 'base64').length <= 16 * 1024);

        // th-a33f6a: attach answers with a full redraw the phones' live terminal
        // renders — clear first, CRLF lines (a bare LF would staircase).
        c.send({ type: 'flow.attach', id: pending.id, cols: 60, rows: 20 });
        const redraw = await c.next((m) => m.type === 'flow.output' && m.id === pending.id);
        const painted = Buffer.from(redraw.data_b64, 'base64').toString();
        assert.ok(painted.startsWith('\x1b[H\x1b[2J'), 'redraw starts with home + clear');
        assert.ok(painted.includes(pending.title));
        assert.ok(
            painted.split('\r\n').every((line) => !line.includes('\n')),
            'every newline is CRLF',
        );

        c.send({ type: 'flow.handoff', id: pending.id });
        const handoff = await c.next((m) => m.type === 'flow.handoff');
        assert.equal(handoff.pearl.id, 'th-d3e842');
        assert.ok(Array.isArray(handoff.handoff.dirty));

        c.send({ type: 'flow.send', id: pending.id, text: 'also run clippy' });
        const echo = await c.next((m) => m.type === 'flow.event' && m.kind === 'user' && m.text === 'also run clippy');
        assert.equal(echo.text, 'also run clippy');

        c.send({ type: 'flow.new', kind: 'claude', prompt: 'fix the flake', worktree: null, project: null, pearl_id: null, title: null, argv: null });
        const created = await c.next((m) => m.type === 'flow.session' && m.session.state === 'starting');
        assert.equal(created.session.kind, 'claude');
        // The picked kind rides on the new session; a kind the fixture cannot launch is refused.
        c.send({ type: 'flow.new', kind: 'codex', prompt: 'port the tests', worktree: null, project: null, pearl_id: null, title: null, argv: null });
        const codex = await c.next((m) => m.type === 'flow.session' && m.session.state === 'starting' && m.session.kind === 'codex');
        assert.equal(codex.session.title, 'port the tests');
        c.send({ type: 'flow.new', kind: 'opencode', prompt: 'nope', worktree: null, project: null, pearl_id: null, title: null, argv: null });
        const refused = await c.next((m) => m.type === 'flow.error' && m.code === 'harness_unavailable');
        assert.match(refused.message, /not found on PATH/);

        c.send({ type: 'flow.whatever', id: 'x' });
        c.send({ type: 'flow.snapshot', id: 'missing' });
        const missing = await c.next((m) => m.type === 'flow.error');
        assert.equal(missing.code, 'no_session');
    } finally {
        c.ws.close();
        await server.close();
    }
});

// th-26f5b9: the diff fixture the phones' Diff screen is UI-tested against —
// the engine's wire shape, paging by file, hunk actions, review → steer.
test('flow.diff: bases, paging, revert/stale, stage/unstage, review/blocked', async () => {
    const server = createMockFlowServer({ port: 0, host: '127.0.0.1', quiet: true });
    await server.listening;
    const c = await connect(server.port());
    try {
        await c.next((m) => m.type === 'flow.hello');
        const id = 'fs-1b8e05cc'; // working: a review goes through

        c.send({ type: 'flow.diff', id, base: 'turn', seq: 1 });
        const turn = await c.next((m) => m.type === 'flow.diff' && m.base === 'turn');
        assert.equal(turn.path, undefined, 'a full listing has no path');
        assert.equal(turn.diff.base, 'turn');
        assert.equal(turn.diff.from.label, 'turn start');
        assert.deepEqual(
            turn.diff.files.map((f) => f.path),
            ['crates/smooth-pearls/src/store.rs', 'crates/smooth-pearls/src/migrate.rs'],
        );
        assert.equal(turn.diff.legend.length, 17);
        const store = turn.diff.files[0];
        assert.equal(store.language, 'Rust');
        assert.deepEqual([store.added, store.deleted], [3, 2]);
        // Empty arrays and false flags stay off the wire, like the engine's serde.
        const ctx = store.hunks[0].lines[0];
        assert.equal(ctx.words, undefined);
        assert.equal(store.hunks[0].lines.at(-1).syntax, undefined);
        assert.equal(store.binary, undefined);
        // Offsets are Unicode scalars: `// café ✓` starts at scalar 37.
        const cafe = turn.diff.files[1].hunks[0].lines[2];
        assert.deepEqual(cafe.syntax, [[37, 46, 2]]);
        assert.equal(Array.from(cafe.text).slice(37, 46).join(''), '// café ✓');

        c.send({ type: 'flow.diff', id, base: 'uncommitted' });
        const unc = (await c.next((m) => m.type === 'flow.diff' && m.base === 'uncommitted')).diff;
        const byPath = Object.fromEntries(unc.files.map((f) => [f.path, f]));
        assert.equal(byPath['Cargo.lock'].noise, 'lockfile');
        assert.equal(byPath['Cargo.lock'].collapsed_by_default, true);
        assert.equal(byPath['Cargo.lock'].hunks_omitted, 'collapsed');
        assert.equal(byPath['Cargo.lock'].hunks, undefined);
        const adr = 'docs/Decisions/ADR-012-pearls-sqlite.md';
        assert.equal(byPath[adr].hunks_omitted, 'budget');
        assert.deepEqual([byPath[adr].added, byPath[adr].deleted], [1, 1], 'a stub keeps its real counts');
        assert.equal(byPath['assets/logo.png'].binary, true);
        assert.equal(byPath['scripts/new-name.sh'].old_path, 'scripts/old-name.sh');

        // Paging by file: the stub's hunks come with `path`.
        c.send({ type: 'flow.diff', id, base: 'uncommitted', path: adr });
        const page = await c.next((m) => m.type === 'flow.diff' && m.path === adr);
        assert.equal(page.diff.files.length, 1);
        assert.equal(page.diff.files[0].hunks_omitted, undefined);
        assert.equal(page.diff.files[0].hunks[0].id, 'h-adr-1');

        c.send({ type: 'flow.diff', id, base: 'branch' });
        const branch = (await c.next((m) => m.type === 'flow.diff' && m.base === 'branch')).diff;
        assert.equal(branch.from.label, 'merge base with origin/main');

        // Revert: a result, a changed broadcast, the hunk gone; again → stale with our seq.
        c.send({ type: 'flow.diff.revert', id, base: 'turn', hunk_id: 'h-store-close', seq: 7 });
        const r = await c.next((m) => m.type === 'flow.diff.result');
        assert.deepEqual([r.action, r.hunk_id, r.file], ['revert', 'h-store-close', 'crates/smooth-pearls/src/store.rs']);
        await c.next((m) => m.type === 'flow.diff.changed' && m.id === id);
        c.send({ type: 'flow.diff.revert', id, base: 'turn', hunk_id: 'h-store-close', seq: 8 });
        const stale = await c.next((m) => m.type === 'flow.error' && m.ref === 8);
        assert.equal(stale.code, 'stale');
        assert.match(stale.message, /^stale: /);

        // Stage marks the hunk `staged` in the uncommitted view only; unstage clears it.
        c.send({ type: 'flow.diff.stage', id, hunk_id: 'h-store-open' });
        assert.equal((await c.next((m) => m.type === 'flow.diff.result')).action, 'stage');
        c.send({ type: 'flow.diff', id, base: 'uncommitted' });
        const staged = (await c.next((m) => m.type === 'flow.diff' && m.base === 'uncommitted')).diff;
        assert.equal(staged.files[0].hunks[0].staged, true);
        assert.equal(staged.files[0].hunks.length, 1, 'the reverted hunk is gone');
        c.send({ type: 'flow.diff', id, base: 'turn' });
        assert.equal((await c.next((m) => m.type === 'flow.diff' && m.base === 'turn')).diff.files[0].hunks[0].staged, undefined);
        c.send({ type: 'flow.diff.unstage', id, hunk_id: 'h-store-open' });
        assert.equal((await c.next((m) => m.type === 'flow.diff.result')).action, 'unstage');

        // Review: one steer, echoed as a user event.
        c.send({
            type: 'flow.diff.review',
            id,
            base: 'turn',
            seq: 9,
            comments: [
                { file: 'crates/smooth-pearls/src/store.rs', hunk_id: 'h-store-open', line_range: [13, 14], side: 'new', text: 'why WAL?' },
                { file: 'crates/smooth-pearls/src/migrate.rs', text: 'add a test' },
            ],
        });
        const review = await c.next((m) => m.type === 'flow.diff.result' && m.action === 'review');
        assert.match(review.message, /2 comments/);
        assert.match(review.message, /store\.rs:13-14\n {3}why WAL\?/);
        await c.next((m) => m.type === 'flow.event' && m.id === id && m.kind === 'user' && m.text === review.message);

        // Blocked while the agent waits on an approval — said, with our seq.
        c.send({ type: 'flow.diff.review', id: 'fs-d3e842aa', base: 'turn', seq: 10, comments: [{ file: 'a.rs', text: 'x' }] });
        const blocked = await c.next((m) => m.type === 'flow.error' && m.ref === 10);
        assert.equal(blocked.code, 'blocked');
        assert.match(blocked.message, /answer its approval first/);

        // The UI tests' reset hook: everything back to the seed, a fresh hello, then ok.
        c.send({ type: 'flow.mock.reset' });
        const fresh = await c.next((m) => m.type === 'flow.hello');
        assert.equal(fresh.sessions.find((s) => s.id === id).detail, 'editing supervisor.rs', 'the review left nothing behind');
        await c.next((m) => m.type === 'flow.mock.reset.ok');
        c.send({ type: 'flow.diff', id, base: 'turn' });
        const reset = (await c.next((m) => m.type === 'flow.diff' && m.base === 'turn')).diff;
        assert.deepEqual(
            reset.files[0].hunks.map((h) => h.id),
            ['h-store-open', 'h-store-close'],
        );
    } finally {
        c.ws.close();
        await server.close();
    }
});

test('flow.mock.emit: the frame reaches every socket verbatim', async () => {
    const server = createMockFlowServer({ port: 0, host: '127.0.0.1', quiet: true });
    await server.listening;
    const port = server.port();
    const a = await connect(port);
    const b = await connect(port);
    try {
        a.send({ type: 'flow.mock.emit', frame: { type: 'flow.error', ref: null, code: 'harness_unavailable', message: 'opencode is not on PATH' } });
        for (const c of [a, b]) {
            const e = await c.next((m) => m.type === 'flow.error' && m.code === 'harness_unavailable');
            assert.equal(e.channel, 'flow');
            assert.equal(e.message, 'opencode is not on PATH');
        }
        await a.next((m) => m.type === 'flow.mock.emit.ok');

        a.send({ type: 'flow.mock.emit', frame: {} });
        const bad = await a.next((m) => m.type === 'flow.error' && m.code === 'bad_request');
        assert.match(bad.message, /needs a frame/);
    } finally {
        a.ws.close();
        b.ws.close();
        await server.close();
    }
});

test('flow.mock.pair: the link that is good now', async () => {
    const server = createMockFlowServer({ port: 0, host: '127.0.0.1', quiet: true });
    await server.listening;
    const c = await connect(server.port());
    try {
        c.send({ type: 'flow.mock.pair' });
        const { link } = await c.next((m) => m.type === 'flow.mock.pair.ok');
        assert.match(link, /^smoothflow:\/\/pair\?/);
        assert.equal(link, server.pairingLink());
    } finally {
        c.ws.close();
        await server.close();
    }
});

test('flow.board: the projects, one card, and a question that gets its answer', async () => {
    const server = createMockFlowServer({ port: 0, host: '127.0.0.1', quiet: true });
    await server.listening;
    const c = await connect(server.port());
    let seq = 0;
    const ask = async (what, w) => {
        c.send({ type: 'flow.board', ask: what, with: w, seq: ++seq });
        return c.next((m) => m.type === 'flow.board' && m.ref === seq);
    };
    try {
        const asks = (b) => b.data.agents.filter((a) => a.needs_you).map((a) => a.name);
        const before = await ask('');
        assert.equal(before.status, 200);
        const [name] = asks(before);
        assert.ok(name, 'somebody asks in the fixture');
        assert.ok((await ask('card', { root: '/r', id: 'th-login1' })).data.messages.length > 0);
        assert.equal((await ask('card', { root: '/r', id: name })).data.docs[0].name, 'findings.md');
        assert.equal((await ask('send', { root: '/r', to: name, body: 'the blue one' })).status, 200);
        assert.ok(!asks(await ask('')).includes(name));
        const gone = await ask('send', { root: '/r', to: 'nobody', body: 'hi' });
        assert.deepEqual([gone.status, gone.data.error], [400, 'nobody is not running']);
        assert.equal((await ask('resume', { agent: 'max' })).data.note, 'max is back');
        const after = (await ask('')).data;
        assert.ok(after.agents.some((a) => a.name === 'max' && a.is_live) && !after.closed.length);
        assert.equal((await ask('resume', { agent: 'max' })).status, 400);
        assert.ok((await ask('graph')).data.pearls.some((p) => p.title === 'Quieter alerts'));
        const { files } = (await ask('folder', { root: '/r' })).data;
        const plan = await ask('file', { root: '/r', path: files[0].path });
        assert.match(Buffer.from(plan.data.data, 'base64').toString(), /^# Faster login/);
        assert.equal((await ask('file', { root: '/r', path: '/etc/passwd' })).status, 400);
        const piece = (at, text, done) => ask('attach', { id: 'abcdefgh', name: 'a b.txt', at, data: Buffer.from(text).toString('base64'), done });
        assert.equal((await piece(0, 'one ', false)).data.at, 4);
        const { path } = (await piece(4, 'two', true)).data;
        assert.equal(path, '/Users/you/.smooth/phone-files/abcdefgh/a-b.txt');
        assert.equal(kept.get(path).toString(), 'one two');
        assert.equal((await piece(9, 'x', true)).status, 400, 'nothing came before');
        assert.equal((await ask('terminal')).status, 404);
    } finally {
        c.ws.close();
        await server.close();
    }
});

test('flow.board talk: pages, a step, and a question that gets its answer', async () => {
    const server = createMockFlowServer({ port: 0, host: '127.0.0.1', quiet: true });
    await server.listening;
    const c = await connect(server.port());
    let seq = 0;
    const ask = async (what, w) => {
        c.send({ type: 'flow.board', ask: what, with: { agent: 'ada', ...w }, seq: ++seq });
        return c.next((m) => m.type === 'flow.board' && m.ref === seq);
    };
    const until = async (after, is) => {
        for (let i = 0; i < 40; i += 1) {
            const { data } = await ask('talk', { after });
            if (is(data)) return data;
            await new Promise((r) => setTimeout(r, 100));
        }
        throw new Error('it never came');
    };
    try {
        const { data: last } = await ask('talk', {});
        assert.deepEqual([last.is_start, last.is_working, last.items.length], [false, true, 10]);
        const { data: earlier } = await ask('talk', { before: last.from });
        assert.ok(!earlier.items.some((i) => last.items.some((l) => l.id === i.id)));
        const [failed] = last.items.flatMap((i) => i.steps).filter((s) => s.is_failed);
        assert.match((await ask('talk', { step: failed.id })).data.came_back, /changed/);
        assert.equal((await ask('stop', {})).status, 200);
        assert.equal((await ask('talk', { after: last.to })).data.is_working, false);

        assert.equal((await ask('say', { text: 'run it' })).status, 200);
        const { question } = await until(last.to, (d) => d.question);
        assert.equal((await ask('say', { text: 'hm' })).status, 400);
        assert.equal((await ask('answer', { question: 'another', option: 0 })).status, 400);
        assert.equal((await ask('answer', { question: question.id, option: 0 })).status, 200);
        const done = await until(last.to, (d) => d.items.at(-1).by === 'agent');
        assert.match(done.items.at(-1).text, /\*\*Yes\*\*/);
    } finally {
        c.ws.close();
        await server.close();
    }
});

test('flow.board vault: only the scanned code gets in, and nobody answers for the phone', async () => {
    const server = createMockFlowServer({ port: 0, host: '127.0.0.1', quiet: true });
    await server.listening;
    const c = await connect(server.port());
    let seq = 0;
    const ask = async (w) => {
        c.send({ type: 'flow.board', ask: 'vault', with: w, seq: ++seq });
        return c.next((m) => m.type === 'flow.board' && m.ref === seq);
    };
    try {
        c.send({ type: 'flow.mock.vault', agent: 'ivy' });
        const { link } = await c.next((m) => m.type === 'flow.mock.vault.ok');
        assert.match(link, /^smoothflow:\/\/approvals\?v=1&k=/);
        const first = await ask({ do: 'questions', phone: 'p' });
        assert.deepEqual([first.data.connected, first.data.questions], [false, []]);
        const key = Buffer.alloc(65).toString('base64');
        assert.equal((await ask({ do: 'hello', hello: { phone: 'p', name: 'x', key, proof: key } })).status, 400);
        assert.equal((await ask({ do: 'yes', phone: 'p', question: 'q' })).status, 400);
    } finally {
        c.ws.close();
        await server.close();
    }
});

test('the screen: one ticket, one line, and only with a face', async () => {
    const server = createMockFlowServer({ port: 0, host: '127.0.0.1', quiet: true });
    await server.listening;
    const c = await connect(server.port());
    const dial = (t) => {
        const ws = new WebSocket(`ws://127.0.0.1:${server.port()}/ws?device=p&screen=${t}`);
        ws.binaryType = 'arraybuffer';
        const said = [];
        ws.addEventListener('message', (e) => said.push(typeof e.data === 'string' ? JSON.parse(e.data) : JSON.parse(Buffer.from(e.data).toString())));
        return { ws, said, closed: new Promise((r) => ws.addEventListener('close', r)), open: new Promise((r) => ws.addEventListener('open', r)) };
    };
    try {
        c.send({ type: 'flow.board', ask: 'screen', with: {}, seq: 1 });
        const { ticket } = (await c.next((m) => m.type === 'flow.board' && m.ref === 1)).data;
        const first = dial(ticket);
        await first.open;
        const again = dial(ticket);
        await again.closed;
        assert.match(again.said[0].error, /Try again/);
        const b = Buffer.alloc(65).toString('base64');
        first.ws.send(Buffer.from(JSON.stringify({ v: 1, hash: Buffer.alloc(32).toString('base64') })));
        first.ws.send(Buffer.from(JSON.stringify({ phone: 'p', name: 'x', key: b, once: b, salt: b })));
        await first.closed;
        assert.equal(first.said.length, 1, 'the offer and nothing else');
        assert.equal(first.said[0].name, 'Mock Mac');
    } finally {
        c.ws.close();
        await server.close();
    }
});

test('agents on the Mac: only a phone that asks hears about them, and only the shown question counts', async () => {
    const { Screen } = await import('./board/screen.mjs');
    const s = new Screen();
    const heard = [];
    s.goOn({ question: { id: 'q1', agent: 'ivy', app: 'Mail', isSensitive: true } });
    assert.deepEqual(s.names, { work: null, question: { agent: 'ivy', app: 'Mail' }, held: false });
    s.listeners.add((a) => heard.push(a));
    s.hearAboutAgents({ answer: { question: 'q0', with: 'once' } });
    s.hearAboutAgents({ answer: { question: 'q1', with: 'always' } });
    assert.equal(heard.length, 0);
    s.hearAboutAgents({ answer: { question: 'q1', with: 'once' } });
    assert.deepEqual(heard.at(-1), { isHeld: false, work: { agent: 'ivy', app: 'Mail' } });
    s.hearAboutAgents({ takeOver: {} });
    assert.equal(s.names.held, true);
    s.hearAboutAgents({ stopAgents: {} });
    assert.deepEqual(heard.at(-1), { isHeld: false });

    const server = createMockFlowServer({ port: 0, host: '127.0.0.1', quiet: true });
    await server.listening;
    const c = await connect(server.port());
    try {
        c.send({ type: 'flow.mock.screen', agents: { work: { agent: 'ivy', app: 'Notes' } } });
        c.send({ type: 'flow.board', ask: 'agents', with: {}, seq: 7 });
        assert.deepEqual((await c.next((m) => m.type === 'flow.board' && m.ref === 7)).data, {
            work: { agent: 'ivy', app: 'Notes' },
            question: null,
            held: false,
        });
    } finally {
        c.ws.close();
        await server.close();
    }
});
