// What `th board` says, and how the SmoothFlow page arranges it. No React here,
// so it can be tested on its own.

export interface Who {
    name: string;
    harness: string;
    is_live: boolean;
    is_working: boolean;
    needs_you: boolean;
    question: string | null;
    ago: string;
    summary: string;
    has_terminal: boolean;
}

export interface Card {
    id: string;
    kind: 'project' | 'team' | 'pearl' | 'task';
    lane: string;
    title: string;
    who: Who | null;
    project: string | null;
    /** The agents a project's leader has started, with or without a task right now. */
    helpers: string[];
    waits_for: string[];
    ago: string;
    done: number;
    total: number;
}

export interface Repo {
    root: string;
    project: string;
    cards: Card[];
    more: Record<string, number>;
}

export interface Overview {
    me: string;
    harnesses: string[];
    agents: Who[];
    repos: Repo[];
}

export interface Story {
    id: string;
    about: string;
    log: { time: string; at: string; text: string }[];
    tasks: { id: string; title: string; is_done: boolean }[];
    docs: { name: string; by: string; content: string }[];
    messages: { id: string; peer: string; is_mine: boolean; body: string; at: string; time: string }[];
    changes: { branch: string; files: { path: string; added: number; removed: number }[] }[];
    team: Team | null;
    /** The agent on each helper's seat, once it has been started. */
    seats: Record<string, string>;
}

/** One agent of a project, before it exists. No model or effort: as its harness is set up. */
export interface Seat {
    role: string;
    on: string;
    model: string | null;
    effort: string | null;
    job: string;
}

export interface Team {
    lead: Seat;
    helpers: Seat[];
    /** The folder they all start in. Without one, the repo itself. */
    dir?: string | null;
    /** They may trust that folder, so that no harness stops to ask. */
    trust?: boolean;
}

export interface Template {
    name: string;
    title: string;
    about: string;
    why: string;
    is_mine: boolean;
    team: Team;
    /** Why it can't be used on this computer. */
    missing: string[];
}

export interface Teams {
    models: Record<string, { id: string; efforts: string[] }[]>;
    templates: Template[];
}

export const MAX_HELPERS = 5;

/** What effort can be set to. Without a model, what every model of the harness takes. */
export function effortsFor(teams: Teams, seat: Seat): string[] {
    const list = teams.models[seat.on] ?? [];
    const model = list.find((m) => m.id === seat.model);
    if (model) return model.efforts;
    const all = list.map((m) => m.efforts).filter((e) => e.length);
    return (all[0] ?? []).filter((e) => all.every((x) => x.includes(e)));
}

/** Change a seat, and drop a model or effort that no longer goes with the rest. */
export function changeSeat(teams: Teams, seat: Seat, change: Partial<Seat>): Seat {
    const next = { ...seat, ...change };
    if (change.on && change.on !== seat.on) Object.assign(next, { model: null, effort: null });
    if (next.effort && !effortsFor(teams, next).includes(next.effort)) next.effort = null;
    return next;
}

export function newHelper(team: Team, on: string): Seat {
    const names = ['build', 'design', 'review', 'test', 'docs', 'helper', 'helper-2'];
    const role = names.find((n) => team.helpers.every((h) => h.role !== n)) ?? 'helper';
    return { role, on, model: null, effort: null, job: '' };
}

/** `claude-opus-5-6` is Opus 5.6. `th` has the same in `project_team.rs`. */
export function modelName(id: string): string {
    if (id.includes('/')) return id;
    const isNumber = (w: string) => /^\d/.test(w);
    let out = '';
    let was = '';
    // A date at the end says which build it is, not which model.
    for (const w of id
        .replace(/^claude-/, '')
        .split('-')
        .filter((x) => x.length < 8 || !isNumber(x))) {
        const sep = !out ? '' : out === 'GPT' ? '-' : isNumber(was) && isNumber(w) ? '.' : ' ';
        out += sep + (w === 'gpt' ? 'GPT' : w.charAt(0).toUpperCase() + w.slice(1));
        was = w;
    }
    return out;
}

/** "Codex, GPT-6.3 Astra at high effort" */
export const runsOn = (s: Seat) => `${harness(s.on)}${s.model ? `, ${modelName(s.model)}` : ''}${s.effort ? ` at ${s.effort} effort` : ''}`;

export const sameTeam = (a: Team, b: Team) =>
    JSON.stringify([a.lead, a.helpers].flat().map(plainSeat)) === JSON.stringify([b.lead, b.helpers].flat().map(plainSeat));
export const samePlace = (a: Team, b: Team) => (a.dir ?? '') === (b.dir ?? '') && !!a.trust === !!b.trust;
const plainSeat = (s: Seat) => [s.role, s.on, s.model, s.effort, s.job];

/** How the page is shown. The Mac app has its own sidebar and terminals, so it
 * asks for one `page`, or for what belongs in the panel `beside` a terminal. */
export type Frame = 'whole' | 'page' | 'beside';
export function frameFrom(search: string): Frame {
    const f = new URLSearchParams(search).get('in');
    return f === 'page' || f === 'beside' ? f : 'whole';
}

/** What is on screen; kept in the address so a reload or a link comes back to it. */
export type Place = { at: 'home' } | { at: 'new' } | { at: 'card'; root: string; id: string } | { at: 'agent'; name: string };

export function placeFrom(hash: string): Place {
    const p = new URLSearchParams(hash.replace(/^#/, ''));
    const [root, id, name] = [p.get('repo'), p.get('card'), p.get('agent')];
    if (root && id) return { at: 'card', root, id };
    if (name) return { at: 'agent', name };
    return p.has('new') ? { at: 'new' } : { at: 'home' };
}

export function hashOf(place: Place): string {
    if (place.at === 'home') return '#';
    if (place.at === 'new') return '#new';
    return `#${new URLSearchParams(place.at === 'card' ? { repo: place.root, card: place.id } : { agent: place.name })}`;
}

export interface Project {
    repo: Repo;
    card: Card;
    /** Everyone running on it, the leader first. */
    crew: Who[];
}

const live = (w: Who | null): w is Who => !!w?.is_live;

export function crew(repo: Repo, card: Card, agents: Who[]): Who[] {
    const onTasks = [card, ...repo.cards.filter((c) => c.project === card.id)].map((c) => c.who);
    const all = [...onTasks, ...agents.filter((a) => card.helpers.includes(a.name))].filter(live);
    return all.filter((w, i) => all.findIndex((x) => x.name === w.name) === i);
}

/** Projects somebody is on first. `th` already sorted each repo's own. */
export function projects(o: Overview): Project[] {
    const all = o.repos.flatMap((repo) => repo.cards.filter((c) => c.title && isProject(c)).map((card) => ({ repo, card, crew: crew(repo, card, o.agents) })));
    const rank = (p: Project) => (isDone(p.card) ? 2 : p.crew.length ? 0 : 1);
    return all.sort((a, b) => rank(a) - rank(b));
}

/** Finished projects stay for a week, so their result can be read. */
export const isDone = (c: Card) => c.lane === 'done';

/** A project whose leader asks something is under "Needs you", but still a project. */
const isProject = (c: Card) => c.kind === 'project';

/** Running agents that are on no project. */
export function alone(o: Overview): Who[] {
    const taken = new Set(projects(o).flatMap((p) => p.crew.map((w) => w.name)));
    return o.agents.filter((a) => !taken.has(a.name));
}

/** What an agent works on: its own task if it has one, else the project it leads. */
export interface Job {
    who: Who;
    /** The card it works on, and the project that belongs to. */
    repo?: Repo;
    card?: Card;
    project?: Card;
}

export function jobOf(o: Overview, who: Who): Job {
    let helps: Job | null = null;
    for (const repo of o.repos) {
        const mine = repo.cards.filter((c) => c.who?.name === who.name);
        const card = mine.find((c) => c.kind !== 'project') ?? mine[0];
        if (card) return { who, repo, card, project: card.kind === 'project' ? card : repo.cards.find((c) => c.id === card.project) };
        // Started by a project's leader, with no task right now.
        const project = repo.cards.find((c) => c.kind === 'project' && c.helpers.includes(who.name));
        if (project) helps ??= { who, repo, project };
    }
    return helps ?? { who };
}

export const asks = (o: Overview): Job[] => o.agents.filter((a) => a.needs_you).map((who) => jobOf(o, who));

export type Entry = { key: string; time: string; at: string } & ({ kind: 'event'; text: string } | { kind: 'said'; by: string; isMine: boolean; text: string });

/** The log of the pearl and the messages, in one order. */
export function timeline(s: Story): Entry[] {
    const said: Entry[] = s.messages.map((m) => ({
        kind: 'said',
        key: m.id,
        time: m.time,
        at: m.at,
        by: m.peer,
        isMine: m.is_mine,
        text: m.is_mine ? m.body.replace(/^About (project|pearl) \S+ \(.*?\): /s, '') : m.body,
    }));
    const events: Entry[] = s.log.map((l, i) => ({ kind: 'event', key: `log-${i}`, time: l.time, at: l.at, text: l.text }));
    return [...said, ...events].sort((a, b) => Date.parse(a.time) - Date.parse(b.time));
}

const HARNESS: Record<string, string> = {
    claude: 'Claude Code',
    'claude-code': 'Claude Code',
    codex: 'Codex',
    opencode: 'OpenCode',
    antigravity: 'Antigravity',
    agy: 'Antigravity',
};

export const harness = (id: string) => HARNESS[id] ?? id;

export type State = 'ask' | 'on' | 'wait' | 'done';
/** Shape says it too, for people who can't tell the colours apart. */
export const GLYPH: Record<State, string> = { ask: '◆', on: '●', wait: '○', done: '✓' };

export const stateOf = (w: Who | null | undefined): State => (!live(w ?? null) ? 'wait' : w!.needs_you ? 'ask' : 'on');

const KEY = '(?:th-[0-9a-fA-F]{6,}|[A-Z][A-Z0-9]*-\\d+)';
const IN_TITLE = new RegExp(`^(?:(?:${KEY},\\s*)*(?:${KEY}:|th-[0-9a-fA-F]{6,}(?:-|(?=\\s)))[\\s·]*)+(?=[^\\s·])`);
const IN_BRANCH = new RegExp(`^(?:(?:${KEY},)*${KEY}[:-]·*)+(?=[^·])`);

/** The pearl ids and issue keys a title starts with, and what the work is. As `split_reference` in smooth-flow-client. */
export const split = (title: string) => {
    const key = title.match(/\s/.test(title) ? IN_TITLE : IN_BRANCH)?.[0] ?? '';
    return { key, name: title.slice(key.length) };
};

/** "SMOODEV-12: Fix the login" is about the login. The key is a detail, shown where the project is open. */
export const short = (title: string) => split(title).name;

/** What to look a card up by elsewhere: its issue key, if it has one, and its id. */
export const references = (c: Card) => {
    const key = split(c.title).key.replace(/[\s:·-]+$/, '');
    return key && key !== c.id ? `${key} · ${c.id}` : c.id;
};

export const tasksDone = (c: Card) => (c.total ? `${c.done} of ${plural(c.total, 'task')}` : 'No tasks yet');

export const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
