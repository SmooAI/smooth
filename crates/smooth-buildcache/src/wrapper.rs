//! `th` as Cargo's `RUSTC_WRAPPER`.
//!
//! Cargo runs `th-rustc <rustc> <args…>` for every compile. A cacheable one is
//! looked up in two stages: a pre-key over everything known before compiling
//! (toolchain, arguments, the content of each `--extern`, environment,
//! `OUT_DIR`), then a manifest under that pre-key listing the source files and
//! `env!` variables an earlier compile reported, re-checked now. A match is
//! restored; otherwise the real compiler runs and its outputs are stored.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Instant, SystemTime};

use anyhow::{bail, Context, Result};

use crate::args::{self, Parsed};
use crate::hash::{file_hash, file_hash_memo, normalized_file_hash, tree_hash, Hasher};
use crate::runlog::{Event, Outcome};
use crate::store::{Entry, ObjectMeta};
use crate::template::{path_bytes, Roots};
use crate::{depinfo, exit_code, toolchain, Ctx, REAL_SUFFIX, SCHEMA};

/// Environment that reaches the compiler and is not reported in dep-info.
/// Variables read through `env!` are tracked per compile by the manifest.
const KEYED_ENV: &[&str] = &[
    "CARGO_CRATE_NAME",
    "CARGO_MANIFEST_DIR",
    "CARGO_MANIFEST_PATH",
    "CARGO_MANIFEST_LINKS",
    "CARGO_PRIMARY_PACKAGE",
    "CARGO_BIN_NAME",
    "CARGO_RUSTC_CURRENT_DIR",
    "RUSTC_BOOTSTRAP",
    "SDKROOT",
    "MACOSX_DEPLOYMENT_TARGET",
    "IPHONEOS_DEPLOYMENT_TARGET",
    "DEVELOPER_DIR",
];

fn is_keyed_env(name: &str) -> bool {
    name.starts_with("CARGO_PKG_") || KEYED_ENV.contains(&name)
}

/// Run as the rustc wrapper: `argv` is `[th-rustc, <rustc>, <args…>]`. Returns
/// the exit code.
#[must_use]
pub fn main(argv: &[OsString]) -> i32 {
    let Some(rustc) = argv.get(1) else {
        eprintln!("th-rustc: expected the compiler path as the first argument (this is Cargo's RUSTC_WRAPPER, not a command)");
        return 2;
    };
    let rest = &argv[2..];
    let Some(ctx) = Ctx::from_env() else {
        return pass_through(rustc, rest);
    };
    // With RUSTC_WORKSPACE_WRAPPER (clippy) the "compiler" is another wrapper.
    if Path::new(rustc).file_stem() != Some(OsStr::new("rustc")) {
        return pass_through(rustc, rest);
    }
    run(&ctx, Path::new(rustc), rest)
}

/// Replace this process with the real command (or, off Unix, run it and wait).
fn pass_through(program: &OsStr, args: &[OsString]) -> i32 {
    let mut cmd = Command::new(program);
    cmd.args(args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = cmd.exec();
        eprintln!("th-rustc: cannot run {}: {err}", Path::new(program).display());
        127
    }
    #[cfg(not(unix))]
    {
        match cmd.status() {
            Ok(status) => exit_code(status),
            Err(err) => {
                eprintln!("th-rustc: cannot run {}: {err}", Path::new(program).display());
                127
            }
        }
    }
}

/// One cacheable compile, with its key.
struct Unit {
    parsed: Parsed,
    roots: Roots,
    cwd: PathBuf,
    pre_key: String,
    label: String,
}

fn run(ctx: &Ctx, rustc: &Path, args: &[OsString]) -> i32 {
    let started = Instant::now();
    let unit = match plan(ctx, rustc, args) {
        Ok(unit) => unit,
        Err(reason) => {
            if let Some(name) = crate_name(args) {
                ctx.log(&event(&name, Outcome::Pass, &reason, started, 0, false));
            }
            return pass_through(rustc.as_os_str(), args);
        }
    };

    let mut reason = match try_hit(ctx, &unit, started) {
        Ok(()) => return 0,
        Err(reason) => reason,
    };
    // Single flight: whoever holds the lock compiles; the rest find its result.
    let lock = ctx.store.lock(&unit.pre_key).ok();
    if lock.is_some() {
        match try_hit(ctx, &unit, started) {
            Ok(()) => return 0,
            Err(again) => reason = again,
        }
    }

    let compile_started = SystemTime::now();
    let (code, stderr) = match compile(rustc, args, &unit) {
        Ok(done) => done,
        Err(err) => {
            eprintln!("th-rustc: cannot run {}: {err:#}", rustc.display());
            return 127;
        }
    };
    if code != 0 {
        ctx.log(&event(&unit.label, Outcome::Miss, "compile failed", started, 0, false));
        return code;
    }
    let cost_ms = elapsed_ms(started);
    let bound = match publish(ctx, &unit, &stderr, cost_ms, compile_started) {
        Ok(bound) => bound,
        Err(err) => {
            reason = format!("{reason}; not stored: {err:#}");
            false
        }
    };
    install_shim(ctx, &unit);
    drop(lock);
    ctx.log(&event(&unit.label, Outcome::Miss, &reason, started, 0, bound));
    0
}

fn event(name: &str, outcome: Outcome, reason: &str, started: Instant, saved_ms: u64, bound: bool) -> Event {
    Event {
        kind: "rustc".into(),
        name: name.into(),
        outcome,
        reason: reason.into(),
        ms: elapsed_ms(started),
        saved_ms,
        bound,
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The `--crate-name` of an invocation we are not caching, for the log. Cargo's
/// own probes (`___`) are not worth a line.
fn crate_name(args: &[OsString]) -> Option<String> {
    let at = args.iter().position(|a| a == "--crate-name")?;
    let name = args.get(at + 1)?.to_str()?;
    (name != "___").then(|| name.to_string())
}

/// Decide whether this invocation is cacheable and compute its pre-key.
fn plan(ctx: &Ctx, rustc: &Path, args: &[OsString]) -> Result<Unit, String> {
    let parsed = args::parse(args)?;
    let root = parsed.target_root().ok_or("unrecognised output directory")?;
    let roots = Roots::new(&root);
    let cwd = std::env::current_dir().map_err(|e| format!("no working directory: {e}"))?;
    let pre_key = pre_key(ctx, rustc, &parsed, &roots, &cwd).map_err(|e| format!("{e:#}"))?;
    let label = if parsed.is_build_script() {
        format!("{} (build.rs)", std::env::var("CARGO_PKG_NAME").unwrap_or_else(|_| parsed.crate_name.clone()))
    } else {
        parsed.crate_name.clone()
    };
    Ok(Unit {
        parsed,
        roots,
        cwd,
        pre_key,
        label,
    })
}

/// Stage one: everything known before the compiler runs.
fn pre_key(ctx: &Ctx, rustc: &Path, parsed: &Parsed, roots: &Roots, cwd: &Path) -> Result<String> {
    let mut h = Hasher::new();
    h.text("schema", SCHEMA);
    h.text("rustc", &toolchain::rustc_identity(&ctx.store, rustc)?);
    h.field("cwd", &roots.to_template(&path_bytes(cwd)));
    for arg in &parsed.keyed {
        h.text("arg", &roots.template_str(arg));
    }
    for ext in &parsed.externs {
        h.text("extern", &ext.spec);
        match &ext.path {
            // By content: whatever produced this file, the compile sees these bytes.
            Some(path) => h.text("is", &file_hash_memo(&cwd.join(path)).with_context(|| format!("extern {}", path.display()))?),
            None => h.text("is", "-"),
        };
    }
    let mut env: Vec<(String, OsString)> = std::env::vars_os()
        .filter_map(|(k, v)| k.into_string().ok().map(|k| (k, v)))
        .filter(|(k, _)| is_keyed_env(k))
        .collect();
    env.sort();
    for (name, value) in env {
        h.text("env", &name).field("=", &roots.to_template(value.as_encoded_bytes()));
    }
    if let Some(out_dir) = std::env::var_os("OUT_DIR") {
        let out_dir = PathBuf::from(out_dir);
        h.field("OUT_DIR", &roots.to_template(&path_bytes(&out_dir)));
        // Not only what `include!` reads (dep-info has that): a `-sys` crate's
        // static library in OUT_DIR is bundled into the rlib without being a
        // source file.
        h.text("out tree", &tree_hash(&out_dir, roots)?);
        // The build script's directives (`rustc-env`, link lines), as Cargo saved them.
        // Beside OUT_DIR: `output` through Cargo 1.9x, `run/stdout` in the newer layout.
        let saved = out_dir
            .parent()
            .and_then(|p| [p.join("output"), p.join("run/stdout")].into_iter().find(|f| f.is_file()));
        if let Some(saved) = saved {
            h.text("script output", &normalized_file_hash(&saved, roots)?);
        }
    }
    if parsed.links() {
        h.text("linker", &ctx.linker_id);
    }
    Ok(h.finish())
}

/// The first manifest entry under `pre_key` whose recorded inputs all still
/// match, or why none does.
///
/// With several entries (a file edited back and forth, a variable toggled) the
/// reason given is the nearest miss: the entry that differed latest in the
/// check, which is the one the user most likely expected to match.
pub(crate) fn lookup(ctx: &Ctx, pre_key: &str, roots: &Roots, cwd: &Path) -> Result<(String, ObjectMeta), String> {
    let manifest = ctx.store.load_manifest(pre_key);
    let mut nearest: Option<Mismatch> = None;
    for entry in &manifest.entries {
        let miss = match entry_mismatch(entry, roots, cwd) {
            None => match ctx.store.meta(&entry.object) {
                Some(meta) => return Ok((entry.object.clone(), meta)),
                None => Mismatch::Pruned,
            },
            Some(miss) => miss,
        };
        if nearest.as_ref().is_none_or(|best| miss.rank() > best.rank()) {
            nearest = Some(miss);
        }
    }
    Err(nearest.map_or_else(|| "new".into(), |miss| miss.to_string()))
}

/// Why a manifest entry does not apply, in the order the checks run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Mismatch {
    /// Its output names another target directory.
    Root,
    /// An `env!` / `rerun-if-env-changed` variable differs.
    Env(String),
    /// An input file differs.
    Input(String),
    /// Everything matches but the object is gone from the store.
    Pruned,
}

impl Mismatch {
    const fn rank(&self) -> u8 {
        match self {
            Self::Root => 0,
            Self::Env(_) => 1,
            Self::Input(_) => 2,
            Self::Pruned => 3,
        }
    }
}

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Root => f.write_str("output is bound to another target dir"),
            Self::Env(name) => write!(f, "env: {name}"),
            Self::Input(path) => write!(f, "changed: {path}"),
            Self::Pruned => f.write_str("pruned from the store"),
        }
    }
}

/// What, if anything, differs between now and what `entry` recorded reading.
pub(crate) fn entry_mismatch(entry: &Entry, roots: &Roots, cwd: &Path) -> Option<Mismatch> {
    if let Some(bound) = &entry.root {
        if Path::new(bound) != roots.primary() {
            return Some(Mismatch::Root);
        }
    }
    for (name, recorded) in &entry.env {
        let now = std::env::var_os(name).map(|v| String::from_utf8_lossy(&roots.to_template(v.as_encoded_bytes())).into_owned());
        if &now != recorded {
            return Some(Mismatch::Env(name.clone()));
        }
    }
    for (path, recorded) in &entry.inputs {
        let real = cwd.join(roots.expand_str(path));
        if &input_hash(&real, roots) != recorded {
            return Some(Mismatch::Input(path.clone()));
        }
    }
    None
}

/// The hash an input is recorded and checked by. `-` = not a readable file.
pub(crate) fn input_hash(path: &Path, roots: &Roots) -> String {
    let hashed = if path.is_dir() {
        tree_hash(path, roots)
    } else if path.starts_with(roots.primary()) {
        // Generated into the target directory: may spell the directory out.
        normalized_file_hash(path, roots)
    } else {
        file_hash(path)
    };
    hashed.unwrap_or_else(|_| "-".into())
}

fn try_hit(ctx: &Ctx, unit: &Unit, started: Instant) -> Result<(), String> {
    let (key, meta) = lookup(ctx, &unit.pre_key, &unit.roots, &unit.cwd)?;
    ctx.store
        .restore(&key, &meta, &unit.parsed.out_dir, &unit.roots)
        .map_err(|err| format!("restore failed: {err:#}"))?;
    install_shim(ctx, unit);
    // Cargo reads the compiler's JSON (artifact notifications included) from here.
    let _ = std::io::stderr().write_all(&ctx.store.stream(&key, "stderr", &unit.roots));
    ctx.log(&event(&unit.label, Outcome::Hit, "", started, meta.cost_ms, false));
    Ok(())
}

/// Run the real compiler, passing its stderr through as it arrives (Cargo's
/// pipelining starts dependents on the `.rmeta` notification) and keeping a copy.
fn compile(rustc: &Path, args: &[OsString], unit: &Unit) -> Result<(i32, Vec<u8>)> {
    let stem = unit.parsed.stem();
    let _ = fs::remove_file(unit.parsed.out_dir.join(format!("{stem}{REAL_SUFFIX}")));
    let mut cmd = Command::new(rustc);
    cmd.args(args);
    if let Some(out_dir) = std::env::var_os("OUT_DIR") {
        // Generated sources are named by a path under the target directory;
        // remapped, that path no longer reaches metadata or debug info.
        let mut remap = OsString::from("--remap-path-prefix=");
        remap.push(&out_dir);
        remap.push(format!("=/th-out/{stem}"));
        cmd.arg(remap);
    }
    let mut child = cmd.stderr(Stdio::piped()).spawn()?;
    let mut captured = Vec::new();
    if let Some(mut pipe) = child.stderr.take() {
        let mut buf = [0u8; 16 * 1024];
        loop {
            let n = pipe.read(&mut buf)?;
            if n == 0 {
                break;
            }
            let _ = std::io::stderr().write_all(&buf[..n]);
            captured.extend_from_slice(&buf[..n]);
        }
    }
    Ok((exit_code(child.wait()?), captured))
}

/// Store this compile's outputs and record what it read. Returns whether the
/// entry is bound to this target directory.
fn publish(ctx: &Ctx, unit: &Unit, stderr: &[u8], cost_ms: u64, compile_started: SystemTime) -> Result<bool> {
    let parsed = &unit.parsed;
    let dep_info = fs::read_to_string(parsed.out_dir.join(format!("{}.d", parsed.stem()))).context("no dep-info")?;
    let deps = depinfo::parse(&dep_info);
    if deps.files.is_empty() {
        bail!("empty dep-info");
    }

    let mut inputs = Vec::with_capacity(deps.files.len());
    for file in &deps.files {
        let real = unit.cwd.join(file);
        // Edited while the compiler ran: we cannot say which version it read.
        if fs::metadata(&real).and_then(|m| m.modified()).is_ok_and(|m| m > compile_started) && !real.starts_with(unit.roots.primary()) {
            bail!("{file} changed during the compile");
        }
        inputs.push((unit.roots.template_str(file), input_hash(&real, &unit.roots)));
    }
    let env: Vec<(String, Option<String>)> = deps
        .env
        .iter()
        .map(|(name, value)| (name.clone(), value.as_deref().map(|v| unit.roots.template_str(v))))
        .collect();

    let mut stage = ctx.store.stage("rustc", &unit.label)?;
    let mut leaked = false;
    let mut names: Vec<String> = fs::read_dir(&parsed.out_dir)?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| parsed.owns(n) && !n.ends_with(REAL_SUFFIX))
        .collect();
    names.sort();
    for name in &names {
        let path = parsed.out_dir.join(name);
        if path.is_dir() {
            bail!("directory output {name}");
        }
        leaked |= stage.add_file(&path, name, &unit.roots, true)?.leaked;
    }
    if stage.meta.files.is_empty() {
        bail!("no outputs");
    }
    stage.add_stream("stderr", stderr, &unit.roots)?;
    stage.meta.cost_ms = cost_ms;

    // A proc-macro library names its own path (the dylib install name), but
    // nothing downstream reads that: the compiler loads it by the path it is
    // given, and what dependents get from it is the expansion. Binding it would
    // give every target directory different bytes, and so miss every crate
    // that uses a derive.
    let leaked = leaked && !parsed.is_proc_macro();
    let root = leaked.then(|| unit.roots.primary().to_string_lossy().into_owned());
    let mut h = Hasher::new();
    h.text("pre", &unit.pre_key).text("root", root.as_deref().unwrap_or(""));
    for (path, hash) in &inputs {
        h.text("input", path).text("hash", hash);
    }
    for (name, value) in &env {
        h.text("env", name).text("=", value.as_deref().unwrap_or("\0unset"));
    }
    let object = h.finish();
    ctx.store.publish(&object, stage)?;
    ctx.store.record(&unit.pre_key, Entry { inputs, env, root, object })?;
    Ok(leaked)
}

/// Whether `path` is source Cargo treats as immutable: an unpacked registry
/// crate or a git checkout under `CARGO_HOME`.
pub(crate) fn is_immutable_source(path: &Path, cargo_home: &Path) -> bool {
    path.starts_with(cargo_home.join("registry").join("src")) || path.starts_with(cargo_home.join("git").join("checkouts"))
}

fn cargo_home() -> Option<PathBuf> {
    std::env::var_os("CARGO_HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cargo")))
}

/// Leave a stand-in where a registry package's build script was just built,
/// keeping the real one beside it, so the script's *run* goes through the cache
/// too (see [`crate::script`]). Failure leaves the real script in place.
fn install_shim(ctx: &Ctx, unit: &Unit) {
    if !ctx.scripts || !unit.parsed.is_build_script() {
        return;
    }
    let Some(home) = cargo_home() else { return };
    if !is_immutable_source(&unit.cwd.join(&unit.parsed.input), &home) {
        return;
    }
    let script = unit.parsed.out_dir.join(unit.parsed.stem());
    let real = unit.parsed.out_dir.join(format!("{}{REAL_SUFFIX}", unit.parsed.stem()));
    if fs::rename(&script, &real).is_err() {
        return;
    }
    if write_stand_in(&script).is_err() {
        let _ = fs::remove_file(&script);
        let _ = fs::rename(&real, &script);
    }
}

#[cfg(unix)]
fn write_stand_in(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, crate::script::STAND_IN)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

/// The stand-in is a shell script: build-script run caching is Unix only.
#[cfg(not(unix))]
fn write_stand_in(_path: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "no build-script stand-in on this platform",
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    #[test]
    fn keyed_environment_is_the_package_identity_and_platform_knobs() {
        for name in [
            "CARGO_PKG_VERSION",
            "CARGO_PKG_NAME",
            "CARGO_MANIFEST_DIR",
            "CARGO_PRIMARY_PACKAGE",
            "SDKROOT",
            "RUSTC_BOOTSTRAP",
        ] {
            assert!(is_keyed_env(name), "{name}");
        }
        // Volatile or irrelevant to the output: must not split the cache.
        for name in [
            "CARGO_MAKEFLAGS",
            "CARGO_TARGET_DIR",
            "CARGO_HOME",
            "RUST_MIN_STACK",
            "PATH",
            "TERM",
            "OUT_DIR",
            "RUSTC_WRAPPER",
        ] {
            assert!(!is_keyed_env(name), "{name}");
        }
    }

    #[test]
    fn immutable_sources_are_registry_and_git_only() {
        let home = Path::new("/home/u/.cargo");
        assert!(is_immutable_source(Path::new("/home/u/.cargo/registry/src/idx/libc-0.2.1/build.rs"), home));
        assert!(is_immutable_source(Path::new("/home/u/.cargo/git/checkouts/x-1/abc/build.rs"), home));
        assert!(!is_immutable_source(Path::new("/home/u/.cargo/registry/cache/idx/libc.crate"), home));
        assert!(!is_immutable_source(Path::new("/work/repo/crates/x/build.rs"), home));
    }

    #[test]
    fn probes_are_not_logged_but_real_crates_are() {
        let os = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(crate_name(&os(&["-", "--crate-name", "___", "--print=file-names"])), None);
        assert_eq!(crate_name(&os(&["--crate-name", "smooth_cli", "src/main.rs"])).as_deref(), Some("smooth_cli"));
        assert_eq!(crate_name(&os(&["-vV"])), None);
    }

    #[test]
    fn an_entry_applies_until_an_input_or_its_root_changes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("target");
        let roots = Roots::new(&root);
        let src = dir.path().join("lib.rs");
        fs::write(&src, "fn a() {}").expect("write");
        let entry = Entry {
            inputs: vec![("lib.rs".into(), input_hash(&src, &roots)), ("gone.rs".into(), "-".into())],
            env: vec![("TH_BUILDCACHE_TEST_SURELY_UNSET".into(), None)],
            root: None,
            object: "o".into(),
        };
        assert_eq!(entry_mismatch(&entry, &roots, dir.path()), None);

        fs::write(&src, "fn b() {}").expect("edit");
        assert_eq!(entry_mismatch(&entry, &roots, dir.path()), Some(Mismatch::Input("lib.rs".into())));
        fs::write(&src, "fn a() {}").expect("revert");
        assert_eq!(entry_mismatch(&entry, &roots, dir.path()), None);

        fs::write(dir.path().join("gone.rs"), "").expect("create");
        assert_eq!(entry_mismatch(&entry, &roots, dir.path()), Some(Mismatch::Input("gone.rs".into())));
        fs::remove_file(dir.path().join("gone.rs")).expect("remove");

        let env_set = Entry {
            env: vec![("TH_BUILDCACHE_TEST_SURELY_UNSET".into(), Some("x".into()))],
            ..entry.clone()
        };
        assert_eq!(
            entry_mismatch(&env_set, &roots, dir.path()),
            Some(Mismatch::Env("TH_BUILDCACHE_TEST_SURELY_UNSET".into()))
        );

        let bound_here = Entry {
            root: Some(root.to_string_lossy().into_owned()),
            ..entry
        };
        assert_eq!(entry_mismatch(&bound_here, &roots, dir.path()), None);
        let elsewhere = Roots::new(&dir.path().join("other/target"));
        assert_eq!(entry_mismatch(&bound_here, &elsewhere, dir.path()), Some(Mismatch::Root));
    }

    #[test]
    fn generated_inputs_match_across_target_dirs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let make = |name: &str| {
            let root = dir.path().join(name).join("target");
            let out = root.join("debug/build/x-1/out");
            fs::create_dir_all(&out).expect("mkdir");
            fs::write(out.join("gen.rs"), format!("// generated in {}\n", out.display())).expect("write");
            Roots::new(&root)
        };
        let a = make("a");
        let b = make("b");
        let path = format!("{}/debug/build/x-1/out/gen.rs", crate::template::ROOT_TOKEN);
        let entry = Entry {
            inputs: vec![(path.clone(), input_hash(Path::new(&a.expand_str(&path)), &a))],
            env: vec![],
            root: None,
            object: "o".into(),
        };
        assert_eq!(entry_mismatch(&entry, &b, dir.path()), None);
    }

    #[test]
    fn lookup_reports_the_nearest_miss_and_finds_any_matching_entry() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ctx = Ctx {
            store: crate::store::Store::open(&dir.path().join("store")).expect("store"),
            run_log: None,
            linker_id: String::new(),
            scripts: false,
        };
        let roots = Roots::new(&dir.path().join("target"));
        let src = dir.path().join("lib.rs");
        fs::write(&src, "one").expect("write");
        assert_eq!(lookup(&ctx, "k", &roots, dir.path()).expect_err("empty"), "new");

        let stage = ctx.store.stage("rustc", "x").expect("stage");
        stage.add_stream("stderr", b"", &roots).expect("stream");
        ctx.store.publish("obj-one", stage).expect("publish");
        let entry = |object: &str, env: Option<&str>| Entry {
            inputs: vec![("lib.rs".into(), input_hash(&src, &roots))],
            env: vec![("TH_BUILDCACHE_TEST_SURELY_UNSET".into(), env.map(str::to_string))],
            root: None,
            object: object.into(),
        };
        ctx.store.record("k", entry("obj-one", None)).expect("record");
        // Newer, and differing on a variable: checked first.
        ctx.store.record("k", entry("obj-flagged", Some("on"))).expect("record");
        assert_eq!(lookup(&ctx, "k", &roots, dir.path()).expect("the older entry matches").0, "obj-one");

        fs::write(&src, "two").expect("edit");
        assert_eq!(
            lookup(&ctx, "k", &roots, dir.path()).expect_err("edited"),
            "changed: lib.rs",
            "not the newer entry's `env:`"
        );

        // Matching, but its object was never stored (or was pruned).
        ctx.store.record("k", entry("obj-gone", None)).expect("record");
        assert_eq!(lookup(&ctx, "k", &roots, dir.path()).expect_err("pruned"), "pruned from the store");
        assert_eq!(Mismatch::Root.to_string(), "output is bound to another target dir");
    }
}
