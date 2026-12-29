//! What was said and done on one project, task or agent: `GET /api/board/card`,
//! and one folder's page: `GET /api/board/folder`.

use std::collections::HashMap;

use serde::Deserialize;

use crate::board::counted;
use crate::team::Team;

/// Something that happened.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Event {
    /// When, as ISO 8601; `at` is for reading.
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub at: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub is_done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Doc {
    pub name: String,
    #[serde(default)]
    pub by: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Message {
    pub id: String,
    pub peer: String,
    pub is_mine: bool,
    pub body: String,
    #[serde(default)]
    pub at: String,
    #[serde(default)]
    pub time: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct File {
    pub path: String,
    pub added: usize,
    pub removed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Change {
    pub branch: String,
    pub files: Vec<File>,
}

/// Who said a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub by: String,
    pub is_mine: bool,
}

/// One line of the chat. Without `said` it is something that happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub id: String,
    pub at: String,
    pub text: String,
    pub said: Option<Said>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Story {
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub log: Vec<Event>,
    #[serde(default)]
    pub tasks: Vec<Task>,
    #[serde(default)]
    pub docs: Vec<Doc>,
    #[serde(default)]
    pub messages: Vec<Message>,
    #[serde(default)]
    pub changes: Vec<Change>,
    #[serde(default)]
    pub team: Option<Team>,
    /// The agent on each helper's seat, once it has been started.
    #[serde(default)]
    pub seats: HashMap<String, String>,
    /// The log and the messages in one order. Worked out once, not on every draw.
    #[serde(skip)]
    pub lines: Vec<Line>,
}

impl Story {
    /// Read the daemon's answer.
    ///
    /// # Errors
    /// When it is not a story.
    pub fn decode(data: &[u8]) -> Result<Self, serde_json::Error> {
        let mut s: Self = serde_json::from_slice(data)?;
        let said = s.messages.iter().map(|m| {
            let text = if m.is_mine { without_subject(&m.body) } else { &m.body };
            let line = Line {
                id: m.id.clone(),
                at: m.at.clone(),
                text: text.to_string(),
                said: Some(Said {
                    by: m.peer.clone(),
                    is_mine: m.is_mine,
                }),
            };
            (instant(&m.time), line)
        });
        let events = s.log.iter().enumerate().map(|(i, e)| {
            let line = Line {
                id: format!("log-{i}"),
                at: e.at.clone(),
                text: e.text.clone(),
                said: None,
            };
            (instant(&e.time), line)
        });
        let mut all: Vec<_> = said.chain(events).collect();
        all.sort_by_key(|(t, _)| *t);
        s.lines = all.into_iter().map(|(_, l)| l).collect();
        Ok(s)
    }

    /// The documents on an agent's work, then the files it wrote itself.
    #[must_use]
    pub fn docs_of(work: Option<&Self>, own: Option<&Self>) -> Vec<Doc> {
        let mut all = work.map(|s| s.docs.clone()).unwrap_or_default();
        let shared = all.len();
        for d in own.map(|s| s.docs.as_slice()).unwrap_or_default() {
            if !all[..shared].iter().any(|x| x.name == d.name) {
                all.push(d.clone());
            }
        }
        all
    }
}

/// `th` starts a message with what it is about; here that is on screen already.
fn without_subject(body: &str) -> &str {
    let rest = body.strip_prefix("About ");
    rest.and_then(|r| r.strip_prefix("project ").or_else(|| r.strip_prefix("pearl ")))
        .and_then(|r| r.split_once(" (").filter(|(id, _)| !id.is_empty() && !id.contains(char::is_whitespace)))
        .and_then(|(_, r)| r.split_once("): "))
        .map_or(body, |(_, said)| said)
}

/// An ISO 8601 time as (seconds, nanoseconds) since 1970, UTC. The earliest of
/// all when it is none, so such lines come first.
fn instant(s: &str) -> (i64, u32) {
    parse_time(s).unwrap_or((i64::MIN, 0))
}

fn parse_time(s: &str) -> Option<(i64, u32)> {
    let num = |r: std::ops::Range<usize>| s.get(r).and_then(|t| t.parse::<i64>().ok());
    let (y, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hour, min, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let mut rest = s.get(19..)?;
    let nanos = if let Some(r) = rest.strip_prefix('.') {
        let digits: String = r.chars().take_while(char::is_ascii_digit).collect();
        rest = &r[digits.len()..];
        format!("{digits:0<9}").get(..9)?.parse().ok()?
    } else {
        0
    };
    let offset = match rest.as_bytes().first() {
        Some(sign @ (b'+' | b'-')) => {
            let digits: String = rest.chars().filter(char::is_ascii_digit).collect();
            let minutes = digits.get(..2)?.parse::<i64>().ok()? * 60 + digits.get(2..4).map_or(Some(0), |m| m.parse().ok())?;
            if *sign == b'+' {
                minutes
            } else {
                -minutes
            }
        }
        _ => 0,
    };
    // Days since 1970 of a civil date (Howard Hinnant's algorithm).
    let y = if month <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some((days * 86_400 + hour * 3600 + (min - offset) * 60 + sec, nanos))
}

/// A folder's page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct FolderBrief {
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub branch: Option<String>,
    /// Files changed and not committed.
    #[serde(default)]
    pub changed: usize,
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default)]
    pub pull: Option<Pull>,
    #[serde(default)]
    pub stands: Option<Stands>,
    #[serde(default)]
    pub commits: Vec<Commit>,
    #[serde(default)]
    pub files: Vec<FolderFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Pull {
    pub number: u64,
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub state: String,
}

/// Where the work stands, by the latest handoff or journal.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Stands {
    pub text: String,
    #[serde(default)]
    pub next: Option<String>,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub ago: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Commit {
    pub title: String,
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub ago: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FolderFile {
    pub path: String,
    pub name: String,
    #[serde(default)]
    pub by: Option<String>,
    #[serde(default)]
    pub ago: String,
    #[serde(default)]
    pub size: u64,
}

/// `4m` as people say it.
fn since(ago: &str) -> String {
    if ago == "now" {
        "just now".into()
    } else {
        format!("{ago} ago")
    }
}

fn is_https(link: &str) -> bool {
    link.starts_with("https://")
}

impl Pull {
    /// `#142 open`
    #[must_use]
    pub fn label(&self) -> String {
        format!("#{} {}", self.number, self.state)
    }

    /// Where it is on the web, if that is where it is.
    #[must_use]
    pub fn site(&self) -> Option<&str> {
        Some(self.url.as_str()).filter(|u| is_https(u))
    }
}

impl Stands {
    #[must_use]
    pub fn source(&self) -> String {
        format!("{}, {}", self.from, since(&self.ago))
    }
}

impl Commit {
    #[must_use]
    pub fn source(&self) -> String {
        format!("{}, {}", self.by, since(&self.ago))
    }
}

impl FolderFile {
    #[must_use]
    pub fn title(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }

    /// The end of its name in lower case, without the dot.
    #[must_use]
    pub fn kind(&self) -> String {
        self.title().rsplit_once('.').map(|(_, k)| k.to_lowercase()).unwrap_or_default()
    }

    #[must_use]
    pub fn is_markdown(&self) -> bool {
        self.kind() == "md"
    }

    /// Where it is, whose it is, when it was written, and how big it is.
    #[must_use]
    pub fn source(&self) -> String {
        let dir = self.name.rsplit_once('/').map_or("", |(d, _)| d);
        [dir, self.by.as_deref().unwrap_or_default(), &since(&self.ago), &byte_count(self.size)]
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// `10 bytes`, `12 KB`, `3.4 MB`
fn byte_count(n: u64) -> String {
    match n {
        1 => "1 byte".into(),
        0..1000 => format!("{n} bytes"),
        1000..1_000_000 => format!("{} KB", (n + 500) / 1000),
        _ => {
            let tenths = (n + 50_000) / 100_000;
            format!("{}.{} MB", tenths / 10, tenths % 10)
        }
    }
}

impl FolderBrief {
    #[must_use]
    pub fn changes(&self) -> Option<String> {
        (self.changed > 0).then(|| format!("{} changed", counted(self.changed, "file")))
    }

    /// The repository on the web: its address, and its name there
    /// (`hearth/billing`).
    #[must_use]
    pub fn site(&self) -> Option<(&str, &str)> {
        let link = self.link.as_deref().filter(|l| is_https(l))?;
        let name = link["https://".len()..].split_once('/').map_or("", |(_, path)| path).trim_matches('/');
        Some((link, name))
    }
}

/// Whether a link may be opened: only the web, never a file or an app.
#[must_use]
pub fn is_web_link(link: &str) -> bool {
    let l = link.trim().to_ascii_lowercase();
    l.starts_with("https://") || l.starts_with("http://")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;

    #[test]
    fn the_log_and_the_messages_are_one_chat_in_order() {
        let s = Story::decode(
            br#"{"about":"x","log":[{"time":"2026-12-01T10:00:00Z","at":"10:00","text":"Started"},{"time":"nonsense","at":"","text":"First"}],
            "tasks":[{"id":"t","title":"T","is_done":true}],"docs":[],"changes":[{"branch":"b","files":[{"path":"a","added":1,"removed":2}]}],"seats":{},
            "messages":[{"id":"m1","peer":"ada","is_mine":true,"body":"About project th-1 (Login (v2)): Go\non","at":"","time":"2026-12-01T12:00:00.5+01:00"},
            {"id":"m2","peer":"ada","is_mine":false,"body":"About project th-1 (x): Done","at":"","time":"2026-12-01T10:00:00Z"}]}"#,
        )
        .expect("story");
        let list: Vec<(&str, &str)> = s.lines.iter().map(|l| (l.id.as_str(), l.text.as_str())).collect();
        assert_eq!(
            list,
            [
                ("log-1", "First"),
                ("m2", "About project th-1 (x): Done"),
                ("log-0", "Started"),
                ("m1", "Go\non")
            ],
            "in one second the message comes first, and only my own subject goes"
        );
        assert_eq!(s.lines[3].said.as_ref().map(|s| s.is_mine), Some(true));
        assert!(Story::decode(b"3").is_err());
    }

    #[test]
    fn a_message_about_nothing_stays_whole() {
        for body in ["About project management", "About pearl th-1: no brackets", "Hello", "About project a b (c): d"] {
            assert_eq!(without_subject(body), body);
        }
        assert_eq!(without_subject("About pearl th-1 (T): hi"), "hi");
    }

    #[test]
    fn times_with_zones_and_fractions_compare() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some((0, 0)));
        assert_eq!(parse_time("2024-02-29T12:30:15.25Z"), Some((1_709_209_815, 250_000_000)));
        assert_eq!(parse_time("1970-01-01T01:30:00-0130"), Some((10_800, 0)));
        for bad in ["", "yesterday", "2024-02-29", "2024-02-29T12:30", "é024-02-29T12:30:00Z"] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
    }

    #[test]
    fn an_agents_own_files_come_after_the_shared_ones() {
        let doc = |name: &str, by: &str| Doc {
            name: name.into(),
            by: by.into(),
            content: String::new(),
        };
        let story = |docs| Story { docs, ..Story::default() };
        let (work, own) = (story(vec![doc("plan", "p")]), story(vec![doc("plan", "me"), doc("notes", "me")]));
        let list: Vec<String> = Story::docs_of(Some(&work), Some(&own)).into_iter().map(|d| d.name + " " + &d.by).collect();
        assert_eq!(list, ["plan p", "notes me"]);
        assert!(Story::docs_of(None, None).is_empty());
    }

    #[test]
    fn a_folder_page_reads_with_little_in_it() {
        let f: FolderBrief =
            serde_json::from_str(r#"{"about":"A","branch":null,"changed":2,"files":[{"path":"a.md","name":"a.md","by":null}]}"#).expect("brief");
        assert_eq!((f.changed, f.files.len(), f.pull.is_none()), (2, 1, true));
    }

    #[test]
    fn only_web_links_open() {
        assert!(is_web_link("https://a.b") && is_web_link("HTTP://a.b"));
        for l in ["file:///etc/passwd", "javascript:x", "ssh://a", "a.b", ""] {
            assert!(!is_web_link(l), "{l}");
        }
    }

    #[test]
    fn a_folders_page_says_where_things_come_from() {
        let b: FolderBrief = serde_json::from_str(
            r#"{"about":"","branch":null,"changed":0,"link":"https://github.com/h/b/","pull":{"number":1,"title":"x","url":"file:///etc","state":"open"},
            "stands":{"text":"Done","from":"ada","ago":"now"},"commits":[{"title":"t","by":"kim","ago":"4m"}],
            "files":[{"path":"/t/a/plan.md","name":"a/plan.md","by":"ada","ago":"now","size":10},{"path":"/t/x","name":"x","ago":"2d","size":3449999}]}"#,
        )
        .unwrap();
        assert_eq!(b.site(), Some(("https://github.com/h/b/", "h/b")));
        assert_eq!(b.changes(), None);
        let changed = |changed| FolderBrief {
            changed,
            ..FolderBrief::default()
        };
        assert_eq!(changed(1).changes().as_deref(), Some("1 file changed"));
        assert_eq!(changed(2).changes().as_deref(), Some("2 files changed"));
        let pull = b.pull.unwrap();
        assert_eq!((pull.label().as_str(), pull.site()), ("#1 open", None), "only the web is opened");
        assert_eq!(b.stands.unwrap().source(), "ada, just now");
        assert_eq!(b.commits[0].source(), "kim, 4m ago");
        let (plan, x) = (&b.files[0], &b.files[1]);
        assert_eq!(
            (plan.title(), plan.is_markdown(), plan.source().as_str()),
            ("plan.md", true, "a · ada · just now · 10 bytes")
        );
        assert_eq!((x.title(), x.kind().as_str(), x.source().as_str()), ("x", "", "2d ago · 3.4 MB"));
        assert_eq!(
            (byte_count(1), byte_count(1499), byte_count(999)),
            ("1 byte".into(), "1 KB".into(), "999 bytes".into())
        );
        let ftp = FolderBrief {
            link: Some("ssh://host/x".into()),
            ..FolderBrief::default()
        };
        assert_eq!(ftp.site(), None);
    }
}
