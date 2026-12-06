---
'@smooai/smooth': minor
---

`th train run <pr>… [--confirm] [--json]` verifies several already-attested PRs as one tree and lands them back to back, so post-merge workflows fire once per burst. The PRs are squash-merged in order onto a throwaway worktree of the default branch and the repo's attest checks run once on the result, through the ci-queue and the reuse ledger. A PR that conflicts is dropped; a failing train is bisected to the PR that broke it and the rest still land. Without `--confirm` the run previews and merges nothing. The train branch is never pushed and no status is posted for it. `th train status` shows the running train or the last result.
