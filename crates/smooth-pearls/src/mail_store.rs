//! Machine-level agent mail + presence — SQLite at `~/.smooth/mail.db`.
//!
//! Pearl th-374f85 (ADR-010). Agent mail used to live in the per-repo Dolt
//! pearl store, which made the mailbox a function of *where you were standing*:
//! `find_dolt_dir()` walked up from the cwd, so two agents in two worktrees of
//! the same repo had two different, unconnected mailboxes. Dolt is also
//! single-writer, so a handful of concurrent agents wedged the whole store with
//! `Error 1105: database is read only`, and every send paid a ~0.7s cold boot
//! plus a git push.
//!
//! Agents are a property of the **machine**, not of a checkout, so mail now
//! lives in one SQLite file per machine. Sends are instant local writes and
//! concurrent writers just queue on SQLite's lock.
//!
//! The old [`crate::Mailbox`] / [`crate::AgentRegistry`] are untouched so
//! existing per-repo data stays readable; nothing is migrated (mail is
//! ephemeral coordination chatter).

use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Recipient name used for broadcast messages.
pub const BROADCAST: &str = "all";

/// How long a broadcast stays in anyone's inbox. Broadcasts are machine-wide
/// notices ("disk is full", "migration slot is free"); a week-old one is
/// noise, and every session that read it paid for it in context.
pub const BROADCAST_TTL_HOURS: i64 = 72;

/// The `WHERE` fragment selecting what `?1` may see: direct mail, plus
/// broadcasts sent after `?1` registered and inside [`BROADCAST_TTL_HOURS`].
///
/// Without the registration bound, every new handle (one per session) inherited
/// every broadcast ever sent: on 2026-10-03 a fresh session opened to 22 unread
/// notices dating back to 2026-08-17, and the Stop hook held it until they were
/// all acked (pearl th-41028a). `rename` keeps `registered_at`, so claiming a
/// handle doesn't reopen the backlog. An unregistered reader gets the TTL only.
///
/// The cutoff is inlined as a literal: it is our own RFC3339 rendering of
/// `Utc::now()`, never input, and it compares as text against `created_at`.
fn visible_to_agent_sql() -> String {
    let cutoff = (Utc::now() - chrono::Duration::hours(BROADCAST_TTL_HOURS)).to_rfc3339();
    format!(
        "(m.to_agent = ?1 OR (m.to_agent = '{BROADCAST}' AND m.created_at >= '{cutoff}' \
           AND m.created_at >= COALESCE((SELECT a.registered_at FROM agents a WHERE a.name = ?1), '')))"
    )
}

/// Presence state an agent publishes for itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AgentStatus {
    /// Registered, nothing in flight.
    #[default]
    Idle,
    /// Actively working a task.
    Working,
    /// Blocked on someone else (a human, another agent, CI).
    Waiting,
    /// Gone — set explicitly, or by the reaper when the pid is dead.
    Offline,
}

impl AgentStatus {
    /// The wire/storage spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Offline => "offline",
        }
    }
}

impl std::fmt::Display for AgentStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AgentStatus {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "idle" => Ok(Self::Idle),
            "working" => Ok(Self::Working),
            "waiting" => Ok(Self::Waiting),
            "offline" => Ok(Self::Offline),
            other => bail!("unknown agent status '{other}' (expected idle|working|waiting|offline)"),
        }
    }
}

/// What a message is *for*, so a receiving agent can triage without reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MessageKind {
    /// FYI, no reply expected.
    #[default]
    Note,
    /// Asks the recipient to do or answer something.
    Request,
    /// Answers an earlier request.
    Result,
    /// Transfers ownership of work.
    Handoff,
    /// Asks the recipient to stop what it's doing.
    Cancel,
}

impl MessageKind {
    /// Whether a BROADCAST of this kind wakes agents (see [`MailMessage::wakes`]).
    #[must_use]
    pub const fn wakes_as_broadcast(self) -> bool {
        matches!(self, Self::Request | Self::Handoff | Self::Cancel)
    }

    /// The wire/storage spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Request => "request",
            Self::Result => "result",
            Self::Handoff => "handoff",
            Self::Cancel => "cancel",
        }
    }
}

impl std::fmt::Display for MessageKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for MessageKind {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "note" => Ok(Self::Note),
            "request" => Ok(Self::Request),
            "result" => Ok(Self::Result),
            "handoff" => Ok(Self::Handoff),
            "cancel" => Ok(Self::Cancel),
            other => bail!("unknown message type '{other}' (expected note|request|result|handoff|cancel)"),
        }
    }
}

/// A registered agent identity plus the context it registered from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailAgent {
    /// Unique, caller-chosen handle (e.g. `fix-auth`, `pi-builder`).
    pub name: String,
    /// Harness/tool tag (`claude-code`, `opencode`, `shell`, …).
    pub harness: String,
    /// Short hostname the agent registered from. Constant for the local SQLite
    /// backend (everything is on this machine) and the whole point of the cloud
    /// one, where `list` spans boxes.
    #[serde(default)]
    pub machine: Option<String>,
    /// OS process id of the registering process, if known.
    pub pid: Option<i64>,
    /// Main repository directory the agent registered from.
    pub repo: Option<String>,
    /// Worktree root (differs from `repo` for linked worktrees).
    pub worktree: Option<String>,
    /// Checked-out branch at registration time.
    pub branch: Option<String>,
    /// Free-form "what I'm doing" published with `th agent status`.
    pub task: Option<String>,
    pub status: AgentStatus,
    pub registered_at: DateTime<Utc>,
    pub last_seen: DateTime<Utc>,
}

/// A single message. `read_at` is **per-recipient**: it is populated for the
/// agent whose inbox produced the row, and `None` everywhere else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailMessage {
    pub id: String,
    pub from_agent: String,
    /// Recipient agent name, or [`BROADCAST`] (`all`).
    pub to_agent: String,
    pub body: String,
    /// Root message id when this is a reply; `None` for a thread root.
    pub thread_id: Option<String>,
    #[serde(rename = "type")]
    pub kind: MessageKind,
    /// Higher = more urgent. 0 is the default.
    pub priority: i64,
    pub created_at: DateTime<Utc>,
    /// Monotonic per-store insert order.
    pub seq: i64,
    /// When the querying agent acked it, if it has.
    pub read_at: Option<DateTime<Utc>>,
}

impl MailMessage {
    /// The id that identifies this message's thread (its own id when it is the
    /// root, else the root it replied under).
    #[must_use]
    pub fn thread_root(&self) -> &str {
        self.thread_id.as_deref().unwrap_or(&self.id)
    }

    /// Should this message wake an idle agent? Anything addressed to it by
    /// name does, and so does a broadcast that asks for action
    /// (request/handoff/cancel). Broadcast notes and results are FYIs: they
    /// stay readable in the inbox but never wake a watcher or nudge a session.
    #[must_use]
    pub fn wakes(&self) -> bool {
        self.to_agent != BROADCAST || self.kind.wakes_as_broadcast()
    }
}

/// How alike two handles are: the number of `-`-separated words they share, or
/// a match when one contains the other. `None` when they have nothing in common.
fn similarity(a: &str, b: &str) -> Option<usize> {
    let shared = a.split('-').filter(|w| w.len() > 1 && b.split('-').any(|x| x == *w)).count();
    let shared = if a.contains(b) || b.contains(a) { shared + 2 } else { shared };
    (shared > 0).then_some(shared)
}

/// Where the mail database lives: `$SMOOTH_MAIL_DB`, else `~/.smooth/mail.db`.
#[must_use]
pub fn default_path() -> PathBuf {
    if let Some(p) = std::env::var_os("SMOOTH_MAIL_DB") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    dirs_next::home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".smooth").join("mail.db")
}

pub(crate) fn now() -> String {
    Utc::now().to_rfc3339()
}

pub(crate) fn parse_dt(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).map_or_else(|_| Utc::now(), |d| d.with_timezone(&Utc))
}

pub(crate) fn parse_opt_dt(s: Option<&str>) -> Option<DateTime<Utc>> {
    s.and_then(|v| DateTime::parse_from_rfc3339(v).ok()).map(|d| d.with_timezone(&Utc))
}

fn generate_id() -> String {
    format!("msg-{}", &Uuid::new_v4().simple().to_string()[..8])
}

/// Is `pid` a live process on this machine?
///
/// ponytail: shells out to `kill -0` because `unsafe_code = "forbid"` rules out
/// calling `libc::kill` directly and no process crate is in the tree. One fork
/// per registered agent, only on `list()`. Swap for `nix`/`sysinfo` if the
/// roster ever gets big enough to notice.
fn pid_alive(pid: i64) -> bool {
    if pid <= 0 {
        return false;
    }
    if cfg!(not(unix)) {
        // No cheap liveness check — assume alive rather than reap wrongly.
        return true;
    }
    // In a sandbox this can't ask about others' processes, or can't run at all.
    // Only a clear "no such process" counts, or one sandboxed agent's look
    // around would mark everybody offline.
    std::process::Command::new("kill")
        .arg("-0")
        .arg(pid.to_string())
        .env("LC_ALL", "C")
        .stdout(std::process::Stdio::null())
        .output()
        .map_or(true, |o| o.status.success() || !is_gone(&String::from_utf8_lossy(&o.stderr)))
}

/// What `kill` says when there is no such process.
fn is_gone(said: &str) -> bool {
    said.to_lowercase().contains("no such process")
}

/// `git rev-parse` context of `cwd`: (repo root, worktree root, branch).
/// All-`None` outside a repo or without git — never an error.
fn git_context(cwd: &Path) -> (Option<String>, Option<String>, Option<String>) {
    let run = |args: &[&str]| -> Option<Vec<String>> {
        let out = std::process::Command::new("git").args(args).current_dir(cwd).output().ok()?;
        if !out.status.success() {
            return None;
        }
        Some(
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect(),
        )
    };
    let paths = run(&["rev-parse", "--show-toplevel", "--path-format=absolute", "--git-common-dir"]).unwrap_or_default();
    let worktree = paths.first().cloned();
    // `--git-common-dir` points at the MAIN repo's `.git`, so its parent is the
    // main checkout even when we're standing in a linked worktree.
    let repo = paths
        .get(1)
        .map(PathBuf::from)
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .map(|p| p.to_string_lossy().into_owned())
        .or_else(|| worktree.clone());
    let branch = run(&["rev-parse", "--abbrev-ref", "HEAD"]).and_then(|v| v.into_iter().next());
    (repo, worktree, branch)
}

/// This machine's short hostname, resolved once.
///
/// ponytail: one `hostname` fork per process, memoised. Only used to stamp
/// `machine` at register time, so it is never on a hot path.
pub fn short_hostname() -> String {
    static HOST: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HOST.get_or_init(|| {
        let raw = std::process::Command::new("hostname")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "local".to_string());
        raw.split('.').next().unwrap_or(&raw).to_string()
    })
    .clone()
}

const AGENT_COLS: &str = "name, harness, pid, repo, worktree, branch, task, status, registered_at, last_seen, machine";

fn row_to_agent(row: &Row<'_>) -> rusqlite::Result<MailAgent> {
    let status: String = row.get(7)?;
    Ok(MailAgent {
        name: row.get(0)?,
        harness: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
        pid: row.get(2)?,
        repo: row.get(3)?,
        worktree: row.get(4)?,
        branch: row.get(5)?,
        task: row.get(6)?,
        status: status.parse().unwrap_or(AgentStatus::Idle),
        registered_at: parse_dt(&row.get::<_, String>(8)?),
        last_seen: parse_dt(&row.get::<_, String>(9)?),
        machine: row.get(10)?,
    })
}

const MSG_COLS: &str = "m.id, m.from_agent, m.to_agent, m.body, m.thread_id, m.type, m.priority, m.created_at, m.seq";

fn row_to_message(row: &Row<'_>, read_at: Option<&str>) -> rusqlite::Result<MailMessage> {
    let kind: String = row.get(5)?;
    Ok(MailMessage {
        id: row.get(0)?,
        from_agent: row.get(1)?,
        to_agent: row.get(2)?,
        body: row.get(3)?,
        thread_id: row.get::<_, Option<String>>(4)?.filter(|s| !s.is_empty()),
        kind: kind.parse().unwrap_or(MessageKind::Note),
        priority: row.get(6)?,
        created_at: parse_dt(&row.get::<_, String>(7)?),
        seq: row.get(8)?,
        read_at: parse_opt_dt(read_at),
    })
}

/// The machine-level agent mail + presence store.
///
/// Not `Sync` (it owns a `rusqlite::Connection`) — open one per thread or
/// process; SQLite's own locking is what makes concurrent writers safe.
pub struct MailStore {
    pub(crate) conn: Connection,
}

impl MailStore {
    /// Open (creating if needed) the store at [`default_path`].
    ///
    /// # Errors
    /// Returns an error if the file can't be created or the schema can't be
    /// applied.
    pub fn open_default() -> Result<Self> {
        Self::open(&default_path())
    }

    /// Open (creating if needed) the store at `path`.
    ///
    /// # Errors
    /// Returns an error if the file can't be created or the schema can't be
    /// applied.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        }
        let conn = Connection::open(path).with_context(|| format!("open mail db {}", path.display()))?;
        // WAL so a reader (a `th msg watch` poll) never blocks a writer; the
        // busy timeout is what turns concurrent sends into a queue instead of
        // an error. Both are best-effort: a filesystem that can't do WAL still
        // works, just with coarser locking.
        let _ = conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;");
        conn.busy_timeout(std::time::Duration::from_secs(10)).context("set busy_timeout")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS agents (
                 name          TEXT PRIMARY KEY,
                 harness       TEXT,
                 pid           INTEGER,
                 repo          TEXT,
                 worktree      TEXT,
                 branch        TEXT,
                 task          TEXT,
                 status        TEXT NOT NULL DEFAULT 'idle',
                 registered_at TEXT NOT NULL,
                 last_seen     TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS messages (
                 seq        INTEGER PRIMARY KEY AUTOINCREMENT,
                 id         TEXT NOT NULL UNIQUE,
                 from_agent TEXT NOT NULL,
                 to_agent   TEXT NOT NULL,
                 body       TEXT NOT NULL,
                 thread_id  TEXT,
                 type       TEXT NOT NULL DEFAULT 'note',
                 priority   INTEGER NOT NULL DEFAULT 0,
                 created_at TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS messages_to_idx ON messages(to_agent);
             CREATE INDEX IF NOT EXISTS messages_thread_idx ON messages(thread_id);
             CREATE TABLE IF NOT EXISTS message_reads (
                 message_id TEXT NOT NULL,
                 agent      TEXT NOT NULL,
                 read_at    TEXT NOT NULL,
                 PRIMARY KEY (message_id, agent)
             );
             CREATE TABLE IF NOT EXISTS user_messages (
                 message_id TEXT PRIMARY KEY
             );
             CREATE TABLE IF NOT EXISTS agent_aliases (
                 old_name TEXT PRIMARY KEY,
                 new_name TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS agent_starts (
                 agent      TEXT PRIMARY KEY,
                 started_by TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS mail_watch_offsets (
                 agent      TEXT PRIMARY KEY,
                 last_seq   INTEGER NOT NULL DEFAULT 0
             );",
        )
        .context("apply mail schema")?;
        conn.execute_batch(crate::team_store::SCHEMA).context("apply team schema")?;
        // SQLite has no `ADD COLUMN IF NOT EXISTS`, and `CREATE TABLE IF NOT
        // EXISTS` won't widen a table that already exists — so a column added
        // after the first release has to heal on open. Ignoring the duplicate
        // error is the whole migration.
        let _ = conn.execute("ALTER TABLE agents ADD COLUMN machine TEXT", []);
        let _ = conn.execute("ALTER TABLE agents ADD COLUMN session_id TEXT", []);
        let _ = conn.execute("ALTER TABLE teams ADD COLUMN project TEXT", []);
        Ok(Self { conn })
    }

    // ── Agents ─────────────────────────────────────────────────────

    /// Register (or resume) an agent by name. Idempotent: an existing handle
    /// keeps its mail, its `task`, and any non-`offline` status; only the
    /// harness/pid/git context and `last_seen` are refreshed.
    ///
    /// Git context (repo / worktree / branch) is sniffed from `cwd`,
    /// best-effort.
    ///
    /// # Errors
    /// Returns an error if `name` is empty or the write fails.
    pub fn register(&self, name: &str, harness: &str, pid: Option<i64>, cwd: &Path) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            bail!("agent name must not be empty");
        }
        let (repo, worktree, branch) = git_context(cwd);
        // Outside a repo the folder itself is what a resumed session needs.
        let worktree = worktree.or_else(|| std::path::absolute(cwd).ok().map(|p| p.to_string_lossy().into_owned()));
        let ts = now();
        self.conn
            .execute(
                "INSERT INTO agents (name, harness, pid, repo, worktree, branch, status, registered_at, last_seen, machine)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'idle', ?7, ?7, ?8)
                 ON CONFLICT(name) DO UPDATE SET
                     harness   = excluded.harness,
                     pid       = excluded.pid,
                     repo      = excluded.repo,
                     worktree  = excluded.worktree,
                     branch    = excluded.branch,
                     machine   = excluded.machine,
                     last_seen = excluded.last_seen,
                     status    = CASE WHEN agents.status = 'offline' THEN 'idle' ELSE agents.status END",
                params![name, harness.trim(), pid, repo, worktree, branch, ts, short_hostname()],
            )
            .context("register agent")?;
        // Someone holds this name again, so mail for it is theirs.
        self.conn.execute("DELETE FROM agent_aliases WHERE old_name = ?1", params![name])?;
        Ok(())
    }

    /// Record which harness session currently runs as `name`, so a sender can
    /// push into it (`codex queue --thread <id>`). No-op if unregistered.
    ///
    /// # Errors
    /// Returns an error if the write fails.
    pub fn set_session(&self, name: &str, session_id: &str) -> Result<()> {
        self.conn
            .execute("UPDATE agents SET session_id = ?1 WHERE name = ?2", params![session_id.trim(), name.trim()])
            .context("record agent session")?;
        Ok(())
    }

    /// Record which agent started `name`; `None` for the person. By name and not
    /// in `agents`: some harnesses register only once they run.
    ///
    /// # Errors
    /// Returns an error if the write fails.
    pub fn set_started_by(&self, name: &str, by: Option<&str>) -> Result<()> {
        let name = name.trim();
        match by.map(str::trim).filter(|b| !b.is_empty() && *b != name) {
            Some(by) => self
                .conn
                .execute("INSERT OR REPLACE INTO agent_starts (agent, started_by) VALUES (?1, ?2)", params![name, by]),
            None => self.conn.execute("DELETE FROM agent_starts WHERE agent = ?1", params![name]),
        }
        .context("record who started an agent")?;
        Ok(())
    }

    /// Agent → the agent that started it.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn starters(&self) -> Result<std::collections::HashMap<String, String>> {
        let mut stmt = self.conn.prepare("SELECT agent, started_by FROM agent_starts")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// The harness session last recorded for `name`.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn session_of(&self, name: &str) -> Result<Option<String>> {
        let id: Option<Option<String>> = self
            .conn
            .query_row("SELECT session_id FROM agents WHERE name = ?1", params![name.trim()], |r| r.get(0))
            .optional()?;
        Ok(id.flatten().filter(|s| !s.is_empty()))
    }

    /// Turn what a sender typed into the name mail should go to.
    ///
    /// Accepts `th:<name>` and `@<name>` (the statusline printed `th:<name>`,
    /// and 52 messages were sent to that literal string), and follows renames,
    /// so a name noted before its owner ran `th agent claim` still reaches it.
    /// A name that isn't registered but has sent mail is a real mailbox too
    /// (`user@host` never registers).
    ///
    /// # Errors
    /// Returns an error naming the closest known agents when nobody has ever
    /// used the name: a message there would never be read.
    pub fn resolve_recipient(&self, typed: &str) -> Result<String> {
        let typed = typed.trim();
        if typed == BROADCAST || self.is_mailbox(typed)? {
            return Ok(typed.to_string());
        }
        let bare = typed.trim_start_matches('@');
        let bare = bare.strip_prefix("th:").unwrap_or(bare).trim();
        if bare.is_empty() {
            bail!("missing recipient name");
        }
        if bare == BROADCAST || self.is_mailbox(bare)? {
            return Ok(bare.to_string());
        }
        let alias: Option<String> = self
            .conn
            .query_row("SELECT new_name FROM agent_aliases WHERE old_name = ?1", params![bare], |r| r.get(0))
            .optional()?;
        if let Some(name) = alias {
            return Ok(name);
        }
        let mut near: Vec<(usize, String)> = self
            .list_agents()?
            .into_iter()
            .filter(|a| a.status != AgentStatus::Offline)
            .filter_map(|a| similarity(bare, &a.name).map(|n| (n, a.name)))
            .collect();
        near.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let near: Vec<String> = near.into_iter().take(3).map(|(_, n)| n).collect();
        if near.is_empty() {
            bail!("no agent is called '{bare}', so nothing was sent. `th agent list` shows who is around.");
        }
        bail!("no agent is called '{bare}', so nothing was sent. Did you mean: {}?", near.join(", "));
    }

    /// Is `name` registered, or has it ever sent mail?
    fn is_mailbox(&self, name: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM agents WHERE name = ?1) OR EXISTS(SELECT 1 FROM messages WHERE from_agent = ?1)",
            params![name],
            |r| r.get(0),
        )?)
    }

    /// Refresh an agent's `last_seen` (heartbeat). No-op if unregistered. One that
    /// was marked offline is back: only a running session has a heartbeat.
    ///
    /// # Errors
    /// Returns an error if the write fails.
    pub fn touch(&self, name: &str) -> Result<()> {
        self.conn
            .execute(
                "UPDATE agents SET last_seen = ?1, status = CASE WHEN status = 'offline' THEN 'idle' ELSE status END WHERE name = ?2",
                params![now(), name.trim()],
            )
            .context("touch agent")?;
        Ok(())
    }

    /// Rename a handle, carrying its mail (inbound, outbound, and read state)
    /// with it.
    ///
    /// # Errors
    /// Returns an error if `new` is empty, `old` isn't registered, `new` is
    /// already taken, or a write fails.
    pub fn rename(&self, old: &str, new: &str) -> Result<()> {
        let (old, new) = (old.trim(), new.trim());
        if new.is_empty() {
            bail!("new agent name must not be empty");
        }
        if old == new {
            return Ok(());
        }
        if self.get_agent(old)?.is_none() {
            bail!("agent '{old}' is not registered");
        }
        if self.get_agent(new)?.is_some() {
            bail!("agent '{new}' already exists — pick a different handle");
        }
        let tx = self.conn.unchecked_transaction().context("begin rename")?;
        tx.execute("UPDATE agents SET name = ?1, last_seen = ?2 WHERE name = ?3", params![new, now(), old])?;
        tx.execute("UPDATE messages SET to_agent = ?1 WHERE to_agent = ?2", params![new, old])?;
        // Leave a forwarding address: others may still know the old name.
        tx.execute("DELETE FROM agent_aliases WHERE old_name = ?1", params![new])?;
        tx.execute("UPDATE agent_aliases SET new_name = ?1 WHERE new_name = ?2", params![new, old])?;
        tx.execute("INSERT OR REPLACE INTO agent_aliases (old_name, new_name) VALUES (?1, ?2)", params![old, new])?;
        tx.execute("UPDATE messages SET from_agent = ?1 WHERE from_agent = ?2", params![new, old])?;
        tx.execute("UPDATE message_reads SET agent = ?1 WHERE agent = ?2", params![new, old])?;
        tx.execute("UPDATE mail_watch_offsets SET agent = ?1 WHERE agent = ?2", params![new, old])?;
        tx.execute("DELETE FROM agent_starts WHERE agent = ?1", params![new])?;
        tx.execute("UPDATE agent_starts SET agent = ?1 WHERE agent = ?2", params![new, old])?;
        tx.execute("UPDATE agent_starts SET started_by = ?1 WHERE started_by = ?2", params![new, old])?;
        tx.execute("UPDATE teams SET leader = ?1 WHERE leader = ?2", params![new, old])?;
        tx.execute("UPDATE team_members SET agent = ?1 WHERE agent = ?2", params![new, old])?;
        tx.commit().context("commit rename")?;
        Ok(())
    }

    /// Publish presence. `task` of `Some("")` clears the task; `None` leaves it.
    ///
    /// # Errors
    /// Returns an error if `name` isn't registered or the write fails.
    pub fn set_status(&self, name: &str, status: AgentStatus, task: Option<&str>) -> Result<()> {
        let name = name.trim();
        let changed = match task {
            Some(t) => {
                let t = t.trim();
                let t = if t.is_empty() { None } else { Some(t) };
                self.conn.execute(
                    "UPDATE agents SET status = ?1, task = ?2, last_seen = ?3 WHERE name = ?4",
                    params![status.as_str(), t, now(), name],
                )?
            }
            None => self.conn.execute(
                "UPDATE agents SET status = ?1, last_seen = ?2 WHERE name = ?3",
                params![status.as_str(), now(), name],
            )?,
        };
        if changed == 0 {
            bail!("agent '{name}' is not registered — run `th agent register` first");
        }
        Ok(())
    }

    /// Every registered agent, most-recently-seen first. Reaps first: any agent
    /// whose recorded pid is no longer alive on this machine is flipped to
    /// `offline`, so a crashed session stops looking online forever.
    ///
    /// # Errors
    /// Returns an error if a query or the reap write fails.
    pub fn list_agents(&self) -> Result<Vec<MailAgent>> {
        self.reap()?;
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {AGENT_COLS} FROM agents ORDER BY last_seen DESC, name ASC"))?;
        let rows = stmt.query_map([], row_to_agent)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Fetch one agent by name.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn get_agent(&self, name: &str) -> Result<Option<MailAgent>> {
        let mut stmt = self.conn.prepare(&format!("SELECT {AGENT_COLS} FROM agents WHERE name = ?1"))?;
        Ok(stmt.query_row(params![name.trim()], row_to_agent).optional()?)
    }

    /// Forget an agent that never got going. Its mail, if any, stays.
    ///
    /// # Errors
    /// Returns an error if the write fails.
    pub fn remove_agent(&self, name: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM agents WHERE name = ?1", params![name.trim()])
            .context("remove agent")?;
        self.set_started_by(name, None)?;
        Ok(())
    }

    /// Mark agents with dead pids offline. Returns how many were reaped.
    ///
    /// # Errors
    /// Returns an error if a query or write fails.
    pub fn reap(&self) -> Result<usize> {
        let dead: Vec<String> = {
            let mut stmt = self
                .conn
                .prepare("SELECT name, pid FROM agents WHERE pid IS NOT NULL AND status != 'offline'")?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows.into_iter().filter(|(_, pid)| !pid_alive(*pid)).map(|(name, _)| name).collect()
        };
        for name in &dead {
            self.conn.execute("UPDATE agents SET status = 'offline' WHERE name = ?1", params![name])?;
        }
        Ok(dead.len())
    }

    // ── Mail ───────────────────────────────────────────────────────

    /// Send what the person themself wrote, and keep a record of that. The text
    /// of a message proves nothing: any agent can write "from your user".
    ///
    /// # Errors
    /// As [`Self::send`].
    pub fn send_from_user(&self, from: &str, to: &str, body: &str) -> Result<String> {
        // Together, so that it is never delivered without its mark.
        let tx = self.conn.unchecked_transaction()?;
        let id = self.send(from, to, body, MessageKind::Request, 0, None)?;
        tx.execute("INSERT INTO user_messages (message_id) VALUES (?1)", params![id])?;
        tx.commit()?;
        Ok(id)
    }

    /// Did the person write this message, by th's own record?
    ///
    /// # Errors
    /// Returns an error if the store can't be read.
    pub fn is_from_user(&self, id: &str) -> Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT EXISTS(SELECT 1 FROM user_messages WHERE message_id = ?1)", params![id], |r| r.get(0))?)
    }

    /// Send a message. `to` is a recipient handle or [`BROADCAST`]. Returns the
    /// new message id.
    ///
    /// # Errors
    /// Returns an error if `from`/`to`/`body` are empty or the write fails.
    pub fn send(&self, from: &str, to: &str, body: &str, kind: MessageKind, priority: i64, thread_id: Option<&str>) -> Result<String> {
        let (from, to, body) = (from.trim(), to.trim(), body.trim());
        if from.is_empty() || to.is_empty() {
            bail!("message sender and recipient must not be empty");
        }
        if body.is_empty() {
            bail!("message body must not be empty");
        }
        let id = generate_id();
        self.conn
            .execute(
                "INSERT INTO messages (id, from_agent, to_agent, body, thread_id, type, priority, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![id, from, to, body, thread_id, kind.as_str(), priority, now()],
            )
            .context("insert message")?;
        Ok(id)
    }

    /// Messages addressed to `agent` (plus broadcasts), oldest first. Unread
    /// means "no ack row for **this** agent", so a broadcast is unread for
    /// everyone until each acks it individually.
    ///
    /// An agent never sees its own sends (otherwise every broadcast bounces
    /// straight back into the sender's watcher).
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn inbox(&self, agent: &str, unread_only: bool, limit: usize) -> Result<Vec<MailMessage>> {
        let agent = agent.trim();
        let unread = if unread_only { "AND r.read_at IS NULL" } else { "" };
        let visible = visible_to_agent_sql();
        let sql = format!(
            "SELECT {MSG_COLS}, r.read_at
             FROM messages m
             LEFT JOIN message_reads r ON r.message_id = m.id AND r.agent = ?1
             WHERE {visible} AND m.from_agent != ?1 {unread}
             ORDER BY m.priority DESC, m.seq ASC
             LIMIT ?2"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![agent, i64::try_from(limit).unwrap_or(i64::MAX)], |r| {
                let read_at = r.get::<_, Option<String>>(9)?;
                row_to_message(r, read_at.as_deref())
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Messages addressed to `agent` (or broadcast) with `seq` strictly greater
    /// than `after_seq`, oldest first — the peek query behind `th msg watch`'s
    /// `--peek` watermark mode.
    ///
    /// Unlike [`MailStore::inbox`], a watcher tracks its position by `seq`, so
    /// this neither depends on nor mutates ack state: a machine consumer can
    /// react to a message without acking it (reading is not acking — the caller
    /// decides when a message has actually been handled). Optional `from` /
    /// `kind` narrow the stream to one sender or one message type. `read_at` is
    /// still populated for this agent, for callers that want to show it.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn inbox_since(&self, agent: &str, after_seq: i64, from: Option<&str>, kind: Option<MessageKind>, limit: usize) -> Result<Vec<MailMessage>> {
        let agent = agent.trim();
        let from = from.map(str::trim);
        let kind = kind.map(MessageKind::as_str);
        let visible = visible_to_agent_sql();
        let sql = format!(
            "SELECT {MSG_COLS}, r.read_at
             FROM messages m
             LEFT JOIN message_reads r ON r.message_id = m.id AND r.agent = ?1
             WHERE {visible} AND m.from_agent != ?1
               AND m.seq > ?2
               AND (?3 IS NULL OR m.from_agent = ?3)
               AND (?4 IS NULL OR m.type = ?4)
             ORDER BY m.seq ASC
             LIMIT ?5"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![agent, after_seq, from, kind, i64::try_from(limit).unwrap_or(i64::MAX)], |r| {
                let read_at = r.get::<_, Option<String>>(9)?;
                row_to_message(r, read_at.as_deref())
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The current maximum message `seq` in the store, or 0 when it is empty —
    /// the starting watermark for a `--peek` watcher that wants only mail that
    /// arrives from now on.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn max_seq(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM messages", [], |r| r.get(0))?)
    }

    /// Return the durable watcher position for an agent (zero on first use).
    ///
    /// # Errors
    /// Returns an error if the offset cannot be read or initialized.
    pub fn watch_offset(&self, agent: &str) -> Result<i64> {
        let agent = agent.trim();
        self.conn
            .execute("INSERT OR IGNORE INTO mail_watch_offsets (agent, last_seq) VALUES (?1, 0)", [agent])?;
        Ok(self
            .conn
            .query_row("SELECT last_seq FROM mail_watch_offsets WHERE agent = ?1", [agent], |r| r.get(0))?)
    }

    /// Advance an agent's durable watcher position monotonically.
    ///
    /// # Errors
    /// Returns an error if the offset cannot be stored.
    pub fn advance_watch_offset(&self, agent: &str, seq: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO mail_watch_offsets (agent, last_seq) VALUES (?1, ?2)
             ON CONFLICT(agent) DO UPDATE SET last_seq = MAX(last_seq, excluded.last_seq)",
            params![agent.trim(), seq],
        )?;
        Ok(())
    }

    /// Messages sent by `agent`, newest first.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn sent(&self, agent: &str, limit: usize) -> Result<Vec<MailMessage>> {
        let sql = format!("SELECT {MSG_COLS} FROM messages m WHERE m.from_agent = ?1 ORDER BY m.seq DESC LIMIT ?2");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![agent.trim(), i64::try_from(limit).unwrap_or(i64::MAX)], |r| row_to_message(r, None))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Fetch one message by id. `read_at` is always `None` (it is per-recipient
    /// — use [`MailStore::inbox`] when you need it).
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn get_message(&self, id: &str) -> Result<Option<MailMessage>> {
        let sql = format!("SELECT {MSG_COLS} FROM messages m WHERE m.id = ?1");
        let mut stmt = self.conn.prepare(&sql)?;
        Ok(stmt.query_row(params![id.trim()], |r| row_to_message(r, None)).optional()?)
    }

    /// A thread (root plus replies), oldest first.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn thread(&self, root_id: &str) -> Result<Vec<MailMessage>> {
        let sql = format!("SELECT {MSG_COLS} FROM messages m WHERE m.id = ?1 OR m.thread_id = ?1 ORDER BY m.seq ASC");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![root_id.trim()], |r| row_to_message(r, None))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Acknowledge (mark read) one message for `agent`. Idempotent.
    ///
    /// # Errors
    /// Returns an error if the message doesn't exist or the write fails.
    pub fn ack(&self, agent: &str, message_id: &str) -> Result<()> {
        let message_id = message_id.trim();
        if self.get_message(message_id)?.is_none() {
            bail!("no message {message_id}");
        }
        self.conn
            .execute(
                "INSERT OR IGNORE INTO message_reads (message_id, agent, read_at) VALUES (?1, ?2, ?3)",
                params![message_id, agent.trim(), now()],
            )
            .context("ack message")?;
        Ok(())
    }

    /// Acknowledge every unread message for `agent`. Returns how many.
    ///
    /// # Errors
    /// Returns an error if a query or write fails.
    pub fn ack_all(&self, agent: &str) -> Result<usize> {
        let unread = self.inbox(agent, true, usize::MAX)?;
        for m in &unread {
            self.ack(agent, &m.id)?;
        }
        Ok(unread.len())
    }

    /// How many unread messages `agent` has.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn unread_count(&self, agent: &str) -> Result<usize> {
        let visible = visible_to_agent_sql();
        let n: i64 = self.conn.query_row(
            &format!(
                "SELECT COUNT(*) FROM messages m
                 LEFT JOIN message_reads r ON r.message_id = m.id AND r.agent = ?1
                 WHERE {visible} AND m.from_agent != ?1 AND r.read_at IS NULL"
            ),
            params![agent.trim()],
            |r| r.get(0),
        )?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    /// How many unread messages were addressed to `agent` by name, leaving
    /// broadcasts out. This is what may hold a session open: a broadcast is
    /// an FYI, while direct mail is someone waiting on this agent.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn unread_direct_count(&self, agent: &str) -> Result<usize> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM messages m
             LEFT JOIN message_reads r ON r.message_id = m.id AND r.agent = ?1
             WHERE m.to_agent = ?1 AND m.from_agent != ?1 AND r.read_at IS NULL",
            params![agent.trim()],
            |r| r.get(0),
        )?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    /// How many unread messages should wake `agent` (see
    /// [`MailMessage::wakes`]): direct mail plus broadcast
    /// request/handoff/cancel. Broadcast notes and results are left out.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn unread_wake_count(&self, agent: &str) -> Result<usize> {
        let visible = visible_to_agent_sql();
        let n: i64 = self.conn.query_row(
            &format!(
                "SELECT COUNT(*) FROM messages m
                 LEFT JOIN message_reads r ON r.message_id = m.id AND r.agent = ?1
                 WHERE {visible} AND m.from_agent != ?1 AND r.read_at IS NULL
                   AND (m.to_agent = ?1 OR m.type IN ('request', 'handoff', 'cancel'))"
            ),
            params![agent.trim()],
            |r| r.get(0),
        )?;
        Ok(usize::try_from(n).unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn store() -> (TempDir, MailStore) {
        let tmp = TempDir::new().unwrap();
        let db = tmp.path().join("mail.db");
        let s = MailStore::open(&db).expect("open");
        (tmp, s)
    }

    #[test]
    fn recipients_resolve_through_prefixes_and_renames() {
        let (_t, s) = store();
        reg(&s, "cc-repo-1234");
        assert_eq!(s.resolve_recipient("all").unwrap(), "all");
        assert_eq!(s.resolve_recipient("th:cc-repo-1234").unwrap(), "cc-repo-1234");
        assert_eq!(s.resolve_recipient(" @cc-repo-1234 ").unwrap(), "cc-repo-1234");
        s.rename("cc-repo-1234", "fix-auth").unwrap();
        s.rename("fix-auth", "fix-login").unwrap();
        for old in ["cc-repo-1234", "th:cc-repo-1234", "fix-auth"] {
            assert_eq!(s.resolve_recipient(old).unwrap(), "fix-login", "{old}");
        }
        // Renaming back must not leave a loop.
        s.rename("fix-login", "fix-auth").unwrap();
        assert_eq!(s.resolve_recipient("fix-auth").unwrap(), "fix-auth");
        assert_eq!(s.resolve_recipient("fix-login").unwrap(), "fix-auth");
        // A new owner of an old name gets that name's mail.
        reg(&s, "fix-login");
        assert_eq!(s.resolve_recipient("fix-login").unwrap(), "fix-login");
    }

    #[test]
    fn an_unknown_recipient_is_refused_with_suggestions() {
        let (_t, s) = store();
        reg(&s, "fix-auth-refresh");
        let e = s.resolve_recipient("fix-auth").unwrap_err().to_string();
        assert!(e.contains("nothing was sent") && e.contains("fix-auth-refresh"), "{e}");
        let e = s.resolve_recipient("zebra").unwrap_err().to_string();
        assert!(e.contains("th agent list"), "{e}");
        assert!(s.resolve_recipient("th:").is_err());
        // Never registered, but it writes mail, so it can be answered.
        s.send("brent@laptop", "fix-auth-refresh", "hi", MessageKind::Note, 0, None).unwrap();
        assert_eq!(s.resolve_recipient("brent@laptop").unwrap(), "brent@laptop");
    }

    #[test]
    fn a_session_id_is_recorded_and_follows_a_rename() {
        let (_t, s) = store();
        reg(&s, "a");
        assert_eq!(s.session_of("a").unwrap(), None);
        s.set_session("a", "thread-1").unwrap();
        s.rename("a", "b").unwrap();
        assert_eq!(s.session_of("b").unwrap().as_deref(), Some("thread-1"));
        assert_eq!(s.session_of("nobody").unwrap(), None);
    }

    #[test]
    fn who_started_an_agent_is_kept_through_renames() {
        let (_t, s) = store();
        reg(&s, "lead");
        // Before it registers, as Codex does.
        s.set_started_by("helper", Some("lead")).unwrap();
        reg(&s, "helper");
        s.rename("helper", "ux").unwrap();
        s.rename("lead", "app").unwrap();
        assert_eq!(s.starters().unwrap(), [("ux".to_string(), "app".to_string())].into());
        // The name is used again, this time by the person; nobody starts itself.
        s.set_started_by("ux", None).unwrap();
        s.set_started_by("app", Some("app")).unwrap();
        assert!(s.starters().unwrap().is_empty());
        s.set_started_by("ux", Some("app")).unwrap();
        s.remove_agent("ux").unwrap();
        assert!(s.starters().unwrap().is_empty());
    }

    fn reg(s: &MailStore, name: &str) {
        s.register(name, "shell", Some(i64::from(std::process::id())), Path::new(".")).unwrap();
    }

    #[test]
    fn status_and_kind_round_trip() {
        for s in ["idle", "working", "waiting", "offline"] {
            assert_eq!(s.parse::<AgentStatus>().unwrap().as_str(), s);
        }
        for k in ["note", "request", "result", "handoff", "cancel"] {
            assert_eq!(k.parse::<MessageKind>().unwrap().as_str(), k);
        }
        assert_eq!("  WORKING ".parse::<AgentStatus>().unwrap(), AgentStatus::Working);
        assert!("bogus".parse::<AgentStatus>().is_err());
        assert!("bogus".parse::<MessageKind>().is_err());
    }

    #[test]
    fn register_upserts_and_keeps_context() {
        let (_t, s) = store();
        s.register("a", "claude-code", Some(42), Path::new(".")).unwrap();
        s.register("a", "opencode", Some(43), Path::new(".")).unwrap();
        let all = s.list_agents().unwrap();
        assert_eq!(all.len(), 1, "re-register must not duplicate");
        let a = s.get_agent("a").unwrap().unwrap();
        assert_eq!(a.harness, "opencode");
        assert_eq!(a.pid, Some(43));
        // Running inside the smooth repo, so git context should resolve.
        assert!(a.worktree.is_some(), "worktree should be sniffed from cwd");
        assert!(a.branch.is_some(), "branch should be sniffed from cwd");
        assert_eq!(a.machine.as_deref(), Some(short_hostname().as_str()));
    }

    /// A store created before `machine` existed must widen on open, not die —
    /// SQLite has no `ADD COLUMN IF NOT EXISTS`, and `CREATE TABLE IF NOT
    /// EXISTS` silently leaves an existing narrow table alone.
    #[test]
    fn an_older_store_gains_the_machine_column_on_open() {
        let tmp = TempDir::new().unwrap();
        let db = tmp.path().join("mail.db");
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE agents (
                     name TEXT PRIMARY KEY, harness TEXT, pid INTEGER, repo TEXT, worktree TEXT,
                     branch TEXT, task TEXT, status TEXT NOT NULL DEFAULT 'idle',
                     registered_at TEXT NOT NULL, last_seen TEXT NOT NULL);
                 INSERT INTO agents (name, harness, status, registered_at, last_seen)
                 VALUES ('legacy', 'shell', 'idle', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
            )
            .unwrap();
        }
        let s = MailStore::open(&db).expect("open must heal the schema");
        let legacy = s.get_agent("legacy").unwrap().expect("existing row survives");
        assert_eq!(legacy.machine, None, "pre-existing rows have no machine, and that is fine");
        reg(&s, "fresh");
        assert!(s.get_agent("fresh").unwrap().unwrap().machine.is_some());
    }

    #[test]
    fn short_hostname_has_no_domain_and_is_never_empty() {
        let h = short_hostname();
        assert!(!h.is_empty());
        assert!(!h.contains('.'), "should be the short name, got {h}");
    }

    #[test]
    fn register_empty_name_rejected() {
        let (_t, s) = store();
        assert!(s.register("   ", "shell", None, Path::new(".")).is_err());
    }

    #[test]
    fn register_resumes_without_clobbering_state() {
        let (_t, s) = store();
        reg(&s, "a");
        reg(&s, "peer");
        s.set_status("a", AgentStatus::Working, Some("shipping th-374f85")).unwrap();
        s.send("peer", "a", "hello", MessageKind::Note, 0, None).unwrap();

        reg(&s, "a"); // resume by name
        let a = s.get_agent("a").unwrap().unwrap();
        assert_eq!(a.status, AgentStatus::Working, "resume must not reset a working agent");
        assert_eq!(a.task.as_deref(), Some("shipping th-374f85"));
        assert_eq!(s.inbox("a", false, 50).unwrap().len(), 1, "history attaches to the resumed handle");
    }

    #[test]
    fn register_revives_an_offline_agent() {
        let (_t, s) = store();
        reg(&s, "a");
        s.set_status("a", AgentStatus::Offline, None).unwrap();
        reg(&s, "a");
        assert_eq!(s.get_agent("a").unwrap().unwrap().status, AgentStatus::Idle);
    }

    #[test]
    fn set_status_clears_task_with_empty_string() {
        let (_t, s) = store();
        reg(&s, "a");
        s.set_status("a", AgentStatus::Working, Some("thing")).unwrap();
        s.set_status("a", AgentStatus::Idle, Some("")).unwrap();
        assert!(s.get_agent("a").unwrap().unwrap().task.is_none());
    }

    #[test]
    fn set_status_on_unknown_agent_errors() {
        let (_t, s) = store();
        assert!(s.set_status("ghost", AgentStatus::Idle, None).is_err());
    }

    #[test]
    fn touch_updates_last_seen() {
        let (_t, s) = store();
        reg(&s, "a");
        let before = s.get_agent("a").unwrap().unwrap().last_seen;
        std::thread::sleep(std::time::Duration::from_millis(5));
        s.touch("a").unwrap();
        assert!(s.get_agent("a").unwrap().unwrap().last_seen >= before);
        s.touch("nobody").unwrap(); // no-op, not an error

        s.set_status("a", AgentStatus::Offline, None).unwrap();
        s.touch("a").unwrap();
        assert_eq!(s.get_agent("a").unwrap().unwrap().status, AgentStatus::Idle, "a heartbeat means it runs");
        s.set_status("a", AgentStatus::Working, None).unwrap();
        s.touch("a").unwrap();
        assert_eq!(s.get_agent("a").unwrap().unwrap().status, AgentStatus::Working);
    }

    #[test]
    fn only_a_missing_process_counts_as_gone() {
        assert!(is_gone("kill: 99999: No such process"));
        assert!(!is_gone("kill: 1: Operation not permitted"));
        assert!(!is_gone(""));
        #[cfg(unix)]
        {
            assert!(pid_alive(1), "it runs, but belongs to somebody else");
            assert!(!pid_alive(2_000_000_000));
        }
    }

    #[test]
    fn inbox_since_tracks_by_seq_filters_and_never_consumes() {
        let (_t, s) = store();
        for a in ["me", "alice", "bob"] {
            reg(&s, a);
        }
        // seq order: 1 alice→me, 2 me→alice (own send), 3 bob→me (request),
        // 4 alice→all (broadcast), 5 bob→me (result).
        s.send("alice", "me", "one", MessageKind::Note, 0, None).unwrap();
        s.send("me", "alice", "mine", MessageKind::Note, 0, None).unwrap();
        s.send("bob", "me", "please", MessageKind::Request, 0, None).unwrap();
        s.send("alice", BROADCAST, "everyone", MessageKind::Note, 0, None).unwrap();
        s.send("bob", "me", "done", MessageKind::Result, 0, None).unwrap();

        assert_eq!(s.max_seq().unwrap(), 5);

        // From the beginning: everything addressed to me or broadcast, oldest
        // first, and NOT my own send.
        let all = s.inbox_since("me", 0, None, None, 200).unwrap();
        assert_eq!(all.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(), ["one", "please", "everyone", "done"]);
        assert!(all.iter().all(|m| m.from_agent != "me"), "never echoes the watcher's own sends");
        assert!(all.windows(2).all(|w| w[0].seq < w[1].seq), "ordered by seq ascending");

        // Watermark: only messages strictly after a given seq.
        let after_first = s.inbox_since("me", all[0].seq, None, None, 200).unwrap();
        assert_eq!(after_first.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(), ["please", "everyone", "done"]);

        // from filter (includes that sender's broadcast).
        let from_alice = s.inbox_since("me", 0, Some("alice"), None, 200).unwrap();
        assert_eq!(from_alice.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(), ["one", "everyone"]);

        // kind filter.
        let requests = s.inbox_since("me", 0, None, Some(MessageKind::Request), 200).unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].body, "please");

        // Combined from + kind.
        let bob_results = s.inbox_since("me", 0, Some("bob"), Some(MessageKind::Result), 200).unwrap();
        assert_eq!(bob_results.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(), ["done"]);

        // Peeking never marks anything read.
        assert_eq!(s.unread_count("me").unwrap(), 4, "inbox_since must not ack");
    }

    #[test]
    fn watcher_offset_persists_and_only_moves_forward() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mail.db");
        let s = MailStore::open(&path).unwrap();
        s.register("me", "test", None, dir.path()).unwrap();
        assert_eq!(s.watch_offset("me").unwrap(), 0);
        s.advance_watch_offset("me", 17).unwrap();
        s.advance_watch_offset("me", 9).unwrap();
        drop(s);
        let reopened = MailStore::open(&path).unwrap();
        assert_eq!(reopened.watch_offset("me").unwrap(), 17);
        reopened.rename("me", "renamed").unwrap();
        assert_eq!(reopened.watch_offset("renamed").unwrap(), 17);
    }

    #[test]
    fn max_seq_is_zero_on_an_empty_store() {
        let (_t, s) = store();
        assert_eq!(s.max_seq().unwrap(), 0);
    }

    #[test]
    fn rename_carries_mail_and_read_state() {
        let (_t, s) = store();
        reg(&s, "cc-smooth-a21c");
        reg(&s, "peer");
        let inbound = s.send("peer", "cc-smooth-a21c", "hi there", MessageKind::Note, 0, None).unwrap();
        s.send("cc-smooth-a21c", "peer", "hi back", MessageKind::Note, 0, None).unwrap();
        s.ack("cc-smooth-a21c", &inbound).unwrap();

        s.rename("cc-smooth-a21c", "fix-auth").unwrap();

        assert!(s.get_agent("cc-smooth-a21c").unwrap().is_none());
        let renamed = s.get_agent("fix-auth").unwrap().expect("renamed present");
        assert_eq!(renamed.harness, "shell");

        let inbox = s.inbox("fix-auth", false, 50).unwrap();
        assert_eq!(inbox.len(), 1);
        assert_eq!(inbox[0].body, "hi there");
        assert!(inbox[0].read_at.is_some(), "ack must follow the rename");
        assert_eq!(s.unread_count("fix-auth").unwrap(), 0);
        assert_eq!(s.inbox("peer", false, 50).unwrap()[0].from_agent, "fix-auth");
    }

    #[test]
    fn rename_rejects_empty_missing_and_collisions() {
        let (_t, s) = store();
        reg(&s, "a");
        reg(&s, "b");
        assert!(s.rename("a", "   ").is_err(), "empty target");
        assert!(s.rename("ghost", "whatever").is_err(), "unknown source");
        assert!(s.rename("a", "b").is_err(), "would merge two identities");
        s.rename("a", "a").unwrap(); // no-op
        assert!(s.get_agent("a").unwrap().is_some());
        assert!(s.get_agent("b").unwrap().is_some());
    }

    #[test]
    fn reaper_offlines_dead_pids_only() {
        let (_t, s) = store();
        s.register("live", "shell", Some(i64::from(std::process::id())), Path::new(".")).unwrap();
        // pid 0x7FFFFFFF is well past any real pid on macOS/Linux.
        s.register("dead", "shell", Some(2_147_483_647), Path::new(".")).unwrap();
        s.register("pidless", "shell", None, Path::new(".")).unwrap();

        let agents = s.list_agents().unwrap();
        let by = |n: &str| agents.iter().find(|a| a.name == n).unwrap().status;
        // Never reap what's alive — the half that must hold on every platform,
        // since a false-positive reap silently unlists a working agent.
        assert_eq!(by("live"), AgentStatus::Idle);
        assert_eq!(by("pidless"), AgentStatus::Idle, "no pid = nothing to reap");
        // Reaping itself needs `kill -0`, which is unix-only; [`pid_alive`]
        // deliberately errs "alive" elsewhere, so Windows just never reaps.
        #[cfg(unix)]
        assert_eq!(by("dead"), AgentStatus::Offline);
        #[cfg(not(unix))]
        assert_eq!(by("dead"), AgentStatus::Idle, "non-unix errs alive rather than reaping");
    }

    #[test]
    fn direct_mail_only_reaches_its_recipient() {
        let (_t, s) = store();
        s.send("alice", "bob", "hello bob", MessageKind::Note, 0, None).unwrap();
        let bob = s.inbox("bob", false, 50).unwrap();
        assert_eq!(bob.len(), 1);
        assert_eq!(bob[0].from_agent, "alice");
        assert!(bob[0].read_at.is_none());
        assert!(s.inbox("carol", false, 50).unwrap().is_empty());
        assert!(s.inbox("alice", false, 50).unwrap().is_empty(), "sender must not see its own send");
    }

    #[test]
    fn broadcast_read_state_is_per_recipient() {
        let (_t, s) = store();
        let id = s.send("alice", BROADCAST, "all hands", MessageKind::Note, 0, None).unwrap();
        assert_eq!(s.unread_count("bob").unwrap(), 1);
        assert_eq!(s.unread_count("carol").unwrap(), 1);

        s.ack("bob", &id).unwrap();
        assert_eq!(s.unread_count("bob").unwrap(), 0);
        assert_eq!(s.unread_count("carol").unwrap(), 1, "bob's ack must not consume carol's copy");

        s.ack("carol", &id).unwrap();
        assert_eq!(s.unread_count("carol").unwrap(), 0);
        // Still visible unfiltered, each with its own read_at.
        assert!(s.inbox("bob", false, 50).unwrap()[0].read_at.is_some());
        assert!(s.inbox("carol", false, 50).unwrap()[0].read_at.is_some());
    }

    /// Move a message's `created_at` back by `hours`, so ordering against a
    /// registration or the TTL never depends on two clock reads differing.
    fn backdate(s: &MailStore, id: &str, hours: i64) {
        let ts = (Utc::now() - chrono::Duration::hours(hours)).to_rfc3339();
        s.conn.execute("UPDATE messages SET created_at = ?1 WHERE id = ?2", params![ts, id]).unwrap();
    }

    #[test]
    fn a_new_agent_does_not_inherit_older_broadcasts() {
        let (_t, s) = store();
        let old = s.send("alice", BROADCAST, "disk is full", MessageKind::Note, 0, None).unwrap();
        backdate(&s, &old, 1);
        reg(&s, "late");
        assert_eq!(s.unread_count("late").unwrap(), 0, "sent before 'late' registered");
        assert!(s.inbox("late", false, 50).unwrap().is_empty());
        assert!(s.inbox_since("late", 0, None, None, 50).unwrap().is_empty());

        let new = s.send("alice", BROADCAST, "migration slot free", MessageKind::Note, 0, None).unwrap();
        assert_eq!(s.unread_count("late").unwrap(), 1);
        assert_eq!(s.inbox("late", true, 50).unwrap()[0].id, new);
    }

    #[test]
    fn rename_keeps_the_registration_bound() {
        let (_t, s) = store();
        reg(&s, "cc-placeholder");
        let before = s.send("alice", BROADCAST, "from before", MessageKind::Note, 0, None).unwrap();
        backdate(&s, &before, 1);
        // Re-registering an existing name must not move registered_at forward
        // or back: the bound is the first registration.
        let after = s.send("alice", BROADCAST, "from after", MessageKind::Note, 0, None).unwrap();
        s.rename("cc-placeholder", "real-task").unwrap();
        reg(&s, "real-task");
        let ids: Vec<_> = s.inbox("real-task", true, 50).unwrap().into_iter().map(|m| m.id).collect();
        assert_eq!(ids, [after]);
    }

    #[test]
    fn broadcasts_expire_but_direct_mail_does_not() {
        let (_t, s) = store();
        let stale = s.send("alice", BROADCAST, "old notice", MessageKind::Note, 0, None).unwrap();
        let direct = s.send("alice", "bob", "still waiting on you", MessageKind::Request, 0, None).unwrap();
        backdate(&s, &stale, BROADCAST_TTL_HOURS + 1);
        backdate(&s, &direct, BROADCAST_TTL_HOURS + 1);
        let ids: Vec<_> = s.inbox("bob", true, 50).unwrap().into_iter().map(|m| m.id).collect();
        assert_eq!(ids, [direct]);
        assert_eq!(s.unread_count("bob").unwrap(), 1);

        let fresh = s.send("alice", BROADCAST, "new notice", MessageKind::Note, 0, None).unwrap();
        backdate(&s, &fresh, BROADCAST_TTL_HOURS - 1);
        assert_eq!(s.unread_count("bob").unwrap(), 2);
    }

    #[test]
    fn unread_direct_count_leaves_broadcasts_out() {
        let (_t, s) = store();
        s.send("alice", BROADCAST, "fyi", MessageKind::Note, 0, None).unwrap();
        assert_eq!(s.unread_direct_count("bob").unwrap(), 0);
        let id = s.send("alice", "bob", "need you", MessageKind::Request, 0, None).unwrap();
        s.send("bob", "bob", "self-note", MessageKind::Note, 0, None).unwrap();
        assert_eq!(s.unread_direct_count("bob").unwrap(), 1, "own sends never count");
        assert_eq!(s.unread_count("bob").unwrap(), 2);
        s.ack("bob", &id).unwrap();
        assert_eq!(s.unread_direct_count("bob").unwrap(), 0);
    }

    #[test]
    fn unread_wake_count_skips_broadcast_notes_and_results() {
        let (_t, s) = store();
        reg(&s, "bob");
        s.send("alice", BROADCAST, "fyi", MessageKind::Note, 0, None).unwrap();
        s.send("alice", BROADCAST, "done", MessageKind::Result, 0, None).unwrap();
        assert_eq!(s.unread_wake_count("bob").unwrap(), 0, "broadcast notes/results never wake");
        assert_eq!(s.unread_count("bob").unwrap(), 2, "but stay readable as unread");
        s.send("alice", BROADCAST, "anyone?", MessageKind::Request, 0, None).unwrap();
        s.send("alice", "bob", "direct fyi", MessageKind::Note, 0, None).unwrap();
        assert_eq!(s.unread_wake_count("bob").unwrap(), 2, "broadcast request + direct note wake");
        let inbox = s.inbox("bob", true, 10).unwrap();
        assert_eq!(inbox.iter().filter(|m| m.wakes()).count(), 2, "MailMessage::wakes agrees with the count");
    }

    #[test]
    fn ack_is_idempotent_and_validates_the_id() {
        let (_t, s) = store();
        let id = s.send("a", "bob", "x", MessageKind::Note, 0, None).unwrap();
        s.ack("bob", &id).unwrap();
        s.ack("bob", &id).unwrap();
        assert_eq!(s.unread_count("bob").unwrap(), 0);
        assert!(s.ack("bob", "msg-nope").is_err());
    }

    #[test]
    fn ack_all_clears_the_inbox() {
        let (_t, s) = store();
        s.send("a", "bob", "1", MessageKind::Note, 0, None).unwrap();
        s.send("a", "bob", "2", MessageKind::Request, 0, None).unwrap();
        s.send("a", BROADCAST, "3", MessageKind::Note, 0, None).unwrap();
        assert_eq!(s.unread_count("bob").unwrap(), 3);
        assert_eq!(s.ack_all("bob").unwrap(), 3);
        assert_eq!(s.unread_count("bob").unwrap(), 0);
        assert_eq!(s.ack_all("bob").unwrap(), 0);
        assert_eq!(s.inbox("bob", true, 50).unwrap().len(), 0);
        assert_eq!(s.inbox("bob", false, 50).unwrap().len(), 3);
    }

    #[test]
    fn typed_and_prioritized_mail_round_trips_high_first() {
        let (_t, s) = store();
        s.send("a", "bob", "low", MessageKind::Note, 0, None).unwrap();
        s.send("a", "bob", "urgent", MessageKind::Cancel, 9, None).unwrap();
        let inbox = s.inbox("bob", false, 50).unwrap();
        assert_eq!(inbox[0].body, "urgent", "priority sorts first");
        assert_eq!(inbox[0].kind, MessageKind::Cancel);
        assert_eq!(inbox[0].priority, 9);
        assert_eq!(inbox[1].kind, MessageKind::Note);
    }

    #[test]
    fn threads_group_root_and_replies() {
        let (_t, s) = store();
        let root = s.send("alice", "bob", "question?", MessageKind::Request, 0, None).unwrap();
        s.send("bob", "alice", "answer", MessageKind::Result, 0, Some(&root)).unwrap();
        s.send("alice", "bob", "thanks", MessageKind::Note, 0, Some(&root)).unwrap();
        let thread = s.thread(&root).unwrap();
        assert_eq!(thread.len(), 3);
        assert_eq!(thread[0].id, root);
        assert_eq!(thread[0].thread_root(), root);
        assert_eq!(thread[1].thread_root(), root);
    }

    #[test]
    fn sent_lists_newest_first() {
        let (_t, s) = store();
        s.send("a", "bob", "first", MessageKind::Note, 0, None).unwrap();
        s.send("a", "bob", "second", MessageKind::Note, 0, None).unwrap();
        let sent = s.sent("a", 50).unwrap();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].body, "second");
    }

    #[test]
    fn seq_is_monotonic() {
        let (_t, s) = store();
        let mut last = 0;
        for i in 0..10 {
            let id = s.send("a", "bob", &format!("m{i}"), MessageKind::Note, 0, None).unwrap();
            let seq = s.get_message(&id).unwrap().unwrap().seq;
            assert!(seq > last, "seq must increase: {seq} <= {last}");
            last = seq;
        }
    }

    #[test]
    fn empty_fields_rejected_and_bodies_survive_quotes() {
        let (_t, s) = store();
        assert!(s.send("", "bob", "x", MessageKind::Note, 0, None).is_err());
        assert!(s.send("a", "", "x", MessageKind::Note, 0, None).is_err());
        assert!(s.send("a", "bob", "   ", MessageKind::Note, 0, None).is_err());
        s.send("a", "bob", "it's a 'quoted'; DROP TABLE messages; --", MessageKind::Note, 0, None)
            .unwrap();
        assert_eq!(s.inbox("bob", false, 50).unwrap()[0].body, "it's a 'quoted'; DROP TABLE messages; --");
    }

    #[test]
    fn get_message_and_thread_handle_misses() {
        let (_t, s) = store();
        assert!(s.get_message("msg-nope").unwrap().is_none());
        assert!(s.thread("msg-nope").unwrap().is_empty());
        assert!(s.get_agent("nobody").unwrap().is_none());
    }

    #[test]
    fn inbox_respects_limit() {
        let (_t, s) = store();
        for i in 0..5 {
            s.send("a", "bob", &format!("m{i}"), MessageKind::Note, 0, None).unwrap();
        }
        assert_eq!(s.inbox("bob", false, 2).unwrap().len(), 2);
    }

    #[test]
    fn default_path_honors_the_env_override() {
        // Serialized against other env readers by running in-process only here.
        let tmp = TempDir::new().unwrap();
        let db = tmp.path().join("custom.db");
        std::env::set_var("SMOOTH_MAIL_DB", &db);
        assert_eq!(default_path(), db);
        std::env::remove_var("SMOOTH_MAIL_DB");
        assert!(default_path().ends_with(".smooth/mail.db"));
    }

    /// The whole point of leaving Dolt: many agents writing at once.
    #[test]
    fn concurrent_writers_all_succeed() {
        let tmp = TempDir::new().unwrap();
        let db = tmp.path().join("mail.db");
        MailStore::open(&db).unwrap(); // create the schema once up front
        let threads: Vec<_> = (0..8)
            .map(|t| {
                let db = db.clone();
                std::thread::spawn(move || {
                    let s = MailStore::open(&db).expect("open");
                    for i in 0..10 {
                        s.send(&format!("sender{t}"), "bob", &format!("t{t}-{i}"), MessageKind::Note, 0, None)
                            .expect("send");
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().expect("thread panicked");
        }
        let s = MailStore::open(&db).unwrap();
        assert_eq!(s.unread_count("bob").unwrap(), 80, "every concurrent send must land");
    }
}
