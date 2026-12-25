//! `th live`: the agents a person starts by typing their name run in a terminal
//! that other devices can open too, and the window is only a view of it.
//!
//! It is off until the person turns it on, which adds a few lines to their
//! shell's startup file. Those make `claude`, `codex`, `opencode` and `agy` go
//! through `th live run`. Scripts and programs that call them don't notice.

use std::path::{Path, PathBuf};
use std::process::Command;

use anstream::println;
use anyhow::{bail, Context, Result};
use owo_colors::OwoColorize as _;

use crate::agent_terminal::{self, Job, TERMINAL_VAR};

const PROGRAMS: [&str; 4] = ["claude", "codex", "opencode", "agy"];
/// Set in every shell that has it on.
const ON_VAR: &str = "SMOOTH_LIVE";
const BEGIN: &str = "# >>> th live >>>";
const END: &str = "# <<< th live <<<";

#[derive(clap::Subcommand)]
pub enum LiveCommands {
    /// Turn it on for new terminal windows.
    On,
    /// Turn it off again. What is running goes on.
    Off,
    /// Say whether it is on.
    Status,
    /// What the shell runs for `claude` and the others.
    #[command(hide = true, disable_help_flag = true)]
    Run {
        program: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

/// Whether the shell this was typed in has it on.
pub fn is_on() -> bool {
    cfg!(all(unix, feature = "pty-host")) && std::env::var_os(ON_VAR).is_some_and(|v| v == "1") && std::env::var_os(TERMINAL_VAR).is_none()
}

pub fn cmd(cmd: LiveCommands) -> Result<()> {
    let run = match cmd {
        LiveCommands::Run { program, args } => return run(&program, &args),
        other => other,
    };
    let shell = Shell::of(&std::env::var("SHELL").unwrap_or_default())?;
    let home = dirs_next::home_dir().context("no home folder")?;
    let file = shell.file(&home, std::env::var_os("ZDOTDIR").map(PathBuf::from));
    let before = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("read {}", file.display())),
    };
    let without = without_block(&before).with_context(|| format!("in {}", file.display()))?;
    match run {
        LiveCommands::On => {
            if !cfg!(all(unix, feature = "pty-host")) {
                bail!("this build of th has no terminal for agents. Update it: brew upgrade SmooAI/tools/th");
            }
            write(&file, &format!("{}{}", ending_in_newline(&without), shell.block()))?;
            println!("{} claude, codex, opencode and agy are live in new terminal windows", "✓".green().bold());
            println!("  You start them as always. SmoothFlow can open and type in the same session.");
            println!("  Closing the window doesn't end one. ctrl+\\ leaves it running, and th resume <name> opens it again.");
            println!("  {}", format!("Added to {}. Take it out: th live off", file.display()).dimmed());
        }
        LiveCommands::Off => {
            if without == before {
                println!("It wasn't on.");
                return Ok(());
            }
            write(&file, &without)?;
            println!("{} off, in new terminal windows. What is running goes on.", "✓".green().bold());
        }
        _ => {
            let state = if without == before { "off. Turn it on: th live on" } else { "on" };
            println!("th live is {state}");
        }
    }
    Ok(())
}

/// Keeps a link to a file elsewhere (dotfiles) a link.
fn write(file: &Path, text: &str) -> Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, text).with_context(|| format!("write {}", file.display()))
}

fn ending_in_newline(text: &str) -> String {
    if text.is_empty() || text.ends_with('\n') {
        text.to_string()
    } else {
        format!("{text}\n")
    }
}

/// `text` without the lines that [`Shell::block`] added.
fn without_block(text: &str) -> Result<String> {
    let mut out = String::new();
    let mut is_inside = false;
    for line in text.split_inclusive('\n') {
        match line.trim_end() {
            BEGIN if !is_inside => is_inside = true,
            END if is_inside => is_inside = false,
            _ if is_inside => {}
            _ => out.push_str(line),
        }
    }
    if is_inside {
        bail!("the line '{END}' is missing, so it isn't clear what to change. Remove what follows '{BEGIN}' by hand");
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shell {
    Zsh,
    Bash,
    Fish,
}

impl Shell {
    fn of(path: &str) -> Result<Self> {
        match Path::new(path).file_name().and_then(|n| n.to_str()) {
            Some("zsh") => Ok(Self::Zsh),
            Some("bash") => Ok(Self::Bash),
            Some("fish") => Ok(Self::Fish),
            _ => bail!("this works in zsh, bash and fish, and your shell is '{path}'"),
        }
    }

    fn file(self, home: &Path, zdotdir: Option<PathBuf>) -> PathBuf {
        match self {
            Self::Zsh => zdotdir.unwrap_or_else(|| home.to_path_buf()).join(".zshrc"),
            Self::Bash => home.join(".bashrc"),
            Self::Fish => home.join(".config/fish/conf.d/th-live.fish"),
        }
    }

    fn block(self) -> String {
        let names = PROGRAMS.join(" ");
        let body = match self {
            // `function` keeps an alias of the same name from being expanded.
            // An app's shell integration may define its own `claude` after this
            // file has run, so it is done again before each prompt.
            Self::Zsh => format!(
                r#"export SMOOTH_LIVE=1
_th_live() {{
    (( $+commands[th] )) || return 0
    local name
    for name in {names}; do
        eval "function $name {{ command th live run $name \"\$@\" }}"
    done
}}
autoload -Uz add-zsh-hook && add-zsh-hook precmd _th_live
"#
            ),
            Self::Bash => format!(
                r#"export SMOOTH_LIVE=1
if command -v th >/dev/null; then
    for _th_live in {names}; do
        eval "function $_th_live {{ command th live run $_th_live \"\$@\"; }}"
    done
    unset _th_live
fi
"#
            ),
            Self::Fish => format!(
                r#"set -gx SMOOTH_LIVE 1
if status is-interactive; and command -q th
    for name in {names}
        eval "function $name; command th live run $name \$argv; end"
    end
end
"#
            ),
        };
        format!("{BEGIN}\n# claude, codex, opencode and agy run where SmoothFlow can open them too.\n{body}{END}\n")
    }
}

fn run(program: &str, args: &[String]) -> Result<()> {
    if !PROGRAMS.contains(&program) {
        bail!("th live runs {}, not '{program}'", PROGRAMS.join(", "));
    }
    let path = find(program, std::env::var_os("CMUX_CLAUDE_WRAPPER_SHIM").map(PathBuf::from));
    if is_on() && crate::agent_session::has_person() && !runs_alone(program, args) {
        if let Some(path) = &path {
            match in_terminal(path, args) {
                Ok(Some(0)) => return Ok(()),
                Ok(Some(code)) => std::process::exit(code),
                Ok(None) => return Ok(()),
                Err(e) => eprintln!("th live could not start its terminal, so {program} runs in this one alone: {e:#}"),
            }
        }
    }
    let mut c = Command::new(path.unwrap_or_else(|| program.into()));
    c.args(args);
    Err(crate::agent_session::become_command(c))
}

fn in_terminal(path: &Path, args: &[String]) -> Result<Option<i32>> {
    let env: Option<Vec<_>> = std::env::vars_os().map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect();
    let dir = std::env::current_dir()?;
    let job = Job {
        dir: &dir,
        command: std::iter::once(path.to_string_lossy().into_owned()).chain(args.iter().cloned()).collect(),
        // The person's own, whole: it is their session.
        env: env.context("a variable in your environment isn't text")?,
        pane_command: Vec::new(),
    };
    let terminal = agent_terminal::new_name("live");
    let code = agent_terminal::run_here(&terminal, &job)?;
    if code.is_none() {
        match crate::agent_session::agent_in(&terminal) {
            Some(name) => println!("{name} is still running. Open it again: th resume {name}"),
            None => println!("It is still running. See what is: th resume"),
        }
    }
    Ok(code)
}

/// What typing its name would start. cmux puts its own `claude` in between, to
/// know when one needs the person.
fn find(program: &str, cmux: Option<PathBuf>) -> Option<PathBuf> {
    if program == "claude" {
        if let Some(shim) = cmux.filter(|p| p.is_file()) {
            return Some(shim);
        }
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(program))
        .find(|p| is_program(p))
}

#[cfg(unix)]
fn is_program(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}
#[cfg(not(unix))]
fn is_program(p: &Path) -> bool {
    p.is_file()
}

/// Whether this prints something and ends, instead of being a session to come
/// back to: `claude mcp list`, `codex exec`, `claude -p`.
fn runs_alone(program: &str, args: &[String]) -> bool {
    let flags: &[&str] = match program {
        "claude" => &["-p", "--print", "-v", "--bg", "--background", "--tmux"],
        "codex" => &["-V", "--cloud"],
        "agy" => &["-p", "--print", "--prompt"],
        _ => &["-v"],
    };
    let is_flag = |a: &String| flags.contains(&a.as_str()) || matches!(a.as_str(), "-h" | "--help" | "--version");
    // A task has more than one word.
    let is_command = |a: &String| a.starts_with(|c: char| c.is_ascii_lowercase()) && a.bytes().all(|b| b.is_ascii_lowercase() || b == b'-');
    let opens_a_session = |a: &String| program == "codex" && matches!(a.as_str(), "resume" | "fork");
    args.iter().take_while(|a| *a != "--").any(is_flag) || args.first().is_some_and(|a| is_command(a) && !opens_a_session(a))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test assertions")]
mod tests {
    use super::*;

    #[test]
    fn only_sessions_get_a_terminal() {
        let alone = |line: &str| {
            let mut words = line.split(' ').map(|w| w.replace('_', " "));
            let program = words.next().unwrap();
            runs_alone(&program, &words.collect::<Vec<_>>())
        };
        for session in [
            "claude",
            "claude fix_the_login",
            "claude --resume abc",
            "claude -c --model opus",
            "codex -p work",
            "codex resume --last",
            "codex fork",
            "opencode ./web",
            "claude -- -p",
        ] {
            assert!(!alone(session), "{session}");
        }
        for other in [
            "claude -p hello_there",
            "claude mcp list",
            "claude --version",
            "claude setup-token",
            "claude --model opus --print hi_there",
            "codex exec do_it",
            "codex login",
            "agy --help",
            "opencode serve",
        ] {
            assert!(alone(other), "{other}");
        }
    }

    #[test]
    fn turning_it_on_twice_and_off_leaves_the_file_as_it_was() {
        for shell in [Shell::Zsh, Shell::Bash, Shell::Fish] {
            for before in ["", "alias x=y\n", "# mine\nexport A=1\n"] {
                let once = format!("{}{}", ending_in_newline(before), shell.block());
                let after = format!("{once}# later\n");
                let without = without_block(&after).unwrap();
                assert_eq!(without, format!("{before}# later\n"));
                assert_eq!(without_block(&once).unwrap(), before);
            }
        }
        assert!(
            without_block(&format!("a\n{BEGIN}\nb\n")).is_err(),
            "half a block would take the rest of the file with it"
        );
        assert_eq!(without_block(&format!("a\n{END}\nb\n")).unwrap(), format!("a\n{END}\nb\n"));
    }

    #[test]
    fn each_shell_has_its_file() {
        let home = Path::new("/h");
        assert_eq!(Shell::of("/bin/zsh").unwrap().file(home, None), Path::new("/h/.zshrc"));
        assert_eq!(Shell::Zsh.file(home, Some("/z".into())), Path::new("/z/.zshrc"));
        assert_eq!(Shell::of("/opt/homebrew/bin/bash").unwrap().file(home, None), Path::new("/h/.bashrc"));
        assert!(Shell::of("/usr/bin/fish").unwrap().file(home, None).ends_with("fish/conf.d/th-live.fish"));
        assert!(Shell::of("/bin/tcsh").is_err() && Shell::of("").is_err());
    }

    /// Runs the real shells: what they make of the lines is what counts.
    #[cfg(unix)]
    #[test]
    fn typing_the_name_goes_through_th() {
        use std::os::unix::fs::PermissionsExt as _;
        let tmp = tempfile::tempdir().unwrap();
        for name in ["th", "claude"] {
            let p = tmp.path().join(name);
            std::fs::write(&p, format!("#!/bin/sh\necho {name} \"$@\"\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = format!("{}:/usr/bin:/bin", tmp.path().display());
        for (bin, shell, call) in [
            // An alias, and somebody else's function defined later on.
            (
                "/bin/zsh",
                Shell::Zsh,
                "function claude { echo theirs }\nfor f in $precmd_functions; do $f; done\nclaude 'a b' -c\n",
            ),
            ("/bin/bash", Shell::Bash, "claude 'a b' -c\n"),
        ] {
            if !Path::new(bin).exists() {
                continue;
            }
            let script = format!("alias claude='claude --mine'\n{}{call}", shell.block());
            let file = tmp.path().join("rc");
            std::fs::write(&file, script).unwrap();
            let out = Command::new(bin)
                .args(bin.ends_with("zsh").then_some("-f"))
                .arg(&file)
                .env_clear()
                .env("PATH", &path)
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(
                said.starts_with("th live run claude") && said.trim_end().ends_with("a b -c"),
                "{bin}: {said}{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    #[test]
    fn cmux_keeps_its_own_claude() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let shim = tmp.path().to_path_buf();
        assert_eq!(find("claude", Some(shim.clone())), Some(shim.clone()));
        assert_ne!(find("codex", Some(shim.clone())), Some(shim));
        assert_ne!(find("claude", Some("/gone/claude".into())), Some("/gone/claude".into()));
    }
}
