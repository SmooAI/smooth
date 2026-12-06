---
status: Accepted
date: 2026-11-30
jira: SMOODEV-4288
pearl: th-a41fcb
---

# ADR-017 — `th train`: verify N attested PRs as one local tree, then land them back to back

## Status

Accepted (2026-11-30, SMOODEV-4288).

## Context

CI in the repos that use `th attest` is attest-first: the heavy checks run on
the developer's machine, and a `ci-attest/<check>` status on the PR head lets
the workflow skip the row. That made the per-PR cost small. Two costs remain,
and both are per merge:

- **Every merge starts the post-merge workflows.** In smooai a push to `main`
  builds images and runs a release job on paid runners. Five PRs merged over
  ten minutes start that five times. With a concurrency group on the workflow,
  five merges inside a minute become one or two runs.
- **Nothing runs the PRs together.** Each PR was attested against its own
  branch. Two PRs that pass alone can fail together, and today the default
  branch finds out after the merge.

GitHub's merge queue addresses both, but it verifies on hosted runners: it
moves the heavy checks back to the place attestation took them away from.

## Decision

Add `th train run <pr>… [--confirm] [--json]` and `th train status`. The train
does locally what a merge queue does remotely.

### Flow

1. Resolve each PR with `gh`. It rides only if it is open, not a draft, aimed
   at the default branch, and every `ci-attest/*` status on its head is
   `success`, with at least one present.
2. Create a throwaway worktree on `train/<timestamp>` from a freshly fetched
   `origin/<default>`. Apply each PR in the order given with
   `git merge --squash`, committed as `<title> (#N)`. A PR that conflicts is
   dropped and the rest continue.
3. Run the repo's `scripts/ci/*.sh` checks once on the combined tree, through
   the ci-queue and the reuse ledger.
4. With `--confirm`, `gh pr merge <#> --squash --match-head-commit <sha>` for
   each PR that passed, in order, without waiting between them. Without it the
   run previews (CLI-Spec §3).
5. If the tree fails, bisect to the PR that broke it and land the rest.

### Choices

- **Nothing is published for the train.** The branch is never pushed and no
  status is posted. The train answers one question locally. The PRs merge as
  themselves and keep their normal "Merged" state, so nothing downstream needs
  to learn a new kind of commit.
- **`--match-head-commit` on every merge.** The commit that was verified is the
  commit that lands. A push to the PR after the train resolved it makes the
  merge fail instead of landing unverified code.
- **Attest's runner is reused, not copied.** `attest::run` was split so that
  "run these checks on this tree and return verdicts" (`attest::verify_tree`)
  is callable without the push and status steps. The train gets the queue
  slots, the cargo lock, the overload distrust, the preflight filters and the
  ledger for free, and attest's behaviour is unchanged.
- **Passes on a train tree are recorded in the ledger.** A pass is a fact
  about a check's inputs. Recording it lets bisection steps and the next
  attest of a rebased PR reuse it. This is the one place the ledger holds a
  pass GitHub has no status for; reuse still requires the recorded commit to
  exist locally and the changed paths to be ones the check does not read.
- **Bisection verifies each half on top of what already passed.** Verifying
  each half alone would miss a PR that only fails next to another one, and
  would land a set that never ran as one tree. `plan::bisect` keeps a growing
  known-good set and tests `good + half`. The set it returns passed together,
  and of two PRs that only fail together the later one is reported. Cost is
  about `log2(n)` runs per culprit.
- **Decisions are pure functions.** Ordering, eligibility, conflict drop and
  bisection live in `train/plan.rs` and take closures for "apply" and
  "verify". They are tested without git, including every combination of
  culprits for trains of up to seven PRs.
- **A refused merge stops the PRs behind it.** They were verified with the PR
  that did not merge, not without it.
- **Cleanup is a `Drop`.** The worktree and branch are removed on every path
  out. A killed train leaves a state file with a dead pid; the next run
  removes what it left. One train per repo at a time.
- **Local checks only.** `[remote]` routing in `.smooth/attest.toml` is not
  used: delegation publishes `refs/attest/<sha>`, and the train does not push.

## Consequences

- A burst of N PRs costs one local verification (often less, through the
  ledger) and one or two post-merge runs, when the workflow has a concurrency
  group.
- The default branch stops being the first place a combination runs.
- A row that normally runs on a build box runs locally on the train, unless
  its pass carries over. On a busy laptop that row can end as "could not run"
  (97), and the train then lands nothing. Remote delegation for trains is a
  follow-up.
- The base branch is assumed green. If it is red, a lone PR is reported as the
  culprit.
- The eligibility rule is strict: a PR that went through `ci:full` instead of
  attesting has no `ci-attest/*` status and is refused, and so is a PR with a
  red attest row that CI later ran green.
- `gh pr merge` calls are sequential, not atomic. If the second of three is
  refused, the first has landed.

## Alternatives considered

- **GitHub merge queue.** Verifies on hosted runners, which is the cost this
  removes.
- **Push the train branch and merge it as one PR.** One post-merge run, but
  the PRs would show as closed, not merged, and a new PR would need its own
  CI.
- **Bisect each half independently.** Simpler, but wrong for interacting PRs
  (see above).
