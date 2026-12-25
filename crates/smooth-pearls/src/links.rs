//! How pearls belong together, across every project on the machine.
//!
//! `pearl_dependencies` says what a pearl waits for, and decides what is ready.
//! These links decide nothing: they say that a pearl is part of a bigger one,
//! came after another, is about the same thing, or is the same work twice. They
//! have their own table because an older `th` reads any dependency type it
//! doesn't know as "blocks".
//!
//! Projects have a place too: each can be part of another, and the ones that are
//! part of nothing belong to the person.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::store::now_ts;
use crate::PearlStore;

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS pearl_links (
        from_id    TEXT NOT NULL,
        to_id      TEXT NOT NULL,
        kind       TEXT NOT NULL,
        why        TEXT NOT NULL DEFAULT '',
        batch      TEXT,
        created_at TEXT NOT NULL,
        PRIMARY KEY (from_id, to_id)
    );
    CREATE INDEX IF NOT EXISTS pearl_links_to_idx ON pearl_links(to_id);
    CREATE TABLE IF NOT EXISTS pearl_projects (
        path       TEXT PRIMARY KEY,
        name       TEXT NOT NULL,
        part_of    TEXT,
        updated_at TEXT NOT NULL
    );";

/// What a link says about the pearl it starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LinkKind {
    /// It is one piece of the other. A pearl is part of one thing only.
    PartOf,
    /// It came after the other, because of it.
    Follows,
    /// It is the same work as the other.
    Duplicate,
    /// Both are about the same thing.
    Related,
}

impl LinkKind {
    pub const ALL: [Self; 4] = [Self::PartOf, Self::Follows, Self::Duplicate, Self::Related];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PartOf => "part-of",
            Self::Follows => "follows",
            Self::Duplicate => "duplicate",
            Self::Related => "related",
        }
    }

    /// `part-of`, `part_of` and `Part of` are the same.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().to_lowercase().replace([' ', '_'], "-");
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// How the link reads from the pearl it starts from, or from the other end.
    #[must_use]
    pub const fn words(self, from_here: bool) -> &'static str {
        match (self, from_here) {
            (Self::PartOf, true) => "part of",
            (Self::PartOf, false) => "made of",
            (Self::Follows, true) => "follows",
            (Self::Follows, false) => "followed by",
            (Self::Duplicate, _) => "same as",
            (Self::Related, _) => "related to",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PearlLink {
    pub from: String,
    pub to: String,
    pub kind: LinkKind,
    #[serde(default)]
    pub why: String,
}

/// A link as seen from one pearl.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinkedPearl {
    pub kind: LinkKind,
    /// The link starts at the pearl that was asked about.
    pub from_here: bool,
    pub id: String,
    pub title: String,
    pub status: String,
    pub project: String,
    pub why: String,
}

/// What an import did, or would do.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LinkImport {
    pub added: BTreeMap<&'static str, usize>,
    /// The two pearls were linked already. What was there stays.
    pub existing: usize,
    /// Links that can't be: a pearl that doesn't exist, a circle, a second whole.
    pub refused: Vec<(PearlLink, String)>,
}

impl LinkImport {
    #[must_use]
    pub fn total(&self) -> usize {
        self.added.values().sum()
    }
}

/// Where a project belongs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPlace {
    /// Its folder, or `group:<word>` for a group of projects without one.
    pub path: String,
    pub name: String,
    /// The `path` of the project it is part of. `None` = it belongs to the person.
    #[serde(default)]
    pub part_of: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GraphPearl {
    pub id: String,
    pub project: String,
    pub title: String,
    pub status: String,
    pub priority: i64,
    pub kind: String,
    pub parent: Option<String>,
    pub created: String,
    pub updated: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GraphLink {
    pub from: String,
    pub to: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphProject {
    pub name: String,
    pub part_of: Option<String>,
    pub path: String,
}

/// Every pearl on the machine and what connects them. Projects go by `name`,
/// which is unique here.
#[derive(Debug, Clone, Serialize)]
pub struct PearlGraph {
    pub projects: Vec<GraphProject>,
    pub pearls: Vec<GraphPearl>,
    pub links: Vec<GraphLink>,
}

fn exists(conn: &Connection, id: &str) -> Result<bool> {
    Ok(conn.query_row("SELECT 1 FROM pearls WHERE id = ?1", [id], |_| Ok(())).optional()?.is_some())
}

fn whole_of(conn: &Connection, id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT to_id FROM pearl_links WHERE from_id = ?1 AND kind = 'part-of'", [id], |r| r.get(0))
        .optional()?)
}

/// Why `link` can't be made, or `None` when it can.
fn problem(conn: &Connection, link: &PearlLink) -> Result<Option<String>> {
    if link.from == link.to {
        return Ok(Some(format!("{} can't be linked to itself", link.from)));
    }
    for id in [&link.from, &link.to] {
        if !exists(conn, id)? {
            return Ok(Some(format!("no pearl {id}")));
        }
    }
    if link.kind == LinkKind::PartOf {
        if let Some(whole) = whole_of(conn, &link.from)? {
            return Ok(Some(format!("{} is part of {whole} already", link.from)));
        }
        let mut seen = HashSet::from([link.from.clone()]);
        let mut at = Some(link.to.clone());
        while let Some(id) = at {
            if !seen.insert(id.clone()) {
                return Ok(Some(format!("{} is itself part of {}", link.to, link.from)));
            }
            at = whole_of(conn, &id)?;
        }
    }
    Ok(None)
}

fn linked(conn: &Connection, a: &str, b: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT kind FROM pearl_links WHERE (from_id = ?1 AND to_id = ?2) OR (from_id = ?2 AND to_id = ?1)",
            [a, b],
            |r| r.get(0),
        )
        .optional()?)
}

fn insert(conn: &Connection, link: &PearlLink, batch: Option<&str>) -> Result<()> {
    conn.execute(
        "INSERT INTO pearl_links (from_id, to_id, kind, why, batch, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![link.from, link.to, link.kind.as_str(), link.why, batch, now_ts()],
    )?;
    Ok(())
}

fn places(conn: &Connection) -> Result<Vec<ProjectPlace>> {
    let mut stmt = conn.prepare("SELECT path, name, part_of FROM pearl_projects ORDER BY name, path")?;
    let rows = stmt.query_map([], |r| {
        Ok(ProjectPlace {
            path: r.get(0)?,
            name: r.get(1)?,
            part_of: r.get(2)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn save_place(conn: &Connection, place: &ProjectPlace) -> Result<()> {
    if place.path.trim().is_empty() || place.name.trim().is_empty() {
        bail!("a project needs a folder and a name");
    }
    conn.execute(
        "INSERT INTO pearl_projects (path, name, part_of, updated_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(path) DO UPDATE SET name = excluded.name, part_of = excluded.part_of, updated_at = excluded.updated_at",
        params![place.path, place.name.trim(), place.part_of, now_ts()],
    )?;
    Ok(())
}

/// Every project must lead to the person: no circles, and no unknown whole.
fn check_places(conn: &Connection) -> Result<()> {
    let up: HashMap<String, Option<String>> = places(conn)?.into_iter().map(|p| (p.path, p.part_of)).collect();
    for start in up.keys() {
        let mut seen = HashSet::new();
        let mut at = Some(start);
        while let Some(path) = at {
            if !seen.insert(path) {
                bail!("{start} would be part of itself");
            }
            at = up.get(path).with_context(|| format!("there is no project {path} to be part of"))?.as_ref();
        }
    }
    Ok(())
}

/// The last part of a folder's path: what a project is called until someone names it.
fn folder_name(path: &str) -> String {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
        .to_string()
}

impl PearlStore {
    /// Link two pearls, wherever they are.
    ///
    /// # Errors
    /// If either doesn't exist, they are linked already, or it would make a circle.
    pub fn add_link(&self, link: &PearlLink) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(kind) = linked(&tx, &link.from, &link.to)? {
            bail!(
                "{} and {} are linked already ({kind}). Remove that first: th pearls link remove {} {}",
                link.from,
                link.to,
                link.from,
                link.to
            );
        }
        if let Some(why) = problem(&tx, link)? {
            bail!("{why}");
        }
        insert(&tx, link, None)?;
        tx.commit()?;
        Ok(())
    }

    /// Unlink two pearls, whichever way round. `false` = they weren't linked.
    ///
    /// # Errors
    /// If the database can't be written.
    pub fn remove_link(&self, a: &str, b: &str) -> Result<bool> {
        let n = self.conn().execute(
            "DELETE FROM pearl_links WHERE (from_id = ?1 AND to_id = ?2) OR (from_id = ?2 AND to_id = ?1)",
            [a, b],
        )?;
        Ok(n > 0)
    }

    /// Everything linked to a pearl, from both ends.
    ///
    /// # Errors
    /// If the database can't be read.
    pub fn links_of(&self, id: &str) -> Result<Vec<LinkedPearl>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT l.kind, l.from_id = ?1, p.id, p.title, p.status, p.project, l.why FROM pearl_links l
             JOIN pearls p ON p.id = CASE WHEN l.from_id = ?1 THEN l.to_id ELSE l.from_id END
             WHERE l.from_id = ?1 OR l.to_id = ?1 ORDER BY p.created_at, p.id",
        )?;
        let rows = stmt.query_map([id], |r| {
            Ok(LinkedPearl {
                kind: LinkKind::parse(&r.get::<_, String>(0)?).unwrap_or(LinkKind::Related),
                from_here: r.get(1)?,
                id: r.get(2)?,
                title: r.get(3)?,
                status: r.get(4)?,
                project: r.get(5)?,
                why: r.get(6)?,
            })
        })?;
        let mut all = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        all.sort_by_key(|l| (LinkKind::ALL.iter().position(|k| *k == l.kind), !l.from_here));
        Ok(all)
    }

    /// Add many links under one name, by which [`Self::undo_links`] removes them.
    /// With `dry_run` nothing is kept, and the answer is what would have happened.
    ///
    /// # Errors
    /// If the name was used before or the database can't be written. Then nothing is added.
    pub fn import_links(&self, links: &[PearlLink], batch: &str, dry_run: bool) -> Result<LinkImport> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx
            .query_row("SELECT 1 FROM pearl_links WHERE batch = ?1", [batch], |_| Ok(()))
            .optional()?
            .is_some()
        {
            bail!("there is an import called {batch} already. Undo it first (th pearls link undo {batch}), or give this one another --name");
        }
        let mut done = LinkImport::default();
        for link in links {
            if linked(&tx, &link.from, &link.to)?.is_some() {
                done.existing += 1;
            } else if let Some(why) = problem(&tx, link)? {
                done.refused.push((link.clone(), why));
            } else {
                insert(&tx, link, Some(batch))?;
                *done.added.entry(link.kind.as_str()).or_default() += 1;
            }
        }
        if !dry_run {
            tx.commit()?;
        }
        Ok(done)
    }

    /// Remove every link an import added.
    ///
    /// # Errors
    /// If the database can't be written.
    pub fn undo_links(&self, batch: &str) -> Result<usize> {
        Ok(self.conn().execute("DELETE FROM pearl_links WHERE batch = ?1", [batch])?)
    }

    /// The projects that were given a name or a place.
    ///
    /// # Errors
    /// If the database can't be read.
    pub fn project_places(&self) -> Result<Vec<ProjectPlace>> {
        places(&self.conn())
    }

    /// Name projects and say what they are part of, all or none.
    ///
    /// # Errors
    /// If one would be part of itself, or of a project that isn't there.
    pub fn set_project_places(&self, new: &[ProjectPlace]) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for place in new {
            save_place(&tx, place)?;
        }
        check_places(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Every pearl on the machine, what connects them, and where projects belong.
    ///
    /// # Errors
    /// If the database can't be read.
    pub fn graph(&self) -> Result<PearlGraph> {
        let conn = self.conn();
        let mut all = places(&conn)?;
        let known: HashSet<String> = all.iter().map(|p| p.path.clone()).collect();
        let mut stmt = conn.prepare("SELECT DISTINCT project FROM pearls ORDER BY project")?;
        for path in stmt.query_map([], |r| r.get::<_, String>(0))? {
            let path = path?;
            if !known.contains(&path) {
                all.push(ProjectPlace {
                    name: folder_name(&path),
                    path,
                    part_of: None,
                });
            }
        }

        // Two folders can share a name. Whoever draws this goes by name.
        let mut names: HashMap<String, String> = HashMap::new();
        let mut taken = HashSet::new();
        for p in &all {
            let mut name = p.name.clone();
            let mut n = 2;
            while !taken.insert(name.clone()) {
                name = format!("{} {n}", p.name);
                n += 1;
            }
            names.insert(p.path.clone(), name);
        }

        let mut stmt = conn.prepare(
            "SELECT id, project, title, status, priority, pearl_type, parent_id, substr(created_at, 1, 10), substr(updated_at, 1, 10)
             FROM pearls ORDER BY created_at, id",
        )?;
        let pearls = stmt
            .query_map([], |r| {
                let project: String = r.get(1)?;
                Ok(GraphPearl {
                    id: r.get(0)?,
                    project: names.get(&project).cloned().unwrap_or(project),
                    title: r.get(2)?,
                    status: r.get(3)?,
                    priority: r.get(4)?,
                    kind: r.get(5)?,
                    parent: r.get(6)?,
                    created: r.get(7)?,
                    updated: r.get(8)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        // A pearl in a project of the board is part of it, said once.
        let mut stmt = conn.prepare(
            "SELECT pearl_id, depends_on, dep_type FROM pearl_dependencies
             UNION ALL SELECT id, parent_id, 'part-of' FROM pearls WHERE parent_id IS NOT NULL
             UNION ALL SELECT from_id, to_id, kind FROM pearl_links",
        )?;
        let ids: HashSet<&str> = pearls.iter().map(|p| p.id.as_str()).collect();
        let mut seen = HashSet::new();
        let mut links = Vec::new();
        for link in stmt.query_map([], |r| {
            Ok(GraphLink {
                from: r.get(0)?,
                to: r.get(1)?,
                kind: r.get(2)?,
            })
        })? {
            let link = link?;
            if ids.contains(link.from.as_str()) && ids.contains(link.to.as_str()) && seen.insert((link.from.clone(), link.to.clone())) {
                links.push(link);
            }
        }

        let projects = all
            .into_iter()
            .map(|p| GraphProject {
                name: names[&p.path].clone(),
                part_of: p.part_of.and_then(|w| names.get(&w).cloned()),
                path: p.path,
            })
            .collect();
        Ok(PearlGraph { projects, pearls, links })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::{NewPearl, PearlType, Priority};

    /// Two projects over one database, as on a real machine.
    fn two() -> (tempfile::TempDir, PearlStore, PearlStore) {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("pearls.db");
        let a = PearlStore::open_with_db(&db, &tmp.path().join("a/app")).unwrap();
        let b = PearlStore::open_with_db(&db, &tmp.path().join("b/app")).unwrap();
        (tmp, a, b)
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

    fn link(from: &str, to: &str, kind: LinkKind) -> PearlLink {
        PearlLink {
            from: from.into(),
            to: to.into(),
            kind,
            why: "because".into(),
        }
    }

    #[test]
    fn kinds_are_read_loosely_and_blocks_is_not_one() {
        assert_eq!(LinkKind::parse("Part of"), Some(LinkKind::PartOf));
        assert_eq!(LinkKind::parse("part_of"), Some(LinkKind::PartOf));
        assert_eq!(LinkKind::parse("blocks"), None);
        for k in LinkKind::ALL {
            assert_eq!(LinkKind::parse(k.as_str()), Some(k));
            assert_eq!(serde_json::to_value(k).unwrap(), k.as_str());
        }
    }

    #[test]
    fn a_link_crosses_projects_and_shows_from_both_ends() {
        let (_t, a, b) = two();
        let (one, two) = (pearl(&a, "one"), pearl(&b, "two"));
        a.add_link(&link(&one, &two, LinkKind::Follows)).unwrap();

        let from = &a.links_of(&one).unwrap()[0];
        assert_eq!((from.title.as_str(), from.from_here, from.kind.words(from.from_here)), ("two", true, "follows"));
        let to = &b.links_of(&two).unwrap()[0];
        assert_eq!(
            (to.title.as_str(), to.kind.words(to.from_here), to.why.as_str()),
            ("one", "followed by", "because")
        );

        assert!(b.remove_link(&two, &one).unwrap(), "either way round");
        assert!(!b.remove_link(&two, &one).unwrap());
    }

    #[test]
    fn a_link_never_holds_a_pearl_back() {
        let (_t, a, _b) = two();
        let (one, two) = (pearl(&a, "one"), pearl(&a, "two"));
        for kind in LinkKind::ALL {
            a.add_link(&link(&one, &two, kind)).unwrap();
            assert_eq!(a.ready().unwrap().len(), 2);
            assert!(a.blocked().unwrap().is_empty());
            assert!(a.get_deps(&one).unwrap().is_empty());
            a.remove_link(&one, &two).unwrap();
        }
    }

    #[test]
    fn links_that_make_no_sense_are_refused() {
        let (_t, a, _b) = two();
        let (one, two, three) = (pearl(&a, "one"), pearl(&a, "two"), pearl(&a, "three"));
        let said = |l: PearlLink| a.add_link(&l).unwrap_err().to_string();
        assert!(said(link(&one, &one, LinkKind::Related)).contains("itself"));
        assert!(said(link(&one, "th-nope00", LinkKind::Related)).contains("no pearl th-nope00"));

        a.add_link(&link(&one, &two, LinkKind::PartOf)).unwrap();
        a.add_link(&link(&two, &three, LinkKind::PartOf)).unwrap();
        assert!(
            said(link(&two, &one, LinkKind::Related)).contains("linked already (part-of)"),
            "one link between two pearls"
        );
        assert!(said(link(&three, &one, LinkKind::PartOf)).contains("is itself part of"));
        assert!(said(link(&one, &three, LinkKind::PartOf)).contains("part of"), "one whole only");
    }

    #[test]
    fn an_import_can_be_tried_and_undone() {
        let (_t, a, b) = two();
        let (one, two, three) = (pearl(&a, "one"), pearl(&b, "two"), pearl(&a, "three"));
        a.add_link(&link(&one, &two, LinkKind::Related)).unwrap();
        let links = [
            link(&two, &one, LinkKind::Follows),
            link(&two, &three, LinkKind::PartOf),
            link(&three, &two, LinkKind::PartOf),
            link(&one, "th-gone00", LinkKind::Follows),
            link(&one, &three, LinkKind::Duplicate),
        ];
        let tried = a.import_links(&links, "neon", true).unwrap();
        assert_eq!(a.links_of(&three).unwrap(), vec![], "a try keeps nothing");

        let done = a.import_links(&links, "neon", false).unwrap();
        assert_eq!(done, tried);
        assert_eq!((done.total(), done.existing, done.refused.len()), (2, 2, 1));
        assert_eq!(done.added, BTreeMap::from([("duplicate", 1), ("part-of", 1)]));
        assert!(a.import_links(&links, "neon", false).unwrap_err().to_string().contains("undo neon"));

        assert_eq!(a.undo_links("neon").unwrap(), 2);
        assert_eq!(a.links_of(&one).unwrap().len(), 1, "what was there before stays");
        assert_eq!(a.undo_links("neon").unwrap(), 0);
    }

    #[test]
    fn deleting_a_pearl_takes_its_links() {
        let (_t, a, b) = two();
        let (one, two) = (pearl(&a, "one"), pearl(&b, "two"));
        a.add_link(&link(&one, &two, LinkKind::Related)).unwrap();
        b.delete(&two).unwrap();
        assert!(a.links_of(&one).unwrap().is_empty());
        assert!(a.graph().unwrap().links.is_empty());
    }

    fn place(path: &str, name: &str, part_of: Option<&str>) -> ProjectPlace {
        ProjectPlace {
            path: path.into(),
            name: name.into(),
            part_of: part_of.map(Into::into),
        }
    }

    #[test]
    fn a_folder_is_called_by_its_last_part() {
        assert_eq!(folder_name("/dev/app/"), "app");
        assert_eq!(folder_name(r"C:\dev\app"), "app");
        assert_eq!(folder_name("/"), "/");
    }

    #[test]
    fn projects_form_a_tree_or_nothing_changes() {
        let (_t, a, _b) = two();
        a.set_project_places(&[place("/x", "X", Some("group:g")), place("group:g", "G", None)]).unwrap();
        assert_eq!(a.project_places().unwrap().len(), 2);

        let circle = a.set_project_places(&[place("group:g", "Renamed", Some("/x"))]).unwrap_err();
        assert!(circle.to_string().contains("part of itself"), "{circle}");
        let unknown = a.set_project_places(&[place("/y", "Y", Some("/nowhere"))]).unwrap_err();
        assert!(unknown.to_string().contains("no project /nowhere"), "{unknown}");
        assert!(a.set_project_places(&[place("/y", " ", None)]).is_err());

        let names: Vec<_> = a.project_places().unwrap().into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["G", "X"], "a refused change leaves everything as it was");
    }

    #[test]
    fn the_graph_joins_every_project_and_every_kind_of_link() {
        let (t, a, b) = two();
        let (one, two, three) = (pearl(&a, "one"), pearl(&a, "two"), pearl(&b, "three"));
        a.add_dep(&one, &two).unwrap();
        a.update(
            &two,
            &crate::PearlUpdate {
                parent_id: Some(Some(one.clone())),
                ..Default::default()
            },
        )
        .unwrap();
        a.add_link(&link(&two, &one, LinkKind::PartOf)).unwrap();
        a.add_link(&link(&three, &one, LinkKind::Follows)).unwrap();
        let root = t.path().join("a/app").to_string_lossy().into_owned();
        a.set_project_places(&[place(&root, "app", None), place("group:g", "G", Some(&root))]).unwrap();

        let g = b.graph().unwrap();
        assert_eq!(g.pearls.len(), 3);
        let of = |id: &str| g.pearls.iter().find(|p| p.id == id).unwrap().project.clone();
        assert_eq!((of(&one), of(&three)), ("app".into(), "app 2".into()), "two folders called app stay apart");
        assert_eq!(g.projects.iter().find(|p| p.name == "G").unwrap().part_of.as_deref(), Some("app"));
        let kinds: Vec<_> = g.links.iter().map(|l| l.kind.as_str()).collect();
        assert_eq!(kinds, ["blocks", "part-of", "follows"], "the same part-of twice is one");
        let json = serde_json::to_value(&g).unwrap();
        assert_eq!(json["pearls"][0]["created"].as_str().unwrap().len(), 10);
        assert!(json["projects"][0].get("partOf").is_some());
    }
}
