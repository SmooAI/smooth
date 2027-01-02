//! Starting something new from one sentence: make or find the folder, then put an
//! agent to work there, or a team on a project of its own.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{bail, Context as _, Result};
use serde::Serialize;
use smooth_pearls::{PearlStore, PearlUpdate};

use crate::agent_session;
use crate::mail_backend::Mail;
use crate::mail_roster::one_line;
use crate::project_team::{self, Lineup, Seat};

/// The daemon waits a little longer than this.
const CLONE_LIMIT: Duration = Duration::from_secs(280);
const TITLE_CHARS: usize = 60;

/// Where the work is to happen.
#[derive(Debug, clap::Args)]
#[group(multiple = false)]
pub struct Place {
    /// Make this folder in projects.dir and work there
    #[arg(long)]
    folder: Option<String>,
    /// Clone this repository into projects.dir and work there
    #[arg(long)]
    clone: Option<String>,
}

#[derive(Debug, clap::Args)]
pub struct BeginArgs {
    /// What to do, in the person's own words
    said: String,
    #[command(flatten)]
    place: Place,
    /// The agent for it. Defaults to the usual one
    #[arg(long, conflicts_with = "team")]
    on: Option<String>,
    /// A team for it, as JSON. That makes it a project
    #[arg(long)]
    team: Option<String>,
    /// The person lets the agents trust the folder
    #[arg(long)]
    trust: bool,
}

/// What was started: an agent, or a project with its id.
#[derive(Debug, Serialize)]
pub struct Begun {
    root: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    note: String,
}

/// The agent that work goes to when nobody picks one.
pub fn usual() -> Seat {
    let set = Lineup::usual().lead;
    let has = |on: &str| agent_session::harness_of(on).and_then(|h| agent_session::installed(&h)).is_ok();
    if has(&set.on) {
        return set;
    }
    let other = crate::board_screen::usable_harnesses().into_iter().next();
    other.and_then(|h| Seat::parse("lead", h).ok()).unwrap_or(set)
}

/// Where new folders and clones go.
pub fn new_folders_in() -> PathBuf {
    let home = dirs_next::home_dir().unwrap_or_default();
    match smooth_policy::settings::raw("projects.dir").filter(|v| !v.trim().is_empty()) {
        Some(d) => Path::new(d.trim())
            .strip_prefix("~")
            .map_or_else(|_| home.join(d.trim()), |rest| home.join(rest)),
        None => home.join("dev"),
    }
}

/// # Errors
/// Returns an error when the folder can't be made or the agent can't start.
pub async fn begin(mail: &Mail, me: &str, cwd: &Path, args: BeginArgs) -> Result<Begun> {
    let said = args.said.trim();
    if said.is_empty() {
        bail!("say what to work on");
    }
    // Before anything is made, so that a mistake leaves nothing behind.
    let store = agent_session::local(mail)?;
    let mut team: Option<Lineup> = args.team.as_deref().map(serde_json::from_str).transpose().context("read the team")?;
    let seat = args.on.as_deref().map_or_else(|| Ok(usual()), |on| Seat::parse("lead", on))?;
    if team.is_none() {
        agent_session::installed(&agent_session::harness_of(&seat.on)?)?;
    }

    let dir = place(&new_folders_in(), &args.place, cwd)?;
    if args.trust && agent_session::is_too_wide(&dir) {
        bail!("{} is too much to trust at once. Choose a folder inside it", dir.display());
    }

    if let Some(mut t) = team.take() {
        let pearls = PearlStore::init(&dir)?;
        t.dir = Some(dir);
        t.trust = args.trust;
        let t = project_team::settled(&pearls, t).await?;
        let project = crate::project::create(&pearls, &title(said), said)?;
        let started = async {
            project_team::choose(&pearls, &project, t).await?;
            crate::board::start(mail, &pearls, me, pearls.project_root(), &project.id, said, None).await
        };
        let note = match started.await {
            Ok(note) => note,
            Err(e) => {
                // Nobody asked for a project without an agent. The next try makes its own.
                let closed = PearlUpdate {
                    status: Some(smooth_pearls::PearlStatus::Closed),
                    ..PearlUpdate::default()
                };
                let _ = pearls.update(&project.id, &closed);
                return Err(e);
            }
        };
        return Ok(Begun {
            root: pearls.project().to_string(),
            agent: None,
            id: Some(project.id),
            note,
        });
    }

    let taken: HashSet<String> = store.list_agents()?.into_iter().map(|a| a.name).collect();
    let name = crate::board::agent_name(&title(said), &taken);
    let harness = agent_session::harness_of(&seat.on)?;
    let engine = agent_session::Engine {
        trust: args.trust,
        ..seat.engine()
    };
    let root = smooth_pearls::store::resolve_project_root(&dir);
    agent_session::start_in_background(store, &name, &harness, &engine, dir, said)?;
    Ok(Begun {
        root: root.display().to_string(),
        note: format!("started {name} on {}", seat.runs_on()),
        agent: Some(name),
        id: None,
    })
}

/// The first sentence, short enough for a list.
fn title(said: &str) -> String {
    let line = said.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    let line = line.trim_start_matches(['#', '-', '*', ' ']);
    let end = [". ", "! ", "? ", ": ", "; "].iter().filter_map(|s| line.find(s)).filter(|i| *i > 8).min();
    one_line(end.map_or(line, |i| &line[..i]).trim_end_matches(['.', '!', ':', ';']), TITLE_CHARS)
}

fn place(parent: &Path, want: &Place, cwd: &Path) -> Result<PathBuf> {
    match (&want.folder, &want.clone) {
        (Some(name), _) => new_folder(parent, name),
        (_, Some(from)) => clone(parent, from, CLONE_LIMIT),
        _ => Ok(cwd.canonicalize()?),
    }
}

/// One plain name: it must not lead out of `parent`.
fn plain(name: &str) -> Result<&str> {
    let name = name.trim();
    let is_one = matches!(Path::new(name).components().collect::<Vec<_>>()[..], [Component::Normal(_)]);
    if !is_one || name.starts_with(['.', '-', '~']) || name.len() > 100 || name.contains(['/', '\\', ':']) || name.chars().any(char::is_control) {
        bail!("'{name}' can't be a folder's name");
    }
    Ok(name)
}

fn new_folder(parent: &Path, name: &str) -> Result<PathBuf> {
    let name = plain(name)?;
    let dir = parent.join(name);
    if dir.exists() {
        // An earlier try that got no further than this may go on.
        let is_ours = std::fs::read_dir(&dir)?
            .flatten()
            .all(|e| [".git", "README.md"].iter().any(|n| e.file_name() == *n));
        if !is_ours {
            bail!("there is a folder {} already. Choose it instead, or use another name", dir.display());
        }
    }
    std::fs::create_dir_all(&dir).with_context(|| format!("can't make {}", dir.display()))?;
    if !dir.join(".git").exists() {
        let made = Command::new("git")
            .args(["init", "-q"])
            .current_dir(&dir)
            .stdin(Stdio::null())
            .output()
            .context("run git")?;
        if !made.status.success() {
            bail!("git init: {}", String::from_utf8_lossy(&made.stderr).trim());
        }
    }
    let readme = dir.join("README.md");
    if !readme.exists() {
        std::fs::write(readme, format!("# {name}\n"))?;
    }
    Ok(dir.canonicalize()?)
}

/// What to clone, and into which folder. `owner/repo` is GitHub's. Only addresses
/// of a server: git also takes ones that run a command or read this disk.
fn source(from: &str) -> Result<(String, String)> {
    let from = from.trim().trim_end_matches('/');
    let is_word = |s: &str| !s.is_empty() && !s.starts_with(['-', '.']) && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    let short = from.split_once('/').filter(|(o, r)| is_word(o) && is_word(r));
    let url = if short.is_some() {
        format!("https://github.com/{from}")
    } else if from.starts_with("github.com/") {
        format!("https://{from}")
    } else {
        from.to_string()
    };
    let is_server = url.starts_with("https://") || url.starts_with("ssh://") || url.starts_with("git@");
    if !is_server || url.contains("::") || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        bail!("'{from}' is not a repository. Write owner/repo, or an address that starts with https:// or git@");
    }
    let last = url.rsplit(['/', ':']).next().unwrap_or_default();
    let name = plain(last.strip_suffix(".git").unwrap_or(last))?.to_string();
    Ok((url, name))
}

fn clone(parent: &Path, from: &str, limit: Duration) -> Result<PathBuf> {
    let (url, name) = source(from)?;
    let dir = parent.join(&name);
    if dir.exists() {
        let origin = crate::board::git(&dir, &["remote", "get-url", "origin"]).unwrap_or_default();
        if source(origin.trim()).is_ok_and(|(u, _)| same(&u, &url)) {
            return Ok(dir.canonicalize()?);
        }
        bail!("there is a folder {} already. Choose it instead", dir.display());
    }
    std::fs::create_dir_all(parent).with_context(|| format!("can't make {}", parent.display()))?;
    let half = tempfile::Builder::new().prefix(".cloning-").tempdir_in(parent)?;
    fetch(&url, &half.path().join(&name), limit)?;
    // Whole or not at all: a half-made folder would pass for the repository.
    std::fs::rename(half.path().join(&name), &dir)?;
    Ok(dir.canonicalize()?)
}

fn same(a: &str, b: &str) -> bool {
    let plain = |u: &str| {
        let u = u.trim_end_matches(".git").to_lowercase();
        let u = u.trim_start_matches("https://").trim_start_matches("ssh://");
        u.rsplit_once('@').map_or(u, |(_, r)| r).replace(':', "/")
    };
    plain(a) == plain(b)
}

fn fetch(url: &str, into: &Path, limit: Duration) -> Result<()> {
    let errors = tempfile::NamedTempFile::new()?;
    let mut git = Command::new("git")
        .args(["clone", "-q", "--", url])
        .arg(into)
        // Nobody is there to type a password or to say yes to a host.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_SSH_COMMAND", "ssh -oBatchMode=yes")
        .env("GIT_ALLOW_PROTOCOL", "https:ssh")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(errors.reopen()?)
        .spawn()
        .context("run git")?;
    let until = Instant::now() + limit;
    let status = loop {
        if let Some(s) = git.try_wait()? {
            break s;
        }
        if Instant::now() > until {
            let _ = git.kill();
            let _ = git.wait();
            bail!(
                "cloning took over {} minutes. Clone it in a terminal, then choose its folder",
                limit.as_secs().div_ceil(60)
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    if !status.success() {
        let said = std::fs::read_to_string(errors.path()).unwrap_or_default();
        let last = said.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("git failed").trim();
        bail!("can't clone it: {}", last.trim_start_matches("fatal: "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_is_the_first_sentence() {
        for (said, want) in [
            ("Build a weekly PDF. Flag accounts up 25%.", "Build a weekly PDF"),
            ("\n# Fix login\nIt is slow", "Fix login"),
            ("Hi. Make the search faster", "Hi. Make the search faster"),
            ("make v2.0 the default", "make v2.0 the default"),
        ] {
            assert_eq!(title(said), want);
        }
        assert!(title(&"word ".repeat(40)).chars().count() <= TITLE_CHARS);
    }

    #[test]
    fn a_new_folder_is_a_repository_inside_its_parent() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("dev");
        let made = new_folder(&parent, " recipe scaler ").unwrap();
        assert_eq!(made, parent.join("recipe scaler").canonicalize().unwrap());
        assert!(made.join(".git").is_dir());
        assert_eq!(std::fs::read_to_string(made.join("README.md")).unwrap(), "# recipe scaler\n");
        assert_eq!(new_folder(&parent, "recipe scaler").unwrap(), made, "a second try goes on with it");

        std::fs::write(made.join("main.rs"), "").unwrap();
        assert!(new_folder(&parent, "recipe scaler").unwrap_err().to_string().contains("already"));
        for bad in ["", "..", ".", "../x", "/etc", "a/b", "-rf", ".ssh", "~", "a\nb", "a\\b", "c:x"] {
            assert!(new_folder(&parent, bad).is_err(), "{bad:?}");
        }
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1, "nothing was made outside");
    }

    #[test]
    fn only_a_servers_address_is_cloned() {
        let ok = |from| source(from).unwrap();
        let hub = |s: &str| (format!("https://github.com/{s}"), "smooth".to_string());
        assert_eq!(ok("SmooAI/smooth"), hub("SmooAI/smooth"));
        assert_eq!(ok("github.com/SmooAI/smooth/"), hub("SmooAI/smooth"));
        assert_eq!(ok("https://github.com/SmooAI/smooth.git").1, "smooth");
        assert_eq!(ok("git@github.com:SmooAI/smooth.git").1, "smooth");
        assert_eq!(ok("ssh://git@host/x/smooth").1, "smooth");
        for bad in [
            "",
            "smooth",
            "ext::sh -c id",
            "https://x::y/z",
            "file:///etc",
            "/etc/x",
            "../x",
            "--upload-pack=id",
            "-u/x",
            "http://h/x",
            "git@h:x --y",
            "https://h/..",
            "https://h/x\ny",
        ] {
            assert!(source(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_clone_that_is_there_is_used_and_another_folder_is_not() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = new_folder(tmp.path(), "smooth").unwrap();
        let get = |from| clone(tmp.path(), from, Duration::from_secs(1));
        assert!(get("SmooAI/smooth").unwrap_err().to_string().contains("already"));
        let set = Command::new("git")
            .args(["remote", "add", "origin", "git@github.com:SmooAI/smooth.git"])
            .current_dir(&dir)
            .status();
        assert!(set.unwrap().success());
        assert_eq!(get("smooai/smooth").unwrap(), dir);
        assert!(get("other/smooth").is_err());
    }

    #[test]
    fn a_failed_clone_leaves_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        // Refused at once; the limit is for a CI machine that stands still.
        let e = clone(tmp.path(), "https://127.0.0.1:1/x/y", Duration::from_secs(180)).unwrap_err().to_string();
        assert!(e.starts_with("can't clone it: "), "{e}");
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
    }
}
