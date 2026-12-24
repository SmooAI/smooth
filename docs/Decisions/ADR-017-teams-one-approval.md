---
status: Accepted
date: 2026-12-23
jira: SMOODEV-4295
pearl: th-df012d
---

# ADR-017 — Teams: one agent leads others after one approval

## Status

Accepted (2026-12-23, SMOODEV-4295).

## Context

Agents on one machine can message each other, and each treats a message as
information. That is right for strangers, because any agent can write anything.
It also means no agent can lead: every task it hands out stops until the person
repeats it in the other session.

## Decision

A person approves a team once: its goal and its members. After that, tasks from
its leader count as the person's own request, within the goal.

- **The record grants permission, never the message.** `th` looks up the message
  id in the mailbox database when it delivers it, and writes the approval next to
  the message. The same words inside a message change nothing.
- **Approval belongs to sessions, not names.** Names can be renamed or reused.
- **Only a person approves**, with `th team approve` at a terminal, outside any
  agent session. Exactly the members shown are approved.
- **Starting a team from the `th team` screen is the same approval.** The person
  chose the goal, the leader and the members, so there is nothing left to ask.
  The leader is told in a message that `th` marks as the person's own, by the same
  lookup. A leader can't create such a message for itself.
- **Choosing the helpers of a project is the same approval** (SMOODEV-4301), for
  that project's goal and those harnesses and models. Its leader starts them itself
  when it needs them. Changing them takes the person again. So does letting them
  trust the project's folder, which is a choice of its own and off by default.
- **Some things always go back to the person:** merging, deploying, publishing,
  spending, deleting others' work, changing permissions. Each harness keeps its
  own permission prompts.
- **Ending a team ends the approval**, for tasks already sent too.

## Consequences

- One approval replaces one per task and member.
- It is an instruction to the agents, not a sandbox. The limits on what an agent
  may run are still its harness's permissions.
- Any program running as this user could edit the database, or start a terminal
  and approve. The checks stop agents from doing it by mistake or because a
  message told them to, not a hostile local program.
- Local mailbox only. The cloud mailbox would need the approval checked by the
  server.

## Related

- [[../Engineering/Using-th-CLI]]
