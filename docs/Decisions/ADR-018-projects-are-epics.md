# ADR-018: A project is an epic pearl with documents

- **Status:** Accepted
- **Date:** 2026-12-24
- **Pearls:** th-33b669, th-62b098 (SMOODEV-4299)

## Context

Work that several agents share over days needs a place for its goal, tasks, plan
and decisions, and one place where a person follows it and answers questions.
Pearls had tasks and dependencies, teams had one approval and a leader, and
nothing held them together.

## Decision

- **A project is an epic pearl.** Tasks are pearls whose parent is the epic, notes
  are its comments. No second kind of record, and existing epics are projects.
- **Documents are new**: whole texts that get replaced, stored per project in
  `pearls.db` with every version kept. A write names the version it is based on
  and is refused if that is no longer the newest.
- **Documents are not files in the repo.** Agents work in separate worktrees, and
  a file would only be shared once it is merged. What should ship with the code
  still belongs in `docs/`.
- **A project gives no permission.** Agents work for each other only through a
  team that a person approved ([ADR-017](ADR-017-teams-one-approval.md)).
- **The board is computed in one place** (`board.rs`) and drawn in another
  (`board_screen.rs`), with `th board --json` as the same data for other front
  ends, such as SmoothFlow.

## Consequences

- `th project list` now lists projects. Repos that have pearls are listed by
  `th pearls projects`, as before.
- Documents stay on this machine, like pearls.
