---
'@smooai/smooth': minor
---

Start agents by name on any harness, and open them again by that name. `th spawn tests --on codex "…"` starts a session on Claude Code, Codex, OpenCode or Antigravity, and `th resume tests` goes back to the same conversation in the right folder.

- **From a terminal** the agent opens right there. **From inside another agent** it starts in the background, ready for messages or a team, and `th resume <name>` opens it.
- **`th msg`** opens the highlighted agent with ctrl+o, and tab also shows closed ones.
- An agent working outside a git repository now has its folder recorded.
