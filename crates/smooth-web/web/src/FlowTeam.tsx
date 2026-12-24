// Who works on a project: pick a template, or say for each agent which harness,
// model and effort it runs on. Choosing helpers here is the approval to use them.

import { useState } from 'react';

import {
    changeSeat,
    effortsFor,
    harness,
    MAX_HELPERS,
    modelName,
    newHelper,
    runsOn,
    samePlace,
    sameTeam,
    type Seat,
    type Team,
    type Teams,
    type Template,
} from './flow';

function SeatFields({ seat, teams, set, remove }: { seat: Seat; teams: Teams; set: (s: Seat) => void; remove?: () => void }) {
    const models = (teams.models[seat.on] ?? []).map((m) => m.id);
    const efforts = effortsFor(teams, seat);
    const change = (c: Partial<Seat>) => set(changeSeat(teams, seat, c));
    const name = remove ? `Helper ${seat.role}` : 'Leader';
    return (
        <fieldset className="seat">
            <legend>{remove ? 'Helper' : 'Leader'}</legend>
            {remove && (
                <label>
                    Name
                    <input
                        value={seat.role}
                        maxLength={24}
                        autoComplete="off"
                        data-1p-ignore
                        data-lpignore="true"
                        onChange={(e) => change({ role: e.target.value.toLowerCase().replace(/[^a-z0-9-]/g, '-') })}
                    />
                </label>
            )}
            <label>
                Runs on
                <select value={seat.on} onChange={(e) => change({ on: e.target.value })}>
                    {!(seat.on in teams.models) && <option value={seat.on}>{harness(seat.on)} (not installed)</option>}
                    {Object.keys(teams.models).map((h) => (
                        <option key={h} value={h}>
                            {harness(h)}
                        </option>
                    ))}
                </select>
            </label>
            <label>
                Model
                <select value={seat.model ?? ''} onChange={(e) => change({ model: e.target.value || null })}>
                    <option value="">Its default</option>
                    {seat.model && !models.includes(seat.model) && <option value={seat.model}>{modelName(seat.model)}</option>}
                    {models.map((m) => (
                        <option key={m} value={m} title={m}>
                            {modelName(m)}
                        </option>
                    ))}
                </select>
            </label>
            {(efforts.length > 0 || seat.effort) && (
                <label>
                    Effort
                    <select value={seat.effort ?? ''} onChange={(e) => change({ effort: e.target.value || null })}>
                        <option value="">Its default</option>
                        {efforts.map((x) => (
                            <option key={x}>{x}</option>
                        ))}
                    </select>
                </label>
            )}
            {remove && (
                <>
                    <label className="wide">
                        What it is for
                        <input value={seat.job} placeholder="The leader reads this" onChange={(e) => change({ job: e.target.value })} />
                    </label>
                    <button type="button" className="alt" aria-label={`Remove ${name}`} onClick={remove}>
                        Remove
                    </button>
                </>
            )}
        </fieldset>
    );
}

/** Where the agents start, and whether they may trust it. Off until the person says so. */
export function PlaceFields(props: {
    dir: string;
    trust: boolean;
    set: (p: { dir: string; trust: boolean }) => void;
    folders?: string[];
    placeholder?: string;
    isFixed?: boolean;
}) {
    const { dir, trust, set, folders = [], placeholder, isFixed } = props;
    return (
        <>
            <label>
                Folder
                <input
                    list="flow-folders"
                    required={!placeholder}
                    placeholder={placeholder}
                    autoComplete="off"
                    autoCapitalize="off"
                    spellCheck={false}
                    value={dir}
                    disabled={isFixed}
                    // Trust was given for the folder that stood there.
                    onChange={(e) => set({ dir: e.target.value, trust: false })}
                />
                <datalist id="flow-folders">
                    {folders.map((f) => (
                        <option key={f} value={f} />
                    ))}
                </datalist>
            </label>
            <label className="check">
                <input type="checkbox" checked={trust} onChange={(e) => set({ dir, trust: e.target.checked })} />
                <span>
                    Let these agents trust this folder
                    <small>
                        They start without asking you first. Files in it, such as hooks and settings, can then run code on this computer. Only for code you
                        trust.
                    </small>
                </span>
            </label>
        </>
    );
}

export function TeamFields({ team, teams, set }: { team: Team; teams: Teams; set: (t: Team) => void }) {
    const first = Object.keys(teams.models)[0];
    return (
        <div className="seats">
            <SeatFields seat={team.lead} teams={teams} set={(lead) => set({ ...team, lead })} />
            {team.helpers.map((h, i) => (
                <SeatFields
                    // The name is being typed, so it can't be the key.
                    key={i}
                    seat={h}
                    teams={teams}
                    set={(s) => set({ ...team, helpers: team.helpers.map((x, j) => (j === i ? s : x)) })}
                    remove={() => set({ ...team, helpers: team.helpers.filter((_, j) => j !== i) })}
                />
            ))}
            {team.helpers.length < MAX_HELPERS && first && (
                <button type="button" className="alt" onClick={() => set({ ...team, helpers: [...team.helpers, newHelper(team, first)] })}>
                    + Add a helper
                </button>
            )}
        </div>
    );
}

export function Templates({ teams, picked, pick }: { teams: Teams; picked: Team; pick: (t: Template) => void }) {
    return (
        <div className="grid templates" role="group" aria-label="Team templates">
            {teams.templates.map((t) => (
                <button
                    type="button"
                    className="card"
                    key={t.name}
                    aria-pressed={sameTeam(t.team, picked)}
                    disabled={t.missing.length > 0}
                    onClick={() => pick(t)}
                >
                    <h2>{t.title}</h2>
                    {t.about && <span>{t.about}</span>}
                    <small>
                        {runsOn(t.team.lead)} leads
                        {t.team.helpers.map((h) => (
                            <span className="line" key={h.role}>
                                {h.role}: {runsOn(h)}
                            </span>
                        ))}
                    </small>
                    {t.why && <small>{t.why}</small>}
                    {t.missing.map((m) => (
                        <small key={m}>Can&apos;t be used here: {m}</small>
                    ))}
                </button>
            ))}
        </div>
    );
}

/** The team of a project that exists already. */
export function TeamTab(props: {
    root: string;
    team: Team;
    teams: Teams;
    seats: Record<string, string>;
    lead?: string;
    save: (t: Team) => Promise<boolean>;
    keep: (name: string, t: Team) => Promise<boolean>;
}) {
    const { teams, seats, lead } = props;
    const [draft, setDraft] = useState<Team | null>(null);
    const [name, setName] = useState('');
    const [isBusy, setBusy] = useState(false);
    if (!draft) {
        const all = [props.team.lead, ...props.team.helpers];
        return (
            <div className="team">
                {all.map((s, i) => (
                    <div className="doc" key={s.role}>
                        <b>{i ? s.role : 'Leader'}</b>
                        <div>{runsOn(s)}</div>
                        {s.job && <small>{s.job}</small>}
                        {(i ? seats[s.role] : lead) && <small className="line">Agent: {i ? seats[s.role] : lead}</small>}
                    </div>
                ))}
                {all.length === 1 && <p className="m none">No helpers. The leader works on its own.</p>}
                <p className="m">
                    They start in {props.team.dir ?? props.root}
                    {props.team.trust && ' and may trust it'}.
                </p>
                <button className="alt" onClick={() => setDraft(props.team)}>
                    Change the team
                </button>
            </div>
        );
    }
    const run = async (what: () => Promise<boolean>, after: () => void) => {
        setBusy(true);
        if (await what()) after();
        setBusy(false);
    };
    return (
        <div className="team">
            <TeamFields team={draft} teams={teams} set={setDraft} />
            <PlaceFields
                dir={draft.dir ?? ''}
                trust={!!draft.trust}
                placeholder={props.root}
                set={({ dir, trust }) => setDraft({ ...draft, dir: dir || null, trust })}
            />
            <p className="m">
                {lead
                    ? `${lead} hears about new helpers when it next looks at the project. A new leader starts only when this one has stopped.`
                    : 'This is who starts next.'}
            </p>
            <div className="row">
                <button
                    className="go"
                    disabled={isBusy || (sameTeam(draft, props.team) && samePlace(draft, props.team))}
                    onClick={() =>
                        void run(
                            () => props.save(draft),
                            () => setDraft(null),
                        )
                    }
                >
                    Save
                </button>
                <button className="alt" onClick={() => setDraft(null)}>
                    Cancel
                </button>
            </div>
            <div className="row keep">
                <input aria-label="Template name" placeholder="Template name" maxLength={40} value={name} onChange={(e) => setName(e.target.value)} />
                <button
                    className="alt"
                    disabled={isBusy || !name.trim()}
                    onClick={() =>
                        void run(
                            () => props.keep(name.trim(), draft),
                            () => setName(''),
                        )
                    }
                >
                    Keep as a template
                </button>
            </div>
        </div>
    );
}
