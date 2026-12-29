//! Where an installed SmoothFlow lives, the same on Windows and Linux:
//!
//! ```text
//! <root>/versions/0.2.0/smoothflow, smooth-daemon, th, …
//! <root>/current -> versions/0.2.0        (Linux; Windows has shortcuts)
//! <root>/downloads/                       a newer version on its way in
//! ```
//!
//! Every version has a folder of its own. The terminals of running sessions
//! belong to processes that keep their program open, and Windows doesn't let
//! anybody replace a program that runs.

#[cfg(unix)]
use std::io;
use std::path::{Path, PathBuf};

/// What the app's own program is called.
pub const APP: &str = if cfg!(windows) { "smoothflow.exe" } else { "smoothflow" };
pub const DAEMON: &str = if cfg!(windows) { "smooth-daemon.exe" } else { "smooth-daemon" };

/// An installed copy: put there by our installer, not a build or a package of
/// somebody else's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub root: PathBuf,
    /// The folder of the version that runs.
    pub version_dir: PathBuf,
}

impl Installed {
    /// The copy this process runs from.
    #[must_use]
    pub fn this() -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        // Through `current`. On Windows that would only make it a verbatim
        // path (`\\?\`), which many programs don't take on their PATH.
        let exe = if cfg!(unix) { exe.canonicalize().ok()? } else { exe };
        Self::of(&exe)
    }

    /// The copy `exe` belongs to.
    #[must_use]
    pub fn of(exe: &Path) -> Option<Self> {
        let version_dir = exe.parent()?;
        let versions = version_dir.parent()?;
        let is_ours = exe.file_name()? == APP && versions.file_name()? == "versions" && semver::Version::parse(version_dir.file_name()?.to_str()?).is_ok();
        is_ours.then(|| Self {
            root: versions.parent().unwrap_or(versions).to_path_buf(),
            version_dir: version_dir.to_path_buf(),
        })
    }

    /// The daemon that came with it.
    #[must_use]
    pub fn daemon(&self) -> Option<PathBuf> {
        Some(self.version_dir.join(DAEMON)).filter(|p| p.is_file())
    }

    #[must_use]
    pub fn downloads(&self) -> PathBuf {
        self.root.join("downloads")
    }

    /// Delete the versions that were replaced, and what was downloaded. A
    /// version whose sessions still run stays, for the next time.
    pub fn tidy(&self) {
        let _ = std::fs::remove_dir_all(self.downloads());
        for entry in std::fs::read_dir(self.root.join("versions")).into_iter().flatten().flatten() {
            let dir = entry.path();
            let name = entry.file_name();
            let is_leftover = name.to_string_lossy().starts_with(OLD);
            if dir == self.version_dir || !(is_leftover || Self::of(&dir.join(APP)).is_some()) {
                continue;
            }
            // Windows doesn't rename a folder that something runs from, and
            // half of a version must not stay behind under its name.
            let gone = if is_leftover {
                dir
            } else {
                dir.with_file_name(format!("{OLD}{}", name.to_string_lossy()))
            };
            if gone.exists() || std::fs::rename(entry.path(), &gone).is_ok() {
                let _ = std::fs::remove_dir_all(gone);
            }
        }
    }
}

/// What a version on its way out is called.
const OLD: &str = ".old-";

/// Unpack `package` as version `version` and make it the current one.
///
/// Only plain files and folders with plain names, and only below one top
/// folder: a package that wants more is refused as a whole.
///
/// # Errors
/// When it isn't such a package, or the disk says no.
#[cfg(unix)]
pub fn switch_to(installed: &Installed, package: impl io::Read, version: &semver::Version) -> io::Result<()> {
    let versions = installed.root.join("versions");
    let dir = versions.join(version.to_string());
    if !Installed::of(&dir.join(APP)).is_some_and(|new| new.root == installed.root) {
        return Err(io::Error::other("not a version"));
    }
    if !dir.join(APP).is_file() {
        let new = versions.join(format!("{OLD}new-{version}"));
        let _ = std::fs::remove_dir_all(&new);
        std::fs::create_dir_all(&new)?;
        let unpacked = unpack(package, &new).and_then(|()| {
            if !new.join(APP).is_file() {
                return Err(io::Error::other("the package has no SmoothFlow in it"));
            }
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::rename(&new, &dir)
        });
        if unpacked.is_err() {
            let _ = std::fs::remove_dir_all(&new);
        }
        unpacked?;
    }
    // Replaced in one step: there is always a current version.
    let link = installed.root.join(".current-new");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(Path::new("versions").join(version.to_string()), &link)?;
    std::fs::rename(&link, installed.root.join("current"))
}

#[cfg(unix)]
fn unpack(package: impl io::Read, to: &Path) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt as _;
    use std::path::Component;
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(package));
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let odd = || io::Error::other(format!("the package has an odd entry: {}", path.display()));
        let mut parts = path.components();
        let is_plain = matches!(parts.next(), Some(Component::Normal(_))) && parts.clone().all(|c| matches!(c, Component::Normal(_)));
        if !is_plain {
            return Err(odd());
        }
        let target = to.join(parts.as_path());
        match entry.header().entry_type() {
            tar::EntryType::Directory => std::fs::create_dir_all(&target)?,
            tar::EntryType::Regular if target != to => {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mode = if entry.header().mode()? & 0o111 == 0 { 0o644 } else { 0o755 };
                let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(&target)?;
                io::copy(&mut entry, &mut file)?;
                file.sync_all()?;
            }
            _ => return Err(odd()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_layout_is_an_installed_copy() {
        let root = Path::new("/home/a/.local/share/smoothflow");
        let at = |p: &str| Installed::of(&root.join(p).join(APP));
        assert_eq!(
            at("versions/0.2.0"),
            Some(Installed {
                root: root.into(),
                version_dir: root.join("versions/0.2.0")
            })
        );
        for other in ["target/debug", "versions", "versions/current", "versions/.old-0.2.0", "bin/0.2.0"] {
            assert_eq!(at(other), None, "{other}");
        }
        assert_eq!(Installed::of(&root.join("versions/0.2.0/other")), None);
        assert_eq!(Installed::of(Path::new("")), None);
    }

    fn copy_of(root: &Path, version: &str) -> Installed {
        let dir = root.join("versions").join(version);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(APP), version).unwrap();
        Installed::of(&dir.join(APP)).unwrap()
    }

    #[test]
    fn replaced_versions_go_and_nothing_else_does() {
        let tmp = tempfile::tempdir().unwrap();
        let old = copy_of(tmp.path(), "0.1.0");
        let now = copy_of(tmp.path(), "0.2.0");
        std::fs::create_dir_all(now.downloads()).unwrap();
        std::fs::create_dir_all(tmp.path().join("versions/.old-0.0.9")).unwrap();
        std::fs::create_dir_all(tmp.path().join("versions/mine")).unwrap();
        std::fs::write(tmp.path().join("notes"), "").unwrap();
        assert_eq!(now.daemon(), None);
        std::fs::write(now.version_dir.join(DAEMON), "").unwrap();
        assert_eq!(now.daemon(), Some(now.version_dir.join(DAEMON)));
        now.tidy();
        assert!(!old.version_dir.exists() && !now.downloads().exists());
        assert!(now.version_dir.join(APP).is_file());
        let mut left: Vec<_> = std::fs::read_dir(tmp.path().join("versions"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, ["0.2.0", "mine"]);
        assert!(tmp.path().join("notes").exists());
    }

    #[cfg(unix)]
    mod packages {
        use super::*;
        use std::os::unix::fs::PermissionsExt as _;

        /// A package with `entries`: name, kind, mode, text.
        fn package(entries: &[(&str, tar::EntryType, u32, &str)]) -> Vec<u8> {
            let mut b = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
            for (name, kind, mode, text) in entries {
                let mut h = tar::Header::new_ustar();
                // Written by hand: the crate doesn't make bad names itself.
                h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
                h.set_entry_type(*kind);
                h.set_mode(*mode);
                if kind.is_symlink() || kind.is_hard_link() {
                    h.set_link_name(text).unwrap();
                    h.set_size(0);
                    h.set_cksum();
                    b.append(&h, &[][..]).unwrap();
                } else {
                    h.set_size(text.len() as u64);
                    h.set_cksum();
                    b.append(&h, text.as_bytes()).unwrap();
                }
            }
            b.into_inner().unwrap().finish().unwrap()
        }

        use tar::EntryType::{Directory, Link, Regular, Symlink};

        #[test]
        fn a_new_version_becomes_the_current_one() {
            let tmp = tempfile::tempdir().unwrap();
            let old = copy_of(tmp.path(), "0.1.0");
            let new = package(&[
                ("smoothflow-0.2.0/", Directory, 0o755, ""),
                ("smoothflow-0.2.0/smoothflow", Regular, 0o4777, "new"),
                ("smoothflow-0.2.0/licenses/LICENSE", Regular, 0o666, "MIT"),
            ]);
            let v = semver::Version::new(0, 2, 0);
            switch_to(&old, &new[..], &v).unwrap();
            let current = tmp.path().join("current");
            assert_eq!(std::fs::read_link(&current).unwrap(), Path::new("versions/0.2.0"));
            assert_eq!(std::fs::read_to_string(current.join(APP)).unwrap(), "new");
            let mode = |p: &str| std::fs::metadata(current.join(p)).unwrap().permissions().mode() & 0o7777;
            assert_eq!(mode(APP), 0o755, "never setuid or writable by others");
            assert_eq!(mode("licenses/LICENSE"), 0o644);
            // Again is fine, and so is going on from a link that is there.
            switch_to(&old, &new[..], &v).unwrap();
            assert!(old.version_dir.join(APP).exists(), "sessions may still run from it");
        }

        #[test]
        fn a_package_that_wants_out_of_its_folder_is_refused_as_a_whole() {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("root");
            let old = copy_of(&root, "0.1.0");
            let v = semver::Version::new(0, 2, 0);
            let app = ("s/smoothflow", Regular, 0o755, "new");
            for bad in [
                package(&[app, ("s/../../../../evil", Regular, 0o755, "x")]),
                package(&[app, ("../evil", Regular, 0o755, "x")]),
                package(&[app, ("/tmp/evil", Regular, 0o755, "x")]),
                package(&[app, ("s/link", Symlink, 0o755, "/etc/passwd")]),
                package(&[app, ("s/link", Link, 0o755, "/etc/passwd")]),
                package(&[app, ("s/fifo", tar::EntryType::Fifo, 0o755, "")]),
                package(&[app, app]),
                package(&[("smoothflow", Regular, 0o755, "no top folder")]),
                package(&[("s/readme", Regular, 0o755, "no app")]),
                package(&[]),
                b"not a package".to_vec(),
            ] {
                assert!(switch_to(&old, &bad[..], &v).is_err());
                assert!(!root.join("versions/0.2.0").exists() && !root.join("current").exists());
                assert_eq!(std::fs::read_dir(root.join("versions")).unwrap().count(), 1, "nothing half made stays");
                assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
            }
        }
    }
}
