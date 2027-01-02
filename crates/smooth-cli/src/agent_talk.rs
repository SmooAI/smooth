//! An agent's whole conversation, for the apps: what the person wrote, what it
//! said, and what it did in between, whatever harness it runs on. Read from the
//! harness's own log, and written to by typing in the agent's terminal, so what is
//! said here is the same session as the one in the terminal.
//!
//! The apps ask every second or two and a log can be hundreds of megabytes, so a
//! look reads one page of it. A place in a log is a byte offset, and for OpenCode,
//! which keeps a database, the number of a message.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::Value;
use smooth_pearls::MailStore;
use smooth_tmux::detect::{detect_state, PaneState};

use crate::agent_terminal::{self, Screen};
use crate::mail_roster::{antigravity_request, is_mid_turn_of, log_of, open_db, text_of, with_opencode_parts, Dirs};

/// A page is at least this many things said, if there are.
const PAGE: usize = 30;
/// And at most this many, with this much text between them: a phone takes 1 MB at once.
const MOST: usize = 160;
const TEXT: usize = 500 * 1024;
/// One thing said, and one side of a step.
const ONE: usize = 48 * 1024;
const FIRST_READ: u64 = 512 * 1024;
const LONGEST_READ: u64 = 64 * 1024 * 1024;
/// How far after a step its result is looked for.
const RESULT_WITHIN: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum By {
    You,
    Agent,
    /// Steps, one after the other without a word between them.
    Work,
    /// Something about the session itself.
    Note,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Item {
    /// The place of its first line. The same thing has the same id in every look.
    id: String,
    by: By,
    /// Markdown when an agent says it. For work: all of it in a few words.
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Step {
    id: String,
    title: String,
    /// Its result isn't in yet.
    is_running: bool,
    is_failed: bool,
    #[serde(skip)]
    kind: Kind,
    #[serde(skip)]
    call: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Run,
    Read,
    Search,
    Edit,
    Web,
    Agent,
    Other,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Talk {
    items: Vec<Item>,
    /// Ask for what is before this place.
    from: u64,
    /// Ask for what is after this one. What isn't finished comes again.
    to: u64,
    is_start: bool,
    is_working: bool,
    /// It runs in a terminal of ours, so it can be typed to, stopped and answered.
    can_type: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    question: Option<Question>,
}

/// A question that its terminal shows, with a list to choose from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Question {
    /// Changes with anything about it, so an answer can't go to another one.
    id: String,
    text: String,
    /// What an option says more than its name is on lines after it. None: this one
    /// can only be answered in its terminal.
    options: Vec<String>,
    /// Words of the person's own are an answer too.
    takes_words: bool,
}

/// A question, and what the screen says about choosing.
struct Asked {
    question: Question,
    selected: usize,
    /// The option to write words of one's own in.
    own: Option<usize>,
}

/// Which part of a conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    End,
    Before(u64),
    After(u64),
}

/// All there is to know about one step.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Detail {
    title: String,
    asked: String,
    came_back: String,
}

// ── One line of a log ─────────────────────────────────────────────────

/// What a line of a log adds.
enum Said {
    Text(By, String),
    Call { id: String, name: String, input: Value },
    Result { of: String, text: String, is_failed: bool },
}

fn said(harness: &str, l: &Value) -> Vec<Said> {
    match harness {
        "codex" => codex(l),
        "antigravity" => antigravity(l),
        "opencode" => opencode(l),
        _ => claude(l),
    }
}

fn word(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// What Claude Code records as the person's but isn't: reminders, notices of its
/// own. A command they ran is theirs.
fn persons(text: &str) -> Option<String> {
    let text = text.trim();
    if let Some((_, rest)) = text.split_once("<command-name>") {
        let name = rest.split("</command-name>").next()?.trim();
        let args = text
            .split_once("<command-args>")
            .and_then(|(_, r)| r.split("</command-args>").next())
            .unwrap_or_default();
        return Some(format!("{name} {}", args.trim()).trim().to_string());
    }
    (!text.is_empty() && !text.starts_with('<')).then(|| text.to_string())
}

fn claude(l: &Value) -> Vec<Said> {
    if l["isMeta"] == true || l["isSidechain"] == true {
        return Vec::new();
    }
    if l["isCompactSummary"] == true {
        return vec![Said::Text(By::Note, "Made room: what came before was summarized for the agent.".into())];
    }
    let by = match l["type"].as_str() {
        Some("user") => By::You,
        Some("assistant") => By::Agent,
        // Written while it was working.
        Some("attachment") if l["attachment"]["type"] == "queued_command" => {
            let a = &l["attachment"];
            let is_own = a["commandMode"].as_str().is_some_and(|m| m != "prompt");
            let text = persons(&text_of(&a["prompt"])).filter(|_| !is_own);
            return text.map(|t| Said::Text(By::You, t)).into_iter().collect();
        }
        _ => return Vec::new(),
    };
    let content = &l["message"]["content"];
    let one = [content.clone()];
    let mut out = Vec::new();
    for part in content.as_array().map_or(&one[..], Vec::as_slice) {
        match part["type"].as_str() {
            Some("tool_use") => out.push(Said::Call {
                id: word(&part["id"]),
                name: word(&part["name"]),
                input: part["input"].clone(),
            }),
            Some("tool_result") => out.push(Said::Result {
                of: word(&part["tool_use_id"]),
                text: text_of(&part["content"]),
                is_failed: part["is_error"] == true,
            }),
            Some("image") if by == By::You => out.push(Said::Text(by, "[picture]".into())),
            None | Some("text") => {
                let text = part.as_str().or_else(|| part["text"].as_str()).unwrap_or_default();
                if by == By::You && text.starts_with("[Request interrupted") {
                    out.push(Said::Text(By::Note, "Stopped".into()));
                    continue;
                }
                let text = if by == By::You { persons(text) } else { Some(text.trim().to_string()) };
                out.extend(text.filter(|t| !t.is_empty()).map(|t| Said::Text(by, t)));
            }
            _ => {}
        }
    }
    out
}

/// A turn that ended without an answer.
fn failed(why: &Value) -> Said {
    let why = why.as_str().unwrap_or_default().trim();
    Said::Text(
        By::Note,
        if why.is_empty() {
            "It ended with an error".into()
        } else {
            format!("It ended with an error: {why}")
        },
    )
}

fn codex(l: &Value) -> Vec<Said> {
    let p = &l["payload"];
    let kind = p["type"].as_str().unwrap_or_default();
    if l["type"] == "event_msg" && kind == "turn_aborted" {
        return vec![Said::Text(By::Note, "Stopped".into())];
    }
    if l["type"] == "event_msg" && kind == "error" {
        return vec![failed(&p["message"])];
    }
    if l["type"] == "compacted" {
        return vec![Said::Text(By::Note, "Made room: what came before was summarized for the agent.".into())];
    }
    if l["type"] != "response_item" {
        return Vec::new();
    }
    let call = || word(&p["call_id"]);
    match kind {
        "message" => {
            let text = text_of(&p["content"]);
            let by = match p["role"].as_str() {
                Some("assistant") => By::Agent,
                // Codex records its own setup text as the user's.
                Some("user") if !text.starts_with('<') && !text.starts_with("# AGENTS.md") => By::You,
                _ => return Vec::new(),
            };
            if text.is_empty() {
                return Vec::new();
            }
            vec![Said::Text(by, text)]
        }
        "function_call" | "custom_tool_call" => {
            let raw = p["arguments"].as_str().or_else(|| p["input"].as_str()).unwrap_or_default();
            vec![Said::Call {
                id: call(),
                name: word(&p["name"]),
                input: serde_json::from_str(raw).unwrap_or_else(|_| Value::from(raw)),
            }]
        }
        "local_shell_call" => vec![Said::Call {
            id: call(),
            name: "shell".into(),
            input: p["action"].clone(),
        }],
        "function_call_output" | "custom_tool_call_output" | "local_shell_call_output" => {
            let out = &p["output"];
            // A string with JSON in it, a string, or a list of parts.
            let inner: Option<Value> = out.as_str().and_then(|s| serde_json::from_str(s).ok()).filter(Value::is_object);
            let text = inner
                .as_ref()
                .and_then(|v| v["output"].as_str())
                .map_or_else(|| text_of(out), ToString::to_string);
            let is_failed = inner.is_some_and(|v| v["metadata"]["exit_code"].as_i64().is_some_and(|c| c != 0));
            vec![Said::Result { of: call(), text, is_failed }]
        }
        _ => Vec::new(),
    }
}

/// Antigravity doesn't say which step a result is of: they come in order.
const NEXT: &str = "";

fn antigravity(l: &Value) -> Vec<Said> {
    let content = l["content"].as_str().unwrap_or_default().trim();
    let text = |by, t: &str| (!t.is_empty()).then(|| Said::Text(by, t.to_string()));
    match l["type"].as_str() {
        Some("USER_INPUT") => text(By::You, antigravity_request(content)).into_iter().collect(),
        Some("PLANNER_RESPONSE") => {
            let calls = l["tool_calls"].as_array().into_iter().flatten().map(|c| Said::Call {
                id: NEXT.into(),
                name: word(&c["name"]),
                input: c["args"].clone(),
            });
            text(By::Agent, content).into_iter().chain(calls).collect()
        }
        Some("SYSTEM_MESSAGE" | "CHECKPOINT") | None => Vec::new(),
        Some(_) if l["source"] == "MODEL" => vec![Said::Result {
            of: NEXT.into(),
            text: content.to_string(),
            is_failed: l["status"] == "ERROR" || l["exit_code"].as_i64().is_some_and(|c| c != 0),
        }],
        Some(_) => Vec::new(),
    }
}

/// A row of its database, with the row's type put in as `type`.
fn opencode(l: &Value) -> Vec<Said> {
    match l["type"].as_str() {
        Some("user") => persons(&text_of(&l["text"])).map(|t| Said::Text(By::You, t)).into_iter().collect(),
        Some("compaction") => vec![Said::Text(By::Note, "Made room: what came before was summarized for the agent.".into())],
        Some("idle") => vec![failed(&l["error"]["message"])],
        Some("assistant") => {
            let mut out = Vec::new();
            for p in l["content"].as_array().into_iter().flatten() {
                match p["type"].as_str() {
                    Some("text") => {
                        let text = p["text"].as_str().unwrap_or_default().trim();
                        if !text.is_empty() {
                            out.push(Said::Text(By::Agent, text.to_string()));
                        }
                    }
                    Some("tool") => {
                        let state = &p["state"];
                        out.push(Said::Call {
                            id: word(&p["id"]),
                            name: word(&p["name"]),
                            input: state["input"].clone(),
                        });
                        if let Some(end @ ("completed" | "error")) = state["status"].as_str() {
                            let text = text_of(&state["content"]);
                            out.push(Said::Result {
                                of: word(&p["id"]),
                                text: if text.is_empty() { text_of(&state["error"]["message"]) } else { text },
                                is_failed: end == "error",
                            });
                        }
                    }
                    _ => {}
                }
            }
            match l["error"]["type"].as_str() {
                None => {}
                Some("aborted") => out.push(Said::Text(By::Note, "Stopped".into())),
                Some(_) => out.push(failed(&l["error"]["message"])),
            }
            out
        }
        _ => Vec::new(),
    }
}

// ── What a step is about ──────────────────────────────────────────────

fn kind_of(tool: &str) -> Kind {
    let tool = tool.to_ascii_lowercase();
    match tool.as_str() {
        "bash" | "shell" | "exec" | "exec_command" | "shell_command" | "local_shell" | "run_command" | "write_stdin" | "bashoutput" => Kind::Run,
        "read" | "view_file" | "read_file" | "view_image" | "notebookread" => Kind::Read,
        "grep" | "glob" | "ls" | "list" | "list_dir" | "grep_search" | "find_by_name" | "codebase_search" | "toolsearch" => Kind::Search,
        "edit"
        | "write"
        | "multiedit"
        | "notebookedit"
        | "apply_patch"
        | "write_file"
        | "edit_file"
        | "write_to_file"
        | "replace_file_content"
        | "multi_replace_file_content" => Kind::Edit,
        "webfetch" | "websearch" | "web_search" | "search_web" | "read_url_content" => Kind::Web,
        "agent" | "task" | "spawn_agent" => Kind::Agent,
        _ => Kind::Other,
    }
}

/// What it was asked, in the words that say most.
fn about(input: &Value) -> String {
    const TELLING: [&str; 21] = [
        "description",
        "toolSummary",
        "command",
        "cmd",
        "CommandLine",
        "file_path",
        "filePath",
        "path",
        "Path",
        "AbsolutePath",
        "TargetFile",
        "notebook_path",
        "pattern",
        "query",
        "Query",
        "url",
        "Url",
        "prompt",
        "skill",
        "subject",
        "message",
    ];
    let first = |s: &str| s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().to_string();
    if let Some(s) = input.as_str() {
        // The first file of a patch says more than "*** Begin Patch".
        let file = s.lines().find_map(|l| {
            ["*** Update File: ", "*** Add File: ", "*** Delete File: "]
                .iter()
                .find_map(|p| l.strip_prefix(p))
        });
        return file.map_or_else(|| first(s), ToString::to_string);
    }
    if let Some(q) = input["questions"][0]["question"].as_str() {
        return first(q);
    }
    TELLING.iter().map(|k| &input[*k]).find(|v| !v.is_null()).map_or_else(String::new, |v| match v {
        Value::String(s) => first(s),
        Value::Array(words) => words.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    })
}

fn title(name: &str, input: &Value) -> String {
    let (kind, about) = (kind_of(name), about(input));
    let file = || about.rsplit(['/', '\\']).next().unwrap_or(&about).to_string();
    // `mcp__smooth__browse_open` is "browse open".
    let plain = || name.rsplit("__").next().unwrap_or(name).replace('_', " ");
    let text = match kind {
        _ if about.is_empty() => plain(),
        Kind::Run | Kind::Agent => about,
        Kind::Read => format!("Read {}", file()),
        Kind::Edit => format!("Edited {}", file()),
        Kind::Search => format!("Searched for {about}"),
        Kind::Web => format!("Looked up {about}"),
        Kind::Other => format!("{}: {about}", plain()),
    };
    smooth_pearls::team_store::one_line(&short(&text, 200))
}

/// "Ran 2 commands, read a file": all steps of one stretch.
fn in_short(steps: &[Step]) -> String {
    if let [only] = steps {
        return only.title.clone();
    }
    let said = |kind: Kind, one: &str, many: &str| match steps.iter().filter(|s| s.kind == kind).count() {
        0 => None,
        1 => Some(one.to_string()),
        n => Some(many.replace('#', &n.to_string())),
    };
    let parts: Vec<String> = [
        said(Kind::Run, "ran a command", "ran # commands"),
        said(Kind::Edit, "edited a file", "made # edits"),
        said(Kind::Read, "read a file", "read # files"),
        said(Kind::Search, "searched once", "searched # times"),
        said(Kind::Web, "looked something up", "looked up # things"),
        said(Kind::Agent, "asked a helper", "asked # helpers"),
        said(Kind::Other, "used a tool", "used tools # times"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut all = parts.join(", ");
    if let Some(first) = all.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    all
}

/// At most `most` bytes, cut between two characters.
fn short(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_string();
    }
    let end = (0..=most).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0);
    format!("{}…", &text[..end])
}

// ── A page ────────────────────────────────────────────────────────────

/// Lines of a log, each with its place and the place after it.
type Lines = Vec<(u64, u64, Value)>;

/// The items in these lines. Results without their step are left out: that is on
/// the page before.
fn items(harness: &str, lines: &Lines) -> Vec<(u64, Item)> {
    let mut out: Vec<(u64, Item)> = Vec::new();
    // Where each open step is.
    let mut open: Vec<(usize, usize)> = Vec::new();
    for (place, _, l) in lines {
        let at = ["timestamp", "created_at"].iter().find_map(|k| l[*k].as_str()).map(ToString::to_string);
        for (n, one) in said(harness, l).into_iter().enumerate() {
            let id = format!("{place}.{n}");
            match one {
                Said::Text(by, text) => {
                    // Whatever is said next, what came before it is over.
                    if by != By::Agent {
                        for (i, s) in std::mem::take(&mut open) {
                            out[i].1.steps[s].is_running = false;
                        }
                    }
                    out.push((
                        *place,
                        Item {
                            id,
                            by,
                            text: short(&text, ONE),
                            at: at.clone(),
                            steps: Vec::new(),
                        },
                    ));
                }
                Said::Call { id: call, name, input } => {
                    let step = Step {
                        id: id.clone(),
                        title: title(&name, &input),
                        is_running: true,
                        is_failed: false,
                        kind: kind_of(&name),
                        call,
                    };
                    if !matches!(out.last(), Some((_, i)) if i.by == By::Work) {
                        out.push((
                            *place,
                            Item {
                                id,
                                by: By::Work,
                                text: String::new(),
                                at: at.clone(),
                                steps: Vec::new(),
                            },
                        ));
                    }
                    let i = out.len() - 1;
                    out[i].1.steps.push(step);
                    open.push((i, out[i].1.steps.len() - 1));
                }
                Said::Result { of, is_failed, .. } => {
                    if let Some(k) = open.iter().position(|(i, s)| out[*i].1.steps[*s].call == of) {
                        let (i, s) = open.remove(k);
                        let step = &mut out[i].1.steps[s];
                        step.is_running = false;
                        step.is_failed = is_failed;
                    }
                }
            }
        }
    }
    for (_, i) in &mut out {
        if i.by == By::Work {
            i.text = in_short(&i.steps);
        }
    }
    out
}

/// The whole lines of `log` in `from..to`. One that starts before `from` or isn't
/// finished isn't there.
fn lines_in(log: &Path, from: u64, to: u64) -> Result<Lines> {
    let mut f = std::fs::File::open(log)?;
    // From one byte earlier, to see whether a line starts here.
    let start = from.saturating_sub(1);
    f.seek(SeekFrom::Start(start))?;
    let mut raw = Vec::new();
    f.take(to.saturating_sub(start)).read_to_end(&mut raw)?;
    let mut place = start;
    let mut out = Vec::new();
    for (n, line) in raw.split_inclusive(|b| *b == b'\n').enumerate() {
        let end = place + line.len() as u64;
        let is_whole = (n > 0 || from == 0) && line.ends_with(b"\n");
        if is_whole {
            if let Ok(v) = serde_json::from_slice(line) {
                out.push((place, end, v));
            }
        }
        place = end;
    }
    Ok(out)
}

/// Everything after the last thing that can still change.
fn settled(items: &[(u64, Item)], after_all: u64) -> u64 {
    let changing = items.iter().position(|(_, i)| i.steps.iter().any(|s| s.is_running));
    // More steps can join the last ones.
    let last = items.len().checked_sub(1).filter(|n| items[*n].1.by == By::Work);
    changing.into_iter().chain(last).min().map_or(after_all, |n| items[n].0)
}

/// As much of the end of `items` as fits, starting with something said.
fn page(mut items: Vec<(u64, Item)>) -> (Vec<(u64, Item)>, bool) {
    let mut room = TEXT;
    let fits = items
        .iter()
        .rev()
        .take(MOST)
        .take_while(|(_, i)| {
            let size = i.text.len() + i.steps.iter().map(|s| s.title.len() + 80).sum::<usize>() + 80;
            let is_in = size <= room;
            room = room.saturating_sub(size);
            is_in
        })
        .count();
    let cut = items.len() - fits;
    items.drain(..cut);
    (items, cut > 0)
}

fn from_log(log: &Path, harness: &str, part: Part) -> Result<Talk> {
    let len = std::fs::metadata(log)?.len();
    let part = match part {
        // Another log in its place, or too much to catch up with.
        Part::After(n) if n > len || len - n > FIRST_READ * 8 => Part::End,
        p => p,
    };
    if let Part::After(n) = part {
        let lines = lines_in(log, n, len)?;
        let end = lines.last().map_or(n, |(_, end, _)| *end);
        let items = items(harness, &lines);
        let to = settled(&items, end);
        return Ok(Talk {
            from: n,
            to,
            items: items.into_iter().map(|(_, i)| i).collect(),
            ..Talk::default()
        });
    }
    let end = if let Part::Before(n) = part { n.min(len) } else { len };
    let mut span = FIRST_READ;
    loop {
        let from = end.saturating_sub(span);
        let lines = lines_in(log, from, end)?;
        let after_all = lines.last().map_or(end, |(_, end, _)| *end);
        let mut all = items(harness, &lines);
        if from > 0 {
            // Steps at the start may belong with ones before them, and what they
            // came back with may be in lines whose step isn't here.
            let first = all.iter().position(|(_, i)| i.by != By::Work).unwrap_or(all.len());
            all.drain(..first);
        }
        if all.len() < PAGE && from > 0 && span < LONGEST_READ {
            span *= 4;
            continue;
        }
        let (mut all, was_cut) = page(all);
        if was_cut {
            let first = all.iter().position(|(_, i)| i.by != By::Work).unwrap_or(0);
            all.drain(..first);
        }
        let is_start = from == 0 && !was_cut;
        let to = settled(&all, after_all);
        return Ok(Talk {
            from: if is_start { 0 } else { all.first().map_or(from, |(place, _)| *place) },
            to,
            is_start,
            items: all.into_iter().map(|(_, i)| i).collect(),
            ..Talk::default()
        });
    }
}

fn opencode_rows(home: &Path, session: &str, from: u64, to: u64, most: usize) -> Option<Lines> {
    let db = open_db(&home.join(".local/share/opencode/opencode.db"))?;
    let mut q = db
        .prepare(
            // A turn that never got as far as an answer has its error at its end only.
            "SELECT seq, type, time_created, data, id FROM session_message AS m
             WHERE session_id = ?1 AND seq >= ?2 AND seq < ?3 AND (type IN ('user','assistant','compaction')
                OR type = 'idle' AND json_extract(data, '$.outcome') = 'failed' AND (
                    SELECT json_extract(data, '$.error') FROM session_message WHERE session_id = ?1 AND seq < m.seq ORDER BY seq DESC LIMIT 1
                ) IS NULL)
             ORDER BY seq DESC LIMIT ?4",
        )
        .ok()?;
    let (from, to) = (i64::try_from(from).unwrap_or(i64::MAX), i64::try_from(to).unwrap_or(i64::MAX));
    let rows = q
        .query_map(rusqlite::params![session, from, to, i64::try_from(most).unwrap_or(i64::MAX)], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })
        .ok()?;
    let mut out: Lines = rows
        .flatten()
        .filter_map(|(seq, kind, at, data, id)| {
            let mut v = with_opencode_parts(&db, &id, serde_json::from_str(&data).ok()?);
            let o = v.as_object_mut()?;
            o.insert("type".into(), kind.into());
            o.insert("timestamp".into(), chrono::DateTime::from_timestamp_millis(at)?.to_rfc3339().into());
            let seq = u64::try_from(seq).ok()?;
            Some((seq, seq + 1, v))
        })
        .collect();
    out.reverse();
    Some(out)
}

fn from_opencode(home: &Path, session: &str, part: Part) -> Talk {
    let (from, to) = match part {
        Part::End => (0, u64::MAX),
        Part::Before(n) => (0, n),
        Part::After(n) => (n, u64::MAX),
    };
    let lines = opencode_rows(home, session, from, to, MOST).unwrap_or_default();
    let is_all = lines.len() < MOST;
    let end = lines.last().map_or(if to == u64::MAX { from } else { to }, |(_, end, _)| *end);
    let (mut all, was_cut) = page(items("opencode", &lines));
    let is_start = is_all && !was_cut && !matches!(part, Part::After(_));
    if !is_start && !matches!(part, Part::After(_)) {
        let first = all.iter().position(|(_, i)| i.by != By::Work).unwrap_or(0);
        all.drain(..first);
    }
    // An answer is written into its row while it comes.
    let unfinished = lines.last().filter(|(_, _, l)| l["type"] == "assistant" && l["time"]["completed"].is_null());
    let to = settled(&all, end).min(unfinished.map_or(u64::MAX, |(place, ..)| *place));
    Talk {
        from: all.first().filter(|_| !is_start).map_or(0, |(place, _)| *place),
        to,
        is_start,
        items: all.into_iter().map(|(_, i)| i).collect(),
        ..Talk::default()
    }
}

/// One page of a session. Nothing of the terminal is in it yet.
fn read(dirs: &Dirs, harness: &str, session: &str, part: Part) -> Result<Talk> {
    let mut talk = if harness == "opencode" {
        from_opencode(&dirs.home, session, part)
    } else {
        match log_of(dirs, harness, session).filter(|p| p.is_file()) {
            Some(log) => from_log(&log, harness, part)?,
            // Nothing was said yet.
            None => Talk {
                is_start: true,
                ..Talk::default()
            },
        }
    };
    talk.is_working = is_mid_turn_of(dirs, harness, session);
    Ok(talk)
}

/// A step's own words, and what came back.
fn step(dirs: &Dirs, harness: &str, session: &str, id: &str) -> Result<Detail> {
    let (place, n) = id.split_once('.').context("no such step")?;
    let (place, n): (u64, usize) = (place.parse()?, n.parse()?);
    let lines = if harness == "opencode" {
        opencode_rows(&dirs.home, session, place, place + 1, 1).unwrap_or_default()
    } else {
        let log = log_of(dirs, harness, session).context("its log is gone")?;
        let len = std::fs::metadata(&log)?.len();
        lines_in(&log, place, len.min(place + RESULT_WITHIN))?
    };
    let mut lines = lines.iter();
    let first = lines.next().filter(|(p, ..)| *p == place).context("no such step")?;
    let here = said(harness, &first.2);
    let Some(Said::Call { id: call, name, input }) = here.get(n) else {
        bail!("no such step")
    };
    // Without names, the results come in the order of the steps.
    let mut skip = here[..n].iter().filter(|s| matches!(s, Said::Call { id, .. } if id == call)).count();
    let mut came_back = String::new();
    let rest = here.iter().skip(n + 1).map(|s| match s {
        Said::Result { of, text, .. } => Some((of.clone(), text.clone())),
        _ => None,
    });
    let later = lines.flat_map(|(_, _, l)| said(harness, l)).map(|s| match s {
        Said::Result { of, text, .. } => Some((of, text)),
        _ => None,
    });
    for (_, text) in rest.chain(later).flatten().filter(|(of, _)| of == call) {
        if skip == 0 {
            came_back = text;
            break;
        }
        skip -= 1;
    }
    Ok(Detail {
        title: title(name, input),
        asked: short(&asked(input), ONE),
        came_back: short(&came_back, ONE),
    })
}

/// What a step was given, to be read by a person.
fn asked(input: &Value) -> String {
    if let Some(s) = input.as_str() {
        return s.to_string();
    }
    if let Some(command) = ["command", "cmd", "CommandLine"].iter().find_map(|k| input[*k].as_str()) {
        return command.to_string();
    }
    let Some(fields) = input.as_object() else { return String::new() };
    let field = |(k, v): (&String, &Value)| match v {
        Value::String(s) if s.contains('\n') => format!("{k}:\n{s}"),
        Value::String(s) => format!("{k}: {s}"),
        v => format!("{k}: {v}"),
    };
    fields.iter().map(field).collect::<Vec<_>>().join("\n")
}

// ── Its terminal ──────────────────────────────────────────────────────

/// The number and words of a line in a list to choose from, and whether it is
/// the one that Return takes.
fn option(line: &str) -> Option<(usize, String, bool)> {
    let line = line.trim_matches(|c: char| c.is_whitespace() || "│┃|".contains(c));
    let rest = line.trim_start_matches(['❯', '›', '>', '●']).trim_start();
    let (n, words) = rest.split_once(". ")?;
    let words = words.trim();
    (!words.is_empty() && n.len() <= 2).then_some(())?;
    Some((n.parse().ok()?, words.to_string(), rest.len() != line.len()))
}

/// What a program writes below a list to choose from.
const CHOOSING: [&str; 10] = [
    "esc to cancel",
    "enter to select",
    "enter to confirm",
    "press enter",
    "enter confirm",
    "enter submit",
    "esc dismiss",
    "esc skip",
    "↑/↓ navigate",
    "↑/↓ to navigate",
];

/// The question that a terminal shows. Not `detect_state`: "Esc to cancel" is below
/// most of them, and it takes that for work.
fn question(screen: &str) -> Option<Asked> {
    let bare = |l: &str| l.trim_matches(|c: char| c.is_whitespace() || "│┃".contains(c)).to_string();
    let raw: Vec<&str> = screen.lines().collect();
    let lines: Vec<String> = raw.iter().map(|l| bare(l)).collect();
    let is_rule = |l: &str| l.chars().count() > 8 && l.chars().all(|c| "─━═▔╭╮╰╯┌┐└┘".contains(c));
    // The program that asks has the bottom of the screen, where there is else a place to write.
    let bottom = (0..lines.len()).rev().filter(|i| !lines[*i].is_empty()).take(3).collect::<Vec<_>>();
    let says = |i: &usize, what: &[&str]| what.iter().any(|w| lines[*i].to_lowercase().contains(w));
    if bottom.iter().any(|i| says(i, &["to interrupt", "esc interrupt", "for shortcuts"])) {
        return None;
    }
    let footer = bottom.iter().filter(|i| says(i, &CHOOSING)).min().copied()?;

    let start = (0..footer).rposition(|i| option(raw[i]).is_some_and(|(n, ..)| n == 1));
    let mut options: Vec<String> = Vec::new();
    let mut selected = None;
    let mut is_gap = false;
    for i in start.map_or(footer..footer, |s| s..footer) {
        match option(raw[i]) {
            Some((n, words, is_selected)) if n == options.len() + 1 => {
                if is_selected {
                    selected = Some(options.len());
                }
                options.push(words);
                is_gap = false;
            }
            _ if lines[i].is_empty() || is_rule(&lines[i]) => is_gap = true,
            // More about the option above it.
            _ if !is_gap => {
                if let Some(last) = options.last_mut() {
                    last.push('\n');
                    last.push_str(&lines[i]);
                }
            }
            _ => {}
        }
    }

    let end = start.unwrap_or(footer);
    let is_boxed = |i: usize| raw[i].trim_start().starts_with('┃');
    let text = (end.saturating_sub(24)..end)
        .rev()
        // Up to a line across, what was said before, or the end of its box.
        .take_while(|i| !is_rule(&lines[*i]) && !raw[*i].starts_with(['•', '›', '❯', '⏺', '●', '>']) && is_boxed(*i) == is_boxed(end))
        .map(|i| lines[i].as_str())
        .filter(|l| l.is_empty() || !l.chars().all(|c| c == '╌'))
        .collect::<Vec<_>>();
    let text = text.into_iter().rev().collect::<Vec<_>>().join("\n");
    let mut text = text.trim().to_string();
    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }

    // One that takes several answers, or doesn't show where it stands, isn't for two buttons.
    let is_ticked = options
        .iter()
        .any(|o| ["[ ]", "[x]", "[✔]", "[✓]", "☐", "☑", "◯", "◉"].iter().any(|t| o.starts_with(t)));
    if options.len() < 2 || is_ticked || selected.is_none() {
        options.clear();
    }
    if text.is_empty() && options.is_empty() {
        return None;
    }
    let own = options.iter().position(|o| o.starts_with("Type something"));
    if let Some(n) = own {
        // Said with the place to write instead.
        options[n] = "Type something".into();
    }
    let id = fingerprint(&format!("{text}\n{}", options.join("\n")));
    let question = Question {
        id,
        text: short(&text, ONE),
        takes_words: own.is_some(),
        options,
    };
    Some(Asked {
        question,
        selected: selected.unwrap_or(0),
        own,
    })
}

fn fingerprint(s: &str) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(s.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// The next key towards option `n` of the question `id`: `None` when another
/// question is there, or none.
fn key_towards(screen: &str, id: &str, n: usize) -> Option<&'static str> {
    let asked = question(screen)?;
    if asked.question.id != id || n >= asked.question.options.len() {
        return None;
    }
    Some(match asked.selected.cmp(&n) {
        std::cmp::Ordering::Less => "Down",
        std::cmp::Ordering::Greater => "Up",
        std::cmp::Ordering::Equal => "Enter",
    })
}

struct Agent {
    harness: String,
    session: Option<String>,
    terminal: Option<String>,
}

impl Agent {
    fn terminal(&self) -> Result<String> {
        self.terminal.clone().context("It runs in a window of its own, so that only works there")
    }
}

fn find(store: &MailStore, dirs: &Dirs, name: &str) -> Result<Agent> {
    let agent = store.get_agent(name)?.with_context(|| format!("no agent called '{name}'"))?;
    let session = crate::agent_session::session_of(store, dirs, &agent)?;
    let terminal = session
        .as_deref()
        .and_then(crate::agent_session::terminal_name)
        .filter(|t| agent_terminal::exists(t));
    Ok(Agent {
        harness: agent.harness,
        session,
        terminal,
    })
}

/// One page of what was said, and what its terminal asks now.
///
/// # Errors
/// Returns an error when there is no such agent, or its log can't be read.
pub fn talk(store: &MailStore, name: &str, part: Part) -> Result<Talk> {
    let dirs = Dirs::real();
    let agent = find(store, &dirs, name)?;
    let mut talk = match &agent.session {
        Some(s) => read(&dirs, &agent.harness, s, part)?,
        None => Talk {
            is_start: true,
            ..Talk::default()
        },
    };
    talk.can_type = agent.terminal.is_some();
    if let Some(shown) = agent.terminal.as_deref().and_then(agent_terminal::screen) {
        talk.question = question(&shown.text).map(|a| a.question);
        // The log is a step behind.
        match detect_state(&shown.text) {
            _ if talk.question.is_some() => talk.is_working = false,
            PaneState::Working => talk.is_working = true,
            // OpenCode's screen doesn't always say that it works. Its log does.
            PaneState::Idle if agent.harness != "opencode" => talk.is_working = false,
            _ => {}
        }
    }
    Ok(talk)
}

/// # Errors
/// Returns an error when there is no such agent or step.
pub fn detail(store: &MailStore, name: &str, id: &str) -> Result<Detail> {
    let dirs = Dirs::real();
    let agent = find(store, &dirs, name)?;
    step(&dirs, &agent.harness, &agent.session.context("nothing was said yet")?, id)
}

/// What can be typed. An escape in it could end the paste and press keys.
fn typeable(text: &str) -> String {
    text.trim().chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect()
}

/// Write to it, as if typed in its terminal. One in a window of its own gets it as
/// a message from the person instead. Returns a word about it.
///
/// # Errors
/// Returns an error when it can't take one now.
pub fn say(store: &MailStore, me: &str, name: &str, text: &str) -> Result<String> {
    let agent = find(store, &Dirs::real(), name)?;
    let text = typeable(text);
    if text.is_empty() {
        bail!("There is nothing to send");
    }
    let Some(terminal) = agent.terminal else {
        store.send_from_user(me, name, &text)?;
        return Ok("Sent as a message: it runs in a window of its own".into());
    };
    let shown = agent_terminal::screen(&terminal).with_context(|| format!("{name} has ended"))?;
    if let Some(asked) = question(&shown.text) {
        let Some(own) = asked.own else {
            bail!("{name} asks something first. Answer that, then write");
        };
        go_to(&terminal, name, &asked.question.id, own)?;
        // One line: a Return in it would send what is there so far.
        agent_terminal::type_text(&terminal, &text.split_whitespace().collect::<Vec<_>>().join(" "));
        std::thread::sleep(Duration::from_millis(250));
        agent_terminal::press(&terminal, "Enter");
        return Ok(String::new());
    }
    // A command is looked up while it is typed, so that one isn't pasted.
    if text.starts_with('/') && !text.contains('\n') {
        agent_terminal::type_text(&terminal, &text);
    } else {
        agent_terminal::paste(&terminal, &text);
    }
    // A Return that comes with the text is taken as part of it.
    std::thread::sleep(Duration::from_millis(250));
    agent_terminal::press(&terminal, "Enter");
    Ok(String::new())
}

/// Stop what it does now. It stays there and can go on.
///
/// # Errors
/// Returns an error when it runs where we can't reach it.
pub fn stop(store: &MailStore, name: &str) -> Result<()> {
    let dirs = Dirs::real();
    let agent = find(store, &dirs, name)?;
    let terminal = agent.terminal()?;
    let is_working = |s: &Screen| {
        let by_log = || agent.harness == "opencode" && agent.session.as_deref().is_some_and(|id| is_mid_turn_of(&dirs, "opencode", id));
        question(&s.text).is_none() && (detect_state(&s.text) == PaneState::Working || by_log())
    };
    // Escape means something else to one that waits.
    for _ in 0..3 {
        if !agent_terminal::screen(&terminal).as_ref().is_some_and(is_working) {
            break;
        }
        agent_terminal::press(&terminal, "Escape");
        std::thread::sleep(Duration::from_millis(700));
    }
    Ok(())
}

/// Choose option `n`, from 0, of the question `id` that its terminal shows.
///
/// # Errors
/// Returns an error when that question isn't there any more.
pub fn answer(store: &MailStore, name: &str, id: &str, n: usize) -> Result<()> {
    let terminal = find(store, &Dirs::real(), name)?.terminal()?;
    go_to(&terminal, name, id, n)?;
    agent_terminal::press(&terminal, "Enter");
    Ok(())
}

/// Until the screen shows option `n` of this question as the selected one: only then
/// may Return go to it.
fn go_to(terminal: &str, name: &str, id: &str, n: usize) -> Result<()> {
    for _ in 0..40 {
        let shown = agent_terminal::screen(terminal).with_context(|| format!("{name} has ended"))?;
        let Some(key) = key_towards(&shown.text, id, n) else {
            bail!("That question isn't there any more");
        };
        if key == "Enter" {
            return Ok(());
        }
        agent_terminal::press(terminal, key);
        std::thread::sleep(Duration::from_millis(120));
    }
    bail!("Couldn't choose that. Open its terminal")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;
    use serde_json::json;

    macro_rules! shown {
        ($file:literal) => {
            include_str!(concat!("../../smooth-flow/tests/", $file))
        };
    }

    fn dirs() -> (tempfile::TempDir, Dirs) {
        let tmp = tempfile::tempdir().unwrap();
        let d = Dirs {
            home: tmp.path().join("home"),
            sessions: tmp.path().join("sessions"),
        };
        std::fs::create_dir_all(&d.sessions).unwrap();
        (tmp, d)
    }

    fn write(d: &Dirs, folder: &str, file: &str, lines: &[Value]) -> std::path::PathBuf {
        let p = d.home.join(folder);
        std::fs::create_dir_all(&p).unwrap();
        let p = p.join(file);
        std::fs::write(&p, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        p
    }

    fn add(log: &Path, lines: &[Value]) {
        use std::io::Write as _;
        let mut f = std::fs::OpenOptions::new().append(true).open(log).unwrap();
        for l in lines {
            writeln!(f, "{l}").unwrap();
        }
    }

    fn wrote(text: &str) -> Value {
        json!({"type": "user", "timestamp": "2027-01-01T10:00:00Z", "message": {"content": text}})
    }

    fn says(text: &str) -> Value {
        json!({"type": "assistant", "timestamp": "2027-01-01T10:00:01Z", "message": {"content": [{"type": "text", "text": text}]}})
    }

    fn calls(id: &str, tool: &str, input: &Value) -> Value {
        json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": id, "name": tool, "input": input}]}})
    }

    fn back(id: &str, text: &str, is_error: bool) -> Value {
        json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": id, "content": text, "is_error": is_error}]}})
    }

    /// Everything in a few words, one line each.
    fn told(t: &Talk) -> Vec<String> {
        t.items
            .iter()
            .map(|i| {
                let who = match i.by {
                    By::You => "you",
                    By::Agent => "agent",
                    By::Work => "work",
                    By::Note => "note",
                };
                format!("{who}: {}", i.text)
            })
            .collect()
    }

    fn claude_log(lines: &[Value]) -> (tempfile::TempDir, Dirs, std::path::PathBuf) {
        let (t, d) = dirs();
        let log = write(&d, ".claude/projects/-w", "s1.jsonl", lines);
        (t, d, log)
    }

    #[test]
    fn a_claude_conversation_is_what_was_said_and_done_and_nothing_else() {
        let (_t, d, _) = claude_log(&[
            wrote("Fix the login"),
            json!({"type": "user", "isMeta": true, "message": {"content": "not theirs"}}),
            json!({"type": "assistant", "isSidechain": true, "message": {"content": [{"type": "text", "text": "a helper's"}]}}),
            json!({"type": "assistant", "message": {"content": [{"type": "thinking", "thinking": "hm"}]}}),
            says("I look at it."),
            calls("a", "Bash", &json!({"command": "ls -la", "description": "List the files"})),
            calls("b", "Read", &json!({"file_path": "/w/src/login.rs"})),
            back("a", "login.rs", false),
            back("b", "no such file", true),
            json!({"type": "attachment", "attachment": {"type": "queued_command", "commandMode": "prompt", "prompt": "And the tests"}}),
            json!({"type": "attachment", "attachment": {"type": "queued_command", "commandMode": "task-notification", "prompt": "a job ended"}}),
            wrote("<system-reminder>be good</system-reminder>"),
            wrote("<command-name>/clear</command-name><command-args>now</command-args>"),
            json!({"type": "user", "isCompactSummary": true, "message": {"content": "all of it"}}),
            json!({"type": "user", "message": {"content": [{"type": "image"}, {"type": "text", "text": "like this"}]}}),
            json!({"type": "user", "message": {"content": [{"type": "text", "text": "[Request interrupted by user]"}]}}),
            says("**Done**"),
        ]);
        let t = read(&d, "claude-code", "s1", Part::End).unwrap();
        assert_eq!(
            told(&t),
            [
                "you: Fix the login",
                "agent: I look at it.",
                "work: Ran a command, read a file",
                "you: And the tests",
                "you: /clear now",
                "note: Made room: what came before was summarized for the agent.",
                "you: [picture]",
                "you: like this",
                "note: Stopped",
                "agent: **Done**",
            ]
        );
        assert!(t.is_start && t.from == 0);
        assert_eq!(t.items[0].at.as_deref(), Some("2027-01-01T10:00:00Z"));
        let steps = &t.items[2].steps;
        assert_eq!(steps.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["List the files", "Read login.rs"]);
        assert_eq!(
            steps.iter().map(|s| (s.is_running, s.is_failed)).collect::<Vec<_>>(),
            [(false, false), (false, true)]
        );
    }

    #[test]
    fn a_step_says_all_of_what_it_was_asked_and_what_came_back() {
        let (_t, d, _) = claude_log(&[
            calls("a", "Bash", &json!({"command": "ls\npwd", "description": "List"})),
            calls("b", "Grep", &json!({"pattern": "login", "path": "/w"})),
            back("b", "two hits", false),
            back("a", "login.rs", false),
            calls("c", "Bash", &json!({"command": "sleep 9"})),
        ]);
        let t = read(&d, "claude-code", "s1", Part::End).unwrap();
        let of = |n: usize| step(&d, "claude-code", "s1", &t.items[0].steps[n].id).unwrap();
        assert_eq!(
            (of(0).title.as_str(), of(0).asked.as_str(), of(0).came_back.as_str()),
            ("List", "ls\npwd", "login.rs")
        );
        assert_eq!((of(1).asked.as_str(), of(1).came_back.as_str()), ("pattern: login\npath: /w", "two hits"));
        assert_eq!(of(2).came_back, "", "it still runs");
        for bad in ["", "x", "0", "0.9", "1.0", "99999999.0", "0.-1", "18446744073709551616.0"] {
            assert!(step(&d, "claude-code", "s1", bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn what_is_new_comes_with_what_was_not_finished() {
        let (_t, d, log) = claude_log(&[wrote("Go"), says("I run it."), calls("a", "Bash", &json!({"command": "make"}))]);
        let look = |n| read(&d, "claude-code", "s1", Part::After(n)).unwrap();
        let first = read(&d, "claude-code", "s1", Part::End).unwrap();
        let work = first.items[2].clone();
        assert!(work.steps[0].is_running);

        // Again and again while it runs, as the same item.
        assert_eq!(look(first.to).items, std::slice::from_ref(&work));
        add(&log, &[back("a", "ok", false), calls("b", "Bash", &json!({"command": "make test"}))]);
        let second = look(first.to);
        assert_eq!(second.items.len(), 1);
        assert_eq!(
            (second.items[0].id.as_str(), second.items[0].text.as_str()),
            (work.id.as_str(), "Ran 2 commands")
        );
        assert_eq!(second.to, first.to);

        add(&log, &[back("b", "ok", false), says("It works.")]);
        let third = look(second.to);
        assert_eq!(told(&third), ["work: Ran 2 commands", "agent: It works."]);
        assert!(look(third.to).items.is_empty(), "all of it was seen");
        assert_eq!(look(third.to).to, third.to);
    }

    #[test]
    fn half_a_line_waits_for_its_end() {
        use std::io::Write as _;
        let (_t, d, log) = claude_log(&[wrote("Go")]);
        let at = read(&d, "claude-code", "s1", Part::End).unwrap().to;
        let line = says("Härlich").to_string();
        let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
        f.write_all(&line.as_bytes()[..60]).unwrap();
        let t = read(&d, "claude-code", "s1", Part::After(at)).unwrap();
        assert_eq!((t.items.len(), t.to), (0, at));
        f.write_all(&line.as_bytes()[60..]).unwrap();
        f.write_all(b"\n").unwrap();
        assert_eq!(told(&read(&d, "claude-code", "s1", Part::After(at)).unwrap()), ["agent: Härlich"]);
    }

    #[test]
    fn a_log_that_was_replaced_is_read_anew() {
        let (_t, d, log) = claude_log(&[wrote("A long first message, longer than all of the new one"), says("Yes")]);
        let at = read(&d, "claude-code", "s1", Part::End).unwrap().to;
        std::fs::write(&log, format!("{}\n", wrote("New"))).unwrap();
        let t = read(&d, "claude-code", "s1", Part::After(at)).unwrap();
        assert_eq!(told(&t), ["you: New"]);
        assert!(t.is_start && t.from == 0, "the app sees that it isn't more of the same");
    }

    #[test]
    fn pages_go_back_to_the_start_with_nothing_twice_and_nothing_left_out() {
        let mut lines = Vec::new();
        for n in 0..900 {
            lines.push(wrote(&format!("Question {n}")));
            lines.push(calls(&format!("c{n}"), "Bash", &json!({"command": format!("echo {n}")})));
            lines.push(back(&format!("c{n}"), &"x".repeat(n * 7 % 4000), false));
            lines.push(says(&format!("Answer {n}")));
        }
        let (_t, d, _) = claude_log(&lines);
        let mut page = read(&d, "claude-code", "s1", Part::End).unwrap();
        let mut all = told(&page);
        let mut pages = 1;
        while !page.is_start {
            assert!(page.items.len() >= PAGE && page.items.len() <= MOST, "{}", page.items.len());
            let older = read(&d, "claude-code", "s1", Part::Before(page.from)).unwrap();
            assert!(older.from < page.from);
            all = [told(&older), all].concat();
            page = older;
            pages += 1;
        }
        let want: Vec<String> = (0..900)
            .flat_map(|n| [format!("you: Question {n}"), format!("work: echo {n}"), format!("agent: Answer {n}")])
            .collect();
        assert_eq!(all, want);
        assert!(pages > 10, "{pages}");
    }

    #[test]
    fn a_page_fits_through_to_a_phone_whatever_is_in_it() {
        let lines: Vec<Value> = (0..60).map(|n| says(&format!("{n} {}", "ä".repeat(200_000)))).collect();
        let (_t, d, _) = claude_log(&lines);
        let t = read(&d, "claude-code", "s1", Part::End).unwrap();
        assert!(t.items.len() > 5, "{}", t.items.len());
        assert!(t.items.iter().all(|i| i.text.len() <= ONE + 3 && i.text.ends_with('…')));
        assert!(serde_json::to_string(&t).unwrap().len() < 800 * 1024);
        assert!(!t.is_start);
        // And there is more before it.
        assert!(!read(&d, "claude-code", "s1", Part::Before(t.from)).unwrap().items.is_empty());
    }

    #[test]
    fn nothing_said_yet_and_lines_that_are_no_json_are_no_failure() {
        let (_t, d, log) = claude_log(&[]);
        for s in ["s1", "none"] {
            let t = read(&d, "claude-code", s, Part::End).unwrap();
            assert!(t.items.is_empty() && t.is_start && !t.is_working, "{s}");
        }
        std::fs::write(&log, format!("nonsense\n\n{{\"type\":\n[1]\n7\n{}\n", says("Hi"))).unwrap();
        assert_eq!(told(&read(&d, "claude-code", "s1", Part::End).unwrap()), ["agent: Hi"]);
    }

    #[test]
    fn a_codex_conversation() {
        let (_t, d) = dirs();
        let id = "01a2adf2-0000-7000-8000-000000000001";
        let item = |p: Value| json!({"type": "response_item", "timestamp": "2027-01-01T10:00:00Z", "payload": p});
        let log = write(
            &d,
            ".codex/sessions/2027/01/01",
            &format!("rollout-2027-01-01T10-00-00-{id}.jsonl"),
            &[
                item(json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "<environment_context>x</environment_context>"}]})),
                item(json!({"type": "message", "role": "developer", "content": [{"type": "input_text", "text": "rules"}]})),
                item(json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "Tidy up"}]})),
                item(json!({"type": "function_call", "name": "exec_command", "arguments": "{\"cmd\":\"rg TODO\"}", "call_id": "1"})),
                item(json!({"type": "custom_tool_call", "name": "apply_patch", "input": "*** Begin Patch\n*** Update File: src/a.rs\n+x", "call_id": "2"})),
                item(json!({"type": "function_call_output", "call_id": "1", "output": "{\"output\":\"none\",\"metadata\":{\"exit_code\":1}}"})),
                item(json!({"type": "custom_tool_call_output", "call_id": "2", "output": "Done"})),
                item(json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Tidied."}]})),
                json!({"type": "event_msg", "payload": {"type": "turn_aborted"}}),
                json!({"type": "compacted", "payload": {}}),
            ],
        );
        let db = rusqlite::Connection::open(d.home.join(".codex/state_5.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE threads (id TEXT, title TEXT, rollout_path TEXT);").unwrap();
        db.execute("INSERT INTO threads VALUES (?1, '', ?2)", [id, log.to_str().unwrap()]).unwrap();
        let t = read(&d, "codex", id, Part::End).unwrap();
        assert_eq!(
            told(&t),
            [
                "you: Tidy up",
                "work: Ran a command, edited a file",
                "agent: Tidied.",
                "note: Stopped",
                "note: Made room: what came before was summarized for the agent."
            ]
        );
        let steps = &t.items[1].steps;
        assert_eq!((steps[0].title.as_str(), steps[0].is_failed), ("rg TODO", true));
        assert_eq!((steps[1].title.as_str(), steps[1].is_failed), ("Edited a.rs", false));
        assert_eq!(step(&d, "codex", id, &steps[0].id).unwrap().came_back, "none");
        assert!(step(&d, "codex", id, &steps[1].id).unwrap().asked.starts_with("*** Begin Patch"));
    }

    #[test]
    fn an_antigravity_conversation_whose_results_have_no_names() {
        let (_t, d) = dirs();
        write(
            &d,
            ".gemini/antigravity-cli/brain/g1/.system_generated/logs",
            "transcript_full.jsonl",
            &[
                json!({"type": "USER_INPUT", "created_at": "2027-01-01T10:00:00Z", "content": "<USER_REQUEST>Look around</USER_REQUEST><META>12:00</META>"}),
                json!({"type": "SYSTEM_MESSAGE", "content": "secret rules"}),
                json!({"type": "PLANNER_RESPONSE", "source": "MODEL", "content": "I look.", "tool_calls": [
                    {"name": "run_command", "args": {"CommandLine": "ls"}}, {"name": "view_file", "args": {"AbsolutePath": "/w/a.md"}}]}),
                json!({"type": "RUN_COMMAND", "source": "MODEL", "content": "a.md"}),
                json!({"type": "VIEW_FILE", "source": "MODEL", "status": "ERROR", "content": "gone"}),
                json!({"type": "PLANNER_RESPONSE", "source": "MODEL", "content": "One file."}),
            ],
        );
        let t = read(&d, "antigravity", "g1", Part::End).unwrap();
        assert_eq!(
            told(&t),
            ["you: Look around", "agent: I look.", "work: Ran a command, read a file", "agent: One file."]
        );
        let steps = &t.items[2].steps;
        assert_eq!(
            steps.iter().map(|s| (s.is_running, s.is_failed)).collect::<Vec<_>>(),
            [(false, false), (false, true)]
        );
        let back = |n: usize| step(&d, "antigravity", "g1", &steps[n].id).unwrap().came_back;
        assert_eq!((back(0).as_str(), back(1).as_str()), ("a.md", "gone"));
    }

    #[test]
    fn an_opencode_conversation_whose_last_answer_is_still_being_written() {
        let (_t, d) = dirs();
        let folder = d.home.join(".local/share/opencode");
        std::fs::create_dir_all(&folder).unwrap();
        let db = rusqlite::Connection::open(folder.join("opencode.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE session_message (id TEXT, session_id TEXT, type TEXT, seq INTEGER, time_created INTEGER, time_updated INTEGER, data TEXT);
             CREATE TABLE session_part (message_id TEXT, ordinal INTEGER, data TEXT);",
        )
        .unwrap();
        let put = |seq: i64, kind: &str, data: Value| {
            db.execute("DELETE FROM session_message WHERE seq = ?1", [seq]).unwrap();
            db.execute(
                "INSERT INTO session_message VALUES ('m' || ?2, 'o1', ?1, ?2, 1798055920415, 1, ?3)",
                rusqlite::params![kind, seq, data.to_string()],
            )
            .unwrap();
        };
        put(1, "user", json!({"text": "Tidy"}));
        let tool = |status: &str| json!({"type": "tool", "id": "t1", "name": "bash", "state": {"status": status, "input": {"command": "ls"}, "content": [{"type": "text", "text": "a.md"}]}});
        put(
            2,
            "assistant",
            json!({"content": [{"type": "text", "text": "I look"}, tool("running")], "time": {"created": 1}}),
        );
        put(9, "system", json!({"text": "not said"}));
        let look = |p| read(&d, "opencode", "o1", p).unwrap();
        let t = look(Part::End);
        assert_eq!(told(&t), ["you: Tidy", "agent: I look", "work: ls"]);
        assert!(t.is_start && t.items[2].steps[0].is_running);
        assert_eq!(t.to, 2, "the answer comes again");

        put(
            2,
            "assistant",
            json!({"content": [{"type": "text", "text": "I look around."}, tool("completed"), {"type": "text", "text": "Done"}], "time": {"created": 1, "completed": 2}}),
        );
        let more = look(Part::After(t.to));
        assert_eq!(told(&more), ["agent: I look around.", "work: ls", "agent: Done"]);
        assert_eq!(more.items[0].id, t.items[1].id);
        assert_eq!(more.to, 3);
        assert_eq!(step(&d, "opencode", "o1", &more.items[1].steps[0].id).unwrap().came_back, "a.md");
        assert!(look(Part::After(3)).items.is_empty());
        assert!(read(&d, "opencode", "nobody", Part::End).unwrap().items.is_empty());

        for seq in 10..400 {
            put(
                seq,
                if seq % 2 == 0 { "user" } else { "assistant" },
                if seq % 2 == 0 {
                    json!({"text": format!("m{seq}")})
                } else {
                    json!({"content": [{"type": "text", "text": format!("m{seq}")}], "time": {"completed": 1}})
                },
            );
        }
        let (mut page, mut n) = (look(Part::End), 0);
        n += page.items.len();
        while !page.is_start {
            page = look(Part::Before(page.from));
            n += page.items.len();
        }
        assert_eq!(n, 390 + 4);
        put(
            5000,
            "assistant",
            json!({"content": [], "error": {"type": "provider.auth", "message": "invalid key"}, "time": {"completed": 2}}),
        );
        put(
            5001,
            "assistant",
            json!({"content": [], "error": {"type": "aborted", "message": "Aborted"}, "time": {"completed": 3}}),
        );
        let t = look(Part::After(5000));
        assert_eq!(told(&t), ["note: It ended with an error: invalid key", "note: Stopped"]);

        // Newer ones keep what was said beside the message.
        put(5002, "assistant", json!({"content": [], "time": {"completed": 4}}));
        for (n, part) in [(1, tool("completed")), (0, json!({"type": "text", "text": "Once more"}))] {
            db.execute("INSERT INTO session_part VALUES ('m5002', ?1, ?2)", rusqlite::params![n, part.to_string()])
                .unwrap();
        }
        assert_eq!(told(&look(Part::After(5002))), ["agent: Once more", "work: ls"]);

        let end = json!({"outcome": "failed", "error": {"type": "provider.no-route", "message": "Model unavailable: x"}});
        put(5003, "user", json!({"text": "hi"}));
        put(5004, "idle", end.clone());
        put(
            5005,
            "assistant",
            json!({"content": [], "error": {"type": "provider.no-route", "message": "Model unavailable: x"}}),
        );
        put(5006, "idle", end);
        put(5007, "idle", json!({"outcome": "succeeded"}));
        let note = "note: It ended with an error: Model unavailable: x";
        assert_eq!(told(&look(Part::After(5003))), ["you: hi", note, note], "once for each turn");
        assert!(look(Part::After(5006)).items.is_empty());
    }

    #[test]
    fn steps_are_named_by_what_they_do() {
        for (tool, input, want) in [
            ("Bash", json!({"command": "cargo test\n# more"}), "cargo test"),
            ("Write", json!({"file_path": "C:\\w\\notes.md"}), "Edited notes.md"),
            ("Grep", json!({"pattern": "fn main"}), "Searched for fn main"),
            ("WebSearch", json!({"query": "rust 2027"}), "Looked up rust 2027"),
            ("shell", json!({"command": ["git", "status"]}), "git status"),
            ("mcp__smooth__browse_open", json!({"url": "https://a.b"}), "browse open: https://a.b"),
            ("TodoWrite", json!({}), "TodoWrite"),
            (
                "AskUserQuestion",
                json!({"questions": [{"question": "Which one?"}]}),
                "AskUserQuestion: Which one?",
            ),
            ("Bash", Value::Null, "Bash"),
        ] {
            assert_eq!(title(tool, &input), want);
        }
        assert!(title("Bash", &json!({"command": "ü".repeat(900)})).len() < 210);
        assert!(
            !title("Bash", &json!({"command": "a\u{1b}[31mb\u{7}"})).contains('\u{1b}'),
            "it is shown in terminals as well"
        );
    }

    // ── Questions ─────────────────────────────────────────────────────

    #[test]
    fn a_question_of_claude_code_is_read_from_its_screen() {
        let a = question(shown!("status_conformance/claude/approval.txt")).unwrap();
        let q = &a.question;
        assert!(q.text.starts_with("Bash command\nmake a marker directory"), "{}", q.text);
        assert!(
            q.text.contains("mkdir -p mockdir && touch mockdir/x.txt") && q.text.ends_with("Do you want to proceed?"),
            "{}",
            q.text
        );
        assert!(!q.text.contains('╌') && !q.text.contains('│'), "{}", q.text);
        assert_eq!(q.options[0], "Yes");
        assert_eq!(
            q.options[1],
            "Yes, and don't ask again for mkdir -p mockdir and touch mockdir/x.txt commands in\n/work/project"
        );
        assert_eq!(q.options[2], "No");
        assert_eq!((q.options.len(), a.selected, q.takes_words), (3, 0, false));

        let a = question(shown!("status_conformance/claude/question.txt")).unwrap();
        let q = &a.question;
        assert!(q.text.ends_with("Which color should the rig use?"), "{}", q.text);
        assert_eq!(q.options, ["Teal\nthe teal one", "Amber\nthe amber one", "Type something", "Chat about this"]);
        assert_eq!((q.takes_words, a.own), (true, Some(2)));
    }

    #[test]
    fn a_question_of_codex_and_antigravity_is_read_from_its_screen() {
        let a = question(shown!("status_conformance/codex/approval.txt")).unwrap();
        assert!(
            a.question.text.starts_with("Would you like to run the following command?"),
            "{}",
            a.question.text
        );
        assert!(a.question.text.ends_with("$ mkdir -p mockdir && touch mockdir/x.txt"), "{}", a.question.text);
        assert_eq!(a.question.options.len(), 3);
        assert_eq!(a.question.options[0], "Yes, proceed (y)");

        let a = question(shown!("status_conformance/codex/hooks_review.txt")).unwrap();
        assert_eq!(a.question.options.len(), 3);

        let a = question(shown!("fixtures/scrape/antigravity/approval-command.pane")).unwrap();
        assert!(a.question.text.starts_with("Requesting permission for:"), "{}", a.question.text);
        assert!(a.question.text.ends_with("Run this command?"), "{}", a.question.text);
        assert_eq!(a.question.options.len(), 4, "{:?}", a.question.options);
        assert_eq!(a.question.options[3], "No, cancel");
        assert_eq!(
            question(shown!("fixtures/scrape/antigravity/approval-edit.pane"))
                .unwrap()
                .question
                .options
                .len(),
            3
        );
    }

    #[test]
    fn one_that_does_not_show_where_it_stands_has_no_buttons() {
        for (screen, words) in [
            (shown!("status_conformance/opencode/permission.txt"), "$ mkdir -p mockdir"),
            (shown!("status_conformance/opencode/question.txt"), "Which color should the rig use?"),
            (shown!("status_conformance/claude/trust.txt"), "Is this a project you created"),
        ] {
            let q = question(screen).unwrap().question;
            assert!(q.options.is_empty() && !q.takes_words, "{:?}", q.options);
            assert!(q.text.contains(words), "{}", q.text);
            assert!(!q.text.contains("Sure. Here is"), "{}", q.text);
        }
        let many = "Which ones?\n❯ 1. [ ] Teal\n  2. [✔] Amber\n  3. [ ] Type something\n\nEnter to select · ↑/↓ to navigate · Esc to cancel";
        assert!(question(many).unwrap().question.options.is_empty(), "Return only ticks one of them");
    }

    #[test]
    fn a_list_it_only_talks_about_is_no_question() {
        for screen in [
            shown!("status_conformance/claude/working.txt"),
            shown!("status_conformance/claude/interrupted.txt"),
            shown!("status_conformance/codex/working.txt"),
            shown!("status_conformance/codex/interrupted.txt"),
            shown!("status_conformance/opencode/working.txt"),
            shown!("status_conformance/opencode/interrupted.txt"),
            shown!("fixtures/scrape/antigravity/idle-after-denied.pane"),
            "",
            "Do you want to proceed?\n❯ 1. Yes\n  2. No",
            "⏺ Pick one, or press Esc to cancel:\n❯ 1. Yes\n  2. No\n\nAnd so on.\nAnd on.\nAnd on.\n────────────\n❯\n────────────\n  ? for shortcuts",
            "⏺ It says: Enter to select\n❯ 1. Yes\n  2. No\n  ⏸ manual mode on · esc to interrupt",
        ] {
            assert!(question(screen).is_none(), "{screen}");
        }
    }

    #[test]
    fn an_answer_only_goes_to_the_question_it_is_for() {
        let screen = |command: &str, at: usize| {
            let mark = |n: usize| if n == at { "❯" } else { " " };
            format!(
                "Bash command\n{command}\n\nDo you want to proceed?\n{} 1. Yes\n{} 2. No\n\nEsc to cancel",
                mark(0),
                mark(1)
            )
        };
        let id = question(&screen("ls", 0)).unwrap().question.id;
        assert_eq!(question(&screen("ls", 1)).unwrap().question.id, id, "moving along it doesn't change it");
        assert_eq!(key_towards(&screen("ls", 0), &id, 0), Some("Enter"));
        assert_eq!(key_towards(&screen("ls", 0), &id, 1), Some("Down"));
        assert_eq!(key_towards(&screen("ls", 1), &id, 0), Some("Up"));
        assert_eq!(key_towards(&screen("rm -rf ~", 0), &id, 0), None, "another command with the same answers");
        assert_eq!(key_towards(&screen("ls", 0), &id, 2), None);
        assert_eq!(key_towards("❯ \n? for shortcuts", &id, 0), None);
    }

    #[test]
    fn what_is_typed_can_not_press_keys() {
        assert_eq!(typeable("  hi\n\tthere \u{1b}[201~\r\u{3}rm\u{7f}\u{9b}A "), "hi\n\tthere [201~rmA");
        assert_eq!(typeable("Grüße 👋🏽 ok"), "Grüße 👋🏽 ok");
        assert_eq!(typeable("\u{1b}\r\n"), "");
    }

    #[test]
    fn short_cuts_between_characters() {
        assert_eq!(short("abc", 3), "abc");
        assert_eq!(short("äöü", 3), "ä…");
        assert_eq!(short("👋", 2), "…");
    }
}
