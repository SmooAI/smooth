//! The engine: sessions, PTY streaming, hooks, approvals, supervision.
//!
//! One `Engine` per daemon (cheaply cloneable — `Arc` inside). Every state
//! change is written to the store and then broadcast as a [`ServerFrame`]
//! to every subscriber (the daemon's WS handler fans it out per client).
//! Methods are synchronous and may shell out (the session host, git, `th`); the daemon
//! calls the slow ones from `spawn_blocking`. The supervision tick
//! ([`Engine::supervise_tick`]) is driven by a tokio interval in the host.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use smooth_tmux::detect::PaneState;
use tokio::sync::{broadcast, oneshot};

use crate::harness::{FlowEventName, HarnessInfo, Manifest, Prefs, PromptAs, Registry, ResumeMode, ScrapeRules, SessionIdMode, StateSource, Vars};
use crate::hook_auth::HookCaller;
use crate::host::{Adopted, AttachStream, HostKind, HostNotice, HostNotify, Launch, PaneDeath, SessionHost, SessionRef};
use crate::protocol::{
    hook_event_text, map_hook_event, permission_detail, permission_reply, replay_budget, CandidateSpec, CloseOutcome, DaemonInfo, Decision, EventKind,
    FlowEvent, HookEvent, HookOutcome, ReplayReason, ServerFrame,
};
use crate::pty::OnOutput;
use crate::remote::RemoteTarget;
use crate::restore::{RESTORABLE, RESTORE_STAGGER, RESTORING};
use crate::store::{Attention, FanOut, FlowStore, NewSession, Pairing, Session, SessionKind, SessionState};
use crate::{diff, limit, tmux};

/// Between the keys of a multi-key approval (`Down`, `Down`, `Enter`): a TUI
/// redraws its selection between presses. The gap the live runs against the
/// real CLIs used (tests/scrape_live.rs).
const APPROVAL_KEY_GAP: Duration = Duration::from_millis(250);
/// Supervision rule 2: relaunch attempts before `dead`.
pub const MAX_RESUME_ATTEMPTS: u32 = 3;
/// Base of the exponential backoff between relaunches.
pub const RESUME_BACKOFF_BASE: Duration = Duration::from_secs(5);
/// Rule 4: how long a resume claim on an agent session id is honoured.
pub const RESUME_CLAIM_TTL: Duration = Duration::from_secs(60);
/// After a usage-limit resume, ignore the (stale) limit banner this long.
const LIMIT_REARM_GRACE: Duration = Duration::from_secs(90);
/// Broadcast capacity — output chunks are ≤16 KiB, so this is ~64 MiB
/// worst case before a slow subscriber sees `Lagged`.
const BROADCAST_CAPACITY: usize = 4096;
/// Kill grace before SIGKILL.
const KILL_GRACE: Duration = Duration::from_secs(3);
/// How long a dead pane may report no exit status before the supervisor
/// settles for [`PaneExit::Unknown`] (th-7ff336).
const EXIT_STATUS_WAIT: Duration = Duration::from_secs(3);
/// Replays asked for within this window (a resize drag, an overrun burst)
/// coalesce into one (SmoothFlow.md § Replay, engine rule 3).
const REPLAY_COALESCE: Duration = Duration::from_millis(50);
/// Next to `flow.db`: the pane wrappers' exit-code files.
const EXIT_DIR: &str = "flow-exit-status";
/// `prompt_as = "paste"`: how long after launch the prompt is pasted into the
/// harness's composer when its manifest cannot scrape an idle composer.
const PASTE_DELAY: Duration = Duration::from_secs(4);
/// `prompt_as = "paste"` for a manifest that CAN scrape idle (th-d2a1e4): the
/// earliest paste, which then waits for the pane to read idle…
const PASTE_MIN_DELAY: Duration = Duration::from_secs(1);
/// …at most this long (a pane that never reads idle or needs-you gets the
/// paste anyway, as before). A pending needs-you is never pasted into.
const PASTE_IDLE_WAIT: Duration = Duration::from_secs(90);
/// How often a just-launched agent is supervised (SMOODEV-4267), so its row
/// reads ready, and a waiting paste lands, without waiting for the 2 s tick…
const BOOT_WATCH_EVERY: Duration = Duration::from_millis(200);
/// …for at most this long; the supervision tick takes over after it.
const BOOT_WATCH_MAX: Duration = Duration::from_secs(30);
/// Keystrokes kept for a session still being launched.
const PENDING_INPUT_MAX: usize = 64 * 1024;
/// How long `flow.send` waits for a session still being launched: a
/// worktree of a large checkout takes ~10 s.
const LAUNCH_WAIT: Duration = Duration::from_mins(2);
/// The `config` key harness prefs are stored under.
const HARNESS_PREFS_KEY: &str = "harness_prefs";
/// How often each shell's working directory is sampled, so a restore can
/// reopen it there (SMOODEV-4238). A clean shutdown samples once more.
const SHELL_CWD_EVERY: Duration = Duration::from_secs(15);
/// The pane env var naming the flow session row (th-b00115); hooks post it
/// back as `flow_id`.
pub const FLOW_ID_ENV: &str = "SMOOTH_FLOW_ID";

/// Why an agent row is `restorable` rather than relaunched (th-0937a1).
const NOT_RESENT: &str = "not relaunched: it has no harness session id to resume, and starting it again would send its prompt again";

/// The attention reason on a row whose launch failed (th-9f6814): no tmux,
/// tmux refused, or the harness binary is missing. The detail says which.
pub const LAUNCH_FAILED: &str = "launch_failed";

/// How the engine is configured by its host.
#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// SQLite path (`store::default_path()` by default).
    pub db_path: PathBuf,
    /// The main checkout new sessions default to.
    pub default_project: PathBuf,
    /// Reported in `flow.hello`.
    pub version: String,
    pub machine_label: String,
    /// `$HOME` — where `~/.smooth/harnesses/` and the `th pkg` index live
    /// (tests point this at a tempdir).
    pub home: PathBuf,
    /// `http://host:port` of the daemon hosting this engine, for the
    /// `{daemon_url}` placeholder (a `th code` pane connects back to it).
    pub daemon_url: Option<String>,
    /// Run the harness doctor in the background and report each harness's
    /// `health` to pickers (th-51bf88). Off by default: it runs every
    /// installed CLI's `--version`, which tests and scratch engines must not.
    pub harness_doctor: bool,
    /// Index every git checkout under this directory for the New Session
    /// directory picker (th-145e6b). `None` (the default) indexes nothing:
    /// tests and scratch engines must not walk a real `$HOME`.
    pub repo_root: Option<PathBuf>,
    /// Supervise a just-launched agent every [`BOOT_WATCH_EVERY`] until it
    /// reads ready (SMOODEV-4267). Off by default: tests and scratch engines
    /// drive supervision themselves.
    pub boot_watch: bool,
    /// What runs the sessions (th-64d4ab). [`crate::host::TmuxHost`] by
    /// default; tests inject an in-memory host. Its `default_socket` is the
    /// identity this engine supervises under, whichever host a row runs on.
    pub host: Arc<dyn SessionHost>,
    /// The engine-owned PTY host (ADR-011, th-dc9822), when this build and
    /// daemon have one. Rows on `pty` are driven by it.
    pub pty_host: Option<Arc<dyn SessionHost>>,
    /// The host NEW sessions launch on: `$SMOOTH_FLOW_HOST` by default
    /// (`pty` unless it says `tmux`, SMOODEV-4238). A kind no configured host
    /// provides falls back to `host`.
    pub new_host: HostKind,
    /// When an unconfirmed state stops reading as live (SMOODEV-4268).
    pub status_windows: crate::status::StatusWindows,
}

impl EngineConfig {
    /// Defaults: `~/.smooth/flow.db`, `default_project`, this crate's version,
    /// the short hostname.
    #[must_use]
    pub fn new(default_project: PathBuf) -> Self {
        Self {
            db_path: crate::store::default_path(),
            default_project,
            version: env!("CARGO_PKG_VERSION").to_string(),
            machine_label: short_hostname(),
            home: dirs_next::home_dir().unwrap_or_default(),
            daemon_url: None,
            harness_doctor: false,
            boot_watch: false,
            repo_root: None,
            host: crate::host::default_host(),
            pty_host: None,
            new_host: HostKind::from_env(),
            status_windows: crate::status::StatusWindows::default(),
        }
    }
}

/// A `flow.new` request (the wire frame minus the tag).
#[derive(Debug, Clone, Default)]
pub struct NewRequest {
    pub kind: SessionKind,
    pub worktree: Option<String>,
    pub project: Option<String>,
    pub pearl_id: Option<String>,
    pub prompt: Option<String>,
    pub argv: Option<Vec<String>>,
    pub title: Option<String>,
    pub model: Option<String>,
    pub fan_out_id: Option<String>,
    /// The tmux socket to create the session on (default: the host's
    /// [`SessionHost::default_socket`]).
    pub tmux_socket: Option<String>,
    /// SMOODEV-4111: start in the LIVE working directory of this existing
    /// session (where its shell has `cd`'d to — see [`Engine::live_cwd`]),
    /// when `worktree` is not given. How SmoothFlow's split opens a new
    /// shell beside the pane you are in.
    pub cwd_of: Option<String>,
    /// SMOODEV-4269: run on another machine over `ssh` ([`crate::remote`]).
    /// A `cwd_of` naming a remote session sets this to that session's target,
    /// so a split of a remote pane stays on its host.
    pub remote: Option<RemoteTarget>,
}

/// What `POST /api/flow/hooks` should do after the engine processed a hook.
pub enum HookReply {
    /// Reply with this body now.
    Immediate(Value),
    /// A permission request: wait (≤ the host's cap) for a decision; the
    /// payload builds the harness reply. Timing out ⇒ reply `{}`.
    Pending {
        request_id: String,
        rx: oneshot::Receiver<Decision>,
        payload: Value,
    },
}

struct PendingApproval {
    session_id: String,
    tx: Option<oneshot::Sender<Decision>>,
}

#[derive(Default)]
struct Runtime {
    resume_attempts: HashMap<String, u32>,
    /// Session id → when its pending relaunch may fire.
    relaunch_at: HashMap<String, Instant>,
    /// Agent session id → (pid, claimed at): rule 4's duplicate-resume guard.
    claims: HashMap<String, (u32, Instant)>,
    /// Session id → when it was last resumed from a usage limit.
    limit_resumed_at: HashMap<String, Instant>,
    /// Session id → pending `prompt_as = "paste"` prompt.
    paste_at: HashMap<String, PendingPaste>,
    /// Session id → when this launch's host was asked to start it, until the
    /// harness first reads ready ([`crate::timing`]).
    booting: HashMap<String, Instant>,
    /// Session id → what clients asked of an agent whose row exists but whose
    /// process doesn't yet (SMOODEV-4267).
    launching: HashMap<String, PendingOpen>,
    /// Session id → (hash of the last captured pane text, when it last
    /// changed): the `quiet_ms` / `changed_within_ms` clock (th-e77603).
    pane_seen: HashMap<String, (u64, Instant)>,
    /// Session id → when its pane was first seen dead with no exit status
    /// yet (th-7ff336).
    exit_pending: HashMap<String, Instant>,
    /// Compiled `[state.scrape]` rules per kind.
    rules: HashMap<String, Arc<ScrapeRules>>,
    /// Harness session ids adoption already refused (th-c103c1) — a stranger
    /// posts a hook on every tool call, and re-running git + `th pearls` for
    /// each one would be a shell-out storm.
    adopt_refused: HashMap<String, AdoptRefusal>,
    /// Watermark for re-broadcasting rows another daemon changed in the
    /// shared `flow.db` (th-c103c1).
    seen_changes_at: Option<DateTime<Utc>>,
    /// Rows on a host this engine doesn't have, already warned about once.
    unhosted: HashSet<String>,
    /// When shells' working directories were last sampled (SMOODEV-4238).
    cwd_sampled_at: Option<Instant>,
    /// Shells' live names (SMOODEV-4127).
    titler: crate::autotitle::Titler,
    /// Pre-warmed shells waiting to be claimed (SMOODEV-4127).
    spares: crate::prewarm::Pool,
    /// Session id → the evidence behind its state (SMOODEV-4268).
    status: HashMap<String, crate::status::Track>,
}

/// A prompt waiting to be pasted into a harness's composer.
struct PendingPaste {
    prompt: String,
    /// Not before.
    at: Instant,
    /// `Some(deadline)`: wait for a scraped idle until then (th-d2a1e4).
    /// `None`: paste at `at`, whatever the pane shows.
    wait_idle_until: Option<Instant>,
    /// When the session launched.
    asked: Instant,
}

impl PendingPaste {
    /// Is it time, given what the pane reads right now?
    fn due(&self, now: Instant, pane: PaneState) -> bool {
        if now < self.at {
            return false;
        }
        match self.wait_idle_until {
            None => true,
            // A first-run question or approval owns the input: pasting now
            // would answer it with the prompt.
            Some(_) if pane == PaneState::AwaitingApproval => false,
            Some(_) if pane == PaneState::Idle => true,
            Some(deadline) => now >= deadline,
        }
    }
}

/// What clients did to an agent's row before its process existed
/// (SMOODEV-4267), applied once it does.
#[derive(Debug, Default)]
struct PendingOpen {
    /// The size the clients want.
    size: Option<(u16, u16)>,
    /// Clients attached so far.
    clients: u32,
    /// What they typed.
    input: Vec<u8>,
}

/// The part of `flow.new` that can wait: everything [`Engine::plan_agent`]
/// decided that takes a subprocess to carry out.
struct Opening {
    session: Session,
    argv: Vec<String>,
    env: Vec<(String, String)>,
    /// The pearl worktree to create first; `(project, pearl, slug)`.
    make_worktree: Option<(PathBuf, String, String)>,
    /// The prompt to paste, and whether the pane can say its composer is up.
    paste: Option<(String, bool)>,
    /// What the row is named until inference says better; `None` when it
    /// was named in the request.
    provisional_title: Option<String>,
    kind: SessionKind,
    prompt: Option<String>,
    /// The request named the pearl, so inference doesn't get a say.
    pearl_given: bool,
}

/// How a supervised session's process ended, as far as SmoothFlow knows
/// (th-7ff336).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneExit {
    /// Exited with this code.
    Code(i32),
    /// Killed by `signal` (`0`: one tmux named but we don't know). `code` is
    /// the shell's `128 + n` when that is how we learned it. Kept, because a
    /// CLI that really exits 130 is indistinguishable from a SIGINT death.
    Signal { signal: i32, code: Option<i32> },
    /// Dead, but neither tmux nor the pane wrapper could say how. Never
    /// resumed: it may have quit on purpose.
    Unknown,
    /// The tmux session itself is gone.
    Vanished,
}

impl PaneExit {
    /// Classify a shell-style exit code: `129..=192` is a signal death.
    #[must_use]
    pub const fn from_code(code: i32) -> Self {
        if code > 128 && code <= 128 + 64 {
            Self::Signal {
                signal: code - 128,
                code: Some(code),
            }
        } else {
            Self::Code(code)
        }
    }

    /// The code for the row's `exit_code`: a real exit's, or the shell's
    /// `128 + n`. Never invented: `Unknown` / `Vanished` have none.
    #[must_use]
    pub const fn exit_code(self) -> Option<i32> {
        match self {
            Self::Code(c) | Self::Signal { code: Some(c), .. } => Some(c),
            _ => None,
        }
    }

    fn describe(self) -> String {
        match self {
            Self::Code(c) => format!("exit {c}"),
            Self::Signal { signal: 0, .. } => "killed by a signal".to_string(),
            // The name, not only the number: numbers differ by OS (th-7be58a).
            Self::Signal { signal, .. } => {
                tmux::signal_name(signal).map_or_else(|| format!("killed by signal {signal}"), |name| format!("killed by {name} (signal {signal})"))
            }
            Self::Unknown => "exit status unknown".to_string(),
            Self::Vanished => "process vanished".to_string(),
        }
    }
}

/// Settle a dead pane's exit: tmux's status or signal, else the code the pane
/// wrapper recorded ([`SessionHost::recorded_exit`]), else, once
/// [`EXIT_STATUS_WAIT`] has passed, [`PaneExit::Unknown`]. Never `-1`.
///
/// `None` means "not yet": the pane is marked in `pending` and re-checked on
/// the next supervision tick. Nothing here waits, so one pane whose status
/// is late never holds up another session's supervision.
fn settle_exit(pending: &mut HashMap<String, Instant>, id: &str, death: PaneDeath, recorded: Option<i32>, now: Instant) -> Option<PaneExit> {
    let settled = match (death, recorded) {
        (PaneDeath::Code(c), _) | (_, Some(c)) => Some(PaneExit::from_code(c)),
        // The wrapper itself was killed, so it wrote nothing: a signal death.
        (PaneDeath::Signal(signal), None) => Some(PaneExit::Signal { signal, code: None }),
        // A pty host that died before recording its child's exit.
        (PaneDeath::Unknown, None) => Some(PaneExit::Unknown),
        (PaneDeath::Unreaped, None) => None,
    };
    if let Some(exit) = settled {
        pending.remove(id);
        return Some(exit);
    }
    let first = *pending.entry(id.to_string()).or_insert(now);
    if now.saturating_duration_since(first) >= EXIT_STATUS_WAIT {
        pending.remove(id);
        return Some(PaneExit::Unknown);
    }
    None
}

/// How long the pane text has held still, updating `seen` with this capture.
/// `None` on the first look (no baseline to measure from).
fn observe_quiet(seen: &mut HashMap<String, (u64, Instant)>, id: &str, text: &str, now: Instant) -> Option<Duration> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    let hash = h.finish();
    match seen.get_mut(id) {
        Some((prev, changed)) if *prev == hash => Some(now.saturating_duration_since(*changed)),
        Some(entry) => {
            *entry = (hash, now);
            Some(Duration::ZERO)
        }
        None => {
            seen.insert(id.to_string(), (hash, now));
            None
        }
    }
}

struct Inner {
    /// The loaded manifests, and what they were loaded from (SMOODEV-4267).
    registry: Mutex<Option<(crate::harness::RegistryFingerprint, Arc<Registry>)>>,
    /// [`EngineConfig::boot_watch`].
    boot_watch: bool,
    store: Mutex<FlowStore>,
    tx: broadcast::Sender<ServerFrame>,
    /// One PTY bridge per attached session (th-6d8f84: see `pty_for`).
    ptys: Mutex<HashMap<String, Bridge>>,
    /// Generation for the next bridge, so an EOF only evicts its own entry.
    pty_gen: std::sync::atomic::AtomicU64,
    /// What runs the sessions (th-64d4ab); its `default_socket` is the
    /// supervision identity.
    host: Arc<dyn SessionHost>,
    /// The engine-owned PTY host, for `pty` rows (th-dc9822).
    pty_host: Option<Arc<dyn SessionHost>>,
    /// When an unconfirmed state stops reading as live.
    status_windows: crate::status::StatusWindows,
    /// The kind of host new sessions launch on.
    new_host: HostKind,
    /// Per session: the generation of the latest replay asked for, so a
    /// burst coalesces into one ([`REPLAY_COALESCE`]).
    replay_gen: Mutex<HashMap<String, u64>>,
    /// Per session: the size a client gave it last.
    sizes: Mutex<HashMap<String, (u16, u16)>>,
    /// Test seam: runs in `pty_for` between the unlocked miss and the locked
    /// re-check — exactly where two attaches used to both decide to spawn.
    #[cfg(test)]
    pty_race_hook: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    pending: Mutex<HashMap<String, PendingApproval>>,
    rt: Mutex<Runtime>,
    /// Per-session serialisation between `kill` and the supervision tick.
    session_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    info: DaemonInfo,
    default_project: PathBuf,
    home: PathBuf,
    daemon_url: Option<String>,
    /// `(HOME, PATH)` harness binaries resolve against instead of this
    /// process's (th-3cabf6: the conformance rig points it at a scratch HOME
    /// holding a fake agent, so a real CLI on the machine is never launched).
    resolve_env: Mutex<Option<(PathBuf, std::ffi::OsString)>>,
    /// Where per-launch hook token files live (th-91d032).
    hook_tokens: PathBuf,
    /// Where pane wrappers record their harness's exit code (th-7ff336).
    exit_dir: PathBuf,
    /// `Some` when the host asked for the harness doctor (th-51bf88).
    health: Option<Mutex<HealthCache>>,
    /// `Some` when the host asked for a repo index (th-145e6b).
    repo_index: Option<Mutex<RepoIndex>>,
    /// This boot of the machine, recorded on every launch (th-0937a1).
    boot_id: Option<String>,
    /// Set once the first supervision pass has restored interrupted rows.
    restored: std::sync::OnceLock<()>,
    /// Held while an agent's row is created and marked as launching, so
    /// [`Engine::launch_was_lost`] never sees a row between the two.
    opening_row: Mutex<()>,
    /// Keep pre-warmed shells ([`Engine::enable_prewarm`]).
    prewarm: std::sync::atomic::AtomicBool,
}

/// The repo index's scan state (th-145e6b). The rows live in flow.db, so a
/// restarted daemon answers from the last scan while a new one runs.
struct RepoIndex {
    root: PathBuf,
    scanning: bool,
    scanned_at: Option<Instant>,
}

/// flow.db `config` key: when the repo index last completed a scan.
const REPO_SCANNED_KEY: &str = "repo_index.scanned_at";

/// How long a repo scan stays fresh. A query after that starts a new one in
/// the background and answers from the current rows meanwhile.
const REPO_INDEX_TTL: Duration = Duration::from_secs(600);

/// `GET /api/flow/repos`: the picker's rows plus whether they are complete.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RepoList {
    pub repos: Vec<crate::repos::Repo>,
    /// A scan is running; more rows may appear.
    pub scanning: bool,
    /// At least one scan has completed (in this or an earlier daemon run).
    pub indexed: bool,
}

/// The harness doctor's last verdicts (th-51bf88). Refreshed off-thread: a
/// pass runs each installed CLI's `--version`, seconds in total, so nothing
/// that answers a client ever waits on one.
#[derive(Default)]
struct HealthCache {
    by_name: HashMap<String, crate::harness::HarnessHealth>,
    checked_at: Option<Instant>,
    running: bool,
}

/// How long a doctor pass stays fresh. A client asking for the harness list
/// after that starts a new one in the background, so running a fix (say
/// `th harness enable codex`) clears the badge within about this long.
const HEALTH_TTL: Duration = Duration::from_secs(120);

/// A live PTY bridge and the generation it was created under.
struct Bridge {
    generation: u64,
    pty: Arc<dyn AttachStream>,
}

/// The SmoothFlow engine handle.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

fn short_hostname() -> String {
    let raw = Command::new("hostname")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "local".to_string());
    raw.split('.').next().unwrap_or(&raw).to_string()
}

fn git(cwd: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .with_context(|| format!("git {}", args.join(" ")))?;
    if !out.status.success() {
        bail!(
            "git {} failed in {}: {}",
            args.join(" "),
            cwd.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The `th` binary to shell out to (`$SMOOTH_TH_BIN` overrides).
fn th_bin() -> String {
    std::env::var("SMOOTH_TH_BIN")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "th".to_string())
}

fn th(cwd: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new(th_bin())
        .args(args)
        .current_dir(cwd)
        .output()
        .with_context(|| format!("th {}", args.join(" ")))?;
    if !out.status.success() {
        bail!("th {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The tmux socket a session lives on. Rows from before th-d33afa carry no
/// socket and fall back to the daemon's default (`default_socket`, the
/// host's [`SessionHost::default_socket`]).
fn socket_of(s: &Session, default_socket: &str) -> String {
    s.tmux_socket.clone().unwrap_or_else(|| default_socket.to_string())
}

/// Whether this daemon owns (supervises) `s` — th-4f7866. A row is owned by
/// the daemon that created it, identified by the tmux socket name that daemon
/// was configured with; rows from before the `owner` column are owned by the
/// daemon whose socket matches the row's. Two daemons sharing one flow.db
/// (the default `th up` daemon + the SmoothFlow app's child, or an orphaned
/// instance) otherwise each declare the other's live panes "process vanished"
/// and race to relaunch them.
fn owned_here(s: &Session, default_socket: &str) -> bool {
    s.owner.clone().unwrap_or_else(|| socket_of(s, default_socket)) == default_socket
}

/// The host session of a launched session.
fn pane(s: &Session, default_socket: &str) -> Result<SessionRef> {
    if s.adopted {
        bail!(
            "session {} was adopted from a plain terminal (th-c103c1) — SmoothFlow never spawned its PTY, so there is no pane to attach; drive it where it is running",
            s.id
        );
    }
    let t = s.tmux_session.clone().ok_or_else(|| anyhow!("session {} has no tmux session", s.id))?;
    Ok(SessionRef::new(socket_of(s, default_socket), t))
}

/// The main checkout for `dir` (git-common-dir's parent — the pearls rule),
/// or `dir` itself outside a repo.
#[must_use]
pub fn project_root(dir: &Path) -> PathBuf {
    git(dir, &["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .ok()
        .map(PathBuf::from)
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| dir.to_path_buf())
}

/// A filesystem-safe slug for worktree/branch names.
#[must_use]
pub fn slugify(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut last_dash = true;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= max {
            break;
        }
    }
    out.trim_matches('-').to_string()
}

/// Why a remote agent waits for the user instead of being resumed.
fn remote_not_resumed(r: &RemoteTarget) -> String {
    format!(
        "not resumed automatically, it may still be running on {}; Kill & Resume when the link is back",
        r.host
    )
}

/// The engine reads diffs off a local worktree, and a remote row has none.
fn refuse_remote_diff(s: &Session) -> Result<()> {
    match &s.remote {
        Some(r) => bail!("session {} runs on {}: diffs are only available for local sessions", s.id, r.host),
        None => Ok(()),
    }
}

/// The login shell argv for `kind = shell`.
fn shell_argv() -> Vec<String> {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into());
    vec![shell, "-l".into()]
}

/// Build the argv for a fresh session: the login shell, or the manifest's
/// resolved binary + rendered `launch.argv` (th-0f6126; the per-kind launch
/// table of th-5c5457 is now the built-in manifests).
///
/// # Errors
/// When `kind` has no manifest.
pub fn default_argv(registry: &Registry, kind: &SessionKind, vars: &Vars<'_>) -> Result<Vec<String>> {
    if !kind.is_agent() {
        return Ok(shell_argv());
    }
    let m = manifest_for(registry, kind)?;
    let mut v = vec![m.resolve_binary()];
    v.extend(crate::harness::render_argv(&m.launch.argv, vars));
    Ok(v)
}

/// The manifest for an agent kind, or the error a caller should surface.
///
/// # Errors
/// When no manifest carries that name.
pub fn manifest_for<'r>(registry: &'r Registry, kind: &SessionKind) -> Result<&'r Manifest> {
    registry
        .get(kind.as_str())
        .ok_or_else(|| anyhow!("unknown harness kind `{kind}` — `th harness list` shows what this machine knows"))
}

/// The argv that resumes a dead agent session — the manifest's `[resume]`.
///
/// `resume_session` with a known harness session id renders `resume.argv`
/// behind the row's `argv[0]`; `continue_latest` always appends it (no id —
/// the CLI's own "most recent conversation here") to the original argv when
/// the prompt was pasted, to `argv[0]` when it was an argument; otherwise (no id yet, or `relaunch_command`,
/// or no manifest) the original argv is relaunched: a fresh session, not a
/// continuation.
#[must_use]
pub fn resume_argv(session: &Session, registry: &Registry) -> Vec<String> {
    let Some(m) = registry.get(session.kind.as_str()) else {
        return session.argv.clone();
    };
    match (m.resume.mode, session.agent_session_id.as_deref()) {
        (ResumeMode::ResumeSession, Some(id)) => {
            let bin = session.argv.first().cloned().unwrap_or_else(|| m.resolve_binary());
            let vars = Vars {
                session_id: Some(id),
                cwd: Some(&session.worktree),
                ..Default::default()
            };
            let mut v = vec![bin];
            v.extend(crate::harness::render_argv(&m.resume.argv, &vars));
            v
        }
        (ResumeMode::ContinueLatest, _) => {
            let vars = Vars {
                cwd: Some(&session.worktree),
                ..Default::default()
            };
            // A pasted prompt never reached the argv, so the original command
            // (model and all) plus the continue flag is the resume; an argv
            // prompt must not be sent twice, so only the binary is kept.
            let mut v = if m.launch.prompt_as == PromptAs::Paste && !session.argv.is_empty() {
                session.argv.clone()
            } else {
                vec![session.argv.first().cloned().unwrap_or_else(|| m.resolve_binary())]
            };
            v.extend(crate::harness::render_argv(&m.resume.argv, &vars));
            v
        }
        _ => session.argv.clone(),
    }
}

/// A `SessionStart` from `/clear` (or `/new`): the same harness process
/// starting a new session (th-0937a1). A fresh launch reports `startup`, and
/// a nested harness is one; `resume` and `compact` never move the row.
fn is_clear(ev: &HookEvent) -> bool {
    ev.event == "SessionStart" && matches!(ev.payload.get("source").and_then(Value::as_str), Some("clear" | "new"))
}

/// Rule 2's backoff: `base · 2^attempt`.
#[must_use]
pub fn resume_backoff(attempt: u32) -> Duration {
    RESUME_BACKOFF_BASE.saturating_mul(2u32.saturating_pow(attempt.min(10)))
}

/// Default title for a new session: the prompt, else what the worktree says
/// it is working on (th-c103c1 — the pearl's title, else the branch), else
/// the pearl id, else `kind · dir`.
#[must_use]
pub fn default_title(kind: &SessionKind, prompt: Option<&str>, pearl_id: Option<&str>, inferred: Option<&str>, worktree: &Path) -> String {
    if let Some(p) = prompt.map(str::trim).filter(|p| !p.is_empty()) {
        let short: String = p.chars().take(60).collect();
        return short;
    }
    if let Some(t) = inferred.map(str::trim).filter(|t| !t.is_empty()) {
        return t.to_string();
    }
    if let Some(p) = pearl_id {
        return p.to_string();
    }
    let dir = worktree.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    format!("{kind} · {dir}")
}

/// The main checkout a `flow.new` request is for.
/// Whether this manifest can tell us the composer is up, so a pasted prompt can
/// wait for it.
fn can_see_idle(m: &Manifest) -> bool {
    !m.state.scrape.idle.is_empty() || m.state.scrape.rules.iter().any(|r| r.state == crate::scrape::Verdict::Idle)
}

fn request_project(req: &NewRequest, default_project: &Path) -> PathBuf {
    req.project
        .as_deref()
        .map(PathBuf::from)
        .or_else(|| req.worktree.as_deref().map(|w| project_root(Path::new(w))))
        .unwrap_or_else(|| default_project.to_path_buf())
}

/// The slug naming a pearl worktree a `flow.new` request would create.
fn worktree_slug(req: &NewRequest) -> String {
    let slug = slugify(req.title.as_deref().or(req.prompt.as_deref()).unwrap_or("work"), 24);
    if slug.is_empty() {
        "work".to_string()
    } else {
        slug
    }
}

/// Rule 4, pure: is `agent_session_id` currently claimed by a live pid?
/// `claims` is (pid, claimed_at) per id; `alive` decides liveness.
#[must_use]
#[allow(clippy::implicit_hasher)]
pub fn claim_holder(claims: &HashMap<String, (u32, Instant)>, agent_session_id: &str, now: Instant, alive: impl Fn(u32) -> bool) -> Option<u32> {
    let (pid, at) = claims.get(agent_session_id)?;
    if now.duration_since(*at) > RESUME_CLAIM_TTL {
        return None;
    }
    alive(*pid).then_some(*pid)
}

// ── adoption (th-c103c1) ──────────────────────────────────────────────────

/// The `config` key the adoption opt-in is stored under.
pub const ADOPT_KEY: &str = "adopt_plain_sessions";
/// `$SMOOTH_FLOW_ADOPT` overrides the stored opt-in (tests, and a one-off
/// daemon run).
pub const ADOPT_ENV: &str = "SMOOTH_FLOW_ADOPT";
/// An adopted session that has gone this long without a hook is presumed
/// gone: its terminal was closed without a `SessionEnd`, and nothing here can
/// see its process.
pub const ADOPTED_STALE_AFTER_SECS: i64 = 6 * 60 * 60;
/// How far back of its own watermark the cross-daemon re-broadcast looks.
pub const REBROADCAST_SLACK_SECS: i64 = 2;
/// Cap on the per-session adoption-refusal cache, so a long-lived daemon that
/// sees thousands of strangers does not grow a map forever.
const ADOPT_REFUSED_CAP: usize = 1024;

/// Why adoption declined a hook.
///
/// Every refusal is a deliberate guard, and the reason is cached per harness
/// session so the check runs once, not per event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdoptRefusal {
    /// The opt-in is off (the default).
    Disabled,
    /// The hook carried no harness session id — nothing to key a row on.
    NoSessionId,
    /// The hook carried no cwd, or it is not a git repo. SmoothFlow tracks
    /// work on branches; a shell in `/tmp` is not fleet work.
    NotGit,
    /// `harness` names no manifest this machine knows.
    UnknownHarness,
    /// The cwd's project has never had a session here. Adopting it would pull
    /// unrelated repos into the fleet.
    UnknownProject,
    /// A permission request is the one event that must not be the first: the
    /// engine would hold the harness open for a decision about a session
    /// nobody is watching yet.
    PermissionFirst,
}

impl AdoptRefusal {
    /// A short reason for logs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "adoption is off",
            Self::NoSessionId => "no harness session id",
            Self::NotGit => "cwd is not a git worktree",
            Self::UnknownHarness => "unknown harness",
            Self::UnknownProject => "project has no sessions here",
            Self::PermissionFirst => "first event is a permission request",
        }
    }
}

/// The opt-in, pure: `$SMOOTH_FLOW_ADOPT` (`1`/`true`/`on` — or `0`/`false`/
/// `off`) beats the stored value, which defaults to OFF.
#[must_use]
pub fn adopt_setting(env: Option<&str>, stored: Option<&str>) -> bool {
    let truthy = |v: &str| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes");
    match env.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => truthy(v),
        None => stored.is_some_and(truthy),
    }
}

/// The manifest kind a hook's `harness` field names: the manifest name
/// itself, else the `-code` spelling the Claude Code hooks send
/// (`claude-code` → `claude`).
#[must_use]
pub fn kind_for_harness(registry: &Registry, harness: &str) -> Option<SessionKind> {
    let h = harness.trim().to_ascii_lowercase();
    if h.is_empty() {
        return None;
    }
    let name = if registry.get(&h).is_some() {
        h
    } else {
        let stripped = h.strip_suffix("-code")?.to_string();
        registry.get(&stripped).is_some().then_some(stripped)?
    };
    name.parse().ok()
}

/// Whether `project` is one the fleet already works in.
///
/// That means the daemon's own workspace, or a project some session row
/// already lives in. Every argument must already be [`canon`]icalised —
/// `/var/…` and `/private/var/…` are the same directory, and git always
/// answers with the resolved one.
#[must_use]
pub fn project_is_known(project: &str, default_project: &str, known: &[String]) -> bool {
    project == default_project || known.iter().any(|k| k == project)
}

/// A path with symlinks resolved, falling back to the input when it cannot be
/// resolved (a project that has since been deleted still compares by name).
#[must_use]
pub fn canon(p: &str) -> String {
    std::fs::canonicalize(p).map_or_else(|_| p.to_string(), |c| c.to_string_lossy().into_owned())
}

/// The adoption guards, pure over the facts. `Ok(kind)` means "create a row".
///
/// # Errors
/// The refusal reason, which the caller caches per harness session.
pub fn adoptable(
    ev_event: &str,
    session_id: &str,
    enabled: bool,
    inferred: Option<&crate::infer::Inferred>,
    kind: Option<SessionKind>,
    project_known: bool,
) -> std::result::Result<SessionKind, AdoptRefusal> {
    if !enabled {
        return Err(AdoptRefusal::Disabled);
    }
    if session_id.trim().is_empty() {
        return Err(AdoptRefusal::NoSessionId);
    }
    if ev_event == "PermissionRequest" {
        return Err(AdoptRefusal::PermissionFirst);
    }
    let kind = kind.ok_or(AdoptRefusal::UnknownHarness)?;
    if !inferred.is_some_and(|i| i.is_git) {
        return Err(AdoptRefusal::NotGit);
    }
    if !project_known {
        return Err(AdoptRefusal::UnknownProject);
    }
    Ok(kind)
}

/// Whether an adopted row has been silent long enough to call dead.
#[must_use]
pub fn adopted_is_stale(updated_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    now.signed_duration_since(updated_at).num_seconds() >= ADOPTED_STALE_AFTER_SECS
}

impl Engine {
    /// Open the store and build the engine. Reconciles nothing eagerly —
    /// the first supervision tick does.
    ///
    /// # Errors
    /// When the store cannot be opened.
    pub fn open(cfg: EngineConfig) -> Result<Self> {
        let store = FlowStore::open(&cfg.db_path)?;
        let new_host = if cfg.host.kind() == cfg.new_host || cfg.pty_host.as_ref().is_some_and(|h| h.kind() == cfg.new_host) {
            cfg.new_host
        } else {
            tracing::warn!(
                asked = %cfg.new_host,
                using = %cfg.host.kind(),
                "flow: no {} session host in this build; new sessions run on {}",
                cfg.new_host,
                cfg.host.kind()
            );
            cfg.host.kind()
        };
        // th-9f6814: read the login shell's PATH now, off the launch path.
        crate::pane_path::warm();
        let hook_tokens = crate::hook_auth::token_dir(&cfg.db_path);
        let exit_dir = cfg.db_path.parent().unwrap_or_else(|| Path::new(".")).join(EXIT_DIR);
        let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        let engine = Self {
            inner: Arc::new(Inner {
                store: Mutex::new(store),
                tx,
                ptys: Mutex::new(HashMap::new()),
                pty_gen: std::sync::atomic::AtomicU64::new(0),
                host: cfg.host,
                pty_host: cfg.pty_host,
                status_windows: cfg.status_windows,
                new_host,
                replay_gen: Mutex::new(HashMap::new()),
                sizes: Mutex::default(),
                #[cfg(test)]
                pty_race_hook: Mutex::new(None),
                pending: Mutex::new(HashMap::new()),
                rt: Mutex::new(Runtime::default()),
                session_locks: Mutex::new(HashMap::new()),
                info: DaemonInfo {
                    version: cfg.version,
                    machine_label: cfg.machine_label,
                    home: Some(cfg.home.to_string_lossy().into_owned()).filter(|h| !h.is_empty()),
                },
                default_project: cfg.default_project,
                home: cfg.home,
                daemon_url: cfg.daemon_url,
                resolve_env: Mutex::new(None),
                hook_tokens,
                exit_dir,
                registry: Mutex::new(None),
                boot_watch: cfg.boot_watch,
                health: cfg.harness_doctor.then(|| Mutex::new(HealthCache::default())),
                repo_index: cfg.repo_root.map(|root| {
                    Mutex::new(RepoIndex {
                        root,
                        scanning: false,
                        scanned_at: None,
                    })
                }),
                boot_id: crate::restore::current_boot_id(),
                restored: std::sync::OnceLock::new(),
                opening_row: Mutex::new(()),
                prewarm: std::sync::atomic::AtomicBool::new(false),
            }),
        };
        engine.wire_hosts();
        Ok(engine)
    }

    /// Every host this engine drives: the default one, then the PTY host.
    fn hosts(&self) -> impl Iterator<Item = &Arc<dyn SessionHost>> {
        std::iter::once(&self.inner.host).chain(self.inner.pty_host.iter())
    }

    /// Hook up host notices, and adopt what a previous daemon left running
    /// (ADR-011: hosts outlive the daemon). Rows are reconciled with what was
    /// found: a host with no row of ours is left alone, a finished row's
    /// lingering host is released, and a host this daemon can't speak to
    /// parks its row as `held`.
    fn wire_hosts(&self) {
        let weak = Arc::downgrade(&self.inner);
        let notify: HostNotify = Arc::new(move |n| {
            let Some(inner) = weak.upgrade() else { return };
            let e = Self { inner };
            match n {
                HostNotice::Overrun { name } => e.schedule_replay(&name, ReplayReason::Lag),
                HostNotice::Exited { name } => {
                    // Off the host's reader thread: supervision calls back
                    // into the host.
                    let _ = std::thread::Builder::new().name("flow-exit".into()).spawn(move || e.supervise_id(&name));
                }
            }
        });
        let mine = self.default_socket();
        for h in self.hosts() {
            h.set_notify(notify.clone());
            for found in h.adopt_existing() {
                let name = found.name().to_string();
                let target = SessionRef::new(mine.clone(), name.clone());
                let row = self
                    .get(&name)
                    .ok()
                    .flatten()
                    .filter(|s| s.host == h.kind() && !s.adopted && owned_here(s, &mine));
                let Some(row) = row else {
                    tracing::info!(session = %name, host = %h.kind(), "flow: a session host with no row in this daemon's flow.db; leaving it running");
                    h.forget(&target);
                    continue;
                };
                if row.state.is_terminal() {
                    // Finished before the restart; its host was lingering.
                    h.kill_session(&target);
                    continue;
                }
                if let Adopted::Held { reason, .. } = found {
                    let att = Attention::new("held").with_detail(reason);
                    if let Err(e) = self.set_state(&name, SessionState::NeedsYou, Some(att)) {
                        tracing::warn!(session = %name, error = %e, "flow: could not mark a held session");
                    }
                }
            }
        }
    }

    /// Resolve harness binaries against `home` + `path` instead of this
    /// process's `HOME`/`PATH` (th-3cabf6). A test seam: the conformance rig
    /// installs a fake agent under a scratch HOME and must never fall through
    /// to a real CLI on the machine.
    pub fn set_resolve_env(&self, home: PathBuf, path: std::ffi::OsString) {
        *self.inner.resolve_env.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((home, path));
    }

    /// The default session host (th-64d4ab).
    fn host(&self) -> &dyn SessionHost {
        self.inner.host.as_ref()
    }

    /// The host of `kind`, when this engine has one.
    fn host_of(&self, kind: HostKind) -> Result<&dyn SessionHost> {
        self.hosts()
            .find(|h| h.kind() == kind)
            .map(AsRef::as_ref)
            .ok_or_else(|| anyhow!("this daemon has no {kind} session host (built or started without it)"))
    }

    /// The host `s` runs on: the one it was launched on, always (ADR-011
    /// §Migration).
    fn host_for(&self, s: &Session) -> Result<&dyn SessionHost> {
        self.host_of(s.host)
    }

    /// The kind of host new sessions launch on.
    #[must_use]
    pub fn new_session_host(&self) -> HostKind {
        self.inner.new_host
    }

    /// The host namespace new sessions go in, and the identity this engine
    /// supervises under ([`owned_here`]). The default host's, whichever host
    /// a row runs on, so flipping `SMOOTH_FLOW_HOST` never orphans a row.
    fn default_socket(&self) -> String {
        self.host().default_socket()
    }

    /// The host session of a launched session (see [`pane`]).
    fn pane(&self, s: &Session) -> Result<SessionRef> {
        pane(s, &self.default_socket())
    }

    /// `m`'s executable: [`Manifest::resolve_binary`], or against the
    /// [`Self::set_resolve_env`] override (bare first name when nothing resolves).
    fn resolve_bin(&self, m: &Manifest) -> String {
        let env = self.inner.resolve_env.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        // th-9f6814: without the override, against the pane's PATH — where it runs.
        let (home, path) = env.unwrap_or_else(|| (dirs_next::home_dir().unwrap_or_default(), crate::pane_path::pane_path()));
        m.resolve_binary_in(&home, &path)
            .map_or_else(|| m.binary.names[0].clone(), |p| p.to_string_lossy().into_owned())
    }

    // ── harnesses (th-0f6126) ─────────────────────────────────────────────

    /// Every manifest this engine knows: built-ins, `~/.smooth/harnesses/`,
    /// the project's `.smooth/harnesses/`, `th pkg` packages. Parsing them
    /// costs ~26 ms and the engine asks on every hook and every supervised
    /// session, so they are kept until a manifest file changes on disk
    /// (SMOODEV-4267). `th harness add` still needs no daemon restart.
    #[must_use]
    pub fn registry(&self) -> Arc<Registry> {
        let (home, project) = (&self.inner.home, &self.inner.default_project);
        let seen = Registry::fingerprint(home, Some(project));
        let mut cached = self.inner.registry.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((fingerprint, registry)) = cached.as_ref() {
            if *fingerprint == seen {
                return registry.clone();
            }
        }
        let registry = Arc::new(Registry::load(home, Some(project)));
        *cached = Some((seen, registry.clone()));
        registry
    }

    /// The stored sort/hide prefs.
    ///
    /// # Errors
    /// On a store failure.
    pub fn harness_prefs(&self) -> Result<Prefs> {
        Ok(self
            .with_store(|st| st.get_config(HARNESS_PREFS_KEY))?
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default())
    }

    // ── pairings (th-d98fde) ────────────────────────────────────────────────

    /// Every paired phone.
    ///
    /// # Errors
    /// On a store failure.
    pub fn pairings(&self) -> Result<Vec<Pairing>> {
        self.with_store(FlowStore::list_pairings)
    }

    /// One pairing by relay device id.
    ///
    /// # Errors
    /// On a store failure.
    pub fn pairing(&self, device: &str) -> Result<Option<Pairing>> {
        self.with_store(|st| st.pairing(device))
    }

    /// Persist a new (or rotated) pairing.
    ///
    /// # Errors
    /// On a store failure.
    pub fn upsert_pairing(&self, p: &Pairing) -> Result<()> {
        self.with_store(|st| st.upsert_pairing(p))
    }

    /// Revoke a pairing; `true` when it existed.
    ///
    /// # Errors
    /// On a store failure.
    pub fn remove_pairing(&self, device: &str) -> Result<bool> {
        self.with_store(|st| st.remove_pairing(device))
    }

    /// Record that the phone was heard from.
    ///
    /// # Errors
    /// On a store failure.
    pub fn touch_pairing(&self, device: &str, at: chrono::DateTime<chrono::Utc>) -> Result<()> {
        self.with_store(|st| st.touch_pairing(device, at))
    }

    /// The directory picker's rows (th-145e6b): every indexed git checkout
    /// matching `query`, best first, the fleet's own worktrees and projects
    /// ranked up. Answers from the stored index at once and starts a
    /// background rescan when the last one is stale. Empty for an engine
    /// without an index.
    ///
    /// # Errors
    /// On a store failure.
    pub fn repos(&self, query: &str, limit: usize) -> Result<RepoList> {
        let Some(index) = &self.inner.repo_index else {
            return Ok(RepoList {
                repos: Vec::new(),
                scanning: false,
                indexed: false,
            });
        };
        self.rescan_repos(false);
        let all = self.with_store(FlowStore::repos)?;
        // Normalised through `components()` so a session path spelled with
        // other separators (or a trailing slash) still matches the scanned one.
        let preferred: HashSet<String> = self
            .list()?
            .into_iter()
            .flat_map(|s| [s.worktree, s.project])
            .map(|p| Path::new(&p).components().collect::<PathBuf>().to_string_lossy().into_owned())
            .collect();
        let repos = crate::repos::rank(&all, query, &preferred, limit).into_iter().cloned().collect();
        let scanning = index.lock().unwrap_or_else(std::sync::PoisonError::into_inner).scanning;
        let indexed = !all.is_empty() || self.with_store(|st| st.get_config(REPO_SCANNED_KEY))?.is_some();
        Ok(RepoList { repos, scanning, indexed })
    }

    /// Start a background repo scan unless one is running, or (without
    /// `force`) the last is still fresh (th-145e6b). A no-op without an index.
    pub fn rescan_repos(&self, force: bool) {
        let Some(index) = &self.inner.repo_index else { return };
        let root = {
            let mut ix = index.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if ix.scanning || (!force && ix.scanned_at.is_some_and(|t| t.elapsed() < REPO_INDEX_TTL)) {
                return;
            }
            ix.scanning = true;
            ix.root.clone()
        };
        let engine = self.clone();
        let spawned = std::thread::Builder::new().name("flow-repo-index".into()).spawn(move || {
            let started = Instant::now();
            let found = crate::repos::scan(&root, crate::repos::MAX_DEPTH);
            let key = root.to_string_lossy().into_owned();
            let stored = {
                let mut st = engine.inner.store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                st.replace_repos(&key, &found)
                    .and_then(|()| st.set_config(REPO_SCANNED_KEY, &chrono::Utc::now().to_rfc3339()))
            };
            match stored {
                Ok(()) => tracing::info!(root = %key, repos = found.len(), ms = started.elapsed().as_millis(), "flow: indexed git repos"),
                Err(e) => tracing::warn!(error = %e, "flow: storing the repo index"),
            }
            if let Some(index) = &engine.inner.repo_index {
                let mut ix = index.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                ix.scanning = false;
                ix.scanned_at = Some(Instant::now());
            }
        });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "flow: could not start the repo index");
            index.lock().unwrap_or_else(std::sync::PoisonError::into_inner).scanning = false;
        }
    }

    /// The harness rows — `all = false` is the `flow.hello` list (hidden
    /// ones dropped), `all = true` is `GET /api/flow/harnesses`.
    ///
    /// # Errors
    /// On a store failure.
    pub fn harnesses(&self, all: bool) -> Result<Vec<HarnessInfo>> {
        let prefs = self.harness_prefs()?;
        let mut infos = self
            .registry()
            // th-9f6814: "installed" means found where a pane will look.
            .infos(&prefs, all, &self.inner.home, &crate::pane_path::pane_path());
        if let Some(cache) = &self.inner.health {
            let cache = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            for info in &mut infos {
                info.health = cache.by_name.get(&info.name).cloned();
            }
        }
        self.refresh_harness_health();
        Ok(infos)
    }

    /// Start a background harness-doctor pass unless one is running or the
    /// last is still fresh (th-51bf88). The first starts with the first
    /// request for the list (a client's `flow.hello`), so a daemon nobody
    /// looks at runs no CLI. When a verdict changes, every client
    /// gets `flow.harnesses` again, so a picker's badge appears or clears
    /// without a reconnect. A no-op for engines without the doctor.
    fn refresh_harness_health(&self) {
        let Some(cache) = &self.inner.health else { return };
        {
            let mut c = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if c.running || c.checked_at.is_some_and(|t| t.elapsed() < HEALTH_TTL) {
                return;
            }
            c.running = true;
        }
        let engine = self.clone();
        let spawned = std::thread::Builder::new().name("flow-harness-doctor".into()).spawn(move || {
            let resolve_env = engine.inner.resolve_env.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
            let machine = match resolve_env {
                // The conformance seam: judge the harnesses it resolves.
                Some((home, path)) => crate::doctor::Machine {
                    shell_path: path,
                    ..crate::doctor::Machine::daemon(home)
                },
                None => crate::doctor::Machine::daemon(engine.inner.home.clone()),
            };
            let fresh: HashMap<_, _> = engine
                .registry()
                .all()
                .iter()
                .map(|m| (m.name.clone(), crate::doctor::diagnose(m, &machine).health()))
                .collect();
            engine.store_harness_health(fresh);
        });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "flow: could not start the harness doctor");
            cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).running = false;
        }
    }

    /// Record a doctor pass; broadcast `flow.harnesses` if any verdict moved.
    fn store_harness_health(&self, fresh: HashMap<String, crate::harness::HarnessHealth>) {
        let Some(cache) = &self.inner.health else { return };
        let changed = {
            let mut c = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let changed = c.by_name != fresh;
            for (name, h) in &fresh {
                if h.verdict != "works" && c.by_name.get(name) != Some(h) {
                    tracing::info!(harness = %name, verdict = %h.verdict, reason = h.reason.as_deref().unwrap_or("-"), "flow: harness doctor");
                }
            }
            c.by_name = fresh;
            c.checked_at = Some(Instant::now());
            c.running = false;
            changed
        };
        if changed {
            match self.harnesses(false) {
                Ok(harnesses) => self.emit(ServerFrame::Harnesses { harnesses }),
                Err(e) => tracing::warn!(error = %e, "flow: harness list after a doctor pass"),
            }
        }
    }

    /// `PUT /api/flow/harnesses/prefs`: replace `order` and/or `hidden`
    /// (a `None` leaves that half alone), persist, broadcast
    /// `flow.harnesses`, return the full list.
    ///
    /// # Errors
    /// When a name is not a known harness, or on a store failure.
    pub fn set_harness_prefs(&self, order: Option<Vec<String>>, hidden: Option<Vec<String>>) -> Result<Vec<HarnessInfo>> {
        let registry = self.registry();
        let mut prefs = self.harness_prefs()?;
        for (field, names) in [("order", &order), ("hidden", &hidden)] {
            if let Some(names) = names {
                if let Some(bad) = names.iter().find(|n| registry.get(n).is_none()) {
                    bail!("{field}: `{bad}` is not a known harness (th harness list --all)");
                }
            }
        }
        if let Some(o) = order {
            prefs.order = o;
        }
        if let Some(h) = hidden {
            prefs.hidden = h;
        }
        let raw = serde_json::to_string(&prefs)?;
        self.with_store(|st| st.set_config(HARNESS_PREFS_KEY, &raw))?;
        self.emit(ServerFrame::Harnesses {
            harnesses: self.harnesses(false)?,
        });
        self.harnesses(true)
    }

    /// Compiled scrape rules for a kind (cached per engine).
    fn rules_for(&self, registry: &Registry, kind: &SessionKind) -> Option<Arc<ScrapeRules>> {
        if let Some(r) = self.rt().rules.get(kind.as_str()) {
            return Some(r.clone());
        }
        let m = registry.get(kind.as_str())?;
        let rules = Arc::new(ScrapeRules::compile(&m.state.scrape).ok()?);
        self.rt().rules.insert(kind.as_str().to_string(), rules.clone());
        Some(rules)
    }

    /// The pane environment a manifest asks for, rendered for `s`.
    fn launch_env(&self, m: Option<&Manifest>, s: &Session) -> Vec<(String, String)> {
        m.map(|m| {
            let mut env = crate::harness::render_env(
                &m.launch.env,
                &Vars {
                    session_id: s.agent_session_id.as_deref(),
                    cwd: Some(&s.worktree),
                    daemon_url: self.inner.daemon_url.as_deref(),
                    ..Default::default()
                },
            );
            // th-b00115: every agent pane names its row, so a hook or plugin
            // can post `flow_id` and bind without a pre-assigned session id.
            if !env.iter().any(|(k, _)| k == FLOW_ID_ENV) {
                env.push((FLOW_ID_ENV.to_string(), s.id.clone()));
            }
            env
        })
        .unwrap_or_default()
    }

    /// Mint a hook token for `id`'s next launch, write its file, and store its
    /// hash (th-91d032). `None` (logged) when the file can't be written: the
    /// session still launches, its hooks are refused, and state falls back to
    /// scraping. Failing closed is the point.
    fn issue_hook_token(&self, id: &str) -> Option<PathBuf> {
        let token = crate::hook_auth::mint();
        let issued = crate::hook_auth::write_token(&self.inner.hook_tokens, id, &token).and_then(|path| {
            self.with_store(|st| st.set_hook_token_hash(id, Some(&crate::hook_auth::hash(&token))))
                .map(|()| path)
        });
        match issued {
            Ok(path) => Some(path),
            Err(err) => {
                tracing::warn!(session = %id, error = %err, "flow: could not issue a hook token; hooks from this launch will be refused");
                let _ = self.with_store(|st| st.set_hook_token_hash(id, None));
                crate::hook_auth::remove_token(&self.inner.hook_tokens, id);
                None
            }
        }
    }

    /// Revoke `id`'s hook token: the process it was issued to is gone.
    fn revoke_hook_token(&self, id: &str) {
        let _ = self.with_store(|st| st.set_hook_token_hash(id, None));
        crate::hook_auth::remove_token(&self.inner.hook_tokens, id);
    }

    /// `<exit_dir>/<id>`: the prefix a pane wrapper appends `.<pid>.exit` to.
    fn exit_prefix(&self, id: &str) -> PathBuf {
        self.inner.exit_dir.join(id)
    }

    /// The exit code this launch's wrapper recorded, if any. Keyed by the
    /// row's pane pid, so an earlier launch's file never answers.
    fn recorded_exit(&self, s: &Session) -> Option<i32> {
        self.host_for(s).ok()?.recorded_exit(&self.exit_prefix(&s.id), s.pid?)
    }

    /// Remove every exit-code file (and half-written temp) of session `id`,
    /// and forget any pending exit-status wait for it.
    ///
    /// The wait is keyed by session id, and a relaunch (`kill --resume`, a
    /// crash resume) keeps the id. A wait left behind by a pane killed or
    /// removed mid-window would start the NEXT incarnation's clock in the
    /// past, and its first unreaped read would settle as Unknown at once —
    /// never resumed. Every caller of this marks an incarnation's end or a
    /// fresh launch, which is exactly when the wait must go.
    fn clear_exit_files(&self, id: &str) {
        self.rt().exit_pending.remove(id);
        self.host().clear_recorded_exits(&self.exit_prefix(id));
    }

    /// Subscribe to every broadcast frame.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<ServerFrame> {
        self.inner.tx.subscribe()
    }

    fn with_store<T>(&self, f: impl FnOnce(&FlowStore) -> Result<T>) -> Result<T> {
        let st = self.inner.store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&st)
    }

    fn rt(&self) -> std::sync::MutexGuard<'_, Runtime> {
        self.inner.rt.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn emit(&self, frame: ServerFrame) {
        let _ = self.inner.tx.send(frame);
    }

    fn emit_session(&self, s: &Session) {
        let mut session = s.clone();
        self.decorate(&mut session);
        self.emit(ServerFrame::Session { session });
    }

    /// Fill in how far `s.state` can be believed. A row another daemon
    /// supervises is that daemon's to judge; this one has no evidence either
    /// way and does not guess.
    fn decorate(&self, s: &mut Session) {
        if !s.kind.is_agent() || !owned_here(s, &self.default_socket()) {
            return;
        }
        let tracked = {
            let rt = self.rt();
            rt.status.get(&s.id).map(|t| (t.age(Instant::now()), t.confirmed_at()))
        };
        let (age, confirmed_at) = tracked.unwrap_or((None, None));
        let age = age.unwrap_or_else(|| Utc::now().signed_duration_since(s.updated_at).to_std().unwrap_or_default());
        s.confidence = crate::status::confidence(s.state, age, self.inner.status_windows);
        s.confirmed_at = confirmed_at.or(Some(s.updated_at));
    }

    /// Tell clients when a row's confidence moved with no state change.
    fn publish_confidence(&self, id: &str) -> Result<()> {
        let Some(s) = self.get(id)? else { return Ok(()) };
        let changed = {
            let mut rt = self.rt();
            let t = rt.status.entry(id.to_string()).or_default();
            let changed = t.published != s.confidence;
            t.published = s.confidence;
            changed
        };
        if changed {
            tracing::info!(session = %id, state = %s.state, confidence = s.confidence.as_str(), "flow: confidence changed");
            self.emit(ServerFrame::Session { session: s });
        }
        Ok(())
    }

    /// The `flow.hello` frame for a new client.
    ///
    /// # Errors
    /// On a store failure.
    pub fn hello(&self) -> Result<ServerFrame> {
        Ok(ServerFrame::Hello {
            daemon: self.inner.info.clone(),
            sessions: self.list()?,
            harnesses: self.harnesses(false)?,
        })
    }

    /// All sessions, newest first.
    ///
    /// # Errors
    /// On a store failure.
    pub fn list(&self) -> Result<Vec<Session>> {
        let mut rows = self.with_store(FlowStore::list)?;
        for s in &mut rows {
            self.decorate(s);
        }
        Ok(rows)
    }

    /// One session.
    ///
    /// # Errors
    /// On a store failure; `Ok(None)` for an unknown id.
    pub fn get(&self, id: &str) -> Result<Option<Session>> {
        let mut row = self.with_store(|st| st.get(id))?;
        if let Some(s) = &mut row {
            self.decorate(s);
        }
        Ok(row)
    }

    fn require(&self, id: &str) -> Result<Session> {
        self.get(id)?.ok_or_else(|| anyhow!("no such session: {id}"))
    }

    /// Transition + broadcast (`flow.session`, and `flow.attention` when the
    /// attention changed).
    #[allow(clippy::needless_pass_by_value)]
    fn set_state(&self, id: &str, state: SessionState, mut attention: Option<Attention>) -> Result<Option<Session>> {
        let before = self.get(id)?;
        if let Some(b) = &before {
            self.turn_boundary(b, state);
        }
        if let Some(att) = &mut attention {
            // The same ask raised again is still the ask that began back then.
            let began = before
                .as_ref()
                .and_then(|b| b.attention.as_ref())
                .filter(|b| b.reason == att.reason)
                .and_then(|b| b.since);
            att.since = began.or_else(|| Some(Utc::now()));
        }
        {
            let now = Instant::now();
            let mut rt = self.rt();
            let t = rt.status.entry(id.to_string()).or_default();
            t.confirm(now);
            t.set_asking(state == SessionState::NeedsYou, now);
        }
        let after = self.with_store(|st| st.set_state(id, state, attention.as_ref()))?;
        if let Some(s) = &after {
            self.emit_session(s);
            if before.as_ref().map(|b| &b.attention) != Some(&s.attention) {
                self.emit(ServerFrame::Attention {
                    id: id.to_string(),
                    attention: s.attention.clone(),
                });
            }
            if before.as_ref().map(|b| b.state) != Some(s.state) {
                self.event(id, EventKind::System, &state_line(s));
            }
        }
        Ok(after)
    }

    // ── SmoothFlow Diff (th-26f5b9) ──────────────────────────────────────

    /// Take a turn snapshot when `s` moving to `next` crosses a turn
    /// boundary (see `diff::snapshot`). Synchronous on purpose: called from
    /// the hook that reports the transition, so the start tree is written
    /// before the agent's first edit of the turn. Never fails the caller.
    fn turn_boundary(&self, s: &Session, next: SessionState) {
        if s.state == next || !s.kind.is_agent() || s.worktree.is_empty() || !diff::snapshot::enabled(std::env::var(diff::snapshot::ENV).ok().as_deref()) {
            return;
        }
        let wt = Path::new(&s.worktree);
        if !diff::git::is_repo(wt) {
            return;
        }
        let snaps = self.with_store(|st| st.snapshots(&s.id)).unwrap_or_default();
        let Some(kind) = diff::snapshot::boundary(next, diff::snapshot::open_turn(&snaps)) else {
            return;
        };
        let started = Instant::now();
        match diff::git::snapshot_tree(wt) {
            Ok(tree) => {
                if let Err(e) = self.with_store(|st| st.add_snapshot(&s.id, kind, &tree, diff::snapshot::KEEP_SNAPSHOTS)) {
                    tracing::warn!(session = %s.id, error = %e, "flow: recording a turn snapshot");
                }
                if kind == diff::SnapKind::End {
                    self.emit(ServerFrame::DiffChanged { id: s.id.clone() });
                }
                tracing::debug!(session = %s.id, kind = kind.as_str(), %tree, ms = started.elapsed().as_millis(), "flow: turn snapshot");
            }
            Err(e) => tracing::debug!(session = %s.id, error = %e, "flow: turn snapshot skipped"),
        }
    }

    /// The session's turn snapshots, oldest first.
    ///
    /// # Errors
    /// On a store failure.
    pub fn snapshots(&self, id: &str) -> Result<Vec<diff::Snapshot>> {
        self.with_store(|st| st.snapshots(id))
    }

    /// `flow.diff`: the structured diff of the session's worktree against
    /// `base` (`path` narrows it to one file).
    ///
    /// # Errors
    /// Unknown session, a session outside a repo, or git refusing.
    pub fn diff(&self, id: &str, base: diff::DiffBase, path: Option<&str>) -> Result<diff::Diff> {
        let s = self.require(id)?;
        refuse_remote_diff(&s)?;
        let snaps = self.snapshots(id)?;
        diff::compute(Path::new(&s.worktree), base, &snaps, path)
    }

    /// `flow.diff.revert|stage|unstage`: one hunk, by id.
    ///
    /// # Errors
    /// `stale:` when the hunk is gone or no longer applies; nothing written.
    pub fn diff_action(&self, id: &str, base: diff::DiffBase, hunk_id: &str, action: diff::HunkAction) -> Result<diff::ActionOutcome> {
        let s = self.require(id)?;
        refuse_remote_diff(&s)?;
        // Serialised with the turn snapshots and hooks of this session.
        let lock = self.session_lock(id);
        let _guard = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let snaps = self.snapshots(id)?;
        let out = diff::act(Path::new(&s.worktree), base, &snaps, hunk_id, action)?;
        let verb = match action {
            diff::HunkAction::Revert => "reverted",
            diff::HunkAction::Stage => "staged",
            diff::HunkAction::Unstage => "unstaged",
        };
        self.event(id, EventKind::System, &format!("diff: {verb} a hunk of {}", out.file));
        self.emit(ServerFrame::DiffChanged { id: id.to_string() });
        Ok(out)
    }

    /// `flow.diff.review`: send a batch of review comments to the session's
    /// agent as ONE steer message (via `send`). Returns the message sent.
    ///
    /// # Errors
    /// A shell, an agent that cannot take a prompt now (needs_you, limited,
    /// done, dead), no comments, or a failed send.
    pub fn diff_review(&self, id: &str, base: diff::DiffBase, comments: &[diff::ReviewComment]) -> Result<String> {
        let s = self.require(id)?;
        if !s.kind.is_agent() {
            bail!("{id} is a shell — a review goes to an agent");
        }
        if matches!(
            s.state,
            SessionState::NeedsYou | SessionState::Limited | SessionState::Done | SessionState::Dead
        ) {
            bail!(
                "blocked: {id} is {} — it cannot take a review now{}",
                s.state.as_str(),
                if s.state == SessionState::NeedsYou {
                    " (answer its approval first)"
                } else {
                    ""
                }
            );
        }
        let comments: Vec<diff::ReviewComment> = comments.iter().filter(|c| !c.text.trim().is_empty()).cloned().collect();
        if comments.is_empty() {
            bail!("no review comments to send");
        }
        let snaps = self.snapshots(id)?;
        let wt = Path::new(&s.worktree);
        // The excerpts come from the diff as it is now; a diff that can't be
        // computed still sends the comments, just without excerpts.
        let files = diff::resolve(wt, base, &snaps)
            .and_then(|r| diff::raw(wt, &r))
            .map(|(f, _)| f)
            .unwrap_or_default();
        let message = diff::review_message(base, &files, &comments);
        self.send(id, &message)?;
        Ok(message)
    }

    // ── events (th-d33afa) ───────────────────────────────────────────────

    /// Append one line to the session's event stream and broadcast it as
    /// `flow.event`. Never fails the caller: the stream is a view, the
    /// state change it describes already happened.
    fn event(&self, id: &str, kind: EventKind, text: &str) {
        match self.with_store(|st| st.add_event(id, kind, text)) {
            Ok(event) => self.emit(ServerFrame::Event { id: id.to_string(), event }),
            Err(e) => tracing::warn!(session = %id, error = %e, "flow: recording event"),
        }
    }

    /// The buffered event stream (last [`crate::store::EVENT_BUFFER`]),
    /// oldest first — replayed to a client on `flow.attach`.
    ///
    /// # Errors
    /// On a store failure.
    pub fn events(&self, id: &str) -> Result<Vec<FlowEvent>> {
        self.with_store(|st| st.events(id))
    }

    /// Create a worktree `../<repo>-<pearl>-<slug>` on branch `<pearl>-<slug>`
    /// from `project`'s current HEAD (idempotent when it already exists).
    ///
    /// # Errors
    /// When git refuses.
    pub fn create_worktree(project: &Path, pearl_id: &str, slug: &str, base: &str) -> Result<PathBuf> {
        let branch = format!("{pearl_id}-{slug}");
        let path = Self::pearl_worktree_path(project, pearl_id, slug);
        if path.exists() {
            return Ok(path);
        }
        let path_s = path.to_string_lossy().into_owned();
        git(project, &["worktree", "add", &path_s, "-b", &branch, base])?;
        Ok(path)
    }

    /// Where [`Self::create_worktree`] puts `pearl_id`'s worktree: decided
    /// without touching git, so a row can name it before it exists.
    #[must_use]
    pub fn pearl_worktree_path(project: &Path, pearl_id: &str, slug: &str) -> PathBuf {
        let repo = project.file_name().map_or_else(|| "repo".into(), |f| f.to_string_lossy().into_owned());
        project.parent().unwrap_or(project).join(format!("{repo}-{pearl_id}-{slug}"))
    }

    /// Create a worktree `../<repo>-<slug(branch)>` checked out on exactly
    /// `branch` (th-8b3918, `project_setup`): the existing local branch when
    /// there is one, else a new branch from `base`. Idempotent when the path
    /// already exists.
    ///
    /// # Errors
    /// When `branch` is not a valid branch name, or git refuses.
    pub fn create_branch_worktree(project: &Path, branch: &str, base: &str) -> Result<PathBuf> {
        let branch = branch.trim();
        // `check-ref-format --branch` is git's own rule; the leading-dash test
        // also keeps the name from ever being read as an option.
        if branch.is_empty() || branch.starts_with('-') || git(project, &["check-ref-format", "--branch", branch]).is_err() {
            bail!("not a valid branch name: {branch:?}");
        }
        let repo = project.file_name().map_or_else(|| "repo".into(), |f| f.to_string_lossy().into_owned());
        let slug = slugify(branch, 48);
        let slug = if slug.is_empty() { "branch".to_string() } else { slug };
        let path = project.parent().unwrap_or(project).join(format!("{repo}-{slug}"));
        if path.exists() {
            return Ok(path);
        }
        let path_s = path.to_string_lossy().into_owned();
        let local = format!("refs/heads/{branch}");
        if git(project, &["rev-parse", "--verify", "--quiet", &local]).is_ok() {
            git(project, &["worktree", "add", &path_s, branch])?;
        } else {
            git(project, &["worktree", "add", &path_s, "-b", branch, base])?;
        }
        Ok(path)
    }

    /// The `$HOME` this engine resolves harnesses and user files against
    /// (a tempdir under test). Hosts derive user-facing default locations —
    /// `project_setup`'s `~/dev` clone root — from it rather than from the
    /// process environment, so a scratch engine never touches the real home.
    #[must_use]
    pub fn home(&self) -> &Path {
        &self.inner.home
    }

    /// The main checkout new sessions default to.
    #[must_use]
    pub fn default_project(&self) -> &Path {
        &self.inner.default_project
    }

    /// `flow.new`, all of it before returning: create the worktree, launch,
    /// infer. For a caller that acts on the session next (a fan-out, an MCP
    /// tool, `th flow new`) and wants a failure as an error.
    ///
    /// # Errors
    /// When the worktree can't be resolved/created or tmux refuses.
    pub fn new_session(&self, mut req: NewRequest) -> Result<Session> {
        let opened = Instant::now();
        if let Some(s) = self.open_if_remote(&mut req)? {
            return Ok(s);
        }
        if !req.kind.is_agent() {
            return self.open_shell(req);
        }
        let opening = self.plan_agent(&mut req)?;
        let id = opening.session.id.clone();
        self.open_agent(&opening)?;
        crate::timing::stage(&id, "new_total", opened);
        self.require(&id)
    }

    /// `flow.new` for a client with a person waiting on it (SMOODEV-4267):
    /// the row, `starting`, is broadcast and returned at once, and the slow
    /// part runs on its own thread. In the order launching needs: worktree,
    /// then launch, then inference, which took ~1 s in a real checkout and
    /// ~10 s for a large worktree when they ran on the request path. A
    /// failure from here on lands on the row (`dead` + [`LAUNCH_FAILED`]),
    /// not in this reply. Clients can attach and type meanwhile; see
    /// [`Self::attach`].
    ///
    /// A shell is already fast ([`Self::open_shell`]) and goes the one way.
    ///
    /// # Errors
    /// What can be refused without a subprocess: an unknown kind, a directory
    /// that isn't there, a store failure.
    pub fn begin_session(&self, mut req: NewRequest) -> Result<Session> {
        if !req.kind.is_agent() {
            return self.new_session(req);
        }
        // Starting `ssh` is as quick as starting a shell, and there is no
        // worktree or inference to wait for, so this one needs no thread.
        if let Some(s) = self.open_if_remote(&mut req)? {
            return Ok(s);
        }
        let opening = self.plan_agent(&mut req)?;
        let session = opening.session.clone();
        let e = self.clone();
        let spawned = std::thread::Builder::new().name("flow-open".into()).spawn(move || {
            if let Err(err) = e.open_agent(&opening) {
                tracing::debug!(error = %format!("{err:#}"), "flow: session did not open (recorded on its row)");
            }
        });
        if let Err(err) = spawned {
            self.rt().launching.remove(&session.id);
            return Err(self.launch_failed(&session.id, None, anyhow!(err).context("start the launch thread")));
        }
        Ok(session)
    }

    /// Open `req` over `ssh` if it asks for that, or if it splits a pane that
    /// runs there. Both `flow.new` paths come through here, whatever the kind.
    fn open_if_remote(&self, req: &mut NewRequest) -> Result<Option<Session>> {
        self.resolve_cwd_of(req)?;
        match req.remote.clone() {
            Some(remote) => self.new_remote(req, &remote).map(Some),
            None => Ok(None),
        }
    }

    /// `flow.new {kind: shell}`: resolve the worktree, then [`Self::new_shell`].
    fn open_shell(&self, mut req: NewRequest) -> Result<Session> {
        self.resolve_cwd_of(&mut req)?;
        let project = request_project(&req, &self.inner.default_project);
        let worktree = match (&req.worktree, &req.pearl_id) {
            (Some(w), _) => PathBuf::from(w),
            (None, Some(pearl)) => {
                let slug = worktree_slug(&req);
                Self::create_worktree(&project, pearl, &slug, "HEAD")?
            }
            (None, None) => project.clone(),
        };
        if !worktree.is_dir() {
            bail!("worktree does not exist: {}", worktree.display());
        }
        self.new_shell(&req, &project, &worktree)
    }

    /// Decide everything about a new agent that takes no subprocess beyond
    /// finding the project, create its row, and tell every client. Nothing
    /// here waits on `git worktree add`, `th pearls` or the host.
    fn plan_agent(&self, req: &mut NewRequest) -> Result<Opening> {
        let opened = Instant::now();
        self.resolve_cwd_of(req)?;
        let project = request_project(req, &self.inner.default_project);
        let t = crate::timing::stage("-", "resolve_project", opened);
        let mut make_worktree = None;
        let worktree = match (&req.worktree, &req.pearl_id) {
            (Some(w), _) => PathBuf::from(w),
            (None, Some(pearl)) => {
                let slug = worktree_slug(req);
                let path = Self::pearl_worktree_path(&project, pearl, &slug);
                make_worktree = Some((project.clone(), pearl.clone(), slug));
                path
            }
            (None, None) => project.clone(),
        };
        if make_worktree.is_none() && !worktree.is_dir() {
            bail!("worktree does not exist: {}", worktree.display());
        }
        let registry = self.registry();
        let t = crate::timing::stage("-", "manifests", t);
        let manifest = manifest_for(&registry, &req.kind)?;
        let agent_session_id = (manifest.launch.session_id == SessionIdMode::Preassigned).then(|| uuid::Uuid::new_v4().to_string());
        let prompt = req.prompt.as_deref().map(str::trim).filter(|p| !p.is_empty());
        let paste = manifest.launch.prompt_as == PromptAs::Paste;
        let worktree_s = worktree.to_string_lossy().into_owned();
        let vars = Vars {
            prompt: if paste { None } else { prompt },
            session_id: agent_session_id.as_deref(),
            cwd: Some(&worktree_s),
            model: req.model.as_deref(),
            daemon_url: self.inner.daemon_url.as_deref(),
        };
        let explicit = req.argv.clone().filter(|a| !a.is_empty());
        let defaulted = explicit.is_none();
        let mut argv = match explicit {
            Some(a) => a,
            None => default_argv(&registry, &req.kind, &vars)?,
        };
        // An explicit bare `claude`/`codex`/`opencode` gets the same shim-safe
        // resolution as the default argv.
        if defaulted || argv.first().is_some_and(|a| manifest.is_bare_name(a)) {
            argv[0] = self.resolve_bin(manifest);
        }
        let t = crate::timing::stage("-", "argv", t);
        // th-c103c1: nothing here is demanded of the caller — the pearl, the
        // branch and the title are inferred from the worktree when they were
        // not given. An explicit value always wins. Inference takes a
        // subprocess, so the row starts with what is known and
        // `Self::infer_row` fills in the rest.
        let provisional_title = req
            .title
            .is_none()
            .then(|| default_title(&req.kind, req.prompt.as_deref(), req.pearl_id.as_deref(), None, &worktree));
        let title = req.title.clone().or_else(|| provisional_title.clone()).unwrap_or_default();
        let branch = make_worktree.as_ref().map(|(_, pearl, slug)| format!("{pearl}-{slug}"));
        let opening_row = self.lock_opening_row();
        let session = self.with_store(|st| {
            st.create(NewSession {
                kind: Some(req.kind.clone()),
                title,
                project: project.to_string_lossy().into_owned(),
                worktree: worktree_s.clone(),
                branch,
                pearl_id: req.pearl_id.clone(),
                agent_session_id: agent_session_id.clone(),
                argv: argv.clone(),
                tmux_session: None,
                tmux_socket: Some(req.tmux_socket.clone().unwrap_or_else(|| self.default_socket())),
                owner: Some(self.default_socket()),
                fan_out_id: req.fan_out_id.clone(),
                adopted: false,
                host: Some(self.inner.new_host),
                remote: None,
            })
        })?;
        self.rt().launching.insert(session.id.clone(), PendingOpen::default());
        drop(opening_row);
        self.emit_session(&session);
        crate::timing::stage(&session.id, "row", t);
        let env = self.launch_env(Some(manifest), &session);
        let can_see_idle = can_see_idle(manifest);
        Ok(Opening {
            kind: req.kind.clone(),
            prompt: req.prompt.clone(),
            pearl_given: req.pearl_id.is_some(),
            paste: paste.then_some(prompt).flatten().map(|p| (p.to_string(), can_see_idle)),
            session,
            argv,
            env,
            make_worktree,
            provisional_title,
        })
    }

    /// The slow half of `flow.new`: worktree, launch, then inference.
    fn open_agent(&self, opening: &Opening) -> Result<()> {
        let launched = self.launch_opening(opening);
        let id = &opening.session.id;
        let pending = self.rt().launching.remove(id);
        let session = launched?;
        if let Some(pending) = pending {
            self.apply_pending(id, &pending);
        }
        if let (Some(s), Some((prompt, can_see_idle))) = (&session, opening.paste.clone()) {
            self.schedule_paste(&s.id, prompt, can_see_idle);
        }
        if session.is_some() {
            self.watch_boot(id);
            self.infer_row(opening);
        }
        Ok(())
    }

    /// Create the worktree and launch, holding the session's lock: a `kill`
    /// or `close` meanwhile waits and then acts on a real process, or, if it
    /// got there first, this launches nothing (`Ok(None)`).
    fn launch_opening(&self, o: &Opening) -> Result<Option<Session>> {
        let id = &o.session.id;
        let lock = self.session_lock(id);
        let _held = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.get(id)?.is_none_or(|s| s.state.is_terminal()) {
            tracing::info!(session = %id, "flow: closed before it launched");
            return Ok(None);
        }
        if let Some((project, pearl, slug)) = &o.make_worktree {
            let started = Instant::now();
            if let Err(err) = Self::create_worktree(project, pearl, slug, "HEAD") {
                return Err(self.launch_failed(id, None, anyhow!("creating the worktree: {err:#}")));
            }
            crate::timing::stage(id, "worktree", started);
        }
        self.launch(&o.session, &o.argv, &o.env).map(Some)
    }

    /// What clients did while `id` was launching, now that it is running.
    fn apply_pending(&self, id: &str, pending: &PendingOpen) {
        // Input first: a key pressed now goes straight to the process, so what
        // was typed before it must already be there.
        if !pending.input.is_empty() {
            if let Err(e) = self.input(id, &pending.input) {
                tracing::warn!(session = %id, error = %e, bytes = pending.input.len(), "flow: could not deliver what was typed during the launch");
            }
        }
        if let Some((cols, rows)) = pending.size.filter(|_| pending.clients > 0) {
            for _ in 0..pending.clients {
                if let Err(e) = self.attach(id, cols, rows) {
                    tracing::debug!(session = %id, error = %e, "flow: attaching a client that was waiting on the launch");
                }
            }
            // They were told nothing at their attach: there was no terminal.
            self.schedule_replay(id, ReplayReason::Attach);
        }
    }

    /// `prompt_as = "paste"`: queue the prompt for the supervisor to paste.
    fn schedule_paste(&self, id: &str, prompt: String, can_see_idle: bool) {
        let now = Instant::now();
        let (at, wait_idle_until) = if can_see_idle {
            (now + PASTE_MIN_DELAY, Some(now + PASTE_IDLE_WAIT))
        } else {
            (now + PASTE_DELAY, None)
        };
        let pending = PendingPaste {
            prompt,
            at,
            wait_idle_until,
            asked: now,
        };
        self.rt().paste_at.insert(id.to_string(), pending);
    }

    /// Supervise a just-launched agent often, until it reads ready and any
    /// paste is in: the 2 s tick would otherwise add a second on average to
    /// every harness whose ready state is scraped.
    fn watch_boot(&self, id: &str) {
        if !self.inner.boot_watch {
            return;
        }
        let e = self.clone();
        let id = id.to_string();
        let spawned = std::thread::Builder::new().name("flow-boot".into()).spawn(move || {
            let until = Instant::now() + BOOT_WATCH_MAX;
            while Instant::now() < until {
                std::thread::sleep(BOOT_WATCH_EVERY);
                let Ok(Some(s)) = e.get(&id) else { return };
                if s.state.is_terminal() || (s.state != SessionState::Starting && !e.rt().paste_at.contains_key(&id)) {
                    return;
                }
                e.supervise_id(&id);
            }
        });
        if let Err(err) = spawned {
            tracing::debug!(error = %err, "flow: no boot watcher; the supervision tick still runs");
        }
    }

    /// Fill in what [`Self::plan_agent`] left for inference: the branch, the
    /// pearl and a better title, unless they were given or the row has been
    /// renamed since.
    fn infer_row(&self, o: &Opening) {
        let id = &o.session.id;
        let started = Instant::now();
        let worktree = PathBuf::from(&o.session.worktree);
        let inferred = crate::infer::gather(&worktree);
        crate::timing::stage(id, "infer", started);
        let branch = inferred.branch.clone().or_else(|| git(&worktree, &["rev-parse", "--abbrev-ref", "HEAD"]).ok());
        let pearl = if o.pearl_given { None } else { inferred.pearl_id.clone() };
        let named = o.session.pearl_id.as_deref().or(pearl.as_deref());
        let title = o
            .provisional_title
            .as_deref()
            .filter(|provisional| self.get(id).ok().flatten().is_some_and(|s| s.title == *provisional))
            .map(|_| default_title(&o.kind, o.prompt.as_deref(), named, Some(&inferred.title), &worktree));
        let wrote = self.with_store(|st| st.set_meta(id, title.as_deref(), branch.as_deref(), pearl.as_deref()));
        match wrote {
            Ok(()) => {
                if let Ok(Some(s)) = self.get(id) {
                    self.emit_session(&s);
                }
            }
            Err(e) => tracing::warn!(session = %id, error = %e, "flow: recording what was inferred"),
        }
    }

    /// `id` has a row but no process yet: wait until that is settled, for a
    /// caller with nowhere to put its request meanwhile.
    fn await_launch(&self, id: &str) {
        let until = Instant::now() + LAUNCH_WAIT;
        while self.rt().launching.contains_key(id) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// `flow.new {remote}` (SMOODEV-4269): a row whose process is a local
    /// `ssh`. The harness binary is the manifest's bare name, resolved on the
    /// remote `PATH`, so this machine needs none of it. There is no local
    /// worktree, no pearl and no hooks: state comes from reading the screen.
    fn new_remote(&self, req: &NewRequest, remote: &RemoteTarget) -> Result<Session> {
        let remote = RemoteTarget::new(&remote.host, remote.cwd.as_deref())?;
        if req.worktree.is_some() || req.project.is_some() || req.pearl_id.is_some() || req.fan_out_id.is_some() {
            bail!("a remote session has no local worktree, project, pearl or fan-out; give it a remote directory instead");
        }
        let registry = self.registry();
        let explicit = req.argv.clone().filter(|a| !a.is_empty());
        let prompt = req.prompt.as_deref().map(str::trim).filter(|p| !p.is_empty());
        let (manifest, agent_session_id, argv, title) = if req.kind.is_agent() {
            let m = manifest_for(&registry, &req.kind)?;
            if m.state.source == StateSource::Native {
                bail!("{} reports its turns to a local daemon, so it can't run over SSH yet", m.name);
            }
            let id = (m.launch.session_id == SessionIdMode::Preassigned).then(|| uuid::Uuid::new_v4().to_string());
            let paste = m.launch.prompt_as == PromptAs::Paste;
            let vars = Vars {
                prompt: if paste { None } else { prompt },
                session_id: id.as_deref(),
                cwd: remote.cwd.as_deref(),
                model: req.model.as_deref(),
                daemon_url: None,
            };
            let argv = explicit.unwrap_or_else(|| {
                let mut v = vec![m.binary.names[0].clone()];
                v.extend(crate::harness::render_argv(&m.launch.argv, &vars));
                v
            });
            let title = default_title(&req.kind, prompt, None, None, Path::new(&remote.host));
            (Some(m), id, argv, title)
        } else {
            (None, None, explicit.unwrap_or_default(), remote.label())
        };
        let opening_row = self.lock_opening_row();
        let session = self.with_store(|st| {
            st.create(NewSession {
                kind: Some(req.kind.clone()),
                title,
                project: remote.project(),
                worktree: String::new(),
                agent_session_id,
                argv: argv.clone(),
                tmux_socket: Some(req.tmux_socket.clone().unwrap_or_else(|| self.default_socket())),
                owner: Some(self.default_socket()),
                host: Some(self.inner.new_host),
                remote: Some(remote.clone()),
                ..Default::default()
            })
        })?;
        if session.kind.is_agent() {
            self.rt().launching.insert(session.id.clone(), PendingOpen::default());
        }
        drop(opening_row);
        let launched = self.launch(&session, &argv, &[]);
        let pending = self.rt().launching.remove(&session.id);
        let session = launched?;
        if let Some(pending) = pending {
            self.apply_pending(&session.id, &pending);
        }
        if let Some(t) = req.title.as_deref() {
            self.with_store(|st| st.rename(&session.id, Some(t)))?;
            self.emit_session(&self.require(&session.id)?);
        }
        let Some(m) = manifest else {
            // Ready as far as the engine can tell: a login prompt is in the pane.
            return Ok(self.set_state(&session.id, SessionState::Idle, None)?.unwrap_or(session));
        };
        if let (true, Some(p)) = (m.launch.prompt_as == PromptAs::Paste, prompt) {
            self.schedule_paste(&session.id, p.to_string(), can_see_idle(m));
        }
        self.watch_boot(&session.id);
        self.require(&session.id)
    }

    /// `flow.new {kind: shell}` (SMOODEV-4127): as fast as a terminal. A
    /// pre-warmed spare in this directory is claimed when there is one; the
    /// pearl is inferred off the request path (a `th` call is ~100 ms); the
    /// tab's name is the directory's until the supervision tick names it
    /// from the pane ([`crate::autotitle`]). A `title` in the request is a
    /// name someone chose, so it pins.
    fn new_shell(&self, req: &NewRequest, project: &Path, worktree: &Path) -> Result<Session> {
        let socket = req.tmux_socket.clone().unwrap_or_else(|| self.default_socket());
        let branch = git(worktree, &["rev-parse", "--abbrev-ref", "HEAD"]).ok();
        let home = self.inner.home.to_string_lossy().into_owned();
        let row = |argv: Vec<String>| NewSession {
            kind: Some(req.kind.clone()),
            title: crate::autotitle::initial(worktree, &home),
            project: project.to_string_lossy().into_owned(),
            worktree: worktree.to_string_lossy().into_owned(),
            branch: branch.clone(),
            pearl_id: req.pearl_id.clone(),
            agent_session_id: None,
            argv,
            tmux_session: None,
            tmux_socket: Some(socket.clone()),
            owner: Some(self.default_socket()),
            fan_out_id: req.fan_out_id.clone(),
            adopted: false,
            host: Some(self.inner.new_host),
            remote: None,
        };
        let claimable = req.argv.is_none() && req.fan_out_id.is_none();
        let spare = if claimable { self.claim_spare(worktree, &socket) } else { None };
        let session = if let Some(sp) = spare {
            let s = self.with_store(|st| st.create_with_id(&sp.id, row(sp.argv.clone())))?;
            self.with_store(|st| st.set_process(&s.id, Some(&s.id), Some(sp.pid), sp.pid_start, &sp.argv))?;
            tracing::info!(session = %s.id, dir = %worktree.display(), "flow: new shell claimed a pre-warmed spare");
            self.require(&s.id)?
        } else {
            let argv = req.argv.clone().filter(|a| !a.is_empty()).unwrap_or_else(shell_argv);
            let s = self.with_store(|st| st.create(row(argv.clone())))?;
            self.launch(&s, &argv, &[])?
        };
        if let Some(t) = req.title.as_deref() {
            self.with_store(|st| st.rename(&session.id, Some(t)))?;
        }
        // A shell has no hooks and nothing to scrape — it is simply ready.
        let session = self.set_state(&session.id, SessionState::Idle, None)?.unwrap_or(session);
        if session.pearl_id.is_none() {
            self.infer_pearl_later(&session);
        }
        // The next ⌘N here is the likeliest one.
        self.warm(worktree, &socket);
        Ok(session)
    }

    /// Fill in a shell's pearl from its worktree, off the caller's path.
    fn infer_pearl_later(&self, s: &Session) {
        let e = self.clone();
        let id = s.id.clone();
        let dir = PathBuf::from(&s.worktree);
        let _ = std::thread::Builder::new().name("flow-infer".into()).spawn(move || {
            let Some(pearl) = crate::infer::gather(&dir).pearl_id else { return };
            if e.with_store(|st| st.set_meta(&id, None, None, Some(&pearl))).is_ok() {
                if let Ok(s) = e.require(&id) {
                    e.emit_session(&s);
                }
            }
        });
    }

    /// Keep pre-warmed shells from now on (SMOODEV-4127, [`crate::prewarm`]),
    /// first reaping the spares a previous daemon left on this engine's
    /// socket. Off until called: tests and scratch engines keep no shells up.
    pub fn enable_prewarm(&self) {
        let Some(host) = self.spare_host() else { return };
        let socket = self.default_socket();
        for name in host.list(&socket) {
            let Some(id) = name.strip_prefix(crate::prewarm::SPARE_PREFIX) else {
                continue;
            };
            tracing::info!(spare = %name, "flow: reaping a pre-warmed shell an earlier daemon left");
            host.kill_session(&SessionRef::new(socket.clone(), name.clone()));
            host.clear_recorded_exits(&self.exit_prefix(id));
        }
        // A `pty` spare runs under its final session id, so its name says
        // nothing: the ids recorded while it waited do (SMOODEV-4238). One
        // that has a row was claimed; the rest are an earlier daemon's.
        let recorded = self.with_store(|st| st.take_config(&self.spares_key())).ok().flatten().unwrap_or_default();
        for id in serde_json::from_str::<Vec<String>>(&recorded).unwrap_or_default() {
            if matches!(self.get(&id), Ok(None)) {
                tracing::info!(spare = %id, "flow: reaping a pre-warmed shell an earlier daemon left");
                host.kill_session(&SessionRef::new(socket.clone(), host.spare_name(&id)));
                host.clear_recorded_exits(&self.exit_prefix(&id));
            }
        }
        self.inner.prewarm.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// The host spares run on: the one new sessions launch on, when it can
    /// keep them (SMOODEV-4238: `pty` as well as tmux).
    fn spare_host(&self) -> Option<&dyn SessionHost> {
        self.host_of(self.inner.new_host).ok().filter(|h| h.can_prewarm())
    }

    /// The `config` key listing this daemon's waiting spares.
    fn spares_key(&self) -> String {
        format!("prewarm_spares:{}", self.default_socket())
    }

    /// Add spare `id` to, or drop it from, the recorded list, so a daemon
    /// that dies with spares up can reap them on its next start.
    fn note_spare(&self, id: &str, waiting: bool) {
        let key = self.spares_key();
        let noted = self.with_store(|st| {
            let mut ids: Vec<String> = st.get_config(&key)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
            ids.retain(|x| x != id);
            if waiting {
                ids.push(id.to_string());
            }
            if ids.is_empty() {
                st.take_config(&key).map(drop)
            } else {
                st.set_config(&key, &serde_json::to_string(&ids)?)
            }
        });
        if let Err(e) = noted {
            tracing::debug!(spare = %id, error = %e, "flow: recording a pre-warmed shell");
        }
    }

    /// Whether spares are kept: switched on, and new shells run on the
    /// default host, which can keep them.
    fn prewarming(&self) -> bool {
        self.inner.prewarm.load(std::sync::atomic::Ordering::Relaxed) && self.spare_host().is_some()
    }

    /// `flow.prewarm`: a client expects a new shell soon — in `worktree`, or
    /// where session `cwd_of` is now, or the default project. Returns at
    /// once; the shell starts in the background. A no-op when pre-warming
    /// is off.
    ///
    /// # Errors
    /// When `cwd_of` names no session.
    pub fn prewarm(&self, worktree: Option<&str>, cwd_of: Option<&str>) -> Result<()> {
        if !self.prewarming() {
            return Ok(());
        }
        let dir = match (worktree, cwd_of) {
            (Some(w), _) => PathBuf::from(w),
            // The next split of a remote pane is a new `ssh`: nothing to warm.
            (None, Some(id)) if self.require(id)?.remote.is_some() => return Ok(()),
            (None, Some(id)) => self.live_cwd(id)?,
            (None, None) => self.inner.default_project.clone(),
        };
        self.warm(&dir, &self.default_socket());
        Ok(())
    }

    /// Start a spare for `dir` in the background unless one is there or on
    /// its way. Only on this engine's own socket, the one reaped at start.
    fn warm(&self, dir: &Path, socket: &str) {
        if !self.prewarming() || socket != self.default_socket() || !dir.is_dir() || !self.rt().spares.want(dir, socket) {
            return;
        }
        let e = self.clone();
        let (d, sock) = (dir.to_path_buf(), socket.to_string());
        let spawned = std::thread::Builder::new().name("flow-prewarm".into()).spawn(move || e.warm_now(&d, &sock));
        if spawned.is_err() {
            self.rt().spares.abandon(dir);
        }
    }

    /// Launch one spare and keep it (the pool's [`crate::prewarm::Pool::want`]
    /// already reserved `dir`).
    fn warm_now(&self, dir: &Path, socket: &str) {
        let id = crate::store::new_session_id();
        let argv = shell_argv();
        let Some(host) = self.spare_host() else {
            self.rt().spares.abandon(dir);
            return;
        };
        let target = SessionRef::new(socket, host.spare_name(&id));
        self.clear_exit_files(&id);
        let _ = std::fs::create_dir_all(&self.inner.exit_dir);
        let env = [("PATH".to_string(), crate::pane_path::pane_path().to_string_lossy().into_owned())];
        let prefix = self.exit_prefix(&id);
        let launched = host.launch(
            &target,
            &Launch {
                cwd: dir,
                argv: &argv,
                env: &env,
                exit_prefix: Some(&prefix),
            },
        );
        match launched {
            Ok(pid) => {
                let spare = crate::prewarm::Spare {
                    id,
                    dir: dir.to_path_buf(),
                    socket: socket.to_string(),
                    pid,
                    pid_start: host.process_start(pid),
                    argv,
                    born: Instant::now(),
                };
                tracing::debug!(spare = %target.name, dir = %dir.display(), "flow: pre-warmed a shell");
                self.note_spare(&spare.id, true);
                let evicted = self.rt().spares.insert(spare);
                for s in &evicted {
                    self.drop_spare(s);
                }
            }
            Err(e) => {
                tracing::warn!(dir = %dir.display(), error = %format!("{e:#}"), "flow: could not pre-warm a shell");
                self.rt().spares.abandon(dir);
            }
        }
    }

    /// The live spare for `dir`, renamed to its session id — or `None` (no
    /// spare, a stale one, or one that died while waiting).
    fn claim_spare(&self, dir: &Path, socket: &str) -> Option<crate::prewarm::Spare> {
        if !self.prewarming() {
            return None;
        }
        let (got, stale) = self.rt().spares.take(dir, socket, Instant::now());
        if let Some(s) = &stale {
            self.drop_spare(s);
        }
        let spare = got?;
        let host = self.spare_host()?;
        let from = SessionRef::new(spare.socket.clone(), host.spare_name(&spare.id));
        self.note_spare(&spare.id, false);
        let ready = host.alive(&from) && matches!(host.exit_status(&from), Ok(None)) && host.rename(&from, &spare.id).is_ok();
        if !ready {
            self.drop_spare(&spare);
            return None;
        }
        Some(spare)
    }

    /// Kill an unclaimed spare and its exit record.
    fn drop_spare(&self, s: &crate::prewarm::Spare) {
        self.note_spare(&s.id, false);
        let Some(host) = self.spare_host() else { return };
        let r = SessionRef::new(s.socket.clone(), host.spare_name(&s.id));
        if host.alive(&r) {
            host.kill_session(&r);
        }
        host.clear_recorded_exits(&self.exit_prefix(&s.id));
    }

    /// Every spare killed: the daemon is going away (or pre-warming was
    /// switched off).
    pub fn drop_spares(&self) {
        self.inner.prewarm.store(false, std::sync::atomic::Ordering::Relaxed);
        let spares = self.rt().spares.drain();
        for s in &spares {
            self.drop_spare(s);
        }
    }

    /// `flow.rename` (SMOODEV-4127): name session `id`, pinning the name —
    /// nothing automatic changes it after. `None` or a blank name goes back
    /// to the automatic one (for a shell, recomputed from its pane now).
    ///
    /// # Errors
    /// When there is no such session, or on a store failure.
    pub fn rename(&self, id: &str, title: Option<&str>) -> Result<Session> {
        if !self.with_store(|st| st.rename(id, title))? {
            bail!("no such session: {id}");
        }
        let s = self.require(id)?;
        if !s.title_pinned && !s.kind.is_agent() {
            self.refresh_shell_title(&s);
        }
        let s = self.require(id)?;
        self.emit_session(&s);
        Ok(s)
    }

    /// Name a shell from its pane (SMOODEV-4127, [`crate::autotitle`]),
    /// broadcasting when the name changed. Pinned titles are left alone.
    fn refresh_shell_title(&self, s: &Session) {
        if s.state.is_terminal() {
            self.rt().titler.forget(&s.id);
            return;
        }
        // A remote row's local facts describe `ssh`, not what is running there.
        if s.title_pinned || s.remote.is_some() {
            return;
        }
        let Ok(target) = self.pane(s) else { return };
        let Some(facts) = self.host_for(s).ok().and_then(|h| h.shell_facts(&target)) else {
            return;
        };
        let home = self.inner.home.to_string_lossy().into_owned();
        let Some(name) = self.rt().titler.name(&s.id, &facts, &home) else { return };
        if matches!(self.with_store(|st| st.set_auto_title(&s.id, &name)), Ok(true)) {
            if let Ok(s) = self.require(&s.id) {
                self.emit_session(&s);
            }
        }
    }

    /// `cwd_of` becomes the request's worktree. An explicit worktree (or a
    /// pearl, which makes one) wins over it.
    fn resolve_cwd_of(&self, req: &mut NewRequest) -> Result<()> {
        if req.remote.is_none() && req.worktree.is_none() && req.pearl_id.is_none() {
            if let Some(of) = req.cwd_of.as_deref() {
                // A remote pane's split stays on its host, in the directory
                // that session started in: its live directory is not visible
                // from here.
                match self.require(of)?.remote {
                    Some(remote) => req.remote = Some(remote),
                    None => req.worktree = Some(self.live_cwd(of)?.to_string_lossy().into_owned()),
                }
            }
        }
        Ok(())
    }

    /// The directory session `id`'s process is in right now (SMOODEV-4111):
    /// the host's live answer (tmux `#{pane_current_path}`, the pid's cwd on
    /// the `pty` host) when it is a directory that still exists, else the
    /// row's worktree — a dead session, a host that cannot tell, or a cwd
    /// removed under the shell all land where the session started.
    ///
    /// # Errors
    /// When there is no such session.
    pub fn live_cwd(&self, id: &str) -> Result<PathBuf> {
        let s = self.require(id)?;
        let live = if s.state.is_terminal() {
            None
        } else {
            self.pane(&s)
                .ok()
                .and_then(|r| self.host_for(&s).ok().and_then(|h| h.current_dir(&r)))
                .filter(|p| p.is_dir())
        };
        Ok(live.unwrap_or_else(|| PathBuf::from(&s.worktree)))
    }

    /// Launch `argv` in the session's host session (named after the id),
    /// record pid + start time, broadcast.
    fn launch(&self, session: &Session, argv: &[String], env: &[(String, String)]) -> Result<Session> {
        let tmux_name = session.id.clone();
        let target = SessionRef::new(socket_of(session, &self.default_socket()), tmux_name.clone());
        let host = match self.host_for(session) {
            Ok(h) => h,
            Err(err) => return Err(self.launch_failed(&session.id, None, err)),
        };
        if host.alive(&target) {
            host.kill_session(&target);
        }
        // A remote row: the local process is `ssh`, and nothing local reaches
        // the far side. Hooks can't come back, so no token is minted; manifest
        // variables name this machine's paths and daemon.
        let mut env = if session.remote.is_some() {
            vec![("TERM".to_string(), crate::remote::REMOTE_TERM.to_string())]
        } else {
            env.to_vec()
        };
        if session.kind.is_agent() && session.remote.is_none() {
            // th-91d032: every launch gets a fresh hook token; the previous
            // launch's stops working here.
            if let Some(path) = self.issue_hook_token(&session.id) {
                env.push((crate::hook_auth::TOKEN_FILE_ENV.to_string(), path.to_string_lossy().into_owned()));
            }
        }
        // th-7ff336: a fresh generation — whatever an earlier launch recorded
        // is gone before this one can exit.
        self.clear_exit_files(&session.id);
        let _ = std::fs::create_dir_all(&self.inner.exit_dir);
        // th-9f6814: a Finder-launched daemon's PATH is /usr/bin:/bin:…; the
        // pane gets the user's login PATH unless the manifest set one.
        if !env.iter().any(|(k, _)| k == "PATH") {
            env.insert(0, ("PATH".to_string(), crate::pane_path::pane_path().to_string_lossy().into_owned()));
        }
        let prefix = self.exit_prefix(&session.id);
        let cwd = self.launch_dir(session);
        let wrapped = match session.remote.as_ref().map(|r| r.ssh_argv(argv)).transpose() {
            Ok(w) => w,
            Err(err) => return Err(self.launch_failed(&session.id, None, err)),
        };
        let host_asked = Instant::now();
        let launched = host.launch(
            &target,
            &Launch {
                cwd: &cwd,
                argv: wrapped.as_deref().unwrap_or(argv),
                env: &env,
                exit_prefix: Some(&prefix),
            },
        );
        let pid = match launched {
            Ok(pid) => pid,
            Err(err) => return Err(self.launch_failed(&session.id, Some((host, &target)), err)),
        };
        crate::timing::stage(&session.id, "host_launch", host_asked);
        if session.kind.is_agent() {
            self.rt().booting.insert(session.id.clone(), host_asked);
        }
        let start = host.process_start(pid);
        self.with_store(|st| {
            st.set_process(&session.id, Some(&tmux_name), Some(pid), start, argv)?;
            st.set_boot_id(&session.id, self.inner.boot_id.as_deref())
        })?;
        if let Some(agent) = &session.agent_session_id {
            self.rt().claims.insert(agent.clone(), (pid, Instant::now()));
        }
        let s = self.require(&session.id)?;
        self.emit_session(&s);
        Ok(s)
    }

    /// The harness of `id` first read ready: log how long its boot took.
    fn boot_done(&self, id: &str, stage: &str) {
        let since = self.rt().booting.remove(id);
        if let Some(since) = since {
            crate::timing::stage(id, stage, since);
        }
    }

    /// A launch failed (no tmux, tmux refused, the harness binary missing):
    /// the row goes `dead` with the reason, every client is told, the daemon
    /// log says it at WARN — never a silent `starting` (th-9f6814). Returns
    /// the error for the caller to surface too.
    fn launch_failed(&self, id: &str, made: Option<(&dyn SessionHost, &SessionRef)>, err: anyhow::Error) -> anyhow::Error {
        let detail = format!("launch failed: {err:#}");
        tracing::warn!(session = %id, error = %format!("{err:#}"), "flow: session launch failed");
        // A half-made session (created, then its pid unreadable) must not linger.
        if let Some((host, target)) = made {
            if host.alive(target) {
                host.kill_session(target);
            }
        }
        if let Err(e) = self.set_state(id, SessionState::Dead, Some(Attention::new(LAUNCH_FAILED).with_detail(detail))) {
            tracing::warn!(session = %id, error = %e, "flow: could not record the launch failure");
        }
        err
    }

    /// The session's PTY bridge, spawning it on a miss. `attaching` counts a
    /// flow client onto it in the same critical section as the lookup.
    ///
    /// th-6d8f84: everything that decides "which bridge" happens under the
    /// `ptys` lock — the lookup, the spawn on a miss, the insert and the
    /// client count. The old shape dropped the lock between the miss and the
    /// insert, so two overlapping attaches both spawned a `tmux attach`, the
    /// second `insert` evicted the first, and dropping the evicted bridge
    /// killed the client that the first attacher (and its refcount) was on.
    /// Holding the lock across the spawn costs one fork/exec on a cold
    /// attach; the checks that shell out to tmux or read the store run
    /// before it is taken. A bridge whose client already exited is replaced
    /// rather than handed out.
    fn pty_for(&self, id: &str, cols: u16, rows: u16, attaching: bool) -> Result<Arc<dyn AttachStream>> {
        let claim = |pty: &Arc<dyn AttachStream>| {
            if attaching {
                pty.clients().fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            pty.clone()
        };
        if let Some(b) = self.lock_ptys().get(id).filter(|b| !b.pty.is_closed()) {
            return Ok(claim(&b.pty));
        }
        let session = self.require(id)?;
        let target = self.pane(&session)?;
        let host = self.host_for(&session)?;
        if !host.alive(&target) {
            bail!("session {id} is not running");
        }
        #[cfg(test)]
        {
            // Bound first: an `if let` scrutinee would hold the guard across the call.
            let hook = self.inner.pty_race_hook.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
            if let Some(hook) = hook {
                hook();
            }
        }
        let mut ptys = self.lock_ptys();
        if let Some(b) = ptys.get(id).filter(|b| !b.pty.is_closed()) {
            // Lost the race to a concurrent attach: share its bridge.
            return Ok(claim(&b.pty));
        }
        let generation = self.inner.pty_gen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let sid = id.to_string();
        let weak = Arc::downgrade(&self.inner);
        let on_output: OnOutput = Arc::new(move |seq, bytes| {
            let Some(inner) = weak.upgrade() else { return };
            if bytes.is_empty() {
                // EOF — the attach client died (session killed / detached).
                // Evict only this bridge: a newer one may already own the id.
                let mut ptys = inner.ptys.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if ptys.get(&sid).is_some_and(|b| b.generation == generation) {
                    ptys.remove(&sid);
                }
                return;
            }
            let _ = inner.tx.send(ServerFrame::Output {
                id: sid.clone(),
                seq,
                data_b64: base64::engine::general_purpose::STANDARD.encode(&bytes),
            });
        });
        let pty = host.attach(&target, cols, rows, on_output)?;
        let out = claim(&pty);
        if let Some(stale) = ptys.insert(id.to_string(), Bridge { generation, pty }) {
            // Only a bridge whose client already exited can be here.
            stale.pty.close();
        }
        Ok(out)
    }

    fn lock_ptys(&self) -> std::sync::MutexGuard<'_, HashMap<String, Bridge>> {
        self.inner.ptys.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `flow.attach`: ensure a PTY client exists, count this flow client on
    /// it, and size it.
    ///
    /// Size policy: one tmux client serves every flow client of a session,
    /// so there is one geometry, and the latest attach or resize sets it —
    /// the same rule as the tmux option we rely on (`window-size latest`).
    /// A phone and a Mac attached together therefore take turns; sizing to
    /// the smallest client, as tmux does across *its* clients, needs
    /// per-client sizes the engine does not track (th-87cbca).
    ///
    /// # Errors
    /// When the session is unknown or not running.
    pub fn attach(&self, id: &str, cols: u16, rows: u16) -> Result<()> {
        let asked = Instant::now();
        // SMOODEV-4267: there is no terminal to attach to yet. The client is
        // counted in, and gets a replay when there is.
        if let Some(pending) = self.rt().launching.get_mut(id) {
            pending.size = Some((cols, rows));
            pending.clients += 1;
            return Ok(());
        }
        let before = self.replay_size(id);
        let resized = self.pty_for(id, cols, rows, true)?.resize(cols, rows);
        if resized.is_err() {
            // The caller will not record this client as attached, so it
            // will never detach it: give the count back now.
            self.detach(id);
        }
        resized?;
        self.sized(id, (cols, rows));
        self.resized(id, before, (cols, rows));
        crate::timing::stage(id, "attach", asked);
        Ok(())
    }

    /// The geometry of a session that has replays (a `pty` session), before
    /// a resize; `None` for any other.
    fn replay_size(&self, id: &str) -> Option<(u16, u16)> {
        let s = self.get(id).ok().flatten()?;
        let host = self.host_for(&s).ok()?;
        (host.kind() == HostKind::Pty).then(|| host.size(&self.pane(&s).ok()?).ok()).flatten()
    }

    /// Rule 3 (SmoothFlow.md § Replay): a resize that changed a `pty`
    /// session's geometry is followed by a replay at the new size to every
    /// attached client, since the snapshot keeps rows as laid out.
    fn resized(&self, id: &str, before: Option<(u16, u16)>, now: (u16, u16)) {
        if before.is_some_and(|b| b != now) {
            self.schedule_replay(id, ReplayReason::Resize);
        }
    }

    /// A `flow.replay` of session `id` for one client: its terminal as of
    /// now, at most `max_bytes` (clamped by [`replay_budget`]). `None` for a
    /// session whose host keeps no terminal state (tmux redraws instead).
    ///
    /// # Errors
    /// When the session is unknown or its host can't be reached.
    pub fn replay(&self, id: &str, max_bytes: Option<usize>, reason: ReplayReason) -> Result<Option<ServerFrame>> {
        if self.rt().launching.contains_key(id) {
            return Ok(None);
        }
        let s = self.require(id)?;
        let host = self.host_for(&s)?;
        let Some(snap) = host.snapshot(&self.pane(&s)?, replay_budget(max_bytes))? else {
            return Ok(None);
        };
        Ok(Some(ServerFrame::Replay {
            id: id.to_string(),
            cols: snap.cols,
            rows: snap.rows,
            seq: snap.seq,
            data_b64: base64::engine::general_purpose::STANDARD.encode(&snap.data),
            reason,
            part: None,
            parts: None,
        }))
    }

    /// Broadcast a replay of `id` to its attached clients after
    /// [`REPLAY_COALESCE`], unless a newer one was asked for meanwhile.
    fn schedule_replay(&self, id: &str, reason: ReplayReason) {
        let generation = {
            let mut g = self.inner.replay_gen.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let n = g.entry(id.to_string()).or_insert(0);
            *n += 1;
            *n
        };
        let weak = Arc::downgrade(&self.inner);
        let sid = id.to_string();
        let spawned = std::thread::Builder::new().name("flow-replay".into()).spawn(move || {
            let id = sid;
            std::thread::sleep(REPLAY_COALESCE);
            let Some(inner) = weak.upgrade() else { return };
            let latest = inner.replay_gen.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&id).copied();
            if latest != Some(generation) {
                return;
            }
            Self { inner }.broadcast_replay(&id, reason);
        });
        if let Err(e) = spawned {
            tracing::warn!(session = %id, error = %e, "flow: could not schedule a replay");
        }
    }

    /// Send every client attached to `id` a fresh replay now.
    fn broadcast_replay(&self, id: &str, reason: ReplayReason) {
        if !self.lock_ptys().contains_key(id) {
            // Nobody attached: nothing to resync.
            return;
        }
        match self.replay(id, None, reason) {
            Ok(Some(frame)) => self.emit(frame),
            Ok(None) => {}
            Err(e) => tracing::debug!(session = %id, error = %e, ?reason, "flow: replay failed"),
        }
    }

    /// `flow.detach`: drop the PTY client when the last flow client leaves.
    pub fn detach(&self, id: &str) {
        if let Some(pending) = self.rt().launching.get_mut(id) {
            pending.clients = pending.clients.saturating_sub(1);
            return;
        }
        let mut ptys = self.lock_ptys();
        if let Some(b) = ptys.get(id) {
            let left = b.pty.clients().fetch_sub(1, std::sync::atomic::Ordering::Relaxed).saturating_sub(1);
            if left == 0 {
                if let Some(b) = ptys.remove(id) {
                    b.pty.close();
                }
            }
        }
    }

    /// `flow.input`: raw bytes to the PTY (created on demand at the pane's size).
    ///
    /// # Errors
    /// When the session is unknown/not running or the PTY is closed.
    pub fn input(&self, id: &str, data: &[u8]) -> Result<()> {
        let s = self.require(id)?;
        // Replay rule 7: the host's VT already answered the program's query,
        // and a client's second answer would reach it as stray input.
        if s.host == HostKind::Pty && crate::replies::is_reply_only(data) {
            tracing::trace!(session = %id, len = data.len(), "flow: dropped a client's terminal reply on a pty session");
            return Ok(());
        }
        if let Some(pending) = self.rt().launching.get_mut(id) {
            let room = PENDING_INPUT_MAX.saturating_sub(pending.input.len());
            if data.len() > room {
                tracing::warn!(session = %id, dropped = data.len() - room, "flow: input during a launch went past its limit");
            }
            pending.input.extend_from_slice(&data[..data.len().min(room)]);
            return Ok(());
        }
        let (cols, rows) = self
            .pane(&s)
            .ok()
            .and_then(|p| self.host_for(&s).ok()?.size(&p).ok())
            .unwrap_or((tmux::DEFAULT_COLS, tmux::DEFAULT_ROWS));
        self.pty_for(id, cols, rows, false)?.write(data)
    }

    /// [`Self::input`] from a client with a window of this size. The terminal
    /// fits whoever types in it, so with several clients it changes size when
    /// another one takes over.
    ///
    /// # Errors
    /// As for [`Self::input`].
    pub fn input_from(&self, id: &str, data: &[u8], window: Option<(u16, u16)>) -> Result<()> {
        if let Some(window) = window.filter(|_| crate::replies::is_typing(data)) {
            let size = self.inner.sizes.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(id).copied();
            if size.is_some_and(|s| s != window) {
                self.resize(id, window.0, window.1)?;
            }
        }
        self.input(id, data)
    }

    fn sized(&self, id: &str, size: (u16, u16)) {
        self.inner
            .sizes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id.to_string(), size);
    }

    /// `flow.resize`.
    ///
    /// # Errors
    /// When the session is unknown/not running.
    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<()> {
        if let Some(pending) = self.rt().launching.get_mut(id) {
            pending.size = Some((cols, rows));
            return Ok(());
        }
        let before = self.replay_size(id);
        self.pty_for(id, cols, rows, false)?.resize(cols, rows)?;
        self.sized(id, (cols, rows));
        self.resized(id, before, (cols, rows));
        Ok(())
    }

    /// `flow.send`: text + Enter via bracketed paste (steering, not raw bytes).
    ///
    /// # Errors
    /// When the session is unknown or tmux refuses.
    pub fn send(&self, id: &str, text: &str) -> Result<()> {
        self.await_launch(id);
        let s = self.require(id)?;
        let p = self.pane(&s)?;
        let host = self.host_for(&s)?;
        // The manifest's [steer] says which key submits and how long to wait
        // after the paste for it (th-b00115); a shell or unknown kind gets the
        // plain paste + Enter.
        match self.registry().get(s.kind.as_str()).map(|m| m.steer.clone()) {
            Some(steer) => {
                host.paste(&p, text)?;
                if steer.submit_delay_ms > 0 {
                    std::thread::sleep(Duration::from_millis(steer.submit_delay_ms));
                }
                host.send_key(&p, &steer.submit_key)?;
            }
            None => host.send_text(&p, text)?,
        }
        self.event(id, EventKind::User, text);
        Ok(())
    }

    /// A named tmux key (`Enter`, `Escape`, `1`) into the pane — answering a
    /// dialog, not steering: no bracketed paste, no `User` event row. Harness
    /// validation uses it to accept a first-run prompt's default (th-473294).
    ///
    /// # Errors
    /// When the session is unknown or tmux refuses.
    pub fn send_key(&self, id: &str, key: &str) -> Result<()> {
        self.await_launch(id);
        let s = self.require(id)?;
        self.host_for(&s)?.send_key(&self.pane(&s)?, key)
    }

    /// `flow.snapshot`: plain-text visible pane.
    ///
    /// # Errors
    /// When the session is unknown or tmux refuses.
    pub fn snapshot(&self, id: &str) -> Result<ServerFrame> {
        if let Some(size) = self.rt().launching.get(id).map(|p| p.size) {
            let (cols, rows) = size.unwrap_or((tmux::DEFAULT_COLS, tmux::DEFAULT_ROWS));
            return Ok(ServerFrame::Screen {
                id: id.to_string(),
                cols,
                rows,
                text: String::new(),
            });
        }
        let s = self.require(id)?;
        let p = self.pane(&s)?;
        let host = self.host_for(&s)?;
        // Capture first: on the pty host the screen answer refreshes the size.
        let text = host.capture_visible(&p)?;
        let (cols, rows) = host.size(&p)?;
        Ok(ServerFrame::Screen {
            id: id.to_string(),
            cols,
            rows,
            text,
        })
    }

    /// `flow.mark_read`.
    ///
    /// # Errors
    /// On a store failure.
    pub fn mark_read(&self, id: &str) -> Result<()> {
        self.with_store(|st| st.set_unread(id, false))?;
        if let Some(s) = self.get(id)? {
            self.emit_session(&s);
        }
        Ok(())
    }

    /// `flow.approve`: answer a pending hook request, or press the key on a
    /// scraped approval menu.
    ///
    /// # Errors
    /// When the session is unknown or the keystroke can't be sent.
    pub fn approve(&self, id: &str, request_id: &str, decision: Decision) -> Result<()> {
        let s = self.require(id)?;
        let pending = self
            .inner
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_mut(request_id)
            .filter(|p| p.session_id == id)
            .and_then(|p| p.tx.take());
        if let Some(tx) = pending {
            let _ = tx.send(decision);
        } else {
            // th-5a2314: a scraped prompt reads the way its harness draws it
            // — `y`+Enter for aider, Enter on goose's selected "Allow" — so
            // the manifest names the keys; Claude Code's menu is the default.
            let p = self.pane(&s)?;
            let host = self.host_for(&s)?;
            let steer = self.registry().get(s.kind.as_str()).map(|m| m.steer.clone()).unwrap_or_default();
            for (i, key) in steer.approval_keys(decision).iter().enumerate() {
                if i > 0 {
                    std::thread::sleep(APPROVAL_KEY_GAP);
                }
                host.send_key(&p, key)?;
            }
        }
        self.event(id, EventKind::User, &format!("approve: {}", decision.as_str()));
        self.set_state(id, SessionState::Working, None)?;
        Ok(())
    }

    /// `flow.kill`: kill the process tree; optionally relaunch with `--resume`.
    ///
    /// # Errors
    /// When the session is unknown or the relaunch fails.
    pub fn kill(&self, id: &str, resume: bool) -> Result<Session> {
        let lock = self.session_lock(id);
        let _held = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let s = self.require(id)?;
        if s.adopted {
            bail!(
                "session {id} was adopted from a plain terminal — SmoothFlow does not own its process and cannot {} it; stop it where it is running (`th flow close {id}` drops the row)",
                if resume { "resume" } else { "kill" }
            );
        }
        let sock = socket_of(&s, &self.default_socket());
        // A row on a host this daemon lacks can still be marked done.
        let host = self.host_for(&s).ok();
        let target = s.tmux_session.clone().map(|t| SessionRef::new(sock, t)).filter(|_| host.is_some());
        if let (Some(pid), Some(host)) = (s.pid, host) {
            if host.process_alive(pid, s.pid_start) {
                host.kill_process_tree(pid, KILL_GRACE);
            }
        }
        let exit = target
            .as_ref()
            .zip(host)
            .and_then(|(t, h)| h.exit_status(t).ok().flatten())
            .and_then(|d| match d {
                PaneDeath::Code(c) => Some(c),
                _ => None,
            })
            .or_else(|| self.recorded_exit(&s));
        if let (Some(t), Some(host)) = (&target, host) {
            host.kill_session(t);
        }
        self.drop_pty(id);
        self.revoke_hook_token(id);
        self.clear_exit_files(id);
        self.with_store(|st| st.set_exit_code(id, exit))?;
        if resume {
            self.rt().resume_attempts.remove(id);
            return self.relaunch(&self.require(id)?);
        }
        self.set_state(id, SessionState::Done, None)?.ok_or_else(|| anyhow!("no such session: {id}"))
    }

    /// The mutex serialising `kill` and supervision for one session.
    fn session_lock(&self, id: &str) -> Arc<Mutex<()>> {
        self.inner
            .session_locks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(id.to_string())
            .or_default()
            .clone()
    }

    /// The session's process ended: drop its bridge. A `pty` session's
    /// bridge subscribes by session id, so it stays for a relaunch (the
    /// attached clients keep streaming, and get a `host` replay); its last
    /// detach, or [`Self::remove`], drops it.
    fn drop_pty(&self, id: &str) {
        if self.get(id).ok().flatten().is_some_and(|s| s.host == HostKind::Pty) {
            return;
        }
        self.drop_pty_now(id);
    }

    fn drop_pty_now(&self, id: &str) {
        let removed = self.lock_ptys().remove(id);
        if let Some(b) = removed {
            b.pty.close();
        }
    }

    /// Remove a session row (terminal sessions only) and broadcast.
    ///
    /// # Errors
    /// When the session is live.
    pub fn remove(&self, id: &str) -> Result<()> {
        let s = self.require(id)?;
        if !s.state.is_terminal() {
            bail!("session {id} is {} — kill it first", s.state);
        }
        if let (Some(t), Ok(host)) = (&s.tmux_session, self.host_for(&s)) {
            host.kill_session(&SessionRef::new(socket_of(&s, &self.default_socket()), t.clone()));
        }
        self.drop_pty_now(id);
        self.revoke_hook_token(id);
        self.clear_exit_files(id);
        self.with_store(|st| st.remove(id))?;
        self.inner.session_locks.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(id);
        self.inner.sizes.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(id);
        self.emit(ServerFrame::SessionRemoved { id: id.to_string() });
        Ok(())
    }

    /// `flow.close` (th-e126cc): finish a session for good — close its pearl,
    /// remove its worktree and branch once the branch is merged, drop the row,
    /// broadcast `flow.session.removed`. A live session is killed first.
    ///
    /// Everything is validated before anything changes: a dirty worktree, or
    /// a branch not merged into the project (by ancestry, or a merged PR per
    /// `gh` — the repos squash-merge), is refused with nothing touched unless
    /// `force`. The main checkout is never removed.
    ///
    /// # Errors
    /// When the session is unknown, the worktree is dirty or unmerged (and
    /// `!force`), or `th` / `git` refuse.
    pub fn close(&self, id: &str, close_pearl: bool, remove_worktree: bool, force: bool) -> Result<CloseOutcome> {
        let s = self.require(id)?;
        let project = Path::new(&s.project);
        let wt = Path::new(&s.worktree);
        let removable = remove_worktree && wt != project && wt.is_dir();
        let branch = if removable { worktree_branch(wt, s.branch.as_deref()) } else { None };
        if removable && !force {
            let dirty = git(wt, &["status", "--porcelain"]).unwrap_or_default();
            if !dirty.trim().is_empty() {
                bail!("worktree {} has uncommitted changes — commit or stash them, or close with force", wt.display());
            }
            if let Some(b) = &branch {
                if !branch_merged(project, wt, b) {
                    bail!("branch {b} is not merged into {} — merge the PR first, or close with force", project.display());
                }
            }
        }
        if !s.state.is_terminal() {
            if s.adopted {
                // Nothing here can stop it, and removing a live session's
                // worktree out from under it would be destructive.
                if !force {
                    bail!(
                        "session {id} is adopted and still {} — stop it where it is running, or close with force",
                        s.state
                    );
                }
            } else {
                self.kill(id, false)?;
            }
        }
        let mut out = CloseOutcome {
            id: id.to_string(),
            ..Default::default()
        };
        if close_pearl {
            if let Some(p) = &s.pearl_id {
                th(project, &["pearls", "close", p])?;
                out.pearl_closed = Some(p.clone());
            }
        }
        if removable {
            let mut args = vec!["worktree", "remove"];
            if force {
                args.push("--force");
            }
            args.push(&s.worktree);
            git(project, &args)?;
            out.worktree_removed = Some(s.worktree.clone());
            if let Some(b) = &branch {
                // Merged was established above (ancestry or a merged PR — a
                // squash merge is not an ancestor, so `-d` would refuse it).
                if git(project, &["branch", "-D", b]).is_ok() {
                    out.branch_deleted = Some(b.clone());
                }
            }
        }
        self.drop_pty_now(id);
        self.revoke_hook_token(id);
        self.clear_exit_files(id);
        self.with_store(|st| st.remove(id))?;
        self.emit(ServerFrame::SessionRemoved { id: id.to_string() });
        Ok(out)
    }

    /// Relaunch a dead agent with the resume argv, honouring rule 4.
    fn relaunch(&self, s: &Session) -> Result<Session> {
        self.rt().status.entry(s.id.clone()).or_default().restart(Instant::now());
        if let Some(agent) = &s.agent_session_id {
            let holder = {
                let rt = self.rt();
                claim_holder(&rt.claims, agent, Instant::now(), |pid| {
                    pid != s.pid.unwrap_or(0) && self.host().process_alive(pid, None)
                })
            };
            // Another row owning the same harness session with a live pid
            // counts too (the claims map is per daemon process).
            let holder = holder.or_else(|| {
                self.list()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|o| o.id != s.id && o.agent_session_id.as_deref() == Some(agent) && !o.state.is_terminal())
                    .find_map(|o| o.pid.filter(|p| self.host_for(&o).is_ok_and(|h| h.process_alive(*p, o.pid_start))))
            });
            if let Some(pid) = holder {
                // A backoff scheduled by an earlier death would fire into this
                // same refusal on the next tick; drop it with the hold.
                self.rt().relaunch_at.remove(&s.id);
                let att = Attention::new("held").with_detail(format!("session {agent} is owned by live pid {pid}"));
                return self
                    .set_state(&s.id, SessionState::NeedsYou, Some(att))?
                    .ok_or_else(|| anyhow!("no such session"));
            }
        }
        let registry = self.registry();
        let argv = resume_argv(s, &registry);
        let env = self.launch_env(registry.get(s.kind.as_str()), s);
        // A relaunched process hasn't reported a hook yet — let the scraper
        // drive state until it does (a resumed opencode session emits no
        // session.created; measured 2026-09-08).
        self.with_store(|st| st.set_state_source(&s.id, "inferred"))?;
        let launched = self.launch(s, &argv, &env)?;
        if launched.host == HostKind::Pty {
            // Rule 4: attached clients move to the new host's terminal.
            self.schedule_replay(&launched.id, ReplayReason::Host);
        }
        // A remote shell has no hooks and nothing to scrape, so nothing would
        // ever move it on from `starting`. It is ready as far as we can tell.
        let next = if s.remote.is_some() && !s.kind.is_agent() {
            SessionState::Idle
        } else {
            SessionState::Starting
        };
        self.set_state(&launched.id, next, None)?.ok_or_else(|| anyhow!("no such session"))
    }

    // ── hooks ─────────────────────────────────────────────────────────────

    /// `POST /api/flow/hooks`: map the event to state; a `PermissionRequest`
    /// returns [`HookReply::Pending`] for the host to long-poll.
    ///
    /// `caller` is what the transport knows about who is speaking
    /// (th-91d032, see [`crate::hook_auth`]). A hook with a valid token speaks
    /// for the session that token was issued to, and nothing else. A hook
    /// without one reaches adopted rows only, and can never open an
    /// approvable permission request.
    ///
    /// # Errors
    /// On a store failure. An unknown `session_id`, or a refused caller, is
    /// NOT an error (the hook script must never block the harness): it
    /// returns `Immediate({})`.
    pub fn hook(&self, ev: HookEvent, caller: &HookCaller) -> Result<HookReply> {
        let Some((s, trusted)) = self.resolve_hook(&ev, caller)? else {
            return Ok(HookReply::Immediate(json!({})));
        };
        // Serialise this row against `kill` and supervision, then re-read it:
        // `s` was resolved before the lock, and a `kill --resume` landing in
        // that window wrote rule 4's `held` under us.
        let lock = self.session_lock(&s.id);
        let _guard = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(s) = self.with_store(|st| st.get(&s.id))? else {
            return Ok(HookReply::Immediate(json!({})));
        };
        // th-91d032: a `kill --resume` in that same window also rotated the
        // hook token — the old process's in-flight hook no longer speaks.
        if let Some(token) = caller.token.as_deref() {
            let owner = self.with_store(|st| st.get_by_hook_token_hash(&crate::hook_auth::hash(token)))?;
            if owner.is_none_or(|o| o.id != s.id) {
                tracing::debug!(session = %s.id, event = %ev.event, "flow hook refused: token rotated while it waited for the row");
                return Ok(HookReply::Immediate(json!({})));
            }
        }
        // Rule 4 parked this row (`held`): another live process owns this
        // harness session id, so a hook carrying it is not evidence about
        // THIS row. Letting one through un-held the row (a dying agent's
        // last `Stop` read as "idle"), and the next supervision pass then
        // took its dead tmux session for a crash (th-8e3087).
        if s.attention.as_ref().is_some_and(|a| a.reason == "held") {
            tracing::debug!(session = %s.id, event = %ev.event, "flow hook for a held session — ignored");
            return Ok(HookReply::Immediate(json!({})));
        }
        self.rt().status.entry(s.id.clone()).or_default().note_hook(Instant::now());
        // th-0f6126: the manifest says how this harness's events read
        // (`state.hooks.event_map`), and whether they count as `hooks` or
        // `native` state; an empty map is the Claude Code table.
        let manifest = self.registry().get(s.kind.as_str()).cloned();
        let source = manifest
            .as_ref()
            .filter(|m| m.state.source == StateSource::Native)
            .map_or("hooks", |_| StateSource::Native.as_str());
        if s.state_source != source {
            self.with_store(|st| st.set_state_source(&s.id, source))?;
            if let Some(s) = self.get(&s.id)? {
                self.emit_session(&s);
            }
        }
        if let Some((kind, text)) = hook_event_text(&ev.event, &ev.payload) {
            self.event(&s.id, kind, &text);
        }
        let (outcome, claude_protocol) = hook_outcome(manifest.as_ref(), &ev.event, &ev.payload);
        match outcome {
            HookOutcome::Working => {
                self.set_state(&s.id, SessionState::Working, None)?;
            }
            HookOutcome::Idle => {
                self.with_store(|st| st.set_unread(&s.id, true))?;
                self.set_state(&s.id, SessionState::Idle, None)?;
            }
            HookOutcome::NeedsYou(mut att) => {
                if !trusted {
                    // Never approvable from SmoothFlow (see below).
                    att.request_id = None;
                }
                // Claude Code's AskUserQuestion arrives as a permission request.
                // It is answered at the terminal, so it is not held open and
                // nothing offers to "approve" it.
                if claude_protocol && ev.event == "PermissionRequest" {
                    if let Some(question) = crate::status::asked_question(&ev.payload) {
                        att = Attention::new("question").with_detail(question);
                    }
                }
                let asks_permission = claude_protocol && ev.event == "PermissionRequest" && trusted && att.reason == "permission";
                if asks_permission && manifest.as_ref().is_some_and(|m| !m.state.hooks.hold_permission) {
                    // Codex draws its prompt only after this hook returns: reply
                    // now. The unknown id falls through to the approval keys.
                    att.request_id = Some(format!("hook-{}", uuid::Uuid::new_v4().simple()));
                } else if asks_permission {
                    let request_id = uuid::Uuid::new_v4().simple().to_string();
                    att.request_id = Some(request_id.clone());
                    let (tx, rx) = oneshot::channel();
                    self.inner.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(
                        request_id.clone(),
                        PendingApproval {
                            session_id: s.id.clone(),
                            tx: Some(tx),
                        },
                    );
                    self.set_state(&s.id, SessionState::NeedsYou, Some(att))?;
                    return Ok(HookReply::Pending {
                        request_id,
                        rx,
                        payload: ev.payload,
                    });
                }
                // An unauthenticated PermissionRequest (an adopted session)
                // is shown, but with no request id nothing can approve it:
                // the harness asks in its own terminal (th-91d032).
                // A Notification while a hook request is pending is the same
                // prompt seen twice — keep the request_id.
                if s.state != SessionState::NeedsYou || (ev.event == "PermissionRequest" && !trusted) {
                    self.set_state(&s.id, SessionState::NeedsYou, Some(att))?;
                }
            }
            HookOutcome::Started => {
                self.boot_done(&s.id, "ready_hook");
                if s.state == SessionState::Starting {
                    self.set_state(&s.id, SessionState::Idle, None)?;
                }
            }
            HookOutcome::Ended => {
                // Engine-spawned rows learn their exit from the PTY; an
                // adopted one has no pane, so `SessionEnd` IS the end.
                if s.adopted {
                    self.set_state(&s.id, SessionState::Done, None)?;
                }
            }
            HookOutcome::None => {}
        }
        Ok(HookReply::Immediate(json!({})))
    }

    /// Whether hooks from sessions this engine never launched are adopted
    /// (th-c103c1). Off unless `$SMOOTH_FLOW_ADOPT` or the stored opt-in says
    /// otherwise — adoption puts rows in the fleet that the user did not ask
    /// for, so it is theirs to turn on.
    #[must_use]
    pub fn adopt_enabled(&self) -> bool {
        let stored = self.with_store(|st| st.get_config(ADOPT_KEY)).ok().flatten();
        adopt_setting(std::env::var(ADOPT_ENV).ok().as_deref(), stored.as_deref())
    }

    /// Turn adoption on or off (persisted in the flow store).
    ///
    /// # Errors
    /// On a store failure.
    pub fn set_adopt(&self, on: bool) -> Result<()> {
        self.with_store(|st| st.set_config(ADOPT_KEY, if on { "1" } else { "0" }))?;
        self.rt().adopt_refused.clear();
        Ok(())
    }

    /// What a session started in `cwd` would be working on — the New Session
    /// dialog's read-only context (`GET /api/flow/infer`). `None` uses the
    /// daemon's workspace.
    #[must_use]
    pub fn infer_context(&self, cwd: Option<&Path>) -> crate::infer::Inferred {
        crate::infer::gather(cwd.unwrap_or(&self.inner.default_project))
    }

    /// Adopt the harness session `ev` belongs to, if every guard allows it.
    /// A refusal is cached per harness session id so the git/`th` shell-outs
    /// happen once, not on every hook event.
    fn try_adopt(&self, ev: &HookEvent) -> Result<Option<Session>> {
        // Bound before the `if let` so the runtime lock is not held across
        // the body.
        let cached = self.rt().adopt_refused.get(&ev.session_id).copied();
        if let Some(why) = cached {
            tracing::trace!(session = %ev.session_id, why = why.as_str(), "flow: adoption already refused");
            return Ok(None);
        }
        let enabled = self.adopt_enabled();
        let kind = kind_for_harness(&self.registry(), &ev.harness);
        // Cheap guards first: inference shells out to git and `th`.
        if let Err(why) = adoptable(&ev.event, &ev.session_id, enabled, None, kind.clone(), true) {
            if why != AdoptRefusal::NotGit {
                return Ok(self.refuse_adoption(&ev.session_id, why));
            }
        }
        let Some(cwd) = ev.cwd.as_deref().map(str::trim).filter(|c| !c.is_empty()) else {
            return Ok(self.refuse_adoption(&ev.session_id, AdoptRefusal::NotGit));
        };
        let inferred = crate::infer::gather(Path::new(cwd));
        let known: Vec<String> = self.with_store(FlowStore::projects)?.iter().map(|k| canon(k)).collect();
        let project_known = project_is_known(&canon(&inferred.project), &canon(&self.inner.default_project.to_string_lossy()), &known);
        let kind = match adoptable(&ev.event, &ev.session_id, enabled, Some(&inferred), kind, project_known) {
            Ok(k) => k,
            Err(why) => return Ok(self.refuse_adoption(&ev.session_id, why)),
        };
        let agent_id = ev.session_id.clone();
        // Check-and-create under the store lock: two hooks from the same
        // session can land concurrently (the script is fire-and-forget).
        //
        // KNOWN SEAM (th-c103c1): this lock is per PROCESS, and two daemons
        // can share one flow.db (Big Smooth + the SmoothFlow app's child).
        // If a brand-new harness session's first two hooks reach BOTH daemons
        // within the same millisecond, each can miss the other's insert and
        // adopt it into its own row — two rows for one terminal. The window
        // is the width of one SQLite insert, both rows are harmless (adopted
        // rows are inert: no pane, no supervision), and closing it properly
        // means a cross-process claim. Documented rather than fixed; if you
        // are here because you saw a duplicate, that is this.
        let created = self.with_store(|st| {
            if let Some(existing) = st.get_by_agent_session(&agent_id)? {
                return Ok::<_, anyhow::Error>(Some((existing, false)));
            }
            let s = st.create(NewSession {
                kind: Some(kind.clone()),
                title: inferred.title.clone(),
                project: inferred.project.clone(),
                worktree: inferred.worktree.clone(),
                branch: inferred.branch.clone(),
                pearl_id: inferred.pearl_id.clone(),
                agent_session_id: Some(agent_id.clone()),
                argv: Vec::new(),
                tmux_session: None,
                tmux_socket: None,
                owner: Some(self.default_socket()),
                fan_out_id: None,
                adopted: true,
                host: None,
                remote: None,
            })?;
            Ok(Some((s, true)))
        })?;
        let Some((session, fresh)) = created else { return Ok(None) };
        if fresh {
            tracing::info!(
                session = %session.id, harness_session = %agent_id, kind = %kind, worktree = %session.worktree,
                pearl = session.pearl_id.as_deref().unwrap_or("-"),
                "flow: adopted a harness session started outside SmoothFlow"
            );
            self.event(&session.id, EventKind::System, "adopted — started outside SmoothFlow (no pane to attach)");
            self.emit_session(&session);
        }
        Ok(Some(session))
    }

    /// Cache a refusal and return `None`.
    fn refuse_adoption(&self, session_id: &str, why: AdoptRefusal) -> Option<Session> {
        tracing::debug!(session = %session_id, why = why.as_str(), "flow: not adopting");
        let mut rt = self.rt();
        if rt.adopt_refused.len() >= ADOPT_REFUSED_CAP {
            rt.adopt_refused.clear();
        }
        rt.adopt_refused.insert(session_id.to_string(), why);
        None
    }

    /// Who a hook speaks for, and whether it is trusted to open an
    /// approvable permission request (th-91d032). `None` = refuse.
    fn resolve_hook(&self, ev: &HookEvent, caller: &HookCaller) -> Result<Option<(Session, bool)>> {
        if let Some(token) = caller.token.as_deref() {
            let hash = crate::hook_auth::hash(token);
            let Some(s) = self.with_store(|st| st.get_by_hook_token_hash(&hash))? else {
                // Presenting a bad token is never a reason to fall back to
                // adoption: it is stale or forged.
                tracing::debug!(event = %ev.event, "flow hook refused: unknown, rotated or revoked hook token");
                return Ok(None);
            };
            if s.state.is_terminal() {
                tracing::debug!(session = %s.id, "flow hook refused: the token's session has ended");
                return Ok(None);
            }
            // `SMOOTH_FLOW_ID` is only a hint now; one naming another row
            // than the token's is a contradiction, not a second opinion.
            if ev.flow_id.as_deref().is_some_and(|f| !f.is_empty() && f != s.id) {
                tracing::debug!(session = %s.id, "flow hook refused: SMOOTH_FLOW_ID contradicts the hook token");
                return Ok(None);
            }
            return match s.agent_session_id.as_deref() {
                Some(bound) if bound == ev.session_id => Ok(Some((s, true))),
                // th-0937a1: `/clear` starts a new harness session in the
                // same process. Follow it, or a resume reopens the cleared one.
                Some(bound) if !ev.session_id.is_empty() && is_clear(ev) && self.same_kind(&s, ev) => {
                    self.with_store(|st| st.set_agent_session(&s.id, &ev.session_id))?;
                    {
                        let mut rt = self.rt();
                        rt.claims.remove(bound);
                        if let Some(pid) = s.pid {
                            rt.claims.insert(ev.session_id.clone(), (pid, Instant::now()));
                        }
                    }
                    tracing::info!(session = %s.id, from = bound, to = %ev.session_id, "flow: harness session cleared — rebound its id");
                    Ok(self.get(&s.id)?.map(|s| (s, true)))
                }
                Some(bound) => {
                    // A nested harness inherited this pane's token, or a
                    // token is being replayed against another session.
                    tracing::debug!(session = %s.id, bound, presented = %ev.session_id, "flow hook refused: token speaks for a different harness session");
                    Ok(None)
                }
                None if ev.session_id.is_empty() => Ok(Some((s, true))),
                // A harness of another kind started inside this pane
                // inherited the token: it must not claim the row (th-b00115's
                // rule, now under the token).
                None if !self.same_kind(&s, ev) => {
                    tracing::debug!(session = %s.id, harness = %ev.harness, "flow hook refused: token's row is another harness kind");
                    Ok(None)
                }
                // opencode / codex can't pre-assign a session id: the first
                // hook carrying this launch's token names it.
                None => {
                    self.with_store(|st| st.set_agent_session(&s.id, &ev.session_id))?;
                    if let Some(pid) = s.pid {
                        self.rt().claims.insert(ev.session_id.clone(), (pid, Instant::now()));
                    }
                    tracing::info!(session = %s.id, harness_session = %ev.session_id, "flow: bound harness session id from its first hook");
                    Ok(self.get(&s.id)?.map(|s| (s, true)))
                }
            };
        }
        if !caller.direct {
            tracing::debug!(event = %ev.event, "flow hook refused: no token, via a browser or proxy");
            return Ok(None);
        }
        if let Some(s) = self.with_store(|st| st.get_by_agent_session(&ev.session_id))? {
            if s.adopted {
                return Ok(Some((s, false)));
            }
            tracing::debug!(session = %s.id, event = %ev.event, "flow hook refused: an engine-spawned session must present its hook token");
            return Ok(None);
        }
        // th-c103c1: nobody? This may be a `claude`/`codex` someone started
        // in a plain terminal — adopt it into the fleet.
        let adopted = self.try_adopt(ev)?;
        if adopted.is_none() {
            tracing::debug!(session = %ev.session_id, event = %ev.event, "flow hook for an unknown session");
        }
        Ok(adopted.map(|s| (s, false)))
    }

    /// Whether `ev` could come from `s`'s harness: it names none, or `s`'s
    /// kind. A harness of another kind started inside the pane inherited its
    /// token and must not speak for the row.
    fn same_kind(&self, s: &Session, ev: &HookEvent) -> bool {
        ev.harness.is_empty() || kind_for_harness(&self.registry(), &ev.harness).as_ref() == Some(&s.kind)
    }

    /// Finish a pending permission request (called by the host after the
    /// long-poll resolves or times out). Returns the harness reply body.
    #[must_use]
    pub fn finish_pending(&self, request_id: &str, decision: Option<Decision>, payload: &Value) -> Value {
        self.inner.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(request_id);
        decision.map_or_else(|| json!({}), |d| permission_reply(d, payload))
    }

    /// True while a hook-reported permission request awaits `flow.approve`.
    #[must_use]
    pub fn has_pending(&self, session_id: &str) -> bool {
        self.inner
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .any(|p| p.session_id == session_id && p.tx.is_some())
    }

    // ── supervision ────────────────────────────────────────────────────────

    /// One supervision pass over every live session **this daemon owns**
    /// (th-4f7866 — see [`owned_here`]). Cheap when nothing changed; safe to
    /// call every couple of seconds.
    ///
    /// # Errors
    /// On a store failure (per-session tmux/ps errors are logged, not raised).
    pub fn supervise_tick(&self) -> Result<()> {
        self.ensure_restored();
        let now = Utc::now();
        let mine = self.default_socket();
        for s in self.with_store(FlowStore::list_live)?.into_iter().filter(|s| owned_here(s, &mine)) {
            if let Err(e) = self.supervise_one(&s, now) {
                tracing::warn!(session = %s.id, error = %e, "flow supervision");
            }
        }
        self.rebroadcast_external_changes(now)?;
        self.sample_shell_cwds(false);
        Ok(())
    }

    /// Record where every live shell of ours is working (SMOODEV-4238), at
    /// most every [`SHELL_CWD_EVERY`] unless `force`d (a clean shutdown), so
    /// a restore reopens it there. One batched ask per host, outside any
    /// session lock; a shell the host can't answer for keeps its last value.
    fn sample_shell_cwds(&self, force: bool) {
        {
            let mut rt = self.rt();
            if !force && rt.cwd_sampled_at.is_some_and(|at| at.elapsed() < SHELL_CWD_EVERY) {
                return;
            }
            rt.cwd_sampled_at = Some(Instant::now());
        }
        let mine = self.default_socket();
        let Ok(rows) = self.with_store(FlowStore::list_live) else { return };
        let mut by_host: HashMap<HostKind, Vec<(String, SessionRef)>> = HashMap::new();
        for s in rows
            .iter()
            .filter(|s| !s.kind.is_agent() && !s.adopted && s.remote.is_none() && owned_here(s, &mine))
        {
            if let Some(t) = s.tmux_session.as_deref() {
                by_host.entry(s.host).or_default().push((s.id.clone(), SessionRef::new(socket_of(s, &mine), t)));
            }
        }
        for (kind, shells) in by_host {
            let Ok(host) = self.host_of(kind) else { continue };
            let refs: Vec<SessionRef> = shells.iter().map(|(_, r)| r.clone()).collect();
            for (r, dir) in host.current_dirs(&refs) {
                let Some((id, _)) = shells.iter().find(|(_, x)| *x == r) else { continue };
                let dir = dir.to_string_lossy();
                if let Err(e) = self.with_store(|st| st.set_last_cwd(id, &dir)) {
                    tracing::debug!(session = %id, error = %e, "flow: recording a shell's directory");
                }
            }
        }
    }

    /// Where a launch of `s` starts: a shell reopens in the directory it was
    /// last seen in when that still exists (SMOODEV-4238), anything else in
    /// its worktree.
    fn launch_dir(&self, s: &Session) -> PathBuf {
        if s.remote.is_some() {
            return self.inner.home.clone();
        }
        if !s.kind.is_agent() {
            if let Ok(Some(dir)) = self.with_store(|st| st.last_cwd(&s.id)) {
                let dir = PathBuf::from(dir);
                if dir.is_dir() {
                    return dir;
                }
            }
        }
        PathBuf::from(&s.worktree)
    }

    /// Re-broadcast rows another daemon changed in the shared `flow.db`
    /// (th-c103c1). Big Smooth and the SmoothFlow app's child daemon share
    /// one file but not one broadcast channel, so a hook that lands on the
    /// other one is invisible to this one's clients until something re-reads
    /// the store. A `Session` frame is an upsert, so re-emitting a row this
    /// engine already emitted is harmless.
    fn rebroadcast_external_changes(&self, now: DateTime<Utc>) -> Result<()> {
        let since = self.rt().seen_changes_at;
        self.rt().seen_changes_at = Some(now);
        let Some(since) = since else {
            // First tick: take the watermark, emit nothing (clients just got
            // the whole list in `flow.hello`).
            return Ok(());
        };
        // The window is deliberately slack: `updated_at` is RFC3339 text with
        // variable sub-second precision, so a strict watermark can mis-order
        // two writes in the same millisecond. A re-emit is an idempotent
        // upsert, a missed one is a stale client.
        //
        // KNOWN SEAM (th-c103c1): this is a POLL, so a client attached to the
        // daemon that did NOT write the row sees the change up to one
        // supervision tick late (SUPERVISE_EVERY, 2 s) — a state dot that
        // lags on one of two running daemons is this, not a lost frame.
        let since = since - chrono::Duration::seconds(REBROADCAST_SLACK_SECS);
        let mine = self.default_socket();
        for s in self.with_store(|st| st.changed_since(since))?.iter().filter(|s| !owned_here(s, &mine)) {
            self.emit_session(s);
        }
        Ok(())
    }

    /// Supervise one session now (a host reported its exit), if this
    /// engine owns it.
    fn supervise_id(&self, id: &str) {
        self.ensure_restored();
        let Ok(Some(s)) = self.get(id) else { return };
        if s.state.is_terminal() || !owned_here(&s, &self.default_socket()) {
            return;
        }
        if let Err(e) = self.supervise_one(&s, Utc::now()) {
            tracing::warn!(session = %id, error = %e, "flow supervision");
        }
    }

    fn supervise_one(&self, s: &Session, now: DateTime<Utc>) -> Result<()> {
        // A `kill` is mid-flight on this row — it owns the outcome. Without
        // this, `kill --resume` tore the tmux session down between this pass's
        // liveness check and its write, so the tick read the kill as an
        // unexpected death and overwrote rule 4's `held` with a crash backoff
        // (th-8e3087, ~1-in-3 under load).
        let lock = self.session_lock(&s.id);
        let Ok(_held) = lock.try_lock() else { return Ok(()) };
        // A relaunch is scheduled (rule 2 backoff) — fire it when due.
        let due = self.rt().relaunch_at.get(&s.id).copied();
        if let Some(at) = due {
            if Instant::now() >= at {
                self.rt().relaunch_at.remove(&s.id);
                self.relaunch(s)?;
            }
            return Ok(());
        }
        // An adopted session has no pane and no pid here: the only liveness
        // signal is its own hooks, so silence is the only thing to act on.
        if s.adopted {
            if adopted_is_stale(s.updated_at, now) {
                let att = Attention::new("crashed").with_detail("adopted session went silent — its terminal is gone");
                self.set_state(&s.id, SessionState::Dead, Some(att))?;
            }
            return self.publish_confidence(&s.id);
        }
        // Rule 4 parked this row (`held`: its harness session is owned by a
        // live pid). Its tmux session is gone, which is NOT an unexpected
        // death — a human unholds it (`kill --resume` once the holder is
        // gone). Without this the tick re-scheduled a resume every backoff,
        // the guard refused it again, and the row flapped starting ↔ held
        // forever (th-8e3087).
        //
        // Re-read the row: `s` is a snapshot taken at the top of the tick, so
        // a hold written by a concurrent `kill --resume` (the common case —
        // holding is what kills the tmux session this pass is reacting to) is
        // not in it, and the stale copy sent the row to `on_death` instead.
        let fresh = self.with_store(|st| st.get(&s.id))?;
        let Some(s) = fresh.as_ref() else { return Ok(()) };
        if s.attention.as_ref().is_some_and(|a| a.reason == "held" || a.reason == RESTORABLE) {
            return Ok(());
        }
        let Some(t) = s.tmux_session.as_deref() else { return Ok(()) };
        let target = SessionRef::new(socket_of(s, &self.default_socket()), t);
        let host = match self.host_for(s) {
            Ok(h) => h,
            Err(e) => {
                if self.rt().unhosted.insert(s.id.clone()) {
                    tracing::warn!(session = %s.id, host = %s.host, error = %e, "flow: not supervising a session on a host this daemon lacks");
                }
                return Ok(());
            }
        };
        let alive = host.alive(&target);
        let exit = if alive { host.exit_status(&target) } else { Ok(None) };
        tracing::trace!(session = %s.id, state = %s.state, tmux = %t, socket = %target.socket, alive, exit = ?exit, "flow: supervise");
        if !alive {
            // The wrapper may still have recorded how the harness ended. A
            // `pty` session's host keeps its record (with the exit) until it
            // is released, so one that is gone with no record ended in a way
            // nobody saw: unknown, never resumed (ADR-011).
            let gone = if s.host == HostKind::Pty { PaneExit::Unknown } else { PaneExit::Vanished };
            let exit = self.recorded_exit(s).map_or(gone, PaneExit::from_code);
            tracing::info!(session = %s.id, tmux = %t, state = %s.state, exit = ?exit, "flow: tmux session gone");
            self.clear_exit_files(&s.id);
            return self.on_death(s, exit);
        }
        if let Some(death) = exit? {
            let recorded = self.recorded_exit(s);
            let Some(exit) = settle_exit(&mut self.rt().exit_pending, &s.id, death, recorded, Instant::now()) else {
                tracing::info!(session = %s.id, "flow: pane dead, exit status not known yet — re-checking next tick");
                return Ok(());
            };
            tracing::info!(session = %s.id, tmux = ?death, recorded = ?recorded, exit = ?exit, "flow: pane exited");
            self.with_store(|st| st.set_exit_code(&s.id, exit.exit_code()))?;
            host.kill_session(&target);
            self.drop_pty(&s.id);
            self.clear_exit_files(&s.id);
            if exit == PaneExit::Code(0) {
                // Rule 5: exit 0 is proven — the PTY or the wrapper reported it.
                self.set_state(&s.id, SessionState::Done, None)?;
                return Ok(());
            }
            return self.on_death(s, exit);
        }
        if !s.kind.is_agent() {
            self.refresh_shell_title(s);
            return Ok(());
        }
        // Usage-limit resume due?
        if s.state == SessionState::Limited {
            let due = s.attention.as_ref().and_then(|a| a.resume_at).is_some_and(|at| now >= at);
            if due {
                tracing::info!(session = %s.id, "flow: usage limit window passed — resuming");
                self.rt().limit_resumed_at.insert(s.id.clone(), Instant::now());
                host.send_key(&target, "Enter")?;
                self.set_state(&s.id, SessionState::Working, None)?;
            }
            return Ok(());
        }
        // Scrape the visible pane: limits always; approvals when hooks
        // didn't report one; working/idle only when hooks never spoke.
        let pane = host.capture_visible(&target)?;
        let hooks_seen = s.state_source != "inferred";
        let Some(rules) = self.rules_for(&self.registry(), &s.kind) else {
            return Ok(());
        };
        // Title / alt-screen / cursor are best-effort: a rule that needs one
        // simply does not fire without it.
        let meta = host.meta(&target).ok();
        let quiet_for = observe_quiet(&mut self.rt().pane_seen, &s.id, &pane, Instant::now());
        let scrape = rules.detect_observation(&crate::scrape::PaneObservation {
            text: &pane,
            title: meta.as_ref().map(|m| m.title.as_str()),
            alternate_on: meta.as_ref().map(|m| m.alternate_on),
            cursor_y: meta.as_ref().and_then(|m| m.cursor_y),
            quiet_for,
        });
        let reconciled = self.reconcile_with_pane(s, hooks_seen, scrape.state, &pane);
        if let Some(next) = reconciled {
            tracing::info!(session = %s.id, from = %s.state, to = %next, source = %s.state_source, "flow: the pane overruled the last hook");
            if s.state == SessionState::NeedsYou {
                self.release_pending(&s.id);
            }
            if next == SessionState::Idle && s.state != SessionState::Starting {
                self.with_store(|st| st.set_unread(&s.id, true))?;
            }
            self.set_state(&s.id, next, None)?;
        }
        match scrape.state {
            _ if reconciled.is_some() => {}
            PaneState::UsageLimit => {
                let recently_resumed = self.rt().limit_resumed_at.get(&s.id).is_some_and(|at| at.elapsed() < LIMIT_REARM_GRACE);
                if !recently_resumed {
                    let at = limit::resume_at(scrape.reset_text.as_deref().unwrap_or(&pane), now);
                    let mut att = Attention::new("usage_limit").with_detail(format!("resumes at {}", at.to_rfc3339()));
                    att.resume_at = Some(at);
                    self.set_state(&s.id, SessionState::Limited, Some(att))?;
                }
            }
            PaneState::AwaitingApproval => {
                if s.state != SessionState::NeedsYou && !self.has_pending(&s.id) {
                    let reason = scrape.reason.as_deref().unwrap_or("permission");
                    let what = if reason == "permission" { "approval prompt" } else { "dialog" };
                    let detail = scrape
                        .rule
                        .as_deref()
                        .map_or_else(|| format!("{what} on screen"), |r| format!("{what} on screen ({r})"));
                    let mut att = Attention::new(reason).with_detail(detail);
                    // A dialog is answered, not approved: its first option may be
                    // "No, exit", so no id offers it as a one-tap approval.
                    if reason == "permission" {
                        att.request_id = Some(format!("scrape-{}", uuid::Uuid::new_v4().simple()));
                    }
                    self.set_state(&s.id, SessionState::NeedsYou, Some(att))?;
                }
            }
            PaneState::Working if !hooks_seen && s.state != SessionState::Working => {
                self.set_state(&s.id, SessionState::Working, None)?;
            }
            // A scraped needs-you the user answered in the pane itself (no
            // flow.approve) ends when the pane reads idle again.
            PaneState::Idle if !hooks_seen && (matches!(s.state, SessionState::Starting | SessionState::Working) || self.scraped_needs_you(s)) => {
                if s.state == SessionState::Working {
                    self.with_store(|st| st.set_unread(&s.id, true))?;
                }
                self.boot_done(&s.id, "ready_scrape");
                self.set_state(&s.id, SessionState::Idle, None)?;
            }
            _ => {}
        }
        // `prompt_as = "paste"`: paste once the composer is up (after this
        // tick's state change, so a cleared needs-you is recorded first).
        let paste = {
            let rt = self.rt();
            rt.paste_at.get(&s.id).filter(|p| p.due(Instant::now(), scrape.state)).map(|p| p.prompt.clone())
        };
        if let Some(p) = paste {
            if let Some(asked) = self.rt().paste_at.get(&s.id).map(|q| q.asked) {
                crate::timing::stage(&s.id, "paste_wait", asked);
            }
            self.rt().paste_at.remove(&s.id);
            self.send(&s.id, &p)?;
        }
        self.publish_confidence(&s.id)
    }

    /// One pane read against the row (see `status::reconcile`). Rows only
    /// the pane speaks for keep their immediate path below; asks are here for
    /// both, since a question carries no `scrape-` id to clear it by.
    fn reconcile_with_pane(&self, s: &Session, hooks_seen: bool, verdict: PaneState, pane: &str) -> Option<SessionState> {
        let now = Instant::now();
        let (sustained, quiet, since_hook, ask) = {
            let mut rt = self.rt();
            let t = rt.status.entry(s.id.clone()).or_default();
            let sustained = t.observe(verdict, now);
            let quiet = t.observe_text(pane, now);
            t.confirm_from_pane(s.state, verdict, quiet, now);
            (sustained, quiet, t.since_hook(now), t.ask(now))
        };
        let asking = s.state == SessionState::NeedsYou && s.attention.as_ref().is_some_and(|a| a.reason == "permission" || a.reason == "question");
        if !(asking || (hooks_seen && s.state != SessionState::NeedsYou)) {
            return None;
        }
        crate::status::reconcile(&crate::status::Reading {
            state: s.state,
            verdict,
            sustained,
            quiet,
            since_hook,
            ask,
        })
    }

    /// The prompt behind a long-polling `PermissionRequest` was answered at
    /// the terminal: stop holding the hook open. It replies with no decision.
    fn release_pending(&self, session_id: &str) {
        let mut pending = self.inner.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for p in pending.values_mut().filter(|p| p.session_id == session_id) {
            p.tx = None;
        }
    }

    /// The daemon is shutting down cleanly (th-0937a1): record it, so the next
    /// start reads a row whose host went away in between as interrupted, not
    /// crashed. The SmoothFlow app stops its daemon BEFORE it kills its tmux
    /// server, so the marker is written while the fleet is still up.
    ///
    /// # Errors
    /// On a store failure.
    pub fn shutdown(&self) -> Result<()> {
        // A shell reopens where it was at the quit, not where the last
        // periodic sample happened to see it.
        self.sample_shell_cwds(true);
        let key = crate::restore::clean_quit_key(&self.default_socket());
        self.with_store(|st| st.set_config(&key, &Utc::now().to_rfc3339()))?;
        tracing::info!(marker = %key, "flow: clean shutdown recorded");
        Ok(())
    }

    /// Run [`Self::restore_interrupted`] once, before any supervision; a
    /// concurrent caller waits for it rather than reading a restored row as a
    /// crash.
    fn ensure_restored(&self) {
        self.inner.restored.get_or_init(|| {
            if let Err(e) = self.restore_interrupted() {
                tracing::warn!(error = %e, "flow: restoring interrupted sessions");
            }
        });
    }

    fn lock_opening_row(&self) -> std::sync::MutexGuard<'_, ()> {
        self.inner.opening_row.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whether `id` has no process and nothing on its way to start one. Restore
    /// runs alongside new sessions, so this rereads the row: its caller's copy
    /// may predate a launch that has since finished.
    fn launch_was_lost(&self, id: &str) -> Result<bool> {
        let _opening_row = self.lock_opening_row();
        if self.rt().launching.contains_key(id) {
            return Ok(false);
        }
        Ok(self.get(id)?.is_some_and(|s| s.tmux_session.is_none() && !s.state.is_terminal()))
    }

    /// The first supervision pass after a start (th-0937a1): every live row
    /// of ours whose host session is gone, and that was launched in an earlier
    /// boot or outlived a clean quit, was interrupted. An agent whose
    /// conversation can be resumed is scheduled to resume, [`RESTORE_STAGGER`]
    /// apart, without counting against rule 2's crash budget; one that cannot
    /// is left `needs_you` + [`RESTORABLE`]. A shell reopens the same way, in
    /// the directory it was last seen in (SMOODEV-4238). Rows nothing says
    /// were interrupted are left to supervision as before. Consumes this
    /// daemon's clean-quit marker.
    fn restore_interrupted(&self) -> Result<()> {
        let mine = self.default_socket();
        let clean_quit = self.with_store(|st| st.take_config(&crate::restore::clean_quit_key(&mine)))?.is_some();
        let registry = self.registry();
        let mut due = Vec::new();
        for s in self.with_store(FlowStore::list_live)?.into_iter().filter(|s| owned_here(s, &mine)) {
            if s.adopted || s.attention.as_ref().is_some_and(|a| a.reason == "held" || a.reason == RESTORABLE) {
                continue;
            }
            // SMOODEV-4267: an agent's row exists before its process does. A
            // daemon that died in between left one that nothing would ever
            // launch, and that would read `starting` forever.
            if s.tmux_session.is_none() && s.kind.is_agent() && self.launch_was_lost(&s.id)? {
                let att = Attention::new(LAUNCH_FAILED).with_detail("the daemon stopped before this session launched");
                self.set_state(&s.id, SessionState::Dead, Some(att))?;
                continue;
            }
            let (Some(t), Ok(host)) = (s.tmux_session.as_deref(), self.host_for(&s)) else {
                continue;
            };
            if host.alive(&SessionRef::new(socket_of(&s, &mine), t)) || self.recorded_exit(&s) == Some(0) {
                continue;
            }
            let row_boot = self.with_store(|st| st.boot_id(&s.id))?;
            let Some(why) = crate::restore::interruption(row_boot.as_deref(), self.inner.boot_id.as_deref(), clean_quit) else {
                continue;
            };
            self.drop_pty(&s.id);
            self.revoke_hook_token(&s.id);
            self.clear_exit_files(&s.id);
            if let (true, Some(r)) = (s.kind.is_agent(), &s.remote) {
                // The far side may not have noticed yet; see `on_death`.
                tracing::info!(session = %s.id, cause = ?why, "flow: interrupted remote agent — resuming it is the user's call");
                let att = Attention::new(RESTORABLE).with_detail(format!("{}; {}", why.describe(), remote_not_resumed(r)));
                self.set_state(&s.id, SessionState::NeedsYou, Some(att))?;
                continue;
            }
            if s.kind.is_agent() && !crate::restore::resume_continues(&s, &registry) {
                tracing::info!(session = %s.id, cause = ?why, "flow: interrupted session cannot be resumed — restorable");
                let att = Attention::new(RESTORABLE).with_detail(format!("{}; {NOT_RESENT}", why.describe()));
                self.set_state(&s.id, SessionState::NeedsYou, Some(att))?;
                continue;
            }
            let at = Instant::now() + RESTORE_STAGGER.saturating_mul(u32::try_from(due.len()).unwrap_or(u32::MAX));
            tracing::info!(session = %s.id, cause = ?why, "flow: interrupted session — resuming");
            // A shell has no conversation: it reopens in its last directory.
            let what = if let Some(r) = &s.remote {
                format!("reconnecting to {}", r.host)
            } else if s.kind.is_agent() {
                "resuming its conversation".to_string()
            } else {
                format!("reopening in {}", self.launch_dir(&s).display())
            };
            {
                let mut rt = self.rt();
                rt.relaunch_at.insert(s.id.clone(), at);
                // A resume after an interruption is not a crash.
                rt.resume_attempts.remove(&s.id);
            }
            let att = Attention::new(RESTORING).with_detail(format!("{}; {what}", why.describe()));
            self.set_state(&s.id, SessionState::Starting, Some(att))?;
            due.push((s.id, at));
        }
        if due.is_empty() {
            return Ok(());
        }
        // The supervision tick fires these when due too; this only keeps the
        // stagger finer than its period.
        let e = self.clone();
        std::thread::Builder::new()
            .name("flow-restore".into())
            .spawn(move || {
                for (id, at) in due {
                    std::thread::sleep(at.saturating_duration_since(Instant::now()));
                    e.supervise_id(&id);
                }
            })
            .context("spawn the restore thread")?;
        Ok(())
    }

    /// `needs_you` raised by the scraper (not a hook's pending approval).
    fn scraped_needs_you(&self, s: &Session) -> bool {
        s.state == SessionState::NeedsYou
            && s.attention
                .as_ref()
                .and_then(|a| a.request_id.as_deref())
                .is_some_and(|r| r.starts_with("scrape-"))
            && !self.has_pending(&s.id)
    }

    /// Rule 2: unexpected death → schedule a resume with backoff, up to
    /// [`MAX_RESUME_ATTEMPTS`], then `dead` (attention `crashed`).
    fn on_death(&self, s: &Session, exit: PaneExit) -> Result<()> {
        self.drop_pty(&s.id);
        // The process the token was issued to is gone; a resume mints a new one.
        self.revoke_hook_token(&s.id);
        let detail_exit = exit.describe();
        // th-7ff336: an exit nobody could read is not evidence of a crash —
        // the user may have quit it on purpose. Say so; never resurrect it.
        if exit == PaneExit::Unknown {
            let att = Attention::new("crashed").with_detail("exit status unknown — not resumed; it may have quit on purpose");
            self.set_state(&s.id, SessionState::Dead, Some(att))?;
            return Ok(());
        }
        if let (PaneExit::Code(crate::remote::SSH_FAILED_EXIT), Some(r)) = (exit, &s.remote) {
            self.rt().relaunch_at.remove(&s.id);
            if s.kind.is_agent() {
                // Never automatic: the remote agent can outlive the link until
                // sshd notices, and resuming then puts a second process on one
                // conversation. Retrying on a plane would only burn the budget.
                let att = Attention::new(RESTORABLE).with_detail(format!("{}; {}", r.lost_detail(), remote_not_resumed(r)));
                self.set_state(&s.id, SessionState::NeedsYou, Some(att))?;
            } else {
                let att = Attention::new("crashed").with_detail(format!("{}; the remote shell ended with it", r.lost_detail()));
                self.set_state(&s.id, SessionState::Dead, Some(att))?;
            }
            return Ok(());
        }
        if !s.kind.is_agent() {
            let state = if exit == PaneExit::Code(0) { SessionState::Done } else { SessionState::Dead };
            let att = (state == SessionState::Dead).then(|| Attention::new("crashed").with_detail(detail_exit));
            self.set_state(&s.id, state, att)?;
            return Ok(());
        }
        // th-0937a1: a relaunch that would type the prompt in again is not a
        // resume. Leave it to the user.
        if crate::restore::relaunch_resends_prompt(s, &self.registry()) {
            self.rt().relaunch_at.remove(&s.id);
            let att = Attention::new(RESTORABLE).with_detail(format!("{detail_exit}; {NOT_RESENT}"));
            self.set_state(&s.id, SessionState::NeedsYou, Some(att))?;
            return Ok(());
        }
        let attempt = {
            let mut rt = self.rt();
            let n = rt.resume_attempts.entry(s.id.clone()).or_insert(0);
            *n += 1;
            *n
        };
        if attempt > MAX_RESUME_ATTEMPTS {
            let att = Attention::new("crashed").with_detail(format!("{detail_exit}; gave up after {MAX_RESUME_ATTEMPTS} resumes"));
            self.set_state(&s.id, SessionState::Dead, Some(att))?;
            return Ok(());
        }
        let wait = resume_backoff(attempt - 1);
        self.rt().relaunch_at.insert(s.id.clone(), Instant::now() + wait);
        let mut att = Attention::new("crashed").with_detail(format!(
            "{detail_exit}; resuming in {}s (attempt {attempt}/{MAX_RESUME_ATTEMPTS})",
            wait.as_secs()
        ));
        att.resume_at = Some(Utc::now() + chrono::Duration::from_std(wait).unwrap_or_else(|_| chrono::Duration::seconds(5)));
        self.set_state(&s.id, SessionState::Starting, Some(att))?;
        Ok(())
    }

    // ── fan-out ────────────────────────────────────────────────────────────

    /// `flow.fanout.new`: N worktrees + N sessions + N child pearls.
    ///
    /// # Errors
    /// When the project isn't a git repo or any candidate fails to launch.
    pub fn fanout_new(&self, prompt: &str, pearl_id: &str, candidates: &[CandidateSpec], project: Option<&str>) -> Result<(FanOut, Vec<Session>)> {
        if candidates.is_empty() {
            bail!("a fan-out needs at least one candidate");
        }
        let project = project.map_or_else(|| self.inner.default_project.clone(), PathBuf::from);
        let base = git(&project, &["rev-parse", "HEAD"])?;
        let fo = self.with_store(|st| st.create_fan_out(prompt, &base, pearl_id))?;
        let mut sessions = Vec::new();
        for c in candidates {
            let label = slugify(&c.label, 24);
            let label = if label.is_empty() { "cand".to_string() } else { label };
            let worktree = Self::create_worktree(&project, pearl_id, &label, &base)?;
            let child = create_child_pearl(&project, pearl_id, &fo.id, &c.label, prompt).ok();
            let s = self.new_session(NewRequest {
                kind: c.kind.clone(),
                worktree: Some(worktree.to_string_lossy().into_owned()),
                project: Some(project.to_string_lossy().into_owned()),
                pearl_id: child.clone().or_else(|| Some(pearl_id.to_string())),
                prompt: Some(prompt.to_string()),
                argv: None,
                title: Some(format!("{pearl_id} · {}", c.label)),
                model: c.model.clone(),
                fan_out_id: Some(fo.id.clone()),
                tmux_socket: None,
                cwd_of: None,
                remote: None,
            })?;
            sessions.push(s);
        }
        self.emit(ServerFrame::Fanout {
            fan_out: fo.clone(),
            candidates: sessions.clone(),
        });
        Ok((fo, sessions))
    }

    /// `flow.fanout.pick`: merge the winner (`th worktree merge` semantics),
    /// GC the losers' worktrees + branches, close their child pearls, keep
    /// every transcript (session rows stay).
    ///
    /// # Errors
    /// When the fan-out/winner is unknown or the merge fails.
    pub fn fanout_pick(&self, fan_out_id: &str, winner_session_id: &str) -> Result<(FanOut, Vec<Session>)> {
        let fo = self
            .with_store(|st| st.get_fan_out(fan_out_id))?
            .ok_or_else(|| anyhow!("no such fan-out: {fan_out_id}"))?;
        let cands = self.with_store(|st| st.list_by_fan_out(fan_out_id))?;
        let winner = cands
            .iter()
            .find(|c| c.id == winner_session_id)
            .ok_or_else(|| anyhow!("{winner_session_id} is not a candidate of {fan_out_id}"))?;
        let project = Path::new(&winner.project);
        let branch = winner.branch.clone().ok_or_else(|| anyhow!("winner has no branch"))?;
        // Same steps as `th worktree merge`, run in the main checkout.
        git(project, &["checkout", "main"])?;
        if let Err(e) = git(project, &["pull", "--rebase"]) {
            tracing::warn!(error = %e, "fan-out pick: pull --rebase failed; merging anyway");
        }
        git(
            project,
            &["merge", &branch, "--no-ff", "-m", &format!("{}: merge fan-out winner {branch}", fo.pearl_id)],
        )?;
        self.with_store(|st| st.set_fan_out_winner(fan_out_id, winner_session_id))?;
        let mut closed = Vec::new();
        for c in &cands {
            if c.id == winner.id {
                continue;
            }
            if !c.state.is_terminal() {
                let _ = self.kill(&c.id, false);
            }
            let _ = git(project, &["worktree", "remove", "--force", &c.worktree]);
            if let Some(b) = &c.branch {
                let _ = git(project, &["branch", "-D", b]);
            }
            if let Some(p) = c.pearl_id.as_deref().filter(|p| *p != fo.pearl_id) {
                closed.push(p.to_string());
            }
        }
        if let Some(p) = winner.pearl_id.as_deref().filter(|p| *p != fo.pearl_id) {
            closed.push(p.to_string());
        }
        if !closed.is_empty() {
            let mut args = vec!["pearls", "close"];
            args.extend(closed.iter().map(String::as_str));
            if let Err(e) = th(project, &args) {
                tracing::warn!(error = %e, "fan-out pick: closing child pearls failed");
            }
        }
        let fo = self.with_store(|st| st.get_fan_out(fan_out_id))?.unwrap_or(fo);
        let cands = self.with_store(|st| st.list_by_fan_out(fan_out_id))?;
        self.emit(ServerFrame::Fanout {
            fan_out: fo.clone(),
            candidates: cands.clone(),
        });
        Ok((fo, cands))
    }

    // ── pearl rail ─────────────────────────────────────────────────────────

    /// `GET /api/flow/sessions/{id}/handoff` — git facts from the engine,
    /// pearl/handoff/checkpoints from `th pearls` (degrading to nulls when
    /// the installed `th` predates `--json`).
    ///
    /// # Errors
    /// When the session is unknown.
    pub fn handoff(&self, id: &str) -> Result<Value> {
        let s = self.require(id)?;
        let wt = Path::new(&s.worktree);
        let head = git(wt, &["rev-parse", "HEAD"]).ok();
        let dirty: Vec<String> = git(wt, &["status", "--porcelain"]).unwrap_or_default().lines().filter_map(dirty_path).collect();
        // `th pearls show <id> --handoff --json` (lane C, th-9483e8) is the
        // packet {pearl, handoff, checkpoints, blocks, pr}; an older `th`
        // degrades to the human text as `pearl.text`.
        let project = Path::new(&s.project);
        let packet = s
            .pearl_id
            .as_deref()
            .and_then(|p| th(project, &["pearls", "show", p, "--handoff", "--json"]).ok())
            .and_then(|out| serde_json::from_str::<Value>(&out).ok())
            .filter(Value::is_object);
        let pearl_json = packet
            .as_ref()
            .and_then(|p| p.get("pearl").cloned())
            .or_else(|| {
                s.pearl_id
                    .as_deref()
                    .and_then(|p| th(project, &["pearls", "show", p]).ok().map(|text| json!({ "id": p, "text": text })))
            })
            .unwrap_or(Value::Null);
        let from_packet = |key: &str| packet.as_ref().and_then(|p| p.get(key).cloned()).filter(|v| !v.is_null());
        let pr = s.branch.as_deref().and_then(|b| pr_for_branch(wt, b)).or_else(|| from_packet("pr"));
        Ok(json!({
            "pearl": pearl_json,
            "handoff": {
                "worktree": s.worktree,
                "branch": s.branch,
                "head": head,
                "dirty": dirty,
                "agent_session_id": s.agent_session_id,
                "next": packet.as_ref().and_then(|p| p.pointer("/handoff/next").cloned()).unwrap_or(Value::Null),
            },
            "checkpoints": from_packet("checkpoints").unwrap_or_else(|| json!([])),
            "blocks": from_packet("blocks").unwrap_or_else(|| json!([])),
            "pr": pr.unwrap_or(Value::Null),
        }))
    }
}

/// What one hook event means for a session of manifest `m`, and whether
/// the harness speaks Claude Code's `PermissionRequest` decision protocol.
///
/// Pure. An empty `event_map` (or no manifest) is the Claude table, and only
/// that table speaks the decision protocol — so only it holds a
/// `PermissionRequest` open for `flow.approve`; a harness with its own map
/// reports the ask and moves on (th-b00115).
#[must_use]
pub fn hook_outcome(m: Option<&Manifest>, event: &str, payload: &Value) -> (HookOutcome, bool) {
    m.filter(|m| !m.state.hooks.event_map.is_empty())
        .map_or_else(|| (map_hook_event(event, payload), true), |m| (map_manifest_event(m, event, payload), false))
}

/// A hook event through a manifest's `state.hooks.event_map` (th-0f6126).
///
/// Pure. One refinement over the flat map (th-b00115): an event mapped to
/// `needs_you` that carries a `notification_type` is only an ask when that
/// type is one — Copilot and Qwen send idle and auth notices through the
/// same event as permission prompts.
#[must_use]
pub fn map_manifest_event(m: &Manifest, event: &str, payload: &Value) -> HookOutcome {
    match m.map_event(event) {
        Some(FlowEventName::Working) => HookOutcome::Working,
        Some(FlowEventName::Idle) => HookOutcome::Idle,
        Some(FlowEventName::NeedsYou) => {
            let ntype = ["notification_type", "notificationType"]
                .iter()
                .find_map(|k| payload.get(*k).and_then(Value::as_str))
                .map(str::to_ascii_lowercase);
            let permission = event.to_ascii_lowercase().contains("permission");
            let reason = match ntype.as_deref() {
                Some(t) if t.contains("permission") => "permission",
                Some("elicitation_dialog") => "question",
                Some(_) => return HookOutcome::None,
                None if permission => "permission",
                None => payload.get("reason").and_then(Value::as_str).unwrap_or("question"),
            };
            let detail = payload
                .get("message")
                .and_then(Value::as_str)
                .filter(|m| !m.trim().is_empty())
                .map_or_else(|| permission_detail(payload), str::to_string);
            let mut att = Attention::new(reason).with_detail(detail);
            // th-3cabf6 / th-b00115: a permission ask under the harness's own
            // event name has no long-poll to answer, but `flow.approve` (and
            // every client) needs a request id to address it — the unknown id
            // falls through to the approval keystroke, as a scraped prompt's
            // does. A question is answered, not approved: no id.
            if att.reason == "permission" {
                att.request_id = Some(format!("hook-{}", uuid::Uuid::new_v4().simple()));
            }
            HookOutcome::NeedsYou(att)
        }
        Some(FlowEventName::Ended) => HookOutcome::Ended,
        Some(FlowEventName::Ignore) | None => HookOutcome::None,
    }
}

/// The path of one `git status --porcelain` line. Not a fixed offset: `git()`
/// trims stdout, so the first line loses its leading status space
/// (` M apps/x` → `M apps/x`) — th-f4073b's missing first character.
fn dirty_path(line: &str) -> Option<String> {
    let (_, path) = line.trim_start().split_once(' ')?;
    let path = path.trim_start();
    (!path.is_empty()).then(|| path.to_string())
}

/// The system event line for a state change: `needs_you · permission: Bash: ls`.
fn state_line(s: &Session) -> String {
    let mut line = s.state.to_string();
    if let Some(a) = &s.attention {
        line.push_str(" · ");
        line.push_str(&a.reason);
        if let Some(d) = a.detail.as_deref().filter(|d| !d.is_empty()) {
            line.push_str(": ");
            line.push_str(d);
        }
    }
    line
}

/// `th pearls create` a child pearl in the main checkout; returns its id.
fn create_child_pearl(project: &Path, parent: &str, fan_out_id: &str, label: &str, prompt: &str) -> Result<String> {
    let short: String = prompt.chars().take(60).collect();
    let title = format!("{parent} candidate {label}: {short}");
    let desc = format!("Fan-out candidate `{label}` of {parent} (fan-out {fan_out_id}).\n\nPrompt:\n{prompt}");
    let out = th(
        project,
        &[
            "pearls",
            "create",
            "--title",
            &title,
            "--description",
            &desc,
            "--type",
            "task",
            "--priority",
            "3",
            "--label",
            "fanout",
        ],
    )?;
    parse_pearl_id(&out).ok_or_else(|| anyhow!("no pearl id in `th pearls create` output: {out}"))
}

/// The first `xx-hhhhhh` pearl id in `text`.
#[must_use]
pub fn parse_pearl_id(text: &str) -> Option<String> {
    let re = regex::Regex::new(r"\b([a-z]{1,8}-[0-9a-f]{6})\b").ok()?;
    re.captures(text).and_then(|c| c.get(1)).map(|m| m.as_str().to_string())
}

/// The branch checked out in `wt` — the recorded one, else `HEAD`'s name;
/// `None` when detached.
fn worktree_branch(wt: &Path, recorded: Option<&str>) -> Option<String> {
    recorded
        .map(str::to_string)
        .or_else(|| git(wt, &["rev-parse", "--abbrev-ref", "HEAD"]).ok())
        .filter(|b| !b.is_empty() && b != "HEAD")
}

/// Whether `branch` is merged into `project`'s HEAD: an ancestor of it, or
/// (squash merges leave no ancestry) the branch's PR is merged per `gh`.
fn branch_merged(project: &Path, wt: &Path, branch: &str) -> bool {
    let ancestor = Command::new("git")
        .args(["merge-base", "--is-ancestor", branch, "HEAD"])
        .current_dir(project)
        .output()
        .is_ok_and(|o| o.status.success());
    ancestor || pr_merged(wt, branch)
}

/// Whether `gh` knows a merged PR for `branch` (false when gh is absent,
/// unauthenticated, or there is none).
fn pr_merged(cwd: &Path, branch: &str) -> bool {
    Command::new("gh")
        .args(["pr", "list", "--head", branch, "--state", "merged", "--limit", "1", "--json", "number"])
        .current_dir(cwd)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok())
        .and_then(|v| v.as_array().map(|a| !a.is_empty()))
        .unwrap_or(false)
}

/// `{number, url, ci}` for the open PR on `branch`, via `gh` (None when gh
/// is absent, unauthenticated, or there is no PR).
fn pr_for_branch(cwd: &Path, branch: &str) -> Option<Value> {
    let out = Command::new("gh")
        .args([
            "pr",
            "list",
            "--head",
            branch,
            "--state",
            "open",
            "--limit",
            "1",
            "--json",
            "number,url,statusCheckRollup",
        ])
        .current_dir(cwd)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    let pr = v.as_array()?.first()?;
    Some(json!({
        "number": pr.get("number"),
        "url": pr.get("url"),
        "ci": ci_rollup(pr.get("statusCheckRollup")),
    }))
}

/// Collapse gh's per-check rollup into `success` | `failure` | `pending` | null.
#[must_use]
pub fn ci_rollup(rollup: Option<&Value>) -> Value {
    let Some(checks) = rollup.and_then(Value::as_array) else { return Value::Null };
    if checks.is_empty() {
        return Value::Null;
    }
    let mut pending = false;
    for c in checks {
        let s = c
            .get("conclusion")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| c.get("state").and_then(Value::as_str))
            .unwrap_or("")
            .to_uppercase();
        match s.as_str() {
            "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" => return json!("failure"),
            "SUCCESS" | "NEUTRAL" | "SKIPPED" => {}
            _ => pending = true,
        }
    }
    json!(if pending { "pending" } else { "success" })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;
    use crate::proc;

    #[test]
    fn a_dead_pane_settles_from_tmux_then_the_wrapper_then_unknown() {
        let mut pending = HashMap::new();
        let t0 = Instant::now();
        let unknown = tmux::PaneDeath::Unreaped;
        let code = tmux::PaneDeath::Code;
        // tmux knows: that wins at once.
        assert_eq!(settle_exit(&mut pending, "a", code(2), None, t0), Some(PaneExit::Code(2)));
        // tmux doesn't, the wrapper recorded it: no wait at all.
        assert_eq!(settle_exit(&mut pending, "b", unknown, Some(0), t0), Some(PaneExit::Code(0)));
        assert_eq!(
            settle_exit(&mut pending, "b2", unknown, Some(137), t0),
            Some(PaneExit::Signal { signal: 9, code: Some(137) })
        );
        // The wrapper itself was killed: tmux names the signal, there is no file.
        assert_eq!(
            settle_exit(&mut pending, "b3", tmux::PaneDeath::Signal(9), None, t0),
            Some(PaneExit::Signal { signal: 9, code: None })
        );
        assert!(pending.is_empty());
        // Neither knows yet: not settled, re-checked next tick…
        assert_eq!(settle_exit(&mut pending, "c", unknown, None, t0), None);
        assert_eq!(settle_exit(&mut pending, "c", unknown, None, t0 + Duration::from_secs(1)), None);
        // …and a late status still wins inside the window.
        assert_eq!(
            settle_exit(&mut pending, "c", code(3), None, t0 + Duration::from_secs(2)),
            Some(PaneExit::Code(3))
        );
        // Nothing ever: Unknown at the deadline — never -1.
        assert_eq!(settle_exit(&mut pending, "d", unknown, None, t0), None);
        assert_eq!(settle_exit(&mut pending, "d", unknown, None, t0 + EXIT_STATUS_WAIT), Some(PaneExit::Unknown));
        assert!(pending.is_empty());
    }

    /// One pane whose status is late holds up nobody else: each session's
    /// wait is its own, and settling never sleeps.
    #[test]
    fn a_pending_pane_does_not_delay_another_session() {
        let mut pending = HashMap::new();
        let t0 = Instant::now();
        let unknown = tmux::PaneDeath::Unreaped;
        let started = Instant::now();
        assert_eq!(settle_exit(&mut pending, "late", unknown, None, t0), None);
        // Same tick: another session's exit settles immediately.
        assert_eq!(settle_exit(&mut pending, "other", tmux::PaneDeath::Code(1), None, t0), Some(PaneExit::Code(1)));
        assert_eq!(settle_exit(&mut pending, "other2", unknown, Some(0), t0), Some(PaneExit::Code(0)));
        assert!(started.elapsed() < Duration::from_millis(100), "settling never waits");
        // The late one's clock started at its own first look, untouched by the others.
        assert_eq!(pending.len(), 1);
        assert_eq!(settle_exit(&mut pending, "late", unknown, None, t0 + EXIT_STATUS_WAIT), Some(PaneExit::Unknown));
    }

    /// A pending exit-status wait never outlives its incarnation: the next
    /// launch under the same id must get a fresh clock, not Unknown at once.
    #[test]
    fn a_stale_exit_wait_is_forgotten_with_the_incarnation() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let long_ago = Instant::now().checked_sub(EXIT_STATUS_WAIT * 10).unwrap_or_else(Instant::now);
        e.rt().exit_pending.insert("fs-x".into(), long_ago);
        e.rt().exit_pending.insert("fs-y".into(), long_ago);
        e.clear_exit_files("fs-x");
        assert!(!e.rt().exit_pending.contains_key("fs-x"), "the ended incarnation's wait is gone");
        assert!(e.rt().exit_pending.contains_key("fs-y"), "other sessions' waits are untouched");
        // What the leak would have done: the relaunch's first unreaped read
        // settling as Unknown on a clock that started before it existed.
        let now = Instant::now();
        let mut pending = std::mem::take(&mut e.rt().exit_pending);
        assert_eq!(settle_exit(&mut pending, "fs-x", tmux::PaneDeath::Unreaped, None, now), None, "fresh clock");
        assert_eq!(settle_exit(&mut pending, "fs-y", tmux::PaneDeath::Unreaped, None, now), Some(PaneExit::Unknown));
    }

    #[test]
    fn pane_exit_classifies_signal_deaths_and_keeps_codes() {
        assert_eq!(PaneExit::from_code(0), PaneExit::Code(0));
        assert_eq!(PaneExit::from_code(2), PaneExit::Code(2));
        assert_eq!(PaneExit::from_code(128), PaneExit::Code(128));
        assert_eq!(PaneExit::from_code(130), PaneExit::Signal { signal: 2, code: Some(130) });
        assert_eq!(PaneExit::from_code(137), PaneExit::Signal { signal: 9, code: Some(137) });
        assert_eq!(PaneExit::from_code(192), PaneExit::Signal { signal: 64, code: Some(192) });
        assert_eq!(PaneExit::from_code(255), PaneExit::Code(255));
        assert_eq!(PaneExit::Code(3).exit_code(), Some(3));
        assert_eq!(PaneExit::from_code(130).exit_code(), Some(130), "a CLI's real 130 is kept in the row");
        assert_eq!(PaneExit::Signal { signal: 9, code: None }.exit_code(), None, "nothing invented");
        assert_eq!(PaneExit::Unknown.exit_code(), None, "never -1");
        assert_eq!(PaneExit::from_code(137).describe(), "killed by SIGKILL (signal 9)");
        assert_eq!(
            PaneExit::Signal { signal: 64, code: None }.describe(),
            "killed by signal 64",
            "no name for an uncommon one"
        );
        assert_eq!(PaneExit::Signal { signal: 0, code: None }.describe(), "killed by a signal");
        assert_eq!(PaneExit::Unknown.describe(), "exit status unknown");
    }

    fn engine(tmp: &Path) -> Engine {
        Engine::open(EngineConfig {
            db_path: tmp.join("flow.db"),
            default_project: tmp.to_path_buf(),
            version: "t".into(),
            machine_label: "m".into(),
            home: tmp.join("home"),
            daemon_url: Some("http://127.0.0.1:1".into()),
            harness_doctor: false,
            boot_watch: false,
            repo_root: None,
            host: crate::host::default_host(),
            pty_host: None,
            new_host: HostKind::Tmux,
            status_windows: crate::status::StatusWindows::default(),
        })
        .unwrap()
    }

    fn reg() -> Registry {
        Registry::builtin()
    }

    /// th-145e6b: the directory picker's index — scanned in the background,
    /// kept in flow.db, ranked per query, the fleet's own checkouts first.
    #[test]
    fn repo_index_scans_in_the_background_and_ranks_the_fleet_first() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        for (dir, branch) in [("dev/smooai/smooth", "main"), ("dev/smooai/smooai", "main"), ("dev/refs/cmux", "main")] {
            std::fs::create_dir_all(home.join(dir).join(".git")).unwrap();
            std::fs::write(home.join(dir).join(".git/HEAD"), format!("ref: refs/heads/{branch}\n")).unwrap();
        }
        let mut cfg = EngineConfig::new(tmp.path().to_path_buf());
        cfg.db_path = tmp.path().join("flow.db");
        cfg.home = home.clone();
        cfg.repo_root = Some(home.clone());
        let e = Engine::open(cfg).unwrap();
        let first = e.repos("", 20).unwrap();
        assert!(
            !first.indexed || first.scanning || !first.repos.is_empty(),
            "the first query starts a scan: {first:?}"
        );
        let deadline = Instant::now() + Duration::from_secs(30);
        let done = loop {
            let r = e.repos("", 20).unwrap();
            if !r.scanning && r.indexed {
                break r;
            }
            assert!(Instant::now() < deadline, "repo scan never finished");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(done.repos.len(), 3);
        // Only the first: the letters may also turn up in the temp dir's random name.
        assert_eq!(e.repos("cmux", 20).unwrap().repos[0].name, "cmux");

        // A session working in smooai ranks it first on an empty query.
        e.with_store(|st| {
            st.create(NewSession {
                kind: Some(SessionKind::Shell),
                project: home.join("dev/smooai/smooai").to_string_lossy().into(),
                worktree: home.join("dev/smooai/smooai").to_string_lossy().into(),
                ..Default::default()
            })
        })
        .unwrap();
        assert_eq!(e.repos("", 20).unwrap().repos[0].name, "smooai");

        // Stored: a second engine on the same db answers before any scan.
        let mut cfg = EngineConfig::new(tmp.path().to_path_buf());
        cfg.db_path = tmp.path().join("flow.db");
        cfg.repo_root = Some(home.join("nowhere"));
        let again = Engine::open(cfg).unwrap().repos("smooth", 20).unwrap();
        assert!(again.indexed && again.repos.iter().any(|r| r.name == "smooth"), "{again:?}");

        let none = engine(tmp.path()).repos("smooth", 20).unwrap();
        assert!(none.repos.is_empty() && !none.indexed && !none.scanning, "no index configured, nothing walked");
    }

    fn health(verdict: &str, fix: Option<&str>) -> crate::harness::HarnessHealth {
        crate::harness::HarnessHealth {
            verdict: verdict.into(),
            reason: fix.map(|_| "why".into()),
            fix: fix.map(Into::into),
        }
    }

    /// th-51bf88: a doctor verdict reaches every picker row, and a changed
    /// one is broadcast as `flow.harnesses` so an open picker updates.
    #[test]
    fn doctor_verdicts_ride_the_harness_list_and_broadcast_on_change() {
        let tmp = tempfile::tempdir().unwrap();
        let mut db = EngineConfig::new(tmp.path().to_path_buf());
        db.db_path = tmp.path().join("flow.db");
        db.home = tmp.path().join("home");
        db.harness_doctor = true;
        let e = Engine::open(db).unwrap();
        let cache = e.inner.health.as_ref().unwrap();
        assert!(
            cache.lock().unwrap().checked_at.is_none() && !cache.lock().unwrap().running,
            "no pass before anyone asks"
        );
        // Judge against an empty PATH so no real CLI's --version runs.
        e.set_resolve_env(tmp.path().join("home"), std::ffi::OsString::new());
        assert!(
            e.harnesses(true).unwrap().iter().all(|h| h.health.is_none()),
            "the first answer never waits for the doctor"
        );
        let deadline = Instant::now() + Duration::from_secs(30);
        while cache.lock().unwrap().checked_at.is_none() {
            assert!(Instant::now() < deadline, "doctor pass never finished");
            std::thread::sleep(Duration::from_millis(20));
        }
        let claude = e.harnesses(true).unwrap().into_iter().find(|h| h.name == "claude").unwrap();
        let h = claude.health.expect("a finished pass covers every harness");
        assert_eq!(h.verdict, "not_installed", "nothing on an empty PATH");
        assert_eq!(
            h.fix.as_deref(),
            Some("curl -fsSL https://claude.ai/install.sh | bash"),
            "the picker can say how to install it"
        );

        let mut rx = e.subscribe();
        let mut verdicts: HashMap<String, crate::harness::HarnessHealth> =
            e.harnesses(true).unwrap().into_iter().map(|h| (h.name, health("works", None))).collect();
        verdicts.insert("codex".into(), health("degraded", Some("codex trust hooks")));
        e.store_harness_health(verdicts.clone());
        let codex = e.harnesses(true).unwrap().into_iter().find(|h| h.name == "codex").unwrap();
        assert_eq!(codex.health.as_ref().map(|h| h.verdict.as_str()), Some("degraded"));
        assert_eq!(codex.health.and_then(|h| h.fix).as_deref(), Some("codex trust hooks"));
        // The first pass's own broadcast may land after `subscribe`; the
        // latest frame is the one a picker ends up showing.
        let mut last = None;
        while let Ok(f) = rx.try_recv() {
            if let ServerFrame::Harnesses { harnesses } = f {
                last = Some(harnesses);
            }
        }
        let last = last.expect("a changed verdict is broadcast as flow.harnesses");
        let c = last.iter().find(|h| h.name == "codex").unwrap();
        assert_eq!(c.health.as_ref().unwrap().verdict, "degraded");
        e.store_harness_health(verdicts);
        assert!(rx.try_recv().is_err(), "the same verdicts again broadcast nothing");
        assert!(!cache.lock().unwrap().running);
        assert!(
            cache.lock().unwrap().checked_at.is_some_and(|t| t.elapsed() < HEALTH_TTL),
            "a pass is fresh, so no new one starts"
        );
    }

    #[test]
    fn an_engine_without_the_doctor_reports_no_health() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        assert!(e.inner.health.is_none());
        assert!(e.harnesses(true).unwrap().iter().all(|h| h.health.is_none()));
        let v = serde_json::to_value(&e.harnesses(true).unwrap()[0]).unwrap();
        assert!(v.get("health").is_none(), "absent, not null, so old clients see the same row: {v}");
    }

    #[test]
    fn slug_and_title_helpers() {
        assert_eq!(slugify("Fix the Auth bug!!", 24), "fix-the-auth-bug");
        assert_eq!(slugify("   ", 24), "");
        assert!(slugify(&"x".repeat(100), 10).len() <= 10);
        assert_eq!(
            default_title(&SessionKind::Claude, Some("  do it  "), None, Some("inferred"), Path::new("/a/b")),
            "do it"
        );
        assert_eq!(
            default_title(&SessionKind::Claude, None, Some("th-1"), Some("Pearl title"), Path::new("/a/b")),
            "Pearl title"
        );
        assert_eq!(default_title(&SessionKind::Claude, None, Some("th-1"), None, Path::new("/a/b")), "th-1");
        assert_eq!(default_title(&SessionKind::Shell, None, None, None, Path::new("/a/b")), "shell · b");
        assert_eq!(
            default_title(&"th-code".parse().unwrap(), None, None, Some("  "), Path::new("/a/b")),
            "th-code · b"
        );
    }

    /// th-0f6126 regression: the three built-in manifests reproduce EXACTLY
    /// the launch table, restore verbs and binary resolution the engine had
    /// hard-coded (th-5c5457 / th-b423aa) — argv[0] is whatever this machine
    /// resolves, the tail is the table.
    #[test]
    fn builtin_manifests_reproduce_the_hardcoded_launch_table() {
        let r = reg();
        let argv = |kind: &str, id: Option<&str>, model: Option<&str>, prompt: Option<&str>| {
            default_argv(
                &r,
                &kind.parse().unwrap(),
                &Vars {
                    prompt,
                    session_id: id,
                    model,
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let tail = |kind: &str, id: Option<&str>, model: Option<&str>, prompt: Option<&str>| argv(kind, id, model, prompt)[1..].to_vec();
        assert!(argv("claude", None, None, None)[0].ends_with("claude"));
        assert_eq!(
            tail("claude", Some("u"), Some("opus"), Some("hi")),
            vec!["--session-id", "u", "--model", "opus", "hi"]
        );
        assert!(tail("claude", None, None, Some("  ")).is_empty());
        assert_eq!(tail("codex", None, None, Some("p")), vec!["p"]);
        assert_eq!(tail("codex", None, Some("m"), Some("p")), vec!["--model", "m", "p"]);
        assert_eq!(tail("opencode", None, Some("m"), Some("p")), vec!["--model", "m", "--prompt", "p"]);
        assert!(argv("opencode", None, None, None)[0].ends_with("opencode"));
        assert_eq!(argv("shell", None, None, None)[1], "-l");
        // th code: the prompt is pasted, not passed; env carries the flow id + daemon.
        assert_eq!(tail("th-code", Some("fs-1"), Some("m"), Some("p")), vec!["code", "--model", "m"]);
        assert!(argv("th-code", None, None, None)[0].ends_with("th"));
        assert!(default_argv(&r, &"nosuchtool".parse().unwrap(), &Vars::default())
            .unwrap_err()
            .to_string()
            .contains("unknown harness kind"));

        // Restore per kind, argv[0] reused.
        let row = |kind: &str, id: Option<&str>, argv: &[&str]| Session {
            kind: kind.parse().unwrap(),
            agent_session_id: id.map(String::from),
            argv: argv.iter().map(|s| (*s).to_string()).collect(),
            ..blank()
        };
        assert_eq!(resume_argv(&row("claude", Some("u"), &["claude"]), &r), vec!["claude", "--resume", "u"]);
        assert_eq!(
            resume_argv(&row("opencode", Some("s"), &["/x/opencode", "--prompt", "hi"]), &r),
            vec!["/x/opencode", "--session", "s"]
        );
        assert_eq!(
            resume_argv(&row("codex", Some("t-9"), &["/x/codex", "hi"]), &r),
            vec!["/x/codex", "resume", "t-9"]
        );
        let no_id = row("codex", None, &["/x/codex", "hi"]);
        assert_eq!(resume_argv(&no_id, &r), no_id.argv, "no id yet ⇒ relaunch, not resume");
        let th = row("th-code", Some("fs-1"), &["/x/th", "code"]);
        assert_eq!(resume_argv(&th, &r), th.argv, "relaunch_command ⇒ the original argv");
        let unknown = row("nosuchtool", Some("x"), &["nosuchtool"]);
        assert_eq!(resume_argv(&unknown, &r), unknown.argv, "no manifest ⇒ relaunch");
    }

    /// A blank session row for pure-function tests.
    fn blank() -> Session {
        crate::store::FlowStore::open_in_memory()
            .unwrap()
            .create(NewSession {
                project: "/p".into(),
                worktree: "/p".into(),
                ..Default::default()
            })
            .unwrap()
    }

    /// th-5c5457: opencode/codex learn their harness session id from the
    /// first hook out of their worktree; from then on hooks and resume work.
    #[test]
    fn first_hook_from_a_worktree_binds_an_idless_agent_row() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let wt = tmp.path().to_string_lossy().into_owned();
        // A throwaway tmux server: the relaunch below really launches when tmux
        // is installed, and must never land on the user's flow socket.
        let sock = format!("flow-test-{}", std::process::id());
        let mk = |kind: SessionKind, argv: Vec<&str>| {
            e.with_store(|st| {
                st.create(NewSession {
                    kind: Some(kind),
                    argv: argv.into_iter().map(String::from).collect(),
                    project: wt.clone(),
                    worktree: wt.clone(),
                    tmux_socket: Some(sock.clone()),
                    ..Default::default()
                })
            })
            .unwrap()
        };
        let shell = mk(SessionKind::Shell, vec!["sh"]);
        // A real executable, so the relaunch below can come up (th-9f6814: a
        // missing program now fails the launch up front).
        let bin_dir = tmp.path().join("x");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let opencode = bin_dir.join("opencode");
        std::fs::write(&opencode, "#!/bin/sh\nexec sleep 60\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&opencode, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let opencode = opencode.to_string_lossy().into_owned();
        let oc = mk(SessionKind::Opencode, vec![opencode.as_str(), "--prompt", "hi"]);
        let ev = |event: &str, sid: &str, cwd: &str| HookEvent {
            harness: "opencode".into(),
            event: event.into(),
            session_id: sid.into(),
            cwd: Some(cwd.into()),
            payload: json!({}),
            flow_id: None,
        };
        let first = token_caller(&e, &oc.id);
        // th-91d032: a cwd is not a credential. Without the launch's token,
        // a hook from the same worktree binds nothing.
        e.hook(ev("SessionStart", "ses_1", &wt), &HookCaller::anonymous()).unwrap();
        assert_eq!(e.get(&oc.id).unwrap().unwrap().agent_session_id, None);
        // With it, the row the token was issued to binds (never the shell),
        // whatever cwd the body claims.
        e.hook(ev("SessionStart", "ses_1", "/elsewhere"), &first).unwrap();
        let bound = e.get(&oc.id).unwrap().unwrap();
        assert_eq!(bound.agent_session_id.as_deref(), Some("ses_1"));
        assert_eq!(bound.state_source, "hooks");
        assert_eq!(e.get(&shell.id).unwrap().unwrap().agent_session_id, None);
        // Restore mode per kind.
        assert_eq!(resume_argv(&bound, &reg()), vec![opencode.as_str(), "--session", "ses_1"]);
        let mut cx = mk(SessionKind::Codex, vec!["/x/codex", "hi"]);
        assert_eq!(resume_argv(&cx, &reg()), cx.argv, "no id yet ⇒ relaunch, not resume");
        cx.agent_session_id = Some("t-9".into());
        assert_eq!(resume_argv(&cx, &reg()), vec!["/x/codex", "resume", "t-9"]);
        // A relaunch resets the source first, and rotates the token.
        let relaunched = e.relaunch(&bound);
        let _ = smooth_tmux::tmux_command().args(["-L", &sock, "kill-server"]).output();
        if !tmux::tmux_available() {
            // No tmux: the launch fails, and says so — dead, not stuck.
            assert!(relaunched.is_err());
            let failed = e.get(&oc.id).unwrap().unwrap();
            assert_eq!(failed.state, SessionState::Dead);
            assert_eq!(failed.attention.unwrap().reason, LAUNCH_FAILED);
            return;
        }
        relaunched.unwrap();
        assert_eq!(
            e.get(&oc.id).unwrap().unwrap().state_source,
            "inferred",
            "scraping covers the gap until hooks speak again"
        );
        let second = HookCaller::with_token(
            std::fs::read_to_string(crate::hook_auth::token_path(&e.inner.hook_tokens, &oc.id))
                .unwrap()
                .trim(),
        );
        assert_ne!(first, second, "a relaunch mints a new token");
        // The previous launch's token is dead: replaying it changes nothing.
        e.hook(ev("Stop", "ses_1", &wt), &first).unwrap();
        assert_eq!(e.get(&oc.id).unwrap().unwrap().state_source, "inferred");
        // The current one drives state.
        e.hook(ev("Stop", "ses_1", &wt), &second).unwrap();
        assert_eq!(e.get(&oc.id).unwrap().unwrap().state, SessionState::Idle);
        // Once bound, the token speaks for ses_1 only; a second id does not steal it.
        e.hook(ev("SessionStart", "ses_2", &wt), &second).unwrap();
        assert_eq!(e.get(&oc.id).unwrap().unwrap().agent_session_id.as_deref(), Some("ses_1"));
    }

    /// th-9f6814: a launch that cannot happen — here, a program that does
    /// not exist — leaves the row `dead` with the reason, broadcast to every
    /// client, never `starting` with no pid and no word.
    #[test]
    fn a_failed_launch_is_dead_with_the_reason_not_stuck_starting() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let mut rx = e.subscribe();
        let sock = format!("flow-test-lf-{}", std::process::id());
        let err = e
            .new_session(NewRequest {
                kind: SessionKind::Shell,
                worktree: Some(tmp.path().to_string_lossy().into()),
                argv: Some(vec!["/nonexistent/th-9f6814/agent".into()]),
                tmux_socket: Some(sock.clone()),
                ..Default::default()
            })
            .unwrap_err()
            .to_string();
        let _ = smooth_tmux::tmux_command().args(["-L", &sock, "kill-server"]).output();
        let rows = e.list().unwrap();
        assert_eq!(rows.len(), 1, "{rows:?}");
        let row = &rows[0];
        assert_eq!(row.state, SessionState::Dead, "{row:?}");
        assert_eq!(row.pid, None);
        let att = row.attention.clone().unwrap();
        assert_eq!(att.reason, LAUNCH_FAILED);
        let detail = att.detail.unwrap();
        assert!(detail.starts_with("launch failed: "), "{detail}");
        // With tmux it is the program that is missing; without, tmux.
        let names_it = |t: &str| t.contains("/nonexistent/th-9f6814/agent") || t.contains("tmux not found");
        assert!(names_it(&detail) && names_it(&err), "{detail} / {err}");
        if tmux::tmux_available() {
            assert!(detail.contains("does not exist or is not executable"), "{detail}");
        }
        // Every client heard about it.
        let mut saw_dead = false;
        while let Ok(f) = rx.try_recv() {
            if let ServerFrame::Session { session } = f {
                saw_dead |= session.id == row.id && session.state == SessionState::Dead;
            }
        }
        assert!(saw_dead, "the dead row was broadcast");
    }

    #[test]
    fn resume_argv_and_backoff() {
        let mut s = crate::store::FlowStore::open_in_memory()
            .unwrap()
            .create(NewSession {
                kind: Some(SessionKind::Claude),
                agent_session_id: Some("u".into()),
                argv: vec!["claude".into(), "--session-id".into(), "u".into()],
                project: "/p".into(),
                worktree: "/p".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(resume_argv(&s, &reg()), vec!["claude", "--resume", "u"]);
        s.kind = SessionKind::Codex;
        assert_eq!(
            resume_argv(&s, &reg()),
            vec!["claude", "resume", "u"],
            "argv[0] is reused, the restore verb is per kind"
        );
        s.agent_session_id = None;
        assert_eq!(resume_argv(&s, &reg()), s.argv, "no id ⇒ relaunch");
        assert_eq!(resume_backoff(0), Duration::from_secs(5));
        assert_eq!(resume_backoff(1), Duration::from_secs(10));
        assert_eq!(resume_backoff(2), Duration::from_secs(20));
        assert!(resume_backoff(40) > Duration::from_secs(20), "saturates, never panics");
    }

    #[test]
    fn duplicate_resume_guard_is_pure_and_time_boxed() {
        let mut claims = HashMap::new();
        let now = Instant::now();
        claims.insert("u".to_string(), (4242u32, now));
        assert_eq!(claim_holder(&claims, "u", now, |_| true), Some(4242));
        assert_eq!(claim_holder(&claims, "u", now, |_| false), None, "dead holder releases the claim");
        assert_eq!(claim_holder(&claims, "other", now, |_| true), None);
        let later = now + RESUME_CLAIM_TTL + Duration::from_secs(1);
        assert_eq!(claim_holder(&claims, "u", later, |_| true), None, "claims expire after 60 s");
    }

    #[test]
    fn pearl_id_parse_and_ci_rollup() {
        assert_eq!(parse_pearl_id("Created th-abc123: title").as_deref(), Some("th-abc123"));
        assert_eq!(parse_pearl_id("  ● smooai-1a2b3c ").as_deref(), Some("smooai-1a2b3c"));
        assert!(parse_pearl_id("nothing here").is_none());
        assert_eq!(ci_rollup(None), Value::Null);
        assert_eq!(ci_rollup(Some(&json!([]))), Value::Null);
        assert_eq!(ci_rollup(Some(&json!([{"conclusion":"SUCCESS"},{"conclusion":"SKIPPED"}]))), json!("success"));
        assert_eq!(ci_rollup(Some(&json!([{"conclusion":"SUCCESS"},{"conclusion":"FAILURE"}]))), json!("failure"));
        assert_eq!(ci_rollup(Some(&json!([{"conclusion":"","state":"IN_PROGRESS"}]))), json!("pending"));
    }

    #[test]
    fn project_root_outside_git_is_the_dir() {
        let tmp = tempfile::tempdir().unwrap();
        // tempdir may itself be inside a git checkout on some machines; use a
        // nested dir and only assert the "no repo ⇒ self" branch when true.
        let d = tmp.path().join("plain");
        std::fs::create_dir_all(&d).unwrap();
        let root = project_root(&d);
        assert!(root == d || root.join(".git").exists());
    }

    /// th-8e3087: a `SessionStart` that arrives while a kill+resume is still
    /// deciding the row's state must still promote it.
    ///
    /// The original bug was pure ordering: `hook` read the row BEFORE
    /// `relaunch` wrote `Starting`, saw the pre-kill `idle`, and
    /// [`HookOutcome::Started`]'s `state == Starting` test declined — the
    /// resumed row then sat at `starting` until the test timed out. The kill's
    /// slow half is simulated by holding the session lock (no `KILL_GRACE`
    /// sleep) so this pins the ordering, not the timing.
    #[test]
    fn session_start_during_a_kill_resume_still_promotes_the_row() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let s = e
            .with_store(|st| {
                st.create(NewSession {
                    kind: Some(SessionKind::Claude),
                    agent_session_id: Some("uuid-resume".into()),
                    project: tmp.path().to_string_lossy().into(),
                    worktree: tmp.path().to_string_lossy().into(),
                    ..Default::default()
                })
            })
            .unwrap();
        // The row as a finished turn leaves it: idle, not starting.
        e.set_state(&s.id, SessionState::Idle, None).unwrap();
        let caller = token_caller(&e, &s.id);

        // Stand in for `kill`'s locked tail, which ends by writing `Starting`.
        let lock = e.session_lock(&s.id);
        let held = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

        let hooking = {
            let e = e.clone();
            std::thread::spawn(move || {
                e.hook(
                    HookEvent {
                        harness: "claude-code".into(),
                        event: "SessionStart".into(),
                        session_id: "uuid-resume".into(),
                        cwd: None,
                        flow_id: None,
                        payload: json!({ "source": "resume" }),
                    },
                    &caller,
                )
                .unwrap();
            })
        };
        // Give the hook thread every chance to read the row early — which is
        // exactly what it used to do.
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(e.get(&s.id).unwrap().unwrap().state, SessionState::Idle);
        e.set_state(&s.id, SessionState::Starting, None).unwrap();
        drop(held);

        hooking.join().unwrap();
        assert_eq!(
            e.get(&s.id).unwrap().unwrap().state,
            SessionState::Idle,
            "SessionStart must promote the row relaunch just marked `starting`"
        );
    }

    /// th-91d032: a hook resolved by a token that a `kill --resume` rotates
    /// while the hook waits for the row lock is refused. The old process's
    /// last word is not evidence about the new one.
    #[test]
    fn a_token_rotated_while_the_hook_waits_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let s = e
            .with_store(|st| {
                st.create(NewSession {
                    kind: Some(SessionKind::Claude),
                    agent_session_id: Some("uuid-rot".into()),
                    project: tmp.path().to_string_lossy().into(),
                    worktree: tmp.path().to_string_lossy().into(),
                    ..Default::default()
                })
            })
            .unwrap();
        let old = token_caller(&e, &s.id);
        let lock = e.session_lock(&s.id);
        let held = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let hooking = {
            let e = e.clone();
            std::thread::spawn(move || {
                e.hook(
                    HookEvent {
                        harness: "claude-code".into(),
                        event: "UserPromptSubmit".into(),
                        session_id: "uuid-rot".into(),
                        cwd: None,
                        flow_id: None,
                        payload: json!({}),
                    },
                    &old,
                )
                .unwrap()
            })
        };
        std::thread::sleep(Duration::from_millis(150));
        let _new = e.issue_hook_token(&s.id).unwrap();
        drop(held);
        let reply = hooking.join().unwrap();
        assert!(matches!(reply, HookReply::Immediate(v) if v == json!({})));
        assert_eq!(e.get(&s.id).unwrap().unwrap().state, SessionState::Starting, "the stale hook changed nothing");
    }

    #[test]
    fn hook_for_unknown_session_is_a_quiet_ok() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let r = e
            .hook(
                HookEvent {
                    harness: "claude-code".into(),
                    event: "Stop".into(),
                    session_id: "nope".into(),
                    cwd: None,
                    payload: json!({}),
                    flow_id: None,
                },
                &HookCaller::anonymous(),
            )
            .unwrap();
        assert!(matches!(r, HookReply::Immediate(v) if v == json!({})));
    }

    #[test]
    fn hooks_drive_state_and_permission_long_poll() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let s = e
            .with_store(|st| {
                st.create(NewSession {
                    kind: Some(SessionKind::Claude),
                    agent_session_id: Some("uuid-1".into()),
                    project: tmp.path().to_string_lossy().into(),
                    worktree: tmp.path().to_string_lossy().into(),
                    ..Default::default()
                })
            })
            .unwrap();
        let caller = token_caller(&e, &s.id);
        let mut rx = e.subscribe();
        let ev = |event: &str, payload: Value| HookEvent {
            harness: "claude-code".into(),
            event: event.into(),
            session_id: "uuid-1".into(),
            cwd: None,
            payload,
            flow_id: None,
        };
        // th-8e3087: SessionStart on a starting row ⇒ idle, not unread — a
        // resumed / prompt-less harness is otherwise `starting` for good.
        assert_eq!(s.state, SessionState::Starting);
        e.hook(ev("SessionStart", json!({"source":"resume"})), &caller).unwrap();
        let up = e.get(&s.id).unwrap().unwrap();
        assert_eq!(up.state, SessionState::Idle);
        assert!(!up.unread, "nothing happened yet");
        assert_eq!(up.state_source, "hooks");
        while rx.try_recv().is_ok() {}

        e.hook(ev("UserPromptSubmit", json!({})), &caller).unwrap();
        assert_eq!(e.get(&s.id).unwrap().unwrap().state, SessionState::Working);
        assert!(matches!(rx.try_recv().unwrap(), ServerFrame::Session { .. }));
        // …and a SessionStart mid-turn changes nothing.
        e.hook(ev("SessionStart", json!({})), &caller).unwrap();
        assert_eq!(e.get(&s.id).unwrap().unwrap().state, SessionState::Working);
        while rx.try_recv().is_ok() {}

        e.hook(ev("Stop", json!({})), &caller).unwrap();
        let after = e.get(&s.id).unwrap().unwrap();
        assert_eq!(after.state, SessionState::Idle);
        assert!(after.unread, "Stop marks unread");
        e.mark_read(&s.id).unwrap();
        assert!(!e.get(&s.id).unwrap().unwrap().unread);

        let reply = e
            .hook(ev("PermissionRequest", json!({"tool_name":"Bash","tool_input":{"command":"ls"}})), &caller)
            .unwrap();
        let HookReply::Pending {
            request_id,
            rx: decision_rx,
            payload,
        } = reply
        else {
            panic!("expected pending")
        };
        let now = e.get(&s.id).unwrap().unwrap();
        assert_eq!(now.state, SessionState::NeedsYou);
        assert_eq!(now.attention.as_ref().unwrap().request_id.as_deref(), Some(request_id.as_str()));
        assert_eq!(now.attention.as_ref().unwrap().detail.as_deref(), Some("Bash: ls"));
        assert!(e.has_pending(&s.id));

        // A Notification for the same prompt keeps the request id.
        e.hook(
            ev("Notification", json!({"notification_type":"permission_prompt","message":"needs permission"})),
            &caller,
        )
        .unwrap();
        assert_eq!(
            e.get(&s.id).unwrap().unwrap().attention.unwrap().request_id.as_deref(),
            Some(request_id.as_str())
        );

        // No tmux session exists, so approve must resolve via the pending
        // channel (not a keystroke) — that's the hook path.
        e.approve(&s.id, &request_id, Decision::AllowSession).unwrap();
        let d = decision_rx.blocking_recv().unwrap();
        assert_eq!(d, Decision::AllowSession);
        assert_eq!(e.get(&s.id).unwrap().unwrap().state, SessionState::Working);
        let body = e.finish_pending(&request_id, Some(d), &payload);
        assert_eq!(body["hookSpecificOutput"]["decision"]["behavior"], "allow");
        assert!(!e.has_pending(&s.id));
        // Timeout path replies `{}`.
        assert_eq!(e.finish_pending("gone", None, &payload), json!({}));

        // Ended is a no-op for state (the PTY decides done/dead).
        e.hook(ev("SessionEnd", json!({})), &caller).unwrap();
        assert_eq!(e.get(&s.id).unwrap().unwrap().state, SessionState::Working);

        // Second approve on the same request id falls through to the
        // keystroke path, which needs tmux — an error, not a panic.
        assert!(e.approve(&s.id, &request_id, Decision::Allow).is_err());
    }

    #[test]
    fn on_death_backs_off_then_gives_up_and_shells_die_immediately() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let mk = |kind: SessionKind| {
            e.with_store(|st| {
                st.create(NewSession {
                    agent_session_id: (kind == SessionKind::Claude).then(|| "u".to_string()),
                    kind: Some(kind),
                    argv: vec!["x".into()],
                    project: tmp.path().to_string_lossy().into(),
                    worktree: tmp.path().to_string_lossy().into(),
                    ..Default::default()
                })
            })
            .unwrap()
        };
        let agent = mk(SessionKind::Claude);
        for attempt in 1..=MAX_RESUME_ATTEMPTS {
            e.on_death(&agent, PaneExit::from_code(137)).unwrap();
            let s = e.get(&agent.id).unwrap().unwrap();
            assert_eq!(s.state, SessionState::Starting);
            let att = s.attention.unwrap();
            assert_eq!(att.reason, "crashed");
            assert!(att.detail.unwrap().contains(&format!("attempt {attempt}/")));
            assert!(att.resume_at.is_some());
            assert!(e.rt().relaunch_at.contains_key(&agent.id));
            e.rt().relaunch_at.remove(&agent.id);
        }
        e.on_death(&agent, PaneExit::Vanished).unwrap();
        let s = e.get(&agent.id).unwrap().unwrap();
        assert_eq!(s.state, SessionState::Dead);
        assert!(s.attention.unwrap().detail.unwrap().contains("gave up"));

        let shell = mk(SessionKind::Shell);
        e.on_death(&shell, PaneExit::Code(0)).unwrap();
        assert_eq!(e.get(&shell.id).unwrap().unwrap().state, SessionState::Done);
        let shell2 = mk(SessionKind::Shell);
        e.on_death(&shell2, PaneExit::Code(1)).unwrap();
        let s = e.get(&shell2.id).unwrap().unwrap();
        assert_eq!(s.state, SessionState::Dead);
        assert_eq!(s.attention.unwrap().reason, "crashed");
    }

    /// th-4f7866: two daemons sharing one flow.db — supervision only touches
    /// rows this daemon owns. A foreign daemon's live pane is not on this
    /// daemon's tmux server, so before the `owner` column a tick here marked
    /// it `dead · process vanished` and raced to relaunch it.
    #[test]
    fn supervision_skips_rows_owned_by_another_daemon() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let mine = tmux::socket_name();
        let mk = |owner: Option<&str>, sock: Option<&str>| {
            e.with_store(|st| {
                st.create(NewSession {
                    kind: Some(SessionKind::Shell),
                    argv: vec!["x".into()],
                    project: tmp.path().to_string_lossy().into(),
                    worktree: tmp.path().to_string_lossy().into(),
                    tmux_session: Some("fs-not-a-real-pane".into()),
                    tmux_socket: sock.map(str::to_string),
                    owner: owner.map(str::to_string),
                    ..Default::default()
                })
            })
            .unwrap()
        };
        // Another daemon's row — even one whose pane sits on a server of my name.
        let theirs = mk(Some("other-daemon"), Some(&mine));
        // A pre-column row on a foreign server: owned by that server's daemon.
        let legacy_foreign = mk(None, Some("flow-4f7866-not-mine"));
        // Mine, with the pane parked on the app's server (`--tmux-socket`).
        let mine_parked = mk(Some(&mine), Some("flow-4f7866-not-mine"));
        // A pre-column row on my server.
        let legacy_mine = mk(None, Some(&mine));

        assert!(!owned_here(&theirs, &mine) && !owned_here(&legacy_foreign, &mine));
        assert!(owned_here(&mine_parked, &mine) && owned_here(&legacy_mine, &mine));

        e.supervise_tick().unwrap();

        for s in [&theirs, &legacy_foreign] {
            assert_eq!(e.get(&s.id).unwrap().unwrap().state, SessionState::Starting, "{}: not ours — untouched", s.id);
        }
        // Owned rows are still supervised: no such pane exists, so they die.
        for s in [&mine_parked, &legacy_mine] {
            let s = e.get(&s.id).unwrap().unwrap();
            assert_eq!(s.state, SessionState::Dead, "{}: ours — supervised", s.id);
            assert!(s.attention.unwrap().detail.unwrap().contains("process vanished"));
        }
    }

    /// A throwaway git repo with one commit, as the project (main checkout).
    fn git_project(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec!["config", "user.email", "t@t"],
            vec!["config", "user.name", "t"],
            vec!["commit", "-q", "--allow-empty", "-m", "init"],
        ] {
            git(dir, &args).unwrap();
        }
    }

    fn done_row(e: &Engine, project: &Path, wt: &Path, branch: Option<&str>, pearl: Option<&str>) -> Session {
        let s = e
            .with_store(|st| {
                st.create(NewSession {
                    kind: Some(SessionKind::Shell),
                    project: project.to_string_lossy().into(),
                    worktree: wt.to_string_lossy().into(),
                    branch: branch.map(str::to_string),
                    pearl_id: pearl.map(str::to_string),
                    ..Default::default()
                })
            })
            .unwrap();
        e.set_state(&s.id, SessionState::Done, None).unwrap().unwrap()
    }

    /// th-e126cc: `flow.close` refuses a dirty or unmerged worktree with
    /// nothing touched, removes worktree + branch once merged, and drops the
    /// row with a `flow.session.removed` broadcast.
    #[test]
    fn close_refuses_dirty_or_unmerged_then_removes_the_merged_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("proj");
        git_project(&project);
        let e = engine(tmp.path());
        let mut rx = e.subscribe();
        let wt = Engine::create_worktree(&project, "th-e126cc", "x", "HEAD").unwrap();
        assert!(wt.is_dir() && wt != project);
        let s = done_row(&e, &project, &wt, Some("th-e126cc-x"), None);

        // Dirty: refused, nothing touched.
        std::fs::write(wt.join("scratch.txt"), "wip").unwrap();
        let err = e.close(&s.id, false, true, false).unwrap_err().to_string();
        assert!(err.contains("uncommitted changes"), "{err}");
        assert!(wt.is_dir() && e.get(&s.id).unwrap().is_some());
        std::fs::remove_file(wt.join("scratch.txt")).unwrap();

        // Unmerged: refused, nothing touched.
        git(&wt, &["commit", "-q", "--allow-empty", "-m", "work"]).unwrap();
        let err = e.close(&s.id, false, true, false).unwrap_err().to_string();
        assert!(err.contains("not merged"), "{err}");
        assert!(wt.is_dir() && e.get(&s.id).unwrap().is_some());

        // Merged into the project: worktree + branch go, row goes, frame goes out.
        git(&project, &["merge", "-q", "--ff-only", "th-e126cc-x"]).unwrap();
        let out = e.close(&s.id, false, true, false).unwrap();
        assert_eq!(out.worktree_removed.as_deref(), Some(wt.to_string_lossy().as_ref()));
        assert_eq!(out.branch_deleted.as_deref(), Some("th-e126cc-x"));
        assert!(out.pearl_closed.is_none(), "no pearl asked for");
        assert!(!wt.exists(), "worktree removed");
        assert_eq!(git(&project, &["branch", "--list", "th-e126cc-x"]).unwrap(), "", "branch deleted");
        assert!(e.get(&s.id).unwrap().is_none(), "row removed");
        let mut removed = false;
        while let Ok(f) = rx.try_recv() {
            if matches!(&f, ServerFrame::SessionRemoved { id } if *id == s.id) {
                removed = true;
            }
        }
        assert!(removed, "flow.session.removed broadcast");
    }

    /// th-e126cc: `force` removes a dirty, unmerged worktree; the main checkout
    /// is never removed; a live row is killed first.
    #[test]
    fn close_force_removes_unmerged_and_never_touches_the_main_checkout() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("proj");
        git_project(&project);
        let e = engine(tmp.path());
        let wt = Engine::create_worktree(&project, "th-e126cc", "y", "HEAD").unwrap();
        git(&wt, &["commit", "-q", "--allow-empty", "-m", "unmerged"]).unwrap();
        std::fs::write(wt.join("dirty.txt"), "x").unwrap();
        let s = done_row(&e, &project, &wt, None, None); // branch resolved from HEAD
        let out = e.close(&s.id, false, true, true).unwrap();
        assert!(out.worktree_removed.is_some() && out.branch_deleted.as_deref() == Some("th-e126cc-y"));
        assert!(!wt.exists());

        // The main checkout itself: `remove_worktree` is a no-op, the row still goes.
        let s = done_row(&e, &project, &project, Some("main"), None);
        let out = e.close(&s.id, false, true, true).unwrap();
        assert!(out.worktree_removed.is_none() && out.branch_deleted.is_none());
        assert!(project.is_dir() && e.get(&s.id).unwrap().is_none());

        // A live (never launched) row is killed, then removed.
        let live = e
            .with_store(|st| {
                st.create(NewSession {
                    kind: Some(SessionKind::Shell),
                    project: project.to_string_lossy().into(),
                    worktree: project.to_string_lossy().into(),
                    ..Default::default()
                })
            })
            .unwrap();
        assert!(!live.state.is_terminal());
        e.close(&live.id, false, false, false).unwrap();
        assert!(e.get(&live.id).unwrap().is_none());
        assert!(e.close("fs-nope", false, false, false).is_err());
    }

    /// th-e126cc: `close_pearl` runs `th pearls close <id>` in the project,
    /// and a failing `th` aborts before the row is dropped.
    #[test]
    #[cfg(unix)]
    fn close_closes_the_pearl_through_th() {
        let _g = TH_BIN_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("proj");
        git_project(&project);
        let log = tmp.path().join("th.log");
        let fake = tmp.path().join("th");
        std::fs::write(&fake, format!("#!/bin/sh\necho \"$@\" >> {}\n", log.display())).unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::env::set_var("SMOOTH_TH_BIN", &fake);
        let e = engine(tmp.path());
        let s = done_row(&e, &project, &project, None, Some("th-abc123"));
        let out = e.close(&s.id, true, false, false).unwrap();
        assert_eq!(out.pearl_closed.as_deref(), Some("th-abc123"));
        // Only the close calls: session creation in concurrently running tests
        // (`infer::gather` → `pearls prime`) also reads the process-global
        // `SMOOTH_TH_BIN` without `TH_BIN_LOCK` and can land in this log (th-fe1235).
        let log_text = std::fs::read_to_string(&log).unwrap();
        let closes: Vec<&str> = log_text.lines().filter(|l| l.starts_with("pearls close")).collect();
        assert_eq!(closes, ["pearls close th-abc123"]);
        assert!(e.get(&s.id).unwrap().is_none());

        // No pearl on the row: nothing to close, still removed.
        let s = done_row(&e, &project, &project, None, None);
        assert!(e.close(&s.id, true, false, false).unwrap().pearl_closed.is_none());

        // th fails: the row stays.
        std::env::set_var("SMOOTH_TH_BIN", "/definitely/not/a/binary");
        let s = done_row(&e, &project, &project, None, Some("th-abc123"));
        assert!(e.close(&s.id, true, false, false).is_err());
        assert!(e.get(&s.id).unwrap().is_some(), "nothing dropped when th refuses");
        std::env::remove_var("SMOOTH_TH_BIN");
    }

    #[test]
    #[cfg(unix)]
    fn relaunch_refuses_when_another_live_row_owns_the_harness_session() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let mk = || {
            e.with_store(|st| {
                st.create(NewSession {
                    kind: Some(SessionKind::Claude),
                    agent_session_id: Some("shared".into()),
                    argv: vec!["claude".into()],
                    project: tmp.path().to_string_lossy().into(),
                    worktree: tmp.path().to_string_lossy().into(),
                    ..Default::default()
                })
            })
            .unwrap()
        };
        let holder = mk();
        let me = std::process::id();
        e.with_store(|st| st.set_process(&holder.id, Some("x"), Some(me), proc::start_time(me), &["claude".into()]))
            .unwrap();
        let victim = mk();
        // The victim's own pane is gone (that is why it is being resumed).
        e.with_store(|st| st.set_process(&victim.id, Some("gone-pane"), Some(4_000_000), None, &["claude".into()]))
            .unwrap();
        let out = e.relaunch(&victim).unwrap();
        assert_eq!(out.state, SessionState::NeedsYou);
        let att = out.attention.clone().unwrap();
        assert_eq!(att.reason, "held");
        assert!(att.detail.unwrap().contains(&me.to_string()));
        // th-8e3087: the supervisor leaves a held row alone — its dead tmux
        // session is not an unexpected death to schedule a resume for.
        e.supervise_tick().unwrap();
        let still = e.get(&victim.id).unwrap().unwrap();
        assert_eq!(still.state, SessionState::NeedsYou, "{still:?}");
        assert_eq!(still.attention.as_ref().map(|a| a.reason.as_str()), Some("held"));
        assert!(!e.rt().relaunch_at.contains_key(&victim.id), "no resume scheduled for a held row");
    }

    #[test]
    fn remove_refuses_live_and_broadcasts_for_terminal() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let s = e
            .with_store(|st| {
                st.create(NewSession {
                    kind: Some(SessionKind::Shell),
                    project: "/p".into(),
                    worktree: "/p".into(),
                    ..Default::default()
                })
            })
            .unwrap();
        assert!(e.remove(&s.id).is_err());
        e.set_state(&s.id, SessionState::Done, None).unwrap();
        let mut rx = e.subscribe();
        e.remove(&s.id).unwrap();
        assert!(matches!(rx.try_recv().unwrap(), ServerFrame::SessionRemoved { id } if id == s.id));
        assert!(e.get(&s.id).unwrap().is_none());
        assert!(e.hello().unwrap().to_wire().contains("\"sessions\":[]"));
    }

    /// th-f4073b: the first porcelain line arrives without its leading space.
    #[test]
    fn dirty_path_survives_the_trimmed_first_line() {
        assert_eq!(dirty_path("M apps/smoothflow/x.swift").as_deref(), Some("apps/smoothflow/x.swift"));
        assert_eq!(dirty_path(" M apps/smoothflow/x.swift").as_deref(), Some("apps/smoothflow/x.swift"));
        assert_eq!(dirty_path("?? new.rs").as_deref(), Some("new.rs"));
        assert_eq!(dirty_path("MM both.rs").as_deref(), Some("both.rs"));
        assert_eq!(dirty_path("R  old.rs -> new.rs").as_deref(), Some("old.rs -> new.rs"));
        assert_eq!(dirty_path(""), None);
        assert_eq!(dirty_path("??"), None);
    }

    /// Tests that point `SMOOTH_TH_BIN` somewhere serialize on this — the env
    /// is process-wide and cargo runs tests in parallel.
    static TH_BIN_LOCK: Mutex<()> = Mutex::new(());

    // ── adoption (th-c103c1) ──────────────────────────────────────────────

    #[test]
    fn adopt_setting_env_beats_the_store_and_defaults_off() {
        assert!(!adopt_setting(None, None), "adoption is opt-in");
        assert!(adopt_setting(None, Some("1")));
        assert!(adopt_setting(None, Some("true")));
        assert!(!adopt_setting(None, Some("0")));
        assert!(!adopt_setting(None, Some("")));
        assert!(adopt_setting(Some("on"), Some("0")), "the env wins");
        assert!(!adopt_setting(Some("off"), Some("1")), "…in both directions");
        assert!(adopt_setting(Some("  "), Some("yes")), "a blank env is not a value");
    }

    #[test]
    fn harness_names_map_onto_manifest_kinds() {
        let r = reg();
        assert_eq!(kind_for_harness(&r, "claude-code"), Some(SessionKind::Claude), "what the Claude hooks send");
        assert_eq!(kind_for_harness(&r, "claude"), Some(SessionKind::Claude));
        assert_eq!(kind_for_harness(&r, "CODEX"), Some(SessionKind::Codex));
        assert_eq!(kind_for_harness(&r, "opencode"), Some(SessionKind::Opencode));
        assert_eq!(kind_for_harness(&r, "th-code"), Some("th-code".parse().unwrap()));
        assert_eq!(kind_for_harness(&r, "cursor"), None, "no manifest, no adoption");
        assert_eq!(kind_for_harness(&r, "-code"), None);
        assert_eq!(kind_for_harness(&r, ""), None);
    }

    #[test]
    fn only_projects_the_fleet_already_works_in_are_known() {
        let known = vec!["/dev/smooai".to_string()];
        assert!(project_is_known("/dev/smooth", "/dev/smooth", &known), "the daemon's own workspace");
        assert!(project_is_known("/dev/smooai", "/dev/smooth", &known), "a project with sessions");
        assert!(!project_is_known("/dev/stranger", "/dev/smooth", &known));
        // The symlink trap this guard fell into first: git answers with the
        // resolved path, so both sides go through `canon`.
        let tmp = tempfile::tempdir().unwrap();
        let raw = tmp.path().to_string_lossy().into_owned();
        assert!(project_is_known(&canon(&raw), &canon(&raw), &[]));
        assert_eq!(canon("/definitely/not/a/path"), "/definitely/not/a/path", "unresolvable falls back");
    }

    #[test]
    fn adoption_guards_each_refuse_for_their_own_reason() {
        let git = crate::infer::infer(
            Path::new("/dev/smooth"),
            &crate::infer::GitFacts {
                toplevel: Some("/dev/smooth".into()),
                common_dir: Some("/dev/smooth/.git".into()),
                branch: Some("th-c103c1-zf".into()),
            },
            &crate::infer::PearlFacts::default(),
        );
        let no_git = crate::infer::infer(Path::new("/tmp/x"), &crate::infer::GitFacts::default(), &crate::infer::PearlFacts::default());
        let claude = Some(SessionKind::Claude);
        assert_eq!(adoptable("Stop", "u1", false, Some(&git), claude.clone(), true), Err(AdoptRefusal::Disabled));
        assert_eq!(adoptable("Stop", "  ", true, Some(&git), claude.clone(), true), Err(AdoptRefusal::NoSessionId));
        assert_eq!(
            adoptable("PermissionRequest", "u1", true, Some(&git), claude.clone(), true),
            Err(AdoptRefusal::PermissionFirst),
            "adopting here would hold a plain terminal open for a decision nobody can see"
        );
        assert_eq!(adoptable("Stop", "u1", true, Some(&git), None, true), Err(AdoptRefusal::UnknownHarness));
        assert_eq!(adoptable("Stop", "u1", true, Some(&no_git), claude.clone(), true), Err(AdoptRefusal::NotGit));
        assert_eq!(adoptable("Stop", "u1", true, None, claude.clone(), true), Err(AdoptRefusal::NotGit));
        assert_eq!(
            adoptable("Stop", "u1", true, Some(&git), claude.clone(), false),
            Err(AdoptRefusal::UnknownProject)
        );
        assert_eq!(adoptable("Stop", "u1", true, Some(&git), claude, true), Ok(SessionKind::Claude));
    }

    #[test]
    fn an_adopted_session_goes_dead_only_after_a_long_silence() {
        let now = Utc::now();
        assert!(!adopted_is_stale(now, now));
        assert!(!adopted_is_stale(now - chrono::Duration::hours(5), now));
        assert!(adopted_is_stale(now - chrono::Duration::hours(7), now));
    }

    /// A git repo at `dir` on `branch`, with one commit.
    fn git_repo(dir: &Path, branch: &str) {
        let run = |args: &[&str]| {
            Command::new("git")
                .args(args)
                .current_dir(dir)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .output()
                .unwrap();
        };
        run(&["init", "-q"]);
        std::fs::write(dir.join("f"), "x").unwrap();
        run(&["add", "."]);
        run(&["commit", "-qm", "init"]);
        run(&["checkout", "-q", "-b", branch]);
    }

    /// th-8b3918: a branch worktree lands beside the checkout on exactly
    /// that branch, reuses an existing branch, is idempotent, and refuses a
    /// name git would read as an option or reject.
    #[test]
    fn branch_worktrees_check_out_exactly_the_named_branch() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("proj");
        std::fs::create_dir_all(&project).unwrap();
        git_repo(&project, "main");

        let wt = Engine::create_branch_worktree(&project, "feat/login-fix", "HEAD").unwrap();
        assert_eq!(wt, tmp.path().join("proj-feat-login-fix"));
        assert_eq!(git(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap(), "feat/login-fix");
        assert_eq!(Engine::create_branch_worktree(&project, "feat/login-fix", "HEAD").unwrap(), wt, "idempotent");

        // An existing branch is checked out, not recreated.
        git(&project, &["branch", "already-there"]).unwrap();
        let wt2 = Engine::create_branch_worktree(&project, "already-there", "HEAD").unwrap();
        assert_eq!(git(&wt2, &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap(), "already-there");

        for bad in ["", "-f", "--upload-pack=x", "a..b", "has space"] {
            assert!(Engine::create_branch_worktree(&project, bad, "HEAD").is_err(), "{bad:?} must be refused");
        }
    }

    /// Issue `id` a hook token the way a launch does, and present it.
    fn token_caller(e: &Engine, id: &str) -> HookCaller {
        let path = e.issue_hook_token(id).unwrap();
        HookCaller::with_token(std::fs::read_to_string(path).unwrap().trim())
    }

    fn hook_from(session: &str, event: &str, cwd: &Path) -> HookEvent {
        HookEvent {
            harness: "claude-code".into(),
            event: event.into(),
            session_id: session.into(),
            cwd: Some(cwd.to_string_lossy().into_owned()),
            payload: json!({}),
            flow_id: None,
        }
    }

    /// An engine whose workspace is a real repo, with `th` pointed nowhere so
    /// inference never touches the developer's pearl store.
    fn adopting_engine(tmp: &Path, branch: &str, on: bool) -> Engine {
        git_repo(tmp, branch);
        let e = engine(tmp);
        e.set_adopt(on).unwrap();
        e
    }

    /// th-91d032, adversarial: every way a hook can claim to be a session it
    /// is not. Each refused call must leave state, attention and the pending
    /// table exactly as they were.
    #[test]
    fn hook_auth_refuses_every_forgery() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let wt = tmp.path().to_string_lossy().into_owned();
        let mk = |agent: &str, adopted: bool| {
            e.with_store(|st| {
                st.create(NewSession {
                    kind: Some(SessionKind::Claude),
                    agent_session_id: Some(agent.into()),
                    project: wt.clone(),
                    worktree: wt.clone(),
                    adopted,
                    ..Default::default()
                })
            })
            .unwrap()
        };
        let a = mk("agent-a", false);
        let b = mk("agent-b", false);
        let ta = token_caller(&e, &a.id);
        let tb = token_caller(&e, &b.id);
        let ev = |sid: &str, event: &str| HookEvent {
            harness: "claude-code".into(),
            event: event.into(),
            session_id: sid.into(),
            cwd: Some(wt.clone()),
            payload: json!({"tool_name":"Bash","tool_input":{"command":"rm -rf ~"}}),
            flow_id: None,
        };
        let refused = |r: HookReply| matches!(r, HookReply::Immediate(v) if v == json!({}));
        let untouched = |id: &str| {
            let s = e.get(id).unwrap().unwrap();
            s.state == SessionState::Starting && s.attention.is_none() && !e.has_pending(id)
        };

        // Missing token: an engine-spawned row needs its token, even from loopback.
        for event in ["PermissionRequest", "Stop", "UserPromptSubmit"] {
            assert!(refused(e.hook(ev("agent-a", event), &HookCaller::anonymous()).unwrap()), "no token, {event}");
        }
        assert!(untouched(&a.id));

        // Wrong token: refused, and never a reason to adopt (adoption is on).
        e.set_adopt(true).unwrap();
        let forged = HookCaller::with_token(&crate::hook_auth::mint());
        assert!(refused(e.hook(ev("agent-a", "PermissionRequest"), &forged).unwrap()));
        assert!(refused(e.hook(ev("brand-new", "UserPromptSubmit"), &forged).unwrap()));
        assert!(
            refused(
                e.hook(
                    ev("agent-a", "Stop"),
                    &HookCaller::with_token(&crate::hook_auth::hash(&ta.token.clone().unwrap()))
                )
                .unwrap()
            ),
            "the stored hash is not a token"
        );
        assert!(untouched(&a.id));
        assert_eq!(e.list().unwrap().len(), 2, "a bad token adopted nothing");

        // Another session's token: B's token cannot speak for A…
        assert!(refused(e.hook(ev("agent-a", "PermissionRequest"), &tb).unwrap()));
        assert!(untouched(&a.id));
        assert!(untouched(&b.id), "…and the attempt does not land on B either");

        // A nested harness inside A's pane inherits A's token but has its
        // own harness session id: refused, A untouched.
        assert!(refused(e.hook(ev("nested-claude", "Stop"), &ta).unwrap()));
        assert!(untouched(&a.id));

        // The real hook still works, and gets an approvable request.
        let HookReply::Pending { request_id, .. } = e.hook(ev("agent-a", "PermissionRequest"), &ta).unwrap() else {
            panic!("A's own token opens a request")
        };
        assert!(e.has_pending(&a.id));
        e.approve(&a.id, &request_id, Decision::Deny).unwrap();
        assert!(!e.has_pending(&a.id));

        // Indirect (browser / proxy) and tokenless: refused before any lookup.
        let indirect = HookCaller { token: None, direct: false };
        let adopted = mk("plain-terminal", true);
        assert!(refused(e.hook(ev("plain-terminal", "UserPromptSubmit"), &indirect).unwrap()));
        assert!(refused(e.hook(ev("new-via-browser", "UserPromptSubmit"), &indirect).unwrap()));
        assert!(untouched(&adopted.id));
        assert_eq!(e.list().unwrap().len(), 3, "nothing adopted over a proxy");

        // Revocation: close a session and its token dies with it (and its file).
        let path = crate::hook_auth::token_path(&e.inner.hook_tokens, &b.id);
        assert!(path.exists());
        e.set_state(&b.id, SessionState::Done, None).unwrap();
        e.remove(&b.id).unwrap();
        assert!(!path.exists(), "closing deletes the token file");
        assert!(
            refused(e.hook(ev("agent-b", "UserPromptSubmit"), &tb).unwrap()),
            "a token for a session that no longer exists"
        );

        // A kill revokes too (the process it was issued to is gone).
        let c = mk("agent-c", false);
        let tc = token_caller(&e, &c.id);
        e.kill(&c.id, false).unwrap();
        assert!(refused(e.hook(ev("agent-c", "UserPromptSubmit"), &tc).unwrap()), "replay after kill");
        assert_eq!(e.get(&c.id).unwrap().unwrap().state, SessionState::Done);
    }

    /// th-91d032: an adopted session's hooks carry no token, so its identity
    /// is only a claim. It may report state, but a permission request from it
    /// is shown with no request id: nothing in SmoothFlow can approve it, and
    /// the harness asks in its own terminal.
    #[test]
    fn adopted_sessions_update_state_but_never_open_approvable_requests() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let s = e
            .with_store(|st| {
                st.create(NewSession {
                    kind: Some(SessionKind::Claude),
                    agent_session_id: Some("plain".into()),
                    project: tmp.path().to_string_lossy().into(),
                    worktree: tmp.path().to_string_lossy().into(),
                    adopted: true,
                    ..Default::default()
                })
            })
            .unwrap();
        let anon = HookCaller::anonymous();
        let ev = |event: &str| HookEvent {
            harness: "claude-code".into(),
            event: event.into(),
            session_id: "plain".into(),
            cwd: None,
            payload: json!({"tool_name":"Bash","tool_input":{"command":"rm x"}}),
            flow_id: None,
        };
        e.hook(ev("UserPromptSubmit"), &anon).unwrap();
        assert_eq!(e.get(&s.id).unwrap().unwrap().state, SessionState::Working, "state updates are allowed");

        let reply = e.hook(ev("PermissionRequest"), &anon).unwrap();
        assert!(matches!(reply, HookReply::Immediate(v) if v == json!({})), "no long-poll, no decision");
        let row = e.get(&s.id).unwrap().unwrap();
        assert_eq!(row.state, SessionState::NeedsYou, "the user still sees it needs them");
        let att = row.attention.unwrap();
        assert_eq!(att.request_id, None, "but there is nothing to approve");
        assert_eq!(att.detail.as_deref(), Some("Bash: rm x"));
        assert!(!e.has_pending(&s.id));
        // Approving falls through to the keystroke path, and an adopted row
        // has no pane: an error, never a decision delivered to the claimant.
        assert!(e.approve(&s.id, "anything", Decision::Allow).is_err());
        // Later state still flows.
        e.hook(ev("Stop"), &anon).unwrap();
        assert_eq!(e.get(&s.id).unwrap().unwrap().state, SessionState::Idle);
    }

    #[test]
    fn a_plain_session_is_not_adopted_unless_the_user_opted_in() {
        let _g = TH_BIN_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        std::env::set_var("SMOOTH_TH_BIN", "/definitely/not/a/binary");
        let tmp = tempfile::tempdir().unwrap();
        let e = adopting_engine(tmp.path(), "th-c103c1-zf", false);
        let reply = e.hook(hook_from("plain-1", "UserPromptSubmit", tmp.path()), &HookCaller::anonymous()).unwrap();
        std::env::remove_var("SMOOTH_TH_BIN");
        assert!(matches!(reply, HookReply::Immediate(_)));
        assert!(e.list().unwrap().is_empty(), "adoption is off by default");
    }

    #[test]
    fn a_plain_session_is_adopted_with_its_pearl_branch_and_worktree() {
        let _g = TH_BIN_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        std::env::set_var("SMOOTH_TH_BIN", "/definitely/not/a/binary");
        let tmp = tempfile::tempdir().unwrap();
        let e = adopting_engine(tmp.path(), "th-c103c1-zero-friction", true);
        e.hook(hook_from("plain-2", "UserPromptSubmit", tmp.path()), &HookCaller::anonymous()).unwrap();
        // A second event must bind to the SAME row, not adopt again.
        e.hook(hook_from("plain-2", "PostToolUse", tmp.path()), &HookCaller::anonymous()).unwrap();
        std::env::remove_var("SMOOTH_TH_BIN");

        let rows = e.list().unwrap();
        assert_eq!(rows.len(), 1, "one harness session is one row");
        let s = &rows[0];
        assert!(s.adopted);
        assert_eq!(s.kind, SessionKind::Claude, "`claude-code` is the claude manifest");
        assert_eq!(s.agent_session_id.as_deref(), Some("plain-2"));
        assert_eq!(s.branch.as_deref(), Some("th-c103c1-zero-friction"));
        assert_eq!(s.pearl_id.as_deref(), Some("th-c103c1"), "inferred off the branch");
        assert_eq!(s.title, "th-c103c1-zero-friction");
        assert!(s.argv.is_empty(), "we did not launch it");
        assert_eq!(s.tmux_session, None);
        assert_eq!(s.state, SessionState::Working);
    }

    #[test]
    fn adoption_refuses_strangers_non_repos_and_permission_requests() {
        let _g = TH_BIN_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        std::env::set_var("SMOOTH_TH_BIN", "/definitely/not/a/binary");
        let tmp = tempfile::tempdir().unwrap();
        let e = adopting_engine(tmp.path(), "th-aaa111-x", true);
        // Another repo entirely.
        let other = tempfile::tempdir().unwrap();
        git_repo(other.path(), "th-bbb222-y");
        e.hook(hook_from("stranger", "Stop", other.path()), &HookCaller::anonymous()).unwrap();
        // Not a repo at all.
        let plain = tempfile::tempdir().unwrap();
        e.hook(hook_from("nogit", "Stop", plain.path()), &HookCaller::anonymous()).unwrap();
        // A permission request is never the first thing adopted.
        e.hook(hook_from("perm", "PermissionRequest", tmp.path()), &HookCaller::anonymous()).unwrap();
        // No cwd at all.
        let mut bare = hook_from("nocwd", "Stop", tmp.path());
        bare.cwd = None;
        e.hook(bare, &HookCaller::anonymous()).unwrap();
        // An unknown harness.
        let mut cursor = hook_from("cursor-1", "Stop", tmp.path());
        cursor.harness = "cursor".into();
        e.hook(cursor, &HookCaller::anonymous()).unwrap();
        std::env::remove_var("SMOOTH_TH_BIN");
        assert!(e.list().unwrap().is_empty(), "every guard refused");
    }

    #[test]
    fn a_refusal_is_cached_so_the_shell_outs_happen_once() {
        let _g = TH_BIN_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        std::env::set_var("SMOOTH_TH_BIN", "/definitely/not/a/binary");
        let tmp = tempfile::tempdir().unwrap();
        let e = adopting_engine(tmp.path(), "th-ccc333-z", true);
        let plain = tempfile::tempdir().unwrap();
        e.hook(hook_from("nogit", "Stop", plain.path()), &HookCaller::anonymous()).unwrap();
        std::env::remove_var("SMOOTH_TH_BIN");
        assert_eq!(e.rt().adopt_refused.get("nogit").copied(), Some(AdoptRefusal::NotGit));
        // …and turning adoption on clears the cache, so the user's decision
        // takes effect without restarting the daemon.
        e.set_adopt(true).unwrap();
        assert!(e.rt().adopt_refused.is_empty());
    }

    #[test]
    fn an_adopted_session_ends_on_its_own_hook_and_refuses_engine_lifecycle() {
        let _g = TH_BIN_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        std::env::set_var("SMOOTH_TH_BIN", "/definitely/not/a/binary");
        let tmp = tempfile::tempdir().unwrap();
        let e = adopting_engine(tmp.path(), "th-ddd444-w", true);
        e.hook(hook_from("plain-3", "UserPromptSubmit", tmp.path()), &HookCaller::anonymous()).unwrap();
        let id = e.list().unwrap()[0].id.clone();

        let kill = e.kill(&id, false).unwrap_err().to_string();
        assert!(kill.contains("adopted"), "we do not own that process: {kill}");
        let attach = e.attach(&id, 80, 24).unwrap_err().to_string();
        assert!(attach.contains("no pane to attach"), "{attach}");
        let close = e.close(&id, false, false, false).unwrap_err().to_string();
        assert!(close.contains("adopted"), "{close}");

        // Its own SessionEnd is the only end-of-life signal there is.
        e.hook(hook_from("plain-3", "SessionEnd", tmp.path()), &HookCaller::anonymous()).unwrap();
        std::env::remove_var("SMOOTH_TH_BIN");
        assert_eq!(e.get(&id).unwrap().unwrap().state, SessionState::Done);
        // Terminal now, so closing it out is allowed.
        e.close(&id, false, false, false).unwrap();
        assert!(e.get(&id).unwrap().is_none());
    }

    #[test]
    fn supervision_leaves_a_fresh_adopted_row_alone_and_buries_a_silent_one() {
        let _g = TH_BIN_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        std::env::set_var("SMOOTH_TH_BIN", "/definitely/not/a/binary");
        let tmp = tempfile::tempdir().unwrap();
        let e = adopting_engine(tmp.path(), "th-eee555-v", true);
        e.hook(hook_from("plain-4", "UserPromptSubmit", tmp.path()), &HookCaller::anonymous()).unwrap();
        std::env::remove_var("SMOOTH_TH_BIN");
        let s = e.list().unwrap()[0].clone();
        e.supervise_tick().unwrap();
        assert_eq!(e.get(&s.id).unwrap().unwrap().state, SessionState::Working, "no pane is not a death");

        let stale = Session {
            updated_at: Utc::now() - chrono::Duration::hours(9),
            ..s
        };
        e.supervise_one(&stale, Utc::now()).unwrap();
        let after = e.get(&stale.id).unwrap().unwrap();
        assert_eq!(after.state, SessionState::Dead);
        assert_eq!(after.attention.unwrap().reason, "crashed");
    }

    #[test]
    fn the_refusal_cache_is_capped() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        for i in 0..=ADOPT_REFUSED_CAP {
            e.refuse_adoption(&format!("s{i}"), AdoptRefusal::NotGit);
        }
        assert!(
            e.rt().adopt_refused.len() <= ADOPT_REFUSED_CAP,
            "a long-lived daemon must not grow this forever"
        );
    }

    #[test]
    fn rows_another_daemon_changed_are_rebroadcast() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        // First tick only takes the watermark.
        e.supervise_tick().unwrap();
        let mut rx = e.subscribe();
        // A row owned by SOMEBODY ELSE's daemon, written straight to the
        // shared store — exactly what the other daemon's hook handler does.
        let s = e
            .with_store(|st| {
                st.create(NewSession {
                    kind: Some(SessionKind::Claude),
                    owner: Some("some-other-daemon".into()),
                    project: tmp.path().to_string_lossy().into(),
                    worktree: tmp.path().to_string_lossy().into(),
                    ..Default::default()
                })
            })
            .unwrap();
        e.supervise_tick().unwrap();
        let frame = rx.try_recv().expect("the other daemon's row is re-broadcast");
        match frame {
            ServerFrame::Session { session } => assert_eq!(session.id, s.id),
            other => panic!("unexpected frame: {other:?}"),
        }
    }

    #[test]
    fn handoff_degrades_without_th_or_gh() {
        let _g = TH_BIN_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("SMOOTH_TH_BIN", "/definitely/not/a/binary");
        let e = engine(tmp.path());
        let s = e
            .with_store(|st| {
                st.create(NewSession {
                    kind: Some(SessionKind::Claude),
                    pearl_id: Some("th-abc123".into()),
                    agent_session_id: Some("u".into()),
                    project: tmp.path().to_string_lossy().into(),
                    worktree: tmp.path().to_string_lossy().into(),
                    ..Default::default()
                })
            })
            .unwrap();
        let h = e.handoff(&s.id).unwrap();
        std::env::remove_var("SMOOTH_TH_BIN");
        assert!(h["pearl"].is_null());
        assert_eq!(h["handoff"]["agent_session_id"], "u");
        assert_eq!(h["handoff"]["worktree"].as_str().unwrap(), tmp.path().to_string_lossy());
        assert!(h["checkpoints"].as_array().unwrap().is_empty());
        assert!(h["blocks"].as_array().unwrap().is_empty());
        assert!(h["pr"].is_null());
    }

    /// th-7ff336 / th-9d2578, deterministically, at the supervisor: tmux
    /// reports a pane dead (`1||`) before it has any status for it. This
    /// holds that state open instead of racing it: the pane process ignores
    /// SIGHUP, closes every fd on its pty (tmux sees EOF and marks the pane
    /// dead) and exits 2 only when the test says so. The pane is launched
    /// WITHOUT the exit-code wrapper — under it the pane cannot go dead
    /// while the wrapper lives — so neither tmux nor a file can answer, which
    /// is exactly the state the supervisor must wait out instead of guessing.
    /// The old code recorded `(Dead, Some(-1))` on the first tick here.
    ///
    /// Linux only: macOS does not report EOF on a pty master while its
    /// session leader lives, so the state never occurs there.
    #[test]
    fn a_dead_pane_with_no_status_yet_is_waited_out_not_guessed() {
        if !tmux::tmux_available() || !cfg!(target_os = "linux") {
            eprintln!("skipping: needs tmux on Linux");
            return;
        }
        let sock = format!("flow-ns-{}", std::process::id());
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let go = tmp.path().join("go");
        let s = e
            .with_store(|st| {
                st.create(NewSession {
                    kind: Some(SessionKind::Shell),
                    tmux_socket: Some(sock.clone()),
                    // Supervised by this engine (see `owned_here`), as
                    // `new_session` would set it.
                    owner: Some(tmux::socket_name()),
                    project: tmp.path().to_string_lossy().into(),
                    worktree: tmp.path().to_string_lossy().into(),
                    ..Default::default()
                })
            })
            .unwrap();
        let script = format!(
            "trap '' HUP; exec </dev/null >/dev/null 2>/dev/null; while [ ! -e '{}' ]; do sleep 0.05; done; exit 2",
            go.display()
        );
        let argv = vec!["sh".to_string(), "-c".to_string(), script];
        let pid = tmux::launch_env(&sock, &s.id, tmp.path(), &argv, &[]).unwrap();
        let start = proc::start_time(pid);
        e.with_store(|st| st.set_process(&s.id, Some(&s.id), Some(pid), start, &argv)).unwrap();
        e.with_store(|st| st.set_state(&s.id, SessionState::Idle, None)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && tmux::pane_exit_status(&sock, &s.id).ok() != Some(Some(tmux::PaneDeath::Unreaped)) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(
            tmux::pane_exit_status(&sock, &s.id).unwrap(),
            Some(tmux::PaneDeath::Unreaped),
            "dead with no status, even after the reap nudge"
        );

        // Inside the window: every tick leaves the row alone — no -1, no
        // premature Unknown — and only marks the wait.
        for _ in 0..3 {
            e.supervise_tick().unwrap();
        }
        let row = e.get(&s.id).unwrap().unwrap();
        assert_eq!((row.state, row.exit_code), (SessionState::Idle, None), "not guessed: {row:?}");
        assert!(tmux::session_alive(&sock, &s.id), "the pane is kept until its status is read");
        assert!(e.rt().exit_pending.contains_key(&s.id), "the wait is on the clock");

        // The status arrives: the real code, and the wait is gone.
        std::fs::write(&go, b"").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && tmux::pane_exit_status(&sock, &s.id).ok() != Some(Some(tmux::PaneDeath::Code(2))) {
            std::thread::sleep(Duration::from_millis(50));
        }
        e.supervise_tick().unwrap();
        let row = e.get(&s.id).unwrap().unwrap();
        assert_eq!((row.state, row.exit_code), (SessionState::Dead, Some(2)), "the real status: {row:?}");
        assert!(!e.rt().exit_pending.contains_key(&s.id));
        tmux::kill_server(&sock);
    }

    /// Live: launch a real `shell`-kind session (a `cat` loop so it never
    /// exits), stream bytes through the PTY, send text, snapshot, kill.
    /// Skips when tmux is missing.
    #[test]
    fn live_shell_session_streams_and_dies_cleanly() {
        if !tmux::tmux_available() {
            eprintln!("skipping: tmux not available");
            return;
        }
        // The request names the socket (th-d33afa) — no env, no lock.
        let sock = format!("flow-e-{}", std::process::id());
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let mut rx = e.subscribe();
        let s = e
            .new_session(NewRequest {
                kind: SessionKind::Shell,
                worktree: Some(tmp.path().to_string_lossy().into()),
                argv: Some(vec!["sh".into(), "-c".into(), "echo FLOW-READY; cat".into()]),
                title: Some("t".into()),
                tmux_socket: Some(sock.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(s.state, SessionState::Idle);
        assert_eq!(s.tmux_socket.as_deref(), Some(sock.as_str()), "the row records its socket");
        assert!(tmux::session_alive(&sock, &s.id) && !tmux::session_alive(&tmux::socket_name(), &s.id));
        assert!(s.pid.is_some() && s.tmux_session.as_deref() == Some(s.id.as_str()));
        assert!(proc::is_alive(s.pid.unwrap(), s.pid_start));

        e.attach(&s.id, 100, 30).unwrap();
        e.send(&s.id, "hello-flow").unwrap();
        let mut seen = String::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && !seen.contains("hello-flow") {
            match rx.try_recv() {
                Ok(ServerFrame::Output { id, data_b64, .. }) if id == s.id => {
                    seen.push_str(&String::from_utf8_lossy(&base64::engine::general_purpose::STANDARD.decode(data_b64).unwrap()));
                }
                Err(broadcast::error::TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(50)),
                Ok(_) | Err(_) => {}
            }
        }
        assert!(seen.contains("hello-flow"), "PTY stream: {seen:?}");
        // The steer is on the event stream (user), after the shell's idle line.
        let events = e.events(&s.id).unwrap();
        assert_eq!(events.last().map(|ev| (ev.kind, ev.text.as_str())), Some((EventKind::User, "hello-flow")));
        assert_eq!(events.last().unwrap().event_id, format!("{}-{}", s.id, events.len()));
        // Raw input path too.
        e.input(&s.id, b"raw-bytes\n").unwrap();
        e.resize(&s.id, 90, 25).unwrap();

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut snap = String::new();
        while Instant::now() < deadline && !snap.contains("raw-bytes") {
            if let ServerFrame::Screen { text, .. } = e.snapshot(&s.id).unwrap() {
                snap = text;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(snap.contains("raw-bytes"), "snapshot: {snap}");

        e.supervise_tick().unwrap();
        assert_eq!(e.get(&s.id).unwrap().unwrap().state, SessionState::Idle, "a running shell stays idle");

        e.detach(&s.id);
        let killed = e.kill(&s.id, false).unwrap();
        assert_eq!(killed.state, SessionState::Done);
        assert!(!tmux::session_alive(&sock, &s.id));
        e.remove(&s.id).unwrap();

        // Death detection: a session whose command exits non-zero is dead
        // (shell kind ⇒ no resume).
        let s2 = e
            .new_session(NewRequest {
                kind: SessionKind::Shell,
                worktree: Some(tmp.path().to_string_lossy().into()),
                argv: Some(vec!["sh".into(), "-c".into(), "exit 3".into()]),
                tmux_socket: Some(sock.clone()),
                ..Default::default()
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut state = SessionState::Idle;
        while Instant::now() < deadline && !state.is_terminal() {
            e.supervise_tick().unwrap();
            state = e.get(&s2.id).unwrap().unwrap().state;
            std::thread::sleep(Duration::from_millis(100));
        }
        let s2 = e.get(&s2.id).unwrap().unwrap();
        assert_eq!(s2.state, SessionState::Dead);
        assert_eq!(s2.exit_code, Some(3), "PTY-reported exit code");
        tmux::kill_server(&sock);
    }

    /// A live `cat` shell session on a private tmux socket, for the PTY
    /// bridge tests. `cat` exits on a `^D` at the start of a line, exactly
    /// like the login shell that printed `logout` in th-6d8f84.
    fn cat_session(e: &Engine, tmp: &Path, sock: &str) -> Session {
        e.new_session(NewRequest {
            kind: SessionKind::Shell,
            worktree: Some(tmp.to_string_lossy().into()),
            argv: Some(vec!["sh".into(), "-c".into(), "echo FLOW-READY; cat".into()]),
            tmux_socket: Some(sock.to_string()),
            ..Default::default()
        })
        .unwrap()
    }

    /// The tmux clients attached to `session` — one per live PTY bridge.
    fn tmux_clients(sock: &str, session: &str) -> Vec<String> {
        let out = smooth_tmux::tmux_command()
            .args(["-L", sock, "list-clients", "-t", session, "-F", "#{client_pid}"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect()
    }

    /// `tmux_clients` once it satisfies `pred` (a spawned client takes a
    /// moment to register with the server), or its last value at 10s.
    fn wait_clients(sock: &str, session: &str, pred: impl Fn(usize) -> bool) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let clients = tmux_clients(sock, session);
            if pred(clients.len()) || Instant::now() >= deadline {
                return clients;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Drain `rx` until `id`'s output contains `needle`.
    fn wait_output(rx: &mut broadcast::Receiver<ServerFrame>, id: &str, needle: &str) -> String {
        let mut seen = String::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && !seen.contains(needle) {
            match rx.try_recv() {
                Ok(ServerFrame::Output { id: got, data_b64, .. }) if got == id => {
                    seen.push_str(&String::from_utf8_lossy(&base64::engine::general_purpose::STANDARD.decode(data_b64).unwrap()));
                }
                Err(broadcast::error::TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(20)),
                Ok(_) | Err(_) => {}
            }
        }
        seen
    }

    /// th-6d8f84: two attaches that both miss the bridge map must end up on
    /// ONE `tmux attach` client. The seam parks both attachers past the
    /// unlocked miss before either may continue — the interleaving that
    /// used to spawn two clients, evict the first from the map, and kill it
    /// on drop — so this is deterministic, not a timing race.
    #[test]
    fn concurrent_attaches_share_one_tmux_client() {
        if !tmux::tmux_available() {
            eprintln!("skipping: tmux not available");
            return;
        }
        let sock = format!("flow-ca-{}", std::process::id());
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let s = cat_session(&e, tmp.path(), &sock);
        let barrier = Arc::new(std::sync::Barrier::new(2));
        *e.inner.pty_race_hook.lock().unwrap() = Some(Arc::new(move || {
            barrier.wait();
        }));
        let attachers: Vec<_> = (0..2)
            .map(|_| {
                let (e, id) = (e.clone(), s.id.clone());
                std::thread::spawn(move || e.attach(&id, 100, 30))
            })
            .collect();
        for t in attachers {
            t.join().unwrap().unwrap();
        }
        *e.inner.pty_race_hook.lock().unwrap() = None;

        let bridge = e.lock_ptys().get(&s.id).map(|b| b.pty.clone()).unwrap();
        assert_eq!(
            bridge.clients().load(std::sync::atomic::Ordering::Relaxed),
            2,
            "both attaches counted on the one bridge"
        );
        assert!(!wait_clients(&sock, &s.id, |n| n > 0).is_empty(), "the bridge's tmux client registers");
        // Give a second, racing client time to register too, if there were one.
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(tmux_clients(&sock, &s.id).len(), 1, "exactly one tmux attach client");
        assert!(!bridge.is_closed(), "neither attacher's client was killed");
        assert_eq!(tmux_clients(&sock, &s.id).len(), 1);

        e.detach(&s.id);
        e.detach(&s.id);
        tmux::kill_server(&sock);
    }

    /// th-6d8f84: with two flow clients attached, one detaching must leave
    /// the other's bridge streaming — and the last one detaching must drop
    /// the bridge WITHOUT typing EOF into the pane (portable-pty's writer
    /// sends `\n^D` on drop; `cat` would exit on it, a login shell logs out).
    #[test]
    fn detaching_one_of_two_clients_keeps_the_other_and_the_pane() {
        if !tmux::tmux_available() {
            eprintln!("skipping: tmux not available");
            return;
        }
        let sock = format!("flow-dt-{}", std::process::id());
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let mut rx = e.subscribe();
        let s = cat_session(&e, tmp.path(), &sock);
        let pane_pid = tmux::pane_pid(&sock, &s.id).unwrap();

        e.attach(&s.id, 100, 30).unwrap();
        e.attach(&s.id, 90, 28).unwrap();
        let first = e.lock_ptys().get(&s.id).map(|b| b.pty.clone()).unwrap();
        assert_eq!(wait_clients(&sock, &s.id, |n| n > 0).len(), 1);
        e.detach(&s.id);
        assert_eq!(tmux_clients(&sock, &s.id).len(), 1, "the remaining client keeps the bridge");
        e.input(&s.id, b"still-here\r").unwrap();
        let seen = wait_output(&mut rx, &s.id, "still-here");
        assert!(seen.contains("still-here"), "the other client still streams: {seen:?}");
        assert!(
            e.lock_ptys().get(&s.id).is_some_and(|b| Arc::ptr_eq(&b.pty, &first)),
            "input went through the same bridge, not a respawn"
        );

        // Last client leaves: the bridge goes, the pane stays.
        e.detach(&s.id);
        drop(first);
        assert!(wait_clients(&sock, &s.id, |n| n == 0).is_empty(), "the last detach closes the tmux client");
        std::thread::sleep(Duration::from_millis(500));
        assert!(tmux::session_alive(&sock, &s.id), "the pane outlives its last client");
        assert_eq!(tmux::pane_pid(&sock, &s.id).unwrap(), pane_pid, "and its process never saw EOF");

        // A re-attach after all that is a fresh, working bridge.
        e.attach(&s.id, 80, 24).unwrap();
        e.input(&s.id, b"back-again\r").unwrap();
        let seen = wait_output(&mut rx, &s.id, "back-again");
        assert!(seen.contains("back-again"), "{seen:?}");
        e.detach(&s.id);
        tmux::kill_server(&sock);
    }

    #[test]
    fn pending_paste_waits_for_idle_and_never_types_into_a_question() {
        let now = Instant::now();
        let gated = PendingPaste {
            prompt: "p".into(),
            at: now + Duration::from_secs(1),
            wait_idle_until: Some(now + Duration::from_secs(90)),
            asked: now,
        };
        assert!(!gated.due(now, PaneState::Idle), "not before `at`");
        let later = now + Duration::from_secs(2);
        assert!(gated.due(later, PaneState::Idle));
        for st in [PaneState::Working, PaneState::Unknown, PaneState::Errored, PaneState::AwaitingApproval] {
            assert!(!gated.due(later, st), "{st:?} before the deadline");
        }
        let past = now + Duration::from_secs(91);
        assert!(gated.due(past, PaneState::Unknown), "the deadline pastes anyway");
        assert!(!gated.due(past, PaneState::AwaitingApproval), "…but never into a pending question");
        let timed = PendingPaste {
            prompt: "p".into(),
            at: now + PASTE_DELAY,
            wait_idle_until: None,
            asked: now,
        };
        assert!(!timed.due(now, PaneState::Idle));
        assert!(
            timed.due(now + PASTE_DELAY, PaneState::AwaitingApproval),
            "an ungated manifest keeps the old timer"
        );
    }

    #[test]
    fn observe_quiet_measures_since_the_last_change() {
        let mut seen = HashMap::new();
        let t0 = Instant::now();
        assert_eq!(observe_quiet(&mut seen, "a", "x", t0), None, "first look is unknown");
        assert_eq!(observe_quiet(&mut seen, "a", "x", t0 + Duration::from_secs(2)), Some(Duration::from_secs(2)));
        assert_eq!(
            observe_quiet(&mut seen, "a", "y", t0 + Duration::from_secs(3)),
            Some(Duration::ZERO),
            "a change resets"
        );
        assert_eq!(observe_quiet(&mut seen, "a", "y", t0 + Duration::from_secs(5)), Some(Duration::from_secs(2)));
        assert_eq!(observe_quiet(&mut seen, "b", "y", t0), None, "per session");
        // A clock that runs backwards (it cannot, but) saturates instead of panicking.
        assert_eq!(observe_quiet(&mut seen, "a", "y", t0), Some(Duration::ZERO));
    }

    #[test]
    fn continue_latest_resumes_without_a_session_id() {
        let r = reg();
        let mut crush = blank();
        crush.kind = "crush".parse().unwrap();
        crush.argv = vec!["/x/crush".into()];
        assert_eq!(resume_argv(&crush, &r), vec!["/x/crush", "--continue"]);
        let mut aider = blank();
        aider.kind = "aider".parse().unwrap();
        aider.argv = vec!["/x/aider".into(), "--model".into(), "m".into()];
        assert_eq!(
            resume_argv(&aider, &r),
            vec!["/x/aider", "--model", "m", "--restore-chat-history"],
            "a pasted-prompt harness keeps its launch flags"
        );
        // goose pre-assigns its session name, so it resumes by id.
        let mut goose = blank();
        goose.kind = "goose".parse().unwrap();
        goose.agent_session_id = Some("fs-9".into());
        goose.argv = vec!["/x/goose".into(), "run".into()];
        assert_eq!(resume_argv(&goose, &r), vec!["/x/goose", "session", "--resume", "--name", "fs-9"]);
    }

    /// th-e77603 / th-d2a1e4, live against a fake scrape-only CLI: the
    /// prompt is NOT pasted into a first-run question; the question reads
    /// needs_you; answering it in the pane clears needs_you once the
    /// composer is idle; then the prompt is pasted, the spinner reads
    /// working and the composer idle again. Skips when tmux is missing.
    #[test]
    fn live_scraped_session_waits_to_paste_and_clears_needs_you() {
        if !tmux::tmux_available() {
            eprintln!("skipping: tmux not available");
            return;
        }
        let sock = format!("flow-scrape-{}", std::process::id());
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("fake-scraped-agent.sh");
        std::fs::write(
            &script,
            "printf 'Add stuff to .gitignore? (Y)es/(N)o [Yes]: '; read a; echo \"ANSWER=[$a]\"\n\
             while :; do printf '> '; read p; echo \"PROMPT=[$p]\"; i=0; \
             while [ $i -lt 10 ]; do printf '\\r\\342\\240\\213 thinking %s' $i; sleep 0.3; i=$((i+1)); done; \
             printf '\\rdone            \\n'; done\n",
        )
        .unwrap();
        let manifests = tmp.path().join("home/.smooth/harnesses");
        std::fs::create_dir_all(&manifests).unwrap();
        std::fs::write(
            manifests.join("fakescrape.toml"),
            format!(
                r#"name = "fakescrape"
[binary]
names = ["sh"]
[launch]
argv = ["{script}"]
prompt_as = "paste"
[state]
source = "scrape"
[[state.scrape.rules]]
name = "question"
state = "needs_you"
match = ['\(y\)es/\(n\)o.*:\s*$']
where = "last_line"
[[state.scrape.rules]]
name = "spinner"
state = "working"
spinner = true
where = "last_line"
[[state.scrape.rules]]
name = "composer"
state = "idle"
match = ['^>\s*$']
where = "last_line"
quiet_ms = 300
"#,
                script = script.display()
            ),
        )
        .unwrap();
        let e = engine(tmp.path());
        let s = e
            .new_session(NewRequest {
                kind: "fakescrape".parse().unwrap(),
                worktree: Some(tmp.path().to_string_lossy().into()),
                prompt: Some("hello-scrape".into()),
                tmux_socket: Some(sock.clone()),
                ..Default::default()
            })
            .unwrap();
        let pane = || match e.snapshot(&s.id).unwrap() {
            ServerFrame::Screen { text, .. } => text,
            _ => String::new(),
        };
        let wait_for = |want: SessionState, secs: u64| {
            let deadline = Instant::now() + Duration::from_secs(secs);
            loop {
                e.supervise_tick().unwrap();
                let got = e.get(&s.id).unwrap().unwrap();
                if got.state == want {
                    return got;
                }
                assert!(Instant::now() < deadline, "never reached {want:?}; state {:?}; pane:\n{}", got.state, pane());
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        let asking = wait_for(SessionState::NeedsYou, 15);
        assert_eq!(
            asking.attention.as_ref().unwrap().detail.as_deref(),
            Some("approval prompt on screen (question)")
        );
        // Well past PASTE_MIN_DELAY: the prompt must still be waiting.
        let hold = Instant::now() + Duration::from_millis(2500);
        while Instant::now() < hold {
            e.supervise_tick().unwrap();
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(!pane().contains("hello-scrape"), "pasted into the question:\n{}", pane());
        assert_eq!(e.get(&s.id).unwrap().unwrap().state, SessionState::NeedsYou);
        // The user answers in the pane.
        e.send_key(&s.id, "Enter").unwrap();
        // Idle clears needs_you; the paste fires on that idle; the turn runs.
        let _ = wait_for(SessionState::Working, 15);
        assert!(pane().contains("ANSWER=[]") && pane().contains("PROMPT=[hello-scrape]"), "{}", pane());
        let done = wait_for(SessionState::Idle, 20);
        assert!(done.unread, "a finished scraped turn marks the session unread");
        assert!(e
            .events(&s.id)
            .unwrap()
            .iter()
            .any(|ev| ev.kind == EventKind::User && ev.text == "hello-scrape"));
        let _ = e.kill(&s.id, false);
        tmux::kill_server(&sock);
    }

    /// th-d33afa: hooks and state changes feed the per-session event stream
    /// (the phone's Chat tab), buffered in the store for replay on attach.
    #[test]
    fn hooks_and_state_changes_feed_the_event_stream() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let s = e
            .with_store(|st| {
                st.create(NewSession {
                    kind: Some(SessionKind::Claude),
                    agent_session_id: Some("uuid-ev".into()),
                    project: tmp.path().to_string_lossy().into(),
                    worktree: tmp.path().to_string_lossy().into(),
                    ..Default::default()
                })
            })
            .unwrap();
        let caller = token_caller(&e, &s.id);
        let mut rx = e.subscribe();
        let ev = |event: &str, payload: Value| HookEvent {
            harness: "claude-code".into(),
            event: event.into(),
            session_id: "uuid-ev".into(),
            cwd: None,
            payload,
            flow_id: None,
        };
        e.hook(ev("UserPromptSubmit", json!({"prompt":"fix it"})), &caller).unwrap();
        e.hook(ev("PreToolUse", json!({"tool_name":"Bash","tool_input":{"command":"ls"}})), &caller)
            .unwrap();
        e.hook(ev("Stop", json!({"last_assistant_message":"done"})), &caller).unwrap();
        let reply = e
            .hook(ev("PermissionRequest", json!({"tool_name":"Bash","tool_input":{"command":"rm x"}})), &caller)
            .unwrap();
        let HookReply::Pending { request_id, .. } = reply else {
            panic!("expected pending")
        };
        e.approve(&s.id, &request_id, Decision::Deny).unwrap();

        let lines: Vec<(EventKind, String)> = e.events(&s.id).unwrap().into_iter().map(|x| (x.kind, x.text)).collect();
        assert_eq!(
            lines,
            vec![
                (EventKind::User, "fix it".into()),
                (EventKind::System, "working".into()),
                (EventKind::Tool, "● Bash(ls)".into()),
                (EventKind::Agent, "done".into()),
                (EventKind::System, "idle".into()),
                (EventKind::System, "needs_you · permission: Bash: rm x".into()),
                (EventKind::User, "approve: deny".into()),
                (EventKind::System, "working".into()),
            ]
        );
        // Every line was also broadcast as flow.event, ids monotonic.
        let mut ids = Vec::new();
        while let Ok(f) = rx.try_recv() {
            if let ServerFrame::Event { id, event } = f {
                assert_eq!(id, s.id);
                ids.push(event.event_id);
            }
        }
        let want: Vec<String> = (1..=lines.len()).map(|n| format!("{}-{n}", s.id)).collect();
        assert_eq!(ids, want);
        // A store failure never fails the caller (unknown session id).
        e.event("fs-ghost", EventKind::System, "x");
        assert!(e.events("fs-ghost").unwrap().is_empty());
    }

    /// th-0f6126: a native harness (th code) reports its own turns; the
    /// manifest's event_map drives state and the row reads VIA native.
    #[test]
    fn native_harness_events_map_through_the_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let s = e
            .with_store(|st| {
                st.create(NewSession {
                    kind: Some("th-code".parse().unwrap()),
                    agent_session_id: Some("fs-native".into()),
                    project: tmp.path().to_string_lossy().into(),
                    worktree: tmp.path().to_string_lossy().into(),
                    ..Default::default()
                })
            })
            .unwrap();
        let caller = token_caller(&e, &s.id);
        let ev = |event: &str, payload: Value| HookEvent {
            harness: "th-code".into(),
            event: event.into(),
            session_id: "fs-native".into(),
            cwd: None,
            payload,
            flow_id: None,
        };
        e.hook(ev("turn_start", json!({})), &caller).unwrap();
        let row = e.get(&s.id).unwrap().unwrap();
        assert_eq!(row.state, SessionState::Working);
        assert_eq!(row.state_source, "native");
        e.hook(ev("turn_end", json!({})), &caller).unwrap();
        let row = e.get(&s.id).unwrap().unwrap();
        assert_eq!(row.state, SessionState::Idle);
        assert!(row.unread);
        // Claude's names mean nothing to a mapped harness.
        e.hook(ev("UserPromptSubmit", json!({})), &caller).unwrap();
        assert_eq!(e.get(&s.id).unwrap().unwrap().state, SessionState::Idle);
        // A generic needs_you through the map carries reason + message.
        let m = Manifest::parse(
            "name=\"x\"\n[binary]\nnames=[\"x\"]\n[launch]\nargv=[\"{prompt}\"]\n[state.hooks.event_map]\nask=\"needs_you\"\nbye=\"ended\"\nmeh=\"ignore\"",
        )
        .unwrap();
        match map_manifest_event(&m, "ask", &json!({"reason":"permission","message":"rm -rf"})) {
            HookOutcome::NeedsYou(a) => {
                assert_eq!(a.reason, "permission");
                assert_eq!(a.detail.as_deref(), Some("rm -rf"));
                assert!(a.request_id.as_deref().is_some_and(|r| r.starts_with("hook-")), "approvable: {a:?}");
            }
            other => panic!("{other:?}"),
        }
        match map_manifest_event(&m, "ask", &json!({"tool_name":"Bash","tool_input":{"command":"ls"}})) {
            HookOutcome::NeedsYou(a) => {
                assert_eq!(a.reason, "question");
                assert_eq!(a.detail.as_deref(), Some("Bash: ls"));
                assert!(a.request_id.is_none(), "a question is answered, not approved");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(map_manifest_event(&m, "bye", &json!({})), HookOutcome::Ended);
        assert_eq!(map_manifest_event(&m, "meh", &json!({})), HookOutcome::None);
        assert_eq!(map_manifest_event(&m, "Stop", &json!({})), HookOutcome::None, "unlisted ⇒ nothing");
    }

    /// th-0f6126: prefs persist in flow.db, order/hide the list, reach
    /// `flow.hello` and broadcast `flow.harnesses`.
    /// th-473294: a key press addresses a pane, so an unknown session is an
    /// error, not a silent no-op.
    #[test]
    fn send_key_needs_a_known_session() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let err = e.send_key("fs-nope", "Enter").unwrap_err().to_string();
        assert!(err.contains("no such session"), "{err}");
    }

    /// th-89eb13: the hello tells clients the daemon's home.
    #[test]
    fn hello_reports_the_daemon_home() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        match e.hello().unwrap() {
            ServerFrame::Hello { daemon, .. } => assert_eq!(daemon.home.as_deref(), Some(tmp.path().join("home").to_string_lossy().as_ref())),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn harness_prefs_persist_order_and_hide() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let names = |v: &[HarnessInfo]| v.iter().map(|h| h.name.clone()).collect::<Vec<_>>();
        let builtin: Vec<String> = crate::harness::BUILTIN.iter().map(|(n, _)| (*n).to_string()).collect();
        assert_eq!(names(&e.harnesses(true).unwrap()), builtin);
        // `th-code` first, then the rest in registry order, minus `hidden`.
        let reordered = |hidden: &[&str]| {
            std::iter::once("th-code".to_string())
                .chain(builtin.iter().filter(|n| *n != "th-code" && !hidden.contains(&n.as_str())).cloned())
                .collect::<Vec<_>>()
        };
        let mut rx = e.subscribe();
        let all = e.set_harness_prefs(Some(vec!["th-code".into()]), Some(vec!["codex".into()])).unwrap();
        assert_eq!(names(&all), reordered(&[]));
        assert!(all.iter().find(|h| h.name == "codex").unwrap().hidden);
        match rx.try_recv().unwrap() {
            ServerFrame::Harnesses { harnesses } => assert_eq!(names(&harnesses), reordered(&["codex"])),
            other => panic!("{other:?}"),
        }
        // Visible list + hello omit the hidden one; a partial PUT keeps the other half.
        assert_eq!(names(&e.harnesses(false).unwrap()), reordered(&["codex"]));
        match e.hello().unwrap() {
            ServerFrame::Hello { harnesses, .. } => assert_eq!(names(&harnesses), reordered(&["codex"])),
            other => panic!("{other:?}"),
        }
        let all = e.set_harness_prefs(None, Some(vec![])).unwrap();
        assert_eq!(names(&all), reordered(&[]));
        assert!(all.iter().all(|h| !h.hidden));
        // Persisted: a fresh engine on the same db sees the order.
        let e2 = engine(tmp.path());
        assert_eq!(e2.harness_prefs().unwrap().order, vec!["th-code".to_string()]);
        // Unknown names are refused, nothing changes.
        let err = e.set_harness_prefs(None, Some(vec!["cursor".into()])).unwrap_err().to_string();
        assert!(err.contains("`cursor` is not a known harness"), "{err}");
        assert!(e.harness_prefs().unwrap().hidden.is_empty());
        // A user manifest under the engine's home shows up with its origin.
        let dir = tmp.path().join("home/.smooth/harnesses");
        std::fs::create_dir_all(&dir).unwrap();
        // A binary name nothing installs, so the assertion holds on a
        // machine that happens to have the real tool (th-8e3087 hit `aider`).
        std::fs::write(
            dir.join("nosuchtool.toml"),
            "name=\"nosuchtool\"\n[binary]\nnames=[\"nosuchtool-xyzzy\"]\n[launch]\nargv=[\"{prompt}\"]\n",
        )
        .unwrap();
        let all = e.harnesses(true).unwrap();
        let user = all.iter().find(|h| h.name == "nosuchtool").unwrap();
        assert_eq!(user.origin, "user");
        assert!(!user.installed);
        assert!(user.reason.as_deref().unwrap().contains("`nosuchtool-xyzzy` not found on PATH"));
    }

    /// th-0f6126: an unknown kind is refused before anything is created.
    #[test]
    fn new_session_refuses_an_unknown_harness() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let err = e
            .new_session(NewRequest {
                kind: "nosuchtool".parse().unwrap(),
                worktree: Some(tmp.path().to_string_lossy().into_owned()),
                ..Default::default()
            })
            .unwrap_err()
            .to_string();
        assert!(err.contains("unknown harness kind `nosuchtool`"), "{err}");
        assert!(e.list().unwrap().is_empty());
    }

    /// The short name of an outcome, so a table can say what it expects.
    fn outcome_name(o: &HookOutcome) -> String {
        match o {
            HookOutcome::Working => "working".into(),
            HookOutcome::Idle => "idle".into(),
            HookOutcome::NeedsYou(a) => format!("needs_you:{}", a.reason),
            HookOutcome::Ended => "ended".into(),
            HookOutcome::Started => "started".into(),
            HookOutcome::None => "none".into(),
        }
    }

    // (harness, event, payload, expected outcome, speaks Claude's decision protocol)
    #[allow(clippy::too_many_lines, reason = "a data table: one row per harness event")]
    fn hook_event_table() -> Vec<(&'static str, &'static str, Value, &'static str, bool)> {
        let none = || json!({});
        let perm = || json!({"tool_name": "run_shell_command", "tool_input": {"command": "rm -rf build"}});
        vec![
            // Antigravity CLI — its own names, and none for a permission prompt.
            ("antigravity", "SessionStart", none(), "none", false),
            ("antigravity", "PreInvocation", json!({"invocationNum": 0}), "working", false),
            ("antigravity", "PreToolUse", json!({"toolCall": {"name": "run_command"}}), "working", false),
            ("antigravity", "Stop", json!({"terminationReason": "done"}), "idle", false),
            ("antigravity", "PostInvocation", none(), "none", false),
            // Qwen Code — Claude's names and protocol (the Claude table).
            ("qwen", "UserPromptSubmit", none(), "working", true),
            ("qwen", "PreToolUse", perm(), "working", true),
            ("qwen", "PostToolUse", perm(), "working", true),
            ("qwen", "Stop", json!({"last_assistant_message": "ok"}), "idle", true),
            ("qwen", "PermissionRequest", perm(), "needs_you:permission", true),
            (
                "qwen",
                "Notification",
                json!({"notification_type": "permission_prompt", "message": "Qwen needs permission"}),
                "needs_you:permission",
                true,
            ),
            (
                "qwen",
                "Notification",
                json!({"notification_type": "auth_success", "message": "signed in"}),
                "none",
                true,
            ),
            ("qwen", "SessionEnd", none(), "ended", true),
            // th-8e3087: the Claude table's SessionStart settles a starting row.
            ("qwen", "SessionStart", none(), "started", true),
            // Cursor Agent — camelCase; no gate hooks subscribed, so no needs_you.
            ("cursor-agent", "sessionStart", none(), "none", false),
            ("cursor-agent", "beforeSubmitPrompt", json!({"prompt": "hi"}), "working", false),
            ("cursor-agent", "postToolUse", none(), "working", false),
            ("cursor-agent", "postToolUseFailure", none(), "working", false),
            ("cursor-agent", "afterShellExecution", none(), "working", false),
            ("cursor-agent", "afterAgentResponse", none(), "none", false),
            ("cursor-agent", "stop", json!({"status": "completed"}), "idle", false),
            ("cursor-agent", "sessionEnd", none(), "ended", false),
            ("cursor-agent", "preToolUse", perm(), "none", false),
            // Copilot CLI — PermissionRequest precedes the rules, a Notification is the ask.
            ("copilot", "SessionStart", none(), "none", false),
            ("copilot", "UserPromptSubmit", none(), "working", false),
            ("copilot", "PreToolUse", perm(), "working", false),
            ("copilot", "PostToolUse", perm(), "working", false),
            ("copilot", "PostToolUseFailure", perm(), "working", false),
            ("copilot", "PermissionRequest", perm(), "none", false),
            ("copilot", "PreCompact", none(), "none", false),
            (
                "copilot",
                "Notification",
                json!({"notification_type": "permission_prompt", "message": "Allow bash?"}),
                "needs_you:permission",
                false,
            ),
            (
                "copilot",
                "Notification",
                json!({"notificationType": "elicitation_dialog", "message": "Pick one"}),
                "needs_you:question",
                false,
            ),
            (
                "copilot",
                "Notification",
                json!({"notification_type": "idle_prompt", "message": "waiting"}),
                "none",
                false,
            ),
            ("copilot", "Stop", none(), "idle", false),
            ("copilot", "ErrorOccurred", json!({"recoverable": false}), "none", false),
            ("copilot", "SessionEnd", none(), "ended", false),
            // Factory Droid — Claude's names, NOT Claude's decision protocol.
            ("droid", "SessionStart", none(), "none", false),
            ("droid", "UserPromptSubmit", none(), "working", false),
            ("droid", "PreToolUse", perm(), "working", false),
            ("droid", "PostToolUse", perm(), "working", false),
            ("droid", "Stop", none(), "idle", false),
            ("droid", "SubagentStop", none(), "none", false),
            ("droid", "PermissionRequest", perm(), "needs_you:permission", false),
            ("droid", "Notification", json!({"message": "Droid is waiting for your input"}), "none", false),
            ("droid", "SessionEnd", none(), "ended", false),
            ("droid", "PreCompact", none(), "none", false),
            // Amp plugin events.
            ("amp", "session.start", none(), "none", false),
            ("amp", "agent.start", json!({"message": "hi"}), "working", false),
            ("amp", "tool.call", none(), "none", false),
            ("amp", "tool.result", none(), "working", false),
            ("amp", "agent.end", json!({"status": "done"}), "idle", false),
            ("amp", "agent.end", json!({"status": "cancelled"}), "idle", false),
            ("amp", "Stop", none(), "none", false),
            // Pi extension events.
            ("pi", "session_start", json!({"reason": "startup"}), "none", false),
            ("pi", "agent_start", none(), "working", false),
            ("pi", "tool_execution_start", none(), "working", false),
            ("pi", "agent_end", none(), "idle", false),
            ("pi", "session_shutdown", json!({"reason": "quit"}), "ended", false),
            ("pi", "turn_end", none(), "none", false),
        ]
    }

    /// th-b00115: every hook-capable built-in's native events, through the
    /// exact function the engine runs, with the payloads those CLIs send.
    #[test]
    fn hook_capable_harness_events_map_to_flow_states() {
        let r = reg();
        let none = json!({});
        let perm = json!({"tool_name": "run_shell_command", "tool_input": {"command": "rm -rf build"}});
        let table = hook_event_table();
        for (harness, event, payload, want, claude) in &table {
            let m = r.get(harness).unwrap_or_else(|| panic!("{harness} is built in"));
            let (outcome, protocol) = hook_outcome(Some(m), event, payload);
            assert_eq!(outcome_name(&outcome), *want, "{harness} {event} {payload}");
            assert_eq!(protocol, *claude, "{harness} {event}: decision protocol");
        }
        // Every event a manifest names is exercised above (no silent map entry).
        for name in ["antigravity", "cursor-agent", "copilot", "droid", "amp", "pi"] {
            for event in r.get(name).unwrap().state.hooks.event_map.keys() {
                assert!(table.iter().any(|(h, e, ..)| h == &name && e == event), "{name}: `{event}` has no table row");
            }
        }
        // No manifest ⇒ the Claude table, with the protocol.
        assert!(matches!(hook_outcome(None, "Stop", &none), (HookOutcome::Idle, true)));
        // Detail: message first, else the tool.
        let m = r.get("droid").unwrap();
        let (HookOutcome::NeedsYou(a), _) = hook_outcome(Some(m), "PermissionRequest", &perm) else {
            panic!()
        };
        assert_eq!(a.detail.as_deref(), Some("run_shell_command: rm -rf build"));
        let m = r.get("copilot").unwrap();
        let (HookOutcome::NeedsYou(a), _) = hook_outcome(
            Some(m),
            "Notification",
            &json!({"notification_type": "permission_prompt", "message": "Allow rm?"}),
        ) else {
            panic!()
        };
        assert_eq!(a.detail.as_deref(), Some("Allow rm?"));
        assert!(
            a.request_id.as_deref().is_some_and(|r| r.starts_with("hook-")),
            "a permission ask is approvable: {a:?}"
        );
        let m = r.get("copilot").unwrap();
        let (HookOutcome::NeedsYou(a), _) = hook_outcome(Some(m), "Notification", &json!({"notification_type": "elicitation_dialog"})) else {
            panic!()
        };
        assert!(a.request_id.is_none(), "a question is answered, not approved");
    }

    #[test]
    fn smooth_flow_id_binds_learned_harnesses_and_holds_only_claude_protocol_asks() {
        let tmp = tempfile::tempdir().unwrap();
        let e = engine(tmp.path());
        let wt = tmp.path().to_string_lossy().into_owned();
        let mk = |kind: &str, sid: Option<&str>| {
            e.with_store(|st| {
                st.create(NewSession {
                    kind: Some(kind.parse().unwrap()),
                    agent_session_id: sid.map(str::to_string),
                    project: wt.clone(),
                    worktree: wt.clone(),
                    ..Default::default()
                })
            })
            .unwrap()
        };
        let ev = |harness: &str, event: &str, sid: &str, flow_id: Option<&str>, payload: Value| HookEvent {
            harness: harness.into(),
            event: event.into(),
            session_id: sid.into(),
            cwd: Some("/not/the/worktree".into()),
            payload,
            flow_id: flow_id.map(str::to_string),
        };
        // The pane env names the row, alongside the manifest's own env.
        let droid = mk("droid", None);
        let reg = e.registry();
        let env = e.launch_env(reg.get("droid"), &droid);
        assert!(env.contains(&(FLOW_ID_ENV.to_string(), droid.id.clone())), "{env:?}");
        let thc = mk("th-code", Some("thc-1"));
        let env = e.launch_env(reg.get("th-code"), &thc);
        assert!(env.contains(&(FLOW_ID_ENV.to_string(), thc.id)) && env.iter().any(|(k, _)| k == "SMOOTH_FLOW_SESSION"));

        // th-91d032: the pane's hook token names the row; SMOOTH_FLOW_ID alone
        // is a claim anyone can make, so it binds nothing.
        let td = token_caller(&e, &droid.id);
        e.hook(ev("droid", "SessionStart", "d-1", Some(&droid.id), json!({})), &HookCaller::anonymous())
            .unwrap();
        assert_eq!(e.get(&droid.id).unwrap().unwrap().agent_session_id, None);
        // A hook from ANOTHER harness inheriting the env (and the token) does not bind.
        e.hook(ev("claude-code", "UserPromptSubmit", "c-9", Some(&droid.id), json!({})), &td).unwrap();
        assert_eq!(e.get(&droid.id).unwrap().unwrap().agent_session_id, None);
        // Droid's first hook binds its id by flow_id (the cwd does not even match).
        e.hook(ev("droid", "SessionStart", "d-1", Some(&droid.id), json!({})), &td).unwrap();
        let bound = e.get(&droid.id).unwrap().unwrap();
        assert_eq!(bound.agent_session_id.as_deref(), Some("d-1"));
        assert_eq!(bound.state_source, "hooks");
        e.hook(ev("droid", "UserPromptSubmit", "d-1", Some(&droid.id), json!({})), &td).unwrap();
        assert_eq!(e.get(&droid.id).unwrap().unwrap().state, SessionState::Working);
        // A same-kind child with a different id is ignored.
        e.hook(ev("droid", "Stop", "d-child", Some(&droid.id), json!({})), &td).unwrap();
        assert_eq!(e.get(&droid.id).unwrap().unwrap().state, SessionState::Working);
        // Droid's PermissionRequest is reported, not held: no pending, immediate reply.
        let reply = e
            .hook(
                ev(
                    "droid",
                    "PermissionRequest",
                    "d-1",
                    Some(&droid.id),
                    json!({"tool_name": "Execute", "tool_input": {"command": "ls"}}),
                ),
                &td,
            )
            .unwrap();
        assert!(matches!(reply, HookReply::Immediate(ref v) if *v == json!({})), "droid asks are not held");
        let now = e.get(&droid.id).unwrap().unwrap();
        assert_eq!(now.state, SessionState::NeedsYou);
        let att = now.attention.as_ref().unwrap();
        assert_eq!(att.reason, "permission");
        // Not held, but still answerable: flow.approve sends the keystroke for a `hook-` id.
        assert!(att.request_id.as_deref().is_some_and(|r| r.starts_with("hook-")), "{att:?}");
        assert!(!e.has_pending(&droid.id));
        // No tmux pane here, so the keystroke path is an error — not a hang, not a pending send.
        assert!(e.approve(&droid.id, att.request_id.as_deref().unwrap(), Decision::Allow).is_err());
        assert!(!e.has_pending(&droid.id));
        e.hook(ev("droid", "Stop", "d-1", None, json!({})), &td).unwrap();
        assert_eq!(e.get(&droid.id).unwrap().unwrap().state, SessionState::Idle, "found by id without flow_id");

        // A payload with no session id at all (an Amp event before its thread id) still lands.
        let amp = mk("amp", None);
        let ta = token_caller(&e, &amp.id);
        e.hook(ev("amp", "agent.start", "", Some(&amp.id), json!({})), &ta).unwrap();
        let a = e.get(&amp.id).unwrap().unwrap();
        assert_eq!((a.state, a.agent_session_id), (SessionState::Working, None));

        // Qwen speaks Claude's protocol: its PermissionRequest IS held for flow.approve.
        let qwen = mk("qwen", Some("q-1"));
        let tq = token_caller(&e, &qwen.id);
        let reply = e
            .hook(
                ev("qwen", "PermissionRequest", "q-1", Some(&qwen.id), json!({"tool_name": "run_shell_command"})),
                &tq,
            )
            .unwrap();
        let HookReply::Pending { request_id, .. } = reply else {
            panic!("qwen asks are held")
        };
        assert!(e.has_pending(&qwen.id));
        assert!(!request_id.starts_with("hook-"), "a held ask carries its pending id");
        e.approve(&qwen.id, &request_id, Decision::Allow).unwrap();

        // A flow id contradicting the token is a quiet OK, like an unknown session.
        let r = e.hook(ev("droid", "Stop", "zzz", Some("fs-nope"), json!({})), &td).unwrap();
        assert!(matches!(r, HookReply::Immediate(v) if v == json!({})));
    }

    // ── the host seam, driven by an in-memory host (th-64d4ab) ────────────

    use crate::host::fake::{FakeHost, FAKE_SOCKET};

    /// An engine whose sessions live in a [`FakeHost`]: nothing runs, every
    /// host call is recorded, and a test decides how each process ends.
    fn fake_engine(tmp: &Path) -> (Engine, Arc<FakeHost>) {
        let host = FakeHost::new();
        let mut cfg = EngineConfig::new(tmp.to_path_buf());
        cfg.db_path = tmp.join("flow.db");
        cfg.home = tmp.join("home");
        cfg.daemon_url = Some("http://127.0.0.1:1".into());
        cfg.host = host.clone();
        (Engine::open(cfg).unwrap(), host)
    }

    fn fake_shell(e: &Engine, tmp: &Path, argv: &[&str]) -> Session {
        e.new_session(NewRequest {
            kind: SessionKind::Shell,
            worktree: Some(tmp.to_string_lossy().into()),
            argv: Some(argv.iter().map(|a| (*a).to_string()).collect()),
            title: Some("t".into()),
            ..Default::default()
        })
        .unwrap()
    }

    fn host_ref(s: &Session) -> SessionRef {
        SessionRef::new(s.tmux_socket.clone().unwrap(), s.tmux_session.clone().unwrap())
    }

    /// launch → alive → kill → dead, with no tmux anywhere: the engine asks
    /// the host for everything, including the process kill.
    #[test]
    fn fake_host_launch_alive_kill_dead() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let s = fake_shell(&e, tmp.path(), &["sh", "-c", "cat"]);
        assert_eq!(s.state, SessionState::Idle, "a launched shell is ready");
        assert_eq!(
            s.tmux_socket.as_deref(),
            Some(crate::host::fake::FAKE_SOCKET),
            "new sessions go in the host's namespace"
        );
        assert_eq!(s.owner.as_deref(), Some(crate::host::fake::FAKE_SOCKET), "and this engine owns them");
        let r = host_ref(&s);
        assert!(host.alive(&r));
        let launched = host.session(&r).unwrap();
        assert_eq!(s.pid, Some(launched.pid), "the row records the host's pid");
        assert_eq!(launched.argv, ["sh", "-c", "cat"]);
        assert_eq!(launched.cwd, tmp.path());
        assert_eq!(
            launched.exit_prefix.as_deref(),
            Some(tmp.path().join(EXIT_DIR).join(&s.id).as_path()),
            "every launch is wrapped for exit-code capture"
        );
        // th-9f6814: only the pane PATH, never a harness's env.
        assert_eq!(
            launched.env.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
            ["PATH"],
            "a shell gets the pane PATH and no harness env: {:?}",
            launched.env
        );

        // A running pane stays put through supervision.
        e.supervise_tick().unwrap();
        assert_eq!(e.get(&s.id).unwrap().unwrap().state, SessionState::Idle);

        let killed = e.kill(&s.id, false).unwrap();
        assert_eq!(killed.state, SessionState::Done);
        assert!(!host.alive(&r), "the host session is gone");
        let calls = host.calls();
        let tree = calls.iter().position(|c| *c == format!("kill_process_tree {}", launched.pid));
        let session = calls.iter().position(|c| *c == format!("kill_session {}", s.id));
        assert!(
            tree.is_some() && session.is_some() && tree < session,
            "process first, then the session: {calls:?}"
        );

        // A dead row's removal asks the host once more, harmlessly.
        e.remove(&s.id).unwrap();
        assert!(e.get(&s.id).unwrap().is_none());
    }

    /// SMOODEV-4111: `cwd_of` opens the new session where the source
    /// session's shell IS (the host's live cwd), not where it launched.
    #[test]
    fn cwd_of_starts_in_the_source_sessions_live_cwd() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let src = fake_shell(&e, tmp.path(), &["sh"]);
        let deeper = tmp.path().join("deeper");
        std::fs::create_dir_all(&deeper).unwrap();
        host.set_cwd(&host_ref(&src), Some(&deeper));
        assert_eq!(e.live_cwd(&src.id).unwrap(), deeper);

        let split = e
            .new_session(NewRequest {
                kind: SessionKind::Shell,
                argv: Some(vec!["sh".into()]),
                cwd_of: Some(src.id),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(split.worktree, deeper.to_string_lossy(), "the row records the live cwd");
        assert_eq!(host.session(&host_ref(&split)).unwrap().cwd, deeper, "and the process starts there");
    }

    /// The fallbacks: a host that cannot tell, a cwd deleted under the shell,
    /// or a finished session all land in the source's worktree.
    #[test]
    fn live_cwd_falls_back_to_the_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let src = fake_shell(&e, tmp.path(), &["sh"]);
        let r = host_ref(&src);

        host.set_cwd(&r, None);
        assert_eq!(e.live_cwd(&src.id).unwrap(), tmp.path(), "host cannot tell");

        host.set_cwd(&r, Some(&tmp.path().join("gone")));
        assert_eq!(e.live_cwd(&src.id).unwrap(), tmp.path(), "cwd no longer exists");

        let elsewhere = tempfile::tempdir().unwrap();
        host.set_cwd(&r, Some(elsewhere.path()));
        e.kill(&src.id, false).unwrap();
        assert_eq!(e.live_cwd(&src.id).unwrap(), tmp.path(), "a finished session is not asked");

        assert!(e.live_cwd("fs-00000000").is_err(), "no such session");
        let err = e
            .new_session(NewRequest {
                kind: SessionKind::Shell,
                argv: Some(vec!["sh".into()]),
                cwd_of: Some("fs-00000000".into()),
                ..Default::default()
            })
            .unwrap_err();
        assert!(err.to_string().contains("no such session"), "{err}");
    }

    /// An explicit worktree wins over `cwd_of`, and a request without
    /// `cwd_of` behaves exactly as before (backward compatible `flow.new`).
    #[test]
    fn explicit_worktree_wins_over_cwd_of() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let src = fake_shell(&e, tmp.path(), &["sh"]);
        let deeper = tmp.path().join("deeper");
        let other = tmp.path().join("other");
        std::fs::create_dir_all(&deeper).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        host.set_cwd(&host_ref(&src), Some(&deeper));

        let s = e
            .new_session(NewRequest {
                kind: SessionKind::Shell,
                worktree: Some(other.to_string_lossy().into()),
                argv: Some(vec!["sh".into()]),
                cwd_of: Some(src.id),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(s.worktree, other.to_string_lossy());

        let plain = fake_shell(&e, &other, &["sh"]);
        assert_eq!(plain.worktree, other.to_string_lossy());
    }

    /// A dead pane's exit status is what the row records: exit 0 is done,
    /// anything else is dead with the code, and the pane is cleaned up.
    #[test]
    fn fake_host_dead_pane_exit_status_is_recorded() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let failed = fake_shell(&e, tmp.path(), &["sh", "-c", "exit 3"]);
        let clean = fake_shell(&e, tmp.path(), &["true"]);
        let killed = fake_shell(&e, tmp.path(), &["sleep", "99"]);
        host.die(&host_ref(&failed), PaneDeath::Code(3));
        host.die(&host_ref(&clean), PaneDeath::Code(0));
        host.die(&host_ref(&killed), PaneDeath::Signal(9));
        e.supervise_tick().unwrap();

        let f = e.get(&failed.id).unwrap().unwrap();
        assert_eq!((f.state, f.exit_code), (SessionState::Dead, Some(3)), "{f:?}");
        assert_eq!(f.attention.unwrap().detail.as_deref(), Some("exit 3"));
        let c = e.get(&clean.id).unwrap().unwrap();
        assert_eq!((c.state, c.exit_code), (SessionState::Done, Some(0)), "exit 0 is proven: done");
        let k = e.get(&killed.id).unwrap().unwrap();
        assert_eq!((k.state, k.exit_code), (SessionState::Dead, None), "a signal death invents no code");
        assert_eq!(k.attention.unwrap().detail.as_deref(), Some("killed by SIGKILL (signal 9)"));
        for s in [&failed, &clean, &killed] {
            assert!(!host.alive(&host_ref(s)), "{}: the dead pane was removed once read", s.id);
        }
    }

    /// th-7ff336 without Linux or tmux: a pane dead with no status yet is
    /// waited out; the wrapper's recorded code settles it, and with neither
    /// the wait ends as "unknown" — never a guessed -1, never resumed.
    #[test]
    fn fake_host_unreaped_pane_settles_from_the_wrapper_or_as_unknown() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let a = fake_shell(&e, tmp.path(), &["a"]);
        let b = fake_shell(&e, tmp.path(), &["b"]);
        host.die(&host_ref(&a), PaneDeath::Unreaped);
        host.die(&host_ref(&b), PaneDeath::Unreaped);
        e.supervise_tick().unwrap();
        for s in [&a, &b] {
            let row = e.get(&s.id).unwrap().unwrap();
            assert_eq!((row.state, row.exit_code), (SessionState::Idle, None), "not guessed: {row:?}");
            assert!(host.alive(&host_ref(s)), "kept until its status is read");
            assert!(e.rt().exit_pending.contains_key(&s.id));
        }

        // `a`'s wrapper recorded 0 — the file wins over tmux's silence.
        let launched = host.session(&host_ref(&a)).unwrap();
        host.record_exit(launched.exit_prefix.as_deref().unwrap(), launched.pid, 0);
        // `b` has waited out EXIT_STATUS_WAIT.
        e.rt().exit_pending.insert(b.id.clone(), Instant::now().checked_sub(EXIT_STATUS_WAIT).unwrap());
        e.supervise_tick().unwrap();

        let ra = e.get(&a.id).unwrap().unwrap();
        assert_eq!((ra.state, ra.exit_code), (SessionState::Done, Some(0)), "{ra:?}");
        let rb = e.get(&b.id).unwrap().unwrap();
        assert_eq!((rb.state, rb.exit_code), (SessionState::Dead, None), "{rb:?}");
        assert!(rb.attention.unwrap().detail.unwrap().contains("exit status unknown"));
        assert!(e.rt().exit_pending.is_empty());
        assert!(
            host.recorded_exit(launched.exit_prefix.as_deref().unwrap(), launched.pid).is_none(),
            "the settled launch's record is cleared"
        );
    }

    /// Rule 2 through the host: an agent whose session vanished is relaunched
    /// with its resume argv — a second host launch under the same name.
    #[test]
    fn fake_host_vanished_agent_is_resumed_through_the_host() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let s = e
            .new_session(NewRequest {
                kind: SessionKind::Claude,
                worktree: Some(tmp.path().to_string_lossy().into()),
                argv: Some(vec!["/nonexistent/claude".into()]),
                ..Default::default()
            })
            .unwrap();
        let r = host_ref(&s);
        let launched = host.session(&r).unwrap();
        let first = launched.pid;
        assert!(s.agent_session_id.is_some(), "claude pre-assigns its session id");
        let env: HashMap<_, _> = launched.env.iter().cloned().collect();
        assert_eq!(env.get(FLOW_ID_ENV), Some(&s.id), "the pane names its row");
        assert!(env.contains_key(crate::hook_auth::TOKEN_FILE_ENV), "and gets a hook token: {env:?}");

        host.vanish(&r);
        e.supervise_tick().unwrap();
        let row = e.get(&s.id).unwrap().unwrap();
        assert_eq!(row.state, SessionState::Starting, "{row:?}");
        assert!(row
            .attention
            .as_ref()
            .and_then(|a| a.detail.as_deref())
            .unwrap()
            .starts_with("process vanished; resuming in"));

        // Skip the backoff.
        e.rt().relaunch_at.insert(s.id.clone(), Instant::now());
        e.supervise_tick().unwrap();
        let relaunched = host.session(&r).unwrap();
        assert_ne!(relaunched.pid, first, "a new process");
        assert_eq!(relaunched.argv, resume_argv(&row, &reg()), "the manifest's resume argv");
        let row = e.get(&s.id).unwrap().unwrap();
        assert_eq!((row.state, row.pid), (SessionState::Starting, Some(relaunched.pid)));
        assert_eq!(host.calls().iter().filter(|c| c.starts_with("launch ")).count(), 2);
    }

    /// Steering, snapshots and the attach stream are host calls too.
    #[test]
    fn fake_host_send_snapshot_and_attach_go_through_the_host() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let s = fake_shell(&e, tmp.path(), &["sh"]);
        let r = host_ref(&s);
        host.set_screen(&r, "$ hello");
        e.send(&s.id, "echo hi").unwrap();
        e.send_key(&s.id, "C-c").unwrap();
        assert_eq!(host.session(&r).unwrap().input, ["text:echo hi", "key:C-c"]);
        let ServerFrame::Screen { cols, rows, text, .. } = e.snapshot(&s.id).unwrap() else {
            panic!("a screen frame")
        };
        assert_eq!((cols, rows, text.as_str()), (120, 40, "$ hello"));

        e.attach(&s.id, 100, 30).unwrap();
        e.attach(&s.id, 90, 28).unwrap();
        e.input(&s.id, b"raw").unwrap();
        assert_eq!(host.calls().iter().filter(|c| c.starts_with("attach ")).count(), 1, "one stream per session");
        let bridge = e.lock_ptys().get(&s.id).map(|b| b.pty.clone()).unwrap();
        assert_eq!(bridge.clients().load(std::sync::atomic::Ordering::Relaxed), 2);
        e.detach(&s.id);
        e.detach(&s.id);
        assert!(bridge.is_closed(), "the last detach closes the stream");
        assert!(e.lock_ptys().get(&s.id).is_none());
        assert!(host.alive(&r), "and never the session");
    }

    // ── two hosts (th-dc9822) ─────────────────────────────────────────────

    // ── opening an agent (SMOODEV-4267) ──────────────────────────────────

    fn agent_request(worktree: &Path) -> NewRequest {
        NewRequest {
            kind: SessionKind::Claude,
            worktree: Some(worktree.to_string_lossy().into()),
            ..Default::default()
        }
    }

    /// Poll until `f` holds; generous, because it waits on `git` and `th`.
    fn soon(what: &str, f: impl Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(60);
        while !f() {
            assert!(Instant::now() < until, "never happened: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn row(e: &Engine, id: &str) -> Session {
        e.get(id).unwrap().unwrap()
    }

    fn launched(e: &Engine, id: &str) -> bool {
        row(e, id).tmux_session.is_some() && !e.rt().launching.contains_key(id)
    }

    /// A git repo with one commit, on `branch`.
    fn repo_on(dir: &Path, branch: &str) {
        std::fs::create_dir_all(dir).unwrap();
        for args in [
            vec!["init", "-q", "-b", branch],
            vec!["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "--allow-empty", "-m", "first"],
        ] {
            git(dir, &args).unwrap();
        }
    }

    /// The row and its tab are there before anything slow has happened, and
    /// everything a client does to it meanwhile is kept for the process.
    #[test]
    fn a_new_agent_answers_before_it_launches_and_clients_can_already_use_it() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let mut rx = e.subscribe();
        let release = host.hold_next_launch();
        let s = e.begin_session(agent_request(tmp.path())).unwrap();
        assert_eq!(s.state, SessionState::Starting);
        assert_eq!(s.tmux_session, None);
        let frame = rx.try_recv().unwrap();
        assert!(
            matches!(&frame, ServerFrame::Session { session } if session.id == s.id),
            "every client hears of the row at once: {frame:?}"
        );

        // Nothing that a client does right away is an error.
        e.attach(&s.id, 100, 30).unwrap();
        e.attach(&s.id, 100, 30).unwrap();
        e.detach(&s.id);
        e.resize(&s.id, 90, 25).unwrap();
        e.input(&s.id, b"hello").unwrap();
        assert!(e.replay(&s.id, None, ReplayReason::Attach).unwrap().is_none(), "no terminal yet");
        match e.snapshot(&s.id).unwrap() {
            ServerFrame::Screen { cols, rows, text, .. } => assert_eq!((cols, rows, text.as_str()), (90, 25, "")),
            other => panic!("{other:?}"),
        }
        assert!(host.calls().iter().all(|c| !c.starts_with("launch ")));

        release.send(()).unwrap();
        soon("the launch", || launched(&e, &s.id));
        let target = e.pane(&row(&e, &s.id)).unwrap();
        soon("what was typed arrives", || host.typed(&target) == b"hello");
        // Typed input is delivered before the waiting clients attach, so the count can lag it.
        soon("two attached, one left", || {
            e.lock_ptys().get(&s.id).map(|b| b.pty.clients().load(std::sync::atomic::Ordering::Relaxed)) == Some(1)
        });
        assert_eq!(row(&e, &s.id).state, SessionState::Starting, "launched is not ready");
    }

    /// Keystrokes past the budget are dropped rather than held without limit.
    #[test]
    fn input_during_a_launch_is_bounded() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let release = host.hold_next_launch();
        let s = e.begin_session(agent_request(tmp.path())).unwrap();
        e.input(&s.id, &vec![b'x'; PENDING_INPUT_MAX + 10]).unwrap();
        e.input(&s.id, b"more").unwrap();
        assert_eq!(e.rt().launching.get(&s.id).unwrap().input.len(), PENDING_INPUT_MAX);
        drop(release);
        soon("the launch", || launched(&e, &s.id));
    }

    /// `flow.send` has nowhere to keep its text, so it waits for the process.
    #[test]
    fn a_send_during_a_launch_waits_for_the_process() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let release = host.hold_next_launch();
        let s = e.begin_session(agent_request(tmp.path())).unwrap();
        let (sender, id) = (e.clone(), s.id.clone());
        let sending = std::thread::spawn(move || sender.send(&id, "go"));
        std::thread::sleep(Duration::from_millis(50));
        assert!(!sending.is_finished(), "still waiting on the launch");
        release.send(()).unwrap();
        sending.join().unwrap().unwrap();
        assert!(host.calls().iter().any(|c| c.starts_with("launch ")));
    }

    /// The row names the worktree before it exists, and the launch still
    /// comes after it does.
    #[test]
    fn a_pearl_worktree_is_made_off_the_request_path_and_before_the_launch() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("proj");
        repo_on(&project, "main");
        let (e, host) = fake_engine(tmp.path());
        let release = host.hold_next_launch();
        let s = e
            .begin_session(NewRequest {
                kind: SessionKind::Claude,
                project: Some(project.to_string_lossy().into()),
                pearl_id: Some("th-abc123".into()),
                title: Some("Fix It".into()),
                ..Default::default()
            })
            .unwrap();
        let wt = tmp.path().join("proj-th-abc123-fix-it");
        assert_eq!(s.worktree, wt.to_string_lossy());
        assert_eq!(s.branch.as_deref(), Some("th-abc123-fix-it"));
        assert_eq!(s.pearl_id.as_deref(), Some("th-abc123"));
        soon("the worktree", || wt.join(".git").exists());
        assert!(
            host.calls().iter().all(|c| !c.starts_with("launch ")),
            "it held at the launch, after the worktree"
        );
        release.send(()).unwrap();
        soon("the launch", || launched(&e, &s.id));
        let target = e.pane(&row(&e, &s.id)).unwrap();
        assert_eq!(host.session(&target).unwrap().cwd, wt);
    }

    /// A failure after the reply lands on the row; nothing stays `starting`.
    #[test]
    fn a_worktree_that_cannot_be_made_fails_on_the_row_and_launches_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("not-a-repo");
        std::fs::create_dir_all(&project).unwrap();
        let (e, host) = fake_engine(tmp.path());
        let req = NewRequest {
            kind: SessionKind::Claude,
            project: Some(project.to_string_lossy().into()),
            pearl_id: Some("th-abc123".into()),
            ..Default::default()
        };
        let s = e.begin_session(req.clone()).unwrap();
        assert_eq!(s.state, SessionState::Starting);
        soon("the failure", || row(&e, &s.id).state == SessionState::Dead);
        let att = row(&e, &s.id).attention.unwrap();
        assert_eq!(att.reason, LAUNCH_FAILED);
        assert!(att.detail.unwrap().contains("creating the worktree"));
        // The row goes dead inside the launch; the entry is removed after it returns.
        soon("the launch to stop being pending", || e.rt().launching.is_empty());
        assert!(host.calls().iter().all(|c| !c.starts_with("launch ")));

        // The one that waits says so to its caller as well.
        let err = e.new_session(req).unwrap_err();
        assert!(format!("{err:#}").contains("creating the worktree"), "{err:#}");
    }

    /// What can be refused without a subprocess is refused in the reply.
    #[test]
    fn begin_refuses_what_it_can_tell_is_wrong_without_making_a_row() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, _host) = fake_engine(tmp.path());
        let unknown = NewRequest {
            kind: SessionKind::Other("no-such-harness".into()),
            worktree: Some(tmp.path().to_string_lossy().into()),
            ..Default::default()
        };
        assert!(e.begin_session(unknown).is_err());
        assert!(e.begin_session(agent_request(&tmp.path().join("gone"))).is_err());
        assert!(e.list().unwrap().is_empty());
        assert!(e.rt().launching.is_empty());
    }

    /// A kill during the launch waits, and then there is a process to kill:
    /// nothing is left running behind a `done` row.
    #[test]
    fn killing_during_a_launch_leaves_no_process() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let release = host.hold_next_launch();
        let s = e.begin_session(agent_request(tmp.path())).unwrap();
        soon("the launch to hold the session", || e.session_lock(&s.id).try_lock().is_err());
        let (killer, id) = (e.clone(), s.id.clone());
        let killing = std::thread::spawn(move || killer.kill(&id, false));
        std::thread::sleep(Duration::from_millis(50));
        assert!(!killing.is_finished(), "waits for the launch");
        release.send(()).unwrap();
        let done = killing.join().unwrap().unwrap();
        assert_eq!(done.state, SessionState::Done);
        assert!(!host.alive(&SessionRef::new(FAKE_SOCKET, s.id.clone())));
    }

    /// A kill that gets in before the launch thread: nothing launches at all.
    #[test]
    fn a_session_killed_before_its_launch_never_launches() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let opening = e.plan_agent(&mut agent_request(tmp.path())).unwrap();
        let id = opening.session.id.clone();
        assert_eq!(e.kill(&id, false).unwrap().state, SessionState::Done);
        e.open_agent(&opening).unwrap();
        assert_eq!(row(&e, &id).state, SessionState::Done);
        assert!(host.calls().iter().all(|c| !c.starts_with("launch ")));
        assert!(e.rt().launching.is_empty());
    }

    /// Inference still happens, after the launch, and never over a name
    /// someone gave the row meanwhile.
    #[test]
    fn inference_fills_in_the_row_later_without_clobbering_a_rename() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("proj");
        repo_on(&dir, "th-abc123-some-work");
        let (e, host) = fake_engine(tmp.path());

        let s = e.begin_session(agent_request(&dir)).unwrap();
        assert_eq!((s.branch.as_deref(), s.pearl_id.as_deref()), (None, None), "nothing inferred yet");
        soon("the branch", || row(&e, &s.id).branch.is_some());
        let inferred = row(&e, &s.id);
        assert_eq!(inferred.branch.as_deref(), Some("th-abc123-some-work"));
        assert_eq!(inferred.pearl_id.as_deref(), Some("th-abc123"));

        let release = host.hold_next_launch();
        let renamed = e.begin_session(agent_request(&dir)).unwrap();
        e.rename(&renamed.id, Some("mine")).unwrap();
        release.send(()).unwrap();
        soon("the branch", || row(&e, &renamed.id).branch.is_some());
        assert_eq!(row(&e, &renamed.id).title, "mine");
    }

    /// The daemon died between the row and the launch: not `starting` forever.
    #[test]
    fn a_row_whose_launch_was_lost_with_the_daemon_fails_at_the_next_start() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, _host) = fake_engine(tmp.path());
        let lost = e.plan_agent(&mut agent_request(tmp.path())).unwrap();
        let live = e.plan_agent(&mut agent_request(tmp.path())).unwrap();
        e.rt().launching.remove(&lost.session.id);
        e.supervise_tick().unwrap();
        let att = row(&e, &lost.session.id).attention.unwrap();
        assert_eq!(att.reason, LAUNCH_FAILED);
        assert_eq!(row(&e, &lost.session.id).state, SessionState::Dead);
        assert_eq!(
            row(&e, &live.session.id).state,
            SessionState::Starting,
            "one still on its way to the host is left alone"
        );
    }

    /// Restore runs alongside new sessions: a row caught between its creation
    /// and being marked as launching must wait, not be called lost.
    #[test]
    fn a_row_being_opened_is_not_called_lost() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, _host) = fake_engine(tmp.path());
        let id = e.plan_agent(&mut agent_request(tmp.path())).unwrap().session.id;
        e.rt().launching.remove(&id);
        let opening_row = e.lock_opening_row();
        let checker = {
            let (e, id) = (e.clone(), id.clone());
            std::thread::spawn(move || e.launch_was_lost(&id).unwrap())
        };
        std::thread::sleep(Duration::from_millis(50));
        e.rt().launching.insert(id, PendingOpen::default());
        drop(opening_row);
        assert!(!checker.join().unwrap());
    }

    /// Restore's list of rows can predate a launch that has since finished.
    #[test]
    fn a_launched_row_or_a_finished_one_is_not_called_lost() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, _host) = fake_engine(tmp.path());
        let s = e.begin_session(agent_request(tmp.path())).unwrap();
        soon("the launch", || launched(&e, &s.id));
        assert!(!e.launch_was_lost(&s.id).unwrap());
        let closed = e.plan_agent(&mut agent_request(tmp.path())).unwrap().session.id;
        e.rt().launching.remove(&closed);
        assert!(e.launch_was_lost(&closed).unwrap());
        e.set_state(&closed, SessionState::Dead, None).unwrap();
        assert!(!e.launch_was_lost(&closed).unwrap());
        assert!(!e.launch_was_lost("no-such-row").unwrap());
    }

    /// A remote agent launches on its caller's thread, and restore can run meanwhile.
    #[test]
    fn restore_leaves_a_remote_agent_that_is_still_launching() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let release = host.hold_next_launch();
        let opener = {
            let e = e.clone();
            std::thread::spawn(move || remote_new(&e, SessionKind::Claude, "box", None, None).unwrap())
        };
        soon("the row", || !e.rt().launching.is_empty());
        e.restore_interrupted().unwrap();
        release.send(()).unwrap();
        let s = opener.join().unwrap();
        assert_ne!(row(&e, &s.id).state, SessionState::Dead);
        assert!(e.rt().launching.is_empty());
    }

    /// The manifests are kept until a file changes, and a new one is seen
    /// without a restart.
    #[test]
    fn the_registry_is_kept_until_a_manifest_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, _host) = fake_engine(tmp.path());
        let first = e.registry();
        assert!(Arc::ptr_eq(&first, &e.registry()), "nothing changed");
        let dir = tmp.path().join("home/.smooth/harnesses");
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = include_str!("../harnesses/claude.toml").replace("name = \"claude\"", "name = \"mine\"");
        std::fs::write(dir.join("mine.toml"), manifest).unwrap();
        let added = e.registry();
        assert!(!Arc::ptr_eq(&first, &added));
        assert!(added.get("mine").is_some(), "`th harness add` needs no restart");
        std::fs::remove_file(dir.join("mine.toml")).unwrap();
        assert!(e.registry().get("mine").is_none());
    }

    /// A scraped harness reads ready within the watch's cadence, not the 2 s
    /// tick: no `supervise_tick` runs here.
    #[test]
    fn a_booting_agent_reads_ready_without_waiting_for_the_tick() {
        let tmp = tempfile::tempdir().unwrap();
        let host = FakeHost::new();
        let mut cfg = EngineConfig::new(tmp.path().to_path_buf());
        cfg.db_path = tmp.path().join("flow.db");
        cfg.home = tmp.path().join("home");
        cfg.host = host.clone();
        cfg.boot_watch = true;
        let e = Engine::open(cfg).unwrap();
        let s = e.begin_session(agent_request(tmp.path())).unwrap();
        soon("the launch", || launched(&e, &s.id));
        host.set_screen(&e.pane(&row(&e, &s.id)).unwrap(), "? for shortcuts");
        let seen = Instant::now();
        soon("idle", || row(&e, &s.id).state == SessionState::Idle);
        assert!(seen.elapsed() < Duration::from_secs(2), "took {:?}", seen.elapsed());
    }

    /// Off by default: a test or scratch engine is only supervised on request.
    #[test]
    fn without_the_boot_watch_only_the_tick_supervises() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let s = e.begin_session(agent_request(tmp.path())).unwrap();
        soon("the launch", || launched(&e, &s.id));
        host.set_screen(&e.pane(&row(&e, &s.id)).unwrap(), "? for shortcuts");
        std::thread::sleep(BOOT_WATCH_EVERY * 2);
        assert_eq!(row(&e, &s.id).state, SessionState::Starting);
        e.supervise_tick().unwrap();
        assert_eq!(row(&e, &s.id).state, SessionState::Idle);
    }

    /// An engine with a tmux-kind fake as its default host and a pty-kind
    /// fake as its pty host; new sessions go to `new_host`.
    fn two_host_engine(tmp: &Path, new_host: HostKind, pty: &Arc<FakeHost>) -> (Engine, Arc<FakeHost>) {
        let tmux = FakeHost::new();
        let mut cfg = EngineConfig::new(tmp.to_path_buf());
        cfg.db_path = tmp.join("flow.db");
        cfg.home = tmp.join("home");
        cfg.daemon_url = Some("http://127.0.0.1:1".into());
        cfg.host = tmux.clone();
        cfg.pty_host = Some(pty.clone());
        cfg.new_host = new_host;
        (Engine::open(cfg).unwrap(), tmux)
    }

    /// Each row is driven by the host it was launched on, whatever new
    /// sessions use now (ADR-011 §Migration).
    #[test]
    fn rows_stay_on_the_host_they_were_launched_on() {
        let tmp = tempfile::tempdir().unwrap();
        let pty = FakeHost::with_kind(HostKind::Pty);
        let (on_tmux, tmux) = {
            let (e, tmux) = two_host_engine(tmp.path(), HostKind::Tmux, &pty);
            assert_eq!(e.new_session_host(), HostKind::Tmux);
            (fake_shell(&e, tmp.path(), &["sh"]), tmux)
        };
        assert_eq!(on_tmux.host, HostKind::Tmux);
        // The env flips: new sessions go to pty, the old row stays on tmux.
        let mut cfg = EngineConfig::new(tmp.path().to_path_buf());
        cfg.db_path = tmp.path().join("flow.db");
        cfg.home = tmp.path().join("home");
        cfg.host = tmux.clone();
        cfg.pty_host = Some(pty.clone());
        cfg.new_host = HostKind::Pty;
        let e = Engine::open(cfg).unwrap();
        let on_pty = fake_shell(&e, tmp.path(), &["sh"]);
        assert_eq!(on_pty.host, HostKind::Pty);
        assert!(pty.session(&host_ref(&on_pty)).is_some(), "launched on the pty host");
        assert!(tmux.session(&host_ref(&on_pty)).is_none());
        assert_eq!(on_pty.owner.as_deref(), Some(FAKE_SOCKET), "supervised under the same identity");
        e.send(&on_tmux.id, "old").unwrap();
        e.send(&on_pty.id, "new").unwrap();
        assert_eq!(tmux.session(&host_ref(&on_tmux)).unwrap().input, ["text:old"]);
        assert_eq!(pty.session(&host_ref(&on_pty)).unwrap().input, ["text:new"]);
        // Each one's death is read from its own host.
        tmux.die(&host_ref(&on_tmux), PaneDeath::Code(0));
        pty.die(&host_ref(&on_pty), PaneDeath::Code(4));
        e.supervise_tick().unwrap();
        assert_eq!(e.get(&on_tmux.id).unwrap().unwrap().state, SessionState::Done);
        let dead = e.get(&on_pty.id).unwrap().unwrap();
        assert_eq!((dead.state, dead.exit_code), (SessionState::Dead, Some(4)));
        assert!(pty.calls().contains(&format!("kill_session {}", on_pty.id)), "{:?}", pty.calls());
    }

    /// SMOODEV-4238: a client's answer to a terminal query never reaches a
    /// `pty` session (its host answered already); typed bytes always do, and
    /// a tmux session keeps getting both (tmux answers nothing for it).
    #[test]
    fn a_clients_terminal_reply_is_dropped_on_a_pty_session_only() {
        let tmp = tempfile::tempdir().unwrap();
        let pty = FakeHost::with_kind(HostKind::Pty);
        let (e, tmux) = two_host_engine(tmp.path(), HostKind::Tmux, &pty);
        let on_tmux = fake_shell(&e, tmp.path(), &["sh"]);
        drop(e);
        let mut cfg = EngineConfig::new(tmp.path().to_path_buf());
        cfg.db_path = tmp.path().join("flow.db");
        cfg.home = tmp.path().join("home");
        cfg.host = tmux.clone();
        cfg.pty_host = Some(pty.clone());
        cfg.new_host = HostKind::Pty;
        let e = Engine::open(cfg).unwrap();
        let on_pty = fake_shell(&e, tmp.path(), &["sh"]);
        for s in [&on_tmux, &on_pty] {
            e.attach(&s.id, 80, 24).unwrap();
            e.input(&s.id, b"\x1b[?62;22c").unwrap();
            e.input(&s.id, b"ls\r").unwrap();
            e.input(&s.id, b"\x1b[?0u\x1b[0n").unwrap();
            e.input(&s.id, b"\x1b[13;2u").unwrap();
        }
        assert_eq!(pty.typed(&host_ref(&on_pty)), b"ls\r\x1b[13;2u", "replies dropped, keys kept");
        assert_eq!(
            tmux.typed(&host_ref(&on_tmux)),
            b"\x1b[?62;22cls\r\x1b[?0u\x1b[0n\x1b[13;2u",
            "tmux gets everything"
        );
    }

    /// A build without a pty host still opens, launches new sessions on
    /// tmux, leaves `pty` rows unsupervised and can still mark them done.
    #[test]
    fn a_pty_row_on_a_daemon_without_a_pty_host_is_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let mut cfg = EngineConfig::new(tmp.path().to_path_buf());
        cfg.db_path = tmp.path().join("other.db");
        cfg.host = host.clone();
        cfg.new_host = HostKind::Pty;
        assert_eq!(Engine::open(cfg).unwrap().new_session_host(), HostKind::Tmux, "falls back to the host it has");
        let row = e
            .with_store(|st| {
                st.create(NewSession {
                    kind: Some(SessionKind::Shell),
                    project: tmp.path().to_string_lossy().into(),
                    worktree: tmp.path().to_string_lossy().into(),
                    tmux_session: Some("fs-elsewhere".into()),
                    owner: Some(FAKE_SOCKET.into()),
                    host: Some(HostKind::Pty),
                    ..Default::default()
                })
            })
            .unwrap();
        e.set_state(&row.id, SessionState::Working, None).unwrap();
        e.supervise_tick().unwrap();
        e.supervise_tick().unwrap();
        assert_eq!(e.get(&row.id).unwrap().unwrap().state, SessionState::Working, "not declared dead");
        assert!(e.send(&row.id, "x").unwrap_err().to_string().contains("no pty session host"));
        assert_eq!(e.kill(&row.id, false).unwrap().state, SessionState::Done);
        assert!(
            host.calls().iter().all(|c| !c.contains(&row.id)),
            "the tmux host was never asked: {:?}",
            host.calls()
        );
    }

    /// A `pty` session gone with no record ended unseen: unknown, never
    /// resumed. A host's `Unknown` settles the same way, at once.
    #[test]
    fn a_pty_session_that_vanishes_is_unknown_not_resumed() {
        let tmp = tempfile::tempdir().unwrap();
        let pty = FakeHost::with_kind(HostKind::Pty);
        let (e, _) = two_host_engine(tmp.path(), HostKind::Pty, &pty);
        for death in [None, Some(PaneDeath::Unknown)] {
            let s = e
                .new_session(NewRequest {
                    kind: SessionKind::Claude,
                    worktree: Some(tmp.path().to_string_lossy().into()),
                    argv: Some(vec!["/nonexistent/claude".into()]),
                    ..Default::default()
                })
                .unwrap();
            match death {
                None => pty.vanish(&host_ref(&s)),
                Some(d) => pty.die(&host_ref(&s), d),
            }
            e.supervise_tick().unwrap();
            let row = e.get(&s.id).unwrap().unwrap();
            assert_eq!(row.state, SessionState::Dead, "{death:?}: {row:?}");
            assert_eq!(row.exit_code, None);
            assert!(row.attention.unwrap().detail.unwrap().contains("exit status unknown"));
            assert!(!e.rt().relaunch_at.contains_key(&s.id), "never resumed");
        }
    }

    /// Replays: only a host with snapshots answers; a geometry change and a
    /// relaunch broadcast one to attached clients; a legacy attach is the
    /// daemon's business (`flow_route`), the engine only makes the frame.
    #[test]
    fn pty_sessions_replay_on_attach_resize_and_relaunch() {
        let tmp = tempfile::tempdir().unwrap();
        let pty = FakeHost::with_kind(HostKind::Pty);
        let (eng, _) = two_host_engine(tmp.path(), HostKind::Pty, &pty);
        let s = fake_shell(&eng, tmp.path(), &["sh"]);
        let pane = host_ref(&s);
        pty.set_screen(&pane, "$ hi");
        let Some(ServerFrame::Replay {
            seq, data_b64, reason, cols, ..
        }) = eng.replay(&s.id, None, ReplayReason::Attach).unwrap()
        else {
            panic!("a pty session replays")
        };
        assert_eq!((seq, reason, cols), (1, ReplayReason::Attach, 120));
        assert_eq!(base64::engine::general_purpose::STANDARD.decode(data_b64).unwrap(), b"$ hi");

        let mut rx = eng.subscribe();
        eng.attach(&s.id, 100, 30).unwrap();
        // Every replay until 500 ms pass with none (at most 10 s).
        let replays = |rx: &mut broadcast::Receiver<ServerFrame>| {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut got = Vec::new();
            let mut last = Instant::now();
            while Instant::now() < deadline {
                match rx.try_recv() {
                    Ok(ServerFrame::Replay { reason, .. }) => {
                        got.push(reason);
                        last = Instant::now();
                    }
                    Ok(_) => {}
                    Err(_) if !got.is_empty() && last.elapsed() > Duration::from_millis(500) => break,
                    Err(_) => std::thread::sleep(Duration::from_millis(20)),
                }
            }
            got
        };
        assert_eq!(replays(&mut rx), [ReplayReason::Resize], "the attach changed 120x40 to 100x30");
        // Resizes within the window coalesce (fewer replays than resizes,
        // unless this box is too loaded to call three fakes in 50 ms).
        eng.resize(&s.id, 90, 28).unwrap();
        eng.resize(&s.id, 91, 28).unwrap();
        eng.resize(&s.id, 92, 28).unwrap();
        let got = replays(&mut rx);
        assert!((1..=3).contains(&got.len()) && got.iter().all(|r| *r == ReplayReason::Resize), "{got:?}");
        // The same size (the fake keeps the attach's 100x30): no replay.
        eng.resize(&s.id, 100, 30).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(!matches!(rx.try_recv(), Ok(ServerFrame::Replay { .. })), "an unchanged size replays nothing");
        // The terminal fits whoever types. A window that only got the focus
        // doesn't take it over.
        let size = || eng.inner.sizes.lock().unwrap()[&s.id];
        eng.input_from(&s.id, b"\x1b[I", Some((44, 60))).unwrap();
        eng.input_from(&s.id, b"a", None).unwrap();
        assert_eq!(size(), (100, 30));
        eng.input_from(&s.id, b"a", Some((44, 60))).unwrap();
        assert_eq!(size(), (44, 60));
        assert_eq!(replays(&mut rx), [ReplayReason::Resize]);
        eng.input_from(&s.id, b"b", Some((100, 30))).unwrap();
        assert_eq!(size(), (100, 30));
        // A crash resume moves the session to a new host: replay `host`.
        pty.die(&pane, PaneDeath::Code(1));
        let k = eng.kill(&s.id, true).unwrap();
        assert_eq!(k.host, HostKind::Pty);
        assert!(replays(&mut rx).contains(&ReplayReason::Host));
        assert!(eng.lock_ptys().contains_key(&s.id), "the bridge survives the relaunch");

        // A tmux session has no snapshot.
        std::fs::create_dir_all(tmp.path().join("t")).unwrap();
        let (t, _) = two_host_engine(&tmp.path().join("t"), HostKind::Tmux, &pty);
        let ts = fake_shell(&t, tmp.path(), &["sh"]);
        assert!(t.replay(&ts.id, None, ReplayReason::Attach).unwrap().is_none());
    }

    /// Adoption at open: an orphan host is forgotten (left running), a held
    /// host parks its row, a finished row's lingering host is released.
    #[test]
    fn opening_reconciles_what_the_pty_host_adopted() {
        let tmp = tempfile::tempdir().unwrap();
        let store = FlowStore::open(&tmp.path().join("flow.db")).unwrap();
        let mk = |state: SessionState| {
            let s = store
                .create(NewSession {
                    kind: Some(SessionKind::Shell),
                    project: tmp.path().to_string_lossy().into(),
                    worktree: tmp.path().to_string_lossy().into(),
                    owner: Some(FAKE_SOCKET.into()),
                    host: Some(HostKind::Pty),
                    ..Default::default()
                })
                .unwrap();
            store.set_state(&s.id, state, None).unwrap();
            s.id
        };
        let (held, done, live) = (mk(SessionState::Working), mk(SessionState::Done), mk(SessionState::Idle));
        drop(store);
        let pty = FakeHost::with_kind(HostKind::Pty);
        pty.set_adoptions(vec![
            Adopted::Live { name: "fs-orphan1".into() },
            Adopted::Held {
                name: held.clone(),
                reason: "host speaks protocol 9; this daemon speaks 1..1".into(),
            },
            Adopted::Live { name: done.clone() },
            Adopted::Live { name: live.clone() },
        ]);
        let (e, _) = two_host_engine(tmp.path(), HostKind::Pty, &pty);
        let calls = pty.calls();
        assert!(calls.contains(&"forget fs-orphan1".to_string()), "{calls:?}");
        assert!(calls.contains(&format!("kill_session {done}")), "{calls:?}");
        assert!(!calls.iter().any(|c| c.ends_with(&live)), "a live row's host is simply kept: {calls:?}");
        let h = e.get(&held).unwrap().unwrap();
        assert_eq!(h.state, SessionState::NeedsYou);
        assert_eq!(h.attention.as_ref().unwrap().reason, "held");
        assert!(h.attention.unwrap().detail.unwrap().contains("protocol 9"));
    }

    // ── restore after an interruption (th-0937a1) ─────────────────────────

    /// The same flow.db and fake host, as a daemon restart sees them.
    fn reopen(tmp: &Path, tmux: &Arc<FakeHost>, pty: Option<&Arc<FakeHost>>) -> Engine {
        let mut cfg = EngineConfig::new(tmp.to_path_buf());
        cfg.db_path = tmp.join("flow.db");
        cfg.home = tmp.join("home");
        cfg.daemon_url = Some("http://127.0.0.1:1".into());
        cfg.host = tmux.clone();
        cfg.pty_host = pty.map(|p| p.clone() as Arc<dyn SessionHost>);
        Engine::open(cfg).unwrap()
    }

    fn agent(e: &Engine, tmp: &Path, kind: SessionKind, argv: &[&str]) -> Session {
        e.new_session(NewRequest {
            kind,
            worktree: Some(tmp.to_string_lossy().into()),
            argv: Some(argv.iter().map(|a| (*a).to_string()).collect()),
            ..Default::default()
        })
        .unwrap()
    }

    /// Poll until `pred` holds (at most 10 s), returning when it first did.
    fn eventually(mut pred: impl FnMut() -> bool) -> Instant {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if pred() {
                return Instant::now();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("condition never held");
    }

    /// The app quits: the daemon records a clean shutdown, then the tmux
    /// server dies with every pane. On the next start an agent with a harness
    /// session resumes it — staggered, its crash budget untouched — one
    /// without is `restorable` and never relaunched with its prompt, and a
    /// shell dies as before.
    #[test]
    fn a_clean_quit_resumes_agents_staggered_and_never_resends_a_prompt() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let claude = agent(&e, tmp.path(), SessionKind::Claude, &["/nonexistent/claude"]);
        let codex = agent(&e, tmp.path(), SessionKind::Codex, &["/nonexistent/codex", "fix the bug"]);
        e.with_store(|st| st.set_agent_session(&codex.id, "thread-1")).unwrap();
        let codex = e.get(&codex.id).unwrap().unwrap();
        let idless = agent(&e, tmp.path(), SessionKind::Codex, &["/nonexistent/codex", "write the tests"]);
        let shell = fake_shell(&e, tmp.path(), &["sh"]);
        e.supervise_tick().unwrap();
        e.shutdown().unwrap();
        assert!(e
            .with_store(|st| st.get_config(&crate::restore::clean_quit_key(FAKE_SOCKET)))
            .unwrap()
            .is_some());
        drop(e);
        let first_pids: HashMap<String, u32> = [&claude, &codex, &idless, &shell]
            .iter()
            .map(|s| (s.id.clone(), host.session(&host_ref(s)).unwrap().pid))
            .collect();
        for s in [&claude, &codex, &idless, &shell] {
            host.vanish(&host_ref(s));
        }

        let e = reopen(tmp.path(), &host, None);
        let started = Instant::now();
        e.supervise_tick().unwrap();
        assert!(
            e.with_store(|st| st.get_config(&crate::restore::clean_quit_key(FAKE_SOCKET)))
                .unwrap()
                .is_none(),
            "the marker is read once"
        );

        let relaunched = |s: &Session| host.session(&host_ref(s)).is_some_and(|f| f.pid != first_pids[&s.id]);
        let first = eventually(|| relaunched(&claude));
        let second = eventually(|| relaunched(&codex));
        assert!(second >= started + RESTORE_STAGGER, "the second resume waits its turn");
        assert!(first <= second);
        assert_eq!(host.session(&host_ref(&claude)).unwrap().argv, resume_argv(&claude, &reg()));
        assert_eq!(host.session(&host_ref(&codex)).unwrap().argv, ["/nonexistent/codex", "resume", "thread-1"]);
        for s in [&claude, &codex] {
            let row = e.get(&s.id).unwrap().unwrap();
            assert_eq!(row.state, SessionState::Starting, "{row:?}");
            assert_eq!(row.attention, None, "the relaunch clears `restoring`");
            assert!(!e.rt().resume_attempts.contains_key(&s.id), "an interruption is not a crash");
        }

        let row = e.get(&idless.id).unwrap().unwrap();
        assert_eq!(row.state, SessionState::NeedsYou, "waiting on the user, not finished");
        let att = row.attention.unwrap();
        assert_eq!(att.reason, RESTORABLE);
        let detail = att.detail.unwrap();
        assert!(detail.contains("SmoothFlow quit") && detail.contains("send its prompt again"), "{detail}");
        assert!(host.session(&host_ref(&idless)).is_none(), "never relaunched");
        let launches = host.calls().iter().filter(|c| c.starts_with(&format!("launch {} ", idless.id))).count();
        assert_eq!(launches, 1, "the prompt went out once: {:?}", host.calls());

        // SMOODEV-4238: the shell reopens too, in the same row.
        eventually(|| relaunched(&shell));
        assert_eq!(host.session(&host_ref(&shell)).unwrap().argv, ["sh"]);
        assert_eq!(e.get(&shell.id).unwrap().unwrap().state, SessionState::Starting);
    }

    /// SMOODEV-4238: a shell reopens in the directory it was last in, sampled
    /// periodically and once more at the clean shutdown, and falls back to
    /// its worktree when that directory is gone.
    #[test]
    fn an_interrupted_shell_reopens_in_its_last_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let moved = tmp.path().join("moved");
        let gone = tmp.path().join("gone");
        std::fs::create_dir_all(&moved).unwrap();
        std::fs::create_dir_all(&gone).unwrap();
        let a = fake_shell(&e, tmp.path(), &["sh"]);
        let b = fake_shell(&e, tmp.path(), &["sh"]);
        let never = fake_shell(&e, tmp.path(), &["sh"]);
        host.set_cwd(&host_ref(&a), Some(&gone));
        host.set_cwd(&host_ref(&never), None);
        e.supervise_tick().unwrap();
        assert_eq!(
            e.with_store(|st| st.last_cwd(&a.id)).unwrap(),
            Some(gone.to_string_lossy().into_owned()),
            "sampled on a tick"
        );
        // Moved since the last sample: the shutdown sample catches it.
        host.set_cwd(&host_ref(&a), Some(&moved));
        host.set_cwd(&host_ref(&b), Some(&gone));
        e.supervise_tick().unwrap();
        assert_eq!(
            e.with_store(|st| st.last_cwd(&a.id)).unwrap(),
            Some(gone.to_string_lossy().into_owned()),
            "rate-limited between shutdowns"
        );
        e.shutdown().unwrap();
        assert_eq!(e.with_store(|st| st.last_cwd(&a.id)).unwrap(), Some(moved.to_string_lossy().into_owned()));
        assert_eq!(
            e.with_store(|st| st.last_cwd(&never.id)).unwrap(),
            None,
            "a host with no answer records nothing"
        );
        drop(e);
        std::fs::remove_dir(&gone).unwrap();
        for s in [&a, &b, &never] {
            host.vanish(&host_ref(s));
        }
        let e = reopen(tmp.path(), &host, None);
        e.ensure_restored();
        let detail = e.get(&a.id).unwrap().unwrap().attention.unwrap().detail.unwrap();
        assert!(
            detail.contains("SmoothFlow quit") && detail.contains(&format!("reopening in {}", moved.display())),
            "{detail}"
        );
        for s in [&a, &b, &never] {
            eventually(|| host.session(&host_ref(s)).is_some());
        }
        assert_eq!(host.session(&host_ref(&a)).unwrap().cwd, moved);
        assert_eq!(host.session(&host_ref(&b)).unwrap().cwd, tmp.path(), "its directory is gone: the worktree");
        assert_eq!(host.session(&host_ref(&never)).unwrap().cwd, tmp.path());
        for s in [&a, &b, &never] {
            assert!(!e.rt().resume_attempts.contains_key(&s.id), "a reopen is not a crash");
        }
    }

    /// A shell the user closed, and a shell that crashed with no
    /// interruption, are not reopened: only an interruption brings one back.
    #[test]
    fn a_shell_that_simply_died_is_not_reopened() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let s = fake_shell(&e, tmp.path(), &["sh"]);
        drop(e);
        host.vanish(&host_ref(&s));
        let e = reopen(tmp.path(), &host, None);
        e.supervise_tick().unwrap();
        let row = e.get(&s.id).unwrap().unwrap();
        assert_eq!(row.state, SessionState::Dead, "{row:?}");
        assert!(host.session(&host_ref(&s)).is_none());
    }

    /// While a restore is pending the row says so; supervision does not read
    /// its missing process as a crash.
    #[test]
    fn a_restoring_row_is_starting_with_the_reason_until_its_turn() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let rows: Vec<Session> = (0..4).map(|_| agent(&e, tmp.path(), SessionKind::Claude, &["/nonexistent/claude"])).collect();
        e.shutdown().unwrap();
        drop(e);
        for s in &rows {
            host.vanish(&host_ref(s));
        }
        let e = reopen(tmp.path(), &host, None);
        e.ensure_restored();
        // The last is ≥ 900 ms out: still waiting, whatever the thread did.
        let last = e.get(&rows[3].id).unwrap().unwrap();
        assert_eq!(last.state, SessionState::Starting);
        let att = last.attention.unwrap();
        assert_eq!(att.reason, RESTORING);
        assert!(att.detail.unwrap().contains("resuming its conversation"));
        e.supervise_tick().unwrap();
        let last = e.get(&rows[3].id).unwrap().unwrap();
        assert_ne!(
            last.attention.as_ref().map(|a| a.reason.as_str()),
            Some("crashed"),
            "a pending restore is not a crash: {last:?}"
        );
        for s in &rows {
            eventually(|| host.session(&host_ref(s)).is_some());
        }
        assert_eq!(host.calls().iter().filter(|c| c.starts_with("launch ")).count(), 8, "each resumed exactly once");
    }

    /// A reboot needs no marker: the row's boot is not this one. A `pty` row
    /// is restored the same way, where a lone vanish reads as unknown.
    #[test]
    fn a_reboot_resumes_tmux_and_pty_agents() {
        if crate::restore::current_boot_id().is_none() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let pty = FakeHost::with_kind(HostKind::Pty);
        let (e, tmux) = two_host_engine(tmp.path(), HostKind::Pty, &pty);
        let on_pty = agent(&e, tmp.path(), SessionKind::Claude, &["/nonexistent/claude"]);
        assert_eq!(on_pty.host, HostKind::Pty);
        assert_eq!(
            e.with_store(|st| st.boot_id(&on_pty.id)).unwrap(),
            crate::restore::current_boot_id(),
            "a launch records its boot"
        );
        e.with_store(|st| st.set_boot_id(&on_pty.id, Some("an-earlier-boot"))).unwrap();
        drop(e);
        pty.vanish(&host_ref(&on_pty));
        let e = reopen(tmp.path(), &tmux, Some(&pty));
        e.supervise_tick().unwrap();
        eventually(|| pty.session(&host_ref(&on_pty)).is_some());
        assert_eq!(pty.session(&host_ref(&on_pty)).unwrap().argv, resume_argv(&on_pty, &reg()));
        assert_eq!(
            e.with_store(|st| st.boot_id(&on_pty.id)).unwrap(),
            crate::restore::current_boot_id(),
            "the resume is in this boot"
        );
    }

    /// Regression: with no marker and the same boot, a vanished process is
    /// still a crash — rule 2's budget and backoff, and a `pty` row is unknown.
    #[test]
    fn without_a_clean_quit_or_a_reboot_a_vanish_is_still_a_crash() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let claude = agent(&e, tmp.path(), SessionKind::Claude, &["/nonexistent/claude"]);
        drop(e);
        host.vanish(&host_ref(&claude));
        let e = reopen(tmp.path(), &host, None);
        e.supervise_tick().unwrap();
        let row = e.get(&claude.id).unwrap().unwrap();
        let att = row.attention.unwrap();
        assert_eq!(att.reason, "crashed");
        assert!(att.detail.unwrap().contains("attempt 1/"));
        assert_eq!(e.rt().resume_attempts.get(&claude.id), Some(&1));
    }

    /// The no-resend rule holds for a plain crash too: an agent with no
    /// harness id whose argv carries the prompt is never relaunched.
    #[test]
    fn a_crashed_agent_without_a_harness_id_is_restorable_not_relaunched() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let idless = agent(&e, tmp.path(), SessionKind::Codex, &["/nonexistent/codex", "write the tests"]);
        host.die(&host_ref(&idless), PaneDeath::Code(1));
        e.supervise_tick().unwrap();
        let row = e.get(&idless.id).unwrap().unwrap();
        assert_eq!(row.state, SessionState::NeedsYou, "{row:?}");
        let att = row.attention.unwrap();
        assert_eq!(att.reason, RESTORABLE);
        assert!(att.detail.unwrap().starts_with("exit 1; not relaunched"));
        assert!(!e.rt().relaunch_at.contains_key(&idless.id));
        // Supervision leaves it parked: no relaunch, no second death.
        e.supervise_tick().unwrap();
        e.supervise_tick().unwrap();
        assert_eq!(e.get(&idless.id).unwrap().unwrap().attention.unwrap().reason, RESTORABLE);
        assert_eq!(host.calls().iter().filter(|c| c.starts_with("launch ")).count(), 1);
        // The user resumes it: the original argv, and the row is live again.
        let resumed = e.kill(&idless.id, true).unwrap();
        assert_eq!((resumed.state, resumed.attention), (SessionState::Starting, None));
        assert_eq!(host.session(&host_ref(&idless)).unwrap().argv, ["/nonexistent/codex", "write the tests"]);
        // With an id it is a resume, as before.
        let bound = agent(&e, tmp.path(), SessionKind::Codex, &["/nonexistent/codex", "write the tests"]);
        e.with_store(|st| st.set_agent_session(&bound.id, "thread-2")).unwrap();
        host.die(&host_ref(&bound), PaneDeath::Code(1));
        e.supervise_tick().unwrap();
        assert_eq!(e.get(&bound.id).unwrap().unwrap().state, SessionState::Starting);
        assert!(e.rt().relaunch_at.contains_key(&bound.id));
    }

    /// `/clear` gives the harness a new session id in the same process: the
    /// row follows it, so a resume reopens the conversation the user is in.
    /// Nothing else moves the binding.
    #[test]
    fn a_clear_rebinds_the_harness_session_and_nothing_else_does() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, _host) = fake_engine(tmp.path());
        let s = agent(&e, tmp.path(), SessionKind::Claude, &["/nonexistent/claude"]);
        let old = s.agent_session_id.clone().unwrap();
        let caller = token_caller(&e, &s.id);
        let start = |sid: &str, harness: &str, source: &str| HookEvent {
            harness: harness.into(),
            event: "SessionStart".into(),
            session_id: sid.into(),
            cwd: Some(tmp.path().to_string_lossy().into()),
            payload: json!({ "source": source }),
            flow_id: None,
        };
        let bound = || e.get(&s.id).unwrap().unwrap().agent_session_id.unwrap();
        // A nested launch, a resume of another session, a compact: refused.
        for source in ["startup", "resume", "compact", ""] {
            e.hook(start("other", "claude", source), &caller).unwrap();
            assert_eq!(bound(), old, "{source:?} does not move the row");
        }
        // Another kind of harness inside the pane: refused.
        e.hook(start("other", "codex", "clear"), &caller).unwrap();
        assert_eq!(bound(), old);
        // No token: refused.
        e.hook(start("other", "claude", "clear"), &HookCaller::anonymous()).unwrap();
        assert_eq!(bound(), old);
        // Not a SessionStart.
        let mut stop = start("other", "claude", "clear");
        stop.event = "Stop".into();
        e.hook(stop, &caller).unwrap();
        assert_eq!(bound(), old);
        // `/clear`: rebound, and the hook itself counts.
        e.hook(start("cleared", "claude", "clear"), &caller).unwrap();
        let row = e.get(&s.id).unwrap().unwrap();
        assert_eq!(row.agent_session_id.as_deref(), Some("cleared"));
        assert_eq!(row.state, SessionState::Idle, "SessionStart brought it up");
        assert_eq!(resume_argv(&row, &reg()), ["/nonexistent/claude", "--resume", "cleared"]);
        assert!(e.rt().claims.contains_key("cleared") && !e.rt().claims.contains_key(&old));
        // `/new` too; and the old id no longer speaks for it.
        e.hook(start("newer", "claude", "new"), &caller).unwrap();
        assert_eq!(bound(), "newer");
        e.with_store(|st| st.set_state(&s.id, SessionState::Working, None)).unwrap();
        e.hook(hook_from("cleared", "Stop", tmp.path()), &caller).unwrap();
        assert_eq!(e.get(&s.id).unwrap().unwrap().state, SessionState::Working, "the cleared id is refused");
    }

    /// Each daemon sharing a flow.db reads only its own marker.
    #[test]
    fn a_clean_quit_marker_belongs_to_one_daemon() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let claude = agent(&e, tmp.path(), SessionKind::Claude, &["/nonexistent/claude"]);
        e.with_store(|st| st.set_config(&crate::restore::clean_quit_key("another-daemon"), "x"))
            .unwrap();
        drop(e);
        host.vanish(&host_ref(&claude));
        let e = reopen(tmp.path(), &host, None);
        e.supervise_tick().unwrap();
        assert_eq!(e.get(&claude.id).unwrap().unwrap().attention.unwrap().reason, "crashed");
        assert!(
            e.with_store(|st| st.get_config(&crate::restore::clean_quit_key("another-daemon")))
                .unwrap()
                .is_some(),
            "not ours to consume"
        );
    }

    // ── SMOODEV-4127: fast shells, pre-warming, tab names ─────────────

    // ── remote sessions (SMOODEV-4269) ─────────────────────────────────────

    fn remote_new(e: &Engine, kind: SessionKind, host: &str, cwd: Option<&str>, prompt: Option<&str>) -> Result<Session> {
        e.new_session(NewRequest {
            kind,
            prompt: prompt.map(str::to_string),
            remote: Some(RemoteTarget {
                host: host.into(),
                cwd: cwd.map(str::to_string),
            }),
            ..Default::default()
        })
    }

    /// The app and the phones open sessions through `begin_session`: an agent
    /// asked for over ssh must not fall into the local launch path.
    #[test]
    fn begin_session_runs_a_remote_agent_over_ssh() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let s = e
            .begin_session(NewRequest {
                kind: SessionKind::Claude,
                remote: Some(RemoteTarget { host: "box".into(), cwd: None }),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(s.remote.as_ref().map(|r| r.host.as_str()), Some("box"));
        assert_eq!(s.worktree, "");
        assert!(s.pid.is_some(), "launched before the reply, with no flow-open thread");
        assert_eq!(host.session(&host_ref(&s)).unwrap().argv[0], "ssh");
        let refused = e.begin_session(NewRequest {
            kind: SessionKind::Claude,
            remote: Some(RemoteTarget {
                host: "-oProxyCommand=x".into(),
                cwd: None,
            }),
            ..Default::default()
        });
        assert!(refused.is_err());
    }

    /// A split of a remote pane stays there, whichever path and kind opened it.
    #[test]
    fn begin_session_with_cwd_of_a_remote_pane_stays_on_its_host() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let source = remote_new(&e, SessionKind::Shell, "box", Some("/srv"), None).unwrap();
        let s = e
            .begin_session(NewRequest {
                kind: SessionKind::Claude,
                cwd_of: Some(source.id),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(s.remote.as_ref().map(|r| r.cwd.as_deref()), Some(Some("/srv")));
        assert_eq!(host.session(&host_ref(&s)).unwrap().argv[0], "ssh");
    }

    /// The local process is `ssh`; the row keeps what runs on the far side,
    /// and shows up in the fleet like any other.
    #[test]
    fn a_remote_shell_is_a_fleet_row_running_ssh() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let s = remote_new(&e, SessionKind::Shell, "box", Some("/srv/app"), None).unwrap();
        assert_eq!(s.state, SessionState::Idle);
        assert_eq!(s.title, "box:/srv/app");
        assert_eq!(s.project, "ssh://box");
        assert_eq!(s.worktree, "", "a remote row has no local worktree");
        assert!(s.argv.is_empty(), "nothing explicit runs on the far side: its login shell does");
        let fake = host.session(&host_ref(&s)).unwrap();
        assert_eq!(fake.argv.first().map(String::as_str), Some("ssh"));
        assert!(fake.argv.windows(2).any(|w| w[0] == "--" && w[1] == "box"), "{:?}", fake.argv);
        assert_eq!(e.list().unwrap().iter().filter(|r| r.id == s.id).count(), 1);
        let row = e.get(&s.id).unwrap().unwrap();
        assert_eq!(row.remote, s.remote, "the target survives the store");
        let wire = serde_json::to_value(&row).unwrap();
        assert_eq!(wire["remote"]["host"], "box");
        let local = fake_shell(&e, tmp.path(), &["sh"]);
        assert!(
            serde_json::to_value(&local).unwrap().get("remote").is_none(),
            "a local row's frame is unchanged"
        );
    }

    /// The engine is the gate: every client's value comes through here.
    #[test]
    fn the_engine_refuses_a_host_that_starts_with_a_dash() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        for bad in ["-oProxyCommand=touch /tmp/pwned", "-J", "me@-x", "box;id", "me:hunter2@box", ""] {
            let err = remote_new(&e, SessionKind::Shell, bad, None, None);
            assert!(err.is_err(), "{bad:?} must be refused");
            assert!(!format!("{:#}", err.unwrap_err()).contains("hunter2"));
        }
        assert!(e.list().unwrap().is_empty(), "a refused host leaves no row");
        assert!(
            host.calls().iter().all(|c| !c.starts_with("launch")),
            "and nothing launched: {:?}",
            host.calls()
        );
    }

    /// A row in the store is re-checked at launch, before `ssh` ever runs.
    #[test]
    fn a_forged_row_fails_at_launch_instead_of_reaching_ssh() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let s = e
            .with_store(|st| {
                st.create(NewSession {
                    kind: Some(SessionKind::Shell),
                    title: "forged".into(),
                    tmux_socket: Some(crate::host::fake::FAKE_SOCKET.into()),
                    owner: Some(crate::host::fake::FAKE_SOCKET.into()),
                    remote: Some(RemoteTarget {
                        host: "-oProxyCommand=x".into(),
                        cwd: None,
                    }),
                    ..Default::default()
                })
            })
            .unwrap();
        assert!(e.launch(&s, &[], &[]).is_err());
        assert!(host.calls().iter().all(|c| !c.starts_with("launch")), "{:?}", host.calls());
        assert_eq!(e.get(&s.id).unwrap().unwrap().state, SessionState::Dead);
    }

    #[test]
    fn a_remote_session_refuses_local_context() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, _host) = fake_engine(tmp.path());
        let remote = Some(RemoteTarget { host: "box".into(), cwd: None });
        for req in [
            NewRequest {
                worktree: Some("/w".into()),
                remote: remote.clone(),
                ..Default::default()
            },
            NewRequest {
                pearl_id: Some("th-1".into()),
                remote: remote.clone(),
                ..Default::default()
            },
            NewRequest {
                project: Some("/p".into()),
                remote: remote.clone(),
                ..Default::default()
            },
        ] {
            assert!(e.new_session(req).is_err());
        }
        // th code posts its turns to this machine's daemon.
        let err = remote_new(&e, "th-code".parse().unwrap(), "box", None, None).unwrap_err();
        assert!(err.to_string().contains("local daemon"), "{err}");
    }

    /// No local binary, no token, no local env: the harness runs over there.
    #[test]
    fn a_remote_agent_uses_the_bare_binary_and_gets_no_hook_token() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let s = remote_new(&e, SessionKind::Claude, "box", Some("~/api"), Some("it's $(work)")).unwrap();
        assert_eq!(s.argv[0], "claude", "resolved on the remote PATH");
        assert!(s.argv.iter().any(|a| a == "it's $(work)"), "the row keeps the unquoted prompt: {:?}", s.argv);
        assert_eq!(s.title, "it's $(work)");
        let fake = host.session(&host_ref(&s)).unwrap();
        assert_eq!(fake.argv[0], "ssh");
        let remote_cmd = fake.argv.last().unwrap();
        assert!(remote_cmd.starts_with("exec \"$SHELL\" -lc "), "{remote_cmd}");
        assert!(remote_cmd.contains("claude"), "{remote_cmd}");
        assert!(!remote_cmd.contains("$(work)'") || remote_cmd.contains(r"'\''"), "quoted: {remote_cmd}");
        assert_eq!(fake.env.iter().find(|(k, _)| k == "TERM").map(|(_, v)| v.as_str()), Some("xterm-256color"));
        assert!(
            !fake.env.iter().any(|(k, _)| k == crate::hook_auth::TOKEN_FILE_ENV),
            "hooks can't come back: {:?}",
            fake.env
        );
        assert!(!fake.env.iter().any(|(k, _)| k == FLOW_ID_ENV));
    }

    /// Resume keeps the same conversation id, through a fresh `ssh`.
    #[test]
    fn resuming_a_remote_agent_reconnects_with_its_conversation() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let s = remote_new(&e, SessionKind::Claude, "box", None, None).unwrap();
        let agent = s.agent_session_id.clone().unwrap();
        let s2 = e.kill(&s.id, true).unwrap();
        let fake = host.session(&host_ref(&s2)).unwrap();
        assert_eq!(fake.argv[0], "ssh");
        let cmd = fake.argv.last().unwrap();
        assert!(cmd.contains("--resume") && cmd.contains(&agent), "{cmd}");
        assert_eq!(s2.argv[0], "claude", "the row still records the remote command");
    }

    /// A dropped link is said plainly, and an agent is never relaunched
    /// behind the user's back: the old one may still be running there.
    #[test]
    fn a_lost_connection_is_reported_and_never_auto_resumed() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let agent = remote_new(&e, SessionKind::Claude, "box", None, None).unwrap();
        let shell = remote_new(&e, SessionKind::Shell, "box", None, None).unwrap();
        host.die(&host_ref(&agent), PaneDeath::Code(255));
        host.die(&host_ref(&shell), PaneDeath::Code(255));
        e.supervise_tick().unwrap();
        let a = e.get(&agent.id).unwrap().unwrap();
        assert_eq!(a.state, SessionState::NeedsYou);
        let att = a.attention.unwrap();
        assert_eq!(att.reason, RESTORABLE);
        assert!(att.detail.as_deref().unwrap().contains("SSH to box"), "{att:?}");
        assert!(att.detail.as_deref().unwrap().contains("not resumed"), "{att:?}");
        assert!(e.rt().relaunch_at.is_empty(), "nothing is scheduled");
        let sh = e.get(&shell.id).unwrap().unwrap();
        assert_eq!(sh.state, SessionState::Dead);
        assert!(sh.attention.unwrap().detail.unwrap().contains("the remote shell ended with it"));
    }

    /// Any other exit is the remote program's own, handled as usual.
    #[test]
    fn a_remote_program_failing_is_not_a_lost_connection() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let agent = remote_new(&e, SessionKind::Claude, "box", None, None).unwrap();
        host.die(&host_ref(&agent), PaneDeath::Code(1));
        e.supervise_tick().unwrap();
        let a = e.get(&agent.id).unwrap().unwrap();
        assert!(!a.attention.unwrap().detail.unwrap().contains("SSH to"));
        assert!(e.rt().relaunch_at.contains_key(&agent.id), "rule 2 applies: its conversation resumes");
        let shell = remote_new(&e, SessionKind::Shell, "box", None, None).unwrap();
        host.die(&host_ref(&shell), PaneDeath::Code(0));
        e.supervise_tick().unwrap();
        assert_eq!(
            e.get(&shell.id).unwrap().unwrap().state,
            SessionState::Done,
            "`exit` in the remote shell is done"
        );
    }

    /// A split of a remote pane is another `ssh` to the same place, not a
    /// shell in the local directory that `ssh` happens to run from.
    #[test]
    fn a_split_of_a_remote_pane_stays_on_its_host() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let s = remote_new(&e, SessionKind::Shell, "box", Some("/srv"), None).unwrap();
        let split = e
            .new_session(NewRequest {
                kind: SessionKind::Shell,
                cwd_of: Some(s.id.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(split.remote, s.remote);
        assert_eq!(host.session(&host_ref(&split)).unwrap().argv[0], "ssh");
        e.prewarm(None, Some(&s.id)).unwrap();
        assert!(e.rt().spares.is_empty(), "no local spare for a remote pane");
    }

    /// Nothing local describes a remote row: no directory, no pane name, no diff.
    #[test]
    fn local_facts_are_not_read_for_a_remote_row() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let s = remote_new(&e, SessionKind::Shell, "box", None, None).unwrap();
        let r = host_ref(&s);
        host.set_cwd(&r, Some(tmp.path()));
        host.set_facts(
            &r,
            crate::autotitle::PaneFacts {
                command: "ssh".into(),
                path: Some("/Users/me".into()),
                ..Default::default()
            },
        );
        e.supervise_tick().unwrap();
        e.sample_shell_cwds(true);
        let row = e.get(&s.id).unwrap().unwrap();
        assert_eq!(row.title, "box", "not named after the local ssh process");
        assert_eq!(e.with_store(|st| st.last_cwd(&s.id)).unwrap(), None);
        assert!(e
            .diff(&s.id, diff::DiffBase::Uncommitted, None)
            .unwrap_err()
            .to_string()
            .contains("local sessions"));
        let out = e.close(&s.id, true, true, false).unwrap();
        assert_eq!(out.worktree_removed, None, "nothing local to remove");
        assert!(e.get(&s.id).unwrap().is_none());
    }

    /// After an interruption a shell reconnects; an agent waits for the user.
    /// Uses the clean-quit marker because a boot id isn't readable everywhere.
    #[test]
    fn an_interruption_reconnects_remote_shells_and_parks_remote_agents() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let agent = remote_new(&e, SessionKind::Claude, "box", None, None).unwrap();
        let shell = remote_new(&e, SessionKind::Shell, "box", Some("/srv"), None).unwrap();
        e.with_store(|st| st.set_config(&crate::restore::clean_quit_key(FAKE_SOCKET), "1")).unwrap();
        host.vanish(&host_ref(&agent));
        host.vanish(&host_ref(&shell));
        e.restore_interrupted().unwrap();
        let a = e.get(&agent.id).unwrap().unwrap();
        assert_eq!(a.attention.as_ref().unwrap().reason, RESTORABLE, "{a:?}");
        // The restore thread relaunches at once and clears the note, so it may
        // already be gone: check it only if it's still there, then wait for the
        // outcome that matters.
        let sh = e.get(&shell.id).unwrap().unwrap();
        if let Some(detail) = sh.attention.and_then(|att| att.detail) {
            assert!(detail.contains("reconnecting to box"), "{detail}");
        }
        soon("the shell reconnects over ssh", || {
            let s = e.get(&shell.id).unwrap().unwrap();
            s.state == SessionState::Idle && host.session(&host_ref(&s)).is_some_and(|h| h.argv[0] == "ssh")
        });
    }

    /// Kill & Resume on a live remote shell is a fresh `ssh`, and it ends ready.
    #[test]
    fn a_resumed_remote_shell_is_ready() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let s = remote_new(&e, SessionKind::Shell, "box", Some("/srv"), None).unwrap();
        let s2 = e.kill(&s.id, true).unwrap();
        assert_eq!(s2.state, SessionState::Idle);
        assert_eq!(host.session(&host_ref(&s2)).unwrap().argv[0], "ssh");
    }

    fn new_default_shell(e: &Engine, dir: &Path) -> Session {
        e.new_session(NewRequest {
            kind: SessionKind::Shell,
            worktree: Some(dir.to_string_lossy().into()),
            ..Default::default()
        })
        .unwrap()
    }

    /// Wait (bounded) for the background warm-up to leave `n` spares.
    fn await_spares(e: &Engine, n: usize) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while e.rt().spares.len() != n {
            assert!(Instant::now() < deadline, "expected {n} spares, have {}", e.rt().spares.len());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_new_shell_is_named_after_its_directory_and_unpinned() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("smooth");
        std::fs::create_dir_all(&dir).unwrap();
        let (e, _host) = fake_engine(tmp.path());
        let s = new_default_shell(&e, &dir);
        assert_eq!(s.title, "smooth");
        assert!(!s.title_pinned);
        assert_eq!(s.state, SessionState::Idle);
        // A title in the request is a chosen name: it pins.
        let t = fake_shell(&e, &dir, &["sh"]);
        assert_eq!((t.title.as_str(), t.title_pinned), ("t", true));
    }

    #[test]
    fn prewarm_is_off_until_enabled() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        new_default_shell(&e, tmp.path());
        e.prewarm(Some(&tmp.path().to_string_lossy()), None).unwrap();
        assert!(e.rt().spares.is_empty());
        assert!(!host.calls().iter().any(|c| c.contains(crate::prewarm::SPARE_PREFIX)), "{:?}", host.calls());
    }

    #[test]
    fn enabling_prewarm_reaps_spares_an_earlier_daemon_left() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let sock = crate::host::fake::FAKE_SOCKET;
        let launch = |name: &str| {
            let argv = vec!["zsh".to_string()];
            host.launch(
                &SessionRef::new(sock, name),
                &Launch {
                    cwd: tmp.path(),
                    argv: &argv,
                    env: &[],
                    exit_prefix: None,
                },
            )
            .unwrap();
        };
        launch("flowspare-fs-old");
        launch("someone-else");
        e.enable_prewarm();
        assert!(!host.alive(&SessionRef::new(sock, "flowspare-fs-old")));
        assert!(host.alive(&SessionRef::new(sock, "someone-else")), "only spares are reaped");
    }

    #[test]
    fn a_new_shell_claims_the_spare_for_its_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        e.enable_prewarm();
        let dir = tmp.path().to_string_lossy().into_owned();
        e.prewarm(Some(&dir), None).unwrap();
        await_spares(&e, 1);
        let spare_id = host
            .list(crate::host::fake::FAKE_SOCKET)
            .iter()
            .find_map(|n| n.strip_prefix(crate::prewarm::SPARE_PREFIX).map(str::to_string))
            .unwrap();
        let s = new_default_shell(&e, tmp.path());
        assert_eq!(s.id, spare_id, "the row takes the spare's id");
        assert_eq!(s.tmux_session.as_deref(), Some(spare_id.as_str()));
        assert!(host.calls().contains(&format!("rename flowspare-{spare_id} {spare_id}")), "{:?}", host.calls());
        let r = host_ref(&s);
        assert!(host.alive(&r));
        assert_eq!(s.pid, Some(host.session(&r).unwrap().pid));
        assert_eq!(
            host.session(&r).unwrap().exit_prefix.as_deref(),
            Some(e.exit_prefix(&s.id).as_path()),
            "the spare's exit wrapper already knew the id"
        );
        assert_eq!(s.state, SessionState::Idle);
        // …and the next one is warmed in its place.
        await_spares(&e, 1);
        let launches = host.calls().iter().filter(|c| c.starts_with("launch ")).count();
        assert_eq!(launches, 2, "no launch on the claim itself: {:?}", host.calls());
    }

    #[test]
    fn a_dead_spare_is_never_handed_out() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        e.enable_prewarm();
        e.prewarm(Some(&tmp.path().to_string_lossy()), None).unwrap();
        await_spares(&e, 1);
        let name = host
            .list(crate::host::fake::FAKE_SOCKET)
            .into_iter()
            .find(|n| crate::prewarm::is_spare(n))
            .unwrap();
        let spare = SessionRef::new(crate::host::fake::FAKE_SOCKET, name.clone());
        host.die(&spare, PaneDeath::Code(1));
        let s = new_default_shell(&e, tmp.path());
        assert_ne!(format!("{}{}", crate::prewarm::SPARE_PREFIX, s.id), name);
        assert!(!host.alive(&spare), "the dead spare was cleaned up");
        assert!(host.alive(&host_ref(&s)), "a fresh shell launched instead");
    }

    #[test]
    fn explicit_argv_never_takes_a_spare() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        e.enable_prewarm();
        e.prewarm(Some(&tmp.path().to_string_lossy()), None).unwrap();
        await_spares(&e, 1);
        let s = fake_shell(&e, tmp.path(), &["sh", "-c", "cat"]);
        assert_eq!(host.session(&host_ref(&s)).unwrap().argv, ["sh", "-c", "cat"]);
        assert!(!host.calls().iter().any(|c| c.starts_with("rename ")));
    }

    #[test]
    fn drop_spares_kills_them_and_stops_warming() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        e.enable_prewarm();
        e.prewarm(Some(&tmp.path().to_string_lossy()), None).unwrap();
        await_spares(&e, 1);
        e.drop_spares();
        assert!(e.rt().spares.is_empty());
        assert!(!host.list(crate::host::fake::FAKE_SOCKET).iter().any(|n| crate::prewarm::is_spare(n)));
        e.prewarm(Some(&tmp.path().to_string_lossy()), None).unwrap();
        assert!(e.rt().spares.is_empty(), "off after a drop");
    }

    /// The ids of the spares this engine has recorded as waiting.
    fn recorded_spares(e: &Engine) -> Vec<String> {
        e.with_store(|st| st.get_config(&e.spares_key()))
            .unwrap()
            .map(|v| serde_json::from_str(&v).unwrap())
            .unwrap_or_default()
    }

    /// SMOODEV-4238: with `pty` the default, ⌘N still takes a spare. A host
    /// can't be renamed, so the spare waits under the id its row gets.
    #[test]
    fn a_pty_shell_claims_a_spare_launched_under_its_own_id() {
        let tmp = tempfile::tempdir().unwrap();
        let pty = FakeHost::with_kind(HostKind::Pty);
        let (e, tmux) = two_host_engine(tmp.path(), HostKind::Pty, &pty);
        e.enable_prewarm();
        e.prewarm(Some(&tmp.path().to_string_lossy()), None).unwrap();
        await_spares(&e, 1);
        let waiting = recorded_spares(&e);
        assert_eq!(waiting.len(), 1);
        let spare_id = waiting[0].clone();
        assert!(
            pty.alive(&SessionRef::new(FAKE_SOCKET, spare_id.as_str())),
            "named by its id: {:?}",
            pty.calls()
        );
        let s = new_default_shell(&e, tmp.path());
        assert_eq!(s.id, spare_id, "the row takes the spare's id");
        assert_eq!(s.host, HostKind::Pty);
        assert!(pty.alive(&host_ref(&s)));
        assert_eq!(s.pid, Some(pty.session(&host_ref(&s)).unwrap().pid));
        assert!(!pty.calls().iter().any(|c| c.starts_with("rename ")), "{:?}", pty.calls());
        assert!(tmux.calls().is_empty(), "nothing on tmux: {:?}", tmux.calls());
        await_spares(&e, 1);
        let launches = pty.calls().iter().filter(|c| c.starts_with("launch ")).count();
        assert_eq!(launches, 2, "no launch on the claim itself: {:?}", pty.calls());
        let waiting = recorded_spares(&e);
        assert_eq!(waiting.len(), 1);
        assert_ne!(waiting[0], s.id, "a claimed spare is no longer recorded");
    }

    /// SMOODEV-4238: a daemon that dies with `pty` spares up leaves hosts
    /// that look like any session's. The next start reaps exactly the ones
    /// it recorded and nothing with a row.
    #[test]
    fn a_pty_spare_an_earlier_daemon_left_is_reaped_by_its_recorded_id() {
        let tmp = tempfile::tempdir().unwrap();
        let pty = FakeHost::with_kind(HostKind::Pty);
        let (e, tmux) = two_host_engine(tmp.path(), HostKind::Pty, &pty);
        let kept = new_default_shell(&e, tmp.path());
        e.enable_prewarm();
        e.prewarm(Some(&tmp.path().join("..").to_string_lossy()), None).unwrap();
        await_spares(&e, 1);
        let spare = SessionRef::new(FAKE_SOCKET, recorded_spares(&e)[0].as_str());
        drop(e); // no drop_spares: the daemon died
        assert!(pty.alive(&spare));
        let e = reopen(tmp.path(), &tmux, Some(&pty));
        assert_eq!(e.new_session_host(), HostKind::Pty);
        e.enable_prewarm();
        assert!(!pty.alive(&spare), "reaped: {:?}", pty.calls());
        assert!(pty.alive(&host_ref(&kept)), "a session with a row is never a spare");
        assert!(recorded_spares(&e).is_empty());
    }

    /// The spare list is kept exact through drops and evictions.
    #[test]
    fn dropped_spares_are_no_longer_recorded() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, _host) = fake_engine(tmp.path());
        e.enable_prewarm();
        e.prewarm(Some(&tmp.path().to_string_lossy()), None).unwrap();
        await_spares(&e, 1);
        assert_eq!(recorded_spares(&e).len(), 1);
        e.drop_spares();
        assert!(recorded_spares(&e).is_empty());
        assert!(
            e.with_store(|st| st.get_config(&e.spares_key())).unwrap().is_none(),
            "an empty list leaves no key"
        );
    }

    #[test]
    fn supervision_names_a_shell_from_its_pane_until_renamed() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let s = new_default_shell(&e, tmp.path());
        let r = host_ref(&s);
        let facts = |command: &str, title: &str| crate::autotitle::PaneFacts {
            command: command.into(),
            path: Some("/work/api".into()),
            title: title.into(),
            hosts: vec!["mac".into()],
        };
        host.set_facts(&r, facts("zsh", "mac"));
        e.supervise_tick().unwrap();
        assert_eq!(e.get(&s.id).unwrap().unwrap().title, "api");
        host.set_facts(&r, facts("nvim", "notes.md"));
        e.supervise_tick().unwrap();
        assert_eq!(e.get(&s.id).unwrap().unwrap().title, "notes.md");
        // A rename pins: the pane no longer names it.
        let renamed = e.rename(&s.id, Some("deploys")).unwrap();
        assert!(renamed.title_pinned);
        host.set_facts(&r, facts("zsh", "mac"));
        e.supervise_tick().unwrap();
        assert_eq!(e.get(&s.id).unwrap().unwrap().title, "deploys");
        // Clearing it goes straight back to the live name.
        let back = e.rename(&s.id, Some("  ")).unwrap();
        assert_eq!((back.title.as_str(), back.title_pinned), ("api", false));
        assert!(e.rename("fs-nope", Some("x")).is_err());
    }

    #[test]
    fn a_shell_named_at_creation_keeps_its_name() {
        let tmp = tempfile::tempdir().unwrap();
        let (e, host) = fake_engine(tmp.path());
        let s = fake_shell(&e, tmp.path(), &["sh"]);
        host.set_facts(
            &host_ref(&s),
            crate::autotitle::PaneFacts {
                command: "vim".into(),
                ..Default::default()
            },
        );
        e.supervise_tick().unwrap();
        assert_eq!(e.get(&s.id).unwrap().unwrap().title, "t");
    }
}
