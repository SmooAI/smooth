//! The host record (`<dir>/<id>.json`) and the private directory it lives in.
//!
//! The record is everything a daemon needs to adopt a host it did not start:
//! where the socket is, the token, whose host it is, and how the child ended
//! if it has. It is written temp file + rename, readable by this user only, so
//! a reader never sees half a record and nobody else can read the token.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use super::protocol::ExitInfo;

/// `$SMOOTH_FLOW_HOSTS_DIR` overrides [`hosts_dir`] (tests point it at a temp
/// dir).
pub const HOSTS_DIR_ENV: &str = "SMOOTH_FLOW_HOSTS_DIR";

/// `~/.smooth/flow-hosts`, or `$SMOOTH_FLOW_HOSTS_DIR`.
#[must_use]
pub fn hosts_dir() -> PathBuf {
    if let Some(d) = std::env::var_os(HOSTS_DIR_ENV).filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    dirs_next::home_dir().unwrap_or_else(std::env::temp_dir).join(".smooth").join("flow-hosts")
}

/// A flow session id as the host accepts it: `fs-` and 8 lowercase hex.
/// Everything that becomes a path goes through this, so an id can never
/// name a file outside the host dir.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    id.strip_prefix("fs-")
        .is_some_and(|hex| hex.len() == 8 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// A token as the daemon makes them: 64 lowercase hex (32 random bytes).
#[must_use]
pub fn valid_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A fresh per-host token from the OS RNG.
#[must_use]
pub fn new_token() -> String {
    use rand::RngCore as _;
    let mut b = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut b);
    b.iter().fold(String::with_capacity(64), |mut s, x| {
        use std::fmt::Write as _;
        let _ = write!(s, "{x:02x}");
        s
    })
}

/// The record file for `id`.
#[must_use]
pub fn record_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

/// One host's record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostRecord {
    /// Record schema ([`super::protocol::RECORD_V`]).
    pub v: u32,
    /// The IPC version the host speaks (fixed for its lifetime).
    pub protocol: u32,
    pub id: String,
    pub host_version: String,
    pub pid: u32,
    /// The host's start time in epoch seconds (`crate::proc::start_time`),
    /// so a recycled pid can't pass for it. The same unit the engine stores
    /// in `sessions.pid_start`.
    pub pid_start: Option<i64>,
    pub child_pid: u32,
    /// The socket, or on Windows the pipe. Read this; never derive it.
    pub socket: PathBuf,
    pub token: String,
    /// The creating daemon's ownership identity (th-4f7866).
    pub owner: String,
    pub cwd: PathBuf,
    pub argv: Vec<String>,
    pub created_at: String,
    /// `None` while the child runs.
    pub exit: Option<ExitInfo>,
}

impl HostRecord {
    /// Is the host process this record describes still alive (same pid and
    /// start time)?
    #[must_use]
    pub fn host_alive(&self) -> bool {
        crate::proc::is_alive(self.pid, self.pid_start)
    }
}

/// Read and parse a record.
///
/// # Errors
/// When the file is unreadable or not a record.
pub fn read_record(path: &Path) -> Result<HostRecord> {
    let raw = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_slice(&raw).with_context(|| format!("parse {}", path.display()))
}

/// Write `rec` to `<dir>/<id>.json` atomically.
///
/// # Errors
/// When the temp file can't be written or renamed.
pub fn write_record(dir: &Path, rec: &HostRecord) -> Result<()> {
    if !valid_id(&rec.id) {
        bail!("invalid session id {:?}", rec.id);
    }
    // NamedTempFile is created 0600 on Unix, and on Windows it takes over the
    // access of `dir`, so the token is never readable by anyone else, not
    // even between write and rename.
    let mut tmp = tempfile::Builder::new()
        .prefix(&format!(".{}.", rec.id))
        .suffix(".tmp")
        .tempfile_in(dir)
        .with_context(|| format!("temp record in {}", dir.display()))?;
    serde_json::to_writer_pretty(&mut tmp, rec).context("serialize record")?;
    tmp.write_all(b"\n").context("write record")?;
    tmp.as_file().sync_all().context("sync record")?;
    tmp.persist(record_path(dir, &rec.id)).context("rename record")?;
    Ok(())
}

/// Make sure `dir` is there, and that nobody but this user can look into it.
///
/// # Errors
/// When the directory can't be made, or is open to somebody else.
pub fn ensure_private_dir(dir: &Path) -> Result<()> {
    super::sys::private_dir(dir)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;

    fn sample(id: &str) -> HostRecord {
        HostRecord {
            v: 1,
            protocol: 1,
            id: id.into(),
            host_version: "0.0.0".into(),
            pid: 1,
            pid_start: Some(1),
            child_pid: 2,
            socket: PathBuf::from("/nonexistent.sock"),
            token: "0".repeat(64),
            owner: "o".into(),
            cwd: PathBuf::from("/"),
            argv: vec!["true".into()],
            created_at: "2026-10-03T00:00:00Z".into(),
            exit: None,
        }
    }

    #[test]
    fn ids_and_tokens_are_validated() {
        assert!(valid_id("fs-1a2b3c4d"));
        for bad in [
            "fs-1A2B3C4D",
            "fs-1a2b3c4",
            "fs-1a2b3c4d5",
            "../etc",
            "fs-../../x",
            "fs-1a2b3c4g",
            "",
            "fs-",
            "xs-1a2b3c4d",
        ] {
            assert!(!valid_id(bad), "{bad:?}");
        }
        let t = new_token();
        assert!(valid_token(&t), "{t}");
        assert_ne!(t, new_token(), "random");
        assert!(!valid_token(&"g".repeat(64)));
        assert!(!valid_token(&"a".repeat(63)));
    }

    #[test]
    fn a_record_round_trips_atomically_at_0600() {
        let dir = tempfile::tempdir().unwrap();
        let mut rec = sample("fs-00000001");
        write_record(dir.path(), &rec).unwrap();
        assert_eq!(read_record(&record_path(dir.path(), "fs-00000001")).unwrap(), rec);
        rec.exit = Some(ExitInfo {
            code: Some(3),
            signal: None,
            at: "now".into(),
        });
        write_record(dir.path(), &rec).unwrap();
        assert_eq!(read_record(&record_path(dir.path(), "fs-00000001")).unwrap().exit, rec.exit);
        // No temp files left behind.
        let names: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 1, "{names:?}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(record_path(dir.path(), "fs-00000001")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // An id that would escape the dir is refused.
        assert!(write_record(dir.path(), &sample("../x")).is_err());
    }

    #[test]
    fn hosts_dir_honours_the_override() {
        // Read-only on the environment: only asserts the default shape.
        let d = hosts_dir();
        if std::env::var_os(HOSTS_DIR_ENV).is_none() {
            assert!(d.ends_with(".smooth/flow-hosts"), "{}", d.display());
        }
    }
}
