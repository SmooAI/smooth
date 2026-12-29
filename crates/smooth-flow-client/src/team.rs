//! Who works on something: seats and teams, the models and templates to choose
//! from (`GET /api/board/teams`), and what to start (`POST /api/board/begin`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::board::{counted, harness_title, model_title};

/// One agent of a project, before it exists. Without a model or effort it runs
/// as its harness is set up.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    pub role: String,
    pub on: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default)]
    pub job: String,
}

impl Seat {
    #[must_use]
    pub fn new(role: &str, on: &str) -> Self {
        Self {
            role: role.into(),
            on: on.into(),
            ..Self::default()
        }
    }

    /// "Codex, GPT-6.3 Astra at high effort"
    #[must_use]
    pub fn runs_on(&self) -> String {
        let model = self.model.as_deref().map(|m| format!(", {}", model_title(m))).unwrap_or_default();
        let effort = self.effort.as_ref().map(|e| format!(" at {e} effort")).unwrap_or_default();
        format!("{}{model}{effort}", harness_title(&self.on))
    }

    /// `codex:gpt-6.3-astra@high`, as `th` reads it.
    #[must_use]
    pub fn short(&self) -> String {
        let model = self.model.as_ref().map(|m| format!(":{m}")).unwrap_or_default();
        let effort = self.effort.as_ref().map(|e| format!("@{e}")).unwrap_or_default();
        format!("{}{model}{effort}", self.on)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Team {
    pub lead: Seat,
    #[serde(default)]
    pub helpers: Vec<Seat>,
    /// The folder they all start in. Without one, the repo itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// They may trust that folder, so that no harness stops to ask.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<bool>,
}

impl Team {
    pub const MAX_HELPERS: usize = 5;

    /// One agent on `harness`.
    #[must_use]
    pub fn alone(harness: &str) -> Self {
        Self {
            lead: Seat::new("lead", harness),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn has_same_seats(&self, other: &Self) -> bool {
        self.lead == other.lead && self.helpers == other.helpers
    }

    /// Another helper, unless there are enough.
    pub fn add_helper(&mut self, harness: &str) {
        if self.helpers.len() >= Self::MAX_HELPERS {
            return;
        }
        let names = ["build", "design", "review", "test", "docs", "helper", "helper-2"];
        let free = names.iter().find(|n| self.helpers.iter().all(|h| h.role != **n)).unwrap_or(&"helper");
        self.helpers.push(Seat::new(free, harness));
    }

    /// "Claude Code, Opus 5.6 at high effort and 2 helpers"
    #[must_use]
    pub fn summary(&self) -> String {
        match self.helpers.len() {
            0 => self.lead.runs_on(),
            n => format!("{} and {}", self.lead.runs_on(), counted(n, "helper")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Model {
    pub id: String,
    #[serde(default)]
    pub efforts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Template {
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub why: String,
    #[serde(default)]
    pub is_mine: bool,
    pub team: Team,
    /// Why it can't be used on this computer.
    #[serde(default)]
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Teams {
    pub models: BTreeMap<String, Vec<Model>>,
    #[serde(default)]
    pub templates: Vec<Template>,
}

impl Teams {
    /// What effort can be set to. Without a model, what every model of the
    /// harness takes.
    #[must_use]
    pub fn efforts_for(&self, seat: &Seat) -> Vec<String> {
        let list = self.models.get(&seat.on).map(Vec::as_slice).unwrap_or_default();
        if let Some(m) = list.iter().find(|m| Some(&m.id) == seat.model.as_ref()) {
            return m.efforts.clone();
        }
        let all: Vec<&Vec<String>> = list.iter().map(|m| &m.efforts).filter(|e| !e.is_empty()).collect();
        let first = all.first().copied().cloned().unwrap_or_default();
        first.into_iter().filter(|e| all.iter().all(|m| m.contains(e))).collect()
    }

    /// `seat` without a model or effort that no longer goes with the rest.
    #[must_use]
    pub fn fitted(&self, mut seat: Seat, was: &Seat) -> Seat {
        if seat.on != was.on {
            seat.model = None;
            seat.effort = None;
        }
        if seat.effort.as_ref().is_some_and(|e| !self.efforts_for(&seat).contains(e)) {
            seat.effort = None;
        }
        seat
    }
}

/// Where something new starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spot {
    /// A folder there is.
    Folder(String),
    /// One to make, by its name.
    New(String),
    /// A repository to clone.
    Clone(String),
}

/// Something new to start: what the person wrote, where, and who works on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    pub said: String,
    pub spot: Spot,
    /// `None` for the usual agent.
    pub team: Option<Team>,
    /// The agents may trust the folder.
    pub trust: bool,
}

impl Start {
    /// What `th board begin` takes.
    #[must_use]
    pub fn body(&self) -> Value {
        let mut b = json!({ "said": self.said.trim(), "trust": self.trust });
        match &self.spot {
            Spot::Folder(root) => b["root"] = json!(root),
            Spot::New(name) => b["folder"] = json!(name.trim()),
            Spot::Clone(from) => b["clone"] = json!(from.trim()),
        }
        match &self.team {
            // One agent needs no project around it.
            Some(t) if t.helpers.is_empty() => b["on"] = json!(t.lead.short()),
            Some(t) => b["team"] = json!(t),
            None => {}
        }
        b
    }

    /// The folder it is about to work in, as people call it. `None` until it is said.
    #[must_use]
    pub fn folder_name(&self) -> Option<String> {
        let name = match &self.spot {
            Spot::Folder(root) => root.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default().to_string(),
            Spot::New(name) => name.clone(),
            Spot::Clone(from) => repo_name(from),
        };
        Some(name.trim().to_string()).filter(|n| !n.is_empty())
    }

    /// `th` says exactly what is wrong; this only knows whether something is missing.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.folder_name().is_some() && !self.said.trim().is_empty()
    }

    /// How many seconds to wait for it: a clone takes as long as it takes.
    #[must_use]
    pub const fn patience(&self) -> u64 {
        if matches!(self.spot, Spot::Clone(_)) {
            310
        } else {
            35
        }
    }
}

/// `git@host:me/app.git` makes a folder called `app`.
#[must_use]
pub fn repo_name(from: &str) -> String {
    let last = from.trim().split(['/', ':']).rfind(|p| !p.is_empty()).unwrap_or_default();
    last.strip_suffix(".git").unwrap_or(last).to_string()
}

/// Words that say nothing about the work.
const SMALL: &[&str] = &[
    "a", "an", "the", "to", "of", "for", "and", "in", "on", "with", "that", "which", "my", "our", "me", "i", "we", "want", "please", "can", "you", "it",
    "build", "make", "create", "write", "start", "add", "new", "app", "project",
];

/// "Build a recipe scaler that prints" is a folder called `recipe-scaler-prints`.
#[must_use]
pub fn suggested_folder(said: &str) -> String {
    let lower = said.to_lowercase();
    let words = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty() && !SMALL.contains(w));
    words.take(3).collect::<Vec<_>>().join("-")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;

    fn seat(on: &str, model: Option<&str>, effort: Option<&str>) -> Seat {
        Seat {
            model: model.map(Into::into),
            effort: effort.map(Into::into),
            ..Seat::new("lead", on)
        }
    }

    fn start(spot: Spot, team: Option<Team>) -> Start {
        Start {
            said: " Fix it ".into(),
            spot,
            team,
            trust: false,
        }
    }

    #[test]
    fn a_seat_says_what_it_runs_on() {
        let s = seat("codex", Some("gpt-6.3-astra"), Some("high"));
        assert_eq!(
            (s.runs_on().as_str(), s.short().as_str()),
            ("Codex, GPT-6.3 Astra at high effort", "codex:gpt-6.3-astra@high")
        );
        assert_eq!(
            (seat("claude", None, None).runs_on().as_str(), seat("claude", None, None).short().as_str()),
            ("Claude Code", "claude")
        );
    }

    #[test]
    fn a_team_grows_to_five_helpers_with_names_of_their_own() {
        let mut t = Team::alone("claude");
        assert_eq!(t.summary(), "Claude Code");
        t.add_helper("codex");
        assert_eq!(t.summary(), "Claude Code and 1 helper");
        for _ in 0..9 {
            t.add_helper("codex");
        }
        let roles: Vec<&str> = t.helpers.iter().map(|h| h.role.as_str()).collect();
        assert_eq!(roles, ["build", "design", "review", "test", "docs"]);
        assert!(!t.has_same_seats(&Team::alone("claude")));
    }

    #[test]
    fn an_effort_goes_with_its_model() {
        let teams: Teams = serde_json::from_value(json!({ "models": {
            "claude": [{ "id": "a", "efforts": ["low", "high"] }, { "id": "b", "efforts": ["high", "max"] }, { "id": "c", "efforts": [] }], "codex": [] } }))
        .expect("teams");
        assert_eq!(teams.efforts_for(&seat("claude", None, None)), ["high"]);
        assert_eq!(teams.efforts_for(&seat("claude", Some("b"), None)), ["high", "max"]);
        assert!(teams.efforts_for(&seat("codex", None, None)).is_empty() && teams.efforts_for(&seat("else", None, None)).is_empty());
        let was = seat("claude", Some("a"), Some("low"));
        assert_eq!(teams.fitted(seat("claude", Some("b"), Some("low")), &was).effort, None);
        assert_eq!(teams.fitted(seat("codex", Some("a"), Some("low")), &was), seat("codex", None, None));
        assert_eq!(teams.fitted(was.clone(), &was), was);
    }

    #[test]
    fn a_start_is_sent_as_th_takes_it() {
        assert_eq!(
            start(Spot::Folder("/r".into()), None).body(),
            json!({ "said": "Fix it", "root": "/r", "trust": false })
        );
        let one = Team {
            lead: seat("codex", None, Some("high")),
            ..Team::default()
        };
        assert_eq!(
            start(Spot::New(" x ".into()), Some(one.clone())).body(),
            json!({ "said": "Fix it", "folder": "x", "on": "codex@high", "trust": false })
        );
        let mut two = one;
        two.add_helper("claude");
        let b = start(Spot::Clone("git@h:me/app.git".into()), Some(two)).body();
        assert_eq!(
            (b["clone"].as_str(), b["team"]["helpers"][0]["role"].as_str()),
            (Some("git@h:me/app.git"), Some("build"))
        );
        assert!(b.get("on").is_none() && b["team"].get("dir").is_none());
    }

    #[test]
    fn a_start_is_ready_when_nothing_is_missing() {
        let s = start(Spot::Clone("https://h/me/app.git".into()), None);
        assert_eq!((s.folder_name().as_deref(), s.is_ready(), s.patience()), (Some("app"), true, 310));
        assert!(!start(Spot::New("  ".into()), None).is_ready());
        let s = Start {
            said: " ".into(),
            ..start(Spot::Folder("/a/b/".into()), None)
        };
        assert_eq!((s.folder_name().as_deref(), s.is_ready(), s.patience()), (Some("b"), false, 35));
        assert_eq!((repo_name("git@host:app"), repo_name(" ")), ("app".into(), String::new()));
    }

    #[test]
    fn a_folder_is_named_after_the_work() {
        assert_eq!(suggested_folder("Build a recipe scaler that prints nicely"), "recipe-scaler-prints");
        assert_eq!(suggested_folder("Make an app"), "");
    }
}
