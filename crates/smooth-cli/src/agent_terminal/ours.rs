//! Agents in terminals of our own: starting one, and talking to it.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use smooth_flow::session_host::adopt::kill_host;
use smooth_flow::session_host::client::{spawn_host, HostClient, HostCommand, OnEvent};
use smooth_flow::session_host::protocol::SpawnRequest;
use smooth_flow::session_host::record::{ensure_private_dir, hosts_dir, new_token, read_record, record_path, HostRecord};

use super::view::End;
use super::{Job, Screen, Window, SETTLE, SIZE};

/// Marks the hosts that `th` started, so that no daemon adopts them.
const OWNER: &str = "th-spawn";
const SCROLLBACK: usize = 10_000;
/// Long enough to read what an agent said last.
const LINGER_SECS: u64 = 10;

fn launch(name: &str, job: &Job, (cols, rows): (u16, u16)) -> Result<()> {
    let hosts = hosts_dir();
    ensure_private_dir(&hosts)?;
    sweep(&hosts);
    let request = SpawnRequest {
        token: new_token(),
        dir: hosts,
        argv: job.command.clone(),
        cwd: job.dir.canonicalize().with_context(|| format!("no folder {}", job.dir.display()))?,
        env: job.env.iter().cloned().chain([(super::TERMINAL_VAR.to_string(), name.to_string())]).collect(),
        cols,
        rows,
        seq_start: 0,
        scrollback_rows: SCROLLBACK,
        linger_secs: LINGER_SECS,
        owner: OWNER.into(),
        max_queue_bytes: None,
    };
    let host = HostCommand {
        program: std::env::current_exe().context("find th")?,
        args: vec!["flow-host".into()],
    };
    // A busy machine takes its time, and a second try would start it twice.
    spawn_host(&host, name, &request, Duration::from_secs(20))?;
    Ok(())
}

pub fn start(name: &str, job: &Job) -> Result<()> {
    launch(name, job, SIZE)?;
    let since = Instant::now();
    while since.elapsed() < SETTLE {
        std::thread::sleep(Duration::from_millis(50));
        if find(name).is_none() {
            let said = any(name).and_then(|r| look(&r)).map(|s| s.text).unwrap_or_default();
            let said: Vec<&str> = said.lines().filter(|l| !l.trim().is_empty()).collect();
            let said = said[said.len().saturating_sub(12)..].join("\n");
            let said = if said.is_empty() {
                "It said nothing".into()
            } else {
                format!("It said:\n{said}")
            };
            bail!("{} stopped right after it started. {said}", job.command[0]);
        }
    }
    Ok(())
}

pub fn run_here(name: &str, job: &Job) -> Result<Option<i32>> {
    launch(name, job, crossterm::terminal::size().unwrap_or(SIZE))?;
    let record = any(name).context("its terminal is gone")?;
    let end = super::view::show(&record, Window::Persons).inspect_err(|_| {
        // The caller may run it another way, and it must not run twice.
        kill_host(&hosts_dir(), &record, Duration::from_millis(300));
    })?;
    Ok(match end {
        End::Left | End::Lost => None,
        End::AgentEnded(code) => Some(code.unwrap_or(1)),
    })
}

/// Clear away what hosts left that were killed or that a restart ended.
fn sweep(hosts: &Path) {
    for r in records(hosts).filter(|r| !r.host_alive()) {
        kill_host(hosts, &r, Duration::ZERO);
    }
}

fn records(hosts: &Path) -> impl Iterator<Item = HostRecord> {
    std::fs::read_dir(hosts)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json") && !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| read_record(&e.path()).ok())
        .filter(|r| r.owner == OWNER)
}

fn is_running(r: &HostRecord) -> bool {
    r.exit.is_none() && r.host_alive()
}

fn any(name: &str) -> Option<HostRecord> {
    read_record(&record_path(&hosts_dir(), name)).ok().filter(|r| r.owner == OWNER)
}

/// The process of the agent in it, while it runs.
pub fn find(name: &str) -> Option<i64> {
    any(name).filter(is_running).map(|r| i64::from(r.child_pid))
}

pub fn all() -> Vec<String> {
    records(&hosts_dir()).filter(is_running).map(|r| r.id).collect()
}

pub fn in_folder(program: &str, dir: &Path) -> Vec<String> {
    let Ok(dir) = dir.canonicalize() else { return Vec::new() };
    let runs_it = |r: &HostRecord| {
        let name = r.argv.first().and_then(|p| Path::new(p).file_name());
        name.is_some_and(|n| n.to_string_lossy().starts_with(program))
    };
    records(&hosts_dir())
        .filter(|r| is_running(r) && r.cwd == dir && runs_it(r))
        .map(|r| r.id)
        .collect()
}

fn connect(r: &HostRecord, on_event: OnEvent) -> Option<HostClient> {
    HostClient::view(&r.socket, &r.token, on_event).ok()
}

/// For a question or a few keys. It says nothing of a window, so the terminal
/// keeps its size.
fn quietly(name: &str) -> Option<HostClient> {
    connect(&any(name).filter(is_running)?, Arc::new(|_| {}))
}

fn look(r: &HostRecord) -> Option<Screen> {
    read(&connect(r, Arc::new(|_| {}))?)
}

fn read(c: &HostClient) -> Option<Screen> {
    let s = c.screen().ok()?;
    Some(Screen {
        text: s.text,
        cursor: (s.cursor_x.into(), s.cursor_y.into()),
    })
}

pub fn screen(name: &str) -> Option<Screen> {
    read(&quietly(name)?)
}

pub fn type_text(name: &str, text: &str) {
    if let Some(c) = quietly(name) {
        let _ = c.input(text.as_bytes());
        // Closing at once could cut it off.
        let _ = c.ping();
    }
}

pub fn paste(name: &str, text: &str) {
    if let Some(c) = quietly(name) {
        let _ = c.paste(text);
        let _ = c.ping();
    }
}

pub fn press(name: &str, key: &str) {
    if let Some(c) = quietly(name) {
        let _ = c.key(key, 1);
    }
}

pub fn open(name: &str, agent: &str, window: Window) -> Result<()> {
    let record = any(name).filter(is_running).with_context(|| format!("{agent} has ended"))?;
    let end = super::view::show(&record, window)?;
    if window == Window::Persons {
        match end {
            End::Left => anstream::println!("{agent} is still running. Open it again: th resume {agent}"),
            End::AgentEnded(_) => anstream::println!("{agent} has ended. Bring it back: th resume {agent}"),
            End::Lost => anstream::println!("The connection to {agent} was lost. Try: th resume {agent}"),
        }
    }
    Ok(())
}
