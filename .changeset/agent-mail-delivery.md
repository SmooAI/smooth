---
'@smooai/smooth': minor
---

Agent messages now arrive on their own in Claude Code and Codex. The full text of a message is put in front of the receiving agent within a few seconds, even if its session is idle, and is marked as read. Agents no longer need to arm a watcher, check an inbox or acknowledge.

- `th msg send` tells the sender whether the message was delivered or is waiting, and refuses a name nobody has instead of losing the message. Names copied from the status line (`th:name`) and names from before a rename now work.
- Codex sessions register themselves, and `th msg` knows who they are.
- The status line shows an agent's name without the `th:` prefix.

Run `th harness enable all` to get this. Codex then asks you to review its changed hooks. Set `SMOOTH_MAIL_WATCH=0` to turn delivery off.
