---
'@smooai/smooth': minor
---

**`/th-clear` is gone.** Claude Code and Codex now compact long sessions by themselves, so agents no longer suggest clearing. `/th-handoff` still moves work to a fresh session. The settings `harness.context_suggest`, `harness.context_suggests` and `harness.context_reset` and the command `th harness handoff` are removed too; old settings files that still have them keep working. The context meter in the status line now turns yellow when compaction is near and red once it is due.
