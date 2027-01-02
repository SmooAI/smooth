//! What a person and an agent said to each other, and what it did in between.
//! The daemon reads it from the agent's own log, a page at a time, whichever
//! program runs it (`th board talk`). The Mac's `Conversation.swift`.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde::Deserialize;

/// A command such as `/compact` is never said in the log.
const UNHEARD: Duration = Duration::from_secs(15);
/// An answered question stays on the agent's screen for a moment.
const ANSWERED: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum By {
    You,
    Agent,
    /// Steps, one after the other without a word between them.
    Work,
    /// Something about the session itself.
    Note,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
pub struct Step {
    pub id: String,
    pub title: String,
    pub is_running: bool,
    pub is_failed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
pub struct Item {
    /// The same thing has the same id in every page.
    pub id: String,
    pub by: By,
    /// Markdown when the agent says it. For work: all of it in a few words.
    pub text: String,
    #[serde(default)]
    pub steps: Vec<Step>,
}

/// What its terminal asks now.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
pub struct Asked {
    pub id: String,
    pub text: String,
    /// None: this one can only be answered in its terminal.
    pub options: Vec<String>,
    pub takes_words: bool,
}

/// One of the options; `place` is where it is in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice<'a> {
    pub place: usize,
    pub name: &'a str,
    pub more: &'a str,
}

impl Asked {
    /// What to click on. The one to write something else in is the field below.
    #[must_use]
    pub fn choices(&self) -> Vec<Choice<'_>> {
        let all = self.options.iter().enumerate();
        all.filter(|(_, o)| !(self.takes_words && *o == "Type something"))
            .map(|(place, o)| {
                let (name, more) = o.split_once('\n').unwrap_or((o, ""));
                Choice { place, name, more }
            })
            .collect()
    }
}

/// A page of it, or all that was read so far.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Conversation {
    pub items: Vec<Item>,
    from: u64,
    to: u64,
    pub is_start: bool,
    pub is_working: bool,
    /// It runs in a terminal of ours, so it can be stopped.
    pub can_type: bool,
    #[serde(default)]
    question: Option<Asked>,
}

impl Conversation {
    /// With what came after this. Anything that wasn't finished comes again.
    fn add(&mut self, next: Self) {
        // Its log is another one now.
        if next.is_start {
            *self = next;
            return;
        }
        for item in next.items {
            match self.items.iter_mut().rfind(|i| i.id == item.id) {
                Some(known) => *known = item,
                None => self.items.push(item),
            }
        }
        self.to = self.to.max(next.to);
        self.is_working = next.is_working;
        self.can_type = next.can_type;
        self.question = next.question;
    }

    fn add_earlier(&mut self, page: Self) {
        let known: HashSet<&str> = self.items.iter().map(|i| i.id.as_str()).collect();
        let mut all: Vec<Item> = page.items.into_iter().filter(|i| !known.contains(i.id.as_str())).collect();
        all.append(&mut self.items);
        self.items = all;
        self.from = self.from.min(page.from);
        self.is_start = page.is_start;
    }

    fn step(&self, id: &str) -> Option<&Step> {
        self.items.iter().flat_map(|i| &i.steps).find(|s| s.id == id)
    }
}

/// What was asked for in one step, and what came back.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Detail {
    pub asked: String,
    pub came_back: String,
}

/// Which part is asked for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Part {
    /// The end, or what came after a place.
    Now(Option<u64>),
    Before(u64),
    Step(String),
}

/// What a person did in a conversation, for when it went through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Did {
    /// `answers`: the question these words are for.
    Said {
        text: String,
        answers: Option<String>,
    },
    Chose(String),
    Stopped,
}

/// The person's words, and the names of the files that came along from a phone.
#[must_use]
pub fn parts(text: &str) -> (String, Vec<String>) {
    let lines: Vec<&str> = text.split('\n').collect();
    let files = lines
        .iter()
        .rev()
        .take_while(|l| l.starts_with('/') && l.contains("/.smooth/phone-files/"))
        .count();
    let (words, files) = lines.split_at(lines.len() - files);
    (words.join("\n"), files.iter().map(|f| f.rsplit('/').next().unwrap_or(f).to_string()).collect())
}

fn plain(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One agent's conversation, as far as it was read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Talking {
    pub conversation: Option<Conversation>,
    /// Why it can't be read, in words for a person.
    pub problem: Option<String>,
    /// Sent, and not in the log yet.
    sent: Vec<(String, Instant)>,
    /// How often something was sent: it can be in the log before a page is drawn.
    pub times_sent: usize,
    /// By step; `true` while that step was still running.
    details: HashMap<String, (Detail, bool)>,
    pub is_reading_earlier: bool,
    /// The question that was just answered.
    answered: Option<(String, Instant)>,
}

impl Talking {
    #[must_use]
    pub fn question(&self) -> Option<&Asked> {
        let q = self.conversation.as_ref()?.question.as_ref()?;
        self.answered.as_ref().is_none_or(|(id, _)| *id != q.id).then_some(q)
    }

    #[must_use]
    pub fn is_working(&self) -> bool {
        self.conversation.as_ref().is_some_and(|c| c.is_working)
    }

    #[must_use]
    pub fn can_stop(&self) -> bool {
        self.conversation.as_ref().is_some_and(|c| c.is_working && c.can_type) && self.question().is_none()
    }

    /// Its question can't be answered with words.
    #[must_use]
    pub fn is_held(&self) -> bool {
        self.question().is_some_and(|q| !q.takes_words)
    }

    /// Something is about to change.
    #[must_use]
    pub fn is_lively(&self) -> bool {
        self.is_working() || !self.sent.is_empty() || self.answered.is_some()
    }

    pub fn sent(&self) -> impl Iterator<Item = &str> {
        self.sent.iter().map(|(text, _)| text.as_str())
    }

    #[must_use]
    pub fn detail(&self, step: &str) -> Option<&Detail> {
        self.details.get(step).map(|(d, _)| d)
    }

    /// What to ask for to have the newest.
    #[must_use]
    pub fn next(&self) -> Part {
        Part::Now(self.conversation.as_ref().map(|c| c.to).filter(|to| *to > 0))
    }

    /// What to ask for to have what is before, unless that is on its way.
    pub fn earlier(&mut self) -> Option<Part> {
        let c = self.conversation.as_ref().filter(|c| !c.is_start && !self.is_reading_earlier)?;
        self.is_reading_earlier = true;
        Some(Part::Before(c.from))
    }

    /// A page came. Returns the steps to read again: they are through now.
    pub fn read(&mut self, part: &Part, page: Conversation, now: Instant) -> Vec<String> {
        self.problem = None;
        if matches!(part, Part::Before(_)) {
            self.is_reading_earlier = false;
            if let Some(c) = &mut self.conversation {
                c.add_earlier(page);
            }
            return Vec::new();
        }
        self.settle(&page, now);
        match &mut self.conversation {
            Some(c) if matches!(part, Part::Now(Some(_))) => c.add(page),
            c => *c = Some(page),
        }
        let Some(c) = &self.conversation else { return Vec::new() };
        let through = self.details.iter().filter(|(id, (_, was))| *was && c.step(id).is_some_and(|s| !s.is_running));
        through.map(|(id, _)| id.clone()).collect()
    }

    /// Takes away what was sent once it is in the log.
    fn settle(&mut self, next: &Conversation, now: Instant) {
        // The very same can be asked again.
        let is_gone = |id: &str| next.question.as_ref().is_none_or(|q| q.id != id);
        self.answered = self.answered.take().filter(|(id, at)| !is_gone(id) && now.duration_since(*at) <= ANSWERED);
        let known: HashSet<&str> = self.conversation.iter().flat_map(|c| &c.items).map(|i| i.id.as_str()).collect();
        for item in next.items.iter().filter(|i| i.by == By::You && !known.contains(i.id.as_str())) {
            if let Some(i) = self.sent.iter().position(|(text, _)| plain(text) == plain(&item.text)) {
                self.sent.remove(i);
            }
        }
        if !next.is_working {
            self.sent.retain(|(_, at)| now.duration_since(*at) < UNHEARD);
        }
    }

    pub fn read_step(&mut self, id: &str, detail: Detail) {
        let is_running = self.conversation.as_ref().and_then(|c| c.step(id)).is_some_and(|s| s.is_running);
        self.details.insert(id.to_string(), (detail, is_running));
    }

    /// What the person did went through.
    pub fn done(&mut self, did: Did, now: Instant) {
        match did {
            Did::Said { answers: Some(id), .. } | Did::Chose(id) => self.answered = Some((id, now)),
            Did::Said { text, answers: None } => {
                self.sent.push((text, now));
                self.times_sent += 1;
            }
            Did::Stopped => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn page(items: &[(&str, &str, &str)], to: u64, more: Value) -> Conversation {
        let items: Vec<Value> = items.iter().map(|(id, by, text)| json!({"id": id, "by": by, "text": text})).collect();
        let mut v = json!({"items": items, "from": 0, "to": to, "is_start": false, "is_working": false, "can_type": true});
        if let (Some(v), Value::Object(more)) = (v.as_object_mut(), more) {
            v.extend(more);
        }
        serde_json::from_value(v).expect("page")
    }

    fn told(t: &Talking) -> Vec<&str> {
        t.conversation.iter().flat_map(|c| &c.items).map(|i| i.text.as_str()).collect()
    }

    fn asks() -> Value {
        json!({"question": {"id": "q", "text": "Which?", "options": ["Redis\nShared\nby all", "Type something", "Chat about this"], "takes_words": true}})
    }

    #[test]
    fn what_is_new_is_added_and_what_was_unfinished_is_replaced() {
        let (mut t, now) = (Talking::default(), Instant::now());
        assert_eq!(t.next(), Part::Now(None));
        let first = page(&[("0", "you", "hi"), ("10", "work", "Ran a command")], 10, json!({"is_working": true}));
        t.read(&Part::Now(None), first, now);
        assert!(t.can_stop() && t.is_lively());
        assert_eq!(t.next(), Part::Now(Some(10)));
        t.read(
            &t.next(),
            page(&[("10", "work", "Ran 2 commands"), ("30", "agent", "Done")], 40, json!({})),
            now,
        );
        assert_eq!(told(&t), ["hi", "Ran 2 commands", "Done"]);
        assert!(!t.is_working() && !t.can_stop() && !t.is_lively());
        t.read(&t.next(), page(&[("0", "you", "new")], 5, json!({"is_start": true})), now);
        assert_eq!(told(&t), ["new"], "another log starts anew");
    }

    #[test]
    fn earlier_goes_before_and_only_once() {
        let (mut t, now) = (Talking::default(), Instant::now());
        assert_eq!(t.earlier(), None);
        t.read(&Part::Now(None), page(&[("50", "you", "b")], 60, json!({"from": 50})), now);
        let part = t.earlier().expect("there is more");
        assert_eq!((&part, t.earlier()), (&Part::Before(50), None), "on its way");
        t.read(&part, page(&[("0", "you", "a"), ("50", "you", "b")], 50, json!({"is_start": true})), now);
        assert_eq!(told(&t), ["a", "b"]);
        assert_eq!((t.earlier(), t.next()), (None, Part::Now(Some(60))));
    }

    #[test]
    fn what_is_sent_shows_until_it_is_in_the_log() {
        let (mut t, now) = (Talking::default(), Instant::now());
        let say = |text: &str| Did::Said {
            text: text.into(),
            answers: None,
        };
        t.read(&t.next(), page(&[("0", "you", "go on")], 10, json!({})), now);
        t.done(say("go on"), now);
        t.read(&t.next(), page(&[("0", "you", "go on")], 10, json!({})), now);
        assert_eq!(t.sent().collect::<Vec<_>>(), ["go on"], "the same words from before aren't it");
        t.read(&t.next(), page(&[("10", "you", "go  on\n")], 20, json!({"is_working": true})), now);
        assert_eq!((t.sent().count(), t.times_sent), (0, 1));
        t.done(say("/compact"), now);
        t.read(&t.next(), page(&[], 20, json!({})), now + UNHEARD / 2);
        assert_eq!(t.sent().count(), 1);
        t.read(&t.next(), page(&[], 20, json!({})), now + UNHEARD);
        assert_eq!(t.sent().count(), 0, "a command is never in the log");
    }

    #[test]
    fn an_answered_question_is_gone_at_once() {
        let (mut t, now) = (Talking::default(), Instant::now());
        t.read(&t.next(), page(&[], 10, asks()), now);
        let q = t.question().expect("asks").clone();
        let named: Vec<_> = q.choices().iter().map(|c| (c.place, c.name, c.more)).collect();
        assert_eq!(
            named,
            [(0, "Redis", "Shared\nby all"), (2, "Chat about this", "")],
            "words of one's own go in the field"
        );
        assert!(!t.is_held() && !t.can_stop());
        t.done(Did::Chose("q".into()), now);
        assert!(t.question().is_none() && t.is_lively());
        t.read(&t.next(), page(&[], 10, asks()), now + ANSWERED);
        assert!(t.question().is_none(), "the screen still shows it");
        t.read(&t.next(), page(&[], 10, asks()), now + ANSWERED * 2);
        assert!(t.question().is_some(), "the very same can be asked again");
        let own = Did::Said {
            text: "In the keychain".into(),
            answers: Some("q".into()),
        };
        t.done(own, now);
        assert_eq!((t.question(), t.sent().count()), (None, 0), "no message of its own");
        let other = json!({"question": {"id": "r", "text": "", "options": [], "takes_words": false}});
        t.read(&t.next(), page(&[], 10, other), now);
        assert!(t.is_held());
    }

    #[test]
    fn a_step_is_read_again_when_it_is_through() {
        let (mut t, now) = (Talking::default(), Instant::now());
        let work = |is_running: bool| {
            let step = json!({"id": "0.0", "title": "npm test", "is_running": is_running, "is_failed": false});
            page(&[], 10, json!({"items": [{"id": "0", "by": "work", "text": "Ran npm test", "steps": [step]}]}))
        };
        let detail = |back: &str| Detail {
            asked: "npm test".into(),
            came_back: back.into(),
        };
        assert!(t.read(&t.next(), work(true), now).is_empty());
        t.read_step("0.0", detail(""));
        assert!(t.read(&t.next(), work(true), now).is_empty());
        assert_eq!(t.read(&t.next(), work(false), now), ["0.0"]);
        t.read_step("0.0", detail("ok"));
        assert!(t.read(&t.next(), work(false), now).is_empty());
        assert_eq!(t.detail("0.0"), Some(&detail("ok")));
        assert_eq!(t.detail("0.1"), None);
    }

    #[test]
    fn files_from_the_phone_go_by_their_names() {
        let said = "Look at /this\n/Users/you/.smooth/phone-files/A1/Photo-1.jpg\n/Users/you/.smooth/phone-files/B2/My notes.pdf";
        assert_eq!(parts(said), ("Look at /this".into(), vec!["Photo-1.jpg".to_string(), "My notes.pdf".into()]));
        assert_eq!(parts("/compact"), ("/compact".into(), vec![]));
    }
}
