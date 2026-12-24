//! Projects: an epic pearl, the pearls under it, and documents its agents keep.
//!
//! An epic already has a goal, tasks and a log of comments. What it lacked is
//! writing that is *replaced* rather than added to (a plan, a list of decisions).
//! Those documents live here, not in a checkout, so that agents in different
//! worktrees see the same ones. Every version is kept.

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::Serialize;

use crate::store::{now_ts, parse_ts};
use crate::types::{Pearl, PearlType};
use crate::{PearlQuery, PearlStatus, PearlStore};

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS pearl_docs (
        project    TEXT NOT NULL,
        pearl_id   TEXT NOT NULL,
        name       TEXT NOT NULL,
        rev        INTEGER NOT NULL,
        content    TEXT NOT NULL,
        author     TEXT NOT NULL,
        created_at TEXT NOT NULL,
        PRIMARY KEY (project, pearl_id, name, rev)
    );";

/// The newest version of one document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectDoc {
    pub name: String,
    pub rev: i64,
    pub content: String,
    pub author: String,
    pub updated_at: DateTime<Utc>,
}

fn row_to_doc(r: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectDoc> {
    Ok(ProjectDoc {
        name: r.get(0)?,
        rev: r.get(1)?,
        content: r.get(2)?,
        author: r.get(3)?,
        updated_at: parse_ts(&r.get::<_, String>(4)?).unwrap_or_default(),
    })
}

impl PearlStore {
    /// Projects that are not finished, most recently changed first.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn open_projects(&self) -> Result<Vec<Pearl>> {
        let mut all = self.list(&PearlQuery::new().with_type(PearlType::Epic).with_limit(0))?;
        all.retain(|p| p.status != PearlStatus::Closed);
        all.sort_by_key(|p| std::cmp::Reverse(p.updated_at));
        Ok(all)
    }

    /// The project `id` is, or belongs to.
    ///
    /// # Errors
    /// Returns an error if there is no such pearl, or it is in no project.
    pub fn project_of(&self, id: &str) -> Result<Pearl> {
        let id = id.trim();
        let Some(p) = self.get(id)? else {
            bail!("no pearl {id} here. See the projects: th project list");
        };
        if p.pearl_type == PearlType::Epic {
            return Ok(p);
        }
        let parent = p.parent_id.as_deref().map(|x| self.get(x)).transpose()?.flatten();
        parent
            .filter(|p| p.pearl_type == PearlType::Epic)
            .with_context(|| format!("{id} is a pearl that belongs to no project. Put it in one: th project add <project> {id}"))
    }

    /// The pearls of a project, open and closed.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn project_tasks(&self, id: &str) -> Result<Vec<Pearl>> {
        self.list(&PearlQuery::new().with_parent(id).with_limit(0))
    }

    /// The newest version of every document of a project, by name.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn docs(&self, id: &str) -> Result<Vec<ProjectDoc>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT name, rev, content, author, created_at FROM pearl_docs d WHERE project = ?1 AND pearl_id = ?2
             AND rev = (SELECT MAX(rev) FROM pearl_docs WHERE project = d.project AND pearl_id = d.pearl_id AND name = d.name)
             ORDER BY name",
        )?;
        let docs = stmt.query_map(params![self.project(), id], row_to_doc)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(docs)
    }

    /// One version of a document, the newest when `rev` is `None`.
    ///
    /// # Errors
    /// Returns an error if the query fails.
    pub fn doc(&self, id: &str, name: &str, rev: Option<i64>) -> Result<Option<ProjectDoc>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT name, rev, content, author, created_at FROM pearl_docs
                 WHERE project = ?1 AND pearl_id = ?2 AND name = ?3 AND (?4 IS NULL OR rev = ?4) ORDER BY rev DESC LIMIT 1",
                params![self.project(), id, name, rev],
                row_to_doc,
            )
            .optional()?)
    }

    /// Replace a document. `based_on` is the version the writer read, and must
    /// still be the newest: otherwise someone else's change would be lost.
    ///
    /// # Errors
    /// Returns an error if the name is unusable, or the document has moved on.
    pub fn write_doc(&self, id: &str, name: &str, content: &str, author: &str, based_on: Option<i64>) -> Result<i64> {
        let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.');
        if name.is_empty() || name.len() > 60 || !name.chars().all(is_plain) {
            bail!("'{name}' can't be a document name. Use lowercase letters, digits and dashes, for example: plan");
        }
        if content.trim().is_empty() {
            bail!("nothing to write to {name}");
        }
        let mut conn = self.conn();
        // Take the write lock before reading, so two writers can't both pass.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let newest: Option<i64> = tx.query_row(
            "SELECT MAX(rev) FROM pearl_docs WHERE project = ?1 AND pearl_id = ?2 AND name = ?3",
            params![self.project(), id, name],
            |r| r.get(0),
        )?;
        match (newest, based_on) {
            (Some(n), None) => bail!("{name} already exists (version {n}). Read it, then write your change with --rev {n}"),
            (Some(n), Some(b)) if n != b => bail!("{name} has changed since version {b}: it is at {n} now. Read it again, add your change, and use --rev {n}"),
            (None, Some(b)) if b != 0 => bail!("there is no {name} yet, so leave out --rev"),
            _ => {}
        }
        let rev = newest.unwrap_or(0) + 1;
        tx.execute(
            "INSERT INTO pearl_docs (project, pearl_id, name, rev, content, author, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![self.project(), id, name, rev, content, author, now_ts()],
        )?;
        tx.execute(
            "UPDATE pearls SET updated_at = ?1 WHERE project = ?2 AND id = ?3",
            params![now_ts(), self.project(), id],
        )?;
        tx.commit()?;
        Ok(rev)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NewPearl, Priority};

    fn store() -> (tempfile::TempDir, PearlStore) {
        let tmp = tempfile::tempdir().unwrap();
        let s = PearlStore::open_with_db(&tmp.path().join("p.db"), tmp.path()).unwrap();
        (tmp, s)
    }

    fn add(s: &PearlStore, title: &str, pearl_type: PearlType, parent: Option<&str>) -> String {
        s.create(&NewPearl {
            title: title.into(),
            description: String::new(),
            pearl_type,
            priority: Priority::Medium,
            assigned_to: None,
            parent_id: parent.map(ToString::to_string),
            labels: vec![],
        })
        .unwrap()
        .id
    }

    #[test]
    fn a_project_is_an_epic_and_its_pearls() {
        let (_t, s) = store();
        let project = add(&s, "Login", PearlType::Epic, None);
        let task = add(&s, "Fix redirect", PearlType::Task, Some(&project));
        let loose = add(&s, "Other", PearlType::Task, None);
        assert_eq!(s.project_of(&task).unwrap().id, project);
        assert_eq!(s.project_of(&project).unwrap().id, project);
        assert!(s.project_of(&loose).unwrap_err().to_string().contains("th project add"));
        assert!(s.project_of("th-none").is_err());
        s.close(&[&task]).unwrap();
        assert_eq!(s.project_tasks(&project).unwrap().len(), 1, "finished ones count too");
        assert_eq!(s.open_projects().unwrap().len(), 1);
        s.close(&[&project]).unwrap();
        assert!(s.open_projects().unwrap().is_empty());
    }

    #[test]
    fn a_document_is_never_overwritten_unread() {
        let (_t, s) = store();
        let p = add(&s, "Login", PearlType::Epic, None);
        assert_eq!(s.write_doc(&p, "plan", "one", "ann", None).unwrap(), 1);
        assert!(s.write_doc(&p, "plan", "two", "bob", None).unwrap_err().to_string().contains("--rev 1"));
        assert_eq!(s.write_doc(&p, "plan", "two", "bob", Some(1)).unwrap(), 2);
        let late = s.write_doc(&p, "plan", "three", "ann", Some(1)).unwrap_err().to_string();
        assert!(late.contains("at 2 now"), "{late}");
        assert_eq!(s.doc(&p, "plan", None).unwrap().unwrap().content, "two");
        assert_eq!(s.doc(&p, "plan", Some(1)).unwrap().unwrap().author, "ann", "old versions stay");
        s.write_doc(&p, "decisions", "x", "ann", Some(0)).unwrap();
        let names: Vec<_> = s.docs(&p).unwrap().into_iter().map(|d| (d.name, d.rev)).collect();
        assert_eq!(names, [("decisions".to_string(), 1), ("plan".to_string(), 2)]);
        for bad in ["", "Plan", "../x", "a b"] {
            assert!(s.write_doc(&p, bad, "x", "ann", None).is_err(), "{bad}");
        }
        assert!(s.write_doc(&p, "empty", " \n", "ann", None).is_err());
        assert!(s.write_doc(&p, "new", "x", "ann", Some(3)).is_err());
        assert!(s.docs("th-other").unwrap().is_empty());
    }
}
