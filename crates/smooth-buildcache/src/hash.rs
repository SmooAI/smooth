//! Hashing: keys, file contents, directory trees.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::template::{is_text, path_bytes, Roots};

/// Files above this are hashed as a stream and never rewritten as text.
const TEXT_LIMIT: u64 = 16 * 1024 * 1024;

/// A keyed-field hasher: every field is tagged and length-prefixed, so two
/// different field lists can never produce the same byte stream.
#[derive(Default)]
pub struct Hasher(blake3::Hasher);

impl Hasher {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn field(&mut self, tag: &str, data: &[u8]) -> &mut Self {
        self.0.update(&(tag.len() as u64).to_le_bytes());
        self.0.update(tag.as_bytes());
        self.0.update(&(data.len() as u64).to_le_bytes());
        self.0.update(data);
        self
    }

    pub fn text(&mut self, tag: &str, data: &str) -> &mut Self {
        self.field(tag, data.as_bytes())
    }

    #[must_use]
    pub fn finish(&self) -> String {
        self.0.finalize().to_hex().to_string()
    }
}

/// blake3 of `data`, hex.
#[must_use]
pub fn bytes_hash(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
}

/// blake3 of a file's contents, hex.
///
/// # Errors
/// When the file cannot be read.
pub fn file_hash(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

#[cfg(unix)]
const MEMO_ATTR: &str = "user.th.buildcache.hash";

/// `size:mtime_ns` of a file: what a memo is validated against.
fn stamp(meta: &fs::Metadata) -> Option<String> {
    let mtime = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(format!("{}:{}", meta.len(), mtime.as_nanos()))
}

/// A file's content hash, remembered in an extended attribute next to the size
/// and mtime it was computed for. Rewriting the file in place changes the mtime
/// and so invalidates the memo.
///
/// # Errors
/// When the file cannot be read.
pub fn file_hash_memo(path: &Path) -> io::Result<String> {
    let meta = fs::metadata(path)?;
    if let Some(found) = read_memo(path, &meta) {
        return Ok(found);
    }
    let hash = file_hash(path)?;
    // Re-stat: a file written while we hashed it must not get a memo.
    if fs::metadata(path).ok().and_then(|m| stamp(&m)) == stamp(&meta) {
        set_memo(path, &hash);
    }
    Ok(hash)
}

#[cfg(unix)]
fn read_memo(path: &Path, meta: &fs::Metadata) -> Option<String> {
    let raw = xattr::get(path, MEMO_ATTR).ok()??;
    let text = String::from_utf8(raw).ok()?;
    let (found_stamp, hash) = text.rsplit_once(':')?;
    (Some(found_stamp) == stamp(meta).as_deref() && hash.len() == 64).then(|| hash.to_string())
}

#[cfg(not(unix))]
fn read_memo(_path: &Path, _meta: &fs::Metadata) -> Option<String> {
    None
}

/// Record `hash` as the content hash of `path` as it is now. Best effort: a
/// filesystem without extended attributes just hashes again next time.
pub fn set_memo(path: &Path, hash: &str) {
    #[cfg(unix)]
    {
        let Some(stamp) = fs::metadata(path).ok().and_then(|m| stamp(&m)) else {
            return;
        };
        let _ = xattr::set(path, MEMO_ATTR, format!("{stamp}:{hash}").as_bytes());
    }
    #[cfg(not(unix))]
    {
        let _ = (path, hash);
    }
}

/// The hash of one file as it counts toward a key: text that names the target
/// directory is hashed with the directory templated out, so the same generated
/// file in two worktrees hashes the same.
///
/// # Errors
/// When the file cannot be read.
pub fn normalized_file_hash(path: &Path, roots: &Roots) -> io::Result<String> {
    let meta = fs::metadata(path)?;
    if let Some(found) = read_memo(path, &meta) {
        return Ok(found);
    }
    if meta.len() > TEXT_LIMIT {
        return file_hash_memo(path);
    }
    let data = fs::read(path)?;
    if is_text(&data) && roots.contains(&data) {
        // No memo: this hash is not the hash of the bytes on disk.
        return Ok(bytes_hash(&roots.to_template(&data)));
    }
    let hash = bytes_hash(&data);
    set_memo(path, &hash);
    Ok(hash)
}

/// Hash a directory tree: relative paths, kinds, executable bits and
/// [`normalized_file_hash`] of every file, in sorted order. A missing directory
/// hashes as empty.
///
/// # Errors
/// When an entry cannot be read.
pub fn tree_hash(dir: &Path, roots: &Roots) -> io::Result<String> {
    let mut hasher = Hasher::new();
    if dir.exists() {
        walk(dir, dir, roots, &mut hasher)?;
    }
    Ok(hasher.finish())
}

fn walk(base: &Path, dir: &Path, roots: &Roots, hasher: &mut Hasher) -> io::Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        let rel = path_bytes(path.strip_prefix(base).unwrap_or(&path));
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            let target = fs::read_link(&path)?;
            hasher.field("link", &rel).field("to", &roots.to_template(&path_bytes(&target)));
        } else if kind.is_dir() {
            hasher.field("dir", &rel);
            walk(base, &path, roots, hasher)?;
        } else {
            hasher.field("file", &rel);
            hasher.text("exec", if is_executable(&entry.metadata()?) { "1" } else { "0" });
            hasher.text("hash", &normalized_file_hash(&path, roots)?);
        }
    }
    Ok(())
}

/// Whether any execute bit is set (always `false` off Unix).
#[must_use]
pub fn is_executable(meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        false
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    #[test]
    fn fields_are_not_ambiguous() {
        let a = Hasher::new().text("ab", "c").finish();
        let b = Hasher::new().text("a", "bc").finish();
        let c = Hasher::new().text("ab", "").text("", "c").finish();
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_eq!(a, Hasher::new().text("ab", "c").finish());
    }

    #[test]
    fn file_hash_matches_bytes_hash() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("f");
        fs::write(&path, b"hello").expect("write");
        assert_eq!(file_hash(&path).expect("hash"), bytes_hash(b"hello"));
        assert!(file_hash(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn memo_is_invalidated_by_a_rewrite() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("f");
        fs::write(&path, b"one").expect("write");
        assert_eq!(file_hash_memo(&path).expect("hash"), bytes_hash(b"one"));
        // A stale memo claiming other contents must lose to the size/mtime stamp.
        fs::write(&path, b"three").expect("rewrite");
        assert_eq!(file_hash_memo(&path).expect("hash"), bytes_hash(b"three"));
    }

    #[test]
    fn a_lying_memo_with_a_wrong_stamp_is_ignored() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("f");
        fs::write(&path, b"data").expect("write");
        #[cfg(unix)]
        let _ = xattr::set(&path, MEMO_ATTR, format!("1:1:{}", "0".repeat(64)).as_bytes());
        assert_eq!(file_hash_memo(&path).expect("hash"), bytes_hash(b"data"));
    }

    #[test]
    fn tree_hash_is_stable_across_roots_and_sensitive_to_content() {
        let dir = tempfile::tempdir().expect("tempdir");
        let make = |name: &str, body: &str| {
            let root = dir.path().join(name).join("target");
            let out = root.join("debug/build/x/out");
            fs::create_dir_all(out.join("sub")).expect("mkdir");
            fs::write(out.join("gen.rs"), format!("// from {}\n{body}", out.display())).expect("write");
            fs::write(out.join("sub/lib.a"), b"\0binary").expect("write");
            (Roots::new(&root), out)
        };
        let (ra, a) = make("a", "fn x() {}");
        let (rb, b) = make("b", "fn x() {}");
        let (rc, c) = make("c", "fn y() {}");
        assert_eq!(tree_hash(&a, &ra).expect("a"), tree_hash(&b, &rb).expect("b"));
        assert_ne!(tree_hash(&a, &ra).expect("a"), tree_hash(&c, &rc).expect("c"));
        // Stable on a second pass, when memos exist.
        assert_eq!(tree_hash(&a, &ra).expect("a"), tree_hash(&a, &ra).expect("a again"));
    }

    #[test]
    fn tree_hash_sees_renames_and_missing_dirs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let roots = Roots::new(&dir.path().join("target"));
        let out = dir.path().join("out");
        assert_eq!(tree_hash(&out, &roots).expect("missing"), Hasher::new().finish());
        fs::create_dir(&out).expect("mkdir");
        fs::write(out.join("a"), b"x").expect("write");
        let before = tree_hash(&out, &roots).expect("before");
        fs::rename(out.join("a"), out.join("b")).expect("rename");
        assert_ne!(before, tree_hash(&out, &roots).expect("after"));
    }
}
