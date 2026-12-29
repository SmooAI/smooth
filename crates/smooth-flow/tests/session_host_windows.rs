//! The session host on Windows (th-2b32a6), with real programs in a real
//! terminal: `tests/session_host.rs` has the protocol, which is the same code.
#![cfg(all(windows, feature = "pty-host"))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, reason = "test assertions")]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use smooth_flow::session_host::adopt::{adopt, kill_host, Found};
use smooth_flow::session_host::client::{spawn_host, ClientError, HostClient, HostCommand, HostEvent, OnEvent, OFFER, READY_TIMEOUT};
use smooth_flow::session_host::protocol::{KillSignal, SpawnRequest};
use smooth_flow::session_host::record::{ensure_private_dir, new_token, read_record, record_path, HostRecord};
use smooth_flow::store::SessionState;
use smooth_flow::{proc, Engine, EngineConfig, HostKind, NewRequest, PtyHost, ServerFrame};

const OWNER: &str = "test-owner";
/// PowerShell's first start on a busy machine takes its time.
const WAIT: Duration = Duration::from_secs(90);

fn host_cmd() -> HostCommand {
    HostCommand {
        program: env!("CARGO_BIN_EXE_smooth-flow-host").into(),
        args: vec![],
    }
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

type Exits = Arc<Mutex<Vec<(Option<i32>, Option<i32>)>>>;
type Output = Arc<Mutex<Vec<u8>>>;

fn watch() -> (Exits, Output, OnEvent) {
    let (exits, output) = (Exits::default(), Output::default());
    let sink = (exits.clone(), output.clone());
    let on_event: OnEvent = Arc::new(move |e| match e {
        HostEvent::Exit { code, signal, .. } => sink.0.lock().unwrap().push((code, signal)),
        HostEvent::Output { data, .. } => sink.1.lock().unwrap().extend(data),
        _ => {}
    });
    (exits, output, on_event)
}

fn exit_of(exits: &Exits) -> (Option<i32>, Option<i32>) {
    until("the exit", || exits.lock().unwrap().first().copied())
}

fn gone(pid: u32) {
    until(&format!("process {pid} to end"), || proc::start_time(pid).is_none().then_some(()));
}

struct Rig {
    root: tempfile::TempDir,
    dir: PathBuf,
}

struct Session {
    id: String,
    req: SpawnRequest,
    record: HostRecord,
    client: HostClient,
    exits: Exits,
    /// What came since we connected.
    output: Output,
}

impl Rig {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("flow-hosts");
        ensure_private_dir(&dir).unwrap();
        Self { root, dir }
    }

    fn request(&self, argv: &[&str]) -> SpawnRequest {
        SpawnRequest {
            token: new_token(),
            dir: self.dir.clone(),
            argv: argv.iter().map(ToString::to_string).collect(),
            cwd: self.root.path().to_path_buf(),
            env: std::env::vars().collect::<BTreeMap<_, _>>(),
            cols: 100,
            rows: 30,
            seq_start: 0,
            scrollback_rows: 5000,
            linger_secs: 60,
            owner: OWNER.into(),
            max_queue_bytes: None,
        }
    }

    fn start(&self, id: &str, argv: &[&str]) -> Session {
        let req = self.request(argv);
        let spawned = spawn_host(&host_cmd(), id, &req, READY_TIMEOUT * 4).unwrap();
        let (exits, output, on_event) = watch();
        let client = HostClient::connect(&spawned.socket, &req.token, OFFER, on_event).unwrap();
        Session {
            id: id.into(),
            req,
            record: read_record(&record_path(&self.dir, id)).unwrap(),
            client,
            exits,
            output,
        }
    }

    fn powershell(&self, id: &str, script: &str) -> Session {
        self.start(id, &["powershell.exe", "-NoProfile", "-NoLogo", "-Command", script])
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if let Ok(rec) = read_record(&e.path()) {
                kill_host(&self.dir, &rec, Duration::from_millis(500));
            }
        }
    }
}

impl Session {
    fn screen(&self, needle: &str) -> String {
        until(&format!("{needle:?} on the screen"), || {
            self.client.screen().ok().map(|s| s.text).filter(|t| t.contains(needle))
        })
    }
}

#[test]
fn a_program_runs_and_its_last_words_and_exit_code_are_kept() {
    let rig = Rig::new();
    let s = rig.start("fs-0000a001", &["cmd.exe", "/d", "/c", "echo hello from cmd& exit 3"]);
    assert_eq!(exit_of(&s.exits), (Some(3), None));
    assert!(s.client.screen().unwrap().text.contains("hello from cmd"));

    // A lot of output right before the end.
    let s = rig.powershell("fs-0000a002", "$x = Read-Host 'ready'; 1..1500 | % { \"line $_\" }; exit 260");
    s.screen("ready");
    s.client.input(b"\r").unwrap();
    assert_eq!(exit_of(&s.exits), (Some(260), None), "more than a byte of it");
    assert!(s.client.screen().unwrap().text.contains("line 1500"));
    let all = s.client.snapshot(1 << 22).unwrap();
    assert!(String::from_utf8_lossy(&all.data).contains("line 1300"));
    // Nothing is lost on the way, also what the history no longer has.
    let output = String::from_utf8_lossy(&s.output.lock().unwrap()).into_owned();
    let came: BTreeSet<u32> = output
        .split("line ")
        .filter_map(|s| s.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok())
        .collect();
    let lost: Vec<_> = (1..=1500).filter(|n| !came.contains(n)).collect();
    assert!(lost.is_empty(), "{} lines never came: {lost:?}", lost.len());

    s.client.release().unwrap();
    gone(s.record.pid);
    assert!(!record_path(&rig.dir, &s.id).exists());
}

#[test]
fn it_reads_what_is_typed_and_sees_the_size_change() {
    let rig = Rig::new();
    let s = rig.powershell(
        "fs-0000a003",
        "$x = Read-Host 'ready'; \"got=$x\"; $y = Read-Host 'size'; \"width=$($Host.UI.RawUI.WindowSize.Width)\"; Read-Host 'end'; exit 7",
    );
    s.screen("ready");
    s.client.input("grüße & more\r".as_bytes()).unwrap();
    s.screen("got=grüße & more");
    s.client.resize(77, 20).unwrap();
    s.client.input(b"\r").unwrap();
    s.screen("width=77");
    s.client.input(b"\r").unwrap();
    assert_eq!(exit_of(&s.exits), (Some(7), None));
}

/// A program and one it started in the background.
fn tree(rig: &Rig, id: &str) -> (Session, u32) {
    let s = rig.powershell(
        id,
        "$p = Start-Process ping.exe -ArgumentList '-n','600','127.0.0.1' -WindowStyle Hidden -PassThru; \"child=$($p.Id);\"; ping.exe -n 600 127.0.0.1",
    );
    let screen = s.screen("child=");
    let pid = screen.split("child=").nth(1).unwrap().split(';').next().unwrap().parse().unwrap();
    assert!(proc::start_time(pid).is_some());
    (s, pid)
}

#[test]
fn a_kill_ends_everything_the_session_started() {
    let rig = Rig::new();
    let (s, background) = tree(&rig, "fs-0000a004");
    s.client.kill(KillSignal::Kill, Duration::ZERO).unwrap();
    assert_eq!(exit_of(&s.exits), (None, Some(9)));
    gone(background);
    gone(s.record.child_pid);

    // Asked first, like closing its window.
    let s = rig.start("fs-0000a005", &["ping.exe", "-n", "600", "127.0.0.1"]);
    s.screen("127.0.0.1");
    s.client.kill(KillSignal::Term, Duration::from_secs(20)).unwrap();
    assert_eq!(exit_of(&s.exits), (None, Some(15)));
    gone(s.record.child_pid);
    s.client.release().unwrap();
    gone(s.record.pid);
}

#[test]
fn nothing_outlives_a_host_that_dies() {
    let rig = Rig::new();
    let (s, background) = tree(&rig, "fs-0000a006");
    assert!(kill_host(&rig.dir, &s.record, Duration::from_millis(200)));
    gone(s.record.pid);
    gone(s.record.child_pid);
    gone(background);
    assert!(!record_path(&rig.dir, &s.id).exists());
}

#[test]
fn a_restarted_daemon_finds_its_sessions_again() {
    let rig = Rig::new();
    let s = rig.powershell("fs-0000a007", "$x = Read-Host 'ready'; \"got=$x\"; Read-Host 'more'");
    s.screen("ready");
    drop(s.client);
    let found = adopt(&rig.dir, OWNER, OFFER, &|_| Arc::new(|_| {}));
    let Some(Found::Live { client, .. }) = found.into_iter().next() else {
        panic!("not found again")
    };
    assert!(client.hello().running);
    assert!(client.screen().unwrap().text.contains("ready"));
    client.input(b"again\r").unwrap();
    until("the answer", || client.screen().unwrap().text.contains("got=again").then_some(()));
}

#[test]
fn a_wrong_token_is_refused_and_the_host_keeps_serving() {
    let rig = Rig::new();
    let s = rig.powershell("fs-0000a008", "Read-Host 'ready'");
    for wrong in [new_token().as_str(), "", &s.req.token[..63]] {
        assert!(matches!(
            HostClient::connect(&s.record.socket, wrong, OFFER, Arc::new(|_| {})),
            Err(ClientError::Auth(_))
        ));
    }
    s.client.ping().unwrap();
    s.screen("ready");
}

#[test]
fn an_open_folder_and_a_dangerous_script_are_refused() {
    let rig = Rig::new();
    let open = rig.root.path().join("open");
    std::fs::create_dir(&open).unwrap();
    let mut req = rig.request(&["cmd.exe", "/d", "/c", "exit"]);
    req.dir.clone_from(&open);
    let e = spawn_host(&host_cmd(), "fs-0000a009", &req, READY_TIMEOUT).unwrap_err().to_string();
    assert!(e.contains("for this user only"), "{e}");
    assert_eq!(std::fs::read_dir(&open).unwrap().count(), 0, "and no token was put there");

    let script = rig.root.path().join("tool.cmd");
    let marker = rig.root.path().join("marker");
    std::fs::write(&script, "@echo ran %*\r\n").unwrap();
    let script = script.to_str().unwrap();
    let prompt = format!("fix \"a\" & echo x> \"{}\"", marker.display());
    let e = spawn_host(&host_cmd(), "fs-0000a00a", &rig.request(&[script, &prompt]), READY_TIMEOUT)
        .unwrap_err()
        .to_string();
    assert!(e.contains("is a script"), "{e}");
    assert!(!marker.exists());
    let s = rig.start("fs-0000a00b", &[script, "two words"]);
    assert_eq!(exit_of(&s.exits), (Some(0), None));
    assert!(s.client.screen().unwrap().text.contains("two words"));
}

fn engine(root: &Path, hosts: &Path) -> Engine {
    std::fs::create_dir_all(root.join(".smooth")).unwrap();
    Engine::open(EngineConfig {
        db_path: root.join(".smooth/flow.db"),
        default_project: root.into(),
        version: "t".into(),
        machine_label: "m".into(),
        home: root.into(),
        daemon_url: None,
        harness_doctor: false,
        boot_watch: false,
        repo_root: None,
        host: smooth_flow::host::default_host(),
        pty_host: Some(Arc::new(PtyHost::new(OWNER, hosts, host_cmd()))),
        new_host: HostKind::Pty,
        status_windows: smooth_flow::status::StatusWindows::default(),
    })
    .unwrap()
}

/// What the daemon does when somebody opens a terminal.
#[test]
fn the_engine_opens_the_users_shell() {
    let rig = Rig::new();
    let e = engine(rig.root.path(), &rig.dir);
    let s = e
        .new_session(NewRequest {
            kind: "shell".parse().unwrap(),
            worktree: Some(rig.root.path().to_string_lossy().into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(s.host, HostKind::Pty);
    let screen = |needle: &str| {
        until(&format!("{needle:?} on the screen"), || match e.snapshot(&s.id).unwrap() {
            ServerFrame::Screen { text, .. } => text.contains(needle).then_some(()),
            other => panic!("{other:?}"),
        });
    };
    screen("PS ");
    e.send(&s.id, "echo \"hi-$(40+2)\"").unwrap();
    screen("hi-42");
    e.send(&s.id, "exit 7").unwrap();
    let dead = until("the end", || {
        e.supervise_tick().unwrap();
        e.get(&s.id).unwrap().filter(|s| s.state == SessionState::Dead)
    });
    assert_eq!(dead.exit_code, Some(7));
}
