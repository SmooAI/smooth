//! `th spawn` end to end on terminals of our own: a stand-in for Claude Code,
//! started in the background and opened in real windows. Nothing here touches
//! the person's own agents: every folder is a temporary one.
#![cfg(all(unix, feature = "pty-host"))]
#![allow(clippy::unwrap_used, clippy::panic, reason = "test assertions")]

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use smooth_flow::pty::PtyAttach;
use smooth_flow::session_host::adopt::kill_host;
use smooth_flow::session_host::record::read_record;
use smooth_flow::vt::Vt;

const WAIT: Duration = Duration::from_secs(40);

/// Says how big its window is whenever that changes, and repeats what it hears.
const AGENT: &str = r#"#!/bin/sh
size() { echo "size $(stty size)"; }
trap size WINCH
echo "surface ${CMUX_SURFACE_ID:-none}, $TERM"
size
while :; do
    if read -r line; then
        [ "$line" = quit ] && exit 0
        echo "heard $line"
    fi
done
"#;

struct Rig(tempfile::TempDir);

impl Rig {
    fn new(agent: &str) -> Self {
        let tmp = tempfile::Builder::new().prefix("at").tempdir().unwrap();
        for d in ["bin", "home", "work", "hosts", "sessions"] {
            std::fs::create_dir(tmp.path().join(d)).unwrap();
        }
        let mode = |p: &str, m| std::fs::set_permissions(tmp.path().join(p), std::fs::Permissions::from_mode(m)).unwrap();
        std::fs::write(tmp.path().join("bin/claude"), agent).unwrap();
        mode("bin/claude", 0o755);
        mode("hosts", 0o700);
        Self(tmp)
    }

    fn at(&self, p: &str) -> String {
        self.0.path().join(p).to_string_lossy().into_owned()
    }

    fn env(&self) -> Vec<(String, String)> {
        let path = format!("{}:/usr/bin:/bin", self.at("bin"));
        [
            ("PATH", path),
            ("HOME", self.at("home")),
            ("SMOOTH_MAIL_DB", self.at("mail.db")),
            ("SMOOTH_PEARLS_DB", self.at("pearls.db")),
            ("SMOOTH_AGENT_SESSIONS_DIR", self.at("sessions")),
            ("SMOOTH_FLOW_HOSTS_DIR", self.at("hosts")),
            ("CMUX_SURFACE_ID", "outer".into()),
            ("TERM", "xterm-256color".into()),
        ]
        .map(|(k, v)| (k.to_string(), v))
        .to_vec()
    }

    fn th(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_th"))
            .args(args)
            .env_clear()
            .envs(self.env())
            .current_dir(self.at("work"))
            .output()
            .unwrap()
    }

    /// `th board terminal`, as the Mac app's window runs it.
    fn window(&self, agent: &str, cols: u16, rows: u16) -> Window {
        self.run_in_window(&["board", "terminal", "--", agent], cols, rows)
    }

    fn run_in_window(&self, args: &[&str], cols: u16, rows: u16) -> Window {
        self.command_in_window(std::iter::once(env!("CARGO_BIN_EXE_th")).chain(args.iter().copied()), cols, rows)
    }

    fn shell(&self, line: &str, cols: u16, rows: u16) -> Window {
        self.command_in_window(["/bin/sh", "-c", line], cols, rows)
    }

    fn command_in_window<'a>(&self, command: impl IntoIterator<Item = &'a str>, cols: u16, rows: u16) -> Window {
        let mut argv = vec!["/usr/bin/env".to_string(), "-i".into(), "SMOOTH_LIVE=1".into()];
        argv.extend(self.env().into_iter().map(|(k, v)| format!("{k}={v}")));
        argv.extend(["/bin/sh", "-c", r#"cd "$0" && exec "$@""#, &self.at("work")].map(ToString::to_string));
        argv.extend(command.into_iter().map(ToString::to_string));
        let shown = Arc::new(Mutex::new((Vt::new(cols, rows, 500).unwrap(), false)));
        let sink = shown.clone();
        let pty = PtyAttach::spawn(
            &argv,
            cols,
            rows,
            Arc::new(move |_, bytes: Vec<u8>| {
                let mut s = sink.lock().unwrap();
                s.1 |= bytes.is_empty();
                s.0.feed(&bytes);
            }),
        )
        .unwrap();
        Window { pty, shown }
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let hosts = self.0.path().join("hosts");
        for e in std::fs::read_dir(&hosts).unwrap().flatten() {
            if let Ok(r) = read_record(&e.path()) {
                kill_host(&hosts, &r, Duration::from_millis(300));
            }
        }
    }
}

struct Window {
    pty: Arc<PtyAttach>,
    shown: Arc<Mutex<(Vt, bool)>>,
}

impl Window {
    fn text(&self) -> String {
        self.shown.lock().unwrap().0.plain_screen()
    }

    fn wait(&self, what: &str) {
        self.wait_for(what, |t| t.contains(what));
    }

    fn wait_for(&self, what: &str, ok: impl Fn(&str) -> bool) {
        let since = Instant::now();
        while !ok(&self.text()) {
            assert!(since.elapsed() < WAIT, "waiting for {what:?} in:\n{}", self.text());
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    fn type_line(&self, line: &str) {
        self.pty.write(format!("{line}\r").as_bytes()).unwrap();
    }
}

fn said(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn hosts(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .count()
}

#[test]
fn an_agent_is_shown_in_two_windows_and_fits_the_one_that_is_typed_in() {
    let rig = Rig::new(AGENT);
    let o = rig.th(&["spawn", "bob", "--on", "claude", "-b"]);
    assert!(o.status.success(), "{}", said(&o));

    let mac = rig.window("bob", 90, 20);
    mac.wait("surface none, xterm-256color");
    mac.wait("size 20 90");
    mac.type_line("from the mac");
    mac.wait("heard from the mac");

    // The second one only looks, so nothing changes for the first.
    let phone = rig.window("bob", 40, 30);
    phone.wait("Sized for another window.");
    phone.wait("heard from the mac");
    assert!(!mac.text().contains("size 30 40"));

    phone.type_line("from the phone");
    phone.wait("size 30 40");
    phone.wait("heard from the phone");
    phone.wait_for("no hint", |t| !t.contains("Sized for"));
    mac.wait("Sized for another window.");
    mac.wait("heard from the phone");

    // Closing a window leaves the agent, and the other one gets the size.
    phone.pty.close();
    mac.wait_for("no hint", |t| !t.contains("Sized for"));
    mac.pty.resize(100, 25).unwrap();
    mac.wait("size 25 100");
    mac.type_line("still here");
    mac.wait("heard still here");

    mac.type_line("quit");
    let since = Instant::now();
    while !mac.shown.lock().unwrap().1 {
        assert!(since.elapsed() < WAIT, "the window should close with the agent");
        std::thread::sleep(Duration::from_millis(30));
    }
    let o = rig.th(&["board", "terminal", "--", "bob"]);
    assert!(!o.status.success() && said(&o).contains("no terminal"), "{}", said(&o));
}

/// Runs the plugin's own hook when a session starts, as Claude Code does.
fn registering(rig: &Rig) {
    const START: &str = r#"
start() {
    echo "{\"session_id\":\"$1\",\"source\":\"$2\",\"cwd\":\"$PWD\"}" >"$HOME/hook"
    CLAUDE_CODE_SESSION_ID=$1 bash HOOK <"$HOME/hook"
}
start aaaa1111 startup
size
"#;
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_th"), rig.at("bin/th")).unwrap();
    let hook = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../claude-plugins/smooth-agent/hooks/register-agent.sh");
    let agent = AGENT.replace("\nsize\n", &START.replace("HOOK", &hook.to_string_lossy()));
    let agent = agent.replace("    echo \"heard", "    [ \"$line\" = clear ] && start bbbb2222 clear\n        echo \"heard");
    std::fs::write(rig.at("bin/claude"), agent).unwrap();
}

/// Which terminal each session is in.
fn terminals(rig: &Rig) -> Vec<(String, String)> {
    let dir = std::fs::read_dir(rig.at("sessions/tmux")).into_iter().flatten().flatten();
    dir.map(|e| (e.file_name().into_string().unwrap(), std::fs::read_to_string(e.path()).unwrap()))
        .collect()
}

#[test]
fn one_that_the_person_typed_opens_elsewhere_and_outlives_its_window() {
    let rig = Rig::new(AGENT);
    registering(&rig);
    let until = |what: &str, ok: &dyn Fn() -> bool| {
        let since = Instant::now();
        while !ok() {
            assert!(since.elapsed() < WAIT, "{what}: {:?}", terminals(&rig));
            std::thread::sleep(Duration::from_millis(30));
        }
    };
    let own = rig.run_in_window(&["live", "run", "claude", "--resume", "x y"], 80, 20);
    // As typed: at this size, and with what this window set.
    own.wait("size 20 80");
    own.wait("surface outer, xterm-256color");
    own.wait("online as 'cc-work-aaaa'");
    until("registered", &|| terminals(&rig).len() == 1);
    let first = terminals(&rig);

    let mac = rig.window("cc-work-aaaa", 100, 30);
    mac.wait("online as 'cc-work-aaaa'");
    mac.type_line("from the mac");
    mac.wait("heard from the mac");
    own.wait("heard from the mac");

    own.pty.close();
    mac.type_line("still here");
    mac.wait("heard still here");

    // A new session in the same window, by the name it had.
    mac.type_line("clear");
    until("moved on", &|| terminals(&rig) == [("bbbb2222".to_string(), first[0].1.clone())]);
    let back = rig.run_in_window(&["resume", "cc-work-aaaa"], 80, 20);
    back.wait("heard still here");
    back.pty.write(b"\x1c").unwrap();
    back.wait("cc-work-aaaa is still running.");
}

#[test]
fn one_in_a_window_of_its_own_is_watched_and_then_moved() {
    let rig = Rig::new(AGENT);
    registering(&rig);
    // Its log, and a new session tells what it was started with.
    let agent = std::fs::read_to_string(rig.at("bin/claude")).unwrap();
    std::fs::write(rig.at("bin/claude"), agent.replace("start aaaa1111", "echo \"args $*\"\nstart aaaa1111")).unwrap();
    let logs = rig.0.path().join("home/.claude/projects/w");
    std::fs::create_dir_all(&logs).unwrap();
    let log = serde_json::json!([
        {"type": "user", "cwd": rig.at("work"), "message": {"content": "fix the login"}},
        {"type": "assistant", "message": {"content": [{"type": "text", "text": "Fixed it."}], "stop_reason": "tool_use"}}
    ]);
    let log: String = log.as_array().unwrap().iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(logs.join("aaaa1111.jsonl"), log).unwrap();

    // Plain, so without any terminal of ours.
    let own = rig.shell("claude --model opus fix; echo shell is back; read -r x", 80, 20);
    own.wait("online as 'cc-work-aaaa'");
    let since = Instant::now();
    while !said(&rig.th(&["agent", "list"])).contains("cc-work-aaaa") {
        assert!(since.elapsed() < WAIT, "it should register");
    }
    let mac = rig.window("cc-work-aaaa", 100, 30);
    mac.wait("Watching cc-work-aaaa");
    mac.wait("❯ fix the login");
    mac.wait("Fixed it.");
    assert_eq!(hosts(&rig.0.path().join("hosts")), 0, "looking on starts nothing");

    mac.pty.write(b"\x14").unwrap();
    mac.wait("Move cc-work-aaaa here?");
    mac.wait("after this turn");
    mac.pty.write(b"n").unwrap();
    own.wait("shell is back");
    own.wait("was moved to another window");
    mac.wait("args --resume aaaa1111 --model opus");
    mac.type_line("here now");
    mac.wait("heard here now");

    let back = rig.run_in_window(&["resume", "cc-work-aaaa"], 80, 20);
    back.wait("heard here now");
}

#[test]
fn a_typed_one_ends_as_if_nothing_were_in_between() {
    let rig = Rig::new("#!/bin/sh\necho \"got $*\"\nexit 3\n");
    let sh = format!("{} live run claude 'a b'; echo code $?", env!("CARGO_BIN_EXE_th"));
    let w = rig.shell(&sh, 80, 20);
    w.wait("got a b");
    w.wait("code 3");
    // No window, no terminal of its own.
    let o = rig.th(&["live", "run", "claude", "a b"]);
    assert!(o.status.code() == Some(3) && said(&o) == "got a b\n", "{}", said(&o));
    let o = rig.th(&["live", "run", "rm"]);
    assert!(!o.status.success() && !said(&o).contains("got"), "{}", said(&o));
}

#[test]
fn one_that_stops_right_away_says_why_and_frees_its_name() {
    let rig = Rig::new("#!/bin/sh\necho 'Not logged in'\nexit 1\n");
    let o = rig.th(&["spawn", "bob", "--on", "claude", "-b"]);
    assert!(!o.status.success() && said(&o).contains("Not logged in"), "{}", said(&o));
    std::fs::write(rig.at("bin/claude"), AGENT).unwrap();
    let o = rig.th(&["spawn", "bob", "--on", "claude", "-b"]);
    assert!(o.status.success(), "{}", said(&o));
}

#[test]
fn what_a_killed_terminal_left_is_cleared_by_the_next_one() {
    let rig = Rig::new(AGENT);
    assert!(rig.th(&["spawn", "ann", "--on", "claude", "-b"]).status.success());
    let dir = rig.0.path().join("hosts");
    let record = std::fs::read_dir(&dir).unwrap().flatten().find_map(|e| read_record(&e.path()).ok()).unwrap();
    for pid in [record.pid, record.child_pid] {
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
    }
    let since = Instant::now();
    while record.host_alive() {
        assert!(since.elapsed() < WAIT);
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(rig.th(&["spawn", "bob", "--on", "claude", "-b"]).status.success());
    assert_eq!(hosts(&dir), 1);
}
