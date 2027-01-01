//! The terminal a background agent runs in.
//!
//! It is one of ours: a `flow-host` process per agent (the same one SmoothFlow
//! runs its sessions in), which outlives whoever started it and which any
//! number of windows can look at and type in. A build without `pty-host`, or
//! one for Windows, starts agents under tmux instead. Agents that an older `th`
//! left running under tmux stay reachable either way.

use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

use anyhow::{bail, Context, Result};

/// A tmux server of its own, so nothing here touches the person's sessions.
const TMUX_SOCKET: &str = "th";
/// Until somebody opens it, an agent draws for a window of this size.
const SIZE: (u16, u16) = (200, 50);
/// A harness that can't start is gone within this.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(1500);

/// What an agent's terminal shows.
pub struct Screen {
    pub text: String,
    /// Column and row, from 0.
    pub cursor: (usize, usize),
}

/// Our own terminals are called like SmoothFlow's sessions. A tmux one always
/// has four more characters after a dash.
fn is_ours(name: &str) -> bool {
    name.strip_prefix("fs-")
        .is_some_and(|h| h.len() == 8 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// A name for the terminal of a new agent.
pub fn new_name(agent: &str) -> String {
    let id = uuid::Uuid::new_v4().simple().to_string();
    if cfg!(all(unix, feature = "pty-host")) {
        return format!("fs-{}", &id[..8]);
    }
    let safe: String = agent.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect();
    format!("{safe}-{}", &id[..4])
}

/// What to run in a new terminal.
pub struct Job<'a> {
    pub dir: &'a Path,
    pub command: Vec<String>,
    /// All of its environment.
    #[cfg_attr(not(all(unix, feature = "pty-host")), allow(dead_code, reason = "tmux gets it with the command"))]
    pub env: Vec<(String, String)>,
    /// The same for a tmux pane, which starts out with the environment of
    /// whoever started the tmux server.
    pub pane_command: Vec<String>,
}

/// # Errors
/// Returns an error when it can't start, or stops right away.
pub fn start(name: &str, job: &Job) -> Result<()> {
    if is_ours(name) {
        return ours::start(name, job);
    }
    let out = tmux()
        .args(["new-session", "-d", "-x", &SIZE.0.to_string(), "-y", &SIZE.1.to_string(), "-s", name, "-c"])
        .arg(job.dir)
        .arg("--")
        .args(&job.pane_command)
        .output()
        .context("starting an agent in the background needs tmux (brew install tmux)")?;
    if !out.status.success() {
        bail!("tmux could not start it: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    // The page and the pane around it already say whose terminal this is.
    let _ = tmux().args(["set-option", "-t", &format!("={name}:"), "status", "off"]).output();
    std::thread::sleep(SETTLE);
    if !exists(name) {
        bail!("{} stopped right after it started. Try it in a terminal to see why", job.command[0]);
    }
    Ok(())
}

pub fn exists(name: &str) -> bool {
    if is_ours(name) {
        return ours::find(name).is_some();
    }
    tmux()
        .args(["has-session", "-t", &format!("={name}")])
        .output()
        .is_ok_and(|o| o.status.success())
}

/// The terminals of all background agents.
pub fn all() -> HashSet<String> {
    let mut all: HashSet<String> = tmux()
        .args(["list-sessions", "-F", "#{session_name}"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().map(ToString::to_string).collect())
        .unwrap_or_default();
    all.extend(ours::all());
    all
}

/// The process of the agent in it.
pub fn pid(name: &str) -> Option<i64> {
    if is_ours(name) {
        return ours::find(name);
    }
    let out = tmux().args(["list-panes", "-t", &format!("={name}"), "-F", "#{pane_pid}"]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().next()?.trim().parse().ok()
}

/// `None` once it is gone.
pub fn screen(name: &str) -> Option<Screen> {
    if is_ours(name) {
        return ours::screen(name);
    }
    let pane = format!("={name}:");
    let shown = tmux().args(["capture-pane", "-p", "-t", &pane]).output().ok().filter(|o| o.status.success())?;
    let cursor = tmux().args(["display-message", "-p", "-t", &pane, "#{cursor_x} #{cursor_y}"]).output().ok()?;
    let cursor = String::from_utf8_lossy(&cursor.stdout).into_owned();
    let mut at = cursor.split_whitespace().map(|n| n.parse().ok());
    Some(Screen {
        text: String::from_utf8_lossy(&shown.stdout).into_owned(),
        cursor: (at.next()??, at.next()??),
    })
}

pub fn type_text(name: &str, text: &str) {
    if is_ours(name) {
        ours::type_text(name, text);
    } else {
        let _ = tmux().args(["send-keys", "-t", &format!("={name}:"), "-l", text]).output();
    }
}

/// Several lines at once, taken as one piece by a program that knows pasting.
pub fn paste(name: &str, text: &str) {
    if is_ours(name) {
        ours::paste(name, text);
        return;
    }
    let buffer = format!("th-{}", uuid::Uuid::new_v4().simple());
    let set = tmux().args(["set-buffer", "-b", &buffer, "--", text]).output();
    if set.is_ok_and(|o| o.status.success()) {
        let _ = tmux().args(["paste-buffer", "-p", "-d", "-b", &buffer, "-t", &format!("={name}:")]).output();
    }
}

/// `key` is a tmux key name: Enter, Down.
pub fn press(name: &str, key: &str) {
    if is_ours(name) {
        ours::press(name, key);
    } else {
        let _ = tmux().args(["send-keys", "-t", &format!("={name}:"), key]).output();
    }
}

/// Names the terminal that a program runs in, for everything it starts.
pub const TERMINAL_VAR: &str = "SMOOTH_TERMINAL";

/// Run a job in a new terminal that this window shows right away. Returns its
/// exit code, or `None` when the person left it running.
///
/// # Errors
/// Returns an error when it can't start. Nothing has run then.
pub fn run_here(name: &str, job: &Job) -> Result<Option<i32>> {
    ours::run_here(name, job)
}

/// The terminals that `program` runs in, in this folder.
pub fn in_folder(program: &str, dir: &Path) -> Vec<String> {
    ours::in_folder(program, dir)
}

/// Whose window an agent's terminal is shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    /// The person's own, with things of theirs above it.
    Persons,
    /// One that was opened for this and closes with it.
    Its,
}

/// Turn this terminal into the agent's, until the person leaves it or the agent
/// ends. Leaving doesn't end the agent.
///
/// # Errors
/// Returns an error when it can't be shown.
pub fn open(name: &str, agent: &str, window: Window) -> Result<()> {
    if is_ours(name) {
        return ours::open(name, agent, window);
    }
    let mut c = tmux();
    // tmux refuses to open inside another tmux unless told it's fine.
    c.env_remove("TMUX").args(["attach-session", "-t", &format!("={name}")]);
    Err(crate::agent_session::become_command(c))
}

/// The command that shows it in a pane.
pub fn view_command(name: &str) -> Result<Vec<String>> {
    let words = |w: &[&str]| w.iter().map(ToString::to_string).collect::<Vec<_>>();
    if !is_ours(name) {
        return Ok(words(&[
            "env",
            "-u",
            "TMUX",
            "tmux",
            "-L",
            TMUX_SOCKET,
            "attach-session",
            "-t",
            &format!("={name}"),
        ]));
    }
    let th = std::env::current_exe().context("find th")?;
    let mut command = words(&["env"]);
    // The pane has the environment of the app it is in.
    if let Ok(dir) = std::env::var("SMOOTH_FLOW_HOSTS_DIR") {
        command.push(format!("SMOOTH_FLOW_HOSTS_DIR={dir}"));
    }
    command.extend(words(&[&th.to_string_lossy(), "agent", "view", name]));
    Ok(command)
}

fn tmux() -> Command {
    let mut c = Command::new("tmux");
    c.args(["-L", TMUX_SOCKET]);
    c
}

/// `th flow-host --id <id>`: be the terminal of one agent, until it ends.
/// Returns only when this is something else, or (`true`) when it can't start.
#[cfg(feature = "pty-host")]
pub fn run_host() -> bool {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    match args.as_slice() {
        [host, flag, id] if host == "flow-host" && flag == "--id" => {
            let _ = smooth_flow::session_host::server::run(id);
            true
        }
        _ => false,
    }
}

#[cfg(all(unix, feature = "pty-host"))]
#[path = "agent_terminal/ours.rs"]
mod ours;
#[cfg(all(unix, feature = "pty-host"))]
#[path = "agent_terminal/view.rs"]
mod view;

/// A build that can't run them can't reach them either.
#[cfg(not(all(unix, feature = "pty-host")))]
mod ours {
    use super::{Job, Path, Result, Screen, Window};

    const MISSING: &str = "this build of th has no terminal for agents. Update it: brew upgrade SmooAI/tools/th";

    pub fn start(_: &str, _: &Job) -> Result<()> {
        anyhow::bail!(MISSING)
    }
    pub fn open(_: &str, _: &str, _: Window) -> Result<()> {
        anyhow::bail!(MISSING)
    }
    pub fn run_here(_: &str, _: &Job) -> Result<Option<i32>> {
        anyhow::bail!(MISSING)
    }
    pub const fn in_folder(_: &str, _: &Path) -> Vec<String> {
        Vec::new()
    }
    pub const fn find(_: &str) -> Option<i64> {
        None
    }
    pub const fn all() -> Vec<String> {
        Vec::new()
    }
    pub const fn screen(_: &str) -> Option<Screen> {
        None
    }
    pub const fn type_text(_: &str, _: &str) {}
    pub const fn paste(_: &str, _: &str) {}
    pub const fn press(_: &str, _: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tmux_name_never_passes_for_one_of_ours() {
        assert!(is_ours("fs-1a2b3c4d"));
        for other in ["fs-1a2b3c4d-9f00", "fs-1A2B3C4D", "fs-1a2b", "fix-login-1a2b", "../fs-1a2b3c4d", ""] {
            assert!(!is_ours(other), "{other:?}");
        }
        let name = new_name("cc.smoo:x@y");
        if cfg!(all(unix, feature = "pty-host")) {
            assert!(is_ours(&name), "{name}");
        } else {
            assert!(name.starts_with("cc-smoo-x-y-"), "{name}");
        }
    }

    #[test]
    fn a_pane_shows_it_with_the_command_that_fits() {
        let tmux = view_command("bob-1a2b").unwrap();
        assert_eq!(tmux[tmux.len() - 2..], ["-t", "=bob-1a2b"]);
        let ours = view_command("fs-1a2b3c4d").unwrap();
        assert_eq!(ours[ours.len() - 3..], ["agent", "view", "fs-1a2b3c4d"]);
    }
}
