//! `th board`: the pearls of this repo, who is on each, and a way to talk to them.
//!
//! This file works out what is true; [`crate::board_screen`] draws it. The two are
//! apart so that `th board --json` can feed any other front end the same board.
//!
//! A pearl marked in progress is only shown as being worked on when a live agent
//! is on it. Agents stop without closing their pearls, so the mark alone means
//! little: those go under "Left unfinished".

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use chrono::{DateTime, Duration, Local, Utc};
use clap::Args;
use serde::Serialize;
use smooth_pearls::team_store::one_line;
use smooth_pearls::{AgentStatus, MailAgent, MailStore, Pearl, PearlQuery, PearlStatus, PearlStore, PearlType};

use crate::mail_backend::Mail;
use crate::mail_roster::{Dirs, Entry, Roster};
use crate::pearls_handoff::{is_checkpoint_comment, merged_handoff, parse_checkpoints};

const DONE_WINDOW_HOURS: i64 = 24;
/// In-progress pearls whose checkpoints are read for a session id, newest first.
const CHECKPOINTS_READ: usize = 40;

#[derive(Args, Debug, Default)]
pub struct BoardArgs {
    /// Print the board once, for scripts and other front ends
    #[arg(long)]
    json: bool,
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
    pub is_live: bool,
    pub is_working: bool,
    /// It has stopped to ask the person something.
    pub needs_you: bool,
    /// What it asked, when it said so (`th agent status waiting "…"`).
    pub question: Option<String>,
    pub ago: String,
    pub summary: String,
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
    pub waits_for: Vec<String>,
    /// Time since it changed.
    pub ago: String,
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
    /// (when, what), oldest first.
    pub log: Vec<(String, String)>,
    /// For a project: its pearls, open ones first.
    pub tasks: Vec<Task>,
    pub docs: Vec<Doc>,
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

fn who(name: &str, live: &HashMap<&str, &Entry>, asking: &Asking) -> Who {
    live.get(name).map_or_else(
        || Who {
            name: name.to_string(),
            ..Who::default()
        },
        |e| Who {
            name: name.to_string(),
            harness: e.harness.clone(),
            is_live: !e.is_closed,
            is_working: e.is_working,
            needs_you: !e.is_closed && asking.contains_key(name),
            question: asking.get(name).cloned().flatten(),
            ago: e.ago.clone(),
            summary: e.summary.clone(),
        },
    )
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
    recent.sort_by_key(|p| std::cmp::Reverse(p.updated_at));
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
    let mut asking: Asking = asking.iter().map(|a| (a.clone(), None)).collect();
    asking.extend(
        agents
            .iter()
            // One that is busy again has moved on without saying so.
            .filter(|a| a.status == AgentStatus::Waiting && live.get(a.name.as_str()).is_some_and(|e| !e.is_working))
            .map(|a| (a.name.clone(), a.task.clone())),
    );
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
                waits_for: Vec::new(),
                ago: ago(t.created_at, now),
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
                    waits_for: Vec::new(),
                    ago: ago(h.result.as_ref().map_or(h.task.created_at, |r| r.created_at), now),
                    done: 0,
                    total: 0,
                });
            }
        }
    }

    let mut open = pearls.list(&PearlQuery::new().with_status(PearlStatus::InProgress).with_limit(0))?;
    open.sort_by_key(|p| std::cmp::Reverse(p.updated_at));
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
    for p in open.into_iter().chain(pearls.closed_since(now - Duration::hours(DONE_WINDOW_HOURS))?) {
        let owner = owners
            .get(&p.id)
            .or(p.assigned_to.as_ref().filter(|a| !a.is_empty()))
            .map(|n| who(n, &live, &asking));
        let is_on_it = owner.as_ref().is_some_and(|w| w.is_live);
        if p.pearl_type == PearlType::Epic && p.status != PearlStatus::Closed {
            let tasks = pearls.project_tasks(&p.id)?;
            let team = project_teams.get(&p.id);
            cards.push(Card {
                kind: Kind::Project,
                lane: Lane::Projects,
                title: one_line(&p.title),
                priority: None,
                who: leads.get(&p.id).map(|n| who(n, &live, &asking)),
                project: None,
                team: team.map(|t| t.0.clone()),
                leader: None,
                waits_for: Vec::new(),
                ago: ago(p.updated_at, now),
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
            ago: ago(p.closed_at.unwrap_or(p.updated_at), now),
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
    // Projects somebody is on come before those that lie still.
    let lies_still = |c: &Card| c.kind == Kind::Project && !c.who.as_ref().is_some_and(|w| w.is_live);
    cards.sort_by_key(|c| (Lane::ALL.iter().position(|l| *l == c.lane), lies_still(c)));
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
        out.log = log.into_iter().map(|(at, text)| (when(at, now), text)).collect();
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
            out.log.push((
                when(t.task.created_at, now),
                format!("{state} {}: {}", t.task.to_agent, t.task.body.lines().next().unwrap_or_default()),
            ));
        }
    } else {
        for m in mail.thread(id)? {
            if m.id == id {
                out.about = m.body;
            } else {
                out.log.push((when(m.created_at, now), format!("{}: {}", m.from_agent, m.body)));
            }
        }
    }
    Ok(out)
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

/// A name for a new agent, from the pearl it is for.
pub fn agent_name(title: &str, taken: &HashSet<String>) -> String {
    // "SMOODEV-12: Fix the login" is about the login.
    let title = title
        .split_once(':')
        .filter(|(key, _)| !key.contains(' ') && key.contains(|c: char| c.is_ascii_digit()))
        .map_or(title, |(_, rest)| rest);
    let words: Vec<String> = title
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
pub fn start_prompt(card: &Card, said: &str) -> String {
    if card.kind == Kind::Project {
        return crate::project::lead_prompt(&card.id, &card.title, said);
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

/// # Errors
/// Returns an error if a store can't be read, or there is no terminal to draw on.
pub async fn cmd(args: BoardArgs) -> Result<()> {
    let cwd = std::env::current_dir()?;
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

    fn lane(b: &Board, id: &str) -> Lane {
        b.cards.iter().find(|c| c.id == id).unwrap().lane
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
        assert!(d.log.iter().any(|(_, t)| t == "Half way\nNext: the rest"));
        assert!(d.log.iter().any(|(_, t)| t == "Moved to in progress"));
        let d = detail(&pearls, Some(&mail), &loose, Utc::now()).unwrap();
        assert!(d.about.contains("Tidy up") && d.log[0].1 == "bob: tidied");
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
        let prompt = start_prompt(&card(&b, &tasks[1]), "go");
        assert!(prompt.contains(&format!("th project show {project}")), "{prompt}");
        assert!(start_prompt(&card(&b, &project), "go").contains("lead the project"));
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
