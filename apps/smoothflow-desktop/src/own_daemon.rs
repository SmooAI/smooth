//! The daemon that came with an installed app. The app starts it and keeps it
//! running, like the Mac app. It ends with the app, also when that crashes: the
//! app holds the other end of its stdin. The sessions live on in processes of
//! their own, and the next daemon finds them.
//!
//! Its address is in a file, so a second copy of the app uses the first one's
//! daemon, and starts its own when that one goes. With `$SMOOTH_FLOW_ADDR`
//! set, or in a copy that has no daemon beside it (a build), the app only looks
//! for one that runs ([`crate::discovery`]).

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::discovery::{self, Endpoint};
use crate::install::Installed;

const ADDRESS: &str = "smoothflow-daemon.addr";
const LOG: &str = "smoothflow-daemon.log";
/// Said when it doesn't.
pub const NO_START: &str = "SmoothFlow's daemon didn't start. ~/.smooth/smoothflow-daemon.log says why.";
const RELAY_ID: &str = "smoothflow-relay-device-id";
const STARTS_WITHIN: Duration = Duration::from_secs(60);
const ANSWERS_WITHIN: Duration = Duration::from_secs(5);
const ENDS_WITHIN: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct OwnDaemon {
    program: PathBuf,
    home: PathBuf,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    child: Option<Child>,
    /// The app is about to quit: don't start another.
    is_ended: bool,
}

impl OwnDaemon {
    /// The one that came with this copy of the app.
    #[must_use]
    pub fn of(installed: &Installed, home: &Path) -> Option<Self> {
        let is_told = std::env::var("SMOOTH_FLOW_ADDR").is_ok_and(|a| !a.trim().is_empty());
        if is_told {
            return None;
        }
        // Sessions outlive the version they were started with, so what is on
        // their PATH must too.
        let current = installed.root.join("current").join(crate::install::DAEMON);
        let program = if current.is_file() { current } else { installed.daemon()? };
        Some(Self::new(program, home))
    }

    #[must_use]
    pub fn new(program: PathBuf, home: &Path) -> Self {
        Self {
            program,
            home: home.to_path_buf(),
            state: Arc::default(),
        }
    }

    fn smooth_dir(&self) -> PathBuf {
        self.home.join(".smooth")
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where it answers. Starts it if it doesn't; blocks until it does.
    #[must_use]
    pub fn locate(&self) -> Option<Endpoint> {
        let file = self.smooth_dir().join(ADDRESS);
        let known = std::fs::read_to_string(&file).ok().and_then(|a| a.trim().parse().ok());
        if let Some(found) = known.and_then(|a| self.at(a)) {
            return Some(found);
        }
        // One of ours that no longer answers.
        self.stop();
        let addr = free_address()?;
        std::fs::create_dir_all(self.smooth_dir()).ok()?;
        let log = std::fs::File::create(self.smooth_dir().join(LOG)).ok()?;
        let mut command = Command::new(&self.program);
        command
            .args(["operator", "--addr", &addr.to_string()])
            .current_dir(&self.home)
            .envs(self.environment(|name| std::env::var(name).ok()))
            // Its token is the one in the file, for every copy of the app.
            .env_remove("SMOOTH_LOCAL_TOKEN")
            .stdin(Stdio::piped())
            .stdout(log.try_clone().ok()?)
            .stderr(log);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        {
            let mut state = self.state();
            if state.is_ended {
                return None;
            }
            state.child = Some(command.spawn().ok()?);
        }
        let deadline = Instant::now() + STARTS_WITHIN;
        while Instant::now() < deadline {
            if let Some(found) = self.at(addr) {
                std::fs::write(&file, addr.to_string()).ok()?;
                return Some(found);
            }
            // Gone already, or stopped because the app quits.
            if self.state().child.as_mut().is_none_or(|c| !matches!(c.try_wait(), Ok(None))) {
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }

    /// The daemon at `addr`, once it answers and has a token.
    fn at(&self, addr: SocketAddr) -> Option<Endpoint> {
        if !addr.ip().is_loopback() {
            return None;
        }
        TcpStream::connect_timeout(&addr, Duration::from_millis(500)).ok()?;
        let token = std::fs::read_to_string(self.smooth_dir().join("operator-token")).ok();
        let found = discovery::resolve(Some(addr.to_string()), None, None, [None, None], token)?;
        // Something else may have the port by now: a daemon has a health page.
        let is_a_daemon = crate::http::ask(&found, "/health", None, ANSWERS_WITHIN).is_ok_and(|(status, _)| status == 200);
        (found.token.is_some() && is_a_daemon).then_some(found)
    }

    /// What it runs with: its own files beside a Big Smooth's, as on the Mac.
    fn environment(&self, env: impl Fn(&str) -> Option<String>) -> Vec<(String, String)> {
        let file = |name: &str| self.smooth_dir().join(name).to_string_lossy().into_owned();
        let beside = self.program.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut dirs = vec![beside, self.home.join(".local/bin"), self.home.join(".cargo/bin")];
        dirs.extend(std::env::split_paths(&env("PATH").unwrap_or_default()));
        let mut all = vec![
            ("SMOOTHFLOW_PARENT".to_string(), "ai.smoo.smoothflow".to_string()),
            ("SMOOTH_ALLOW_SECOND_DAEMON".into(), "1".into()),
            ("SMOOTH_STOP_WITH_STDIN".into(), "1".into()),
            ("SMOOTH_OPERATOR_DB".into(), file("smoothflow-operator.db")),
            ("SMOOTH_FLOW_DB".into(), file("smoothflow-flow.db")),
            ("SMOOTH_FLOW_TMUX_SOCKET".into(), "smoothflow".into()),
            ("SMOOTH_TAILSCALE_SERVE".into(), "0".into()),
            ("SMOOTH_RELAY_KIND".into(), "flow".into()),
        ];
        if let Some(id) = self.relay_id() {
            all.push(("SMOOTH_RELAY_DEVICE_ID".into(), id));
        }
        if let Some(path) = std::env::join_paths(dirs).ok().and_then(|p| p.into_string().ok()) {
            all.push(("PATH".into(), path));
        }
        all
    }

    /// Phones know this daemon by it, so it stays the same.
    fn relay_id(&self) -> Option<String> {
        let file = self.smooth_dir().join(RELAY_ID);
        let is_id = |s: &String| (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        if let Some(id) = std::fs::read_to_string(&file).ok().map(|s| s.trim().to_string()).filter(is_id) {
            return Some(id);
        }
        let mut bytes = [0u8; 6];
        getrandom::fill(&mut bytes).ok()?;
        let id = bytes.iter().fold("daemon-".to_string(), |id, b| format!("{id}{b:02x}"));
        std::fs::write(&file, &id).ok()?;
        Some(id)
    }

    /// End it, if this app started it, and start no other until
    /// [`Self::resume`].
    pub fn end(&self) {
        self.state().is_ended = true;
        self.stop();
    }

    /// The app goes on after all.
    pub fn resume(&self) {
        self.state().is_ended = false;
    }

    fn stop(&self) {
        let Some(mut child) = self.state().child.take() else { return };
        // The end of its stdin asks it to stop, so that it takes its address
        // back.
        drop(child.stdin.take());
        let deadline = Instant::now() + ENDS_WITHIN;
        while Instant::now() < deadline {
            if !matches!(child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn free_address() -> Option<SocketAddr> {
    TcpListener::bind(("127.0.0.1", 0)).ok()?.local_addr().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_has_its_own_files_and_finds_what_came_with_the_app() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".smooth")).unwrap();
        let d = OwnDaemon::new(tmp.path().join("app").join("smooth-daemon"), tmp.path());
        let before = std::env::join_paths(["one", "two"]).unwrap().into_string().unwrap();
        let env = |d: &OwnDaemon| d.environment(|n| (n == "PATH").then(|| before.clone()));
        let first = env(&d);
        let get = |name: &str| first.iter().find(|(k, _)| k == name).unwrap().1.clone();
        let dirs: Vec<PathBuf> = std::env::split_paths(&get("PATH")).collect();
        assert_eq!(dirs.first(), Some(&tmp.path().join("app")));
        assert!(dirs.ends_with(&["one".into(), "two".into()]));
        assert!(get("SMOOTH_FLOW_DB").ends_with("smoothflow-flow.db"));
        let id = get("SMOOTH_RELAY_DEVICE_ID");
        assert!(id.starts_with("daemon-") && id.len() == 19, "{id}");
        assert_eq!(first, env(&d), "the id stays");
        std::fs::write(tmp.path().join(".smooth").join(RELAY_ID), "a b\r\nc").unwrap();
        assert_ne!(env(&d), first, "not an id: a new one");
    }

    #[test]
    fn a_daemon_that_does_not_start_is_no_daemon() {
        let tmp = tempfile::tempdir().unwrap();
        let d = OwnDaemon::new(tmp.path().join("none"), tmp.path());
        assert_eq!(d.locate(), None);
        // One that ends at once is not waited for.
        let ends = if cfg!(windows) { r"C:\Windows\System32\hostname.exe" } else { "/bin/ls" };
        let d = OwnDaemon::new(ends.into(), tmp.path());
        let started = Instant::now();
        assert_eq!(d.locate(), None);
        assert!(started.elapsed() < STARTS_WITHIN / 2);
        // While the app quits, nothing is started.
        d.end();
        assert!(d.locate().is_none() && d.state().child.is_none());
    }

    #[test]
    fn only_a_daemon_of_this_computer_is_taken_from_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join(".smooth")).unwrap();
        std::fs::write(tmp.path().join(".smooth/operator-token"), "t").unwrap();
        let d = OwnDaemon::new("none".into(), tmp.path());
        assert_eq!(d.at("192.0.2.1:80".parse().unwrap()), None);
        // Listens, but isn't a daemon.
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = other.local_addr().unwrap();
        let answers = std::thread::spawn(move || drop(other.accept().and_then(|_| other.accept())));
        assert_eq!(d.at(addr), None);
        answers.join().unwrap();
    }
}
