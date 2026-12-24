---
'@smooai/smooth': minor
---

Start a team from a screen, and watch agents work in cmux panes.

- **`th team`** opens a screen: type the goal, pick running agents or add new ones on any harness, choose the leader, and start. Starting is your approval. Also ctrl+t in `th msg`, and "✦ Start a team" in Claude Code's Agents panel (in cmux).
- **`th spawn --pane`** and **`th resume <name> --pane`** show a background agent in a cmux pane beside you. `th settings set spawn.panes true` always does this. Closing the pane leaves the agent running.
