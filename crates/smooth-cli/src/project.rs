//! `th project`: one goal that several agents work on, over days if need be.
//!
//! A project is an epic pearl: its tasks are the pearls under it, its notes are
//! its comments, and its documents are kept in [`smooth_pearls::project_store`].
//! One agent leads it. The person follows it on `th board` and answers there.

use std::io::{IsTerminal as _, Read as _};

use anstream::{print, println};
use anyhow::{bail, Context, Result};
use chrono::Utc;
use clap::Subcommand;
use owo_colors::OwoColorize;
use smooth_pearls::team_store::one_line;
use smooth_pearls::{NewPearl, Pearl, PearlStatus, PearlStore, PearlType, PearlUpdate, Priority};

use crate::board::ago;
use crate::project_team::{self, Lineup, Seat};

const NOTES_SHOWN: usize = 10;

#[derive(Subcommand)]
pub enum ProjectCommands {
    /// Start a project: a name, and what it should achieve
    #[command(visible_alias = "create")]
    New {
        #[arg(required = true, num_args = 1..)]
        name: Vec<String>,
        /// What done looks like
        #[arg(long)]
        goal: Option<String>,
    },
    /// List this repo's open projects
    List {
        #[arg(long)]
        json: bool,
    },
    /// Everything an agent needs to work on it: goal, tasks, documents, notes
    Show {
        /// The project, or any pearl in it
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Add a task: a title for a new pearl, or the id of one that exists
    Add {
        id: String,
        #[arg(required = true, num_args = 1..)]
        task: Vec<String>,
    },
    /// Add to the project's log: what happened, was found or decided
    Note {
        id: String,
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// Read a document of the project, or replace it from stdin with --write
    ///
    /// Good ones to have: `plan`, `decisions`. Writing to one that exists needs
    /// `--rev` with the version you read, so nobody's change gets lost.
    Doc {
        id: String,
        /// Leave out to list them
        name: Option<String>,
        /// Replace the document with what is on stdin
        #[arg(long)]
        write: bool,
        /// With --write, the version you read. Without, the version to show
        #[arg(long)]
        rev: Option<i64>,
    },
    /// Start an agent in the background to lead the project
    Start {
        id: String,
        /// claude, codex, opencode or antigravity, with a model and effort if
        /// you like: codex:gpt-6.3-astra@high. Defaults to the project's own
        #[arg(long)]
        on: Option<String>,
        /// What to tell it first
        #[arg(num_args = 0..)]
        say: Vec<String>,
    },
    /// See or choose who works on it: the leader, and helpers it may use
    ///
    /// An agent is written harness, harness:model or harness:model@effort, for
    /// example claude, claude:opus or codex:gpt-6.3-astra@high. A helper costs
    /// nothing until the leader gives it work. Choosing one is your approval, so
    /// only a person can.
    #[command(
        after_help = "Examples:\n  th project team th-123 --template design\n  th project team th-123 --lead claude:claude-opus-5-6@high --helper build=codex:gpt-6.3-astra\n  th project team th-123 --remove review --save-as \"My team\""
    )]
    Team {
        id: String,
        /// Start from a template (th project templates)
        #[arg(long)]
        template: Option<String>,
        /// Who leads
        #[arg(long, value_name = "AGENT")]
        lead: Option<String>,
        /// Add or replace a helper. Repeat for more
        #[arg(long = "helper", value_name = "NAME=AGENT")]
        helpers: Vec<String>,
        #[arg(long, value_name = "NAME")]
        remove: Vec<String>,
        /// Keep this team as a template of your own
        #[arg(long, value_name = "NAME")]
        save_as: Option<String>,
        /// The folder in this repo that they start in. "" for the repo itself
        #[arg(long)]
        dir: Option<std::path::PathBuf>,
        /// Let them trust that folder, so that no harness stops to ask. Files
        /// there can run code: only for code you trust
        #[arg(long)]
        trust: bool,
        #[arg(long, conflicts_with = "trust")]
        no_trust: bool,
    },
    /// Teams to start from, why each one, and your own
    Templates {
        /// Delete one of your own
        #[arg(long, value_name = "NAME")]
        remove: Option<String>,
    },
    /// For the agent that leads it: give a helper a task, starting it if needed
    Ask {
        id: String,
        helper: String,
        #[arg(required = true, num_args = 1..)]
        task: Vec<String>,
        /// The project's task this is
        #[arg(long)]
        pearl: Option<String>,
    },
}

/// What the agent leading a project is asked to do.
pub fn lead_prompt(id: &str, title: &str, said: &str, helpers: &[Seat]) -> String {
    let help = crate::project_team::told_to_lead(id, helpers);
    let said = if said.trim().is_empty() {
        String::new()
    } else {
        format!("\nThey say: {}\n", said.trim())
    };
    format!(
        "Your user wants you to lead the project {id}: {title}\n{said}
Start with: th project show {id}. You are in charge of getting it done:
- Split it into tasks: th project add {id} \"<task>\". Mark one in progress when work on it starts (th pearls update <task> --status in_progress), and close it when it is finished and checked.
{help}
- If you change files, do it in a git worktree of your own, because others may be working in this folder.
- Keep the project's documents true: a plan and the decisions taken (th project doc --help), and log what matters with th project note {id} \"…\". A new agent should be able to carry on from them alone.
- Keep going without checking in. When a decision is your user's, put it on their board with th agent status waiting \"<question>\" and carry on with what doesn't depend on it. Their answer comes as a message."
    )
}

fn open() -> Result<PearlStore> {
    PearlStore::open(&std::env::current_dir()?)
}

fn done(tasks: &[Pearl]) -> usize {
    tasks.iter().filter(|t| t.status == PearlStatus::Closed).count()
}

pub fn create(store: &PearlStore, name: &str, goal: &str) -> Result<Pearl> {
    let name = one_line(name);
    if name.is_empty() {
        bail!("a project needs a name");
    }
    store.create(&NewPearl {
        title: name,
        description: goal.trim().to_string(),
        pearl_type: PearlType::Epic,
        priority: Priority::Medium,
        assigned_to: None,
        parent_id: None,
        labels: vec![],
    })
}

/// Put `task` in the project: an existing pearl by id, else a new one.
fn add(store: &PearlStore, project: &Pearl, task: &str) -> Result<Pearl> {
    let task = one_line(task);
    if let Some(p) = store.get(&task)? {
        if p.pearl_type == PearlType::Epic {
            bail!("{} is a project itself, so it can't be a task of one", p.id);
        }
        return store.update(
            &p.id,
            &PearlUpdate {
                parent_id: Some(Some(project.id.clone())),
                ..PearlUpdate::default()
            },
        );
    }
    if task.starts_with("th-") && !task.contains(' ') {
        bail!("no pearl {task} here");
    }
    store.create(&NewPearl {
        title: task,
        description: String::new(),
        pearl_type: PearlType::Task,
        priority: project.priority,
        assigned_to: None,
        parent_id: Some(project.id.clone()),
        labels: vec![],
    })
}

pub async fn cmd(cmd: Option<ProjectCommands>) -> Result<()> {
    let Some(cmd) = cmd else {
        if crate::agent_session::has_person() {
            return crate::board::cmd(crate::board::BoardArgs::default()).await;
        }
        return list(&open()?, false);
    };
    let store = open()?;
    let me = crate::mail::resolve_handle();
    match cmd {
        ProjectCommands::New { name, goal } => {
            let p = create(&store, &name.join(" "), &goal.unwrap_or_default())?;
            println!("{} started project {}: {}", "✓".green().bold(), p.id.bold(), p.title);
            println!("  have an agent lead it  th project start {}", p.id);
            println!("  add a task yourself    th project add {} \"<task>\"", p.id);
            println!("  follow it              th board");
        }
        ProjectCommands::List { json } => list(&store, json)?,
        ProjectCommands::Show { id, json } => {
            let p = store.project_of(&id)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&to_json(&store, &p)?)?);
            } else {
                print!("{}", describe(&store, &p)?);
            }
        }
        ProjectCommands::Add { id, task } => {
            let project = store.project_of(&id)?;
            let t = add(&store, &project, &task.join(" "))?;
            println!("{} {} is in {}: {}", "✓".green().bold(), t.id.bold(), project.title, t.title);
        }
        ProjectCommands::Note { id, text } => {
            let project = store.project_of(&id)?;
            store.add_comment(&project.id, &format!("{me}: {}", text.join(" ").trim()))?;
            println!("{} noted on {}", "✓".green().bold(), project.title);
        }
        ProjectCommands::Doc { id, name, write, rev } => {
            let project = store.project_of(&id)?;
            let Some(name) = name else {
                if write {
                    bail!("which document? For example: th project doc {} plan --write", project.id);
                }
                let docs = store.docs(&project.id)?;
                if docs.is_empty() {
                    println!("No documents yet. Write one: th project doc {} plan --write < plan.md", project.id);
                }
                for d in docs {
                    println!("{}", doc_line(&d));
                }
                return Ok(());
            };
            if write {
                if std::io::stdin().is_terminal() {
                    bail!("--write takes the new text on stdin: th project doc {} {name} --write < {name}.md", project.id);
                }
                let mut text = String::new();
                std::io::stdin().read_to_string(&mut text).context("read the document from stdin")?;
                let rev = store.write_doc(&project.id, &name, &text, &me, rev)?;
                println!("{} {name} is at version {rev}", "✓".green().bold());
                return Ok(());
            }
            let d = store
                .doc(&project.id, &name, rev)?
                .with_context(|| format!("no such document. See them: th project doc {}", project.id))?;
            // The text alone on stdout, so that it can be edited and written back.
            eprintln!("{} version {} by {}", d.name, d.rev, d.author);
            print!("{}{}", d.content, if d.content.ends_with('\n') { "" } else { "\n" });
        }
        ProjectCommands::Start { id, on, say } => {
            let project = store.project_of(&id)?;
            let mail = crate::mail_backend::Mail::open().await?;
            let mail = mail
                .local()
                .context("starting an agent needs the mailbox on this computer: th agent backend set sqlite")?;
            let team = project_team::of(&store, &project.id)?.unwrap_or_else(crate::project_team::Lineup::usual);
            let lead = on.map_or_else(|| Ok(team.lead.clone()), |on| Seat::parse("lead", &on))?;
            let said = lead_prompt(&project.id, &project.title, &say.join(" "), &team.helpers);
            let name = start(&store, mail, &project, &team, &lead, &said)?;
            println!("{} {} leads {}, on {}", "✓".green().bold(), name.green().bold(), project.title, lead.runs_on());
            println!("  follow it  th board");
            println!("  open it    th resume {name}");
        }
        ProjectCommands::Team {
            id,
            template,
            lead,
            helpers,
            remove,
            save_as,
            dir,
            trust,
            no_trust,
        } => {
            let project = store.project_of(&id)?;
            let now = project_team::of(&store, &project.id)?.unwrap_or_else(crate::project_team::Lineup::usual);
            let models = project_team::models().await;
            let mut new = changed(&store, &models, now.clone(), template.as_deref(), lead.as_deref(), &helpers, &remove)?;
            // Trust was given for the folder that it had.
            new.trust = trust || (new.trust && dir.is_none() && !no_trust);
            new.dir = dir.or(new.dir);
            new.pin(&models);
            if new != now || save_as.is_some() {
                project_team::require_person()?;
                if !crate::agent_session::has_person() {
                    bail!("only a person at a terminal can choose who works on a project");
                }
            }
            if new != now {
                new = project_team::choose(&store, &project, new).await?;
                println!("{} saved who works on {}", "✓".green().bold(), project.title);
            }
            print!("{}", describe_team(&new));
            if let Some(name) = save_as {
                project_team::save_template(&store, &name, &new)?;
                println!("{} saved as the template {}", "✓".green().bold(), name.trim().bold());
            }
        }
        ProjectCommands::Templates { remove: Some(name) } => {
            if !store.remove_team_template(name.trim())? {
                bail!("you have no template '{name}'. The ones that come with th stay");
            }
            println!("{} deleted the template {name}", "✓".green().bold());
        }
        ProjectCommands::Templates { remove: None } => {
            let models = project_team::models().await;
            for t in project_team::templates(&store, &models)? {
                let title = if t.is_mine { "yours".to_string() } else { t.title };
                println!("{}  {}", t.name.bold(), title.dimmed());
                for line in [&t.about, &t.why].into_iter().filter(|l| !l.is_empty()) {
                    println!("  {line}");
                }
                print!("{}", describe_team(&t.team));
                for m in t.team.missing(&models) {
                    println!("  {}", format!("not here: {m}").yellow());
                }
                println!();
            }
            println!("Use one: th project team <project> --template <name>");
        }
        ProjectCommands::Ask { id, helper, task, pearl } => {
            let project = store.project_of(&id)?;
            let mail = crate::mail_backend::Mail::open().await?;
            let mail = crate::agent_session::local(&mail)?;
            let (name, message) = project_team::ask(&store, mail, &project, &helper, &task.join(" "), pearl.as_deref()).await?;
            println!(
                "{} {} has the task{}",
                "✓".green().bold(),
                name.green().bold(),
                crate::mail_delivery::after_send(Some(mail), &name, &message).dimmed()
            );
        }
    }
    Ok(())
}

/// The team after the changes asked for on the command line.
fn changed(
    store: &PearlStore,
    models: &project_team::Models,
    now: Lineup,
    template: Option<&str>,
    lead: Option<&str>,
    helpers: &[String],
    remove: &[String],
) -> Result<Lineup> {
    let mut team = now;
    if let Some(t) = template {
        let t = project_team::template(store, models, t)?;
        (team.lead, team.helpers) = (t.lead, t.helpers);
    }
    if let Some(l) = lead {
        team.lead = Seat::parse("lead", l)?;
    }
    for r in remove {
        let before = team.helpers.len();
        team.helpers.retain(|h| h.role != *r);
        if team.helpers.len() == before {
            bail!("there is no helper '{r}'");
        }
    }
    for h in helpers {
        let (role, on) = h
            .split_once('=')
            .with_context(|| format!("write a helper as name=agent, for example: build=codex. Got '{h}'"))?;
        let mut seat = Seat::parse(role, on)?;
        match team.helpers.iter_mut().find(|h| h.role == seat.role) {
            Some(old) => {
                // It has another engine now, not another job.
                seat.job = std::mem::take(&mut old.job);
                *old = seat;
            }
            None => team.helpers.push(seat),
        }
    }
    Ok(team)
}

fn describe_team(team: &Lineup) -> String {
    let mut out = format!("  {}  {}\n", "leads".dimmed(), team.lead.runs_on());
    for h in &team.helpers {
        let job = if h.job.is_empty() { String::new() } else { format!(" · {}", h.job) };
        out.push_str(&format!("  {}  {}{}\n", h.role.dimmed(), h.runs_on(), job.dimmed()));
    }
    if let Some(d) = &team.dir {
        out.push_str(&format!("  {}  {}\n", "folder".dimmed(), d.display()));
    }
    if team.trust {
        out.push_str(&format!("  {}\n", "they may trust that folder".dimmed()));
    }
    out
}

/// Start an agent to lead `project`, and put it on record as the one who does.
fn start(store: &PearlStore, mail: &smooth_pearls::MailStore, project: &Pearl, team: &Lineup, lead: &Seat, said: &str) -> Result<String> {
    let harness = crate::agent_session::harness_of(&lead.on)?;
    let taken = mail.list_agents()?.into_iter().map(|a| a.name).collect();
    let name = crate::board::agent_name(&project.title, &taken);
    crate::agent_session::start_in_background(mail, &name, &harness, &team.engine(lead), team.place(store.project_root()), said)?;
    claim(store, &project.id, &name)?;
    Ok(name)
}

/// Record who is on a pearl, so that nobody else picks it up.
pub fn claim(store: &PearlStore, id: &str, agent: &str) -> Result<()> {
    store.update(
        id,
        &PearlUpdate {
            status: Some(PearlStatus::InProgress),
            assigned_to: Some(Some(agent.to_string())),
            ..PearlUpdate::default()
        },
    )?;
    Ok(())
}

fn list(store: &PearlStore, json: bool) -> Result<()> {
    let projects = store.open_projects()?;
    if json {
        let rows = projects.iter().map(|p| to_json(store, p)).collect::<Result<Vec<_>>>()?;
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    if projects.is_empty() {
        println!("No projects here yet. Start one: th project new \"<name>\" --goal \"<what done looks like>\"");
    }
    for p in projects {
        let tasks = store.project_tasks(&p.id)?;
        let led = p.assigned_to.as_ref().map_or_else(String::new, |a| format!(" · led by {a}"));
        println!(
            "{}  {}  {}",
            p.id.bold(),
            p.title,
            format!("{}/{} tasks{led} · {}", done(&tasks), tasks.len(), ago(p.updated_at, Utc::now())).dimmed()
        );
    }
    Ok(())
}

fn doc_line(d: &smooth_pearls::ProjectDoc) -> String {
    format!("{}  version {} by {}, {} ago", d.name, d.rev, d.author, ago(d.updated_at, Utc::now()))
}

fn notes(store: &PearlStore, id: &str) -> Result<Vec<smooth_pearls::PearlComment>> {
    let mut all = store.get_comments(id)?;
    all.retain(|c| !crate::pearls_handoff::is_checkpoint_comment(c));
    Ok(all)
}

fn to_json(store: &PearlStore, p: &Pearl) -> Result<serde_json::Value> {
    Ok(serde_json::json!({
        "id": p.id,
        "name": p.title,
        "goal": p.description,
        "status": p.status,
        "lead": p.assigned_to,
        "team": project_team::of(store, &p.id)?,
        "tasks": store.project_tasks(&p.id)?.iter().map(|t| serde_json::json!({
            "id": t.id, "title": t.title, "status": t.status, "assigned_to": t.assigned_to,
        })).collect::<Vec<_>>(),
        "docs": store.docs(&p.id)?,
        "notes": notes(store, &p.id)?.iter().map(|c| serde_json::json!({"at": c.created_at, "text": c.content})).collect::<Vec<_>>(),
    }))
}

fn describe(store: &PearlStore, p: &Pearl) -> Result<String> {
    use std::fmt::Write as _;
    let mut out = format!("{} {}\n", p.title.bold(), format!("({}, {})", p.id, p.status).dimmed());
    if let Some(a) = &p.assigned_to {
        writeln!(out, "Led by {a}")?;
    }
    if !p.description.is_empty() {
        writeln!(out, "\n{}", p.description)?;
    }
    if let Some(team) = project_team::of(store, &p.id)?.filter(|t| !t.helpers.is_empty()) {
        writeln!(out, "\n{} (the leader gives them work: th project ask --help)", "Helpers".bold())?;
        for h in &team.helpers {
            writeln!(out, "  {} · {}", h.role, h.runs_on())?;
        }
    }
    let tasks = store.project_tasks(&p.id)?;
    writeln!(out, "\n{} {}/{} done", "Tasks".bold(), done(&tasks), tasks.len())?;
    for t in &tasks {
        let who = t.assigned_to.as_ref().map_or_else(String::new, |a| format!(" · {a}"));
        writeln!(out, "  {} {} {}{}", t.status, t.id, t.title, who.dimmed())?;
    }
    let docs = store.docs(&p.id)?;
    if !docs.is_empty() {
        writeln!(out, "\n{} (read one: th project doc {} <name>)", "Documents".bold(), p.id)?;
        for d in &docs {
            writeln!(out, "  {}", doc_line(d))?;
        }
    }
    let notes = notes(store, &p.id)?;
    if !notes.is_empty() {
        let hidden = notes.len().saturating_sub(NOTES_SHOWN);
        let more = if hidden > 0 {
            format!(" (last {NOTES_SHOWN} of {})", notes.len())
        } else {
            String::new()
        };
        writeln!(out, "\n{}{more}", "Notes".bold())?;
        for c in &notes[hidden..] {
            writeln!(out, "  {} {}", format!("{} ago", ago(c.created_at, Utc::now())).dimmed(), c.content)?;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, PearlStore) {
        let tmp = tempfile::tempdir().unwrap();
        let s = PearlStore::open_with_db(&tmp.path().join("p.db"), tmp.path()).unwrap();
        (tmp, s)
    }

    #[test]
    fn a_new_agent_can_carry_on_from_what_show_prints() {
        let (_t, s) = store();
        let p = create(&s, "Faster\nlogin", "Under one second").unwrap();
        assert_eq!(p.title, "Faster login");
        assert!(create(&s, " ", "").is_err());
        let a = add(&s, &p, "Measure it").unwrap();
        let old = s
            .create(&NewPearl {
                title: "Old".into(),
                description: String::new(),
                pearl_type: PearlType::Bug,
                priority: Priority::High,
                assigned_to: None,
                parent_id: None,
                labels: vec![],
            })
            .unwrap();
        assert_eq!(add(&s, &p, &old.id).unwrap().parent_id.as_ref(), Some(&p.id));
        assert!(add(&s, &p, "th-nope").is_err(), "a mistyped id is not a title");
        assert!(add(&s, &p, &p.id).is_err());
        s.close(&[&a.id]).unwrap();
        claim(&s, &old.id, "bob").unwrap();
        s.write_doc(&p.id, "plan", "# Plan", "ann", None).unwrap();
        for i in 0..12 {
            s.add_comment(&p.id, &format!("ann: note {i}")).unwrap();
        }
        let text = anstream::adapter::strip_str(&describe(&s, &p).unwrap()).to_string();
        for want in [
            "Under one second",
            "1/2 done",
            "Measure it",
            "Old · bob",
            "plan  version 1 by ann",
            "last 10 of 12",
            "ann: note 11",
        ] {
            assert!(text.contains(want), "missing {want:?} in\n{text}");
        }
        assert!(!text.contains("ann: note 1\n"));
        let json = to_json(&s, &p).unwrap();
        assert_eq!(
            (json["tasks"].as_array().unwrap().len(), json["docs"][0]["content"].as_str()),
            (2, Some("# Plan"))
        );
    }

    #[test]
    fn the_lead_is_told_what_was_said() {
        let p = lead_prompt("th-1", "Login", " go ", &[]);
        assert!(p.contains("They say: go\n") && p.contains("th project show th-1"));
        assert!(!lead_prompt("th-1", "Login", "", &[]).contains("They say"));
    }

    #[test]
    fn a_team_changes_only_where_asked() {
        let (_t, s) = store();
        let edit = |now: Lineup, t: Option<&str>, lead: Option<&str>, add: &[&str], remove: &[&str]| {
            let own = |l: &[&str]| l.iter().map(ToString::to_string).collect::<Vec<_>>();
            changed(&s, &project_team::Models::default(), now, t, lead, &own(add), &own(remove))
        };
        let same = edit(Lineup::default(), None, None, &[], &[]).unwrap();
        assert_eq!(same, Lineup::default(), "looking changes nothing");
        let t = edit(
            Lineup::default(),
            Some("design"),
            Some("codex"),
            &["design=claude:opus", "docs=claude"],
            &["design-2"],
        )
        .unwrap();
        assert_eq!(t.lead.on, "codex");
        let roles: Vec<_> = t.helpers.iter().map(|h| (h.role.as_str(), h.on.as_str())).collect();
        assert_eq!(roles, [("design", "claude"), ("docs", "claude")]);
        assert!(t.helpers[0].job.contains("your own version"), "a new engine keeps its job");
        assert!(edit(t.clone(), None, None, &[], &["nobody"]).is_err());
        assert!(edit(t.clone(), None, None, &["claude"], &[]).is_err());
        assert!(edit(t, Some("nope"), None, &[], &[]).is_err());
    }
}
