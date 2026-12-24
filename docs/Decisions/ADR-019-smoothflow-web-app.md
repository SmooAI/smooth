# ADR-019: SmoothFlow is `th` with screens on top, starting with a web app

- **Status:** Accepted
- **Date:** 2026-12-24
- **Pearls:** th-aa788a (SMOODEV-4300)

## Context

SmoothFlow began as a session manager with its own engine and four native
clients. Meanwhile `th` learned to start agents, pass messages, form teams, keep
projects and show it all on a board. Two systems knew about agents, and only one
of them knew what the agents were working on.

## Decision

- **`th` runs everything.** What a screen shows comes from `th board`, and what a
  person does on it is a `th` command. Screens hold no state of their own.
- **The first screen is a web app** that Big Smooth's daemon serves at `/flow`. It
  is about projects and questions, with each agent's real terminal one click away.
- **A desktop app follows** with the same screens and native terminal panes that
  can be split. Until it replaces them, the existing apps and their sessions stay.
- **What a person writes there is marked as theirs** in the mailbox. Agents are
  told so by `th`, from its own record. The text of a message proves nothing.

## Consequences

- Web is now a way to use SmoothFlow, which the client spec used to rule out. The
  parity rule still binds only the four native clients.
- The daemon runs `th` for each look, so a page costs a process every three
  seconds while someone looks at it, and nothing otherwise.
- **Whoever can open the page can steer the agents and type in their terminals.**
  It listens on this computer only, unless you turn on sharing in your tailnet.

## Templates

- [[../_templates/ADR-Template]]

## Related

- [[../Architecture/SmoothFlow-Web]]
- [[ADR-018-projects-are-epics]]
