//! What the pages, the panel and the sidebar show (the Mac's `StartPage`,
//! `BoardPanel` and `BoardSidebar`), as plain values: which tabs there are,
//! what each task says, what Start is about to do. The view only draws them.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use smooth_flow_client::attention::Attention;
use smooth_flow_client::board::{counted, Agent, Board, Card, Job, Project};
use smooth_flow_client::directory::abbreviate;
use smooth_flow_client::fleet::Counts;
use smooth_flow_client::palette::Glyph;
use smooth_flow_client::story::{Story, Task};
use smooth_flow_client::team::{repo_name, suggested_folder, Spot, Start, Team, Teams};
use smooth_flow_client::{Session, SessionState};

use crate::app_core::unix_of;
use crate::pearls::space::{Pearl, Status};
use crate::theme::Appearance;

/// A page that has the center instead of terminals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    Home,
    New,
    Folder(String),
    /// Every pearl of this computer, to fly through.
    Pearls,
    Settings,
}

/// A pearl of the Pearls page that has no page of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenPearl {
    pub pearl: Pearl,
    /// Where its project is; empty when nobody knows.
    pub root: String,
}

impl OpenPearl {
    /// "shop · th-1 · in progress"
    #[must_use]
    pub fn note(&self) -> String {
        let state = match self.pearl.status {
            Status::Open => "open",
            Status::InProgress => "in progress",
            Status::Closed => "finished",
        };
        format!("{} · {} · {state}", self.pearl.project, self.pearl.id)
    }
}

// ── the panel's tabs ────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PanelTab {
    /// The whole conversation with an agent.
    #[default]
    Chat,
    /// Only what was sent with `th msg`; a project has no conversation.
    Messages,
    Tasks,
    Task,
    Team,
    Docs,
    Changes,
}

impl PanelTab {
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Chat => "Chat",
            Self::Messages => "Messages",
            Self::Tasks => "Tasks",
            Self::Task => "Task",
            Self::Team => "Team",
            Self::Docs => "Docs",
            Self::Changes => "Changes",
        }
    }

    const fn is_task(self) -> bool {
        matches!(self, Self::Task | Self::Tasks)
    }
}

/// The tabs to show and the one that is open. `all`: those with something in
/// them. While that is still being read, the one picked last stays.
#[must_use]
pub fn choose(picked: PanelTab, mut all: Vec<PanelTab>, is_reading: bool) -> (Vec<PanelTab>, PanelTab) {
    // An agent has a task where a project has tasks.
    let wanted = if picked.is_task() {
        all.iter().copied().find(|t| t.is_task()).unwrap_or_default()
    } else {
        picked
    };
    if all.contains(&wanted) {
        return (all, wanted);
    }
    // A project has no conversation, however long it is read.
    if !is_reading || wanted == PanelTab::Chat {
        let first = all.first().copied().unwrap_or_default();
        return (all, first);
    }
    all.push(wanted);
    (all, wanted)
}

fn listed(tabs: &[(PanelTab, bool)]) -> Vec<PanelTab> {
    tabs.iter().filter(|(_, is)| *is).map(|(t, _)| *t).collect()
}

/// The tabs of a project's panel.
#[must_use]
pub fn project_tabs(card: &Card, story: Option<&Story>) -> Vec<PanelTab> {
    listed(&[
        (PanelTab::Messages, true),
        (PanelTab::Tasks, story.map_or(card.total, |s| s.tasks.len()) > 0),
        (PanelTab::Team, true),
        (PanelTab::Docs, story.is_some_and(|s| !s.docs.is_empty())),
        (PanelTab::Changes, story.is_some_and(|s| !s.changes.is_empty())),
    ])
}

/// What an agent's panel draws from.
#[derive(Debug, Clone, Copy)]
pub struct AgentStories<'a> {
    /// The agent's own.
    pub own: Option<&'a Story>,
    /// The one of the card it works on.
    pub work: Option<&'a Story>,
    /// Whether it works on one.
    pub has_work: bool,
}

impl<'a> AgentStories<'a> {
    #[must_use]
    pub const fn is_reading(&self) -> bool {
        self.own.is_none() || self.has_work && self.work.is_none()
    }

    /// Without a pearl, what it changed where it works.
    #[must_use]
    pub const fn changes(&self) -> Option<&'a Story> {
        if self.has_work {
            self.work
        } else {
            self.own
        }
    }
}

/// The tabs of an agent's panel. `leads`: the project it leads.
#[must_use]
pub fn agent_tabs(job: &Job, leads: Option<&Card>, stories: AgentStories<'_>) -> Vec<PanelTab> {
    let (task, has_task) = leads.map_or_else(
        || (PanelTab::Task, job.card.is_some() || stories.own.is_some_and(|s| !s.tasks.is_empty())),
        |card| (PanelTab::Tasks, stories.work.map_or(card.total, |s| s.tasks.len()) > 0),
    );
    listed(&[
        (PanelTab::Chat, true),
        (PanelTab::Messages, stories.own.is_some_and(|s| !s.lines.is_empty())),
        (task, has_task),
        (PanelTab::Docs, !Story::docs_of(stories.work, stories.own).is_empty()),
        (PanelTab::Changes, stories.changes().is_some_and(|s| !s.changes.is_empty())),
    ])
}

// ── a project's tasks ───────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRow {
    pub task: Task,
    /// Who is on it now.
    pub who: Option<Agent>,
    pub glyph: Glyph,
    /// An agent can be put on it.
    pub can_start: bool,
    /// What stands below the title; after the agent's name when there is one.
    pub note: String,
}

/// What needs somebody first, what is done last.
#[must_use]
pub fn task_rows(tasks: &[Task], cards: &[Card]) -> Vec<TaskRow> {
    let mut rows: Vec<TaskRow> = tasks
        .iter()
        .map(|t| {
            let card = cards.iter().find(|c| c.id == t.id);
            let who = card.and_then(|c| c.who.clone()).filter(|a| a.is_live && !t.is_done);
            let glyph = match &who {
                _ if t.is_done => Glyph::Done,
                None => Glyph::Quiet,
                Some(a) if a.needs_you => Glyph::Ask,
                Some(_) => Glyph::On,
            };
            let waits = card.is_some_and(|c| !c.waits_for.is_empty());
            let note = match &who {
                _ if t.is_done => "Done".to_string(),
                None if waits => "Waits for another task".to_string(),
                None => "Nobody is on it".to_string(),
                Some(a) if a.needs_you => format!("on {} · waiting for you", a.runs_on()),
                Some(a) if a.summary.is_empty() => format!("on {}", a.runs_on()),
                Some(a) => format!("on {} · {}", a.runs_on(), a.summary),
            };
            TaskRow {
                task: t.clone(),
                can_start: glyph == Glyph::Quiet && card.is_some() && !waits,
                who,
                glyph,
                note,
            }
        })
        .collect();
    rows.sort_by_key(|r| match r.glyph {
        Glyph::Ask => 0,
        Glyph::On => 1,
        Glyph::Quiet => 2,
        Glyph::Done | Glyph::Dead => 3,
    });
    rows
}

/// "SMOODEV-1 · th-1 · 3 of 5 tasks · led by Rust"
#[must_use]
pub fn project_line(p: &Project) -> String {
    let lead = p.lead().filter(|l| p.crew.iter().any(|a| a.name == *l));
    let who = if p.card.is_done() {
        "finished".to_string()
    } else {
        lead.map_or_else(|| "nobody is on it".to_string(), |l| format!("led by {l}"))
    };
    format!("{} · {} · {who}", p.card.references(), p.card.tasks_done())
}

/// Below a project on Home: who is on it.
#[must_use]
pub fn project_card_line(p: &Project) -> String {
    if p.crew.is_empty() {
        return "Nobody is on it".into();
    }
    p.crew.iter().map(|a| format!("{} on {}", a.name, a.runs_on())).collect::<Vec<_>>().join(" · ")
}

/// What everything here is doing, for the foot of the sidebar. Only agents `th`
/// runs in the background are added: the others may be a session that is
/// counted already.
#[must_use]
pub fn running(sessions: Counts, agents: &[Agent]) -> String {
    let own: Vec<&Agent> = agents.iter().filter(|a| a.is_live && a.has_terminal).collect();
    let asks = own.iter().filter(|a| a.needs_you).count();
    let works = own.iter().filter(|a| a.is_working && !a.needs_you).count();
    let n = sessions.needs_you + asks;
    let said: Vec<String> = [
        (n, if n == 1 { "needs you" } else { "need you" }),
        (sessions.working + works, "working"),
        (sessions.idle + own.len() - asks - works, "idle"),
        (sessions.done, "done"),
    ]
    .iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, what)| format!("{n} {what}"))
    .collect();
    if said.is_empty() {
        "Nothing running".into()
    } else {
        said.join(" · ")
    }
}

/// "Nothing needs you", "2 questions need you"
#[must_use]
pub fn home_title(asks: usize) -> String {
    match asks {
        0 => "Nothing needs you".into(),
        1 => "1 question needs you".into(),
        n => format!("{} need you", counted(n, "question")),
    }
}

// ── Start ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SpotKind {
    #[default]
    Folder,
    New,
    Clone,
}

impl SpotKind {
    pub const ALL: [Self; 3] = [Self::Folder, Self::New, Self::Clone];

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Folder => "Folder",
            Self::New => "New folder",
            Self::Clone => "Clone repo",
        }
    }
}

/// What is typed on the Start page. It stays after a look at something else.
#[derive(Debug, Clone, Default)]
pub struct StartForm {
    pub said: String,
    spot: SpotKind,
    dir: String,
    pub name: String,
    pub repository: String,
    /// Said by the person; until then it depends on the place.
    trusts: Option<bool>,
    /// `None` for the usual agent.
    pub team: Option<Team>,
    pub is_choosing: bool,
    pub problem: Option<String>,
}

impl StartForm {
    #[must_use]
    pub const fn spot(&self) -> SpotKind {
        self.spot
    }

    #[must_use]
    pub fn dir(&self) -> &str {
        &self.dir
    }

    /// Trust was given for the place that was picked then.
    pub fn set_spot(&mut self, spot: SpotKind) {
        if spot != self.spot {
            self.spot = spot;
            self.trusts = None;
        }
    }

    pub fn set_dir(&mut self, dir: &str) {
        if dir != self.dir {
            self.dir = dir.to_string();
            self.trusts = None;
        }
    }

    /// Opened from a folder's page, or one of the likely ones was picked.
    pub fn use_folder(&mut self, root: &str) {
        self.set_spot(SpotKind::Folder);
        self.set_dir(root);
    }

    /// Nothing is in a folder that is only being made; a clone is somebody's code.
    #[must_use]
    pub fn trust(&self) -> bool {
        self.trusts.unwrap_or(self.spot == SpotKind::New)
    }

    pub fn set_trust(&mut self, trust: bool) {
        self.trusts = Some(trust);
    }

    #[must_use]
    pub fn suggested(&self) -> String {
        suggested_folder(&self.said)
    }

    #[must_use]
    pub fn start(&self) -> Start {
        let spot = match self.spot {
            SpotKind::Folder => Spot::Folder(self.dir.trim().to_string()),
            SpotKind::New if self.name.trim().is_empty() => Spot::New(self.suggested()),
            SpotKind::New => Spot::New(self.name.clone()),
            SpotKind::Clone => Spot::Clone(self.repository.clone()),
        };
        Start {
            said: self.said.clone(),
            spot,
            team: self.team.clone(),
            trust: self.trust(),
        }
    }

    /// What Start is about to do, or what is missing for it. `keys` is the
    /// chord that starts it.
    #[must_use]
    pub fn plan(&self, new_in: Option<&str>, home: &str, keys: &str) -> String {
        if self.said.trim().is_empty() {
            return "Say what to work on first.".into();
        }
        let Some(folder) = self.start().folder_name() else {
            return match self.spot {
                SpotKind::Folder => "Choose a folder.",
                SpotKind::New => "Name the folder.",
                SpotKind::Clone => "Say which repository.",
            }
            .into();
        };
        let place = format!("{}/{folder}", abbreviate(new_in.unwrap_or("~/dev"), home));
        match self.spot {
            SpotKind::Folder => format!("{keys} starts it in {folder}."),
            SpotKind::New => format!("{keys} makes {place} and starts it there."),
            SpotKind::Clone => format!("{keys} clones it into {place} and starts it there."),
        }
    }

    /// It has started: an empty form again, in the same folder.
    pub fn clear(&mut self) {
        *self = Self {
            dir: std::mem::take(&mut self.dir),
            ..Self::default()
        };
    }
}

/// The name a clone's folder gets, for a hint.
#[must_use]
pub fn clone_folder(from: &str) -> String {
    repo_name(from)
}

/// `name` as a helper may be called: `th` takes no more than this.
#[must_use]
pub fn role_name(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() { c } else { '-' })
        .take(24)
        .collect()
}

/// A team being put together: on the Start page, or on a project's Team tab.
#[must_use]
pub fn set_seat(team: &mut Team, i: usize, change: impl FnOnce(&mut smooth_flow_client::team::Seat), teams: &Teams) -> bool {
    let Some(seat) = (if i == 0 { Some(&mut team.lead) } else { team.helpers.get_mut(i - 1) }) else {
        return false;
    };
    let was = seat.clone();
    change(seat);
    *seat = teams.fitted(seat.clone(), &was);
    *seat != was
}

// ── a session's row ─────────────────────────────────────────────────────

/// `3m`, `2h`, `5d`.
fn short(seconds: i64) -> String {
    match seconds {
        ..60 => "<1m".into(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86_400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86_400),
    }
}

/// What a session is doing, in a word.
#[must_use]
pub fn state_label(state: SessionState, attention: Option<&Attention>, now: i64) -> String {
    let reason = attention.map_or("", |a| a.reason.as_str());
    match state {
        SessionState::Starting => "starting",
        SessionState::Working => "working",
        SessionState::Idle if reason == "held" => "held",
        SessionState::Idle => "idle",
        SessionState::NeedsYou if reason == "question" => "question",
        SessionState::NeedsYou if reason == "restorable" => "resume?",
        SessionState::NeedsYou => "approve",
        SessionState::Limited => {
            let left = attention.and_then(|a| unix_of(a.resume_at.as_deref()?)).map(|at| at - now).filter(|s| *s > 0);
            return left.map_or_else(|| "limit".into(), |s| format!("limit · {} left", short(s)));
        }
        SessionState::Done => "done",
        SessionState::Dead => "dead",
    }
    .into()
}

/// The mark in front of a session.
#[must_use]
pub fn state_glyph(state: SessionState, attention: Option<&Attention>) -> Glyph {
    match state {
        SessionState::Working | SessionState::Starting => Glyph::On,
        SessionState::NeedsYou | SessionState::Limited => Glyph::Ask,
        SessionState::Idle if attention.is_some_and(|a| a.reason == "held") => Glyph::Ask,
        SessionState::Idle => Glyph::Quiet,
        SessionState::Done => Glyph::Done,
        SessionState::Dead => Glyph::Dead,
    }
}

/// How long somebody has been waited for. Empty when nobody knows.
#[must_use]
pub fn waited(attention: Option<&Attention>, now: i64) -> String {
    let since = attention.and_then(|a| unix_of(a.since.as_deref()?));
    since.map(|at| format!("waiting {}", short(now - at))).unwrap_or_default()
}

/// The pearl a session works on and its branch. A branch is named after its
/// pearl, so the id is not said twice.
#[must_use]
pub fn reference(s: &Session) -> String {
    let branch = s.branch.as_deref().filter(|b| !matches!(*b, "" | "HEAD"));
    let pearl = s.pearl_id.as_deref().filter(|p| !p.is_empty() && branch.is_none_or(|b| !b.contains(p)));
    [pearl, branch].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// Markdown with its pictures turned into links: an agent's text loads
/// nothing by being looked at. Code stays as it is.
#[must_use]
pub fn without_pictures(markdown: &str) -> String {
    let mut in_code = false;
    let lines = markdown.split('\n').map(|line| {
        let start = line.trim_start();
        if start.starts_with("```") || start.starts_with("~~~") {
            in_code = !in_code;
            return line.to_string();
        }
        if in_code || !line.contains("![") {
            return line.to_string();
        }
        // Every second part is between backticks.
        let parts = line.split('`').enumerate();
        parts
            .map(|(i, p)| {
                if i % 2 == 0 {
                    p.replace("![](", "[picture](").replace("![", "[")
                } else {
                    p.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("`")
    });
    lines.collect::<Vec<_>>().join("\n")
}

// ── what is kept between two runs ───────────────────────────────────────

/// `~/.smooth/smoothflow/desktop.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub appearance: Appearance,
    pub panel_tab: PanelTab,
    pub panel_visible: bool,
    pub sidebar_visible: bool,
    pub confirm_close: bool,
    pub font_size: f32,
    /// Diffs side by side.
    pub diff_split: bool,
    /// Terminals opened beside an agent: session → agent.
    pub children: BTreeMap<String, String>,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            appearance: Appearance::System,
            panel_tab: PanelTab::Chat,
            panel_visible: true,
            sidebar_visible: true,
            confirm_close: true,
            font_size: 13.0,
            diff_split: false,
            children: BTreeMap::new(),
        }
    }
}

impl Saved {
    /// A file that can't be read counts as none: nothing in it is worth
    /// refusing to start for.
    #[must_use]
    pub fn read(text: &str) -> Self {
        let mut s: Self = serde_json::from_str(text).unwrap_or_default();
        s.font_size = clamp_font(s.font_size);
        s
    }

    #[must_use]
    pub fn write(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

/// A size that can be read and still leaves room for a terminal.
#[must_use]
pub fn clamp_font(size: f32) -> f32 {
    if size.is_finite() {
        size.clamp(8.0, 32.0)
    } else {
        13.0
    }
}

/// The text fields of the window, by draft id (see
/// [`crate::board_store::Then::draft`]).
pub type Drafts = HashMap<String, String>;

/// A list of everyone a message on `place` can go to: who is on it, asking
/// ones first is not wanted here, the leader is.
#[must_use]
pub fn addressee<'a>(crew: &'a [Agent], picked: Option<&str>) -> Option<&'a Agent> {
    let live: Vec<&Agent> = crew.iter().filter(|a| a.is_live).collect();
    live.iter().copied().find(|a| Some(a.name.as_str()) == picked).or_else(|| live.first().copied())
}

/// What a new agent for a project can run on: the team's own leader first.
#[must_use]
pub fn starters(own: Option<&str>, board: &Board) -> Vec<(Option<String>, String)> {
    let mut all: Vec<(Option<String>, String)> = own.map(|o| (None, o.to_string())).into_iter().collect();
    let usual = board.usual.as_deref();
    let mut on: Vec<&String> = board.harnesses.iter().collect();
    on.sort_by_key(|h| Some(h.as_str()) != usual);
    all.extend(
        on.into_iter()
            .map(|h| (Some(h.clone()), smooth_flow_client::board::harness_title(h).to_string())),
    );
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(name: &str) -> Agent {
        Agent {
            name: name.into(),
            harness: "claude".into(),
            is_live: true,
            has_terminal: true,
            ..Agent::default()
        }
    }

    #[test]
    fn a_picked_tab_stays_while_it_is_read_and_a_task_follows_to_tasks() {
        use PanelTab::{Chat, Docs, Messages, Task, Tasks, Team};
        assert_eq!(choose(Docs, vec![Chat, Team], false), (vec![Chat, Team], Chat));
        assert_eq!(choose(Docs, vec![Chat], true), (vec![Chat, Docs], Docs), "not known to be empty yet");
        assert_eq!(choose(Tasks, vec![Chat, Task], false).1, Task);
        assert_eq!(choose(Task, vec![Chat, Tasks], false).1, Tasks);
        assert_eq!(choose(Task, vec![Chat, Docs], false).1, Chat);
        assert_eq!(
            choose(Chat, vec![Messages, Team], true),
            (vec![Messages, Team], Messages),
            "a project has no conversation"
        );
        assert_eq!(choose(Messages, vec![Chat], false).1, Chat);
        assert_eq!(Docs.title(), "Docs");
    }

    #[test]
    fn tabs_with_nothing_in_them_are_left_out() {
        let story = Story::decode(br##"{"tasks":[{"id":"a","title":"A","is_done":false}],"docs":[{"name":"p.md","content":"# P"}]}"##).expect("story");
        let card = Card { total: 2, ..Card::default() };
        assert_eq!(
            project_tabs(&card, None),
            [PanelTab::Messages, PanelTab::Tasks, PanelTab::Team],
            "the board knows of tasks"
        );
        assert_eq!(
            project_tabs(&card, Some(&story)),
            [PanelTab::Messages, PanelTab::Tasks, PanelTab::Team, PanelTab::Docs]
        );
        let job = Job::default();
        let own = AgentStories {
            own: Some(&story),
            work: None,
            has_work: false,
        };
        assert_eq!(
            agent_tabs(&job, None, own),
            [PanelTab::Chat, PanelTab::Task, PanelTab::Docs],
            "steps it keeps for itself"
        );
        assert!(!own.is_reading());
        let unread = AgentStories {
            own: Some(&story),
            work: None,
            has_work: true,
        };
        assert!(unread.is_reading() && unread.changes().is_none());
        assert_eq!(agent_tabs(&job, Some(&card), unread)[1], PanelTab::Tasks, "a leader has its project's tasks");
    }

    #[test]
    fn tasks_say_who_is_on_them_and_the_urgent_ones_come_first() {
        let task = |id: &str, is_done| Task {
            id: id.into(),
            title: id.into(),
            is_done,
        };
        let card = |id: &str, who: Option<Agent>, waits: &[&str]| Card {
            id: id.into(),
            who,
            waits_for: waits.iter().map(|w| (*w).to_string()).collect(),
            ..Card::default()
        };
        let cards = [
            card("free", None, &[]),
            card("waits", None, &["free"]),
            card(
                "on",
                Some(Agent {
                    summary: "reading".into(),
                    ..agent("Kim")
                }),
                &[],
            ),
            card(
                "asks",
                Some(Agent {
                    needs_you: true,
                    ..agent("Sol")
                }),
                &[],
            ),
            card(
                "gone",
                Some(Agent {
                    is_live: false,
                    ..agent("Old")
                }),
                &[],
            ),
            card("done", Some(agent("Bo")), &[]),
        ];
        let tasks = [
            task("done", true),
            task("free", false),
            task("waits", false),
            task("on", false),
            task("asks", false),
            task("gone", false),
            task("new", false),
        ];
        let rows = task_rows(&tasks, &cards);
        let said: Vec<(&str, &str, bool)> = rows.iter().map(|r| (r.task.id.as_str(), r.note.as_str(), r.can_start)).collect();
        assert_eq!(
            said,
            [
                ("asks", "on Claude Code · waiting for you", false),
                ("on", "on Claude Code · reading", false),
                ("free", "Nobody is on it", true),
                ("waits", "Waits for another task", false),
                ("gone", "Nobody is on it", true),
                ("new", "Nobody is on it", false),
                ("done", "Done", false),
            ]
        );
    }

    #[test]
    fn lines_about_a_project() {
        let mut p = Project {
            card: Card {
                id: "th-1".into(),
                title: "SMOODEV-1: App".into(),
                who: Some(agent("Rust")),
                done: 1,
                total: 3,
                ..Card::default()
            },
            crew: vec![
                agent("Rust"),
                Agent {
                    is_working: true,
                    summary: "tests".into(),
                    ..agent("Kim")
                },
            ],
            ..Project::default()
        };
        assert_eq!(project_line(&p), "SMOODEV-1 · th-1 · 1 of 3 tasks · led by Rust");
        assert_eq!(project_card_line(&p), "Rust on Claude Code · Kim on Claude Code");
        p.crew.clear();
        assert_eq!(project_line(&p), "SMOODEV-1 · th-1 · 1 of 3 tasks · nobody is on it");
        assert_eq!(project_card_line(&p), "Nobody is on it");
        p.card.lane = "done".into();
        assert!(project_line(&p).ends_with("finished"));
    }

    #[test]
    fn the_foot_counts_agents_with_a_terminal() {
        assert_eq!(running(Counts::default(), &[]), "Nothing running");
        let all = [
            Agent {
                needs_you: true,
                is_working: true,
                ..agent("a")
            },
            Agent {
                is_working: true,
                ..agent("b")
            },
            agent("c"),
            Agent {
                has_terminal: false,
                ..agent("d")
            },
            Agent { is_live: false, ..agent("e") },
        ];
        assert_eq!(
            running(
                Counts {
                    done: 2,
                    idle: 1,
                    ..Counts::default()
                },
                &all
            ),
            "1 needs you · 1 working · 2 idle · 2 done"
        );
        assert_eq!((home_title(0).as_str(), home_title(1).as_str()), ("Nothing needs you", "1 question needs you"));
        assert_eq!(home_title(2), "2 questions need you");
    }

    #[test]
    fn start_says_what_it_will_do_and_trust_belongs_to_a_place() {
        let mut f = StartForm::default();
        let plan = |f: &StartForm| f.plan(Some("/home/me/dev"), "/home/me", "Ctrl+Enter");
        assert_eq!(plan(&f), "Say what to work on first.");
        f.said = "Build a recipe scaler that prints".into();
        assert_eq!(plan(&f), "Choose a folder.");
        f.use_folder("/home/me/dev/shop");
        assert_eq!(plan(&f), "Ctrl+Enter starts it in shop.");
        assert!(!f.trust());
        f.set_trust(true);
        assert!(f.start().trust);
        f.use_folder("/home/me/dev/other");
        assert!(!f.trust(), "another folder was not trusted");
        f.set_trust(true);
        f.set_spot(SpotKind::New);
        assert!(f.trust(), "nothing is in a new folder");
        assert_eq!(plan(&f), "Ctrl+Enter makes ~/dev/recipe-scaler-prints and starts it there.");
        f.name = "scaler".into();
        assert_eq!(f.start().spot, Spot::New("scaler".into()));
        f.set_spot(SpotKind::Clone);
        assert!(!f.trust());
        assert_eq!(plan(&f), "Say which repository.");
        f.repository = "me/app.git".into();
        assert_eq!(plan(&f), "Ctrl+Enter clones it into ~/dev/app and starts it there.");
        assert_eq!(clone_folder(&f.repository), "app");
        f.clear();
        assert_eq!((f.said.as_str(), f.dir(), f.spot()), ("", "/home/me/dev/other", SpotKind::Folder));
        assert_eq!(SpotKind::ALL.map(SpotKind::title), ["Folder", "New folder", "Clone repo"]);
    }

    #[test]
    fn seats_drop_what_no_longer_goes_together() {
        let teams: Teams =
            serde_json::from_str(r#"{"models":{"claude":[{"id":"claude-opus-5-6","efforts":["high"]}],"codex":[{"id":"gpt-6","efforts":["low"]}]}}"#)
                .expect("teams");
        let mut t = Team::alone("claude");
        t.add_helper("claude");
        assert!(set_seat(&mut t, 1, |s| s.model = Some("claude-opus-5-6".into()), &teams));
        assert!(set_seat(&mut t, 1, |s| s.effort = Some("high".into()), &teams));
        assert!(set_seat(&mut t, 1, |s| s.on = "codex".into(), &teams));
        assert_eq!((t.helpers[0].model.as_ref(), t.helpers[0].effort.as_ref()), (None, None));
        assert!(!set_seat(&mut t, 0, |_| (), &teams), "nothing changed");
        assert!(!set_seat(&mut t, 9, |_| (), &teams), "no such seat");
        assert_eq!(role_name("Review 2!"), "review-2-");
        assert_eq!(role_name(&"x".repeat(40)).len(), 24);
    }

    #[test]
    fn what_is_kept_survives_a_round_trip_and_a_broken_file() {
        let s = Saved {
            appearance: Appearance::Light,
            font_size: 15.0,
            diff_split: true,
            children: BTreeMap::from([("fs-1".to_string(), "Rust".to_string())]),
            ..Saved::default()
        };
        assert_eq!(Saved::read(&s.write()), s);
        assert_eq!(Saved::read("nonsense"), Saved::default());
        assert_eq!(Saved::read(r#"{"font_size": 900}"#).font_size, 32.0);
        assert_eq!(clamp_font(f32::NAN), 13.0);
    }

    #[test]
    fn a_message_goes_to_the_leader_unless_somebody_is_picked() {
        let crew = [
            Agent {
                is_live: false,
                ..agent("Gone")
            },
            agent("Lead"),
            agent("Kim"),
        ];
        assert_eq!(addressee(&crew, None).map(|a| a.name.as_str()), Some("Lead"));
        assert_eq!(addressee(&crew, Some("Kim")).map(|a| a.name.as_str()), Some("Kim"));
        assert_eq!(addressee(&crew, Some("Gone")).map(|a| a.name.as_str()), Some("Lead"));
        assert!(addressee(&crew[..1], None).is_none());
        let b = Board {
            harnesses: vec!["codex".into(), "claude".into()],
            usual: Some("claude".into()),
            ..Board::default()
        };
        let all = starters(Some("Codex, GPT-6"), &b);
        let names: Vec<&str> = all.iter().map(|s| s.1.as_str()).collect();
        assert_eq!(names, ["Codex, GPT-6", "Claude Code", "Codex"]);
        assert_eq!(all[0].0, None, "the team's own leader");
    }

    #[test]
    fn a_session_says_what_it_does() {
        let at = |reason: &str| Attention {
            reason: reason.into(),
            resume_at: Some("2026-12-25T22:15:00Z".into()),
            since: Some("2026-12-25T20:15:00Z".into()),
            ..Attention::default()
        };
        let now = unix_of("2026-12-25T20:18:00Z").unwrap();
        let label = |s, reason: &str| state_label(s, Some(&at(reason)), now);
        assert_eq!(state_label(SessionState::Idle, None, now), "idle");
        assert_eq!(label(SessionState::Idle, "held"), "held");
        assert_eq!(label(SessionState::NeedsYou, "question"), "question");
        assert_eq!(label(SessionState::NeedsYou, "restorable"), "resume?");
        assert_eq!(label(SessionState::NeedsYou, "permission"), "approve");
        assert_eq!(label(SessionState::Limited, "usage_limit"), "limit · 1h left");
        assert_eq!(state_label(SessionState::Limited, None, now), "limit");
        assert_eq!(state_glyph(SessionState::Idle, Some(&at("held"))), Glyph::Ask);
        assert_eq!(state_glyph(SessionState::Dead, None), Glyph::Dead);
        assert_eq!(waited(Some(&at("question")), now), "waiting 3m");
        assert_eq!(waited(Some(&at("question")), now - 170), "waiting <1m");
        assert_eq!(waited(None, now), "");
    }

    #[test]
    fn a_reference_says_the_pearl_once() {
        let mut s = Session::new("a", "claude", SessionState::Idle);
        assert_eq!(reference(&s), "");
        s.pearl_id = Some("th-1".into());
        assert_eq!(reference(&s), "th-1");
        s.branch = Some("main".into());
        assert_eq!(reference(&s), "th-1 · main");
        s.branch = Some("th-1-fix".into());
        assert_eq!(reference(&s), "th-1-fix");
    }

    #[test]
    fn pictures_become_links_and_code_stays() {
        assert_eq!(without_pictures("see ![a plan](https://x.y/p.png)!"), "see [a plan](https://x.y/p.png)!");
        assert_eq!(without_pictures("![](p.png) ![x][1]"), "[picture](p.png) [x][1]");
        assert_eq!(without_pictures("`vec![1]` ![x](y)"), "`vec![1]` [x](y)");
        assert_eq!(without_pictures("```\nvec![1]\n```\n![x](y)"), "```\nvec![1]\n```\n[x](y)");
    }
}
