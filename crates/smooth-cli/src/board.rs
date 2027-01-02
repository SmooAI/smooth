//! `th board`: the pearls of this repo, who is on each, and a way to talk to them.
//!
//! This file works out what is true; [`crate::board_screen`] draws it. The two are
//! apart so that `th board --json` can feed any other front end the same board.
//!
//! A pearl marked in progress is only shown as being worked on when a live agent
//! is on it. Agents stop without closing their pearls, so the mark alone means
//! little: those go under "Left unfinished".

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context as _, Result};
use chrono::{DateTime, Duration, Local, Utc};
use clap::Args;
use serde::Serialize;
use smooth_flow_client::title::split_reference;
use smooth_pearls::team_store::one_line;
use smooth_pearls::{AgentStatus, MailAgent, MailStore, Pearl, PearlQuery, PearlStatus, PearlStore, PearlType};

use crate::agent_talk::{self, Part};
use crate::board_screen::Job;
use crate::folder_page::Here;
use crate::mail_backend::Mail;
use crate::mail_roster::{Dirs, Entry, Line as Message, Roster};
use crate::pearls_handoff::{is_checkpoint_comment, merged_handoff, parse_checkpoints};
use crate::project_team::{self, Lineup, Models, Seat, Template};

const DONE_WINDOW_HOURS: i64 = 24;
/// A finished project stays longer: that is where its result is read.
const PROJECT_DONE_WINDOW_DAYS: i64 = 7;
/// In-progress pearls whose checkpoints are read for a session id, newest first.
const CHECKPOINTS_READ: usize = 40;

#[derive(Args, Debug, Default)]
pub struct BoardArgs {
    /// Print the board once, for scripts and other front ends
    #[arg(long)]
    json: bool,
    /// What the web app asks for. Always prints JSON.
    #[command(subcommand)]
    api: Option<Api>,
}

/// The board for other front ends. `Show`, `Send`, `Start` and `Create` are about
/// the repo they run in.
#[derive(clap::Subcommand, Debug)]
enum Api {
    /// Every repo that has pearls
    #[command(hide = true)]
    All,
    #[command(hide = true)]
    Show { id: String },
    #[command(hide = true)]
    Send {
        to: String,
        body: String,
        /// The card it is about
        #[arg(long)]
        about: Option<String>,
    },
    /// Put a new agent on a card
    #[command(hide = true)]
    Start {
        id: String,
        said: String,
        /// Defaults to the project's own leader, else Claude Code
        #[arg(long)]
        on: Option<String>,
    },
    /// Start something new: an agent on it, or a project with a team
    #[command(hide = true)]
    Begin(crate::begin::BeginArgs),
    /// Create a project
    #[command(hide = true)]
    Create {
        title: String,
        /// What it should achieve
        #[arg(long, default_value = "")]
        about: String,
        /// Who works on it, as JSON
        #[arg(long)]
        team: Option<String>,
    },
    /// Give a project or task another name
    #[command(hide = true)]
    Rename { id: String, name: String },
    /// Choose who works on a project
    #[command(hide = true)]
    Team { id: String, team: String },
    /// Keep a team as a template, or delete one
    #[command(hide = true)]
    Template { name: String, team: Option<String> },
    /// Models of the installed harnesses, and team templates
    #[command(hide = true)]
    Teams,
    /// What the page of this folder says
    #[command(hide = true)]
    Folder,
    /// One file of that page
    #[command(hide = true)]
    File { path: String },
    /// Open a closed agent again, in the background
    #[command(hide = true)]
    Resume { agent: String },
    /// A page of an agent's conversation, or one step of it
    #[command(hide = true)]
    Talk {
        agent: String,
        #[arg(long, conflicts_with = "after")]
        before: Option<u64>,
        #[arg(long)]
        after: Option<u64>,
        #[arg(long)]
        step: Option<String>,
    },
    /// Write to an agent as if in its terminal
    #[command(hide = true)]
    Say { agent: String, text: String },
    /// Stop what an agent does now
    #[command(hide = true)]
    Stop { agent: String },
    /// Choose from the list that an agent's terminal shows
    #[command(hide = true)]
    Answer { agent: String, question: String, option: usize },
    /// Become the terminal of a background agent
    #[command(hide = true)]
    Terminal { agent: String },
}

/// The boards of all repos, for a front end that shows more than one.
#[derive(Serialize)]
struct Overview {
    me: String,
    /// Harnesses a new agent can run on.
    harnesses: Vec<&'static str>,
    /// The one that work goes to when nobody picks.
    usual: String,
    /// Where a new folder or a clone goes.
    new_in: String,
    /// Every running agent, also those on no card.
    agents: Vec<Placed>,
    /// Agents that have stopped lately and can be opened again, the last one first.
    closed: Vec<Placed>,
    repos: Vec<RepoBoard>,
}

/// How long a closed agent stays on offer, and how many of them.
const CLOSED_SECS: i64 = 14 * 86_400;
const CLOSED_SENT: usize = 30;

/// An agent and where it works.
#[derive(Serialize)]
struct Placed {
    #[serde(flatten)]
    who: Who,
    /// The repo it works in, as in [`RepoBoard::root`]. None outside of one.
    root: Option<String>,
    /// Its harness's own session, by which a front end knows that a session it
    /// shows already is this agent.
    session: Option<String>,
    /// The agent that started it. None: the person did.
    started_by: Option<String>,
    /// When it last said something, in Unix seconds, to ten minutes.
    active_at: i64,
}

#[derive(Serialize)]
struct RepoBoard {
    root: String,
    /// When something last happened here, in Unix seconds: an agent spoke, running
    /// or not, or a pearl changed. 0 = never. Front ends list the recent repos.
    active_at: i64,
    #[serde(flatten)]
    board: Board,
    /// Cards left out of the long lanes, by lane.
    more: HashMap<Lane, usize>,
}

/// Cards of a lane sent in an overview. A repo can have thousands of pearls.
const LANE_SENT: usize = 40;

/// Keep the first cards of the lanes that grow without end.
fn shorten(board: &mut Board) -> HashMap<Lane, usize> {
    let mut seen: HashMap<Lane, usize> = HashMap::new();
    let mut more = HashMap::new();
    board.cards.retain(|c| {
        let n = seen.entry(c.lane).or_default();
        *n += 1;
        let keep = *n <= LANE_SENT || c.kind == Kind::Project || matches!(c.lane, Lane::NeedsYou | Lane::Teams | Lane::Working);
        if !keep {
            *more.entry(c.lane).or_default() += 1;
        }
        keep
    });
    more
}

/// A card's story, with what was said between the person and the agent on it.
#[derive(Serialize)]
struct Story {
    #[serde(flatten)]
    detail: Detail,
    /// Oldest first, from everyone on this card and its tasks.
    messages: Vec<Message>,
    changes: Vec<Change>,
    /// For a project.
    team: Option<Lineup>,
    /// The agents started for its helpers, by role.
    seats: HashMap<String, String>,
}

/// What a front end offers when someone chooses a team.
#[derive(Serialize)]
struct Teams {
    models: Models,
    templates: Vec<Offer>,
}

#[derive(Serialize)]
struct Offer {
    #[serde(flatten)]
    template: Template,
    /// Why it can't be used on this computer.
    missing: Vec<String>,
}

/// What a worktree on this card changed since it left the main branch.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Change {
    branch: String,
    files: Vec<File>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct File {
    path: String,
    added: usize,
    removed: usize,
}

pub fn git(dir: &std::path::Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The worktrees on `ids`: an agent on them works there, or the branch or folder
/// names one of them.
fn changes(root: &std::path::Path, ids: &[&str], places: &HashSet<&str>) -> Vec<Change> {
    let Some(list) = git(root, &["worktree", "list", "--porcelain"]) else {
        return vec![];
    };
    let mut trees = list.split("\n\n").filter_map(|block| {
        let field = |key: &str| block.lines().find_map(|l| l.strip_prefix(key)).map(str::trim);
        Some((field("worktree ")?, field("branch refs/heads/")?))
    });
    // The first is the main checkout, which belongs to no card.
    let main = trees.next().map_or("main", |(_, branch)| branch);
    trees
        .filter(|(path, branch)| places.contains(path) || ids.iter().any(|id| mentions(path, id) || mentions(branch, id)))
        .filter_map(|(path, branch)| {
            let path = std::path::Path::new(path);
            let base = git(path, &["merge-base", "HEAD", main])?;
            let files: Vec<File> = numstat(&git(path, &["diff", "--numstat", base.trim()])?);
            (!files.is_empty()).then(|| Change {
                branch: branch.to_string(),
                files,
            })
        })
        .collect()
}

/// `git diff --numstat`. A binary file counts as no lines.
fn numstat(out: &str) -> Vec<File> {
    out.lines()
        .filter_map(|l| {
            let mut parts = l.splitn(3, '\t');
            let (added, removed) = (parts.next()?, parts.next()?);
            Some(File {
                added: added.parse().unwrap_or(0),
                removed: removed.parse().unwrap_or(0),
                path: parts.next()?.to_string(),
            })
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lane {
    /// An agent here has stopped until the person answers.
    NeedsYou,
    Projects,
    Teams,
    Working,
    LeftUnfinished,
    Ready,
    Blocked,
    Done,
}

impl Lane {
    pub const ALL: [Self; 8] = [
        Self::NeedsYou,
        Self::Projects,
        Self::Teams,
        Self::Working,
        Self::LeftUnfinished,
        Self::Ready,
        Self::Blocked,
        Self::Done,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::NeedsYou => "Needs you",
            Self::Projects => "Projects",
            Self::Teams => "Teams",
            Self::Working => "In progress",
            Self::LeftUnfinished => "Left unfinished",
            Self::Ready => "Ready to start",
            Self::Blocked => "Blocked",
            Self::Done => "Done today",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// An epic pearl, with its tasks, documents and notes.
    Project,
    Team,
    Pearl,
    /// Work a team leader handed out without a pearl.
    Task,
}

/// The agent on a card.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Who {
    pub name: String,
    pub harness: String,
    /// The model it answers with, once it has.
    pub model: Option<String>,
    pub is_live: bool,
    pub is_working: bool,
    /// It has stopped to ask the person something.
    pub needs_you: bool,
    /// What it asked, when it said so (`th agent status waiting "…"`).
    pub question: Option<String>,
    pub ago: String,
    pub summary: String,
    /// It runs in the background, so its terminal can be shown anywhere.
    pub has_terminal: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Card {
    pub id: String,
    pub kind: Kind,
    pub lane: Lane,
    pub title: String,
    pub priority: Option<u8>,
    pub who: Option<Who>,
    /// The project and team this belongs to, and who leads.
    pub project: Option<String>,
    pub team: Option<String>,
    pub leader: Option<String>,
    /// The harness a project's own leader runs on, if one was chosen.
    pub led_on: Option<String>,
    /// The agents its leader has started, with or without a task right now.
    pub helpers: Vec<String>,
    pub waits_for: Vec<String>,
    /// Time since it changed.
    pub ago: String,
    /// When something last happened here, in Unix seconds. For a project that
    /// includes its tasks and the agents on it, so front ends can put the most
    /// recent one first across repos.
    pub active_at: i64,
    /// Tasks finished and in all, for a project or a team.
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Board {
    pub project: String,
    pub cards: Vec<Card>,
}

/// What the open card shows below its title.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Detail {
    pub id: String,
    pub about: String,
    /// Oldest first.
    pub log: Vec<Noted>,
    /// For a project: its pearls, open ones first.
    pub tasks: Vec<Task>,
    pub docs: Vec<Doc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Noted {
    pub time: DateTime<Utc>,
    pub at: String,
    pub text: String,
}

impl Noted {
    fn new(time: DateTime<Utc>, now: DateTime<Utc>, text: String) -> Self {
        Self {
            time,
            at: when(time, now),
            text,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub is_done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Doc {
    pub name: String,
    /// Who wrote this version, and when.
    pub by: String,
    pub content: String,
}

pub fn ago(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let m = (now - at).num_minutes().max(0);
    match m {
        0 => "now".into(),
        1..=59 => format!("{m}m"),
        60..=1439 => format!("{}h", m / 60),
        _ => format!("{}d", m / 1440),
    }
}

/// When, for a log line: a time today, else a date.
fn when(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let (at, now) = (at.with_timezone(&Local), now.with_timezone(&Local));
    let format = if at.date_naive() == now.date_naive() { "%-I:%M %p" } else { "%b %-d" };
    at.format(format).to_string()
}

/// Agents that wait for the person, and what they asked if they said.
type Asking = HashMap<String, Option<String>>;

fn asked(agents: &[MailAgent], live: &HashMap<&str, &Entry>, stopped: &HashSet<String>) -> Asking {
    let mut asking: Asking = stopped.iter().map(|a| (a.clone(), None)).collect();
    asking.extend(
        agents
            .iter()
            // One that is busy again has moved on without saying so.
            .filter(|a| a.status == AgentStatus::Waiting && live.get(a.name.as_str()).is_some_and(|e| !e.is_working))
            .map(|a| (a.name.clone(), a.task.clone())),
    );
    asking
}

fn who(name: &str, live: &HashMap<&str, &Entry>, asking: &Asking) -> Who {
    live.get(name).map_or_else(
        || Who {
            name: name.to_string(),
            ..Who::default()
        },
        |e| Who {
            name: name.to_string(),
            harness: e.harness.clone(),
            model: e.model.clone(),
            is_live: !e.is_closed,
            is_working: e.is_working,
            needs_you: !e.is_closed && asking.contains_key(name),
            question: asking.get(name).cloned().flatten(),
            ago: e.ago.clone(),
            summary: e.summary.clone(),
            has_terminal: !e.is_closed && e.has_terminal,
        },
    )
}

/// Whoever said something last comes first. Whole minutes, as shown, then the
/// name: busy agents would otherwise trade places on every refresh.
fn newest_first<'a>(live: &HashMap<&'a str, &Entry>) -> Vec<&'a str> {
    let mut names: Vec<&str> = live.keys().copied().collect();
    names.sort_by_key(|n| (live[n].idle_secs.max(0) / 60, *n));
    names
}

/// Agents that stopped lately and that `can_open` says can go on.
fn reopenable(agents: &[Entry], can_open: impl Fn(&Entry) -> bool) -> HashMap<&str, &Entry> {
    let mut closed: Vec<&Entry> = agents.iter().filter(|e| e.is_closed && e.idle_secs < CLOSED_SECS).collect();
    closed.sort_by_key(|e| e.idle_secs);
    // Looking for each one's folder reads the disk, so the last ones only.
    closed
        .into_iter()
        .filter(|e| can_open(e))
        .take(CLOSED_SENT)
        .map(|e| (e.name.as_str(), e))
        .collect()
}

/// Agent → the repo it works in, or its folder when that is no repo. The home
/// folder is no project. A path through a link is the same repo.
fn repos_of<'a>(agents: &'a [MailAgent], home: Option<&Path>) -> HashMap<&'a str, String> {
    let mut real: HashMap<&str, String> = HashMap::new();
    agents
        .iter()
        .filter_map(|a| {
            let repo = a.repo.as_deref().or(a.worktree.as_deref()).filter(|r| !r.is_empty())?;
            let root = real.entry(repo).or_insert_with(|| {
                Path::new(repo)
                    .canonicalize()
                    .map_or_else(|_| repo.to_string(), |p| p.to_string_lossy().into_owned())
            });
            Some((a.name.as_str(), root.clone()))
        })
        .filter(|(_, root)| home.is_none_or(|h| Path::new(root) != h))
        .collect()
}

/// How many of a folder's agents its page reads.
const HERE_READ: usize = 40;

/// Who works or worked in the repo at `root`, the last to speak first.
fn here<'a>(agents: &'a [Entry], known: &[MailAgent], root: &Path) -> Vec<Here<'a>> {
    let places = repos_of(known, None);
    let mut here: Vec<Here> = agents
        .iter()
        .filter(|e| places.get(e.name.as_str()).is_some_and(|r| Path::new(r) == root))
        .map(|agent| Here {
            agent,
            place: known
                .iter()
                .find(|k| k.name == agent.name)
                .and_then(|k| k.worktree.as_deref())
                .filter(|w| !w.is_empty())
                .map_or_else(|| root.to_path_buf(), Into::into),
        })
        .collect();
    here.sort_by_key(|h| h.agent.idle_secs);
    here.truncate(HERE_READ);
    here
}

/// Folders agents worked in that keep no pearls yet, on the board all the same.
fn without_pearls(agents: &[Entry], places: &HashMap<&str, String>, repos: &[RepoBoard], now: DateTime<Utc>) -> Vec<RepoBoard> {
    let roots: std::collections::BTreeSet<&String> = agents.iter().filter_map(|e| places.get(e.name.as_str())).collect();
    roots
        .into_iter()
        .filter(|root| Path::new(root.as_str()).is_dir() && !repos.iter().any(|r| r.root == **root))
        .map(|root| RepoBoard {
            root: root.clone(),
            active_at: last_active(root, &[], agents, places, now),
            board: Board {
                project: Path::new(root).file_name().map_or_else(|| root.clone(), |n| n.to_string_lossy().into_owned()),
                cards: Vec::new(),
            },
            more: HashMap::new(),
        })
        .collect()
}

/// When something last happened in the repo at `root`, to ten minutes as below.
fn last_active(root: &str, cards: &[Card], agents: &[Entry], places: &HashMap<&str, String>, now: DateTime<Utc>) -> i64 {
    let spoke = agents
        .iter()
        .filter(|e| places.get(e.name.as_str()).is_some_and(|r| r == root))
        .map(|e| now.timestamp() - e.idle_secs.max(0));
    cards.iter().map(|c| c.active_at).chain(spoke).max().unwrap_or(0) / 600 * 600
}

/// Project id → when an agent on it last said something. To ten minutes, or
/// projects with busy agents would trade places on every refresh.
fn crews_last_spoke(cards: &[Card], live: &HashMap<&str, &Entry>, now: DateTime<Utc>) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    for c in cards {
        let Some(project) = (if c.kind == Kind::Project { Some(&c.id) } else { c.project.as_ref() }) else {
            continue;
        };
        for name in c.who.iter().map(|w| &w.name).chain(&c.helpers) {
            let Some(e) = live.get(name.as_str()).filter(|e| !e.is_closed) else {
                continue;
            };
            let at = (now.timestamp() - e.idle_secs.max(0)) / 600 * 600;
            let last = out.entry(project.clone()).or_insert(at);
            *last = at.max(*last);
        }
    }
    out
}

/// `text` names this pearl: not `th-ab12cd` inside `th-ab12cdef`.
fn mentions(text: &str, id: &str) -> bool {
    text.match_indices(id)
        .any(|(at, _)| !text[at + id.len()..].starts_with(|c: char| c.is_ascii_alphanumeric()))
}

/// Pearl id → agent, from the surest source to the vaguest: a team task, the
/// assignee, the last checkpoint's session, then an agent whose branch or status
/// names the pearl.
fn owners(pearls: &PearlStore, open: &[Pearl], roster: &Roster, agents: &[MailAgent], tasks: &HashMap<String, String>) -> Result<HashMap<String, String>> {
    let live: HashSet<&str> = roster.agents.iter().filter(|a| !a.is_closed).map(|a| a.name.as_str()).collect();
    let by_session: HashMap<&str, &str> = roster.agents.iter().filter_map(|a| Some((a.session.as_deref()?, a.name.as_str()))).collect();
    let mut recent: Vec<&Pearl> = open.iter().filter(|p| p.status == PearlStatus::InProgress).collect();
    recent.sort_by_key(|p| Reverse(p.updated_at));
    let checkpointed: HashSet<&str> = recent.iter().take(CHECKPOINTS_READ).map(|p| p.id.as_str()).collect();

    let mut out = HashMap::new();
    for p in open {
        let named = || {
            agents
                .iter()
                .filter(|a| live.contains(a.name.as_str()))
                .find(|a| [&a.branch, &a.worktree, &a.task].into_iter().flatten().any(|t| mentions(t, &p.id)))
                .map(|a| a.name.clone())
        };
        let mut found = tasks
            .get(&p.id)
            .cloned()
            .or_else(|| p.assigned_to.clone().filter(|a| !a.is_empty() && live.contains(a.as_str())));
        if found.is_none() && checkpointed.contains(p.id.as_str()) {
            let session = merged_handoff(&parse_checkpoints(&pearls.get_comments(&p.id)?)).agent_session_id;
            found = session.and_then(|s| by_session.get(s.as_str()).map(ToString::to_string));
        }
        if let Some(name) = found.or_else(named).or_else(|| p.assigned_to.clone().filter(|a| !a.is_empty())) {
            out.insert(p.id.clone(), name);
        }
    }
    Ok(out)
}

/// Everything on the board.
///
/// `asking` are the agents that have stopped on a question for the person.
///
/// # Errors
/// Returns an error if either store can't be read.
pub fn collect(pearls: &PearlStore, mail: Option<&MailStore>, roster: &Roster, asking: &HashSet<String>, now: DateTime<Utc>) -> Result<Board> {
    let agents = mail.map(MailStore::list_agents).transpose()?.unwrap_or_default();
    let live: HashMap<&str, &Entry> = roster.agents.iter().map(|a| (a.name.as_str(), a)).collect();
    let asking = asked(&agents, &live, asking);
    let project = pearls.project_root().to_string_lossy().into_owned();
    let mut cards = Vec::new();
    let mut tasks = HashMap::new();
    let mut teams = HashMap::new();
    // Project → its team's id, its leader, and tasks finished and given out without a pearl.
    let mut project_teams: HashMap<String, (String, String, usize, usize)> = HashMap::new();

    if let Some(mail) = mail {
        for t in mail.open_teams()? {
            // A team started in a worktree belongs to the same project.
            let is_here = t
                .repo
                .as_deref()
                .is_none_or(|r| r == project || smooth_pearls::store::resolve_project_root(std::path::Path::new(r)) == pearls.project_root());
            if !is_here {
                continue;
            }
            let handed = mail.team_tasks(&t.id)?;
            let in_project = t.project.is_some();
            if let Some(p) = &t.project {
                let loose = || handed.iter().filter(|h| h.pearl.is_none());
                let counts = (loose().filter(|h| h.result.is_some()).count(), loose().count());
                project_teams.entry(p.clone()).or_insert((t.id.clone(), t.leader.clone(), counts.0, counts.1));
            }
            let team = Card {
                id: t.id.clone(),
                kind: Kind::Team,
                lane: Lane::Teams,
                title: one_line(&t.goal),
                priority: None,
                who: Some(who(&t.leader, &live, &asking)),
                project: None,
                team: None,
                leader: Some(t.leader.clone()),
                led_on: None,
                helpers: Vec::new(),
                waits_for: Vec::new(),
                ago: ago(t.created_at, now),
                active_at: t.created_at.timestamp(),
                done: handed.iter().filter(|h| h.result.is_some()).count(),
                total: handed.len(),
            };
            // A project's card speaks for its team as well.
            if !in_project {
                cards.push(team);
            }
            for h in handed {
                if let Some(p) = &h.pearl {
                    teams.insert(p.clone(), (t.id.clone(), t.leader.clone()));
                    if h.result.is_none() {
                        tasks.insert(p.clone(), h.task.to_agent.clone());
                    }
                    continue;
                }
                let member = who(&h.task.to_agent, &live, &asking);
                cards.push(Card {
                    id: h.task.id.clone(),
                    kind: Kind::Task,
                    lane: match &h.result {
                        Some(_) => Lane::Done,
                        None if member.is_live => Lane::Working,
                        None => Lane::LeftUnfinished,
                    },
                    title: one_line(h.task.body.lines().find(|l| !l.trim().is_empty()).unwrap_or_default()),
                    priority: None,
                    who: Some(member),
                    project: t.project.clone(),
                    team: Some(t.id.clone()),
                    leader: Some(t.leader.clone()),
                    led_on: None,
                    helpers: Vec::new(),
                    waits_for: Vec::new(),
                    ago: ago(h.result.as_ref().map_or(h.task.created_at, |r| r.created_at), now),
                    active_at: h.result.as_ref().map_or(h.task.created_at, |r| r.created_at).timestamp(),
                    done: 0,
                    total: 0,
                });
            }
        }
    }

    let mut open = pearls.list(&PearlQuery::new().with_status(PearlStatus::InProgress).with_limit(0))?;
    open.sort_by_key(|p| Reverse(p.updated_at));
    open.extend(pearls.list(&PearlQuery::new().with_status(PearlStatus::Open).with_limit(0))?);
    let blocked: HashSet<String> = pearls.blocked()?.into_iter().map(|p| p.id).collect();
    let owners = owners(pearls, &open, roster, &agents, &tasks)?;
    // Who leads each project: its team's leader, else the agent on the epic.
    let leads: HashMap<String, String> = open
        .iter()
        .filter(|p| p.pearl_type == PearlType::Epic)
        .filter_map(|p| {
            let lead = project_teams.get(&p.id).map(|t| &t.1).or_else(|| owners.get(&p.id))?;
            Some((p.id.clone(), lead.clone()))
        })
        .collect();
    let today = now - Duration::hours(DONE_WINDOW_HOURS);
    let mut closed = pearls.closed_since(now - Duration::days(PROJECT_DONE_WINDOW_DAYS))?;
    closed.retain(|p| p.pearl_type == PearlType::Epic || p.closed_at.is_some_and(|at| at >= today));
    for p in open.into_iter().chain(closed) {
        let owner = owners
            .get(&p.id)
            .or(p.assigned_to.as_ref().filter(|a| !a.is_empty()))
            .map(|n| who(n, &live, &asking));
        let is_on_it = owner.as_ref().is_some_and(|w| w.is_live);
        if p.pearl_type == PearlType::Epic {
            let is_done = p.status == PearlStatus::Closed;
            let tasks = pearls.project_tasks(&p.id)?;
            let team = project_teams.get(&p.id);
            cards.push(Card {
                kind: Kind::Project,
                lane: if is_done { Lane::Done } else { Lane::Projects },
                title: one_line(&p.title),
                priority: None,
                who: leads.get(&p.id).map(|n| who(n, &live, &asking)).or(owner),
                project: None,
                team: team.map(|t| t.0.clone()),
                leader: None,
                led_on: project_team::of(pearls, &p.id)?.map(|t| t.lead.on),
                helpers: pearls.seat_agents(&p.id)?.into_iter().map(|(_, _, agent)| agent).collect(),
                waits_for: Vec::new(),
                ago: ago(p.closed_at.filter(|_| is_done).unwrap_or(p.updated_at), now),
                active_at: tasks.iter().map(|t| t.updated_at).fold(p.updated_at, Ord::max).timestamp(),
                done: team.map_or(0, |t| t.2) + tasks.iter().filter(|t| t.status == PearlStatus::Closed).count(),
                total: team.map_or(0, |t| t.3) + tasks.len(),
                id: p.id,
            });
            continue;
        }
        let lane = match p.status {
            PearlStatus::Closed => Lane::Done,
            PearlStatus::InProgress if is_on_it => Lane::Working,
            PearlStatus::InProgress => Lane::LeftUnfinished,
            _ if tasks.contains_key(&p.id) && is_on_it => Lane::Working,
            _ if blocked.contains(&p.id) => Lane::Blocked,
            _ => Lane::Ready,
        };
        let (team, leader) = teams.get(&p.id).cloned().unzip();
        let is_live = |n: &&String| live.get(n.as_str()).is_some_and(|e| !e.is_closed);
        let leader = leader.or_else(|| leads.get(p.parent_id.as_ref()?).filter(is_live).cloned());
        cards.push(Card {
            waits_for: if lane == Lane::Blocked {
                pearls.get_blockers(&p.id)?.into_iter().map(|b| b.id).collect()
            } else {
                Vec::new()
            },
            kind: Kind::Pearl,
            lane,
            title: one_line(&p.title),
            priority: Some(p.priority.as_u8()),
            who: owner,
            project: p.parent_id,
            team,
            leader,
            led_on: None,
            helpers: Vec::new(),
            ago: ago(p.closed_at.unwrap_or(p.updated_at), now),
            active_at: p.updated_at.timestamp(),
            done: 0,
            total: 0,
            id: p.id,
        });
    }
    for c in &mut cards {
        if matches!(c.lane, Lane::Working | Lane::Projects | Lane::Teams) && c.who.as_ref().is_some_and(|w| w.needs_you) {
            c.lane = Lane::NeedsYou;
        }
    }
    let spoke = crews_last_spoke(&cards, &live, now);
    for c in cards.iter_mut().filter(|c| c.kind == Kind::Project) {
        c.active_at = c.active_at.max(spoke.get(&c.id).copied().unwrap_or(0));
    }
    let recent_project = |c: &Card| Reverse(if c.kind == Kind::Project { c.active_at } else { 0 });
    cards.sort_by_key(|c| (Lane::ALL.iter().position(|l| *l == c.lane), recent_project(c)));
    Ok(Board {
        project: pearls
            .project_root()
            .file_name()
            .map_or_else(|| project.clone(), |n| n.to_string_lossy().into_owned()),
        cards,
    })
}

/// The story of one card.
///
/// # Errors
/// Returns an error if either store can't be read.
pub fn detail(pearls: &PearlStore, mail: Option<&MailStore>, id: &str, now: DateTime<Utc>) -> Result<Detail> {
    let mut out = Detail {
        id: id.to_string(),
        ..Detail::default()
    };
    if let Some(p) = pearls.get(id)? {
        out.about = p.description;
        let mut log: Vec<(DateTime<Utc>, String)> = Vec::new();
        for c in pearls.get_comments(id)? {
            if !is_checkpoint_comment(&c) {
                log.push((c.created_at, c.content));
                continue;
            }
            for cp in parse_checkpoints(std::slice::from_ref(&c)) {
                let next = cp.handoff.next.map(|n| format!("Next: {n}"));
                let text = [cp.note, next].into_iter().flatten().collect::<Vec<_>>().join("\n");
                if !text.is_empty() {
                    log.push((cp.at, text));
                }
            }
        }
        for h in pearls.get_history(id)?.into_iter().filter(|h| h.field == "status") {
            log.push((h.changed_at, format!("Moved to {}", h.new_value.unwrap_or_default().replace('_', " "))));
        }
        log.sort_by_key(|(at, _)| *at);
        out.log = log.into_iter().map(|(at, text)| Noted::new(at, now, text)).collect();
        if p.pearl_type == PearlType::Epic {
            let mut tasks = pearls.project_tasks(id)?;
            tasks.sort_by_key(|t| match t.status {
                PearlStatus::InProgress => 0,
                PearlStatus::Closed => 2,
                _ => 1,
            });
            out.tasks = tasks
                .into_iter()
                .map(|t| Task {
                    is_done: t.status == PearlStatus::Closed,
                    title: one_line(&t.title),
                    id: t.id,
                })
                .collect();
            out.docs = pearls
                .docs(id)?
                .into_iter()
                .map(|d| Doc {
                    by: format!("{}, {}", d.author, when(d.updated_at, now)),
                    name: d.name,
                    content: d.content,
                })
                .collect();
        }
        return Ok(out);
    }
    let Some(mail) = mail else { return Ok(out) };
    if mail.get_team(id)?.is_some() {
        for t in mail.team_tasks(id)? {
            let state = if t.result.is_some() { "✓" } else { "…" };
            out.log.push(Noted::new(
                t.task.created_at,
                now,
                format!("{state} {}: {}", t.task.to_agent, t.task.body.lines().next().unwrap_or_default()),
            ));
        }
    } else {
        for m in mail.thread(id)? {
            if m.id == id {
                out.about = m.body;
            } else {
                out.log.push(Noted::new(m.created_at, now, format!("{}: {}", m.from_agent, m.body)));
            }
        }
    }
    Ok(out)
}

/// What an agent wrote down for itself: its steps and its documents.
fn own_work(out: &mut Detail, agent: &Entry, root: &Path, now: DateTime<Utc>) {
    let dirs = Dirs::real();
    let session = agent
        .session
        .clone()
        .or_else(|| crate::mail_roster::recorded_session(&dirs, &agent.harness, &agent.name));
    let Some(session) = session.filter(|s| crate::mail_delivery::is_safe_id(s)) else {
        return;
    };
    let work = crate::agent_work::of(&dirs, &agent.harness, &session, root);
    out.docs.extend(work.docs(root).into_iter().map(|d| Doc {
        by: format!("{}, {}", agent.name, when(d.written.into(), now)),
        name: d.name,
        content: d.content,
    }));
    out.tasks.extend(work.steps.into_iter().enumerate().map(|(i, s)| Task {
        id: format!("step-{}", i + 1),
        title: one_line(&s.title),
        is_done: s.is_done,
    }));
}

/// Background agents that sit at a question: nobody sees it unless they look.
pub fn asking(roster: &Roster) -> HashSet<String> {
    roster
        .agents
        .iter()
        .filter(|a| !a.is_closed && !a.is_quiet)
        .filter(|a| a.session.as_deref().is_some_and(crate::agent_session::is_asking))
        .map(|a| a.name.clone())
        .collect()
}

/// "SMOODEV-12: Fix the login" is about the login.
pub fn without_key(title: &str) -> &str {
    title
        .split_once(':')
        .filter(|(key, _)| !key.contains(' ') && key.contains(|c: char| c.is_ascii_digit()))
        .map_or(title, |(_, rest)| rest)
}

/// A name for a new agent, from the pearl it is for.
pub fn agent_name(title: &str, taken: &HashSet<String>) -> String {
    let words: Vec<String> = without_key(title)
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty() && !["the", "a", "an", "to", "of", "for", "and", "in", "on"].contains(w))
        .map(ToString::to_string)
        .collect();
    let mut name = String::new();
    for w in words.iter().take(4) {
        if name.len() + w.len() > 28 {
            break;
        }
        if !name.is_empty() {
            name.push('-');
        }
        name.push_str(w);
    }
    if name.is_empty() {
        name = "agent".into();
    }
    if !taken.contains(&name) {
        return name;
    }
    (2..).map(|n| format!("{name}-{n}")).find(|n| !taken.contains(n)).unwrap_or(name)
}

/// What a new agent is told.
pub fn start_prompt(card: &Card, said: &str, helpers: &[Seat]) -> String {
    if card.kind == Kind::Project {
        return crate::project::lead_prompt(&card.id, &card.title, said, helpers);
    }
    let project = card.project.as_ref().map_or_else(String::new, |p| {
        format!(" It is part of project {p}: read th project show {p} too, and log what others should know with th project note {p} \"…\".")
    });
    format!(
        "Your user started you from the board to work on pearl {id}: {title}\nThey say: {said}\n\nRead it first: th pearls show {id}.{project} If you change files, make your own git worktree, because others may be working in this folder. Record where you got to with th pearls checkpoint {id} --note \"…\", and close the pearl when it is done. If you need a decision from your user: th agent status waiting \"<question>\".",
        id = card.id,
        title = card.title,
    )
}

/// Agents the person would talk to about this card: the one on it, and for a
/// project everyone on its tasks.
fn people<'a>(board: &'a Board, id: &str) -> HashSet<&'a str> {
    board
        .cards
        .iter()
        .filter(|c| c.id == id || c.project.as_deref() == Some(id))
        .filter_map(|c| c.who.as_ref().map(|w| w.name.as_str()))
        .collect()
}

/// Rename a pearl to what someone typed, which starts with the work. The issue
/// key its title starts with stays: Jira sync finds the ticket by it, and would
/// open a second one without.
fn rename(pearls: &PearlStore, id: &str, name: &str) -> Result<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        anyhow::bail!("a project needs a name");
    }
    let Some(p) = pearls.get(id)? else { anyhow::bail!("no pearl {id} here") };
    let title = match split_reference(&name) {
        ("", _) => format!("{}{name}", split_reference(&p.title).0),
        _ => name.clone(),
    };
    pearls.update(
        &p.id,
        &smooth_pearls::PearlUpdate {
            title: Some(title),
            ..Default::default()
        },
    )?;
    Ok(name)
}

async fn api(what: Api, cwd: &std::path::Path) -> Result<()> {
    if let Api::Terminal { agent } = &what {
        return crate::agent_session::show_terminal(agent).await;
    }
    // What is sent here is delivered as the person's own words.
    if matches!(
        what,
        Api::Send { .. }
            | Api::Say { .. }
            | Api::Stop { .. }
            | Api::Answer { .. }
            | Api::Start { .. }
            | Api::Begin(_)
            | Api::Rename { .. }
            | Api::Team { .. }
            | Api::Template { .. }
            | Api::Create { team: Some(_), .. }
    ) && crate::mail::current_session_id().is_some()
    {
        anyhow::bail!("this speaks for your user. To write to an agent yourself: th msg send <name> \"…\"");
    }
    let me = crate::mail::resolve_handle();
    let mail = Mail::open().await?;
    let dirs = Dirs::real();
    let look = || crate::mail_roster::with_closed(&mail, &me, &dirs);
    let pearls = || PearlStore::open(cwd);
    let json = match what {
        Api::Terminal { .. } => unreachable!("handled above"),
        Api::All => {
            let roster = look().await?;
            let asking = asking(&roster);
            let known = mail.local().map(MailStore::list_agents).transpose()?.unwrap_or_default();
            let home = dirs_next::home_dir().map(|h| h.canonicalize().unwrap_or(h));
            let places = repos_of(&known, home.as_deref());
            let starters = mail.local().map(MailStore::starters).transpose()?.unwrap_or_default();
            let mut repos: Vec<RepoBoard> = Vec::new();
            for r in smooth_pearls::Registry::load()?.list() {
                // A folder that is gone, or a store that won't open, must not hide the others.
                if !r.path.is_dir() {
                    continue;
                }
                let board = PearlStore::open(&r.path).and_then(|p| Ok((p.project().to_string(), collect(&p, mail.local(), &roster, &asking, Utc::now())?)));
                match board {
                    // Two folders can share one repo's pearls.
                    Ok((root, _)) if repos.iter().any(|r| r.root == root) => {}
                    Ok((root, mut board)) => repos.push(RepoBoard {
                        active_at: last_active(&root, &board.cards, &roster.agents, &places, Utc::now()),
                        root,
                        more: shorten(&mut board),
                        board,
                    }),
                    Err(e) => eprintln!("skipped {}: {e:#}", r.path.display()),
                }
            }
            let others = without_pearls(&roster.agents, &places, &repos, Utc::now());
            repos.extend(others);
            repos.sort_by(|a, b| a.root.cmp(&b.root));
            let live: HashMap<&str, &Entry> = roster.agents.iter().filter(|a| !a.is_closed).map(|a| (a.name.as_str(), a)).collect();
            let asking = asked(&known, &live, &asking);
            // One in a temporary folder was somebody's experiment.
            let is_temporary = |n: &str| places.get(n).is_some_and(|r| r.starts_with("/private/tmp/") || r.starts_with("/tmp/"));
            let closed = reopenable(&roster.agents, |e| {
                if is_temporary(&e.name) {
                    return false;
                }
                let agent = known.iter().find(|a| a.name == e.name);
                agent
                    .zip(e.session.as_deref())
                    .is_some_and(|(a, s)| crate::agent_session::can_open(&dirs, a, s))
            });
            let placed = |all: &HashMap<&str, &Entry>| -> Vec<Placed> {
                newest_first(all)
                    .into_iter()
                    .map(|n| Placed {
                        who: who(n, all, &asking),
                        root: places.get(n).cloned(),
                        session: all[n].session.clone(),
                        started_by: starters.get(n).cloned(),
                        active_at: (Utc::now().timestamp() - all[n].idle_secs.max(0)) / 600 * 600,
                    })
                    .collect()
            };
            serde_json::to_string(&Overview {
                agents: placed(&live),
                closed: placed(&closed),
                harnesses: crate::board_screen::usable_harnesses(),
                usual: crate::begin::usual().on,
                new_in: crate::begin::new_folders_in().display().to_string(),
                me,
                repos,
            })?
        }
        Api::Resume { agent } => note(crate::agent_session::open_again(crate::agent_session::local(&mail)?, &agent)?),
        Api::Talk { agent, before, after, step } => {
            let store = crate::agent_session::local(&mail)?;
            if let Some(step) = step {
                serde_json::to_string(&agent_talk::detail(store, &agent, &step)?)?
            } else {
                let part = before.map(Part::Before).or_else(|| after.map(Part::After)).unwrap_or(Part::End);
                serde_json::to_string(&agent_talk::talk(store, &agent, part)?)?
            }
        }
        Api::Say { agent, text } => note(agent_talk::say(crate::agent_session::local(&mail)?, &me, &agent, &text)?),
        Api::Stop { agent } => {
            agent_talk::stop(crate::agent_session::local(&mail)?, &agent)?;
            note(String::new())
        }
        Api::Answer { agent, question, option } => {
            agent_talk::answer(crate::agent_session::local(&mail)?, &agent, &question, option)?;
            note(String::new())
        }
        Api::Folder | Api::File { .. } => {
            let roster = look().await?;
            let known = mail.local().map(MailStore::list_agents).transpose()?.unwrap_or_default();
            let root = cwd.canonicalize()?;
            let here = here(&roster.agents, &known, &root);
            match what {
                Api::File { path } => crate::folder_page::file(&root, &here, &dirs, &path)?,
                _ => serde_json::to_string(&crate::folder_page::page(&root, pearls().ok().as_ref(), &here, &dirs, Utc::now()))?,
            }
        }
        Api::Show { id } => {
            let pearls = pearls()?;
            let roster = look().await?;
            let board = collect(&pearls, mail.local(), &roster, &HashSet::new(), Utc::now())?;
            let mut people = people(&board, &id);
            // Also an agent by itself, on no card.
            people.extend(roster.agents.iter().map(|a| a.name.as_str()).filter(|n| *n == id));
            let mut detail = detail(&pearls, mail.local(), &id, Utc::now())?;
            let ids: Vec<&str> = std::iter::once(id.as_str()).chain(detail.tasks.iter().map(|t| t.id.as_str())).collect();
            let agents = mail.local().map(MailStore::list_agents).transpose()?.unwrap_or_default();
            let places = agents
                .iter()
                .filter(|a| people.contains(a.name.as_str()))
                .filter_map(|a| a.worktree.as_deref())
                .collect();
            let changes = changes(pearls.project_root(), &ids, &places);
            if let Some(a) = roster.agents.iter().find(|a| a.name == id) {
                let place = agents.iter().find(|k| k.name == id).and_then(|k| k.worktree.as_deref());
                own_work(&mut detail, a, place.map_or(pearls.project_root(), Path::new), Utc::now());
            }
            // What a project's agents wrote is the project's too, shared or not.
            if pearls.get(&id)?.is_some_and(|p| p.pearl_type == PearlType::Epic) {
                for a in roster.agents.iter().filter(|a| people.contains(a.name.as_str())) {
                    let place = agents.iter().find(|k| k.name == a.name).and_then(|k| k.worktree.as_deref());
                    let mut theirs = Detail::default();
                    own_work(&mut theirs, a, place.map_or(pearls.project_root(), Path::new), Utc::now());
                    theirs.docs.retain(|d| !detail.docs.iter().any(|k| k.name == d.name));
                    detail.docs.extend(theirs.docs);
                }
            }
            let messages = roster.messages.iter().filter(|m| people.contains(m.peer.as_str())).cloned().collect();
            serde_json::to_string(&Story {
                changes,
                team: project_team::of(&pearls, &id)?,
                seats: pearls.seat_agents(&id)?.into_iter().map(|(role, _, agent)| (role, agent)).collect(),
                detail,
                messages,
            })?
        }
        Api::Send { to, body, about } => {
            let body = match about {
                Some(id) => {
                    let title = pearls()?.get(&id)?.map(|p| (p.pearl_type, one_line(&p.title)));
                    title.map_or_else(
                        || body.clone(),
                        |(kind, title)| {
                            let kind = if kind == PearlType::Epic { "project" } else { "pearl" };
                            format!("About {kind} {id} ({title}): {body}")
                        },
                    )
                }
                None => body,
            };
            note(crate::board_screen::act(&mail, &pearls()?, &me, cwd, Job::Send { to, body }).await?)
        }
        Api::Start { id, said, on } => note(start(&mail, &pearls()?, &me, cwd, &id, &said, on.as_deref()).await?),
        Api::Begin(args) => serde_json::to_string(&crate::begin::begin(&mail, &me, cwd, args).await?)?,
        Api::Create { title, about, team } => {
            // The person may name a folder that had no pearls before.
            let pearls = PearlStore::init(cwd)?;
            let mut team: Option<Lineup> = team.map(|t| serde_json::from_str(&t)).transpose().context("read the team")?;
            if let Some(mut t) = team.take() {
                t.dir.get_or_insert_with(|| cwd.to_path_buf());
                // Before the project exists, so that a mistake leaves none behind.
                team = Some(project_team::settled(&pearls, t).await?);
            }
            let p = crate::project::create(&pearls, &title, &about)?;
            if let Some(t) = team {
                project_team::choose(&pearls, &p, t).await?;
            }
            serde_json::json!({ "id": p.id, "root": pearls.project() }).to_string()
        }
        Api::Rename { id, name } => note(format!("renamed it to {}", rename(&pearls()?, &id, &name)?)),
        Api::Team { id, team } => {
            let pearls = pearls()?;
            let project = pearls.project_of(&id)?;
            project_team::choose(&pearls, &project, serde_json::from_str(&team).context("read the team")?).await?;
            note("saved the team".into())
        }
        Api::Template { name, team: Some(team) } => {
            project_team::save_template(&pearls()?, &name, &serde_json::from_str(&team).context("read the team")?)?;
            note(format!("saved the template {}", name.trim()))
        }
        Api::Template { name, team: None } => {
            pearls()?.remove_team_template(&name)?;
            note(format!("deleted the template {name}"))
        }
        Api::Teams => {
            let models = project_team::models().await;
            let templates = project_team::templates(&pearls()?, &models)?;
            let templates = templates
                .into_iter()
                .map(|template| Offer {
                    missing: template.team.missing(&models),
                    template,
                })
                .collect();
            serde_json::to_string(&Teams { models, templates })?
        }
    };
    println!("{json}");
    Ok(())
}

/// Put a new agent on a pearl or project.
pub async fn start(mail: &Mail, pearls: &PearlStore, me: &str, cwd: &Path, id: &str, said: &str, on: Option<&str>) -> Result<String> {
    let seat = on.map(|on| Seat::parse("lead", on)).transpose()?;
    let roster = crate::mail_roster::with_closed(mail, me, &Dirs::real()).await?;
    let board = collect(pearls, mail.local(), &roster, &HashSet::new(), Utc::now())?;
    let card = board
        .cards
        .into_iter()
        .find(|c| c.id == id && matches!(c.kind, Kind::Pearl | Kind::Project))
        .with_context(|| format!("no open pearl {id} here"))?;
    // Two devices, or two quick clicks, must not put two agents on it.
    if let Some(w) = card.who.as_ref().filter(|w| w.is_live) {
        anyhow::bail!("{} is on it already", w.name);
    }
    let card = Box::new(card);
    crate::board_screen::act(mail, pearls, me, cwd, Job::Start { card, seat, said: said.into() }).await
}

fn note(note: String) -> String {
    serde_json::json!({ "note": note }).to_string()
}

/// # Errors
/// Returns an error if a store can't be read, or there is no terminal to draw on.
pub async fn cmd(args: BoardArgs) -> Result<()> {
    let cwd = std::env::current_dir()?;
    if let Some(what) = args.api {
        return api(what, &cwd).await;
    }
    if args.json {
        let mail = Mail::open().await?;
        let pearls = PearlStore::open(&cwd)?;
        let roster = crate::mail_roster::with_closed(&mail, &crate::mail::resolve_handle(), &Dirs::real()).await?;
        println!(
            "{}",
            serde_json::to_string(&collect(&pearls, mail.local(), &roster, &asking(&roster), Utc::now())?)?
        );
        return Ok(());
    }
    if !crate::agent_session::has_person() {
        if crate::agent_session::open_for_person(&["board"])? {
            println!("The board is open in a pane beside this one. It's for your user.");
            return Ok(());
        }
        anyhow::bail!("the board is a screen for a person. Ask your user to run `th board` in a terminal, or read it yourself: th board --json");
    }
    match crate::board_screen::run(crate::mail::resolve_handle(), cwd)? {
        Some(crate::mail_picker::Next::Open(name)) => crate::agent_session::cmd_resume(crate::agent_session::ResumeArgs::named(name)).await,
        Some(crate::mail_picker::Next::StartTeamFor(p)) => {
            crate::team::cmd_team(Some(crate::team::TeamCommands::New {
                leader: None,
                project: Some(p),
            }))
            .await
        }
        Some(crate::mail_picker::Next::StartTeam) => crate::team::cmd_team(None).await,
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_pearls::{MessageKind, NewPearl, PearlUpdate, Priority};
    use std::path::Path;

    fn pearl(store: &PearlStore, title: &str, status: PearlStatus) -> String {
        let p = store
            .create(&NewPearl {
                title: title.into(),
                description: format!("About {title}"),
                pearl_type: PearlType::Task,
                priority: Priority::Medium,
                assigned_to: None,
                parent_id: None,
                labels: vec![],
            })
            .unwrap();
        store
            .update(
                &p.id,
                &PearlUpdate {
                    status: Some(status),
                    ..PearlUpdate::default()
                },
            )
            .unwrap();
        p.id
    }

    fn entry(name: &str, is_closed: bool) -> Entry {
        Entry {
            name: name.into(),
            session: Some(format!("s-{name}")),
            harness: "codex".into(),
            is_closed,
            ..Entry::default()
        }
    }

    #[test]
    fn agents_are_listed_most_recent_first_and_hold_still_within_a_minute() {
        let idle = |name: &str, idle_secs| Entry {
            idle_secs,
            ..entry(name, false)
        };
        let all = [
            idle("ancient", 99 * 86_400),
            idle("bob", 5),
            idle("ada", 50),
            idle("hours", 9 * 3_600),
            idle("ahead", -30),
        ];
        let live: HashMap<&str, &Entry> = all.iter().map(|e| (e.name.as_str(), e)).collect();
        assert_eq!(newest_first(&live), ["ada", "ahead", "bob", "hours", "ancient"]);
        assert!(newest_first(&HashMap::new()).is_empty());
    }

    #[test]
    fn agents_that_stopped_lately_are_offered_again() {
        let closed = |name: &str, idle_secs| Entry {
            idle_secs,
            ..entry(name, true)
        };
        let mut all = vec![entry("runs", false), closed("ada", 60), closed("old", CLOSED_SECS), closed("gone", 5)];
        let offered = |all: &[Entry]| {
            let found = reopenable(all, |e| e.name != "gone");
            newest_first(&found).into_iter().map(String::from).collect::<Vec<_>>()
        };
        assert_eq!(offered(&all), ["ada"]);
        let ada = reopenable(&all, |_| true);
        assert!(!who("ada", &ada, &HashMap::new()).is_live);
        all.extend((0..CLOSED_SENT as i64).map(|i| closed(&format!("n{i:02}"), 120 + i * 60)));
        assert_eq!(
            (offered(&all).len(), offered(&all)[0].as_str()),
            (CLOSED_SENT, "ada"),
            "the oldest are left out"
        );
    }

    #[test]
    fn a_repo_is_as_recent_as_its_last_agent_or_pearl() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().canonicalize().unwrap().join("repo");
        std::fs::create_dir(&real).unwrap();
        let root = real.to_string_lossy().into_owned();
        let mail = MailStore::open(&dir.path().join("mail.db")).unwrap();
        // The same folder by another way, one that is gone, and no repo at all.
        let around = real.join("..").join("repo").to_string_lossy().into_owned();
        for name in ["ada", "gone", "home", "plain"] {
            mail.register(name, "codex", None, dir.path()).unwrap();
        }
        let mut known = mail.list_agents().unwrap();
        let plain = dir.path().canonicalize().unwrap().to_string_lossy().into_owned();
        for a in &mut known {
            a.worktree = match a.name.as_str() {
                "home" => Some("/my/home".into()),
                "plain" => Some(plain.clone()),
                _ => a.worktree.take(),
            };
            a.repo = match a.name.as_str() {
                "ada" => Some(around.clone()),
                "gone" => Some("/no/such/repo".into()),
                _ => None,
            };
        }
        let places = repos_of(&known, Some(Path::new("/my/home")));
        assert_eq!(places.get("plain"), Some(&plain), "a folder that is no repo");
        assert_eq!(places.get("ada"), Some(&root));
        assert_eq!(places.get("gone").map(String::as_str), Some("/no/such/repo"));
        assert_eq!(places.get("home"), None);

        let now = Utc::now();
        let said = |name: &str, idle_secs| Entry {
            idle_secs,
            ..entry(name, true)
        };
        let agents = [said("ada", 7_200), said("home", 5)];
        let hours_ago = |h: i64| (now.timestamp() - h * 3_600) / 600 * 600;
        assert_eq!(last_active(&root, &[], &agents, &places, now), hours_ago(2), "also one that has stopped");
        assert_eq!(last_active("/other", &[], &agents, &places, now), 0);

        let agents = [said("ada", 7_200), said("home", 5), said("gone", 5), said("plain", 3_600)];
        let found = without_pearls(&agents, &places, &[], now);
        assert_eq!(
            found
                .iter()
                .map(|r| (r.root.as_str(), r.board.project.as_str(), r.active_at))
                .collect::<Vec<_>>(),
            [
                (plain.as_str(), Path::new(&plain).file_name().unwrap().to_str().unwrap(), hours_ago(1)),
                (root.as_str(), "repo", hours_ago(2))
            ]
        );
        assert_eq!(
            without_pearls(&agents, &places, &found, now).len(),
            0,
            "one that is there already isn't added again"
        );

        let pearls = PearlStore::open_with_db(&dir.path().join("pearls.db"), &real).unwrap();
        pearl(&pearls, "Just now", PearlStatus::Open);
        let roster = Roster {
            me: "me".into(),
            agents: Vec::new(),
            messages: Vec::new(),
        };
        let cards = collect(&pearls, None, &roster, &HashSet::new(), now).unwrap().cards;
        assert!(last_active(&root, &cards, &agents, &places, now) >= hours_ago(0), "a pearl changed since");
    }

    fn lane(b: &Board, id: &str) -> Lane {
        b.cards.iter().find(|c| c.id == id).unwrap().lane
    }

    #[test]
    fn a_new_name_keeps_the_issue_key() {
        let tmp = tempfile::tempdir().unwrap();
        let pearls = PearlStore::open_with_db(&tmp.path().join("pearls.db"), tmp.path()).unwrap();
        let id = pearl(&pearls, "SMOODEV-1: Faster login", PearlStatus::Open);
        let title = || pearls.get(&id).unwrap().unwrap().title;
        assert_eq!(rename(&pearls, &id, "  Quick\n login ").unwrap(), "Quick login");
        assert_eq!(title(), "SMOODEV-1: Quick login");
        rename(&pearls, &id, "SMOODEV-2: Login").unwrap();
        assert_eq!(title(), "SMOODEV-2: Login", "a key someone typed is the one they want");
        assert!(rename(&pearls, &id, "  ").is_err());
        assert!(rename(&pearls, "th-000000", "x").is_err());
        assert_eq!(title(), "SMOODEV-2: Login");
    }

    #[test]
    fn each_pearl_lands_where_its_agent_says_it_is() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("proj");
        std::fs::create_dir_all(&root).unwrap();
        let pearls = PearlStore::open_with_db(&tmp.path().join("pearls.db"), &root).unwrap();
        let mail = MailStore::open(&tmp.path().join("mail.db")).unwrap();
        for a in ["ann", "bob", "lead"] {
            mail.register(a, "codex", None, Path::new(&root)).unwrap();
            mail.set_session(a, &format!("s-{a}")).unwrap();
        }
        let stale = pearl(&pearls, "Nobody here", PearlStatus::InProgress);
        let checkpointed = pearl(&pearls, "Ann saved this", PearlStatus::InProgress);
        let assigned = pearl(&pearls, "Bob has this", PearlStatus::InProgress);
        let ready = pearl(&pearls, "Ready", PearlStatus::Open);
        let blocked = pearl(&pearls, "Waits", PearlStatus::Open);
        let handed = pearl(&pearls, "Handed out", PearlStatus::Open);
        let done = pearl(&pearls, "Done", PearlStatus::Open);
        pearls.close(&[&done]).unwrap();
        pearls.add_dep(&blocked, &ready).unwrap();
        pearls
            .update(
                &assigned,
                &PearlUpdate {
                    assigned_to: Some(Some("bob".into())),
                    ..PearlUpdate::default()
                },
            )
            .unwrap();
        crate::pearls_handoff::checkpoint(
            &pearls,
            &checkpointed,
            &root,
            &crate::pearls_handoff::CheckpointOpts {
                note: Some("Half way".into()),
                next: Some("the rest".into()),
                session_id: Some("s-ann".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let team = mail.create_team("lead", "s-lead", "Ship it").unwrap();
        mail.add_team_member(&team, "bob").unwrap();
        mail.approve_team(&team.id, &mail.team_members(&team.id).unwrap()).unwrap();
        mail.send_team_task("s-lead", "bob", "Do the handed one", Some(&handed)).unwrap();
        let loose = mail.send_team_task("s-lead", "bob", "\nTidy up\nplease", None).unwrap();

        let roster = |ann_closed| Roster {
            me: "me".into(),
            agents: vec![entry("ann", ann_closed), entry("bob", false), entry("lead", false)],
            messages: vec![],
        };
        let asking: HashSet<String> = ["bob".to_string()].into();
        let b = collect(&pearls, Some(&mail), &roster(false), &asking, Utc::now()).unwrap();
        for (id, want) in [
            (&team.id, Lane::Teams),
            (&stale, Lane::LeftUnfinished),
            (&checkpointed, Lane::Working),
            (&assigned, Lane::NeedsYou),
            (&handed, Lane::NeedsYou),
            (&loose, Lane::NeedsYou),
            (&ready, Lane::Ready),
            (&blocked, Lane::Blocked),
            (&done, Lane::Done),
        ] {
            assert_eq!(lane(&b, id), want, "{id}");
        }
        let card = |id: &str| b.cards.iter().find(|c| c.id == id).unwrap();
        assert_eq!(card(&blocked).waits_for, std::slice::from_ref(&ready));
        assert_eq!(card(&handed).leader.as_deref(), Some("lead"));
        assert_eq!(card(&loose).title, "Tidy up");
        assert_eq!((card(&team.id).done, card(&team.id).total), (0, 2));
        assert_eq!(b.cards[0].lane, Lane::NeedsYou);

        // Ann's session ends: her pearl is unfinished again. Bob reports back.
        mail.send("bob", "lead", "tidied", MessageKind::Result, 0, Some(&loose)).unwrap();
        let b = collect(&pearls, Some(&mail), &roster(true), &HashSet::new(), Utc::now()).unwrap();
        assert_eq!(lane(&b, &checkpointed), Lane::LeftUnfinished);
        assert_eq!(lane(&b, &loose), Lane::Done);

        let d = detail(&pearls, Some(&mail), &checkpointed, Utc::now()).unwrap();
        assert_eq!(d.about, "About Ann saved this");
        assert!(d.log.iter().any(|n| n.text == "Half way\nNext: the rest"));
        assert!(d.log.iter().any(|n| n.text == "Moved to in progress"));
        let d = detail(&pearls, Some(&mail), &loose, Utc::now()).unwrap();
        assert!(d.about.contains("Tidy up") && d.log[0].text == "bob: tidied");
        assert_eq!(detail(&pearls, Some(&mail), &team.id, Utc::now()).unwrap().log.len(), 2);

        // No local mailbox (the cloud one): pearls still show.
        assert!(!collect(&pearls, None, &roster(false), &asking, Utc::now()).unwrap().cards.is_empty());
    }

    #[test]
    fn a_project_card_speaks_for_its_tasks_and_team() {
        let tmp = tempfile::tempdir().unwrap();
        let pearls = PearlStore::open_with_db(&tmp.path().join("pearls.db"), tmp.path()).unwrap();
        let mail = MailStore::open(&tmp.path().join("mail.db")).unwrap();
        for a in ["bob", "lead"] {
            mail.register(a, "codex", None, tmp.path()).unwrap();
            mail.set_session(a, &format!("s-{a}")).unwrap();
        }
        let still = crate::project::create(&pearls, "Nobody on it", "").unwrap().id;
        let project = crate::project::create(&pearls, "Faster login", "Under a second").unwrap().id;
        let tasks = ["Measure", "Cache"].map(|t| {
            let id = pearl(&pearls, t, PearlStatus::Open);
            let parent_id = Some(Some(project.clone()));
            pearls
                .update(
                    &id,
                    &PearlUpdate {
                        parent_id,
                        ..PearlUpdate::default()
                    },
                )
                .unwrap();
            id
        });
        pearls.close(&[&tasks[0]]).unwrap();
        pearls.write_doc(&project, "plan", "# Plan", "lead", None).unwrap();
        crate::project::claim(&pearls, &project, "lead").unwrap();

        let roster = |is_working| Roster {
            me: "me".into(),
            agents: vec![
                entry("bob", false),
                Entry {
                    is_working,
                    ..entry("lead", false)
                },
            ],
            messages: vec![],
        };
        let get = |is_working| collect(&pearls, Some(&mail), &roster(is_working), &HashSet::new(), Utc::now()).unwrap();
        let card = |b: &Board, id: &str| b.cards.iter().find(|c| c.id == id).unwrap().clone();

        let b = get(true);
        assert_eq!((b.cards[0].id.as_str(), b.cards[1].id.as_str()), (project.as_str(), still.as_str()));
        assert_eq!((card(&b, &project).done, card(&b, &project).total), (1, 2));
        assert_eq!(card(&b, &tasks[1]).leader.as_deref(), Some("lead"), "its tasks can reach the lead");

        // The most recent first: work on a task counts, and so does its crew.
        let order = |b: &Board| b.cards.iter().filter(|c| c.kind == Kind::Project).map(|c| c.id.clone()).collect::<Vec<_>>();
        let mut quiet = roster(false);
        for a in &mut quiet.agents {
            a.idle_secs = 7_200;
        }
        let later = Utc::now() + Duration::hours(1);
        let at = |r: &Roster| collect(&pearls, Some(&mail), r, &HashSet::new(), later).unwrap();
        let old = at(&quiet);
        assert!(card(&old, &project).active_at >= card(&old, &tasks[0]).active_at);
        let speaks = at(&roster(true));
        assert_eq!(order(&speaks), [project.clone(), still.clone()]);
        assert_eq!(
            card(&speaks, &project).active_at,
            later.timestamp() / 600 * 600,
            "its lead said something just now"
        );

        // A question from the lead brings the project up, unless it went on working.
        mail.set_status("lead", AgentStatus::Waiting, Some("Redis or memory?")).unwrap();
        assert_eq!(lane(&get(true), &project), Lane::Projects);
        let asked = card(&get(false), &project);
        assert_eq!((asked.lane, asked.who.unwrap().question.as_deref()), (Lane::NeedsYou, Some("Redis or memory?")));

        // A team for the project is not a second card, and its other tasks count.
        let team = mail.create_team("lead", "s-lead", "Speed").unwrap();
        mail.set_team_project(&team.id, &project).unwrap();
        mail.add_team_member(&team, "bob").unwrap();
        mail.approve_team(&team.id, &mail.team_members(&team.id).unwrap()).unwrap();
        mail.send_team_task("s-lead", "bob", "Look around", None).unwrap();
        let b = get(true);
        assert!(!b.cards.iter().any(|c| c.id == team.id));
        assert_eq!((card(&b, &project).done, card(&b, &project).total), (1, 3));

        let d = detail(&pearls, Some(&mail), &project, Utc::now()).unwrap();
        let got: Vec<_> = d.tasks.iter().map(|t| (t.title.as_str(), t.is_done)).collect();
        assert_eq!(got, [("Cache", false), ("Measure", true)]);
        assert_eq!((d.docs[0].name.as_str(), d.docs[0].content.as_str()), ("plan", "# Plan"));
        let prompt = start_prompt(&card(&b, &tasks[1]), "go", &[]);
        assert!(prompt.contains(&format!("th project show {project}")), "{prompt}");
        assert!(start_prompt(&card(&b, &project), "go", &[]).contains("lead the project"));

        // Finished, it stays to be read, and a new leader opens it again.
        pearls.close(&[&project]).unwrap();
        let done = card(&get(true), &project);
        assert_eq!((done.kind, done.lane, done.total), (Kind::Project, Lane::Done, 3));
        assert_eq!(done.who.unwrap().name, "lead");
        crate::project::claim(&pearls, &project, "lead").unwrap();
        assert_eq!(lane(&get(true), &project), Lane::Projects);
    }

    #[test]
    fn changed_files_are_read_from_git() {
        let f = |path: &str, added, removed| File {
            path: path.into(),
            added,
            removed,
        };
        assert_eq!(
            numstat("48\t12\tauth/keys.rs\n-\t-\tlogo.png\n"),
            [f("auth/keys.rs", 48, 12), f("logo.png", 0, 0)]
        );

        let tmp = tempfile::tempdir().unwrap();
        let (root, tree) = (tmp.path().join("repo"), tmp.path().join("fix-th-abc123"));
        std::fs::create_dir(&root).unwrap();
        let run = |dir: &std::path::Path, args: &[&str]| assert!(git(dir, args).is_some(), "git {args:?}");
        run(&root, &["init", "-b", "main"]);
        run(&root, &["config", "user.email", "t@example.com"]);
        run(&root, &["config", "user.name", "t"]);
        run(&root, &["config", "commit.gpgsign", "false"]);
        std::fs::write(root.join("a"), "1\n").unwrap();
        run(&root, &["add", "."]);
        run(&root, &["commit", "-m", "a"]);
        run(&root, &["worktree", "add", "-b", "fix-th-abc123", tree.to_str().unwrap()]);
        assert_eq!(changes(&root, &["th-abc123"], &HashSet::new()), []);
        std::fs::write(tree.join("a"), "1\n2\n").unwrap();
        let found = changes(&root, &["th-abc123"], &HashSet::new());
        assert_eq!((found.len(), &found[0].files), (1, &vec![f("a", 1, 0)]));
        assert_eq!(changes(&root, &["th-other"], &HashSet::new()), []);
    }

    #[test]
    fn a_project_talks_to_everyone_on_its_tasks() {
        let on = |id: &str, project: Option<&str>, name: &str| Card {
            id: id.into(),
            kind: Kind::Pearl,
            lane: Lane::Working,
            title: String::new(),
            priority: None,
            who: Some(Who {
                name: name.into(),
                ..Who::default()
            }),
            project: project.map(Into::into),
            team: None,
            leader: None,
            led_on: None,
            helpers: Vec::new(),
            waits_for: vec![],
            ago: String::new(),
            active_at: 0,
            done: 0,
            total: 0,
        };
        let board = Board {
            project: "p".into(),
            cards: vec![on("th-epic", None, "lead"), on("th-a", Some("th-epic"), "bob"), on("th-b", None, "other")],
        };
        assert_eq!(people(&board, "th-epic"), HashSet::from(["lead", "bob"]));
        assert_eq!(people(&board, "th-a"), HashSet::from(["bob"]));
    }

    #[test]
    fn a_pearl_id_has_to_match_whole() {
        assert!(mentions("th-ab12cd-fix", "th-ab12cd") && mentions("on th-ab12cd", "th-ab12cd"));
        assert!(!mentions("th-ab12cdef", "th-ab12cd"));
    }

    #[test]
    fn new_agents_get_short_free_names() {
        let mut taken = HashSet::new();
        assert_eq!(agent_name("SMOODEV-12: Fix the login redirect on Safari", &taken), "fix-login-redirect-safari");
        assert_eq!(agent_name("Epic: do it", &taken), "epic-do-it");
        taken.insert("fix-login".to_string());
        assert_eq!(agent_name("Fix login", &taken), "fix-login-2");
        assert_eq!(agent_name("✨", &taken), "agent");
        assert!(agent_name(&"supercalifragilistic ".repeat(4), &taken).len() <= 40);
    }
}
