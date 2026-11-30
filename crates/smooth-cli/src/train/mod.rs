//! `th train`: verify several already-attested PRs as ONE tree, then land them
//! back to back (SMOODEV-4288, ADR-017).
//!
//! Each PR was attested against its own branch. Landing five of them one at a
//! time starts the post-merge workflows five times, and nothing has ever run the
//! five together. A train does both jobs at once:
//!
//! 1. resolve each PR with `gh`; one that is not open, is a draft, or has no
//!    green `ci-attest/*` on its head does not ride;
//! 2. squash-merge the rest, in order, onto `origin/<default>` in a throwaway
//!    worktree; a PR that conflicts is dropped and the rest continue;
//! 3. run the repo's attest checks once on that combined tree, through the
//!    ci-queue and the reuse ledger;
//! 4. with `--confirm`, `gh pr merge --squash` each PR in order, without
//!    waiting between them, so the post-merge workflows see one burst;
//! 5. if the checks failed, bisect ([`plan::bisect`]) to find the PR that broke
//!    them and land the ones that pass together.
//!
//! The train branch is never pushed and no status is posted for it: it exists
//! to answer one question locally, and it is removed on every path out.
//!
//! The decisions live in [`plan`] as pure functions; this module is the git,
//! `gh` and filesystem around them.

mod plan;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};

use crate::attest::{self, Gh, Outcome, PrInfo, Sys};
use plan::Verdict;

/// A usage error: an argument that is not a PR, or a repo with no checks.
const EXIT_USAGE: i32 = 2;
/// The checks could not run, so the train proved nothing (attest's 97).
const EXIT_BLOCKED: i32 = 97;

#[derive(Subcommand, Debug)]
pub enum TrainCmd {
    /// Verify PRs together; with --confirm, land the ones that pass.
    ///
    /// Each PR must be open, not a draft, aimed at the default branch, and
    /// carry only green `ci-attest/*` statuses on its head (`th attest`).
    /// The PRs are squash-merged in the order given onto a throwaway worktree,
    /// and the repo's `scripts/ci/*.sh` checks run once on the result. A PR
    /// that conflicts is dropped; a failing train is bisected to the PR that
    /// broke it. Nothing is pushed and no status is posted for the train.
    ///
    /// Exit: 0 every PR is ready (or landed) · 1 some PR was refused, dropped,
    /// broke the train or failed to merge · 97 the checks could not run · 2
    /// usage.
    Run(RunArgs),
    /// Show the train running in this repo, or the last one's result.
    Status(StatusArgs),
}

#[derive(Args, Debug, Default)]
#[allow(clippy::struct_excessive_bools, reason = "these are CLI flags, not state")]
pub struct RunArgs {
    /// Pull requests, in landing order: `123`, `#123` or a PR URL.
    #[arg(value_name = "PR", required = true)]
    pub prs: Vec<String>,

    /// Merge the PRs that pass. Without it, the run previews: it verifies
    /// the train and says what would be merged.
    #[arg(long)]
    pub confirm: bool,

    /// Assemble the train and report conflicts, but run no checks. Preview
    /// only: nothing unverified can be merged.
    #[arg(long, conflicts_with = "confirm")]
    pub skip_checks: bool,

    /// Run every check even when an earlier pass carries over from the ledger.
    #[arg(long)]
    pub no_reuse: bool,

    /// Machine-readable report on stdout.
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug, Default)]
pub struct StatusArgs {
    /// Machine-readable status on stdout.
    #[arg(long)]
    pub json: bool,
}

pub fn cmd(cmd: TrainCmd) -> Result<()> {
    let root = repo_root()?;
    let code = match cmd {
        TrainCmd::Run(args) => {
            // Check output and attest's progress go to stderr: stdout is the report.
            let sys = Sys {
                progress_to_stderr: true,
                ..Sys::default()
            };
            run(&args, &sys, &root)?
        }
        TrainCmd::Status(args) => status(&args, &root)?,
    };
    if code != 0 {
        std::process::exit(code);
    }
    Ok(())
}

// ── the report ──────────────────────────────────────────────────────────────

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PrState {
    /// Passed with the rest of the train; `--confirm` would merge it.
    Ready,
    /// Merged by this run.
    Landed,
    /// Did not ride: not open, a draft, wrong base, or not attested.
    Refused,
    /// Dropped: it conflicts with the base or the PRs ahead of it.
    Conflict,
    /// Broke the train's checks.
    Culprit,
    /// The checks could not run, so nothing is known about it.
    Undetermined,
    /// Assembled cleanly; checks were skipped (`--skip-checks`).
    Unchecked,
    /// Verified, but `gh pr merge` refused it.
    MergeFailed,
    /// Verified, but not merged because a PR ahead of it failed to merge.
    NotMerged,
}

impl PrState {
    const fn label(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Landed => "landed",
            Self::Refused => "refused",
            Self::Conflict => "conflict",
            Self::Culprit => "broke the train",
            Self::Undetermined => "undetermined",
            Self::Unchecked => "unchecked",
            Self::MergeFailed => "merge failed",
            Self::NotMerged => "not merged",
        }
    }

    /// ● rides, ◐ unknown, ○ left behind. A glyph, so it survives `NO_COLOR`.
    const fn glyph(self) -> &'static str {
        match self {
            Self::Ready | Self::Landed => "●",
            Self::Undetermined | Self::Unchecked | Self::NotMerged => "◐",
            Self::Refused | Self::Conflict | Self::Culprit | Self::MergeFailed => "○",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PrReport {
    pub number: u64,
    pub title: Option<String>,
    pub url: Option<String>,
    pub head: Option<String>,
    pub state: PrState,
    pub reason: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CheckReport {
    pub name: String,
    pub outcome: String,
    pub seconds: u64,
    pub reused_from: Option<String>,
    pub note: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub repo: String,
    pub base_branch: String,
    pub base_sha: Option<String>,
    pub branch: Option<String>,
    pub confirmed: bool,
    /// `pass`, `fail` (bisected), `blocked`, `unchecked`, or `empty` (no PR
    /// made it onto the train).
    pub verdict: String,
    /// How many combined trees were verified, bisection included. A run whose
    /// every check carried over from the ledger still counts.
    pub verification_runs: u32,
    pub prs: Vec<PrReport>,
    /// The checks of the first run, on the whole train.
    pub checks: Vec<CheckReport>,
    pub exit: i32,
}

impl Report {
    fn set(&mut self, number: u64, state: PrState, reason: Option<String>) {
        if let Some(pr) = self.prs.iter_mut().find(|p| p.number == number) {
            pr.state = state;
            pr.reason = reason;
        }
    }

    fn numbers(&self, state: PrState) -> Vec<u64> {
        self.prs.iter().filter(|p| p.state == state).map(|p| p.number).collect()
    }

    /// A real problem outranks "could not tell", as in attest.
    fn exit_code(&self) -> i32 {
        let has = |states: &[PrState]| self.prs.iter().any(|p| states.contains(&p.state));
        if has(&[PrState::Refused, PrState::Conflict, PrState::Culprit, PrState::MergeFailed, PrState::NotMerged]) {
            1
        } else if has(&[PrState::Undetermined]) {
            EXIT_BLOCKED
        } else {
            0
        }
    }
}

fn hashes(prs: &[u64]) -> String {
    prs.iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(" ")
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

fn render(r: &Report) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let base = r.base_sha.as_deref().map_or_else(String::new, |s| format!(" @ {}", short(s)));
    let runs = match r.verification_runs {
        0 => "not verified".to_string(),
        1 => "verified once".to_string(),
        n => format!("verified {n} times"),
    };
    let _ = writeln!(out, "train on {} {}{base}: {} ({runs})\n", r.repo, r.base_branch, r.verdict);
    let width = r.prs.iter().map(|p| p.number.to_string().len()).max().unwrap_or(1);
    for p in &r.prs {
        let title: String = p.title.as_deref().unwrap_or("").chars().take(60).collect();
        let reason = p.reason.as_deref().map_or_else(String::new, |why| format!(": {why}"));
        let _ = writeln!(out, "  {} #{:<width$}  {}{reason}", p.state.glyph(), p.number, p.state.label());
        if !title.is_empty() {
            let _ = writeln!(out, "    {:width$}   {title}", "");
        }
    }
    let ready = r.numbers(PrState::Ready);
    let landed = r.numbers(PrState::Landed);
    out.push('\n');
    if r.confirmed {
        if landed.is_empty() {
            out.push_str("Nothing was merged.\n");
        } else {
            let _ = writeln!(out, "Merged {} (squash), in that order.", hashes(&landed));
        }
    } else if ready.is_empty() {
        out.push_str("Nothing was merged, and no PR is ready to merge.\n");
    } else {
        let _ = writeln!(out, "Nothing was merged. --confirm would squash-merge {}, in that order.", hashes(&ready));
    }
    out
}

// ── state: one train per repo, and something for `status` to read ───────────

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
struct State {
    pid: u32,
    started_at: String,
    finished_at: Option<String>,
    /// `resolving`, `assembling`, `checking`, `bisecting`, `merging`, then
    /// `done` or `failed`.
    phase: String,
    branch: Option<String>,
    worktree: Option<String>,
    prs: Vec<u64>,
    report: Option<Report>,
}

fn state_path(root: &Path) -> Result<PathBuf> {
    let common = git(root, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    Ok(PathBuf::from(common).join("th-train").join("state.json"))
}

fn read_state(path: &Path) -> Option<State> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Advisory: a state file that cannot be written loses `th train status`, not
/// the train.
fn write_state(path: &Path, state: &State) {
    let write = || -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(state)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    };
    if let Err(e) = write() {
        eprintln!("· could not write {} ({e:#}): `th train status` will be stale", path.display());
    }
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    use nix::errno::Errno;
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    // EPERM means it exists and belongs to someone else.
    matches!(
        nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None::<nix::sys::signal::Signal>),
        Ok(()) | Err(Errno::EPERM)
    )
}

#[cfg(not(unix))]
fn pid_alive(_pid: u32) -> bool {
    false
}

fn now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

// ── the throwaway worktree ──────────────────────────────────────────────────

/// The train's worktree and branch. Dropping it removes both, which is what
/// makes "always clean up" hold on every path out, errors included.
struct Worktree {
    root: PathBuf,
    dir: PathBuf,
    branch: String,
    base: String,
    /// `pnpm-lock.yaml` as of the last verified tree, to notice when the
    /// installed dependencies no longer match it.
    lockfile: Option<String>,
}

impl Worktree {
    fn create(root: &Path, base: &str) -> Result<Self> {
        let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S").to_string();
        let branch = format!("train/{stamp}");
        let name = root.file_name().map_or_else(|| "repo".into(), |n| n.to_string_lossy().into_owned());
        let parent = root.parent().map_or_else(std::env::temp_dir, Path::to_path_buf);
        let dir = parent.join(format!("{name}-train-{stamp}"));
        if dir.exists() {
            bail!("{} already exists: remove it, or wait a second and retry", dir.display());
        }
        let dir_str = dir.to_string_lossy().into_owned();
        git(root, &["worktree", "add", "-q", "-b", &branch, &dir_str, base]).context("could not create the train worktree")?;
        Ok(Self {
            root: root.to_path_buf(),
            dir,
            branch,
            base: base.to_string(),
            lockfile: None,
        })
    }

    /// Squash-merge one PR onto the train. False when it conflicts; the tree is
    /// then back to where it was.
    fn apply(&self, pr: &PrInfo) -> bool {
        if !git_ok(&self.dir, &["merge", "--squash", &pr.head_sha]) {
            let _ = git(&self.dir, &["reset", "-q", "--hard", "HEAD"]);
            return false;
        }
        // --allow-empty: a PR whose change is already on the base still rides.
        let subject = plan::squash_title(&pr.title, pr.number);
        if git(&self.dir, &["commit", "-q", "--no-verify", "--allow-empty", "-m", &subject]).is_err() {
            let _ = git(&self.dir, &["reset", "-q", "--hard", "HEAD"]);
            return false;
        }
        true
    }

    /// Back to the base, with nothing a previous run left behind (ignored
    /// files such as `node_modules` and `target` stay: they are caches).
    fn reset(&self) -> Result<()> {
        git(&self.dir, &["reset", "-q", "--hard", &self.base])?;
        git(&self.dir, &["clean", "-fdq"])?;
        Ok(())
    }

    /// Rebuild the tree as exactly `prs`. False when one of them no longer
    /// applies (it needed a PR that is not in this set).
    fn build(&self, prs: &[&PrInfo]) -> Result<bool> {
        self.reset()?;
        Ok(prs.iter().all(|pr| self.apply(pr)))
    }

    /// `ensure_node_modules` installs only when `node_modules` is missing, so a
    /// tree whose lockfile differs from the one last installed would be checked
    /// against the wrong dependencies. Remove them and let the next run install.
    fn refresh_dependencies(&mut self) {
        let lockfile = git(&self.dir, &["rev-parse", "--verify", "-q", "HEAD:pnpm-lock.yaml"]).ok();
        let stale = self.lockfile.is_some() && self.lockfile != lockfile;
        let modules = self.dir.join("node_modules");
        if stale && modules.is_dir() {
            eprintln!("· pnpm-lock.yaml differs from the last run: reinstalling dependencies");
            let _ = std::fs::remove_dir_all(&modules);
        }
        self.lockfile = lockfile;
    }
}

impl Drop for Worktree {
    fn drop(&mut self) {
        remove_worktree(&self.root, &self.dir, &self.branch);
    }
}

fn remove_worktree(root: &Path, dir: &Path, branch: &str) {
    let dir_str = dir.to_string_lossy().into_owned();
    if !git_ok(root, &["worktree", "remove", "--force", &dir_str]) && dir.exists() {
        let _ = std::fs::remove_dir_all(dir);
    }
    let _ = git_ok(root, &["worktree", "prune"]);
    let _ = git_ok(root, &["branch", "-q", "-D", branch]);
}

// ── run ─────────────────────────────────────────────────────────────────────

fn run(args: &RunArgs, sys: &Sys, root: &Path) -> Result<i32> {
    let numbers = match plan::order(&args.prs) {
        Ok(n) if !n.is_empty() => n,
        Ok(_) => {
            eprintln!("✗ no pull request was named.");
            eprintln!("  → th train run <pr>… [--confirm]");
            return Ok(EXIT_USAGE);
        }
        Err(bad) => {
            eprintln!("✗ `{bad}` is not a pull request.");
            eprintln!("  → name each PR as 123, #123 or its URL.");
            return Ok(EXIT_USAGE);
        }
    };
    // Asked of this checkout to refuse early; the train's own tree is asked
    // again once it exists, since that is where the checks run.
    if attest::discover(root).is_empty() && !args.skip_checks {
        eprintln!("✗ this repo defines no checks, so a train would verify nothing.");
        eprintln!("  → add scripts/ci/<name>.sh, or pass --skip-checks to preview conflicts only.");
        return Ok(EXIT_USAGE);
    }

    let state_file = state_path(root)?;
    if let Some(prev) = read_state(&state_file).filter(|s| s.finished_at.is_none()) {
        if pid_alive(prev.pid) {
            eprintln!("✗ a train is already running in this repo (pid {}, {}).", prev.pid, prev.phase);
            eprintln!("  → `th train status` shows it. Wait for it to finish.");
            return Ok(1);
        }
        // Killed before it could clean up after itself.
        if let (Some(dir), Some(branch)) = (&prev.worktree, &prev.branch) {
            eprintln!("· removing what an interrupted train left behind ({branch})");
            remove_worktree(root, Path::new(dir), branch);
        }
    }

    let gh = Gh::detect(sys)?;
    let mut state = State {
        pid: std::process::id(),
        started_at: now(),
        finished_at: None,
        phase: "resolving".into(),
        branch: None,
        worktree: None,
        prs: numbers.clone(),
        report: None,
    };
    write_state(&state_file, &state);

    let outcome = ride(args, sys, root, &gh, &numbers, &mut |phase: &str, wt: Option<&Worktree>| {
        state.phase = phase.to_string();
        if let Some(wt) = wt {
            state.branch = Some(wt.branch.clone());
            state.worktree = Some(wt.dir.to_string_lossy().into_owned());
        }
        write_state(&state_file, &state);
    });

    state.finished_at = Some(now());
    state.phase = if outcome.is_ok() { "done" } else { "failed" }.into();
    state.report = outcome.as_ref().ok().cloned();
    write_state(&state_file, &state);

    let report = outcome?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", render(&report));
    }
    Ok(report.exit)
}

/// One verification of the tree currently in the worktree.
fn verify(sys: &Sys, wt: &mut Worktree, default_branch: &str, checks: &[String], reuse: bool) -> Result<(Verdict, Vec<CheckReport>)> {
    wt.refresh_dependencies();
    let tree = attest::verify_tree(sys, &wt.dir, default_branch, checks, reuse)?;
    let reports: Vec<CheckReport> = tree
        .results
        .iter()
        .map(|r| CheckReport {
            name: r.name.clone(),
            outcome: r.outcome.label().into(),
            seconds: r.secs,
            reused_from: r.reused_from.clone(),
            note: r.note.clone(),
        })
        .collect();
    for r in &tree.results {
        match (r.outcome, &r.reused_from) {
            (Outcome::Pass, Some(from)) => eprintln!("✓ {} reused from {} (no input changed)", r.name, short(from)),
            (Outcome::Pass, None) => eprintln!("✓ {} passed ({}s)", r.name, r.secs),
            (Outcome::Fail, _) => eprintln!("✗ {} FAILED ({}s)", r.name, r.secs),
            (Outcome::Blocked, _) => eprintln!("⊘ {} could not run: {}", r.name, r.note.as_deref().unwrap_or("no reason given")),
        }
    }
    let named = |outcome: Outcome| -> Vec<&str> { tree.results.iter().filter(|r| r.outcome == outcome).map(|r| r.name.as_str()).collect() };
    let failed = named(Outcome::Fail);
    let blocked = named(Outcome::Blocked);
    let verdict = if !failed.is_empty() {
        Verdict::Fail(format!("failed {}", failed.join(", ")))
    } else if !tree.drift.is_empty() {
        // Generated output that is not committed: CI would fail this tree.
        let files: Vec<&str> = tree.drift.iter().take(5).map(|l| l.trim()).collect();
        Verdict::Fail(format!("a check modified tracked files ({})", files.join(", ")))
    } else if !blocked.is_empty() {
        let why = tree
            .results
            .iter()
            .find(|r| r.outcome == Outcome::Blocked)
            .and_then(|r| r.note.clone())
            .unwrap_or_default();
        Verdict::Blocked(format!("{} could not run: {why}", blocked.join(", ")))
    } else {
        Verdict::Pass
    };
    Ok((verdict, reports))
}

#[allow(clippy::too_many_lines, reason = "one linear flow; the decisions are in plan.rs")]
fn ride(args: &RunArgs, sys: &Sys, root: &Path, gh: &Gh, numbers: &[u64], phase: &mut dyn FnMut(&str, Option<&Worktree>)) -> Result<Report> {
    let default_branch = gh.default_branch();
    let mut report = Report {
        repo: gh.repo.clone(),
        base_branch: default_branch.clone(),
        base_sha: None,
        branch: None,
        confirmed: args.confirm,
        verdict: "empty".into(),
        verification_runs: 0,
        prs: Vec::new(),
        checks: Vec::new(),
        exit: 0,
    };

    // 1. Who rides.
    eprintln!("▸ train: resolving {}", hashes(numbers));
    let mut riders: Vec<PrInfo> = Vec::new();
    for &number in numbers {
        let mut entry = PrReport {
            number,
            title: None,
            url: None,
            head: None,
            state: PrState::Refused,
            reason: None,
        };
        match gh.pr_view(number) {
            Err(e) => entry.reason = Some(format!("could not be read ({e:#})")),
            Ok(pr) => {
                entry.title = Some(pr.title.clone());
                entry.url = Some(pr.url.clone()).filter(|u| !u.is_empty());
                entry.head = Some(pr.head_sha.clone());
                let verdict = match gh.attestations(&pr.head_sha) {
                    Ok(statuses) => plan::eligibility(&pr, &default_branch, &statuses),
                    Err(e) => Err(format!("has commit statuses that could not be read ({e:#})")),
                };
                match verdict {
                    Ok(()) => {
                        entry.state = PrState::Undetermined;
                        riders.push(pr);
                    }
                    Err(why) => entry.reason = Some(why),
                }
            }
        }
        if entry.state == PrState::Refused {
            eprintln!("✗ #{number} {}", entry.reason.as_deref().unwrap_or("refused"));
        }
        report.prs.push(entry);
    }

    // 2. The combined tree.
    if !riders.is_empty() {
        let refspec = format!("+refs/heads/{default_branch}:refs/remotes/origin/{default_branch}");
        git(root, &["fetch", "-q", "origin", &refspec]).with_context(|| format!("could not fetch origin/{default_branch}"))?;
    }
    riders.retain(|pr| {
        let fetched = fetch_head(root, pr);
        if !fetched {
            eprintln!("✗ #{} head {} could not be fetched", pr.number, short(&pr.head_sha));
            report.set(
                pr.number,
                PrState::Refused,
                Some(format!("head {} could not be fetched from origin", short(&pr.head_sha))),
            );
        }
        fetched
    });
    if riders.is_empty() {
        report.exit = report.exit_code();
        return Ok(report);
    }

    let base = git(root, &["rev-parse", &format!("origin/{default_branch}")])?;
    report.base_sha = Some(base.clone());
    let mut wt = Worktree::create(root, &base)?;
    report.branch = Some(wt.branch.clone());
    phase("assembling", Some(&wt));
    eprintln!("▸ train: {} from origin/{default_branch} @ {}", wt.branch, short(&base));

    let by_number = |n: u64| riders.iter().find(|pr| pr.number == n);
    let rider_numbers: Vec<u64> = riders.iter().map(|pr| pr.number).collect();
    let assembly = plan::assemble(&rider_numbers, |n| {
        let applied = by_number(n).is_some_and(|pr| wt.apply(pr));
        if applied {
            eprintln!("· #{n} applied");
        } else {
            eprintln!("✗ #{n} conflicts: dropped from the train");
        }
        applied
    });
    for &n in &assembly.conflicted {
        report.set(
            n,
            PrState::Conflict,
            Some(format!("conflicts with {default_branch} or the PRs ahead of it: rebase it")),
        );
    }
    let train = assembly.applied;
    if train.is_empty() {
        report.exit = report.exit_code();
        return Ok(report);
    }

    // 3. One run of the checks on the whole train.
    if args.skip_checks {
        report.verdict = "unchecked".into();
        for &n in &train {
            report.set(n, PrState::Unchecked, Some("applies cleanly; checks were skipped".into()));
        }
        report.exit = report.exit_code();
        return Ok(report);
    }
    let checks = attest::discover(&wt.dir);
    if checks.is_empty() {
        bail!("origin/{default_branch} defines no checks (scripts/ci/<name>.sh), so the train would verify nothing");
    }
    let checks = checks.as_slice();
    phase("checking", None);
    eprintln!("▸ train: checking {} together", hashes(&train));
    let reuse = !args.no_reuse;
    let (first, first_checks) = verify(sys, &mut wt, &default_branch, checks, reuse)?;
    report.verification_runs = 1;
    report.checks = first_checks;

    let landable: Vec<u64> = match first {
        Verdict::Pass => {
            report.verdict = "pass".into();
            train
        }
        Verdict::Blocked(why) => {
            report.verdict = "blocked".into();
            for &n in &train {
                report.set(n, PrState::Undetermined, Some(why.clone()));
            }
            Vec::new()
        }
        // 5. Find what broke it.
        Verdict::Fail(why) => {
            report.verdict = "fail".into();
            phase("bisecting", None);
            eprintln!("✗ train: {why}");
            let mut runs = 0_u32;
            let mut error: Option<anyhow::Error> = None;
            let found = plan::bisect(&train, &why, |set| {
                if error.is_some() {
                    return Verdict::Blocked("an earlier run errored".into());
                }
                eprintln!("▸ train: bisecting, checking {}", hashes(set));
                let prs: Vec<&PrInfo> = set.iter().filter_map(|n| by_number(*n)).collect();
                let step = wt.build(&prs).and_then(|built| {
                    if built {
                        runs += 1;
                        verify(sys, &mut wt, &default_branch, checks, reuse).map(|(v, _)| v)
                    } else {
                        Ok(Verdict::Fail("no longer applies once a PR ahead of it is out of the train".into()))
                    }
                });
                step.unwrap_or_else(|e| {
                    let why = format!("{e:#}");
                    error = Some(e);
                    Verdict::Blocked(why)
                })
            });
            if let Some(e) = error {
                return Err(e.context("bisecting the train"));
            }
            report.verification_runs += runs;
            for (n, why) in &found.culprits {
                eprintln!("✗ #{n} broke the train: {why}");
                report.set(*n, PrState::Culprit, Some(why.clone()));
            }
            for &n in &found.undetermined {
                report.set(n, PrState::Undetermined, found.blocked.clone());
            }
            found.landable
        }
    };
    for &n in &landable {
        report.set(n, PrState::Ready, None);
    }

    // 4. Land, back to back. The tree is no longer needed.
    drop(wt);
    if args.confirm && !landable.is_empty() {
        phase("merging", None);
        let mut stopped: Option<u64> = None;
        for &n in &landable {
            if let Some(failed) = stopped {
                // It was verified WITH the PR that did not merge, not without it.
                report.set(n, PrState::NotMerged, Some(format!("verified together with #{failed}, which did not merge")));
                continue;
            }
            let head = by_number(n).map_or("", |pr| pr.head_sha.as_str());
            eprintln!("▸ train: gh pr merge {n} --squash");
            match gh.pr_merge_squash(n, head) {
                Ok(()) => report.set(n, PrState::Landed, None),
                Err(e) => {
                    eprintln!("✗ #{n} did not merge: {e:#}");
                    report.set(n, PrState::MergeFailed, Some(format!("{e:#}")));
                    stopped = Some(n);
                }
            }
        }
    }
    report.exit = report.exit_code();
    Ok(report)
}

/// Make `pr`'s head commit available locally. By SHA first (GitHub serves any
/// reachable commit, forks included, and it cannot name the wrong commit), then
/// through the PR ref for a remote that only serves refs.
fn fetch_head(root: &Path, pr: &PrInfo) -> bool {
    // It becomes a git argument: nothing but an object id may pass.
    if pr.head_sha.len() < 40 || !pr.head_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let commit = format!("{}^{{commit}}", pr.head_sha);
    let have = || git_ok(root, &["cat-file", "-e", &commit]);
    have()
        || (git_ok(root, &["fetch", "-q", "origin", &pr.head_sha]) && have())
        || (git_ok(root, &["fetch", "-q", "origin", &format!("refs/pull/{}/head", pr.number)]) && have())
}

// ── status ──────────────────────────────────────────────────────────────────

fn leftover_branches(root: &Path) -> Vec<String> {
    git(root, &["branch", "--list", "train/*", "--format=%(refname:short)"])
        .map(|out| out.lines().filter(|l| !l.is_empty()).map(ToString::to_string).collect())
        .unwrap_or_default()
}

fn status(args: &StatusArgs, root: &Path) -> Result<i32> {
    let state = read_state(&state_path(root)?);
    let running = state.as_ref().is_some_and(|s| s.finished_at.is_none() && pid_alive(s.pid));
    let leftovers: Vec<String> = leftover_branches(root)
        .into_iter()
        .filter(|b| !(running && state.as_ref().and_then(|s| s.branch.as_ref()) == Some(b)))
        .collect();

    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "running": running, "train": state, "leftover_branches": leftovers }))?
        );
        return Ok(0);
    }
    print!("{}", render_status(state.as_ref(), running, &leftovers));
    Ok(0)
}

fn render_status(state: Option<&State>, running: bool, leftovers: &[String]) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    match state {
        None => out.push_str("No train has run in this repo. This is a confirmed read of the train state, not a read failure.\n"),
        Some(s) if running => {
            let _ = writeln!(out, "● train running: {} (pid {}, started {})", s.phase, s.pid, s.started_at);
            let _ = writeln!(out, "  PRs: {}", hashes(&s.prs));
            if let (Some(branch), Some(dir)) = (&s.branch, &s.worktree) {
                let _ = writeln!(out, "  {branch} in {dir}");
            }
        }
        Some(s) => {
            out.push_str("○ no train is running.\n\n");
            match (&s.report, &s.finished_at) {
                (Some(report), Some(at)) => {
                    let _ = writeln!(out, "Last train, finished {at}:\n");
                    out.push_str(&render(report));
                }
                (None, Some(at)) => {
                    let _ = writeln!(out, "Last train ({}) stopped on an error at {at}.", hashes(&s.prs));
                }
                (_, None) => {
                    let _ = writeln!(
                        out,
                        "Last train ({}) was interrupted while {}. The next `th train run` removes what it left.",
                        hashes(&s.prs),
                        s.phase
                    );
                }
            }
        }
    }
    if !leftovers.is_empty() {
        let _ = writeln!(out, "\nLeftover train branches: {}", leftovers.join(" "));
        out.push_str("  → `git worktree prune && git branch -D <branch>` removes one.\n");
    }
    out
}

// ── git plumbing ────────────────────────────────────────────────────────────

fn repo_root() -> Result<PathBuf> {
    let out = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .stdin(Stdio::null())
        .output()
        .context("running git")?;
    if !out.status.success() {
        bail!("not inside a git repository");
    }
    Ok(PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
}

/// Git for the train: no hooks (a pre-commit hook would lint every squash
/// commit), no signing, and an identity of its own, because these commits are
/// never pushed and must not depend on the caller's config.
fn git_command(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new("git");
    cmd.args([
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "commit.gpgsign=false",
        "-c",
        "user.name=th train",
        "-c",
        "user.email=th-train@localhost",
    ])
    .args(args)
    .current_dir(dir)
    .env("GIT_TERMINAL_PROMPT", "0")
    .stdin(Stdio::null());
    cmd
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = git_command(dir, args).output().context("running git")?;
    if !out.status.success() {
        bail!("git {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn git_ok(dir: &Path, args: &[&str]) -> bool {
    git_command(dir, args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(all(test, unix))]
mod tests;
