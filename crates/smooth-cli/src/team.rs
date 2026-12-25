//! `th team`: one agent leads others on shared work, once the person says so.
//!
//! The leader proposes a goal and members, the person approves them in their own
//! terminal, and from then on a task sent with `th team assign` reaches its
//! member with that approval attached (see [`crate::mail_delivery`]).

use std::fmt::Write as _;
use std::io::IsTerminal as _;

use anstream::{print, println};
use anyhow::{bail, Context, Result};
use clap::Subcommand;
use owo_colors::OwoColorize;
use smooth_pearls::team_store::one_line;
use smooth_pearls::{AgentStatus, MailStore, MessageKind, Pearl, PearlStore, Team, TeamMember, TeamTask};

use crate::agent_session;
use crate::mail::{current_session_id, resolve_handle};
use crate::mail_backend::Mail;
use crate::mail_roster::Dirs;
use crate::team_screen::{self, Plan};

#[derive(Subcommand)]
pub enum TeamCommands {
    /// Start a team on a screen: type the goal, pick agents or add new ones, and
    /// choose who leads. The same as `th team` on its own. Run by an agent in
    /// cmux, it opens the screen for its user in a new pane.
    New {
        /// Suggest this agent as the leader.
        #[arg(long)]
        leader: Option<String>,
        /// The project it is for (`th project list`).
        #[arg(long)]
        project: Option<String>,
    },
    /// For an agent: propose a team that this session leads. Your user approves it once with
    /// `th team approve`; after that you can give its members work.
    Start {
        /// What the team is for. The approval covers work that serves this.
        #[arg(required = true, num_args = 1..)]
        goal: Vec<String>,
        /// An agent to include, by name (`th msg agents`). Repeat for more.
        #[arg(long = "member", short = 'm')]
        members: Vec<String>,
        /// The project it is for (`th project list`).
        #[arg(long)]
        project: Option<String>,
    },
    /// Propose more members. They need your user's approval too.
    Add {
        #[arg(required = true)]
        members: Vec<String>,
    },
    /// Approve a team and its members. Only a person can, in a terminal.
    Approve {
        /// The team id. Not needed when only one is waiting.
        id: Option<String>,
    },
    /// Give a member a task. Leader only.
    Assign {
        member: String,
        #[arg(required = true, num_args = 1..)]
        task: Vec<String>,
        /// The pearl this task is tracked on.
        #[arg(long)]
        pearl: Option<String>,
    },
    /// Show a team: its members, their tasks, and what came back.
    #[command(visible_alias = "show")]
    Status {
        /// The team id. Defaults to the team you lead, else every open team.
        id: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// End a team. Its members go back to answering only to your user.
    End {
        /// The team id. Defaults to the team you lead.
        id: Option<String>,
    },
}

const NOT_IN_A_SESSION: &str = "only an agent session can lead a team. Ask your agent to start one, for example: \"lead a team with <agent> to …\"";

pub async fn cmd_team(cmd: Option<TeamCommands>) -> Result<()> {
    let cmd = cmd.unwrap_or(TeamCommands::New { leader: None, project: None });
    let mail = Mail::open().await?;
    let Some(store) = mail.local() else {
        bail!("teams need the mailbox on this machine: th agent backend set sqlite");
    };
    let session = current_session_id();
    match cmd {
        TeamCommands::New { leader, project } => return new_team(&mail, store, leader, project).await,
        TeamCommands::Start { goal, members, project } => {
            let project = project.map(|p| known_project(&p)).transpose()?;
            let session = session.context(NOT_IN_A_SESSION)?;
            // Resolve everyone first, so a typo doesn't leave half a team.
            let members = members.iter().map(|m| store.resolve_recipient(m)).collect::<Result<Vec<_>>>()?;
            if let Some(m) = members.iter().find(|m| !matches!(store.session_of(m), Ok(Some(_)))) {
                bail!("'{m}' is not a running agent session, so it can't join a team");
            }
            let me = resolve_handle();
            if store.session_of(&me)?.as_deref() != Some(session.as_str()) {
                bail!("'{me}' is not registered to this session. Run: th agent whoami");
            }
            let team = store.create_team(&me, &session, &goal.join(" "))?;
            if let Some(p) = &project {
                store.set_team_project(&team.id, &p.id)?;
            }
            for m in &members {
                store.add_team_member(&team, m)?;
            }
            println!("{} proposed {}: {}", "✓".green().bold(), team.id.bold(), team.goal);
            println!("{}", ask_for_approval(&team));
        }
        TeamCommands::Add { members } => {
            let team = led(store, session.as_deref())?;
            for m in &members {
                let m = store.resolve_recipient(m)?;
                store.add_team_member(&team, &m)?;
                println!("{} proposed {} for {}", "✓".green().bold(), m.green(), team.id);
            }
            println!("{}", ask_for_approval(&team));
        }
        TeamCommands::Approve { id } => {
            require_a_person(session.is_some(), std::io::stdin().is_terminal() && std::io::stdout().is_terminal())?;
            approve(store, id)?;
        }
        TeamCommands::Assign { member, task, pearl } => {
            let session = session.context(NOT_IN_A_SESSION)?;
            let to = store.resolve_recipient(&member)?;
            let id = store.send_team_task(&session, &to, &task.join(" "), pearl.as_deref())?;
            if let Some(p) = &pearl {
                // Only for the board: the task itself has been sent.
                let _ = PearlStore::open(&std::env::current_dir()?).and_then(|s| crate::project::claim(&s, p, &to));
            }
            println!(
                "{} gave {} a task {}{}",
                "✓".green().bold(),
                to.green(),
                id.dimmed(),
                crate::mail_delivery::after_send(Some(store), &to, &id).dimmed()
            );
        }
        TeamCommands::Status { id, json } => {
            let teams = match (id, session) {
                (Some(id), _) => vec![known(store, &id)?],
                (None, Some(s)) => store.team_led_by(&s)?.map_or_else(|| store.open_teams(), |t| Ok(vec![t]))?,
                (None, None) => store.open_teams()?,
            };
            if json {
                let rows = teams.iter().map(|t| to_json(store, t)).collect::<Result<Vec<_>>>()?;
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else if teams.is_empty() {
                println!("No teams. Start one: th team");
            } else {
                for t in &teams {
                    print!("{}", describe(store, t)?);
                }
            }
        }
        TeamCommands::End { id } => {
            let team = match id {
                Some(id) => known(store, &id)?,
                None => led(store, session.as_deref())?,
            };
            // A member can't dissolve the team it works for.
            if session.as_ref().is_some_and(|s| *s != team.leader_session) {
                bail!("only {} or your user can end {}", team.leader, team.id);
            }
            if team.ended_at.is_some() {
                bail!("{} has already ended", team.id);
            }
            store.end_team(&team.id)?;
            let note = format!("{} has ended. Finish or stop what you are doing for it as your own user prefers.", team.id);
            for m in store.team_members(&team.id)?.iter().filter(|m| m.approved_at.is_some()) {
                tell(store, &team.leader, &m.agent, &note)?;
            }
            println!("{} ended {}", "✓".green().bold(), team.id);
        }
    }
    Ok(())
}

// ── Starting one from the screen ──────────────────────────────────────

/// How long a new agent gets to start. Codex and Antigravity may first ask the
/// person something.
const START_SECS: u64 = 120;

pub const MEMBER_PROMPT: &str = "Your user started you as a member of a team. Its leader will send you a task as agent mail, and th will confirm that your user approved it. Do nothing until then: just say you are ready. When a task has you change files, make your own git worktree first, because others may be working in this folder.";
const LEADER_PROMPT: &str = "Your user is starting a team and wants you to lead it. In a moment you get an agent mail message with the goal and the members, which th confirms is from your user. Do nothing until then: just say you are ready.";

fn known_project(id: &str) -> Result<Pearl> {
    PearlStore::open(&std::env::current_dir()?)?.project_of(id)
}

async fn new_team(mail: &Mail, store: &MailStore, leader: Option<String>, project: Option<String>) -> Result<()> {
    let project = project.map(|p| known_project(&p)).transpose()?;
    if !agent_session::has_person() {
        let mut args = vec!["team", "new"];
        if let Some(l) = &leader {
            args.extend(["--leader", l]);
        }
        if let Some(p) = &project {
            args.extend(["--project", &p.id]);
        }
        if agent_session::open_for_person(&args)? {
            println!("The team screen is open in a pane beside this one. It's for your user to fill in, not for you.");
            return Ok(());
        }
        bail!("this opens a screen for a person. Ask your user to run `th team` in a terminal, or propose a team yourself: th team start --help");
    }
    let r = crate::mail_roster::roster(mail, &resolve_handle(), &Dirs::real()).await?;
    let harnesses = ["claude", "codex", "opencode", "antigravity"]
        .into_iter()
        .filter(|h| agent_session::harness_of(h).and_then(|m| agent_session::installed(&m)).is_ok())
        .collect();
    let dir = std::env::current_dir()?;
    let taken = store.list_agents()?.into_iter().map(|a| a.name).collect();
    let leader = leader.or_else(|| project.as_ref().and_then(|p| p.assigned_to.clone()));
    let goal = project.as_ref().map_or("", |p| p.title.as_str());
    match team_screen::run(r.agents, harnesses, taken, &dir, leader.as_deref(), goal)? {
        Some(plan) => launch(store, &plan, dir, project.as_ref()).await,
        None => Ok(()),
    }
}

/// The person pressed start with all of this in front of them: that is the approval.
async fn launch(store: &MailStore, plan: &Plan, dir: std::path::PathBuf, project: Option<&Pearl>) -> Result<()> {
    // Before anything starts, so that a refusal leaves nothing behind.
    for p in plan.everyone() {
        if let Some(s) = &p.session {
            if store.session_of(&p.name)?.as_ref() != Some(s) {
                bail!("{} changed while you were choosing. Try again: th team", p.name);
            }
        }
    }
    if let Some(t) = plan.leader.session.as_deref().map(|s| store.team_led_by(s)).transpose()?.flatten() {
        bail!("{} already leads {} ({}). End that first: th team end {}", plan.leader.name, t.id, t.goal, t.id);
    }

    for p in plan.everyone().filter(|p| p.session.is_none()) {
        let harness = agent_session::harness_of(&p.harness)?;
        let prompt = if p.name == plan.leader.name { LEADER_PROMPT } else { MEMBER_PROMPT };
        let started = agent_session::start_in_background(store, &p.name, &harness, &agent_session::Engine::default(), dir.clone(), prompt)
            .with_context(|| format!("start {}. The agents started before it are still running (th resume)", p.name))?;
        println!("{} started {} on {}", "✓".green().bold(), p.name.green().bold(), agent_session::label(&harness));
        agent_session::show_pane(&p.name, &started.terminal, false);
    }
    let late = wait_for(store, plan).await?;
    let Some(session) = store.session_of(&plan.leader.name)? else {
        bail!(
            "{0} has not started, so there is no team yet. See what it wants: th resume {0}",
            plan.leader.name
        );
    };

    let team = store.create_team(&plan.leader.name, &session, &plan.goal)?;
    if let Some(p) = project {
        store.set_team_project(&team.id, &p.id)?;
    }
    for m in plan.members.iter().filter(|m| !late.contains(&m.name)) {
        store.add_team_member(&team, &m.name)?;
    }
    let members = store.team_members(&team.id)?;
    if members.is_empty() {
        store.end_team(&team.id)?;
        bail!(
            "none of the members has started, so there is no team yet. See what they want: th resume {}",
            late.join(", th resume ")
        );
    }
    store.approve_team(&team.id, &members)?;
    let id = store.send_kickoff(&team, &resolve_handle(), &kickoff(&team, &members, &late, project))?;
    let note = crate::mail_delivery::after_send(Some(store), &team.leader, &id);
    println!(
        "{} {} is going, led by {}{}",
        "✓".green().bold(),
        team.id.bold(),
        team.leader.green(),
        note.dimmed()
    );
    for n in &late {
        println!(
            "  {} is not in it yet: it hasn't started. Open it with th resume {n}, then ask {} to add it.",
            n.yellow(),
            team.leader
        );
    }
    println!("  follow it        th team status");
    println!("  open the leader  th resume {}", team.leader);
    println!("  end it           th team end {}", team.id);
    Ok(())
}

/// Wait until every new agent has its name. Returns those that still don't.
async fn wait_for(store: &MailStore, plan: &Plan) -> Result<Vec<String>> {
    let new: Vec<&str> = plan.everyone().filter(|p| p.session.is_none()).map(|p| p.name.as_str()).collect();
    for second in 0..=START_SECS {
        let mut late = Vec::new();
        for n in &new {
            if store.session_of(n)?.is_none() {
                late.push((*n).to_string());
            }
        }
        if late.is_empty() || second == START_SECS {
            return Ok(late);
        }
        if second == 10 {
            println!(
                "Waiting for {}. It may be asking you something. In another terminal: th resume {}",
                late.join(", "),
                late[0]
            );
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    Ok(Vec::new())
}

fn kickoff(team: &Team, members: &[TeamMember], late: &[String], project: Option<&Pearl>) -> String {
    let names = members.iter().map(|m| m.agent.as_str()).collect::<Vec<_>>().join(", ");
    let late = if late.is_empty() {
        String::new()
    } else {
        format!(" Not started yet, so not in the team: {}.", late.join(", "))
    };
    let project = project.map_or_else(String::new, |p| format!("\n\n{}", crate::project::lead_prompt(&p.id, &p.title, "", &[])));
    format!(
        "Lead {} for me. Goal: {}\nMembers, already approved: {names}.{late}\nUse the lead-team skill: see what each is doing (th msg agents), split the work, and hand it out with th team assign <member> \"<task>\". You don't need th team start or approve.{project}",
        team.id, team.goal
    )
}

fn led(store: &MailStore, session: Option<&str>) -> Result<Team> {
    let session = session.context("which team? Pass its id (th team status lists them)")?;
    store
        .team_led_by(session)?
        .context("this session leads no team. Start one: th team start \"<goal>\" --member <agent>")
}

fn known(store: &MailStore, id: &str) -> Result<Team> {
    store.get_team(id)?.with_context(|| format!("no team {id}"))
}

fn tell(store: &MailStore, from: &str, to: &str, body: &str) -> Result<()> {
    let id = store.send(from, to, body, MessageKind::Note, 0, None)?;
    let _ = crate::mail_delivery::after_send(Some(store), to, &id);
    Ok(())
}

fn ask_for_approval(team: &Team) -> String {
    format!(
        "Nobody can be given work yet. Ask your user to run this in their own terminal:\n\n    th team approve {}\n\nYou can't run it for them. You'll get a message when they have.",
        team.id
    )
}

/// An agent approving its own team would make the approval worthless. This
/// stops mistakes, not a determined program: anything running as this user
/// could edit the mailbox file itself.
fn require_a_person(in_agent_session: bool, has_terminal: bool) -> Result<()> {
    if in_agent_session {
        bail!("approving a team is up to a person. Ask your user to run this in their own terminal");
    }
    if !has_terminal {
        bail!("approving a team needs a terminal, so that a person can read it first");
    }
    Ok(())
}

fn approve(store: &MailStore, id: Option<String>) -> Result<()> {
    let team = if let Some(id) = id {
        known(store, &id)?
    } else {
        let mut waiting = Vec::new();
        for t in store.open_teams()? {
            if store.team_members(&t.id)?.iter().any(|m| m.approved_at.is_none()) {
                waiting.push(t);
            }
        }
        match waiting.len() {
            0 => bail!("no team is waiting for approval"),
            1 => waiting.remove(0),
            _ => bail!(
                "several teams are waiting. Pick one:\n{}",
                waiting.iter().fold(String::new(), |mut s, t| {
                    let _ = writeln!(s, "  th team approve {}   {}", t.id, t.goal);
                    s
                })
            ),
        }
    };
    let shown: Vec<TeamMember> = store.team_members(&team.id)?.into_iter().filter(|m| m.approved_at.is_none()).collect();
    if shown.is_empty() {
        println!("Nobody in {} is waiting for approval.", team.id);
        return Ok(());
    }
    println!("{}", format!("{} wants to lead a team", one_line(&team.leader)).bold());
    println!("  Goal     {}", team.goal);
    println!("  Repo     {}", team.repo.as_deref().unwrap_or("(none)"));
    for (i, m) in shown.iter().enumerate() {
        let a = store.get_agent(&m.agent)?;
        let what = a.as_ref().map_or_else(String::new, |a| {
            one_line(&format!(
                "{} · {}{}",
                a.harness,
                a.worktree.as_deref().unwrap_or("?"),
                a.task.as_ref().map_or_else(String::new, |t| format!(" · {t}"))
            ))
        });
        println!(
            "  {} {}  {}",
            if i == 0 { "Members " } else { "        " },
            one_line(&m.agent).green(),
            what.dimmed()
        );
    }
    println!();
    println!(
        "If you approve, {} can give these agents work towards this goal without asking you each time.",
        team.leader
    );
    println!("They still ask you before they merge, deploy, publish, spend, delete, or change permissions.");
    println!("Each agent keeps its own permission prompts. Take it back any time: th team end {}", team.id);
    println!();
    let yes = dialoguer::Confirm::new().with_prompt("Approve this team?").default(false).interact()?;
    if !yes {
        println!("Not approved. Nothing changed.");
        return Ok(());
    }
    store.approve_team(&team.id, &shown)?;
    let names = shown.iter().map(|m| m.agent.as_str()).collect::<Vec<_>>().join(", ");
    let me = resolve_handle();
    tell(
        store,
        &me,
        &team.leader,
        &format!("{} is approved for: {names}. Hand out work with: th team assign <member> \"<task>\"", team.id),
    )?;
    println!("{} approved {names}. {} has been told.", "✓".green().bold(), team.leader);
    Ok(())
}

/// Where a member stands: what matters is whether the leader has to act.
fn standing(member: &TeamMember, status: Option<AgentStatus>, open_tasks: usize) -> &'static str {
    match (member.approved_at, status, open_tasks) {
        (None, ..) => "waiting for your user's approval",
        (_, None | Some(AgentStatus::Offline), _) => "offline",
        (_, _, 0) => "free",
        (_, Some(AgentStatus::Waiting), _) => "blocked, waiting on someone",
        _ => "has a task",
    }
}

fn describe(store: &MailStore, team: &Team) -> Result<String> {
    let mut out = String::new();
    let ended = if team.ended_at.is_some() { "  (ended)" } else { "" };
    writeln!(out, "{}  {}{ended}", team.id.bold(), team.goal)?;
    writeln!(out, "  led by {}", team.leader.green())?;
    let tasks = store.team_tasks(&team.id)?;
    let _ = store.reap();
    for m in store.team_members(&team.id)? {
        let theirs: Vec<&TeamTask> = tasks.iter().filter(|t| t.task.to_agent == m.agent).collect();
        let open = theirs.iter().filter(|t| t.result.is_none()).count();
        let status = store.get_agent(&m.agent)?.map(|a| a.status);
        writeln!(out, "\n  {}  {}", m.agent.green(), standing(&m, status, open).dimmed())?;
        for t in theirs {
            let pearl = t.pearl.as_ref().map_or_else(String::new, |p| format!(" [{p}]"));
            let mark = if t.result.is_some() { "✓" } else { "…" };
            writeln!(out, "    {mark} {}{pearl}  {}", first_line(&t.task.body), t.task.id.dimmed())?;
            if let Some(r) = &t.result {
                writeln!(out, "      → {}", first_line(&r.body))?;
            }
        }
    }
    writeln!(out)?;
    Ok(out)
}

fn to_json(store: &MailStore, team: &Team) -> Result<serde_json::Value> {
    let mut v = serde_json::to_value(team)?;
    v["members"] = serde_json::to_value(store.team_members(&team.id)?)?;
    v["tasks"] = serde_json::to_value(store.team_tasks(&team.id)?)?;
    Ok(v)
}

fn first_line(s: &str) -> String {
    let line = s.lines().find(|l| !l.trim().is_empty()).unwrap_or_default().trim();
    match line.char_indices().nth(90) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn store() -> (tempfile::TempDir, MailStore) {
        let tmp = tempfile::TempDir::new().unwrap();
        let s = MailStore::open(&tmp.path().join("mail.db")).unwrap();
        for a in ["lead", "ann"] {
            s.register(a, "shell", None, Path::new(".")).unwrap();
            s.set_session(a, &format!("s-{a}")).unwrap();
        }
        (tmp, s)
    }

    #[test]
    fn only_a_person_at_a_terminal_can_approve() {
        assert!(require_a_person(false, true).is_ok());
        for (agent, tty) in [(true, true), (true, false), (false, false)] {
            assert!(require_a_person(agent, tty).is_err(), "agent={agent} tty={tty}");
        }
    }

    #[test]
    fn status_shows_who_is_free_and_what_came_back() {
        let (_t, s) = store();
        let team = s.create_team("lead", "s-lead", "Ship it").unwrap();
        s.add_team_member(&team, "ann").unwrap();
        assert!(describe(&s, &team).unwrap().contains("waiting for your user's approval"));
        s.approve_team(&team.id, &s.team_members(&team.id).unwrap()).unwrap();
        assert!(describe(&s, &team).unwrap().contains("free"));
        let id = s.send_team_task("s-lead", "ann", "write tests\nwith detail", Some("th-1")).unwrap();
        let text = describe(&s, &team).unwrap();
        assert!(
            text.contains("has a task") && text.contains("write tests [th-1]") && !text.contains("with detail"),
            "{text}"
        );
        s.send("ann", "lead", "all green", MessageKind::Result, 0, Some(&id)).unwrap();
        let text = describe(&s, &team).unwrap();
        assert!(text.contains("free") && text.contains("→ all green"), "{text}");
        let j = to_json(&s, &team).unwrap();
        assert_eq!(j["tasks"][0]["result"]["body"], "all green");
        assert!(j.get("leader_session").is_none(), "session ids stay internal");
    }

    #[test]
    fn a_long_line_is_cut_on_a_character() {
        assert_eq!(first_line("\n  hi \nthere"), "hi");
        assert_eq!(first_line(&"é".repeat(200)).chars().count(), 91);
        assert_eq!(first_line(""), "");
    }
}
