//! `th team`: one agent leads others on shared work, once the person says so.
//!
//! The leader proposes a goal and members, the person approves them in their own
//! terminal, and from then on a task sent with `th team assign` reaches its
//! member with that approval attached (see [`crate::mail_delivery`]).

use std::fmt::Write as _;
use std::io::IsTerminal as _;

use anstream::println;
use anyhow::{bail, Context, Result};
use clap::Subcommand;
use owo_colors::OwoColorize;
use smooth_pearls::team_store::one_line;
use smooth_pearls::{AgentStatus, MailStore, MessageKind, Team, TeamMember, TeamTask};

use crate::mail::{current_session_id, resolve_handle};
use crate::mail_backend::Mail;

#[derive(Subcommand)]
pub enum TeamCommands {
    /// Propose a team that this session leads. Your user approves it once with
    /// `th team approve`; after that you can give its members work.
    Start {
        /// What the team is for. The approval covers work that serves this.
        #[arg(required = true, num_args = 1..)]
        goal: Vec<String>,
        /// An agent to include, by name (`th msg agents`). Repeat for more.
        #[arg(long = "member", short = 'm')]
        members: Vec<String>,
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

pub async fn cmd_team(cmd: TeamCommands) -> Result<()> {
    let mail = Mail::open().await?;
    let Some(store) = mail.local() else {
        bail!("teams need the mailbox on this machine: th agent backend set sqlite");
    };
    let session = current_session_id();
    match cmd {
        TeamCommands::Start { goal, members } => {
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
                println!("No teams. Ask an agent to lead one, or see: th team start --help");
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
