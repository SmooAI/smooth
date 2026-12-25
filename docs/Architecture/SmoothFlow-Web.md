# SmoothFlow web app

Follow and steer every repo's projects and agents from a browser. Big Smooth's
daemon serves it at `http://localhost:4400/flow`; the Smooth web app links to it.

| Where        | What it is for                                                                   |
| ------------ | -------------------------------------------------------------------------------- |
| Needs you    | every question an agent has for you, with a box to answer it                     |
| A project    | the conversation, its tasks, team, documents and changed files                   |
| Terminals    | the real terminals of the agents on it, side by side, to watch and type in       |
| On their own | agents that are on no project                                                    |
| New project  | a name, a goal, a folder and [who works on it](../Engineering/Team-Templates.md) |

Open an agent to work with it alone: its terminal, with its messages, task,
documents and changes beside it.

Agents that run in a window of your own (not started in the background by `th`)
can be messaged, but have no terminal to show here. A finished project stays for a
week, so you can read its result; writing to it starts a new leader.

## On your other devices

`th settings set tailscale.serve true` and a restart of Big Smooth shares it with
your own tailnet over HTTPS. It is never put on the public internet.

**Whoever can open the page can steer your agents and type in their terminals**,
so share it only with a tailnet whose devices you trust.

## How it works

| Piece                                             | Path                                                                |
| ------------------------------------------------- | ------------------------------------------------------------------- |
| What to show, and what a person does (`th board`) | `crates/smooth-cli/src/board.rs` (hidden `all`, `show`, `send`, …)  |
| HTTP and the terminal WebSocket (`/api/board`)    | `crates/smooth-daemon/src/board_route.rs`                           |
| The page                                          | `crates/smooth-web/web/src/FlowPage.tsx`, `FlowTeam.tsx`, `flow.ts` |

Every request needs the daemon's token, which the page is served with. Only repos
on the board can be named, except that a new project can go in any folder. A terminal is a view on the agent's tmux session:
closing it leaves the agent running.

The [Mac app](SmoothFlow-macOS.md#projects-and-their-agents-smoodev-4303) draws the
same things natively from the same API. A rule about projects, jobs or teams in
`flow.ts` has a twin in the app's `Sources/Board/`; change both.

## Related

- [[SmoothFlow]]
- [[../Decisions/ADR-019-smoothflow-web-app]]
