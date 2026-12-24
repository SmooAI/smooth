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
}

/** What is on screen; kept in the address so a reload or a link comes back to it. */
export type Place = { at: 'home' } | { at: 'card'; root: string; id: string } | { at: 'agent'; name: string };

export function placeFrom(hash: string): Place {
    const p = new URLSearchParams(hash.replace(/^#/, ''));
    const [root, id, name] = [p.get('repo'), p.get('card'), p.get('agent')];
    if (root && id) return { at: 'card', root, id };
    return name ? { at: 'agent', name } : { at: 'home' };
}

export function hashOf(place: Place): string {
    if (place.at === 'home') return '#';
    return `#${new URLSearchParams(place.at === 'card' ? { repo: place.root, card: place.id } : { agent: place.name })}`;
}

export interface Project {
    repo: Repo;
    card: Card;
    /** Everyone running on it, the leader first. */
    crew: Who[];
}

const live = (w: Who | null): w is Who => !!w?.is_live;

export function crew(repo: Repo, card: Card): Who[] {
    const all = [card, ...repo.cards.filter((c) => c.project === card.id)].map((c) => c.who).filter(live);
    return all.filter((w, i) => all.findIndex((x) => x.name === w.name) === i);
}

/** Projects somebody is on first. `th` already sorted each repo's own. */
export function projects(o: Overview): Project[] {
    const all = o.repos.flatMap((repo) => repo.cards.filter((c) => c.title && isProject(c)).map((card) => ({ repo, card, crew: crew(repo, card) })));
    return [...all.filter((p) => p.crew.length), ...all.filter((p) => !p.crew.length)];
}

/** A project whose leader asks something is under "Needs you", but still a project. */
const isProject = (c: Card) => c.kind === 'project';

/** Running agents that are on no project. */
export function alone(o: Overview): Who[] {
    const taken = new Set(projects(o).flatMap((p) => p.crew.map((w) => w.name)));
    return o.agents.filter((a) => !taken.has(a.name));
}

export interface Ask {
    who: Who;
    /** The card it works on, and the project that belongs to. */
    repo?: Repo;
    card?: Card;
    project?: Card;
}

export function asks(o: Overview): Ask[] {
    return o.agents
        .filter((a) => a.needs_you)
        .map((who) => {
            for (const repo of o.repos) {
                const mine = repo.cards.filter((c) => c.who?.name === who.name);
                const card = mine.find((c) => c.kind !== 'project') ?? mine[0];
                if (!card) continue;
                const project = card.kind === 'project' ? card : repo.cards.find((c) => c.id === card.project);
                return { who, repo, card, project };
            }
            return { who };
        });
}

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

/** "SMOODEV-12: Fix the login" is about the login; the key would fill a narrow list. */
export const short = (title: string) => title.replace(/^[A-Z][A-Z0-9]+-\d+:\s*/, '') || title;

export const tasksDone = (c: Card) => (c.total ? `${c.done} of ${plural(c.total, 'task')}` : 'No tasks yet');

export const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
