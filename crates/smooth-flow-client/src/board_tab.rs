//! A project's or an agent's tab (the Mac's `BoardTab.swift`).
//!
//! It has a pane for every agent on it, the leader first, and the terminals split off from an agent
//! beside it. The board decides which panes there are; the person decides which
//! of them are on screen.
//!
//! An agent stands in [`Tab::sessions`] as `agent:<name>`, the id its terminal
//! has on the flow socket too, so a pane is attached the same way whatever it
//! shows.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::board::{Agent, Place};
use crate::pane::{Direction, Node, PaneId, Tab};

const AGENT: &str = "agent:";
/// The share of the leader, or of an agent beside its terminals.
const LEAD: f64 = 0.6;

/// The session id of an agent's terminal.
#[must_use]
pub fn agent_session(name: &str) -> String {
    format!("{AGENT}{name}")
}

/// The agent whose terminal `session` is, if it is one's.
#[must_use]
pub fn agent_of(session: &str) -> Option<&str> {
    session.strip_prefix(AGENT).filter(|n| !n.is_empty())
}

/// The board half of a [`Tab`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardView {
    pub place: Place,
    pub title: String,
    /// The one agent that has the whole tab. `None` shows everybody.
    pub only: Option<String>,
    /// Closed by hand, so they stay away until the project is opened again.
    pub closed: BTreeSet<String>,
    /// Panes with a terminal, and the agent each belongs to ("" for none).
    pub terminals: BTreeMap<PaneId, String>,
    /// Terminals closed by hand: they run on, and come back with the agent.
    pub closed_terminals: BTreeSet<String>,
    /// How the others stood while one agent and its terminals have the tab.
    pub away: BTreeMap<String, Node>,
}

impl BoardView {
    #[must_use]
    pub fn new(place: Place, title: &str) -> Self {
        Self {
            place,
            title: title.to_string(),
            only: None,
            closed: BTreeSet::new(),
            terminals: BTreeMap::new(),
            closed_terminals: BTreeSet::new(),
            away: BTreeMap::new(),
        }
    }

    /// Whose page belongs beside the terminals.
    #[must_use]
    pub fn subject(&self) -> Place {
        self.only.clone().map_or_else(|| self.place.clone(), Place::Agent)
    }
}

const fn leaf(pane: PaneId) -> Node {
    Node::Leaf { pane }
}

fn split(horizontal: bool, first: Node, second: Node, fraction: f64) -> Node {
    Node::Split {
        horizontal,
        first: Box::new(first),
        second: Box::new(second),
        fraction,
    }
}

impl Tab {
    /// The tab of `place`, with one pane that waits for [`Self::sync`].
    #[must_use]
    pub fn of_place(pane: PaneId, place: Place, title: &str) -> Self {
        let mut t = Self::new(pane, None);
        t.board = Some(BoardView::new(place, title));
        t
    }

    /// The agents that have a pane, on screen or put away.
    fn agents(&self) -> BTreeMap<PaneId, String> {
        self.sessions.iter().filter_map(|(p, s)| agent_of(s).map(|a| (*p, a.to_string()))).collect()
    }

    /// The agent in the focused pane.
    #[must_use]
    pub fn focused_agent(&self) -> Option<&str> {
        self.board.as_ref()?;
        agent_of(self.sessions.get(&self.focused)?)
    }

    /// The agent the focused pane belongs to: its own, or the one its terminal
    /// was split off from.
    #[must_use]
    pub fn focused_parent(&self) -> Option<&str> {
        self.focused_agent()
            .or_else(|| self.board.as_ref()?.terminals.get(&self.focused).map(String::as_str))
    }

    /// Show one agent, or everybody again. The caller syncs.
    pub fn show_only(&mut self, name: Option<&str>) {
        let pane = self.agents().into_iter().find(|(_, a)| Some(a.as_str()) == name).map(|(p, _)| p);
        let Some(b) = &mut self.board else { return };
        b.only = name.map(str::to_string);
        b.closed_terminals.clear();
        match name {
            Some(n) => {
                b.closed.remove(n);
            }
            None => b.closed.clear(),
        }
        self.zoomed = None;
        if let Some(pane) = pane {
            self.focused = pane;
        }
    }

    /// A terminal beside the focused pane, belonging to the same agent. Its
    /// pane is `new`; the caller puts a shell in it.
    pub fn split_terminal(&mut self, direction: Direction, new: PaneId) {
        let parent = self.focused_parent().unwrap_or_default().to_string();
        self.split(direction, new);
        self.sessions.remove(&new);
        if let Some(b) = &mut self.board {
            b.terminals.insert(new, parent);
        }
    }

    /// Drop the panes of terminals that are gone for good.
    pub fn drop_terminals(&mut self, is_gone: impl Fn(&str) -> bool) {
        let Some(b) = &mut self.board else { return };
        let gone: Vec<PaneId> = b
            .terminals
            .keys()
            .copied()
            .filter(|p| self.sessions.get(p).is_some_and(|s| is_gone(s)))
            .collect();
        for pane in gone {
            b.terminals.remove(&pane);
            self.sessions.remove(&pane);
            if let Some(rest) = self.root.removing(pane) {
                self.root = rest;
            }
        }
    }

    /// Bring the panes in line with who is on it now, the leader first. The
    /// layout is only rebuilt when somebody came or went, so a divider the
    /// person moved stays. An agent and its terminals (`children`: session and
    /// agent) stay together, the way the person arranged them. `fresh` makes
    /// pane ids.
    pub fn sync(&mut self, crew: &[Agent], children: &[(String, String)], mut fresh: impl FnMut() -> PaneId) {
        let Some(mut b) = self.board.take() else { return };
        if b.only.as_ref().is_some_and(|o| !crew.iter().any(|a| a.name == *o)) {
            b.only = None;
        }
        let names = names_shown(crew, &b);

        let here: BTreeSet<String> = self.sessions.values().cloned().collect();
        for (session, agent) in children {
            if !here.contains(session) && !b.closed_terminals.contains(session) {
                let pane = fresh();
                b.terminals.insert(pane, agent.clone());
                self.sessions.insert(pane, session.clone());
                self.zoomed = None;
            }
        }

        let was = self.focused;
        let had = self.sessions.get(&was).and_then(|s| agent_of(s)).map(str::to_string);
        let all = self.agents();
        let mut agents: BTreeMap<PaneId, String> = all.iter().filter(|(_, a)| names.contains(a)).map(|(p, a)| (*p, a.clone())).collect();
        let mut free: Vec<PaneId> = self
            .panes()
            .into_iter()
            .filter(|p| !agents.contains_key(p) && !b.terminals.contains_key(p))
            .collect();
        for name in &names {
            if !agents.values().any(|a| a == name) {
                let pane = if free.is_empty() { fresh() } else { free.remove(0) };
                agents.insert(pane, name.clone());
            }
        }
        // Terminals outlive the agent they were split off from.
        let left: BTreeSet<String> = b.terminals.values().filter(|a| !names.contains(a)).cloned().collect();
        let groups: Vec<(String, Node)> = names
            .iter()
            .chain(&left)
            .filter_map(|n| group(n, &agents, &b.terminals, b.away.get(n).unwrap_or(&self.root)).map(|g| (n.clone(), g)))
            .collect();
        // One agent with terminals: only these are laid out. Without any, the
        // agent's pane is zoomed and nobody moves.
        let alone = b.only.clone().filter(|o| b.terminals.values().any(|a| a == o));
        let is_laid_out = |n: &String| alone.as_ref().is_none_or(|a| a == n);
        let mut nodes: Vec<Node> = groups.iter().filter(|(n, _)| is_laid_out(n)).map(|(_, g)| g.clone()).collect();
        if nodes.is_empty() {
            // An empty tab keeps the one pane that says nobody is here.
            nodes.push(leaf(free.first().copied().unwrap_or_else(&mut fresh)));
        }
        b.away = groups.into_iter().filter(|(n, _)| !is_laid_out(n)).collect();
        for pane in all.keys() {
            self.sessions.remove(pane);
        }
        for (pane, name) in &agents {
            self.sessions.insert(*pane, agent_session(name));
        }
        let now: BTreeSet<PaneId> = nodes.iter().flat_map(Node::leaves).collect();
        if now != self.panes().into_iter().collect() {
            let divider = match &self.root {
                Node::Split {
                    horizontal: true,
                    first,
                    fraction,
                    ..
                } if matches!(**first, Node::Leaf { .. }) => *fraction,
                _ => LEAD,
            };
            self.root = arrange(nodes, divider);
        }

        let pane_of = |name: Option<&String>| agents.iter().find(|(_, a)| Some(*a) == name).map(|(p, _)| *p);
        let only = pane_of(b.only.as_ref());
        let stays = b.terminals.contains_key(&was) && self.root.contains(was) && (b.only.is_none() || alone.is_some());
        self.focused = if stays {
            was
        } else {
            only.or_else(|| pane_of(had.as_ref()))
                .filter(|p| self.root.contains(*p))
                .unwrap_or_else(|| self.root.leaves()[0])
        };
        let zoom = only.filter(|_| alone.is_none()).or_else(|| self.zoomed.filter(|z| self.root.contains(*z)));
        self.zoomed = zoom.filter(|_| self.panes().len() > 1);
        self.board = Some(b);
    }
}

/// Who gets a pane. Somebody who has stopped has little to show next to the
/// rest.
fn names_shown(crew: &[Agent], b: &BoardView) -> Vec<String> {
    let open = |a: &&Agent| !b.closed.contains(&a.name);
    let shown: Vec<&Agent> = crew
        .iter()
        .filter(|a| Some(&a.name) == b.only.as_ref() || ((a.is_live || a.has_terminal) && open(a)))
        .collect();
    let shown = if shown.is_empty() { crew.iter().filter(open).collect() } else { shown };
    shown.into_iter().map(|a| a.name.clone()).collect()
}

/// An agent's pane and its terminals, as they stand in `tree`. What is missing
/// there is added: the agent left of its terminals.
fn group(name: &str, agents: &BTreeMap<PaneId, String>, terminals: &BTreeMap<PaneId, String>, tree: &Node) -> Option<Node> {
    let own = agents.iter().find(|(_, a)| *a == name).map(|(p, _)| *p);
    let mine: Vec<PaneId> = terminals.iter().filter(|(_, a)| *a == name).map(|(p, _)| *p).collect();
    let mut node = tree
        .leaves()
        .into_iter()
        .filter(|p| Some(*p) != own && !mine.contains(p))
        .try_fold(tree.clone(), |t, gone| t.removing(gone));
    if let Some(own) = own {
        if !node.as_ref().is_some_and(|n| n.contains(own)) {
            node = Some(node.map_or_else(|| leaf(own), |n| split(true, leaf(own), n, LEAD)));
        }
    }
    for id in mine {
        node = Some(match node {
            None => leaf(id),
            Some(n) if n.contains(id) => n,
            Some(n) => match n.leaves().as_slice() {
                [_] => split(true, n, leaf(id), LEAD),
                all => n.splitting(all[all.len() - 1], Direction::Down, id),
            },
        });
    }
    node
}

/// The leader large on the left. Up to three helpers in a column beside it,
/// more in two.
fn arrange(mut nodes: Vec<Node>, divider: f64) -> Node {
    let lead = nodes.remove(0);
    let count = nodes.len();
    if count == 0 {
        return lead;
    }
    if count <= 3 {
        return split(true, lead, stack(nodes), divider);
    }
    let rest = nodes.split_off(count.div_ceil(2));
    split(true, lead, split(true, stack(nodes), stack(rest), 0.5), divider.min(0.5))
}

fn stack(mut nodes: Vec<Node>) -> Node {
    #[allow(clippy::cast_precision_loss, reason = "a handful of panes")]
    let share = 1.0 / nodes.len() as f64;
    let first = nodes.remove(0);
    if nodes.is_empty() {
        first
    } else {
        split(false, first, stack(nodes), share)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "unwrap is the idiom for test assertions")]
mod tests {
    use super::*;
    use crate::pane::Rect;

    const B: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
    };

    fn agent(name: &str) -> Agent {
        Agent {
            name: name.into(),
            harness: "claude".into(),
            is_live: true,
            has_terminal: true,
            ..Agent::default()
        }
    }

    fn place() -> Place {
        Place::Project {
            root: "/r".into(),
            id: "p".into(),
        }
    }

    /// A tab and the ids it hands out.
    struct T {
        t: Tab,
        next: PaneId,
    }

    impl T {
        fn new(crew: &[Agent]) -> Self {
            let mut t = Self {
                t: Tab::of_place(1, place(), "P"),
                next: 1,
            };
            t.sync(crew);
            t
        }

        fn sync(&mut self, crew: &[Agent]) {
            self.sync_with(crew, &[]);
        }

        fn sync_with(&mut self, crew: &[Agent], children: &[(&str, &str)]) {
            let children: Vec<_> = children.iter().map(|(s, a)| ((*s).to_string(), (*a).to_string())).collect();
            let next = &mut self.next;
            self.t.sync(crew, &children, || {
                *next += 1;
                *next
            });
        }

        fn shell(&mut self, direction: Direction, session: &str) -> PaneId {
            self.next += 1;
            self.t.split_terminal(direction, self.next);
            self.t.sessions.insert(self.next, session.into());
            self.next
        }

        fn shown(&self) -> Vec<&str> {
            self.t.panes().iter().filter_map(|p| agent_of(self.t.sessions.get(p)?)).collect()
        }

        fn agent_in(&self, pane: Option<PaneId>) -> Option<&str> {
            agent_of(self.t.sessions.get(&pane?)?)
        }

        fn board(&mut self) -> &mut BoardView {
            self.t.board.as_mut().unwrap()
        }
    }

    #[test]
    fn everyone_gets_a_pane_and_the_leader_is_left() {
        let t = T::new(&[agent("ada"), agent("bob"), agent("eve")]);
        assert_eq!(t.shown(), ["ada", "bob", "eve"]);
        assert_eq!((t.t.focused_agent(), t.t.zoomed), (Some("ada"), None));
        let (f, p) = (t.t.root.frames(B), t.t.panes());
        assert!((f[&p[0]].w - 60.0).abs() < 0.01 && (f[&p[0]].h - 100.0).abs() < 0.01);
        assert!((f[&p[1]].h - 50.0).abs() < 0.01);
    }

    #[test]
    fn many_helpers_stand_in_two_even_columns() {
        let crew: Vec<Agent> = (0..6).map(|i| agent(&format!("a{i}"))).collect();
        let t = T::new(&crew);
        let f = t.t.root.frames(Rect { w: 120.0, h: 120.0, ..B });
        let helpers: Vec<Rect> = t.t.panes()[1..].iter().map(|p| f[p]).collect();
        #[allow(clippy::cast_possible_truncation, reason = "small")]
        let columns: BTreeSet<i64> = helpers.iter().map(|r| r.x.round() as i64).collect();
        assert_eq!(columns.len(), 2);
        assert!(helpers.iter().all(|r| r.h >= 39.0 && r.w >= 29.0), "{helpers:?}");
    }

    #[test]
    fn one_agent_fills_the_tab_and_everyone_comes_back() {
        let crew = [agent("ada"), agent("bob"), agent("eve")];
        let mut t = T::new(&crew);
        let root = t.t.root.clone();
        t.t.show_only(Some("bob"));
        t.sync(&crew);
        assert_eq!((t.agent_in(t.t.zoomed), t.t.focused_agent()), (Some("bob"), Some("bob")));
        assert_eq!(t.board().subject(), Place::Agent("bob".into()), "the page beside it is about bob");
        t.t.show_only(None);
        t.sync(&crew);
        assert_eq!((t.t.zoomed, &t.t.root), (None, &root), "nobody moved");
        assert_eq!(t.board().subject(), place());
    }

    #[test]
    fn a_project_of_one_is_about_the_project_until_the_agent_is_opened() {
        let mut t = T::new(&[agent("ada")]);
        assert_eq!(t.board().subject(), place());
        t.t.show_only(Some("ada"));
        t.sync(&[agent("ada")]);
        assert_eq!(t.t.zoomed, None, "there is nothing to zoom out of");
        assert_eq!(t.board().subject(), Place::Agent("ada".into()));
    }

    #[test]
    fn panes_follow_who_is_on_it_and_keep_their_terminals() {
        let mut t = T::new(&[agent("ada")]);
        let ada = t.t.panes()[0];
        t.sync(&[agent("ada"), agent("bob")]);
        assert_eq!(t.shown(), ["ada", "bob"]);
        assert_eq!(t.t.panes()[0], ada, "the same pane, so the same terminal");
        if let Node::Split { fraction, .. } = &mut t.t.root {
            *fraction = 0.3;
        }
        let moved = t.t.root.clone();
        let asking = Agent {
            needs_you: true,
            ..agent("ada")
        };
        t.sync(&[asking, agent("bob")]);
        assert_eq!(t.t.root, moved, "a divider somebody moved stays");
        t.t.show_only(Some("bob"));
        t.sync(&[agent("ada")]);
        assert_eq!(t.shown(), ["ada"]);
        assert_eq!(t.board().only, None, "bob is gone, so everybody is back");
        assert_eq!(t.t.panes()[0], ada);
    }

    #[test]
    fn a_closed_pane_stays_closed_until_the_project_is_opened_again() {
        let crew = [agent("ada"), agent("bob")];
        let mut t = T::new(&crew);
        t.board().closed.insert("bob".into());
        t.sync(&crew);
        t.sync(&crew);
        assert_eq!(t.shown(), ["ada"]);
        t.t.show_only(Some("bob"));
        t.sync(&crew);
        assert_eq!(t.t.focused_agent(), Some("bob"), "asking for bob by name brings bob back");
        t.board().closed.insert("ada".into());
        t.t.show_only(None);
        t.sync(&crew);
        assert_eq!(t.shown(), ["ada", "bob"]);
    }

    #[test]
    fn an_agent_without_a_terminal_is_watched_and_one_that_stopped_only_when_asked_for() {
        let ivy = Agent {
            has_terminal: false,
            ..agent("ivy")
        };
        assert_eq!(T::new(&[agent("ada"), ivy.clone()]).shown(), ["ada", "ivy"]);
        let gone = Agent { is_live: false, ..ivy };
        let crew = [agent("ada"), gone.clone()];
        let mut t = T::new(&crew);
        assert_eq!(t.shown(), ["ada"]);
        t.t.show_only(Some("ivy"));
        t.sync(&crew);
        assert_eq!(t.agent_in(t.t.zoomed), Some("ivy"));
        assert_eq!(T::new(&[gone]).shown(), ["ivy"]);
    }

    #[test]
    fn nobody_leaves_one_empty_pane() {
        let mut t = T::new(&[agent("ada"), agent("bob")]);
        t.sync(&[]);
        assert_eq!((t.t.panes().len(), t.shown().len()), (1, 0));
        let root = t.t.root.clone();
        t.sync(&[]);
        assert_eq!(t.t.root, root);
        t.sync(&[agent("eve")]);
        assert_eq!(t.shown(), ["eve"]);
    }

    #[test]
    fn a_split_stays_beside_its_agent() {
        let crew = [agent("ada"), agent("bob")];
        let mut t = T::new(&crew);
        let ada = t.t.panes()[0];
        let shell = t.shell(Direction::Right, "fs-1");
        t.sync(&crew);
        assert_eq!((t.t.panes().len(), t.t.focused, t.t.focused_parent()), (3, shell, Some("ada")));
        let f = t.t.root.frames(B);
        assert!((f[&shell].x - (f[&ada].x + f[&ada].w)).abs() < 0.01);
        let root = t.t.root.clone();
        t.sync_with(&crew, &[("fs-1", "ada")]);
        assert_eq!(t.t.root, root, "a look at the board moves nothing");
        let second = t.shell(Direction::Down, "fs-2");
        assert_eq!(t.board().terminals[&second], "ada", "split off from a terminal: the same agent's");
    }

    #[test]
    fn one_agent_is_shown_with_its_terminals_and_the_others_come_back() {
        let crew = [agent("ada"), agent("bob")];
        let mut t = T::new(&crew);
        t.t.show_only(Some("bob"));
        t.sync(&crew);
        let shell = t.shell(Direction::Down, "fs-1");
        t.sync(&crew);
        assert_eq!(t.shown(), ["bob"]);
        assert_eq!((t.t.panes().len(), t.t.zoomed, t.t.focused), (2, None, shell));
        t.t.show_only(None);
        t.sync(&crew);
        assert_eq!(t.shown(), ["ada", "bob"]);
        assert!(t.t.panes().contains(&shell));
        t.t.show_only(Some("ada"));
        t.sync(&crew);
        assert_eq!(t.agent_in(t.t.zoomed), Some("ada"), "ada has no terminals, so nobody moves");
        assert_eq!(t.t.focused_agent(), Some("ada"));
    }

    #[test]
    fn terminals_outlive_their_agent_and_come_back_with_it() {
        let mut t = T::new(&[agent("ada")]);
        let shell = t.shell(Direction::Right, "fs-1");
        t.sync(&[]);
        assert_eq!(t.t.panes(), [shell]);
        t.sync(&[agent("ada")]);
        assert_eq!((t.shown(), t.t.panes().len()), (vec!["ada"], 2));

        let mut again = T::new(&[agent("ada")]);
        again.sync_with(&[agent("ada")], &[("fs-1", "ada"), ("fs-2", "ada")]);
        assert_eq!((again.t.panes().len(), again.t.focused_agent()), (3, Some("ada")));
        again.t.drop_terminals(|s| s == "fs-1");
        assert_eq!(again.t.panes().len(), 2);
        assert!(!again.t.sessions.values().any(|s| s == "fs-1"));
    }

    #[test]
    fn a_closed_terminal_stays_closed_until_its_agent_is_opened_again() {
        let (crew, children) = ([agent("ada")], [("fs-1", "ada")]);
        let mut t = T::new(&crew);
        t.sync_with(&crew, &children);
        t.t.focused = *t.t.sessions.iter().find(|(_, s)| *s == "fs-1").unwrap().0;
        assert!(t.t.close_focused());
        t.sync_with(&crew, &children);
        assert_eq!((t.t.panes().len(), t.t.focused_agent()), (1, Some("ada")));
        t.t.show_only(Some("ada"));
        t.sync_with(&crew, &children);
        assert_eq!(t.t.panes().len(), 2);
    }

    #[test]
    fn a_plain_tab_is_left_alone_and_agents_are_told_from_sessions() {
        let mut t = Tab::new(1, Some("fs-1"));
        let before = t.clone();
        t.sync(&[agent("ada")], &[], || 9);
        t.show_only(Some("ada"));
        t.drop_terminals(|_| true);
        assert_eq!((t.clone(), t.focused_agent()), (before, None));
        assert_eq!((agent_of("agent:ada"), agent_of("agent:"), agent_of("fs-1")), (Some("ada"), None, None));
        assert_eq!(agent_session("ada"), "agent:ada");
    }
}
