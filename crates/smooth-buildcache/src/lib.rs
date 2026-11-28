//! `th cargo`: a machine-wide build cache for Rust (ADR-015).
//!
//! Cargo stays the build's planner and executor. `th` is its `RUSTC_WRAPPER`:
//! each cacheable `rustc` call is keyed by everything it reads and its outputs
//! are kept once per machine in a content-addressed [`store`], then cloned into
//! whichever target directory asks next. Build scripts of registry packages get
//! a stand-in ([`script`]) that caches their runs the same way.
//!
//! The rule throughout: an input that cannot be accounted for means the real
//! tool runs. Nothing is ever guessed into a hit.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub mod args;
pub mod depinfo;
pub mod driver;
pub mod hash;
pub mod runlog;
pub mod script;
pub mod store;
pub mod template;
pub mod toolchain;
pub mod wrapper;

/// Bump when the meaning of a key changes, so old entries can never match.
pub const SCHEMA: &str = "th-buildcache-1";

/// The store directory. Unset means the wrappers pass everything through.
pub const ENV_DIR: &str = "TH_BUILDCACHE_DIR";
/// This build's event log.
pub const ENV_RUN: &str = "TH_BUILDCACHE_RUN";
/// The linker identity the driver computed.
pub const ENV_LINKER: &str = "TH_BUILDCACHE_LINKER";
/// `0` turns build-script run caching off.
pub const ENV_SCRIPTS: &str = "TH_BUILDCACHE_SCRIPTS";
/// The `th-build-script` link a build script's stand-in hands its run to.
pub const ENV_SHIM: &str = "TH_BUILDCACHE_SHIM";

/// The name `th` is invoked under when it is the rustc wrapper.
pub const WRAPPER_NAME: &str = "th-rustc";
/// The name `th` is invoked under to run a build script through the cache.
pub const SCRIPT_NAME: &str = "th-build-script";
/// The suffix of the real build script kept beside its stand-in.
pub const REAL_SUFFIX: &str = ".th-real";

/// What `th` is being asked to be, judged by the name it was started under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Cargo's `RUSTC_WRAPPER`.
    Rustc,
    /// Running a build script on behalf of its stand-in.
    BuildScript,
}

/// The wrapper role `argv[0]` asks for, if any. Deciding on the name, not on an
/// environment variable, means a `th` started by a test or a build script
/// inside a wrapped build is still just `th`.
#[must_use]
pub fn role_for(argv0: &OsStr) -> Option<Role> {
    let name = Path::new(argv0).file_name()?.to_str()?;
    let name = name.strip_suffix(".exe").unwrap_or(name);
    if name == WRAPPER_NAME {
        Some(Role::Rustc)
    } else if name == SCRIPT_NAME {
        Some(Role::BuildScript)
    } else {
        None
    }
}

/// What a wrapper process needs, read from the environment the driver set.
pub struct Ctx {
    pub store: store::Store,
    pub run_log: Option<PathBuf>,
    pub linker_id: String,
    pub scripts: bool,
}

impl Ctx {
    /// `None` when no store is configured (or it cannot be opened): the caller
    /// then runs the real tool.
    #[must_use]
    pub fn from_env() -> Option<Self> {
        let dir = std::env::var_os(ENV_DIR).filter(|d| !d.is_empty())?;
        Some(Self {
            store: store::Store::open(Path::new(&dir)).ok()?,
            run_log: std::env::var_os(ENV_RUN).filter(|p| !p.is_empty()).map(PathBuf::from),
            linker_id: std::env::var(ENV_LINKER).unwrap_or_default(),
            scripts: std::env::var(ENV_SCRIPTS).map_or(true, |v| v != "0"),
        })
    }

    pub(crate) fn log(&self, event: &runlog::Event) {
        if let Some(path) = &self.run_log {
            runlog::append(path, event);
        }
    }
}

/// A process exit status as an exit code (`128 + signal` when killed).
#[must_use]
pub fn exit_code(status: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return 128 + signal;
        }
    }
    status.code().unwrap_or(1)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    #[test]
    fn roles_come_from_the_file_name_only() {
        for (argv0, role) in [
            ("/store/bin/abc/th-rustc", Some(Role::Rustc)),
            ("th-rustc.exe", Some(Role::Rustc)),
            ("/store/bin/abc/th-build-script", Some(Role::BuildScript)),
            ("th-build-script.exe", Some(Role::BuildScript)),
            // A build script itself is never `th`.
            ("/t/debug/build/libc-1/build-script-build", None),
            ("/usr/local/bin/th", None),
            ("smoo", None),
            ("/th-rustc/th", None),
            ("", None),
        ] {
            assert_eq!(role_for(OsStr::new(argv0)), role, "{argv0}");
        }
    }
}
