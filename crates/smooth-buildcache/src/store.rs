//! The machine-wide content-addressed store.
//!
//! ```text
//! <root>/objects/<ab>/<key>/{meta.json, stdout, stderr, f0, f1, …}   immutable
//! <root>/manifests/<ab>/<pre-key>.json                              what each compile read
//! <root>/locks/<pre-key>                                            single-flight
//! <root>/toolchains/  bin/  runs/  tmp/
//! ```
//!
//! An object is staged under `tmp/` and published by one `rename`, so a reader
//! sees a whole object or none. Restores clone (APFS `clonefile`, Linux
//! `FICLONE`) and fall back to copying.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::hash::{file_hash, is_executable, set_memo};
use crate::template::{is_text, path_bytes, Roots};

/// Files above this are never read whole to look for the target directory.
const SCAN_LIMIT: u64 = 1024 * 1024 * 1024;
/// How many earlier compiles one manifest remembers.
const MANIFEST_ENTRIES: usize = 8;
/// A hit refreshes an object's use time at most this often.
const TOUCH_EVERY: Duration = Duration::from_secs(3600);
/// GC never removes an object used this recently: a build may be restoring it.
pub const GC_GRACE: Duration = Duration::from_secs(600);

static STAGE_SEQ: AtomicU64 = AtomicU64::new(0);

/// One file of a stored object.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredFile {
    /// Where it goes, relative to the restore directory.
    pub rel: String,
    /// Its file name inside the object directory.
    pub blob: String,
    /// Stored with the target directory templated out; rewritten on restore.
    #[serde(default)]
    pub templated: bool,
    #[serde(default)]
    pub exec: bool,
    /// Content hash, when it was computed at publish time.
    #[serde(default)]
    pub hash: Option<String>,
    /// A symlink: its (templated) target. `blob` is unused.
    #[serde(default)]
    pub symlink: Option<String>,
}

/// `meta.json` of a stored object.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ObjectMeta {
    /// `rustc` or `script`.
    pub kind: String,
    /// The crate or package, for listings.
    pub label: String,
    pub files: Vec<StoredFile>,
    /// Directories to create (a build script's empty `OUT_DIR` subdirectories).
    #[serde(default)]
    pub dirs: Vec<String>,
    /// What producing it cost, so a hit can report time saved.
    #[serde(default)]
    pub cost_ms: u64,
    #[serde(default)]
    pub created: u64,
}

/// One earlier compile under a pre-key: what it read, and what it produced.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Entry {
    /// `(templated path, content hash)`; a missing file hashes as `-`.
    pub inputs: Vec<(String, String)>,
    /// `(variable, templated value)`; `None` = unset.
    pub env: Vec<(String, Option<String>)>,
    /// Set when the output names the target directory: usable from there only.
    #[serde(default)]
    pub root: Option<String>,
    pub object: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Manifest {
    pub entries: Vec<Entry>,
}

/// The outcome of adding one file to a stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Added {
    /// A binary file that names the target directory: it cannot be rewritten.
    pub leaked: bool,
}

/// An object being assembled under `tmp/`.
pub struct Stage {
    dir: PathBuf,
    pub meta: ObjectMeta,
    published: bool,
}

impl Stage {
    /// Add `src` to the object as `rel`. Text naming the target directory is
    /// stored templated; anything else is cloned. `hash` records the content
    /// hash (for the extern-hash memo on restore).
    ///
    /// # Errors
    /// When `src` cannot be read or the stage cannot be written.
    pub fn add_file(&mut self, src: &Path, rel: &str, roots: &Roots, hash: bool) -> Result<Added> {
        let meta = fs::symlink_metadata(src).with_context(|| format!("stat {}", src.display()))?;
        let blob = format!("f{}", self.meta.files.len());
        if meta.file_type().is_symlink() {
            let target = fs::read_link(src)?;
            self.meta.files.push(StoredFile {
                rel: rel.to_string(),
                blob,
                templated: false,
                exec: false,
                hash: None,
                symlink: Some(String::from_utf8_lossy(&roots.to_template(&path_bytes(&target))).into_owned()),
            });
            return Ok(Added { leaked: false });
        }
        let dest = self.dir.join(&blob);
        let exec = is_executable(&meta);
        let mut templated = false;
        let mut leaked = false;
        if meta.len() <= SCAN_LIMIT {
            let data = fs::read(src)?;
            if roots.contains(&data) {
                if is_text(&data) {
                    fs::write(&dest, roots.to_template(&data))?;
                    templated = true;
                } else {
                    leaked = true;
                }
            }
        }
        if !templated {
            clone_or_copy(src, &dest)?;
        }
        let content_hash = if hash && !templated { Some(file_hash(&dest)?) } else { None };
        set_mode(&dest, exec, true);
        self.meta.files.push(StoredFile {
            rel: rel.to_string(),
            blob,
            templated,
            exec,
            hash: content_hash,
            symlink: None,
        });
        Ok(Added { leaked })
    }

    /// Store captured output (`stdout` / `stderr`), templated.
    ///
    /// # Errors
    /// When the stage cannot be written.
    pub fn add_stream(&self, name: &str, data: &[u8], roots: &Roots) -> Result<()> {
        fs::write(self.dir.join(name), roots.to_template(data))?;
        Ok(())
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !self.published {
            let _ = remove_tree(&self.dir);
        }
    }
}

/// What [`Store::gc`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GcReport {
    pub objects_before: u64,
    pub bytes_before: u64,
    pub objects_removed: u64,
    pub bytes_removed: u64,
}

#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// Open (creating if needed) the store at `root`.
    ///
    /// # Errors
    /// When the directories cannot be created.
    pub fn open(root: &Path) -> Result<Self> {
        for sub in ["objects", "manifests", "locks", "toolchains", "bin", "runs", "tmp"] {
            fs::create_dir_all(root.join(sub)).with_context(|| format!("create {}", root.join(sub).display()))?;
        }
        Ok(Self { root: root.to_path_buf() })
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn shard(&self, area: &str, key: &str) -> PathBuf {
        self.root.join(area).join(key.get(..2).unwrap_or("00"))
    }

    #[must_use]
    pub fn object_dir(&self, key: &str) -> PathBuf {
        self.shard("objects", key).join(key)
    }

    fn manifest_path(&self, pre_key: &str) -> PathBuf {
        self.shard("manifests", pre_key).join(format!("{pre_key}.json"))
    }

    /// Take the single-flight lock for `pre_key`. Blocks while another process
    /// holds it; released when the returned file is dropped.
    ///
    /// # Errors
    /// When the lock file cannot be opened or locked.
    pub fn lock(&self, pre_key: &str) -> io::Result<File> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.root.join("locks").join(pre_key))?;
        file.lock()?;
        Ok(file)
    }

    /// The manifest for `pre_key`; empty when there is none or it is unreadable.
    #[must_use]
    pub fn load_manifest(&self, pre_key: &str) -> Manifest {
        fs::read(self.manifest_path(pre_key))
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default()
    }

    /// Put `entry` first in the manifest for `pre_key` (call under [`Self::lock`]).
    ///
    /// # Errors
    /// When the manifest cannot be written.
    pub fn record(&self, pre_key: &str, entry: Entry) -> Result<()> {
        let mut manifest = self.load_manifest(pre_key);
        manifest.entries.retain(|e| !(e.object == entry.object && e.root == entry.root));
        manifest.entries.insert(0, entry);
        manifest.entries.truncate(MANIFEST_ENTRIES);
        let path = self.manifest_path(pre_key);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        write_atomic(&path, &serde_json::to_vec(&manifest)?)?;
        Ok(())
    }

    /// Start assembling an object.
    ///
    /// # Errors
    /// When the staging directory cannot be created.
    pub fn stage(&self, kind: &str, label: &str) -> Result<Stage> {
        let dir = self.root.join("tmp").join(format!(
            "stage-{}-{}-{}",
            std::process::id(),
            now_nanos(),
            STAGE_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir)?;
        Ok(Stage {
            dir,
            meta: ObjectMeta {
                kind: kind.to_string(),
                label: label.to_string(),
                created: now_secs(),
                ..ObjectMeta::default()
            },
            published: false,
        })
    }

    /// Publish a staged object under `key`. If the key already exists the stage
    /// is discarded: objects are immutable.
    ///
    /// # Errors
    /// When the object cannot be written.
    pub fn publish(&self, key: &str, mut stage: Stage) -> Result<()> {
        fs::write(stage.dir.join("meta.json"), serde_json::to_vec(&stage.meta)?)?;
        let dest = self.object_dir(key);
        if dest.join("meta.json").exists() {
            return Ok(());
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        match fs::rename(&stage.dir, &dest) {
            Ok(()) => {
                stage.published = true;
                Ok(())
            }
            // Lost a race to another publisher of the same key.
            Err(_) if dest.join("meta.json").exists() => Ok(()),
            Err(err) => Err(err).with_context(|| format!("publish {}", dest.display())),
        }
    }

    /// The metadata of object `key`, if it is in the store.
    #[must_use]
    pub fn meta(&self, key: &str) -> Option<ObjectMeta> {
        serde_json::from_slice(&fs::read(self.object_dir(key).join("meta.json")).ok()?).ok()
    }

    /// A stored output stream, expanded for `roots`.
    #[must_use]
    pub fn stream(&self, key: &str, name: &str, roots: &Roots) -> Vec<u8> {
        fs::read(self.object_dir(key).join(name))
            .map(|raw| roots.from_template(&raw))
            .unwrap_or_default()
    }

    /// Restore every file of `key` under `dest_root` and note the use.
    ///
    /// # Errors
    /// When any file cannot be restored; the caller then treats it as a miss.
    pub fn restore(&self, key: &str, meta: &ObjectMeta, dest_root: &Path, roots: &Roots) -> Result<()> {
        let dir = self.object_dir(key);
        for sub in &meta.dirs {
            fs::create_dir_all(dest_root.join(sub))?;
        }
        for file in &meta.files {
            restore_file(&dir, file, &dest_root.join(&file.rel), roots).with_context(|| format!("restore {}", file.rel))?;
        }
        self.touch(key);
        Ok(())
    }

    /// Mark `key` as used now (at most hourly), for least-recently-used pruning.
    pub fn touch(&self, key: &str) {
        let path = self.object_dir(key).join("meta.json");
        let stale = fs::metadata(&path)
            .and_then(|m| m.modified())
            .map_or(true, |m| m.elapsed().map_or(true, |age| age > TOUCH_EVERY));
        if stale {
            if let Ok(file) = OpenOptions::new().write(true).open(&path) {
                let _ = file.set_modified(SystemTime::now());
            }
        }
    }

    /// Every object: `(directory, last use, bytes on disk)`.
    fn objects(&self) -> Vec<(PathBuf, SystemTime, u64)> {
        let mut found = Vec::new();
        for shard in read_dir_paths(&self.root.join("objects")) {
            for dir in read_dir_paths(&shard) {
                let used = fs::metadata(dir.join("meta.json")).and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH);
                found.push((dir.clone(), used, tree_bytes(&dir)));
            }
        }
        found
    }

    /// `(object count, bytes)` currently in the store.
    #[must_use]
    pub fn usage(&self) -> (u64, u64) {
        let objects = self.objects();
        (objects.len() as u64, objects.iter().map(|o| o.2).sum())
    }

    /// Prune to `max_bytes`, least recently used first, sparing anything used
    /// within `grace`. Also sweeps abandoned stages, old run logs and manifest
    /// entries whose object is gone.
    pub fn gc(&self, max_bytes: u64, grace: Duration) -> GcReport {
        let mut objects = self.objects();
        objects.sort_by_key(|o| o.1);
        let mut report = GcReport {
            objects_before: objects.len() as u64,
            bytes_before: objects.iter().map(|o| o.2).sum(),
            ..GcReport::default()
        };
        let mut total = report.bytes_before;
        for (dir, used, bytes) in objects {
            if total <= max_bytes {
                break;
            }
            if used.elapsed().is_ok_and(|age| age < grace) {
                continue;
            }
            // Out of the object tree in one rename, so no reader sees half of it.
            let doomed = self
                .root
                .join("tmp")
                .join(format!("gc-{}-{}", std::process::id(), STAGE_SEQ.fetch_add(1, Ordering::Relaxed)));
            if fs::rename(&dir, &doomed).is_ok() {
                let _ = remove_tree(&doomed);
                total = total.saturating_sub(bytes);
                report.objects_removed += 1;
                report.bytes_removed += bytes;
            }
        }
        self.sweep(&self.root.join("tmp"), Duration::from_secs(3600));
        self.sweep(&self.root.join("runs"), Duration::from_hours(7 * 24));
        self.sweep(&self.root.join("bin"), Duration::from_hours(14 * 24));
        self.prune_manifests();
        report
    }

    fn sweep(&self, dir: &Path, older_than: Duration) {
        for path in read_dir_paths(dir) {
            let old = fs::symlink_metadata(&path)
                .and_then(|m| m.modified())
                .is_ok_and(|m| m.elapsed().is_ok_and(|age| age > older_than));
            if old {
                let _ = if path.is_dir() { remove_tree(&path) } else { fs::remove_file(&path) };
            }
        }
        let _ = &self.root;
    }

    fn prune_manifests(&self) {
        for shard in read_dir_paths(&self.root.join("manifests")) {
            for path in read_dir_paths(&shard) {
                let Some(mut manifest) = fs::read(&path).ok().and_then(|raw| serde_json::from_slice::<Manifest>(&raw).ok()) else {
                    let _ = fs::remove_file(&path);
                    continue;
                };
                let before = manifest.entries.len();
                manifest.entries.retain(|e| self.object_dir(&e.object).join("meta.json").exists());
                if manifest.entries.is_empty() {
                    let _ = fs::remove_file(&path);
                } else if manifest.entries.len() != before {
                    if let Ok(raw) = serde_json::to_vec(&manifest) {
                        let _ = write_atomic(&path, &raw);
                    }
                }
            }
        }
    }
}

fn restore_file(object_dir: &Path, file: &StoredFile, dest: &Path, roots: &Roots) -> Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    if let Some(target) = &file.symlink {
        let _ = fs::remove_file(dest);
        return symlink(Path::new(&roots.expand_str(target)), dest);
    }
    let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dest.with_file_name(format!(".th-{}-{}-{name}", std::process::id(), STAGE_SEQ.fetch_add(1, Ordering::Relaxed)));
    let blob = object_dir.join(&file.blob);
    let written = (|| -> Result<()> {
        if file.templated {
            fs::write(&tmp, roots.from_template(&fs::read(&blob)?))?;
        } else {
            clone_or_copy(&blob, &tmp)?;
        }
        set_mode(&tmp, file.exec, false);
        if !file.templated {
            // A clone keeps the store's time. Cargo compares output mtimes to
            // decide whether dependents are stale, so it has to be now. (A
            // templated file was just written and already is.)
            OpenOptions::new().write(true).open(&tmp)?.set_modified(filesystem_now(&tmp))?;
        }
        fs::rename(&tmp, dest)?;
        Ok(())
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written?;
    if let Some(hash) = &file.hash {
        set_memo(dest, hash);
    }
    Ok(())
}

/// The time the filesystem would stamp on a file written now, read off a
/// scratch file beside `near`.
///
/// Not [`SystemTime::now`]: Linux stamps files from a coarser clock that can
/// trail it by milliseconds. A restored input stamped with the precise clock
/// could then look newer than the timestamp file Cargo creates a moment later,
/// and Cargo would rebuild the unit on the next run.
fn filesystem_now(near: &Path) -> SystemTime {
    let probe = near.with_extension(format!("now{}", STAGE_SEQ.fetch_add(1, Ordering::Relaxed)));
    let stamp = fs::write(&probe, b"").and_then(|()| fs::metadata(&probe)?.modified());
    let _ = fs::remove_file(&probe);
    stamp.unwrap_or_else(|_| SystemTime::now())
}

/// Clone `from` to `to` (which must not exist), copying where the filesystem
/// cannot clone.
///
/// # Errors
/// When neither works.
pub fn clone_or_copy(from: &Path, to: &Path) -> io::Result<()> {
    reflink_copy::reflink_or_copy(from, to).map(|_| ())
}

fn set_mode(path: &Path, exec: bool, read_only: bool) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = match (exec, read_only) {
            (true, true) => 0o555,
            (false, true) => 0o444,
            (true, false) => 0o755,
            (false, false) => 0o644,
        };
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    {
        let _ = (path, exec, read_only);
    }
}

fn symlink(target: &Path, link: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (target, link);
        anyhow::bail!("symlinks are not restored on this platform")
    }
}

/// Remove a directory tree whose files may be read-only.
fn remove_tree(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Read-only files unlink fine; a read-only directory would not.
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o755));
    }
    fs::remove_dir_all(dir)
}

/// Write `data` to `path` through a rename, so a reader never sees half a file.
///
/// # Errors
/// When the file cannot be written.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension(format!("tmp-{}-{}", std::process::id(), STAGE_SEQ.fetch_add(1, Ordering::Relaxed)));
    let mut file = File::create(&tmp)?;
    file.write_all(data)?;
    drop(file);
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

fn read_dir_paths(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .map(|entries| entries.filter_map(Result::ok).map(|e| e.path()).collect())
        .unwrap_or_default()
}

/// Bytes a directory tree occupies on disk.
#[must_use]
pub fn tree_bytes(dir: &Path) -> u64 {
    let mut total = 0;
    for path in read_dir_paths(dir) {
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if meta.is_dir() {
            total += tree_bytes(&path);
        } else {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                total += meta.blocks() * 512;
            }
            #[cfg(not(unix))]
            {
                total += meta.len();
            }
        }
    }
    total
}

#[must_use]
pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn now_nanos() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;
    use crate::hash::{bytes_hash, file_hash_memo};

    fn setup() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::open(&dir.path().join("store")).expect("open");
        (dir, store)
    }

    fn key(n: u8) -> String {
        format!("{n:02x}").repeat(32)
    }

    #[test]
    fn publish_then_restore_into_another_root() {
        let (dir, store) = setup();
        let root_a = dir.path().join("a/target");
        let root_b = dir.path().join("b/target");
        let deps_a = root_a.join("debug/deps");
        fs::create_dir_all(&deps_a).expect("mkdir");
        fs::write(deps_a.join("libx.rlib"), b"\0rlib bytes").expect("write");
        fs::write(deps_a.join("x.d"), format!("{}: src/lib.rs\n", deps_a.join("libx.rlib").display())).expect("write");
        let tpl_a = Roots::new(&root_a);

        let mut stage = store.stage("rustc", "x").expect("stage");
        assert!(!stage.add_file(&deps_a.join("libx.rlib"), "libx.rlib", &tpl_a, true).expect("add").leaked);
        assert!(!stage.add_file(&deps_a.join("x.d"), "x.d", &tpl_a, true).expect("add").leaked);
        stage
            .add_stream("stderr", format!("artifact {}", deps_a.display()).as_bytes(), &tpl_a)
            .expect("stream");
        store.publish(&key(1), stage).expect("publish");

        let meta = store.meta(&key(1)).expect("meta");
        assert!(meta.files[1].templated && !meta.files[0].templated);
        let tpl_b = Roots::new(&root_b);
        let deps_b = root_b.join("debug/deps");
        store.restore(&key(1), &meta, &deps_b, &tpl_b).expect("restore");
        assert_eq!(fs::read(deps_b.join("libx.rlib")).expect("read"), b"\0rlib bytes");
        assert_eq!(
            fs::read_to_string(deps_b.join("x.d")).expect("read"),
            format!("{}: src/lib.rs\n", deps_b.join("libx.rlib").display())
        );
        assert_eq!(store.stream(&key(1), "stderr", &tpl_b), format!("artifact {}", deps_b.display()).into_bytes());
        // The memo set on restore is valid for the restored file.
        assert_eq!(file_hash_memo(&deps_b.join("libx.rlib")).expect("hash"), bytes_hash(b"\0rlib bytes"));
        // Nothing left behind in the staging area or next to the outputs.
        assert_eq!(read_dir_paths(&store.root().join("tmp")).len(), 0);
        assert_eq!(read_dir_paths(&deps_b).len(), 2);
    }

    #[test]
    fn restored_files_are_writable_and_stored_ones_are_not() {
        let (dir, store) = setup();
        let roots = Roots::new(&dir.path().join("target"));
        let src = dir.path().join("f");
        fs::write(&src, b"x").expect("write");
        let mut stage = store.stage("rustc", "x").expect("stage");
        stage.add_file(&src, "f", &roots, false).expect("add");
        store.publish(&key(2), stage).expect("publish");
        let meta = store.meta(&key(2)).expect("meta");
        let out = dir.path().join("out");
        store.restore(&key(2), &meta, &out, &roots).expect("restore");
        assert!(!fs::metadata(out.join("f")).expect("meta").permissions().readonly());
        // Stored files are made read-only by mode bits, which only Unix has.
        #[cfg(unix)]
        assert!(fs::metadata(store.object_dir(&key(2)).join("f0")).expect("meta").permissions().readonly());
        // Stamped by the filesystem's clock: never newer than a file created
        // afterwards (Cargo's timestamp file, on Linux's coarse clock).
        let later = dir.path().join("later");
        fs::write(&later, b"").expect("write");
        let mtime = |p: &Path| fs::metadata(p).expect("meta").modified().expect("mtime");
        assert!(mtime(&out.join("f")) <= mtime(&later));
        assert_eq!(fs::read_dir(&out).expect("list").count(), 1, "no scratch file left behind");
        // Restoring over an existing file replaces it.
        store.restore(&key(2), &meta, &out, &roots).expect("restore again");
    }

    #[test]
    fn a_binary_naming_the_root_is_reported_as_a_leak() {
        let (dir, store) = setup();
        let root = dir.path().join("target");
        let roots = Roots::new(&root);
        let src = dir.path().join("bin");
        let mut data = b"\0\0".to_vec();
        data.extend_from_slice(&path_bytes(&root));
        fs::write(&src, &data).expect("write");
        let mut stage = store.stage("rustc", "x").expect("stage");
        assert!(stage.add_file(&src, "bin", &roots, false).expect("add").leaked);
        assert!(!stage.meta.files[0].templated);
    }

    #[test]
    fn publishing_an_existing_key_keeps_the_first_object() {
        let (dir, store) = setup();
        let roots = Roots::new(&dir.path().join("target"));
        for body in ["first", "second"] {
            let src = dir.path().join("f");
            fs::write(&src, body).expect("write");
            let mut stage = store.stage("rustc", "x").expect("stage");
            stage.add_file(&src, "f", &roots, false).expect("add");
            store.publish(&key(3), stage).expect("publish");
        }
        assert_eq!(fs::read(store.object_dir(&key(3)).join("f0")).expect("read"), b"first");
        assert_eq!(read_dir_paths(&store.root().join("tmp")).len(), 0);
    }

    #[test]
    fn an_unpublished_stage_cleans_up() {
        let (_dir, store) = setup();
        drop(store.stage("rustc", "x").expect("stage"));
        assert_eq!(read_dir_paths(&store.root().join("tmp")).len(), 0);
    }

    #[test]
    fn manifest_keeps_newest_first_and_is_bounded() {
        let (_dir, store) = setup();
        for n in 0..12u8 {
            store
                .record(
                    &key(9),
                    Entry {
                        inputs: vec![("src/lib.rs".into(), format!("h{n}"))],
                        env: vec![("X".into(), None)],
                        root: None,
                        object: key(n),
                    },
                )
                .expect("record");
        }
        let manifest = store.load_manifest(&key(9));
        assert_eq!(manifest.entries.len(), MANIFEST_ENTRIES);
        assert_eq!(manifest.entries[0].object, key(11));
        assert!(store.load_manifest(&key(8)).entries.is_empty());
    }

    #[test]
    fn gc_removes_least_recently_used_first_and_spares_recent() {
        let (dir, store) = setup();
        let roots = Roots::new(&dir.path().join("target"));
        let src = dir.path().join("f");
        fs::write(&src, vec![7u8; 64 * 1024]).expect("write");
        for n in 1..=3u8 {
            let mut stage = store.stage("rustc", "x").expect("stage");
            stage.add_file(&src, "f", &roots, false).expect("add");
            store.publish(&key(n), stage).expect("publish");
            let age = Duration::from_secs(u64::from(4 - n) * 10_000);
            let meta = OpenOptions::new().write(true).open(store.object_dir(&key(n)).join("meta.json")).expect("open");
            meta.set_modified(SystemTime::now() - age).expect("mtime");
            store
                .record(
                    &key(n + 100),
                    Entry {
                        inputs: vec![],
                        env: vec![],
                        root: None,
                        object: key(n),
                    },
                )
                .expect("record");
        }
        let (count, bytes) = store.usage();
        assert_eq!(count, 3);
        // Room for two objects: the oldest (key 1) goes.
        let report = store.gc(bytes - bytes / 3, GC_GRACE);
        assert_eq!(report.objects_removed, 1);
        assert!(store.meta(&key(1)).is_none());
        assert!(store.meta(&key(2)).is_some() && store.meta(&key(3)).is_some());
        assert!(store.load_manifest(&key(101)).entries.is_empty(), "manifest for a removed object is pruned");
        assert_eq!(store.load_manifest(&key(102)).entries.len(), 1);
        // Everything is "recent" under a long grace: nothing more goes even at zero.
        assert_eq!(store.gc(0, Duration::from_secs(1_000_000)).objects_removed, 0);
        assert_eq!(store.gc(0, Duration::ZERO).objects_removed, 2);
    }

    #[test]
    fn touch_refreshes_a_stale_use_time_only() {
        let (dir, store) = setup();
        let roots = Roots::new(&dir.path().join("target"));
        let src = dir.path().join("f");
        fs::write(&src, b"x").expect("write");
        let mut stage = store.stage("rustc", "x").expect("stage");
        stage.add_file(&src, "f", &roots, false).expect("add");
        store.publish(&key(4), stage).expect("publish");
        let meta_path = store.object_dir(&key(4)).join("meta.json");
        let old = SystemTime::now() - Duration::from_secs(7200);
        OpenOptions::new().write(true).open(&meta_path).expect("open").set_modified(old).expect("mtime");
        store.touch(&key(4));
        assert!(fs::metadata(&meta_path).expect("meta").modified().expect("mtime").elapsed().expect("elapsed") < Duration::from_secs(60));
    }

    #[test]
    fn lock_is_exclusive_across_handles() {
        let (_dir, store) = setup();
        let held = store.lock(&key(5)).expect("lock");
        let other = OpenOptions::new().write(true).open(store.root().join("locks").join(key(5))).expect("open");
        assert!(other.try_lock().is_err());
        drop(held);
        // A process another test is spawning holds a copy of the descriptor
        // (and so the lock) between its fork and its exec: give it a moment.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while other.try_lock().is_err() {
            assert!(std::time::Instant::now() < deadline, "the lock was never released");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
