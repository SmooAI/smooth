//! Compiler and linker identity.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::UNIX_EPOCH;

use anyhow::{bail, Context, Result};

use crate::hash::Hasher;
use crate::store::{write_atomic, Store};

/// The identity of the compiler at `rustc`: a hash of its `rustc -vV` (release,
/// commit hash, host, LLVM version).
///
/// Asking costs a process per compile, so the answer is remembered per binary,
/// keyed by its path, size and mtime. That is only sound for a real toolchain
/// binary (`<sysroot>/bin/rustc`, replaced whole on update); a rustup proxy
/// resolves to different compilers over time and is asked every time.
///
/// # Errors
/// When the compiler cannot be run.
pub fn rustc_identity(store: &Store, rustc: &Path) -> Result<String> {
    let memo = memo_path(store, rustc);
    if let Some(found) = memo.as_ref().and_then(|p| fs::read_to_string(p).ok()).filter(|s| s.len() == 64) {
        return Ok(found);
    }
    let out = Command::new(rustc)
        .arg("-vV")
        .output()
        .with_context(|| format!("run {} -vV", rustc.display()))?;
    if !out.status.success() {
        bail!("{} -vV failed", rustc.display());
    }
    let id = Hasher::new().field("rustc -vV", &out.stdout).finish();
    if let Some(path) = memo {
        let _ = write_atomic(&path, id.as_bytes());
    }
    Ok(id)
}

fn memo_path(store: &Store, rustc: &Path) -> Option<std::path::PathBuf> {
    let real = rustc.canonicalize().ok()?;
    // `<sysroot>/bin/rustc` next to `<sysroot>/lib/rustlib`.
    if !real.parent()?.parent()?.join("lib").join("rustlib").is_dir() {
        return None;
    }
    let meta = fs::metadata(&real).ok()?;
    let mtime = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
    let key = Hasher::new()
        .text("path", &real.to_string_lossy())
        .text("size", &meta.len().to_string())
        .text("mtime", &mtime.to_string())
        .finish();
    Some(store.root().join("toolchains").join(key))
}

/// The identity of the system C compiler and linker: what links proc macros and
/// build scripts, and what build scripts compile C with. Run once per build by
/// the driver and handed to the wrappers.
#[must_use]
pub fn linker_identity() -> String {
    let mut hasher = Hasher::new();
    for (program, arg) in [("cc", "--version"), ("ld", "-v")] {
        match Command::new(program).arg(arg).output() {
            Ok(out) => {
                hasher.field(program, &out.stdout).field("stderr", &out.stderr);
            }
            Err(_) => {
                hasher.text(program, "absent");
            }
        }
    }
    for var in ["SDKROOT", "DEVELOPER_DIR", "MACOSX_DEPLOYMENT_TARGET"] {
        hasher.text(var, &std::env::var(var).unwrap_or_default());
    }
    hasher.finish()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    #[test]
    fn linker_identity_is_stable_within_a_process() {
        let id = linker_identity();
        assert_eq!(id.len(), 64);
        assert_eq!(id, linker_identity());
    }

    #[test]
    fn a_missing_compiler_is_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open(&dir.path().join("store")).expect("store");
        assert!(rustc_identity(&store, &dir.path().join("no-such-rustc")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn identity_follows_the_compiler_and_is_memoised_only_for_a_real_sysroot() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open(&dir.path().join("store")).expect("store");
        let fake = |name: &str, version: &str, sysroot: bool| {
            let bin = dir.path().join(name).join("bin");
            fs::create_dir_all(&bin).expect("mkdir");
            if sysroot {
                fs::create_dir_all(dir.path().join(name).join("lib/rustlib")).expect("mkdir");
            }
            let path = bin.join("rustc");
            fs::write(&path, format!("#!/bin/sh\necho 'rustc {version}'\n")).expect("write");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
            path
        };
        let one = fake("one", "1.0", true);
        let two = fake("two", "2.0", true);
        let id = rustc_identity(&store, &one).expect("one");
        assert_ne!(id, rustc_identity(&store, &two).expect("two"));
        assert_eq!(fs::read_dir(store.root().join("toolchains")).expect("dir").count(), 2);
        // Replaced in place (a toolchain update): the memo must not answer.
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&one, "#!/bin/sh\necho 'rustc 1.1 with a longer banner'\n").expect("rewrite");
        assert_ne!(id, rustc_identity(&store, &one).expect("one updated"));
        // A proxy-like binary outside a sysroot is asked every time.
        let proxy = fake("proxy", "9.0", false);
        let before = fs::read_dir(store.root().join("toolchains")).expect("dir").count();
        rustc_identity(&store, &proxy).expect("proxy");
        assert_eq!(fs::read_dir(store.root().join("toolchains")).expect("dir").count(), before);
    }
}
