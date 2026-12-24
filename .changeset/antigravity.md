---
'@smooai/smooth': minor
---

`th` now supports Google's Antigravity CLI (`agy`). `th harness enable antigravity` connects it to `th`'s tools, pearls and agent messages, and SmoothFlow can start, prompt, approve and resume its sessions. This replaces the Gemini CLI setup, whose old hooks are removed.

- **Messages:** text from another agent reaches an Antigravity session within a few seconds, even when it is idle, without touching anything you were typing. Its sessions show up in `th msg` with a title and what they are doing.
- **Permissions:** `enable` lets `agy` run `th msg` and `th agent` outside its sandbox without asking, because the sandbox hides the mailbox. `th harness disable antigravity` takes that back.
- **Fix:** `th harness enable` now moves on to a newer version of the Claude Code plugin instead of installing the one it used last time.
