// The mock's SmoothFlow Diff (th-26f5b9): a per-session copy of one worktree's
// change set, shaped exactly like the engine's `diff::model::Diff` (smooth
// crates/smooth-flow/src/diff/model.rs) — Unicode-scalar `syntax` / `words`
// spans, empty arrays and false flags left off the wire, noise collapsed with
// `hunks_omitted: "collapsed"`, a budget stub (`hunks_omitted: "budget"`) that
// pages in with `flow.diff{path}`, a binary file and a pure rename. Hunk
// actions mutate the copy so revert → `stale` on a second try, and stage /
// unstage flip `staged`, the way the engine behaves.

/** `syntax` kinds by index — the engine's `TokenKind::NAMES`. */
export const LEGEND = [
    'keyword',
    'string',
    'comment',
    'number',
    'constant',
    'function',
    'type',
    'variable',
    'property',
    'operator',
    'punctuation',
    'tag',
    'attribute',
    'macro',
    'escape',
    'heading',
    'link',
];

const K = Object.fromEntries(LEGEND.map((n, i) => [n, i]));

/**
 * `[start, end)` in Unicode scalars of `needle`'s first occurrence in `text` (the
 * engine's offsets are scalars, never UTF-16 — the `café ✓` line keeps clients honest).
 */
function at(text, needle) {
    const i = text.indexOf(needle);
    if (i < 0) throw new Error(`fixture: ${needle} not in ${text}`);
    const start = Array.from(text.slice(0, i)).length;
    return [start, start + Array.from(needle).length];
}

/** A line as the engine serializes it: empty arrays and false flags omitted. `syntax` is `[needle, kind]`, `words` needles. */
function line(kind, old, nu, text, { syntax = [], words = [], ...extra } = {}) {
    extra.syntax = syntax.map(([needle, k]) => [...at(text, needle), k]);
    extra.words = words.map((needle) => at(text, needle));
    const l = { kind };
    if (old != null) l.old = old;
    if (nu != null) l.new = nu;
    l.text = text;
    for (const [k, v] of Object.entries(extra)) if (v && !(Array.isArray(v) && v.length === 0)) l[k] = v;
    return l;
}

/** The whole worktree change, every file with its hunks. `turn` marks what the last turn touched. */
function seedFiles() {
    return [
        {
            turn: true,
            path: 'crates/smooth-pearls/src/store.rs',
            status: 'modified',
            language: 'Rust',
            hunks: [
                {
                    id: 'h-store-open',
                    old_start: 12,
                    old_lines: 4,
                    new_start: 12,
                    new_lines: 5,
                    section: 'impl PearlStore {',
                    lines: [
                        line('ctx', 12, 12, '    pub fn open(path: &Path) -> Result<Self> {', {
                            syntax: [
                                ['pub', K.keyword],
                                ['fn', K.keyword],
                                ['open', K.function],
                                ['Path', K.type],
                                ['Result', K.type],
                                ['Self', K.type],
                            ],
                        }),
                        line('del', 13, null, '        let conn = Dolt::connect(path)?;', {
                            syntax: [
                                ['let', K.keyword],
                                ['Dolt', K.type],
                                ['connect', K.function],
                            ],
                            words: ['Dolt::connect'],
                        }),
                        line('add', null, 13, '        let conn = Connection::open(path)?;', {
                            syntax: [
                                ['let', K.keyword],
                                ['Connection', K.type],
                                ['open', K.function],
                            ],
                            words: ['Connection::open'],
                        }),
                        line('add', null, 14, '        conn.pragma_update(None, "journal_mode", "WAL")?;', {
                            syntax: [
                                ['pragma_update', K.function],
                                ['None', K.constant],
                                ['"journal_mode"', K.string],
                                ['"WAL"', K.string],
                            ],
                        }),
                        line('ctx', 14, 15, '        Ok(Self { conn })', { syntax: [['Self', K.type]] }),
                        line('ctx', 15, 16, '    }'),
                    ],
                },
                {
                    id: 'h-store-close',
                    old_start: 40,
                    old_lines: 3,
                    new_start: 41,
                    new_lines: 3,
                    section: 'impl PearlStore {',
                    lines: [
                        line('ctx', 40, 41, '    pub fn close(&self, id: &str) -> Result<()> {', {
                            syntax: [
                                ['pub', K.keyword],
                                ['fn', K.keyword],
                                ['close', K.function],
                                ['self', K.keyword],
                                ['str', K.type],
                                ['Result', K.type],
                            ],
                        }),
                        line('del', 41, null, '        self.set_status(id, "done")', {
                            syntax: [
                                ['self', K.keyword],
                                ['set_status', K.function],
                                ['"done"', K.string],
                            ],
                            words: ['"done"'],
                        }),
                        line('add', null, 42, '        self.set_status(id, "closed")', {
                            syntax: [
                                ['self', K.keyword],
                                ['set_status', K.function],
                                ['"closed"', K.string],
                            ],
                            words: ['"closed"'],
                        }),
                        line('ctx', 42, 43, '    }'),
                    ],
                },
            ],
        },
        {
            turn: true,
            path: 'crates/smooth-pearls/src/migrate.rs',
            status: 'added',
            language: 'Rust',
            hunks: [
                {
                    id: 'h-migrate-new',
                    old_start: 0,
                    old_lines: 0,
                    new_start: 1,
                    new_lines: 4,
                    lines: [
                        line('add', null, 1, '//! Import a legacy Dolt store — idempotent (INSERT OR IGNORE).', {
                            syntax: [['//! Import a legacy Dolt store — idempotent (INSERT OR IGNORE).', K.comment]],
                        }),
                        line('add', null, 2, 'pub fn migrate_from_dolt(store: &PearlStore) -> Result<usize> {', {
                            syntax: [
                                ['pub', K.keyword],
                                ['fn', K.keyword],
                                ['migrate_from_dolt', K.function],
                                ['PearlStore', K.type],
                            ],
                        }),
                        // `é` and `✓` are multi-byte: a client counting bytes instead of scalars lands wrong.
                        line('add', null, 3, '    store.import_ignoring_existing() // café ✓', { syntax: [['// café ✓', K.comment]] }),
                        line('add', null, 4, '}', { no_eol: true }),
                    ],
                },
            ],
        },
        {
            turn: false,
            path: 'Cargo.lock',
            status: 'modified',
            noise: 'lockfile',
            collapsed_by_default: true,
            hunks: [
                {
                    id: 'h-lock-1',
                    old_start: 210,
                    old_lines: 2,
                    new_start: 210,
                    new_lines: 3,
                    lines: [line('ctx', 210, 210, '[[package]]'), line('add', null, 211, 'name = "rusqlite"'), line('ctx', 211, 212, 'version = "0.32.1"')],
                },
            ],
        },
        {
            // Past the frame budget in a full listing: a stub whose hunks come with `path`.
            turn: false,
            budget: true,
            path: 'docs/Decisions/ADR-012-pearls-sqlite.md',
            status: 'modified',
            language: 'Markdown',
            hunks: [
                {
                    id: 'h-adr-1',
                    old_start: 1,
                    old_lines: 2,
                    new_start: 1,
                    new_lines: 2,
                    lines: [
                        line('ctx', 1, 1, '# ADR-012: Pearls on SQLite', { syntax: [['# ADR-012: Pearls on SQLite', K.heading]] }),
                        line('del', 2, null, 'Status: proposed', { words: ['proposed'] }),
                        line('add', null, 2, 'Status: accepted', { words: ['accepted'] }),
                    ],
                },
            ],
        },
        { turn: false, path: 'assets/logo.png', status: 'added', binary: true, hunks: [] },
        { turn: false, path: 'scripts/new-name.sh', old_path: 'scripts/old-name.sh', status: 'renamed', hunks: [] },
    ];
}

const count = (hunks, kind) => hunks.reduce((n, h) => n + h.lines.filter((l) => l.kind === kind).length, 0);

/** One file onto the wire: counts from its hunks, hunks left out per `omit`. */
function wireFile(f, omit) {
    const out = { path: f.path };
    if (f.old_path) out.old_path = f.old_path;
    out.status = f.status;
    if (f.binary) out.binary = true;
    if (f.language) out.language = f.language;
    out.added = count(f.hunks, 'add');
    out.deleted = count(f.hunks, 'del');
    if (f.noise) out.noise = f.noise;
    if (f.collapsed_by_default) out.collapsed_by_default = true;
    if (omit) out.hunks_omitted = omit;
    else if (f.hunks.length) out.hunks = f.hunks.map((h) => ({ ...h, lines: h.lines.map((l) => ({ ...l })) }));
    return out;
}

const SIDES = {
    turn: { from: { ref: '4b1f0e9', label: 'turn start' }, to: { ref: 'c2d8a71', label: 'turn end' } },
    uncommitted: { from: { ref: 'a91c0e2f3b7d', label: 'HEAD' }, to: { ref: '7e5d0c1', label: 'worktree' } },
    branch: { from: { ref: '0d4c2b9', label: 'merge base with origin/main' }, to: { ref: '7e5d0c1', label: 'worktree' } },
};

export const BASES = Object.keys(SIDES);

/** A session's diff world: the files, plus what was reverted and staged. */
export class MockDiffState {
    constructor() {
        this.files = seedFiles();
    }

    /** Every live hunk with its file. */
    *hunks() {
        for (const f of this.files) for (const h of f.hunks) yield [f, h];
    }

    find(hunkId) {
        for (const [f, h] of this.hunks()) if (h.id === hunkId) return { file: f, hunk: h };
        return null;
    }

    /** The `diff` object of a `flow.diff` reply. `path` narrows it to one file, hunks included. */
    diff(base, path = null) {
        let files = this.files.filter((f) => (base === 'turn' ? f.turn : true)).filter((f) => f.hunks.length || f.binary || f.status === 'renamed');
        if (path) files = files.filter((f) => f.path === path);
        const wire = files.map((f) => {
            if (path) return wireFile(f, null);
            if (f.collapsed_by_default) return wireFile(f, 'collapsed');
            if (f.budget) return wireFile(f, 'budget');
            return wireFile(f, null);
        });
        // `staged` belongs to the uncommitted view only (the index is HEAD-relative).
        if (base !== 'uncommitted') for (const f of wire) for (const h of f.hunks ?? []) delete h.staged;
        const d = { base, ...SIDES[base] };
        if (base === 'turn')
            d.turn = { seq: 4, started_at: new Date(Date.now() - 6 * 60_000).toISOString(), ended_at: new Date(Date.now() - 60_000).toISOString() };
        if (!files.length) d.note = base === 'turn' ? 'The last turn changed nothing.' : 'No changes.';
        d.files = wire;
        d.added = wire.reduce((n, f) => n + f.added, 0);
        d.deleted = wire.reduce((n, f) => n + f.deleted, 0);
        d.legend = LEGEND;
        return d;
    }

    /** `revert` | `stage` | `unstage` one hunk. Throws `stale:` like the engine when it no longer applies. */
    act(action, base, hunkId) {
        const hit = this.find(hunkId);
        if (!hit || (base === 'turn' && !hit.file.turn)) throw new Error(`stale: hunk ${hunkId} is not in the current ${base} diff — refresh`);
        if (action !== 'revert' && base !== 'uncommitted') throw new Error(`${action} works on the uncommitted diff only`);
        if (action === 'revert') hit.file.hunks = hit.file.hunks.filter((h) => h.id !== hunkId);
        else if (action === 'stage') {
            if (hit.hunk.staged) throw new Error(`stale: hunk ${hunkId} is already staged — refresh`);
            hit.hunk.staged = true;
        } else {
            if (!hit.hunk.staged) throw new Error(`stale: hunk ${hunkId} is not staged — refresh`);
            delete hit.hunk.staged;
        }
        return { action, hunk_id: hunkId, file: hit.file.path };
    }
}

/** The steer a review becomes — the engine's `review_message` shape. */
export function reviewMessage(base, comments) {
    const what = base === 'turn' ? 'your last turn' : base === 'branch' ? 'this branch' : 'the uncommitted changes';
    const n = comments.length;
    const items = comments.map((c, i) => {
        const where = c.line_range ? `${c.file}:${c.line_range[0]}${c.line_range[1] !== c.line_range[0] ? `-${c.line_range[1]}` : ''}` : c.file;
        return `${i + 1}. ${where}\n   ${c.text}`;
    });
    return `Code review of ${what} from SmoothFlow — ${n} comment${n === 1 ? '' : 's'}. Please address each one:\n\n${items.join('\n\n')}`;
}
