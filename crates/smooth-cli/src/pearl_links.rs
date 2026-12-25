//! `th pearls link`, `th pearls projects` and `th pearls graph`: how pearls and
//! projects belong together, across every project on this machine.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::Subcommand;
use owo_colors::OwoColorize;
use serde::Deserialize;
use smooth_pearls::links::{LinkImport, LinkKind, LinkedPearl, PearlGraph, PearlLink, ProjectPlace};
use smooth_pearls::{PearlStatus, PearlStore};

#[derive(Subcommand)]
pub enum LinkCommands {
    /// Say how one pearl belongs to another
    ///
    /// KIND is part-of, follows, duplicate or related. The pearls can be in
    /// different projects. A link never holds a pearl back; for work that must
    /// wait there is `th pearls dep add`.
    Add {
        from: String,
        #[arg(value_name = "KIND", value_parser = kind)]
        kind: LinkKind,
        to: String,
        /// The reason, in one sentence
        #[arg(long, default_value = "")]
        why: String,
    },
    /// Unlink two pearls, whichever way round
    #[command(visible_alias = "rm")]
    Remove { a: String, b: String },
    /// Everything a pearl is linked to
    List {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Add many links from files, one JSON object a line
    ///
    /// Each line is {"from", "to", "kind", "why", "sure"}. `sure` goes from 1 (a
    /// guess) to 3 (certain). Links that make no sense are left out and listed.
    Import {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// What to call this import, to undo it later
        #[arg(long)]
        name: String,
        /// Leave out links less sure than this
        #[arg(long, default_value_t = 2)]
        min_sure: u8,
        /// Say what would be added, and add nothing
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
    },
    /// Remove every link an import added
    Undo { name: String },
}

#[derive(Subcommand)]
pub enum ProjectsCommands {
    /// Name a project, or say what it is part of
    Set {
        /// Its folder, or group:<word> for a group without one
        project: String,
        #[arg(long)]
        name: Option<String>,
        /// Name or folder of the bigger project, or `none`
        #[arg(long)]
        part_of: Option<String>,
    },
    /// Set many from a JSON list of {"path", "name", "partOf"}
    Import { file: PathBuf },
}

fn kind(s: &str) -> Result<LinkKind, String> {
    LinkKind::parse(s).ok_or_else(|| {
        if s.eq_ignore_ascii_case("blocks") {
            "a pearl that must wait for another: th pearls dep add <pearl> <what it waits for>".into()
        } else {
            format!("one of {}", LinkKind::ALL.map(LinkKind::as_str).join(", "))
        }
    })
}

pub fn run(store: &PearlStore, cmd: LinkCommands) -> Result<()> {
    match cmd {
        LinkCommands::Add { from, kind, to, why } => {
            store.add_link(&PearlLink {
                from: from.clone(),
                to: to.clone(),
                kind,
                why,
            })?;
            anstream::println!("{} {from} {} {to}", "✓".green().bold(), kind.words(true));
        }
        LinkCommands::Remove { a, b } => {
            if store.remove_link(&a, &b)? {
                anstream::println!("{} {a} and {b} are not linked any more", "✓".green().bold());
            } else {
                anstream::println!("{a} and {b} were not linked.");
            }
        }
        LinkCommands::List { id, json } => {
            let links = store.links_of(&id)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&links)?);
            } else if links.is_empty() {
                anstream::println!("{id} has no links.");
            } else {
                anstream::print!("{}", lines(&links));
            }
        }
        LinkCommands::Import {
            files,
            name,
            min_sure,
            dry_run,
            json,
        } => {
            let (links, unsure) = read(&files, min_sure)?;
            let done = store.import_links(&links, &name, dry_run)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&done)?);
            } else {
                anstream::print!("{}", report(&done, unsure, &name, dry_run));
            }
        }
        LinkCommands::Undo { name } => match store.undo_links(&name)? {
            0 => anstream::println!("No links came from an import called {name}."),
            n => anstream::println!("{} Removed the {n} links that {name} added", "✓".green().bold()),
        },
    }
    Ok(())
}

#[derive(Deserialize)]
struct Line {
    from: String,
    to: String,
    kind: String,
    #[serde(default)]
    why: String,
    #[serde(default = "certain")]
    sure: u8,
}

const fn certain() -> u8 {
    3
}

/// The links in these files, and how many were not sure enough.
fn read(files: &[PathBuf], min_sure: u8) -> Result<(Vec<PearlLink>, usize)> {
    let mut links = Vec::new();
    let mut unsure = 0;
    for file in files {
        let text = std::fs::read_to_string(file).with_context(|| format!("read {}", file.display()))?;
        for (n, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            let at = || format!("{} line {}", file.display(), n + 1);
            let line: Line = serde_json::from_str(line).with_context(at)?;
            if line.sure < min_sure {
                unsure += 1;
                continue;
            }
            links.push(PearlLink {
                kind: kind(&line.kind).map_err(anyhow::Error::msg).with_context(at)?,
                from: line.from,
                to: line.to,
                why: line.why,
            });
        }
    }
    Ok((links, unsure))
}

fn report(done: &LinkImport, unsure: usize, name: &str, dry_run: bool) -> String {
    let mut out = format!(
        "{} {} {}\n",
        if dry_run { "Would add" } else { "Added" },
        done.total(),
        if done.total() == 1 { "link" } else { "links" }
    );
    for (kind, n) in &done.added {
        let _ = writeln!(out, "  {n:>5}  {kind}");
    }
    if done.existing > 0 {
        let _ = writeln!(out, "Left alone: {} pairs that are linked already", done.existing);
    }
    if unsure > 0 {
        let _ = writeln!(out, "Left out: {unsure} that were not sure enough");
    }
    if !done.refused.is_empty() {
        let _ = writeln!(out, "Refused: {}", done.refused.len());
        for (link, why) in done.refused.iter().take(10) {
            let _ = writeln!(out, "  {} {} {}: {why}", link.from, link.kind.as_str(), link.to);
        }
        if done.refused.len() > 10 {
            let _ = writeln!(out, "  and {} more (--json lists all)", done.refused.len() - 10);
        }
    }
    if !dry_run && done.total() > 0 {
        let _ = writeln!(out, "To take them back: th pearls link undo {name}");
    }
    out
}

/// A pearl's links, one a line.
pub fn lines(links: &[LinkedPearl]) -> String {
    let mut out = String::new();
    for l in links {
        let mark = PearlStatus::from_str_loose(&l.status).unwrap_or(PearlStatus::Open);
        let _ = writeln!(out, "  {:<11} {mark} {} {}", l.kind.words(l.from_here), l.title, l.id.dimmed());
    }
    out
}

pub fn projects(store: &PearlStore, cmd: Option<ProjectsCommands>, json: bool) -> Result<()> {
    match cmd {
        None => {
            let graph = store.graph()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&graph.projects)?);
                return Ok(());
            }
            anstream::print!("{}", tree(&graph));
            let shown: HashSet<&str> = graph.projects.iter().map(|p| p.path.as_str()).collect();
            let registry = smooth_pearls::Registry::load()?;
            for p in registry.list() {
                let path = p.path.to_string_lossy();
                if !shown.contains(path.as_ref()) {
                    anstream::println!("  {} {}", p.name, format!("no pearls yet  {path}").dimmed());
                }
            }
        }
        Some(ProjectsCommands::Set { project, name, part_of }) => {
            let graph = store.graph()?;
            let place = place(&graph, &project, name, part_of)?;
            let mut new = vec![place];
            // The bigger project may never have been named itself.
            if let Some(whole) = new[0].part_of.clone() {
                if !store.project_places()?.iter().any(|p| p.path == whole) {
                    let name = graph.projects.iter().find(|p| p.path == whole).map(|p| p.name.clone());
                    new.push(ProjectPlace {
                        name: name.unwrap_or_else(|| whole.clone()),
                        path: whole,
                        part_of: None,
                    });
                }
            }
            store.set_project_places(&new)?;
            anstream::print!("{}", tree(&store.graph()?));
        }
        Some(ProjectsCommands::Import { file }) => {
            let text = std::fs::read_to_string(&file).with_context(|| format!("read {}", file.display()))?;
            let places: Vec<ProjectPlace> = serde_json::from_str(&text).with_context(|| format!("{} is not a list of projects", file.display()))?;
            store.set_project_places(&places)?;
            anstream::print!("{}", tree(&store.graph()?));
        }
    }
    Ok(())
}

/// The path a person means by a name, a folder or `group:<word>`.
fn path_of(graph: &PearlGraph, said: &str) -> Result<String> {
    if let Some(p) = graph.projects.iter().find(|p| p.path == said || p.name.eq_ignore_ascii_case(said)) {
        return Ok(p.path.clone());
    }
    if said.starts_with("group:") {
        return Ok(said.into());
    }
    if Path::new(said).is_dir() {
        return Ok(smooth_pearls::resolve_project_root(Path::new(said)).to_string_lossy().into_owned());
    }
    bail!("no project called {said}. See them all: th pearls projects")
}

fn place(graph: &PearlGraph, project: &str, name: Option<String>, part_of: Option<String>) -> Result<ProjectPlace> {
    let path = path_of(graph, project)?;
    let now = graph.projects.iter().find(|p| p.path == path);
    let was_part_of = now
        .and_then(|p| p.part_of.as_ref())
        .and_then(|w| graph.projects.iter().find(|p| &p.name == w))
        .map(|p| p.path.clone());
    Ok(ProjectPlace {
        name: name
            .or_else(|| now.map(|p| p.name.clone()))
            .unwrap_or_else(|| path.trim_start_matches("group:").rsplit(['/', '\\']).next().unwrap_or(&path).to_string()),
        part_of: match part_of.as_deref() {
            None => was_part_of,
            Some("none") => None,
            Some(said) => Some(path_of(graph, said)?),
        },
        path,
    })
}

/// Projects under what they are part of, the ones with the most pearls first.
fn tree(graph: &PearlGraph) -> String {
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for p in &graph.pearls {
        *count.entry(p.project.as_str()).or_default() += 1;
    }
    let mut out = format!("{}\n", "You".bold());
    branch(graph, &count, None, 1, &mut out);
    out
}

fn branch(graph: &PearlGraph, count: &BTreeMap<&str, usize>, whole: Option<&str>, depth: usize, out: &mut String) {
    let mut here: Vec<_> = graph.projects.iter().filter(|p| p.part_of.as_deref() == whole).collect();
    here.sort_by_key(|p| (std::cmp::Reverse(count.get(p.name.as_str()).copied().unwrap_or(0)), p.name.clone()));
    for p in here {
        let n = count.get(p.name.as_str()).copied().unwrap_or(0);
        let how_many = match n {
            0 => String::new(),
            1 => "1 pearl  ".into(),
            n => format!("{n} pearls  "),
        };
        let _ = writeln!(out, "{}{} {}", "  ".repeat(depth), p.name, format!("{how_many}{}", p.path).dimmed());
        branch(graph, count, Some(&p.name), depth + 1, out);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use smooth_pearls::{NewPearl, PearlType, Priority};

    fn store() -> (tempfile::TempDir, PearlStore) {
        let tmp = tempfile::tempdir().unwrap();
        let store = PearlStore::open_with_db(&tmp.path().join("pearls.db"), &tmp.path().join("app")).unwrap();
        (tmp, store)
    }

    fn pearl(store: &PearlStore, title: &str) -> String {
        store
            .create(&NewPearl {
                title: title.into(),
                description: String::new(),
                pearl_type: PearlType::Task,
                priority: Priority::Medium,
                assigned_to: None,
                parent_id: None,
                labels: vec![],
            })
            .unwrap()
            .id
    }

    #[test]
    fn a_kind_that_is_not_one_says_what_is() {
        assert_eq!(kind("part-of"), Ok(LinkKind::PartOf));
        assert!(kind("blocks").unwrap_err().contains("dep add"));
        assert!(kind("likes").unwrap_err().contains("follows"));
    }

    #[test]
    fn files_are_read_and_guesses_left_out() {
        let (tmp, store) = store();
        let (a, b, c) = (pearl(&store, "a"), pearl(&store, "b"), pearl(&store, "c"));
        let file = tmp.path().join("l.jsonl");
        std::fs::write(
            &file,
            format!(
                "{{\"from\":\"{a}\",\"to\":\"{b}\",\"kind\":\"follows\",\"why\":\"x\",\"sure\":2}}\n\n{{\"from\":\"{a}\",\"to\":\"{c}\",\"kind\":\"related\",\"sure\":1}}\n{{\"from\":\"{c}\",\"to\":\"th-none00\",\"kind\":\"related\"}}\n"
            ),
        )
        .unwrap();
        let (links, unsure) = read(std::slice::from_ref(&file), 2).unwrap();
        assert_eq!((links.len(), unsure), (2, 1));
        let done = store.import_links(&links, "t", true).unwrap();
        let said = report(&done, unsure, "t", true);
        assert!(said.starts_with("Would add 1 link\n"), "{said}");
        assert!(said.contains("1 that were not sure enough") && said.contains("no pearl th-none00"), "{said}");
        assert!(!said.contains("undo"), "nothing to undo after a try");
        assert!(report(&done, 0, "t", false).contains("th pearls link undo t"));

        std::fs::write(&file, "{\"from\":\"a\",\"to\":\"b\",\"kind\":\"blocks\"}").unwrap();
        let err = format!("{:#}", read(&[file], 2).unwrap_err());
        assert!(err.contains("line 1") && err.contains("dep add"), "{err}");
    }

    #[test]
    fn a_link_reads_from_where_you_stand() {
        let (_t, store) = store();
        let (a, b) = (pearl(&store, "small"), pearl(&store, "big"));
        run(
            &store,
            LinkCommands::Add {
                from: a.clone(),
                kind: LinkKind::PartOf,
                to: b.clone(),
                why: String::new(),
            },
        )
        .unwrap();
        assert!(lines(&store.links_of(&a).unwrap()).contains("part of"));
        assert!(lines(&store.links_of(&b).unwrap()).contains("made of"));
    }

    #[test]
    fn projects_are_set_by_name_and_shown_under_what_they_are_part_of() {
        let (_t, store) = store();
        pearl(&store, "one");
        let set = |project: &str, name: Option<&str>, part_of: Option<&str>| {
            projects(
                &store,
                Some(ProjectsCommands::Set {
                    project: project.into(),
                    name: name.map(Into::into),
                    part_of: part_of.map(Into::into),
                }),
                false,
            )
        };
        set("group:work", Some("Work"), None).unwrap();
        set("app", Some("The App"), Some("work")).unwrap();
        let shown = tree(&store.graph().unwrap());
        assert!(shown.contains("\n  Work ") && shown.contains("\n    The App "), "{shown}");
        assert!(shown.contains("1 pearl "), "{shown}");

        set("the app", Some("App"), None).unwrap();
        assert!(tree(&store.graph().unwrap()).contains("\n    App "), "a new name keeps its place");
        set("app", None, Some("none")).unwrap();
        assert!(tree(&store.graph().unwrap()).contains("\n  App "));
        assert!(set("nobody", None, None).unwrap_err().to_string().contains("no project called nobody"));
    }
}
