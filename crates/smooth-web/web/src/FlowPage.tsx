// The SmoothFlow page. Left: what needs you, projects, agents on their own.
// Right: one of them, as a chat or as its agents' terminals.

import { Fragment, lazy, Suspense, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';
import Markdown from 'react-markdown';
import remarkGfm from 'remark-gfm';

import {
    alone,
    asks,
    frameFrom,
    GLYPH,
    harness,
    hashOf,
    isDone,
    jobOf,
    placeFrom,
    plural,
    projects,
    runsOn,
    references,
    short,
    stateOf,
    tasksDone,
    timeline,
    type Card,
    type Job,
    type Overview,
    type Place,
    type Project,
    type State,
    type Story,
    type Team,
    type Teams,
    type Who,
} from './flow';
import { PlaceFields, TeamFields, Templates, TeamTab } from './FlowTeam';
import { board, usePolled, useTeams } from './useBoard';

const FlowTerminal = lazy(() => import('./FlowTerminal'));

/** The Mac app shows one page, or the panel beside a terminal of its own. */
const FRAME = frameFrom(window.location.search);

type Act = (path: string, body: unknown) => Promise<boolean>;

const Glyph = ({ is }: { is: State }) => (
    <span className={`glyph ${is}`} aria-hidden>
        {GLYPH[is]}
    </span>
);

const Bar = ({ done, total }: { done: number; total: number }) => (
    <span className="bar" aria-hidden>
        <i style={{ width: `${total ? (100 * done) / total : 0}%` }} />
    </span>
);

const Text = ({ children }: { children: string }) => (
    <div className="text">
        <Markdown remarkPlugins={[remarkGfm]}>{children}</Markdown>
    </div>
);

/** Enter sends, Shift+Enter makes a line. Not while an input method is composing. */
const isSend = (e: KeyboardEvent) => e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing;

export default function FlowPage() {
    const [place, setPlace] = useState<Place>(() => placeFrom(window.location.hash));
    const [notice, setNotice] = useState<{ text: string; isBad: boolean } | null>(null);
    const { data, error, reload } = usePolled<Overview>('');

    useEffect(() => {
        const onHash = () => setPlace(placeFrom(window.location.hash));
        window.addEventListener('hashchange', onHash);
        return () => window.removeEventListener('hashchange', onHash);
    }, []);
    const go = (to: Place) => {
        window.location.hash = hashOf(to);
        setPlace(to);
    };
    useEffect(() => {
        if (!notice || notice.isBad) return;
        const t = setTimeout(() => setNotice(null), 5000);
        return () => clearTimeout(t);
    }, [notice]);

    const act: Act = async (path, body) => {
        try {
            const { note } = await board<{ note?: string }>(path, body);
            setNotice(note ? { text: note, isBad: false } : null);
            reload();
            return true;
        } catch (e) {
            setNotice({ text: (e as Error).message, isBad: true });
            return false;
        }
    };

    const waiting = useMemo(() => (data ? asks(data) : []), [data]);
    const all = useMemo(() => (data ? projects(data) : []), [data]);
    useEffect(() => {
        document.title = waiting.length ? `(${waiting.length}) SmoothFlow` : 'SmoothFlow';
    }, [waiting.length]);

    let page: ReactNode;
    if (!data) page = <div className="page">{error ? <h1>{error}</h1> : <p className="m">Reading your projects…</p>}</div>;
    else if (place.at === 'new') page = <NewProject overview={data} act={act} go={go} />;
    else if (place.at === 'card') {
        const project = all.find((p) => p.repo.root === place.root && p.card.id === place.id);
        page = project ? (
            <ProjectPage key={place.id} project={project} overview={data} waiting={waiting} act={act} />
        ) : (
            <Gone what="This project finished more than a week ago, or is gone." go={go} />
        );
    } else if (place.at === 'agent') {
        const who = data.agents.find((a) => a.name === place.name);
        page = who ? <AgentPage key={who.name} who={who} overview={data} act={act} /> : <Gone what={`${place.name} isn't running.`} go={go} />;
    } else page = <Home waiting={waiting} all={all} act={act} go={go} />;

    return (
        <div className={`flow ${FRAME}`}>
            {FRAME === 'whole' && <Side overview={data} waiting={waiting} all={all} place={place} go={go} />}
            <main>
                {data && error && (
                    <p className="notice bad" role="status">
                        {error}
                    </p>
                )}
                {notice && (
                    <p className={`notice ${notice.isBad ? 'bad' : ''}`} role="status">
                        {notice.text}
                        <button aria-label="Close this message" onClick={() => setNotice(null)}>
                            ✕
                        </button>
                    </p>
                )}
                {page}
            </main>
        </div>
    );
}

const Gone = ({ what, go }: { what: string; go: (p: Place) => void }) => (
    <div className="page">
        <h1>{what}</h1>
        <p>
            <button className="alt" onClick={() => go({ at: 'home' })}>
                Back to all projects
            </button>
        </p>
    </div>
);

function Side(props: { overview: Overview | null; waiting: Job[]; all: Project[]; place: Place; go: (p: Place) => void }) {
    const { overview, waiting, all, place, go } = props;
    const [isAll, setAll] = useState(false);
    const isAt = (id: string) => (place.at === 'card' && place.id === id) || (place.at === 'agent' && place.name === id);
    /** The open project shows who is on it, so each of them is one click away. */
    const isOpen = (p: Project) => isAt(p.card.id) || (place.at === 'agent' && p.crew.some((w) => w.name === place.name));
    const busy = all.filter((p) => p.crew.length || isDone(p.card));
    const shown = isAll ? all : busy.length ? busy : all.slice(0, 6);
    return (
        <nav aria-label="Projects">
            <button aria-current={place.at === 'home'} onClick={() => go({ at: 'home' })}>
                <span className={`glyph ${waiting.length ? 'ask' : 'wait'}`} aria-hidden>
                    ◆
                </span>
                <span className="t">Needs you</span>
                {waiting.length > 0 && <span className="n">{waiting.length}</span>}
            </button>
            <h3>Projects</h3>
            {shown.map((p) => (
                <Fragment key={p.card.id}>
                    <button aria-current={isAt(p.card.id)} onClick={() => go({ at: 'card', root: p.repo.root, id: p.card.id })}>
                        <Glyph is={p.crew.some((w) => w.needs_you) ? 'ask' : isDone(p.card) ? 'done' : p.crew.some((w) => w.is_working) ? 'on' : 'wait'} />
                        <span className="t" title={p.card.title}>
                            {short(p.card.title)}
                        </span>
                        {p.card.total > 0 && (
                            <>
                                <small>
                                    {p.card.done}/{p.card.total}
                                </small>
                                <Bar {...p.card} />
                            </>
                        )}
                    </button>
                    {isOpen(p) && p.crew.map((w) => <Agent key={w.name} who={w} isLead={w.name === p.card.who?.name} isAt={isAt(w.name)} go={go} />)}
                </Fragment>
            ))}
            {all.length > shown.length && (
                <button className="m" onClick={() => setAll(true)}>
                    <span />
                    {all.length - shown.length} more, nobody on them
                </button>
            )}
            {overview && (
                <button className="m" aria-current={place.at === 'new'} onClick={() => go({ at: 'new' })}>
                    <span aria-hidden>+</span>
                    <span>New project</span>
                </button>
            )}
            {overview && alone(overview).length > 0 && <h3>On their own</h3>}
            {overview && alone(overview).map((w) => <Agent key={w.name} who={w} isAt={isAt(w.name)} go={go} />)}
        </nav>
    );
}

function Agent({ who, isLead, isAt, go }: { who: Who; isLead?: boolean; isAt: boolean; go: (p: Place) => void }) {
    return (
        <button className={isLead === undefined ? '' : 'sub'} aria-current={isAt} onClick={() => go({ at: 'agent', name: who.name })}>
            <Glyph is={stateOf(who)} />
            <span className="t">{who.name}</span>
            <small>{isLead ? 'leads' : who.ago}</small>
        </button>
    );
}

function Home(props: { waiting: Job[]; all: Project[]; act: Act; go: (p: Place) => void }) {
    const { waiting, all, go } = props;
    const open = all.filter((p) => !isDone(p.card));
    const finished = all.filter((p) => isDone(p.card));
    const busy = open.filter((p) => p.crew.length);
    const shown = busy.length ? busy : open.slice(0, 6);
    return (
        <div className="page">
            <h1>{waiting.length ? `${plural(waiting.length, 'question')} ${waiting.length === 1 ? 'needs' : 'need'} you` : 'Nothing needs you'}</h1>
            <p className="m">{waiting.length ? 'Everything else is running on its own.' : 'When an agent has a question, it shows up here.'}</p>
            {waiting.map((a) => (
                <Question key={a.who.name} ask={a} act={props.act} go={go} />
            ))}
            <h2>{busy.length ? 'Projects in progress' : 'Projects'}</h2>
            {all.length === 0 && <p className="m">A project is a goal that agents plan, split up and work on together.</p>}
            <div className="grid">
                {shown.map((p) => (
                    <button className="card" key={p.card.id} onClick={() => go({ at: 'card', root: p.repo.root, id: p.card.id })}>
                        <h2>{short(p.card.title)}</h2>
                        {p.card.total > 0 && <Bar {...p.card} />}
                        <small>
                            {tasksDone(p.card)} · {p.repo.project}
                        </small>
                        <small>{p.crew.length ? p.crew.map((w) => `${w.name} on ${harness(w.harness)}`).join(', ') : 'Nobody is on it'}</small>
                    </button>
                ))}
                <button className="card new" onClick={() => go({ at: 'new' })}>
                    <h2>+ New project</h2>
                    <small>Say what you want. An agent plans it and gets going.</small>
                </button>
            </div>
            {finished.length > 0 && (
                <>
                    <h2>Finished this week</h2>
                    <div className="grid">
                        {finished.map((p) => (
                            <button className="card" key={p.card.id} onClick={() => go({ at: 'card', root: p.repo.root, id: p.card.id })}>
                                <h2>
                                    <Glyph is="done" /> {short(p.card.title)}
                                </h2>
                                <small>
                                    {p.card.ago} ago · {p.repo.project}
                                </small>
                            </button>
                        ))}
                    </div>
                </>
            )}
        </div>
    );
}

/** What an agent asks, and a place to answer it. */
function Question({ ask, act, go }: { ask: Job; act: Act; go?: (p: Place) => void }) {
    const { who, repo, card, project } = ask;
    const [said, setSaid] = useState('');
    const [isBusy, setBusy] = useState(false);
    const about = project ?? card;
    const open = () => go?.(project && repo ? { at: 'card', root: repo.root, id: project.id } : { at: 'agent', name: who.name });
    const answer = async () => {
        if (!said.trim() || isBusy) return;
        setBusy(true);
        if (await act('/send', { root: repo?.root, to: who.name, body: said.trim(), about: about?.id })) setSaid('');
        setBusy(false);
    };
    return (
        <section className="q">
            <small>
                <Glyph is="ask" /> {go && about ? `${short(about.title)} · ` : ''}
                {who.name} asks
            </small>
            {who.question ? (
                <>
                    <Text>{who.question}</Text>
                    <div className="row">
                        <textarea
                            rows={1}
                            aria-label={`Your answer to ${who.name}`}
                            placeholder="Your answer"
                            value={said}
                            onChange={(e) => setSaid(e.target.value)}
                            onKeyDown={(e) => {
                                if (!isSend(e)) return;
                                e.preventDefault();
                                void answer();
                            }}
                        />
                        <button className="go" disabled={!said.trim() || isBusy} onClick={() => void answer()}>
                            Answer
                        </button>
                        {go && (
                            <button className="m" onClick={open}>
                                Open
                            </button>
                        )}
                    </div>
                </>
            ) : (
                <>
                    <p>It wants your permission to do something. Its terminal shows what.</p>
                    {go && (
                        <button className="go" onClick={open}>
                            Open {who.name}
                        </button>
                    )}
                </>
            )}
        </section>
    );
}

function Terminals({ crew }: { crew: Who[] }) {
    const shown = crew.filter((w) => w.has_terminal);
    const [only, setOnly] = useState('');
    const list = shown.some((w) => w.name === only) ? shown.filter((w) => w.name === only) : shown;
    const hidden = crew.filter((w) => !w.has_terminal);
    return (
        <div className="terms-page">
            {hidden.length > 0 && (
                <p className="m terms-note">
                    {hidden.map((w) => w.name).join(', ')} {hidden.length === 1 ? 'runs in a window of its own' : 'run in windows of their own'}, so there is no
                    terminal to show here.
                </p>
            )}
            <div className="terms">
                {list.map((w) => (
                    <section className={`term ${w.needs_you ? 'asks' : ''}`} key={w.name} aria-label={`Terminal of ${w.name}`}>
                        <header>
                            <Glyph is={stateOf(w)} />
                            <b>{w.name}</b>
                            <small>{harness(w.harness)}</small>
                            {shown.length > 1 && <button onClick={() => setOnly(only ? '' : w.name)}>{only ? 'Show all' : 'Only this'}</button>}
                        </header>
                        <Suspense fallback={<div className="term-body" />}>
                            <FlowTerminal agent={w.name} />
                        </Suspense>
                    </section>
                ))}
            </div>
        </div>
    );
}

type View = 'Chat' | 'Terminals';

function Views({ view, set, count }: { view: View; set: (v: View) => void; count: number }) {
    return (
        <div className="seg">
            {(['Chat', 'Terminals'] as const).map((v) => (
                <button key={v} aria-pressed={v === view} onClick={() => set(v)}>
                    {v}
                    {v === 'Terminals' && ` ${count}`}
                </button>
            ))}
        </div>
    );
}

/** What was said and what happened. Follows the end unless the person scrolled up. */
function Log({ story, children }: { story: Story | null; children?: ReactNode }) {
    const box = useRef<HTMLDivElement>(null);
    const atEnd = useRef(true);
    const lines = useMemo(() => (story ? timeline(story) : []), [story]);
    useLayoutEffect(() => {
        const b = box.current;
        if (b && atEnd.current) b.scrollTop = b.scrollHeight;
    });
    return (
        <div
            className="log"
            ref={box}
            onScroll={(e) => {
                const b = e.currentTarget;
                atEnd.current = b.scrollHeight - b.scrollTop - b.clientHeight < 40;
            }}
        >
            {story === null && <p className="m">Reading…</p>}
            {story?.about.trim() && (
                <div className="msg">
                    <Text>{story.about}</Text>
                </div>
            )}
            {lines.map((l) =>
                l.kind === 'event' ? (
                    <div className="ev" key={l.key}>
                        <small>{l.at}</small>
                        <Text>{l.text}</Text>
                    </div>
                ) : (
                    <div className={`msg ${l.isMine ? 'me' : ''}`} key={l.key}>
                        <small>
                            {l.isMine ? `to ${l.by}` : l.by} · {l.at}
                        </small>
                        <Text>{l.text}</Text>
                    </div>
                ),
            )}
            {children}
        </div>
    );
}

/** The box to write in. With nobody running it starts an agent instead. */
function Composer(props: {
    crew: Who[];
    harnesses: string[];
    start?: string;
    send: (to: string, body: string) => Promise<boolean>;
    /** The leader chosen for this project, offered first. */
    own?: string;
    begin?: (said: string, on?: string) => Promise<boolean>;
}) {
    const { crew, harnesses, own } = props;
    const [said, setSaid] = useState('');
    const [to, setTo] = useState('');
    const [picked, setOn] = useState<string | null>(null);
    const on = picked ?? (own ? '' : (harnesses[0] ?? ''));
    const [isBusy, setBusy] = useState(false);
    const target = crew.find((w) => w.name === to) ?? crew[0];
    const isStart = !target && !!props.begin;
    const go = async () => {
        const text = said.trim();
        if (!text || isBusy || (!target && !isStart)) return;
        setBusy(true);
        if (await (target ? props.send(target.name, text) : props.begin!(text, on || undefined))) setSaid('');
        setBusy(false);
    };
    const hint = target ? `Message ${target.name}` : (props.start ?? 'What should it do?');
    return (
        <div className="box">
            <textarea
                rows={2}
                aria-label={hint}
                placeholder={hint}
                value={said}
                onChange={(e) => setSaid(e.target.value)}
                onKeyDown={(e) => {
                    if (!isSend(e)) return;
                    e.preventDefault();
                    void go();
                }}
            />
            <div className="row">
                {crew.length > 1 && (
                    <label className="m">
                        To{' '}
                        <select value={target?.name} onChange={(e) => setTo(e.target.value)}>
                            {crew.map((w) => (
                                <option key={w.name}>{w.name}</option>
                            ))}
                        </select>
                    </label>
                )}
                {isStart && (
                    <label className="m">
                        On{' '}
                        <select value={on} onChange={(e) => setOn(e.target.value)}>
                            {own && <option value="">{own}</option>}
                            {harnesses.map((h) => (
                                <option key={h} value={h}>
                                    {harness(h)}
                                </option>
                            ))}
                        </select>
                    </label>
                )}
                <button className="go end" disabled={!said.trim() || isBusy} onClick={() => void go()}>
                    {isBusy ? (isStart ? 'Starting…' : 'Sending…') : isStart ? 'Start an agent' : 'Send'}
                </button>
            </div>
        </div>
    );
}

/** What a project is called. A click changes it. */
function Name({ card, rename }: { card: Card; rename: (name: string) => Promise<boolean> }) {
    const [typed, setTyped] = useState<string | null>(null);
    const name = short(card.title);
    if (typed === null)
        return (
            <h1>
                <button className="name" title="Rename" onClick={() => setTyped(name)}>
                    {name}
                </button>
            </h1>
        );
    const save = async () => {
        if (!typed.trim() || typed.trim() === name || (await rename(typed.trim()))) setTyped(null);
    };
    return (
        <input
            className="name"
            aria-label="Name of the project"
            autoFocus
            value={typed}
            onFocus={(e) => e.target.select()}
            onChange={(e) => setTyped(e.target.value)}
            onKeyDown={(e) => {
                if (isSend(e)) void save();
                if (e.key === 'Escape') setTyped(null);
            }}
            onBlur={() => setTyped(null)}
        />
    );
}

function ProjectPage({ project, overview, waiting, act }: { project: Project; overview: Overview; waiting: Job[]; act: Act }) {
    const { repo, card, crew } = project;
    const [view, setView] = useState<View>('Chat');
    const q = new URLSearchParams({ root: repo.root, id: card.id });
    const { data: story, reload } = usePolled<Story>(`/card?${q}`);
    const mine = waiting.filter((a) => a.project?.id === card.id);
    const tell: Act = async (path, body) => {
        const isDone = await act(path, body);
        reload();
        return isDone;
    };
    const lead = crew.find((w) => w.name === card.who?.name);
    return (
        <>
            <div className="head">
                <div>
                    <Name card={card} rename={(name) => tell('/rename', { root: repo.root, id: card.id, name })} />
                    <small>
                        {references(card)} · {repo.project} · {tasksDone(card)}
                        {isDone(card) ? ' · finished' : lead ? ` · led by ${lead.name}` : ' · nobody is on it'}
                    </small>
                </div>
                {FRAME !== 'beside' && <Views view={view} set={setView} count={crew.filter((w) => w.has_terminal).length} />}
            </div>
            {view === 'Terminals' ? (
                crew.length ? (
                    <Terminals crew={crew} />
                ) : (
                    <p className="page m">No agent is running on this project.</p>
                )
            ) : (
                <Panel isBeside={FRAME === 'beside'} tabs={asideOf({ project, story, harnesses: overview.harnesses, lead: lead?.name, act: tell })}>
                    <section className="chat">
                        <Log story={story}>
                            {mine.map((a) => (
                                <Question
                                    key={a.who.name}
                                    ask={a}
                                    act={tell}
                                    go={a.who.question || FRAME === 'beside' ? undefined : () => setView('Terminals')}
                                />
                            ))}
                        </Log>
                        <Composer
                            crew={crew}
                            harnesses={overview.harnesses}
                            start="Tell a new leader how to go on"
                            own={story?.team ? runsOn(story.team.lead) : undefined}
                            send={(to, body) => tell('/send', { root: repo.root, to, body, about: card.id })}
                            begin={(said, on) => tell('/start', { root: repo.root, id: card.id, said, on })}
                        />
                    </section>
                </Panel>
            )}
        </>
    );
}

const ALONE: Team = { lead: { role: 'lead', on: 'claude', model: null, effort: null, job: '' }, helpers: [] };

/**
 * The chat with a panel of tabs next to it. Beside a terminal there is room for
 * one column, so the chat becomes the first tab.
 */
function Panel({ tabs, isBeside, children }: { tabs: Record<string, ReactNode>; isBeside: boolean; children: ReactNode }) {
    const all: Record<string, ReactNode> = isBeside ? { Chat: children, ...tabs } : tabs;
    const [picked, setTab] = useState('');
    const tab = picked in all ? picked : Object.keys(all)[0];
    const aside = (
        <aside className={isBeside ? 'only with' : ''}>
            <div className="seg">
                {Object.keys(all).map((t) => (
                    <button key={t} aria-pressed={t === tab} onClick={() => setTab(t)}>
                        {t}
                    </button>
                ))}
            </div>
            <div className="tab">{all[tab]}</div>
        </aside>
    );
    if (isBeside) return aside;
    return (
        <div className="proj">
            {children}
            {aside}
        </div>
    );
}

interface Inside {
    project: Project;
    story: Story | null;
    harnesses: string[];
    lead?: string;
    act: Act;
}

const asideOf = (p: Inside): Record<string, ReactNode> => ({
    Tasks: <Tasks {...p} />,
    Team: <TeamPane {...p} />,
    Docs: <Docs story={p.story} />,
    Changes: <Changes story={p.story} />,
});

/** An agent's name, one click from the agent itself. */
const Link = ({ who }: { who: Who }) => <a href={hashOf({ at: 'agent', name: who.name })}>{who.name}</a>;

function Tasks({ project, story, harnesses, act }: Inside) {
    const { repo } = project;
    const [starting, setStarting] = useState('');
    const tasks = (story?.tasks ?? []).map((t) => {
        const card = repo.cards.find((c) => c.id === t.id);
        const who = card?.who?.is_live ? card.who : null;
        const state: State = t.is_done ? 'done' : stateOf(who);
        return { ...t, card, who, state };
    });
    const order: State[] = ['ask', 'on', 'wait', 'done'];
    tasks.sort((a, b) => order.indexOf(a.state) - order.indexOf(b.state));
    if (!tasks.length) return <p className="m none">No tasks yet. The agent that leads the project makes them.</p>;
    return tasks.map((t) => (
        <div className={`task ${t.state}`} key={t.id}>
            <Glyph is={t.state} />
            <span className="t" title={`${t.title} · ${t.id}`}>
                {short(t.title)}
            </span>
            <small>
                {t.is_done ? (
                    'Done'
                ) : t.who ? (
                    <>
                        <Link who={t.who} /> on {harness(t.who.harness)}
                        {(t.who.needs_you || t.who.summary) && ` · ${t.who.needs_you ? 'waiting for you' : t.who.summary}`}
                    </>
                ) : t.card?.waits_for.length ? (
                    'Waits for another task'
                ) : (
                    'Nobody is on it'
                )}
            </small>
            {t.state === 'wait' && t.card && !t.card.waits_for.length && starting !== t.id && (
                <button className="alt" onClick={() => setStarting(t.id)}>
                    Put an agent on it
                </button>
            )}
            {starting === t.id && t.state === 'wait' && (
                <Composer
                    crew={[]}
                    harnesses={harnesses}
                    start="Anything it should know? Or just: go"
                    send={async () => false}
                    begin={(said, on) => act('/start', { root: repo.root, id: t.id, said, on })}
                />
            )}
        </div>
    ));
}

function TeamPane({ project, story, lead, act }: Inside) {
    const { repo, card } = project;
    const { teams, error, reload } = useTeams(repo.root);
    if (!story || !teams) return <p className="m none">{error || 'Asking which models there are…'}</p>;
    return (
        <TeamTab
            root={repo.root}
            team={story.team ?? ALONE}
            teams={teams}
            seats={story.seats}
            lead={lead}
            save={(team) => act('/team', { root: repo.root, id: card.id, team })}
            keep={async (name, team) => {
                const isDone = await act('/template', { root: repo.root, name, team });
                if (isDone) reload();
                return isDone;
            }}
        />
    );
}

function Docs({ story }: { story: Story | null }) {
    if (!story?.docs.length) return <p className="m none">Plans and notes the agents share show up here.</p>;
    return story.docs.map((d) => (
        <details className="doc" key={d.name} open={story.docs.length === 1}>
            <summary>
                <b>{d.name}</b> <small>{d.by}</small>
            </summary>
            <Text>{d.content}</Text>
        </details>
    ));
}

function Changes({ story }: { story: Story | null }) {
    if (!story?.changes.length) return <p className="m none">Files changed on the branch for this work show up here.</p>;
    return story.changes.map((c) => (
        <div className="doc" key={c.branch}>
            <b className="path">{c.branch}</b>
            {c.files.map((f) => (
                <div className="file" key={f.path}>
                    <span className="path">{f.path}</span>
                    <span className="add">+{f.added}</span>
                    <span className="del">−{f.removed}</span>
                </div>
            ))}
        </div>
    ));
}

/** Is there room for a terminal and the chat next to each other? */
function useWide(): boolean {
    const [is, set] = useState(() => matchMedia('(min-width: 1100px)').matches);
    useEffect(() => {
        const m = matchMedia('(min-width: 1100px)');
        const on = () => set(m.matches);
        m.addEventListener('change', on);
        return () => m.removeEventListener('change', on);
    }, []);
    return is;
}

function AgentPage({ who, overview, act }: { who: Who; overview: Overview; act: Act }) {
    const [view, setView] = useState<View>('Chat');
    const isWide = useWide() && FRAME === 'whole' && who.has_terminal;
    const job = jobOf(overview, who);
    const { card, project } = job;
    // Messages are not kept by repo, so any of them can answer.
    const root = job.repo?.root ?? overview.repos[0]?.root;
    const read = (id: string) => `/card?${new URLSearchParams({ root: root!, id })}`;
    const { data: story, reload } = usePolled<Story>(root ? read(who.name) : null);
    const about = card ?? project;
    const { data: work, reload: reloadWork } = usePolled<Story>(root && about ? read(about.id) : null);
    const tell: Act = async (path, body) => {
        const isDone = await act(path, { ...(body as object), root });
        reload();
        reloadWork();
        return isDone;
    };
    const full = project && job.repo ? projects(overview).find((p) => p.card.id === project.id) : undefined;
    const isLead = !!full && card?.id === project?.id;
    const panel = (isBeside: boolean) => (
        <Panel
            isBeside={isBeside}
            tabs={{
                ...(isLead
                    ? { Tasks: <Tasks project={full} story={work} harnesses={overview.harnesses} act={tell} /> }
                    : { Task: card ? <Task title={card.title} story={work} /> : <p className="m none">It has no task on the board right now.</p> }),
                Docs: <Docs story={work} />,
                Changes: <Changes story={work} />,
            }}
        >
            <section className="chat">
                <Log story={story}>
                    {who.summary && <p className="m">{who.summary}</p>}
                    {who.needs_you && (
                        <Question
                            ask={job}
                            act={tell}
                            go={who.question || !who.has_terminal || isWide || FRAME === 'beside' ? undefined : () => setView('Terminals')}
                        />
                    )}
                </Log>
                <Composer crew={[who]} harnesses={[]} send={(to, body) => tell('/send', { to, body, about: card?.id })} />
            </section>
        </Panel>
    );
    return (
        <>
            <div className="head">
                <div>
                    <h1>{who.name}</h1>
                    <small>
                        {harness(who.harness)} · {who.is_working ? 'working' : `quiet for ${who.ago}`}
                        {project && job.repo && (
                            <>
                                {isLead ? ' · leads ' : ' · on '}
                                <a href={hashOf({ at: 'card', root: job.repo.root, id: project.id })}>{short(project.title)}</a>
                            </>
                        )}
                    </small>
                </div>
                {who.has_terminal && !isWide && FRAME === 'whole' && <Views view={view} set={setView} count={1} />}
            </div>
            {isWide ? (
                <div className="proj wide">
                    <Terminals crew={[who]} />
                    {panel(true)}
                </div>
            ) : view === 'Terminals' ? (
                <Terminals crew={[who]} />
            ) : (
                panel(FRAME === 'beside')
            )}
        </>
    );
}

/** One agent's task: what it is, and what has happened on it. */
function Task({ title, story }: { title: string; story: Story | null }) {
    return (
        <div className="one-task">
            <h2>{short(title)}</h2>
            <Log story={story && { ...story, messages: [] }} />
        </div>
    );
}

function NewProject({ overview, act, go }: { overview: Overview; act: Act; go: (p: Place) => void }) {
    const [title, setTitle] = useState('');
    const [place, setPlace] = useState(() => ({
        dir: localStorage.getItem('flow.folder') ?? projects(overview)[0]?.repo.root ?? overview.repos[0]?.root ?? '',
        trust: false,
    }));
    const [made, setMade] = useState<{ id: string; root: string } | null>(null);
    const { teams, error: noTeams } = useTeams(overview.repos[0]?.root ?? '');
    const [chosen, setTeam] = useState<Team | null>(null);
    const team = chosen ?? teams?.templates.find((t) => !t.is_mine && !t.missing.length)?.team ?? ALONE;
    const [goal, setGoal] = useState('');
    const [isBusy, setBusy] = useState(false);
    const [error, setError] = useState('');
    const start = async () => {
        setBusy(true);
        setError('');
        try {
            // Trying again after a failed start must not make a second project,
            // and the team may be what has to change.
            const dir = place.dir.trim();
            const theirs = { ...team, dir, trust: place.trust };
            if (made && !(await act('/team', { ...made, team: theirs }))) return setBusy(false);
            const p = made ?? (await board<{ id: string; root: string }>('/create', { root: dir, title: title.trim(), about: goal.trim(), team: theirs }));
            setMade(p);
            localStorage.setItem('flow.folder', dir);
            if (await act('/start', { ...p, said: goal.trim() })) go({ at: 'card', ...p });
        } catch (e) {
            setError((e as Error).message);
        }
        setBusy(false);
    };
    return (
        <form
            className="page new-project"
            onSubmit={(e) => {
                e.preventDefault();
                void start();
            }}
        >
            <h1>New project</h1>
            <p className="m">An agent plans it, splits it into tasks, gets others to help, and asks you when it needs a decision.</p>
            <label>
                Project name
                {/* Password managers take a "Name" for the person's own. */}
                <input
                    autoFocus
                    required
                    name="project-title"
                    autoComplete="off"
                    data-1p-ignore
                    data-lpignore="true"
                    data-bwignore
                    value={title}
                    disabled={!!made}
                    onChange={(e) => setTitle(e.target.value)}
                />
            </label>
            <label>
                What should it achieve?
                <textarea required rows={5} value={goal} onChange={(e) => setGoal(e.target.value)} />
            </label>
            <PlaceFields dir={place.dir} trust={place.trust} set={setPlace} folders={overview.repos.map((r) => r.root)} isFixed={!!made} />
            <h2>Who works on it</h2>
            <p className="m">
                The leader gives helpers work when it needs them. Picking them here is your permission for that; a helper costs nothing until then.
            </p>
            {teams ? (
                <>
                    <Templates teams={teams} picked={team} pick={(t) => setTeam(t.team)} />
                    <details className="own-team">
                        <summary>Choose the harness and model of each agent</summary>
                        <TeamFields team={team} teams={teams} set={setTeam} />
                    </details>
                </>
            ) : (
                <p className="m">{noTeams || 'Asking which models there are…'}</p>
            )}
            {error && <p className="notice bad">{error}</p>}
            <button className="go" disabled={isBusy || !title.trim() || !goal.trim() || !place.dir.trim() || !teams}>
                {isBusy ? 'Starting…' : 'Start'}
            </button>
        </form>
    );
}
