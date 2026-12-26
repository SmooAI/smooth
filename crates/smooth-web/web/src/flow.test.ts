import assert from 'node:assert/strict';
import { test } from 'node:test';

import {
    alone,
    asks,
    changeSeat,
    effortsFor,
    hashOf,
    jobOf,
    modelName,
    newHelper,
    placeFrom,
    projects,
    runsOn,
    samePlace,
    sameTeam,
    references,
    short,
    stateOf,
    timeline,
    type Card,
    type Overview,
    type Seat,
    type Teams,
    type Who,
} from './flow.ts';

const who = (name: string, more: Partial<Who> = {}): Who => ({
    name,
    harness: 'claude',
    is_live: true,
    is_working: false,
    needs_you: false,
    question: null,
    ago: '1m',
    summary: '',
    has_terminal: true,
    ...more,
});
const card = (id: string, more: Partial<Card> = {}): Card => ({
    id,
    kind: 'pearl',
    lane: 'working',
    title: id,
    who: null,
    project: null,
    helpers: [],
    waits_for: [],
    ago: '1m',
    done: 0,
    total: 0,
    ...more,
});

const bob = who('bob', { needs_you: true, question: 'Which one?' });
const board: Overview = {
    me: 'me',
    harnesses: ['claude'],
    agents: [who('ada'), bob, who('ivy')],
    repos: [
        { root: '/a', project: 'a', more: {}, cards: [card('still', { kind: 'project' })] },
        {
            root: '/b',
            project: 'b',
            more: {},
            cards: [
                card('login', { kind: 'project', who: who('ada') }),
                card('keys', { project: 'login', who: bob, lane: 'needs-you' }),
                card('gone', { project: 'login', who: who('old', { is_live: false }) }),
            ],
        },
    ],
};

test('projects with agents come first, with everyone on their tasks', () => {
    const found = projects(board);
    assert.deepEqual(
        found.map((p) => p.card.id),
        ['login', 'still'],
    );
    assert.deepEqual(
        found[0].crew.map((w) => w.name),
        ['ada', 'bob'],
    );
});

test('agents on no project are on their own', () => {
    assert.deepEqual(
        alone(board).map((w) => w.name),
        ['ivy'],
    );
});

test('a question names the project it is about', () => {
    const [ask, ...rest] = asks(board);
    assert.equal(rest.length, 0);
    assert.deepEqual([ask.who.name, ask.card?.id, ask.project?.id], ['bob', 'keys', 'login']);
    assert.equal(asks({ ...board, agents: [who('lone', { needs_you: true })] })[0].card, undefined);
});

test('messages and events are told in the order they happened', () => {
    const msg = { peer: 'ada', at: '', id: 'm1' };
    const story = {
        id: 'login',
        about: '',
        tasks: [],
        docs: [],
        changes: [],
        team: null,
        seats: {},
        log: [{ time: '2026-01-01T10:00:00.5Z', at: '', text: 'Moved to in progress' }],
        messages: [
            { ...msg, id: 'm2', time: '2026-01-01T11:00:00Z', is_mine: true, body: 'About project login (Faster (much) login): use Redis' },
            { ...msg, time: '2026-01-01T09:00:00Z', is_mine: false, body: 'Hello' },
        ],
    };
    assert.deepEqual(
        timeline(story).map((e) => e.text),
        ['Hello', 'Moved to in progress', 'use Redis'],
    );
});

test('a ticket key is left out of a title, unless it is all there is', () => {
    const names = {
        'SMOODEV-12: Fix the login': 'Fix the login',
        'SMOODEV-4300, SMOODEV-4301: Web app': 'Web app',
        'SMOODEV-1: th-aa788a: Panes': 'Panes',
        'th-d3e842 pearls → sqlite': 'pearls → sqlite',
        'th-d3e842 · A': 'A',
        'th-d3e842-pearls': 'pearls',
        'SMOODEV-12-fix-login': 'fix-login',
        'Fix: the login': 'Fix: the login',
        'UTF-8 in the parser': 'UTF-8 in the parser',
        'SMOODEV-12:': 'SMOODEV-12:',
        'th-d3e842': 'th-d3e842',
        'th-cache is slow': 'th-cache is slow',
    };
    for (const [title, name] of Object.entries(names)) assert.equal(short(title), name, title);
    const card = (title: string) => ({ id: 'th-1', title }) as Card;
    assert.deepEqual([references(card('SMOODEV-12: Fix')), references(card('Fix'))], ['SMOODEV-12 · th-1', 'th-1']);
});

test('the address keeps the place', () => {
    for (const place of [{ at: 'home' }, { at: 'new' }, { at: 'card', root: '/a b/c&d', id: 'th-1' }, { at: 'agent', name: 'bob' }] as const) {
        assert.deepEqual(placeFrom(hashOf(place)), place);
    }
});

test('an agent that stopped running is not shown as asking', () => {
    assert.equal(stateOf(bob), 'ask');
    assert.equal(stateOf({ ...bob, is_live: false }), 'wait');
    assert.equal(stateOf(null), 'wait');
});

const teams: Teams = {
    models: {
        claude: [
            { id: 'opus', efforts: ['low', 'high', 'max'] },
            { id: 'haiku', efforts: ['low', 'high'] },
        ],
        opencode: [{ id: 'x/y', efforts: [] }],
    },
    templates: [],
};
const seat = (more: Partial<Seat> = {}): Seat => ({ role: 'build', on: 'claude', model: 'opus', effort: 'max', job: '', ...more });

test('a seat never keeps a model or effort its harness does not have', () => {
    assert.deepEqual(effortsFor(teams, seat({ model: null })), ['low', 'high']);
    assert.deepEqual(effortsFor(teams, seat({ on: 'opencode', model: null })), []);
    assert.equal(changeSeat(teams, seat(), { model: 'haiku' }).effort, null);
    assert.equal(changeSeat(teams, seat({ effort: 'high' }), { model: 'haiku' }).effort, 'high');
    assert.deepEqual(changeSeat(teams, seat(), { on: 'opencode' }), seat({ on: 'opencode', model: null, effort: null }));
    assert.equal(changeSeat(teams, seat(), { job: 'x' }).effort, 'max');
});

test('new helpers get a name nobody has, and seats read as a sentence', () => {
    const team = { lead: seat({ role: 'lead' }), helpers: [] as Seat[] };
    for (let i = 0; i < 5; i++) team.helpers.push(newHelper(team, 'claude'));
    assert.equal(new Set(team.helpers.map((h) => h.role)).size, 5);
    assert.equal(runsOn(seat()), 'Claude Code, Opus at max effort');
    assert.equal(runsOn(seat({ model: null, effort: null })), 'Claude Code');
    assert.ok(sameTeam(team, structuredClone(team)));
    assert.ok(!sameTeam(team, { ...team, helpers: [] }));
});

test('models go by their exact names', () => {
    // The same list as in project_team.rs.
    for (const [id, name] of [
        ['claude-opus-5-6', 'Opus 5.6'],
        ['claude-opus-5', 'Opus 5'],
        ['claude-haiku-4-5-20251001', 'Haiku 4.5'],
        ['gemini-4-neon', 'Gemini 4 Neon'],
        ['gemini-helium', 'Gemini Helium'],
        ['gpt-6-sol', 'GPT-6 Sol'],
        ['gpt-6.3-astra', 'GPT-6.3 Astra'],
        ['opencode/kimi-k3', 'opencode/kimi-k3'],
    ])
        assert.equal(modelName(id), name);
});

test('a changed folder or trust is a change to save', () => {
    const team = { lead: seat({ role: 'lead' }), helpers: [] };
    assert.ok(samePlace(team, { ...team, dir: null, trust: false }));
    assert.ok(!samePlace(team, { ...team, dir: '/x' }));
    assert.ok(!samePlace(team, { ...team, trust: true }));
});

test('a helper between two tasks is still on its project', () => {
    const [lead, build] = [who('lead'), who('build-x')];
    const o: Overview = {
        me: 'me',
        harnesses: [],
        agents: [lead, build],
        repos: [{ root: '/r', project: 'r', more: {}, cards: [card('p', { kind: 'project', who: lead, helpers: ['build-x', 'gone'] })] }],
    };
    assert.deepEqual(
        projects(o)[0].crew.map((w) => w.name),
        ['lead', 'build-x'],
    );
    assert.deepEqual(alone(o), []);
});

test('a finished project stays readable, after the open ones', () => {
    const cards = [card('done', { kind: 'project', lane: 'done', who: who('lead') }), card('idle', { kind: 'project', lane: 'projects' })];
    const o: Overview = { me: 'me', harnesses: [], agents: [who('lead')], repos: [{ root: '/r', project: 'r', more: {}, cards }] };
    assert.deepEqual(
        projects(o).map((p) => p.card.id),
        ['idle', 'done'],
    );
});

test('the most recent project comes first, whichever repo it is in', () => {
    const p = (id: string, active_at: number, w: Who | null = null) => card(id, { kind: 'project', lane: 'projects', who: w, active_at });
    const repos = [
        { root: '/a', project: 'a', more: {}, cards: [p('old', 10, who('ada')), p('new', 30)] },
        { root: '/b', project: 'b', more: {}, cards: [p('mid', 20)] },
    ];
    assert.deepEqual(
        projects({ me: 'me', harnesses: [], agents: [who('ada')], repos }).map((x) => x.card.id),
        ['new', 'mid', 'old'],
    );
});

test('an agent is shown with its own task, or the project it leads or helps', () => {
    const [lead, build, idle] = [who('lead'), who('build'), who('idle')];
    const o: Overview = {
        me: 'me',
        harnesses: [],
        agents: [lead, build, idle],
        repos: [
            { root: '/a', project: 'a', more: {}, cards: [card('p', { kind: 'project', who: lead, helpers: ['build', 'idle'] })] },
            { root: '/b', project: 'b', more: {}, cards: [card('q', { kind: 'project' }), card('t', { project: 'q', who: build })] },
        ],
    };
    const ids = (w: Who) => {
        const job = jobOf(o, w);
        return [job.repo?.root, job.card?.id, job.project?.id];
    };
    assert.deepEqual(ids(lead), ['/a', 'p', 'p']);
    // Its task says more than who started it, in whichever repo that is.
    assert.deepEqual(ids(build), ['/b', 't', 'q']);
    assert.deepEqual(ids(idle), ['/a', undefined, 'p']);
    assert.deepEqual(ids(who('stranger')), [undefined, undefined, undefined]);
});
