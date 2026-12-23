// The agent list inside OpenCode 2 (SMOODEV-4292): `/msg`, or a click on
// "✉ Agents" under the prompt. Pick an agent by what it is doing, then talk to it.
// bus.js handles the mail coming the other way.
import { createSignal, For, onCleanup, Show } from 'solid-js';

import { createBus, th } from './bus.js';

const FOLLOW_MS = 2_000;
const REFRESH_TICKS = 10; // the footer; an open conversation refreshes itself
const HARNESS = { 'claude-code': 'Claude Code', codex: 'Codex', opencode: 'OpenCode' };

export default {
    id: 'smooth-agent',
    setup(ctx) {
        const bus = createBus(ctx);
        const [roster, setRoster] = createSignal({ agents: [], messages: [] });
        const [fresh, setFresh] = createSignal([]); // names that replied since you last looked
        const seen = new Map(); // peer -> newest message looked at
        let isLoaded = false;
        let openWith; // the agent whose conversation is on screen

        const session = () => {
            const route = ctx.ui.router.current();
            return route.type === 'session' ? (ctx.data.session.root(route.sessionID) ?? route.sessionID) : undefined;
        };

        const refresh = async (...flags) => {
            const { out } = await th(['msg', 'agents', '--json', ...flags], { session: session() });
            const next = JSON.parse(out);
            if (!isLoaded) for (const m of next.messages) seen.set(m.peer, m.seq);
            isLoaded = true;
            if (openWith) for (const m of next.messages) if (m.peer === openWith) seen.set(m.peer, m.seq);
            const names = next.messages.filter((m) => !m.is_mine && m.seq > (seen.get(m.peer) ?? 0)).map((m) => m.peer);
            setFresh([...new Set(names)]);
            setRoster(next);
            return next;
        };

        const send = async (to, body) => {
            const { code, err } = await th(['msg', 'send', '--type', 'request', '--', to, body], { session: session() });
            if (code !== 0) ctx.ui.toast.show({ title: 'Not sent', message: err, variant: 'error' });
            await refresh().catch(() => {});
            return code === 0;
        };

        const chat = (name) => {
            openWith = name;
            setFresh(fresh().filter((n) => n !== name));
            const Chat = () => {
                const t = ctx.theme.text;
                const agent = () => roster().agents.find((a) => a.name === name);
                const lines = () =>
                    roster()
                        .messages.filter((m) => m.peer === name)
                        .slice(-30);
                let box;
                const submit = async () => {
                    const text = box.value.trim();
                    if (!text) return;
                    box.value = '';
                    if (!(await send(name, text))) box.value = text;
                };
                const timer = setInterval(() => refresh().catch(() => {}), 2_000);
                onCleanup(() => clearInterval(timer));
                return (
                    <box flexDirection="column" paddingLeft={2} paddingRight={2} paddingBottom={1} gap={1}>
                        <box flexDirection="row" justifyContent="space-between">
                            <text fg={t.base} attributes={1}>
                                {agent()?.title || name}
                            </text>
                            <text fg={t.muted} onMouseUp={() => void list()}>
                                ‹ all agents
                            </text>
                        </box>
                        <text fg={t.muted}>
                            {agent()
                                ? `${agent().is_working ? '● working' : `○ idle ${agent().ago}`} · ${name} · ${agent().place} · ${HARNESS[agent().harness] ?? agent().harness}`
                                : '○ no longer running; it will get this when it is back'}
                        </text>
                        <Show when={agent()?.summary}>
                            <text fg={t.base}>{agent().summary}</text>
                        </Show>
                        <scrollbox height={12} stickyScroll stickyStart="bottom">
                            <Show when={lines().length === 0}>
                                <text fg={t.muted}>No messages yet.</text>
                            </Show>
                            <For each={lines()}>
                                {(m) => (
                                    <box flexDirection="column" paddingBottom={1}>
                                        <text fg={t.muted}>{`${m.is_mine ? 'This session' : name}  ${m.at}`}</text>
                                        <text fg={t.base}>{m.body}</text>
                                    </box>
                                )}
                            </For>
                        </scrollbox>
                        <box border borderStyle="rounded" borderColor="#00a6a6" paddingLeft={1} paddingRight={1}>
                            <input
                                ref={(el) => {
                                    box = el;
                                    setTimeout(() => el.focus(), 1);
                                }}
                                placeholder={`Message ${name}`}
                                onSubmit={submit}
                            />
                        </box>
                        <text fg={t.muted}>enter send · esc close</text>
                    </box>
                );
            };
            ctx.ui.dialog.show(
                () => <Chat />,
                () => {
                    if (openWith === name) openWith = undefined;
                },
            );
            ctx.ui.dialog.set({ size: 'large' });
        };

        const list = async () => {
            const { agents } = await refresh();
            // Written while you read the list; they show next time it opens.
            void refresh('--summarize').catch(() => {});
            if (agents.length === 0) return ctx.ui.toast.show({ message: 'No other agents are running here.' });
            const replied = (a) => fresh().includes(a.name);
            const options = agents
                .toSorted((a, b) => replied(b) - replied(a))
                .map((a) => ({
                    title: a.title || a.name,
                    description: a.title ? `${a.name} · ${a.summary}` : a.summary,
                    // With a search of our own, this is drawn at the end of the row.
                    category: replied(a) ? 'replied' : a.is_working ? 'working' : a.ago,
                    value: a.name,
                }));
            const picked = ctx.ui.dialog.select({
                title: 'Message an agent',
                placeholder: 'Search by what they are doing',
                options,
                // Every word, anywhere: the built-in match only looks at titles.
                search: (query, all) => {
                    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
                    const has = (text) => words.every((w) => text.toLowerCase().includes(w));
                    // Someone called alice comes before someone who mentions alice.
                    const byName = (o) => Number(has(`${o.title} ${o.value}`));
                    return all.filter((o) => has(`${o.title} ${o.description}`)).toSorted((a, b) => byName(b) - byName(a));
                },
            });
            ctx.ui.dialog.set({ size: 'xlarge' });
            const name = await picked;
            if (name) chat(name);
        };

        const open = () =>
            list().catch((e) =>
                ctx.ui.toast.show({ title: 'Agent list unavailable', message: e.code === 'ENOENT' ? 'th is not on your PATH.' : String(e), variant: 'error' }),
            );

        ctx.keymap.layer(() => ({
            mode: 'global',
            commands: [{ id: 'smooth-agent.msg', title: 'Message an agent', group: 'Smooth', palette: true, slash: { name: 'msg' }, run: open }],
        }));
        const removeSlot = ctx.ui.slot({
            append: 'prompt.footer',
            render: () => (
                <text fg={fresh().length ? '#f49f0a' : ctx.theme.text.muted} onMouseUp={() => (fresh().length === 1 ? chat(fresh()[0]) : void open())}>
                    {fresh().length === 0 ? '✉ Agents' : `✉ ${fresh().length === 1 ? fresh()[0] : `${fresh().length} agents`} replied`}
                </text>
            ),
        });
        const stop = ctx.data.listen(({ details }) => {
            // Register before the first command of a new session can ask who it is.
            bus.follow(session());
            void bus.onEvent(details.type, details.data);
        });
        let ticks = 0;
        const tick = setInterval(() => {
            const sid = session();
            if (!sid) return;
            bus.follow(sid);
            if (ticks++ % REFRESH_TICKS === 0) refresh().catch(() => {});
        }, FOLLOW_MS);
        return () => {
            clearInterval(tick);
            stop();
            removeSlot();
            bus.close();
        };
    },
};
