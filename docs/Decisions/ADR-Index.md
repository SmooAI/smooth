# Architecture Decision Records (ADR) Index

#moc #decision

Architecture Decision Records capture significant technical decisions in Smooth. Each ADR documents context, decision, reasoning, and consequences. ADRs are numbered sequentially and are immutable once accepted — reversal happens by writing a new ADR that supersedes the original.

---

## When to write an ADR

Write one when a decision:

- Affects the system architecture or a major subsystem
- Is difficult or expensive to reverse
- Has been debated and a clear choice was made
- Involves adopting or replacing a significant technology

---

## Decision Records

| ADR                                                      | Title                                                                                                      | Status                | Date    |
| -------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- | --------------------- | ------- |
| [[ADR-001-Consolidate-into-one-microVM]]                 | Consolidate Boardroom and Operator VMs                                                                     | Superseded by ADR-004 | 2026-05 |
| [[ADR-002-microsandbox-0.4.6-and-remove-docker-backend]] | Bump microsandbox to 0.4.6 and remove Docker backend                                                       | Superseded by ADR-004 | 2026-05 |
| [[ADR-003-rename-boardroom-to-safehouse]]                | Rename "The Boardroom" to "The Safehouse"                                                                  | Superseded by ADR-004 | 2026-05 |
| [[ADR-004-remove-microvm-sandbox-stack]]                 | Remove the microVM sandbox stack                                                                           | Accepted              | 2026-07 |
| [[ADR-005-public-client-crawl-auth]]                     | Publishable-client + scoped-org auth for the `th` web-crawl free tier                                      | Proposed              | 2026-07 |
| [[ADR-006-durable-execution]]                            | Durable execution: extend `SqliteScheduleStore`, don't adopt apalis                                        | Accepted              | 2026-08 |
| [[ADR-007-smoo-relay-remote-control]]                    | Smoo Relay: phone remote control without tailscale (relay.smoo.ai)                                         | Accepted              | 2026-08 |
| [[ADR-008-family-ai-multi-principal]]                    | Family AI: multi-principal Big Smooth (per-member RBAC, Smoo Jr guardrails)                                | Proposed              | 2026-08 |
| [[ADR-009-scoped-cloud-memory-knowledge]]                | Scoped cloud memory & knowledge (personal/shared tiers, guardian visibility, within-tool resource RBAC)    | Proposed              | 2026-08 |
| [[ADR-010-centralized-agent-mail]]                       | Agent mail moves from per-repo Dolt to a machine-level SQLite store                                        | Accepted              | 2026-08 |
| [[ADR-011-smoothflow-engine-owned-ptys]]                 | SmoothFlow drops tmux: engine-owned PTYs with a headless libghostty-vt per session                         | Accepted              | 2026-10 |
| [[ADR-012-daemon-ownership-and-capabilities]]            | Daemon ownership and CLI↔daemon compatibility (app owns the daemon; capability handshake)                  | Accepted              | 2026-10 |
| [[ADR-014-smoothflow-pty-default-and-cmux-restore]]      | SmoothFlow: the pty host is the default, and quitting the app keeps sessions (cmux-style restore)          | Accepted              | 2026-10 |
| [[ADR-015-smooth-vault]]                                 | Smooth Vault: credentials an agent can use but never read (local encrypted store, fill by reference)       | Accepted              | 2026-11 |
| [[ADR-016-th-cargo-build-cache]]                         | `th cargo`: a machine-wide Rust build cache behind Cargo (rustc wrapper, content-addressed store)          | Accepted              | 2026-11 |
| [[ADR-017-teams-one-approval]]                           | Teams: one agent leads others after one approval from the person                                           | Accepted              | 2026-12 |
| [[ADR-018-projects-are-epics]]                           | A project is an epic pearl with shared, versioned documents; one board for people and other front ends     | Accepted              | 2026-12 |
| [[ADR-019-smoothflow-web-app]]                           | SmoothFlow is `th` with screens on top; the first is a web app the daemon serves                           | Accepted              | 2026-12 |
| [[ADR-020-vault-in-smoothflow-guard]]                    | The vault lives in SmoothFlow Guard, Touch ID opens it, and logins reach the browser sealed                | Accepted              | 2026-12 |
| [[ADR-021-vault-yes-from-the-phone]]                     | Sign-ins approved on the phone with Face ID: the vault key is sealed to the phone, the daemon only carries | Accepted              | 2026-12 |
| [[ADR-022-mac-screen-on-the-phone]]                      | The Mac's screen on the phone: SmoothFlow Guard to the phone, sealed, following the pointer                | Accepted              | 2026-12 |

> [!todo] More to backfill
> Older decisions worth ADRing once we have time: Dolt over SQLite for pearls (2025; reversed by th-d3e842), microsandbox over Firecracker (2025), single Rust binary over multi-binary CLI (2024), pearls naming over beads/issues (2025), workflow phases as the default agent loop (2026), gRPC + UDS for in-VM cast comms (2026; see `single_process.rs`).

---

## Templates

- [[../_templates/ADR-Template]]

## Related

- [[../Architecture/Architecture-Overview]]
