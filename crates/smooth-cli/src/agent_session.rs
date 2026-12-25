//! `th spawn` and `th resume`: start a named agent on any harness, and open it
//! again by that name.
//!
//! No daemon: a person's terminal becomes the agent, and an agent (which has no
//! terminal to give) starts it in the background under tmux, where `th resume`
//! finds it. Claude Code and `OpenCode` accept a session id up front, so their
//! name is on record before they start. Codex and Antigravity choose their own;
//! they get a single-use token and claim the name in their first hook.

use std::collections::HashSet;
use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anstream::println;
use anyhow::{bail, Context, Result};
use owo_colors::OwoColorize;
use smooth_flow::harness::{render_argv, Manifest, Registry, Vars};
use smooth_pearls::{MailAgent, MailStore};

use crate::mail::{current_session_id, session_state_dir, SESSION_ID_VARS};
use crate::mail_backend::Mail;
use crate::mail_delivery::is_safe_id;
use crate::mail_roster::{commands, is_harness, with_closed, Dirs};

/// Carries the token to a harness that picks its own session id.
pub const TOKEN_VAR: &str = "TH_SPAWN_TOKEN";
/// A tmux server of its own, so nothing here touches the person's sessions.
const TMUX_SOCKET: &str = "th";
const REOPENED: &str = "This session was reopened in the background so that other agents can reach it. Say \"ready\" and wait for a message.";
/// Says which session a process belongs to. A new agent must not inherit it.
const OUTER_SESSION_VARS: [&str; 15] = [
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
];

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
        let (launch, session) = prepare(store, name, &harness, &engine.starting_in(&dir), dir, &prompt, None)?;
        if let Some(id) = session.filter(|_| harness.name == "opencode") {
            title_later(name, &["--session", &id], false);
        }
        return Err(launch.here());
    }
    let started = start_in_background(store, name, &harness, &engine, dir, &prompt)?;
    println!("{} started {} on {} in the background", "✓".green().bold(), name.green().bold(), seat.runs_on());
    show_pane(name, &started.tmux, args.pane);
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
    pub tmux: String,
    /// It can be messaged already. Otherwise it takes its name once it runs.
    pub has_name: bool,
}

pub fn start_in_background(store: &MailStore, name: &str, harness: &Manifest, engine: &Engine, dir: PathBuf, prompt: &str) -> Result<Started> {
    let tmux = tmux_name(name);
    let engine = &engine.starting_in(&dir);
    let (launch, session) = prepare(store, name, harness, engine, dir, prompt, Some(&tmux))?;
    if let Err(e) = launch.in_tmux(&tmux) {
        // Nothing runs under this name, so don't leave it taken.
        if let Some(id) = &session {
            let _ = store.remove_agent(name);
            let _ = std::fs::remove_file(session_state_dir().join(id));
        }
        return Err(e);
    }
    match (harness.name.as_str(), &session) {
        ("opencode", Some(id)) => title_later(name, &["--session", id], true),
        ("codex" | "antigravity", _) => title_later(name, &["--tmux", &tmux], true),
        _ => {}
    }
    Ok(Started {
        tmux,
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
    tmux: Option<&str>,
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
        // It has its name, so the "pick a better one" reminder is not for it.
        std::fs::write(state.join(format!("{id}.nudged")), "")?;
        remember_tmux(&state, id, tmux)?;
    } else {
        token = Some(leave_name(&state, name, tmux)?);
    }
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
    if let Some(tmux) = starting(&session_state_dir(), name.trim()) {
        if has_person() && !args.background && !args.pane {
            return Err(attach(&tmux));
        }
        if args.pane {
            show_pane(name.trim(), &tmux, true);
            return Ok(());
        }
        println!("{name} is still starting. It may be waiting for your user to answer a question: th resume {name}");
        return Ok(());
    }
    let name = store.resolve_recipient(&name)?;
    let agent = store.get_agent(&name)?.with_context(|| format!("no agent called '{name}'"))?;
    let dirs = Dirs::real();
    let session = store
        .session_of(&name)?
        .filter(|s| is_safe_id(s))
        .with_context(|| format!("'{name}' has no recorded session to open. th resume lists the ones that do"))?;
    let harness = harness_of(&agent.harness)?;
    let person = has_person() && !args.background && !args.pane;

    match running(&dirs.sessions, &agent, &session) {
        Running::Background(tmux) if person => return Err(attach(&tmux)),
        Running::Background(tmux) if args.pane => {
            show_pane(&name, &tmux, true);
            return Ok(());
        }
        Running::Background(_) => {
            println!("{name} is already running in the background. Message it: th msg send {name} \"…\"");
            return Ok(());
        }
        Running::Elsewhere(pid) => bail!(
            "{name} is already open{}. Two copies of one session would overwrite each other, so use it there or close it first",
            terminal_of(pid).map_or_else(String::new, |t| format!(" in another terminal ({t}, process {pid})"))
        ),
        Running::No => {}
    }

    let launch = reopening(&harness, &Engine::default(), folder(&dirs, &agent, &session)?, &session)?;
    if person {
        return Err(launch.here());
    }
    let tmux = reopen(store, &dirs, &agent, &session, &harness, launch)?;
    println!(
        "{} {} is back, in the background on {}",
        "✓".green().bold(),
        name.green().bold(),
        label(&harness)
    );
    show_pane(&name, &tmux, args.pane);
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

/// Open a closed session in the background. Returns its tmux session.
fn reopen(store: &MailStore, dirs: &Dirs, agent: &MailAgent, session: &str, harness: &Manifest, mut launch: Launch) -> Result<String> {
    if harness.name == "antigravity" {
        // It listens for mail from its first turn on, so it needs one.
        launch.argv.extend(["-i".to_string(), REOPENED.to_string()]);
    }
    let tmux = tmux_name(&agent.name);
    launch.in_tmux(&tmux)?;
    // Until its hooks run again the list would call it closed.
    store.register(&agent.name, &agent.harness, pane_pid(&tmux), &launch.dir)?;
    remember_tmux(&dirs.sessions, session, Some(&tmux))?;
    Ok(tmux)
}

/// Make sure that an agent th started before is running, opening it again if it
/// was closed. `false` when it is gone for good and a new one has to take over.
pub fn bring_back(store: &MailStore, name: &str, engine: &Engine) -> Result<bool> {
    if starting(&session_state_dir(), name).is_some() {
        return Ok(true);
    }
    let Some(agent) = store.get_agent(name)? else { return Ok(false) };
    let Some(session) = store.session_of(name)?.filter(|s| is_safe_id(s)) else {
        return Ok(false);
    };
    let dirs = Dirs::real();
    if running(&dirs.sessions, &agent, &session) != Running::No {
        return Ok(true);
    }
    let Ok(dir) = folder(&dirs, &agent, &session) else { return Ok(false) };
    let harness = harness_of(&agent.harness)?;
    let tmux = reopen(store, &dirs, &agent, &session, &harness, reopening(&harness, engine, dir, &session)?)?;
    show_pane(name, &tmux, false);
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

fn leave_name(state: &Path, name: &str, tmux: Option<&str>) -> Result<String> {
    let token = uuid::Uuid::new_v4().simple().to_string();
    let dir = state.join("spawned");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(&token), format!("{name}\n{}", tmux.unwrap_or_default()))?;
    Ok(token)
}

/// The tmux session of an agent that runs but has not taken its name yet.
fn starting(state: &Path, name: &str) -> Option<String> {
    waiting_names(state).into_iter().find(|(n, t)| n == name && has_tmux(t)).map(|(_, t)| t)
}

fn waiting_names(state: &Path) -> Vec<(String, String)> {
    std::fs::read_dir(state.join("spawned"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|note| note.split_once('\n').map(|(n, t)| (n.to_string(), t.to_string())))
        .filter(|(_, t)| !t.is_empty())
        .collect()
}

/// The name this session was started under. Works once: anything started from
/// inside the session inherits the variable, and must not take the name.
pub fn claim_name(state: &Path, session: &str, store: &MailStore) -> Option<String> {
    let token = std::env::var(TOKEN_VAR).ok()?;
    claim_name_with(&token, state, session, store)
}

// ── The name inside the harness itself ────────────────────────────────

/// Give a session its agent's name in the harness's own list of sessions too.
/// On its own, because the session has to be up first. A name that doesn't get
/// there changes nothing else, so nobody waits for it.
fn title_later(name: &str, session: &[&str], in_tmux: bool) {
    let Ok(th) = std::env::current_exe() else { return };
    let args = ["agent", "title", name].into_iter().chain(session.iter().copied());
    if in_tmux {
        // Harnesses end everything that a command of theirs has started. The
        // tmux server is not one of those.
        let command: Vec<String> = std::iter::once(th.to_string_lossy().as_ref()).chain(args).map(quoted).collect();
        let _ = tmux().args(["run-shell", "-b", &format!("{} >/dev/null 2>&1", command.join(" "))]).output();
        return;
    }
    let mut c = Command::new(th);
    c.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let _ = c.spawn();
}

/// The other end of [`title_later`]: `OpenCode` has a request for it, Codex and
/// Antigravity a command to type.
pub fn title(name: &str, session: Option<&str>, tmux_name: Option<&str>) -> Result<()> {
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
    let Some(tmux_name) = tmux_name else { return Ok(()) };
    let pane = format!("={tmux_name}:");
    let mut has_typed = false;
    // The person may first have to answer a question, so be patient.
    let mut looks = 800;
    while looks > 0 {
        looks -= 1;
        std::thread::sleep(every);
        let screen = tmux().args(["capture-pane", "-p", "-t", &pane]).output()?;
        let cursor = tmux().args(["display-message", "-p", "-t", &pane, "#{cursor_x} #{cursor_y}"]).output()?;
        if !screen.status.success() {
            return Ok(());
        }
        let screen = String::from_utf8_lossy(&screen.stdout);
        if !can_type(&screen, &String::from_utf8_lossy(&cursor.stdout)) || (has_typed && is_titled(&screen, name)) {
            continue;
        }
        tmux().args(["send-keys", "-t", &pane, "-l", &format!("/rename {name}")]).output()?;
        // Text and Enter at once would look like a paste.
        std::thread::sleep(every);
        tmux().args(["send-keys", "-t", &pane, "Enter"]).output()?;
        // Codex thinks of a title of its own after its first turn, and that
        // replaces this one. So look again until the time is up.
        if has_typed || !screen.contains('›') {
            return Ok(());
        }
        has_typed = true;
        looks = 200;
        std::thread::sleep(every);
    }
    Ok(())
}

/// Codex shows the title in its status line, below the prompt.
fn is_titled(screen: &str, name: &str) -> bool {
    let below = screen.lines().rev().take_while(|l| !l.starts_with('›'));
    below.flat_map(|l| l.split(" · ")).any(|part| part.trim() == name)
}

/// The cursor waits in an empty prompt: no question is open that the keys would
/// answer, and nobody is typing.
fn can_type(screen: &str, cursor: &str) -> bool {
    use smooth_tmux::detect::{detect_state, PaneState};
    let mut at = cursor.split_whitespace().map(str::parse::<usize>);
    let (Some(Ok(x)), Some(Ok(y))) = (at.next(), at.next()) else { return false };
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
    let (name, tmux) = note.split_once('\n')?;
    let _ = remember_tmux(state, session, Some(tmux).filter(|t| !t.is_empty()));
    // Someone may have taken the name while it was starting.
    let is_free = store.get_agent(name).ok()?.is_none();
    is_free.then(|| name.to_string())
}

// ── Where a session runs ──────────────────────────────────────────────

#[derive(Debug, PartialEq, Eq)]
enum Running {
    /// Started by th; the tmux session it is in.
    Background(String),
    Elsewhere(i64),
    No,
}

fn running(state: &Path, agent: &MailAgent, session: &str) -> Running {
    let tmux = std::fs::read_to_string(state.join("tmux").join(session)).unwrap_or_default();
    let tmux = tmux.trim();
    if !tmux.is_empty() && has_tmux(tmux) {
        return Running::Background(tmux.to_string());
    }
    // OpenCode sessions live in its shared server, so any number can look on.
    if agent.harness == "opencode" {
        return Running::No;
    }
    let all = commands();
    if let Some(p) = agent.pid.filter(|p| all.get(p).is_some_and(|c| is_harness(c))) {
        return Running::Elsewhere(p);
    }
    // Codex records no process, but a resumed one names its session.
    all.iter()
        .find(|(_, c)| is_codex_in(c, session))
        .map_or(Running::No, |(p, _)| Running::Elsewhere(*p))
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

fn tmux_name(name: &str) -> String {
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect();
    format!("{safe}-{}", &uuid::Uuid::new_v4().simple().to_string()[..4])
}

fn remember_tmux(state: &Path, session: &str, tmux: Option<&str>) -> Result<()> {
    let file = state.join("tmux").join(session);
    match tmux {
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

fn tmux() -> Command {
    let mut c = Command::new("tmux");
    c.args(["-L", TMUX_SOCKET]);
    c
}

/// The tmux session a background agent was started in.
pub fn terminal_name(session: &str) -> Option<String> {
    terminal_in(&session_state_dir(), session)
}

pub fn terminal_in(state: &Path, session: &str) -> Option<String> {
    let name = std::fs::read_to_string(state.join("tmux").join(session)).ok()?;
    Some(name.trim().to_string()).filter(|n| !n.is_empty())
}

/// Become the terminal of a running background agent. Unlike `th resume` this
/// never starts one: closing the view must not close the agent.
///
/// # Errors
/// Returns an error when the agent has no terminal of its own.
pub async fn show_terminal(agent: &str) -> Result<()> {
    let mail = Mail::open().await?;
    let session = local(&mail)?.session_of(agent)?;
    let name = session
        .as_deref()
        .and_then(terminal_name)
        .filter(|n| has_tmux(n))
        .with_context(|| format!("{agent} doesn't run in the background, so it has no terminal to show here"))?;
    Err(attach(&name))
}

/// The person said that agents may trust `dir`, so answer Claude Code's question
/// about it. Gives up quietly: then the question is there for the person.
fn answer_trust(tmux_name: &str, dir: &Path) {
    let pane = format!("={tmux_name}:");
    for _ in 0..60 {
        let Ok(o) = tmux().args(["capture-pane", "-p", "-t", &pane]).output() else {
            return;
        };
        let screen = String::from_utf8_lossy(&o.stdout).into_owned();
        let key = trust_key(&screen, dir);
        if let Some(key) = key {
            let _ = tmux().args(["send-keys", "-t", &pane, key]).output();
        }
        let has_prompt = || !screen.contains("Trust this folder?") && screen.lines().any(|l| l.starts_with('❯'));
        if !o.status.success() || key == Some("Enter") || has_prompt() {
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
    let Some(name) = terminal_name(session) else {
        return false;
    };
    tmux().args(["capture-pane", "-p", "-t", &format!("={name}:")]).output().is_ok_and(|o| {
        o.status.success() && smooth_tmux::detect::detect_state(&String::from_utf8_lossy(&o.stdout)) == smooth_tmux::detect::PaneState::AwaitingApproval
    })
}

/// The tmux sessions of all background agents.
pub fn terminals() -> HashSet<String> {
    let out = tmux().args(["list-sessions", "-F", "#{session_name}"]).output();
    out.map_or_else(
        |_| HashSet::new(),
        |o| String::from_utf8_lossy(&o.stdout).lines().map(ToString::to_string).collect(),
    )
}

fn has_tmux(name: &str) -> bool {
    tmux()
        .args(["has-session", "-t", &format!("={name}")])
        .output()
        .is_ok_and(|o| o.status.success())
}

fn pane_pid(name: &str) -> Option<i64> {
    let out = tmux().args(["list-panes", "-t", &format!("={name}"), "-F", "#{pane_pid}"]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().next()?.trim().parse().ok()
}

// ── Panes ─────────────────────────────────────────────────────────────

/// Show a background agent beside this terminal, when asked to or when the
/// setting says so. The agent runs either way, so trouble here is only a note.
pub fn show_pane(name: &str, tmux: &str, asked: bool) {
    if !asked && !smooth_policy::settings::get_bool("spawn.panes") {
        return;
    }
    let Some((cmux, caller)) = in_cmux() else {
        if asked {
            println!("  {}", "no pane: that only works inside cmux".yellow());
        }
        return;
    };
    match open_pane(&cmux, &caller, &session_state_dir(), tmux) {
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
fn open_pane(cmux: &str, caller: &str, state: &Path, tmux: &str) -> Result<()> {
    let last = state.join("panes").join(caller);
    let command = format!("env -u TMUX tmux -L {TMUX_SOCKET} attach-session -t '={tmux}'");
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

/// Returns only when it fails.
fn attach(name: &str) -> anyhow::Error {
    let mut c = tmux();
    // tmux refuses to open inside another tmux unless told it's fine.
    c.env_remove("TMUX").args(["attach-session", "-t", &format!("={name}")]);
    become_command(c)
}

/// Turn this process into `c`, so the terminal is the agent's alone.
fn become_command(mut c: Command) -> anyhow::Error {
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

    fn in_tmux(&self, name: &str) -> Result<()> {
        let out = tmux()
            .args(["new-session", "-d", "-x", "200", "-y", "50", "-s", name, "-c"])
            .arg(&self.dir)
            .arg("--")
            .args(self.pane_command())
            .output()
            .context("starting an agent in the background needs tmux (brew install tmux)")?;
        if !out.status.success() {
            bail!("tmux could not start it: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        // The page and the pane around it already say whose terminal this is.
        let _ = tmux().args(["set-option", "-t", &format!("={name}:"), "status", "off"]).output();
        // A harness that can't start is gone right away, and its pane with it.
        std::thread::sleep(std::time::Duration::from_millis(1500));
        if !has_tmux(name) {
            bail!("{} stopped right after it started. Try it in a terminal to see why", self.program.display());
        }
        if self.answers_trust {
            answer_trust(name, &self.dir);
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
    fn names_that_would_confuse_mail_or_tmux_are_refused() {
        assert!(check_name("fix-login2").is_ok());
        for bad in ["", "-x", "Fix", "a b", "a.b", "a:b", "../x", "all", &"x".repeat(61)] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
        assert!(tmux_name("cc.smoo:x@y").starts_with("cc-smoo-x-y-"));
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
        assert!(can_type(screen, "2 2\n"));
        assert!(!can_type(screen, "9 2\n"), "someone is typing");
        assert!(!can_type(screen, "2 0\n") && !can_type(screen, ""));
        let asks = "  Do you trust the contents of this directory?\n› 1. Yes, continue\n  2. No, quit\n  Press enter to continue";
        assert!(!can_type(asks, "2 1"));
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
}
