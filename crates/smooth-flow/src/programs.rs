//! Finding programs, and starting them so that their arguments stay arguments.
//!
//! On Unix a program is a file one may execute, and starting it is simple. On
//! Windows it goes by its ending, and one kind is a trap: a `.cmd` or `.bat`
//! runs through `cmd.exe`, which reads its arguments as commands again. A
//! prompt is an argument, so `fix "a" & del b` would run `del b`. What npm
//! installs is such a file, so [`runnable`] looks inside, starts what it would
//! have started, and refuses the arguments that aren't safe with any other.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};

/// What Windows starts directly, then what it needs `cmd.exe` for.
const PROGRAMS: &[&str] = &["exe", "com"];
const SCRIPTS: &[&str] = &["cmd", "bat"];

fn has_ending(p: &Path, endings: &[&str]) -> bool {
    p.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|x| endings.iter().any(|e| x.eq_ignore_ascii_case(e)))
}

/// The program at `path`; on Windows `path` may leave out the ending.
#[must_use]
pub fn at(path: &Path) -> Option<PathBuf> {
    if cfg!(windows) {
        windows_at(path)
    } else {
        smooth_tmux::bin::is_executable(path).then(|| path.to_path_buf())
    }
}

fn windows_at(path: &Path) -> Option<PathBuf> {
    if has_ending(path, PROGRAMS) || has_ending(path, SCRIPTS) {
        return path.is_file().then(|| path.to_path_buf());
    }
    // Never the bare name: npm puts a script for Git Bash there, which Windows
    // can't start.
    PROGRAMS.iter().chain(SCRIPTS).find_map(|ending| {
        let mut p = path.as_os_str().to_owned();
        p.push(".");
        p.push(ending);
        let p = PathBuf::from(p);
        p.is_file().then_some(p)
    })
}

/// `name` in the first folder of `path` (a `PATH`) that has it.
#[must_use]
pub fn on_path(name: &str, path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|d| !d.as_os_str().is_empty())
        .find_map(|d| at(&d.join(name)))
}

/// Does `name` say where the program is, rather than leave it to `PATH`?
#[must_use]
pub fn is_path(name: &str) -> bool {
    name.contains('/') || (cfg!(windows) && name.contains('\\'))
}

/// The command to start for `argv` in an environment `env` looks up.
///
/// # Errors
/// When there is no such program, or it is a script and an argument could run
/// something else.
pub fn runnable(argv: &[String], env: impl Fn(&str) -> Option<String>) -> Result<Vec<String>> {
    if cfg!(windows) {
        windows_runnable(argv, env)
    } else {
        Ok(argv.to_vec())
    }
}

fn windows_runnable(argv: &[String], env: impl Fn(&str) -> Option<String>) -> Result<Vec<String>> {
    let (program_name, rest) = argv.split_first().ok_or_else(|| anyhow!("argv is empty"))?;
    // Only full folders: a relative one means something else in every project.
    let search = |name: &str| {
        let path = env("PATH")?;
        std::env::split_paths(&path).filter(|d| d.is_absolute()).find_map(|d| windows_at(&d.join(name)))
    };
    let program = if program_name.contains(['/', '\\']) {
        let p = Path::new(program_name);
        if !p.is_absolute() {
            bail!("`{program_name}` is not a full path");
        }
        windows_at(p).ok_or_else(|| anyhow!("`{program_name}` does not exist or is not a program"))?
    } else {
        search(program_name).ok_or_else(|| anyhow!("`{program_name}` not found on PATH"))?
    };
    let mut command = if has_ending(&program, SCRIPTS) {
        match npm_target(&program) {
            Some(Npm::Program(p)) => vec![p],
            Some(Npm::Node(script)) => {
                let beside = program.with_file_name("node.exe");
                let node = if beside.is_file() { Some(beside) } else { search("node") };
                vec![node.ok_or_else(|| anyhow!("`{program_name}` needs Node.js, which is not on PATH"))?, script]
            }
            None => {
                let whole = program.to_string_lossy();
                if let Some(bad) = rest.iter().map(String::as_str).chain([&*whole]).find(|a| a.contains(is_special_to_cmd)) {
                    let bad: String = bad.chars().take(60).collect();
                    bail!("`{whole}` is a script, and Windows would read a part of `{bad}` as another command. Start its .exe instead");
                }
                vec![program]
            }
        }
    } else {
        vec![program]
    }
    .into_iter()
    .map(|p| p.into_os_string().into_string().map_err(|p| anyhow!("{} is not text", p.display())))
    .collect::<Result<Vec<String>>>()?;
    command.extend_from_slice(rest);
    Ok(command)
}

const fn is_special_to_cmd(c: char) -> bool {
    matches!(c, '"' | '%' | '!' | '&' | '|' | '<' | '>' | '^' | '(' | ')') || c.is_ascii_control()
}

enum Npm {
    Program(PathBuf),
    Node(PathBuf),
}

/// What an npm launcher starts. Only the two forms npm writes, whole; anything
/// else is some other script.
fn npm_target(script: &Path) -> Option<Npm> {
    let text = std::fs::read_to_string(script).ok()?;
    let mut starts = text.lines().filter(|l| l.contains("%*"));
    let line = starts.next().filter(|_| starts.next().is_none())?;
    let command = line.rsplit_once("%COMSPEC% & ").map_or(line, |(_, c)| c).trim();
    let command = command.strip_suffix("%*")?.trim_end();
    let (is_node, file) = command.strip_prefix(r#""%_prog%""#).map_or((false, command), |rest| (true, rest.trim_start()));
    let file = file.strip_prefix(r#""%dp0%\"#)?.strip_suffix('"')?;
    if file.contains(['"', '%']) {
        return None;
    }
    // Written with `\`, which is a letter like any other elsewhere.
    let target = file.split('\\').fold(script.parent()?.to_path_buf(), |p, part| p.join(part));
    if !target.is_file() {
        return None;
    }
    if is_node {
        Some(Npm::Node(target))
    } else {
        has_ending(&target, PROGRAMS).then_some(Npm::Program(target))
    }
}

/// The shell of a terminal with no agent in it.
#[must_use]
pub fn shell() -> Vec<String> {
    if cfg!(windows) {
        let new = on_path("pwsh", &std::env::var_os("PATH").unwrap_or_default());
        let shell = new.unwrap_or_else(|| {
            let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
            root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
        });
        return vec![shell.to_string_lossy().into_owned(), "-NoLogo".into()];
    }
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into());
    vec![shell, "-l".into()]
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;

    const NODE_SHIM: &str = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n  SET PATHEXT=%PATHEXT:;.JS;=;%\r\n)\r\n\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@openai\\codex\\bin\\codex.js\" %*\r\n";

    struct Pc(tempfile::TempDir);

    impl Pc {
        fn new(files: &[(&str, &str)]) -> Self {
            let pc = Self(tempfile::tempdir().unwrap());
            for (name, text) in files {
                let p = pc.path(name);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, text).unwrap();
            }
            pc
        }

        fn path(&self, name: &str) -> PathBuf {
            name.split('/').fold(self.0.path().to_path_buf(), |p, part| p.join(part))
        }

        fn run(&self, argv: &[&str]) -> Result<Vec<String>> {
            let argv: Vec<String> = argv.iter().map(ToString::to_string).collect();
            let path = std::env::join_paths([PathBuf::from("relative"), self.path("npm"), self.path("bin")]).unwrap();
            windows_runnable(&argv, |k| (k == "PATH").then(|| path.clone().into_string().unwrap()))
        }

        fn text(&self, name: &str) -> String {
            self.path(name).to_str().unwrap().to_string()
        }
    }

    const NASTY: &str = "fix \"a\" & del /q b %PATH% ^| (x)\nand more";

    #[test]
    fn a_windows_program_goes_by_its_ending() {
        let pc = Pc::new(&[
            ("npm/claude", "#!/bin/sh"),
            ("npm/claude.cmd", ""),
            ("bin/claude.exe", ""),
            ("bin/tool.v2.exe", ""),
        ]);
        assert_eq!(
            windows_at(&pc.path("npm/claude")),
            Some(pc.path("npm/claude.cmd")),
            "never the one for Git Bash"
        );
        assert_eq!(windows_at(&pc.path("bin/claude")), Some(pc.path("bin/claude.exe")));
        assert_eq!(windows_at(&pc.path("bin/claude.exe")), Some(pc.path("bin/claude.exe")));
        assert_eq!(windows_at(&pc.path("bin/tool.v2")), Some(pc.path("bin/tool.v2.exe")), "added, not replaced");
        assert_eq!(windows_at(&pc.path("bin/none")), None);
        assert_eq!(windows_at(&pc.path("bin")), None);
    }

    #[test]
    fn a_program_gets_its_arguments_as_they_are() {
        let pc = Pc::new(&[("bin/claude.exe", "")]);
        assert_eq!(pc.run(&["claude", NASTY]).unwrap(), [pc.text("bin/claude.exe"), NASTY.into()]);
        assert_eq!(pc.run(&[&pc.text("bin/claude.exe"), NASTY]).unwrap(), [pc.text("bin/claude.exe"), NASTY.into()]);
        for bad in ["nope", "./claude", "bin/claude", r"..\claude.exe"] {
            assert!(pc.run(&[bad]).is_err(), "{bad}");
        }
        assert!(pc.run(&[]).is_err());
    }

    #[test]
    fn an_npm_launcher_is_left_out() {
        let js = "npm/node_modules/@openai/codex/bin/codex.js";
        let pc = Pc::new(&[("npm/codex.cmd", NODE_SHIM), (js, ""), ("bin/node.exe", "")]);
        assert_eq!(pc.run(&["codex", NASTY]).unwrap(), [pc.text("bin/node.exe"), pc.text(js), NASTY.into()]);
        // Its own Node comes first, as in the launcher.
        std::fs::write(pc.path("npm/node.exe"), "").unwrap();
        assert_eq!(pc.run(&["codex"]).unwrap(), [pc.text("npm/node.exe"), pc.text(js)]);

        let exe = "@ECHO off\r\nCALL :find_dp0\r\n\"%dp0%\\node_modules\\x\\bin\\x.exe\"   %*\r\n";
        let pc = Pc::new(&[("npm/x.cmd", exe), ("npm/node_modules/x/bin/x.exe", "")]);
        assert_eq!(pc.run(&["x", NASTY]).unwrap(), [pc.text("npm/node_modules/x/bin/x.exe"), NASTY.into()]);
    }

    #[test]
    fn no_node_is_said() {
        let pc = Pc::new(&[("npm/codex.cmd", NODE_SHIM), ("npm/node_modules/@openai/codex/bin/codex.js", "")]);
        let e = pc.run(&["codex"]).unwrap_err().to_string();
        assert!(e.contains("needs Node.js"), "{e}");
    }

    #[test]
    fn another_script_takes_only_harmless_arguments() {
        for (name, text) in [
            ("plain.cmd", "@echo %*\r\n"),
            // Almost npm's, but it does something else too, or its target is gone.
            ("extra.cmd", "\"%_prog%\" --flag \"%dp0%\\a.js\" %*\r\n"),
            ("twice.cmd", "\"%dp0%\\a.exe\" %*\r\n\"%dp0%\\b.exe\" %*\r\n"),
            ("gone.bat", NODE_SHIM),
            ("var.cmd", "\"%dp0%\\%X%\\a.exe\" %*\r\n"),
        ] {
            let pc = Pc::new(&[(&format!("npm/{name}"), text), ("npm/a.js", ""), ("npm/a.exe", ""), ("npm/b.exe", "")]);
            let stem = name.split('.').next().unwrap();
            assert_eq!(
                pc.run(&[stem, "--model", "opus 5.6"]).unwrap(),
                [&pc.text(&format!("npm/{name}")), "--model", "opus 5.6"]
            );
            for bad in ["a\"b", "%PATH%", "a&b", "a|b", "a>b", "a<b", "a^b", "a\nb", "a\rb", "!x!", "(a)"] {
                let e = pc.run(&[stem, bad]).unwrap_err().to_string();
                assert!(e.contains("is a script"), "{bad}: {e}");
            }
        }
    }

    #[test]
    fn there_is_always_a_shell() {
        let shell = shell();
        assert_eq!(shell.len(), 2);
        assert!(is_path(&shell[0]) || !cfg!(windows), "{shell:?}");
        if cfg!(windows) {
            assert!(Path::new(&shell[0]).is_file(), "{shell:?}");
        }
    }

    #[test]
    #[cfg(unix)]
    fn on_unix_a_program_is_what_may_be_executed() {
        assert_eq!(at(Path::new("/bin/sh")), Some("/bin/sh".into()));
        assert_eq!(at(Path::new("/etc/hosts")), None);
        assert_eq!(on_path("sh", OsStr::new(":/nonexistent:/bin")), Some("/bin/sh".into()));
        assert!(is_path("./x") && !is_path("x") && !is_path(r"a\b"));
        let argv = ["codex".to_string(), NASTY.to_string()];
        assert_eq!(runnable(&argv, |_| None).unwrap(), argv);
    }
}
