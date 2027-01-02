//! What the board says and what a person does on it (the Mac's
//! `BoardStore.swift`): what to ask the daemon and when, what an answer
//! changes, and what to say when it goes wrong. The caller runs each [`Ask`]
//! off the UI thread and hands the [`Answer`] back.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};
use smooth_flow_client::board::{Agent, Board, Card, Job, Place, Project, Work};
use smooth_flow_client::story::{FolderBrief, Story};
use smooth_flow_client::team::{Start, Team, Teams};

use crate::discovery::Endpoint;
use crate::http;
use crate::pearls::space::Graph;
use crate::talking::{Conversation, Detail, Did, Part, Talking};

/// How often the board and a story are read while the window can be seen.
const OFTEN: Duration = Duration::from_secs(3);
/// The board when it can't: the count of who waits stays right.
const HIDDEN: Duration = Duration::from_secs(18);
/// A conversation while something happens in it, and while nothing does. Both
/// are a little less than the second or two they stand for: the clock that
/// asks is never exact.
const LIVELY: Duration = Duration::from_millis(800);
const QUIET: Duration = Duration::from_millis(1800);
/// A daemon that can't is too old to; it isn't asked all the time.
const CANT: Duration = Duration::from_secs(15);
/// A folder's page: the daemon reads logs and asks GitHub for it.
const FOLDER: Duration = Duration::from_secs(15);
/// Good news goes away by itself.
const NOTICE: Duration = Duration::from_secs(5);
const PATIENCE: Duration = Duration::from_secs(35);
/// Stories kept, so a project that was open before is there at once.
const STORIES: usize = 40;

/// Before any pearl there is.
pub const NO_PEARLS: &str = "No pearls yet. They show up here as agents work.";
const UNREADABLE: &str = "Can't read what th says. Update SmoothFlow or th.";
const SILENT: &str = "Smooth is not answering. Try again.";
const NOT_CONNECTED: &str = "Not connected to Smooth.";

/// A card, or an agent by its name, in a repo.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StoryKey {
    pub root: String,
    pub id: String,
}

impl StoryKey {
    #[must_use]
    pub fn new(root: &str, id: &str) -> Self {
        Self {
            root: root.into(),
            id: id.into(),
        }
    }
}

/// What to do once something a person asked for is done.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Then {
    /// Busy while it runs, and what was written is cleared when it worked.
    pub draft: String,
    pub reread: Vec<StoryKey>,
    pub open: Option<Place>,
    /// Open what the answer names (Start).
    pub opens_answer: bool,
    /// Whose conversation it was done in, and what.
    pub talk: Option<Box<(String, Did)>>,
}

/// One question to the daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    Board,
    Story(StoryKey),
    Folder(String),
    /// Every pearl, for the Pearls page.
    Graph,
    File {
        root: String,
        path: String,
    },
    Teams(Option<String>),
    /// A part of an agent's conversation.
    Talk {
        agent: String,
        part: Part,
    },
    Act {
        what: &'static str,
        body: Value,
        patience: Duration,
        then: Then,
    },
}

/// A [`Question`] on its way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    endpoint: Endpoint,
    pub question: Question,
    turn: u64,
}

/// Why there is no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The daemon or `th` said no, in words for a person.
    Refused(String),
    /// Nobody answered. The connection has its own line in the sidebar.
    Silent,
}

impl Failure {
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Self::Refused(t) => t,
            Self::Silent => SILENT,
        }
    }
}

/// What `th` said about something that was done.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Done {
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub root: Option<String>,
    #[serde(default)]
    pub agent: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    Board(Box<Board>),
    Story(Box<Story>),
    Folder(Box<FolderBrief>),
    Graph(Box<Graph>),
    File(String),
    Teams(Box<Teams>),
    Talk(Box<Conversation>),
    Step(Detail),
    Done(Done),
}

/// The answer to an [`Ask`].
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub question: Question,
    turn: u64,
    pub result: Result<Said, Failure>,
}

impl Ask {
    /// Do the request (blocking).
    #[must_use]
    pub fn run(self) -> Answer {
        let result = self.said();
        Answer {
            question: self.question,
            turn: self.turn,
            result,
        }
    }

    /// The answer to this one, for tests of what it leads to.
    #[cfg(test)]
    pub(crate) fn answered_with(self, result: Result<Said, Failure>) -> Answer {
        Answer {
            question: self.question,
            turn: self.turn,
            result,
        }
    }

    fn said(&self) -> Result<Said, Failure> {
        let (body, patience) = match &self.question {
            Question::Act { body, patience, .. } => (Some(body.to_string()), *patience),
            _ => (None, PATIENCE),
        };
        let (status, data) = http::ask(&self.endpoint, &self.question.path(), body.as_deref(), patience).map_err(|_| Failure::Silent)?;
        if status != 200 {
            return Err(Failure::Refused(explain(status, &data)));
        }
        self.question.read(&data).ok_or_else(|| Failure::Refused(UNREADABLE.into()))
    }
}

impl Question {
    /// The request line's target.
    #[must_use]
    pub fn path(&self) -> String {
        let q = |s: &str| urlencoding::encode(s).into_owned();
        match self {
            Self::Board => "/api/board".into(),
            Self::Story(k) => format!("/api/board/card?root={}&id={}", q(&k.root), q(&k.id)),
            Self::Folder(root) => format!("/api/board/folder?root={}", q(root)),
            Self::Graph => "/api/board/graph".into(),
            Self::File { root, path } => format!("/api/board/file?root={}&path={}", q(root), q(path)),
            Self::Teams(None) => "/api/board/teams".into(),
            Self::Teams(Some(root)) => format!("/api/board/teams?root={}", q(root)),
            Self::Talk { agent, part } => {
                let part = match part {
                    Part::Now(None) => String::new(),
                    Part::Now(Some(place)) => format!("&after={place}"),
                    Part::Before(place) => format!("&before={place}"),
                    Part::Step(id) => format!("&step={}", q(id)),
                };
                format!("/api/board/talk?agent={}{part}", q(agent))
            }
            Self::Act { what, .. } => format!("/api/board/{what}"),
        }
    }

    fn read(&self, data: &[u8]) -> Option<Said> {
        Some(match self {
            Self::Board => Said::Board(Box::new(Board::decode(data).ok()?)),
            Self::Story(_) => Said::Story(Box::new(Story::decode(data).ok()?)),
            Self::Folder(_) => Said::Folder(Box::new(serde_json::from_slice(data).ok()?)),
            Self::Graph => Said::Graph(Box::new(serde_json::from_slice(data).ok()?)),
            Self::File { .. } => {
                let v: Value = serde_json::from_slice(data).ok()?;
                let bytes = base64::engine::general_purpose::STANDARD.decode(v.get("data")?.as_str()?).ok()?;
                Said::File(String::from_utf8_lossy(&bytes).into_owned())
            }
            Self::Teams(_) => Said::Teams(Box::new(serde_json::from_slice(data).ok()?)),
            Self::Talk { part: Part::Step(_), .. } => Said::Step(serde_json::from_slice(data).ok()?),
            Self::Talk { .. } => Said::Talk(Box::new(serde_json::from_slice(data).ok()?)),
            Self::Act { .. } => Said::Done(serde_json::from_slice(data).ok()?),
        })
    }
}

/// What the daemon's refusal means, for a person.
#[must_use]
pub fn explain(status: u16, body: &[u8]) -> String {
    let said = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string));
    match said {
        None if status == 404 => "This daemon is too old to show projects. Update it.".into(),
        Some(s) if status == 404 && s == "not_found" => "This daemon is too old to show projects. Update it.".into(),
        Some(s) => s,
        None => format!("Can't load projects ({status})."),
    }
}

/// What came of the last thing a person did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub is_bad: bool,
    until: Option<Instant>,
}

/// One thing that is read again and again.
#[derive(Debug, Clone, Default)]
struct Reading {
    asked: u64,
    /// The newest answer that counted; older ones that come later don't.
    answered: u64,
    due: Option<Instant>,
}

impl Reading {
    const fn is_under_way(&self) -> bool {
        self.asked > self.answered
    }
}

/// What the center is about, so the right things are kept fresh.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Following {
    pub stories: Vec<StoryKey>,
    pub folder: Option<String>,
    /// Until it is there; it doesn't change under who flies through it.
    pub graph: bool,
    /// The agent whose conversation is open.
    pub talk: Option<String>,
}

/// The lists every page and the sidebar draw, made once per change of the
/// board: a window draws far more often than a board changes.
#[derive(Debug, Clone, Default)]
pub struct Lists {
    pub work: Vec<Work>,
    /// Agents that closed a while ago.
    pub earlier: Vec<Agent>,
    pub closed: Vec<Agent>,
    pub asks: Vec<Job>,
    pub projects: Vec<Project>,
}

#[derive(Default)]
pub struct BoardStore {
    pub board: Option<Board>,
    pub lists: Lists,
    /// Why there is no board, in words for a person.
    pub problem: Option<String>,
    pub stories: HashMap<StoryKey, Story>,
    pub story_problem: Option<String>,
    pub folders: HashMap<String, FolderBrief>,
    /// What the Pearls page shows, while it is open.
    pub graph: Option<Graph>,
    /// Why it shows nothing yet.
    pub graph_problem: Option<String>,
    /// Files opened on a folder's page, by path; `Err` says why not.
    pub files: HashMap<String, Result<String, String>>,
    /// Which models and templates there are, by the repo asked for.
    pub teams: HashMap<Option<String>, Result<Teams, String>>,
    /// The conversations looked at, by agent.
    pub talks: HashMap<String, Talking>,
    pub notice: Option<Notice>,
    /// Drafts being sent right now (see [`Then::draft`]).
    pub busy: HashSet<String>,
    endpoint: Option<Endpoint>,
    readings: HashMap<Fresh, Reading>,
}

/// What a [`Reading`] is of.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Fresh {
    Board,
    Story(StoryKey),
    Folder(String),
    Graph,
    Talk(String),
}

impl Fresh {
    fn of(q: &Question) -> Option<Self> {
        match q {
            Question::Board => Some(Self::Board),
            Question::Story(k) => Some(Self::Story(k.clone())),
            Question::Folder(r) => Some(Self::Folder(r.clone())),
            Question::Graph => Some(Self::Graph),
            Question::Talk { agent, part: Part::Now(_) } => Some(Self::Talk(agent.clone())),
            _ => None,
        }
    }

    fn question(&self, talks: &HashMap<String, Talking>) -> Question {
        match self {
            Self::Board => Question::Board,
            Self::Story(k) => Question::Story(k.clone()),
            Self::Folder(r) => Question::Folder(r.clone()),
            Self::Graph => Question::Graph,
            Self::Talk(agent) => Question::Talk {
                agent: agent.clone(),
                part: talks.get(agent).map_or(Part::Now(None), Talking::next),
            },
        }
    }
}

impl BoardStore {
    /// The daemon to ask, or none while there is none. A new one is asked
    /// everything again.
    pub fn connect(&mut self, endpoint: Option<Endpoint>) {
        if self.endpoint != endpoint {
            self.readings.clear();
            self.teams.clear();
            self.talks.clear();
        }
        self.endpoint = endpoint;
    }

    fn ask(&self, question: Question, turn: u64) -> Option<Ask> {
        Some(Ask {
            endpoint: self.endpoint.clone()?,
            question,
            turn,
        })
    }

    fn read(&mut self, what: Fresh, now: Instant, again: Duration) -> Option<Ask> {
        self.endpoint.as_ref()?;
        let r = self.readings.entry(what.clone()).or_default();
        r.asked += 1;
        r.due = Some(now + again);
        let turn = r.asked;
        self.ask(what.question(&self.talks), turn)
    }

    /// What is due to be read now. Called every second or so, and whenever
    /// something else came on screen.
    pub fn due(&mut self, now: Instant, is_visible: bool, following: &Following) -> Vec<Ask> {
        if self.notice.as_ref().and_then(|n| n.until).is_some_and(|t| t <= now) {
            self.notice = None;
        }
        let mut wanted = vec![(Fresh::Board, if is_visible { OFTEN } else { HIDDEN })];
        for k in &following.stories {
            // Once even when the window is covered, or it is empty when it comes back.
            if is_visible || !self.stories.contains_key(k) {
                wanted.push((Fresh::Story(k.clone()), OFTEN));
            }
        }
        if let Some(root) = &following.folder {
            if is_visible || !self.folders.contains_key(root) {
                wanted.push((Fresh::Folder(root.clone()), FOLDER));
            }
        }
        if following.graph && self.graph.is_none() {
            wanted.push((Fresh::Graph, OFTEN));
        }
        if let Some(agent) = following.talk.as_ref().filter(|a| is_visible || !self.talks.contains_key(*a)) {
            let again = match self.talks.get(agent) {
                Some(t) if t.problem.is_some() => CANT,
                Some(t) if !t.is_lively() => QUIET,
                _ => LIVELY,
            };
            wanted.push((Fresh::Talk(agent.clone()), again));
        }
        wanted
            .into_iter()
            .filter_map(|(what, again)| {
                let is_due = self
                    .readings
                    .get(&what)
                    .is_none_or(|r| !r.is_under_way() && r.due.is_none_or(|d| d <= now || d > now + again));
                if is_due {
                    self.read(what, now, again)
                } else {
                    None
                }
            })
            .collect()
    }

    /// Ask once for the models and templates.
    pub fn read_teams(&self, root: Option<&str>) -> Option<Ask> {
        let root = root.map(str::to_string);
        if matches!(self.teams.get(&root), Some(Ok(_))) {
            return None;
        }
        self.ask(Question::Teams(root), 0)
    }

    pub fn read_file(&self, root: &str, path: &str) -> Option<Ask> {
        self.ask(
            Question::File {
                root: root.into(),
                path: path.into(),
            },
            0,
        )
    }

    /// Do something. Nothing is asked twice at once for the same draft.
    pub fn act(&mut self, now: Instant, what: &'static str, body: Value, patience: Duration, then: Then) -> Option<Ask> {
        if self.busy.contains(&then.draft) {
            return None;
        }
        if self.endpoint.is_none() {
            self.tell(NOT_CONNECTED, true, now);
            return None;
        }
        self.busy.insert(then.draft.clone());
        self.ask(Question::Act { what, body, patience, then }, 0)
    }

    pub fn tell(&mut self, text: &str, is_bad: bool, now: Instant) {
        let mut letters = text.chars();
        let text = letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default();
        self.notice = Some(Notice {
            text,
            is_bad,
            until: (!is_bad).then(|| now + NOTICE),
        });
    }

    /// Whether an answer to a reading still counts: they can overtake each
    /// other, and an old one must not undo a new one.
    fn counts(&mut self, a: &Answer) -> bool {
        let Some(r) = Fresh::of(&a.question).and_then(|q| self.readings.get_mut(&q)) else {
            return Fresh::of(&a.question).is_none();
        };
        if a.turn <= r.answered || a.turn > r.asked {
            return false;
        }
        r.answered = a.turn;
        true
    }

    /// Take an answer in. Returns what it leads to.
    pub fn answered(&mut self, a: Answer, now: Instant) -> Outcome {
        let mut out = Outcome::default();
        if !self.counts(&a) {
            return out;
        }
        match (a.question, a.result) {
            (Question::Board, Ok(Said::Board(b))) => {
                self.problem = None;
                if self.board.as_ref() != Some(&*b) {
                    self.board = Some(*b);
                }
                out.board = true;
            }
            (Question::Board, Err(Failure::Refused(t))) => self.problem = Some(t),
            (Question::Story(k), Ok(Said::Story(s))) => {
                self.story_problem = None;
                if self.stories.len() >= STORIES && !self.stories.contains_key(&k) {
                    self.stories.clear();
                }
                self.stories.insert(k, *s);
            }
            (Question::Story(_), Err(Failure::Refused(t))) => self.story_problem = Some(t),
            (Question::Folder(root), Ok(Said::Folder(b))) => {
                self.folders.insert(root, *b);
            }
            (Question::Graph, Ok(Said::Graph(g))) => {
                if g.pearls.is_empty() {
                    self.graph_problem = Some(NO_PEARLS.into());
                } else {
                    self.graph_problem = None;
                    self.graph = Some(*g);
                }
            }
            (Question::Graph, Err(f)) => self.graph_problem = Some(f.text().into()),
            (Question::File { path, .. }, Ok(Said::File(text))) => {
                self.files.insert(path, Ok(text));
            }
            (Question::File { path, .. }, Err(f)) => {
                self.files.insert(path, Err(f.text().into()));
            }
            (Question::Teams(root), Ok(Said::Teams(t))) => {
                self.teams.insert(root, Ok(*t));
            }
            // What was read before still serves.
            (Question::Teams(root), Err(_)) if matches!(self.teams.get(&root), Some(Ok(_))) => {}
            (Question::Teams(root), Err(f)) => {
                self.teams.insert(root, Err(f.text().into()));
            }
            (Question::Talk { agent, part }, Ok(Said::Talk(page))) => {
                let again = self.talks.entry(agent.clone()).or_default().read(&part, *page, now);
                out.asks.extend(again.into_iter().filter_map(|id| self.read_step(&agent, &id)));
            }
            (Question::Talk { agent, part: Part::Step(id) }, Ok(Said::Step(detail))) => {
                self.talks.entry(agent).or_default().read_step(&id, detail);
            }
            (Question::Talk { agent, part: Part::Now(_) }, Err(Failure::Refused(why))) => {
                self.talks.entry(agent).or_default().problem = Some(why);
            }
            // The connection has its own line.
            (Question::Talk { part: Part::Now(_), .. }, Err(Failure::Silent)) => {}
            (Question::Talk { agent, .. }, Err(f)) => {
                self.talks.entry(agent).or_default().is_reading_earlier = false;
                self.tell(f.text(), true, now);
            }
            (Question::Act { then, .. }, Ok(Said::Done(done))) => {
                self.busy.remove(&then.draft);
                match done.note.as_ref().filter(|n| !n.is_empty()) {
                    Some(note) => self.tell(note, false, now),
                    None => self.notice = None,
                }
                if let Some((agent, did)) = then.talk.map(|t| *t) {
                    self.talks.entry(agent.clone()).or_default().done(did, now);
                    out.asks.extend(self.read(Fresh::Talk(agent), now, LIVELY));
                }
                out.open = then.open;
                if then.opens_answer {
                    out.open = match (done.root, done.id, done.agent) {
                        (Some(root), Some(id), _) => Some(Place::Project { root, id }),
                        (_, _, Some(name)) => Some(Place::Agent(name)),
                        _ => out.open,
                    };
                }
                if then.draft == TEMPLATE {
                    let known: Vec<_> = self.teams.keys().cloned().collect();
                    out.asks.extend(known.into_iter().filter_map(|root| self.ask(Question::Teams(root), 0)));
                }
                out.cleared = Some(then.draft);
                out.asks.extend(self.read(Fresh::Board, now, OFTEN));
                for k in then.reread {
                    out.asks.extend(self.read(Fresh::Story(k), now, OFTEN));
                }
            }
            (Question::Act { then, .. }, Err(f)) => {
                self.busy.remove(&then.draft);
                if then.opens_answer {
                    // The Start page says it beside its button.
                    out.refused = Some(f.text().into());
                } else {
                    self.tell(f.text(), true, now);
                }
            }
            _ => {}
        }
        out
    }

    /// Make the lists again: the board changed, or what is on screen did.
    pub fn relist(&mut self, shown: &HashSet<String>, opened: Option<&Place>, now: i64) {
        let Some(b) = &self.board else { return };
        self.lists = Lists {
            work: b.work(shown, opened, now),
            earlier: b.earlier_agents(shown),
            closed: b.closed_agents(shown),
            asks: b.asks(),
            projects: b.projects(),
        };
    }

    #[must_use]
    pub fn project(&self, place: &Place) -> Option<&Project> {
        self.lists.projects.iter().find(|p| p.place() == *place)
    }

    /// Who is on `place`.
    #[must_use]
    pub fn crew(&self, place: &Place) -> Vec<Agent> {
        match place {
            Place::Agent(name) => self.board.as_ref().and_then(|b| b.known(name)).cloned().into_iter().collect(),
            Place::Project { .. } => self.project(place).map(|p| p.crew.clone()).unwrap_or_default(),
        }
    }

    /// Messages are not kept by repo, so any of them can answer.
    #[must_use]
    pub fn root_of(&self, job: &Job) -> Option<String> {
        job.root.clone().or_else(|| Some(self.board.as_ref()?.repos.first()?.root.clone()))
    }

    /// The pearls whose agent waits for the person.
    #[must_use]
    pub fn asking_pearls(&self) -> Vec<&str> {
        let cards = self.board.iter().flat_map(|b| &b.repos).flat_map(|r| &r.cards);
        cards
            .filter(|c| c.who.as_ref().is_some_and(|w| w.is_live && w.needs_you))
            .map(|c| c.id.as_str())
            .collect()
    }

    /// Where a pearl is on screen already: a project has a page, and a task
    /// that somebody works on is on theirs.
    #[must_use]
    pub fn place_of_pearl(&self, id: &str) -> Option<Place> {
        let board = self.board.as_ref()?;
        let (root, card) = board.repos.iter().find_map(|r| Some((&r.root, r.cards.iter().find(|c| c.id == id)?)))?;
        if card.kind == "project" {
            return Some(Place::Project {
                root: root.clone(),
                id: id.into(),
            });
        }
        card.who.as_ref().filter(|w| w.is_live).map(|w| board.home_of(&w.name))
    }

    /// The stories a page about `place` needs: a project's, or an agent's own
    /// and the one of its work.
    #[must_use]
    pub fn keys_of(&self, place: &Place) -> Vec<StoryKey> {
        match place {
            Place::Project { root, id } => vec![StoryKey::new(root, id)],
            Place::Agent(name) => {
                let Some(b) = &self.board else { return Vec::new() };
                let Some(who) = b.known(name) else { return Vec::new() };
                let job = b.job_of(who);
                let Some(root) = self.root_of(&job) else { return Vec::new() };
                let mut keys = vec![StoryKey::new(&root, name)];
                keys.extend(job.about().map(|c: &Card| StoryKey::new(&root, &c.id)));
                keys
            }
        }
    }

    // ── what a person does ──────────────────────────────────────────────

    /// Say something to an agent, about a card if it is on one.
    pub fn send(&mut self, now: Instant, root: &str, to: &str, said: &str, about: Option<&str>, then: Then) -> Option<Ask> {
        let said = said.trim();
        if said.is_empty() {
            return None;
        }
        let mut body = json!({ "root": root, "to": to, "body": said });
        if let Some(about) = about {
            body["about"] = json!(about);
        }
        self.act(now, "send", body, PATIENCE, then)
    }

    /// Answer what an agent asks.
    pub fn answer(&mut self, now: Instant, ask: &Job, said: &str) -> Option<Ask> {
        let root = self.root_of(ask)?;
        let then = Then {
            draft: answer_draft(&ask.who.name),
            reread: self.keys_of(&Place::Agent(ask.who.name.clone())),
            ..Then::default()
        };
        self.send(now, &root, &ask.who.name, said, ask.about().map(|c| c.id.as_str()), then)
    }

    // ── a conversation ──────────────────────────────────────────────────

    pub fn read_earlier(&mut self, agent: &str) -> Option<Ask> {
        self.endpoint.as_ref()?;
        let part = self.talks.get_mut(agent)?.earlier()?;
        self.ask(Question::Talk { agent: agent.into(), part }, 0)
    }

    pub fn read_step(&self, agent: &str, id: &str) -> Option<Ask> {
        let part = Part::Step(id.into());
        self.ask(Question::Talk { agent: agent.into(), part }, 0)
    }

    /// Type something to an agent, or answer what it asks in words of one's own.
    pub fn talk(&mut self, now: Instant, agent: &str, said: &str) -> Option<Ask> {
        let (said, at) = (said.trim(), self.talks.get(agent));
        if said.is_empty() || at.is_some_and(Talking::is_held) {
            return None;
        }
        let did = Did::Said {
            text: said.into(),
            answers: at.and_then(Talking::question).map(|q| q.id.clone()),
        };
        let then = Then {
            draft: format!("to:{agent}"),
            talk: Some(Box::new((agent.into(), did))),
            ..Then::default()
        };
        self.act(now, "say", json!({ "agent": agent, "text": said }), PATIENCE, then)
    }

    /// Take an option of the question `id`.
    pub fn choose(&mut self, now: Instant, agent: &str, id: &str, place: usize) -> Option<Ask> {
        let then = Then {
            draft: talk_draft(agent),
            talk: Some(Box::new((agent.into(), Did::Chose(id.into())))),
            ..Then::default()
        };
        self.act(now, "answer", json!({ "agent": agent, "question": id, "option": place }), PATIENCE, then)
    }

    pub fn stop(&mut self, now: Instant, agent: &str) -> Option<Ask> {
        let then = Then {
            draft: talk_draft(agent),
            talk: Some(Box::new((agent.into(), Did::Stopped))),
            ..Then::default()
        };
        self.act(now, "stop", json!({ "agent": agent }), PATIENCE, then)
    }

    /// Put an agent on a card; `on` is a harness, or nothing for the leader
    /// its team names.
    pub fn start(&mut self, now: Instant, root: &str, id: &str, said: &str, on: Option<&str>, then: Then) -> Option<Ask> {
        let said = said.trim();
        if said.is_empty() {
            return None;
        }
        let mut body = json!({ "root": root, "id": id, "said": said });
        if let Some(on) = on {
            body["on"] = json!(on);
        }
        self.act(now, "start", body, PATIENCE, then)
    }

    /// Something new: an agent on it, or a team on a project of its own.
    pub fn begin(&mut self, now: Instant, start: &Start) -> Option<Ask> {
        let then = Then {
            draft: START.into(),
            opens_answer: true,
            ..Then::default()
        };
        self.act(now, "begin", start.body(), Duration::from_secs(start.patience()), then)
    }

    /// Open a closed agent again, where it left off, and show it.
    pub fn resume(&mut self, now: Instant, name: &str) -> Option<Ask> {
        let then = Then {
            draft: resume_draft(name),
            open: Some(Place::Agent(name.into())),
            ..Then::default()
        };
        self.act(now, "resume", json!({ "agent": name }), PATIENCE, then)
    }

    /// Give a project another name. `th` keeps the issue key the old one
    /// starts with.
    pub fn rename(&mut self, now: Instant, place: &Place, name: &str) -> Option<Ask> {
        let Place::Project { root, id } = place else { return None };
        let name = name.trim();
        if name.is_empty() || self.project(place).is_some_and(|p| p.title() == name) {
            return None;
        }
        let then = Then {
            draft: format!("rename:{id}"),
            reread: vec![StoryKey::new(root, id)],
            ..Then::default()
        };
        self.act(now, "rename", json!({ "root": root, "id": id, "name": name }), PATIENCE, then)
    }

    /// Who works on a project from now on.
    pub fn set_team(&mut self, now: Instant, root: &str, id: &str, team: &Team) -> Option<Ask> {
        let then = Then {
            draft: format!("team:{id}"),
            reread: vec![StoryKey::new(root, id)],
            ..Then::default()
        };
        self.act(now, "team", json!({ "root": root, "id": id, "team": team }), PATIENCE, then)
    }

    pub fn keep_template(&mut self, now: Instant, root: &str, name: &str, team: &Team) -> Option<Ask> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let then = Then {
            draft: TEMPLATE.into(),
            ..Then::default()
        };
        self.act(now, "template", json!({ "root": root, "name": name, "team": team }), PATIENCE, then)
    }
}

/// The draft of a template's name.
pub const TEMPLATE: &str = "template";
/// The draft of the Start page.
pub const START: &str = "start";

/// The draft of an answer to `name`.
#[must_use]
pub fn answer_draft(name: &str) -> String {
    format!("answer:{name}")
}

/// Busy while an agent is stopped, or an option of its question is taken.
#[must_use]
pub fn talk_draft(name: &str) -> String {
    format!("talk:{name}")
}

/// Busy while a closed agent is being opened.
#[must_use]
pub fn resume_draft(name: &str) -> String {
    format!("resume:{name}")
}

/// What an [`Answer`] leads to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// The board was read, so tabs and lists may have to follow.
    pub board: bool,
    pub open: Option<Place>,
    /// This draft was sent: the field is empty again.
    pub cleared: Option<String>,
    /// Why the start didn't work.
    pub refused: Option<String>,
    pub asks: Vec<Ask>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> BoardStore {
        let mut s = BoardStore::default();
        s.connect(Some(Endpoint {
            addr: "127.0.0.1:1".into(),
            token: None,
        }));
        s
    }

    const BOARD: &str = r#"{"agents":[{"name":"ada","harness":"claude","is_live":true,"is_working":true,"needs_you":true,"question":"Which?","has_terminal":true,"root":"/r"}],
        "repos":[{"root":"/r","project":"shop","cards":[{"id":"th-1","kind":"project","lane":"doing","title":"X-1: Login",
        "who":{"name":"ada","harness":"claude","is_live":true,"is_working":true,"needs_you":true,"has_terminal":true}}]}]}"#;

    fn answer(ask: &Ask, result: Result<Said, Failure>) -> Answer {
        Answer {
            question: ask.question.clone(),
            turn: ask.turn,
            result,
        }
    }

    fn board() -> Said {
        Question::Board.read(BOARD.as_bytes()).expect("board")
    }

    fn with_board() -> (BoardStore, Instant) {
        let (mut s, now) = (store(), Instant::now());
        let ask = s.due(now, true, &Following::default()).remove(0);
        assert!(s.answered(answer(&ask, Ok(board())), now).board);
        s.relist(&HashSet::new(), None, 0);
        (s, now)
    }

    #[test]
    fn the_pearls_are_read_until_they_are_there() {
        let mut s = store();
        let now = Instant::now();
        let page = Following {
            graph: true,
            ..Following::default()
        };
        let graph = |s: &mut BoardStore, at: Instant, f: &Following| s.due(at, true, f).into_iter().find(|a| a.question == Question::Graph);
        assert!(graph(&mut s, now, &Following::default()).is_none(), "only for its page");
        let ask = graph(&mut s, now, &page).expect("read");
        assert_eq!(ask.question.path(), "/api/board/graph");
        s.answered(answer(&ask, Err(Failure::Silent)), now);
        assert_eq!(s.graph_problem.as_deref(), Some(SILENT));
        assert!(graph(&mut s, now, &page).is_none(), "not at once again");
        let ask = graph(&mut s, now + OFTEN, &page).expect("again");
        let none = Question::Graph.read(br#"{"pearls":[]}"#).expect("empty");
        s.answered(answer(&ask, Ok(none)), now);
        assert_eq!((s.graph.is_none(), s.graph_problem.as_deref()), (true, Some(NO_PEARLS)));
        let ask = graph(&mut s, now + OFTEN * 2, &page).expect("again");
        let one = br#"{"pearls":[{"id":"a","project":"p","title":"T","status":"open","priority":2,"kind":"task","created":"","updated":""}]}"#;
        s.answered(answer(&ask, Ok(Question::Graph.read(one).expect("one"))), now);
        assert!(s.graph.is_some() && s.graph_problem.is_none());
        assert!(graph(&mut s, now + OFTEN * 9, &page).is_none(), "it is there");
        assert!(Question::Graph.read(b"{}").is_none());
    }

    #[test]
    fn a_pearl_is_where_somebody_works_on_it() {
        let who = |name: &str, is_live: bool, asks: bool| json!({"name": name, "harness": "claude", "is_live": is_live, "is_working": true, "needs_you": asks, "has_terminal": true, "root": "/r"});
        let card =
            |id: &str, kind: &str, project: Value, who: Value| json!({"id": id, "kind": kind, "lane": "doing", "title": id, "project": project, "who": who});
        let b = json!({
            "agents": [who("ada", true, true), who("ivy", true, true)],
            "repos": [{"root": "/r", "project": "shop", "cards": [
                card("goal", "project", Value::Null, Value::Null),
                card("task", "task", json!("goal"), who("ada", true, true)),
                card("own", "task", Value::Null, who("ivy", true, true)),
                card("left", "task", Value::Null, who("old", false, true)),
            ]}]
        });
        let mut s = store();
        assert_eq!((s.place_of_pearl("goal"), s.asking_pearls().len()), (None, 0));
        s.board = Some(Board::decode(b.to_string().as_bytes()).expect("board"));
        let goal = Place::Project {
            root: "/r".into(),
            id: "goal".into(),
        };
        assert_eq!(s.place_of_pearl("goal"), Some(goal.clone()));
        assert_eq!(s.place_of_pearl("task"), Some(goal));
        assert_eq!(s.place_of_pearl("own"), Some(Place::Agent("ivy".into())));
        assert_eq!((s.place_of_pearl("left"), s.place_of_pearl("elsewhere")), (None, None));
        assert_eq!(s.asking_pearls(), ["task", "own"]);
    }

    #[test]
    fn the_board_is_read_often_while_it_can_be_seen() {
        let (mut s, t) = (store(), Instant::now());
        let none = Following::default();
        let at = |secs: u64| t + Duration::from_secs(secs);
        let first = s.due(t, true, &none);
        assert_eq!(first.len(), 1);
        assert!(s.due(at(60), true, &none).is_empty(), "one question at a time");
        s.answered(answer(&first[0], Ok(board())), t);
        assert!(s.due(at(2), true, &none).is_empty());
        let second = s.due(at(3), true, &none);
        s.answered(answer(&second[0], Err(Failure::Silent)), at(3));
        assert!(
            s.board.is_some() && s.problem.is_none(),
            "what was known stays, the connection has its own line"
        );
        let hidden = s.due(at(6), false, &none);
        s.answered(answer(&hidden[0], Ok(board())), at(6));
        assert!(s.due(at(12), false, &none).is_empty());
        assert_eq!(s.due(at(12), true, &none).len(), 1, "seen again: fresh at once");
        assert!(BoardStore::default().due(t, true, &none).is_empty(), "nobody to ask");
    }

    #[test]
    fn stories_and_folders_are_read_while_they_are_open() {
        let (mut s, t) = (store(), Instant::now());
        let open = Following {
            stories: vec![StoryKey::new("/r", "th-1")],
            folder: Some("/r".into()),
            ..Following::default()
        };
        assert_eq!(s.due(t, false, &open).len(), 3, "once, even behind another window");
        assert_eq!(s.due(t, false, &open).len(), 0);
        let mut many = store();
        for i in 0..=STORIES {
            let ask = many.read(Fresh::Story(StoryKey::new("/r", &i.to_string())), t, OFTEN).expect("ask");
            many.answered(answer(&ask, Ok(Said::Story(Box::default()))), t);
        }
        assert_eq!(many.stories.len(), 1, "not kept for ever");
    }

    #[test]
    fn an_old_answer_never_undoes_a_newer_one() {
        let (mut s, t) = (store(), Instant::now());
        let (old, new) = (s.read(Fresh::Board, t, OFTEN).expect("ask"), s.read(Fresh::Board, t, OFTEN).expect("ask"));
        assert!(s.answered(answer(&new, Ok(board())), t).board);
        assert!(!s.answered(answer(&old, Err(Failure::Refused("no".into()))), t).board);
        assert_eq!(s.problem, None);
    }

    #[test]
    fn sending_clears_the_draft_and_reads_again() {
        let (mut s, t) = with_board();
        let ask = s.lists.asks[0].clone();
        assert!(s.answer(t, &ask, "  ").is_none());
        let sent = s.answer(t, &ask, " B ").expect("ask");
        let Question::Act { what, body, .. } = &sent.question else { panic!("an act") };
        assert_eq!((*what, body), ("send", &json!({ "root": "/r", "to": "ada", "body": "B", "about": "th-1" })));
        assert!(s.answer(t, &ask, "B").is_none(), "not twice at once");
        let note = Done {
            note: Some("sent to ada".into()),
            ..Done::default()
        };
        let out = s.answered(answer(&sent, Ok(Said::Done(note))), t);
        assert_eq!(out.cleared.as_deref(), Some("answer:ada"));
        assert_eq!(out.asks.len(), 3, "the board, ada's own story and the project's");
        assert_eq!(s.notice.as_ref().map(|n| n.text.as_str()), Some("Sent to ada"));
        s.due(t + NOTICE, true, &Following::default());
        assert_eq!(s.notice, None, "good news goes away by itself");
        let again = s.answer(t, &ask, "B").expect("ask");
        let out = s.answered(answer(&again, Err(Failure::Silent)), t);
        assert_eq!(out, Outcome::default(), "the text is still there");
        s.due(t + NOTICE * 9, true, &Following::default());
        assert!(s.notice.as_ref().is_some_and(|n| n.is_bad && n.text == SILENT), "bad news stays");
        let mut nobody = BoardStore::default();
        assert!(nobody.resume(t, "ada").is_none());
        assert_eq!(nobody.notice.map(|n| n.text).as_deref(), Some(NOT_CONNECTED));
    }

    fn page(more: &str) -> Said {
        let page = format!(r#"{{"items":[],"from":5,"to":9,"is_start":false,"is_working":false,"can_type":true{more}}}"#);
        let q = Question::Talk {
            agent: "ada".into(),
            part: Part::Now(None),
        };
        q.read(page.as_bytes()).expect("page")
    }

    #[test]
    fn a_conversation_is_read_on_while_it_is_open() {
        let (mut s, t) = (store(), Instant::now());
        let open = Following {
            talk: Some("ada b".into()),
            ..Following::default()
        };
        let at = |ms: u64| t + Duration::from_millis(ms);
        let next = |s: &mut BoardStore, ms: u64, is_visible: bool| {
            let all = s.due(at(ms), is_visible, &open);
            all.into_iter().find(|a| matches!(a.question, Question::Talk { .. }))
        };
        let ask = next(&mut s, 0, true).expect("ask");
        assert_eq!(ask.question.path(), "/api/board/talk?agent=ada%20b");
        s.answered(answer(&ask, Ok(page(""))), t);
        // It was asked for before anybody knew that nothing happens in it.
        let ask = next(&mut s, 1000, true).expect("ask");
        assert_eq!(ask.question.path(), "/api/board/talk?agent=ada%20b&after=9");
        assert!(next(&mut s, 9000, true).is_none(), "one question at a time");
        s.answered(answer(&ask, Ok(page(""))), at(1000));
        assert!(next(&mut s, 2000, true).is_none(), "nothing happens in it");
        let ask = next(&mut s, 3000, true).expect("ask");
        s.answered(answer(&ask, Err(Failure::Silent)), at(3000));
        assert!(next(&mut s, 9000, false).is_none(), "nobody looks");
        let ask = next(&mut s, 9000, true).expect("ask");
        s.answered(answer(&ask, Err(Failure::Refused("Update Smooth on it.".into()))), at(9000));
        assert_eq!(s.talks["ada b"].problem.as_deref(), Some("Update Smooth on it."));
        assert!(s.talks["ada b"].conversation.is_some(), "what was read stays");
        s.connect(None);
        assert!(s.talks.is_empty(), "another computer has other agents");
    }

    #[test]
    fn what_is_done_in_a_conversation_goes_to_its_terminal() {
        let (mut s, t) = (store(), Instant::now());
        let body = |a: &Ask| match &a.question {
            Question::Act { what, body, .. } => (*what, body.clone()),
            other => panic!("{other:?}"),
        };
        assert!(s.talk(t, "ada", " ").is_none());
        let ask = s.talk(t, "ada", " Go on ").expect("ask");
        assert_eq!(body(&ask), ("say", json!({"agent": "ada", "text": "Go on"})));
        let done = || {
            Ok(Said::Done(Done {
                note: Some(String::new()),
                ..Done::default()
            }))
        };
        let out = s.answered(answer(&ask, done()), t);
        assert_eq!((out.cleared.as_deref(), s.notice.is_none()), (Some("to:ada"), true));
        assert_eq!(s.talks["ada"].sent().collect::<Vec<_>>(), ["Go on"]);
        let look = out.asks.iter().find(|a| matches!(a.question, Question::Talk { .. })).expect("read at once");
        let asks = r#","question":{"id":"q","text":"Which?","options":["A","B"],"takes_words":false}"#;
        s.answered(answer(look, Ok(page(asks))), t);
        assert!(s.talk(t, "ada", "B").is_none(), "this one takes no words");
        let ask = s.choose(t, "ada", "q", 1).expect("ask");
        assert_eq!(body(&ask), ("answer", json!({"agent": "ada", "question": "q", "option": 1})));
        assert!(s.stop(t, "ada").is_none(), "one thing at a time");
        s.answered(answer(&ask, Err(Failure::Refused("It asks something else now".into()))), t);
        assert!(s.talks["ada"].question().is_some(), "not answered");
        let ask = s.choose(t, "ada", "q", 1).expect("ask");
        s.answered(answer(&ask, done()), t);
        assert!(s.talks["ada"].question().is_none());
        let ask = s.stop(t, "ada").expect("ask");
        assert_eq!(body(&ask), ("stop", json!({"agent": "ada"})));
    }

    #[test]
    fn what_was_before_and_a_step_are_read_when_asked_for() {
        let (mut s, t) = (store(), Instant::now());
        assert!(s.read_earlier("ada").is_none(), "nothing is read yet");
        let look = s.read(Fresh::Talk("ada".into()), t, LIVELY).expect("ask");
        s.answered(answer(&look, Ok(page(""))), t);
        let ask = s.read_earlier("ada").expect("ask");
        assert_eq!(ask.question.path(), "/api/board/talk?agent=ada&before=5");
        assert!(s.talks["ada"].is_reading_earlier && s.read_earlier("ada").is_none());
        s.answered(answer(&ask, Err(Failure::Silent)), t);
        assert!(!s.talks["ada"].is_reading_earlier && s.notice.as_ref().is_some_and(|n| n.is_bad));
        let ask = s.read_step("ada", "7.1").expect("ask");
        assert_eq!(ask.question.path(), "/api/board/talk?agent=ada&step=7.1");
        let said = ask.question.read(br#"{"title":"npm test","asked":"npm test","came_back":"ok"}"#).expect("step");
        s.answered(answer(&ask, Ok(said)), t);
        assert_eq!(s.talks["ada"].detail("7.1").map(|d| d.came_back.as_str()), Some("ok"));
    }

    #[test]
    fn a_start_opens_what_it_made_and_a_refusal_is_told_beside_it() {
        let (mut s, t) = with_board();
        let start = Start {
            said: "Fix it".into(),
            spot: smooth_flow_client::team::Spot::Folder("/r".into()),
            team: None,
            trust: false,
        };
        let sent = s.begin(t, &start).expect("ask");
        let made = Done {
            agent: Some("bob".into()),
            ..Done::default()
        };
        assert_eq!(s.answered(answer(&sent, Ok(Said::Done(made))), t).open, Some(Place::Agent("bob".into())));
        let sent = s.begin(t, &start).expect("ask");
        let out = s.answered(answer(&sent, Err(Failure::Refused("No such folder".into()))), t);
        assert_eq!((out.refused.as_deref(), s.notice.is_none()), (Some("No such folder"), true));
        let sent = s.resume(t, "eve").expect("ask");
        assert_eq!(
            s.answered(answer(&sent, Ok(Said::Done(Done::default()))), t).open,
            Some(Place::Agent("eve".into()))
        );
    }

    #[test]
    fn renaming_and_teams_go_to_th() {
        let (mut s, t) = with_board();
        let place = s.lists.projects[0].place();
        assert!(s.rename(t, &place, "Login").is_none(), "the same name");
        assert!(s.rename(t, &Place::Agent("ada".into()), "x").is_none());
        assert!(matches!(
            s.rename(t, &place, "Sign in").expect("ask").question,
            Question::Act { what: "rename", .. }
        ));
        let team = Team::alone("claude");
        assert!(s.set_team(t, "/r", "th-1", &team).is_some());
        assert!(s.keep_template(t, "/r", " ", &team).is_none());
        assert!(s.keep_template(t, "/r", "mine", &team).is_some());
        assert!(s.start(t, "/r", "th-2", "go", Some("codex"), Then::default()).is_some());
        assert!(s.read_teams(None).is_some());
        assert!(s.read_file("/r", "/r/a.md").is_some());
    }

    #[test]
    fn the_templates_are_read_again_once_one_is_kept() {
        let (mut s, t) = with_board();
        let root = Some("/r".to_string());
        let ask = s.read_teams(Some("/r")).expect("ask");
        s.answered(answer(&ask, Ok(Said::Teams(Box::default()))), t);
        let keep = s.keep_template(t, "/r", "mine", &Team::alone("claude")).expect("ask");
        assert!(matches!(s.teams.get(&root), Some(Ok(_))), "the page stays while it is sent");
        let out = s.answered(answer(&keep, Ok(Said::Done(Done::default()))), t);
        let again = out.asks.iter().find(|a| a.question == Question::Teams(root.clone())).expect("read again");
        s.answered(answer(again, Err(Failure::Refused("no".into()))), t);
        assert!(matches!(s.teams.get(&root), Some(Ok(_))), "and when that fails");
    }

    #[test]
    fn refusals_are_told_in_words() {
        assert_eq!(explain(503, br#"{"error":"th is busy"}"#), "th is busy");
        assert_eq!(explain(500, b"oops"), "Can't load projects (500).");
        for old in [&b""[..], br#"{"error":"not_found"}"#] {
            assert_eq!(explain(404, old), "This daemon is too old to show projects. Update it.");
        }
        assert_eq!(explain(404, br#"{"error":"no such card"}"#), "no such card");
    }

    #[test]
    fn questions_name_their_page() {
        let k = StoryKey::new("/r/a+b c", "th-1");
        assert_eq!(Question::Story(k).path(), "/api/board/card?root=%2Fr%2Fa%2Bb%20c&id=th-1");
        assert_eq!(Question::Teams(None).path(), "/api/board/teams");
        assert_eq!(Question::Folder("/r".into()).path(), "/api/board/folder?root=%2Fr");
        let file = Question::File {
            root: "/r".into(),
            path: "/r/a.md".into(),
        };
        assert_eq!(file.path(), "/api/board/file?root=%2Fr&path=%2Fr%2Fa.md");
        assert_eq!(file.read(br#"{"path":"/r/a.md","data":"IyBB"}"#), Some(Said::File("# A".into())));
        assert_eq!(file.read(br#"{"data":"%"}"#), None);
        assert_eq!(Question::Teams(Some("/r".into())).path(), "/api/board/teams?root=%2Fr");
    }
}
