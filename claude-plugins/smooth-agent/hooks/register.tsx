// The agent panel in Claude Code (SMOODEV-4292): `/msg`, or a click on
// "✉ Agents" above the prompt. Needs a Claude Code that loads hooks modules;
// older ones skip this file. Everything shown comes from `th msg agents --json`.
import { atom, read, update } from 'claude-code';
import type { EngineInterface as Engine, Register } from 'claude-code';

import type { Agent, Limits, Message } from '../types';

const PANE = 'smooth-agents';
const agents = atom({ plugin: 'smooth-agent', key: 'agents' } as const, [], { shape: 'agents-4' });
const messages = atom({ plugin: 'smooth-agent', key: 'messages' } as const, [], { shape: 'messages-2' });
// The newest message already shown to the person; -1 until the first load.
const seen = atom({ plugin: 'smooth-agent', key: 'seen' } as const, -1);
// Messages written in this panel, as opposed to by this session's agent.
const mine = atom({ plugin: 'smooth-agent', key: 'mine' } as const, []);
const picked = atom({ plugin: 'smooth-agent', key: 'picked' } as const, '');
const query = atom({ plugin: 'smooth-agent', key: 'query' } as const, '');
const note = atom({ plugin: 'smooth-agent', key: 'note' } as const, '');
const isOpen = atom({ plugin: 'smooth-agent', key: 'isOpen' } as const, false);
const isAll = atom({ plugin: 'smooth-agent', key: 'isAll' } as const, false);
const limits = atom({ plugin: 'smooth-agent', key: 'limits' } as const, [], { shape: 'limits-1' });
const isLimits = atom({ plugin: 'smooth-agent', key: 'isLimits' } as const, false);

// Quiet on failure: an older `th` has no `limits`, and the agents still matter.
async function refreshLimits($: Engine, ...flags: string[]) {
    const env = await $.process.hookEnv();
    const ran = await $.process.run(['th', 'limits', '--json', ...flags], { env }).catch(() => undefined);
    if (ran?.exitCode !== 0) return;
    const rows: Limits[] = JSON.parse(ran.stdout);
    if (JSON.stringify(await read($, limits)) !== JSON.stringify(rows)) await update($, limits, () => rows);
}

async function refresh($: Engine, ...flags: string[]) {
    const env = await $.process.hookEnv();
    const ran = await $.process.run(['th', 'msg', 'agents', '--json', ...flags], { env }).catch((e) => ({ exitCode: 1, stdout: '', stderr: String(e) }));
    if (ran.exitCode !== 0) {
        await update($, note, () => `Could not list agents. This needs a current th (brew upgrade th). ${ran.stderr.trim().split('\n').pop()}`);
        return;
    }
    const data: { agents: Agent[]; messages: Message[] } = JSON.parse(ran.stdout);
    // Write only what changed: every write redraws.
    if (JSON.stringify(await read($, messages)) !== JSON.stringify(data.messages)) await update($, messages, () => data.messages);
    if (JSON.stringify(await read($, agents)) !== JSON.stringify(data.agents)) await update($, agents, () => data.agents);
    const newest = data.messages.at(-1)?.seq ?? 0;
    if ((await read($, seen)) < 0) await update($, seen, () => newest);
}

// Summaries come from Claude Code's own recaps, then the model `th` has routed for
// them, then Haiku for what is left. `th` keeps each one for every list on this
// machine. One agent at a time, and never while the panel is closed.
const RETRY_MS = 300_000;
const lastAsked = new Map<string, number>();
let isAsking = false;

async function summarize($: Engine) {
    if (isAsking) return;
    const now = await $.clock.now();
    const due = (await read($, agents)).find((a) => a.needs_summary && !a.is_quiet && now - (lastAsked.get(a.name) ?? -RETRY_MS) >= RETRY_MS);
    if (!due) return;
    isAsking = true;
    lastAsked.set(due.name, now);
    try {
        const env = await $.process.hookEnv();
        const ask = await $.process.run(['th', 'msg', 'summary', '--', due.name], { env });
        if (ask.exitCode !== 0 || ask.stdout.trim() === '') return;
        const r = await $.model.complete({ model: 'haiku', effort: 'low', maxTokens: 120, prompt: ask.stdout });
        if (r.isAnswered) await $.process.run(['th', 'msg', 'summary', `--set=${r.text.trim()}`, '--', due.name], { env });
    } finally {
        isAsking = false;
    }
}

const OPEN_MS = 4_000;
const CLOSED_TICKS = 5;
const LIMIT_TICKS = 8;
let ticks = 0;

async function tick($: Engine) {
    const open = await read($, isOpen);
    // Closed, only the line above the prompt is showing.
    if (!open && ++ticks % CLOSED_TICKS !== 0) return;
    await refresh($);
    if (open && ++ticks % LIMIT_TICKS === 0) await refreshLimits($);
    if (open) await summarize($);
}

async function pick($: Engine, name: string) {
    const newest = (await read($, messages)).at(-1)?.seq ?? 0;
    await update($, note, () => '');
    await update($, picked, () => name);
    await update($, seen, () => newest);
    // Typing goes straight to the box the new view shows.
    await $.ui.focus({ requestId: PANE, key: name === '' ? 'find' : 'message' }).catch(() => undefined);
}

async function show($: Engine, name: string) {
    await pick($, name);
    await update($, query, () => '');
    await update($, isOpen, () => true);
    await $.ui.open({ id: PANE, title: 'Agents', focus: true, closeOnEscape: true, rows: 22, columns: 64 });
    await refresh($);
    void refreshLimits($);
    // `th` asks its own model first; Haiku then covers what it could not.
    void refresh($, '--summarize');
}

async function send($: Engine, to: string, text: string) {
    if (text.trim() === '') return;
    const env = await $.process.hookEnv();
    // `--` and an argument vector: the text is never read as a flag or by a shell.
    const ran = await $.process.run(['th', 'msg', 'send', '--type', 'request', '--', to, text], { env });
    if (ran.exitCode !== 0) {
        await update($, note, () => ran.stderr.trim());
        return;
    }
    const id = ran.stdout.match(/msg-[0-9a-f]+/)?.[0];
    if (id) await update($, mine, (ids) => [...ids, id].slice(-200));
    await update($, note, () => '');
    await refresh($);
    const newest = (await read($, messages)).at(-1)?.seq ?? 0;
    await update($, seen, () => newest);
}

// These screens are th's own. They open in a pane beside this one where the
// terminal can do that; elsewhere the person runs them themselves.
async function openScreen($: Engine, args: string[], otherwise: string) {
    const env = await $.process.hookEnv();
    const ran = await $.process.run(['th', ...args], { env }).catch((e) => ({ exitCode: 1, stdout: '', stderr: String(e) }));
    await update($, note, () => (ran.exitCode === 0 ? '' : otherwise));
}

const flat = (text: string, max: number) => {
    const one = text.replace(/\s+/g, ' ').trim();
    return one.length > max ? `${one.slice(0, max - 1)}…` : one;
};

export const register: Register = (on) => {
    on('session.start', async ($, e, next) => {
        await $.command.register({ name: 'msg', description: 'Pick a running agent and send it a message' });
        void refresh($);
        $.clock.every(OPEN_MS, () => tick($));
        return next(e);
    });

    on('command.run', { command: 'msg' }, async ($) => {
        await show($, '');
        return { text: 'Agents pane opened.' };
    });

    on('ui.close', { id: PANE }, async ($, e, next) => {
        await update($, isOpen, () => false);
        return next(e);
    });

    on('ui.render', { component: 'AbovePrompt' }, async ($, e, next) => {
        const { Box, Button, Text } = $.ui.resolve(e);
        const running = (await read($, agents)).filter((a) => !a.is_quiet).length;
        const shown = await read($, seen);
        const fresh = shown < 0 ? [] : (await read($, messages)).filter((m) => !m.is_mine && m.seq > shown);
        const latest = fresh.at(-1);
        if (e.props.hasSurvey || (running === 0 && !latest)) return next(e);
        // A chip at the right edge: the conversation above is plain text at the left.
        const room = e.props.bodyColumns - (latest?.peer.length ?? 0) - 24;
        return (
            <Box flexDirection="column">
                {await next(e)}
                <Box justifyContent="flex-end" width={e.props.bodyColumns}>
                    {latest ? (
                        <Button key="open-reply" plain label={`Reply from ${latest.peer}`} onPress={() => show($, latest.peer)}>
                            {room > 10 && <Text dimColor>{`${flat(latest.body, Math.min(room, 70))}  `}</Text>}
                            <Text bold backgroundColor="success" color="inverseText">
                                {` ✉ ${latest.peer} replied${fresh.length > 1 ? ` +${fresh.length - 1}` : ''} `}
                            </Text>
                        </Button>
                    ) : (
                        <Button key="open" plain label="Agents" onPress={() => show($, '')}>
                            <Text backgroundColor="suggestion" color="inverseText">
                                {` ✉ Agents ${running} `}
                            </Text>
                        </Button>
                    )}
                </Box>
            </Box>
        );
    });

    on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e) => {
        const { Box, Button, Input, Text } = $.ui.resolve(e);
        const width = Math.max(24, (e.props.bodyColumns ?? 64) - 4);
        const list = await read($, agents);
        const to = await read($, picked);
        const said = await read($, note);

        if (to !== '') {
            const one = list.find((a) => a.name === to);
            const written = await read($, mine);
            const talk = (await read($, messages)).filter((m) => m.peer === to).slice(-30);
            return (
                <Box flexDirection="column">
                    <Button key="back" plain dimColor label="‹ All agents" onPress={() => pick($, '')} />
                    <Box marginTop={1} flexDirection="column">
                        <Text bold wrap="truncate">
                            {one?.title || to}
                        </Text>
                        <Text dimColor wrap="truncate">
                            <Text color={one?.is_working ? 'success' : 'inactive'}>{one?.is_working ? '● working' : one ? '○ idle' : '○ not running'}</Text>
                            {`  ${to}${one ? ` · ${one.place}` : ''}`}
                        </Text>
                    </Box>
                    {one && one.summary !== '' && (
                        <Box marginTop={1}>
                            <Text italic>{one.summary}</Text>
                        </Box>
                    )}
                    <Box overflowY="scroll" flexDirection="column" marginTop={1}>
                        {talk.length === 0 && <Text dimColor>No messages yet. Say hello below.</Text>}
                        {talk.map((m) => (
                            <Box flexDirection="column" marginBottom={1}>
                                <Text>
                                    <Text bold color={m.is_mine ? 'suggestion' : 'success'}>
                                        {!m.is_mine ? m.peer : written.includes(m.id) ? 'You' : 'This session'}
                                    </Text>
                                    <Text dimColor> {m.at}</Text>
                                </Text>
                                <Text>{m.body}</Text>
                            </Box>
                        ))}
                    </Box>
                    {said !== '' && <Text color="error">{said}</Text>}
                    <Box borderStyle="round" borderColor="suggestion" paddingX={1}>
                        <Input key="message" autoFocus rows={2} placeholder={`Message ${to}`} submitLabel="send" onSubmit={(text) => send($, to, text)} />
                    </Box>
                </Box>
            );
        }

        const plans = await read($, limits);
        const isFull = await read($, isLimits);
        const shade = (used: number) => (used >= 90 ? 'error' : used >= 70 ? 'warning' : 'success');
        const usage = (
            <Box flexDirection="column" marginTop={1}>
                <Box justifyContent="space-between" width={width}>
                    <Button key="limits" plain bold label={`${isFull ? '▾' : '▸'} Limits`} onPress={() => update($, isLimits, (v) => !v)} />
                    {isFull && <Button key="limits-refresh" plain dimColor label="refresh" onPress={() => refreshLimits($, '--refresh')} />}
                </Box>
                {plans.map((p) => (
                    <Box key={`limits-${p.harness}`} flexDirection="column">
                        {!isFull && p.windows.length > 0 && (
                            <Text wrap="truncate">
                                {p.label}
                                {p.windows.map((w) => (
                                    <Text>
                                        <Text dimColor>{` · ${w.group === '' ? '' : `${w.group} `}${w.name} `}</Text>
                                        <Text color={shade(w.used_percent)}>{`${w.used_percent}%`}</Text>
                                    </Text>
                                ))}
                            </Text>
                        )}
                        {isFull && (
                            <Text wrap="truncate">
                                <Text bold>{p.label}</Text>
                                <Text dimColor>{p.note === '' ? `  ${p.ago}` : `  ${p.note}`}</Text>
                            </Text>
                        )}
                        {isFull &&
                            p.windows.map((w) => (
                                <Text wrap="truncate">
                                    {`  ${w.group === '' ? '' : `${w.group} `}${w.name} `}
                                    <Text color={shade(w.used_percent)}>{`${w.used_percent}%`}</Text>
                                    <Text dimColor>{`  ${w.resets}`}</Text>
                                </Text>
                            ))}
                    </Box>
                ))}
            </Box>
        );

        const typed = await read($, query);
        const words = typed.toLowerCase().split(/\s+/).filter(Boolean);
        const hits = list.filter((a) => words.every((w) => `${a.title} ${a.name} ${a.place} ${a.harness} ${a.summary}`.toLowerCase().includes(w)));
        const all = (await read($, isAll)) || words.length > 0;
        const quiet = hits.filter((a) => a.is_quiet).length;
        // Someone called alice comes before someone who mentions alice.
        const isNamed = (a: Agent) => words.every((w) => `${a.title} ${a.name}`.toLowerCase().includes(w));
        const rows = (all ? hits : hits.filter((a) => !a.is_quiet)).toSorted((a, b) => Number(isNamed(b)) - Number(isNamed(a)));
        return (
            <Box flexDirection="column">
                <Box borderStyle="round" borderColor="inactive" paddingX={1}>
                    <Input
                        key="find"
                        autoFocus
                        placeholder="Search agents"
                        submitLabel="open first"
                        onInput={(text) => update($, query, () => text)}
                        onSubmit={() => rows[0] && pick($, rows[0].name)}
                    />
                </Box>
                {said !== '' && <Text color="error">{said}</Text>}
                <Box overflowY="scroll" flexDirection="column">
                    {rows.length === 0 && <Text dimColor>{words.length > 0 ? `Nobody matches “${typed}”.` : 'No other agents are active.'}</Text>}
                    {rows.map((a) => (
                        <Button key={`agent-${a.name}`} label={`${a.title || a.name}, ${a.name}`} onPress={() => pick($, a.name)}>
                            <Box key={`row-${a.name}`} flexDirection="column" marginBottom={1}>
                                <Box justifyContent="space-between" width={width}>
                                    <Text bold wrap="truncate">
                                        <Text color={a.is_working ? 'success' : 'inactive'}>{a.is_working ? '● ' : '○ '}</Text>
                                        <Text hover={{ color: 'suggestion' }}>{flat(a.title || a.name, width - 8)}</Text>
                                    </Text>
                                    <Text dimColor>{a.is_working ? '' : a.ago}</Text>
                                </Box>
                                <Text dimColor wrap="truncate">
                                    {flat(
                                        `${a.title ? `${a.name} · ` : ''}${a.place}${a.harness && a.harness !== 'claude-code' ? ` · ${a.harness}` : ''}`,
                                        width,
                                    )}
                                </Text>
                                {a.summary !== '' && <Text>{flat(a.summary, (width - 2) * 2)}</Text>}
                            </Box>
                        </Button>
                    ))}
                </Box>
                {plans.length > 0 && usage}
                <Button
                    key="board"
                    plain
                    color="suggestion"
                    label="◈ Projects and tasks"
                    onPress={() => openScreen($, ['board'], 'To see the board, run `th board` in a terminal.')}
                />
                <Button
                    key="team"
                    plain
                    color="suggestion"
                    label="✦ Start a team"
                    onPress={() => openScreen($, ['team', 'new'], 'To start a team, run `th team` in a terminal.')}
                />
                {!all && quiet > 0 && (
                    <Button key="all" plain dimColor label={`+ ${quiet} quiet for over a day`} onPress={() => update($, isAll, () => true)} />
                )}
            </Box>
        );
    });
};
