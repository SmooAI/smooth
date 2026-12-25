---
'@smooai/smooth': patch
---

The worktree guard no longer refuses a commit in another repo's worktree. A session started in one repo can now commit on a feature branch of a second one; `main` stays protected in both.
