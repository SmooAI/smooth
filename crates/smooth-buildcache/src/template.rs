//! Target-root templating.
//!
//! A build's target directory is the one path that differs between two worktrees
//! building the same dependency. Everything that would carry it into a key or a
//! stored file (arguments, `OUT_DIR`, dep-info, replayed compiler output) goes
//! through [`Roots`], which swaps the path for [`ROOT_TOKEN`] and back.

use std::path::{Path, PathBuf};

use memchr::memmem;

/// Stands in for the target directory inside keys and stored text.
pub const ROOT_TOKEN: &str = "@@TH_TARGET_ROOT@@";

/// A path as bytes. Lossy off Unix, where paths are not byte strings.
#[must_use]
pub fn path_bytes(path: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    }
    #[cfg(not(unix))]
    {
        path.to_string_lossy().as_bytes().to_vec()
    }
}

/// The spellings of one target directory: as Cargo passed it, and canonical
/// (a build script may canonicalise, e.g. `/tmp` → `/private/tmp`).
#[derive(Debug, Clone)]
pub struct Roots {
    primary: PathBuf,
    /// Longest first, so a spelling that contains another is replaced whole.
    spellings: Vec<Vec<u8>>,
}

impl Roots {
    #[must_use]
    pub fn new(root: &Path) -> Self {
        let mut spellings = vec![path_bytes(root)];
        if let Ok(canonical) = root.canonicalize() {
            let bytes = path_bytes(&canonical);
            if !spellings.contains(&bytes) {
                spellings.push(bytes);
            }
        }
        spellings.retain(|s| !s.is_empty());
        spellings.sort_by_key(|s| std::cmp::Reverse(s.len()));
        Self {
            primary: root.to_path_buf(),
            spellings,
        }
    }

    /// The target directory as Cargo passed it.
    #[must_use]
    pub fn primary(&self) -> &Path {
        &self.primary
    }

    /// Whether `data` mentions the target directory in any spelling.
    #[must_use]
    pub fn contains(&self, data: &[u8]) -> bool {
        self.spellings.iter().any(|s| memmem::find(data, s).is_some())
    }

    /// `data` with every spelling of the target directory replaced by the token.
    #[must_use]
    pub fn to_template(&self, data: &[u8]) -> Vec<u8> {
        let mut out = data.to_vec();
        for spelling in &self.spellings {
            out = replace(&out, spelling, ROOT_TOKEN.as_bytes());
        }
        out
    }

    /// The inverse of [`Self::to_template`], writing the primary spelling.
    #[must_use]
    pub fn from_template(&self, data: &[u8]) -> Vec<u8> {
        replace(data, ROOT_TOKEN.as_bytes(), &path_bytes(&self.primary))
    }

    /// [`Self::to_template`] for text.
    #[must_use]
    pub fn template_str(&self, text: &str) -> String {
        String::from_utf8_lossy(&self.to_template(text.as_bytes())).into_owned()
    }

    /// [`Self::from_template`] for text.
    #[must_use]
    pub fn expand_str(&self, text: &str) -> String {
        String::from_utf8_lossy(&self.from_template(text.as_bytes())).into_owned()
    }
}

/// Replace every occurrence of `needle` in `haystack`.
#[must_use]
pub fn replace(haystack: &[u8], needle: &[u8], with: &[u8]) -> Vec<u8> {
    if needle.is_empty() {
        return haystack.to_vec();
    }
    let mut out = Vec::with_capacity(haystack.len());
    let mut at = 0;
    for hit in memmem::find_iter(haystack, needle) {
        out.extend_from_slice(&haystack[at..hit]);
        out.extend_from_slice(with);
        at = hit + needle.len();
    }
    out.extend_from_slice(&haystack[at..]);
    out
}

/// Text, for our purposes: no NUL byte. Text that names the target directory is
/// rewritten on restore; a binary that does cannot be.
#[must_use]
pub fn is_text(data: &[u8]) -> bool {
    memchr::memchr(0, data).is_none()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_another_root() {
        let a = Roots::new(Path::new("/work/a/target"));
        let b = Roots::new(Path::new("/elsewhere/b/target"));
        let text = b"lib: /work/a/target/debug/deps/libx.rlib /work/a/target/debug/build/x/out/gen.rs";
        let stored = a.to_template(text);
        assert!(!a.contains(&stored));
        assert_eq!(
            b.from_template(&stored),
            b"lib: /elsewhere/b/target/debug/deps/libx.rlib /elsewhere/b/target/debug/build/x/out/gen.rs".to_vec()
        );
        assert_eq!(a.from_template(&stored), text.to_vec());
    }

    #[test]
    fn canonical_spelling_is_templated_too() {
        let dir = tempfile::tempdir().expect("tempdir");
        let real = dir.path().join("real");
        std::fs::create_dir(&real).expect("mkdir");
        let canonical = real.canonicalize().expect("canonical");
        let roots = Roots::new(&real);
        let mut data = path_bytes(&canonical);
        data.extend_from_slice(b"/x");
        assert!(roots.contains(&data));
        assert_eq!(roots.to_template(&data), format!("{ROOT_TOKEN}/x").into_bytes());
    }

    #[test]
    fn untouched_when_root_absent() {
        let roots = Roots::new(Path::new("/work/a/target"));
        assert!(!roots.contains(b"/work/b/target/x"));
        assert_eq!(roots.to_template(b"/work/b/target/x"), b"/work/b/target/x".to_vec());
    }

    #[test]
    fn replace_handles_adjacent_and_empty() {
        assert_eq!(replace(b"aaaa", b"aa", b"b"), b"bb".to_vec());
        assert_eq!(replace(b"abc", b"", b"x"), b"abc".to_vec());
        assert_eq!(replace(b"", b"a", b"x"), Vec::<u8>::new());
    }

    #[test]
    fn text_is_nul_free() {
        assert!(is_text(b"plain"));
        assert!(!is_text(b"bin\0ary"));
    }
}
