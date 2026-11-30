//! `th train` end to end against a real git repository: a bare origin, a clone,
//! stub check scripts and a stub `gh` that records every call. Nothing here
//! touches the network, the machine's ci-queue or the real credit ledger.
#![allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::attest::Ledger;
use crate::ci_queue;

/// Never reports pressure, so only slots decide admission here.
struct NoPressure;
impl ci_queue::pressure::Probe for NoPressure {
    fn read(&self, _: &[PathBuf]) -> ci_queue::pressure::Readings {
        ci_queue::pressure::Readings::default()
    }
}

fn test_queue(dir: &Path) -> ci_queue::Queue {
    let mut c = ci_queue::config::Config::default();
    c.run.poll_ms = 10;
    c.run.max_wait_secs = 1;
    c.run.note_every_secs = 3600;
    c.run.qos = ci_queue::config::Qos::Normal;
    c.budget.enabled = false;
    ci_queue::Queue::at(dir.join("ci-queue"), c, Arc::new(NoPressure)).with_cargo_target(dir.join("cargo-target"))
}

/// An executable bash script `name` in `dir`.
fn test_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    fs::write(&path, format!("#!/usr/bin/env bash\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

struct Fixture {
    tmp: tempfile::TempDir,
    root: PathBuf,
    calls: PathBuf,
    /// One line per run of the `lint` check.
    runs: PathBuf,
    sys: Sys,
}

fn run_git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A repo with one check, `lint`, that fails when any top-level `*.txt` holds
/// the word BROKEN. So a PR is "good" or "bad" by the file it adds.
fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let origin = tmp.path().join("origin.git");
    let root = tmp.path().join("repo");
    let calls = tmp.path().join("calls.txt");
    let runs = tmp.path().join("check-runs.txt");
    let bin = tmp.path().join("bin");
    for dir in ["bin", "prs", "statuses", "merge-fails"] {
        fs::create_dir_all(tmp.path().join(dir)).unwrap();
    }

    run_git(tmp.path(), &["init", "-q", "--bare", origin.to_str().unwrap()]);
    run_git(tmp.path(), &["clone", "-q", origin.to_str().unwrap(), root.to_str().unwrap()]);
    fs::create_dir_all(root.join("scripts/ci")).unwrap();
    fs::write(root.join("f"), "x\n").unwrap();
    test_script(
        &root.join("scripts/ci"),
        "lint.sh",
        &format!(
            r#"echo run >> '{runs}'
for f in "$CI_REPO_ROOT"/*.txt; do
  grep -qs BROKEN "$f" && exit 1
done
exit 0"#,
            runs = runs.display()
        ),
    );
    run_git(&root, &["add", "-A"]);
    run_git(&root, &["commit", "-qm", "init"]);
    run_git(&root, &["push", "-q", "origin", "HEAD:main"]);
    run_git(&root, &["fetch", "-q", "origin"]);

    let gh = test_script(
        &bin,
        "gh",
        &format!(
            r#"
echo "$*" >> '{calls}'
case "$1 $2" in
  "pr view")  cat '{dir}'/prs/"$3".json; exit $? ;;
  "pr merge") [ -e '{dir}'/merge-fails/"$3" ] && {{ echo "pull request is not mergeable" >&2; exit 1; }}; exit 0 ;;
esac
case "$*" in
  *nameWithOwner*)    echo fake/repo ;;
  *defaultBranchRef*) echo main ;;
  *commits*)
    sha="${{2#/repos/fake/repo/commits/}}"; sha="${{sha%/status}}"
    cat '{dir}'/statuses/"$sha".json 2>/dev/null || echo '{{"statuses":[]}}' ;;
esac
exit 0
"#,
            calls = calls.display(),
            dir = tmp.path().display()
        ),
    );
    let uptime = test_script(&bin, "uptime", "echo '21:30  up 49 mins, 17 users, load averages: 1.00 1.00 1.00'");

    let sys = Sys {
        gh: gh.into(),
        uptime: uptime.into(),
        docker: tmp.path().join("no-docker").into(),
        cores: 12,
        normalize_path: false,
        overload_retry_wait: Duration::ZERO,
        overload_poll: Duration::from_millis(50),
        queue: test_queue(tmp.path()),
        ledger: Some(Ledger::new(tmp.path().join("credits.db"), Duration::from_secs(3600))),
        progress_to_stderr: true,
        ..Sys::default()
    };
    Fixture { tmp, root, calls, runs, sys }
}

impl Fixture {
    /// An open, attested PR `number` that writes `content` to `file`. Returns
    /// its head SHA.
    fn pr(&self, number: u64, file: &str, content: &str) -> String {
        let branch = format!("pr-{number}");
        run_git(&self.root, &["checkout", "-q", "-B", &branch, "origin/main"]);
        fs::write(self.root.join(file), content).unwrap();
        run_git(&self.root, &["add", "-A"]);
        run_git(&self.root, &["commit", "-qm", &format!("work on {number}")]);
        run_git(&self.root, &["push", "-q", "-f", "origin", &branch]);
        let sha = run_git(&self.root, &["rev-parse", "HEAD"]);
        run_git(&self.root, &["checkout", "-q", "--detach", "origin/main"]);
        self.describe(number, &sha, "OPEN", false, "main");
        self.statuses(&sha, &[("lint", "success")]);
        sha
    }

    fn describe(&self, number: u64, sha: &str, state: &str, draft: bool, base: &str) {
        let json = serde_json::json!({
            "number": number, "title": format!("Change {number}"), "state": state, "isDraft": draft,
            "headRefOid": sha, "baseRefName": base, "url": format!("https://example.test/pull/{number}"),
        });
        fs::write(self.tmp.path().join(format!("prs/{number}.json")), json.to_string()).unwrap();
    }

    fn statuses(&self, sha: &str, statuses: &[(&str, &str)]) {
        let list: Vec<_> = statuses
            .iter()
            .map(|(check, state)| serde_json::json!({ "context": format!("ci-attest/{check}"), "state": state }))
            .collect();
        fs::write(
            self.tmp.path().join(format!("statuses/{sha}.json")),
            serde_json::json!({ "statuses": list }).to_string(),
        )
        .unwrap();
    }

    fn args(prs: &[u64], flags: &[&str]) -> RunArgs {
        RunArgs {
            prs: prs.iter().map(ToString::to_string).collect(),
            confirm: flags.contains(&"--confirm"),
            skip_checks: flags.contains(&"--skip-checks"),
            no_reuse: flags.contains(&"--no-reuse"),
            json: true,
        }
    }

    /// Run a train; returns the exit code and the report it recorded.
    fn train(&self, prs: &[u64], flags: &[&str]) -> (i32, Report) {
        fs::write(&self.calls, "").unwrap();
        let code = run(&Self::args(prs, flags), &self.sys, &self.root).unwrap();
        let state = read_state(&state_path(&self.root).unwrap()).unwrap();
        assert!(state.finished_at.is_some(), "a finished train says so");
        let report = state.report.unwrap();
        assert_eq!(report.exit, code);
        self.assert_clean();
        (code, report)
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(&self.calls).unwrap_or_default().lines().map(ToString::to_string).collect()
    }

    /// The PRs `gh pr merge` was called for, in call order.
    fn merged(&self) -> Vec<u64> {
        self.calls()
            .iter()
            .filter_map(|l| l.strip_prefix("pr merge "))
            .map(|rest| rest.split_whitespace().next().unwrap().parse().unwrap())
            .collect()
    }

    fn check_runs(&self) -> usize {
        fs::read_to_string(&self.runs).unwrap_or_default().lines().count()
    }

    /// No train branch, no extra worktree, no train directory: on EVERY path.
    fn assert_clean(&self) {
        assert_eq!(run_git(&self.root, &["branch", "--list", "train/*"]), "", "a train branch was left behind");
        assert_eq!(
            run_git(&self.root, &["worktree", "list"]).lines().count(),
            1,
            "a train worktree was left behind"
        );
        let stray: Vec<_> = fs::read_dir(self.tmp.path())
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains("-train-"))
            .collect();
        assert!(stray.is_empty(), "train directories left behind: {stray:?}");
    }
}

fn states(report: &Report) -> Vec<(u64, PrState)> {
    report.prs.iter().map(|p| (p.number, p.state)).collect()
}

fn reason(report: &Report, number: u64) -> String {
    report.prs.iter().find(|p| p.number == number).unwrap().reason.clone().unwrap_or_default()
}

// ── the happy path ──────────────────────────────────────────────────────────

#[test]
fn a_passing_train_lands_every_pr_in_order_after_one_check_run() {
    let f = fixture();
    let heads: Vec<String> = [3, 1, 2].iter().map(|n| f.pr(*n, &format!("{n}.txt"), "fine\n")).collect();
    let (code, report) = f.train(&[3, 1, 2], &["--confirm"]);

    assert_eq!(code, 0);
    assert_eq!(report.verdict, "pass");
    assert_eq!(report.verification_runs, 1);
    assert_eq!(f.check_runs(), 1, "the checks run once for the whole train, not once per PR");
    assert_eq!(states(&report), vec![(3, PrState::Landed), (1, PrState::Landed), (2, PrState::Landed)]);
    assert_eq!(f.merged(), vec![3, 1, 2], "merged in the order given");
    for (n, head) in [3, 1, 2].iter().zip(&heads) {
        let expected = format!("pr merge {n} --repo fake/repo --squash --match-head-commit {head}");
        assert!(f.calls().contains(&expected), "missing `{expected}` in {:?}", f.calls());
    }
}

#[test]
fn a_preview_verifies_but_merges_nothing() {
    let f = fixture();
    f.pr(1, "a.txt", "fine\n");
    f.pr(2, "b.txt", "fine\n");
    let (code, report) = f.train(&[1, 2], &[]);

    assert_eq!(code, 0);
    assert_eq!(states(&report), vec![(1, PrState::Ready), (2, PrState::Ready)]);
    assert!(!report.confirmed);
    assert_eq!(f.check_runs(), 1, "a preview still verifies the train");
    assert!(f.merged().is_empty(), "no --confirm, no `gh pr merge`: {:?}", f.calls());
    let text = render(&report);
    assert!(text.contains("Nothing was merged. --confirm would squash-merge #1 #2"), "{text}");
}

#[test]
fn nothing_is_pushed_and_no_status_is_posted_for_the_train() {
    let f = fixture();
    f.pr(1, "a.txt", "fine\n");
    let before = run_git(&f.root, &["ls-remote", "origin"]);
    let (code, _) = f.train(&[1], &["--confirm"]);
    assert_eq!(code, 0);
    assert_eq!(run_git(&f.root, &["ls-remote", "origin"]), before, "the train touched the remote's refs");
    assert!(!f.calls().iter().any(|l| l.contains("-X POST")), "a status was posted: {:?}", f.calls());
}

// ── who rides ───────────────────────────────────────────────────────────────

#[test]
fn prs_that_are_not_open_drafts_or_not_attested_are_refused() {
    let f = fixture();
    f.pr(1, "a.txt", "fine\n");
    let draft = f.pr(2, "b.txt", "fine\n");
    f.describe(2, &draft, "OPEN", true, "main");
    let bare = f.pr(3, "c.txt", "fine\n");
    f.statuses(&bare, &[]);
    let red = f.pr(4, "d.txt", "fine\n");
    f.statuses(&red, &[("lint", "failure")]);
    let merged = f.pr(5, "e.txt", "fine\n");
    f.describe(5, &merged, "MERGED", false, "main");
    let stacked = f.pr(6, "g.txt", "fine\n");
    f.describe(6, &stacked, "OPEN", false, "pr-1");

    let (code, report) = f.train(&[1, 2, 3, 4, 5, 6, 7], &["--confirm"]);

    assert_eq!(code, 1, "a refused PR is not a clean run");
    assert_eq!(
        states(&report),
        vec![
            (1, PrState::Landed),
            (2, PrState::Refused),
            (3, PrState::Refused),
            (4, PrState::Refused),
            (5, PrState::Refused),
            (6, PrState::Refused),
            (7, PrState::Refused),
        ]
    );
    assert_eq!(reason(&report, 2), "is a draft");
    assert!(reason(&report, 3).starts_with("has no ci-attest/* status"), "{}", reason(&report, 3));
    assert!(reason(&report, 4).starts_with("has ci-attest/lint = failure"), "{}", reason(&report, 4));
    assert_eq!(reason(&report, 5), "is merged, not open");
    assert_eq!(reason(&report, 6), "targets pr-1, not main");
    assert!(reason(&report, 7).starts_with("could not be read"), "#7 does not exist: {}", reason(&report, 7));
    assert_eq!(f.merged(), vec![1], "only the PR that rode was merged");
}

#[test]
fn a_train_with_no_rider_creates_nothing_and_runs_nothing() {
    let f = fixture();
    let sha = f.pr(1, "a.txt", "fine\n");
    f.statuses(&sha, &[]);
    let (code, report) = f.train(&[1], &["--confirm"]);
    assert_eq!(code, 1);
    assert_eq!(report.verdict, "empty");
    assert_eq!(report.branch, None);
    assert_eq!(f.check_runs(), 0);
    assert!(f.merged().is_empty());
}

#[test]
fn a_head_that_cannot_be_fetched_is_refused() {
    let f = fixture();
    let ghost = "0123456789abcdef0123456789abcdef01234567";
    f.describe(1, ghost, "OPEN", false, "main");
    f.statuses(ghost, &[("lint", "success")]);
    f.pr(2, "b.txt", "fine\n");
    let (code, report) = f.train(&[1, 2], &[]);
    assert_eq!(code, 1);
    assert_eq!(states(&report), vec![(1, PrState::Refused), (2, PrState::Ready)]);
    assert!(reason(&report, 1).contains("could not be fetched"), "{}", reason(&report, 1));
}

#[test]
fn a_head_that_is_not_an_object_id_never_reaches_git() {
    let f = fixture();
    for hostile in ["--upload-pack=touch pwned", "main", "", "0123abc"] {
        let pr = PrInfo {
            number: 1,
            title: "t".into(),
            state: "OPEN".into(),
            is_draft: false,
            head_sha: hostile.into(),
            base_branch: "main".into(),
            url: String::new(),
        };
        assert!(!fetch_head(&f.root, &pr), "{hostile:?}");
    }
    assert!(!f.root.join("pwned").exists());
}

// ── conflicts ───────────────────────────────────────────────────────────────

#[test]
fn a_conflicting_pr_is_dropped_and_the_rest_land() {
    let f = fixture();
    f.pr(1, "f", "one\n");
    f.pr(2, "f", "two\n"); // same line as #1
    f.pr(3, "c.txt", "fine\n");
    let (code, report) = f.train(&[1, 2, 3], &["--confirm"]);

    assert_eq!(code, 1);
    assert_eq!(states(&report), vec![(1, PrState::Landed), (2, PrState::Conflict), (3, PrState::Landed)]);
    assert_eq!(report.verdict, "pass", "the train that remained passed");
    assert_eq!(f.merged(), vec![1, 3]);
    assert_eq!(f.check_runs(), 1);
}

#[test]
fn a_train_where_every_pr_conflicts_is_empty() {
    let f = fixture();
    f.pr(1, "f", "one\n");
    // main moves under it, on the same line.
    run_git(&f.root, &["checkout", "-q", "-B", "tmp-main", "origin/main"]);
    fs::write(f.root.join("f"), "moved\n").unwrap();
    run_git(&f.root, &["commit", "-qam", "main moves"]);
    run_git(&f.root, &["push", "-q", "origin", "HEAD:main"]);
    run_git(&f.root, &["checkout", "-q", "--detach", "origin/main"]);

    let (code, report) = f.train(&[1], &["--confirm"]);
    assert_eq!(code, 1);
    assert_eq!(states(&report), vec![(1, PrState::Conflict)]);
    assert_eq!(report.verdict, "empty");
    assert_eq!(f.check_runs(), 0);
    assert!(f.merged().is_empty());
}

// ── a failing train ─────────────────────────────────────────────────────────

#[test]
fn a_failing_pr_is_isolated_by_bisection_and_the_others_land() {
    let f = fixture();
    f.pr(1, "a.txt", "fine\n");
    f.pr(2, "b.txt", "BROKEN\n");
    f.pr(3, "c.txt", "fine\n");
    f.pr(4, "d.txt", "fine\n");
    let (code, report) = f.train(&[1, 2, 3, 4], &["--confirm"]);

    assert_eq!(code, 1);
    assert_eq!(report.verdict, "fail");
    assert_eq!(
        states(&report),
        vec![(1, PrState::Landed), (2, PrState::Culprit), (3, PrState::Landed), (4, PrState::Landed)]
    );
    assert_eq!(reason(&report, 2), "failed lint");
    assert_eq!(f.merged(), vec![1, 3, 4], "the culprit is not merged; the rest are, in order");
    // whole train, then [1,2] (fails), [1] (passes), [1,3,4] (passes).
    assert_eq!(report.verification_runs, 4);
    assert_eq!(f.check_runs(), 4);
}

#[test]
fn a_failing_preview_reports_the_culprit_and_merges_nothing() {
    let f = fixture();
    f.pr(1, "a.txt", "BROKEN\n");
    f.pr(2, "b.txt", "fine\n");
    let (code, report) = f.train(&[1, 2], &[]);
    assert_eq!(code, 1);
    assert_eq!(states(&report), vec![(1, PrState::Culprit), (2, PrState::Ready)]);
    assert!(f.merged().is_empty());
}

#[test]
fn a_lone_failing_pr_is_the_culprit_without_a_second_run() {
    let f = fixture();
    f.pr(1, "a.txt", "BROKEN\n");
    let (code, report) = f.train(&[1], &["--confirm"]);
    assert_eq!(code, 1);
    assert_eq!(states(&report), vec![(1, PrState::Culprit)]);
    assert_eq!(f.check_runs(), 1);
    assert!(f.merged().is_empty());
}

#[test]
fn checks_that_cannot_run_land_nothing_and_exit_97() {
    let f = fixture();
    // The check on main is replaced by one that reports a broken precondition.
    run_git(&f.root, &["checkout", "-q", "-B", "tmp-main", "origin/main"]);
    test_script(&f.root.join("scripts/ci"), "lint.sh", "exit 97");
    run_git(&f.root, &["commit", "-qam", "lint needs docker"]);
    run_git(&f.root, &["push", "-q", "origin", "HEAD:main"]);
    run_git(&f.root, &["fetch", "-q", "origin"]);
    f.pr(1, "a.txt", "fine\n");
    f.pr(2, "b.txt", "fine\n");

    let (code, report) = f.train(&[1, 2], &["--confirm"]);
    assert_eq!(code, EXIT_BLOCKED);
    assert_eq!(report.verdict, "blocked");
    assert_eq!(states(&report), vec![(1, PrState::Undetermined), (2, PrState::Undetermined)]);
    assert!(f.merged().is_empty(), "an unverified train must not land");
}

#[test]
fn a_check_that_dirties_a_tracked_file_fails_the_train() {
    let f = fixture();
    run_git(&f.root, &["checkout", "-q", "-B", "tmp-main", "origin/main"]);
    test_script(&f.root.join("scripts/ci"), "lint.sh", "echo regenerated > \"$CI_REPO_ROOT/f\"\nexit 0");
    run_git(&f.root, &["commit", "-qam", "lint regenerates f"]);
    run_git(&f.root, &["push", "-q", "origin", "HEAD:main"]);
    run_git(&f.root, &["fetch", "-q", "origin"]);
    f.pr(1, "a.txt", "fine\n");

    let (code, report) = f.train(&[1], &["--confirm"]);
    assert_eq!(code, 1);
    assert_eq!(states(&report), vec![(1, PrState::Culprit)]);
    assert!(reason(&report, 1).starts_with("a check modified tracked files"), "{}", reason(&report, 1));
    assert!(f.merged().is_empty());
}

// ── merging ─────────────────────────────────────────────────────────────────

#[test]
fn a_merge_that_fails_stops_the_prs_behind_it() {
    let f = fixture();
    for n in 1..=3 {
        f.pr(n, &format!("{n}.txt"), "fine\n");
    }
    fs::write(f.tmp.path().join("merge-fails/2"), "").unwrap();
    let (code, report) = f.train(&[1, 2, 3], &["--confirm"]);

    assert_eq!(code, 1);
    assert_eq!(states(&report), vec![(1, PrState::Landed), (2, PrState::MergeFailed), (3, PrState::NotMerged)]);
    assert!(reason(&report, 2).contains("not mergeable"), "gh's own message is kept: {}", reason(&report, 2));
    assert_eq!(f.merged(), vec![1, 2], "#3 was verified with #2, so it is not merged without it");
}

// ── the reuse ledger ────────────────────────────────────────────────────────

#[test]
fn a_second_train_of_the_same_tree_reuses_the_pass() {
    let f = fixture();
    f.pr(1, "a.txt", "fine\n");
    assert_eq!(f.train(&[1], &[]).0, 0);
    assert_eq!(f.check_runs(), 1);

    let (code, report) = f.train(&[1], &[]);
    assert_eq!(code, 0);
    assert_eq!(f.check_runs(), 1, "same inputs: the pass carries over from the ledger");
    assert!(report.checks[0].reused_from.is_some(), "{:?}", report.checks);

    assert_eq!(f.train(&[1], &["--no-reuse"]).0, 0);
    assert_eq!(f.check_runs(), 2, "--no-reuse runs it");
}

// ── --skip-checks ───────────────────────────────────────────────────────────

#[test]
fn skip_checks_reports_conflicts_and_runs_nothing() {
    let f = fixture();
    f.pr(1, "f", "one\n");
    f.pr(2, "f", "two\n");
    f.pr(3, "c.txt", "BROKEN\n");
    let (code, report) = f.train(&[1, 2, 3], &["--skip-checks"]);
    assert_eq!(code, 1, "a conflict is still reported");
    assert_eq!(report.verdict, "unchecked");
    assert_eq!(states(&report), vec![(1, PrState::Unchecked), (2, PrState::Conflict), (3, PrState::Unchecked)]);
    assert_eq!(f.check_runs(), 0);
    assert!(f.merged().is_empty());
}

#[test]
fn skip_checks_cannot_be_combined_with_confirm() {
    use clap::Parser;
    #[derive(Parser)]
    struct Wrapper {
        #[command(subcommand)]
        cmd: TrainCmd,
    }
    assert!(Wrapper::try_parse_from(["train", "run", "1", "--skip-checks", "--confirm"]).is_err());
    assert!(Wrapper::try_parse_from(["train", "run"]).is_err(), "a train needs a PR");
    let TrainCmd::Run(args) = Wrapper::try_parse_from(["train", "run", "1", "#2", "--confirm", "--json", "--no-reuse"])
        .unwrap()
        .cmd
    else {
        panic!("not a run");
    };
    assert_eq!(args.prs, vec!["1", "#2"]);
    assert!(args.confirm && args.json && args.no_reuse && !args.skip_checks);
    assert!(matches!(
        Wrapper::try_parse_from(["train", "status", "--json"]).unwrap().cmd,
        TrainCmd::Status(StatusArgs { json: true })
    ));
}

// ── usage ───────────────────────────────────────────────────────────────────

#[test]
fn an_argument_that_is_not_a_pr_is_a_usage_error_before_anything_runs() {
    let f = fixture();
    fs::write(&f.calls, "").unwrap();
    let args = RunArgs {
        prs: vec!["1".into(), "main".into()],
        ..RunArgs::default()
    };
    assert_eq!(run(&args, &f.sys, &f.root).unwrap(), EXIT_USAGE);
    assert!(f.calls().is_empty(), "gh was called: {:?}", f.calls());
    f.assert_clean();
}

#[test]
fn a_repo_with_no_checks_is_refused_unless_checks_are_skipped() {
    let f = fixture();
    run_git(&f.root, &["checkout", "-q", "-B", "tmp-main", "origin/main"]);
    run_git(&f.root, &["rm", "-q", "scripts/ci/lint.sh"]);
    run_git(&f.root, &["commit", "-qm", "no checks"]);
    run_git(&f.root, &["push", "-q", "origin", "HEAD:main"]);
    run_git(&f.root, &["fetch", "-q", "origin"]);
    f.pr(1, "a.txt", "fine\n");

    assert_eq!(run(&Fixture::args(&[1], &[]), &f.sys, &f.root).unwrap(), EXIT_USAGE);
    assert_eq!(f.train(&[1], &["--skip-checks"]).0, 0);
}

// ── one train at a time, and cleaning up after a killed one ─────────────────

fn dead_pid() -> u32 {
    let mut child = Command::new("true").spawn().unwrap();
    let pid = child.id();
    child.wait().unwrap();
    pid
}

fn unfinished(pid: u32, branch: Option<&str>, worktree: Option<&Path>) -> State {
    State {
        pid,
        started_at: now(),
        finished_at: None,
        phase: "checking".into(),
        branch: branch.map(ToString::to_string),
        worktree: worktree.map(|p| p.to_string_lossy().into_owned()),
        prs: vec![9],
        report: None,
    }
}

#[test]
fn a_second_train_in_the_same_repo_is_refused_while_one_runs() {
    let f = fixture();
    f.pr(1, "a.txt", "fine\n");
    let path = state_path(&f.root).unwrap();
    write_state(&path, &unfinished(std::process::id(), None, None));
    fs::write(&f.calls, "").unwrap();

    assert_eq!(run(&Fixture::args(&[1], &["--confirm"]), &f.sys, &f.root).unwrap(), 1);
    assert!(f.calls().is_empty(), "the refused train did work: {:?}", f.calls());
    assert_eq!(read_state(&path).unwrap().prs, vec![9], "the running train's state is untouched");
}

#[test]
fn what_a_killed_train_left_behind_is_removed_by_the_next_one() {
    let f = fixture();
    f.pr(1, "a.txt", "fine\n");
    let dir = f.tmp.path().join("repo-train-old");
    run_git(&f.root, &["worktree", "add", "-q", "-b", "train/old", dir.to_str().unwrap(), "origin/main"]);
    write_state(&state_path(&f.root).unwrap(), &unfinished(dead_pid(), Some("train/old"), Some(&dir)));

    let (code, _) = f.train(&[1], &[]); // `train` asserts the repo is clean afterwards
    assert_eq!(code, 0);
    assert!(!dir.exists());
}

// ── the worktree itself ─────────────────────────────────────────────────────

#[test]
fn squash_commits_carry_githubs_title_and_skip_the_repos_hooks() {
    let f = fixture();
    let head = f.pr(12, "a.txt", "fine\n");
    // A pre-commit hook that would reject every commit.
    let hooks = PathBuf::from(run_git(&f.root, &["rev-parse", "--path-format=absolute", "--git-common-dir"])).join("hooks");
    fs::create_dir_all(&hooks).unwrap();
    test_script(&hooks, "pre-commit", "exit 1");

    let base = run_git(&f.root, &["rev-parse", "origin/main"]);
    let wt = Worktree::create(&f.root, &base).unwrap();
    let pr = PrInfo {
        number: 12,
        title: "Add a".into(),
        state: "OPEN".into(),
        is_draft: false,
        head_sha: head,
        base_branch: "main".into(),
        url: String::new(),
    };
    assert!(wt.apply(&pr));
    assert_eq!(run_git(&wt.dir, &["log", "-1", "--format=%s"]), "Add a (#12)");
    assert_eq!(
        run_git(&wt.dir, &["rev-list", "--count", &format!("{base}..HEAD")]),
        "1",
        "one squash commit per PR"
    );
    assert!(wt.dir.join("a.txt").is_file());

    // Rebuilding as an empty set is the base again.
    assert!(wt.build(&[]).unwrap());
    assert_eq!(run_git(&wt.dir, &["rev-parse", "HEAD"]), base);
    assert!(!wt.dir.join("a.txt").exists());

    drop(wt);
    f.assert_clean();
}

#[test]
fn a_changed_lockfile_drops_the_installed_dependencies() {
    let f = fixture();
    let locked = f.pr(1, "pnpm-lock.yaml", "lockfileVersion: 9\n");
    let base = run_git(&f.root, &["rev-parse", "origin/main"]);
    let mut wt = Worktree::create(&f.root, &base).unwrap();
    fs::create_dir_all(wt.dir.join("node_modules")).unwrap();

    wt.refresh_dependencies();
    assert!(wt.dir.join("node_modules").is_dir(), "the first run has nothing to compare against");

    let pr = PrInfo {
        number: 1,
        title: "Lock".into(),
        state: "OPEN".into(),
        is_draft: false,
        head_sha: locked,
        base_branch: "main".into(),
        url: String::new(),
    };
    assert!(wt.apply(&pr));
    wt.refresh_dependencies();
    assert!(
        wt.dir.join("node_modules").is_dir(),
        "no lockfile before, one now, but nothing was installed from a lockfile yet"
    );

    assert!(wt.build(&[]).unwrap());
    wt.refresh_dependencies();
    assert!(!wt.dir.join("node_modules").exists(), "the lockfile went away: the install is stale");
}

// ── status ──────────────────────────────────────────────────────────────────

#[test]
fn status_before_any_train_is_an_answer_not_an_error() {
    let f = fixture();
    assert_eq!(status(&StatusArgs { json: true }, &f.root).unwrap(), 0);
    let text = render_status(None, false, &[]);
    assert!(text.contains("No train has run in this repo"), "{text}");
}

#[test]
fn status_shows_the_last_trains_result() {
    let f = fixture();
    f.pr(1, "a.txt", "fine\n");
    f.pr(2, "b.txt", "BROKEN\n");
    f.train(&[1, 2], &[]);
    let state = read_state(&state_path(&f.root).unwrap()).unwrap();
    let text = render_status(Some(&state), false, &[]);
    assert!(text.contains("no train is running"), "{text}");
    assert!(text.contains("● #1  ready"), "{text}");
    assert!(text.contains("○ #2  broke the train: failed lint"), "{text}");
    assert_eq!(status(&StatusArgs::default(), &f.root).unwrap(), 0);
}

#[test]
fn status_shows_a_running_train_and_names_leftovers() {
    let running = unfinished(std::process::id(), Some("train/now"), Some(Path::new("/tmp/x-train-now")));
    let text = render_status(Some(&running), true, &["train/old".into()]);
    assert!(text.contains("● train running: checking"), "{text}");
    assert!(text.contains("PRs: #9"), "{text}");
    assert!(text.contains("train/now in /tmp/x-train-now"), "{text}");
    assert!(text.contains("Leftover train branches: train/old"), "{text}");

    let interrupted = render_status(Some(&unfinished(dead_pid(), None, None)), false, &[]);
    assert!(interrupted.contains("was interrupted while checking"), "{interrupted}");
}

#[test]
fn pid_liveness_tells_this_process_from_a_dead_one() {
    assert!(pid_alive(std::process::id()));
    assert!(!pid_alive(dead_pid()));
}

// ── rendering and exit codes ────────────────────────────────────────────────

fn report_with(states: &[PrState], confirmed: bool) -> Report {
    Report {
        repo: "o/r".into(),
        base_branch: "main".into(),
        base_sha: Some("abcdef0123".into()),
        branch: Some("train/x".into()),
        confirmed,
        verdict: "pass".into(),
        verification_runs: 2,
        prs: states
            .iter()
            .zip(1..)
            .map(|(state, number)| PrReport {
                number,
                title: Some(format!("Change {number}")),
                url: None,
                head: None,
                state: *state,
                reason: None,
            })
            .collect(),
        checks: Vec::new(),
        exit: 0,
    }
}

#[test]
fn a_real_problem_outranks_could_not_tell() {
    use PrState::{Conflict, Culprit, Landed, MergeFailed, NotMerged, Ready, Refused, Unchecked, Undetermined};
    assert_eq!(report_with(&[Ready, Landed, Unchecked], false).exit_code(), 0);
    assert_eq!(report_with(&[Ready, Undetermined], false).exit_code(), EXIT_BLOCKED);
    for bad in [Refused, Conflict, Culprit, MergeFailed, NotMerged] {
        assert_eq!(report_with(&[Ready, Undetermined, bad], false).exit_code(), 1, "{bad:?}");
    }
    assert_eq!(report_with(&[], false).exit_code(), 0);
}

#[test]
fn the_report_says_what_was_and_would_be_merged() {
    use PrState::{Culprit, Landed, Ready};
    let preview = render(&report_with(&[Ready, Culprit, Ready], false));
    assert!(preview.starts_with("train on o/r main @ abcdef0: pass (verified 2 times)"), "{preview}");
    assert!(
        preview.contains("Nothing was merged. --confirm would squash-merge #1 #3, in that order."),
        "{preview}"
    );
    assert!(preview.contains("Change 2"), "{preview}");

    let landed = render(&report_with(&[Landed, Culprit, Landed], true));
    assert!(landed.contains("Merged #1 #3 (squash), in that order."), "{landed}");

    assert!(render(&report_with(&[Culprit], true)).contains("Nothing was merged.\n"));
    assert!(render(&report_with(&[Culprit], false)).contains("no PR is ready to merge"));
}

#[test]
fn the_json_report_uses_snake_case_states_and_round_trips() {
    let report = report_with(&[PrState::MergeFailed, PrState::NotMerged], true);
    let json = serde_json::to_string(&report).unwrap();
    assert!(json.contains(r#""state":"merge_failed""#) && json.contains(r#""state":"not_merged""#), "{json}");
    assert_eq!(serde_json::from_str::<Report>(&json).unwrap(), report);
}
