//! The board: `th`'s projects and the agents on them, as `GET /api/board`
//! tells it, and what a client lists from it. The rules are the Mac app's
//! (`apps/smoothflow/Sources/Board/Board.swift`).
//!
//! A folder is only a label here: work is one flat list, the newest first,
//! with the agents another agent started below that one.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::title::split_reference;

/// Everything on the board.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Board {
    pub agents: Vec<Agent>,
    pub repos: Vec<Repo>,
    /// What an agent can be started on here.
    #[serde(default)]
    pub harnesses: Vec<String>,
    /// The one that work goes to when nobody picks. An older `th` doesn't say,
    /// and can't make folders or clone either.
    #[serde(default)]
    pub usual: Option<String>,
    /// Where a new folder or a clone goes.
    #[serde(default)]
    pub new_in: Option<String>,
    /// Agents that stopped lately and can be opened again, the last one first.
    #[serde(default)]
    pub closed: Option<Vec<Agent>>,
}

/// One folder `th` knows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Repo {
    pub root: String,
    pub project: String,
    pub cards: Vec<Card>,
    /// When something last happened here, in Unix seconds. An older `th`
    /// doesn't say.
    #[serde(default)]
    pub active_at: Option<i64>,
}

/// A project or a pearl.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Card {
    pub id: String,
    pub kind: String,
    pub lane: String,
    pub title: String,
    #[serde(default)]
    pub who: Option<Agent>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub helpers: Vec<String>,
    #[serde(default)]
    pub waits_for: Vec<String>,
    #[serde(default)]
    pub ago: String,
    #[serde(default)]
    pub active_at: Option<i64>,
    /// Of its tasks.
    #[serde(default)]
    pub done: usize,
    #[serde(default)]
    pub total: usize,
}

impl Card {
    /// "3 of 5 tasks"
    #[must_use]
    pub fn tasks_done(&self) -> String {
        if self.total == 0 {
            "No tasks yet".into()
        } else {
            format!("{} of {}", self.done, counted(self.total, "task"))
        }
    }

    /// Its title without the issue key.
    #[must_use]
    pub fn name(&self) -> &str {
        split_reference(&self.title).1
    }

    /// What to look it up by elsewhere: its issue key, if it has one, and its id.
    #[must_use]
    pub fn references(&self) -> String {
        let key = split_reference(&self.title).0.trim_matches([' ', ':', '·', '-']);
        if key.is_empty() || key == self.id {
            self.id.clone()
        } else {
            format!("{key} · {}", self.id)
        }
    }

    #[must_use]
    pub fn is_done(&self) -> bool {
        self.lane == "done"
    }

    #[must_use]
    pub fn is_project(&self) -> bool {
        self.kind == "project"
    }
}

/// One coding agent `th` knows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "as th spells them")]
pub struct Agent {
    pub name: String,
    pub harness: String,
    pub is_live: bool,
    pub is_working: bool,
    pub needs_you: bool,
    #[serde(default)]
    pub ago: String,
    #[serde(default)]
    pub summary: String,
    /// It runs in a terminal of `th`'s. One that doesn't is watched from its log.
    pub has_terminal: bool,
    #[serde(default)]
    pub question: Option<String>,
    /// The repo it works in, and its harness's own session.
    #[serde(default)]
    pub root: Option<String>,
    #[serde(default)]
    pub session: Option<String>,
    /// The agent that started it, if one did.
    #[serde(default)]
    pub started_by: Option<String>,
    /// When it last said something, in Unix seconds.
    #[serde(default)]
    pub active_at: Option<i64>,
    /// What it answered with last, as its harness spells it.
    #[serde(default)]
    pub model: Option<String>,
}

impl Agent {
    #[must_use]
    pub fn harness_name(&self) -> &str {
        harness_title(&self.harness)
    }

    /// "Claude Code, Opus 5.6"
    #[must_use]
    pub fn runs_on(&self) -> String {
        self.model
            .as_deref()
            .map_or_else(|| self.harness_name().to_string(), |m| format!("{}, {}", self.harness_name(), model_title(m)))
    }

    /// "waiting for you", "working", "quiet for 4m"
    #[must_use]
    pub fn doing(&self) -> String {
        if !self.is_live {
            return if self.ago == "now" {
                "closed just now".into()
            } else {
                format!("closed {} ago", self.ago)
            };
        }
        if self.needs_you {
            "waiting for you".into()
        } else if self.is_working {
            "working".into()
        } else if self.ago == "now" {
            "quiet".into()
        } else {
            format!("quiet for {}", self.ago)
        }
    }
}

/// How people call a harness.
#[must_use]
pub fn harness_title(id: &str) -> &str {
    match id {
        "claude" | "claude-code" => "Claude Code",
        "codex" => "Codex",
        "opencode" => "OpenCode",
        "antigravity" | "agy" => "Antigravity",
        other => other,
    }
}

/// `claude-opus-5-6` is Opus 5.6. `th` has the same in `project_team.rs`.
#[must_use]
pub fn model_title(id: &str) -> String {
    if id.contains('/') {
        return id.to_string();
    }
    let is_number = |w: &str| w.starts_with(char::is_numeric);
    let mut out = String::new();
    let mut was = "";
    for w in id.strip_prefix("claude-").unwrap_or(id).split('-').filter(|w| !w.is_empty()) {
        // A date at the end says which build it is, not which model.
        if w.chars().count() >= 8 && is_number(w) {
            continue;
        }
        if out == "GPT" {
            out.push('-');
        } else if !out.is_empty() {
            out.push(if is_number(was) && is_number(w) { '.' } else { ' ' });
        }
        if w == "gpt" {
            out.push_str("GPT");
        } else {
            let mut chars = w.chars();
            out.extend(chars.next().into_iter().flat_map(char::to_uppercase));
            out.push_str(chars.as_str());
        }
        was = w;
    }
    out
}

/// "1 task", "3 tasks"
#[must_use]
pub fn counted(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// What a page or a tab is about.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Place {
    Project { root: String, id: String },
    Agent(String),
}

/// A project with the agents on it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Project {
    pub root: String,
    /// The repo's name.
    pub repo: String,
    pub card: Card,
    /// Everyone running on it, the leader first.
    pub crew: Vec<Agent>,
}

impl Project {
    #[must_use]
    pub fn place(&self) -> Place {
        Place::Project {
            root: self.root.clone(),
            id: self.card.id.clone(),
        }
    }

    #[must_use]
    pub fn title(&self) -> &str {
        self.card.name()
    }

    #[must_use]
    pub fn lead(&self) -> Option<&str> {
        self.card.who.as_ref().map(|a| a.name.as_str())
    }

    #[must_use]
    pub fn is_working(&self) -> bool {
        self.crew.iter().any(|a| a.is_working)
    }

    #[must_use]
    pub fn needs_you(&self) -> bool {
        self.crew.iter().any(|a| a.needs_you)
    }
}

const DAY: i64 = 86_400;
/// How long ago still counts as lately.
pub const RECENT_DAYS: i64 = 14;
/// How many closed agents stand among the work. The rest are a fold away, or
/// they would bury what is going on.
pub const CLOSED_LISTED: usize = 6;

const fn is_recent(at: i64, now: i64) -> bool {
    at > now - RECENT_DAYS * DAY
}

/// A folder worked in, with who works there and what is going on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folder {
    pub root: String,
    pub name: String,
    /// When something last happened here, in Unix seconds.
    pub active_at: i64,
    /// Projects not finished yet, the most recent first.
    pub goals: Vec<Project>,
    /// Running agents that are on none of the projects.
    pub agents: Vec<Agent>,
    /// Tasks somebody has started, the most recent first.
    pub work: Vec<Card>,
}

impl Folder {
    pub fn everyone(&self) -> impl Iterator<Item = &Agent> {
        self.goals.iter().flat_map(|g| &g.crew).chain(&self.agents)
    }

    #[must_use]
    pub fn needs_you(&self) -> bool {
        self.everyone().any(|a| a.needs_you)
    }

    /// Worked in lately, or somebody is there now.
    #[must_use]
    pub fn is_recent(&self, now: i64) -> bool {
        self.everyone().next().is_some() || is_recent(self.active_at, now)
    }

    /// The projects to show in a list: old ones nobody is on would bury the rest.
    #[must_use]
    pub fn listed_goals(&self, now: i64, opened: Option<&Place>) -> Vec<&Project> {
        self.goals
            .iter()
            .filter(|g| !g.crew.is_empty() || opened == Some(&g.place()) || is_recent(g.card.active_at.unwrap_or(0), now))
            .collect()
    }

    /// Tasks somebody started lately. Older ones were probably just never closed.
    #[must_use]
    pub fn recent_work(&self, now: i64) -> Vec<&Card> {
        self.work
            .iter()
            .filter(|c| is_recent(c.active_at.unwrap_or(0), now) || c.who.as_ref().is_some_and(|a| a.is_live))
            .collect()
    }

    /// "now", "3h ago", "2d ago"
    #[must_use]
    pub fn last_active(&self, now: i64) -> String {
        if self.active_at == 0 {
            return String::new();
        }
        let minutes = ((now - self.active_at) / 60).max(0);
        // It is told to ten minutes.
        match minutes {
            0..20 => "now".into(),
            20..60 => format!("{minutes}m ago"),
            60..1440 => format!("{}h ago", minutes / 60),
            _ => format!("{}d ago", minutes / 1440),
        }
    }
}

/// One line of the list: a project with its team, an agent that works on
/// something of its own with the helpers it started, or a folder worked in
/// lately that has neither.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant, reason = "a short list, made when the board changes")]
pub enum Work {
    Project(Project),
    Agent { who: Agent, folder: Option<String>, helpers: Vec<Agent> },
    Folder(Folder),
}

impl Work {
    /// Stays the same while it is listed.
    #[must_use]
    pub fn id(&self) -> String {
        match self {
            Self::Project(p) => format!("project {} {}", p.root, p.card.id),
            Self::Agent { who, .. } => format!("agent {}", who.name),
            Self::Folder(f) => format!("folder {}", f.root),
        }
    }
}

/// What an agent works on: its own task if it has one, else the project it is on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Job {
    pub who: Agent,
    pub root: Option<String>,
    pub card: Option<Card>,
    pub project: Option<Card>,
}

impl Job {
    /// What a message to it is about.
    #[must_use]
    pub fn about(&self) -> Option<&Card> {
        self.card.as_ref().or(self.project.as_ref())
    }
}

/// Whoever `leads` started, and whoever those started, except the ones in `taken`.
fn started_by(agents: &[Agent], leads: &[Agent], taken: &HashSet<String>) -> Vec<Agent> {
    let mut known: HashSet<&str> = leads.iter().map(|a| a.name.as_str()).collect();
    let mut found = Vec::new();
    let mut is_more = true;
    while is_more {
        is_more = false;
        for a in agents {
            let is_theirs = a.started_by.as_deref().is_some_and(|by| known.contains(by));
            if is_theirs && !taken.contains(&a.name) && known.insert(&a.name) {
                found.push(a.clone());
                is_more = true;
            }
        }
    }
    found
}

/// The first agent in the line of those that started `a`, as far as they are
/// here. `a` itself when nobody here did.
fn top_of<'a>(agents: &[&'a Agent], a: &'a Agent) -> &'a str {
    let mut line = vec![a.name.as_str()];
    loop {
        let last = line[line.len() - 1];
        let by = agents.iter().find(|x| x.name == last).and_then(|x| x.started_by.as_deref());
        let Some(by) = by.filter(|by| agents.iter().any(|x| x.name == *by)) else {
            return last;
        };
        // Names used again could close a circle, and then nobody would be listed.
        if line.contains(&by) {
            return &a.name;
        }
        line.push(by);
    }
}

fn is_shown(a: &Agent, shown: &HashSet<String>) -> bool {
    a.session.as_ref().is_some_and(|s| shown.contains(s))
}

impl Board {
    /// Read the daemon's answer.
    ///
    /// # Errors
    /// When it is not a board.
    pub fn decode(data: &[u8]) -> Result<Self, serde_json::Error> {
        serde_json::from_slice(data)
    }

    /// The most recent first, finished ones last. When `th` doesn't say how
    /// recent, those somebody is on come first.
    #[must_use]
    pub fn projects(&self) -> Vec<Project> {
        let mut all: Vec<Project> = self
            .repos
            .iter()
            .flat_map(|repo| {
                repo.cards.iter().filter(|c| c.is_project() && !c.title.is_empty()).map(|card| Project {
                    root: repo.root.clone(),
                    repo: repo.project.clone(),
                    card: card.clone(),
                    crew: self.crew(repo, card),
                })
            })
            .collect();
        let taken: HashSet<String> = all.iter().flat_map(|p| p.crew.iter().map(|a| a.name.clone())).collect();
        // Helpers are on the project of whoever started them, unless they have one.
        for p in &mut all {
            let more = started_by(&self.agents, &p.crew, &taken);
            p.crew.extend(more);
        }
        all.sort_by_key(|p| (p.card.is_done(), Reverse(p.card.active_at.unwrap_or(0)), p.crew.is_empty()));
        all
    }

    /// Everyone running on a project, the leader first.
    fn crew(&self, repo: &Repo, card: &Card) -> Vec<Agent> {
        let on_tasks = repo.cards.iter().filter(|c| c.project.as_ref() == Some(&card.id)).map(|c| &c.who);
        let mut seen = HashSet::new();
        std::iter::once(&card.who)
            .chain(on_tasks)
            .flatten()
            .chain(self.agents.iter().filter(|a| card.helpers.contains(&a.name)))
            .filter(|a| a.is_live && seen.insert(a.name.as_str()))
            .cloned()
            .collect()
    }

    /// Running agents that are on no project.
    #[must_use]
    pub fn alone(&self) -> Vec<Agent> {
        self.not_on(&self.projects())
    }

    fn not_on(&self, projects: &[Project]) -> Vec<Agent> {
        let taken: HashSet<&str> = projects.iter().flat_map(|p| p.crew.iter().map(|a| a.name.as_str())).collect();
        self.agents.iter().filter(|a| !taken.contains(a.name.as_str())).cloned().collect()
    }

    /// The running agent of that name.
    #[must_use]
    pub fn agent(&self, name: &str) -> Option<&Agent> {
        self.agents.iter().find(|a| a.name == name && a.is_live)
    }

    /// Also one that has closed.
    #[must_use]
    pub fn known(&self, name: &str) -> Option<&Agent> {
        self.agent(name)
            .or_else(|| self.closed.as_deref().unwrap_or_default().iter().find(|a| a.name == name))
    }

    /// Where an agent is shown: with its project, else on its own.
    #[must_use]
    pub fn home_of(&self, name: &str) -> Place {
        self.projects()
            .iter()
            .find(|p| p.crew.iter().any(|a| a.name == name))
            .map_or_else(|| Place::Agent(name.to_string()), Project::place)
    }

    /// What is worked on lately, the newest first, whichever folder it is in.
    /// A folder is a label on it, never an order. `shown` are harness sessions
    /// that have a row of their own already; `now` is in Unix seconds.
    #[must_use]
    pub fn work(&self, shown: &HashSet<String>, opened: Option<&Place>, now: i64) -> Vec<Work> {
        let mut all: Vec<(i64, Work)> = Vec::new();
        let mut single: Vec<(i64, Agent, Option<String>)> = Vec::new();
        let mut stopped = self.closed_agents(shown);
        stopped.truncate(CLOSED_LISTED);
        for f in self.folders(shown, false) {
            let goals = f.listed_goals(now, opened);
            let is_listed = !goals.is_empty() || !f.agents.is_empty() || stopped.iter().any(|a| a.root.as_ref() == Some(&f.root));
            all.extend(goals.into_iter().map(|g| (g.card.active_at.unwrap_or(0), Work::Project(g.clone()))));
            single.extend(f.agents.iter().map(|a| (a.active_at.unwrap_or(f.active_at), a.clone(), Some(f.name.clone()))));
            if !is_listed && f.is_recent(now) {
                all.push((f.active_at, Work::Folder(f)));
            }
        }
        single.extend(self.homeless(shown).into_iter().map(|a| (a.active_at.unwrap_or(0), a, None)));
        single.extend(stopped.into_iter().map(|a| {
            let folder = self.repos.iter().find(|r| Some(&r.root) == a.root.as_ref()).map(|r| r.project.clone());
            (a.active_at.unwrap_or(0), a, folder)
        }));
        // A helper is a line below the agent that started it, and moves it up when it speaks.
        let everyone: Vec<&Agent> = single.iter().map(|s| &s.1).collect();
        let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, a) in everyone.iter().enumerate() {
            groups.entry(top_of(&everyone, a)).or_default().push(i);
        }
        for (_, who, folder) in &single {
            let Some(group) = groups.get(who.name.as_str()) else { continue };
            let at = group.iter().map(|i| single[*i].0).max().unwrap_or(0);
            let helpers = group.iter().map(|i| &single[*i].1).filter(|a| a.name != who.name).cloned().collect();
            all.push((
                at,
                Work::Agent {
                    who: who.clone(),
                    folder: folder.clone(),
                    helpers,
                },
            ));
        }
        all.sort_by_key(|(at, _)| Reverse(*at));
        all.into_iter().map(|(_, w)| w).collect()
    }

    /// Agents that can be opened again and have no row of their own already.
    #[must_use]
    pub fn closed_agents(&self, shown: &HashSet<String>) -> Vec<Agent> {
        let closed = self.closed.as_deref().unwrap_or_default().iter();
        closed
            .filter(|a| !is_shown(a, shown) && !self.agents.iter().any(|x| x.name == a.name))
            .cloned()
            .collect()
    }

    /// Closed agents that [`Self::work`] leaves out.
    #[must_use]
    pub fn earlier_agents(&self, shown: &HashSet<String>) -> Vec<Agent> {
        self.closed_agents(shown).into_iter().skip(CLOSED_LISTED).collect()
    }

    /// Every repo where something happened, the most recent first. `with_unused`
    /// also gives the repos nothing has happened in yet, last.
    #[must_use]
    pub fn folders(&self, shown: &HashSet<String>, with_unused: bool) -> Vec<Folder> {
        let projects = self.projects();
        let alone = self.not_on(&projects);
        let mut loose: HashMap<String, Vec<Agent>> = HashMap::new();
        for a in alone.into_iter().filter(|a| !is_shown(a, shown)) {
            if let Some(root) = self.root_of(&a) {
                loose.entry(root).or_default().push(a);
            }
        }
        let mut all: Vec<Folder> = self
            .repos
            .iter()
            .map(|repo| {
                let is_work = |c: &&Card| c.kind == "pearl" && matches!(c.lane.as_str(), "needs-you" | "working" | "left-unfinished");
                let mut work: Vec<Card> = repo.cards.iter().filter(is_work).cloned().collect();
                work.sort_by_key(|c| Reverse(c.active_at.unwrap_or(0)));
                Folder {
                    root: repo.root.clone(),
                    name: repo.project.clone(),
                    active_at: repo.active_at.or_else(|| repo.cards.iter().filter_map(|c| c.active_at).max()).unwrap_or(0),
                    goals: projects.iter().filter(|p| p.root == repo.root && !p.card.is_done()).cloned().collect(),
                    agents: loose.remove(&repo.root).unwrap_or_default(),
                    work,
                }
            })
            .collect();
        // A temporary folder is somebody's experiment, unless an agent is in it.
        let is_temporary = |root: &str| root.starts_with("/private/tmp/") || root.starts_with("/tmp/");
        all.retain(|f| f.everyone().next().is_some() || ((with_unused || f.active_at > 0) && !is_temporary(&f.root)));
        all.sort_by_key(|f| Reverse(f.active_at));
        all
    }

    /// Running agents in no repo of the board, such as one started in the home folder.
    #[must_use]
    pub fn homeless(&self, shown: &HashSet<String>) -> Vec<Agent> {
        let mut all = self.alone();
        all.retain(|a| self.root_of(a).is_none() && !is_shown(a, shown));
        all
    }

    /// The repo an agent works in. An older `th` tells it only by its task.
    #[must_use]
    pub fn root_of(&self, a: &Agent) -> Option<String> {
        a.root
            .clone()
            .or_else(|| self.job_of(a).root)
            .filter(|root| self.repos.iter().any(|r| r.root == *root))
    }

    /// What `who` works on.
    #[must_use]
    pub fn job_of(&self, who: &Agent) -> Job {
        let mut helps = None;
        for repo in &self.repos {
            let mine: Vec<&Card> = repo.cards.iter().filter(|c| c.who.as_ref().is_some_and(|a| a.name == who.name)).collect();
            if let Some(card) = mine.iter().find(|c| !c.is_project()).or_else(|| mine.first()) {
                let project = if card.is_project() {
                    Some(*card)
                } else {
                    repo.cards.iter().find(|c| Some(&c.id) == card.project.as_ref())
                };
                return Job {
                    who: who.clone(),
                    root: Some(repo.root.clone()),
                    card: Some((*card).clone()),
                    project: project.cloned(),
                };
            }
            // Started by a project's leader, with no task right now.
            if helps.is_none() {
                helps = repo.cards.iter().find(|c| c.is_project() && c.helpers.contains(&who.name)).map(|p| Job {
                    who: who.clone(),
                    root: Some(repo.root.clone()),
                    card: None,
                    project: Some(p.clone()),
                });
            }
        }
        helps.unwrap_or_else(|| Job {
            who: who.clone(),
            ..Job::default()
        })
    }

    /// Everybody who waits for the person.
    #[must_use]
    pub fn asks(&self) -> Vec<Job> {
        self.agents.iter().filter(|a| a.needs_you).map(|a| self.job_of(a)).collect()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;

    fn agent(name: &str) -> Agent {
        Agent {
            name: name.into(),
            harness: "claude".into(),
            is_live: true,
            is_working: true,
            ago: "1m".into(),
            has_terminal: true,
            ..Agent::default()
        }
    }

    fn card(id: &str, kind: &str, lane: &str, who: Option<Agent>) -> Card {
        Card {
            id: id.into(),
            kind: kind.into(),
            lane: lane.into(),
            title: id.into(),
            who,
            ..Card::default()
        }
    }

    fn goal(id: &str, at: i64, who: Option<Agent>) -> Card {
        Card {
            active_at: Some(at),
            ..card(id, "project", "projects", who)
        }
    }

    fn repo(name: &str, cards: Vec<Card>, active_at: Option<i64>) -> Repo {
        Repo {
            root: format!("/{name}"),
            project: name.into(),
            cards,
            active_at,
        }
    }

    fn names(agents: &[Agent]) -> Vec<&str> {
        agents.iter().map(|a| a.name.as_str()).collect()
    }

    fn ids(work: &[Work]) -> Vec<String> {
        work.iter().map(Work::id).collect()
    }

    fn none() -> HashSet<String> {
        HashSet::new()
    }

    const NOW: i64 = 100 * DAY;

    #[test]
    fn decodes_what_the_page_gets() {
        let json = r#"{"me":"me","harnesses":["claude"],"agents":[{"name":"ada","harness":"codex","is_live":true,"is_working":false,"needs_you":true,"question":"Which?","ago":"4m","summary":"","has_terminal":true}],
         "repos":[{"root":"/r","project":"r","more":{"done":3},"cards":[{"id":"th-1","kind":"project","lane":"projects","title":"SMOODEV-1: Login","who":null,"project":null,"helpers":["ada"],"waits_for":[],"ago":"1m","done":0,"total":2}]}]}"#;
        let b = Board::decode(json.as_bytes()).expect("board");
        assert_eq!(b.agents[0].runs_on(), "Codex", "an older th doesn't say the model");
        assert_eq!(b.agents[0].doing(), "waiting for you");
        let p = &b.projects()[0];
        assert_eq!((p.title(), p.card.references().as_str()), ("Login", "SMOODEV-1 · th-1"));
        assert_eq!(p.card.tasks_done(), "0 of 2 tasks");
        assert_eq!(names(&p.crew), ["ada"], "a helper without a task is on the project");
        assert!(p.needs_you() && !p.is_working());
        assert!(b.closed.is_none() && Board::decode(b"[]").is_err());
        let newer = json.replace(r#""harness":"codex""#, r#""harness":"codex","model":"gpt-6.3-astra""#);
        assert_eq!(Board::decode(newer.as_bytes()).expect("board").agents[0].runs_on(), "Codex, GPT-6.3 Astra");
    }

    #[test]
    fn a_model_is_called_what_people_call_it() {
        for (id, title) in [
            ("claude-opus-5-6", "Opus 5.6"),
            ("claude-haiku-4-5-20251001", "Haiku 4.5"),
            ("gpt-6.3-astra", "GPT-6.3 Astra"),
            ("gpt-5", "GPT-5"),
            ("anthropic/claude-x", "anthropic/claude-x"),
            ("", ""),
        ] {
            assert_eq!(model_title(id), title, "{id}");
        }
    }

    #[test]
    fn what_an_agent_is_doing() {
        let quiet = Agent {
            is_working: false,
            ..agent("a")
        };
        assert_eq!((agent("a").doing().as_str(), quiet.doing().as_str()), ("working", "quiet for 1m"));
        let just_quiet = Agent { ago: "now".into(), ..quiet };
        assert_eq!(just_quiet.doing(), "quiet", "not \"quiet for now\"");
        let closed = |ago: &str| Agent {
            is_live: false,
            ago: ago.into(),
            ..agent("a")
        };
        assert_eq!(
            (closed("now").doing().as_str(), closed("2h").doing().as_str()),
            ("closed just now", "closed 2h ago")
        );
    }

    #[test]
    fn projects_with_agents_come_first_and_finished_ones_last() {
        let (ada, bob) = (agent("ada"), agent("bob"));
        let task = |id: &str, who: Agent| Card {
            project: Some("login".into()),
            ..card(id, "pearl", "working", Some(who))
        };
        let old = Agent {
            is_live: false,
            ..agent("old")
        };
        let b = Board {
            agents: vec![ada.clone(), bob.clone(), agent("ivy")],
            repos: vec![
                repo(
                    "a",
                    vec![card("done", "project", "done", Some(ada.clone())), card("still", "project", "working", None)],
                    None,
                ),
                repo("b", vec![card("login", "project", "working", Some(ada)), task("t", bob), task("u", old)], None),
            ],
            ..Board::default()
        };
        let p = b.projects();
        assert_eq!(p.iter().map(|p| p.card.id.as_str()).collect::<Vec<_>>(), ["login", "still", "done"]);
        assert_eq!(names(&p[0].crew), ["ada", "bob"], "the leader first, nobody who has stopped");
        assert_eq!(names(&b.alone()), ["ivy"]);
        assert_eq!(b.home_of("bob"), p[0].place());
        assert_eq!(b.home_of("ivy"), Place::Agent("ivy".into()));
    }

    #[test]
    fn the_most_recent_project_comes_first_whichever_repo_it_is_in() {
        let done = Card {
            lane: "done".into(),
            ..goal("done", 99, None)
        };
        let b = Board {
            agents: vec![agent("ada")],
            repos: vec![
                repo("a", vec![goal("old", 10, Some(agent("ada"))), goal("new", 30, None), done], None),
                repo("b", vec![goal("mid", 20, None)], None),
            ],
            ..Board::default()
        };
        assert_eq!(
            b.projects().iter().map(|p| p.card.id.as_str()).collect::<Vec<_>>(),
            ["new", "mid", "old", "done"]
        );
    }

    #[test]
    fn a_folder_is_as_recent_as_what_happened_in_it() {
        let within = |name: &str, root: &str| Agent {
            root: Some(root.into()),
            ..agent(name)
        };
        let twice = Agent {
            session: Some("s1".into()),
            ..within("twice", "/new")
        };
        let ada = within("ada", "/busy");
        let pearl = |id: &str, day: i64, lane: &str| Card {
            active_at: Some(day * DAY),
            ..card(id, "pearl", lane, None)
        };
        let done = Card {
            lane: "done".into(),
            ..goal("done", 99 * DAY, None)
        };
        let b = Board {
            agents: vec![ada.clone(), within("ivy", "/new"), twice, agent("home")],
            repos: vec![
                repo("old", (1..=6).map(|i| goal(&format!("o{i}"), 40 * DAY, None)).collect(), Some(40 * DAY)),
                repo(
                    "busy",
                    vec![goal("goal", 10 * DAY, Some(ada)), goal("stale", 9 * DAY, None), done],
                    Some(98 * DAY),
                ),
                repo("new", vec![pearl("t", 99, "working"), pearl("left", 3, "left-unfinished")], Some(99 * DAY)),
                Repo {
                    root: "/private/tmp/x".into(),
                    ..repo("x", vec![], Some(99 * DAY))
                },
                repo("never", vec![], Some(0)),
            ],
            ..Board::default()
        };
        let all = b.folders(&HashSet::from(["s1".to_string()]), false);
        let list = |all: &[Folder]| all.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        assert_eq!(list(&all), ["new", "busy", "old"], "the most recent first, without experiments and empty ones");
        assert_eq!(list(&b.folders(&none(), true)).last().map(String::as_str), Some("never"));
        assert_eq!(all.iter().map(|f| f.is_recent(NOW)).collect::<Vec<_>>(), [true, true, false]);
        assert_eq!(names(&all[0].agents), ["ivy"], "a session with a row of its own is not listed twice");
        assert_eq!(all[0].recent_work(NOW).iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["t"]);
        let goals = |opened: Option<&Place>| all[1].listed_goals(NOW, opened).iter().map(|g| g.card.id.clone()).collect::<Vec<_>>();
        assert_eq!(goals(None), ["goal"], "an old goal somebody is on stays, a stale one doesn't");
        let stale = Place::Project {
            root: "/busy".into(),
            id: "stale".into(),
        };
        assert_eq!(goals(Some(&stale)), ["goal", "stale"]);
        assert!(all[1].agents.is_empty(), "ada is on the goal");
        assert_eq!(names(&b.homeless(&none())), ["home"]);
        assert_eq!(all.iter().map(|f| f.last_active(NOW)).collect::<Vec<_>>(), ["1d ago", "2d ago", "60d ago"]);
        let ago = |s: i64| Folder {
            active_at: NOW - s,
            ..Folder::default()
        };
        assert_eq!([60, 1500, 7200].map(|s| ago(s).last_active(NOW)), ["now", "25m ago", "2h ago"]);
        assert_eq!(Folder::default().last_active(NOW), "");
    }

    #[test]
    fn the_newest_work_comes_first_whichever_folder_it_is_in() {
        let hours = |h: i64| NOW - h * 3600;
        let gift = Agent {
            root: Some("/rager".into()),
            active_at: Some(hours(3)),
            ..agent("gift")
        };
        let home = Agent {
            active_at: Some(hours(5)),
            ..agent("home")
        };
        let goals = vec![goal("new", hours(1), None), goal("mid", hours(4), None), goal("ages", hours(2000), None)];
        let b = Board {
            agents: vec![gift, home],
            repos: vec![
                repo("smooth", goals, Some(hours(0))),
                repo("rager", vec![], Some(hours(3))),
                repo("docs", vec![], Some(hours(48))),
                repo("quiet", vec![], Some(hours(2000))),
            ],
            ..Board::default()
        };
        assert_eq!(
            ids(&b.work(&none(), None, NOW)),
            ["project /smooth new", "agent gift", "project /smooth mid", "agent home", "folder /docs"]
        );
    }

    #[test]
    fn helpers_stand_below_the_agent_that_started_them() {
        let made = |name: &str, by: Option<&str>, at: i64| Agent {
            started_by: by.map(Into::into),
            active_at: Some(at),
            ..agent(name)
        };
        let list = |agents: Vec<Agent>| -> Vec<String> {
            let b = Board { agents, ..Board::default() };
            b.work(&none(), None, NOW)
                .iter()
                .map(|w| match w {
                    Work::Agent { who, helpers, .. } => std::iter::once(who).chain(helpers).map(|a| a.name.as_str()).collect::<Vec<_>>().join(" "),
                    _ => "?".into(),
                })
                .collect()
        };
        let app = vec![
            made("app", None, 1),
            made("ux", Some("app"), 9),
            made("art", Some("ux"), 0),
            made("else", None, 5),
        ];
        assert_eq!(list(app), ["app ux art", "else"], "and lift it up");
        assert_eq!(list(vec![made("ux", Some("gone"), 0)]), ["ux"]);
        assert_eq!(
            list(vec![made("a", Some("b"), 2), made("b", Some("a"), 1)]),
            ["a", "b"],
            "nobody is lost in a circle"
        );
    }

    #[test]
    fn helpers_of_a_projects_agents_are_on_the_project() {
        let by = |name: &str, by: &str| Agent {
            started_by: Some(by.into()),
            ..agent(name)
        };
        let b = Board {
            agents: vec![agent("ada"), by("bob", "ada"), by("art", "eve"), by("eve", "ada")],
            repos: vec![repo("r", vec![goal("goal", 1, Some(agent("ada"))), goal("other", 1, Some(agent("bob")))], None)],
            ..Board::default()
        };
        let p = b.projects();
        assert_eq!(names(&p[0].crew), ["ada", "eve", "art"]);
        assert_eq!(names(&p[1].crew), ["bob"], "bob has a project already");
        assert!(b.alone().is_empty());
        assert_eq!(b.home_of("art"), p[0].place());
    }

    #[test]
    fn closed_agents_stand_among_the_work_and_the_rest_are_a_fold_away() {
        let closed = |name: &str, hours: i64, root: Option<&str>| Agent {
            is_live: false,
            is_working: false,
            has_terminal: false,
            ago: format!("{hours}h"),
            root: root.map(Into::into),
            active_at: Some(NOW - hours * 3600),
            ..agent(name)
        };
        let ada = Agent {
            root: Some("/r".into()),
            active_at: Some(NOW - 2 * 3600),
            ..agent("ada")
        };
        let mut b = Board {
            agents: vec![ada],
            repos: vec![repo("r", vec![], Some(NOW)), repo("only", vec![], Some(NOW))],
            ..Board::default()
        };
        assert_eq!(ids(&b.work(&none(), None, NOW)), ["folder /only", "agent ada"], "an older th tells of none");
        let row = Agent {
            session: Some("s1".into()),
            ..closed("row", 1, Some("/r"))
        };
        b.closed = Some(vec![
            closed("max", 1, Some("/r")),
            closed("ada", 1, Some("/r")),
            row,
            closed("sam", 3, Some("/only")),
            closed("home", 4, None),
        ]);
        let shown = HashSet::from(["s1".to_string()]);
        let work = b.work(&shown, None, NOW);
        assert_eq!(ids(&work), ["agent max", "agent ada", "agent sam", "agent home"], "by time, not twice");
        assert!(matches!(&work[0], Work::Agent { folder: Some(f), .. } if f == "r"));
        assert_eq!(b.known("max").map(Agent::doing).as_deref(), Some("closed 1h ago"));
        assert!(b.agent("max").is_none(), "it does not run");
        assert_eq!(b.known("ada").map(|a| a.is_live), Some(true), "a running one comes first");

        b.closed = Some((1..=9).map(|i| closed(&format!("c{i}"), i, Some("/r"))).collect());
        assert_eq!(
            ids(&b.work(&none(), None, NOW)).iter().filter(|i| i.starts_with("agent c")).count(),
            CLOSED_LISTED
        );
        assert_eq!(names(&b.earlier_agents(&none())), ["c7", "c8", "c9"]);
    }

    #[test]
    fn an_older_th_tells_a_folder_by_its_cards() {
        let t = Card {
            active_at: Some(50),
            ..card("t", "pearl", "working", Some(agent("ada")))
        };
        let b = Board {
            agents: vec![agent("ada"), agent("ivy")],
            repos: vec![repo("r", vec![t], None)],
            ..Board::default()
        };
        let f = b.folders(&none(), false);
        assert_eq!((f[0].active_at, names(&f[0].agents)), (50, vec!["ada"]));
        assert_eq!(names(&b.homeless(&none())), ["ivy"]);
    }

    #[test]
    fn a_job_is_the_agents_own_task_before_its_project() {
        let asks = |name: &str| Agent {
            needs_you: true,
            ..agent(name)
        };
        let task = Card {
            project: Some("goal".into()),
            ..card("t", "pearl", "working", Some(asks("bob")))
        };
        let g = Card {
            helpers: vec!["eve".into()],
            ..goal("goal", 1, Some(asks("ada")))
        };
        let b = Board {
            agents: vec![asks("ada"), asks("bob"), asks("eve"), agent("ivy")],
            repos: vec![repo("r", vec![g, task], None)],
            ..Board::default()
        };
        let about: Vec<Option<String>> = b.asks().iter().map(|j| j.about().map(|c| c.id.clone())).collect();
        assert_eq!(about, [Some("goal".into()), Some("t".into()), Some("goal".into())]);
        assert_eq!(b.asks()[1].project.as_ref().map(|c| c.id.as_str()), Some("goal"));
        assert!(b.job_of(&agent("ivy")).root.is_none());
    }
}
