//! `th flow` — a thin client over the SmoothFlow engine in the daemon
//! (epic th-6ac036, lane A th-7f0af3).
//!
//! Everything here is HTTP/WS against `/api/flow/*`; the engine is the only
//! state holder. Discovery is `~/.smooth/daemon.addr` (same as every other
//! `th` command); auth is the daemon's local token (`SMOOTH_LOCAL_TOKEN` →
//! `~/.smooth/operator-token`). `th flow` connects; it never launches the
//! daemon (spec rule 6 — the app owns the process tree for TCC).

use std::io::{Read, Write};
use std::time::Duration;

use anstream::{eprintln, println};
use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use clap::Subcommand;
use futures_util::{SinkExt, StreamExt};
use owo_colors::OwoColorize;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

use crate::gradient::paint;

/// Ctrl-\ — detaches `th flow attach`.
const DETACH_BYTE: u8 = 0x1c;

#[derive(Debug, Subcommand)]
pub enum FlowCommands {
    /// List sessions (state, attention, worktree).
    #[command(visible_alias = "list")]
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Start a session. `--kind claude` pre-assigns a `--session-id`; the
    /// engine launches it under tmux in `--worktree` (or creates
    /// `../<repo>-<pearl>-<slug>` when `--pearl` is given).
    New {
        /// shell, or any harness manifest name — `th harness list`
        /// (claude | codex | opencode | th-code | …)
        #[arg(long, default_value = "claude")]
        kind: String,
        /// Directory the PTY runs in (default: the daemon's workspace).
        #[arg(long)]
        worktree: Option<String>,
        /// Main checkout (default: derived from the worktree).
        #[arg(long)]
        project: Option<String>,
        /// Pearl to work (creates a worktree when --worktree is absent).
        #[arg(long)]
        pearl: Option<String>,
        /// Run on another machine over the system `ssh`: a ~/.ssh/config alias
        /// or `[user@]host`. A harness must be installed there. The remote
        /// program usually ends if the connection drops, unless you start it
        /// under tmux yourself; state comes from reading the screen.
        #[arg(long, value_name = "HOST", conflicts_with_all = ["worktree", "project", "pearl"])]
        ssh: Option<String>,
        /// With --ssh: the directory on that machine (`~` is its home).
        #[arg(long, value_name = "DIR", requires = "ssh")]
        remote_cwd: Option<String>,
        /// Initial prompt for an agent kind.
        #[arg(long)]
        prompt: Option<String>,
        /// Model for an agent kind.
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        title: Option<String>,
        /// tmux socket (`tmux -L <name>`) to create the session on, instead of
        /// the daemon's default. Use the shell app's socket (`smoothflow`) when
        /// the agent needs the app's TCC grants.
        #[arg(long)]
        tmux_socket: Option<String>,
        /// Attach immediately after creating.
        #[arg(long)]
        attach: bool,
        #[arg(long)]
        json: bool,
        /// Explicit argv (after `--`), instead of the kind's default.
        #[arg(last = true)]
        argv: Vec<String>,
    },
    /// What a session started here would work on: worktree, project, branch,
    /// pearl, Jira key, title — all inferred, nothing created (th-c103c1).
    Infer {
        /// Directory to infer from (default: this one).
        #[arg(long)]
        cwd: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Adopt harness sessions started OUTSIDE SmoothFlow (a plain `claude` or
    /// `codex` in a terminal) into the fleet, using the hooks they already
    /// post. `on` | `off`; no argument prints the current setting.
    Adopt {
        /// on | off
        state: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Stream a session to this terminal (raw mode) until Ctrl-\.
    Attach { id: String },
    /// Steer: paste TEXT + Enter into the agent's prompt.
    Send { id: String, text: Vec<String> },
    /// Answer a permission attention.
    Approve {
        id: String,
        /// Request id from the attention (default: the session's current one).
        #[arg(long)]
        request: Option<String>,
        /// allow | deny | allow_session
        #[arg(long, default_value = "allow")]
        decision: String,
        #[arg(long)]
        json: bool,
    },
    /// Kill the process tree; `--resume` relaunches with `claude --resume`.
    Kill {
        id: String,
        #[arg(long)]
        resume: bool,
        #[arg(long)]
        json: bool,
    },
    /// Name a session (pinned: a shell's live name no longer replaces it).
    /// No name goes back to the automatic one.
    Rename {
        id: String,
        title: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Close a finished session out: close its pearl and remove its worktree
    /// (+ branch) once merged, then drop it. Refuses a dirty or unmerged
    /// worktree unless --force. A live session is killed first.
    Close {
        id: String,
        /// Leave the pearl open.
        #[arg(long)]
        keep_pearl: bool,
        /// Leave the worktree and branch in place.
        #[arg(long)]
        keep_worktree: bool,
        /// Remove the worktree even if dirty or unmerged.
        #[arg(long)]
        force: bool,
        #[arg(long)]
        json: bool,
    },
    /// Plain-text snapshot of the visible pane.
    Snapshot {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Fan a prompt out to N candidate sessions, then pick the winner.
    Fanout {
        #[command(subcommand)]
        cmd: FanoutCommands,
    },
    /// Sessions that need you or finished unread.
    Inbox {
        #[arg(long)]
        json: bool,
    },
    /// The pearl-rail handoff block for a session.
    Handoff { id: String },
    /// Print the SmoothFlow agent skill (SKILL.md): how an agent starts,
    /// drives, approves and closes other agents. The smooth-agent plugin
    /// installs it as a skill; this prints it for any other harness, e.g.
    /// `th flow skill > ~/.claude/skills/smoothflow/SKILL.md`.
    Skill,
    /// The SmoothFlow state hook every harness runs on every lifecycle event
    /// (replaces `flow-hook.sh`). Reads the hook payload on stdin and posts
    /// `{harness, event, session_id, cwd, payload}` to the engine's
    /// `/api/flow/hooks` with the pane's hook token. `PermissionRequest`
    /// waits up to 120 s for SmoothFlow's decision and prints it on stdout.
    /// Always exits 0 and prints nothing when no engine is advertised — a
    /// hook never blocks the harness. Wire it as
    /// `th flow hook <harness> <Event> || exit 0`.
    Hook {
        /// The SmoothFlow manifest name (claude-code, codex, antigravity, qwen,
        /// droid, copilot, cursor-agent, …).
        harness: String,
        /// The harness's own event name (`SessionStart`, `PermissionRequest`, …).
        event: String,
    },
    /// Pair a phone for end-to-end encrypted relay frames: shows a one-time
    /// link (and `--qr` a scannable QR) and waits for the scan. Subcommands
    /// list and revoke pairings.
    Pair {
        #[command(subcommand)]
        cmd: Option<PairCommands>,
        /// Render the pairing QR in the terminal.
        #[arg(long)]
        qr: bool,
        /// Give up waiting for the scan after this many seconds (0 = don't wait).
        #[arg(long, default_value_t = 300)]
        timeout: u64,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum PairCommands {
    /// Paired phones (device, label, platform, created, last seen).
    #[command(visible_alias = "ls")]
    List {
        #[arg(long)]
        json: bool,
    },
    /// Revoke a phone's pairing; its next encrypted frame is refused.
    Revoke {
        /// The phone's relay device id (`phone-…`, from `list`).
        device: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum FanoutCommands {
    /// Create N worktrees + sessions + child pearls for PROMPT.
    New {
        prompt: String,
        #[arg(long)]
        pearl: String,
        /// `label[:kind[:model]]`, repeatable (default kind claude).
        #[arg(long = "candidate", required = true)]
        candidates: Vec<String>,
        /// Main checkout to fan out from (default: the daemon's workspace).
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Merge WINNER, GC the losers, close their child pearls.
    Pick {
        fan_out_id: String,
        winner: String,
        #[arg(long)]
        json: bool,
    },
}

/// The SmoothFlow skill, shipped in the smooth-agent plugin and printed by
/// `th flow skill`, so one file serves every harness.
const SKILL: &str = include_str!("../../../claude-plugins/smooth-agent/skills/smoothflow/SKILL.md");

// ── daemon discovery ──────────────────────────────────────────────────────────

/// `host:port` of the daemon hosting the flow engine. Same chain the harness
/// hooks use (th-1efb59): `$SMOOTH_FLOW_ADDR`, then `~/.smooth/flow.addr` —
/// claimed by whichever daemon runs the live flow engine, which is how the
/// SmoothFlow app's own daemon is found (it does not write `daemon.addr`) —
/// then `~/.smooth/daemon.addr`.
pub(crate) fn daemon_addr() -> Result<String> {
    let dir = dirs_next::home_dir().context("no home dir")?.join(".smooth");
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
    pick_flow_addr(std::env::var("SMOOTH_FLOW_ADDR").ok(), read("flow.addr"), read("daemon.addr")).ok_or_else(|| {
        anyhow!(
            "no flow engine advertised in {} (flow.addr / daemon.addr) — open SmoothFlow or start Big Smooth (th up) first",
            dir.display()
        )
    })
}

/// The first non-blank of the env override, `flow.addr`, `daemon.addr`, with
/// any `http://` prefix and trailing `/` removed. Pure, for tests.
pub(crate) fn pick_flow_addr(env: Option<String>, flow_addr: Option<String>, daemon_addr: Option<String>) -> Option<String> {
    [env, flow_addr, daemon_addr].into_iter().flatten().find_map(|a| {
        let a = a.trim().trim_start_matches("http://").trim_end_matches('/').to_string();
        (!a.is_empty()).then_some(a)
    })
}

/// `SMOOTH_LOCAL_TOKEN` → `~/.smooth/operator-token`.
pub(crate) fn local_token() -> Option<String> {
    if let Ok(t) = std::env::var("SMOOTH_LOCAL_TOKEN") {
        let t = t.trim().to_string();
        if !t.is_empty() {
            return Some(t);
        }
    }
    let p = dirs_next::home_dir()?.join(".smooth").join("operator-token");
    let t = std::fs::read_to_string(p).ok()?.trim().to_string();
    (!t.is_empty()).then_some(t)
}

fn http_base() -> Result<String> {
    Ok(format!("http://{}", daemon_addr()?))
}

fn ws_url() -> Result<String> {
    let token = local_token().map(|t| format!("?token={}", urlencoding::encode(&t))).unwrap_or_default();
    Ok(format!("ws://{}/api/flow/ws{token}", daemon_addr()?))
}

/// Parse one `label[:kind[:model]]` candidate spec.
pub fn parse_candidate(spec: &str) -> Result<Value> {
    let mut parts = spec.splitn(3, ':');
    let label = parts.next().unwrap_or("").trim();
    if label.is_empty() {
        bail!("candidate needs a label: `label[:kind[:model]]`");
    }
    let kind = parts.next().map(str::trim).filter(|k| !k.is_empty()).unwrap_or("claude");
    // Any harness manifest name is a kind (th-0f6126); the engine refuses one
    // it has no manifest for, with the list to run.
    let kind = kind.parse::<smooth_flow::SessionKind>().map_err(|e| anyhow!("candidate `{label}`: {e}"))?;
    let model = parts.next().map(str::trim).filter(|m| !m.is_empty());
    Ok(json!({ "label": label, "kind": kind.as_str(), "model": model }))
}

/// The two-line error contract: what failed, then what to do.
fn api_error(status: reqwest::StatusCode, body: &str) -> anyhow::Error {
    let msg = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| body.trim().to_string());
    let hint = match status.as_u16() {
        401 => "set SMOOTH_LOCAL_TOKEN or check ~/.smooth/operator-token",
        404 => "check the id with `th flow ls`",
        _ => "see ~/.smooth/smooth.log",
    };
    anyhow!("{msg}\n  → {hint}")
}

pub(crate) async fn call(method: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value> {
    let url = format!("{}{path}", http_base()?);
    let client = reqwest::Client::builder().timeout(Duration::from_secs(600)).build()?;
    let mut req = client.request(method, &url);
    if let Some(t) = local_token() {
        req = req.header("x-smooth-token", t);
    }
    if let Some(b) = body {
        req = req.json(&b);
    }
    let resp = req
        .send()
        .await
        .with_context(|| format!("daemon unreachable at {url}\n  → is Big Smooth running? (th up)"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(api_error(status, &text));
    }
    Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
}

/// One request/response over the flow WS: send `frame`, return the first
/// reply whose type is in `want` (or the error).
async fn ws_call(frame: Value, want: &[&str], timeout: Duration) -> Result<Value> {
    let (ws, _) = tokio_tungstenite::connect_async(ws_url()?)
        .await
        .context("flow WS connect failed\n  → is Big Smooth running? (th up)")?;
    let (mut sink, mut source) = ws.split();
    // hello
    let _ = tokio::time::timeout(Duration::from_secs(10), source.next()).await;
    sink.send(Message::Text(frame.to_string().into())).await?;
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let msg = tokio::time::timeout_at(deadline, source.next())
            .await
            .context("timed out waiting for the engine")?;
        let Some(Ok(Message::Text(t))) = msg else {
            bail!("flow WS closed before replying")
        };
        let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
        let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
        if ty == "flow.error" {
            bail!(
                "{}\n  → see ~/.smooth/smooth.log",
                v.get("message").and_then(Value::as_str).unwrap_or("engine error")
            );
        }
        if want.contains(&ty) {
            return Ok(v);
        }
    }
}

// ── rendering ─────────────────────────────────────────────────────────────────

/// State cell per the Presence CLI rules (`smooth-glow-up`): the glyph
/// carries the meaning (`●` live / `○` quiet / `◐` in between), styling is
/// pipe-safe via `paint`, and **amber is spent only on "needs you"**.
/// Returns `(cell, visible_width)` so tables pad without counting escapes.
fn state_cell(state: &str) -> (String, usize) {
    let (glyph, label) = match state {
        "working" => (paint("●", |g| g.bold().to_string()), "working"),
        "idle" => (paint("○", |g| g.dimmed().to_string()), "idle"),
        "needs_you" => (paint("●", |g| g.yellow().bold().to_string()), "needs you"),
        "limited" => (paint("◐", |g| g.dimmed().to_string()), "limited"),
        "starting" => (paint("◐", |g| g.dimmed().to_string()), "starting"),
        "done" => (paint("○", |g| g.green().to_string()), "done"),
        "dead" => (paint("●", |g| g.red().to_string()), "dead"),
        other => return (other.to_string(), other.chars().count()),
    };
    (format!("{glyph} {label}"), label.chars().count() + 2)
}

/// The state cell of a row, saying so when the engine can no longer vouch for
/// it (`status.rs`, SMOODEV-4268): the state it last knew, dimmed, with a `?`.
fn row_state_cell(state: &str, confidence: &str) -> (String, usize) {
    if confidence != "stale" && confidence != "unknown" {
        return state_cell(state);
    }
    let label = format!("{}?", state.replace('_', " "));
    let width = label.chars().count() + 2;
    (
        format!("{} {}", paint("◌", |g| g.dimmed().to_string()), paint(&label, |l| l.dimmed().to_string())),
        width,
    )
}

/// How long an ask has waited: `3m`, `2h`, `4d`. Empty for an unreadable stamp
/// or a clock that disagrees.
fn waited(since: &str, now: chrono::DateTime<chrono::Utc>) -> String {
    let Ok(since) = chrono::DateTime::parse_from_rfc3339(since) else {
        return String::new();
    };
    let secs = now.signed_duration_since(since).num_seconds();
    match secs {
        i64::MIN..=-1 => String::new(),
        0..=59 => format!("{secs}s"),
        60..=3_599 => format!("{}m", secs / 60),
        3_600..=86_399 => format!("{}h", secs / 3_600),
        _ => format!("{}d", secs / 86_400),
    }
}

/// `[reason]` tag: amber only when the reason means Big Smooth needs you;
/// a crash is an error; a scheduled usage-limit resume is quiet.
fn attention_tag(reason: &str) -> String {
    let tag = format!("[{reason}]");
    match reason {
        "permission" | "question" | "held" => paint(&tag, |t| t.yellow().to_string()),
        "crashed" => paint(&tag, |t| t.red().to_string()),
        _ => paint(&tag, |t| t.dimmed().to_string()),
    }
}

/// Pad `cell` (whose visible width is `width`) to `to` columns.
fn pad(cell: &str, width: usize, to: usize) -> String {
    format!("{cell}{}", " ".repeat(to.saturating_sub(width)))
}

fn short(s: &str, n: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    if c.len() <= n {
        s.to_string()
    } else {
        format!("{}…", c[..n.saturating_sub(1)].iter().collect::<String>())
    }
}

fn print_sessions(sessions: &[Value]) {
    if sessions.is_empty() {
        println!("No flow sessions. This is a confirmed read of the engine, not a read failure.");
        println!("  Start one: th flow new --kind claude --prompt \"…\"");
        return;
    }
    // Boldness is spent once per screen: the header. Pad BEFORE styling —
    // escape codes would otherwise count toward width.
    let header = format!("{:<12} {:<9} {:<16} {:<9} {:<34} {}", "ID", "KIND", "STATE", "VIA", "TITLE", "WORKTREE");
    println!("{}", paint(&header, |h| h.bold().to_string()));
    for s in sessions {
        let g = |k: &str| s.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let (mut state, mut width) = row_state_cell(&g("state"), &g("confidence"));
        if s.get("unread").and_then(Value::as_bool).unwrap_or(false) {
            state.push_str(" ✦");
            width += 2;
        }
        let att = s
            .pointer("/attention/reason")
            .and_then(Value::as_str)
            .map(|r| format!(" {}", attention_tag(r)))
            .unwrap_or_default();
        // How long it has been waiting on a person.
        let waiting = s
            .pointer("/attention/since")
            .and_then(Value::as_str)
            .map_or_else(String::new, |since| waited(since, chrono::Utc::now()));
        let att = if waiting.is_empty() {
            att
        } else {
            format!("{att} {}", paint(&format!("waiting {waiting}"), |w| w.dimmed().to_string()))
        };
        // VIA: how the engine knows the state — `hooks` (the harness told it)
        // or `inferred` (pane scraping) — th-5c5457.
        let via = match g("state_source").as_str() {
            "" => "-".to_string(),
            v => v.to_string(),
        };
        println!(
            "{:<12} {:<9} {} {} {:<34} {}{att}",
            g("id"),
            g("kind"),
            pad(&state, width, 16),
            paint(&format!("{via:<9}"), |v| v.dimmed().to_string()),
            short(&g("title"), 33),
            paint(&short(&where_it_runs(s), 48), |w| w.dimmed().to_string())
        );
    }
}

/// `th flow ls`'s last column: the worktree, or `ssh box:~/api` for a remote row.
fn where_it_runs(s: &Value) -> String {
    let Some(host) = s.pointer("/remote/host").and_then(Value::as_str) else {
        return s.get("worktree").and_then(Value::as_str).unwrap_or("").to_string();
    };
    match s.pointer("/remote/cwd").and_then(Value::as_str) {
        Some(cwd) => format!("ssh {host}:{cwd}"),
        None => format!("ssh {host}"),
    }
}

/// The array under `key`, or empty.
fn list_of<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn emit(json: bool, v: &Value, human: impl FnOnce(&Value)) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(v)?);
    } else {
        human(v);
    }
    Ok(())
}

// ── commands ──────────────────────────────────────────────────────────────────

/// Entry point for `th flow`.
pub async fn cmd_flow(cmd: FlowCommands) -> Result<()> {
    match cmd {
        // Normally dispatched from `main` before clap (flow_hook::intercept);
        // this arm only runs if that fast path was bypassed.
        FlowCommands::Hook { harness, event } => {
            crate::flow_hook::main(&[harness.into(), event.into()]);
            Ok(())
        }
        FlowCommands::Ls { json } => {
            let v = call(reqwest::Method::GET, "/api/flow/sessions", None).await?;
            emit(json, &v, |v| {
                print_sessions(list_of(v, "sessions"));
            })
        }
        FlowCommands::Inbox { json } => {
            let v = call(reqwest::Method::GET, "/api/flow/sessions", None).await?;
            let inbox: Vec<Value> = v
                .get("sessions")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|s| s.get("state").and_then(Value::as_str) == Some("needs_you") || s.get("unread").and_then(Value::as_bool) == Some(true))
                .collect();
            emit(json, &json!({ "sessions": inbox }), |v| {
                let items = list_of(v, "sessions");
                if items.is_empty() {
                    println!("Inbox empty — nothing needs you. This is a confirmed read of the engine.");
                } else {
                    print_sessions(items);
                }
            })
        }
        FlowCommands::New {
            kind,
            worktree,
            project,
            pearl,
            ssh,
            remote_cwd,
            prompt,
            model,
            title,
            tmux_socket,
            attach,
            json,
            argv,
        } => {
            cmd_new(NewArgs {
                kind,
                worktree,
                project,
                pearl,
                ssh,
                remote_cwd,
                prompt,
                model,
                title,
                tmux_socket,
                attach,
                json,
                argv,
            })
            .await
        }
        FlowCommands::Infer { cwd, json } => cmd_infer(cwd, json).await,
        FlowCommands::Adopt { state, json } => cmd_adopt(state, json).await,
        FlowCommands::Attach { id } => attach_session(&id).await,
        FlowCommands::Send { id, text } => {
            let text = text.join(" ");
            if text.trim().is_empty() {
                bail!("nothing to send\n  → th flow send <id> \"text\"");
            }
            call(reqwest::Method::POST, &format!("/api/flow/sessions/{id}/send"), Some(json!({ "text": text }))).await?;
            println!("{} sent to {id}", paint("●", |g| g.green().to_string()));
            Ok(())
        }
        FlowCommands::Approve { id, request, decision, json } => cmd_approve(&id, request, &decision, json).await,
        FlowCommands::Kill { id, resume, json } => {
            let v = call(
                reqwest::Method::POST,
                &format!("/api/flow/sessions/{id}/kill"),
                Some(json!({ "resume": resume })),
            )
            .await?;
            emit(json, &v, |v| {
                let state = v.pointer("/session/state").and_then(Value::as_str).unwrap_or("?");
                println!("{} {id} → {}", paint("●", |g| g.green().to_string()), state_cell(state).0);
            })
        }
        FlowCommands::Rename { id, title, json } => {
            let title = title.join(" ");
            let v = call(
                reqwest::Method::POST,
                &format!("/api/flow/sessions/{id}/rename"),
                Some(json!({ "title": title })),
            )
            .await?;
            emit(json, &v, |v| {
                let name = v.pointer("/session/title").and_then(Value::as_str).unwrap_or("?");
                let how = if v.pointer("/session/title_pinned").and_then(Value::as_bool) == Some(true) {
                    ""
                } else {
                    " (automatic)"
                };
                println!("{} {id} → {name}{how}", paint("●", |g| g.green().to_string()));
            })
        }
        FlowCommands::Close {
            id,
            keep_pearl,
            keep_worktree,
            force,
            json,
        } => {
            let v = call(
                reqwest::Method::POST,
                &format!("/api/flow/sessions/{id}/close"),
                Some(json!({ "close_pearl": !keep_pearl, "remove_worktree": !keep_worktree, "force": force })),
            )
            .await?;
            emit(json, &v, |v| {
                let did = |k: &str| v.get(k).and_then(Value::as_str);
                let mut parts = vec![];
                if let Some(p) = did("pearl_closed") {
                    parts.push(format!("closed {p}"));
                }
                if let Some(w) = did("worktree_removed") {
                    parts.push(format!("removed {w}"));
                }
                if let Some(b) = did("branch_deleted") {
                    parts.push(format!("deleted branch {b}"));
                }
                let tail = if parts.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", parts.join(", "))
                };
                println!("{} {id} closed{tail}", paint("●", |g| g.green().to_string()));
            })
        }
        FlowCommands::Snapshot { id, json } => {
            let v = call(reqwest::Method::GET, &format!("/api/flow/sessions/{id}/snapshot"), None).await?;
            emit(json, &v, |v| println!("{}", v.get("text").and_then(Value::as_str).unwrap_or("")))
        }
        FlowCommands::Handoff { id } => {
            let v = call(reqwest::Method::GET, &format!("/api/flow/sessions/{id}/handoff"), None).await?;
            println!("{}", serde_json::to_string_pretty(&v)?);
            Ok(())
        }
        FlowCommands::Skill => {
            print!("{SKILL}");
            Ok(())
        }
        FlowCommands::Fanout { cmd } => cmd_fanout(cmd).await,
        FlowCommands::Pair { cmd: None, qr, timeout, json } => cmd_pair(qr, timeout, json).await,
        FlowCommands::Pair {
            cmd: Some(PairCommands::List { json }),
            ..
        } => {
            let v = call(reqwest::Method::GET, "/api/flow/pairings", None).await?;
            emit(json, &v, print_pairings)
        }
        FlowCommands::Pair {
            cmd: Some(PairCommands::Revoke { device, json }),
            ..
        } => {
            let v = call(reqwest::Method::DELETE, &format!("/api/flow/pairings/{device}"), None).await?;
            emit(json, &v, |v| {
                if v.get("revoked").and_then(Value::as_bool) == Some(true) {
                    println!(
                        "{} revoked {device} — its next encrypted frame is refused",
                        paint("✓", |g| g.green().bold().to_string())
                    );
                } else {
                    println!("{device} was not paired");
                }
            })
        }
    }
}

// ── pairing (th-d98fde) ───────────────────────────────────────────────────────

/// The QR as unicode half-blocks (two rows per line), light-on-dark so it
/// scans on a dark terminal. Pure: rendering only.
pub fn render_qr(url: &str) -> Result<String> {
    use qrcode::render::unicode;
    let code = qrcode::QrCode::new(url.as_bytes()).context("build QR")?;
    Ok(code
        .render::<unicode::Dense1x2>()
        .dark_color(unicode::Dense1x2::Light)
        .light_color(unicode::Dense1x2::Dark)
        .quiet_zone(true)
        .build())
}

/// What to say when a phone has neither way to this machine: not the tailnet
/// (`direct_url`), not the relay.
fn no_way_in(v: &Value) -> Option<&'static str> {
    let relay_off = v.get("relay_enabled").and_then(Value::as_bool) == Some(false);
    let direct = v.get("direct_url").and_then(Value::as_str).is_some();
    (relay_off && !direct).then_some(
        "no phone can reach this machine yet — let phones in over your tailnet with `th settings set tailscale.phones true`, then restart Big Smooth",
    )
}

fn print_pairings(v: &Value) {
    let rows = list_of(v, "pairings");
    let device = v.get("device").and_then(Value::as_str).unwrap_or("?");
    let label = v.get("label").and_then(Value::as_str).unwrap_or("");
    println!("{} {label} ({device})", paint("this daemon", |g| g.bold().to_string()));
    if let Some(warning) = no_way_in(v) {
        println!("{}", paint(warning, |g| g.yellow().to_string()));
    }
    if rows.is_empty() {
        println!("no paired phones — `th flow pair --qr`");
        return;
    }
    println!("{:<22} {:<24} {:<8} {:<20} {}", "DEVICE", "LABEL", "PLATFORM", "PAIRED", "LAST SEEN");
    for r in rows {
        let s = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        println!(
            "{:<22} {:<24} {:<8} {:<20} {}",
            short(&s("device"), 22),
            short(&s("label"), 24),
            s("platform"),
            short(&s("created_at"), 20),
            if s("last_seen_at").is_empty() {
                "never".to_string()
            } else {
                short(&s("last_seen_at"), 20)
            }
        );
    }
}

async fn cmd_pair(qr: bool, timeout_secs: u64, json: bool) -> Result<()> {
    let v = call(reqwest::Method::POST, "/api/flow/pair", None).await?;
    let id = v
        .get("pairing_id")
        .and_then(Value::as_str)
        .context("daemon returned no pairing_id")?
        .to_string();
    let url = v.get("url").and_then(Value::as_str).context("daemon returned no url")?.to_string();
    if json {
        println!("{}", serde_json::to_string_pretty(&v)?);
    } else {
        let label = v.get("label").and_then(Value::as_str).unwrap_or("");
        let device = v.get("device").and_then(Value::as_str).unwrap_or("");
        println!("{} {label} ({device})", paint("pair a phone with", |g| g.bold().to_string()));
        if let Some(warning) = no_way_in(&v) {
            println!("{}", paint(warning, |g| g.yellow().to_string()));
        }
        if qr {
            println!("{}", render_qr(&url)?);
            println!("Scan with the SmoothFlow app (Connect ▸ Pair a Mac), or with the Camera app.");
        } else {
            println!("Open this link on the phone (or pass --qr to scan it):");
        }
        println!("{url}");
        if let Some(exp) = v.get("expires_at").and_then(Value::as_str) {
            println!("{}", paint(&format!("expires {exp}"), |g| g.dimmed().to_string()));
        }
    }
    if timeout_secs == 0 {
        return Ok(());
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(timeout_secs);
    while std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let s = call(reqwest::Method::GET, &format!("/api/flow/pair/{id}"), None).await?;
        match s.get("state").and_then(Value::as_str) {
            Some("paired") => {
                if json {
                    println!("{}", serde_json::to_string_pretty(&s)?);
                } else {
                    println!(
                        "{} paired {} ({}, {})",
                        paint("✓", |g| g.green().bold().to_string()),
                        s.get("label").and_then(Value::as_str).unwrap_or("phone"),
                        s.get("platform").and_then(Value::as_str).unwrap_or("?"),
                        s.get("device").and_then(Value::as_str).unwrap_or("?")
                    );
                }
                return Ok(());
            }
            Some("expired" | "unknown") => bail!("the pairing link expired before it was scanned — run `th flow pair` again"),
            _ => {}
        }
    }
    bail!("no phone scanned the link within {timeout_secs}s — run `th flow pair` again")
}

struct NewArgs {
    kind: String,
    worktree: Option<String>,
    project: Option<String>,
    pearl: Option<String>,
    ssh: Option<String>,
    remote_cwd: Option<String>,
    prompt: Option<String>,
    model: Option<String>,
    title: Option<String>,
    tmux_socket: Option<String>,
    attach: bool,
    json: bool,
    argv: Vec<String>,
}

/// `flow.new`'s body. A remote session has no local directory, so `th flow new
/// --ssh` must not pick up this shell's cwd the way a local one does.
fn new_body(a: &NewArgs) -> Value {
    let worktree = match (&a.worktree, &a.pearl, &a.ssh) {
        (None, None, None) => std::env::current_dir().ok().map(|d| d.to_string_lossy().into_owned()),
        _ => a.worktree.clone(),
    };
    let mut body = json!({
        "kind": a.kind,
        "worktree": worktree,
        "project": a.project,
        "pearl_id": a.pearl,
        "prompt": a.prompt,
        "model": a.model,
        "title": a.title,
        "tmux_socket": a.tmux_socket,
        "argv": if a.argv.is_empty() { Value::Null } else { json!(a.argv) },
        // A terminal has nobody watching a row: say here if it failed.
        "wait": true,
    });
    if let Some(host) = &a.ssh {
        body["remote"] = json!({ "host": host, "cwd": a.remote_cwd });
    }
    body
}

/// `th flow infer` — the read-only context the New Session dialog shows.
async fn cmd_infer(cwd: Option<String>, json: bool) -> Result<()> {
    let cwd = match cwd {
        Some(c) => c,
        None => std::env::current_dir()?.to_string_lossy().into_owned(),
    };
    let v = call(reqwest::Method::GET, &format!("/api/flow/infer?cwd={}", urlencoding(&cwd)), None).await?;
    emit(json, &v, |v| {
        let field = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("—").to_string();
        println!("{} {}", paint("●", |g| g.green().to_string()), field("title"));
        for (label, value) in [
            ("worktree", field("worktree")),
            ("project ", field("project")),
            ("branch  ", field("branch")),
            ("pearl   ", field("pearl_id")),
            ("jira    ", field("jira_key")),
        ] {
            println!("  {}  {value}", paint(label, |l| l.dimmed().to_string()));
        }
        if v.get("is_git").and_then(Value::as_bool) != Some(true) {
            println!(
                "  {}",
                paint("not a git worktree — a session here is untracked work", |l| l.dimmed().to_string())
            );
        }
    })?;
    Ok(())
}

/// `th flow adopt [on|off]` — the adoption opt-in.
async fn cmd_adopt(state: Option<String>, json: bool) -> Result<()> {
    let v = match state.as_deref().map(str::trim) {
        None => call(reqwest::Method::GET, "/api/flow/settings", None).await?,
        Some(s) => {
            let on = parse_on_off(s)?;
            call(reqwest::Method::PUT, "/api/flow/settings", Some(json!({ "adopt_plain_sessions": on }))).await?
        }
    };
    emit(json, &v, |v| {
        let on = v.get("adopt_plain_sessions").and_then(Value::as_bool).unwrap_or(false);
        println!(
            "{} adoption of plain harness sessions is {}",
            paint("●", |g| g.green().to_string()),
            if on { "ON" } else { "OFF" }
        );
        if on {
            println!(
                "  {}",
                paint(
                    "a `claude`/`codex` started in a terminal joins the fleet on its first hook — no pane to attach, no resume",
                    |l| l.dimmed().to_string()
                )
            );
        }
    })?;
    Ok(())
}

/// `on` / `off` (and the usual synonyms) for `th flow adopt`.
fn parse_on_off(s: &str) -> Result<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "1" | "yes" => Ok(true),
        "off" | "false" | "0" | "no" => Ok(false),
        other => bail!("expected `on` or `off`, got `{other}`\n  → th flow adopt on"),
    }
}

/// Percent-encode a query value (paths carry spaces and `&`).
fn urlencoding(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => (b as char).to_string(),
            other => format!("%{other:02X}"),
        })
        .collect()
}

async fn cmd_new(a: NewArgs) -> Result<()> {
    // th-c103c1: `th flow new` with no arguments starts a session HERE. The
    // engine infers the pearl, branch and title from the worktree; only
    // `--pearl` (which asks it to CREATE a worktree) opts out.
    let body = new_body(&a);
    let NewArgs { attach, json, .. } = a;
    let v = call(reqwest::Method::POST, "/api/flow/sessions", Some(body)).await?;
    let id = v.pointer("/session/id").and_then(Value::as_str).unwrap_or("").to_string();
    emit(json, &v, |v| {
        let s = v.get("session").cloned().unwrap_or(Value::Null);
        println!(
            "{} {id} {}",
            paint("●", |g| g.green().to_string()),
            s.get("title").and_then(Value::as_str).unwrap_or("")
        );
        println!(
            "  {}  {}",
            paint("worktree", |l| l.dimmed().to_string()),
            s.get("worktree").and_then(Value::as_str).unwrap_or("")
        );
        if !attach {
            println!("  {}  th flow attach {id}", paint("attach  ", |l| l.dimmed().to_string()));
        }
    })?;
    if attach {
        attach_session(&id).await?;
    }
    Ok(())
}

async fn cmd_approve(id: &str, request: Option<String>, decision: &str, json: bool) -> Result<()> {
    if !matches!(decision, "allow" | "deny" | "allow_session") {
        bail!("decision must be allow | deny | allow_session");
    }
    let request_id = if let Some(r) = request {
        r
    } else {
        let v = call(reqwest::Method::GET, "/api/flow/sessions", None).await?;
        list_of(&v, "sessions")
            .iter()
            .find(|s| s.get("id").and_then(Value::as_str) == Some(id))
            .and_then(|s| s.pointer("/attention/request_id").and_then(Value::as_str))
            .map(str::to_string)
            .ok_or_else(|| anyhow!("{id} has no pending permission request\n  → th flow ls"))?
    };
    let v = call(
        reqwest::Method::POST,
        &format!("/api/flow/sessions/{id}/approve"),
        Some(json!({ "request_id": request_id, "decision": decision })),
    )
    .await?;
    emit(json, &v, |_| println!("{} {decision} → {id}", paint("●", |g| g.green().to_string())))
}

async fn cmd_fanout(cmd: FanoutCommands) -> Result<()> {
    match cmd {
        FanoutCommands::New {
            prompt,
            pearl,
            candidates,
            project,
            json,
        } => {
            let cands = candidates.iter().map(|c| parse_candidate(c)).collect::<Result<Vec<_>>>()?;
            let frame = json!({
                "channel": "flow", "type": "flow.fanout.new",
                "prompt": prompt, "pearl_id": pearl, "candidates": cands, "project": project,
            });
            let v = ws_call(frame, &["flow.fanout"], Duration::from_secs(300)).await?;
            emit(json, &v, |v| {
                println!(
                    "{} fan-out {}",
                    paint("●", |g| g.green().to_string()),
                    v.pointer("/fan_out/id").and_then(Value::as_str).unwrap_or("?")
                );
                print_sessions(list_of(v, "candidates"));
            })
        }
        FanoutCommands::Pick { fan_out_id, winner, json } => {
            let frame = json!({ "channel": "flow", "type": "flow.fanout.pick", "fan_out_id": fan_out_id, "winner_session_id": winner });
            let v = ws_call(frame, &["flow.fanout"], Duration::from_secs(600)).await?;
            emit(json, &v, |v| {
                println!("{} merged {winner} (fan-out {fan_out_id})", paint("●", |g| g.green().to_string()));
                print_sessions(list_of(v, "candidates"));
            })
        }
    }
}

/// Restores the terminal when `attach_session` returns by any path.
struct RawGuard;

impl Drop for RawGuard {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

/// Raw-mode attach: stdin → `flow.input`, `flow.output` → stdout, size
/// changes → `flow.resize`, Ctrl-\ detaches.
async fn attach_session(id: &str) -> Result<()> {
    let (ws, _) = tokio_tungstenite::connect_async(ws_url()?)
        .await
        .context("flow WS connect failed\n  → is Big Smooth running? (th up)")?;
    let (mut sink, mut source) = ws.split();
    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    sink.send(Message::Text(
        json!({"channel":"flow","type":"flow.attach","id":id,"cols":cols,"rows":rows})
            .to_string()
            .into(),
    ))
    .await?;
    eprintln!("{} attached to {id} — Ctrl-\\ to detach", paint("●", |g| g.bold().to_string()));
    crossterm::terminal::enable_raw_mode().context("enable raw mode")?;
    let raw_guard = RawGuard;

    // stdin reader thread → channel (blocking read; a thread is the only
    // portable way to get raw bytes without a stdin future).
    let (in_tx, mut in_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut buf = [0u8; 1024];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if in_tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let mut size_tick = tokio::time::interval(Duration::from_millis(500));
    let (mut last_cols, mut last_rows) = (cols, rows);
    loop {
        tokio::select! {
            bytes = in_rx.recv() => {
                let Some(bytes) = bytes else { break };
                if bytes.contains(&DETACH_BYTE) {
                    let _ = sink.send(Message::Text(json!({"channel":"flow","type":"flow.detach","id":id}).to_string().into())).await;
                    break;
                }
                let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                if sink.send(Message::Text(json!({"channel":"flow","type":"flow.input","id":id,"data_b64":b64}).to_string().into())).await.is_err() {
                    break;
                }
            }
            _ = size_tick.tick() => {
                if let Ok((c, r)) = crossterm::terminal::size() {
                    if (c, r) != (last_cols, last_rows) {
                        (last_cols, last_rows) = (c, r);
                        let _ = sink.send(Message::Text(json!({"channel":"flow","type":"flow.resize","id":id,"cols":c,"rows":r}).to_string().into())).await;
                    }
                }
            }
            msg = source.next() => {
                let Some(Ok(Message::Text(t))) = msg else { break };
                let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
                match v.get("type").and_then(Value::as_str) {
                    Some("flow.output") if v.get("id").and_then(Value::as_str) == Some(id) => {
                        if let Some(b) = v.get("data_b64").and_then(Value::as_str) {
                            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b) {
                                let mut stdout = std::io::stdout();
                                let _ = stdout.write_all(&bytes);
                                let _ = stdout.flush();
                            }
                        }
                    }
                    Some("flow.error") => {
                        drop(raw_guard);
                        bail!("{}", v.get("message").and_then(Value::as_str).unwrap_or("engine error"));
                    }
                    _ => {}
                }
            }
        }
    }
    drop(raw_guard);
    eprintln!(
        "\r\n{} detached from {id} (still running — `th flow attach {id}` to return)",
        paint("○", |g| g.dimmed().to_string())
    );
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use clap::Parser as _;
    use serde_json::json;

    use super::{new_body, where_it_runs, FlowCommands, NewArgs};

    #[test]
    fn flow_ls_says_where_a_session_runs() {
        assert_eq!(where_it_runs(&json!({ "worktree": "/w" })), "/w");
        assert_eq!(where_it_runs(&json!({ "worktree": "", "remote": { "host": "box" } })), "ssh box");
        assert_eq!(
            where_it_runs(&json!({ "worktree": "", "remote": { "host": "box", "cwd": "~/a" } })),
            "ssh box:~/a"
        );
    }

    /// Parses `th flow new <args>` the way the binary would.
    fn parse_new(args: &[&str]) -> std::result::Result<FlowCommands, clap::Error> {
        #[derive(clap::Parser)]
        struct T {
            #[command(subcommand)]
            cmd: FlowCommands,
        }
        let mut v = vec!["th", "new"];
        v.extend_from_slice(args);
        T::try_parse_from(v).map(|t| t.cmd)
    }

    fn new_args(ssh: Option<&str>, remote_cwd: Option<&str>) -> NewArgs {
        NewArgs {
            kind: "shell".into(),
            worktree: None,
            project: None,
            pearl: None,
            ssh: ssh.map(str::to_string),
            remote_cwd: remote_cwd.map(str::to_string),
            prompt: None,
            model: None,
            title: None,
            tmux_socket: None,
            attach: false,
            json: false,
            argv: vec![],
        }
    }

    #[test]
    fn flow_new_ssh_goes_on_the_wire_without_a_local_directory() {
        let body = new_body(&new_args(Some("box"), Some("~/api")));
        assert_eq!(body["remote"], json!({ "host": "box", "cwd": "~/api" }));
        assert!(body["worktree"].is_null(), "this shell's cwd means nothing on the remote host");
    }

    #[test]
    fn flow_new_without_ssh_keeps_the_current_directory_and_sends_no_remote() {
        let body = new_body(&new_args(None, None));
        assert!(body.get("remote").is_none(), "older daemons see the frame unchanged");
        assert!(body["worktree"].is_string());
    }

    #[test]
    fn flow_new_ssh_flags_parse_and_conflict() {
        assert!(matches!(
            parse_new(&["--ssh", "box", "--remote-cwd", "/srv"]).unwrap(),
            FlowCommands::New { ssh: Some(h), remote_cwd: Some(c), .. } if h == "box" && c == "/srv"
        ));
        assert!(parse_new(&["--remote-cwd", "/srv"]).is_err(), "--remote-cwd needs --ssh");
        for other in ["--worktree", "--project", "--pearl"] {
            assert!(parse_new(&["--ssh", "box", other, "x"]).is_err(), "{other} is local");
        }
    }

    /// clap stops the bare form; the engine refuses the `=` form (engine tests).
    #[test]
    fn flow_new_ssh_does_not_swallow_an_option_as_a_host() {
        assert!(parse_new(&["--ssh", "-oProxyCommand=x"]).is_err());
    }

    /// th-1efb59: the skill is a real skill (frontmatter an agent's loader
    /// accepts) and names every flow MCP tool, so a new tool can't ship
    /// without the agents being told about it.
    #[test]
    fn skill_is_loadable_and_names_every_flow_tool() {
        // Windows checks the file out with CRLF.
        let skill = super::SKILL.replace("\r\n", "\n");
        assert!(skill.starts_with("---\nname: smoothflow\ndescription: "), "frontmatter first");
        let router = crate::mcp_serve::SmoothMcp::flow_tool_router();
        let tools = router.list_all();
        assert!(!tools.is_empty());
        for t in tools {
            assert!(skill.contains(t.name.as_ref()), "SKILL.md never mentions {}", t.name);
        }
    }

    /// SMOODEV-4127: `th flow rename <id> words…`; no words resets.
    #[test]
    fn rename_takes_the_rest_of_the_line_as_the_name() {
        #[derive(clap::Parser)]
        struct Cli {
            #[command(subcommand)]
            cmd: FlowCommands,
        }
        use clap::Parser as _;
        let Cli { cmd } = Cli::try_parse_from(["th", "rename", "fs-1", "build", "box"]).unwrap();
        assert!(matches!(cmd, FlowCommands::Rename { id, title, json: false } if id == "fs-1" && title == ["build", "box"]));
        let Cli { cmd } = Cli::try_parse_from(["th", "rename", "fs-1"]).unwrap();
        assert!(matches!(cmd, FlowCommands::Rename { title, .. } if title.is_empty()));
    }

    /// th-1efb59: the SmoothFlow app's daemon advertises only flow.addr.
    #[test]
    fn flow_addr_wins_over_daemon_addr_and_env_wins_over_both() {
        let s = |v: &str| Some(v.to_string());
        assert_eq!(pick_flow_addr(None, s("127.0.0.1:5\n"), s("127.0.0.1:9")).as_deref(), Some("127.0.0.1:5"));
        assert_eq!(
            pick_flow_addr(None, s("  "), s("127.0.0.1:9")).as_deref(),
            Some("127.0.0.1:9"),
            "blank flow.addr falls through"
        );
        assert_eq!(pick_flow_addr(s("http://h:1/"), s("127.0.0.1:5"), None).as_deref(), Some("h:1"));
        assert_eq!(
            pick_flow_addr(Some(String::new()), None, s("x:2")).as_deref(),
            Some("x:2"),
            "an empty env is unset"
        );
        assert_eq!(pick_flow_addr(None, None, None), None);
    }

    use super::*;

    #[test]
    fn adopt_takes_on_off_and_their_synonyms() {
        for yes in ["on", "ON", " true ", "1", "yes"] {
            assert!(parse_on_off(yes).unwrap(), "{yes}");
        }
        for no in ["off", "FALSE", "0", "no"] {
            assert!(!parse_on_off(no).unwrap(), "{no}");
        }
        let err = parse_on_off("maybe").unwrap_err().to_string();
        assert!(err.contains("expected `on` or `off`"), "{err}");
        assert!(err.contains("th flow adopt on"), "errors say what to do: {err}");
        assert!(parse_on_off("").is_err());
    }

    #[test]
    fn query_values_are_percent_encoded() {
        assert_eq!(urlencoding("/dev/smooth-th-c103c1"), "/dev/smooth-th-c103c1");
        assert_eq!(urlencoding("/a dir/with&and=signs"), "/a%20dir/with%26and%3Dsigns");
        assert_eq!(urlencoding("~/.smooth"), "~/.smooth");
        assert_eq!(urlencoding("/é"), "/%C3%A9", "non-ASCII is encoded byte by byte");
    }

    #[test]
    fn candidate_spec_parsing() {
        assert_eq!(parse_candidate("a").unwrap(), json!({"label":"a","kind":"claude","model":null}));
        assert_eq!(parse_candidate("b:codex").unwrap(), json!({"label":"b","kind":"codex","model":null}));
        assert_eq!(parse_candidate("c:claude:opus").unwrap(), json!({"label":"c","kind":"claude","model":"opus"}));
        assert_eq!(parse_candidate("d::sonnet").unwrap()["kind"], "claude");
        assert!(parse_candidate("").is_err());
        // th-0f6126: any manifest name is a kind (the engine validates it);
        // junk that can't be a name is refused here.
        assert_eq!(parse_candidate("e:th-code").unwrap()["kind"], "th-code");
        assert_eq!(parse_candidate("f:aider").unwrap()["kind"], "aider");
        assert!(parse_candidate("x:Bad Kind").is_err());
    }

    #[test]
    fn a_row_the_engine_cannot_vouch_for_says_so() {
        let (cell, width) = row_state_cell("working", "stale");
        assert!(cell.contains("working?") && cell.contains('◌'), "{cell}");
        assert_eq!(width, "working?".len() + 2);
        assert!(row_state_cell("starting", "unknown").0.contains("starting?"));
        assert!(row_state_cell("needs_you", "stale").0.contains("needs you?"));
        for confidence in ["confirmed", ""] {
            assert_eq!(row_state_cell("working", confidence), state_cell("working"), "older daemons send no confidence");
        }
    }

    #[test]
    fn waited_reads_in_the_largest_whole_unit() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-04T12:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert_eq!(waited("2026-11-04T11:59:30Z", now), "30s");
        assert_eq!(waited("2026-11-04T11:57:00Z", now), "3m");
        assert_eq!(waited("2026-11-04T10:00:00Z", now), "2h");
        assert_eq!(waited("2026-11-01T12:00:00Z", now), "3d");
        assert_eq!(waited("2026-11-04T12:00:05Z", now), "", "a clock that disagrees says nothing");
        assert_eq!(waited("soon", now), "");
    }

    #[test]
    fn state_cells_carry_a_glyph() {
        for s in ["working", "idle", "needs_you", "limited", "starting", "done", "dead"] {
            let (cell, width) = state_cell(s);
            assert!(cell.contains('●') || cell.contains('○') || cell.contains('◐'), "{cell}");
            assert!((6..=11).contains(&width), "{s}: {width}");
        }
        assert_eq!(state_cell("weird"), ("weird".to_string(), 5));
        // Amber is reserved for "needs you"; with color off (tests aren't a
        // TTY) every tag is the plain bracketed reason.
        for r in ["permission", "question", "held", "crashed", "usage_limit"] {
            assert_eq!(attention_tag(r), format!("[{r}]"));
        }
        // Padding counts visible width, not escape codes.
        assert_eq!(pad("ab", 2, 5), "ab   ");
        assert_eq!(pad("abcdef", 6, 5), "abcdef");
        assert_eq!(short("abcdef", 4), "abc…");
        assert_eq!(short("ab", 4), "ab");
    }

    #[test]
    fn render_qr_is_square_unicode_blocks() {
        let out = render_qr("smoothflow://pair?v=1&p=1a2b3c4d&d=daemon-0123456789ab&k=x&c=y&l=smoo-hub").unwrap();
        let lines: Vec<&str> = out.lines().filter(|l| !l.is_empty()).collect();
        assert!(lines.len() > 10, "{out}");
        let widths: std::collections::HashSet<usize> = lines.iter().map(|l| l.chars().count()).collect();
        assert_eq!(widths.len(), 1, "every row has the same width: {widths:?}");
        assert!(out.chars().any(|c| c == '█' || c == '▀' || c == '▄'), "half-block glyphs: {out}");
    }

    #[test]
    fn api_error_is_two_lines_with_a_hint() {
        let e = api_error(reqwest::StatusCode::UNAUTHORIZED, r#"{"error":"missing token"}"#).to_string();
        assert!(e.starts_with("missing token\n"));
        assert!(e.contains("SMOOTH_LOCAL_TOKEN"));
        let e = api_error(reqwest::StatusCode::NOT_FOUND, "plain text").to_string();
        assert!(e.starts_with("plain text\n") && e.contains("th flow ls"));
    }

    #[test]
    fn a_phone_needs_the_tailnet_or_the_relay() {
        let ask = |relay: bool, direct: Value| no_way_in(&serde_json::json!({"relay_enabled": relay, "direct_url": direct}));
        assert!(ask(false, Value::Null).is_some());
        assert!(ask(false, "https://m.ts.net".into()).is_none());
        assert!(ask(true, Value::Null).is_none());
        assert!(no_way_in(&serde_json::json!({})).is_none(), "an older daemon doesn't say");
    }

    #[test]
    fn ws_url_carries_the_token_when_present() {
        std::env::set_var("SMOOTH_LOCAL_TOKEN", "a b");
        assert_eq!(local_token().as_deref(), Some("a b"));
        std::env::remove_var("SMOOTH_LOCAL_TOKEN");
    }
}
