//! An installed copy, on every system: the daemon that came with it starts,
//! gives a shell a terminal and ends with the app; the shell lives on, and the
//! next start finds it.
//!
//! `$SMOOTHFLOW_INSTALLED` is the folder of an installed version (CI installs
//! the package it just built); without it there is nothing to test. On Windows
//! it runs in the person's own `~/.smooth`, so only on a throwaway machine.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedReceiver;
use smooth_flow_client::keymap::{Action, Keymap, Platform};
use smooth_flow_client::pane::Rect;
use smooth_flow_client::SessionState;
use smoothflow_desktop::app_core::{Confirmed, Core};
use smoothflow_desktop::install::{Installed, APP};
use smoothflow_desktop::keys::Key;
use smoothflow_desktop::layout::CellMetrics;
use smoothflow_desktop::net::{self, Event};
use smoothflow_desktop::own_daemon::{OwnDaemon, NO_START};

const WAIT: Duration = Duration::from_secs(120);
const METRICS: CellMetrics = CellMetrics { width: 8.0, height: 16.0 };
const AREA: Rect = Rect {
    x: 0.0,
    y: 0.0,
    w: 800.0,
    h: 500.0,
};

struct App {
    core: Core,
    events: UnboundedReceiver<Event>,
}

impl App {
    fn start(daemon: &OwnDaemon) -> Self {
        let daemon = daemon.clone();
        let (out, events) = net::start_with(move || daemon.locate().ok_or_else(|| NO_START.to_string()));
        let core = Core::new(out, Keymap::defaults(Platform::current()), String::new());
        Self { core, events }
    }

    fn wait(&mut self, what: &str, is_so: impl Fn(&Core) -> bool) {
        let started = Instant::now();
        while !is_so(&self.core) {
            assert!(
                started.elapsed() < WAIT,
                "{what}\n{:?} {:?}\n{:#?}\n{}",
                self.core.connection,
                self.core.notice,
                self.core.ordered(),
                self.core.terminals.keys().map(|id| screen(&self.core, id).join("\n")).collect::<String>()
            );
            while let Ok(ev) = self.events.try_recv() {
                self.core.apply(ev);
            }
            self.core.layout(AREA, METRICS);
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Have the shell in front work something out: `6 * 7 = 42` said as text
    /// would prove nothing.
    fn ask_shell(&mut self, id: &str, word: &str) {
        for ch in format!("echo {word}-$((6*7))").chars() {
            let (s, key) = (ch.to_string(), if ch == ' ' { "space".into() } else { ch.to_string() });
            let key = Key {
                key: &key,
                key_char: Some(&s),
                ..Key::default()
            };
            assert!(self.core.key(key).is_empty());
        }
        assert!(self
            .core
            .key(Key {
                key: "enter",
                ..Key::default()
            })
            .is_empty());
        let want = format!("{word}-42");
        self.wait(&format!("the shell says {want}"), |c| screen(c, id).iter().any(|l| l.trim() == want));
    }
}

fn screen(core: &Core, id: &str) -> Vec<String> {
    core.terminals
        .get(id)
        .map_or_else(Vec::new, |t| (0..t.size().1).map(|l| t.line_text(l)).collect())
}

fn has_prompt(core: &Core, id: &str) -> bool {
    screen(core, id).iter().any(|l| !l.trim().is_empty())
}

#[test]
fn an_installed_copy_works_alone_and_its_shells_outlive_it() {
    let Some(dir) = std::env::var_os("SMOOTHFLOW_INSTALLED").map(PathBuf::from) else {
        eprintln!("skipped: $SMOOTHFLOW_INSTALLED is not set");
        return;
    };
    let installed = Installed::of(&dir.join(APP)).expect("a folder of our own layout");
    let program = installed.daemon().expect("it brings its daemon");
    let scratch = tempfile::tempdir().unwrap();
    let home = if cfg!(windows) {
        dirs_next::home_dir().unwrap()
    } else {
        std::env::set_var("HOME", scratch.path());
        scratch.path().to_path_buf()
    };
    std::env::set_var("SMOOTH_RELAY", "0");
    std::env::set_var("SMOOTH_FLOW_HARNESS_DOCTOR", "0");

    let first = OwnDaemon::new(program.clone(), &home);
    let mut app = App::start(&first);
    app.wait("the daemon starts and answers", |c| c.endpoint.is_some() && !c.home.is_empty());
    for f in app.core.act(Action::NewSession) {
        let loaded = f.run();
        app.core.loaded(loaded);
    }
    let sheet = app.core.sheet.as_ref().expect("the sheet is open");
    assert_eq!(sheet.error, None);
    for _ in 0..sheet.rows.len() {
        if app.core.sheet.as_ref().and_then(|s| s.selected()).is_some_and(|r| r.kind == "shell") {
            break;
        }
        assert!(app.core.key(Key { key: "down", ..Key::default() }).is_empty());
    }
    assert!(app
        .core
        .key(Key {
            key: "enter",
            ..Key::default()
        })
        .is_empty());
    app.wait("the shell opens", |c| c.surfaces.focused_session().is_some());
    let id = app.core.surfaces.focused_session().unwrap().to_string();
    app.wait("the shell's prompt", |c| has_prompt(c, &id));
    app.ask_shell(&id, "first");

    // The app quits, and its daemon with it.
    let address = std::fs::read_to_string(home.join(".smooth/smoothflow-daemon.addr")).unwrap();
    first.end();
    drop(app);
    // Nor does the shell's process keep its port: on Windows a child inherits
    // sockets that aren't closed to it, and the next start would wait on it.
    assert!(std::net::TcpStream::connect(address.trim()).is_err(), "the daemon ended");
    assert!(first.locate().is_none());

    // The next start has the shell, with what it said.
    let second = OwnDaemon::new(program, &home);
    let mut app = App::start(&second);
    app.wait("the shell is still there", |c| {
        c.sessions.get(&id).is_some_and(|s| s.state != SessionState::Dead)
    });
    app.core.show_session(&id);
    app.wait("what it said", |c| screen(c, &id).iter().any(|l| l.trim() == "first-42"));
    app.ask_shell(&id, "second");

    assert!(app.core.act(Action::Kill).is_empty());
    let (_, kill) = app
        .core
        .dialog
        .clone()
        .expect("Kill asks first")
        .buttons
        .into_iter()
        .find(|(_, c)| matches!(c, Confirmed::Kill { .. }))
        .unwrap();
    app.core.confirm(kill);
    app.wait("the shell ends", |c| {
        c.sessions.get(&id).is_none_or(|s| matches!(s.state, SessionState::Dead | SessionState::Done))
    });
    second.end();
}
