//! What an agent wrote down while it worked: its list of steps, and the documents
//! it wrote. Read from its log, so no agent has to be told to share them.
//!
//! The apps ask every few seconds and a log can be hundreds of megabytes, so
//! each look reads only what was added since the last.

use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::mail_roster::{log_of, open_db, Dirs};

/// Documents shown, newest first: this many, and this much text between them.
const DOCS: usize = 20;
const TEXT: usize = 256 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub title: String,
    pub is_done: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Work {
    /// How much of the log has been read.
    read_to: u64,
    /// What was looked for: a log read before for less is read again.
    #[serde(default)]
    looked_for: u8,
    /// As the agent last put them.
    pub steps: Vec<Step>,
    files: Vec<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Doc {
    pub name: String,
    pub written: SystemTime,
    pub content: String,
}

const LOOKED_FOR: u8 = 1;

/// What people read. The files themselves are in [`Work::files`].
const KINDS: [&str; 8] = ["md", "pdf", "html", "csv", "png", "jpg", "jpeg", "svg"];

/// `root` is where the agent works: what relative paths start from.
pub fn of(dirs: &Dirs, harness: &str, session: &str, root: &Path) -> Work {
    if harness == "opencode" {
        return of_opencode(&dirs.home, session, root).unwrap_or_default();
    }
    let Some(log) = log_of(dirs, harness, session) else { return Work::default() };
    let kept = dirs.sessions.join("work").join(session);
    let before: Work = std::fs::read(&kept).ok().and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default();
    let Some(now) = read_on(&log, before.clone(), harness, root) else {
        return before;
    };
    if now != before {
        // Only saves reading again, so failing to keep it does no harm.
        let _ = keep(&kept, &now);
    }
    now
}

/// `OpenCode` keeps its sessions in a database, with the list of steps in a table.
fn of_opencode(home: &Path, session: &str, root: &Path) -> Option<Work> {
    let db = open_db(&home.join(".local/share/opencode/opencode.db"))?;
    let mut work = Work::default();
    let mut todos = db.prepare("SELECT content, status FROM todo WHERE session_id = ?1 ORDER BY position").ok()?;
    let rows = todos.query_map([session], |r| {
        Ok(serde_json::json!({ "content": r.get::<_, String>(0)?, "status": r.get::<_, String>(1)? }))
    });
    work.steps = rows.ok()?.flatten().filter_map(|v| step(&v)).collect();
    let mut parts = db
        .prepare(
            "SELECT json_extract(data, '$.tool'), json_extract(data, '$.state.input') FROM part
             WHERE session_id = ?1 AND json_extract(data, '$.tool') IN ('write', 'edit', 'apply_patch') ORDER BY time_created",
        )
        .ok()?;
    let rows = parts.query_map([session], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)));
    for (tool, input) in rows.ok()?.flatten() {
        work.note(&tool, &input.and_then(|i| serde_json::from_str(&i).ok()).unwrap_or_default(), root);
    }
    Some(work)
}

fn keep(path: &Path, work: &Work) -> anyhow::Result<()> {
    let dir = path.parent().unwrap_or(path);
    std::fs::create_dir_all(dir)?;
    // Two looks can happen at once.
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut f, work)?;
    f.persist(path)?;
    Ok(())
}

fn read_on(log: &Path, mut work: Work, harness: &str, root: &Path) -> Option<Work> {
    let mut f = std::fs::File::open(log).ok()?;
    if f.metadata().ok()?.len() < work.read_to || work.looked_for != LOOKED_FOR {
        // Another log in its place, or one to read again.
        work = Work {
            looked_for: LOOKED_FOR,
            ..Work::default()
        };
    }
    f.seek(SeekFrom::Start(work.read_to)).ok()?;
    let mut lines = BufReader::with_capacity(1 << 20, f);
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = lines.read_until(b'\n', &mut line).ok()?;
        // The last line may still be being written.
        if n == 0 || line.last() != Some(&b'\n') {
            return Some(work);
        }
        work.read_to += n as u64;
        // Parsing every line would take most of the time.
        let Ok(text) = std::str::from_utf8(&line) else { continue };
        let has_kind = || text.match_indices('.').any(|(i, _)| KINDS.iter().any(|k| text[i + 1..].starts_with(k)));
        if ["\"todos\"", "update_plan", "update_steps"].iter().any(|w| text.contains(w)) || has_kind() {
            if let Ok(l) = serde_json::from_str(text) {
                for (name, input) in calls(harness, &l) {
                    work.note(&name, &input, root);
                }
            }
        }
    }
}

/// The tools a line of the log calls, and what with.
fn calls(harness: &str, l: &Value) -> Vec<(String, Value)> {
    let list = |v: &Value, name: &str, input: &str| -> Vec<(String, Value)> {
        let all = v.as_array().into_iter().flatten();
        all.filter_map(|c| Some((c[name].as_str()?.to_string(), c[input].clone()))).collect()
    };
    match harness {
        "codex" => {
            let p = &l["payload"];
            let is_call = matches!(p["type"].as_str(), Some("function_call" | "custom_tool_call"));
            let raw = p["arguments"].as_str().or_else(|| p["input"].as_str());
            match (is_call, p["name"].as_str(), raw) {
                (true, Some(name), Some(raw)) => vec![(name.to_string(), serde_json::from_str(raw).unwrap_or_else(|_| Value::from(raw)))],
                _ => Vec::new(),
            }
        }
        "antigravity" => list(&l["tool_calls"], "name", "args"),
        _ if l["type"] == "assistant" => list(&l["message"]["content"], "name", "input"),
        _ => Vec::new(),
    }
}

impl Work {
    fn note(&mut self, tool: &str, input: &Value, root: &Path) {
        if let Some(steps) = ["todos", "plan", "steps"].iter().find_map(|k| input[*k].as_array()) {
            if matches!(tool, "TodoWrite" | "update_plan" | "update_steps") {
                self.steps = steps.iter().filter_map(step).collect();
            }
            return;
        }
        let one = match tool {
            "Write" | "Edit" | "MultiEdit" => input["file_path"].as_str(),
            "write" | "edit" => input["filePath"].as_str(),
            "write_file" | "edit_file" | "write_to_file" | "replace_file_content" | "multi_replace_file_content" => {
                ["Path", "TargetFile"].iter().find_map(|k| input[*k].as_str())
            }
            _ => None,
        };
        for path in one.into_iter().chain(patched(input)) {
            let path = root.join(path.trim());
            if is_doc(&path) {
                // The one written last is last.
                self.files.retain(|p| *p != path);
                self.files.push(path);
            }
        }
    }

    /// Every document it wrote, the last one last, also those that are no text.
    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// The Markdown files as they are now, newest first. One that is gone is left out.
    pub fn docs(&self, root: &Path) -> Vec<Doc> {
        let mut docs: Vec<Doc> = Vec::new();
        let mut left = TEXT;
        for path in self.files.iter().rev().filter(|p| kind(p).as_deref() == Some("md")) {
            if docs.len() == DOCS {
                break;
            }
            let Ok(meta) = std::fs::metadata(path) else { continue };
            if !meta.is_file() || meta.len() > left as u64 {
                continue;
            }
            let (Ok(content), Ok(written)) = (std::fs::read_to_string(path), meta.modified()) else {
                continue;
            };
            if content.trim().is_empty() {
                continue;
            }
            left -= content.len().min(left);
            let short = path.file_name().unwrap_or_default().to_string_lossy();
            let long = path.strip_prefix(root).unwrap_or(path).to_string_lossy();
            // Apps tell documents apart by name.
            let name = if docs.iter().any(|d| d.name == short) { long } else { short };
            docs.push(Doc {
                name: name.into_owned(),
                written,
                content,
            });
        }
        docs.sort_by_key(|d| std::cmp::Reverse(d.written));
        docs
    }
}

fn step(v: &Value) -> Option<Step> {
    let title = ["content", "step", "title"].iter().find_map(|k| v[*k].as_str())?.trim();
    (!title.is_empty()).then(|| Step {
        title: title.to_string(),
        is_done: matches!(v["status"].as_str(), Some("completed" | "done")),
    })
}

/// The files a Codex patch writes. The patch is all of the input, or one of its fields.
fn patched(input: &Value) -> Vec<&str> {
    let text = input
        .as_str()
        .or_else(|| ["input", "patch", "patchText"].iter().find_map(|k| input[*k].as_str()))
        .unwrap_or_default();
    text.lines()
        .filter_map(|l| ["*** Add File: ", "*** Update File: ", "*** Move to: "].iter().find_map(|p| l.strip_prefix(p)))
        .collect()
}

fn kind(path: &Path) -> Option<String> {
    let e = path.extension()?.to_str()?.to_ascii_lowercase();
    KINDS.contains(&e.as_str()).then_some(e)
}

/// What an agent wrote for people. Not what was only on its way somewhere else.
fn is_doc(path: &Path) -> bool {
    let passes_through = ["/tmp", "/private/tmp", "/var/folders", "/private/var/folders"]
        .iter()
        .any(|t| path.starts_with(t));
    !passes_through && is_for_people(path)
}

/// Something to read. Not what a tool needs (a changeset, an agent's memory), nor
/// the pages and pictures a program is made of.
pub fn is_for_people(path: &Path) -> bool {
    let Some(kind) = kind(path) else { return false };
    let is_no_part = matches!(kind.as_str(), "md" | "pdf")
        || !path.components().any(|c| {
            let c = c.as_os_str().to_string_lossy();
            matches!(
                c.as_ref(),
                "src" | "Sources" | "assets" | "public" | "static" | "test" | "tests" | "fixtures" | "dist" | "build" | "mock" | "index.html"
            ) || c.ends_with(".xcassets")
        });
    let is_a_tools = path
        .components()
        .any(|c| matches!(c.as_os_str().to_str(), Some(".changeset" | "node_modules" | "memory" | "CHANGELOG.md")));
    is_no_part && !is_a_tools
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use serde_json::json;

    use super::*;

    fn noted(harness: &str, lines: &[Value]) -> Work {
        let mut w = Work::default();
        for l in lines {
            for (name, input) in calls(harness, l) {
                w.note(&name, &input, Path::new("/repo"));
            }
        }
        w
    }

    fn paths(w: &Work) -> Vec<String> {
        w.files.iter().map(|p| p.to_string_lossy().replace('\\', "/")).collect()
    }

    #[test]
    fn claudes_files_and_todos_are_noted() {
        let say = |name: &str, input: Value| json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "x"}, {"type": "tool_use", "name": name, "input": input}]}});
        let w = noted(
            "claude-code",
            &[
                say("Write", json!({"file_path": "/repo/docs/plan.md", "content": "a"})),
                say("Edit", json!({"file_path": "/repo/README.md"})),
                say("Edit", json!({"file_path": "/repo/docs/plan.md"})),
                say("Read", json!({"file_path": "/repo/other.md"})),
                say("Write", json!({"file_path": "/repo/main.rs"})),
                say(
                    "TodoWrite",
                    json!({"todos": [{"content": "One", "status": "completed"}, {"content": "Two", "status": "in_progress"}]}),
                ),
                json!({"type": "user", "message": {"content": "see plan.md"}}),
            ],
        );
        assert_eq!(paths(&w), ["/repo/README.md", "/repo/docs/plan.md"], "the last written is last, only once");
        let steps: Vec<_> = w.steps.iter().map(|s| (s.title.as_str(), s.is_done)).collect();
        assert_eq!(steps, [("One", true), ("Two", false)]);
    }

    #[test]
    fn codexs_patches_and_plan_are_noted() {
        let patch = "*** Begin Patch\n*** Add File: notes/found.md\n+hi\n*** Update File: src/a.rs\n*** End Patch";
        let w = noted(
            "codex",
            &[
                json!({"type": "response_item", "payload": {"type": "custom_tool_call", "name": "apply_patch", "input": patch}}),
                json!({"type": "response_item", "payload": {"type": "function_call", "name": "apply_patch", "arguments": json!({"input": "*** Add File: b.md"}).to_string()}}),
                json!({"type": "response_item", "payload": {"type": "function_call", "name": "update_plan", "arguments": json!({"plan": [{"step": "Look", "status": "pending"}]}).to_string()}}),
            ],
        );
        assert_eq!(paths(&w), ["/repo/notes/found.md", "/repo/b.md"]);
        assert_eq!(
            w.steps,
            [Step {
                title: "Look".into(),
                is_done: false
            }]
        );
    }

    #[test]
    fn antigravitys_files_and_steps_are_noted_and_the_last_list_counts() {
        let w = noted(
            "antigravity",
            &[
                json!({"type": "PLANNER_RESPONSE", "tool_calls": [{"name": "update_steps", "args": {"steps": [{"title": "Old", "status": "pending"}]}}]}),
                json!({"type": "PLANNER_RESPONSE", "tool_calls": [
                    {"name": "write_file", "args": {"Path": "/repo/a.md"}},
                    {"name": "read_file", "args": {"Path": "/repo/b.md"}},
                    {"name": "update_steps", "args": {"steps": [{"title": "New", "status": "completed"}]}}
                ]}),
            ],
        );
        assert_eq!(paths(&w), ["/repo/a.md"]);
        assert_eq!(
            w.steps,
            [Step {
                title: "New".into(),
                is_done: true
            }]
        );
    }

    #[test]
    fn opencodes_todos_and_files_come_from_its_database() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(".local/share/opencode");
        std::fs::create_dir_all(&dir).unwrap();
        let db = rusqlite::Connection::open(dir.join("opencode.db")).unwrap();
        db.execute_batch(
            r#"CREATE TABLE todo (session_id, content, status, position);
               CREATE TABLE part (session_id, time_created, data);
               INSERT INTO todo VALUES ('o1','Second','pending',1), ('o1','First','completed',0), ('o2','Other','pending',0);
               INSERT INTO part VALUES ('o1',2,'{"type":"tool","tool":"write","state":{"input":{"filePath":"/repo/b.pdf"}}}'),
                 ('o1',1,'{"type":"tool","tool":"apply_patch","state":{"input":{"patchText":"*** Add File: a.md"}}}'),
                 ('o1',3,'{"type":"tool","tool":"read","state":{"input":{"filePath":"/repo/c.md"}}}'),
                 ('o1',4,'{"type":"text","text":"x"}');"#,
        )
        .unwrap();
        let w = of_opencode(tmp.path(), "o1", Path::new("/repo")).unwrap();
        assert_eq!(paths(&w), ["/repo/a.md", "/repo/b.pdf"]);
        let steps: Vec<_> = w.steps.iter().map(|s| (s.title.as_str(), s.is_done)).collect();
        assert_eq!(steps, [("First", true), ("Second", false)]);
        assert_eq!(of_opencode(&tmp.path().join("none"), "o1", Path::new("/repo")), None);
    }

    #[test]
    fn a_log_read_before_for_less_is_read_again() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("log");
        let l = json!({"type": "assistant", "message": {"content": [{"name": "Write", "input": {"file_path": "/repo/a.pdf"}}]}});
        std::fs::write(&log, format!("{l}\n")).unwrap();
        let before: Work = serde_json::from_value(json!({"read_to": std::fs::metadata(&log).unwrap().len(), "steps": [], "files": []})).unwrap();
        let now = read_on(&log, before, "claude-code", Path::new("/repo")).unwrap();
        assert_eq!(paths(&now), ["/repo/a.pdf"]);
        assert!(now.docs(Path::new("/repo")).is_empty(), "a PDF is no text");
    }

    #[test]
    fn what_a_tool_needs_is_no_document() {
        for p in [
            "/repo/docs/a.md",
            "/home/me/.claude/plans/x.md",
            "/repo/NOTES.MD",
            "/repo/src/spec.pdf",
            "/repo/shots/home.png",
            "/repo/q4.csv",
        ] {
            assert!(is_doc(Path::new(p)), "{p}");
        }
        for p in [
            "/repo/.changeset/a.md",
            "/home/me/.claude/projects/x/memory/a.md",
            "/private/tmp/pr.md",
            "/repo/CHANGELOG.md",
            "/repo/a.rs",
            "/repo/web/src/logo.svg",
            "/repo/web/index.html",
            "/repo/ios/Assets.xcassets/a.png",
            "/repo/mdx",
        ] {
            assert!(!is_doc(Path::new(p)), "{p}");
        }
    }

    #[test]
    fn a_log_is_read_on_from_where_it_was_left() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("log");
        let wrote = |p: &str| json!({"type": "assistant", "message": {"content": [{"name": "Write", "input": {"file_path": p}}]}}).to_string();
        let mut f = std::fs::File::create(&log).unwrap();
        writeln!(f, "{}", wrote("/repo/a.md")).unwrap();
        let half = wrote("/repo/b.md");
        write!(f, "{}", &half[..20]).unwrap();
        let look = |w: Work| read_on(&log, w, "claude-code", Path::new("/repo")).unwrap();
        let first = look(Work::default());
        assert_eq!(paths(&first), ["/repo/a.md"], "a half-written line waits");
        writeln!(f, "{}", &half[20..]).unwrap();
        let second = look(first);
        assert_eq!(paths(&second), ["/repo/a.md", "/repo/b.md"]);
        assert_eq!(second.read_to, std::fs::metadata(&log).unwrap().len());
        assert_eq!(look(second.clone()), second);

        std::fs::write(&log, wrote("/repo/c.md") + "\n").unwrap();
        assert_eq!(paths(&look(second)), ["/repo/c.md"], "a shorter log is another one");
    }

    #[test]
    fn documents_are_the_files_as_they_are_now() {
        let tmp = tempfile::tempdir().unwrap();
        let at = |p: &str, text: &str| {
            let p = tmp.path().join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
            p
        };
        let work = Work {
            files: vec![
                at("a/plan.md", "older"),
                at("b/plan.md", "newer"),
                at("empty.md", " \n"),
                at("huge.md", &"x".repeat(TEXT + 1)),
                tmp.path().join("gone.md"),
            ],
            ..Work::default()
        };
        let docs = work.docs(tmp.path());
        let mut names: Vec<_> = docs.iter().map(|d| (d.name.as_str(), d.content.as_str())).collect();
        names.sort_unstable();
        assert_eq!(names, [("a/plan.md", "older"), ("plan.md", "newer")]);
        assert!(docs[0].written >= docs[1].written);
    }
}
