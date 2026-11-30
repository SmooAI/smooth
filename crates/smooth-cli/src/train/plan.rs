//! The decisions of a train, as pure functions: which PRs ride and in what
//! order, which are dropped for conflicting, and which one broke a failing
//! train. Nothing here touches git, `gh` or the filesystem. The callers pass
//! closures for "apply this PR" and "verify this set", so every rule is tested
//! without a repository.

use crate::attest::PrInfo;

/// A PR as typed on the command line: `123`, `#123` or a URL ending in
/// `/pull/123`.
pub fn parse_pr_ref(raw: &str) -> Option<u64> {
    let s = raw.trim().trim_end_matches('/');
    let tail = s.rsplit_once("/pull/").map_or(s, |(_, n)| n);
    tail.strip_prefix('#').unwrap_or(tail).parse().ok().filter(|n| *n > 0)
}

/// The train's order: the order given, each PR once. `Err` names the first
/// argument that is not a PR.
pub fn order(refs: &[String]) -> Result<Vec<u64>, String> {
    let mut out = Vec::new();
    for raw in refs {
        let n = parse_pr_ref(raw).ok_or_else(|| raw.clone())?;
        if !out.contains(&n) {
            out.push(n);
        }
    }
    Ok(out)
}

/// The subject GitHub gives a squash merge.
pub fn squash_title(title: &str, number: u64) -> String {
    format!("{} (#{number})", title.trim())
}

/// Whether a PR may ride: open, not a draft, aimed at the default branch, and
/// every `ci-attest/*` status on its head is `success` (and there is at least
/// one). `Err` is the reason, phrased to follow "#N ".
pub fn eligibility(pr: &PrInfo, default_branch: &str, attestations: &[(String, String)]) -> Result<(), String> {
    if pr.state != "OPEN" {
        return Err(format!("is {}, not open", pr.state.to_lowercase()));
    }
    if pr.is_draft {
        return Err("is a draft".into());
    }
    if pr.base_branch != default_branch {
        return Err(format!("targets {}, not {default_branch}", pr.base_branch));
    }
    let head = pr.head_sha.get(..7).unwrap_or(&pr.head_sha);
    if attestations.is_empty() {
        return Err(format!("has no ci-attest/* status on its head {head}: run `th attest --all` on it first"));
    }
    if let Some((check, state)) = attestations.iter().find(|(_, state)| state != "success") {
        return Err(format!("has ci-attest/{check} = {state} on its head {head}"));
    }
    Ok(())
}

/// The PRs that applied cleanly, and the ones that conflicted, both in order.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Assembly {
    pub applied: Vec<u64>,
    pub conflicted: Vec<u64>,
}

/// Apply each PR in order on top of the ones before it. `apply` returns false
/// when the PR conflicts, and must leave the tree as it was before the call;
/// that PR is dropped and the rest continue.
pub fn assemble(prs: &[u64], mut apply: impl FnMut(u64) -> bool) -> Assembly {
    let mut out = Assembly::default();
    for &pr in prs {
        if apply(pr) {
            out.applied.push(pr);
        } else {
            out.conflicted.push(pr);
        }
    }
    out
}

/// One verification of a set of PRs on the combined tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    /// A check failed (or the set could not be assembled). The text says which.
    Fail(String),
    /// The checks could not run, so nothing is known about the set.
    Blocked(String),
}

/// What bisecting a failed train found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Bisection {
    /// PRs that passed the checks TOGETHER, in train order. Safe to land.
    pub landable: Vec<u64>,
    /// PRs that break the train, each with the failure it caused.
    pub culprits: Vec<(u64, String)>,
    /// PRs nothing is known about, because the checks stopped being runnable.
    pub undetermined: Vec<u64>,
    /// Why the search stopped early, when it did.
    pub blocked: Option<String>,
}

/// Find what broke a train. `prs` failed together for `reason`; `verify` runs
/// the checks on any subset (in train order).
///
/// The list is halved, and each half is verified ON TOP OF the PRs already
/// known to pass, never alone. So the result is a set that passed as one tree,
/// and a PR that only breaks next to another one is still found (the later of
/// the pair is the one reported). Cost: about `log2(n)` runs per culprit.
///
/// The base branch is assumed green: a single PR that fails is the culprit
/// without the base being re-checked.
pub fn bisect(prs: &[u64], reason: &str, verify: impl FnMut(&[u64]) -> Verdict) -> Bisection {
    let mut search = Search {
        verify,
        found: Bisection::default(),
    };
    search.isolate(prs, reason);
    search.found
}

struct Search<F> {
    verify: F,
    found: Bisection,
}

impl<F: FnMut(&[u64]) -> Verdict> Search<F> {
    /// Verify the known-good PRs plus `extra`.
    fn test(&mut self, extra: &[u64]) -> Verdict {
        let mut set = self.found.landable.clone();
        set.extend_from_slice(extra);
        (self.verify)(&set)
    }

    fn stop(&mut self, why: String, unknown: &[u64]) {
        self.found.blocked.get_or_insert(why);
        self.found.undetermined.extend_from_slice(unknown);
    }

    /// Invariant on entry: `landable` passes together, and `landable` plus
    /// `candidates` fails for `reason`.
    fn isolate(&mut self, candidates: &[u64], reason: &str) {
        if self.found.blocked.is_some() {
            self.found.undetermined.extend_from_slice(candidates);
            return;
        }
        if let [only] = candidates {
            self.found.culprits.push((*only, reason.to_string()));
            return;
        }
        let (left, right) = candidates.split_at(candidates.len() / 2);
        match self.test(left) {
            // The failure needs something in `right`.
            Verdict::Pass => {
                self.found.landable.extend_from_slice(left);
                self.isolate(right, reason);
            }
            Verdict::Fail(why) => {
                self.isolate(left, &why);
                if self.found.blocked.is_some() {
                    self.found.undetermined.extend_from_slice(right);
                    return;
                }
                // `right` may hold a second culprit, or be clean.
                match self.test(right) {
                    Verdict::Pass => self.found.landable.extend_from_slice(right),
                    Verdict::Fail(why) => self.isolate(right, &why),
                    Verdict::Blocked(why) => self.stop(why, right),
                }
            }
            Verdict::Blocked(why) => self.stop(why, candidates),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;

    fn pr(state: &str, draft: bool, base: &str) -> PrInfo {
        PrInfo {
            number: 7,
            title: "t".into(),
            state: state.into(),
            is_draft: draft,
            head_sha: "0123456789abcdef".into(),
            base_branch: base.into(),
            url: String::new(),
        }
    }

    fn green() -> Vec<(String, String)> {
        vec![("lint".into(), "success".into()), ("rust".into(), "success".into())]
    }

    #[test]
    fn pr_refs_parse_in_every_spelling() {
        assert_eq!(parse_pr_ref("12"), Some(12));
        assert_eq!(parse_pr_ref("#12"), Some(12));
        assert_eq!(parse_pr_ref(" 12 "), Some(12));
        assert_eq!(parse_pr_ref("https://github.com/o/r/pull/12"), Some(12));
        assert_eq!(parse_pr_ref("https://github.com/o/r/pull/12/"), Some(12));
    }

    #[test]
    fn things_that_are_not_prs_do_not_parse() {
        for bad in ["", "0", "#", "abc", "-3", "12abc", "feature/12", "https://github.com/o/r/pull/12/files", "1.5"] {
            assert_eq!(parse_pr_ref(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn order_is_the_order_given_with_duplicates_removed() {
        let refs: Vec<String> = ["3", "#1", "3", "https://x/pull/2", "1"].iter().map(ToString::to_string).collect();
        assert_eq!(order(&refs), Ok(vec![3, 1, 2]));
    }

    #[test]
    fn order_names_the_argument_that_is_not_a_pr() {
        let refs: Vec<String> = ["3", "main", "x"].iter().map(ToString::to_string).collect();
        assert_eq!(order(&refs), Err("main".to_string()));
        assert_eq!(order(&[]), Ok(Vec::new()));
    }

    #[test]
    fn the_squash_title_is_githubs() {
        assert_eq!(squash_title("Fix the thing", 42), "Fix the thing (#42)");
        assert_eq!(squash_title("  padded \n", 1), "padded (#1)");
    }

    #[test]
    fn an_open_attested_pr_rides() {
        assert_eq!(eligibility(&pr("OPEN", false, "main"), "main", &green()), Ok(()));
    }

    #[test]
    fn closed_merged_and_draft_prs_are_refused() {
        assert_eq!(eligibility(&pr("MERGED", false, "main"), "main", &green()), Err("is merged, not open".into()));
        assert_eq!(eligibility(&pr("CLOSED", false, "main"), "main", &green()), Err("is closed, not open".into()));
        assert_eq!(eligibility(&pr("OPEN", true, "main"), "main", &green()), Err("is a draft".into()));
    }

    #[test]
    fn a_pr_aimed_at_another_branch_is_refused() {
        let why = eligibility(&pr("OPEN", false, "release"), "main", &green()).unwrap_err();
        assert_eq!(why, "targets release, not main");
    }

    #[test]
    fn a_pr_with_no_attestation_is_refused() {
        let why = eligibility(&pr("OPEN", false, "main"), "main", &[]).unwrap_err();
        assert!(why.starts_with("has no ci-attest/* status on its head 0123456"), "{why}");
    }

    #[test]
    fn any_attestation_that_is_not_success_refuses_the_pr() {
        for state in ["failure", "error", "pending"] {
            let statuses = vec![("lint".to_string(), "success".to_string()), ("rust".to_string(), state.to_string())];
            let why = eligibility(&pr("OPEN", false, "main"), "main", &statuses).unwrap_err();
            assert_eq!(why, format!("has ci-attest/rust = {state} on its head 0123456"));
        }
    }

    #[test]
    fn a_conflicting_pr_is_dropped_and_the_rest_continue() {
        let mut seen = Vec::new();
        let a = assemble(&[1, 2, 3, 4], |n| {
            seen.push(n);
            n != 2
        });
        assert_eq!(a.applied, vec![1, 3, 4]);
        assert_eq!(a.conflicted, vec![2]);
        assert_eq!(seen, vec![1, 2, 3, 4], "every PR is tried, in order");
    }

    #[test]
    fn assembling_nothing_is_nothing() {
        assert_eq!(assemble(&[], |_| true), Assembly::default());
        let all_conflict = assemble(&[1, 2], |_| false);
        assert_eq!((all_conflict.applied, all_conflict.conflicted), (vec![], vec![1, 2]));
    }

    /// A verifier where a set fails exactly when it holds a PR from `bad`.
    fn fails_on(bad: &[u64]) -> impl FnMut(&[u64]) -> Verdict + '_ {
        move |set| {
            set.iter()
                .find(|n| bad.contains(n))
                .map_or(Verdict::Pass, |n| Verdict::Fail(format!("#{n} is bad")))
        }
    }

    #[test]
    fn a_single_failing_pr_is_the_culprit_without_another_run() {
        let mut runs = 0;
        let b = bisect(&[5], "lint failed", |_| {
            runs += 1;
            Verdict::Pass
        });
        assert_eq!(b.culprits, vec![(5, "lint failed".to_string())]);
        assert!(b.landable.is_empty());
        assert_eq!(runs, 0);
    }

    #[test]
    fn one_culprit_among_many_is_isolated_and_the_rest_land() {
        let b = bisect(&[1, 2, 3, 4, 5, 6, 7, 8], "x", fails_on(&[6]));
        assert_eq!(b.landable, vec![1, 2, 3, 4, 5, 7, 8]);
        assert_eq!(b.culprits.iter().map(|(n, _)| *n).collect::<Vec<_>>(), vec![6]);
        assert!(b.undetermined.is_empty() && b.blocked.is_none());
    }

    /// Every set of independent culprits in trains of up to seven PRs: the
    /// culprits are exactly the bad PRs, the rest land in order, and the set
    /// declared landable was verified as one tree.
    #[test]
    fn every_combination_of_culprits_is_found() {
        for n in 1..=7_u64 {
            let prs: Vec<u64> = (1..=n).collect();
            for mask in 1..(1_u64 << n) {
                let bad: Vec<u64> = prs.iter().copied().filter(|p| mask & (1 << (p - 1)) != 0).collect();
                let good: Vec<u64> = prs.iter().copied().filter(|p| !bad.contains(p)).collect();
                let mut passed: Vec<Vec<u64>> = Vec::new();
                let mut inner = fails_on(&bad);
                let b = bisect(&prs, "x", |set| {
                    let v = inner(set);
                    if v == Verdict::Pass {
                        passed.push(set.to_vec());
                    }
                    v
                });
                assert_eq!(b.landable, good, "n={n} bad={bad:?}");
                assert_eq!(b.culprits.iter().map(|(p, _)| *p).collect::<Vec<_>>(), bad, "n={n} bad={bad:?}");
                assert!(
                    good.is_empty() || passed.contains(&good),
                    "n={n} bad={bad:?}: the landable set never ran together"
                );
            }
        }
    }

    #[test]
    fn a_pr_that_only_breaks_next_to_another_is_found() {
        // 2 and 5 each pass alone and fail together.
        let b = bisect(&[1, 2, 3, 4, 5, 6], "x", |set| {
            if set.contains(&2) && set.contains(&5) {
                Verdict::Fail("2+5".into())
            } else {
                Verdict::Pass
            }
        });
        assert_eq!(b.landable, vec![1, 2, 3, 4, 6]);
        assert_eq!(b.culprits, vec![(5, "2+5".to_string())], "the later of the pair is dropped");
    }

    #[test]
    fn the_culprit_carries_the_reason_of_the_run_that_caught_it() {
        let b = bisect(&[1, 2, 3, 4], "whole train failed", |set| {
            if set.contains(&1) {
                Verdict::Fail("lint failed".into())
            } else if set.contains(&4) {
                Verdict::Fail("rust failed".into())
            } else {
                Verdict::Pass
            }
        });
        assert_eq!(b.culprits, vec![(1, "lint failed".to_string()), (4, "rust failed".to_string())]);
        assert_eq!(b.landable, vec![2, 3]);
    }

    #[test]
    fn checks_that_stop_running_leave_the_rest_undetermined_not_guilty() {
        let mut runs = 0;
        let b = bisect(&[1, 2, 3, 4], "x", |_| {
            runs += 1;
            if runs == 1 {
                Verdict::Pass
            } else {
                Verdict::Blocked("no slot".into())
            }
        });
        // [1,2] passed; then testing [1,2,3] was blocked.
        assert_eq!(b.landable, vec![1, 2]);
        assert!(b.culprits.is_empty(), "nothing was proven against 3 or 4");
        assert_eq!(b.undetermined, vec![3, 4]);
        assert_eq!(b.blocked.as_deref(), Some("no slot"));
    }

    #[test]
    fn a_block_on_the_first_run_clears_nobody() {
        let b = bisect(&[1, 2, 3], "x", |_| Verdict::Blocked("busy".into()));
        assert!(b.landable.is_empty() && b.culprits.is_empty());
        assert_eq!(b.undetermined, vec![1, 2, 3]);
    }

    #[test]
    fn a_block_after_a_culprit_keeps_the_culprit_and_marks_the_rest_unknown() {
        let mut runs = 0;
        let b = bisect(&[1, 2, 3, 4], "x", |set| {
            runs += 1;
            match runs {
                1 => Verdict::Fail("left".into()), // [1,2]
                2 => {
                    assert_eq!(set, [1]);
                    Verdict::Fail("one".into())
                }
                _ => Verdict::Blocked("busy".into()),
            }
        });
        // [1,2] failed, [1] failed so 1 is a culprit, then [2] was blocked.
        assert_eq!(b.culprits, vec![(1, "one".to_string())]);
        assert_eq!(b.undetermined, vec![2, 3, 4]);
        assert!(b.landable.is_empty());
    }
}
