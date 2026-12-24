import { expect, mock, test } from 'claude-code/testing';

const pane = {
    plugin: 'smooth-agent',
    component: 'Pane',
    requestId: 'smooth-agents',
    surface: 'terminal',
    props: { title: 'Agents', isFocused: true, bodyColumns: 60, placement: 'dock', scroll: { offset: 0, bodyRows: 20 }, view: {} },
} as const;
const agent = (name: string, title: string, is_quiet = false) => ({
    name,
    title,
    place: 'smooth',
    harness: 'claude-code',
    ago: 'now',
    is_working: false,
    is_quiet,
    summary: name === 'amy' ? 'Sending invoices.' : '',
    needs_summary: name !== 'amy',
});

test('find an agent, open the chat, send, and see it as yours', async ($, on) => {
    const ran: (readonly string[])[] = [];
    let summary = '';
    const messages: object[] = [{ seq: 1, id: 'msg-a', peer: 'bob', is_mine: false, body: 'hello from bob', at: '2:41 PM' }];
    on('command.register', () => ({ value: { command: 'msg' } }));
    on('ui.open', () => ({ value: { isPlaced: true } }));
    on('session.start', (_, e) => ({ cwd: e.cwd }));
    on('process.hookEnv', () => ({ value: { CLAUDE_PLUGIN_ROOT: '/mod' } }));
    const clock = mock.clock(on);
    const asked: string[] = [];
    on('model.complete', (_, e) => {
        asked.push(e.prompt);
        return { value: { isAnswered: true, text: 'Tuning the cache.', model: 'haiku', usage: {} } as any };
    });
    on('process.run', (_, e) => {
        ran.push(e.argv);
        if (e.argv[1] === 'limits') {
            const windows = [{ group: '', name: '5-hour', used_percent: 42, resets: 'resets 3:00 PM (in 2h10m)' }];
            const stdout = JSON.stringify([{ harness: 'codex', label: 'Codex', ago: 'as of 5m ago', note: '', windows }]);
            return { value: { exitCode: 0, stdout, stderr: '', isStdoutTruncated: false, isStderrTruncated: false } };
        }
        const verb = e.argv[2];
        if (verb === 'send') messages.push({ seq: 2, id: 'msg-b', peer: 'bob', is_mine: true, body: e.argv.at(-1), at: '2:42 PM' });
        if (verb === 'summary' && e.argv[3]?.startsWith('--set=')) summary = e.argv[3].slice(6);
        const bob = { ...agent('bob', 'Rust cache'), summary, needs_summary: summary === '' };
        const stdout =
            verb === 'send'
                ? '✓ sent msg-b to bob'
                : verb === 'summary'
                  ? 'USER: hi bob'
                  : JSON.stringify({ messages, agents: [bob, agent('amy', 'Invoices'), agent('old', 'Long ago', true)] });
        return { value: { exitCode: 0, stdout, stderr: '', isStdoutTruncated: false, isStderrTruncated: false } };
    });
    await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true });
    await $.command.run({ command: 'msg', args: '', origin: 'user', presentation: 'inline' } as any);

    const ui = await $.ui.mount(pane);
    expect(await ui.find({ key: 'agent-old' })).toBe(undefined);
    await clock.advance(4000);
    await clock.advance(4000);
    expect(asked).toEqual(['USER: hi bob']); // amy has a summary; old is quiet
    expect((await ui.find({ type: 'Text', text: /^Tuning the cache/ }))?.text).toBe('Tuning the cache.');
    expect((await ui.find({ type: 'Text', text: /^Sending invoices/ }))?.text).toBe('Sending invoices.');
    expect((await ui.find({ type: 'Text', text: /^42%$/ }))?.text).toBe('42%');
    expect(await ui.find({ type: 'Text', text: /resets 3:00 PM/ })).toBe(undefined);
    await ui.press({ key: 'limits' });
    expect((await ui.find({ type: 'Text', text: /^ *resets 3:00 PM/ }))?.text).toContain('in 2h10m');
    // Antigravity is asked only when the person presses refresh.
    expect(ran.some((a) => a.includes('--refresh'))).toBe(false);
    await ui.press({ key: 'limits-refresh' });
    expect(ran.some((a) => a.includes('--refresh'))).toBe(true);
    await ui.press({ key: 'team' });
    expect(ran.at(-1)).toEqual(['th', 'team', 'new']);
    await ui.press({ key: 'board' });
    expect(ran.at(-1)).toEqual(['th', 'board']);
    await ui.input({ key: 'find', text: 'rust', kind: 'change' } as any);
    expect(await ui.find({ key: 'agent-amy' })).toBe(undefined);
    await ui.press({ key: 'agent-bob' });
    expect((await ui.find({ type: 'Text', text: /^hello from bob$/ }))?.text).toBe('hello from bob');
    await ui.input({ key: 'message', text: '--from x; $(id)', kind: 'submit' } as any);
    expect(ran.find((a) => a[2] === 'send')).toEqual(['th', 'msg', 'send', '--type', 'request', '--', 'bob', '--from x; $(id)']);
    expect((await ui.find({ type: 'Text', text: /^You$/ }))?.text).toBe('You');
    await ui.unmount();
});
