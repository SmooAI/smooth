---
'@smooai/smooth': minor
---

Pick an agent by what it is doing and message it. The list shows every coding agent running on your machine, with a title, a short summary and whether it is working, and you can search it.

- **Claude Code:** type `/msg`, or click ✉ Agents above the prompt. Replies show there too.
- **OpenCode 2:** the same, with ✉ Agents below the prompt. OpenCode 2 sessions can now receive agent mail as well. The old plugin did not load in OpenCode 2.
- **Codex and any terminal:** run `th msg`.

Summaries come from Claude Code's own recaps, or from the model you have routed to `summarize`, or from Haiku in Claude Code. `th msg agents` prints the same list for scripts and agents.

Run `th harness enable all` to get this.
