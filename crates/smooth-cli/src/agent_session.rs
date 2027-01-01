//! `th spawn` and `th resume`: start a named agent on any harness, and open it
//! again by that name.
//!
//! No daemon: a person's terminal becomes the agent, and an agent (which has no
//! terminal to give) starts it in the background, in a terminal of its own
//! (see [`crate::agent_terminal`]), where `th resume` finds it. Claude Code and `OpenCode` accept a session id up front, so their
//! name is on record before they start. Codex and Antigravity choose their own;
//! they get a single-use token and claim the name in their first hook.

use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anstream::println;
use anyhow::{bail, Context, Result};
use owo_colors::OwoColorize;
use smooth_flow::harness::{render_argv, Manifest, Registry, Vars};
use smooth_pearls::{MailAgent, MailStore};

use crate::agent_terminal::{self, Window};
use crate::mail::{current_session_id, session_state_dir, SESSION_ID_VARS};
use crate::mail_backend::Mail;
use crate::mail_delivery::is_safe_id;
use crate::mail_roster::{commands, is_harness, with_closed, Dirs};

/// Carries the token to a harness that picks its own session id.
pub const TOKEN_VAR: &str = "TH_SPAWN_TOKEN";
const REOPENED: &str = "This session was reopened in the background so that other agents can reach it. Say \"ready\" and wait for a message.";
/// Says which session a process belongs to. A new agent must not inherit it.
const OUTER_SESSION_VARS: [&str; 22] = [
    agent_terminal::TERMINAL_VAR,
    "SMOOTH_AGENT_HANDLE",
    "SMOOTH_AGENT",
    "SMOOTH_AGENT_PID",
    "SMOOTH_SESSION",
    "SMOOTH_HARNESS",
    "CLAUDECODE",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_CHILD_NOTES_DIR",
    "CLAUDE_CODE_STARTER_READS_FOLDER_SETTINGS",
    "CLAUDE_CODE_SSE_PORT",
    "AI_AGENT",
    "CODEX_SANDBOX",
    "CODEX_SANDBOX_NETWORK_DISABLED",
];
/// Describes the terminal that the starter is in, or how a harness runs the
/// commands of its agent. A background agent has a terminal of its own.
const OUTER_TERMINAL_VARS: [&str; 17] = [
    "TERM",
    "TERM_PROGRAM",
    "TERM_PROGRAM_VERSION",
    "TERM_SESSION_ID",
    "TERMINFO",
    "COLORTERM",
    "NO_COLOR",
    "FORCE_COLOR",
    "COLUMNS",
    "LINES",
    "TMUX",
    "TMUX_PANE",
    "GIT_EDITOR",
    "GIT_PAGER",
    "GH_PAGER",
    "PAGER",
    "VTE_VERSION",
];
const OUTER_TERMINAL_PREFIXES: [&str; 4] = ["CMUX_", "GHOSTTY_", "KITTY_", "ITERM_"];

/// Every effort th passes on. Codex and Claude Code have a few of their own on
/// top, which start whole teams of agents.
pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// The model and effort an agent runs with. Empty: as its harness is set up.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Engine {
    pub model: Option<String>,
    pub effort: Option<String>,
    /// The person said that agents may trust the folder this one starts in.
    pub trust: bool,
}

impl Engine {
    /// # Errors
    /// Returns an error for a value that could pass for an option, or an effort
    /// this harness can't be given.
    pub fn check(&self, on: &str) -> Result<()> {
        let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_./:[]".contains(c);
        if let Some(m) = self.model.as_ref().filter(|m| m.is_empty() || m.starts_with('-') || !m.chars().all(is_plain)) {
            bail!("'{m}' can't be a model name");
        }
        match &self.effort {
            Some(_) if on == "opencode" => bail!("OpenCode can't be told an effort. Leave it out"),
            Some(e) if !EFFORTS.contains(&e.as_str()) => bail!("no effort '{e}'. Choose {}", EFFORTS.join(", ")),
            _ => Ok(()),
        }
    }

    /// Say that the person trusts `dir`, for this run only. Claude Code has no
    /// option for it: see [`answer_trust`]. `OpenCode` never asks.
    fn trust_args(&self, on: &str, dir: &Path) -> Vec<String> {
        let dir = dir.display().to_string();
        match on {
            _ if !self.trust => vec![],
            // A path has dots, which would split a dotted key.
            "codex" => vec!["-c".into(), format!("projects={{{}={{trust_level=\"trusted\"}}}}", serde_json::json!(dir))],
            "antigravity" => vec!["--settings".into(), serde_json::json!({ "trustedWorkspaces": [dir] }).to_string()],
            _ => vec![],
        }
    }

    /// This engine for an agent that starts in `dir`: the person may have said
    /// in the settings that agents can trust that folder.
    fn starting_in(&self, dir: &Path) -> Self {
        let mut engine = self.clone();
        engine.trust = engine.trust || is_trusted(dir, &trusted_folders());
        engine
    }

    fn effort_args(&self, on: &str) -> Vec<String> {
        match (&self.effort, on) {
            (None, _) | (_, "opencode") => vec![],
            // Codex takes --effort only for runs without a screen.
            (Some(e), "codex") => vec!["-c".into(), format!("model_reasoning_effort={e}")],
            (Some(e), _) => vec!["--effort".into(), e.clone()],
        }
    }

    /// For a harness that is opened again, whose template has no model.
    fn resume_args(&self, on: &str) -> Vec<String> {
        let model = self.model.iter().flat_map(|m| ["--model".to_string(), m.clone()]);
        model.chain(self.effort_args(on)).collect()
    }
}

#[derive(clap::Args)]
pub struct SpawnArgs {
    /// The new agent's name: lowercase letters, digits and dashes.
    name: String,
    /// claude | codex | opencode | antigravity, with a model and effort if you
    /// like: codex:gpt-6.3-astra@high, claude:opus, claude@max. Defaults to the
    /// spawn.default setting, then to the harness this runs in, then to claude.
    #[arg(long, short = 'o')]
    on: Option<String>,
    /// Where it works. Defaults to this folder.
    #[arg(long, short = 'C')]
    dir: Option<PathBuf>,
    /// Start it in the background instead of in this terminal. Always the case
    /// when an agent runs this.
    #[arg(long, short = 'b')]
    background: bool,
    /// Also show it in a cmux pane beside this one. Only inside cmux. To always
    /// do this: th settings set spawn.panes true
    #[arg(long)]
    pane: bool,
    /// Let it trust the folder, so that it doesn't stop to ask. Files there can
    /// run code. To always do this for a folder and what is in it:
    /// th settings set spawn.trusted /full/path
    #[arg(long)]
    trust: bool,
    /// What it should start on.
    prompt: Vec<String>,
}

#[derive(clap::Args)]
pub struct ResumeArgs {
    /// The agent's name. Leave it out to list the ones you can open.
    name: Option<String>,
    /// Bring it back in the background instead of in this terminal. Always the
    /// case when an agent runs this.
    #[arg(long, short = 'b')]
    background: bool,
    /// Also show it in a cmux pane beside this one. Only inside cmux. To always
    /// do this: th settings set spawn.panes true
    #[arg(long)]
    pane: bool,
}

impl ResumeArgs {
    pub fn named(name: String) -> Self {
        Self {
            name: Some(name),
            background: false,
            pane: false,
        }
    }
}

pub async fn cmd_spawn(args: SpawnArgs) -> Result<()> {
    let mail = Mail::open().await?;
    let store = local(&mail)?;
    let name = args.name.trim();
    let seat = crate::project_team::Seat::parse("", &args.on.unwrap_or_else(|| default_agent().unwrap_or_else(own_harness)))?;
    let harness = harness_of(&seat.on)?;
    let dir = args.dir.unwrap_or_else(|| PathBuf::from("."));
    let dir = dir.canonicalize().with_context(|| format!("no folder {}", dir.display()))?;
    let prompt = args.prompt.join(" ");
    if args.trust {
        // An agent must not widen what another one may do.
        if current_session_id().is_some() {
            bail!("only a person can say that a folder is trusted. Ask your user to run this, or to add the folder: th settings set spawn.trusted");
        }
        if is_too_wide(&dir) {
            bail!("{} is too much to trust at once. Choose a folder inside it", dir.display());
        }
    }
    let engine = Engine {
        trust: args.trust,
        ..seat.engine()
    };
    if !args.background && !args.pane && has_person() {
        let terminal = crate::live::is_on().then(|| agent_terminal::new_name(name));
        let (launch, session) = prepare(store, name, &harness, &engine.starting_in(&dir), dir, &prompt, terminal.as_deref())?;
        if let Some(id) = session.filter(|_| harness.name == "opencode") {
            title_later(name, &["--session", &id], false);
        }
        if let Some(t) = &terminal {
            if matches!(harness.name.as_str(), "codex" | "antigravity") {
                title_later(name, &["--terminal", t], true);
            }
        }
        return launch.in_front(terminal.as_deref(), name);
    }
    let started = start_in_background(store, name, &harness, &engine, dir, &prompt)?;
    println!("{} started {} on {} in the background", "✓".green().bold(), name.green().bold(), seat.runs_on());
    show_pane(name, &started.terminal, args.pane);
    println!("  open it      th resume {name}");
    println!("  message it   th msg send {name} \"…\"");
    if !started.has_name {
        println!("  {}", "It answers to its name once it has started, which can take a few seconds.".dimmed());
    }
    println!(
        "  {}",
        "It can't ask you anything until you open it, so look in if it goes quiet: it may be waiting for permission.".dimmed()
    );
    Ok(())
}

pub struct Started {
    pub terminal: String,
    /// It can be messaged already. Otherwise it takes its name once it runs.
    pub has_name: bool,
}

pub fn start_in_background(store: &MailStore, name: &str, harness: &Manifest, engine: &Engine, dir: PathBuf, prompt: &str) -> Result<Started> {
    let terminal = agent_terminal::new_name(name);
    let engine = &engine.starting_in(&dir);
    let (launch, session) = prepare(store, name, harness, engine, dir, prompt, Some(&terminal))?;
    if let Err(e) = launch.in_background(&terminal) {
        // Nothing runs under this name, so don't leave it taken.
        if let Some(id) = &session {
            let _ = store.remove_agent(name);
            let _ = std::fs::remove_file(session_state_dir().join(id));
        }
        return Err(e);
    }
    match (harness.name.as_str(), &session) {
        ("opencode", Some(id)) => title_later(name, &["--session", id], true),
        ("codex" | "antigravity", _) => title_later(name, &["--terminal", &terminal], true),
        _ => {}
    }
    Ok(Started {
        terminal,
        has_name: session.is_some(),
    })
}

/// Put the name on record, and work out how to start the agent. The session id
/// is there when the harness lets us choose it.
fn prepare(
    store: &MailStore,
    name: &str,
    harness: &Manifest,
    engine: &Engine,
    dir: PathBuf,
    prompt: &str,
    terminal: Option<&str>,
) -> Result<(Launch, Option<String>)> {
    check_name(name)?;
    engine.check(&harness.name)?;
    let state = session_state_dir();
    if store.get_agent(name)?.is_some() || starting(&state, name).is_some() {
        bail!("there is already an agent called '{name}'. Open it with: th resume {name}");
    }
    let program = installed(harness)?;
    // A leading dash would read as an option.
    let prompt = if prompt.trim_start().starts_with('-') {
        format!("Task: {prompt}")
    } else {
        prompt.to_string()
    };
    let session = own_session_id(&harness.name);
    let mut argv = render_argv(
        &harness.launch.argv,
        &Vars {
            prompt: Some(&prompt),
            session_id: session.as_deref(),
            model: engine.model.as_deref(),
            ..Vars::default()
        },
    );
    argv.splice(0..0, engine.effort_args(&harness.name));
    argv.splice(0..0, engine.trust_args(&harness.name, &dir));
    if harness.name == "claude" {
        argv.splice(0..0, ["--name".to_string(), name.to_string()]);
    }
    let mut token = None;
    if let Some(id) = &session {
        if harness.name == "opencode" {
            argv.splice(0..0, ["--session".to_string(), id.clone()]);
        }
        store.register(name, registered_as(&harness.name), None, &dir)?;
        store.set_session(name, id)?;
        std::fs::create_dir_all(&state)?;
        std::fs::write(state.join(id), name)?;
        // It has its name, so on-first-prompt.sh doesn't ask for a better one.
        std::fs::write(state.join(format!("{id}.named")), "")?;
        remember_terminal(&state, id, terminal)?;
    } else {
        token = Some(leave_name(&state, name, terminal)?);
    }
    let starter = current_session_id().and_then(|_| crate::mail::session_handle());
    store.set_started_by(name, starter.as_deref())?;
    let answers_trust = engine.trust && harness.name == "claude";
    Ok((
        Launch {
            dir,
            program,
            argv,
            token,
            answers_trust,
        },
        session,
    ))
}

pub async fn cmd_resume(args: ResumeArgs) -> Result<()> {
    let mail = Mail::open().await?;
    let store = local(&mail)?;
    let Some(name) = args.name else {
        return list(&mail).await;
    };
    // It may still be asking its first question, before it could take its name.
    if let Some(terminal) = starting(&session_state_dir(), name.trim()) {
        if has_person() && !args.background && !args.pane {
            return agent_terminal::open(&terminal, name.trim(), Window::Persons);
        }
        if args.pane {
            show_pane(name.trim(), &terminal, true);
            return Ok(());
        }
        println!("{name} is still starting. It may be waiting for your user to answer a question: th resume {name}");
        return Ok(());
    }
    let name = store.resolve_recipient(&name)?;
    let agent = store.get_agent(&name)?.with_context(|| format!("no agent called '{name}'"))?;
    let dirs = Dirs::real();
    let session = session_of(store, &dirs, &agent)?.with_context(|| format!("'{name}' has no recorded session to open. th resume lists the ones that do"))?;
    let harness = harness_of(&agent.harness)?;
    let person = has_person() && !args.background && !args.pane;

    match running(&dirs.sessions, &agent, &session) {
        Running::Background(terminal) if person => return agent_terminal::open(&terminal, &name, Window::Persons),
        Running::Background(terminal) if args.pane => {
            show_pane(&name, &terminal, true);
            return Ok(());
        }
        Running::Background(_) => {
            println!("{name} is already running in the background. Message it: th msg send {name} \"…\"");
            return Ok(());
        }
        // Two copies of one session would overwrite each other. So look on, and
        // move it here if the person wants that.
        Running::Elsewhere(_) if person => return watch(&mail, &name, Window::Persons),
        Running::Elsewhere(pid) => bail!(
            "{name} is already open{}. Message it there: th msg send {name} \"…\". Your user can move it here: th resume {name}",
            terminal_of(pid).map_or_else(String::new, |t| format!(" in another terminal ({t}, process {pid})"))
        ),
        Running::Shared | Running::No => {}
    }

    let launch = reopening(&harness, &Engine::default(), folder(&dirs, &agent, &session)?, &session)?;
    if person {
        let terminal = crate::live::is_on().then(|| agent_terminal::new_name(&name));
        remember_terminal(&dirs.sessions, &session, terminal.as_deref())?;
        return launch.in_front(terminal.as_deref(), &name);
    }
    let terminal = reopen(store, &dirs, &agent, &session, &harness, launch)?;
    println!(
        "{} {} is back, in the background on {}",
        "✓".green().bold(),
        name.green().bold(),
        label(&harness)
    );
    show_pane(&name, &terminal, args.pane);
    println!("  open it      th resume {name}");
    println!("  message it   th msg send {name} \"…\"");
    Ok(())
}

fn reopening(harness: &Manifest, engine: &Engine, dir: PathBuf, session: &str) -> Result<Launch> {
    let engine = engine.starting_in(&dir);
    let vars = Vars {
        session_id: Some(session),
        ..Vars::default()
    };
    let mut argv = render_argv(&harness.resume.argv, &vars);
    argv.extend(engine.resume_args(&harness.name));
    argv.extend(engine.trust_args(&harness.name, &dir));
    Ok(Launch {
        dir,
        program: installed(harness)?,
        argv,
        token: None,
        answers_trust: engine.trust && harness.name == "claude",
    })
}

/// Open a closed session in the background. Returns its terminal.
fn reopen(store: &MailStore, dirs: &Dirs, agent: &MailAgent, session: &str, harness: &Manifest, mut launch: Launch) -> Result<String> {
    if harness.name == "antigravity" {
        // It listens for mail from its first turn on, so it needs one.
        launch.argv.extend(["-i".to_string(), REOPENED.to_string()]);
    }
    let terminal = agent_terminal::new_name(&agent.name);
    launch.in_background(&terminal)?;
    // Until its hooks run again the list would call it closed.
    store.register(&agent.name, &agent.harness, agent_terminal::pid(&terminal), &launch.dir)?;
    remember_terminal(&dirs.sessions, session, Some(&terminal))?;
    Ok(terminal)
}

/// Can `th resume` open this closed session: is its folder still there, and its
/// harness one that th knows?
pub fn can_open(dirs: &Dirs, agent: &MailAgent, session: &str) -> bool {
    is_safe_id(session) && harness_of(&agent.harness).is_ok() && folder(dirs, agent, session).is_ok()
}

/// `th resume <name> --background` for a front end: opens a closed agent and says
/// so. One that runs already is left alone, so two quick taps open it once.
///
/// # Errors
/// Returns an error when there is no session to open, or its folder is gone.
pub fn open_again(store: &MailStore, name: &str) -> Result<String> {
    let running_already = |name: &str| format!("{name} is running already");
    if starting(&session_state_dir(), name.trim()).is_some() {
        return Ok(running_already(name.trim()));
    }
    let name = name.trim().to_string();
    let agent = store.get_agent(&name)?.with_context(|| format!("no agent is called '{name}'"))?;
    let dirs = Dirs::real();
    let session = session_of(store, &dirs, &agent)?.with_context(|| format!("'{name}' has no recorded session to open"))?;
    if matches!(running(&dirs.sessions, &agent, &session), Running::Background(_) | Running::Elsewhere(_)) {
        return Ok(running_already(&name));
    }
    let harness = harness_of(&agent.harness)?;
    let launch = reopening(&harness, &Engine::default(), folder(&dirs, &agent, &session)?, &session)?;
    reopen(store, &dirs, &agent, &session, &harness, launch)?;
    Ok(format!("{name} is back"))
}

/// Make sure that an agent th started before is running, opening it again if it
/// was closed. `false` when it is gone for good and a new one has to take over.
pub fn bring_back(store: &MailStore, name: &str, engine: &Engine) -> Result<bool> {
    if starting(&session_state_dir(), name).is_some() {
        return Ok(true);
    }
    let Some(agent) = store.get_agent(name)? else { return Ok(false) };
    let dirs = Dirs::real();
    let Some(session) = session_of(store, &dirs, &agent)? else { return Ok(false) };
    if running(&dirs.sessions, &agent, &session) != Running::No {
        return Ok(true);
    }
    let Ok(dir) = folder(&dirs, &agent, &session) else { return Ok(false) };
    let harness = harness_of(&agent.harness)?;
    let terminal = reopen(store, &dirs, &agent, &session, &harness, reopening(&harness, engine, dir, &session)?)?;
    show_pane(name, &terminal, false);
    Ok(true)
}

async fn list(mail: &Mail) -> Result<()> {
    let r = with_closed(mail, &crate::mail::resolve_handle(), &Dirs::real()).await?;
    let known: Vec<_> = r.agents.iter().filter(|a| a.session.is_some()).take(20).collect();
    if known.is_empty() {
        println!("No agents to open yet. Start one: th spawn <name>");
        return Ok(());
    }
    for a in known {
        let state = if a.is_closed { " · closed" } else { "" };
        println!(
            "{}  {}",
            a.name.green().bold(),
            format!("{} · {}{state} · {}", a.harness, a.place, a.ago).dimmed()
        );
        if let Some(l) = [&a.title, &a.summary].into_iter().find(|l| !l.is_empty()) {
            println!("    {l}");
        }
    }
    println!("\nOpen one: th resume <name>");
    Ok(())
}

pub fn local(mail: &Mail) -> Result<&MailStore> {
    mail.local()
        .context("sessions live on this machine, so this needs the local mailbox: th agent backend set sqlite")
}

/// Is there a person at this terminal, rather than an agent running a command?
pub fn has_person() -> bool {
    current_session_id().is_none() && std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

fn check_name(name: &str) -> Result<()> {
    let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if name.is_empty() || name.len() > 60 || name.starts_with('-') || !name.chars().all(is_plain) || name == smooth_pearls::mail_store::BROADCAST {
        bail!("'{name}' can't be a name. Use lowercase letters, digits and dashes, for example: fix-login");
    }
    Ok(())
}

/// What the person wants work to go to when nobody says otherwise.
pub fn default_agent() -> Option<String> {
    smooth_policy::settings::raw("spawn.default").filter(|v| !v.trim().is_empty())
}

/// The folders that the person lets agents trust. Not from the environment:
/// any agent can set that for the ones it starts.
fn trusted_folders() -> Vec<PathBuf> {
    use smooth_policy::settings::{def, SettingsFile, Typed};
    let Some(def) = def("spawn.trusted") else { return vec![] };
    match SettingsFile::load_default().ok().and_then(|f| f.get(def)) {
        Some(Ok(Typed::List(all))) => all.into_iter().map(PathBuf::from).collect(),
        _ => vec![],
    }
}

fn is_trusted(dir: &Path, folders: &[PathBuf]) -> bool {
    let Ok(dir) = dir.canonicalize() else { return false };
    folders
        .iter()
        .filter(|f| f.is_absolute())
        .filter_map(|f| f.canonicalize().ok())
        .any(|f| !is_too_wide(&f) && dir.starts_with(f))
}

/// The home folder and everything above it hold far more than one project.
pub fn is_too_wide(dir: &Path) -> bool {
    let home = dirs_next::home_dir().unwrap_or_default();
    dir.parent().is_none() || home.canonicalize().is_ok_and(|h| h.starts_with(dir))
}

fn own_harness() -> String {
    match crate::mail::default_harness() {
        h if h == "unknown" => "claude".to_string(),
        h => h,
    }
}

/// The harness people and the agent list mean by `name`.
pub fn harness_of(name: &str) -> Result<Manifest> {
    let kind = match name.trim().to_lowercase().as_str() {
        "claude" | "claude-code" => "claude",
        "codex" => "codex",
        "opencode" => "opencode",
        // Google replaced Gemini CLI with Antigravity.
        "antigravity" | "agy" | "gemini" => "antigravity",
        other => bail!("can't start or open '{other}' sessions. Choose claude, codex, opencode or antigravity"),
    };
    // Reading them compiles a lot of patterns, so once is enough.
    static ALL: std::sync::LazyLock<Registry> = std::sync::LazyLock::new(Registry::builtin);
    ALL.get(kind).cloned().with_context(|| format!("{kind} is not built in"))
}

/// What the harness's own hooks register it as.
fn registered_as(kind: &str) -> &str {
    if kind == "claude" {
        "claude-code"
    } else {
        kind
    }
}

pub fn label(harness: &Manifest) -> &str {
    if harness.display_name.is_empty() {
        &harness.name
    } else {
        &harness.display_name
    }
}

pub fn installed(harness: &Manifest) -> Result<PathBuf> {
    let home = dirs_next::home_dir().unwrap_or_default();
    installed_in(harness, &home, &std::env::var_os("PATH").unwrap_or_default()).with_context(|| format!("{} is not installed", label(harness)))
}

/// What typing its name starts, and only then the usual places: a second, older
/// copy may lie there, with older models.
fn installed_in(harness: &Manifest, home: &Path, path: &std::ffi::OsStr) -> Option<PathBuf> {
    let mut typed = harness.clone();
    typed.binary.prefer_paths.clear();
    typed.resolve_binary_in(home, path).or_else(|| harness.resolve_binary_in(home, path))
}

/// An id for harnesses that let the caller choose it.
fn own_session_id(kind: &str) -> Option<String> {
    let id = uuid::Uuid::new_v4();
    match kind {
        "claude" => Some(id.to_string()),
        "opencode" => Some(format!("ses_{}", &id.simple().to_string()[..26])),
        _ => None,
    }
}

// ── Handing a name to a session that picks its own id ─────────────────

fn leave_name(state: &Path, name: &str, terminal: Option<&str>) -> Result<String> {
    let token = uuid::Uuid::new_v4().simple().to_string();
    let dir = state.join("spawned");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(&token), format!("{name}\n{}", terminal.unwrap_or_default()))?;
    Ok(token)
}

/// The terminal of an agent that runs but has not taken its name yet.
fn starting(state: &Path, name: &str) -> Option<String> {
    waiting_names(state)
        .into_iter()
        .find(|(n, t)| n == name && agent_terminal::exists(t))
        .map(|(_, t)| t)
}

fn waiting_names(state: &Path) -> Vec<(String, String)> {
    waiting_tokens(state).into_iter().map(|(_, n, t)| (n, t)).collect()
}

/// Each token with the name and the terminal it stands for.
fn waiting_tokens(state: &Path) -> Vec<(String, String, String)> {
    std::fs::read_dir(state.join("spawned"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().into_string().ok()?, std::fs::read_to_string(e.path()).ok()?)))
        .filter_map(|(token, note)| note.split_once('\n').map(|(n, t)| (token, n.to_string(), t.to_string())))
        .filter(|(_, _, t)| !t.is_empty())
        .collect()
}

/// The name this session was started under. Works once: anything started from
/// inside the session inherits the variable, and must not take the name.
pub fn claim_name(state: &Path, session: &str, store: &MailStore) -> Option<String> {
    let token = std::env::var(TOKEN_VAR).ok()?;
    claim_name_with(&token, state, session, store)
}

/// Record which terminal a session runs in, when it starts or when the person
/// goes on to another one in the same window. Returns it.
pub fn link_terminal(state: &Path, session: &str, harness: &str, pid: Option<i64>, dir: &Path) -> Option<String> {
    if let Some(known) = terminal_in(state, session).filter(|t| agent_terminal::exists(t)) {
        return Some(known);
    }
    let linked = |t: &str| {
        sessions_in(state)
            .into_iter()
            .filter(|(_, other)| other == t)
            .map(|(s, _)| s)
            .collect::<Vec<_>>()
    };
    let terminal = if matches!(harness, "codex" | "opencode") {
        // These run their hooks in a server that all their windows share, so
        // the environment says nothing. Better none than the wrong one.
        let mut free = agent_terminal::in_folder(harness, dir);
        free.retain(|t| linked(t).is_empty());
        (free.len() == 1).then(|| free.remove(0))?
    } else {
        let terminal = std::env::var(agent_terminal::TERMINAL_VAR).ok()?;
        // Whatever the agent starts inherits the variable. Only the agent
        // itself is what the terminal shows.
        agent_terminal::pid(&terminal).filter(|p| Some(*p) == pid)?;
        // `/clear` and `/resume` leave the session that was open here.
        for left in linked(&terminal) {
            let _ = remember_terminal(state, &left, None);
        }
        terminal
    };
    remember_terminal(state, session, Some(&terminal)).ok()?;
    Some(terminal)
}

/// Each session with the terminal it was last in.
fn sessions_in(state: &Path) -> Vec<(String, String)> {
    let files = std::fs::read_dir(state.join("tmux")).into_iter().flatten().flatten();
    files
        .filter_map(|e| Some((e.file_name().into_string().ok()?, std::fs::read_to_string(e.path()).ok()?.trim().to_string())))
        .collect()
}

/// The name that waits for whoever runs in this terminal. For Codex, whose
/// hooks don't get the token.
pub fn claim_name_in(terminal: &str, state: &Path, session: &str, store: &MailStore) -> Option<String> {
    let token = waiting_tokens(state).into_iter().find(|(_, _, t)| t == terminal)?.0;
    claim_name_with(&token, state, session, store)
}

/// Whose terminal it is, once its session has registered.
pub fn agent_in(terminal: &str) -> Option<String> {
    let state = session_state_dir();
    let session = sessions_in(&state).into_iter().find(|(_, t)| t == terminal)?.0;
    Some(std::fs::read_to_string(state.join(session)).ok()?.trim().to_string()).filter(|n| !n.is_empty())
}

// ── The name inside the harness itself ────────────────────────────────

/// Give a session its agent's name in the harness's own list of sessions too.
/// On its own, because the session has to be up first. A name that doesn't get
/// there changes nothing else, so nobody waits for it.
fn title_later(name: &str, session: &[&str], is_alone: bool) {
    let Ok(th) = std::env::current_exe() else { return };
    let args = ["agent", "title", name].into_iter().chain(session.iter().copied());
    let mut c = Command::new(th);
    c.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // Harnesses end the whole group of a command of theirs when it is done.
    #[cfg(unix)]
    if is_alone {
        use std::os::unix::process::CommandExt as _;
        c.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = is_alone;
    let _ = c.spawn();
}

/// The other end of [`title_later`]: `OpenCode` has a request for it, Codex and
/// Antigravity a command to type.
pub fn title(name: &str, session: Option<&str>, terminal: Option<&str>) -> Result<()> {
    check_name(name)?;
    let every = std::time::Duration::from_millis(700);
    if let Some(id) = session.filter(|s| is_safe_id(s)) {
        let opencode = installed(&harness_of("opencode")?)?;
        let body = serde_json::json!({ "title": name }).to_string();
        for _ in 0..40 {
            std::thread::sleep(every);
            let done = Command::new(&opencode)
                .args(["api", "session.update", "--param", &format!("sessionID={id}"), "--data", &body])
                .output()?;
            if done.status.success() {
                return Ok(());
            }
        }
    }
    let Some(terminal) = terminal else { return Ok(()) };
    let mut has_started = false;
    let mut has_typed = false;
    let mut is_codex = false;
    // The person may first have to answer a question, so be patient.
    let mut looks = 800;
    while looks > 0 {
        looks -= 1;
        std::thread::sleep(every);
        let Some(shown) = agent_terminal::screen(terminal) else {
            // It may not have started yet.
            if has_started || looks < 700 {
                return Ok(());
            }
            continue;
        };
        has_started = true;
        let screen = shown.text;
        if has_typed && is_codex {
            let _ = take_codex_name(name, terminal);
        }
        if !can_type(&screen, shown.cursor) || (has_typed && is_titled(&screen, name)) {
            continue;
        }
        is_codex = screen.contains('›');
        agent_terminal::type_text(terminal, &format!("/rename {name}"));
        // Text and Enter at once would look like a paste.
        std::thread::sleep(every);
        agent_terminal::press(terminal, "Enter");
        // Codex thinks of a title of its own after its first turn, and that
        // replaces this one. So look again until the time is up.
        if has_typed || !is_codex {
            return Ok(());
        }
        has_typed = true;
        looks = 200;
        std::thread::sleep(every);
    }
    Ok(())
}

/// Codex may run its hooks where they can't tell which of several new agents they
/// belong to. Once a session has the title, its own list says which one it is.
fn take_codex_name(name: &str, terminal: &str) -> Result<()> {
    let state = session_state_dir();
    if starting(&state, name).as_deref() != Some(terminal) {
        return Ok(());
    }
    let home = dirs_next::home_dir().unwrap_or_default();
    let Some(session) = crate::mail_roster::codex_named(&home, name) else {
        return Ok(());
    };
    let store = MailStore::open_default()?;
    let Some(name) = claim_name_in(terminal, &state, &session, &store) else {
        return Ok(());
    };
    let before = std::fs::read_to_string(state.join(&session)).unwrap_or_default();
    // It has mail under the first name already, perhaps.
    if store.get_agent(before.trim())?.is_some() {
        store.rename(before.trim(), &name)?;
    }
    store.set_session(&name, &session)?;
    std::fs::write(state.join(&session), &name)?;
    Ok(())
}

/// Codex shows the title in its status line, below the prompt.
fn is_titled(screen: &str, name: &str) -> bool {
    let below = screen.lines().rev().take_while(|l| !l.starts_with('›'));
    below.flat_map(|l| l.split(" · ")).any(|part| part.trim() == name)
}

/// The cursor waits in an empty prompt: no question is open that the keys would
/// answer, and nobody is typing.
fn can_type(screen: &str, (x, y): (usize, usize)) -> bool {
    use smooth_tmux::detect::{detect_state, PaneState};
    let in_prompt = screen.lines().nth(y).is_some_and(|l| l.starts_with(['›', '>']));
    x == 2 && in_prompt && detect_state(screen) != PaneState::AwaitingApproval
}

fn claim_name_with(token: &str, state: &Path, session: &str, store: &MailStore) -> Option<String> {
    if !is_safe_id(token) {
        return None;
    }
    // Renaming first means that only one of two racing hooks gets it.
    let taken = state.join("spawned").join(format!("{token}-{session}"));
    std::fs::rename(state.join("spawned").join(token), &taken).ok()?;
    let note = std::fs::read_to_string(&taken).ok()?;
    let _ = std::fs::remove_file(&taken);
    let (name, terminal) = note.split_once('\n')?;
    let _ = remember_terminal(state, session, Some(terminal).filter(|t| !t.is_empty()));
    // Someone may have taken the name while it was starting.
    let is_free = store.get_agent(name).ok()?.is_none();
    is_free.then(|| name.to_string())
}

// ── Where a session runs ──────────────────────────────────────────────

#[derive(Debug, PartialEq, Eq)]
enum Running {
    /// Started by th; the terminal it is in.
    Background(String),
    Elsewhere(i64),
    /// In a server of its harness, where any number of windows can join.
    Shared,
    No,
}

/// The harness session of an agent. One that has been running since before th
/// noted sessions with the mail gets it noted now, for everything else that asks.
pub fn session_of(store: &MailStore, dirs: &Dirs, agent: &MailAgent) -> Result<Option<String>> {
    if let Some(known) = store.session_of(&agent.name)? {
        return Ok(Some(known).filter(|s| is_safe_id(s)));
    }
    let found = crate::mail_roster::recorded_session(dirs, &agent.harness, &agent.name);
    if let Some(s) = &found {
        store.set_session(&agent.name, s)?;
    }
    Ok(found)
}

fn running(state: &Path, agent: &MailAgent, session: &str) -> Running {
    if let Some(terminal) = terminal_in(state, session).filter(|t| agent_terminal::exists(t)) {
        return Running::Background(terminal);
    }
    let all = commands();
    // OpenCode sessions live in its shared server.
    if agent.harness == "opencode" {
        let is_up = agent.pid.is_some_and(|p| all.get(&p).is_some_and(|c| is_harness(c)));
        return if is_up { Running::Shared } else { Running::No };
    }
    // Codex says nothing about its process, but it keeps the session's log open.
    if agent.harness == "codex" {
        let home = dirs_next::home_dir().unwrap_or_default();
        let writers = crate::mail_roster::codex_rollout(&home, session).map(|log| writers(&log)).unwrap_or_default();
        if let Some(command) = writers.iter().find_map(|p| all.get(p)) {
            return if command.contains("--managed-daemon") {
                Running::Shared
            } else {
                Running::Elsewhere(writers[0])
            };
        }
    }
    if let Some(p) = agent.pid.filter(|p| all.get(p).is_some_and(|c| is_harness(c))) {
        return Running::Elsewhere(p);
    }
    // Codex records no process, but a resumed one names its session.
    all.iter()
        .find(|(_, c)| is_codex_in(c, session))
        .map_or(Running::No, |(p, _)| Running::Elsewhere(*p))
}

/// The processes that have this file open.
fn writers(file: &Path) -> Vec<i64> {
    let Ok(out) = Command::new("lsof").arg("-t").arg("--").arg(file).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.trim().parse().ok()).collect()
}

// ── Taking over ───────────────────────────────────────────────────────

fn watch(mail: &Mail, name: &str, window: Window) -> Result<()> {
    let store = local(mail)?;
    match crate::watch::run(store, name, window)? {
        Some(terminal) => agent_terminal::open(&terminal, name, window),
        None => Ok(()),
    }
}

/// The terminal of our own that an agent has by now.
pub fn own_terminal(store: &MailStore, name: &str) -> Option<String> {
    let session = store.session_of(name).ok()??;
    terminal_name(&session).filter(|t| agent_terminal::exists(t))
}

/// Move an agent from the window it was started in to a terminal of our own:
/// close it there, then go on with the same session. Whatever else runs inside
/// that window ends with it. Returns the new terminal.
pub fn take_over(store: &MailStore, name: &str) -> Result<String> {
    let agent = store.get_agent(name)?.with_context(|| format!("no agent called '{name}'"))?;
    let dirs = Dirs::real();
    let session = session_of(store, &dirs, &agent)?.with_context(|| format!("{name} has no session to go on with"))?;
    let harness = harness_of(&agent.harness)?;
    // Everything that can go wrong should, while it still runs over there.
    let mut launch = reopening(&harness, &Engine::default(), folder(&dirs, &agent, &session)?, &session)?;
    match running(&dirs.sessions, &agent, &session) {
        Running::Background(terminal) => return Ok(terminal),
        Running::Elsewhere(pid) => {
            let args = arguments(pid);
            if is_remote(&args) {
                bail!("{name} was started from the Claude app, which still runs it. You can write to it here");
            }
            launch.argv.extend(kept_flags(&harness.name, &args));
            let window = terminal_of(pid);
            close(pid).with_context(|| format!("{name} is still in its own window"))?;
            if let Some(tty) = window {
                leave_word(&tty, name);
            }
        }
        Running::Shared | Running::No => {}
    }
    reopen(store, &dirs, &agent, &session, &harness, launch)
}

fn arguments(pid: i64) -> Vec<String> {
    let Ok(pid) = u32::try_from(pid).map(sysinfo::Pid::from_u32) else {
        return Vec::new();
    };
    let mut sys = sysinfo::System::new();
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::Some(&[pid]),
        true,
        sysinfo::ProcessRefreshKind::nothing().with_cmd(sysinfo::UpdateKind::Always),
    );
    let args = sys.process(pid).map(|p| p.cmd().iter().map(|a| a.to_string_lossy().into_owned()).collect());
    args.unwrap_or_default()
}

/// Claude Code that the Claude app drives over the network (`claude remote-control`).
/// It has no window to close, and the app would start it again.
fn is_remote(args: &[String]) -> bool {
    args.iter().any(|a| a == "--sdk-url" || a.starts_with("--sdk-url="))
}

/// What the person chose when they started it, and the session doesn't remember.
fn kept_flags(harness: &str, args: &[String]) -> Vec<String> {
    let (with_value, alone): (&[&str], &[&str]) = match harness {
        "claude" => (
            &["--model", "--effort", "--permission-mode", "--agent", "--add-dir", "--mcp-config"],
            &["--dangerously-skip-permissions", "--allow-dangerously-skip-permissions"],
        ),
        "codex" => (
            &[
                "--model",
                "-m",
                "--profile",
                "-p",
                "--sandbox",
                "-s",
                "--ask-for-approval",
                "-a",
                "--config",
                "-c",
            ],
            &["--dangerously-bypass-approvals-and-sandbox", "--yolo", "--full-auto", "--search"],
        ),
        "antigravity" => (&["--model"], &["--dangerously-skip-permissions"]),
        _ => (&[], &[]),
    };
    let mut kept = Vec::new();
    let mut args = args.iter().skip(1).take_while(|a| *a != "--");
    while let Some(a) = args.next() {
        if alone.contains(&a.as_str()) || a.split_once('=').is_some_and(|(flag, _)| with_value.contains(&flag)) {
            kept.push(a.clone());
        } else if with_value.contains(&a.as_str()) {
            if let Some(value) = args.next() {
                kept.extend([a.clone(), value.clone()]);
            }
        }
    }
    kept
}

/// Ask a harness to stop, as closing its window would, and wait until it has.
#[cfg(unix)]
fn close(pid: i64) -> Result<()> {
    use nix::sys::signal::{kill, Signal};
    // The pid was looked up just now, and it has to be a harness still.
    if !commands().get(&pid).is_some_and(|c| is_harness(c)) {
        return Ok(());
    }
    let pid = nix::unistd::Pid::from_raw(i32::try_from(pid)?);
    kill(pid, Signal::SIGTERM).context("could not close it there")?;
    for _ in 0..150 {
        if kill(pid, None).is_err() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    bail!("it was asked to close, and didn't within 15 seconds. Close it there, then try again")
}
#[cfg(not(unix))]
fn close(_: i64) -> Result<()> {
    bail!("close it there first, then open it here")
}

/// Say in the window that an agent left where it is now.
fn leave_word(tty: &str, name: &str) {
    let device = Path::new("/dev").join(tty);
    if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(device) {
        use std::io::Write as _;
        // After the shell has drawn its prompt again.
        std::thread::sleep(std::time::Duration::from_millis(400));
        let _ = write!(
            f,
            "\r\n{name} was moved to another window and goes on there. Open it here too: th resume {name}\r\n"
        );
    }
}

/// `command` starts with the process name. The tmux server that started a
/// session quotes its id too, so the name has to be Codex's own.
pub fn is_codex_in(command: &str, session: &str) -> bool {
    command.starts_with("codex") && command.contains(session)
}

fn terminal_of(pid: i64) -> Option<String> {
    let out = Command::new("ps").args(["-o", "tty=", "-p", &pid.to_string()]).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|t| !t.is_empty() && !t.starts_with('?'))
}

/// Claude Code only finds a session from the folder it was started in, which can
/// be below the repo root that the agent list records.
fn folder(dirs: &Dirs, agent: &MailAgent, session: &str) -> Result<PathBuf> {
    let recorded = agent.worktree.clone().map(PathBuf::from);
    let started = if agent.harness == "claude-code" {
        crate::mail_roster::claude_folder(&dirs.home, session)
    } else {
        None
    };
    let dir = started
        .or(recorded)
        .with_context(|| format!("no record of where '{}' was working", agent.name))?;
    if !dir.is_dir() {
        bail!(
            "'{}' worked in {}, which no longer exists. Put the folder (or worktree) back to open it",
            agent.name,
            dir.display()
        );
    }
    Ok(dir)
}

/// The folder is called `tmux` since agents ran nowhere else.
fn remember_terminal(state: &Path, session: &str, terminal: Option<&str>) -> Result<()> {
    let file = state.join("tmux").join(session);
    match terminal {
        Some(t) => {
            std::fs::create_dir_all(state.join("tmux"))?;
            std::fs::write(file, t)?;
        }
        None => {
            let _ = std::fs::remove_file(file);
        }
    }
    Ok(())
}

/// The terminal a background agent was started in.
pub fn terminal_name(session: &str) -> Option<String> {
    terminal_in(&session_state_dir(), session)
}

pub fn terminal_in(state: &Path, session: &str) -> Option<String> {
    let name = std::fs::read_to_string(state.join("tmux").join(session)).ok()?;
    Some(name.trim().to_string()).filter(|n| !n.is_empty())
}

/// Show an agent that runs somewhere, whole or as its log. Unlike `th resume`
/// this never starts one: closing the view must not close the agent.
///
/// # Errors
/// Returns an error when it doesn't run.
pub async fn show_terminal(agent: &str) -> Result<()> {
    let mail = Mail::open().await?;
    let store = local(&mail)?;
    let nothing = || format!("{agent} isn't running, so it has no terminal to show here");
    let known = store.get_agent(agent)?.with_context(nothing)?;
    let dirs = Dirs::real();
    let session = session_of(store, &dirs, &known)?.with_context(nothing)?;
    match running(&dirs.sessions, &known, &session) {
        Running::Background(terminal) => agent_terminal::open(&terminal, agent, Window::Its),
        Running::Elsewhere(_) => watch(&mail, agent, Window::Its),
        Running::Shared => {
            let harness = harness_of(&known.harness)?;
            // One more window on it, which ends with this view.
            Err(reopening(&harness, &Engine::default(), folder(&dirs, &known, &session)?, &session)?.here())
        }
        Running::No => bail!(nothing()),
    }
}

/// The person said that agents may trust `dir`, so answer Claude Code's question
/// about it. Gives up quietly: then the question is there for the person.
fn answer_trust(terminal: &str, dir: &Path) {
    for _ in 0..60 {
        let Some(shown) = agent_terminal::screen(terminal) else { return };
        let screen = shown.text;
        let key = trust_key(&screen, dir);
        if let Some(key) = key {
            agent_terminal::press(terminal, key);
        }
        let has_prompt = || !screen.contains("Trust this folder?") && screen.lines().any(|l| l.starts_with('❯'));
        if key == Some("Enter") || has_prompt() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

/// The next key towards "Yes" on Claude Code's trust question. Only for exactly
/// this folder, and Enter only once "Yes" is the line that is selected.
fn trust_key(screen: &str, dir: &Path) -> Option<&'static str> {
    let mut lines = screen.lines().map(str::trim).skip_while(|l| *l != "Trust this folder?").skip(1);
    // A long path is broken over several lines.
    let asked: String = lines.by_ref().take_while(|l| !l.starts_with("Files here")).collect();
    if Path::new(&asked) != dir {
        return None;
    }
    let yes = lines.find(|l| l.ends_with("Yes, I trust this folder"))?;
    Some(if yes.starts_with('❯') { "Enter" } else { "Down" })
}

/// This background session has stopped at a permission question.
pub fn is_asking(session: &str) -> bool {
    terminal_name(session)
        .and_then(|t| agent_terminal::screen(&t))
        .is_some_and(|s| smooth_tmux::detect::detect_state(&s.text) == smooth_tmux::detect::PaneState::AwaitingApproval)
}

// ── Panes ─────────────────────────────────────────────────────────────

/// Show a background agent beside this terminal, when asked to or when the
/// setting says so. The agent runs either way, so trouble here is only a note.
pub fn show_pane(name: &str, terminal: &str, asked: bool) {
    if !asked && !smooth_policy::settings::get_bool("spawn.panes") {
        return;
    }
    let Some((cmux, caller)) = in_cmux() else {
        if asked {
            println!("  {}", "no pane: that only works inside cmux".yellow());
        }
        return;
    };
    match open_pane(&cmux, &caller, &session_state_dir(), terminal) {
        Ok(()) => println!(
            "  {}",
            format!("{name} is in a pane beside this one. Closing the pane leaves it running.").dimmed()
        ),
        Err(e) => println!("  {}", format!("no pane: {e:#}").yellow()),
    }
}

/// The cmux command and the pane this runs in.
fn in_cmux() -> Option<(String, String)> {
    let var = |v: &str| std::env::var(v).ok().filter(|x| !x.is_empty());
    let caller = var("CMUX_SURFACE_ID").filter(|c| is_safe_id(c))?;
    Some((var("CMUX_BUNDLED_CLI_PATH").unwrap_or_else(|| "cmux".to_string()), caller))
}

/// Run a `th` command for the person in a new cmux pane, ready to type in.
/// `false` when this isn't cmux.
pub fn open_for_person(args: &[&str]) -> Result<bool> {
    let Some((cmux, caller)) = in_cmux() else { return Ok(false) };
    let mut command = String::from("env");
    for v in ["SMOOTH_MAIL_DB", "SMOOTH_AGENT_SESSIONS_DIR", "SMOOTH_PEARLS_DB"] {
        if let Ok(value) = std::env::var(v) {
            command.push_str(&format!(" {}", quoted(&format!("{v}={value}"))));
        }
    }
    let th = std::env::current_exe().context("find th")?;
    for a in std::iter::once(th.to_string_lossy().as_ref()).chain(args.iter().copied()) {
        command.push_str(&format!(" {}", quoted(a)));
    }
    split(&cmux, "right", &caller, &command, true)?;
    Ok(true)
}

fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The first agent goes to the right of its starter, the next ones below it.
fn open_pane(cmux: &str, caller: &str, state: &Path, terminal: &str) -> Result<()> {
    let last = state.join("panes").join(caller);
    let command: Vec<String> = agent_terminal::view_command(terminal)?.iter().map(|w| quoted(w)).collect();
    let command = command.join(" ");
    let below = std::fs::read_to_string(&last).ok();
    let id = below
        // Fails when that pane has been closed.
        .and_then(|s| split(cmux, "down", s.trim(), &command, false).ok())
        .map_or_else(|| split(cmux, "right", caller, &command, false), Ok)?;
    std::fs::create_dir_all(state.join("panes"))?;
    std::fs::write(last, id)?;
    Ok(())
}

/// Returns the new pane's surface id.
fn split(cmux: &str, side: &str, of: &str, command: &str, focus: bool) -> Result<String> {
    let out = Command::new(cmux)
        .args([
            "--json",
            "--id-format",
            "uuids",
            "new-split",
            side,
            "--surface",
            of,
            "--focus",
            if focus { "true" } else { "false" },
            "--command",
            command,
        ])
        .output()
        .context("run cmux")?;
    if !out.status.success() {
        bail!("cmux said: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).context("read cmux's answer")?;
    let id = v["surface_id"]
        .as_str()
        .filter(|s| is_safe_id(s))
        .context("cmux didn't say which pane it opened")?;
    Ok(id.to_string())
}

/// Turn this process into `c`, so the terminal is the agent's alone.
pub fn become_command(mut c: Command) -> anyhow::Error {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let e = c.exec();
        anyhow::Error::new(e).context(format!("start {}", c.get_program().to_string_lossy()))
    }
    #[cfg(not(unix))]
    match c.status() {
        Ok(s) => std::process::exit(s.code().unwrap_or(1)),
        Err(e) => anyhow::Error::new(e).context("start the agent"),
    }
}

struct Launch {
    dir: PathBuf,
    program: PathBuf,
    argv: Vec<String>,
    token: Option<String>,
    /// Say yes when it asks whether to trust the folder.
    answers_trust: bool,
}

impl Launch {
    fn cleared() -> impl Iterator<Item = &'static str> {
        OUTER_SESSION_VARS.into_iter().chain(SESSION_ID_VARS).chain([TOKEN_VAR])
    }

    /// In this window: in a terminal of its own that other devices can open too
    /// when there is a name for one, else instead of this process.
    fn in_front(&self, terminal: Option<&str>, name: &str) -> Result<()> {
        let Some(terminal) = terminal else { return Err(self.here()) };
        let own = std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)));
        let mut env: Vec<_> = own.filter(|(k, _)| !Self::cleared().any(|v| v == k)).collect();
        env.extend(self.token.clone().map(|t| (TOKEN_VAR.to_string(), t)));
        let program = self.program.to_string_lossy().into_owned();
        let job = agent_terminal::Job {
            dir: &self.dir,
            command: std::iter::once(program).chain(self.argv.iter().cloned()).collect(),
            env,
            pane_command: Vec::new(),
        };
        let code = match agent_terminal::run_here(terminal, &job) {
            Ok(code) => code,
            Err(e) => {
                eprintln!("Its own terminal could not start, so it runs in this one alone: {e:#}");
                return Err(self.here());
            }
        };
        match code {
            None => println!("{name} is still running. Open it again: th resume {name}"),
            Some(0) => {}
            Some(code) => std::process::exit(code),
        }
        Ok(())
    }

    /// Returns only when it fails.
    fn here(&self) -> anyhow::Error {
        let mut c = Command::new(&self.program);
        c.args(&self.argv).current_dir(&self.dir);
        for v in Self::cleared() {
            c.env_remove(v);
        }
        if let Some(t) = &self.token {
            c.env(TOKEN_VAR, t);
        }
        become_command(c)
    }

    /// The command for a tmux pane. A tmux server keeps the environment of
    /// whoever started it, so what matters is set here each time.
    fn pane_command(&self) -> Vec<String> {
        let mut out = vec!["env".to_string()];
        for v in Self::cleared() {
            out.extend(["-u".to_string(), v.to_string()]);
        }
        for v in ["PATH", "SMOOTH_MAIL_DB", "SMOOTH_AGENT_SESSIONS_DIR", "SMOOTH_PEARLS_DB"] {
            match std::env::var(v) {
                Ok(value) => out.push(format!("{v}={value}")),
                // Set by whoever started the server, for theirs alone.
                Err(_) if v != "PATH" => out.splice(1..1, ["-u".to_string(), v.to_string()]).for_each(drop),
                Err(_) => {}
            }
        }
        if let Some(t) = &self.token {
            out.push(format!("{TOKEN_VAR}={t}"));
        }
        out.push(self.program.to_string_lossy().into_owned());
        out.extend(self.argv.iter().cloned());
        out
    }

    /// All of the environment for a terminal of its own.
    fn environment(&self, own: impl Iterator<Item = (String, String)>) -> Vec<(String, String)> {
        let is_outer = |k: &str| Self::cleared().chain(OUTER_TERMINAL_VARS).any(|v| v == k) || OUTER_TERMINAL_PREFIXES.iter().any(|p| k.starts_with(p));
        let mut env: Vec<_> = own.filter(|(k, _)| !is_outer(k)).collect();
        for (k, v) in [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")] {
            env.push((k.into(), v.into()));
        }
        if let Some(t) = &self.token {
            env.push((TOKEN_VAR.into(), t.clone()));
        }
        env
    }

    fn in_background(&self, terminal: &str) -> Result<()> {
        // One that isn't text can't be passed on, and nothing here needs it.
        let own = std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)));
        let program = self.program.to_string_lossy().into_owned();
        let job = agent_terminal::Job {
            dir: &self.dir,
            command: std::iter::once(program).chain(self.argv.iter().cloned()).collect(),
            env: self.environment(own),
            pane_command: self.pane_command(),
        };
        agent_terminal::start(terminal, &job)?;
        if self.answers_trust {
            answer_trust(terminal, &self.dir);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, MailStore) {
        let tmp = tempfile::TempDir::new().unwrap();
        let s = MailStore::open(&tmp.path().join("mail.db")).unwrap();
        (tmp, s)
    }

    #[test]
    fn a_session_the_mail_never_noted_is_found_and_noted() {
        let (tmp, s) = store();
        let dirs = Dirs {
            home: tmp.path().into(),
            sessions: tmp.path().join("sessions"),
        };
        std::fs::create_dir_all(&dirs.sessions).unwrap();
        std::fs::write(dirs.sessions.join("s-1"), "tickets\n").unwrap();
        std::fs::write(dirs.sessions.join("s-2"), "other").unwrap();
        for a in ["tickets", "nobody"] {
            s.register(a, "claude-code", None, tmp.path()).unwrap();
        }
        let of = |a: &str| session_of(&s, &dirs, &s.get_agent(a).unwrap().unwrap()).unwrap();
        assert_eq!(of("tickets").as_deref(), Some("s-1"));
        assert_eq!(s.session_of("tickets").unwrap().as_deref(), Some("s-1"));
        assert_eq!(of("nobody"), None);
        // What the mail says wins.
        s.set_session("tickets", "s-3").unwrap();
        assert_eq!(of("tickets").as_deref(), Some("s-3"));
    }

    #[test]
    fn a_closed_agent_can_be_opened_while_its_folder_is_there() {
        let (tmp, s) = store();
        let dirs = Dirs {
            home: tmp.path().into(),
            sessions: tmp.path().join("sessions"),
        };
        let work = tmp.path().join("work");
        std::fs::create_dir(&work).unwrap();
        s.register("ada", "codex", None, &work).unwrap();
        s.register("pi", "no-such-harness", None, &work).unwrap();
        let of = |n: &str| s.get_agent(n).unwrap().unwrap();
        assert!(can_open(&dirs, &of("ada"), "s-1"));
        assert!(!can_open(&dirs, &of("ada"), "../s-1"), "no path in a session's name");
        assert!(!can_open(&dirs, &of("pi"), "s-1"), "a harness th can't start");
        std::fs::remove_dir(&work).unwrap();
        assert!(!can_open(&dirs, &of("ada"), "s-1"), "the folder is gone");
    }

    #[test]
    fn opening_an_agent_nobody_knows_says_so() {
        let (tmp, s) = store();
        assert!(open_again(&s, "no-such-agent-here").is_err());
        s.register("never-spoke", "codex", None, tmp.path()).unwrap();
        let said = open_again(&s, "never-spoke").unwrap_err().to_string();
        assert!(said.contains("no recorded session"), "{said}");
    }

    #[test]
    fn the_claude_apps_own_sessions_are_told_apart() {
        let args = |l: &str| l.split(' ').map(String::from).collect::<Vec<_>>();
        assert!(is_remote(&args("claude --print --sdk-url https://x/y --session-id c")));
        assert!(!is_remote(&args("claude --resume abc")));
    }

    #[test]
    fn names_that_would_confuse_mail_or_tmux_are_refused() {
        assert!(check_name("fix-login2").is_ok());
        for bad in ["", "-x", "Fix", "a b", "a.b", "a:b", "../x", "all", &"x".repeat(61)] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_program_on_the_path_wins_over_another_copy() {
        use std::os::unix::fs::PermissionsExt as _;
        let tmp = tempfile::TempDir::new().unwrap();
        let old = tmp.path().join(".local/bin");
        let new = tmp.path().join("new");
        for d in [&old, &new] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("codex"), "").unwrap();
            std::fs::set_permissions(d.join("codex"), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let codex = harness_of("codex").unwrap();
        assert_eq!(installed_in(&codex, tmp.path(), new.as_os_str()), Some(new.join("codex")));
        assert_eq!(
            installed_in(&codex, tmp.path(), "/nowhere".as_ref()),
            Some(old.join("codex")),
            "still found without a PATH"
        );
    }

    #[test]
    fn model_and_effort_reach_each_harness_its_own_way() {
        let e = Engine {
            model: Some("m".into()),
            effort: Some("high".into()),
            trust: false,
        };
        assert_eq!(e.effort_args("claude"), ["--effort", "high"]);
        assert_eq!(e.effort_args("antigravity"), ["--effort", "high"]);
        assert_eq!(e.effort_args("codex"), ["-c", "model_reasoning_effort=high"]);
        assert_eq!(e.resume_args("claude"), ["--model", "m", "--effort", "high"]);
        assert!(Engine::default().resume_args("claude").is_empty());
        assert!(e.check("claude").is_ok() && e.check("opencode").is_err());
        let with = |model: &str, effort: Option<&str>| Engine {
            model: Some(model.into()),
            effort: effort.map(Into::into),
            trust: false,
        };
        assert!(with("opencode/kimi-k3.1", None).check("opencode").is_ok());
        assert!(with("claude-opus-5-6[1m]", None).check("claude").is_ok());
        for bad in [
            with("--yolo", None),
            with("a b", None),
            with("", None),
            with("m", Some("--x")),
            with("m", Some("ultra")),
        ] {
            assert!(bad.check("claude").is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_folder_is_trusted_only_when_the_person_said_so() {
        let dir = Path::new("/a b/c.d");
        for on in ["claude", "codex", "antigravity", "opencode"] {
            assert!(Engine::default().trust_args(on, dir).is_empty(), "{on}");
        }
        let e = Engine {
            trust: true,
            ..Engine::default()
        };
        assert_eq!(e.trust_args("codex", dir), ["-c", r#"projects={"/a b/c.d"={trust_level="trusted"}}"#]);
        assert_eq!(e.trust_args("antigravity", dir), ["--settings", r#"{"trustedWorkspaces":["/a b/c.d"]}"#]);
        assert!(e.trust_args("claude", dir).is_empty());
    }

    #[test]
    fn trust_covers_what_is_in_a_folder_and_never_a_whole_home() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let inside = root.join("code/app");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(root.join("code-other")).unwrap();
        let code = [root.join("code")];
        assert!(is_trusted(&inside, &code) && is_trusted(&code[0], &code));
        assert!(!is_trusted(&root.join("code-other"), &code), "a name that only starts the same");
        assert!(!is_trusted(&root, &code), "the folder above it");
        assert!(!is_trusted(&inside.join("../../code-other"), &code));
        assert!(!is_trusted(&inside, &[]) && !is_trusted(&inside, &["code".into()]));
        let home = dirs_next::home_dir().unwrap();
        assert!(!is_trusted(&home, &["/".into(), home.clone()]));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("code-other"), root.join("code/link")).unwrap();
            assert!(!is_trusted(&root.join("code/link"), &code), "a link out of it");
        }
    }

    #[test]
    fn a_name_is_typed_only_into_an_empty_prompt() {
        let screen = "• Done\n────\n› Ask Codex to do anything\n────\n";
        assert!(can_type(screen, (2, 2)));
        assert!(!can_type(screen, (9, 2)), "someone is typing");
        assert!(!can_type(screen, (2, 0)) && !can_type(screen, (2, 40)));
        let asks = "  Do you trust the contents of this directory?\n› 1. Yes, continue\n  2. No, quit\n  Press enter to continue";
        assert!(!can_type(asks, (2, 1)));
        let codex = |title: &str| format!("• fix-login\n› Ask Codex\n────\n  GPT-6.3 Astra low · /work · {title}\n  ? for shortcuts\n");
        assert!(is_titled(&codex("fix-login"), "fix-login"));
        assert!(!is_titled(&codex("Repair the login"), "fix-login"), "it chose its own");
    }

    #[test]
    fn the_trust_question_is_answered_for_that_folder_alone() {
        let ask = |path: &str, no: &str, yes: &str| {
            format!("────\n Trust this folder?\n {path}\n Files here can run code without asking. Learn more\n {no} No, exit\n {yes} Yes, I trust this folder\n enter to confirm · esc to cancel\n")
        };
        let dir = Path::new("/work/app");
        assert_eq!(trust_key(&ask("/work/app", "❯", " "), dir), Some("Down"));
        assert_eq!(trust_key(&ask("/work/app", " ", "❯"), dir), Some("Enter"));
        assert_eq!(trust_key(&ask("/work/\n app", " ", "❯"), dir), Some("Enter"), "a broken line");
        assert_eq!(trust_key(&ask("/work", " ", "❯"), dir), None, "the folder above it");
        assert_eq!(trust_key(&ask("/work/app/x", " ", "❯"), dir), None);
        assert_eq!(trust_key("❯ Run rm -rf?\n  Yes, I trust this folder", dir), None);
    }

    #[test]
    fn every_harness_people_name_can_start_and_resume() {
        for (said, kind) in [
            ("claude-code", "claude"),
            ("Claude", "claude"),
            ("codex", "codex"),
            ("opencode", "opencode"),
            ("agy", "antigravity"),
            ("gemini", "antigravity"),
        ] {
            let m = harness_of(said).unwrap();
            assert_eq!(m.name, kind);
            let argv = render_argv(
                &m.resume.argv,
                &Vars {
                    session_id: Some("abc"),
                    ..Vars::default()
                },
            );
            assert_eq!(argv.last().unwrap(), "abc", "{kind}");
        }
        assert!(harness_of("unknown").is_err());
        assert!(own_session_id("opencode").unwrap().starts_with("ses_"));
        assert!(own_session_id("codex").is_none() && own_session_id("antigravity").is_none());
    }

    #[test]
    fn a_name_is_handed_over_once() {
        let (tmp, s) = store();
        let dir = tmp.path();
        let token = leave_name(dir, "tests", Some("tests-ab12")).unwrap();
        assert_eq!(waiting_names(dir), [("tests".to_string(), "tests-ab12".to_string())]);
        assert_eq!(claim_name_with(&token, dir, "s1", &s).as_deref(), Some("tests"));
        assert_eq!(std::fs::read_to_string(dir.join("tmux/s1")).unwrap(), "tests-ab12");
        assert!(claim_name_with(&token, dir, "s2", &s).is_none(), "a child of the session inherits the variable");
        assert!(waiting_names(dir).is_empty());
        assert!(claim_name_with("../../etc/passwd", dir, "s3", &s).is_none());

        s.register("late", "codex", None, dir).unwrap();
        let token = leave_name(dir, "late", None).unwrap();
        assert!(claim_name_with(&token, dir, "s4", &s).is_none(), "taken while it was starting");
    }

    #[test]
    fn a_new_agent_does_not_think_it_is_the_one_that_started_it() {
        let l = Launch {
            dir: ".".into(),
            program: "/bin/agy".into(),
            argv: vec!["-i".into(), "do it".into()],
            token: Some("t1".into()),
            answers_trust: false,
        };
        let c = l.pane_command();
        for v in [
            "CLAUDE_CODE_SESSION_ID",
            "CODEX_THREAD_ID",
            "SMOOTH_AGENT_HANDLE",
            "CLAUDE_CODE_MESSAGING_TOKEN",
        ] {
            assert!(c.windows(2).any(|w| w[0] == "-u" && w[1] == v), "{v}");
        }
        assert_eq!(&c[c.len() - 4..], ["TH_SPAWN_TOKEN=t1", "/bin/agy", "-i", "do it"]);

        let own = [
            ("PATH", "/bin"),
            ("CLAUDE_CODE_USE_BEDROCK", "1"),
            ("CLAUDECODE", "1"),
            ("CODEX_SANDBOX", "seatbelt"),
            ("CMUX_SURFACE_ID", "x"),
            ("TERM", "dumb"),
            ("NO_COLOR", "1"),
            ("TH_SPAWN_TOKEN", "old"),
        ];
        let env = l.environment(own.into_iter().map(|(k, v)| (k.into(), v.into())));
        let env: Vec<_> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(
            env,
            [
                ("PATH", "/bin"),
                ("CLAUDE_CODE_USE_BEDROCK", "1"),
                ("TERM", "xterm-256color"),
                ("COLORTERM", "truecolor"),
                ("TH_SPAWN_TOKEN", "t1")
            ]
        );
    }

    #[test]
    fn the_tmux_server_is_not_mistaken_for_the_session() {
        assert!(is_codex_in("codex /bin/codex codex resume abc", "abc"));
        assert!(!is_codex_in("tmux tmux -L th new-session -- env codex resume abc", "abc"));
        assert!(!is_codex_in("codex /bin/codex codex", "abc"));
    }

    #[cfg(unix)]
    #[test]
    fn panes_open_right_then_below_and_again_right_when_closed() {
        use std::os::unix::fs::PermissionsExt as _;
        let tmp = tempfile::TempDir::new().unwrap();
        let (cmux, log) = (tmp.path().join("cmux"), tmp.path().join("log"));
        let script = format!(
            "#!/bin/sh\necho \"$5 $7\" >> '{}'\n[ \"$7\" = gone ] && exit 1\necho '{{\"surface_id\":\"new\"}}'\n",
            log.display()
        );
        std::fs::write(&cmux, script).unwrap();
        std::fs::set_permissions(&cmux, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cmux = cmux.to_str().unwrap();
        open_pane(cmux, "me", tmp.path(), "a-1").unwrap();
        open_pane(cmux, "me", tmp.path(), "b-1").unwrap();
        std::fs::write(tmp.path().join("panes/me"), "gone").unwrap();
        open_pane(cmux, "me", tmp.path(), "c-1").unwrap();
        assert_eq!(std::fs::read_to_string(log).unwrap(), "right me\ndown new\ndown gone\nright me\n");
        assert_eq!(quoted("it's"), r"'it'\''s'");
    }

    #[test]
    fn a_missing_folder_is_explained() {
        let (tmp, s) = store();
        let gone = tmp.path().join("gone");
        std::fs::create_dir(&gone).unwrap();
        s.register("ann", "codex", None, &gone).unwrap();
        let mut a = s.get_agent("ann").unwrap().unwrap();
        a.worktree = Some(gone.to_string_lossy().into_owned());
        let dirs = Dirs {
            home: tmp.path().into(),
            sessions: tmp.path().into(),
        };
        assert_eq!(folder(&dirs, &a, "s").unwrap(), gone);
        std::fs::remove_dir(&gone).unwrap();
        assert!(folder(&dirs, &a, "s").unwrap_err().to_string().contains("no longer exists"));
    }

    #[test]
    fn moving_an_agent_keeps_how_it_was_started() {
        let kept = |harness: &str, line: &str| kept_flags(harness, &line.split(' ').map(String::from).collect::<Vec<_>>()).join(" ");
        assert_eq!(
            kept(
                "claude",
                "/x/claude --session-id 12 --settings {} --model opus --permission-mode=plan --dangerously-skip-permissions fix"
            ),
            "--model opus --permission-mode=plan --dangerously-skip-permissions"
        );
        assert_eq!(kept("claude", "claude --resume 12 -- --model x"), "");
        assert_eq!(kept("codex", "codex -p work resume 12 --yolo"), "-p work --yolo");
        assert_eq!(kept("codex", "codex -m"), "");
        assert_eq!(kept("other", "x --model y"), "");
    }

    #[cfg(unix)]
    #[test]
    fn the_process_that_has_a_log_open_is_found() {
        if Command::new("lsof").arg("-v").output().is_err() {
            return;
        }
        let f = tempfile::NamedTempFile::new().unwrap();
        assert!(writers(f.path()).contains(&i64::from(std::process::id())));
        assert!(writers(Path::new("/gone")).is_empty());
    }
}
