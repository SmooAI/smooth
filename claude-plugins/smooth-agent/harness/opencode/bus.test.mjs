// Run: node bus.test.mjs — the OpenCode 2 mail bus, with `th` and OpenCode faked.
import assert from 'node:assert/strict';

import { createBus, th } from './bus.js';

const tick = () => new Promise((r) => setTimeout(r, 5));

const setup = ({ failFirst = false, tracks = '' } = {}) => {
    const calls = [];
    const prompts = [];
    const posts = [];
    const notes = [];
    let deliver;
    const run = (args, { session, input } = {}) => {
        const event = input && JSON.parse(input).hook_event_name;
        if (event === 'Track') return Promise.resolve({ out: tracks });
        calls.push([args.slice(0, 4).join(' '), session, event].filter(Boolean).join(' | '));
        if (args[0] !== 'msg') return Promise.resolve({ out: '' });
        // Like the real hook: a second waiter for the session leaves at once.
        if (deliver) return Promise.resolve({ out: '' });
        return new Promise((r) => (deliver = (out) => ((deliver = undefined), r({ out }))));
    };
    const ctx = {
        location: { directory: '/w/smooth' },
        data: { session: { root: (id) => (id === 'child' ? 'ses_1' : id) } },
        client: {
            session: {
                synthetic: async (n) => notes.push(n),
                prompt: async (p) => {
                    prompts.push(p);
                    if (failFirst && prompts.length === 1) throw new Error('server gone');
                },
            },
        },
    };
    const bus = createBus(ctx, { run, retryMs: 1, post: (event, session, cwd, payload) => posts.push([event, session, payload]) });
    return { bus, calls, prompts, posts, notes, deliver: (t) => deliver(t), isWaiting: () => Boolean(deliver) };
};

{
    const t = setup();
    t.bus.follow('ses_1');
    t.bus.follow('ses_1');
    t.bus.follow('child');
    assert.deepEqual(t.calls, ['msg hook opencode | ses_1 | SessionStart'], 'one wait per root session');
    t.deliver('Agent mail for oc-1 …');
    await tick();
    assert.deepEqual(t.prompts, [{ sessionID: 'ses_1', text: 'Agent mail for oc-1 …' }]);
    assert.equal(t.calls.at(-1), 'msg hook opencode | ses_1 | Delivered', 'then it waits for the next one');
    assert.ok(t.isWaiting());

    // Our own prompt is not the person typing; theirs lifts the wake limit.
    const n = t.calls.length;
    t.bus.onEvent('session.inbox.enqueued', { sessionID: 'ses_1', item: { type: 'user', payload: { text: 'Agent mail for oc-1 …' } } });
    assert.equal(t.calls.length, n);
    t.bus.onEvent('session.inbox.enqueued', { sessionID: 'ses_1', item: { type: 'user', payload: { text: 'hello' } } });
    assert.equal(t.calls.at(-1), 'msg hook opencode | ses_1 | UserPromptSubmit');

    t.bus.onEvent('session.execution.started', { sessionID: 'ses_1' });
    t.bus.onEvent('session.text.ended', { sessionID: 'ses_1', text: 'All done' });
    t.bus.onEvent('session.execution.succeeded', { sessionID: 'ses_1' });
    t.bus.onEvent('session.execution.started', { sessionID: 'child' });
    assert.deepEqual(
        t.calls.slice(-2),
        ['agent status --status working | ses_1', 'agent status --status idle | ses_1'],
        'presence follows the turn, and a subagent has none',
    );
    assert.deepEqual(t.posts.at(-1), ['Stop', 'ses_1', { last_assistant_message: 'All done' }]);

    t.bus.close();
    assert.equal(t.calls.at(-1), 'agent status --status offline | ses_1');
    t.deliver('Agent mail for late');
    await tick();
    assert.equal(t.prompts.length, 1, 'nothing is delivered after closing');
}

{
    const t = setup({ tracks: 'Your user follows …' });
    t.bus.follow('ses_1');
    t.bus.follow('ses_1');
    await tick();
    assert.deepEqual(t.notes, [{ sessionID: 'ses_1', text: 'Your user follows …', resume: false }], 'how to track the work, once, without starting a turn');
    assert.equal(t.prompts.length, 0);
}

{
    const t = setup({ failFirst: true });
    t.bus.follow('ses_1');
    t.deliver('Agent mail for x');
    await new Promise((r) => setTimeout(r, 30));
    assert.equal(t.calls.at(-1), 'msg hook opencode | ses_1 | SessionStart', 'mail that never got in is asked for again');
}

await assert.rejects(th(['x'], { bin: '/nonexistent/th' }), 'a missing th is an error the bus swallows');
assert.equal((await th(['-e', 'process.stdout.write(process.env.OPENCODE_SESSION_ID)'], { bin: process.execPath, session: 'ses_9' })).out, 'ses_9');

console.log('bus.test.mjs: ok');
