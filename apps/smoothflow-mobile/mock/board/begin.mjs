// Starting something new, as `th board teams` and `th board begin` answer.

const model = (id) => ({ id, efforts: ['low', 'medium', 'high'] });
const lead = { role: 'lead', on: 'claude', model: 'claude-opus-5-6', effort: 'high', job: '' };

export const teams = {
    models: { claude: [model('claude-opus-5-6'), model('claude-sonnet-5-6')], codex: [model('gpt-6.3-astra')] },
    templates: [
        { name: 'solo', title: 'One agent', about: 'Most work.', why: '', is_mine: false, missing: [], team: { lead, helpers: [] } },
        {
            name: 'build',
            title: 'Build and check',
            about: 'A list of separate tasks. Codex writes, Claude plans and checks.',
            why: '',
            is_mine: false,
            missing: [],
            team: { lead, helpers: [{ role: 'build', on: 'codex', model: 'gpt-6.3-astra', effort: 'high', job: 'Builds one task at a time.' }] },
        },
        {
            name: 'design',
            title: 'Two designs',
            about: 'Two agents each make a version and you pick.',
            why: '',
            is_mine: false,
            missing: ['Antigravity is not installed'],
            team: { lead, helpers: [{ role: 'design', on: 'antigravity', job: 'Designs.' }] },
        },
    ],
};

/** `[status, answer]`, with what was started put on `board`. */
export function begin(board, w) {
    if (w.clone !== undefined && !/^[\w.-]+\/[\w.-]+$|^https:|^git@/.test(w.clone))
        return [400, { error: `'${w.clone}' is not a repository. Write owner/repo, or an address that starts with https:// or git@` }];
    const root = w.root ?? `${board.new_in}/${w.folder ?? w.clone.split('/').pop()}`;
    const name = w.said.toLowerCase().split(/\W+/).filter(Boolean).slice(0, 4).join('-');
    const agent = {
        name,
        harness: (w.on ?? w.team?.lead.on ?? board.usual).split(':')[0],
        root,
        is_live: true,
        is_working: true,
        needs_you: false,
        question: null,
        ago: 'now',
        summary: '',
        has_terminal: true,
    };
    board.agents.push(agent);
    if (!w.team) return [200, { root, agent: name, note: `started ${name}` }];
    let repo = board.repos.find((r) => r.root === root);
    if (!repo) board.repos.push((repo = { root, project: root.split('/').pop(), active_at: Math.floor(Date.now() / 1000), cards: [] }));
    const id = `th-new${board.agents.length}`;
    repo.cards.push({
        id,
        kind: 'project',
        lane: 'projects',
        title: w.said,
        who: agent,
        project: null,
        helpers: [],
        waits_for: [],
        ago: 'now',
        done: 0,
        total: 0,
    });
    return [200, { root, id, note: `started ${name}` }];
}
