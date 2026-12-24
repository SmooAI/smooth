import assert from 'node:assert/strict';
import { test } from 'node:test';

import { alone, asks, hashOf, placeFrom, projects, short, stateOf, timeline, type Card, type Overview, type Who } from './flow.ts';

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
    assert.deepEqual(['SMOODEV-12: Fix the login', 'Fix: the login', 'SMOODEV-12:'].map(short), ['Fix the login', 'Fix: the login', 'SMOODEV-12:']);
});

test('the address keeps the place', () => {
    for (const place of [{ at: 'home' }, { at: 'card', root: '/a b/c&d', id: 'th-1' }, { at: 'agent', name: 'bob' }] as const) {
        assert.deepEqual(placeFrom(hashOf(place)), place);
    }
});

test('an agent that stopped running is not shown as asking', () => {
    assert.equal(stateOf(bob), 'ask');
    assert.equal(stateOf({ ...bob, is_live: false }), 'wait');
    assert.equal(stateOf(null), 'wait');
});
