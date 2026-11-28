//! `th cargo` end to end: the real binary as Cargo's rustc wrapper and as a
//! build script's stand-in, on a fixture project checked out at two paths.
//!
//! The fixture's dependencies (`dep`, with a build script, and `mac`, a proc
//! macro) live under a private `CARGO_HOME/git/checkouts`, as a git dependency
//! does: one path shared by every checkout. Cargo treats everything under
//! `CARGO_HOME` as immutable and never re-checks it, so a test that edits a
//! dependency then builds in a fresh checkout, where Cargo has nothing cached
//! and the decision is the store's alone. The application is copied to two
//! directories. Nothing touches the network or the machine's real store.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]
#![allow(clippy::many_single_char_names, reason = "checkouts a, b, c of fixture f")]
#![allow(clippy::literal_string_with_formatting_args, reason = "the fixture is Rust source containing format strings")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use smooth_buildcache::runlog::{self, Event, Outcome};

/// A private copy of the `th` under test (see `ci_queue.rs` for why).
fn th_bin() -> &'static Path {
    static BIN: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BIN.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("th-cargo-cache-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let to = dir.join("th");
        let _ = fs::remove_file(&to);
        if fs::hard_link(env!("CARGO_BIN_EXE_th"), &to).is_err() {
            fs::copy(env!("CARGO_BIN_EXE_th"), &to).unwrap();
        }
        to
    })
}

struct Fixture {
    tmp: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let f = Self { tmp };
        let dep = f.sources().join("dep-1.0.0");
        write(
            &dep.join("Cargo.toml"),
            "[package]\nname = \"dep\"\nversion = \"1.0.0\"\nedition = \"2021\"\nbuild = \"build.rs\"\n",
        );
        // Counts its own runs in a file beside CARGO_HOME, and generates source
        // into OUT_DIR the way a `-sys` or codegen crate does.
        write(
            &dep.join("build.rs"),
            r#"use std::io::Write;
fn main() {
    let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let runs = manifest.ancestors().nth(6).unwrap().join("script-runs.log");
    writeln!(std::fs::OpenOptions::new().create(true).append(true).open(runs).unwrap(), "ran").unwrap();
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let flag = std::env::var("FIXTURE_FLAG").unwrap_or_else(|_| "unset".into());
    let knob = std::fs::read_to_string(manifest.join("knob.txt")).unwrap();
    std::fs::write(out.join("gen.rs"), format!("pub const FLAG: &str = {flag:?};\npub const KNOB: &str = {:?};\n", knob.trim())).unwrap();
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=knob.txt");
    println!("cargo:rerun-if-env-changed=FIXTURE_FLAG");
    println!("cargo:rustc-cfg=from_script");
    println!("cargo:warning=generated into {}", out.display());
}
"#,
        );
        write(&dep.join("knob.txt"), "one\n");
        write(
            &dep.join("src/lib.rs"),
            "include!(concat!(env!(\"OUT_DIR\"), \"/gen.rs\"));\n#[cfg(from_script)]\npub fn greeting() -> String { format!(\"hello {FLAG} {KNOB}\") }\n",
        );
        let mac = f.sources().join("mac-1.0.0");
        write(
            &mac.join("Cargo.toml"),
            "[package]\nname = \"mac\"\nversion = \"1.0.0\"\nedition = \"2021\"\n[lib]\nproc-macro = true\n",
        );
        write(
            &mac.join("src/lib.rs"),
            "use proc_macro::TokenStream;\n#[proc_macro]\npub fn answer(_: TokenStream) -> TokenStream { \"42\".parse().unwrap() }\n",
        );
        f
    }

    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    fn sources(&self) -> PathBuf {
        self.path("cargo-home/git/checkouts/fixture-0000/abc1234")
    }

    fn store(&self) -> PathBuf {
        self.path("store")
    }

    /// Check the application out at `name`.
    fn checkout(&self, name: &str) -> PathBuf {
        let app = self.path(name);
        let sources = self.sources();
        write(
            &app.join("Cargo.toml"),
            &format!(
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n[dependencies]\ndep = {{ path = \"{}\" }}\nmac = {{ path = \"{}\" }}\n",
                sources.join("dep-1.0.0").display(),
                sources.join("mac-1.0.0").display()
            ),
        );
        write(
            &app.join("src/main.rs"),
            "fn main() { println!(\"{} {}\", dep::greeting(), mac::answer!()); }\n",
        );
        app
    }

    fn command(&self, program: &Path, app: &Path) -> Command {
        let mut cmd = Command::new(program);
        cmd.current_dir(app)
            .env("CARGO_HOME", self.path("cargo-home"))
            .env("SMOOTH_HOME", self.path("smooth-home"))
            .env("SMOOTH_BUILDCACHE_DIR", self.store())
            .env("CI_QUEUE", "off")
            // The stand-ins are path dependencies, which Cargo would
            // otherwise build incrementally (and so not cacheably).
            .env("CARGO_INCREMENTAL", "0")
            .env("CARGO_TERM_COLOR", "never")
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTC_WRAPPER")
            .env_remove("RUSTFLAGS")
            .env_remove("FIXTURE_FLAG");
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("TH_BUILDCACHE_") {
                cmd.env_remove(name);
            }
        }
        cmd
    }

    /// `th cargo build` in `app`; panics with Cargo's output if it fails.
    fn build(&self, app: &Path, env: &[(&str, &str)]) -> Vec<Event> {
        let before = self.run_logs();
        let mut cmd = self.command(th_bin(), app);
        cmd.args(["cargo", "build"]).envs(env.iter().copied());
        ok(&cmd.output().unwrap());
        let mut new: Vec<PathBuf> = self.run_logs().into_iter().filter(|log| !before.contains(log)).collect();
        // A build in which Cargo ran no compiler writes no log.
        assert!(new.len() <= 1, "at most one run log per build");
        new.pop().map(|log| runlog::read(&log)).unwrap_or_default()
    }

    fn run_logs(&self) -> Vec<PathBuf> {
        fs::read_dir(self.store().join("runs"))
            .map(|d| d.filter_map(Result::ok).map(|e| e.path()).collect())
            .unwrap_or_default()
    }

    fn script_runs(&self) -> usize {
        fs::read_to_string(self.path("script-runs.log")).map_or(0, |t| t.lines().count())
    }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn ok(out: &Output) {
    assert!(
        out.status.success(),
        "command failed ({})\n--- stdout\n{}\n--- stderr\n{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Where Cargo kept a build script's stdout: `build/<pkg>-<hash>/output`
/// through 1.9x, `build/<pkg>/<hash>/run/stdout` in the newer layout.
fn saved_script_output(build: &Path) -> Option<PathBuf> {
    let dirs = |dir: &Path| {
        fs::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .collect::<Vec<_>>()
    };
    let packages = dirs(build);
    packages
        .iter()
        .map(|p| p.join("output"))
        .chain(packages.iter().flat_map(|p| dirs(p)).map(|unit| unit.join("run/stdout")))
        .find(|p| p.is_file())
}

fn run_app(app: &Path) -> String {
    let out = Command::new(app.join("target/debug/app")).output().unwrap();
    ok(&out);
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn outcome(events: &[Event], kind: &str, name: &str) -> Outcome {
    let found: Vec<&Event> = events.iter().filter(|e| e.kind == kind && e.name == name).collect();
    assert_eq!(found.len(), 1, "exactly one {kind} event for {name} in {events:#?}");
    found[0].outcome
}

fn reason<'a>(events: &'a [Event], kind: &str, name: &str) -> &'a str {
    events.iter().find(|e| e.kind == kind && e.name == name).map_or("", |e| e.reason.as_str())
}

#[test]
fn a_second_checkout_restores_everything_and_runs_no_build_script() {
    let f = Fixture::new();
    let a = f.checkout("a");
    let b = f.checkout("b");

    let cold = f.build(&a, &[]);
    for (kind, name) in [("rustc", "dep"), ("rustc", "mac"), ("rustc", "dep (build.rs)"), ("script", "dep")] {
        assert_eq!(outcome(&cold, kind, name), Outcome::Miss, "{kind} {name}");
    }
    assert_eq!(f.script_runs(), 1);
    assert_eq!(run_app(&a), "hello unset one 42");
    assert!(a.join("target/debug/app").is_file(), "built into the checkout's own target/");

    let warm = f.build(&b, &[]);
    for (kind, name) in [("rustc", "dep"), ("rustc", "mac"), ("rustc", "dep (build.rs)"), ("script", "dep")] {
        assert_eq!(outcome(&warm, kind, name), Outcome::Hit, "{kind} {name}: {}", reason(&warm, kind, name));
    }
    assert!(warm.iter().all(|e| !e.bound), "nothing here is tied to one target dir: {warm:#?}");
    assert_eq!(f.script_runs(), 1, "the build script did not run again");
    assert_eq!(run_app(&b), "hello unset one 42");

    // What the script printed was replayed for the new target directory.
    let saved = saved_script_output(&b.join("target/debug/build")).expect("saved script output");
    let output = fs::read_to_string(saved).unwrap();
    let b_target = b.join("target").canonicalize().unwrap();
    assert!(output.contains("cargo:rustc-cfg=from_script"));
    assert!(
        output.contains(&*b_target.to_string_lossy()) || output.contains(&*b.join("target").to_string_lossy()),
        "{output}"
    );
    assert!(!output.contains(&*a.to_string_lossy()), "no trace of the first checkout: {output}");

    // Cargo agrees the restored build is fresh.
    let again = f.build(&b, &[]);
    assert!(again.is_empty(), "a no-op build compiles nothing: {again:#?}");
}

#[test]
fn an_edit_invalidates_exactly_what_depends_on_it() {
    let f = Fixture::new();
    f.build(&f.checkout("a"), &[]);

    let lib = f.sources().join("dep-1.0.0/src/lib.rs");
    let edited = fs::read_to_string(&lib).unwrap().replace("hello", "howdy");
    fs::write(&lib, edited).unwrap();
    let b = f.checkout("b");
    let after = f.build(&b, &[]);
    assert_eq!(outcome(&after, "rustc", "dep"), Outcome::Miss);
    let why = reason(&after, "rustc", "dep");
    assert!(why.starts_with("changed: ") && why.ends_with("dep-1.0.0/src/lib.rs"), "{why}");
    assert_eq!(outcome(&after, "rustc", "mac"), Outcome::Hit, "the proc macro did not change");
    assert_eq!(
        outcome(&after, "script", "dep"),
        Outcome::Hit,
        "editing a source file is not a reason to run the script"
    );
    assert_eq!(f.script_runs(), 1);
    assert_eq!(run_app(&b), "howdy unset one 42");

    // A third checkout gets the edited crate from the store.
    let c = f.checkout("c");
    let other = f.build(&c, &[]);
    assert_eq!(outcome(&other, "rustc", "dep"), Outcome::Hit);
    assert_eq!(run_app(&c), "howdy unset one 42");

    // Reverting brings the first object back: both versions are kept.
    fs::write(&lib, fs::read_to_string(&lib).unwrap().replace("howdy", "hello")).unwrap();
    let d = f.checkout("d");
    assert_eq!(outcome(&f.build(&d, &[]), "rustc", "dep"), Outcome::Hit);
    assert_eq!(run_app(&d), "hello unset one 42");
}

#[test]
fn a_build_script_reruns_when_what_it_declared_changes() {
    let f = Fixture::new();
    let a = f.checkout("a");
    let b = f.checkout("b");
    f.build(&a, &[]);
    assert_eq!(f.script_runs(), 1);

    // rerun-if-env-changed
    let flagged = f.build(&b, &[("FIXTURE_FLAG", "on")]);
    assert_eq!(outcome(&flagged, "script", "dep"), Outcome::Miss);
    assert_eq!(reason(&flagged, "script", "dep"), "env: FIXTURE_FLAG");
    assert_eq!(f.script_runs(), 2);
    assert_eq!(run_app(&b), "hello on one 42");
    // …and its different OUT_DIR reaches the crate that includes it.
    assert_eq!(outcome(&flagged, "rustc", "dep"), Outcome::Miss);

    // Both variants are now stored: going back costs no run.
    let c = f.checkout("c");
    let back = f.build(&c, &[]);
    assert_eq!(outcome(&back, "script", "dep"), Outcome::Hit, "{}", reason(&back, "script", "dep"));
    assert_eq!(outcome(&back, "rustc", "dep"), Outcome::Hit);
    assert_eq!(f.script_runs(), 2);
    assert_eq!(run_app(&c), "hello unset one 42");

    // rerun-if-changed
    fs::write(f.sources().join("dep-1.0.0/knob.txt"), "two\n").unwrap();
    let d = f.checkout("d");
    let turned = f.build(&d, &[]);
    assert_eq!(outcome(&turned, "script", "dep"), Outcome::Miss);
    assert_eq!(reason(&turned, "script", "dep"), "changed: knob.txt");
    assert_eq!(f.script_runs(), 3);
    assert_eq!(run_app(&d), "hello unset two 42");
}

#[test]
fn two_cold_builds_at_once_compile_each_unit_once() {
    let f = Fixture::new();
    let a = f.checkout("a");
    let b = f.checkout("b");
    let spawn = |app: &Path| {
        let mut cmd = f.command(th_bin(), app);
        cmd.args(["cargo", "build"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        cmd.spawn().unwrap()
    };
    let (one, two) = (spawn(&a), spawn(&b));
    ok(&one.wait_with_output().unwrap());
    ok(&two.wait_with_output().unwrap());

    let events: Vec<Event> = f.run_logs().iter().flat_map(|log| runlog::read(log)).collect();
    for (kind, name) in [("rustc", "dep"), ("rustc", "mac"), ("rustc", "dep (build.rs)"), ("script", "dep")] {
        let of = |outcome: Outcome| events.iter().filter(|e| e.kind == kind && e.name == name && e.outcome == outcome).count();
        assert_eq!(
            (of(Outcome::Miss), of(Outcome::Hit)),
            (1, 1),
            "{kind} {name}: one build compiled it, the other waited and restored: {events:#?}"
        );
    }
    assert_eq!(f.script_runs(), 1);
    assert_eq!(run_app(&a), run_app(&b));
}

#[test]
fn the_result_matches_plain_cargo_and_plain_cargo_still_works_afterwards() {
    let f = Fixture::new();
    let a = f.checkout("a");
    let b = f.checkout("b");
    let plain = f.checkout("plain");
    f.build(&a, &[]);
    f.build(&b, &[]);

    let cargo = |app: &Path, env: &[(&str, &str)]| {
        let mut cmd = f.command(Path::new("cargo"), app);
        cmd.arg("build").envs(env.iter().copied()).env("CARGO_TARGET_DIR", app.join("target"));
        ok(&cmd.output().unwrap());
    };
    cargo(&plain, &[]);
    assert_eq!(run_app(&b), run_app(&plain), "a restored build behaves like a compiled one");

    // Without `th`, in a target directory `th cargo` populated: the stand-in
    // left where the build script was must simply run the real script.
    let runs = f.script_runs();
    cargo(&b, &[("FIXTURE_FLAG", "plain")]);
    assert_eq!(f.script_runs(), runs + 1);
    assert_eq!(run_app(&b), "hello plain one 42");
}

#[test]
fn cache_subcommands_report_on_the_store() {
    let f = Fixture::new();
    let a = f.checkout("a");
    f.build(&a, &[]);
    let th = |args: &[&str]| {
        let out = f.command(th_bin(), &a).args(args).output().unwrap();
        ok(&out);
        String::from_utf8(out.stdout).unwrap()
    };
    let stats = th(&["cargo", "cache", "stats"]);
    assert!(stats.contains(&*f.store().to_string_lossy()) && stats.contains("objects  4"), "{stats}");
    let explain = th(&["cargo", "cache", "explain", "dep"]);
    assert!(explain.lines().count() == 3 && explain.lines().all(|l| l.starts_with("miss")), "{explain}");
    assert!(!explain.contains("mac"));
    let gc = th(&["cargo", "cache", "gc", "--max-size", "0"]);
    assert!(
        gc.starts_with("pruned 0 of 4 objects"),
        "just-written objects are inside the grace period: {gc}"
    );
}
