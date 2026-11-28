//! What `th cargo` does around the Cargo process: install the wrapper, pick
//! the target directory, summarise the build, prune the store.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};

use crate::hash::Hasher;
use crate::runlog::{self, Summary};
use crate::store::{clone_or_copy, now_secs, GcReport, Store, GC_GRACE};
use crate::{toolchain, ENV_DIR, ENV_LINKER, ENV_RUN, ENV_SCRIPTS, ENV_SHIM, SCRIPT_NAME, WRAPPER_NAME};

/// The default size cap: 100 GiB.
pub const DEFAULT_MAX_BYTES: u64 = 100 * 1024 * 1024 * 1024;
/// The store is checked against its cap at most this often.
const GC_EVERY: Duration = Duration::from_hours(1);
/// A wrapper copy of an older `th` is kept this long after its last build.
const BIN_KEEP: Duration = Duration::from_hours(14 * 24);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// The store directory.
    pub dir: PathBuf,
    pub max_bytes: u64,
    /// Cache build-script runs too.
    pub scripts: bool,
}

/// A build ready to start.
pub struct Prepared {
    pub store: Store,
    pub run_log: PathBuf,
    /// Environment for the Cargo process.
    pub env: Vec<(&'static str, OsString)>,
}

/// Open the store, install the wrapper for this `th` and work out the
/// environment Cargo must run with.
///
/// # Errors
/// When the store cannot be opened or the wrapper cannot be installed.
pub fn prepare(config: &Config, th_exe: &Path) -> Result<Prepared> {
    let store = Store::open(&config.dir)?;
    let (wrapper, shim) = install_wrapper(&store, th_exe)?;
    let run_log = store.root().join("runs").join(format!("{}-{}.jsonl", now_secs(), std::process::id()));
    let env = vec![
        ("RUSTC_WRAPPER", wrapper.into_os_string()),
        (ENV_DIR, store.root().as_os_str().to_owned()),
        (ENV_RUN, run_log.clone().into_os_string()),
        (ENV_LINKER, toolchain::linker_identity().into()),
        (ENV_SCRIPTS, if config.scripts { "1" } else { "0" }.into()),
        (ENV_SHIM, shim.into_os_string()),
    ];
    Ok(Prepared { store, run_log, env })
}

/// Keep a copy of this `th` inside the store, with the wrapper name beside it.
///
/// A private copy means a build keeps working while `th` itself is being
/// upgraded or rebuilt. Returns `(th-rustc, th-build-script)`.
fn install_wrapper(store: &Store, th_exe: &Path) -> Result<(PathBuf, PathBuf)> {
    let real = th_exe.canonicalize().with_context(|| format!("resolve {}", th_exe.display()))?;
    let meta = fs::metadata(&real)?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let id = Hasher::new()
        .text("path", &real.to_string_lossy())
        .text("size", &meta.len().to_string())
        .text("mtime", &mtime.to_string())
        .finish();
    let bin = store.root().join("bin");
    let dir = bin.join(&id[..16]);
    let exe_suffix = std::env::consts::EXE_SUFFIX;
    let th = dir.join(format!("th{exe_suffix}"));
    let wrapper = dir.join(format!("{WRAPPER_NAME}{exe_suffix}"));
    let shim = dir.join(format!("{SCRIPT_NAME}{exe_suffix}"));
    if !(th.is_file() && wrapper.exists() && shim.exists()) {
        // (Also replaces a directory an interrupted or older install left incomplete.)
        let _ = fs::remove_dir_all(&dir);
        let staging = store.root().join("tmp").join(format!("bin-{}-{}", std::process::id(), &id[..16]));
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging)?;
        let staged_th = staging.join(format!("th{exe_suffix}"));
        clone_or_copy(&real, &staged_th).with_context(|| format!("copy {} into the store", real.display()))?;
        link_wrapper(&staged_th, &staging.join(format!("{WRAPPER_NAME}{exe_suffix}")))?;
        link_wrapper(&staged_th, &staging.join(format!("{SCRIPT_NAME}{exe_suffix}")))?;
        if fs::rename(&staging, &dir).is_err() {
            // Another build installed the same one first.
            let _ = fs::remove_dir_all(&staging);
        }
    }
    let _ = fs::write(dir.join("used"), now_secs().to_string());
    for other in fs::read_dir(&bin)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p != &dir)
    {
        let idle = fs::metadata(other.join("used"))
            .and_then(|m| m.modified())
            .is_ok_and(|m| m.elapsed().is_ok_and(|age| age > BIN_KEEP));
        if idle {
            let _ = fs::remove_dir_all(&other);
        }
    }
    Ok((wrapper, shim))
}

fn link_wrapper(th: &Path, wrapper: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let name = th.file_name().context("th has no file name")?;
        std::os::unix::fs::symlink(name, wrapper)?;
    }
    #[cfg(not(unix))]
    {
        if fs::hard_link(th, wrapper).is_err() {
            fs::copy(th, wrapper)?;
        }
    }
    Ok(())
}

/// The lines to print after a build: the summary, and the pruning if any happened.
#[must_use]
pub fn finish(prepared: &Prepared, config: &Config) -> Vec<String> {
    let mut lines = Vec::new();
    lines.extend(Summary::of(&runlog::read(&prepared.run_log)).line());
    if let Some(report) = gc_if_due(&prepared.store, config.max_bytes) {
        if report.objects_removed > 0 {
            lines.push(format!(
                "th cache: over its {} limit, pruned {} objects ({})",
                human_bytes(config.max_bytes),
                report.objects_removed,
                human_bytes(report.bytes_removed)
            ));
        }
    }
    lines
}

fn gc_if_due(store: &Store, max_bytes: u64) -> Option<GcReport> {
    let stamp = store.root().join("gc.stamp");
    let due = fs::metadata(&stamp)
        .and_then(|m| m.modified())
        .map_or(true, |m| m.elapsed().map_or(true, |age| age > GC_EVERY));
    if !due {
        return None;
    }
    let _ = fs::write(&stamp, now_secs().to_string());
    Some(store.gc(max_bytes, GC_GRACE))
}

/// `th cargo cache gc`: prune to `max_bytes` now.
///
/// # Errors
/// When the store cannot be opened.
pub fn gc(config: &Config, max_bytes: u64) -> Result<String> {
    let store = Store::open(&config.dir)?;
    let report = store.gc(max_bytes, GC_GRACE);
    Ok(format!(
        "pruned {} of {} objects, {} of {} (limit {})",
        report.objects_removed,
        report.objects_before,
        human_bytes(report.bytes_removed),
        human_bytes(report.bytes_before),
        human_bytes(max_bytes)
    ))
}

/// `th cargo cache stats`.
///
/// # Errors
/// When the store cannot be opened.
pub fn stats(config: &Config) -> Result<String> {
    let store = Store::open(&config.dir)?;
    let (objects, bytes) = store.usage();
    let mut out = format!(
        "store    {}\nobjects  {objects}\nsize     {} of {} limit\nscripts  {}\n",
        store.root().display(),
        human_bytes(bytes),
        human_bytes(config.max_bytes),
        if config.scripts {
            "build-script runs are cached"
        } else {
            "build-script runs are not cached"
        }
    );
    if let Some(log) = latest_run(&store) {
        if let Some(line) = Summary::of(&runlog::read(&log)).line() {
            let _ = writeln!(out, "last     {}", line.trim_start_matches("th cache: "));
        }
    }
    Ok(out)
}

/// `th cargo cache explain [filter]`: why each unit of the last build hit,
/// missed or was not cacheable.
///
/// # Errors
/// When the store cannot be opened.
pub fn explain(config: &Config, filter: Option<&str>) -> Result<String> {
    let store = Store::open(&config.dir)?;
    Ok(latest_run(&store).map_or_else(
        || "no build has run through `th cargo` yet\n".to_string(),
        |log| runlog::explain(&runlog::read(&log), filter),
    ))
}

fn latest_run(store: &Store) -> Option<PathBuf> {
    fs::read_dir(store.root().join("runs"))
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, path)| path)
}

/// Whether the caller already chose a target directory, by flag or environment.
/// Cargo's config file does not count: that is the shared default being replaced.
#[must_use]
pub fn target_dir_is_explicit(args: &[OsString], env_target_dir: Option<&OsString>) -> bool {
    env_target_dir.is_some_and(|v| !v.is_empty())
        || args
            .iter()
            .filter_map(|a| a.to_str())
            .any(|a| a == "--target-dir" || a.starts_with("--target-dir="))
}

/// `--manifest-path`, if the command names one.
#[must_use]
pub fn manifest_path_arg(args: &[OsString]) -> Option<PathBuf> {
    let mut iter = args.iter().filter_map(|a| a.to_str());
    while let Some(arg) = iter.next() {
        if arg == "--manifest-path" {
            return iter.next().map(PathBuf::from);
        }
        if let Some(path) = arg.strip_prefix("--manifest-path=") {
            return Some(PathBuf::from(path));
        }
    }
    None
}

/// The workspace root for a build started in `start`: the nearest ancestor
/// whose `Cargo.toml` has a `[workspace]` table, else the nearest with any
/// `Cargo.toml`.
#[must_use]
pub fn workspace_root(start: &Path) -> Option<PathBuf> {
    let mut nearest = None;
    for dir in start.ancestors() {
        let Ok(manifest) = fs::read_to_string(dir.join("Cargo.toml")) else { continue };
        if manifest.lines().any(|line| line.trim_start().starts_with("[workspace")) {
            return Some(dir.to_path_buf());
        }
        nearest.get_or_insert_with(|| dir.to_path_buf());
    }
    nearest
}

/// Whether two paths are on one filesystem (so a restore can clone). `None`
/// when it cannot be told.
#[must_use]
pub fn same_volume(a: &Path, b: &Path) -> Option<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let dev = |p: &Path| p.ancestors().find_map(|dir| fs::metadata(dir).ok()).map(|m| m.dev());
        Some(dev(a)? == dev(b)?)
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        None
    }
}

/// Parse a size: bytes, or a number with a `K`/`M`/`G`/`T` suffix (binary
/// multiples; `GiB`, `GB` and `g` all mean the same).
#[must_use]
pub fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let digits = text.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(text.len());
    let (number, suffix) = text.split_at(digits);
    let number: f64 = number.parse().ok()?;
    let shift = match suffix.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 0,
        "k" | "kb" | "kib" => 10,
        "m" | "mb" | "mib" => 20,
        "g" | "gb" | "gib" => 30,
        "t" | "tb" | "tib" => 40,
        _ => return None,
    };
    let bytes = number * f64::from(1u32 << 10).powi(shift / 10);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    (bytes.is_finite() && bytes >= 0.0).then_some(bytes as u64)
}

/// `1.5 GiB`-style size.
#[must_use]
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut unit = 0;
    #[allow(clippy::cast_precision_loss)]
    let mut value = bytes as f64;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn sizes_parse_and_print() {
        assert_eq!(parse_size("1024"), Some(1024));
        assert_eq!(parse_size("100G"), Some(100 << 30));
        assert_eq!(parse_size("100 GiB"), Some(100 << 30));
        assert_eq!(parse_size("1.5g"), Some(3 << 29));
        assert_eq!(parse_size("2T"), Some(2 << 40));
        assert_eq!(parse_size("0"), Some(0));
        for bad in ["", "G", "ten", "5 parsecs", "-1G"] {
            assert_eq!(parse_size(bad), None, "{bad}");
        }
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(3 << 29), "1.5 GiB");
        assert_eq!(human_bytes(DEFAULT_MAX_BYTES), "100.0 GiB");
    }

    #[test]
    fn an_explicit_target_dir_is_respected() {
        assert!(!target_dir_is_explicit(&os(&["build", "--release"]), None));
        assert!(!target_dir_is_explicit(&os(&["build"]), Some(&OsString::new())));
        assert!(target_dir_is_explicit(&os(&["build"]), Some(&OsString::from("/t"))));
        assert!(target_dir_is_explicit(&os(&["build", "--target-dir", "/t"]), None));
        assert!(target_dir_is_explicit(&os(&["build", "--target-dir=/t"]), None));
        // `--target` is the triple, not the directory.
        assert!(!target_dir_is_explicit(&os(&["build", "--target", "x86_64-unknown-linux-gnu"]), None));
    }

    #[test]
    fn manifest_path_in_both_forms() {
        assert_eq!(
            manifest_path_arg(&os(&["test", "--manifest-path", "a/Cargo.toml"])),
            Some(PathBuf::from("a/Cargo.toml"))
        );
        assert_eq!(
            manifest_path_arg(&os(&["test", "--manifest-path=b/Cargo.toml"])),
            Some(PathBuf::from("b/Cargo.toml"))
        );
        assert_eq!(manifest_path_arg(&os(&["test"])), None);
    }

    #[test]
    fn workspace_root_prefers_the_workspace_over_the_member() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ws = dir.path().join("ws");
        let member = ws.join("crates/a/src");
        fs::create_dir_all(&member).expect("mkdir");
        fs::write(ws.join("Cargo.toml"), "[workspace]\nmembers = [\"crates/*\"]\n").expect("write");
        fs::write(ws.join("crates/a/Cargo.toml"), "[package]\nname = \"a\"\n").expect("write");
        assert_eq!(workspace_root(&member).as_deref(), Some(ws.as_path()));
        // A lone package is its own root.
        let lone = dir.path().join("lone");
        fs::create_dir_all(lone.join("src")).expect("mkdir");
        fs::write(lone.join("Cargo.toml"), "[package]\nname = \"lone\"\n").expect("write");
        assert_eq!(workspace_root(&lone.join("src")).as_deref(), Some(lone.as_path()));
    }

    #[test]
    fn prepare_installs_a_wrapper_that_resolves_to_the_binary() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("th-under-test");
        fs::write(&exe, b"#!/bin/sh\n").expect("write");
        let config = Config {
            dir: dir.path().join("store"),
            max_bytes: DEFAULT_MAX_BYTES,
            scripts: true,
        };
        let prepared = prepare(&config, &exe).expect("prepare");
        let get = |name: &str| prepared.env.iter().find(|(k, _)| *k == name).map(|(_, v)| PathBuf::from(v)).expect(name);
        let wrapper = get("RUSTC_WRAPPER");
        assert_eq!(wrapper.file_stem().and_then(|s| s.to_str()), Some(WRAPPER_NAME));
        assert_eq!(fs::read(&wrapper).expect("read through the link"), b"#!/bin/sh\n");
        assert_eq!(fs::read(get(ENV_SHIM)).expect("read"), b"#!/bin/sh\n");
        assert_eq!(get(ENV_SHIM).file_stem().and_then(|s| s.to_str()), Some(SCRIPT_NAME));
        assert_eq!(get(ENV_DIR), config.dir);
        // Idempotent: a second build reuses the same copy.
        let again = prepare(&config, &exe).expect("prepare again");
        assert_eq!(again.env[0].1, prepared.env[0].1);
        assert_eq!(fs::read_dir(config.dir.join("bin")).expect("bin").count(), 1);
        assert_ne!(again.run_log, PathBuf::new());
    }

    #[test]
    fn stats_explain_and_gc_on_an_empty_store() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = Config {
            dir: dir.path().join("store"),
            max_bytes: 1 << 30,
            scripts: false,
        };
        let stats = stats(&config).expect("stats");
        assert!(stats.contains("objects  0") && stats.contains("1.0 GiB limit") && stats.contains("not cached"));
        assert_eq!(explain(&config, None).expect("explain"), "no build has run through `th cargo` yet\n");
        assert!(gc(&config, 0).expect("gc").starts_with("pruned 0 of 0 objects"));
    }

    #[test]
    fn finish_reports_the_build_and_prunes_only_when_due() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("th");
        fs::write(&exe, b"x").expect("write");
        let config = Config {
            dir: dir.path().join("store"),
            max_bytes: DEFAULT_MAX_BYTES,
            scripts: true,
        };
        let prepared = prepare(&config, &exe).expect("prepare");
        assert!(finish(&prepared, &config).is_empty(), "nothing went through the wrapper");
        runlog::append(
            &prepared.run_log,
            &runlog::Event {
                kind: "rustc".into(),
                name: "serde".into(),
                outcome: runlog::Outcome::Hit,
                reason: String::new(),
                ms: 2,
                saved_ms: 4002,
                bound: false,
            },
        );
        assert_eq!(finish(&prepared, &config), ["th cache: 1 restored, 0 compiled, 0 not cacheable · saved ~4.0s"]);
        assert!(gc_if_due(&prepared.store, 0).is_none(), "the stamp from the first finish is fresh");
    }

    #[cfg(unix)]
    #[test]
    fn same_volume_for_siblings_even_when_one_does_not_exist_yet() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(same_volume(&dir.path().join("a"), &dir.path().join("b/c")), Some(true));
    }
}
