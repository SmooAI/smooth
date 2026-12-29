//! Search: every action, project, agent and session behind one field. The
//! matching is the Mac app's (`CommandPalette.swift`).

use std::collections::HashSet;

use crate::board::{counted, Board, Place};
use crate::keymap::{Action, Keymap};
use crate::session::Session;
use crate::title;

/// A mark's meaning: a diamond, a dot, a ring, a check, a cross.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Ask,
    On,
    Quiet,
    Done,
    Dead,
}

impl Glyph {
    /// What somebody is doing, by the most urgent.
    #[must_use]
    pub const fn of(needs_you: bool, is_working: bool) -> Self {
        if needs_you {
            Self::Ask
        } else if is_working {
            Self::On
        } else {
            Self::Quiet
        }
    }

    #[must_use]
    pub const fn of_agent(a: &crate::board::Agent) -> Self {
        if a.is_live {
            Self::of(a.needs_you, a.is_working)
        } else {
            Self::Done
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Action(Action),
    Session(String),
    Place(Place),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub target: Target,
    pub title: String,
    pub detail: String,
    pub chord: Option<String>,
    pub glyph: Option<Glyph>,
}

/// The actions `is_listed` lets through, with their chords.
#[must_use]
pub fn actions(keymap: &Keymap, is_listed: impl Fn(Action) -> bool) -> Vec<Item> {
    Action::ALL
        .iter()
        .copied()
        // The sessions are listed by name, and the search is open already.
        .filter(|a| a.focus_session_index().is_none() && *a != Action::CommandPalette && is_listed(*a))
        .map(|a| Item {
            target: Target::Action(a),
            title: a.title().trim_end_matches('…').to_string(),
            detail: String::new(),
            chord: keymap.chord(a).map(|c| c.display(keymap.platform)),
            glyph: None,
        })
        .collect()
}

#[must_use]
pub fn board(b: &Board) -> Vec<Item> {
    let projects = b.projects().into_iter().map(|p| {
        let who = if p.card.is_done() {
            "finished".to_string()
        } else if p.crew.is_empty() {
            "nobody on it".to_string()
        } else {
            counted(p.crew.len(), "agent")
        };
        Item {
            title: p.title().to_string(),
            detail: format!("Project {} · {who}", p.card.id),
            chord: None,
            glyph: Some(Glyph::of(p.needs_you(), p.is_working())),
            target: Target::Place(p.place()),
        }
    });
    let closed = b.closed_agents(&HashSet::new());
    let agents = b.agents.iter().chain(&closed).map(|a| Item {
        target: Target::Place(Place::Agent(a.name.clone())),
        title: a.name.clone(),
        detail: format!("{} · {}", a.runs_on(), a.doing()),
        chord: None,
        glyph: Some(Glyph::of_agent(a)),
    });
    projects.chain(agents).collect()
}

#[must_use]
pub fn sessions<'a>(all: impl IntoIterator<Item = &'a Session>, home: &str) -> Vec<Item> {
    all.into_iter()
        .map(|s| {
            let project = title::folder_name(&s.project, home).unwrap_or_default();
            let parts = [project.as_str(), &s.kind, s.pearl_id.as_deref().unwrap_or_default()];
            Item {
                target: Target::Session(s.id.clone()),
                title: title::tab_title(s, home),
                detail: parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · "),
                chord: None,
                glyph: Some(session_glyph(s)),
            }
        })
        .collect()
}

/// The mark of a session of the fleet.
#[must_use]
pub const fn session_glyph(s: &Session) -> Glyph {
    use crate::session::SessionState as S;
    match s.state {
        S::NeedsYou => Glyph::Ask,
        S::Working | S::Starting => Glyph::On,
        S::Done => Glyph::Done,
        S::Dead => Glyph::Dead,
        _ => Glyph::Quiet,
    }
}

/// How well `token` matches `text` as an in-order subsequence, or `None`.
/// Prefix beats word start beats contiguous beats scattered.
#[must_use]
pub fn score(token: &str, text: &str) -> Option<i64> {
    let needle: Vec<char> = token.to_lowercase().chars().collect();
    let hay: Vec<char> = text.to_lowercase().chars().collect();
    if needle.is_empty() {
        return Some(0);
    }
    let mut total = 0;
    let mut last: Option<usize> = None;
    for c in needle {
        let at = last.map_or(0, |l| l + 1);
        let found = at + hay.get(at..)?.iter().position(|h| *h == c)?;
        total += 1;
        if found == 0 {
            total += 8;
        } else if !hay[found - 1].is_alphanumeric() {
            total += 6;
        }
        if last.is_some_and(|l| found == l + 1) {
            total += 4;
        }
        last = Some(found);
    }
    Some(total - i64::try_from(hay.len() / 16).unwrap_or(i64::MAX))
}

/// Every word of `query` must match the title or the detail. A title match
/// outranks a detail match, and ties keep the given order.
#[must_use]
pub fn filter(items: &[Item], query: &str) -> Vec<Item> {
    let mut scored: Vec<(i64, &Item)> = items
        .iter()
        .filter_map(|item| {
            let sum = query
                .split_whitespace()
                .map(|t| score(t, &item.title).map(|s| s * 2).max(score(t, &item.detail)))
                .sum::<Option<i64>>()?;
            Some((sum, item))
        })
        .collect();
    if !query.trim().is_empty() {
        scored.sort_by_key(|(sum, _)| std::cmp::Reverse(*sum));
    }
    scored.into_iter().map(|(_, i)| i.clone()).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;
    use crate::board::{Agent, Card, Repo};
    use crate::keymap::Platform;
    use crate::SessionState;

    fn item(title: &str, detail: &str) -> Item {
        Item {
            target: Target::Session(title.into()),
            title: title.into(),
            detail: detail.into(),
            chord: None,
            glyph: None,
        }
    }

    fn titles(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.title.as_str()).collect()
    }

    #[test]
    fn a_title_outranks_a_detail_and_every_word_must_match() {
        let all = [item("Split Right", "Panes"), item("Right", "x"), item("Kill", "right now")];
        assert_eq!(titles(&filter(&all, "right")), ["Right", "Split Right", "Kill"]);
        assert_eq!(titles(&filter(&all, "right pan")), ["Split Right"]);
        assert_eq!(titles(&filter(&all, " ")), ["Split Right", "Right", "Kill"], "nothing typed: as given");
        assert!(filter(&all, "zzz").is_empty());
        assert_eq!(score("abc", "ab"), None);
        assert_eq!(score("", "ab"), Some(0));
    }

    #[test]
    fn it_finds_projects_agents_and_sessions() {
        let agent = |name: &str, asks: bool| Agent {
            name: name.into(),
            harness: "claude".into(),
            is_live: true,
            needs_you: asks,
            ago: "1m".into(),
            ..Agent::default()
        };
        let login = Card {
            id: "Login".into(),
            kind: "project".into(),
            title: "Login".into(),
            who: Some(agent("ada", false)),
            ..Card::default()
        };
        let b = Board {
            agents: vec![agent("ada", false), agent("bob", true)],
            repos: vec![Repo {
                root: "/r".into(),
                cards: vec![login],
                ..Repo::default()
            }],
            closed: Some(vec![Agent {
                is_live: false,
                ..agent("old", false)
            }]),
            ..Board::default()
        };
        let items = board(&b);
        assert_eq!(titles(&items), ["Login", "ada", "bob", "old"]);
        assert_eq!(items[0].detail, "Project Login · 1 agent");
        assert_eq!(items.iter().map(|i| i.glyph).collect::<Vec<_>>()[2..], [Some(Glyph::Ask), Some(Glyph::Done)]);
        assert_eq!(filter(&items, "bob")[0].target, Target::Place(Place::Agent("bob".into())));

        let mut s = Session::new("x", "claude", SessionState::Dead);
        s.title = "Fix it".into();
        s.project = "/w/app".into();
        let found = sessions([&s], "/home/me");
        assert_eq!(
            (found[0].title.as_str(), found[0].detail.as_str(), found[0].glyph),
            ("Fix it", "app · claude", Some(Glyph::Dead))
        );
    }

    #[test]
    fn actions_come_from_the_keymap_without_focus_and_search_itself() {
        let map = Keymap::defaults(Platform::Other);
        let all = actions(&map, |a| a != Action::Inbox);
        let find = |a: Action| all.iter().find(|i| i.target == Target::Action(a));
        assert_eq!(
            find(Action::NewSession).map(|i| (i.title.as_str(), i.chord.as_deref())),
            Some(("New Session", Some("Ctrl+Shift+N")))
        );
        assert!([Action::FocusSession1, Action::CommandPalette, Action::Inbox]
            .into_iter()
            .all(|a| find(a).is_none()));
    }
}
