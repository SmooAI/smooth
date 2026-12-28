//! What a folder's page says without anybody filling it in: what it is, where
//! things stand, and the files that were made there. From its README, its git
//! state, its pearls' checkpoints and its agents' logs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context as _, Result};
use base64::Engine as _;
use chrono::{DateTime, Utc};
use serde::Serialize;
use smooth_pearls::team_store::one_line;
use smooth_pearls::{PearlQuery, PearlStatus, PearlStore};

use crate::agent_work::is_for_people;
use crate::board::{ago, git};
use crate::mail_roster::{Dirs, Entry};
use crate::pearls_handoff::parse_checkpoints;

const COMMITS: usize = 5;
const FILES: usize = 30;
/// Pearls whose checkpoints are read, the last changed first.
const PEARLS_READ: usize = 40;
/// Reading a long log for the first time takes a while. What is not read in this
/// time is read at a later look.
const READING: Duration = Duration::from_secs(6);
/// GitHub may be slow, or away.
const ASKING_GITHUB: Duration = Duration::from_secs(4);
/// The phone takes messages up to 8 MB, and base64 makes a file a third bigger.
const FILE_SENT: u64 = 5 * 1024 * 1024;

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Page {
    /// One line on what this is.
    pub about: String,
    pub branch: Option<String>,
    /// Files with changes that are not committed.
    pub changed: usize,
    /// Its repository on the web.
    pub link: Option<String>,
    pub pull: Option<Pull>,
    pub stands: Option<Stand>,
    pub commits: Vec<Commit>,
    pub files: Vec<File>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Pull {
    pub number: u64,
    pub title: String,
    pub url: String,
    /// `open`, `merged`, `closed`.
    pub state: String,
}

/// The last thing said about how it goes.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Stand {
    pub text: String,
    pub next: Option<String>,
    /// The agent or the pearl it comes from.
    pub from: String,
    pub ago: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Commit {
    pub title: String,
    pub by: String,
    pub ago: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct File {
    pub path: String,
    /// Its path inside the folder.
    pub name: String,
    /// The agent that wrote it, if one did.
    pub by: Option<String>,
    pub ago: String,
    pub size: u64,
}

/// An agent that works or worked in the folder, and where.
pub struct Here<'a> {
    pub agent: &'a Entry,
    pub place: PathBuf,
}

/// `here`: the last to speak first.
pub fn page(root: &Path, pearls: Option<&PearlStore>, here: &[Here], dirs: &Dirs, now: DateTime<Utc>) -> Page {
    let status = git(root, &["status", "--porcelain", "--branch", "-z"]);
    let branch = status.as_deref().and_then(branch_of);
    let link = git(root, &["remote", "get-url", "origin"]).and_then(|r| web_link(r.trim()));
    Page {
        about: about(root),
        changed: status.as_deref().map_or(0, |s| changed(s).len()),
        pull: branch
            .as_deref()
            .filter(|b| !matches!(*b, "main" | "master") && link.as_deref().is_some_and(|l| l.starts_with("https://github.com/")))
            .and_then(|b| pull(root, b)),
        branch,
        link,
        stands: stands(pearls, here, now),
        commits: commits(root, now),
        files: files(root, here, dirs, now),
    }
}

/// A file of the page, for a device that can't open it itself. Only one that the
/// page lists: the path comes from outside.
pub fn file(root: &Path, here: &[Here], dirs: &Dirs, path: &str) -> Result<String> {
    let known = found(root, here, dirs);
    anyhow::ensure!(known.iter().any(|(p, _)| p == Path::new(path)), "that file is not here any more");
    let size = std::fs::metadata(path).context("that file is not here any more")?.len();
    anyhow::ensure!(
        size <= FILE_SENT,
        "This file is {} MB, too big to send to a phone. Open it on the Mac.",
        size / 1024 / 1024
    );
    let data = base64::engine::general_purpose::STANDARD.encode(std::fs::read(path)?);
    Ok(serde_json::json!({ "path": path, "data": data }).to_string())
}

/// The README's first sentence, else what the package says about itself.
fn about(root: &Path) -> String {
    let read = |name: &str| std::fs::read_to_string(root.join(name)).ok();
    if let Some(said) = ["README.md", "readme.md", "Readme.md"]
        .iter()
        .find_map(|n| read(n))
        .and_then(|r| first_words(&r))
    {
        return said;
    }
    if let Some(p) = read("package.json").and_then(|p| serde_json::from_str::<serde_json::Value>(&p).ok()) {
        if let Some(said) = p["description"].as_str().filter(|d| !d.trim().is_empty()) {
            return one_line(said);
        }
    }
    ["Cargo.toml", "pyproject.toml"]
        .iter()
        .filter_map(|n| read(n)?.parse::<toml::Table>().ok())
        .find_map(|t| Some(one_line(["package", "project"].iter().find_map(|k| t.get(*k)?.get("description")?.as_str())?)))
        .unwrap_or_default()
}

/// The first sentence of the first paragraph that is prose: not a heading, a
/// badge, a picture, HTML, a list or a table.
fn first_words(readme: &str) -> Option<String> {
    let mut in_code = false;
    let mut said = String::new();
    for line in readme.lines().map(str::trim) {
        if line.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        let is_prose = !in_code && !line.is_empty() && !line.starts_with(['#', '<', '!', '|', '-', '*', '=', '+']) && !line.starts_with("[!");
        // `**Bold** words` are prose, `* a list` is not.
        let is_prose = is_prose || (!in_code && line.starts_with("**"));
        match (is_prose, said.is_empty()) {
            (true, _) => {
                said.push_str(line.trim_start_matches("> "));
                said.push(' ');
            }
            (false, false) => break,
            (false, true) => {}
        }
    }
    let plain = plain(&said);
    let end = plain
        .char_indices()
        .find(|(i, c)| *c == '.' && plain[i + 1..].starts_with(' ') && *i > 20)
        .map(|(i, _)| i + 1);
    let mut one = plain[..end.unwrap_or(plain.len())].trim().to_string();
    if one.chars().count() > 200 {
        one = one.chars().take(199).collect::<String>().trim_end().to_string() + "…";
    }
    (!one.is_empty()).then_some(one)
}

/// Markdown without its marks: `**a**`, `` `b` `` and `[c](d)` become `a`, `b`, `c`.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find('[') {
        let link = rest[i..].find("](").and_then(|m| Some((i + m, i + m + rest[i + m..].find(')')?)));
        let Some((close, end)) = link else { break };
        out.push_str(&rest[..i]);
        out.push_str(&rest[i + 1..close]);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "")
}

/// `## main...origin/main [ahead 1]`, the first entry of `git status -z --branch`.
fn branch_of(status: &str) -> Option<String> {
    let line = status.split('\0').next()?.strip_prefix("## ")?;
    let line = line.strip_prefix("No commits yet on ").unwrap_or(line);
    let name = line.split("...").next()?.split(' ').next()?;
    (name != "HEAD").then(|| name.to_string())
}

/// Paths in `git status -z`. A renamed file's old name follows it.
fn changed(status: &str) -> Vec<&str> {
    let mut entries = status.split('\0').skip(1);
    let mut out = Vec::new();
    while let Some(e) = entries.next() {
        let (Some(mark), Some(path)) = (e.get(..2), e.get(3..)) else { continue };
        if mark.contains(['R', 'C']) {
            entries.next();
        }
        if !mark.contains('D') {
            out.push(path);
        }
    }
    out
}

/// Where a remote is on the web. A name and password in it are left out.
fn web_link(remote: &str) -> Option<String> {
    let rest = remote
        .strip_prefix("https://")
        .map(|r| r.rsplit_once('@').map_or(r, |(_, host)| host).to_string())
        .or_else(|| remote.strip_prefix("ssh://git@").map(ToString::to_string))
        .or_else(|| remote.strip_prefix("git@").map(|r| r.replacen(':', "/", 1)))?;
    Some(format!("https://{}", rest.trim_end_matches('/').trim_end_matches(".git")))
}

fn pull(root: &Path, branch: &str) -> Option<Pull> {
    let mut gh = Command::new("gh")
        .args(["pr", "view", branch, "--json", "number,title,url,state"])
        .current_dir(root)
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let until = Instant::now() + ASKING_GITHUB;
    while gh.try_wait().ok()?.is_none() {
        if Instant::now() > until {
            let _ = gh.kill();
            let _ = gh.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    pull_of(&gh.wait_with_output().ok()?.stdout)
}

fn pull_of(said: &[u8]) -> Option<Pull> {
    let v: serde_json::Value = serde_json::from_slice(said).ok()?;
    let text = |k: &str| v[k].as_str().map(ToString::to_string);
    Some(Pull {
        number: v["number"].as_u64()?,
        title: text("title")?,
        url: text("url").filter(|u| u.starts_with("https://"))?,
        state: text("state")?.to_lowercase(),
    })
}

fn commits(root: &Path, now: DateTime<Utc>) -> Vec<Commit> {
    let n = format!("-{COMMITS}");
    let log = git(root, &["log", &n, "--format=%ct%x09%an%x09%s"]).unwrap_or_default();
    log.lines()
        .filter_map(|l| {
            let mut parts = l.splitn(3, '\t');
            let at = DateTime::from_timestamp(parts.next()?.parse().ok()?, 0)?;
            Some(Commit {
                by: parts.next()?.to_string(),
                title: parts.next()?.to_string(),
                ago: ago(at, now),
            })
        })
        .collect()
}

/// The newest of what an agent said it is at and what was noted on a pearl.
fn stands(pearls: Option<&PearlStore>, here: &[Here], now: DateTime<Utc>) -> Option<Stand> {
    let noted = pearls.and_then(|p| last_checkpoint(p).ok().flatten());
    // By the age of the words: an agent busy now may have been summed up days ago.
    let written = |a: &Entry| a.summary_secs.max(a.idle_secs).max(0);
    let said = here
        .iter()
        .map(|h| h.agent)
        .filter(|a| !a.summary.trim().is_empty())
        .min_by_key(|a| written(a))
        .map(|a| {
            let at = now - chrono::Duration::seconds(written(a));
            (
                at,
                Stand {
                    text: a.summary.trim().to_string(),
                    next: None,
                    from: a.name.clone(),
                    ago: ago(at, now),
                },
            )
        });
    let noted = noted.map(|(at, text, next, from)| {
        (
            at,
            Stand {
                text,
                next,
                from,
                ago: ago(at, now),
            },
        )
    });
    noted.into_iter().chain(said).max_by_key(|(at, _)| *at).map(|(_, s)| s)
}

type Noted = (DateTime<Utc>, String, Option<String>, String);

fn last_checkpoint(pearls: &PearlStore) -> Result<Option<Noted>> {
    let mut recent = Vec::new();
    for status in [PearlStatus::InProgress, PearlStatus::Closed] {
        recent.extend(pearls.list(&PearlQuery::new().with_status(status).with_limit(0))?);
    }
    recent.sort_by_key(|p| std::cmp::Reverse(p.updated_at));
    let mut last: Option<Noted> = None;
    for p in recent.iter().take(PEARLS_READ) {
        for cp in parse_checkpoints(&pearls.get_comments(&p.id)?) {
            let Some(note) = cp.note.filter(|n| !cp.auto && !n.trim().is_empty()) else {
                continue;
            };
            if last.as_ref().is_none_or(|(at, ..)| cp.at > *at) {
                last = Some((cp.at, note.trim().to_string(), cp.handoff.next, one_line(&p.title)));
            }
        }
    }
    Ok(last)
}

fn files(root: &Path, here: &[Here], dirs: &Dirs, now: DateTime<Utc>) -> Vec<File> {
    let mut all: Vec<(SystemTime, File)> = found(root, here, dirs)
        .into_iter()
        .filter_map(|(path, by)| {
            let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file() && m.len() > 0)?;
            let written = meta.modified().ok()?;
            let inside = here.iter().map(|h| h.place.as_path()).chain([root]).find_map(|r| path.strip_prefix(r).ok());
            let name = inside.map_or_else(|| path.file_name().unwrap_or_default().into(), Path::to_path_buf);
            Some((
                written,
                File {
                    name: name.to_string_lossy().into_owned(),
                    path: path.to_string_lossy().into_owned(),
                    by,
                    ago: ago(written.into(), now),
                    size: meta.len(),
                },
            ))
        })
        .collect();
    all.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.path.cmp(&b.1.path)));
    // The same file in several worktrees: the last one written.
    let mut names = std::collections::HashSet::new();
    all.retain(|(_, f)| names.insert(f.name.clone()));
    all.into_iter().map(|(_, f)| f).take(FILES).collect()
}

/// Every document made here, and by whom: what agents wrote with their tools, and
/// what is new or changed on disk, however it got there.
fn found(root: &Path, here: &[Here], dirs: &Dirs) -> HashMap<PathBuf, Option<String>> {
    let mut out: HashMap<PathBuf, Option<String>> = HashMap::new();
    let started = Instant::now();
    let mut places: Vec<&Path> = vec![root];
    for h in here {
        if !places.contains(&h.place.as_path()) && h.place.is_dir() {
            places.push(&h.place);
        }
        let Some(session) = h.agent.session.as_deref().filter(|s| crate::mail_delivery::is_safe_id(s)) else {
            continue;
        };
        if started.elapsed() > READING {
            continue;
        }
        for f in crate::agent_work::of(dirs, &h.agent.harness, session, &h.place).files() {
            out.entry(f.clone()).or_insert_with(|| Some(h.agent.name.clone()));
        }
    }
    for place in places {
        for f in new_in(place) {
            if is_for_people(&f) {
                out.entry(f).or_insert(None);
            }
        }
    }
    out.retain(|p, _| p.is_file());
    out
}

/// The checkout `place` is in, spelled the way `place` is: git has its own way on
/// Windows, and one path must match the other.
fn git_top(place: &Path) -> Option<PathBuf> {
    let below = git(place, &["rev-parse", "--show-prefix"])?;
    let depth = below.trim_end_matches(['\n', '\r']).split('/').filter(|p| !p.is_empty()).count();
    if let Some(top) = place.ancestors().nth(depth).filter(|t| t.join(".git").exists()) {
        return Some(top.to_path_buf());
    }
    // `place` is a link into a checkout.
    let top = git(place, &["rev-parse", "--show-toplevel"])?;
    Some(top.trim_end_matches(['\n', '\r']).into())
}

/// Files that are not committed or that this branch changed. In a folder without
/// git, the ones written in the last two weeks.
fn new_in(place: &Path) -> Vec<PathBuf> {
    let Some(top) = git_top(place) else {
        return lately(place);
    };
    let in_top = |p: &str| top.join(p.split('/').collect::<PathBuf>());
    let mut out: Vec<PathBuf> = git(place, &["status", "--porcelain", "--branch", "-uall", "-z"])
        .iter()
        .flat_map(|s| changed(s))
        .map(in_top)
        .collect();
    let base = ["origin/HEAD", "main", "master"].iter().find_map(|m| git(place, &["merge-base", "HEAD", m]));
    if let Some(diff) = base.and_then(|b| git(place, &["diff", "--name-only", "--diff-filter=AMR", "-z", b.trim(), "HEAD"])) {
        out.extend(diff.split('\0').filter(|p| !p.is_empty()).map(in_top));
    }
    out
}

fn lately(place: &Path) -> Vec<PathBuf> {
    let since = SystemTime::now() - Duration::from_secs(14 * 86_400);
    let mut out = Vec::new();
    let mut dirs = vec![(place.to_path_buf(), 0)];
    let mut looked = 0;
    while let Some((dir, depth)) = dirs.pop() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            looked += 1;
            // Somebody's whole disk is no project.
            if looked > 5000 {
                return out;
            }
            let (Ok(kind), path) = (e.file_type(), e.path()) else { continue };
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if kind.is_dir() && depth < 3 && e.file_name() != "node_modules" {
                dirs.push((path, depth + 1));
            } else if kind.is_file() && e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t > since) {
                out.push(path);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(dir: &Path, args: &[&str]) {
        let who = ["-c", "user.name=Ada", "-c", "user.email=a@b.c", "-c", "commit.gpgsign=false"];
        let done = Command::new("git").arg("-C").arg(dir).args(who).args(args).output().unwrap();
        assert!(done.status.success(), "{args:?}: {}", String::from_utf8_lossy(&done.stderr));
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn agent(name: &str, summary: &str, idle_secs: i64) -> Entry {
        Entry {
            name: name.into(),
            harness: "claude-code".into(),
            model: None,
            title: String::new(),
            summary: summary.into(),
            place: String::new(),
            ago: String::new(),
            is_working: false,
            is_quiet: true,
            is_closed: false,
            has_terminal: false,
            needs_summary: false,
            idle_secs,
            summary_secs: idle_secs,
            session: None,
        }
    }

    fn no_home(tmp: &Path) -> Dirs {
        Dirs {
            home: tmp.join("home"),
            sessions: tmp.join("sessions"),
        }
    }

    #[test]
    fn a_readme_says_what_it_is_in_its_first_sentence() {
        for (readme, want) in [
            (
                "# Hearth\n\n[![ci](a)](b)\n<p align=\"center\">x</p>\n\n**Hearth** bills by [usage](https://a.b) with `Stripe`. More here.\n",
                "Hearth bills by usage with Stripe.",
            ),
            ("# x\n```\ncode\n```\n- a list\n\nTwo lines\nof one thought", "Two lines of one thought"),
            ("> Quoted words.\n", "Quoted words."),
        ] {
            assert_eq!(first_words(readme).as_deref(), Some(want));
        }
        assert_eq!(first_words("# Only a title\n"), None);
        assert_eq!(first_words(&"é".repeat(500)).unwrap().chars().count(), 200);
    }

    #[test]
    fn without_a_readme_the_package_says_it() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(about(tmp.path()), "");
        write(&tmp.path().join("Cargo.toml"), "[package]\nname = \"a\"\ndescription = \"From Cargo\"");
        assert_eq!(about(tmp.path()), "From Cargo");
        write(&tmp.path().join("package.json"), r#"{"description":"From npm"}"#);
        assert_eq!(about(tmp.path()), "From npm");
    }

    #[test]
    fn a_remote_becomes_a_link_without_its_password() {
        for (remote, want) in [
            ("git@github.com:hearth/billing.git", "https://github.com/hearth/billing"),
            ("https://me:secret@github.com/hearth/billing.git", "https://github.com/hearth/billing"),
            ("ssh://git@github.com/hearth/billing", "https://github.com/hearth/billing"),
        ] {
            assert_eq!(web_link(remote).as_deref(), Some(want));
        }
        assert_eq!(web_link("/some/folder"), None);
    }

    #[test]
    fn git_status_is_read_with_renames_and_deletions() {
        let s = "## fix...origin/fix [ahead 1]\0 M a b.md\0R  new.md\0old.md\0 D gone.md\0?? c.pdf\0";
        assert_eq!(branch_of(s).as_deref(), Some("fix"));
        assert_eq!(changed(s), ["a b.md", "new.md", "c.pdf"]);
        assert_eq!(branch_of("## No commits yet on main\0").as_deref(), Some("main"));
        assert_eq!(branch_of("## HEAD (no branch)\0"), None);
    }

    #[test]
    fn a_pull_request_links_only_to_the_web() {
        let p = pull_of(br#"{"number":142,"title":"Credits","url":"https://github.com/h/b/pull/142","state":"OPEN"}"#).unwrap();
        assert_eq!((p.number, p.state.as_str()), (142, "open"));
        assert_eq!(pull_of(br#"{"number":1,"title":"x","url":"file:///etc","state":"OPEN"}"#), None);
        assert_eq!(pull_of(b""), None);
    }

    #[test]
    fn a_page_fills_itself_in() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap().join("repo");
        write(&root.join("README.md"), "Bills people.");
        run(&root, &["init", "-q", "-b", "main"]);
        run(&root, &["add", "."]);
        run(&root, &["commit", "-qm", "Start"]);
        // An agent's own checkout, with one file committed there and one not.
        let tree = tmp.path().canonicalize().unwrap().join("tree");
        // Git on Windows can't make a folder at the long form of a path.
        let short = tree.to_str().unwrap().trim_start_matches(r"\\?\");
        run(&root, &["worktree", "add", "-q", "-b", "fix", short]);
        write(&tree.join("docs/plan.md"), "plan");
        run(&tree, &["add", "."]);
        run(&tree, &["commit", "-qm", "Plan"]);
        write(&tree.join("audit.pdf"), "%PDF");
        write(&tree.join("main.rs"), "fn main() {}");

        let ada = agent("ada", "Halfway there", 60);
        let here = [Here {
            agent: &ada,
            place: tree.clone(),
        }];
        let dirs = no_home(tmp.path());
        let p = page(&root, None, &here, &dirs, Utc::now());
        assert_eq!((p.about.as_str(), p.branch.as_deref(), p.changed), ("Bills people.", Some("main"), 0));
        assert_eq!(p.commits.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["Start"]);
        assert_eq!(p.stands.unwrap().text, "Halfway there");
        let mut names: Vec<_> = p.files.iter().map(|f| f.name.replace('\\', "/")).collect();
        names.sort_unstable();
        assert_eq!(names, ["audit.pdf", "docs/plan.md"], "from the worktree, and no code");

        assert_eq!(git_top(&tree.join("docs")), Some(tree.clone()));

        let pdf = tree.join("audit.pdf");
        let sent: serde_json::Value = serde_json::from_str(&file(&root, &here, &dirs, pdf.to_str().unwrap()).unwrap()).unwrap();
        assert_eq!(sent["data"], "JVBERg==");
        // As text: Windows takes the dots out of a joined path.
        let dots = format!("{}/docs/../audit.pdf", tree.display());
        for no in [tree.join("main.rs").to_str().unwrap(), "/etc/passwd", &dots] {
            assert!(file(&root, &here, &dirs, no).is_err(), "{no} is not on the page");
        }
        std::fs::write(&pdf, vec![b'x'; FILE_SENT as usize + 1]).unwrap();
        let said = file(&root, &here, &dirs, pdf.to_str().unwrap()).unwrap_err().to_string();
        assert!(said.contains("too big"), "{said}");
    }

    #[test]
    fn a_folder_without_git_has_its_newest_files() {
        let tmp = tempfile::tempdir().unwrap();
        write(&tmp.path().join("letters/draft.pdf"), "%PDF");
        write(&tmp.path().join(".hidden/a.md"), "x");
        let old = tmp.path().join("old.md");
        write(&old, "x");
        let f = std::fs::File::options().write(true).open(&old).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(30 * 86_400)).unwrap();
        assert_eq!(lately(tmp.path()), [tmp.path().join("letters/draft.pdf")]);
    }

    #[test]
    fn the_newest_word_says_where_things_stand() {
        let tmp = tempfile::tempdir().unwrap();
        let store = PearlStore::open_with_db(&tmp.path().join("pearls.db"), tmp.path()).unwrap();
        let p = store
            .create(&smooth_pearls::NewPearl {
                title: "Credits".into(),
                description: String::new(),
                pearl_type: smooth_pearls::PearlType::Task,
                priority: smooth_pearls::Priority::Medium,
                assigned_to: None,
                parent_id: None,
                labels: vec![],
            })
            .unwrap();
        store
            .update(
                &p.id,
                &smooth_pearls::PearlUpdate {
                    status: Some(PearlStatus::InProgress),
                    ..Default::default()
                },
            )
            .unwrap();
        let opts = |note: &str, auto| crate::pearls_handoff::CheckpointOpts {
            note: Some(note.into()),
            next: Some("Ship it".into()),
            auto,
            session_id: None,
        };
        crate::pearls_handoff::checkpoint(&store, &p.id, tmp.path(), &opts("Queue merged", false)).unwrap();
        crate::pearls_handoff::checkpoint(&store, &p.id, tmp.path(), &opts("by a machine", true)).unwrap();
        let old = agent("ada", "Old news", 3_600);
        let here = [Here {
            agent: &old,
            place: tmp.path().into(),
        }];
        let s = stands(Some(&store), &here, Utc::now()).unwrap();
        assert_eq!(
            (s.text.as_str(), s.next.as_deref(), s.from.as_str()),
            ("Queue merged", Some("Ship it"), "Credits")
        );
        assert_eq!(stands(None, &here, Utc::now()).unwrap().from, "ada");
        assert_eq!(stands(None, &[], Utc::now()), None);

        // Busy a minute ago, but what is written about it is from yesterday.
        let mut busy = agent("bob", "Released 1.0", 60);
        busy.summary_secs = 86_400;
        let place = || tmp.path().into();
        let here = [Here { agent: &busy, place: place() }, Here { agent: &old, place: place() }];
        assert_eq!(stands(None, &here, Utc::now()).unwrap().from, "ada");
        assert_eq!(stands(None, &here[..1], Utc::now()).unwrap().ago, "1d");
    }
}
