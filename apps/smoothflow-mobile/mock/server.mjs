import { readFileSync } from 'node:fs';

// Mock SmoothFlow engine — the v0 flow protocol over a bare WebSocket, so the
// phone apps are testable before smooth-flow lands. `node mock/server.mjs [port]`
// (default 8787), endpoint ws://<host>:8787/ws. No auth: the
// apps' dev mode dials it directly. Every frame is `{"channel":"flow","type":…}`.
//
// Seed = the PhoneSessions wireframe: two projects (smooth, smooai) plus a
// plain shell, so the phones' grouped list has headers to draw. Behaviors that matter for the UI:
//   flow.approve  → attention cleared, state working, a tool event follows
//   flow.send     → user event echoed, an agent reply ~1.5 s later
//   flow.new      → starting → working → (5 s later) needs_you permission
//   flow.snapshot → flow.screen (a fake pane that grows with flow.input)
//   flow.attach   → flow.output: a full redraw of that pane as real terminal
//                    bytes (clear + CRLF lines), what a late joiner gets from
//                    the engine — the phones' live terminal renders it (th-a33f6a)
//   flow.handoff  → the pearl-rail packet (proposed frame; see docs)
//   flow.kill     → dead, or resumed working when resume=true
//   flow.hello    → re-send hello (the phone's bridge nudge)
//   flow.pair / flow.e2e.open / {v,n,ct} → the end-to-end encryption a real
//                    daemon speaks (SMOODEV-3141, mock/flow-e2e.mjs): the mock
//                    prints a smoothflow://pair link on start, pairs the phone
//                    that scans/pastes it, and from that connection's open on
//                    speaks ciphertext only — so the apps' pairing + crypto path
//                    runs in dev and in UI tests, not just against a Mac.
//   flow.diff     → the structured diff (th-26f5b9, mock/diff-fixture.mjs): a
//                    turn / uncommitted / branch view with noise collapsed, a
//                    budget stub paged in by `path`, a binary and a rename
//   flow.diff.revert|stage|unstage → flow.diff.result + flow.diff.changed
//                    broadcast; a hunk that no longer applies → flow.error `stale`
//   flow.diff.review → flow.diff.result{message} + the steer as a user event;
//                    `blocked` for an agent in needs_you / limited / done / dead
//   flow.mock.reset → TEST HOOK, not engine protocol: every session, event,
//                    screen and diff back to the seed, a fresh flow.hello to every
//                    socket, then flow.mock.reset.ok to the caller. The UI tests
//                    call it before each test, so no test sees what another left
//                    behind (a steer parks a row idle, a review bumps freshness, a
//                    revert removes a hunk). Timers a handler set before the reset
//                    are dropped, so they can't resurrect old sessions.
//   flow.mock.emit → TEST HOOK: `{frame}` sent verbatim to every socket, then
//                    flow.mock.emit.ok to the caller. For what the seed can't
//                    produce on cue — an engine `flow.error`, a sparse session —
//                    so both UI suites assert how the app shows it. State is
//                    untouched; the next reset or hello is the truth again.
//   hello.harnesses → the picker fixture (th-90c53c): engine order, one not
//                 installed (reason), one hidden — the apps must skip it
// Also exported for the test: createMockFlowServer().
import { WebSocketServer } from 'ws';

import { begin, teams } from './board/begin.mjs';
import { takeFile } from './board/files.mjs';
import { fileAnswer, folder } from './board/folder.mjs';
import { Screen } from './board/screen.mjs';
import { Talks } from './board/talk.mjs';
import { Vault } from './board/vault.mjs';
import { BASES, MockDiffState, reviewMessage } from './diff-fixture.mjs';
import { DaemonSession, createDaemonPairing, errorFrame, unb64 } from './flow-e2e.mjs';

const now = () => new Date().toISOString();

/** Every pearl on the Mac, for the 3D view: three projects, one inside another. */
const graph = {
    projects: [
        { name: 'smooth', partOf: null, path: '/Users/you/dev/smooai/smooth' },
        { name: 'flow', partOf: 'smooth', path: '/Users/you/dev/smooai/flow' },
        { name: 'site', partOf: null, path: '/Users/you/dev/smooai/site' },
    ],
    pearls: [
        ['th-login1', 'smooth', 'Faster login', 'in_progress'],
        ['th-later1', 'flow', 'Quieter alerts', 'open'],
        ...Array.from({ length: 60 }, (_, i) => [
            `th-m${i}`,
            ['smooth', 'flow', 'site'][i % 3],
            `Piece ${i + 1}`,
            ['open', 'closed', 'closed', 'in_progress'][i % 4],
        ]),
    ].map(([id, project, title, status]) => ({
        id,
        project,
        title,
        status,
        priority: 2,
        kind: 'task',
        parent: null,
        created: '2026-12-20',
        updated: '2026-12-24',
    })),
    links: [{ from: 'th-later1', to: 'th-login1', kind: 'follows', why: '' }],
};
const minutesAgo = (m) => new Date(Date.now() - m * 60_000).toISOString();

export function seedSessions() {
    const in4pm = new Date();
    in4pm.setHours(16, 0, 0, 0);
    if (in4pm < new Date()) in4pm.setDate(in4pm.getDate() + 1);
    return [
        {
            id: 'fs-d3e842aa',
            kind: 'claude',
            title: 'pearls → sqlite',
            project: '/Users/you/dev/smooai/smooth',
            worktree: '/Users/you/dev/smooai/smooth-th-d3e842-pearls-sqlite',
            branch: 'th-d3e842-pearls-sqlite',
            pearl_id: 'th-d3e842',
            agent_session_id: '9c1f0c3e-4d3a-4a3b-9c6a-1d2e3f4a5b6c',
            state: 'needs_you',
            attention: { reason: 'permission', detail: 'allow: git push -u origin th-d3e842-pearls-sqlite', resume_at: null, request_id: 'rq-1' },
            created_at: minutesAgo(48),
            updated_at: minutesAgo(1),
            unread: true,
        },
        {
            id: 'fs-3041bbbb',
            kind: 'claude',
            title: 'labels column',
            project: '/Users/you/dev/smooai/smooai',
            worktree: '/Users/you/dev/smooai/smooai-SMOODEV-3041-labels',
            branch: 'SMOODEV-3041-labels',
            pearl_id: 'SMOODEV-3041',
            state: 'limited',
            attention: { reason: 'usage_limit', detail: 'resets at 4:00pm', resume_at: in4pm.toISOString(), request_id: null },
            created_at: minutesAgo(120),
            updated_at: minutesAgo(3),
            unread: false,
        },
        {
            id: 'fs-1b8e05cc',
            kind: 'claude',
            title: 'claude supervisor',
            project: '/Users/you/dev/smooai/smooth',
            worktree: '/Users/you/dev/smooai/smooth-th-1b8e05-supervisor',
            branch: 'th-1b8e05-supervisor',
            pearl_id: 'th-1b8e05',
            state: 'working',
            detail: 'editing supervisor.rs',
            attention: null,
            created_at: minutesAgo(30),
            updated_at: minutesAgo(14),
            unread: false,
        },
        {
            id: 'fs-3040dddd',
            kind: 'claude',
            title: 'relay frames',
            project: '/Users/you/dev/smooai/smooai',
            worktree: '/Users/you/dev/smooai/smooai-SMOODEV-3040-relay',
            branch: 'SMOODEV-3040-relay',
            pearl_id: 'SMOODEV-3040',
            state: 'working',
            detail: 'running cargo test',
            attention: null,
            created_at: minutesAgo(22),
            updated_at: minutesAgo(2),
            unread: false,
        },
        {
            id: 'fs-checkoutcc',
            kind: 'codex',
            title: 'checkout rewrite · codex',
            project: '/Users/you/dev/smooai/smooth',
            worktree: '/Users/you/dev/smooai/smooth-th-9483e8-c',
            branch: 'th-9483e8-c',
            pearl_id: 'th-9483e8',
            state: 'working',
            detail: 'writing tests',
            attention: null,
            created_at: minutesAgo(9),
            updated_at: minutesAgo(6),
            unread: false,
        },
        {
            id: 'fs-3033eeee',
            kind: 'claude',
            title: 'e2e flake',
            project: '/Users/you/dev/smooai/smooai',
            worktree: '/Users/you/dev/smooai/smooai-SMOODEV-3033-e2e-flake',
            branch: 'SMOODEV-3033-e2e-flake',
            pearl_id: 'SMOODEV-3033',
            state: 'done',
            detail: 'done · PR #2901 green · tap to review',
            attention: null,
            created_at: minutesAgo(200),
            updated_at: minutesAgo(40),
            ended_at: minutesAgo(40),
            exit_code: 0,
            unread: false,
        },
        {
            // A plain shell (th-741245): the phones group it last, under "shells",
            // even though it shares the smooai project and is fresher than most rows.
            id: 'fs-devshell',
            kind: 'shell',
            title: 'pnpm dev',
            project: '/Users/you/dev/smooai/smooai',
            worktree: '/Users/you/dev/smooai/smooai',
            branch: 'main',
            state: 'working',
            detail: 'next dev on :3000',
            attention: null,
            created_at: minutesAgo(60),
            updated_at: minutesAgo(4),
            unread: false,
        },
    ];
}

/**
 * `flow.hello.harnesses` (th-0f6126): the rows a picker offers, in the user's
 * order. The real engine already drops hidden manifests from hello; the mock
 * keeps one (`th-code`) so a companion proves its own filter. `opencode` is
 * the "not installed" row: rendered disabled with the engine's reason.
 */
export function seedHarnesses() {
    return [
        {
            name: 'claude',
            display_name: 'Claude Code',
            kind: 'claude',
            installed: true,
            binary_path: '/opt/homebrew/bin/claude',
            state_source: 'hooks',
            order_index: 0,
            origin: 'builtin',
        },
        {
            name: 'codex',
            display_name: 'Codex',
            kind: 'codex',
            installed: true,
            binary_path: '/opt/homebrew/bin/codex',
            state_source: 'hooks',
            order_index: 1,
            origin: 'builtin',
            // th-51bf88: the doctor's verdict. Codex runs zero hooks until its
            // "Hooks need review" dialog is trusted, so the row is degraded.
            health: {
                verdict: 'degraded',
                reason: '5 of 5 SmoothFlow hooks are not trusted',
                fix: 'codex   # choose "Trust all" on the Hooks need review dialog',
            },
        },
        {
            name: 'opencode',
            display_name: 'OpenCode',
            kind: 'opencode',
            installed: false,
            binary_path: null,
            state_source: 'hooks',
            order_index: 2,
            reason: '`opencode` not found on PATH',
            origin: 'builtin',
        },
        {
            name: 'th-code',
            display_name: 'th code',
            kind: 'th-code',
            installed: true,
            binary_path: '/opt/homebrew/bin/th',
            state_source: 'native',
            hidden: true,
            order_index: 3,
            origin: 'builtin',
        },
    ];
}

const seedEvents = {
    'fs-d3e842aa': [
        { kind: 'user', text: 'Also make migrate-from-dolt idempotent and re-run it last.' },
        { kind: 'agent', text: 'Done. Import is INSERT OR IGNORE by id plus an updated_at refresh. 84 tests green. Pushing the branch now.' },
        { kind: 'tool', text: '● Edit(crates/smooth-pearls/src/store.rs)\n● Bash(cargo test -p smooth-pearls) · ok' },
    ],
};

export function createMockFlowServer({ port = 8787, host = '0.0.0.0', quiet = false, e2eRequired = process.env.MOCK_E2E_REQUIRED === '1', pairing = {} } = {}) {
    const wss = new WebSocketServer({ port, host, path: '/ws' });
    // ---- end-to-end encryption (SMOODEV-3141) ----
    // One pending pairing at a time (the "QR on screen"); a successful pair
    // rotates it. The latest pairing key is the one `flow.e2e.open` uses — the
    // mock has one phone at a time per socket.
    const daemonDevice = pairing.device ?? 'daemon-mock00000000';
    const daemonLabel = pairing.label ?? 'mock';
    let pending = createDaemonPairing({ device: daemonDevice, label: daemonLabel, ...pairing });
    const pairings = new Map();
    let activeKey = null;
    const sessions = new Map();
    const events = new Map();
    const screens = new Map();
    let board, card, vault, shared, talks;
    // th-26f5b9: one diff world per session, made on first ask.
    const diffs = new Map();
    // Bumped by flow.mock.reset; a timer from an older generation does nothing.
    let generation = 0;
    // Files the connection gets lost under, set by flow.mock.lose.
    let losses = 0;
    const seed = () => {
        [board, card] = ['board', 'card'].map((f) => JSON.parse(readFileSync(new URL(`./board/${f}.json`, import.meta.url), 'utf8')));
        vault = new Vault();
        talks = new Talks();
        shared = new Screen();
        sessions.clear();
        for (const s of seedSessions()) sessions.set(s.id, s);
        events.clear();
        for (const [id, list] of Object.entries(seedEvents))
            events.set(
                id,
                list.map((e, i) => ({ event_id: `${id}-${i}`, at: minutesAgo(10 - i), ...e })),
            );
        screens.clear();
        diffs.clear();
    };
    seed();
    const later = (fn, ms) => {
        const g = generation;
        setTimeout(() => {
            if (g === generation) fn();
        }, ms);
    };
    const diffFor = (id) => {
        if (!diffs.has(id)) diffs.set(id, new MockDiffState());
        return diffs.get(id);
    };
    let seq = 0;
    const log = (...a) => {
        if (!quiet) console.log('[mock-flow]', new Date().toISOString().slice(11, 23), ...a);
    };

    const frame = (type, body) => JSON.stringify({ channel: 'flow', type, ...body });
    const broadcast = (type, body) => {
        const payload = frame(type, body);
        for (const c of wss.clients) if (c.readyState === 1) c.send(payload);
    };
    const touch = (s, patch) => {
        Object.assign(s, patch, { updated_at: now() });
        broadcast('flow.session', { session: s });
        if ('attention' in patch) broadcast('flow.attention', { id: s.id, attention: s.attention });
    };
    const emit = (id, kind, text) => {
        const list = events.get(id) ?? [];
        const e = { event_id: `${id}-${list.length}`, at: now(), kind, text };
        list.push(e);
        events.set(id, list);
        broadcast('flow.event', { id, ...e });
    };
    const screenFor = (s) => {
        if (!screens.has(s.id)) {
            screens.set(
                s.id,
                [
                    `╭─ ${s.kind} · ${s.branch ?? ''} ─────────────────────────`,
                    `│ ${s.title}`,
                    '╰───────────────────────────────────────────',
                    '',
                    s.state === 'needs_you' ? `? ${s.attention?.detail ?? 'permission'}  [y/n]` : `● ${s.detail ?? s.state}…`,
                    '',
                    '> ',
                ].join('\n'),
            );
        }
        return screens.get(s.id);
    };
    // The pane as a terminal would receive it on attach: home + clear, then
    // CRLF lines (a bare LF only moves down, which staircases a real terminal).
    const redrawFor = (s) => `\x1b[H\x1b[2J${screenFor(s).split('\n').join('\r\n')}`;

    const handlers = {
        'flow.hello': (ws) =>
            ws.send(
                frame('flow.hello', {
                    daemon: { version: 'mock-0.1', machine_label: 'studio', home: '/Users/studio' },
                    sessions: [...sessions.values()],
                    harnesses: seedHarnesses(),
                }),
            ),
        'flow.snapshot': (ws, m) => {
            const s = sessions.get(m.id);
            if (!s) return ws.send(frame('flow.error', { ref: null, code: 'no_session', message: `unknown session ${m.id}` }));
            ws.send(frame('flow.screen', { id: s.id, cols: 80, rows: 24, text: screenFor(s) }));
        },
        'flow.attach': (ws, m) => {
            if (m.id?.startsWith('agent:')) {
                const drawn = `\x1bc\x1b[3JWatching ${m.id.slice(6)}\r\n❯ `;
                return ws.send(frame('flow.output', { id: m.id, seq: ++seq, data_b64: Buffer.from(drawn).toString('base64') }));
            }
            const s = sessions.get(m.id);
            if (!s) return;
            ws.send(frame('flow.output', { id: s.id, seq: ++seq, data_b64: Buffer.from(redrawFor(s)).toString('base64') }));
        },
        'flow.detach': () => {},
        'flow.resize': () => {},
        'flow.mark_read': (_ws, m) => {
            const s = sessions.get(m.id);
            if (s && s.unread) touch(s, { unread: false });
        },
        'flow.input': (_ws, m) => {
            if (m.id?.startsWith('agent:')) {
                for (const c of wss.clients) if (c.readyState === 1) c.send(frame('flow.output', { id: m.id, seq: ++seq, data_b64: m.data_b64 }));
                return;
            }
            const s = sessions.get(m.id);
            if (!s) return;
            const text = Buffer.from(m.data_b64 ?? '', 'base64').toString('utf8');
            // Render control bytes the phone's terminal keys send as glyphs (string
            // replaces, not regexes — oxlint's no-control-regex).
            const visible = text.replaceAll('\r', '\n').replaceAll('\x03', '^C').replaceAll('\x1b[A', '↑').replaceAll('\x1b[B', '↓').replaceAll('\x1b', '⎋');
            screens.set(s.id, `${screenFor(s)}${visible}${text.endsWith('\r') ? '> ' : ''}`);
            for (const c of wss.clients)
                if (c.readyState === 1) c.send(frame('flow.output', { id: s.id, seq: ++seq, data_b64: Buffer.from(text).toString('base64') }));
        },
        'flow.send': (_ws, m) => {
            const s = sessions.get(m.id);
            if (!s) return;
            emit(s.id, 'user', m.text ?? '');
            touch(s, { state: 'working', detail: 'thinking', attention: null, unread: false });
            later(() => {
                emit(s.id, 'tool', '● Read(README.md)');
                emit(s.id, 'agent', `On it — "${(m.text ?? '').slice(0, 60)}". I'll report back when tests are green.`);
                touch(s, { state: 'idle', detail: 'waiting for you', unread: true });
            }, 1500);
        },
        'flow.approve': (ws, m) => {
            const s = sessions.get(m.id);
            if (!s) return ws.send(frame('flow.error', { ref: null, code: 'no_session', message: `unknown session ${m.id}` }));
            if (s.attention?.request_id !== m.request_id)
                return ws.send(frame('flow.error', { ref: null, code: 'stale_request', message: 'that request is no longer pending' }));
            const allowed = m.decision === 'allow' || m.decision === 'allow_session';
            touch(s, { state: 'working', detail: allowed ? 'pushing' : 'reconsidering', attention: null, unread: false });
            emit(s.id, 'tool', allowed ? `● Bash(${s.attention?.detail?.replace(/^allow: /, '') ?? 'cmd'}) · ok` : '✗ permission denied');
            later(
                () => touch(s, { state: allowed ? 'done' : 'idle', detail: allowed ? 'done · PR #2902 pending · tap to review' : 'idle', unread: true }),
                3000,
            );
        },
        'flow.new': (ws, m) => {
            const kind = m.kind ?? 'claude';
            const harness = seedHarnesses().find((h) => h.name === kind);
            if (kind !== 'shell' && !harness?.installed)
                return ws.send(frame('flow.error', { ref: null, code: 'harness_unavailable', message: harness?.reason ?? `unknown harness ${kind}` }));
            const id = `fs-${Math.random().toString(16).slice(2, 10)}`;
            const s = {
                id,
                kind,
                title: m.title ?? (m.prompt ?? 'new session').slice(0, 40),
                project: m.project ?? '/Users/you/dev/smooai/smooth',
                worktree: m.worktree ?? `/Users/you/dev/smooai/smooth-${id}`,
                branch: `${id}`,
                pearl_id: m.pearl_id ?? null,
                agent_session_id: crypto.randomUUID(),
                state: 'starting',
                attention: null,
                created_at: now(),
                updated_at: now(),
                unread: false,
            };
            sessions.set(id, s);
            ws.send(frame('flow.session', { session: s }));
            for (const c of wss.clients) if (c !== ws && c.readyState === 1) c.send(frame('flow.session', { session: s }));
            if (m.prompt) emit(id, 'user', m.prompt);
            later(() => {
                touch(s, { state: 'working', detail: 'reading the repo' });
                emit(id, 'tool', '● Glob(**/*.rs)');
            }, 1000);
            later(
                () =>
                    touch(s, {
                        state: 'needs_you',
                        attention: { reason: 'permission', detail: 'allow: cargo test --workspace', resume_at: null, request_id: `rq-${id}` },
                        unread: true,
                    }),
                5000,
            );
        },
        'flow.kill': (_ws, m) => {
            const s = sessions.get(m.id);
            if (!s) return;
            if (m.resume) touch(s, { state: 'working', detail: 'resumed', attention: null, ended_at: null, exit_code: null });
            else
                touch(s, {
                    state: 'dead',
                    attention: { reason: 'crashed', detail: 'killed from phone', resume_at: null, request_id: null },
                    ended_at: now(),
                    exit_code: 137,
                });
        },
        // The projects (SMOODEV-4311): what the Mac's /api/board would say.
        'flow.board': (ws, m) => {
            const say = (status, data) => ws.send(frame('flow.board', { ref: m.seq ?? null, status, data }));
            const w = m.with ?? {};
            if (!m.ask) return say(200, board);
            const talk = talks.answer(m.ask, w);
            if (talk) return say(...talk);
            if (m.ask === 'screen') return say(200, shared.ticket());
            if (m.ask === 'agents') return say(200, shared.names);
            if (m.ask === 'vault') return Promise.resolve(vault.answer(w)).then((a) => say(...a));
            // An agent by itself: what it wrote down while it worked.
            if (m.ask === 'card' && [...board.agents, ...board.closed].some((a) => a.name === w.id))
                return say(200, {
                    ...card,
                    id: w.id,
                    about: '',
                    tasks: [
                        { id: 'step-1', title: 'Read the login code', is_done: true },
                        { id: 'step-2', title: 'Measure it', is_done: false },
                    ],
                    docs: [{ name: 'findings.md', by: `${w.id}, 10:05 AM`, content: '# Findings\n\nTwo calls can go.' }],
                });
            if (m.ask === 'card') return say(200, card);
            if (m.ask === 'graph') return say(200, graph);
            if (m.ask === 'folder') return say(200, folder);
            if (m.ask === 'attach') {
                // The connection is lost while a file is under way.
                if (w.at > 0 && losses > 0) {
                    losses -= 1;
                    return ws.terminate();
                }
                return say(...takeFile(w));
            }
            if (m.ask === 'file') return say(...fileAnswer(w.path));
            const who = board.agents.find((a) => a.name === w.to);
            if (m.ask === 'send' && !who) return say(400, { error: `${w.to} is not running` });
            if (m.ask === 'send') {
                Object.assign(who, { needs_you: false, is_working: true, question: null });
                card.messages.push({ id: `m${card.messages.length + 1}`, peer: who.name, is_mine: true, body: w.body, at: '10:05', time: now() });
                return say(200, { note: `sent to ${w.to}` });
            }
            if (m.ask === 'resume') {
                const i = board.closed.findIndex((a) => a.name === w.agent);
                if (i < 0) return say(400, { error: `no agent is called '${w.agent}'` });
                const [back] = board.closed.splice(i, 1);
                board.agents.push({ ...back, is_live: true, has_terminal: true });
                return say(200, { note: `${w.agent} is back` });
            }
            if (m.ask === 'teams') return say(200, teams);
            if (m.ask === 'begin') return say(...begin(board, w));
            if (['start', 'create', 'rename'].includes(m.ask)) return say(200, { note: `${m.ask} went through` });
            say(404, { error: "This Mac can't do that yet. Update Smooth on it." });
        },
        'flow.diff': (ws, m) => {
            const s = sessions.get(m.id);
            if (!s) return ws.send(frame('flow.error', { ref: m.seq ?? null, code: 'not_found', message: `no such session ${m.id}` }));
            if (!BASES.includes(m.base))
                return ws.send(frame('flow.error', { ref: m.seq ?? null, code: 'bad_request', message: `malformed flow.diff: unknown base ${m.base}` }));
            const body = { id: s.id, base: m.base, diff: diffFor(s.id).diff(m.base, m.path ?? null) };
            if (m.path) body.path = m.path;
            // A reply, never a broadcast — like the engine.
            ws.send(frame('flow.diff', body));
        },
        ...Object.fromEntries(
            ['revert', 'stage', 'unstage'].map((action) => [
                `flow.diff.${action}`,
                (ws, m) => {
                    const s = sessions.get(m.id);
                    if (!s) return ws.send(frame('flow.error', { ref: m.seq ?? null, code: 'not_found', message: `no such session ${m.id}` }));
                    try {
                        const out = diffFor(s.id).act(action, m.base ?? 'uncommitted', m.hunk_id);
                        ws.send(frame('flow.diff.result', { id: s.id, ...out }));
                        broadcast('flow.diff.changed', { id: s.id });
                    } catch (e) {
                        ws.send(frame('flow.error', { ref: m.seq ?? null, code: e.message.startsWith('stale:') ? 'stale' : 'failed', message: e.message }));
                    }
                },
            ]),
        ),
        'flow.diff.review': (ws, m) => {
            const s = sessions.get(m.id);
            if (!s) return ws.send(frame('flow.error', { ref: m.seq ?? null, code: 'not_found', message: `no such session ${m.id}` }));
            if (s.kind === 'shell')
                return ws.send(frame('flow.error', { ref: m.seq ?? null, code: 'failed', message: `${s.id} is a shell — a review goes to an agent` }));
            if (['needs_you', 'limited', 'done', 'dead'].includes(s.state)) {
                const why = s.state === 'needs_you' ? ' (answer its approval first)' : '';
                return ws.send(
                    frame('flow.error', { ref: m.seq ?? null, code: 'blocked', message: `blocked: ${s.id} is ${s.state} — it cannot take a review now${why}` }),
                );
            }
            const comments = (m.comments ?? []).filter((c) => (c.text ?? '').trim());
            if (!comments.length) return ws.send(frame('flow.error', { ref: m.seq ?? null, code: 'failed', message: 'no review comments to send' }));
            const message = reviewMessage(m.base, comments);
            ws.send(frame('flow.diff.result', { id: s.id, action: 'review', message }));
            emit(s.id, 'user', message);
            touch(s, { state: 'working', detail: 'addressing review', unread: false });
        },
        'flow.mock.reset': (ws) => {
            generation += 1;
            losses = 0;
            seed();
            for (const c of wss.clients) if (c.readyState === 1) handlers['flow.hello'](c);
            ws.send(frame('flow.mock.reset.ok', {}));
        },
        // TEST HOOK: the next file loses its connection halfway.
        'flow.mock.lose': (ws) => {
            losses = 1;
            ws.send(frame('flow.mock.lose.ok', { ref: null }));
        },
        // TEST HOOK: the link that pairs a phone now. Each is good once.
        'flow.mock.pair': (ws) => ws.send(frame('flow.mock.pair.ok', { ref: null, link: pending.link })),
        // TEST HOOK: an agent wants a login (`agent`, `choices`), if one is named; the reply
        // has the code's link and what the phone answered so far.
        'flow.mock.screen': (ws, m) => {
            if (typeof m.allow === 'boolean') shared.answer(m.allow);
            // A Mac that is only seen, as before 0.2.28.
            if (typeof m.looking === 'boolean') shared.isUsable = !m.looking;
            // What an agent does on the Mac: `work`, `question`, `window`, `isHeld`; null takes one away.
            if (m.agents) shared.goOn(m.agents);
            ws.send(frame('flow.mock.screen.ok', { ref: m.ref ?? null, ...shared.told }));
        },
        'flow.mock.vault': (ws, m) => {
            if (m.agent) vault.ask(m.agent, m.choices);
            ws.send(frame('flow.mock.vault.ok', { link: vault.link, log: vault.log, phone: vault.phone?.name ?? null }));
        },
        'flow.mock.emit': (ws, m) => {
            const f = m.frame;
            if (!f || typeof f.type !== 'string')
                return ws.send(frame('flow.error', { ref: null, code: 'bad_request', message: 'flow.mock.emit needs a frame with a type' }));
            const payload = JSON.stringify({ channel: 'flow', ...f });
            for (const c of wss.clients) if (c.readyState === 1) c.send(payload);
            ws.send(frame('flow.mock.emit.ok', {}));
        },
        'flow.handoff': (ws, m) => {
            const s = sessions.get(m.id);
            if (!s) return ws.send(frame('flow.error', { ref: null, code: 'no_session', message: `unknown session ${m.id}` }));
            ws.send(
                frame('flow.handoff', {
                    id: s.id,
                    pearl: s.pearl_id ? { id: s.pearl_id, title: s.title, status: s.state === 'done' ? 'closed' : 'in_progress' } : null,
                    handoff: {
                        worktree: s.worktree,
                        branch: s.branch,
                        head: 'a91c0e2f3b7d',
                        dirty:
                            s.state === 'done'
                                ? []
                                : ['crates/smooth-pearls/src/store.rs', 'crates/smooth-pearls/src/migrate.rs', 'docs/Decisions/ADR-012-pearls-sqlite.md'],
                        agent_session_id: s.agent_session_id ?? null,
                        next: 'push the branch and open the PR',
                    },
                    checkpoints: [
                        { at: minutesAgo(30), note: 'schema + migrate_from_dolt landed', auto: false },
                        { at: minutesAgo(8), note: '84 tests green', auto: true },
                    ],
                    blocks: s.pearl_id === 'th-d3e842' ? ['th-7f0af3'] : [],
                    pr: s.state === 'done' ? { number: 2901, url: 'https://github.com/SmooAI/smooai/pull/2901', ci: 'green' } : null,
                }),
            );
        },
    };

    wss.on('connection', (ws, req) => {
        log('connect', req.socket.remoteAddress);
        // Once this connection's e2e session is open, EVERYTHING the handlers and
        // broadcast send through ws.send goes out sealed; control replies use raw.
        const raw = ws.send.bind(ws);
        const ticket = new URL(req.url, 'ws://mock').searchParams.get('screen');
        if (ticket) {
            // Only the screen goes there, none of what everyone else is told.
            ws.send = () => {};
            return shared.take(ws, raw, ticket);
        }
        let session = null;
        ws.send = (payload) => raw(session ? JSON.stringify(session.seal(String(payload))) : payload);
        handlers['flow.hello'](ws);
        // Replay what the seeded sessions have said so far, so a fresh phone's Chat
        // tab isn't empty (the engine would only send events from now on).
        for (const [id, list] of events) for (const e of list) ws.send(frame('flow.event', { id, ...e }));
        const dispatch = (m) => {
            if (m.channel && m.channel !== 'flow') return;
            const h = handlers[m.type];
            if (!h) {
                log('ignored', m.type);
                return;
            }
            // What was asked, too: a stuck test and a slow one look the same without.
            log('←', m.type, m.id ?? [m.ask, m.with?.at, m.with?.data?.length].filter((x) => x != null).join(' '));
            h(ws, m);
        };
        ws.on('message', (rawMsg) => {
            let m;
            try {
                m = JSON.parse(rawMsg.toString());
            } catch {
                return;
            }
            if (m.v === undefined) {
                // Plaintext. Refused once this connection is sealed, or in strict mode
                // when a phone has paired — the same visibility a real daemon gives.
                if (session || (e2eRequired && activeKey))
                    return raw(JSON.stringify(errorFrame('e2e_required', 'this connection is paired; send encrypted frames')));
                return dispatch(m);
            }
            if (m.v !== 1) return raw(JSON.stringify(errorFrame('e2e_bad_frame', 'unsupported e2e version')));
            if (m.type === 'flow.pair') {
                try {
                    const done = pending.complete(m);
                    activeKey = done.key;
                    pairings.set(done.phonePublicKey.toString('base64url'), { label: done.label, platform: done.platform, paired_at: now() });
                    log('paired', done.label, done.platform);
                    raw(JSON.stringify(done.reply));
                    pending = createDaemonPairing({ device: daemonDevice, label: daemonLabel });
                    log('next pairing link:', pending.link);
                } catch (e) {
                    log('pairing failed:', e.message);
                    raw(JSON.stringify(errorFrame('pair_failed', 'pairing failed — show a fresh QR and scan again')));
                }
                return;
            }
            if (m.type === 'flow.e2e.open') {
                if (!activeKey) return raw(JSON.stringify(errorFrame('e2e_not_paired', 'this phone is not paired with this Mac')));
                try {
                    session = new DaemonSession(activeKey, unb64(String(m.salt ?? '')));
                } catch {
                    return raw(JSON.stringify(errorFrame('e2e_bad_frame', 'flow.e2e.open needs a 16-byte salt')));
                }
                log('e2e session open');
                return raw(JSON.stringify(session.openReply));
            }
            if (!session) return raw(JSON.stringify(errorFrame('e2e_not_open', 'send flow.e2e.open first')));
            let inner;
            try {
                inner = JSON.parse(session.open(m));
            } catch (e) {
                log('e2e frame rejected:', e.message);
                return raw(JSON.stringify(errorFrame('e2e_bad_frame', 'frame did not authenticate or was replayed')));
            }
            dispatch(inner);
        });
    });

    return {
        wss,
        sessions,
        /** Session id → its MockDiffState (made on first `flow.diff`). */
        diffs,
        /** The current `smoothflow://pair?…` link (rotates after each successful pair). */
        pairingLink: () => pending.link,
        /** Phones that paired this run, by public key. */
        pairings,
        /** Resolves once the port is bound (port 0 → ephemeral). */
        listening: new Promise((r) => wss.on('listening', r)),
        port: () => wss.address().port,
        close: () =>
            new Promise((r) => {
                for (const c of wss.clients) c.terminate();
                wss.close(() => r());
            }),
    };
}

if (process.argv[1] && import.meta.url.endsWith(process.argv[1].split('/').pop())) {
    const port = Number(process.argv[2] ?? process.env.PORT ?? 8787);
    const server = createMockFlowServer({ port });
    console.log(`[mock-flow] listening on ws://0.0.0.0:${port}/ws — simulator: ws://localhost:${port}/ws · Android emulator: ws://10.0.2.2:${port}/ws`);
    console.log(`[mock-flow] pair a phone (Connect ▸ Pair a Mac ▸ paste): ${server.pairingLink()}`);
    process.on('SIGINT', () => server.close().then(() => process.exit(0)));
}
