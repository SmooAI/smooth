//! The session host's system calls on Unix.

use std::io;
use std::os::unix::fs::{FileTypeExt as _, PermissionsExt as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use nix::sys::signal::{kill, killpg, Signal};
use nix::sys::wait::{waitpid, WaitStatus};
use nix::unistd::Pid;
use portable_pty::{CommandBuilder, SlavePty};

use super::super::protocol::KillSignal;
use super::super::record::HostRecord;

/// The terminal ends by itself once its last process has.
pub const TERMINAL_OUTLIVES_CHILD: bool = false;

/// A Unix socket path longer than this is moved under `$TMPDIR` (macOS's
/// `sun_path` holds 104 bytes with its NUL, Linux's 108).
pub const MAX_SOCKET_PATH: usize = 100;

pub type Stream = UnixStream;

/// Connect to the host listening at `path`.
///
/// # Errors
/// When nobody listens there.
pub fn connect(path: &Path) -> io::Result<Stream> {
    UnixStream::connect(path)
}

/// The host's end: a socket only this user can open.
pub struct Listener(UnixListener);

impl Listener {
    /// Bind `path` at mode 0600 with no window where it is wider.
    ///
    /// # Errors
    /// When something that isn't a dead host's socket is there.
    pub fn bind(path: &Path) -> Result<Self> {
        match std::fs::symlink_metadata(path) {
            // A dead host's socket. Never remove anything that isn't a socket.
            Ok(m) if m.file_type().is_socket() => std::fs::remove_file(path).with_context(|| format!("remove stale {}", path.display()))?,
            Ok(_) => bail!("{} exists and is not a socket", path.display()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("stat {}", path.display())),
        }
        // Single-threaded here, so the process-wide umask can't race.
        let old = nix::sys::stat::umask(nix::sys::stat::Mode::from_bits_truncate(0o077));
        let bound = UnixListener::bind(path);
        nix::sys::stat::umask(old);
        let listener = bound.with_context(|| format!("bind {}", path.display()))?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).with_context(|| format!("chmod {}", path.display()))?;
        Ok(Self(listener))
    }

    /// The next connection.
    ///
    /// # Errors
    /// When accepting it failed; the next call may well work.
    pub fn accept(&self) -> io::Result<Stream> {
        self.0.accept().map(|(s, _)| s)
    }
}

/// The uid of the peer on `s`.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn peer_uid(s: &Stream) -> Option<u32> {
    nix::sys::socket::getsockopt(s, nix::sys::socket::sockopt::PeerCredentials)
        .ok()
        .map(|c| c.uid())
}

/// The uid of the peer on `s`.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn peer_uid(s: &Stream) -> Option<u32> {
    nix::unistd::getpeereid(s).ok().map(|(uid, _)| uid.as_raw())
}

/// Is this user at the other end of `s`?
#[must_use]
pub fn is_mine(s: &Stream) -> bool {
    super::peer_allowed(peer_uid(s).as_ref(), &nix::unistd::geteuid().as_raw())
}

/// Start a host. It leaves our session by itself ([`detach`]).
///
/// # Errors
/// When it can't be started.
pub fn spawn_apart(cmd: &mut Command) -> io::Result<std::process::Child> {
    cmd.spawn()
}

/// A new session and process group: a daemon crash, or a `^C` to the daemon's
/// terminal, can't reach us. Also leaves the folder we were started in.
///
/// # Errors
/// When this process leads a process group already.
pub fn detach() -> Result<()> {
    if nix::unistd::setsid().is_err() {
        // Already a session leader (someone ran us that way): fine.
        let me = nix::unistd::getpid();
        if nix::unistd::getsid(None).ok() != Some(me) {
            bail!("setsid failed: this process leads a process group; spawn the host without process_group(0)");
        }
    }
    std::env::set_current_dir("/").context("chdir /")
}

/// Point stdin, stdout and stderr at /dev/null once the daemon has the ready
/// line, so the daemon's pipes can close.
pub fn detach_stdio() {
    if let Ok(null) = std::fs::OpenOptions::new().read(true).write(true).open("/dev/null") {
        use std::os::fd::AsRawFd as _;
        for fd in 0..=2 {
            let _ = nix::unistd::dup2(null.as_raw_fd(), fd);
        }
    }
}

/// The program in the terminal, with everything it starts.
pub struct Child {
    pid: u32,
}

impl Child {
    /// Start `cmd` on `slave`. It becomes a session leader there (portable-pty
    /// runs setsid + TIOCSCTTY), so its pid is also its process group: one
    /// killpg reaches the whole tree.
    ///
    /// # Errors
    /// When it can't be started.
    pub fn spawn(slave: &dyn SlavePty, cmd: CommandBuilder) -> Result<Self> {
        let child = slave.spawn_command(cmd)?;
        let pid = child.process_id().context("child has no pid")?;
        // Reaped by `wait`, not through this handle.
        Ok(Self { pid })
    }

    #[must_use]
    pub const fn pid(&self) -> u32 {
        self.pid
    }

    /// Wait for it to end: its exit code, or the signal that ended it.
    #[must_use]
    pub fn wait(&self) -> (Option<i32>, Option<i32>) {
        loop {
            match waitpid(to_pid(self.pid), None) {
                Ok(WaitStatus::Exited(_, c)) => return (Some(c), None),
                Ok(WaitStatus::Signaled(_, s, _)) => return (None, Some(s as i32)),
                Ok(_) | Err(nix::errno::Errno::EINTR) => {}
                // Nobody else reaps it, so this "can't happen"; report an
                // unknown status rather than hang.
                Err(_) => return (None, None),
            }
        }
    }

    /// Signal its process group. Only before [`Self::wait`] has returned:
    /// after that its pid may be somebody else's.
    pub fn signal(&self, signal: KillSignal) {
        let _ = killpg(to_pid(self.pid), to_signal(signal));
        let _ = kill(to_pid(self.pid), to_signal(signal));
    }
}

fn to_pid(p: u32) -> Pid {
    Pid::from_raw(i32::try_from(p).unwrap_or(i32::MAX))
}

const fn to_signal(s: KillSignal) -> Signal {
    match s {
        KillSignal::Term => Signal::SIGTERM,
        KillSignal::Kill => Signal::SIGKILL,
    }
}

/// Signal a host from outside, and its child's group if `child_runs`.
pub fn signal_host(record: &HostRecord, child_runs: bool, signal: KillSignal) {
    if child_runs {
        let _ = killpg(to_pid(record.child_pid), to_signal(signal));
    }
    let _ = kill(to_pid(record.pid), to_signal(signal));
}

/// Create `dir` (and parents) with mode 0700 if missing.
///
/// Then refuse it unless it is a real directory owned by this user and closed to group and
/// world. Nothing is chmodded behind the user's back: a too-open existing
/// directory is an error, not a fix-up.
///
/// # Errors
/// When the directory can't be made, or fails the checks.
pub fn private_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _};
    if !dir.is_absolute() {
        bail!("host dir {} is not absolute", dir.display());
    }
    if let Err(e) = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir) {
        if !dir.is_dir() {
            return Err(e).with_context(|| format!("create {}", dir.display()));
        }
    }
    let meta = std::fs::symlink_metadata(dir).with_context(|| format!("stat {}", dir.display()))?;
    if !meta.file_type().is_dir() {
        bail!("{} is not a directory (a symlink is refused)", dir.display());
    }
    let me = nix::unistd::geteuid().as_raw();
    if meta.uid() != me {
        bail!("{} is owned by uid {}, not this user ({me})", dir.display(), meta.uid());
    }
    if meta.mode() & 0o077 != 0 {
        bail!(
            "{} has mode {:o}; it must not be group- or world-accessible (0700)",
            dir.display(),
            meta.mode() & 0o777
        );
    }
    Ok(())
}

/// Where the host binds its socket: `<dir>/<id>.sock`, or
/// `$TMPDIR/smooth-flow-<uid>/<id>.sock` when that is too long for a Unix
/// socket. The fallback directory gets the same 0700 checks.
///
/// # Errors
/// When the fallback directory fails [`private_dir`], or even it is too long.
pub fn endpoint(dir: &Path, id: &str) -> Result<PathBuf> {
    let direct = dir.join(format!("{id}.sock"));
    if direct.as_os_str().len() <= MAX_SOCKET_PATH {
        return Ok(direct);
    }
    let fallback_dir = std::env::temp_dir().join(format!("smooth-flow-{}", nix::unistd::geteuid().as_raw()));
    private_dir(&fallback_dir)?;
    let p = fallback_dir.join(format!("{id}.sock"));
    if p.as_os_str().len() > MAX_SOCKET_PATH {
        bail!("socket path {} is too long for a Unix socket", p.display());
    }
    Ok(p)
}

/// Delete a dead host's socket. Only when it is a socket named for this id, so
/// a tampered record can't point us at some other file.
pub fn remove_endpoint(record: &HostRecord) {
    let sock_name = format!("{}.sock", record.id);
    if record.socket.file_name().is_some_and(|n| n.to_string_lossy() == sock_name)
        && std::fs::symlink_metadata(&record.socket).is_ok_and(|m| m.file_type().is_socket())
    {
        let _ = std::fs::remove_file(&record.socket);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;

    #[test]
    fn private_dir_is_made_0700_and_open_dirs_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("a").join("flow-hosts");
        private_dir(&d).unwrap();
        assert_eq!(std::fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700);
        private_dir(&d).unwrap();

        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        let e = private_dir(&d).unwrap_err().to_string();
        assert!(e.contains("group- or world-accessible"), "{e}");
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o710)).unwrap();
        assert!(private_dir(&d).is_err(), "group execute is access too");

        // A symlink to a private dir is refused: it could be swapped.
        let real = tmp.path().join("real");
        private_dir(&real).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(private_dir(&link).is_err());

        assert!(private_dir(Path::new("relative/dir")).is_err());
    }

    #[test]
    fn long_socket_paths_fall_back_to_tmpdir() {
        let tmp = tempfile::tempdir().unwrap();
        let short = endpoint(tmp.path(), "fs-00000001").unwrap();
        if tmp.path().as_os_str().len() + 17 <= MAX_SOCKET_PATH {
            assert_eq!(short, tmp.path().join("fs-00000001.sock"));
        }
        let deep = tmp.path().join("x".repeat(120));
        let p = endpoint(&deep, "fs-00000001").unwrap();
        assert!(p.as_os_str().len() <= MAX_SOCKET_PATH, "{}", p.display());
        assert!(p.starts_with(std::env::temp_dir()), "{}", p.display());
        assert!(p.ends_with("fs-00000001.sock"));
    }
}
