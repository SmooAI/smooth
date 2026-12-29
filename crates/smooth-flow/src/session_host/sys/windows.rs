//! The session host's system calls on Windows (th-2b32a6).
//!
//! No `unsafe` here: the pipe comes from `interprocess`, the job object from
//! `win32job`, who a process belongs to from `sysinfo`.
//!
//! What keeps other users out:
//! - the pipe's access list names this user and nobody else, connections from
//!   other computers are refused, and its name holds 128 random bits;
//! - the host looks up whose process connected before it reads a byte, and the
//!   client whose process listens before it sends the token;
//! - the records (with the token) are in a folder whose access list names this
//!   user and nobody else, set and read back before anything is put into it.

use std::future::Future as _;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::OwnedHandle;
use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::task::{Context as Cx, Poll, Wake, Waker};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use interprocess::os::windows::named_pipe::pipe_mode::Bytes;
use interprocess::os::windows::named_pipe::tokio::{DuplexPipeStream, PipeListener};
use interprocess::os::windows::named_pipe::PipeListenerOptions;
use interprocess::os::windows::security_descriptor::SecurityDescriptor;
use portable_pty::{CommandBuilder, SlavePty};
use tokio::io::{AsyncRead as _, AsyncWrite as _, ReadBuf};
use tokio::runtime::Runtime;

use super::super::protocol::KillSignal;
use super::super::record::HostRecord;

/// Windows keeps the terminal, and its output pipe, open until the host closes
/// it.
pub const TERMINAL_OUTLIVES_CHILD: bool = true;

/// Only pipes of this computer: a record can't send the token anywhere else.
const LOCAL_PIPE: &str = r"\\.\pipe\";
/// How long a busy pipe may stay busy.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const BUFFER: u32 = 64 * 1024;

const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
/// The other end may see who we are, but not act as us.
const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;
const ERROR_PIPE_BUSY: i32 = 231;

const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What a console program ends with when its window is closed.
const STATUS_CONTROL_C_EXIT: u32 = 0xC000_013A;
const SIGKILL: i32 = 9;
const SIGTERM: i32 = 15;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits for the pipes in the background. The callers block on their own
/// threads ([`block_on`]).
fn runtime() -> io::Result<&'static Runtime> {
    static RUNTIME: OnceLock<Option<Runtime>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("flow-pipe")
                .enable_io()
                .build()
                .ok()
        })
        .as_ref()
        .ok_or_else(|| io::Error::other("can't start the pipe runtime"))
}

struct ThreadWaker(std::thread::Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Block this thread until `poll` is ready, or `timeout` has passed.
fn block_on<T>(timeout: Option<Duration>, mut poll: impl FnMut(&mut Cx<'_>) -> Poll<io::Result<T>>) -> io::Result<T> {
    let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
    let mut cx = Cx::from_waker(&waker);
    let deadline = timeout.map(|t| Instant::now() + t);
    loop {
        if let Poll::Ready(r) = poll(&mut cx) {
            return r;
        }
        match deadline.map(|d| d.saturating_duration_since(Instant::now())) {
            None => std::thread::park(),
            Some(Duration::ZERO) => return Err(io::ErrorKind::TimedOut.into()),
            Some(left) => std::thread::park_timeout(left),
        }
    }
}

struct Pipe(DuplexPipeStream<Bytes>);

impl Drop for Pipe {
    fn drop(&mut self) {
        // What was written stays readable after the close. Without this the
        // close waits for the other end to read it, and two ends that both
        // stopped reading wait forever.
        self.0.assume_flushed();
    }
}

#[derive(Default)]
struct Timeouts {
    read: Option<Duration>,
    write: Option<Duration>,
}

struct Shared {
    /// Taken by `shutdown`; closed once the last read or write is out of it.
    pipe: Mutex<Option<Arc<Pipe>>>,
    no_more_reads: AtomicBool,
    timeouts: Mutex<Timeouts>,
    /// The blocked reader and writer, for `shutdown` to wake.
    reader: Mutex<Option<Waker>>,
    writer: Mutex<Option<Waker>>,
}

/// One connection, with the parts of a socket's interface that the host and
/// its client use. Clones are the same connection.
pub struct Stream(Arc<Shared>);

impl Stream {
    fn new(pipe: DuplexPipeStream<Bytes>) -> Self {
        Self(Arc::new(Shared {
            pipe: Mutex::new(Some(Arc::new(Pipe(pipe)))),
            no_more_reads: AtomicBool::new(false),
            timeouts: Mutex::default(),
            reader: Mutex::default(),
            writer: Mutex::default(),
        }))
    }

    fn pipe(&self) -> Option<Arc<Pipe>> {
        lock(&self.0.pipe).clone()
    }

    /// Another handle on the same connection.
    ///
    /// # Errors
    /// Never; a socket's can fail.
    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(Self(self.0.clone()))
    }

    /// How long a read may wait.
    ///
    /// # Errors
    /// Never; a socket's can fail.
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        lock(&self.0.timeouts).read = timeout;
        Ok(())
    }

    /// How long a write may wait.
    ///
    /// # Errors
    /// Never; a socket's can fail.
    pub fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        lock(&self.0.timeouts).write = timeout;
        Ok(())
    }

    /// End reading, or everything. A blocked read returns the end of the
    /// stream, a blocked write an error.
    ///
    /// # Errors
    /// Never; a socket's can fail.
    pub fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        self.0.no_more_reads.store(true, Ordering::SeqCst);
        // Dropped after the lock is released.
        let closed = match how {
            Shutdown::Read => None,
            Shutdown::Write | Shutdown::Both => lock(&self.0.pipe).take(),
        };
        drop(closed);
        for blocked in [&self.0.reader, &self.0.writer] {
            let waker = lock(blocked).take();
            if let Some(w) = waker {
                w.wake();
            }
        }
        Ok(())
    }
}

impl Read for &Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let timeout = lock(&self.0.timeouts).read;
        block_on(timeout, |cx| {
            *lock(&self.0.reader) = Some(cx.waker().clone());
            if self.0.no_more_reads.load(Ordering::SeqCst) {
                return Poll::Ready(Ok(0));
            }
            let Some(pipe) = self.pipe() else { return Poll::Ready(Ok(0)) };
            let mut read = ReadBuf::new(buf);
            Pin::new(&mut &pipe.0).poll_read(cx, &mut read).map_ok(|()| read.filled().len())
        })
    }
}

impl Write for &Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let timeout = lock(&self.0.timeouts).write;
        block_on(timeout, |cx| {
            *lock(&self.0.writer) = Some(cx.waker().clone());
            let Some(pipe) = self.pipe() else {
                return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
            };
            // A write is copied and finished in the background, so it takes
            // whatever it is given. In pieces, the next one waits for the last,
            // and a peer that stopped reading is noticed.
            let piece = &buf[..buf.len().min(BUFFER as usize)];
            Pin::new(&mut &pipe.0).poll_write(cx, piece)
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self).read(buf)
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The user a process runs as, as a SID.
fn user_of(pid: u32) -> Option<String> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let pid = Pid::from_u32(pid);
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().with_user(UpdateKind::Always),
    );
    let sid = sys.process(pid)?.user_id()?.to_string();
    is_sid(&sid).then_some(sid)
}

/// It goes into an access list and a command line, so nothing else may.
fn is_sid(s: &str) -> bool {
    s.strip_prefix("S-1-")
        .is_some_and(|rest| rest.split('-').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())))
}

fn my_sid() -> Result<&'static str> {
    static ME: OnceLock<Option<String>> = OnceLock::new();
    ME.get_or_init(|| user_of(std::process::id()))
        .as_deref()
        .context("can't tell which Windows user this is")
}

fn is_my_process(pid: io::Result<u32>) -> bool {
    let peer = pid.ok().and_then(user_of);
    my_sid().is_ok_and(|me| super::peer_allowed(peer.as_deref().map(str::to_owned).as_ref(), &me.to_owned()))
}

/// Does the process that connected to us on `s` belong to this user?
#[must_use]
pub fn is_mine(s: &Stream) -> bool {
    s.pipe().is_some_and(|p| is_my_process(p.0.client_process_id()))
}

/// Connect to the host listening at `path`, unless it is somebody else's.
///
/// # Errors
/// When nobody listens there, or not a host of this user on this computer.
pub fn connect(path: &Path) -> io::Result<Stream> {
    if !path.to_str().is_some_and(|p| p.starts_with(LOCAL_PIPE)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a pipe of this computer", path.display()),
        ));
    }
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let file = loop {
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(FILE_FLAG_OVERLAPPED)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(path);
        match opened {
            Ok(f) => break f,
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(e),
        }
    };
    let _in_runtime = runtime()?.enter();
    let pipe = DuplexPipeStream::<Bytes>::try_from(OwnedHandle::from(file)).map_err(|e| io::Error::other(e.to_string()))?;
    if !is_my_process(pipe.server_process_id()) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "that pipe belongs to another user"));
    }
    Ok(Stream::new(pipe))
}

/// The host's end: a pipe only this user can open.
pub struct Listener(PipeListener<Bytes, Bytes>);

impl Listener {
    /// Create the pipe `path`. An error when there is one with that name.
    ///
    /// # Errors
    /// When it can't be made for this user alone.
    pub fn bind(path: &Path) -> Result<Self> {
        let me = my_sid()?;
        // Owned by this user, protected, and full access for this user only.
        let access = widestring::U16CString::from_str(format!("O:{me}D:P(A;;FA;;;{me})")).context("access list")?;
        let access = SecurityDescriptor::deserialize(&access).context("access list")?;
        let _in_runtime = runtime()?.enter();
        // `create_*` refuses a name that is taken (FIRST_PIPE_INSTANCE).
        PipeListenerOptions::new()
            .path(path)
            .accept_remote(false)
            .inheritable(false)
            .security_descriptor(Some(access))
            .input_buffer_size_hint(BUFFER)
            .output_buffer_size_hint(BUFFER)
            .create_tokio_duplex::<Bytes>()
            .map(Self)
            .with_context(|| format!("create {}", path.display()))
    }

    /// The next connection.
    ///
    /// # Errors
    /// When accepting it failed; the next call may well work.
    pub fn accept(&self) -> io::Result<Stream> {
        let _in_runtime = runtime()?.enter();
        let mut next = std::pin::pin!(self.0.accept());
        block_on(None, |cx| next.as_mut().poll(cx)).map(Stream::new)
    }
}

/// Start a host on its own: no window, out of reach of the daemon's Ctrl+C,
/// and not in a job that would take it down with the daemon.
///
/// # Errors
/// When it can't be started.
pub fn spawn_apart(cmd: &mut Command) -> io::Result<std::process::Child> {
    let flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    cmd.creation_flags(flags | CREATE_BREAKAWAY_FROM_JOB);
    // The daemon's own job may not let anything out.
    cmd.spawn().or_else(|_| cmd.creation_flags(flags).spawn())
}

/// Leave the folder we were started in: a program folder of Windows, because
/// libraries are looked for in the current one.
///
/// # Errors
/// When there is no Windows folder.
pub fn detach() -> Result<()> {
    // Whatever the child starts before it is in its own job is in this one,
    // which ends with this process. Its own does the work if this fails.
    if let Ok(job) = new_job() {
        let _ = job.assign_current_process();
        std::mem::forget(job);
    }
    std::env::set_current_dir(system_folder()?).context("leave the current folder")
}

/// The daemon reads one line and closes its ends, which harms nobody here.
pub const fn detach_stdio() {}

fn system_folder() -> Result<PathBuf> {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).filter(|p| p.is_absolute());
    Ok(root.context("SystemRoot is not set")?.join("System32"))
}

/// Everything in it ends when its last handle is closed, however this process
/// ends. Only what asks to leave it gets out.
fn new_job() -> Result<win32job::Job> {
    let mut limits = win32job::ExtendedLimitInfo::new();
    limits.limit_kill_on_job_close().limit_breakaway_ok();
    win32job::Job::create_with_limit_info(&limits).map_err(|e| anyhow!("create a job: {e}"))
}

/// The program in the terminal, with everything it starts.
pub struct Child {
    pid: u32,
    process: Mutex<Box<dyn portable_pty::Child + Send + Sync>>,
    job: Mutex<Option<win32job::Job>>,
    /// The signal we sent in place of a real one.
    sent: AtomicI32,
}

impl Child {
    /// Start `cmd` in the terminal and put it into a job.
    ///
    /// # Errors
    /// When it can't be started, or not be held in a job.
    pub fn spawn(slave: &dyn SlavePty, cmd: CommandBuilder) -> Result<Self> {
        let job = new_job()?;
        let mut child = slave.spawn_command(cmd)?;
        let pid = child.process_id().context("child has no pid")?;
        let held = child
            .as_raw_handle()
            .context("child has no handle")
            .and_then(|h| job.assign_process(h as isize).map_err(|e| anyhow!("hold it in a job: {e}")));
        // One that is over already has left nothing to hold.
        if let Err(e) = held {
            if !matches!(child.try_wait(), Ok(Some(_))) {
                let _ = child.kill();
                return Err(e);
            }
        }
        Ok(Self {
            pid,
            process: Mutex::new(child),
            job: Mutex::new(Some(job)),
            sent: AtomicI32::new(0),
        })
    }

    #[must_use]
    pub const fn pid(&self) -> u32 {
        self.pid
    }

    /// Wait for it to end: its exit code, or the signal we ended it with.
    #[must_use]
    pub fn wait(&self) -> (Option<i32>, Option<i32>) {
        // Held for as long as it runs; `signal` doesn't need it.
        let status = lock(&self.process).wait();
        exit_of(status.ok().map(|s| s.exit_code()), self.sent.load(Ordering::SeqCst))
    }

    /// `Kill` ends it and all it started. `Term` is the host closing the
    /// terminal; here it is only noted.
    pub fn signal(&self, signal: KillSignal) {
        match signal {
            KillSignal::Term => {
                let _ = self.sent.compare_exchange(0, SIGTERM, Ordering::SeqCst, Ordering::SeqCst);
            }
            KillSignal::Kill => {
                self.sent.store(SIGKILL, Ordering::SeqCst);
                drop(lock(&self.job).take());
            }
        }
    }
}

/// Windows has no signals: an end that we caused is reported as the signal
/// that would have caused it on Unix.
fn exit_of(code: Option<u32>, sent: i32) -> (Option<i32>, Option<i32>) {
    match (code, sent) {
        (Some(_), SIGKILL) => (None, Some(SIGKILL)),
        (Some(STATUS_CONTROL_C_EXIT), SIGTERM) => (None, Some(SIGTERM)),
        (code, _) => (code.map(u32::cast_signed), None),
    }
}

/// End a host from outside; what it runs ends with it. There is no polite way:
/// it has no window to close.
pub fn signal_host(record: &HostRecord, _child_runs: bool, signal: KillSignal) {
    if signal == KillSignal::Kill {
        let _ = tool("taskkill.exe").and_then(|mut c| Ok(c.args(["/F", "/T", "/PID", &record.pid.to_string()]).output()?));
    }
}

/// A program of Windows itself, by its full path and without a window.
fn tool(name: &str) -> Result<Command> {
    let mut c = Command::new(system_folder()?.join(name));
    c.creation_flags(CREATE_NO_WINDOW);
    Ok(c)
}

/// Make `dir` with an access list that names this user and nobody else.
///
/// A folder that is there already must be like that: it is refused, not
/// changed. It must also be inside this user's own folder. Elsewhere somebody
/// else could have made it, and who made a folder can open it up again.
///
/// # Errors
/// When the folder can't be made, or fails the checks.
pub fn private_dir(dir: &Path) -> Result<()> {
    if !dir.is_absolute() {
        bail!("host dir {} is not absolute", dir.display());
    }
    let name = dir.file_name().with_context(|| format!("{} is not a folder", dir.display()))?;
    let parent = dir.parent().with_context(|| format!("{} is not a folder", dir.display()))?;
    let home = dirs_next::home_dir().context("no user folder")?;
    let is_at_home = |p: &Path| Ok::<_, io::Error>(p.canonicalize()?.starts_with(home.canonicalize()?));
    let existing = dir.ancestors().find(|p| p.exists()).unwrap_or(dir);
    if !is_at_home(existing).with_context(|| format!("look at {}", existing.display()))? {
        bail!("{} is not inside your own folder {}", dir.display(), home.display());
    }
    if std::fs::symlink_metadata(dir).is_err() {
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        // Closed before it gets its name, so nobody ever finds it open.
        let new = parent.join(format!(".{}.{:016x}", name.to_string_lossy(), rand::random::<u64>()));
        std::fs::create_dir(&new).with_context(|| format!("create {}", new.display()))?;
        let made = close_to_others(&new).and_then(|()| {
            match std::fs::rename(&new, dir) {
                // Another host was faster. Its folder is checked below.
                Err(_) if dir.is_dir() => Ok(()),
                r => r.with_context(|| format!("create {}", dir.display())),
            }
        });
        let _ = std::fs::remove_dir(&new);
        made?;
    }
    let meta = std::fs::symlink_metadata(dir).with_context(|| format!("look at {}", dir.display()))?;
    if !meta.file_type().is_dir() {
        bail!("{} is not a folder (a link is refused)", dir.display());
    }
    check_closed(dir)
}

/// Take everybody's access away and give it to this user.
///
/// `/inheritance:r` drops only what is marked as coming from the folder above,
/// and a new folder can also have entries of its own, such as SYSTEM's.
/// `/reset` takes those away first. [`check_closed`] has the last word.
fn close_to_others(dir: &Path) -> Result<()> {
    let only_me = format!("*{}:(OI)(CI)F", my_sid()?);
    for change in [&["/reset"][..], &["/inheritance:r", "/grant:r", &only_me]] {
        let out = tool("icacls.exe")?.arg(dir).args(change).output().context("run icacls")?;
        if !out.status.success() {
            bail!("can't close {} to other users: {}", dir.display(), String::from_utf8_lossy(&out.stderr).trim());
        }
    }
    check_closed(dir)
}

fn check_closed(dir: &Path) -> Result<()> {
    let access = access_list(dir)?;
    super::only_for(&access, my_sid()?).map_err(|why| anyhow!("{} must be for this user only, but {why}", dir.display()))
}

/// The access list of `dir` in SDDL, which is the same in every language.
fn access_list(dir: &Path) -> Result<String> {
    let tmp = tempfile::tempdir().context("temporary folder")?;
    let file = tmp.path().join("access");
    let out = tool("icacls.exe")?.arg(dir).arg("/save").arg(&file).output().context("run icacls")?;
    if !out.status.success() {
        bail!(
            "can't read who has access to {}: {}",
            dir.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let raw = std::fs::read(&file).context("read the access list")?;
    saved_access(&raw).with_context(|| format!("can't read who has access to {}", dir.display()))
}

/// The one access list in what `icacls /save` wrote: UTF-16, a name and then
/// the list on lines of their own.
fn saved_access(raw: &[u8]) -> Option<String> {
    let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
    let text = String::from_utf16(&units).ok()?;
    let lines: Vec<&str> = text.trim_start_matches('\u{feff}').lines().filter(|l| !l.trim().is_empty()).collect();
    let [_name, list] = lines[..] else { return None };
    Some(list.to_string())
}

/// The pipe of host `id`. Its name can't be guessed, so nobody can take it
/// before the host does; clients get it from the record.
///
/// # Errors
/// Never; on Unix it can fail.
pub fn endpoint(_dir: &Path, id: &str) -> Result<PathBuf> {
    Ok(format!("{LOCAL_PIPE}smooth-flow-{id}-{:032x}", rand::random::<u128>()).into())
}

/// A pipe is gone with its host.
pub const fn remove_endpoint(_record: &HostRecord) {}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;

    fn pair() -> (Stream, Stream, PathBuf, Arc<Listener>) {
        let path = endpoint(Path::new(""), "fs-00000001").unwrap();
        let listener = Arc::new(Listener::bind(&path).unwrap());
        let l = listener.clone();
        let accepted = std::thread::spawn(move || l.accept().unwrap());
        let client = connect(&path).unwrap();
        (client, accepted.join().unwrap(), path, listener)
    }

    #[test]
    fn a_pipe_carries_both_ways_at_once_and_knows_this_user() {
        let (client, host, ..) = pair();
        assert!(is_mine(&host));
        // Far more than the pipe holds, both ways, so each end has to read
        // while it writes.
        let data: Vec<u8> = (0..4_000_000_u32).map(|i| i.to_le_bytes()[0] ^ i.to_le_bytes()[2]).collect();
        let sent = data.clone();
        std::thread::scope(|s| {
            for (from, to) in [(&client, &host), (&host, &client)] {
                let sent = &sent;
                s.spawn(move || {
                    let mut w = from;
                    w.write_all(sent).unwrap();
                });
                let data = &data;
                s.spawn(move || {
                    let mut got = vec![0; data.len()];
                    let mut r = to;
                    r.read_exact(&mut got).unwrap();
                    assert!(got.eq(data), "what came out is not what went in");
                });
            }
        });
    }

    #[test]
    fn what_was_written_is_read_after_the_close() {
        let (client, host, ..) = pair();
        (&host).write_all(b"last words").unwrap();
        host.shutdown(Shutdown::Both).unwrap();
        drop(host);
        let mut got = String::new();
        (&client).read_to_string(&mut got).unwrap();
        assert_eq!(got, "last words");
        assert!((&client).write_all(&[0; 1024]).and_then(|()| (&client).write_all(&[0; 1024])).is_err());
    }

    #[test]
    fn a_blocked_read_ends_with_a_timeout_or_a_shutdown() {
        let (client, _host, ..) = pair();
        client.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        assert_eq!((&client).read(&mut [0; 8]).unwrap_err().kind(), io::ErrorKind::TimedOut);
        client.set_read_timeout(None).unwrap();
        let other = client.try_clone().unwrap();
        let blocked = std::thread::spawn(move || (&other).read(&mut [0; 8]).unwrap());
        std::thread::sleep(Duration::from_millis(100));
        client.shutdown(Shutdown::Read).unwrap();
        assert_eq!(blocked.join().unwrap(), 0);
        // Only reading ended.
        (&client).write_all(b"x").unwrap();
    }

    #[test]
    fn a_blocked_write_ends_with_a_timeout_or_a_shutdown() {
        let (client, _host, ..) = pair();
        client.set_write_timeout(Some(Duration::from_millis(100))).unwrap();
        let e = (&client).write_all(&vec![0; 8 * 1024 * 1024]).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        client.set_write_timeout(None).unwrap();
        let other = client.try_clone().unwrap();
        let blocked = std::thread::spawn(move || (&other).write_all(&vec![0; 8 * 1024 * 1024]).is_err());
        std::thread::sleep(Duration::from_millis(100));
        client.shutdown(Shutdown::Both).unwrap();
        assert!(blocked.join().unwrap());
    }

    #[test]
    fn a_client_that_comes_and_goes_does_not_stop_the_next_one() {
        let path = endpoint(Path::new(""), "fs-00000002").unwrap();
        let listener = Listener::bind(&path).unwrap();
        for _ in 0..20 {
            drop(connect(&path).unwrap());
            let _ = listener.accept();
        }
        let client = connect(&path).unwrap();
        let host = listener.accept().unwrap();
        (&client).write_all(b"hi").unwrap();
        let mut got = [0; 2];
        (&host).read_exact(&mut got).unwrap();
        assert_eq!(&got, b"hi");
    }

    #[test]
    fn a_pipe_name_is_used_once_and_only_on_this_computer() {
        let path = endpoint(Path::new(""), "fs-00000003").unwrap();
        assert_ne!(path, endpoint(Path::new(""), "fs-00000003").unwrap());
        let _first = Listener::bind(&path).unwrap();
        assert!(Listener::bind(&path).is_err(), "somebody has that name already");
        for other in [r"\\server\pipe\x", r"C:\file", r"\\?\pipe\x", ""] {
            let e = connect(Path::new(other)).err().unwrap();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput, "{other}");
        }
        assert_eq!(
            connect(Path::new(r"\\.\pipe\smooth-flow-nobody")).err().unwrap().kind(),
            io::ErrorKind::NotFound
        );
    }

    /// Asks Windows, not us, who may open the pipe.
    #[test]
    fn the_pipe_lets_only_this_user_in() {
        let path = endpoint(Path::new(""), "fs-00000004").unwrap();
        let listener = Listener::bind(&path).unwrap();
        let name = path.to_str().unwrap().strip_prefix(LOCAL_PIPE).unwrap().to_string();
        let accept = std::thread::spawn(move || {
            // PowerShell's own connection.
            let _held = listener.accept();
            std::thread::sleep(Duration::from_secs(5));
        });
        let script = format!(
            "$c = New-Object System.IO.Pipes.NamedPipeClientStream('.', '{name}', [System.IO.Pipes.PipeDirection]::InOut); \
             $c.Connect(20000); $c.GetAccessControl().GetSecurityDescriptorSddlForm('Access,Owner')"
        );
        let out = Command::new(system_folder().unwrap().join(r"WindowsPowerShell\v1.0\powershell.exe"))
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let (owner, list) = said
            .split_once("D:")
            .unwrap_or_else(|| panic!("{said} {}", String::from_utf8_lossy(&out.stderr)));
        let me = my_sid().unwrap();
        assert!(owner == format!("O:{me}") || (owner == "O:LA" && me.ends_with("-500")), "{said}");
        super::super::only_for(&format!("D:{list}"), me).unwrap_or_else(|e| panic!("{e}: {said}"));
        accept.join().unwrap();
    }

    #[test]
    fn a_folder_is_made_for_this_user_only_and_an_open_one_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("a").join("flow hosts");
        private_dir(&dir).unwrap();
        private_dir(&dir).unwrap();
        // What is put into it is closed too, without being told.
        std::fs::write(dir.join("record"), b"x").unwrap();
        let inside = access_list(&dir.join("record")).unwrap();
        assert!(inside.contains(my_sid().unwrap()) || inside.contains(";LA)"), "{inside}");
        assert_eq!(inside.matches('(').count(), 1, "{inside}");
        // Nothing half made is left.
        assert_eq!(std::fs::read_dir(tmp.path().join("a")).unwrap().count(), 1);

        // Everyone may read it.
        let ok = tool("icacls.exe").unwrap().arg(&dir).args(["/grant", "*S-1-1-0:(R)"]).output().unwrap();
        assert!(ok.status.success());
        let e = private_dir(&dir).unwrap_err().to_string();
        assert!(e.contains("somebody else has access"), "{e}");

        let plain = tmp.path().join("plain");
        std::fs::create_dir(&plain).unwrap();
        assert!(private_dir(&plain).is_err(), "it has the access of the folder above");
        assert!(private_dir(Path::new("relative")).is_err());
        assert!(private_dir(Path::new(r"C:\ProgramData\smooth-flow-test")).is_err(), "not in this user's folder");
        assert!(!Path::new(r"C:\ProgramData\smooth-flow-test").exists());
    }

    #[test]
    fn closing_a_folder_takes_away_what_it_did_not_inherit() {
        let tmp = tempfile::tempdir().unwrap();
        let system_too = ["/grant", "*S-1-5-18:(OI)(CI)F", "*S-1-1-0:(OI)(CI)R"];
        let ok = tool("icacls.exe").unwrap().arg(tmp.path()).args(system_too).output().unwrap();
        assert!(ok.status.success());
        assert!(check_closed(tmp.path()).is_err());
        close_to_others(tmp.path()).unwrap();
        check_closed(tmp.path()).unwrap();
    }

    #[test]
    fn only_a_sid_is_a_sid() {
        assert!(is_sid(my_sid().unwrap()));
        for bad in ["", "S-1-", "S-1-5-", "S-1-5-21)(A;;FA;;;WD", "BA", "S-1-5-21 /grant", "s-1-5-18"] {
            assert!(!is_sid(bad), "{bad}");
        }
        assert_eq!(user_of(u32::MAX - 3), None);
    }

    #[test]
    fn ends_that_we_caused_read_like_signals() {
        assert_eq!(exit_of(Some(3), 0), (Some(3), None));
        assert_eq!(exit_of(Some(0), SIGTERM), (Some(0), None), "it ended by itself after all");
        assert_eq!(exit_of(Some(STATUS_CONTROL_C_EXIT), SIGTERM), (None, Some(SIGTERM)));
        assert_eq!(exit_of(Some(STATUS_CONTROL_C_EXIT), 0), (Some(-1_073_741_510), None));
        assert_eq!(exit_of(Some(0), SIGKILL), (None, Some(SIGKILL)));
        assert_eq!(exit_of(None, 0), (None, None));
    }

    #[test]
    fn a_saved_access_list_is_read() {
        let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        assert_eq!(saved_access(&utf16("flow-hosts\r\nD:P(A;;FA;;;SY)\r\n")).as_deref(), Some("D:P(A;;FA;;;SY)"));
        assert_eq!(
            saved_access(&utf16("\u{feff}flow-hosts\r\nD:P(A;;FA;;;SY)\r\n")).as_deref(),
            Some("D:P(A;;FA;;;SY)")
        );
        assert_eq!(saved_access(&utf16("a\r\nD:P\r\nb\r\nD:P\r\n")), None, "two of them");
        assert_eq!(saved_access(b"x"), None);
    }
}
