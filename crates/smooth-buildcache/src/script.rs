//! Build-script runs through the cache.
//!
//! The rustc wrapper leaves a small shell stand-in ([`STAND_IN`]) where a
//! registry package's build script was built and keeps the real binary beside
//! it (`<name>.th-real`). Cargo runs what it thinks is the script. Inside a
//! `th cargo` build the stand-in hands the run to `th-build-script <real>`,
//! which keys it on the real binary and the environment Cargo gives build
//! scripts, and on a hit restores `OUT_DIR` and replays the script's output
//! instead of running it. Anywhere else the stand-in just runs the real script.
//!
//! A cached run is reused only while every `rerun-if-changed` path and
//! `rerun-if-env-changed` variable the script declared is unchanged, the same
//! evidence Cargo uses. A script that reads something it did not declare can
//! be stale here exactly as it can be with Cargo.

use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{Context, Result};

use crate::args::root_above_profile;
use crate::hash::{file_hash_memo, Hasher};
use crate::runlog::{Event, Outcome};
use crate::store::Entry;
use crate::template::{path_bytes, Roots};
use crate::wrapper::{input_hash, lookup};
use crate::{exit_code, toolchain, Ctx, REAL_SUFFIX, SCHEMA};

/// Exact names of environment a build script's result may depend on.
const KEYED_ENV: &[&str] = &[
    "TARGET",
    "HOST",
    "PROFILE",
    "OPT_LEVEL",
    "DEBUG",
    "RUSTC",
    "RUSTDOC",
    "RUSTC_LINKER",
    "RUSTFLAGS",
    "SDKROOT",
    "MACOSX_DEPLOYMENT_TARGET",
    "IPHONEOS_DEPLOYMENT_TARGET",
    "DEVELOPER_DIR",
    "PKG_CONFIG_PATH",
    "PKG_CONFIG_SYSROOT_DIR",
    "CC",
    "CXX",
    "AR",
    "CFLAGS",
    "CXXFLAGS",
    "LDFLAGS",
];
/// Prefixes of the same (`CC_aarch64_apple_darwin`, `DEP_Z_INCLUDE`, …).
const KEYED_PREFIXES: &[&str] = &["CARGO_", "DEP_", "CC_", "CXX_", "AR_", "CFLAGS_", "CXXFLAGS_"];
/// `CARGO_*` that vary per build without changing what a script produces, or
/// that hold credentials.
const UNKEYED: &[&str] = &[
    "CARGO_MAKEFLAGS",
    "CARGO_TARGET_DIR",
    "CARGO_BUILD_TARGET_DIR",
    "CARGO_INCREMENTAL",
    "CARGO_BUILD_JOBS",
];
const UNKEYED_PREFIXES: &[&str] = &[
    "CARGO_TERM_",
    "CARGO_HTTP_",
    "CARGO_NET_",
    "CARGO_REGISTRIES_",
    "CARGO_REGISTRY_",
    "CARGO_ALIAS_",
];

fn is_keyed_env(name: &str) -> bool {
    if UNKEYED.contains(&name) || UNKEYED_PREFIXES.iter().any(|p| name.starts_with(p)) {
        return false;
    }
    KEYED_ENV.contains(&name) || KEYED_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// What is left in place of a build script. It depends on nothing but
/// `/bin/sh`: not on a particular `th`, and not on the store still existing.
pub const STAND_IN: &str = r#"#!/bin/sh
# th cargo build-script stand-in (ADR-013). The real script is beside this file.
real="$0.th-real"
if [ ! -f "$real" ]; then
    for candidate in "${0%/*}"/*.th-real; do real="$candidate"; done
fi
if [ -n "${TH_BUILDCACHE_DIR:-}" ] && [ -x "${TH_BUILDCACHE_SHIM:-}" ]; then
    exec "$TH_BUILDCACHE_SHIM" "$real" "$@"
fi
exec "$real" "$@"
"#;

/// Run a build script through the cache: `argv` is
/// `[th-build-script, <real script>, <args…>]`. Returns the exit code.
#[must_use]
pub fn main(argv: &[OsString]) -> i32 {
    let Some(real) = argv.get(1).map(PathBuf::from).filter(|p| p.is_file()) else {
        eprintln!("th-build-script: expected the real build script as the first argument (the `*{REAL_SUFFIX}` file beside a stand-in); `cargo clean -p <package>` rebuilds a broken one");
        return 101;
    };
    let rest = argv.get(2..).unwrap_or_default();
    let started = Instant::now();
    let Some(run) = Ctx::from_env().filter(|ctx| ctx.scripts).and_then(|ctx| Run::plan(ctx, &real)) else {
        return exec_real(&real, rest);
    };
    run.go(&real, rest, started)
}

fn exec_real(real: &Path, args: &[OsString]) -> i32 {
    let mut cmd = Command::new(real);
    cmd.args(args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = cmd.exec();
        eprintln!("th: cannot run build script {}: {err}", real.display());
        101
    }
    #[cfg(not(unix))]
    {
        cmd.status().map_or(101, exit_code)
    }
}

struct Run {
    ctx: Ctx,
    roots: Roots,
    out_dir: PathBuf,
    cwd: PathBuf,
    key: String,
    label: String,
}

impl Run {
    /// `None` when this run cannot be keyed (no `OUT_DIR`, odd layout…): the
    /// real script then just runs.
    fn plan(ctx: Ctx, real: &Path) -> Option<Self> {
        let out_dir = PathBuf::from(std::env::var_os("OUT_DIR")?);
        // OUT_DIR is <target>[/<triple>]/<profile>/build/<pkg>-<hash>/out.
        let profile = out_dir.parent()?.parent()?.parent()?;
        let target = std::env::var("TARGET").ok();
        let roots = Roots::new(&root_above_profile(profile, target.as_deref())?);
        let cwd = std::env::current_dir().ok()?;

        let mut h = Hasher::new();
        h.text("schema", SCHEMA).text("kind", "script");
        h.text("script", &file_hash_memo(real).ok()?);
        h.field("cwd", &roots.to_template(&path_bytes(&cwd)));
        h.text("linker", &ctx.linker_id);
        // Scripts probe the compiler (version checks, cfg detection).
        let rustc = std::env::var_os("RUSTC").map(PathBuf::from)?;
        h.text("rustc", &toolchain::rustc_identity(&ctx.store, &rustc).ok()?);
        h.field("OUT_DIR", &roots.to_template(&path_bytes(&out_dir)));
        let mut env: Vec<(String, OsString)> = std::env::vars_os()
            .filter_map(|(k, v)| k.into_string().ok().map(|k| (k, v)))
            .filter(|(k, _)| is_keyed_env(k))
            .collect();
        env.sort();
        for (name, value) in env {
            h.text("env", &name).field("=", &roots.to_template(value.as_encoded_bytes()));
        }
        let label = std::env::var("CARGO_PKG_NAME").unwrap_or_else(|_| "build script".into());
        Some(Self {
            ctx,
            roots,
            out_dir,
            cwd,
            key: h.finish(),
            label,
        })
    }

    fn go(&self, real: &Path, args: &[OsString], started: Instant) -> i32 {
        let mut reason = match self.try_hit(started) {
            Ok(()) => return 0,
            Err(reason) => reason,
        };
        let lock = self.ctx.store.lock(&self.key).ok();
        if lock.is_some() {
            match self.try_hit(started) {
                Ok(()) => return 0,
                Err(again) => reason = again,
            }
        }
        let (code, stdout, stderr) = match run_real(real, args) {
            Ok(done) => done,
            Err(err) => {
                eprintln!("th: cannot run build script {}: {err:#}", real.display());
                return 101;
            }
        };
        if code != 0 {
            self.log(Outcome::Miss, "script failed", started, 0);
            return code;
        }
        if let Err(err) = self.publish(&stdout, &stderr, elapsed_ms(started)) {
            reason = format!("{reason}; not stored: {err:#}");
        }
        drop(lock);
        self.log(Outcome::Miss, &reason, started, 0);
        0
    }

    fn log(&self, outcome: Outcome, reason: &str, started: Instant, saved_ms: u64) {
        self.ctx.log(&Event {
            kind: "script".into(),
            name: self.label.clone(),
            outcome,
            reason: reason.into(),
            ms: elapsed_ms(started),
            saved_ms,
            bound: false,
        });
    }

    fn try_hit(&self, started: Instant) -> Result<(), String> {
        let (key, meta) = lookup(&self.ctx, &self.key, &self.roots, &self.cwd)?;
        self.ctx
            .store
            .restore(&key, &meta, &self.out_dir, &self.roots)
            .map_err(|err| format!("restore failed: {err:#}"))?;
        // Cargo parses the directives from stdout, exactly as if the script had run.
        let _ = std::io::stdout().write_all(&self.ctx.store.stream(&key, "stdout", &self.roots));
        let _ = std::io::stderr().write_all(&self.ctx.store.stream(&key, "stderr", &self.roots));
        self.log(Outcome::Hit, "", started, meta.cost_ms);
        Ok(())
    }

    /// Store `OUT_DIR` and the script's output, and record the freshness
    /// evidence it declared.
    fn publish(&self, stdout: &[u8], stderr: &[u8], cost_ms: u64) -> Result<()> {
        let declared = Directives::parse(stdout);
        let mut inputs = Vec::new();
        for path in &declared.changed {
            let real = self.cwd.join(path);
            // Something the script itself generates: Cargo tracks it within one
            // target directory; across directories it does not exist yet.
            if real.starts_with(self.roots.primary()) {
                continue;
            }
            inputs.push((path.clone(), input_hash(&real, &self.roots)));
        }
        let env: Vec<(String, Option<String>)> = declared
            .env
            .iter()
            .map(|name| {
                (
                    name.clone(),
                    std::env::var_os(name).map(|v| String::from_utf8_lossy(&self.roots.to_template(v.as_encoded_bytes())).into_owned()),
                )
            })
            .collect();

        let mut stage = self.ctx.store.stage("script", &self.label)?;
        let mut dirs = Vec::new();
        self.stage_tree(&self.out_dir, &mut stage, &mut dirs)?;
        stage.meta.dirs = dirs;
        stage.meta.cost_ms = cost_ms;
        stage.add_stream("stdout", stdout, &self.roots)?;
        stage.add_stream("stderr", stderr, &self.roots)?;

        let mut h = Hasher::new();
        h.text("pre", &self.key);
        for (path, hash) in &inputs {
            h.text("input", path).text("hash", hash);
        }
        for (name, value) in &env {
            h.text("env", name).text("=", value.as_deref().unwrap_or("\0unset"));
        }
        let object = h.finish();
        self.ctx.store.publish(&object, stage)?;
        self.ctx.store.record(
            &self.key,
            Entry {
                inputs,
                env,
                root: None,
                object,
            },
        )?;
        Ok(())
    }

    fn stage_tree(&self, dir: &Path, stage: &mut crate::store::Stage, dirs: &mut Vec<String>) -> Result<()> {
        let mut entries = fs::read_dir(dir)
            .with_context(|| format!("read {}", dir.display()))?
            .collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            let rel = path.strip_prefix(&self.out_dir).unwrap_or(&path).to_string_lossy().into_owned();
            if entry.file_type()?.is_dir() {
                dirs.push(rel);
                self.stage_tree(&path, stage, dirs)?;
            } else {
                // A binary naming the target dir (debug info in a C object) is
                // kept as is: it cannot be rewritten and nothing reads the path.
                stage.add_file(&path, &rel, &self.roots, false)?;
            }
        }
        Ok(())
    }
}

/// The freshness evidence in a build script's output.
#[derive(Debug, Default, PartialEq, Eq)]
struct Directives {
    /// `rerun-if-changed` paths, as printed.
    changed: Vec<String>,
    /// `rerun-if-env-changed` variables.
    env: Vec<String>,
}

impl Directives {
    fn parse(stdout: &[u8]) -> Self {
        let mut found = Self::default();
        for line in String::from_utf8_lossy(stdout).lines() {
            // `cargo::key=value` (current) and `cargo:key=value` (older).
            let Some(rest) = line.strip_prefix("cargo::").or_else(|| line.strip_prefix("cargo:")) else {
                continue;
            };
            if let Some(path) = rest.strip_prefix("rerun-if-changed=") {
                found.changed.push(path.to_string());
            } else if let Some(name) = rest.strip_prefix("rerun-if-env-changed=") {
                found.env.push(name.to_string());
            }
        }
        found.changed.sort();
        found.changed.dedup();
        found.env.sort();
        found.env.dedup();
        found
    }
}

/// Run the real script, passing its output through as it arrives and keeping copies.
fn run_real(real: &Path, args: &[OsString]) -> Result<(i32, Vec<u8>, Vec<u8>)> {
    let mut child = Command::new(real).args(args).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let err_pipe = child.stderr.take();
    let err_thread = std::thread::spawn(move || tee(err_pipe, &mut std::io::stderr()));
    let stdout = tee(child.stdout.take(), &mut std::io::stdout());
    let stderr = err_thread.join().unwrap_or_default();
    Ok((exit_code(child.wait()?), stdout, stderr))
}

fn tee(pipe: Option<impl Read>, to: &mut impl Write) -> Vec<u8> {
    let mut captured = Vec::new();
    let Some(mut pipe) = pipe else { return captured };
    let mut buf = [0u8; 16 * 1024];
    while let Ok(n) = pipe.read(&mut buf) {
        if n == 0 {
            break;
        }
        let _ = to.write_all(&buf[..n]);
        let _ = to.flush();
        captured.extend_from_slice(&buf[..n]);
    }
    captured
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    #[test]
    fn keyed_environment_covers_cargos_script_inputs_and_skips_noise_and_secrets() {
        for name in [
            "TARGET",
            "OPT_LEVEL",
            "CARGO_FEATURE_STD",
            "CARGO_CFG_TARGET_OS",
            "DEP_Z_INCLUDE",
            "CARGO_ENCODED_RUSTFLAGS",
            "CC",
            "CC_aarch64_apple_darwin",
            "CARGO_PKG_VERSION",
            "CARGO_MANIFEST_DIR",
        ] {
            assert!(is_keyed_env(name), "{name}");
        }
        for name in [
            "CARGO_MAKEFLAGS",
            "CARGO_TARGET_DIR",
            "CARGO_REGISTRIES_PRIVATE_TOKEN",
            "CARGO_REGISTRY_TOKEN",
            "CARGO_TERM_COLOR",
            "PATH",
            "NUM_JOBS",
            "RUSTC_WRAPPER",
            "OUT_DIR",
            "HOME",
        ] {
            assert!(!is_keyed_env(name), "{name}");
        }
    }

    #[test]
    fn directives_in_both_syntaxes() {
        let out = b"cargo:rerun-if-changed=build.rs\ncargo::rerun-if-changed=wrapper.h\ncargo:rerun-if-env-changed=CC\ncargo::rerun-if-env-changed=CC\ncargo:rustc-cfg=has_x\nnoise\ncargo:rerun-if-changed=build.rs\n";
        let d = Directives::parse(out);
        assert_eq!(d.changed, ["build.rs", "wrapper.h"]);
        assert_eq!(d.env, ["CC"]);
        assert_eq!(Directives::parse(b""), Directives::default());
    }

    #[cfg(unix)]
    #[test]
    fn the_stand_in_runs_the_real_script_or_hands_it_to_th() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = |name: &str, body: &str| {
            let path = dir.path().join(name);
            fs::write(&path, body).expect("write");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
            path
        };
        exe(&format!("build_script_build-abc{REAL_SUFFIX}"), "#!/bin/sh\necho real \"$@\"\n");
        let stand_in = exe("build_script_build-abc", STAND_IN);
        // Cargo runs the script through a hard link with another name.
        let link = dir.path().join("build-script-build");
        fs::hard_link(&stand_in, &link).expect("link");
        let shim = exe("th-build-script", "#!/bin/sh\necho cached \"$@\"\n");
        let run = |path: &Path, env: &[(&str, &Path)]| {
            let mut cmd = Command::new(path);
            cmd.arg("x").env_remove(crate::ENV_DIR).env_remove(crate::ENV_SHIM);
            for (name, value) in env {
                cmd.env(name, value);
            }
            String::from_utf8(cmd.output().expect("run").stdout).expect("utf8").trim().to_string()
        };
        let real = dir.path().join(format!("build_script_build-abc{REAL_SUFFIX}"));
        for path in [&stand_in, &link] {
            assert_eq!(run(path, &[]), "real x", "plain cargo");
            assert_eq!(
                run(path, &[(crate::ENV_DIR, dir.path()), (crate::ENV_SHIM, &shim)]),
                format!("cached {} x", real.display())
            );
            // A store whose `th` is gone must not break the build.
            assert_eq!(
                run(path, &[(crate::ENV_DIR, dir.path()), (crate::ENV_SHIM, &dir.path().join("gone"))]),
                "real x"
            );
        }
    }

    #[test]
    fn main_refuses_a_missing_script() {
        assert_eq!(main(&[OsString::from("th-build-script")]), 101);
        assert_eq!(main(&[OsString::from("th-build-script"), OsString::from("/no/such/script.th-real")]), 101);
    }
}
