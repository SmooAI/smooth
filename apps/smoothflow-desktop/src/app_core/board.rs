//! What the window does with projects and agents (the Mac's
//! `CenterViewController` and `BoardActions`): pages, a project's tab, the
//! terminals below an agent, Search, and what a person does on the board.
//!
//! An agent `th` runs has no session row: the engine streams its terminal
//! under the id `agent:<name>`, so a pane shows it like any session.

use std::collections::{HashMap, HashSet};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use smooth_flow_client::board::{Agent, Place};
use smooth_flow_client::board_tab::agent_of;
use smooth_flow_client::fleet;
use smooth_flow_client::keymap::Action;
use smooth_flow_client::palette::{self, Item, Target};
use smooth_flow_client::pane::{Direction, PaneId};
use smooth_flow_client::team::Team;
use smooth_flow_client::{Session, SessionState};

use super::{Connection, Core, Fetch, OpenIn};
use crate::board_store::{Answer, Ask, Following, StoryKey, Then, START};
use crate::frames::{self, NewSession};
use crate::pages::{self, AgentStories, OpenPearl, Page, PanelTab, Saved, SpotKind};

/// Sessions that ended longer ago than this are folded away.
const ENDED: i64 = 86_400;

/// What the center is about; the sidebar marks it and the panel follows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shown {
    Page(Page),
    Agent(String),
    Team(Place),
    Session,
}

/// Search, while it is open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Search {
    items: Vec<Item>,
    pub query: String,
    pub found: Vec<Item>,
    pub index: usize,
}

impl Search {
    #[must_use]
    pub fn new(items: Vec<Item>) -> Self {
        Self {
            found: items.clone(),
            items,
            ..Self::default()
        }
    }

    pub fn set_query(&mut self, query: &str) {
        if query != self.query {
            self.query = query.to_string();
            self.found = palette::filter(&self.items, query);
            self.index = 0;
        }
    }

    /// Up or down, around the ends.
    pub fn step(&mut self, by: isize) {
        let n = isize::try_from(self.found.len()).unwrap_or(0);
        if n > 0 {
            let at = isize::try_from(self.index).unwrap_or(0);
            self.index = usize::try_from((at + by).rem_euclid(n)).unwrap_or(0);
        }
    }

    #[must_use]
    pub fn chosen(&self) -> Option<&Item> {
        self.found.get(self.index)
    }
}

/// The sessions below the projects in the sidebar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fleet {
    /// A title and the sessions below it, the busiest lately first.
    pub groups: Vec<(String, Vec<String>)>,
    pub ended: Vec<String>,
}

/// Seconds since 1970.
#[must_use]
pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

/// `2026-12-25T20:15:00Z` in seconds since 1970. The engine writes UTC.
#[must_use]
pub fn unix_of(stamp: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| stamp.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (h, min, s) = (n(11..13)?, n(14..16)?, n(17..19)?);
    // Days since 1970 in the Gregorian calendar, with years that start in March.
    let y = if m <= 2 { y - 1 } else { y };
    let year_of_era = y.rem_euclid(400);
    let day_of_year = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = y.div_euclid(400) * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year - 719_468;
    Some(days * 86_400 + h * 3600 + min * 60 + s)
}

/// Whether the window does something for `action` yet; Search and the menus
/// leave out the rest.
#[must_use]
pub const fn is_built(action: Action) -> bool {
    !matches!(
        action,
        Action::SteerFocused | Action::SteerAll | Action::RenameTab | Action::Inbox | Action::ViewPr | Action::ViewActivity
    )
}

impl Core {
    // ── what is on screen ───────────────────────────────────────────────

    #[must_use]
    pub fn shown(&self) -> Shown {
        if let Some(p) = &self.page {
            return Shown::Page(p.clone());
        }
        match self.surfaces.tab().board.as_ref().map(|b| b.subject()) {
            None => Shown::Session,
            Some(Place::Agent(name)) => Shown::Agent(name),
            Some(place) => Shown::Team(place),
        }
    }

    /// The project or agent the center is about.
    #[must_use]
    pub fn subject(&self) -> Option<Place> {
        match self.shown() {
            Shown::Agent(name) => Some(Place::Agent(name)),
            Shown::Team(place) => Some(place),
            Shown::Page(_) | Shown::Session => None,
        }
    }

    /// The terminal below an agent that has the keyboard.
    #[must_use]
    pub fn shown_child(&self) -> Option<&str> {
        let t = self.surfaces.tab();
        if self.page.is_some() || t.board.is_none() {
            return None;
        }
        self.surfaces.focused_session().filter(|s| agent_of(s).is_none())
    }

    /// Whether the center shows a terminal that takes the keyboard.
    #[must_use]
    pub const fn is_on_page(&self) -> bool {
        self.page.is_some()
    }

    /// What the board should keep fresh.
    fn following(&self) -> Following {
        Following {
            stories: self
                .subject()
                .map(|p| self.store.keys_of(&p))
                .unwrap_or_default()
                .into_iter()
                .chain(self.pearl.as_ref().map(|o| StoryKey::new(&o.root, &o.pearl.id)))
                .collect(),
            graph: self.page == Some(Page::Pearls),
            folder: match &self.page {
                Some(Page::Folder(root)) => Some(root.clone()),
                _ => None,
            },
            talk: self.talks_with(),
        }
    }

    /// The agent whose conversation is on screen.
    #[must_use]
    pub fn talks_with(&self) -> Option<String> {
        if self.page.is_some() || !self.saved.panel_visible {
            return None;
        }
        match self.subject()? {
            Place::Agent(name) => self.is_chat(&name).then_some(name),
            Place::Project { .. } => None,
        }
    }

    fn is_chat(&self, agent: &str) -> bool {
        self.agent_tabs(agent).is_some_and(|(_, shown)| shown == PanelTab::Chat)
    }

    /// The tabs of an agent's panel, and the one that is open.
    #[must_use]
    pub fn agent_tabs(&self, name: &str) -> Option<(Vec<PanelTab>, PanelTab)> {
        let board = self.store.board.as_ref()?;
        let job = board.job_of(board.known(name)?);
        let keys = self.store.keys_of(&Place::Agent(name.into()));
        let story = |i: usize| keys.get(i).and_then(|k| self.store.stories.get(k));
        let stories = AgentStories {
            own: story(0),
            work: story(1),
            has_work: job.about().is_some(),
        };
        let leads = self.store.project(&board.home_of(name)).filter(|p| p.lead() == Some(name));
        let all = pages::agent_tabs(&job, leads.map(|p| &p.card), stories);
        Some(pages::choose(self.saved.panel_tab, all, stories.is_reading()))
    }

    // ── an agent's conversation ─────────────────────────────────────────

    pub fn read_earlier(&mut self, agent: &str) {
        let ask = self.store.read_earlier(agent);
        self.queue_all(ask);
    }

    /// What a step was about, unless that is known.
    pub fn read_step(&mut self, agent: &str, id: &str) {
        if self.store.talks.get(agent).is_none_or(|k| k.detail(id).is_none()) {
            let ask = self.store.read_step(agent, id);
            self.queue_all(ask);
        }
    }

    pub fn choose_option(&mut self, agent: &str, question: &str, place: usize) {
        let ask = self.store.choose(Instant::now(), agent, question, place);
        self.queue_all(ask);
    }

    pub fn stop_agent(&mut self, agent: &str) {
        let ask = self.store.stop(Instant::now(), agent);
        self.queue_all(ask);
    }

    /// Called about every second: reads what is due.
    pub fn tick(&mut self, now: Instant, is_visible: bool) {
        let following = self.following();
        let asks = self.store.due(now, is_visible, &following);
        self.queue_all(asks);
        // Rows move to "ended earlier" with time alone.
        if now.duration_since(self.listed_at).as_secs() >= 60 {
            self.relist();
        }
    }

    pub(super) fn queue_all(&mut self, asks: impl IntoIterator<Item = Ask>) {
        self.queue.extend(asks.into_iter().map(|a| Fetch::Board(Box::new(a))));
    }

    /// The reads and sends to run off the UI thread, since the last call.
    #[must_use]
    pub fn take_fetches(&mut self) -> Vec<Fetch> {
        std::mem::take(&mut self.queue)
    }

    /// Drafts that were sent, whose fields are empty now.
    #[must_use]
    pub fn take_cleared(&mut self) -> Vec<String> {
        std::mem::take(&mut self.cleared)
    }

    /// What to keep for the next run, when it changed.
    #[must_use]
    pub fn take_unsaved(&mut self) -> Option<Saved> {
        let is_split = self.diff.split;
        self.save(|s| s.diff_split = is_split);
        std::mem::take(&mut self.is_unsaved).then(|| self.saved.clone())
    }

    /// Change something that is kept for the next run.
    pub fn save(&mut self, change: impl FnOnce(&mut Saved)) {
        let was = self.saved.clone();
        change(&mut self.saved);
        self.is_unsaved |= was != self.saved;
    }

    // ── the board changes ───────────────────────────────────────────────

    /// An answer from the daemon about the board.
    pub(super) fn board_answered(&mut self, a: Answer) {
        let out = self.store.answered(a, Instant::now());
        if out.board {
            self.board_changed();
        }
        if let Some(why) = out.refused {
            self.form.problem = Some(why);
        }
        if let Some(draft) = out.cleared {
            if draft == START {
                self.form.clear();
            }
            if self.pearl.as_ref().is_some_and(|o| draft_start(&o.pearl.id) == draft) {
                self.pearl = None;
            }
            self.cleared.push(draft);
        }
        self.queue_all(out.asks);
        match out.open {
            Some(Place::Agent(name)) => self.open_agent(&name),
            Some(place) => self.open(&place, None),
            None => {}
        }
    }

    /// Who came, who left, who asks. Every project's tab keeps up, also the
    /// ones out of sight.
    fn board_changed(&mut self) {
        // One that was started again has another terminal.
        let runs: HashMap<String, Option<String>> = self
            .store
            .board
            .iter()
            .flat_map(|b| &b.agents)
            .map(|a| (a.name.clone(), a.session.clone()))
            .collect();
        let again: Vec<String> = self
            .agent_runs
            .iter()
            .filter(|(name, was)| runs.get(*name).is_some_and(|now| now != *was))
            .map(|(name, _)| smooth_flow_client::board_tab::agent_session(name))
            .filter(|id| self.attached.contains_key(id))
            .collect();
        for id in again {
            self.attached.remove(&id);
            self.out.send(frames::detach(&id));
        }
        self.agent_runs = runs;
        self.relist();
        self.sync_board_tabs();
        self.fill_form();
    }

    pub(super) fn sync_board_tabs(&mut self) {
        if self.store.board.is_none() {
            return;
        }
        for i in 0..self.surfaces.tabs.len() {
            self.sync_board_tab(i);
        }
    }

    fn sync_board_tab(&mut self, i: usize) {
        let Some(place) = self.surfaces.tabs.get(i).and_then(|t| t.board.as_ref()).map(|b| b.place.clone()) else {
            return;
        };
        if self.store.board.is_none() {
            return;
        }
        let title = self.title_of(&place);
        let crew = self.store.crew(&place);
        let names: HashSet<&str> = crew.iter().map(|a| a.name.as_str()).collect();
        let children: Vec<(String, String)> = self.children().into_iter().filter(|(_, a)| names.contains(a.as_str())).collect();
        let is_connected = self.connection == Connection::Connected;
        let sessions = &self.sessions;
        let t = &mut self.surfaces.tabs[i];
        if let (Some(b), Some(title)) = (&mut t.board, title) {
            // A project that is no longer on the board keeps its last name.
            b.title = title;
        }
        if is_connected {
            // A terminal that was closed out leaves no empty pane behind.
            t.drop_terminals(|id| !sessions.contains_key(id));
        }
        self.surfaces.sync_tab(i, &crew, &children);
    }

    fn title_of(&self, place: &Place) -> Option<String> {
        match place {
            Place::Agent(name) => Some(name.clone()),
            Place::Project { .. } => self.store.project(place).map(|p| p.title().to_string()),
        }
    }

    /// The running terminals that belong to agents, oldest first: session and
    /// agent.
    fn children(&self) -> Vec<(String, String)> {
        self.order
            .iter()
            .filter(|id| self.sessions.get(*id).is_some_and(Session::is_live))
            .filter_map(|id| Some((id.clone(), self.saved.children.get(id)?.clone())))
            .collect()
    }

    fn keep_child(&mut self, session: &str, agent: &str) {
        let known: HashSet<String> = self.sessions.keys().cloned().collect();
        self.save(|s| {
            // One that is gone for good needs no place any more.
            s.children.retain(|id, _| known.contains(id));
            s.children.insert(session.into(), agent.into());
        });
    }

    /// The agents' own sessions that have a row of their own in the fleet.
    fn own_sessions(&self) -> HashSet<String> {
        self.sessions
            .iter()
            .filter(|(_, s)| !matches!(s.state, SessionState::Done | SessionState::Dead))
            .filter_map(|(id, _)| self.facts.get(id)?.agent_session.clone())
            .collect()
    }

    /// Make the sidebar's lists again.
    pub(super) fn relist(&mut self) {
        let now = unix_now();
        self.listed_at = Instant::now();
        let own = self.own_sessions();
        let opened = match self.shown() {
            Shown::Team(place) => Some(place),
            _ => None,
        };
        self.store.relist(&own, opened.as_ref(), now);

        let mut below: HashMap<String, Vec<String>> = HashMap::new();
        for (session, agent) in self.children() {
            let has_row = self
                .store
                .board
                .as_ref()
                .and_then(|b| b.agent(&agent))
                .is_some_and(|a| a.session.as_ref().is_none_or(|s| !own.contains(s)));
            if has_row {
                below.entry(agent).or_default().push(session);
            }
        }
        let nested: HashSet<&String> = below.values().flatten().collect();
        let focused = self.surfaces.focused_session();
        let ended: Vec<String> = self
            .order
            .iter()
            .filter(|id| Some(id.as_str()) != focused && self.ended_long_ago(id, now))
            .cloned()
            .collect();
        let mut groups: Vec<(bool, String, String, Vec<String>)> = fleet::grouped(&self.ordered())
            .into_iter()
            .map(|g| {
                let all: Vec<String> = g.sessions.into_iter().filter(|id| !nested.contains(id) && !ended.contains(id)).collect();
                // To ten minutes: two busy projects would keep trading places.
                let recent = all
                    .iter()
                    .filter_map(|id| self.facts.get(id)?.updated_at.get(..15))
                    .max()
                    .unwrap_or_default()
                    .to_string();
                let is_shells = g.project == fleet::SHELLS;
                (is_shells, recent, if is_shells { "terminals".into() } else { g.project }, all)
            })
            .filter(|(.., all)| !all.is_empty())
            .collect();
        groups.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
        self.fleet = Fleet {
            groups: groups.into_iter().map(|(_, _, title, all)| (title, all)).collect(),
            ended,
        };
        self.below = below;
    }

    fn ended_long_ago(&self, id: &str, now: i64) -> bool {
        self.sessions
            .get(id)
            .is_some_and(|s| matches!(s.state, SessionState::Done | SessionState::Dead))
            && self.facts.get(id).and_then(|f| unix_of(&f.updated_at)).is_some_and(|at| now - at > ENDED)
    }

    // ── bringing things on screen ───────────────────────────────────────

    /// The panes a person sees changed: what goes with them follows.
    fn shown_changed(&mut self) {
        if self.page != Some(Page::Pearls) {
            // The next visit reads them again.
            self.pearl = None;
            self.store.graph = None;
            self.store.graph_problem = None;
        }
        self.sync_center();
        self.relist();
        let following = self.following();
        let asks = self.store.due(Instant::now(), true, &following);
        self.queue_all(asks);
    }

    pub fn show_page(&mut self, page: Page) {
        self.page = Some(page);
        self.fill_form();
        self.shown_changed();
    }

    /// The Start page, in a folder if one is given.
    pub fn show_new(&mut self, folder: Option<&str>) {
        if let Some(f) = folder {
            self.form.use_folder(f);
        }
        self.show_page(Page::New);
    }

    /// The first folder is the one worked in last.
    fn fill_form(&mut self) {
        if self.page == Some(Page::New) && self.form.spot() == SpotKind::Folder && self.form.dir().is_empty() {
            if let Some(f) = self.store.board.as_ref().and_then(|b| b.folders(&HashSet::new(), true).into_iter().next()) {
                self.form.set_dir(&f.root);
            }
        }
    }

    /// Back from a page to the tab below it, or to the overview if nothing is
    /// open there.
    pub fn leave_page(&mut self) {
        let tab = self.surfaces.tab();
        let is_empty = tab.board.is_none() && tab.sessions.is_empty();
        self.page = (is_empty && self.page != Some(Page::Home)).then_some(Page::Home);
        self.shown_changed();
    }

    pub fn select_tab(&mut self, i: usize) {
        self.page = None;
        self.surfaces.select(i);
        self.shown_changed();
    }

    /// The tab of `place`, with everybody on it or only one of them.
    pub fn open(&mut self, place: &Place, only: Option<&str>) {
        self.page = None;
        let title = self.title_of(place).unwrap_or_else(|| "Project".into());
        self.surfaces.open_place(place, &title, only);
        self.sync_board_tab(self.surfaces.active);
        self.shown_changed();
    }

    /// An agent, on its project's tab if it works on one.
    pub fn open_agent(&mut self, name: &str) {
        let own = Place::Agent(name.to_string());
        let home = self.store.board.as_ref().map_or_else(|| own.clone(), |b| b.home_of(name));
        let only = (home != own).then_some(name);
        self.open(&home, only);
    }

    pub fn open_place(&mut self, place: &Place) {
        match place {
            Place::Agent(name) => self.open_agent(name),
            Place::Project { .. } => self.open(place, None),
        }
    }

    /// The person picked this session, so it comes on screen, whatever is there.
    pub(super) fn reveal(&mut self, id: &str) {
        if self.reveal_child(id) {
            return;
        }
        self.page = None;
        if self.surfaces.tab().board.is_some() {
            let tabs = &self.surfaces.tabs;
            let there = tabs
                .iter()
                .position(|t| t.sessions.values().any(|s| s == id))
                .or_else(|| tabs.iter().rposition(|t| t.board.is_none()));
            match there {
                Some(i) => self.surfaces.select(i),
                None => {
                    self.surfaces.select(self.surfaces.tabs.len() - 1);
                    self.surfaces.new_tab(None);
                }
            }
        }
        // Already on screen in this tab: the focus goes there, rather than the
        // same session in two panes.
        let t = self.surfaces.tab();
        let pane = t.panes().into_iter().find(|p| t.sessions.get(p).is_some_and(|s| s == id));
        match pane {
            Some(p) => self.focus_in_tab(p),
            None => self.surfaces.show(id),
        }
        self.shown_changed();
    }

    fn focus_in_tab(&mut self, pane: PaneId) {
        let t = self.surfaces.tab_mut();
        if t.zoomed.is_some_and(|z| z != pane) {
            t.zoomed = None;
        }
        t.focused = pane;
    }

    /// A terminal that belongs to an agent comes on screen beside it. False
    /// when it belongs to none that is here.
    fn reveal_child(&mut self, id: &str) -> bool {
        let there = self
            .surfaces
            .tabs
            .iter()
            .position(|t| t.board.is_some() && t.sessions.values().any(|s| s == id));
        if let Some(i) = there {
            self.page = None;
            self.surfaces.select(i);
        } else {
            let parent = self.saved.children.get(id).cloned();
            let Some(parent) = parent.filter(|p| self.store.board.as_ref().is_some_and(|b| b.agent(p).is_some())) else {
                return false;
            };
            self.open_agent(&parent);
        }
        let find = |c: &Self| c.surfaces.tab().sessions.iter().find(|(_, s)| *s == id).map(|(p, _)| *p);
        let Some(pane) = find(self) else { return false };
        let t = self.surfaces.tab();
        if !t.panes().contains(&pane) || t.zoomed.is_some_and(|z| z != pane) {
            self.surfaces.tab_mut().show_only(None);
            self.sync_board_tab(self.surfaces.active);
        }
        self.focus_in_tab(pane);
        self.shown_changed();
        true
    }

    /// A click on a pane.
    pub fn focus_pane(&mut self, pane: PaneId) {
        let was = self.surfaces.focused_pane();
        self.surfaces.focus_pane(pane);
        if was != self.surfaces.focused_pane() {
            self.sync_center();
        }
    }

    // ── panes of a project's tab ────────────────────────────────────────

    /// The agent with its terminals, or everybody; on other panes, one pane or
    /// all of them.
    pub(super) fn toggle_zoom(&mut self) {
        let t = self.surfaces.tab();
        let place = t.board.as_ref().map(|b| (b.place.clone(), b.only.is_none()));
        match (place, t.focused_agent().map(str::to_string)) {
            (Some((place, is_all)), Some(name)) if self.store.crew(&place).len() > 1 => {
                let t = self.surfaces.tab_mut();
                if let Some(b) = &mut t.board {
                    b.only = is_all.then_some(name);
                }
                t.zoomed = None;
                self.sync_board_tab(self.surfaces.active);
                self.shown_changed();
            }
            _ => self.surfaces.toggle_zoom(),
        }
    }

    /// Close an agent's pane. The agent runs on, so there is nothing to ask.
    /// False when the focused pane shows something else.
    pub(super) fn close_agent_pane(&mut self) -> bool {
        let t = self.surfaces.tab();
        let Some(b) = &t.board else { return false };
        if b.terminals.contains_key(&t.focused) {
            return false;
        }
        let (is_only, has_crew) = (b.only.is_some(), self.store.crew(&b.place).len() > 1);
        let name = t.focused_agent().map(str::to_string).filter(|_| t.panes().len() > 1);
        if is_only && has_crew {
            self.toggle_zoom();
            return true;
        }
        match name {
            Some(name) => {
                if let Some(b) = &mut self.surfaces.tab_mut().board {
                    b.only = None;
                    b.closed.insert(name);
                }
                self.sync_board_tab(self.surfaces.active);
            }
            None => {
                self.surfaces.close_tab();
            }
        }
        self.shown_changed();
        true
    }

    /// A new terminal beside the focused pane, where that one is.
    pub(super) fn split(&mut self, direction: Direction) {
        let was = self.surfaces.focused_session().map(str::to_string);
        let source = self.shell_source();
        let is_board = self.surfaces.tab().board.is_some();
        let pane = if is_board {
            self.surfaces.split_terminal(direction)
        } else {
            self.surfaces.split(direction);
            let pane = self.surfaces.focused_pane();
            self.surfaces.tab_mut().sessions.remove(&pane);
            pane
        };
        if is_board || was.is_some() {
            self.ask_shell(source, OpenIn::Pane(pane));
        }
    }

    /// Where a new shell starts: where the focused session is now, else the
    /// folder of what is on screen.
    pub(super) fn shell_source(&self) -> NewSession {
        let session = self
            .surfaces
            .focused_session()
            .filter(|id| self.page.is_none() && self.sessions.get(*id).is_some_and(Session::is_live));
        NewSession {
            cwd_of: session.map(str::to_string),
            worktree: if session.is_some() { None } else { self.focused_worktree() },
            ..NewSession::default()
        }
    }

    pub(super) fn ask_shell(&mut self, source: NewSession, open: OpenIn) {
        if self.connection != Connection::Connected {
            self.notice = Some("Not connected to Smooth.".into());
            return;
        }
        let n = NewSession {
            kind: "shell".into(),
            ..source
        };
        self.out.send(frames::new_session(&n));
        self.pending_open.push_back(open);
    }

    /// A terminal in a folder.
    pub fn open_shell(&mut self, dir: &str) {
        let source = NewSession {
            worktree: Some(dir.to_string()),
            ..NewSession::default()
        };
        self.ask_shell(source, OpenIn::NewTab);
    }

    /// A shell asked for by a split arrived. False when its pane is gone.
    pub(super) fn place_in_pane(&mut self, pane: PaneId, id: &str) -> bool {
        let Some(t) = self.surfaces.tabs.iter_mut().find(|t| t.panes().contains(&pane)) else {
            return false;
        };
        t.sessions.insert(pane, id.to_string());
        let parent = t.board.as_ref().and_then(|b| b.terminals.get(&pane)).filter(|a| !a.is_empty()).cloned();
        if let Some(parent) = parent {
            self.keep_child(id, &parent);
        }
        self.relist();
        true
    }

    /// Whether the engine has a terminal to show for `agent:<name>`.
    pub(super) fn can_attach(&self, id: &str) -> bool {
        agent_of(id).map_or_else(
            || self.sessions.get(id).is_some_and(Session::is_live),
            |name| self.store.board.as_ref().and_then(|b| b.known(name)).is_some_and(can_be_shown),
        )
    }

    /// The folder of what is on screen, when it isn't a session's.
    pub(super) fn board_folder(&self) -> Option<String> {
        match &self.page {
            Some(Page::Folder(root)) => return Some(root.clone()),
            Some(_) => return None,
            None => {}
        }
        let b = self.store.board.as_ref()?;
        let t = self.surfaces.tab();
        if let Some(root) = t.focused_parent().and_then(|name| b.root_of(b.known(name)?)) {
            return Some(root);
        }
        match &t.board.as_ref()?.place {
            Place::Project { root, .. } => Some(root.clone()),
            Place::Agent(_) => None,
        }
    }

    /// What a pane without a terminal says on a project's tab.
    pub(super) fn board_hint(&self, pane: PaneId) -> Option<String> {
        let t = self.surfaces.tab();
        let session = t.sessions.get(&pane);
        if session.is_none() && t.board.as_ref().is_some_and(|b| b.terminals.contains_key(&pane)) {
            return Some("Starting a terminal…".into());
        }
        let Some(b) = &self.store.board else {
            return Some(self.store.problem.clone().unwrap_or_else(|| "Loading…".into()));
        };
        let Some(a) = session.and_then(|s| agent_of(s)).and_then(|name| b.known(name)) else {
            return Some("Nobody is on it right now. A message in the panel on the right starts an agent.".into());
        };
        if !can_be_shown(a) {
            return Some(format!("{} has closed. Resume it in the panel on the right.", a.name));
        }
        let has_screen = session.is_some_and(|s| self.terminals.contains_key(s));
        (!has_screen).then(|| "attaching…".into())
    }

    // ── Search ──────────────────────────────────────────────────────────

    pub(super) fn toggle_search(&mut self) {
        if self.search.take().is_some() {
            return;
        }
        let mut items = self.store.board.as_ref().map(palette::board).unwrap_or_default();
        let ids = self.sidebar_order();
        items.extend(palette::sessions(ids.iter().filter_map(|id| self.sessions.get(id)), &self.home));
        items.extend(palette::actions(&self.keymap, is_built));
        self.search = Some(Search::new(items));
    }

    /// Go to what Search found. Returns the reads an action started.
    pub fn choose(&mut self, target: &Target) -> Vec<Fetch> {
        self.search = None;
        match target {
            Target::Action(a) => return self.act(*a),
            Target::Session(id) => self.show_session(id),
            Target::Place(p) => self.open_place(p),
        }
        Vec::new()
    }

    // ── what a person does ──────────────────────────────────────────────

    /// Answer the agent `name`, which asks something.
    pub fn answer(&mut self, name: &str, said: &str) {
        let Some(job) = self.store.lists.asks.iter().find(|j| j.who.name == name).cloned() else {
            return;
        };
        let ask = self.store.answer(Instant::now(), &job, said);
        self.queue_all(ask);
    }

    /// Say something on the page of `place`: to `to`, or, with nobody there, to
    /// the agent that starts on it (`on` a harness, or as its team says).
    pub fn say(&mut self, place: &Place, to: Option<&str>, on: Option<&str>, said: &str) {
        let now = Instant::now();
        if let (Some(to), Place::Agent(name)) = (to, place) {
            // In its conversation it is typed into its terminal.
            if self.is_chat(name) {
                let ask = self.store.talk(now, to, said);
                self.queue_all(ask);
                return;
            }
        }
        let (root, about) = match place {
            Place::Project { root, id } => (Some(root.clone()), Some(id.clone())),
            Place::Agent(name) => self
                .store
                .board
                .as_ref()
                .and_then(|b| Some(b.job_of(b.known(name)?)))
                .map_or((None, None), |j| (self.store.root_of(&j), j.about().map(|c| c.id.clone()))),
        };
        let Some(root) = root else { return };
        let then = Then {
            draft: draft_to(place),
            reread: self.store.keys_of(place),
            ..Then::default()
        };
        let ask = match (to, place) {
            (Some(to), _) => self.store.send(now, &root, to, said, about.as_deref(), then),
            (None, Place::Project { id, .. }) => self.store.start(now, &root, id, said, on, then),
            (None, Place::Agent(_)) => None,
        };
        self.queue_all(ask);
    }

    /// Put an agent on a task of a project.
    pub fn start_task(&mut self, project: &Place, task: &str, on: Option<&str>, said: &str) {
        let Place::Project { root, .. } = project else { return };
        let then = Then {
            draft: draft_start(task),
            reread: self.store.keys_of(project),
            ..Then::default()
        };
        let ask = self.store.start(Instant::now(), root, task, said, on, then);
        self.queue_all(ask);
    }

    /// Show a pearl of the Pearls page: where it is on screen already, or on a
    /// sheet.
    pub fn open_pearl(&mut self, id: &str) {
        if let Some(place) = self.store.place_of_pearl(id) {
            self.open_place(&place);
            return;
        }
        let Some(graph) = &self.store.graph else { return };
        let Some(pearl) = graph.pearls.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        let root = graph.root(&pearl.project).unwrap_or_default().to_string();
        self.store.story_problem = None;
        self.pearl = Some(OpenPearl { pearl, root });
        self.shown_changed();
    }

    /// Put an agent on the pearl whose sheet is open.
    pub fn start_pearl(&mut self, on: Option<&str>, said: &str) {
        let Some(o) = &self.pearl else { return };
        let then = Then {
            draft: draft_start(&o.pearl.id),
            reread: vec![StoryKey::new(&o.root, &o.pearl.id)],
            ..Then::default()
        };
        let ask = self.store.start(Instant::now(), &o.root, &o.pearl.id, said, on, then);
        self.queue_all(ask);
    }

    pub fn resume(&mut self, name: &str) {
        let ask = self.store.resume(Instant::now(), name);
        self.queue_all(ask);
    }

    pub fn rename_project(&mut self, place: &Place, name: &str) {
        let ask = self.store.rename(Instant::now(), place, name);
        self.queue_all(ask);
    }

    /// Give a session a name; an empty one goes back to the automatic one.
    pub fn rename_session(&self, id: &str, name: &str) {
        self.out.send(frames::rename(id, name));
    }

    /// Start what the form says, unless something is missing or it runs.
    pub fn begin(&mut self) {
        let start = self.form.start();
        if !start.is_ready() {
            return;
        }
        self.form.problem = None;
        if let Some(ask) = self.store.begin(Instant::now(), &start) {
            self.queue_all([ask]);
        } else if !self.store.busy.contains(START) {
            // Said beside the button, not over the page.
            self.form.problem = self.store.notice.take().map(|n| n.text);
        }
    }

    pub fn set_team(&mut self, place: &Place, team: &Team) {
        let Place::Project { root, id } = place else { return };
        let ask = self.store.set_team(Instant::now(), root, id, team);
        self.queue_all(ask);
    }

    pub fn keep_template(&mut self, root: &str, name: &str, team: &Team) {
        let ask = self.store.keep_template(Instant::now(), root, name, team);
        self.queue_all(ask);
    }

    /// Ask which models and templates there are, for a repo or for the one
    /// worked in last.
    pub fn read_teams(&mut self, root: Option<&str>) {
        let ask = self.store.read_teams(root);
        self.queue_all(ask);
    }

    pub fn read_file(&mut self, root: &str, path: &str) {
        let ask = self.store.read_file(root, path);
        self.queue_all(ask);
    }
}

/// An agent that runs, or whose last screen is still there.
#[must_use]
pub const fn can_be_shown(a: &Agent) -> bool {
    a.is_live || a.has_terminal
}

/// The draft of a message on the page of `place`.
#[must_use]
pub fn draft_to(place: &Place) -> String {
    match place {
        Place::Project { id, .. } => format!("to:{id}"),
        Place::Agent(name) => format!("to:{name}"),
    }
}

/// The draft of what an agent put on a task is told.
#[must_use]
pub fn draft_start(task: &str) -> String {
    format!("start:{task}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board_store::{Question, Said};
    use crate::discovery::Endpoint;
    use crate::keys;
    use crate::layout::CellMetrics;
    use crate::net::{Event, Outbox};
    use serde_json::Value;
    use smooth_flow_client::board::Board;
    use smooth_flow_client::keymap::{Keymap, Platform};
    use smooth_flow_client::pane::Rect;
    use smooth_flow_client::story::{Line, Story};

    type Sent = tokio::sync::mpsc::UnboundedReceiver<String>;

    const METRICS: CellMetrics = CellMetrics { width: 8.0, height: 16.0 };
    const AREA: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1000.0,
        h: 600.0,
    };

    fn agent(name: &str, harness: &str, more: &Value) -> Value {
        let mut a = serde_json::json!({
            "name": name, "harness": harness, "is_live": true, "is_working": false, "needs_you": false,
            "has_terminal": true, "root": "/r/shop", "session": format!("s-{name}"), "active_at": 900,
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            a[k] = v.clone();
        }
        a
    }

    /// Rust leads a project with Kim on a task, Solo works alone, Old closed.
    fn board() -> Value {
        let rust = agent("Rust", "claude", &serde_json::json!({ "is_working": true }));
        let kim = agent(
            "Kim",
            "codex",
            &serde_json::json!({ "needs_you": true, "question": "Which bank?", "started_by": "Rust" }),
        );
        serde_json::json!({
            "repos": [{ "root": "/r/shop", "project": "shop", "active_at": 900, "cards": [
                { "id": "th-1", "kind": "project", "lane": "doing", "title": "SMOODEV-9: Checkout", "who": rust, "helpers": ["Kim"], "done": 1, "total": 3, "active_at": 900 },
                { "id": "th-2", "kind": "task", "lane": "doing", "title": "Pay", "project": "th-1", "who": kim, "active_at": 900 },
            ]}],
            "agents": [rust, kim, agent("Solo", "claude", &Value::Null)],
            "closed": [agent("Old", "claude", &serde_json::json!({ "is_live": false, "has_terminal": false, "active_at": 100 }))],
            "harnesses": ["claude", "codex"],
            "usual": "claude",
        })
    }

    fn project() -> Place {
        Place::Project {
            root: "/r/shop".into(),
            id: "th-1".into(),
        }
    }

    fn sent(rx: &mut Sent) -> Vec<Value> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|t| serde_json::from_str(&t).ok())
            .collect()
    }

    fn frame(text: &str) -> Event {
        Event::Frame(frames::parse(text).expect("frame"))
    }

    fn row(id: &str, state: &str) -> Event {
        frame(&format!(
            r#"{{"type":"flow.session","session":{{"id":"{id}","kind":"shell","state":"{state}"}}}}"#
        ))
    }

    /// Answer the read of the board that is on its way with `json`.
    fn answer_board(c: &mut Core, json: &Value) {
        let Some(Fetch::Board(ask)) = c
            .take_fetches()
            .into_iter()
            .find(|f| matches!(f, Fetch::Board(a) if a.question == Question::Board))
        else {
            panic!("the board is read");
        };
        let read = Board::decode(json.to_string().as_bytes()).expect("board");
        c.board_answered(ask.answered_with(Ok(Said::Board(Box::new(read)))));
    }

    /// Connected, with `sessions` and [`board`] read.
    fn core(sessions: &str) -> (Core, Sent) {
        let (out, mut rx) = Outbox::channel();
        let mut c = Core::new(out, Keymap::defaults(Platform::Other), "/home/me".into());
        c.apply(Event::Connected(Endpoint {
            addr: "127.0.0.1:1".into(),
            token: None,
        }));
        c.apply(frame(&format!(
            r#"{{"type":"flow.hello","daemon":{{"machine_label":"m"}},"sessions":[{sessions}],"harnesses":[]}}"#
        )));
        assert_eq!(c.shown(), Shown::Page(Page::Home), "what needs somebody comes first");
        crate::app_core::tests::open_first(&mut c);
        c.tick(Instant::now(), true);
        answer_board(&mut c, &board());
        sent(&mut rx);
        (c, rx)
    }

    fn asked(c: &mut Core) -> Vec<String> {
        c.take_fetches()
            .into_iter()
            .filter_map(|f| match f {
                Fetch::Board(a) => Some(a.question.path()),
                Fetch::Sheet { .. } | Fetch::Harnesses { .. } => None,
            })
            .collect()
    }

    fn shown_sessions(c: &Core) -> Vec<String> {
        let t = c.surfaces.tab();
        t.panes().iter().filter_map(|p| t.sessions.get(p).cloned()).collect()
    }

    #[test]
    fn a_pearl_opens_where_it_is_or_on_a_sheet_and_somebody_can_start_on_it() {
        let (mut c, _rx) = core("");
        asked(&mut c);
        c.act(Action::Pearls);
        assert_eq!(asked(&mut c), ["/api/board/graph"]);
        let pearl = |id: &str| serde_json::json!({ "id": id, "project": "shop", "title": id, "status": "open", "priority": 2, "kind": "task", "created": "", "updated": "" });
        let graph = serde_json::json!({ "projects": [{ "name": "shop", "path": "/r/shop" }], "pearls": [pearl("th-2"), pearl("th-9")] });
        c.store.graph = serde_json::from_value(graph.clone()).expect("graph");

        c.open_pearl("th-9");
        assert_eq!(c.shown(), Shown::Page(Page::Pearls));
        let open = c.pearl.clone().expect("the sheet");
        assert_eq!((open.root.as_str(), open.note().as_str()), ("/r/shop", "shop · th-9 · open"));
        assert_eq!(asked(&mut c), ["/api/board/card?root=%2Fr%2Fshop&id=th-9"]);
        c.start_pearl(None, "go");
        let Some(Fetch::Board(ask)) = c.take_fetches().pop() else {
            panic!("somebody starts");
        };
        assert_eq!(ask.question.path(), "/api/board/start");
        c.board_answered(ask.answered_with(Ok(Said::Done(crate::board_store::Done::default()))));
        assert_eq!(c.pearl, None, "done");
        assert_eq!(c.take_cleared(), ["start:th-9"]);

        c.open_pearl("th-9");
        c.key(keys::Key {
            key: "escape",
            ..keys::Key::default()
        });
        assert_eq!((c.pearl.is_none(), c.shown()), (true, Shown::Page(Page::Pearls)));

        c.leave_page();
        assert_eq!(c.shown(), Shown::Page(Page::Home), "an empty tab is nothing to come back to");
        c.show_page(Page::Pearls);
        c.store.graph = serde_json::from_value(graph).expect("graph");

        // Kim works on this one, for Rust's project.
        c.open_pearl("th-2");
        assert_eq!(c.shown(), Shown::Team(project()));
        assert!(c.store.graph.is_none(), "the next visit reads them again");
    }

    #[test]
    fn with_nothing_running_the_overview_comes_first_and_takes_no_keys() {
        let (mut c, mut rx) = core("");
        assert_eq!(c.shown(), Shown::Page(Page::Home));
        assert!(c.layout(AREA, METRICS).is_empty());
        c.key(keys::Key {
            key: "a",
            key_char: Some("a"),
            ..keys::Key::default()
        });
        c.act(Action::SplitRight);
        c.act(Action::Kill);
        assert!(sent(&mut rx).is_empty(), "nothing out of sight is acted on");
        assert_eq!(c.surfaces.tab().panes().len(), 1);
        c.act(Action::ClosePane);
        assert_eq!(c.shown(), Shown::Session, "closing a page shows the tab again");
        c.act(Action::Overview);
        assert_eq!(c.shown(), Shown::Page(Page::Home));
    }

    #[test]
    fn a_project_opens_with_everybody_and_their_terminals_attach_by_name() {
        let (mut c, mut rx) = core("");
        asked(&mut c);
        c.open_place(&project());
        assert_eq!(c.shown(), Shown::Team(project()));
        assert_eq!(c.surfaces.tab().board.as_ref().map(|b| b.title.as_str()), Some("Checkout"));
        assert_eq!(shown_sessions(&c), ["agent:Rust", "agent:Kim"]);
        assert_eq!(asked(&mut c), ["/api/board/card?root=%2Fr%2Fshop&id=th-1"], "its story is read at once");
        c.layout(AREA, METRICS);
        let v = sent(&mut rx);
        let ids: Vec<&str> = v.iter().filter(|f| f["type"] == "flow.attach").filter_map(|f| f["id"].as_str()).collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&"agent:Rust") && ids.contains(&"agent:Kim"));

        // Typing goes to the agent that has the keyboard.
        c.key(keys::Key {
            key: "a",
            key_char: Some("a"),
            ..keys::Key::default()
        });
        let v = sent(&mut rx);
        assert_eq!((v[0]["type"].as_str(), v[0]["id"].as_str()), (Some("flow.input"), Some("agent:Rust")));
        assert_eq!(c.gate(), smooth_flow_client::gate::Gate::NOTHING, "no tabs of a session on a project");
    }

    #[test]
    fn an_agent_of_a_project_has_the_tab_alone_until_it_is_zoomed_out() {
        let (mut c, _rx) = core("");
        c.open_agent("Kim");
        assert_eq!(c.shown(), Shown::Agent("Kim".into()));
        assert_eq!(c.layout(AREA, METRICS).len(), 1);
        c.act(Action::ZoomPane);
        assert_eq!(c.shown(), Shown::Team(project()));
        assert_eq!(c.layout(AREA, METRICS).len(), 2);
        c.act(Action::ZoomPane);
        assert_eq!(c.shown(), Shown::Agent("Kim".into()));
        c.act(Action::ClosePane);
        assert_eq!(c.shown(), Shown::Team(project()), "closing shows everybody first");
        c.act(Action::ClosePane);
        assert_eq!(shown_sessions(&c), ["agent:Rust"], "then the pane goes, with no question: the agent runs on");
        assert!(c.dialog.is_none());
        c.act(Action::ClosePane);
        assert!(c.surfaces.tab().board.is_none(), "and then the tab");
        c.open_agent("Solo");
        assert_eq!(c.surfaces.tab().board.as_ref().map(|b| b.place.clone()), Some(Place::Agent("Solo".into())));
    }

    #[test]
    fn diffs_side_by_side_are_kept_for_the_next_run() {
        let (mut c, _rx) = core("");
        let _ = c.take_unsaved();
        c.diff.toggle_split();
        assert!(c.take_unsaved().is_some_and(|s| s.diff_split));
        assert!(c.take_unsaved().is_none(), "once");
    }

    #[test]
    fn a_split_is_a_new_terminal_that_belongs_to_the_agent() {
        let (mut c, mut rx) = core("");
        c.open_agent("Rust");
        c.act(Action::SplitDown);
        let v = sent(&mut rx);
        assert_eq!((v[0]["type"].as_str(), v[0]["worktree"].as_str()), (Some("flow.new"), Some("/r/shop")));
        let pane = c.surfaces.focused_pane();
        assert_eq!(c.pane_hint(pane).as_deref(), Some("Starting a terminal…"));
        c.apply(row("fs-7", "idle"));
        assert_eq!(c.surfaces.session_of(pane), Some("fs-7"));
        assert_eq!(c.shown_child(), Some("fs-7"));
        assert_eq!(c.saved.children.get("fs-7").map(String::as_str), Some("Rust"));
        assert!(c.take_unsaved().is_some() && c.take_unsaved().is_none(), "kept for the next run, once");
        assert_eq!(c.below.get("Rust"), Some(&vec!["fs-7".to_string()]), "nested below its agent");
        assert!(c.fleet.groups.is_empty(), "and not in the list again");

        // Another tab, then its row in the sidebar is picked.
        c.act(Action::Overview);
        c.show_session("fs-7");
        assert_eq!(c.shown(), Shown::Agent("Rust".into()));
        assert_eq!(c.shown_child(), Some("fs-7"));

        // It ends for good: its pane goes with it.
        c.apply(frame(r#"{"type":"flow.session.removed","id":"fs-7"}"#));
        assert_eq!(shown_sessions(&c), ["agent:Rust", "agent:Kim"]);
        assert!(!c.surfaces.tab().board.as_ref().expect("board").terminals.contains_key(&pane));
    }

    #[test]
    fn a_split_beside_a_session_starts_where_that_one_is() {
        let (mut c, mut rx) = core(r#"{"id":"fs-1","kind":"shell","state":"idle","worktree":"/w"}"#);
        assert_eq!(c.shown(), Shown::Session);
        c.act(Action::SplitRight);
        let v = sent(&mut rx);
        assert_eq!((v[0]["type"].as_str(), v[0]["cwd_of"].as_str()), (Some("flow.new"), Some("fs-1")));
        assert!(v[0].get("worktree").is_none());
        let pane = c.surfaces.focused_pane();
        assert_eq!(c.pane_hint(pane).as_deref(), Some("Starting a terminal…"));
        c.apply(row("fs-2", "idle"));
        assert_eq!(shown_sessions(&c), ["fs-1", "fs-2"]);
        assert!(c.saved.children.is_empty(), "it belongs to nobody");

        // One picked that is on screen gets the focus, and is not shown twice.
        c.show_session("fs-1");
        assert_eq!(shown_sessions(&c), ["fs-1", "fs-2"]);
        assert_eq!(c.surfaces.focused_session(), Some("fs-1"));
    }

    #[test]
    fn a_session_never_takes_a_pane_of_a_project() {
        let (mut c, _rx) = core(r#"{"id":"fs-1","kind":"shell","state":"idle"}"#);
        c.open_place(&project());
        c.show_session("fs-1");
        assert_eq!(c.shown(), Shown::Session);
        assert_eq!((c.surfaces.tabs.len(), c.surfaces.active), (2, 0), "back on the tab that has it");
        c.surfaces.select(1);
        c.act(Action::NewShell);
        c.apply(row("fs-2", "idle"));
        assert_eq!(c.surfaces.tabs.len(), 3);
        assert_eq!(c.surfaces.focused_session(), Some("fs-2"));
    }

    #[test]
    fn an_agent_that_starts_again_is_attached_again() {
        let (mut c, mut rx) = core("");
        c.open_agent("Solo");
        c.layout(AREA, METRICS);
        sent(&mut rx);
        c.tick(Instant::now() + std::time::Duration::from_secs(5), true);
        let mut next = board();
        next["agents"][2]["session"] = "s-new".into();
        answer_board(&mut c, &next);
        c.layout(AREA, METRICS);
        let types: Vec<String> = sent(&mut rx).iter().filter_map(|f| f["type"].as_str().map(str::to_string)).collect();
        assert_eq!(types, ["flow.detach", "flow.attach"]);

        // Closed: no terminal to ask for, and the pane says how to go on.
        c.tick(Instant::now() + std::time::Duration::from_secs(10), true);
        let mut closed = board();
        closed["agents"].as_array_mut().expect("agents").pop();
        closed["closed"][0]["name"] = "Solo".into();
        answer_board(&mut c, &closed);
        let pane = c.surfaces.focused_pane();
        assert_eq!(c.pane_hint(pane).as_deref(), Some("Solo has closed. Resume it in the panel on the right."));
        c.layout(AREA, METRICS);
        assert_eq!(sent(&mut rx)[0]["type"], "flow.detach");
        c.resume("Solo");
        assert!(c.store.busy.contains("resume:Solo"));
        assert_eq!(asked(&mut c), ["/api/board/resume"]);
    }

    #[test]
    fn a_session_that_is_an_agents_own_is_listed_once() {
        let own = r#"{"id":"fs-1","kind":"claude","state":"working","project":"/r/shop","agent_session_id":"s-Solo","updated_at":"2026-12-29T10:00:00Z"}"#;
        let (c, _rx) = core(own);
        let names: Vec<String> = c.store.lists.work.iter().map(|w| w.id()).collect();
        assert!(!names.contains(&"agent Solo".to_string()), "{names:?}");
        assert_eq!(c.fleet.groups, [("shop".to_string(), vec!["fs-1".to_string()])]);
    }

    #[test]
    fn the_busiest_project_comes_first_and_old_ends_are_folded_away() {
        let s = |id: &str, project: &str, state: &str, at: &str| {
            format!(r#"{{"id":"{id}","kind":"claude","state":"{state}","project":"/w/{project}","updated_at":"{at}"}}"#)
        };
        let all = [
            s("a", "old", "idle", "2026-12-20T10:00:00Z"),
            s("b", "new", "idle", "2026-12-28T10:00:00Z"),
            s("gone", "new", "done", "2020-01-01T10:00:00Z"),
            r#"{"id":"sh","kind":"shell","state":"idle","updated_at":"2026-12-29T10:00:00Z"}"#.to_string(),
        ];
        let (c, _rx) = core(&all.join(","));
        let titles: Vec<&str> = c.fleet.groups.iter().map(|g| g.0.as_str()).collect();
        assert_eq!(titles, ["new", "old", "terminals"]);
        assert_eq!(c.fleet.ended, ["gone"]);
        assert_eq!(c.surfaces.focused_session(), Some("b"), "the first one as listed");
    }

    #[test]
    fn what_is_said_goes_to_who_is_there_or_starts_somebody() {
        let (mut c, _rx) = core("");
        asked(&mut c);
        let bodies = |c: &mut Core| -> Vec<(String, Value)> {
            c.take_fetches()
                .into_iter()
                .filter_map(|f| match f {
                    Fetch::Board(a) => match &a.question {
                        Question::Act { body, .. } => Some((a.question.path(), body.clone())),
                        _ => None,
                    },
                    Fetch::Sheet { .. } | Fetch::Harnesses { .. } => None,
                })
                .collect()
        };
        c.say(&project(), Some("Rust"), None, " go on ");
        c.say(&project(), Some("Rust"), None, "twice");
        let all = bodies(&mut c);
        assert_eq!(all.len(), 1, "one at a time");
        assert_eq!(all[0].0, "/api/board/send");
        assert_eq!(
            (all[0].1["to"].as_str(), all[0].1["body"].as_str(), all[0].1["about"].as_str()),
            (Some("Rust"), Some("go on"), Some("th-1"))
        );
        c.store.busy.clear();
        c.say(&project(), None, Some("codex"), "take over");
        let all = bodies(&mut c);
        assert_eq!(
            (all[0].0.as_str(), all[0].1["on"].as_str(), all[0].1["id"].as_str()),
            ("/api/board/start", Some("codex"), Some("th-1"))
        );
        c.start_task(&project(), "th-2", None, "go");
        assert_eq!(bodies(&mut c)[0].1["id"], "th-2");
        c.answer("Kim", "The blue one");
        let all = bodies(&mut c);
        assert_eq!((all[0].1["to"].as_str(), all[0].1["about"].as_str()), (Some("Kim"), Some("th-2")));
        c.answer("Rust", "asks nothing");
        c.say(&Place::Agent("Kim".into()), Some("Kim"), None, "  ");
        assert!(bodies(&mut c).is_empty());
    }

    #[test]
    fn an_agents_conversation_goes_to_its_terminal_and_is_read_while_it_shows() {
        let (mut c, _rx) = core("");
        let talks = |c: &mut Core| asked(c).into_iter().any(|p| p.starts_with("/api/board/talk"));
        c.open(&project(), None);
        assert!(!talks(&mut c), "a project has no conversation");
        c.open_agent("Solo");
        assert_eq!(c.agent_tabs("Solo").expect("tabs").1, PanelTab::Chat);
        assert_eq!(c.talks_with().as_deref(), Some("Solo"));
        c.tick(Instant::now(), true);
        assert!(talks(&mut c));
        let solo = Place::Agent("Solo".into());
        c.say(&solo, Some("Solo"), None, "go on");
        assert_eq!(asked(&mut c), ["/api/board/say"]);
        c.stop_agent("Solo");
        assert_eq!(asked(&mut c), ["/api/board/stop"]);
        c.read_step("Solo", "1.0");
        assert_eq!(asked(&mut c), ["/api/board/talk?agent=Solo&step=1.0"]);
        c.save(|s| s.panel_visible = false);
        assert_eq!(c.talks_with(), None, "nobody sees it");
        c.save(|s| (s.panel_visible, s.panel_tab) = (true, PanelTab::Messages));
        let line = Line {
            id: "1".into(),
            at: String::new(),
            text: "hi".into(),
            said: None,
        };
        let story = Story {
            lines: vec![line],
            ..Story::default()
        };
        let key = c.store.keys_of(&solo)[0].clone();
        c.store.stories.insert(key, story);
        c.store.busy.clear();
        assert_eq!(c.talks_with(), None, "only its messages");
        c.say(&solo, Some("Solo"), None, "by message");
        assert_eq!(asked(&mut c), ["/api/board/send"]);
    }

    #[test]
    fn something_new_starts_in_the_folder_worked_in_last_and_says_why_not() {
        let (mut c, _rx) = core("");
        c.act(Action::NewProject);
        assert_eq!(c.form.dir(), "/r/shop");
        asked(&mut c);
        c.begin();
        assert!(asked(&mut c).is_empty(), "nothing to do yet");
        c.form.said = "Build it".into();
        c.begin();
        let Some(Fetch::Board(ask)) = c.take_fetches().pop() else { panic!("begin") };
        assert_eq!(ask.question.path(), "/api/board/begin");
        c.board_answered(ask.clone().answered_with(Err(crate::board_store::Failure::Refused("No such folder".into()))));
        assert_eq!(c.form.problem.as_deref(), Some("No such folder"));
        assert_eq!(c.form.said, "Build it", "nothing typed is lost");
        c.begin();
        assert_eq!(c.form.problem, None);
        let Some(Fetch::Board(ask)) = c.take_fetches().pop() else { panic!("begin") };
        let done = crate::board_store::Done {
            agent: Some("Solo".into()),
            ..crate::board_store::Done::default()
        };
        c.board_answered(ask.answered_with(Ok(Said::Done(done))));
        assert_eq!(c.shown(), Shown::Agent("Solo".into()));
        assert_eq!(c.form.said, "");
        assert_eq!(c.take_cleared(), [START]);
    }

    #[test]
    fn search_finds_and_opens() {
        let (mut c, _rx) = core(r#"{"id":"fs-1","kind":"shell","state":"idle","title":"build logs"}"#);
        c.act(Action::CommandPalette);
        let s = c.search.as_mut().expect("open");
        assert!(s.found.iter().any(|i| i.title == "Split Right"));
        assert!(!s.found.iter().any(|i| i.title == "Inbox"), "nothing that isn't built");
        s.step(-1);
        assert_eq!(s.index, s.found.len() - 1, "around the end");
        s.set_query("checkout");
        assert_eq!(s.index, 0);
        let target = s.chosen().expect("found").target.clone();
        c.choose(&target);
        assert_eq!(c.shown(), Shown::Team(project()));
        c.choose(&Target::Session("fs-1".into()));
        assert_eq!(c.shown(), Shown::Session);
        c.choose(&Target::Action(Action::Overview));
        assert_eq!(c.shown(), Shown::Page(Page::Home));
        c.act(Action::CommandPalette);
        c.act(Action::CommandPalette);
        assert!(c.search.is_none(), "the same chord closes it");
        let mut none = Search::new(Vec::new());
        none.step(1);
        assert!(none.chosen().is_none());
    }

    #[test]
    fn a_folders_page_reads_the_folder_and_its_shell_starts_there() {
        let (mut c, mut rx) = core("");
        asked(&mut c);
        c.show_page(Page::Folder("/r/shop".into()));
        assert_eq!(asked(&mut c), ["/api/board/folder?root=%2Fr%2Fshop"]);
        c.act(Action::NewShell);
        assert_eq!(sent(&mut rx)[0]["worktree"], "/r/shop");
        c.show_new(Some("/r/other"));
        assert_eq!(c.form.dir(), "/r/other");
        c.open_shell("/r/x");
        assert_eq!(sent(&mut rx)[0]["worktree"], "/r/x");
    }

    #[test]
    fn a_stamp_is_read_as_seconds() {
        assert_eq!(unix_of("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(unix_of("2000-02-29T12:00:01.123456Z"), Some(951_825_601));
        assert_eq!(unix_of("2026-12-29T00:00:00+00:00"), Some(1_798_502_400));
        assert_eq!(unix_of("soon"), None);
        assert!(unix_now() > 1_700_000_000);
    }

    #[test]
    fn a_name_is_given_and_taken_back() {
        let (c, mut rx) = core(r#"{"id":"fs-1","kind":"shell","state":"idle"}"#);
        c.rename_session("fs-1", " Logs ");
        c.rename_session("fs-1", "  ");
        let v = sent(&mut rx);
        assert_eq!((v[0]["type"].as_str(), v[0]["title"].as_str()), (Some("flow.rename"), Some("Logs")));
        assert!(v[1].get("title").is_none());
    }
}
