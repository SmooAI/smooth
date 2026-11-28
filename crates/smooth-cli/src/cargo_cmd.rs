//! `th cargo`: Cargo through the machine-wide build cache (ADR-013).
//!
//! The cache itself is `smooth-buildcache`. This module is the command: it
//! resolves settings, picks the target directory, runs Cargo with `th` as its
//! `RUSTC_WRAPPER`, and prints what the cache did.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use smooth_buildcache::driver::{self, Config};
use smooth_buildcache::Role;
use smooth_policy::settings;

/// When `th` was started under a wrapper name (`th-rustc`, or a build script's
/// file name), do that job and return its exit code. `None` for a normal `th`.
pub fn dispatch_wrapper() -> Option<i32> {
    let argv0 = std::env::args_os().next()?;
    let role = smooth_buildcache::role_for(&argv0)?;
    let argv: Vec<OsString> = std::env::args_os().collect();
    Some(match role {
        Role::Rustc => smooth_buildcache::wrapper::main(&argv),
        Role::BuildScript => smooth_buildcache::script::main(&argv),
    })
}

#[derive(Parser)]
#[command(name = "th cargo cache", about = "Inspect and prune the `th cargo` build cache")]
struct CacheCli {
    #[command(subcommand)]
    cmd: CacheCmd,
}

#[derive(Subcommand)]
enum CacheCmd {
    /// Where the store is, how big it is, and what the last build got from it.
    Stats,
    /// Why each unit of the last build was restored, compiled or not cacheable.
    Explain {
        /// Only units whose name contains this.
        filter: Option<String>,
    },
    /// Prune least recently used entries down to the size cap now.
    Gc {
        /// Prune to this size instead of `buildcache.max_size` (bytes, or K/M/G/T).
        #[arg(long)]
        max_size: Option<String>,
    },
}

pub fn cmd(args: &[OsString]) -> Result<()> {
    let config = config()?;
    if args.first().is_some_and(|a| a == "cache") {
        let cli = CacheCli::parse_from(std::iter::once(OsString::from("th cargo cache")).chain(args[1..].iter().cloned()));
        let text = match cli.cmd {
            CacheCmd::Stats => driver::stats(&config)?,
            CacheCmd::Explain { filter } => driver::explain(&config, filter.as_deref())?,
            CacheCmd::Gc { max_size } => {
                let max = match max_size {
                    Some(text) => driver::parse_size(&text).with_context(|| format!("`{text}` is not a size (try 50G)"))?,
                    None => config.max_bytes,
                };
                driver::gc(&config, max)? + "\n"
            }
        };
        print!("{text}");
        return Ok(());
    }
    let code = build(&config, args)?;
    if code != 0 {
        std::process::exit(code);
    }
    Ok(())
}

/// The store location and limits, from `th settings` (env > file > default).
fn config() -> Result<Config> {
    let dir = match settings::raw("buildcache.dir").filter(|d| !d.trim().is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => smooth_home()?.join("buildcache"),
    };
    let max_bytes = match settings::raw("buildcache.max_size") {
        Some(text) => driver::parse_size(&text).with_context(|| format!("buildcache.max_size `{text}` is not a size (try 100G)"))?,
        None => driver::DEFAULT_MAX_BYTES,
    };
    let scripts = std::env::var(smooth_buildcache::ENV_SCRIPTS).map_or(true, |v| v != "0");
    Ok(Config { dir, max_bytes, scripts })
}

fn smooth_home() -> Result<PathBuf> {
    if let Some(home) = std::env::var_os("SMOOTH_HOME").filter(|h| !h.is_empty()) {
        return Ok(PathBuf::from(home));
    }
    Ok(std::env::home_dir().context("no home directory; set buildcache.dir")?.join(".smooth"))
}

/// The target directory to give Cargo, or `None` to leave Cargo's own choice.
fn worktree_target(args: &[OsString], cwd: &Path, mode: &str, env_target_dir: Option<&OsString>) -> Option<PathBuf> {
    if mode == "inherit" || driver::target_dir_is_explicit(args, env_target_dir) {
        return None;
    }
    let start = driver::manifest_path_arg(args).map_or_else(
        || cwd.to_path_buf(),
        |manifest| cwd.join(manifest).parent().map_or_else(|| cwd.to_path_buf(), Path::to_path_buf),
    );
    Some(driver::workspace_root(&start)?.join("target"))
}

fn build(config: &Config, args: &[OsString]) -> Result<i32> {
    let th = std::env::current_exe().context("cannot find the running th binary")?;
    let prepared = driver::prepare(config, &th)?;
    let cwd = std::env::current_dir()?;
    let mode = settings::raw("buildcache.target").unwrap_or_else(|| "worktree".into());
    let env_target = std::env::var_os("CARGO_TARGET_DIR");
    let target = worktree_target(args, &cwd, &mode, env_target.as_ref());

    let mut cargo = Command::new("cargo");
    cargo.args(args).envs(prepared.env.iter().map(|(k, v)| (*k, v)));
    if let Some(target) = &target {
        cargo.env("CARGO_TARGET_DIR", target);
    }
    if let Some(target) = target.as_deref().or_else(|| env_target.as_deref().map(Path::new)) {
        if driver::same_volume(target, &config.dir) == Some(false) {
            eprintln!(
                "th cache: the store ({}) and the target directory ({}) are on different volumes, so restores copy instead of clone. Fix: th settings set buildcache.dir <a directory on the checkout's volume>",
                config.dir.display(),
                target.display()
            );
        }
    }

    let mut child = cargo.spawn().context("cannot run cargo (is it on PATH?)")?;
    forward_signals(child.id());
    let status = child.wait()?;
    for line in driver::finish(&prepared, config) {
        eprintln!("{line}");
    }
    Ok(smooth_buildcache::exit_code(status))
}

/// Ctrl-C reaches Cargo directly (same process group); `th` must survive it to
/// print the summary. A signal sent to `th` alone is passed on.
#[cfg(unix)]
fn forward_signals(child: u32) {
    use nix::sys::signal::{kill, Signal};
    use nix::unistd::Pid;
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    let Ok(mut signals) = signal_hook::iterator::Signals::new([SIGINT, SIGTERM, SIGHUP]) else {
        return;
    };
    let Ok(pid) = i32::try_from(child) else { return };
    std::thread::spawn(move || {
        for signal in signals.forever() {
            if signal != SIGINT {
                if let Ok(signal) = Signal::try_from(signal) {
                    let _ = kill(Pid::from_raw(pid), signal);
                }
            }
        }
    });
}

#[cfg(not(unix))]
const fn forward_signals(_child: u32) {}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap/expect are the idiom for test assertions")]
mod tests {
    use super::*;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn the_target_is_the_workspace_roots_unless_one_was_chosen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(ws.join("crates/a")).expect("mkdir");
        std::fs::write(ws.join("Cargo.toml"), "[workspace]\n").expect("write");
        std::fs::write(ws.join("crates/a/Cargo.toml"), "[package]\n").expect("write");
        let member = ws.join("crates/a");

        assert_eq!(worktree_target(&os(&["build"]), &member, "worktree", None), Some(ws.join("target")));
        assert_eq!(
            worktree_target(&os(&["build", "--manifest-path", "crates/a/Cargo.toml"]), &ws, "worktree", None),
            Some(ws.join("target"))
        );
        assert_eq!(worktree_target(&os(&["build"]), &member, "inherit", None), None);
        assert_eq!(worktree_target(&os(&["build", "--target-dir", "/t"]), &member, "worktree", None), None);
        assert_eq!(worktree_target(&os(&["build"]), &member, "worktree", Some(&OsString::from("/t"))), None);
        // Outside any package: leave it to Cargo (which will report the error).
        assert_eq!(worktree_target(&os(&["build"]), dir.path(), "worktree", None), None);
    }

    #[test]
    fn cache_subcommands_parse() {
        let parse = |args: &[&str]| CacheCli::try_parse_from(std::iter::once("th cargo cache").chain(args.iter().copied()));
        assert!(matches!(parse(&["stats"]).expect("stats").cmd, CacheCmd::Stats));
        assert!(matches!(parse(&["explain", "serde"]).expect("explain").cmd, CacheCmd::Explain { filter: Some(f) } if f == "serde"));
        assert!(matches!(parse(&["gc", "--max-size", "50G"]).expect("gc").cmd, CacheCmd::Gc { max_size: Some(s) } if s == "50G"));
        assert!(parse(&["nope"]).is_err());
    }
}
