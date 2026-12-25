---
'@smooai/smooth': minor
---

`th spawn` knows your usual agent, the folders you trust, and puts the name in the harness too

- `th settings set spawn.default claude:opus@high` sets the agent that work goes to when nobody names one, for `th spawn` and new projects.
- `th settings set spawn.trusted /path` (or `th spawn --trust`) stops harnesses from asking about each new folder. Only a person can set it.
- The agent's name is now also the session's name in Claude Code, Codex, OpenCode and Antigravity.
- A background agent no longer inherits another run's mailbox or pearl database from the tmux server.
