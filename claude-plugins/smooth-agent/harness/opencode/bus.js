// Puts the OpenCode 2 sessions open in this terminal on the agent mail bus
// (SMOODEV-4292). OpenCode 1 uses plugin.js instead.
//
// For each session, `th msg hook opencode` registers it, waits for mail and
// prints it; the text goes into the session as a prompt, which wakes it when it
// is idle. SmoothFlow gets the same lifecycle events plugin.js sends.
import { spawn } from 'node:child_process';

import { flowHooksUrl, flowHookToken } from './plugin.js';

/// How `th msg hook` starts what it prints. Tells mail from the person's typing.
const MAIL = 'Agent mail for ';
const RETRY_MS = 15_000;

/// Run `th`, resolving to its stdout. Rejects only when `th` is missing.
export const th = (args, { session, input, onChild, bin = process.env.SMOOTH_TH_BIN || 'th' } = {}) =>
    new Promise((resolve, reject) => {
        const env = session ? { ...process.env, OPENCODE_SESSION_ID: session } : process.env;
        const child = spawn(bin, args, { env, stdio: ['pipe', 'pipe', 'pipe'] });
        let out = '';
        let err = '';
        child.stdout.on('data', (d) => (out += d));
        child.stderr.on('data', (d) => (err += d));
        child.stdin.on('error', () => {});
        child.on('error', reject);
        child.on('close', (code) => resolve({ code, out: out.trim(), err: err.trim() }));
        child.stdin.end(input ?? '');
        onChild?.(child);
    });

export const createBus = (ctx, { run = th, retryMs = RETRY_MS, post = postFlow() } = {}) => {
    const cwd = ctx.location?.directory ?? process.cwd();
    const followed = new Set();
    const children = new Set();
    const lastText = new Map();
    let isClosed = false;
    const rootOf = (sid) => ctx.data.session.root?.(sid) ?? sid;

    /// Wait for mail and deliver it, for as long as the session is open here.
    const wait = async (session, event) => {
        let next = event;
        while (!isClosed) {
            let child;
            const payload = { session_id: session, cwd, hook_event_name: next };
            const result = await run(['msg', 'hook', 'opencode'], {
                session,
                input: JSON.stringify(payload),
                onChild: (c) => children.add((child = c)),
            }).catch(() => undefined);
            children.delete(child);
            // No `th`, or another wait already has this session.
            if (isClosed || !result?.out) return;
            try {
                await ctx.client.session.prompt({ sessionID: session, text: result.out });
                next = 'Delivered';
            } catch {
                // Not seen, so not read: asking as a new session delivers it again.
                next = 'SessionStart';
                await new Promise((r) => setTimeout(r, retryMs));
            }
        }
    };

    const status = (session, value) => run(['agent', 'status', '--status', value], { session }).catch(() => {});

    /// How to track the work, once per session. Queued without starting a turn, so the
    /// agent reads it together with the first prompt.
    const track = async (session) => {
        const input = JSON.stringify({ session_id: session, cwd, hook_event_name: 'Track' });
        const result = await run(['msg', 'hook', 'opencode'], { session, input }).catch(() => undefined);
        if (!result?.out) return;
        await ctx.client.session.synthetic?.({ sessionID: session, text: result.out, resume: false }).catch(() => {});
    };

    /// Call with whatever session is on screen; following one twice is a no-op.
    const follow = (sid) => {
        const session = sid && rootOf(sid);
        if (!session || followed.has(session) || isClosed) return;
        followed.add(session);
        post('SessionStart', session, cwd, {});
        void track(session);
        void wait(session, 'SessionStart');
    };

    const onEvent = (type, data = {}) => {
        const sid = data.sessionID ?? data.form?.sessionID;
        // A subagent's turns are its parent's work, not a session of their own.
        if (!sid || !followed.has(sid)) return;
        switch (type) {
            case 'session.inbox.enqueued': {
                const text = data.item?.payload?.text ?? '';
                // The person is here, so mail may wake the session again.
                if (data.item?.type === 'user' && !text.startsWith(MAIL)) void wait(sid, 'UserPromptSubmit');
                return;
            }
            case 'session.execution.started':
                post('UserPromptSubmit', sid, cwd, {});
                return status(sid, 'working');
            case 'session.text.ended':
                lastText.set(sid, data.text ?? '');
                return;
            case 'session.execution.succeeded':
            case 'session.execution.failed':
            case 'session.execution.interrupted':
                post('Stop', sid, cwd, { last_assistant_message: lastText.get(sid) ?? '' });
                lastText.delete(sid);
                return status(sid, 'idle');
            case 'session.tool.called':
                return post('PreToolUse', sid, cwd, { tool_name: data.tool ?? data.name ?? 'tool', tool_input: data.input ?? {} });
            case 'permission.asked':
                return post('PermissionRequest', sid, cwd, { tool_name: data.action ?? 'tool', tool_input: { command: (data.resources ?? []).join(' ') } });
            case 'form.created':
                return post('Notification', sid, cwd, { notification_type: 'question', message: data.form?.title ?? 'a question is waiting for you' });
            case 'permission.replied':
            case 'form.replied':
            case 'form.cancelled':
                return post('PostToolUse', sid, cwd, {});
            case 'session.deleted':
                followed.delete(sid);
                post('SessionEnd', sid, cwd, {});
                return status(sid, 'offline');
        }
    };

    const close = () => {
        isClosed = true;
        for (const c of children) c.kill();
        for (const sid of followed) {
            post('SessionEnd', sid, cwd, {});
            void status(sid, 'offline');
        }
    };

    return { follow, onEvent, close };
};

/// Tell SmoothFlow what a session is doing. Fire and forget: silent with no daemon.
function postFlow() {
    const target = Promise.all([flowHooksUrl(), flowHookToken()]);
    return (event, session, cwd, payload) =>
        void target
            .then(([url, token]) => {
                if (!url) return;
                const headers = { 'content-type': 'application/json' };
                if (token) headers['x-smooth-flow-hook-token'] = token;
                const body = JSON.stringify({ harness: 'opencode', event, session_id: session, cwd, payload });
                return fetch(url, { method: 'POST', headers, body, signal: AbortSignal.timeout(2_000) });
            })
            .catch(() => {});
}
