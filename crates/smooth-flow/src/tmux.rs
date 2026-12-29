//! The flow tmux server.
//!
//! ONE long-lived server (`tmux -L smooth-flow`) that outlives the daemon, so
//! an app crash or a daemon restart never kills an agent's PTY. Sessions are
//! named after the flow session id. Every call names its socket explicitly
//! (th-d33afa): a session records the socket it was created on, so a daemon
//! restarted with a different `--tmux-socket` still finds its old panes.
//!
//! `remain-on-exit` is on: a dead pane stays until the engine has read its
//! exit status (`#{pane_dead_status}` — the PTY's own report, which is the
//! only proof of exit 0 the spec accepts, rule 5), then the engine kills it.
//!
//! Send/capture reuse `smooth_tmux::TmuxDriver::open_existing` (non-owning),
//! which gives bracketed-paste sends and scrollback capture for free.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{anyhow, Context, Result};
use smooth_tmux::TmuxDriver;

// The host-neutral pane types live with the host seam (th-64d4ab); tmux
// produces them.
pub use crate::host::{PaneDeath, PaneMeta};

/// The tmux socket name every flow session lives on.
pub const FLOW_SOCKET: &str = "smooth-flow";

/// Scrollback kept per pane.
const HISTORY_LIMIT: &str = "50000";

/// `PANE_WIDTH`/`PANE_HEIGHT` from smooth-tmux are tuned for scraping; a
/// flow session is sized by its first attaching client, so start modest.
pub(crate) const DEFAULT_COLS: u16 = 120;
pub(crate) const DEFAULT_ROWS: u16 = 40;

/// The default socket for NEW sessions.
///
/// `$SMOOTH_FLOW_TMUX_SOCKET` (which `smooth-daemon --tmux-socket` sets)
/// overrides so tests, a second daemon and the macOS shell (`tmux -L
/// smoothflow`, whose server the app starts so TCC grants attribute to it)
/// never share a server.
#[must_use]
pub fn socket_name() -> String {
    std::env::var("SMOOTH_FLOW_TMUX_SOCKET")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| FLOW_SOCKET.to_string())
}

/// Every tmux client the engine runs is `-u`: a client whose environment
/// carries no UTF-8 locale (the SmoothFlow child daemon is launched by a
/// Finder-started app, which has no `LANG`) is otherwise treated as a
/// non-UTF-8 terminal and tmux draws `_` for every non-ASCII cell — the
/// blank Nerd Font prompt icons of th-bcd819. Forcing UTF-8 on the client
/// side needs no locale at all.
const UTF8_FLAG: &str = "-u";

fn tmux(socket: &str, args: &[&str]) -> Result<std::process::Output> {
    let mut full: Vec<&str> = vec![UTF8_FLAG, "-L", socket];
    full.extend_from_slice(args);
    // th-9f6814: resolved off-PATH too, and a missing tmux says so.
    let bin = smooth_tmux::tmux_bin()?;
    Command::new(&bin).args(&full).output().with_context(|| format!("running {}", bin.display()))
}

fn tmux_ok(socket: &str, args: &[&str]) -> Result<String> {
    let out = tmux(socket, args)?;
    if !out.status.success() {
        return Err(anyhow!("tmux {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

/// Shell-quote one argv element for `sh -c`.
#[must_use]
pub fn shell_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The `sh -c` command that `exec`s `argv` — so the pane pid IS the agent's
/// pid, not a wrapper shell's.
#[must_use]
pub fn exec_command(argv: &[String]) -> String {
    exec_command_env(argv, &[])
}

/// [`exec_command`] preceded by `export K=V;` for each env pair.
#[must_use]
pub fn exec_command_env(argv: &[String], env: &[(String, String)]) -> String {
    let quoted: Vec<String> = argv.iter().map(|a| shell_quote(a)).collect();
    let exports = env.iter().fold(String::new(), |mut acc, (k, v)| {
        use std::fmt::Write as _;
        let _ = write!(acc, "export {k}={}; ", shell_quote(v));
        acc
    });
    format!("{exports}exec {}", quoted.join(" "))
}

/// The pane command for a supervised session (th-7ff336).
///
/// Runs `argv` as a CHILD of a small `sh`, records its exit code in
/// `<exit_prefix>.<wrapper pid>.exit` (atomically: temp file + rename), and
/// exits with that same code.
///
/// tmux knows a pane's exit status only once its server has reaped the pane
/// process, which can lag seconds behind the pane going dead; the file is
/// written before the wrapper exits, so it is there the moment tmux shows the
/// pane dead. The pid in the name is the pane pid the engine records, so a
/// file from an earlier launch never reads as this one's.
///
/// Signals: `trap : INT QUIT` is a no-op HANDLER, not an ignore. A handler
/// resets to the default across `exec`, so the harness still gets Ctrl-C
/// normally while the wrapper survives it and keeps waiting — the pane can
/// never go dead under a harness that is still running. (`trap '' INT` would
/// be inherited as ignored and take Ctrl-C away from the harness.) There is
/// no job control in a non-interactive `sh`, so the harness stays in the
/// wrapper's process group: the pty's foreground group, and what
/// `proc::kill_tree` signals.
#[must_use]
pub fn wrapped_command_env(argv: &[String], env: &[(String, String)], exit_prefix: &Path) -> String {
    let quoted: Vec<String> = argv.iter().map(|a| shell_quote(a)).collect();
    let exports = env.iter().fold(String::new(), |mut acc, (k, v)| {
        use std::fmt::Write as _;
        let _ = write!(acc, "export {k}={}; ", shell_quote(v));
        acc
    });
    let prefix = shell_quote(&exit_prefix.to_string_lossy());
    format!(
        "{exports}trap : INT QUIT; {}; c=$?; f={prefix}.$$.exit; printf '%s\\n' \"$c\" >\"$f.tmp\" 2>/dev/null && mv -f \"$f.tmp\" \"$f\" 2>/dev/null; exit \"$c\"",
        quoted.join(" ")
    )
}

/// Where [`wrapped_command_env`] records the exit code of the launch whose
/// pane pid is `pid`.
#[must_use]
pub fn exit_file(exit_prefix: &Path, pid: u32) -> PathBuf {
    let mut name = exit_prefix.as_os_str().to_owned();
    name.push(format!(".{pid}.exit"));
    PathBuf::from(name)
}

/// The exit code a wrapper recorded, if it has.
#[must_use]
pub fn read_exit_file(path: &Path) -> Option<i32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Start the flow server (if needed) with the options every session relies
/// on, in ONE tmux invocation so they hold before the first pane exists —
/// a command that exits instantly would otherwise take the server (and its
/// exit status) with it before `remain-on-exit` was set. `exit-empty off`
/// keeps the server alive with zero sessions so options persist.
fn ensure_server(socket: &str) {
    let _ = tmux(
        socket,
        &[
            "start-server",
            ";",
            "set-option",
            "-s",
            "exit-empty",
            "off",
            ";",
            "set-option",
            "-s",
            "escape-time",
            "0",
            ";",
            "set-option",
            "-g",
            "remain-on-exit",
            "on",
            ";",
            "set-option",
            "-g",
            "status",
            "off",
            ";",
            "set-option",
            "-g",
            "history-limit",
            HISTORY_LIMIT,
            ";",
            "set-option",
            "-g",
            "window-size",
            "latest",
            ";",
            "set-option",
            "-g",
            "mouse",
            "off",
            ";",
            "set-option",
            "-g",
            "set-titles",
            "off",
        ],
    );
}

/// Is `session` present on the flow server?
#[must_use]
pub fn session_alive(socket: &str, session: &str) -> bool {
    tmux(socket, &["has-session", "-t", session]).is_ok_and(|o| o.status.success())
}

/// Create a detached session running `exec argv` in `cwd`. Returns the
/// pane's pid.
///
/// # Errors
/// When tmux is missing or the session cannot be created.
pub fn launch(socket: &str, session: &str, cwd: &Path, argv: &[String]) -> Result<u32> {
    launch_env(socket, session, cwd, argv, &[])
}

/// [`launch`] with extra environment exported into the pane's shell before
/// the `exec` (th-0f6126: a manifest's `launch.env`).
///
/// # Errors
/// When tmux is missing or the session cannot be created.
pub fn launch_env(socket: &str, session: &str, cwd: &Path, argv: &[String], env: &[(String, String)]) -> Result<u32> {
    launch_with(socket, session, cwd, argv, env, None)
}

/// [`launch_env`], under [`wrapped_command_env`] when `exit_prefix` is set.
///
/// With a prefix the returned pid is the wrapper's, and the harness its child.
///
/// # Errors
/// When tmux is missing or the session cannot be created.
pub fn launch_with(socket: &str, session: &str, cwd: &Path, argv: &[String], env: &[(String, String)], exit_prefix: Option<&Path>) -> Result<u32> {
    if argv.is_empty() {
        return Err(anyhow!("cannot launch an empty argv"));
    }
    // th-9f6814: say what is missing up front — no tmux, or no program —
    // instead of a pane that dies with 127 or a session that never starts.
    smooth_tmux::tmux_bin()?;
    check_program(&argv[0], env)?;
    let cmd = exit_prefix.map_or_else(|| exec_command_env(argv, env), |p| wrapped_command_env(argv, env, p));
    let cwd_s = cwd.to_string_lossy();
    ensure_server(socket);
    let out = tmux(
        socket,
        &[
            "new-session",
            "-d",
            "-s",
            session,
            "-x",
            &DEFAULT_COLS.to_string(),
            "-y",
            &DEFAULT_ROWS.to_string(),
            "-c",
            &cwd_s,
            "sh",
            "-c",
            &cmd,
        ],
    )?;
    if !out.status.success() {
        return Err(anyhow!("tmux new-session `{session}` failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    pane_pid(socket, session)
}

/// `argv0` is runnable in the pane: an executable path, or a bare name on
/// the pane's `PATH` (the `PATH` in `env` when the launch sets one).
///
/// # Errors
/// A human message naming the program and where it was looked for.
pub fn check_program(argv0: &str, env: &[(String, String)]) -> Result<()> {
    if crate::programs::is_path(argv0) {
        if crate::programs::at(Path::new(argv0)).is_some() {
            return Ok(());
        }
        return Err(anyhow!("`{argv0}` does not exist or is not executable"));
    }
    let path = env
        .iter()
        .rev()
        .find(|(k, _)| k == "PATH" || (cfg!(windows) && k.eq_ignore_ascii_case("PATH")))
        .map_or_else(|| std::env::var_os("PATH").unwrap_or_default(), |(_, v)| v.into());
    if crate::programs::on_path(argv0, &path).is_some() {
        return Ok(());
    }
    Err(anyhow!(
        "`{argv0}` not found on PATH ({}); install it, or check `th harness doctor`",
        path.to_string_lossy()
    ))
}

/// The pane's process id.
///
/// # Errors
/// When the session is gone or tmux fails.
pub fn pane_pid(socket: &str, session: &str) -> Result<u32> {
    let s = tmux_ok(socket, &["display-message", "-p", "-t", session, "#{pane_pid}"])?;
    s.trim().parse::<u32>().with_context(|| format!("pane_pid `{s}`"))
}

/// The format [`pane_meta`] asks for. The title goes LAST so a `|` inside it
/// survives the split; no TAB (tmux turns one into `_` without a UTF-8 locale).
const META_FORMAT: &str = "#{alternate_on}|#{cursor_y}|#{pane_title}";

/// Parse a [`META_FORMAT`] line.
#[must_use]
pub fn parse_pane_meta(line: &str) -> PaneMeta {
    let mut parts = line.splitn(3, '|');
    let alternate_on = parts.next().is_some_and(|a| a.trim() == "1");
    let cursor_y = parts.next().and_then(|c| c.trim().parse().ok());
    let title = parts.next().unwrap_or("").to_string();
    PaneMeta { title, alternate_on, cursor_y }
}

/// One `display-message` for [`PaneMeta`].
///
/// # Errors
/// When the session is gone or tmux fails.
pub fn pane_meta(socket: &str, session: &str) -> Result<PaneMeta> {
    Ok(parse_pane_meta(&tmux_ok(socket, &["display-message", "-p", "-t", session, META_FORMAT])?))
}

/// The directory the pane's foreground process is in RIGHT NOW (SMOODEV-4111).
///
/// That is where a user who `cd`'d inside a shell session actually is, and
/// what a split or a new shell next to it should open in. tmux reads it from
/// the process table, so it is live without the shell's cooperation (no
/// OSC 7 needed). `None` when tmux has nothing usable to say.
///
/// # Errors
/// When the session is gone or tmux fails.
pub fn pane_current_path(socket: &str, session: &str) -> Result<Option<PathBuf>> {
    Ok(parse_pane_current_path(&tmux_ok(
        socket,
        &["display-message", "-p", "-t", session, "#{pane_current_path}"],
    )?))
}

/// Parse a `#{pane_current_path}` read: an absolute path, else `None` (tmux
/// prints an empty line when it cannot read the process's cwd).
#[must_use]
pub fn parse_pane_current_path(raw: &str) -> Option<PathBuf> {
    // tmux is unix-only: an absolute path starts with `/` on every host it runs on.
    let t = raw.trim_end_matches(['\n', '\r']);
    t.starts_with('/').then(|| PathBuf::from(t))
}

const DEAD_FORMAT: &str = "#{pane_dead}|#{pane_dead_status}|#{pane_dead_signal}";

/// `Some(death)` once the pane's process is dead (remain-on-exit keeps the
/// pane), `None` while it runs.
///
/// An [`PaneDeath::Unreaped`] read gets one nudge first: tmux can miss a
/// pane's SIGCHLD and leave the process a zombie with no status for good
/// (about 1 in 100–300 fast exits on Linux tmux 3.3a, measured in review of
/// th-7ff336). Its handler reaps with `waitpid(WAIT_ANY)`, so any other child
/// of the server exiting collects the stray too. `run-shell true` is that
/// child, and the re-read carries the real status.
///
/// # Errors
/// When the session is gone or tmux fails.
pub fn pane_exit_status(socket: &str, session: &str) -> Result<Option<PaneDeath>> {
    let read = || -> Result<Option<PaneDeath>> {
        let s = tmux_ok(socket, &["display-message", "-p", "-t", session, DEAD_FORMAT])?;
        tracing::trace!(socket, session, raw = ?s, "tmux: pane_dead query");
        Ok(parse_pane_dead(&s))
    };
    let death = read()?;
    if death != Some(PaneDeath::Unreaped) {
        return Ok(death);
    }
    let _ = tmux(socket, &["run-shell", "true"]);
    read()
}

/// Parse `#{pane_dead}|#{pane_dead_status}|#{pane_dead_signal}`: `None`
/// while the pane runs.
///
/// `pane_dead` means the pty fd is closed, NOT that the process was reaped.
/// tmux closes the fd on the pty's EOF and records the status on SIGCHLD,
/// two separate events. Between them (or for good, when tmux misses the
/// SIGCHLD) a query reads `1||`, which is [`PaneDeath::Unreaped`], never an
/// exit.
///
/// The separator is `|`, NOT a tab: under a non-UTF-8 locale (no `LANG` —
/// a launchd-started daemon, a CI runner, an `env -i`) tmux rewrites every
/// control character in `display-message -p` output to `_`, so a tab-joined
/// format read as `1_2` and the engine never saw a pane die (th-8e3087).
#[must_use]
pub fn parse_pane_dead(raw: &str) -> Option<PaneDeath> {
    let mut parts = raw.split('|').map(str::trim);
    if parts.next() != Some("1") {
        return None;
    }
    let status = parts.next().unwrap_or("");
    let signal = parts.next().unwrap_or("");
    Some(match status.parse::<i32>() {
        Ok(code) => PaneDeath::Code(code),
        Err(_) if !signal.is_empty() => PaneDeath::Signal(signal_number(signal)),
        Err(_) => PaneDeath::Unreaped,
    })
}

/// The common signals as `(name, number)` on THIS platform. The numbers are
/// not portable: `bus`, `usr1` and `usr2` are 7/10/12 on Linux but 10/30/31
/// on macOS and the BSDs, so a Linux-only table made a macOS crash card read
/// "signal 7" for a SIGBUS (th-7be58a). `iot` aliases `abrt` and is listed
/// after it, so a number maps back to the usual name.
#[cfg(target_os = "linux")]
const SIGNALS: &[(&str, i32)] = &[
    ("hup", 1),
    ("int", 2),
    ("quit", 3),
    ("ill", 4),
    ("trap", 5),
    ("abrt", 6),
    ("iot", 6),
    ("bus", 7),
    ("fpe", 8),
    ("kill", 9),
    ("usr1", 10),
    ("segv", 11),
    ("usr2", 12),
    ("pipe", 13),
    ("alrm", 14),
    ("term", 15),
    ("xcpu", 24),
    ("xfsz", 25),
];

/// See the Linux table. macOS and the BSDs share this numbering.
#[cfg(not(target_os = "linux"))]
const SIGNALS: &[(&str, i32)] = &[
    ("hup", 1),
    ("int", 2),
    ("quit", 3),
    ("ill", 4),
    ("trap", 5),
    ("abrt", 6),
    ("iot", 6),
    ("fpe", 8),
    ("kill", 9),
    ("bus", 10),
    ("segv", 11),
    ("sys", 12),
    ("pipe", 13),
    ("alrm", 14),
    ("term", 15),
    ("xcpu", 24),
    ("xfsz", 25),
    ("usr1", 30),
    ("usr2", 31),
];

/// A signal as tmux prints it (`9`, or `kill` / `SIGKILL`) as its number on
/// this platform, `0` when it is not one of the common ones.
#[must_use]
pub fn signal_number(sig: &str) -> i32 {
    if let Ok(n) = sig.parse() {
        return n;
    }
    let name = sig.trim().to_ascii_lowercase();
    let name = name.strip_prefix("sig").unwrap_or(&name);
    SIGNALS.iter().find(|(n, _)| *n == name).map_or(0, |(_, num)| *num)
}

/// This platform's name for signal `n` (`SIGBUS`), when it is a common one.
#[must_use]
pub fn signal_name(n: i32) -> Option<String> {
    SIGNALS
        .iter()
        .find(|(_, num)| *num == n)
        .map(|(name, _)| format!("SIG{}", name.to_ascii_uppercase()))
}

/// `(cols, rows)` of the pane.
///
/// # Errors
/// When the session is gone or tmux fails.
pub fn pane_size(socket: &str, session: &str) -> Result<(u16, u16)> {
    let s = tmux_ok(socket, &["display-message", "-p", "-t", session, "#{pane_width}|#{pane_height}"])?;
    Ok(parse_pane_size(&s))
}

/// Parse `#{pane_width}|#{pane_height}` (80×24 when a half is unreadable).
/// `|`-joined for the same locale reason as [`parse_pane_dead`].
#[must_use]
pub fn parse_pane_size(raw: &str) -> (u16, u16) {
    let mut parts = raw.split('|');
    let cols = parts.next().unwrap_or("80").trim().parse().unwrap_or(80);
    let rows = parts.next().unwrap_or("24").trim().parse().unwrap_or(24);
    (cols, rows)
}

/// Plain-text capture of the visible pane.
///
/// # Errors
/// When the session is gone or tmux fails.
pub fn capture_visible(socket: &str, session: &str) -> Result<String> {
    driver(socket, session).capture_visible()
}

/// Capture including scrollback, front-truncated to the driver's budget.
///
/// # Errors
/// When the session is gone or tmux fails.
pub fn capture_scrollback(socket: &str, session: &str) -> Result<String> {
    driver(socket, session).capture()
}

/// Bracketed-paste `text` + Enter into the pane.
///
/// # Errors
/// When the session is gone or tmux fails.
pub fn send_text(socket: &str, session: &str, text: &str) -> Result<()> {
    driver(socket, session).send(text)
}

/// Bracketed-paste `text` into the pane without submitting it.
///
/// # Errors
/// When the session is gone or tmux fails.
pub fn paste_text(socket: &str, session: &str, text: &str) -> Result<()> {
    driver(socket, session).paste(text)
}

/// A named key (`Enter`, `Escape`, `C-c`, `1`).
///
/// # Errors
/// When the session is gone or tmux fails.
pub fn send_key(socket: &str, session: &str, key: &str) -> Result<()> {
    driver(socket, session).send_key(key)
}

/// Kill the session (never the server).
pub fn kill_session(socket: &str, session: &str) {
    let _ = tmux(socket, &["kill-session", "-t", session]);
}

/// Rename session `from` to `to` (SMOODEV-4127: claiming a pre-warmed shell).
///
/// # Errors
/// When the session is gone, `to` is taken, or tmux fails.
pub fn rename_session(socket: &str, from: &str, to: &str) -> Result<()> {
    tmux_ok(socket, &["rename-session", "-t", from, to]).map(|_| ())
}

/// Every session name on the server (none when it is not running).
#[must_use]
pub fn list_sessions(socket: &str) -> Vec<String> {
    tmux_ok(socket, &["list-sessions", "-F", "#{session_name}"])
        .map(|out| out.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
        .unwrap_or_default()
}

/// What names a shell tab (SMOODEV-4127), in one read: the foreground
/// command, the host names (tmux's default title), the cwd and the title.
/// Not tab-separated: tmux under a C locale prints a tab as `_` (th-8e3087).
const FACTS_FORMAT: &str = "#{pane_current_command}|:|#{host}|:|#{host_short}|:|#{pane_current_path}|:|#{pane_title}";
const FACTS_SEP: &str = "|:|";

/// [`FACTS_FORMAT`] for `session`'s pane.
///
/// # Errors
/// When the session is gone or tmux fails.
pub fn pane_facts(socket: &str, session: &str) -> Result<crate::autotitle::PaneFacts> {
    Ok(parse_pane_facts(&tmux_ok(socket, &["display-message", "-p", "-t", session, FACTS_FORMAT])?))
}

/// Parse a [`FACTS_FORMAT`] read. The title is last, so a separator inside
/// it stays in it.
#[must_use]
pub fn parse_pane_facts(raw: &str) -> crate::autotitle::PaneFacts {
    let line = raw.trim_end_matches(['\n', '\r']);
    let mut f = line.splitn(5, FACTS_SEP);
    let mut next = || f.next().unwrap_or_default().to_string();
    let (command, host, short, path, title) = (next(), next(), next(), next(), next());
    crate::autotitle::PaneFacts {
        command,
        path: path.starts_with('/').then_some(path),
        title,
        hosts: [host, short].into_iter().filter(|h| !h.is_empty()).collect(),
    }
}

/// Kill the whole flow server (tests / `th flow` never call this).
pub fn kill_server(socket: &str) {
    let _ = tmux(socket, &["kill-server"]);
}

/// `tmux attach` argv for the PTY bridge — the whole reason the socket is
/// stable.
#[must_use]
pub fn attach_argv(socket: &str, session: &str) -> Vec<String> {
    vec![
        tmux_program(),
        UTF8_FLAG.into(),
        "-L".into(),
        socket.into(),
        "attach-session".into(),
        "-t".into(),
        session.into(),
    ]
}

/// The tmux to run, as a string for an argv: the resolved path, or the bare
/// name when none resolves (the spawn then fails the way it always did).
fn tmux_program() -> String {
    smooth_tmux::tmux_bin().map_or_else(|_| "tmux".to_string(), |p| p.to_string_lossy().into_owned())
}

/// Where the engine's tmux is, or why there is none (doctor + logs).
///
/// # Errors
/// The resolver's human message when no tmux can be found.
pub fn tmux_path() -> Result<PathBuf> {
    smooth_tmux::tmux_bin()
}

fn driver(socket: &str, session: &str) -> TmuxDriver {
    TmuxDriver::open_existing(socket, session)
}

/// True when a `tmux` binary runs.
#[must_use]
pub fn tmux_available() -> bool {
    smooth_tmux::tmux_command()
        .arg("-V")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Tests that touch `SMOOTH_FLOW_TMUX_SOCKET` serialize on this: cargo runs
/// tests on threads and the process env is shared.
#[cfg(test)]
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Take the env lock (crate-wide test helper).
#[cfg(test)]
pub(crate) fn tests_env_lock() -> std::sync::MutexGuard<'static, ()> {
    ENV_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;

    #[test]
    fn pane_meta_parses_and_keeps_pipes_in_the_title() {
        assert_eq!(
            parse_pane_meta("1|38|crush /tmp/a|b"),
            PaneMeta {
                title: "crush /tmp/a|b".into(),
                alternate_on: true,
                cursor_y: Some(38)
            }
        );
        assert_eq!(
            parse_pane_meta("0||"),
            PaneMeta {
                title: String::new(),
                alternate_on: false,
                cursor_y: None
            }
        );
        assert_eq!(parse_pane_meta(""), PaneMeta::default());
    }

    #[test]
    fn pane_facts_parse_with_the_title_last() {
        let f = parse_pane_facts("zsh|:|mac.local|:|mac|:|/Users/me/dev|:|me@mac: ~/dev |:| odd\n");
        assert_eq!(f.command, "zsh");
        assert_eq!(f.hosts, vec!["mac.local", "mac"]);
        assert_eq!(f.path.as_deref(), Some("/Users/me/dev"));
        assert_eq!(f.title, "me@mac: ~/dev |:| odd", "a separator in the title stays in it");
        let empty = parse_pane_facts("");
        assert_eq!(empty, crate::autotitle::PaneFacts::default());
        assert!(parse_pane_facts("zsh|:|h|:|h|:||:|t").path.is_none(), "no cwd read");
    }

    /// The real tmux: a claimed spare is renamed, listed, and read.
    #[test]
    fn rename_list_and_facts_against_tmux() {
        if !tmux_available() {
            return;
        }
        let socket = format!("flow-test-{}", uuid::Uuid::new_v4().simple());
        let dir = tempfile::tempdir().unwrap();
        launch(&socket, "flowspare-a", dir.path(), &["sh".into()]).unwrap();
        assert!(list_sessions(&socket).contains(&"flowspare-a".to_string()));
        rename_session(&socket, "flowspare-a", "fs-a").unwrap();
        assert_eq!(list_sessions(&socket), vec!["fs-a"]);
        assert!(rename_session(&socket, "flowspare-a", "fs-b").is_err(), "gone after the rename");
        // Until the shell is up, the pane runs tmux itself.
        let mut f = pane_facts(&socket, "fs-a").unwrap();
        for _ in 0..100 {
            if crate::autotitle::is_shell(&f.command) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            f = pane_facts(&socket, "fs-a").unwrap();
        }
        assert!(crate::autotitle::is_shell(&f.command), "{f:?}");
        assert!(!f.hosts.is_empty(), "{f:?}");
        kill_server(&socket);
        assert!(list_sessions(&socket).is_empty(), "no server ⇒ no sessions");
    }

    #[test]
    fn quoting_and_exec_command() {
        assert_eq!(shell_quote("claude"), "claude");
        assert_eq!(shell_quote("--session-id=abc"), "--session-id=abc");
        assert_eq!(shell_quote("say hi"), "'say hi'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(
            exec_command(&["claude".into(), "--session-id".into(), "u".into(), "say hi".into()]),
            "exec claude --session-id u 'say hi'"
        );
    }

    /// th-8e3087: tmux under a C locale turns a tab into `_` — the joined
    /// format must survive that, and the parsers must read what tmux prints.
    #[test]
    fn pane_queries_parse_without_a_tab_separator() {
        assert_eq!(parse_pane_dead("0|"), None);
        assert_eq!(parse_pane_dead("0|0|"), None);
        assert_eq!(parse_pane_dead("1|2|"), Some(PaneDeath::Code(2)));
        assert_eq!(parse_pane_dead("1|0|"), Some(PaneDeath::Code(0)));
        // th-7ff336: dead, no status, no signal — not reaped, never an exit.
        assert_eq!(parse_pane_dead("1||"), Some(PaneDeath::Unreaped));
        assert_eq!(parse_pane_dead("1|"), Some(PaneDeath::Unreaped));
        // Killed by a signal: tmux 3.3 prints the number, 3.5 the name.
        assert_eq!(parse_pane_dead("1||9"), Some(PaneDeath::Signal(9)));
        assert_eq!(parse_pane_dead("1||kill"), Some(PaneDeath::Signal(9)));
        assert_eq!(parse_pane_dead("1||term"), Some(PaneDeath::Signal(15)));
        assert_eq!(parse_pane_dead("1||SIGHUP"), Some(PaneDeath::Signal(1)));
        assert_eq!(parse_pane_dead("1||nosuch"), Some(PaneDeath::Signal(0)), "unknown name: still a signal death");
        assert_eq!(parse_pane_dead(""), None);
        // What a tab-joined format came back as under `LANG` unset.
        assert_eq!(parse_pane_dead("1_2"), None, "the old format read as alive — the bug");
        assert_eq!(parse_pane_size("120|40"), (120, 40));
        assert_eq!(parse_pane_size("garbage"), (80, 24));
        assert_eq!(parse_pane_size("100|"), (100, 24));
    }

    /// th-7be58a: tmux 3.5 prints signal NAMES, and the number behind a name
    /// is platform-specific. A macOS SIGBUS is 10, not Linux's 7.
    #[test]
    fn signal_names_use_this_platforms_numbers() {
        assert_eq!(signal_number("kill"), 9);
        assert_eq!(signal_number("SIGTERM"), 15);
        assert_eq!(signal_number(" iot "), 6);
        assert_eq!(signal_number("11"), 11, "a number is taken as printed");
        assert_eq!(signal_number("nosuch"), 0);
        let (bus, usr1, usr2) = if cfg!(target_os = "linux") { (7, 10, 12) } else { (10, 30, 31) };
        assert_eq!(signal_number("bus"), bus);
        assert_eq!(signal_number("usr1"), usr1);
        assert_eq!(signal_number("usr2"), usr2);
        assert_eq!(signal_name(bus).as_deref(), Some("SIGBUS"));
        assert_eq!(signal_name(6).as_deref(), Some("SIGABRT"), "abrt, not its iot alias");
        assert_eq!(signal_name(9).as_deref(), Some("SIGKILL"));
        assert_eq!(signal_name(64), None);
        for (name, _) in SIGNALS {
            assert_eq!(
                signal_number(&signal_name(signal_number(name)).unwrap()),
                signal_number(name),
                "{name} round-trips"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn check_program_finds_paths_and_bare_names_and_explains_a_miss() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let agent = bin.join("my-agent");
        std::fs::write(&agent, "#!/bin/sh\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        check_program(&agent.to_string_lossy(), &[]).unwrap();
        let env = vec![("PATH".to_string(), bin.to_string_lossy().into_owned())];
        check_program("my-agent", &env).unwrap();
        let err = check_program("claude-nope", &env).unwrap_err().to_string();
        assert!(
            err.contains("`claude-nope` not found on PATH") && err.contains(&*bin.to_string_lossy()),
            "{err}"
        );
        let err = check_program("/nonexistent/claude", &[]).unwrap_err().to_string();
        assert!(err.contains("does not exist"), "{err}");
    }

    #[test]
    fn attach_argv_targets_the_flow_socket() {
        let a = attach_argv("smoothflow", "fs-1");
        assert!(a[0] == "tmux" || std::path::Path::new(&a[0]).ends_with("tmux"), "{}", a[0]);
        // th-bcd819: forced UTF-8, or a LANG-less client (the app's child
        // daemon) gets `_` for every Nerd Font glyph.
        assert_eq!(a[1], "-u");
        assert_eq!(a[2], "-L");
        assert_eq!(a[3], "smoothflow");
        assert_eq!(a[4], "attach-session");
        assert_eq!(a[6], "fs-1");
    }

    #[test]
    fn socket_name_env_override() {
        let _g = tests_env_lock();
        std::env::set_var("SMOOTH_FLOW_TMUX_SOCKET", "flow-test-sock");
        assert_eq!(socket_name(), "flow-test-sock");
        std::env::remove_var("SMOOTH_FLOW_TMUX_SOCKET");
        assert_eq!(socket_name(), FLOW_SOCKET);
    }

    /// Poll `f` for up to 10 s.
    fn eventually(mut f: impl FnMut() -> bool) -> bool {
        for _ in 0..100 {
            if f() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        false
    }

    #[test]
    fn wrapped_command_quotes_and_records_to_the_prefix() {
        let cmd = wrapped_command_env(&["a b".into(), "c'd".into()], &[("K".into(), "v w".into())], Path::new("/x/fs-1"));
        assert!(
            cmd.starts_with("export K='v w'; trap : INT QUIT; 'a b' 'c'\\''d'; c=$?; f=/x/fs-1.$$.exit;"),
            "{cmd}"
        );
        assert!(cmd.ends_with("exit \"$c\""), "the wrapper exits with the harness's own code: {cmd}");
        assert!(!cmd.contains("exec "), "the harness is a child, not an exec: {cmd}");
        assert!(!cmd.contains("trap ''"), "an ignored INT would be inherited by the harness: {cmd}");
        assert_eq!(exit_file(Path::new("/x/fs-1"), 42), PathBuf::from("/x/fs-1.42.exit"));
    }

    /// th-7ff336: the wrapper records the harness's code where the engine
    /// looks for it, and tmux sees the same code.
    #[test]
    fn live_wrapper_records_the_exit_code_and_a_signal_death() {
        if !tmux_available() {
            eprintln!("skipping: tmux not available");
            return;
        }
        let sock = format!("flow-tw-{}", std::process::id());
        let dir = tempfile::tempdir().unwrap();
        let prefix = dir.path().join("fs-w");
        let pid = launch_with(&sock, "fs-w", dir.path(), &["sh".into(), "-c".into(), "exit 7".into()], &[], Some(&prefix)).unwrap();
        let file = exit_file(&prefix, pid);
        assert!(eventually(|| read_exit_file(&file) == Some(7)), "recorded exit 7 at {}", file.display());
        assert!(
            eventually(|| pane_exit_status(&sock, "fs-w").ok().flatten() == Some(PaneDeath::Code(7))),
            "tmux agrees"
        );
        assert!(!file.with_extension("exit.tmp").exists(), "the temp file was renamed away");
        // A harness killed by a signal: the shell's 128 + n.
        let pid = launch_with(
            &sock,
            "fs-k",
            dir.path(),
            &["sh".into(), "-c".into(), "kill -9 $$".into()],
            &[],
            Some(&dir.path().join("fs-k")),
        )
        .unwrap();
        assert!(eventually(|| read_exit_file(&exit_file(&dir.path().join("fs-k"), pid)) == Some(137)));
        kill_server(&sock);
    }

    /// th-7ff336: Ctrl-C reaches the harness; a harness that survives it keeps
    /// the pane alive (the wrapper never exits before its child); one that
    /// dies of it is recorded as 128 + SIGINT.
    #[test]
    fn live_wrapper_passes_ctrl_c_to_the_harness_and_outlives_nothing() {
        if !tmux_available() {
            eprintln!("skipping: tmux not available");
            return;
        }
        let sock = format!("flow-tc-{}", std::process::id());
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("int.log");
        let prefix = dir.path().join("fs-c");
        // Handles INT itself (like Claude Code) and keeps running.
        let harness = format!("trap 'echo got-int >> {}' INT; echo READY; while :; do sleep 0.1; done", log.display());
        let pid = launch_with(&sock, "fs-c", dir.path(), &["sh".into(), "-c".into(), harness], &[], Some(&prefix)).unwrap();
        assert!(eventually(|| capture_visible(&sock, "fs-c").is_ok_and(|t| t.contains("READY"))));
        send_key(&sock, "fs-c", "C-c").unwrap();
        assert!(
            eventually(|| std::fs::read_to_string(&log).is_ok_and(|l| l.contains("got-int"))),
            "Ctrl-C reached the harness"
        );
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert_eq!(pane_exit_status(&sock, "fs-c").unwrap(), None, "the pane stays alive while the harness runs");
        assert!(crate::proc::is_alive(pid, None), "the wrapper survived Ctrl-C");
        assert!(read_exit_file(&exit_file(&prefix, pid)).is_none());
        // Doesn't handle INT: Ctrl-C ends it, and the wrapper records it.
        let prefix2 = dir.path().join("fs-d");
        let pid2 = launch_with(
            &sock,
            "fs-d",
            dir.path(),
            &["sh".into(), "-c".into(), "echo READY; sleep 30; echo AFTER".into()],
            &[],
            Some(&prefix2),
        )
        .unwrap();
        assert!(eventually(|| capture_visible(&sock, "fs-d").is_ok_and(|t| t.contains("READY"))));
        send_key(&sock, "fs-d", "C-c").unwrap();
        assert!(
            eventually(|| read_exit_file(&exit_file(&prefix2, pid2)) == Some(130)),
            "SIGINT death recorded as 130"
        );
        kill_server(&sock);
    }

    #[test]
    fn live_launch_exit_status_and_kill() {
        if !tmux_available() {
            eprintln!("skipping: tmux not available");
            return;
        }
        // The socket is explicit per call (th-d33afa) — no env, no lock.
        let sock = format!("flow-t-{}", std::process::id());
        let dir = tempfile::tempdir().unwrap();
        let session = "fs-livetest";
        // The process waits for GO before exiting: one that prints and exits
        // in the same instant can lose that output before tmux reads it.
        let go = dir.path().join("GO");
        let script = format!("echo READY; while [ ! -e '{}' ]; do sleep 0.05; done; exit 7", go.display());
        let pid = launch(&sock, session, dir.path(), &["sh".into(), "-c".into(), script]).unwrap();
        assert!(
            eventually(|| capture_visible(&sock, session).is_ok_and(|t| t.contains("READY"))),
            "READY painted"
        );
        std::fs::write(&go, "").unwrap();
        assert!(pid > 0);
        // remain-on-exit keeps the pane so the exit code is readable.
        // tmux reports the dead status before it has necessarily drained the
        // last output, so poll for both.
        let mut status = None;
        let mut text = String::new();
        for _ in 0..100 {
            status = pane_exit_status(&sock, session).unwrap();
            // A dead pane's last line scrolls into history behind tmux's
            // "Pane is dead" banner, so read the scrollback.
            text = capture_scrollback(&sock, session).unwrap();
            if status.is_some() && text.contains("READY") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(status, Some(PaneDeath::Code(7)), "PTY-reported exit status");
        assert!(session_alive(&sock, session));
        assert!(!session_alive("flow-t-other-socket", session), "sessions are per socket");
        assert!(text.contains("READY"), "{text}");
        let (cols, rows) = pane_size(&sock, session).unwrap();
        assert!(cols > 0 && rows > 0);
        kill_session(&sock, session);
        assert!(!session_alive(&sock, session));
        kill_server(&sock);
    }

    #[test]
    fn pane_current_path_parses_only_absolute_paths() {
        assert_eq!(parse_pane_current_path("/Users/me/dev/x\n"), Some(PathBuf::from("/Users/me/dev/x")));
        assert_eq!(parse_pane_current_path("/path with spaces"), Some(PathBuf::from("/path with spaces")));
        assert_eq!(parse_pane_current_path(""), None, "tmux could not read the cwd");
        assert_eq!(parse_pane_current_path("\n"), None);
        assert_eq!(parse_pane_current_path("relative/dir"), None);
    }

    /// SMOODEV-4111: a `cd` inside the pane moves `pane_current_path`, so a
    /// split opens where the user IS, not where the session launched.
    #[test]
    fn live_pane_current_path_follows_cd() {
        if !tmux_available() {
            eprintln!("skipping: tmux not available");
            return;
        }
        let sock = format!("flow-cwd-{}", std::process::id());
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("deeper");
        std::fs::create_dir_all(&sub).unwrap();
        let session = "fs-cwdtest";
        let script = format!("cd '{}' && echo MOVED && sleep 30", sub.display());
        launch(&sock, session, dir.path(), &["sh".into(), "-c".into(), script]).unwrap();
        assert!(eventually(|| capture_visible(&sock, session).is_ok_and(|t| t.contains("MOVED"))), "cd ran");
        let want = sub.canonicalize().unwrap();
        let got = pane_current_path(&sock, session).unwrap().map(|p| p.canonicalize().unwrap_or(p));
        kill_session(&sock, session);
        kill_server(&sock);
        assert_eq!(got, Some(want));
    }
}
