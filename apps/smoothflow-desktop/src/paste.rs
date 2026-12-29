//! What pasting and dropping put in a terminal when it is no plain text. A
//! terminal only takes text, so files go in as their paths, and a picture is
//! saved and its path goes in: coding agents attach the picture when they are
//! given its path. The Mac app's `Terminal/TerminalPaste.swift`.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// How the shell of a session reads paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Posix,
    /// The daemon runs in WSL on this Windows: `C:\x` is `/mnt/c/x` there.
    Wsl,
    Windows,
}

impl Shell {
    /// By the daemon's home folder, and whether this is Windows.
    #[must_use]
    pub fn of(home: &str, is_windows: bool) -> Self {
        match (is_windows, home.starts_with('/')) {
            (true, true) => Self::Wsl,
            (true, false) => Self::Windows,
            _ => Self::Posix,
        }
    }

    /// `path` as a shell needs it typed, which is also how terminals paste
    /// files.
    #[must_use]
    pub fn typed(self, path: &str) -> String {
        match self {
            Self::Posix => escaped(path),
            Self::Wsl => escaped(&in_wsl(path)),
            Self::Windows => {
                let is_plain = path.chars().all(|c| u32::from(c) > 127 || c.is_ascii_alphanumeric() || r"/\._-+:@".contains(c));
                if is_plain {
                    path.to_string()
                } else {
                    // A name can't hold a quote there.
                    format!("\"{path}\"")
                }
            }
        }
    }

    /// Several of them, for one paste.
    #[must_use]
    pub fn all_typed(self, paths: &[PathBuf]) -> String {
        let all: Vec<String> = paths.iter().map(|p| self.typed(&p.to_string_lossy())).collect();
        all.join(" ")
    }
}

fn escaped(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 8);
    for c in path.chars() {
        if u32::from(c) <= 127 && !c.is_ascii_alphanumeric() && !"/._-+,:@%=".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn in_wsl(path: &str) -> String {
    let mut c = path.chars();
    match (c.next(), c.next(), c.next()) {
        (Some(drive), Some(':'), Some('\\' | '/')) if drive.is_ascii_alphabetic() => {
            format!("/mnt/{}/{}", drive.to_ascii_lowercase(), path[3..].replace('\\', "/"))
        }
        _ => path.to_string(),
    }
}

/// Where pasted pictures are kept: a folder only this person can read.
#[must_use]
pub fn folder() -> PathBuf {
    std::env::temp_dir().join("SmoothFlowPastes")
}

/// How long a pasted picture is kept. Where the system doesn't clear its
/// temporary folder, we do.
const KEPT: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 60 * 60);

/// Keep a picture and tell where. `ending` is its file ending.
///
/// # Errors
/// When the folder isn't ours alone, or the file can't be written.
pub fn save(bytes: &[u8], ending: &str, folder: &Path) -> std::io::Result<PathBuf> {
    make_private(folder)?;
    clear_old(folder);
    let mut name = String::from("picture-");
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mut last = None;
    for turn in 0..16u128 {
        name.truncate(8);
        // Not a secret: the folder is what keeps others out.
        let _ = write!(name, "{:08x}.{ending}", (seed / 100 + turn) & 0xffff_ffff);
        let path = folder.join(&name);
        match create(&path) {
            Ok(mut f) => {
                f.write_all(bytes)?;
                return Ok(path);
            }
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no free name")))
}

#[cfg(unix)]
fn make_private(folder: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    match std::fs::DirBuilder::new().mode(0o700).create(folder) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    // Everybody can write to /tmp: somebody else may have put it there, or a
    // link to elsewhere.
    let own = std::fs::symlink_metadata(folder)?;
    let is_mine = dirs_next::home_dir().and_then(|h| h.metadata().ok()).is_some_and(|h| h.uid() == own.uid());
    if !own.is_dir() || !is_mine {
        return Err(std::io::Error::other(format!("{} belongs to somebody else", folder.display())));
    }
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn make_private(folder: &Path) -> std::io::Result<()> {
    // The temporary folder is each person's own on Windows.
    std::fs::create_dir_all(folder)
}

fn create(path: &Path) -> std::io::Result<std::fs::File> {
    let mut how = std::fs::OpenOptions::new();
    how.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        how.mode(0o600);
    }
    how.open(path)
}

fn clear_old(folder: &Path) {
    let Ok(all) = std::fs::read_dir(folder) else { return };
    for f in all.flatten() {
        let is_ours = f.file_name().to_string_lossy().starts_with("picture-");
        let is_old = f
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|age| age > KEPT);
        if is_ours && is_old {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// A pasted picture as agents can read it, with its file's ending: PNG, JPEG,
/// GIF and WebP stay as they are, the rest becomes a PNG. `None` when it is no
/// picture.
#[must_use]
pub fn for_agents(bytes: Vec<u8>, ending: &'static str) -> Option<(Vec<u8>, &'static str)> {
    if matches!(ending, "png" | "jpg" | "gif" | "webp") {
        return (!bytes.is_empty()).then_some((bytes, ending));
    }
    let mut png = std::io::Cursor::new(Vec::new());
    image::load_from_memory(&bytes).ok()?.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some((png.into_inner(), "png"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_agents_cant_read_becomes_a_png() {
        let mut bmp = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(2, 3).write_to(&mut bmp, image::ImageFormat::Bmp).expect("a picture");
        let (png, ending) = for_agents(bmp.into_inner(), "bmp").expect("converted");
        assert_eq!((ending, &png[1..4]), ("png", &b"PNG"[..]));
        let back = image::load_from_memory(&png).expect("a png");
        assert_eq!((back.width(), back.height()), (2, 3));
        assert_eq!(for_agents(vec![1], "jpg"), Some((vec![1], "jpg")), "kept as it is");
        assert_eq!(for_agents(Vec::new(), "png"), None);
        assert_eq!(for_agents(b"<svg/>".to_vec(), "svg"), None);
    }

    #[test]
    fn a_path_is_typed_as_the_shell_reads_it() {
        assert_eq!(Shell::Posix.typed("/a/b c (1).png"), r"/a/b\ c\ \(1\).png");
        assert_eq!(Shell::Posix.typed("/a/$HOME;rm -rf `x`"), r"/a/\$HOME\;rm\ -rf\ \`x\`");
        assert_eq!(Shell::Posix.typed("/ä/漢.png"), "/ä/漢.png");
        assert_eq!(Shell::Windows.typed(r"C:\a\b.png"), r"C:\a\b.png");
        assert_eq!(Shell::Windows.typed(r"C:\a b\c&d.png"), "\"C:\\a b\\c&d.png\"");
        assert_eq!(Shell::Wsl.typed(r"C:\Users\me\a b.png"), r"/mnt/c/Users/me/a\ b.png");
        assert_eq!(Shell::Wsl.typed("/already/there"), "/already/there");
        assert_eq!(Shell::Posix.all_typed(&["/a b".into(), "/c".into()]), r"/a\ b /c");
    }

    #[test]
    fn whose_shell_it_is_shows_in_its_home() {
        assert_eq!(Shell::of("/home/me", false), Shell::Posix);
        assert_eq!(Shell::of("/home/me", true), Shell::Wsl);
        assert_eq!(Shell::of(r"C:\Users\me", true), Shell::Windows);
    }

    #[test]
    fn a_picture_is_kept_for_its_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("pastes");
        let one = save(b"abc", "png", &at).unwrap();
        let two = save(b"de", "png", &at).unwrap();
        assert_ne!(one, two);
        assert_eq!(std::fs::read(&one).unwrap(), b"abc");
        let name = one.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("picture-") && name.ends_with(".png") && name.len() == 20, "{name}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(at.metadata().unwrap().permissions().mode() & 0o777, 0o700);
            assert_eq!(one.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_link_in_its_place_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("elsewhere");
        std::fs::create_dir(&real).unwrap();
        let at = dir.path().join("pastes");
        std::os::unix::fs::symlink(&real, &at).unwrap();
        assert!(save(b"abc", "png", &at).is_err());
        assert_eq!(std::fs::read_dir(&real).unwrap().count(), 0);
    }
}
