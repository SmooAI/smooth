//! A photo or file from the phone for a session (SMOODEV-4336).
//!
//! A session is a program on this Mac: it can be given a path, not a picture. So the phone
//! sends the file here in pieces over its sealed flow socket (`flow.board`, ask `attach`),
//! gets the path back, and puts that in the message.
//!
//! A piece that was sent twice, because its answer was lost, does no harm.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};

const MAX_FILE: u64 = 100 * 1024 * 1024;
/// Long enough to come back to a session after a holiday.
const KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// What a file is called until all of it is here.
const PART: &str = ".part";

#[derive(Deserialize)]
struct Piece {
    /// Made up by the phone, one per file.
    id: String,
    name: String,
    /// Where in the file this piece belongs.
    at: u64,
    data: String,
    /// The last one.
    #[serde(default)]
    done: bool,
}

/// Where they are kept, one folder each.
pub(crate) fn folder() -> PathBuf {
    dirs_next::home_dir().unwrap_or_default().join(".smooth/phone-files")
}

/// `{"at": n}` for a piece, `{"path": …}` for the last one. `Err` is for the person.
pub(crate) fn take(folder: &Path, with: Value) -> Result<Value, String> {
    let piece: Piece = serde_json::from_value(with).map_err(|e| e.to_string())?;
    // It becomes a folder's name.
    if !(8..=64).contains(&piece.id.len()) || !piece.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err("That file has no proper id.".into());
    }
    let data = BASE64.decode(&piece.data).map_err(|_| "A part of the file did not arrive whole.".to_string())?;
    let end = piece.at.saturating_add(data.len() as u64);
    if end > MAX_FILE {
        return Err("That file is too big. Up to 100 MB works.".into());
    }
    write(folder, &piece, &data, end).map_err(|e| {
        tracing::warn!(error = %e, "a file from the phone could not be kept");
        "Your Mac couldn't keep the file. Is its disk full?".into()
    })
}

fn write(folder: &Path, piece: &Piece, data: &[u8], end: u64) -> std::io::Result<Value> {
    use std::io::{Seek as _, SeekFrom, Write as _};
    let own = folder.join(&piece.id);
    let whole = own.join(safe_name(&piece.name));
    let part = own.join(PART);
    if piece.done && !part.exists() && std::fs::metadata(&whole).is_ok_and(|m| m.len() == end) {
        return Ok(json!({ "path": whole }));
    }
    if piece.at == 0 {
        sweep(folder, SystemTime::now());
        private_dir(&own)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(piece.at == 0);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&part)?;
    if file.metadata()?.len() < piece.at {
        return Err(std::io::Error::other("a piece is missing"));
    }
    file.set_len(piece.at)?;
    file.seek(SeekFrom::Start(piece.at))?;
    file.write_all(data)?;
    if !piece.done {
        return Ok(json!({ "at": end }));
    }
    drop(file);
    std::fs::rename(&part, &whole)?;
    Ok(json!({ "path": whole }))
}

/// Only this person can look inside.
fn private_dir(path: &Path) -> std::io::Result<()> {
    let mut dir = std::fs::DirBuilder::new();
    dir.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
    dir.create(path)
}

/// The name, so that its path needs no quotes in a shell or a sentence and can't leave its
/// folder. Letters of every language stay.
fn safe_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().take(100) {
        if c.is_alphanumeric() || matches!(c, '.' | '_') {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches(['.', '-']);
    if out.is_empty() {
        "file".into()
    } else {
        out.into()
    }
}

/// Forgets what came long ago. Only folders that `take` made are in here.
fn sweep(folder: &Path, now: SystemTime) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > KEPT));
        if old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;

    const ID: &str = "0F3A-11aa";

    fn piece(at: u64, data: &[u8], done: bool) -> Value {
        json!({ "id": ID, "name": "My photo (1).png", "at": at, "data": BASE64.encode(data), "done": done })
    }

    #[test]
    fn a_file_comes_in_pieces_and_a_repeated_one_does_no_harm() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("files");
        assert_eq!(take(&dir, piece(0, b"abc", false)).unwrap(), json!({ "at": 3 }));
        assert_eq!(take(&dir, piece(3, b"def", false)).unwrap(), json!({ "at": 6 }));
        assert_eq!(take(&dir, piece(3, b"def", false)).unwrap(), json!({ "at": 6 }), "again");
        let last = take(&dir, piece(6, b"g", true)).unwrap();
        let path = dir.join(ID).join("My-photo-1-.png");
        assert_eq!(last, json!({ "path": path }));
        assert_eq!(std::fs::read(&path).unwrap(), b"abcdefg");
        assert_eq!(take(&dir, piece(6, b"g", true)).unwrap(), last, "the answer to the last one was lost");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(&dir), mode(&dir.join(ID)), mode(&path)), (0o700, 0o700, 0o600));
        }
    }

    #[test]
    fn a_gap_a_strange_id_and_too_much_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(take(tmp.path(), piece(3, b"def", true)).is_err(), "nothing came before");
        take(tmp.path(), piece(0, b"a", false)).unwrap();
        assert!(take(tmp.path(), piece(3, b"def", true)).is_err(), "two bytes are missing");
        assert!(take(tmp.path(), piece(MAX_FILE, b"x", false)).unwrap_err().contains("100 MB"));
        assert!(take(tmp.path(), piece(u64::MAX, b"x", false)).is_err());
        for id in ["", "short", "../../etc/x", "aaaaaaaa/b", &"a".repeat(65)] {
            let mut p = piece(0, b"x", true);
            p["id"] = json!(id);
            assert!(take(tmp.path(), p).is_err(), "{id}");
        }
        let mut p = piece(0, b"x", true);
        p["data"] = json!("not base64!");
        assert!(take(tmp.path(), p).is_err());
        assert!(take(tmp.path(), json!({})).is_err());
    }

    #[test]
    fn a_name_stays_in_its_folder_and_needs_no_quotes() {
        for (name, want) in [
            ("IMG_2041.HEIC", "IMG_2041.HEIC"),
            ("../../.ssh/config", "ssh-config"),
            (".part", "part"),
            ("a; rm -rf $HOME\n.txt", "a-rm-rf-HOME-.txt"),
            ("Größe 1.pdf", "Größe-1.pdf"),
            ("..", "file"),
            ("", "file"),
        ] {
            assert_eq!(safe_name(name), want);
        }
        assert!(safe_name(&"x".repeat(500)).len() <= 100);
    }

    #[test]
    fn only_old_ones_are_forgotten() {
        let tmp = tempfile::tempdir().unwrap();
        take(tmp.path(), piece(0, b"x", true)).unwrap();
        sweep(tmp.path(), SystemTime::now() + KEPT - Duration::from_secs(60));
        assert!(tmp.path().join(ID).exists());
        sweep(tmp.path(), SystemTime::now() + KEPT + Duration::from_secs(60));
        assert!(!tmp.path().join(ID).exists());
    }
}
