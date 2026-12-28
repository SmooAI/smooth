//! Who works on a project: the agent that leads it and the helpers it may use,
//! each on a harness, a model and an effort the person chose.
//!
//! Choosing helpers for a project **is** the approval to use them, so only a
//! person can change them (see [`require_person`]). The leader starts one with
//! `th project ask`, when it first has something for it: a helper nobody needs
//! costs nothing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use smooth_pearls::{MailStore, Pearl, PearlStore};

use crate::agent_session::{self, Engine, EFFORTS};

/// One agent of a project, before it exists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    /// What the leader calls it: `design`, `build`, `review`.
    pub role: String,
    /// `claude`, `codex`, `opencode` or `antigravity`.
    pub on: String,
    /// `None`: whatever the harness is set to.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    /// What it is for, in a sentence the leader reads.
    #[serde(default)]
    pub job: String,
}

impl Seat {
    fn new(role: &str, on: &str, model: &str, effort: &str, job: &str) -> Self {
        let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
        Self {
            role: role.into(),
            on: on.into(),
            model: some(model),
            effort: some(effort),
            job: job.into(),
        }
    }

    /// Read `codex`, `codex:gpt-6.3-astra` or `codex:gpt-6.3-astra@high`.
    ///
    /// # Errors
    /// Returns an error if it names no harness that th can start.
    pub fn parse(role: &str, text: &str) -> Result<Self> {
        let (rest, effort) = text.trim().rsplit_once('@').unwrap_or((text.trim(), ""));
        let (on, model) = rest.split_once(':').unwrap_or((rest, ""));
        let role = role.trim();
        Ok(Self::new(
            role,
            &agent_session::harness_of(on)?.name,
            model.trim(),
            effort.trim(),
            usual_job(role),
        ))
    }

    pub fn engine(&self) -> Engine {
        Engine {
            model: self.model.clone(),
            effort: self.effort.clone(),
            trust: false,
        }
    }

    /// "Codex, GPT-6.3 Astra at high effort"
    pub fn runs_on(&self) -> String {
        let mut out = harness_name(&self.on);
        if let Some(m) = &self.model {
            out.push_str(", ");
            out.push_str(&model_name(m));
        }
        if let Some(e) = &self.effort {
            out.push_str(&format!(" at {e} effort"));
        }
        out
    }
}

/// `claude-opus-5-6` is Opus 5.6, `gpt-6.3-astra` is GPT-6.3 Astra. The web app
/// has the same in `flow.ts`.
pub fn model_name(id: &str) -> String {
    if id.contains('/') {
        return id.to_string();
    }
    let is_number = |w: &str| w.starts_with(|c: char| c.is_ascii_digit());
    let mut out = String::new();
    let mut was_number = false;
    // A date at the end says which build it is, not which model.
    for w in id.trim_start_matches("claude-").split('-').filter(|w| w.len() < 8 || !is_number(w)) {
        let sep = match (w, out.as_str()) {
            (_, "") => "",
            (_, "GPT") => "-",
            _ if was_number && is_number(w) => ".",
            _ => " ",
        };
        out.push_str(sep);
        was_number = is_number(w);
        if w == "gpt" {
            out.push_str("GPT");
        } else {
            let mut c = w.chars();
            out.extend(c.next().map(|f| f.to_ascii_uppercase()));
            out.push_str(c.as_str());
        }
    }
    out
}

fn harness_name(on: &str) -> String {
    agent_session::harness_of(on).map_or_else(|_| on.to_string(), |h| agent_session::label(&h).to_string())
}

fn usual_job(role: &str) -> &'static str {
    match role {
        "design" => "Design and build what people see: layout, components, styling.",
        "build" => "Write the code for one task at a time, with its tests.",
        "review" => "Read a finished change and look for bugs and missing cases. Change nothing.",
        "test" => "Write and run tests, and try the result like a user would.",
        "docs" => "Write and update the documentation.",
        _ => "",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lineup {
    pub lead: Seat,
    #[serde(default)]
    pub helpers: Vec<Seat>,
    /// The folder they all start in. `None`: the repo itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<PathBuf>,
    /// The person lets them trust that folder, so that no harness stops to ask.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub trust: bool,
}

impl Default for Lineup {
    fn default() -> Self {
        Self {
            lead: Seat::new("lead", "claude", "", "", ""),
            helpers: Vec::new(),
            dir: None,
            trust: false,
        }
    }
}

pub const MAX_HELPERS: usize = 5;

impl Lineup {
    /// The team of a project that nobody chose one for.
    pub fn usual() -> Self {
        // A setting that can't be read must not stop a project.
        let lead = agent_session::default_agent().and_then(|a| Seat::parse("lead", &a).ok());
        lead.map_or_else(Self::default, |lead| Self { lead, ..Self::default() })
    }

    /// Where they start, for a project of the repo at `root`.
    pub fn place(&self, root: &Path) -> PathBuf {
        self.dir.clone().unwrap_or_else(|| root.to_path_buf())
    }

    /// How to start `seat` there.
    pub fn engine(&self, seat: &Seat) -> Engine {
        Engine {
            trust: self.trust,
            ..seat.engine()
        }
    }

    /// Settle what "opus" means, so that a project keeps its model when a newer
    /// one comes out.
    pub fn pin(&mut self, models: &Models) {
        let claude = models.0.get("claude").map(Vec::as_slice).unwrap_or_default();
        for s in std::iter::once(&mut self.lead).chain(&mut self.helpers).filter(|s| s.on == "claude") {
            let newest = |family: &String| {
                claude
                    .iter()
                    .find(|m| m.id.strip_prefix("claude-").and_then(|id| id.split('-').next()) == Some(family))
            };
            if let Some(m) = s.model.as_ref().and_then(newest) {
                s.model = Some(m.id.clone());
            }
        }
    }

    /// Make the folder absolute, and see that agents can work on the project there.
    fn settle_place(&mut self, root: &Path) -> Result<()> {
        let home = dirs_next::home_dir().unwrap_or_default();
        if let Some(d) = self.dir.take().filter(|d| !d.as_os_str().is_empty()) {
            let full = d.strip_prefix("~").map_or_else(|_| root.join(&d), |rest| home.join(rest));
            let full = full
                .canonicalize()
                .ok()
                .filter(|f| f.is_dir())
                .with_context(|| format!("no folder {}", d.display()))?;
            // In another repo they would not find the project.
            if smooth_pearls::store::resolve_project_root(&full) != root {
                bail!("{} is not in {}. Make a project there instead", full.display(), root.display());
            }
            self.dir = Some(full).filter(|f| f != root);
        }
        let place = self.place(root);
        if self.trust && agent_session::is_too_wide(&place) {
            bail!("{} is too much to trust at once. Choose a folder inside it", place.display());
        }
        Ok(())
    }

    /// # Errors
    /// Says which part can't work here: a harness that isn't installed, a model
    /// it doesn't offer, or two helpers of the same name.
    pub fn check(&self, models: &Models) -> Result<()> {
        if self.helpers.len() > MAX_HELPERS {
            bail!("at most {MAX_HELPERS} helpers; more agents spend their time coordinating");
        }
        for (i, h) in self.helpers.iter().enumerate() {
            let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
            if h.role.is_empty() || h.role.len() > 24 || h.role.starts_with('-') || !h.role.chars().all(is_plain) || h.role == "lead" {
                bail!(
                    "'{}' can't be a helper's name. Use lowercase letters, digits and dashes, for example: design",
                    h.role
                );
            }
            if self.helpers[..i].iter().any(|o| o.role == h.role) {
                bail!("two helpers are called '{}'", h.role);
            }
        }
        match self.missing(models).first() {
            Some(m) => bail!("{m}"),
            None => Ok(()),
        }
    }

    /// What this computer lacks for it, in words for the person.
    pub fn missing(&self, models: &Models) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for s in std::iter::once(&self.lead).chain(&self.helpers) {
            out.extend(lacks(s, models).filter(|m| !out.contains(m)));
        }
        out
    }
}

fn lacks(s: &Seat, models: &Models) -> Option<String> {
    let name = harness_name(&s.on);
    let Some(list) = models.0.get(&s.on) else {
        return Some(format!("{name} isn't installed"));
    };
    if let Err(e) = s.engine().check(&s.on) {
        return Some(e.to_string());
    }
    let id = s.model.as_ref()?;
    // An empty list means that the harness didn't say, not that it has none.
    // Claude Code takes full names too, and can't list them.
    if list.is_empty() || (s.on == "claude" && id.starts_with("claude-")) {
        return None;
    }
    let Some(m) = list.iter().find(|m| m.id == *id) else {
        return Some(format!("{name} has no model {id} here"));
    };
    let e = s.effort.as_ref().filter(|e| !m.efforts.contains(e))?;
    Some(format!("{id} on {name} has no effort {e}"))
}

// ── What each harness offers ──────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub efforts: Vec<String>,
}

/// Installed harnesses and their models.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Models(pub BTreeMap<String, Vec<Model>>);

#[derive(Serialize, Deserialize)]
struct Kept {
    /// Which programs said so. Another one may have other models.
    programs: Vec<PathBuf>,
    models: Models,
}

/// They change with an update of a harness, not by the minute.
const KEPT: Duration = Duration::from_secs(6 * 60 * 60);

fn efforts(all: &[&str]) -> Vec<String> {
    all.iter().map(ToString::to_string).collect()
}

/// Claude Code can't list its models. It does keep a price list of them, newest
/// versions included; without that, the ones known when this was written.
fn claude_models(settings: &str) -> Vec<Model> {
    const KNOWN: [&str; 4] = ["claude-opus-5-6", "claude-fable-5-2", "claude-sonnet-5-6", "claude-haiku-5-5"];
    /// Versions of each kind worth offering.
    const RECENT: usize = 3;
    let v: serde_json::Value = serde_json::from_str(settings).unwrap_or_default();
    let listed: Vec<&str> = v["additionalModelCostsCache"]
        .as_object()
        .map(|o| o.keys().map(String::as_str).collect())
        .unwrap_or_default();
    let version = |id: &str| -> Vec<u32> { id.split('-').skip(2).filter(|p| p.len() < 8).filter_map(|p| p.parse().ok()).collect() };
    let mut out = Vec::new();
    for known in KNOWN {
        let kind = known.trim_end_matches(|c: char| c.is_ascii_digit() || c == '-');
        let mut ids: Vec<&str> = listed.iter().copied().filter(|id| id.starts_with(kind) && !version(id).is_empty()).collect();
        ids.sort_by_key(|id| std::cmp::Reverse(version(id)));
        ids.truncate(RECENT);
        if ids.is_empty() {
            ids.push(known);
        }
        out.extend(ids.into_iter().map(|id| Model {
            id: id.into(),
            efforts: efforts(&EFFORTS),
        }));
    }
    out
}

/// `codex debug models` prints JSON.
fn codex_models(out: &str) -> Vec<Model> {
    let v: serde_json::Value = serde_json::from_str(out).unwrap_or_default();
    v["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["visibility"].as_str().is_none_or(|v| v == "list"))
        .filter_map(|m| {
            Some(Model {
                id: m["slug"].as_str()?.to_string(),
                efforts: m["supported_reasoning_levels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e["effort"].as_str().filter(|e| EFFORTS.contains(e)).map(ToString::to_string))
                    .collect(),
            })
        })
        .collect()
}

/// `agy models` prints one line per model and effort: `gemini-4-neon-high<tab>Gemini Neon (High)`.
fn antigravity_models(out: &str) -> Vec<Model> {
    let mut all: Vec<Model> = Vec::new();
    for id in out.lines().filter_map(|l| l.split_once('\t')).map(|(id, _)| id.trim()) {
        let (base, effort) = id.rsplit_once('-').filter(|(_, e)| EFFORTS.contains(e)).unwrap_or((id, ""));
        let at = all.iter().position(|m| m.id == base).unwrap_or_else(|| {
            all.push(Model {
                id: base.into(),
                efforts: Vec::new(),
            });
            all.len() - 1
        });
        if !effort.is_empty() {
            all[at].efforts.push(effort.into());
        }
    }
    for m in &mut all {
        m.efforts.sort_by_key(|e| EFFORTS.iter().position(|x| x == e));
    }
    all
}

fn opencode_models(out: &str) -> Vec<Model> {
    let ids = out.lines().map(str::trim).filter(|l| l.contains('/') && !l.contains(' '));
    ids.map(|id| Model {
        id: id.into(),
        efforts: Vec::new(),
    })
    .collect()
}

async fn ask_harness(name: &str) -> Option<Vec<Model>> {
    let program = agent_session::harness_of(name).and_then(|h| agent_session::installed(&h)).ok()?;
    let args: &[&str] = match name {
        "claude" => {
            let file = dirs_next::home_dir().unwrap_or_default().join(".claude.json");
            return Some(claude_models(&std::fs::read_to_string(file).unwrap_or_default()));
        }
        "codex" => &["debug", "models"],
        _ => &["models"],
    };
    let mut c = tokio::process::Command::new(program);
    c.args(args).stdin(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(10), c.output()).await.ok().and_then(Result::ok);
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    Some(match name {
        "codex" => codex_models(&text),
        "antigravity" => antigravity_models(&text),
        _ => opencode_models(&text),
    })
}

/// What the installed harnesses offer, asked again every few hours.
pub async fn models() -> Models {
    let file = crate::mail::session_state_dir().join("models.json");
    let programs: Vec<PathBuf> = ["claude", "codex", "opencode", "antigravity"]
        .into_iter()
        .filter_map(|h| agent_session::harness_of(h).and_then(|h| agent_session::installed(&h)).ok())
        .collect();
    let is_fresh = std::fs::metadata(&file)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|age| age < KEPT));
    if is_fresh {
        let kept: Option<Kept> = std::fs::read_to_string(&file).ok().and_then(|s| serde_json::from_str(&s).ok());
        if let Some(kept) = kept.filter(|k| k.programs == programs) {
            return kept.models;
        }
    }
    let (a, b, c, d) = tokio::join!(ask_harness("claude"), ask_harness("codex"), ask_harness("opencode"), ask_harness("antigravity"));
    let found = [("claude", a), ("codex", b), ("opencode", c), ("antigravity", d)];
    let models = Models(found.into_iter().filter_map(|(n, m)| Some((n.to_string(), m?))).collect());
    let kept = Kept { programs, models };
    // One that didn't answer is asked again next time.
    if kept.models.0.values().all(|m| !m.is_empty()) {
        let _ = std::fs::create_dir_all(crate::mail::session_state_dir());
        let _ = std::fs::write(&file, serde_json::to_string(&kept).unwrap_or_default());
    }
    kept.models
}

// ── Templates ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Template {
    pub name: String,
    pub title: String,
    /// When to pick it.
    pub about: String,
    /// What that rests on. Empty for the person's own.
    pub why: String,
    pub is_mine: bool,
    pub team: Lineup,
}

/// The ones that come with th. Where the numbers are from, and when:
/// `docs/Engineering/Team-Templates.md`. Claude's become the newest version when
/// they are offered; the others are exact, so check that page when a vendor
/// ships a new one.
fn built_in() -> Vec<Template> {
    let of = |name: &str, title: &str, about: &str, why: &str, lead: Seat, helpers: Vec<Seat>| Template {
        name: name.into(),
        title: title.into(),
        about: about.into(),
        why: why.into(),
        is_mine: false,
        team: Lineup {
            lead,
            helpers,
            ..Lineup::default()
        },
    };
    let lead = |model: &str| Seat::new("lead", "claude", model, "high", "");
    let own_version = "Design and build what people see. Make your own version; another designer makes one too.";
    vec![
        of(
            "solo",
            "One agent",
            "Most work, and anything where every part depends on the others.",
            "Coding splits up badly: agents that share one change spend tokens on keeping each other informed.",
            lead("opus"),
            vec![],
        ),
        of(
            "build",
            "Build and check",
            "A list of separate tasks. Codex writes, Claude plans and checks.",
            "In one 2026 study a Claude review lifted Codex's results from 72% to 90%. Claude alone reached 91%, so pick this to spread work over two plans, not for quality.",
            lead("opus"),
            vec![Seat::new("build", "codex", "gpt-6.3-astra", "high", usual_job("build"))],
        ),
        of(
            "design",
            "Two designs",
            "Something people look at. Two agents each make a version and you pick.",
            "GPT-6.3 Astra leads the frontend rankings that people vote on. Gemini Neon is in the top ten for about a quarter of the cost.",
            lead("opus"),
            vec![
                Seat::new("design", "codex", "gpt-6.3-astra", "high", own_version),
                Seat::new("design-2", "antigravity", "gemini-4-neon", "high", own_version),
            ],
        ),
        of(
            "feature",
            "Whole feature",
            "A feature with a screen, a server side and a check at the end.",
            "The screen goes to the model people rank first for it. The check comes from an agent that didn't write the code; in one study Neon caught 90% of wrong changes, but doubted a third of the right ones.",
            lead("opus"),
            vec![
                Seat::new("design", "codex", "gpt-6.3-astra", "high", usual_job("design")),
                Seat::new("build", "claude", "sonnet", "high", usual_job("build")),
                Seat::new("review", "antigravity", "gemini-4-neon", "high", usual_job("review")),
            ],
        ),
        of(
            "thrifty",
            "Easy on your limits",
            "Many small, clear tasks, or when a plan is nearly used up.",
            "On frontend work Gemini Helium ranks level with Neon for less than half the cost, and it counts against your Google plan.",
            lead("sonnet"),
            vec![Seat::new("build", "antigravity", "gemini-helium", "high", usual_job("build"))],
        ),
    ]
}

/// The person's own first, then the ones that come with th.
///
/// # Errors
/// Returns an error if the store can't be read.
pub fn templates(store: &PearlStore, models: &Models) -> Result<Vec<Template>> {
    let mut all: Vec<Template> = store
        .team_templates()?
        .into_iter()
        .filter_map(|(name, json)| {
            Some(Template {
                title: name.clone(),
                name,
                about: String::new(),
                why: String::new(),
                is_mine: true,
                team: serde_json::from_str(&json).ok()?,
            })
        })
        .collect();
    all.extend(built_in());
    all.iter_mut().for_each(|t| t.team.pin(models));
    Ok(all)
}

/// # Errors
/// Returns an error if there is no such template.
pub fn template(store: &PearlStore, models: &Models, name: &str) -> Result<Lineup> {
    let all = templates(store, models)?;
    match all.iter().find(|t| t.name == name) {
        Some(t) => Ok(t.team.clone()),
        None => bail!(
            "no template '{name}'. There are: {}",
            all.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// # Errors
/// Returns an error if the name is unusable or belongs to a built-in one.
pub fn save_template(store: &PearlStore, name: &str, team: &Lineup) -> Result<()> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 40 || name.starts_with('-') || name.contains(char::is_control) {
        bail!("give the template a short name");
    }
    if built_in().iter().any(|t| t.name == name) {
        bail!("'{name}' comes with th. Choose another name");
    }
    // Where one project's agents work, and that they may trust it, is no
    // matter of the next one's.
    let team = Lineup {
        dir: None,
        trust: false,
        ..team.clone()
    };
    store.save_team_template(name, &serde_json::to_string(&team)?)
}

// ── A project's own ───────────────────────────────────────────────────

/// Who the person chose for `project`. `None`: nobody in particular.
///
/// # Errors
/// Returns an error if the store can't be read.
pub fn of(store: &PearlStore, project: &str) -> Result<Option<Lineup>> {
    store
        .project_team(project)?
        .map(|j| serde_json::from_str(&j).context("read the project's team"))
        .transpose()
}

/// # Errors
/// Returns an error if an agent runs this, or the team can't work here.
pub async fn choose(store: &PearlStore, project: &Pearl, team: Lineup) -> Result<Lineup> {
    let team = settled(store, team).await?;
    store.set_project_team(&project.id, &serde_json::to_string(&team)?)?;
    Ok(team)
}

/// `team` with exact models and folder, if it can work here.
///
/// # Errors
/// As [`choose`], which is the same for a project that exists.
pub async fn settled(store: &PearlStore, mut team: Lineup) -> Result<Lineup> {
    require_person()?;
    let models = models().await;
    team.pin(&models);
    team.check(&models)?;
    team.settle_place(store.project_root())?;
    Ok(team)
}

/// Choosing who may work on something is the person's approval, so an agent
/// can't do it in their name.
///
/// # Errors
/// Returns an error inside an agent session.
pub fn require_person() -> Result<()> {
    if crate::mail::current_session_id().is_some() {
        bail!("your user chooses who works on a project. Tell them what you would change; they can do it on the board or with th project team");
    }
    Ok(())
}

/// The part of the leader's instructions about its helpers.
pub fn told_to_lead(project: &str, helpers: &[Seat]) -> String {
    if helpers.is_empty() {
        return format!(
            "- Do the tasks yourself or with your own subagents. If other agents would help, propose a team with th team start \"<goal>\" --project {project} --member <agent>, which your user approves."
        );
    }
    let list: String = helpers.iter().map(|h| format!("\n  - {}: {}. {}", h.role, h.runs_on(), h.job)).collect();
    format!(
        "- Your user chose these helpers for you, already approved:{list}
  Give one work with th project ask {project} <helper> \"<task>\" --pearl <task id>. It starts then, and keeps what it learned for the next task. Its answer comes as a message that wakes you, so carry on with something else or end your turn. Never wait for it with sleep.
- A helper sees only what you write to it: say what to do, where, what is already decided, and how to know it is right. Give it work that stands on its own, and never two of them the same files. Do small things yourself.
- You answer for the result. Check a helper's work by running it, and treat a review as advice: confirm what it found before you change anything for it."
    )
}

const START_SECS: u64 = 60;

/// Give a helper a task on its leader's behalf, starting it if need be.
/// Returns its name and the message id.
///
/// # Errors
/// Returns an error if this isn't the leader, or the helper can't start.
pub async fn ask(store: &PearlStore, mail: &MailStore, project: &Pearl, role: &str, task: &str, pearl: Option<&str>) -> Result<(String, String)> {
    let session = crate::mail::current_session_id()
        .context("only the agent that leads a project can ask its helpers. Tell the leader what you want instead: th board")?;
    let leader = project.assigned_to.as_deref().unwrap_or_default();
    if mail.session_of(leader)?.as_deref() != Some(session.as_str()) {
        bail!("only the agent that leads {} can ask its helpers", project.id);
    }
    let team = of(store, &project.id)?.unwrap_or_else(Lineup::usual);
    let Some(seat) = team.helpers.iter().find(|h| h.role == role) else {
        let known = team.helpers.iter().map(|h| h.role.as_str()).collect::<Vec<_>>().join(", ");
        let known = if known.is_empty() {
            "It has none".to_string()
        } else {
            format!("It has: {known}")
        };
        bail!("{} has no helper '{role}'. {known}", project.id);
    };
    if task.trim().is_empty() {
        bail!("say what {role} should do");
    }
    // Before anything starts, so that a refusal leaves nothing behind.
    if let Some(p) = pearl {
        if store.project_of(p)?.id != project.id {
            bail!("{p} is not a task of {}", project.id);
        }
    }
    let open = mail.team_led_by(&session)?;
    if let Some(t) = open.as_ref().filter(|t| t.project.as_deref() != Some(project.id.as_str())) {
        bail!(
            "you lead {0} ({1}) already, which is not for this project. End it first: th team end {0}",
            t.id,
            t.goal
        );
    }

    let name = seated(store, mail, project, &team, seat).await?;
    let open = if let Some(t) = open {
        t
    } else {
        let goal: String = project.title.chars().take(smooth_pearls::team_store::MAX_GOAL_CHARS).collect();
        let t = mail.create_team(leader, &session, &goal)?;
        mail.set_team_project(&t.id, &project.id)?;
        t
    };
    mail.add_team_member(&open, &name)?;
    // Approved when the person chose the helper. Nobody else on the team is.
    let chosen: Vec<_> = mail.team_members(&open.id)?.into_iter().filter(|m| m.agent == name).collect();
    mail.approve_team(&open.id, &chosen)?;
    let id = mail.send_team_task(&session, &name, task, pearl)?;
    if let Some(p) = pearl {
        crate::project::claim(store, p, &name)?;
    }
    Ok((name, id))
}

/// The running agent for a seat: the one that had it, else a new one.
async fn seated(store: &PearlStore, mail: &MailStore, project: &Pearl, team: &Lineup, seat: &Seat) -> Result<String> {
    let engine = team.engine(seat);
    // On another model since: that is another agent.
    let runs_on = seat.runs_on();
    let had = store
        .seat_agents(&project.id)?
        .into_iter()
        .find(|(role, on, _)| *role == seat.role && *on == runs_on);
    let name = match had.map(|(_, _, agent)| agent) {
        Some(n) if agent_session::bring_back(mail, &n, &engine)? => n,
        _ => {
            let taken = mail.list_agents()?.into_iter().map(|a| a.name).collect();
            let name = crate::board::agent_name(&format!("{} {}", seat.role, crate::board::without_key(&project.title)), &taken);
            let harness = agent_session::harness_of(&seat.on)?;
            let started = agent_session::start_in_background(mail, &name, &harness, &engine, team.place(store.project_root()), crate::team::MEMBER_PROMPT)?;
            store.set_seat_agent(&project.id, &seat.role, &runs_on, &name)?;
            agent_session::show_pane(&name, &started.terminal, false);
            name
        }
    };
    for _ in 0..START_SECS {
        if mail.session_of(&name)?.is_some() {
            return Ok(name);
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    bail!("{name} is still starting. It may be asking your user something, which they see with: th resume {name}. Tell them, and try the same command again later")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_models() -> Models {
        let list = |ids: &[&str], e: &[&str]| -> Vec<Model> {
            ids.iter()
                .map(|id| Model {
                    id: (*id).into(),
                    efforts: efforts(e),
                })
                .collect()
        };
        Models(BTreeMap::from([
            ("claude".into(), claude_models("")),
            ("codex".into(), list(&["gpt-6.3-astra"], &EFFORTS)),
            (
                "antigravity".into(),
                list(&["gemini-4-neon", "gemini-helium"], &["low", "medium", "high", "xhigh"]),
            ),
            ("opencode".into(), list(&["opencode/kimi-k3"], &[])),
        ]))
    }

    fn named(name: &str) -> Lineup {
        built_in().into_iter().find(|t| t.name == name).unwrap().team
    }

    #[test]
    fn a_seat_reads_harness_model_and_effort() {
        let s = Seat::parse("design", "codex:gpt-6.3-astra@high").unwrap();
        assert_eq!(
            (s.on.as_str(), s.model.as_deref(), s.effort.as_deref()),
            ("codex", Some("gpt-6.3-astra"), Some("high"))
        );
        assert!(!s.job.is_empty());
        assert_eq!(s.runs_on(), "Codex, GPT-6.3 Astra at high effort");
        for (id, name) in [
            ("claude-opus-5-6", "Opus 5.6"),
            ("claude-opus-5", "Opus 5"),
            ("claude-haiku-4-5-20251001", "Haiku 4.5"),
            ("gemini-4-neon", "Gemini 4 Neon"),
            ("gemini-helium", "Gemini Helium"),
            ("gpt-6-sol", "GPT-6 Sol"),
            ("opencode/kimi-k3", "opencode/kimi-k3"),
            ("opus", "Opus"),
        ] {
            assert_eq!(model_name(id), name);
        }
        let s = Seat::parse("x", "gemini").unwrap();
        assert_eq!((s.on.as_str(), s.model, s.effort), ("antigravity", None, None));
        assert_eq!(Seat::parse("x", "claude@max").unwrap().effort.as_deref(), Some("max"));
        assert!(Seat::parse("x", "vim").is_err());
    }

    #[test]
    fn every_built_in_template_works_with_all_harnesses() {
        let all = built_in();
        for t in &all {
            let mut team = t.team.clone();
            team.pin(&all_models());
            team.check(&all_models()).unwrap_or_else(|e| panic!("{}: {e}", t.name));
            assert!(!t.about.is_empty() && !t.why.is_empty(), "{}", t.name);
            assert!(t.team.helpers.iter().all(|h| !h.job.is_empty()), "{}", t.name);
        }
        assert!(all[0].team.helpers.is_empty(), "the first one is the plain one");
    }

    #[test]
    fn what_is_missing_is_named() {
        let mut m = all_models();
        m.0.remove("codex");
        let mut t = named("build");
        t.pin(&m);
        assert_eq!(t.missing(&m), ["Codex isn't installed"]);
        assert!(t.check(&m).is_err());
        m.0.insert("codex".into(), vec![]);
        assert!(t.check(&m).is_ok(), "a harness that gave no list is not held against it");

        let bad = |text: &str| {
            let mut t = Lineup::default();
            t.helpers.push(Seat::parse("build", text).unwrap());
            t.missing(&all_models())
        };
        assert_eq!(bad("codex:gpt-9").len(), 1);
        assert_eq!(bad("antigravity:gemini-4-neon@max").len(), 1);
        assert_eq!(bad("opencode@high").len(), 1);
        assert!(bad("claude:claude-opus-5-6").is_empty(), "full names are fine too");
        assert_eq!(bad("claude:claude-x --dangerously").len(), 1, "no second argument inside a name");
    }

    #[test]
    fn helpers_need_names_of_their_own() {
        let with = |roles: &[&str]| {
            let t = Lineup {
                helpers: roles.iter().map(|r| Seat::parse(r, "claude").unwrap()).collect(),
                ..Lineup::default()
            };
            t.check(&all_models())
        };
        assert!(with(&["design", "design-2"]).is_ok());
        for bad in [&["design", "design"][..], &["lead"], &[""], &["-x"], &["a b"], &["a", "b", "c", "d", "e", "f"]] {
            assert!(with(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn model_lists_are_read_as_the_harnesses_print_them() {
        let codex = r#"{"models":[{"slug":"gpt-6.3-astra","visibility":"list","supported_reasoning_levels":[{"effort":"low"},{"effort":"ultra"}]},{"slug":"codex-auto-review","visibility":"hide","supported_reasoning_levels":[]}]}"#;
        assert_eq!(
            codex_models(codex),
            [Model {
                id: "gpt-6.3-astra".into(),
                efforts: efforts(&["low"])
            }]
        );
        assert!(codex_models("not json").is_empty());
        let agy = "Fetching available models...\ngemini-4-neon-xhigh\tGemini Neon (XHigh)\ngemini-4-neon-low\tGemini Neon (Low)\ngemini-pro-orchestrator\tOrchestrator\n";
        let got = antigravity_models(agy);
        assert_eq!(got[0].id, "gemini-4-neon");
        assert_eq!(got[0].efforts, ["low", "xhigh"]);
        assert_eq!((got[1].id.as_str(), got[1].efforts.len()), ("gemini-pro-orchestrator", 0));
        assert_eq!(opencode_models("opencode/kimi-k3\nsome note\n").len(), 1);
    }

    #[test]
    fn own_templates_come_first_and_cannot_replace_a_built_in() {
        let tmp = tempfile::tempdir().unwrap();
        let s = PearlStore::open_with_db(&tmp.path().join("p.db"), tmp.path()).unwrap();
        save_template(&s, "Mine", &Lineup::default()).unwrap();
        assert!(save_template(&s, "design", &Lineup::default()).is_err());
        assert!(save_template(&s, "  ", &Lineup::default()).is_err());
        let trusting = Lineup {
            dir: Some("/x".into()),
            trust: true,
            ..Lineup::default()
        };
        save_template(&s, "Mine", &trusting).unwrap();
        let all = templates(&s, &all_models()).unwrap();
        assert!(all[0].is_mine && all[0].name == "Mine");
        assert_eq!(all[0].team, Lineup::default(), "a template trusts no folder");
        assert_eq!(all[1].team.lead.runs_on(), "Claude Code, Opus 5.6 at high effort", "exact, not just opus");
        assert_eq!(all.len(), built_in().len() + 1);
        assert!(template(&s, &all_models(), "nope").unwrap_err().to_string().contains("solo"));
    }

    #[test]
    fn claude_models_are_exact_and_the_newest_first() {
        let ids = |s: &str| claude_models(s).into_iter().map(|m| m.id).collect::<Vec<_>>();
        let cache = r#"{"additionalModelCostsCache":{"claude-opus-5":{},"claude-opus-4-8":{},"claude-opus-5-10":{},"claude-opus-5-6":{},"claude-haiku-4-5-20251001":{},"other":{}}}"#;
        assert_eq!(
            ids(cache),
            [
                "claude-opus-5-10",
                "claude-opus-5-6",
                "claude-opus-5",
                "claude-fable-5-2",
                "claude-sonnet-5-6",
                "claude-haiku-4-5-20251001"
            ]
        );
        assert_eq!(ids("not json").len(), 4);
    }

    #[test]
    fn agents_start_in_the_chosen_folder_of_the_same_repo() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap().join("repo");
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::create_dir_all(root.join("../other")).unwrap();
        let git = std::process::Command::new("git").arg("-C").arg(&root).args(["init", "-q"]).status().unwrap();
        assert!(git.success());
        let settle = |dir: &str, trust| {
            let mut t = Lineup {
                dir: Some(dir.into()),
                trust,
                ..Lineup::default()
            };
            t.settle_place(&root).map(|()| t)
        };
        let t = settle("app", true).unwrap();
        assert_eq!(t.place(&root), root.join("app"));
        assert!(t.engine(&t.lead).trust);
        assert_eq!(settle(root.to_str().unwrap(), false).unwrap().dir, None, "the repo itself needs no entry");
        assert_eq!(settle("", false).unwrap().place(&root), root);
        for bad in ["../other", "nope", "~/no-such-folder"] {
            assert!(settle(bad, false).is_err(), "{bad}");
        }
        let home = dirs_next::home_dir().unwrap().canonicalize().unwrap();
        for wide in [Path::new("/"), &home, home.parent().unwrap()] {
            let mut t = Lineup {
                trust: true,
                ..Lineup::default()
            };
            assert!(t.settle_place(wide).is_err(), "{}", wide.display());
        }
    }

    #[test]
    fn a_leader_with_helpers_is_told_how_to_use_them() {
        let said = told_to_lead("th-1", &named("build").helpers);
        assert!(
            said.contains("- build: Codex, GPT-6.3 Astra at high effort.") && said.contains("th project ask th-1 <helper>"),
            "{said}"
        );
        assert!(told_to_lead("th-1", &[]).contains("th team start"));
    }
}
