//! Writing a file so that it is owner-only from the instant it exists, and
//! replaced atomically.
//!
//! This is the third home of this code (`smooth-api-client`'s `credentials.rs`
//! and `smooth-daemon`'s `secret_file.rs` each carry a copy, and the latter's
//! note names a third user as the signal to extract). Those crates don't
//! depend on this one yet; when the daemon gains the dependency for the vault
//! broker, its copy should become a re-export of this module.
//!
//! Atomic replacement matters twice over here: a crash can't leave a
//! half-written item, and a folder-sync client never uploads one.

use std::io::Write as _;
use std::path::Path;

/// Atomically write `contents` to `path`, mode 0600 from creation. Creates the
/// parent directory (0700 on unix) if it is missing.
///
/// # Errors
/// Any IO failure creating the directory, the temp file, or renaming it into place.
pub fn write_private(path: &Path, contents: impl AsRef<[u8]>) -> std::io::Result<()> {
    let parent = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => {
            create_private_dir(dir)?;
            dir
        }
        _ => Path::new("."),
    };
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(contents.as_ref())?;
    tmp.as_file().sync_all()?;
    persist_atomically(tmp, path)
}

/// Rename a temp file over `path`, retrying the one Windows conflict that is
/// transient: the rename fails with access-denied while any other handle has
/// the destination open, which a sync client routinely does.
fn persist_atomically(mut tmp: tempfile::NamedTempFile, path: &Path) -> std::io::Result<()> {
    const ATTEMPTS: u32 = 20;
    let mut last: Option<std::io::Error> = None;
    for attempt in 0..ATTEMPTS {
        match tmp.persist(path) {
            Ok(_) => return Ok(()),
            Err(e) => {
                if !(cfg!(windows) && e.error.kind() == std::io::ErrorKind::PermissionDenied) {
                    return Err(e.error);
                }
                tmp = e.file;
                last = Some(e.error);
                std::thread::sleep(std::time::Duration::from_millis(u64::from(attempt) + 1));
            }
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("persist exhausted its attempts")))
}

/// `create_dir_all` that asks for mode 0700 up front on unix. An existing
/// directory keeps its mode; the files inside are 0600 regardless.
///
/// # Errors
/// The directory can't be created.
pub fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(dir)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn files_are_owner_only_in_a_0700_parent_and_rewrites_tighten_old_modes() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("file");
        write_private(&path, "one").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(dir.path().join("nested")).unwrap().permissions().mode() & 0o777, 0o700);

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&path, "two").unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
    }

    #[test]
    fn no_temp_files_are_left_behind() {
        let dir = tempfile::tempdir().unwrap();
        write_private(&dir.path().join("file"), "x").unwrap();
        write_private(&dir.path().join("file"), "y").unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
