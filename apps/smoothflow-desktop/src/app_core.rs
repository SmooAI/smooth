//! The window's state and what it does, toolkit-free: engine events in,
//! keymap actions, keystrokes, attach/resize bookkeeping, and the New Session
//! / close / approval flows. Every rule comes from `smooth-flow-client` or
//! this crate's pure modules (`layout`, `sheet`, `field`, `frames`).
//!
//! The GPUI `Workspace` wraps a [`Core`] and only adds focus, font metrics,
//! repaints and the threads HTTP runs on; `tests/e2e.rs` drives a `Core`
//! directly against a real daemon. Nothing here may depend on GPUI.

mod board;
mod input;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::time::Instant;

use smooth_flow_client::attention::{self, Approval, Attention};
use smooth_flow_client::close::{self, Scope};
use smooth_flow_client::diff::Base;
use smooth_flow_client::gate::{CenterTab, Gate};
use smooth_flow_client::harness::Harness;
use smooth_flow_client::keymap::{Action, Keymap, Platform};
use smooth_flow_client::pane::{Direction, PaneId, Rect};
use smooth_flow_client::surfaces::Surfaces;
use smooth_flow_client::{title, Session};

use smooth_flow_client::board_tab::agent_of;

pub use board::{can_be_shown, draft_start, draft_to, is_built, unix_now, unix_of, Fleet, Search, Shown};
pub use input::At;

use crate::board_store::{Answer, Ask, BoardStore};
use crate::diff::{KeyOutcome, Viewer};
use crate::discovery::Endpoint;
use crate::frames::{self, Decision, Inbound};
use crate::ghostty::Scroll;
use crate::http::{self, Inferred, RepoList};
use crate::keys;
use crate::layout::{self, CellMetrics};
use crate::net::{Event, Outbox};
use crate::pages::{OpenPearl, Page, Saved, StartForm};
use crate::sheet::{Effect, Sheet};
use crate::terminal::TerminalModel;
use crate::theme;

/// Connection state, as the sidebar footer shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Connection {
    Connecting,
    Connected,
    Offline(String),
}

/// Where a session we asked the engine to start should open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenIn {
    /// The focused pane when it's empty, else a new tab (New Session).
    Here,
    /// A new tab (New Shell Here).
    NewTab,
    /// The pane a split made for it.
    Pane(PaneId),
}

/// What a confirmation dialog's buttons do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirmed {
    /// Close the view (pane or tab); the session keeps running.
    Close {
        whole_tab: bool,
    },
    /// End the session, then close the view.
    EndAndClose {
        session: String,
        whole_tab: bool,
    },
    Kill {
        session: String,
        resume: bool,
    },
    /// Close Out (`flow.close`): kill it if live, close its pearl, remove
    /// its own worktree and branch once merged, drop the row. `force` only
    /// ever comes from the Force close button on an engine refusal.
    CloseOut {
        session: String,
        close_pearl: bool,
        remove_worktree: bool,
        force: bool,
    },
    /// Revert one hunk (the Diff tab, `flow.diff.revert`, never forced).
    DiffRevert {
        session: String,
        base: Base,
        hunk_id: String,
    },
}

/// A modal question. Cancel is always offered and is the default (Enter/Esc).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dialog {
    pub title: String,
    pub message: String,
    pub buttons: Vec<(String, Confirmed)>,
    /// Offer "Don't ask again" (the close confirmation setting).
    pub offers_dont_ask: bool,
    /// The dismiss button's label: "Cancel" for a question, "OK" for a
    /// dialog that only reports (an engine refusal).
    pub cancel: String,
}

/// Whether a session lives in a worktree of its own, so Close Out may offer
/// to remove it. The main checkout never qualifies (the engine refuses too),
/// and neither does a row with no project, such as a shell started in
/// `$HOME`: there is nothing to compare against, and the alternative is
/// offering to delete the home directory. Same rule as the Mac's
/// `SessionClose.hasOwnWorktree`.
#[must_use]
pub fn has_own_worktree(s: &Session) -> bool {
    !s.worktree.is_empty() && !s.project.is_empty() && s.worktree != s.project
}

/// The Close Out confirmation for `s` (spec §7). It always asks: Close Out
/// is for good. It says, before you confirm, that a live session is killed
/// first, which pearl closes, and which worktree and branch go (and that the
/// engine refuses a dirty or unmerged one and touches nothing). Cancel is the
/// default, as for every dialog here.
#[must_use]
pub fn close_out_dialog(s: &Session, home: &str) -> Dialog {
    let name = title::tab_title(s, home);
    let live = s.is_live();
    let own = has_own_worktree(s);
    let mut lines = Vec::new();
    if live {
        let state = format!("{:?}", s.state).to_lowercase().replace("needsyou", "needs you");
        lines.push(format!(
            "This session is still running ({state}) — Close Out kills it first. An agent killed mid-turn loses its in-flight work."
        ));
    }
    lines.push(
        s.pearl_id
            .as_ref()
            .map_or_else(|| "No pearl on this session.".to_string(), |p| format!("Closes pearl {p}.")),
    );
    lines.push(if own {
        let branch = s.branch.as_ref().map(|b| format!(" and deletes branch {b}")).unwrap_or_default();
        format!(
            "Removes worktree {}{branch} — only once the branch is merged and the worktree is clean; otherwise the engine refuses and changes nothing.",
            smooth_flow_client::directory::abbreviate(&s.worktree, home)
        )
    } else {
        "Main checkout or no worktree — nothing on disk is removed.".to_string()
    });
    lines.push("The session leaves the fleet.".to_string());
    Dialog {
        title: format!("Close out {name}?"),
        message: lines.join("\n"),
        buttons: vec![(
            if live { "Kill and Close Out" } else { "Close Out" }.to_string(),
            Confirmed::CloseOut {
                session: s.id.clone(),
                close_pearl: s.pearl_id.is_some(),
                remove_worktree: own,
                force: false,
            },
        )],
        offers_dont_ask: false,
        cancel: "Cancel".into(),
    }
}

/// The engine refused Close Out `c` with `message` (dirty or unmerged
/// worktree, an adopted session still running; nothing was touched). The
/// reason is shown verbatim. An unforced close then offers **Force close** —
/// the Mac's follow-up, offered only now that the reason has been read, with
/// "Keep it" as the Enter/Esc default. A forced close that is refused anyway
/// offers nothing more.
#[must_use]
pub fn close_refused_dialog(c: &Closing, message: &str) -> Dialog {
    if c.force {
        return Dialog {
            title: format!("Couldn't close out {}", c.name),
            message: format!("{message}\nThe session is still in the fleet."),
            buttons: Vec::new(),
            offers_dont_ask: false,
            cancel: "OK".into(),
        };
    }
    let what = if c.remove_worktree {
        "Force removes the worktree and its branch anyway — uncommitted and unmerged work goes with it."
    } else {
        "Force closes it out anyway."
    };
    Dialog {
        title: format!("Not closed · {}", c.name),
        message: format!("{message}\nNothing was touched. {what}"),
        buttons: vec![(
            "Force close".into(),
            Confirmed::CloseOut {
                session: c.session.clone(),
                close_pearl: c.close_pearl,
                remove_worktree: c.remove_worktree,
                force: true,
            },
        )],
        offers_dont_ask: false,
        cancel: "Keep it".into(),
    }
}

/// A Close Out in flight, until the engine removes the row or refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closing {
    pub session: String,
    /// Its title when it was sent (the row may be gone by the answer).
    pub name: String,
    pub close_pearl: bool,
    pub remove_worktree: bool,
    pub force: bool,
}

/// Something to ask the daemon over HTTP: a read of the New Session sheet
/// (`GET /api/flow/repos`, `/api/flow/infer`), or anything about the board. It
/// blocks, so the GUI runs it on a background thread; hand the answer to
/// [`Core::loaded`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant, reason = "a handful exist at a time")]
pub enum Fetch {
    Sheet {
        endpoint: Endpoint,
        effect: Effect,
    },
    Board(Box<Ask>),
    /// All harnesses, after changing their order or which are shown if `prefs`
    /// is given.
    Harnesses {
        endpoint: Endpoint,
        prefs: Option<String>,
    },
}

/// A [`Fetch`]'s answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Loaded {
    Repos { generation: u64, result: Result<RepoList, String> },
    Inferred { generation: u64, result: Result<Inferred, String> },
    Board(Box<Answer>),
    Harnesses(Result<Vec<http::HarnessRow>, String>),
}

impl Fetch {
    /// Do the request (blocking).
    #[must_use]
    pub fn run(self) -> Loaded {
        let (endpoint, effect) = match self {
            Self::Board(ask) => return Loaded::Board(Box::new(ask.run())),
            Self::Harnesses { endpoint, prefs } => return Loaded::Harnesses(http::harnesses(&endpoint, prefs.as_deref())),
            Self::Sheet { endpoint, effect } => (endpoint, effect),
        };
        match effect {
            Effect::Search { query, generation } => Loaded::Repos {
                generation,
                result: http::repos(&endpoint, &query),
            },
            Effect::Infer { cwd, generation } => Loaded::Inferred {
                generation,
                result: http::infer(&endpoint, cwd.as_deref()),
            },
            // Only the two reads become fetches (see `Core::run_effects`).
            Effect::Start(_) | Effect::Cancel => Loaded::Repos {
                generation: 0,
                result: Err("not a fetch".into()),
            },
        }
    }
}

/// A pane on screen: its frame in whole pixels, and the grid that fits below
/// its header ([`layout::PANE_HEADER`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaneFrame {
    pub pane: PaneId,
    pub rect: Rect,
    pub grid: (usize, usize),
}

pub struct Core {
    out: Outbox,
    pub connection: Connection,
    pub machine: String,
    pub endpoint: Option<Endpoint>,
    pub order: Vec<String>,
    pub sessions: HashMap<String, Session>,
    pub attention: HashMap<String, Attention>,
    pub harnesses: Vec<Harness>,
    pub surfaces: Surfaces,
    /// Session → the size it is attached at on this connection.
    attached: HashMap<String, (usize, usize)>,
    pub terminals: HashMap<String, TerminalModel>,
    pub home: String,
    pub keymap: Keymap,
    pub sheet: Option<Sheet>,
    pub dialog: Option<Dialog>,
    /// Where the sessions we asked for open, in the order we asked.
    pending_open: VecDeque<OpenIn>,
    /// The pane area as last laid out, for directional focus.
    pub pane_area: Rect,
    /// The last engine error or "not yet" note, shown in the footer.
    pub notice: Option<String>,
    /// The `seq` the next request that wants an answer carries.
    next_seq: u64,
    /// Close Outs in flight by `seq`. The engine answers with
    /// `flow.session.removed`, or `flow.error` whose `ref` is the seq.
    closing: HashMap<u64, Closing>,
    /// The mouse button that went down in a terminal.
    held: Option<input::Held>,
    /// The session the find bar is on.
    finding: Option<String>,
    /// Every agent harness with its place in the lists, for Settings.
    pub all_harnesses: Option<Result<Vec<http::HarnessRow>, String>>,
    /// Wheel movement per pane not yet a whole line (trackpads send pixels).
    wheel_rest: HashMap<PaneId, f32>,
    /// The center tab on screen (spec §4): the focused pane's terminal(s),
    /// or the focused session's Diff.
    pub center: CenterTab,
    /// The Diff tab (spec §14).
    pub diff: Viewer,
    /// What each row says besides the [`Session`] every client shares.
    facts: HashMap<String, frames::Facts>,
    /// The page that has the center instead of terminals.
    pub page: Option<Page>,
    /// Projects and agents.
    pub store: BoardStore,
    pub form: StartForm,
    /// The pearl whose sheet is open.
    pub pearl: Option<OpenPearl>,
    pub search: Option<Search>,
    /// What the next run starts with; change it with [`Core::save`].
    pub saved: Saved,
    is_unsaved: bool,
    queue: Vec<Fetch>,
    cleared: Vec<String>,
    /// Each agent's own session, to see one start again.
    agent_runs: HashMap<String, Option<String>>,
    /// The sidebar's sessions, and the terminals below each agent.
    pub fleet: Fleet,
    pub below: HashMap<String, Vec<String>>,
    listed_at: Instant,
}

impl Core {
    /// `home` is this machine's `$HOME`, used for titles until the daemon
    /// says its own in `flow.hello`.
    #[must_use]
    pub fn new(out: Outbox, keymap: Keymap, home: String) -> Self {
        Self {
            diff: Viewer::new(out.clone()),
            center: CenterTab::Terminal,
            out,
            connection: Connection::Connecting,
            machine: String::new(),
            endpoint: None,
            order: Vec::new(),
            sessions: HashMap::new(),
            attention: HashMap::new(),
            harnesses: Vec::new(),
            surfaces: Surfaces::new(),
            attached: HashMap::new(),
            terminals: HashMap::new(),
            home,
            keymap,
            sheet: None,
            dialog: None,
            pending_open: VecDeque::new(),
            pane_area: Rect {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            },
            notice: None,
            next_seq: 1,
            closing: HashMap::new(),
            held: None,
            finding: None,
            all_harnesses: None,
            wheel_rest: HashMap::new(),
            facts: HashMap::new(),
            page: None,
            store: BoardStore::default(),
            form: StartForm::default(),
            pearl: None,
            search: None,
            saved: Saved::default(),
            is_unsaved: false,
            queue: Vec::new(),
            cleared: Vec::new(),
            agent_runs: HashMap::new(),
            fleet: Fleet::default(),
            below: HashMap::new(),
            listed_at: Instant::now(),
        }
    }

    /// Other colours: every terminal is drawn in them from now on.
    pub fn set_dark(&mut self, is_dark: bool) {
        theme::set_current(is_dark);
        for t in self.terminals.values_mut() {
            t.set_colors(&theme::current().terminal);
        }
    }

    #[must_use]
    pub fn ordered(&self) -> Vec<Session> {
        self.order.iter().filter_map(|id| self.sessions.get(id).cloned()).collect()
    }

    /// The fleet as the sidebar lists it, for Focus Session 1–9.
    fn sidebar_order(&self) -> Vec<String> {
        self.fleet.groups.iter().flat_map(|(_, all)| all.iter().cloned()).collect()
    }

    /// The chord bound to `action`, as this platform writes it ("" if none).
    #[must_use]
    pub fn chord_hint(&self, action: Action) -> String {
        self.keymap.chord(action).map(|c| c.display(Platform::current())).unwrap_or_default()
    }

    /// The text a pane shows instead of a terminal, or `None` when it shows
    /// its session's terminal. A session that ended says so, and when the
    /// engine said why (`launch failed: tmux not found …`, th-9f6814) the
    /// reason is shown. It replaces a blank terminal, so a failed launch is
    /// never just an empty pane.
    #[must_use]
    pub fn pane_hint(&self, pane: PaneId) -> Option<String> {
        let t = self.surfaces.tab();
        if t.board.is_some() && t.sessions.get(&pane).is_none_or(|s| agent_of(s).is_some()) {
            return self.board_hint(pane);
        }
        let Some(id) = self.surfaces.session_of(pane) else {
            return Some(if self.pending_open.contains(&OpenIn::Pane(pane)) {
                "Starting a terminal…".to_string()
            } else if self.sessions.is_empty() {
                match self.chord_hint(Action::NewShell) {
                    c if c.is_empty() => "No sessions yet.".to_string(),
                    c => format!("No sessions yet — New Shell ({c})."),
                }
            } else {
                "Empty pane — pick a session in the sidebar.".to_string()
            });
        };
        let has_terminal = self.terminals.contains_key(id);
        let Some(s) = self.sessions.get(id) else {
            return (!has_terminal).then(|| "attaching…".to_string());
        };
        let why = self.attention.get(id).and_then(|a| a.detail.clone()).filter(|d| !d.trim().is_empty());
        if s.is_live() {
            return (!has_terminal).then(|| "attaching…".to_string());
        }
        if has_terminal && why.is_none() {
            // It ran and ended: its last screen is the useful thing to show.
            return None;
        }
        let state = format!("{:?}", s.state).to_lowercase();
        Some(match why {
            Some(why) => format!("{} is {state}: {why}", s.kind),
            None => format!("{} is {state}.", s.kind),
        })
    }

    /// The size `id` is attached at on this connection, if it is.
    #[must_use]
    pub fn attached_size(&self, id: &str) -> Option<(usize, usize)> {
        self.attached.get(id).copied()
    }

    /// The approval the focused pane's session is waiting on, if any.
    #[must_use]
    pub fn focused_approval(&self) -> Option<(String, Approval)> {
        let id = self.surfaces.focused_session()?.to_string();
        let a = attention::approval(self.attention.get(&id))?;
        Some((id, a))
    }

    fn upsert(&mut self, row: frames::Row) -> bool {
        let id = row.session.id.clone();
        let fresh = !self.sessions.contains_key(&id);
        if fresh {
            self.order.push(id.clone());
        }
        match row.attention {
            Some(a) => self.attention.insert(id.clone(), a),
            None => self.attention.remove(&id),
        };
        self.facts.insert(id.clone(), row.facts);
        self.sessions.insert(id, row.session);
        fresh
    }

    /// One event from the connection.
    pub fn apply(&mut self, ev: Event) {
        match ev {
            Event::Connecting => self.connection = Connection::Connecting,
            Event::Connected(endpoint) => {
                self.connection = Connection::Connected;
                self.store.connect(Some(endpoint.clone()));
                self.endpoint = Some(endpoint);
            }
            Event::Offline(why) => {
                self.connection = Connection::Offline(why);
                // A reconnect must attach again.
                self.attached.clear();
            }
            Event::Frame(Inbound::Hello {
                machine,
                home,
                sessions,
                harnesses,
            }) => {
                self.machine = machine;
                // The daemon may be another machine (WSL, a remote host):
                // titles abbreviate against its home, not this one's.
                if let Some(home) = home {
                    self.home = home;
                }
                if let Some(h) = harnesses {
                    self.set_harnesses(h);
                }
                self.order.clear();
                self.sessions.clear();
                self.attention.clear();
                self.facts.clear();
                for row in sessions {
                    self.upsert(row);
                }
                self.sync_board_tabs();
                self.relist();
                for gone in self.surfaces.tabs.iter().flat_map(|t| t.sessions.values().cloned()).collect::<HashSet<_>>() {
                    if agent_of(&gone).is_none() && !self.sessions.contains_key(&gone) {
                        self.surfaces.forget(&gone);
                    }
                }
                if self.page.is_none() && self.surfaces.tabs.iter().all(|t| t.board.is_none() && t.sessions.is_empty()) {
                    // Nothing was open: what needs somebody comes first.
                    self.page = Some(Page::Home);
                }
                self.attached.clear();
                // A reconnect: answers to Close Outs sent on the old
                // connection never come. One whose row is gone did close.
                let done: Vec<String> = self
                    .closing
                    .values()
                    .filter(|c| !self.sessions.contains_key(&c.session))
                    .map(|c| c.name.clone())
                    .collect();
                if let Some(name) = done.last() {
                    self.notice = Some(format!("Closed out {name}."));
                }
                self.closing.clear();
                self.diff.reconnected();
            }
            Event::Frame(Inbound::Session(row)) => {
                let id = row.session.id.clone();
                let was = self.sessions.get(&id).map(|s| (s.state, s.kind.clone(), s.project.clone()));
                if self.upsert(row) {
                    self.open_pending(&id);
                }
                // Rows change all the time; the lists only follow what they show.
                if was != self.sessions.get(&id).map(|s| (s.state, s.kind.clone(), s.project.clone())) {
                    self.sync_board_tabs();
                    self.relist();
                }
            }
            Event::Frame(Inbound::Removed(id)) => {
                let closed: Vec<u64> = self.closing.iter().filter(|(_, c)| c.session == id).map(|(seq, _)| *seq).collect();
                if let Some(c) = closed.iter().filter_map(|seq| self.closing.remove(seq)).last() {
                    self.notice = Some(format!("Closed out {}.", c.name));
                }
                self.order.retain(|x| *x != id);
                self.sessions.remove(&id);
                self.attention.remove(&id);
                self.facts.remove(&id);
                if self.finding.as_ref() == Some(&id) {
                    self.close_find();
                }
                self.terminals.remove(&id);
                self.attached.remove(&id);
                // Before the pane forgets what it showed: on a project's tab it
                // goes away with its terminal.
                self.sync_board_tabs();
                self.surfaces.forget(&id);
                self.relist();
            }
            Event::Frame(Inbound::Attention { id, attention }) => {
                match attention {
                    Some(a) => self.attention.insert(id, a),
                    None => self.attention.remove(&id),
                };
            }
            Event::Frame(Inbound::Harnesses(h)) => self.set_harnesses(h),
            Event::Frame(Inbound::Output { id, bytes, .. }) => {
                let term = self
                    .terminals
                    .entry(id.clone())
                    .or_insert_with(|| TerminalModel::new(80, 24, &theme::current().terminal));
                term.feed(&bytes);
                // The terminal's answers to the program's queries (DA, DSR,
                // size reports) are typed back into the session, as on the
                // Mac and the phones.
                let replies = term.take_replies();
                if !replies.is_empty() {
                    self.out.send(frames::input(&id, &replies));
                }
            }
            Event::Frame(Inbound::Diff { id, base, path, diff }) => self.diff.received(&id, base, path.as_deref(), *diff),
            Event::Frame(Inbound::DiffResult { id, action, file }) => self.diff.result(&id, &action, file.as_deref()),
            Event::Frame(Inbound::DiffChanged(id)) => {
                if self.center == CenterTab::Diff {
                    self.diff.changed(&id);
                }
            }
            Event::Frame(Inbound::Error { reference, code, message }) => match reference.and_then(|r| self.closing.remove(&r)) {
                // A refused Close Out: the engine's reason, verbatim, in a
                // dialog of its own, so it can't be missed — with Force
                // close offered only now ([`close_refused_dialog`]).
                Some(c) => {
                    self.notice = None;
                    self.dialog = Some(close_refused_dialog(&c, &message));
                }
                // The Diff tab's own requests report in its status line.
                None if reference.is_some_and(|r| self.diff.failed(r, code.as_deref(), &message)) => {}
                None => self.notice = Some(message),
            },
        }
        self.sync_center();
    }

    // ── center tabs ─────────────────────────────────────────────────────

    /// The gate for the focused session (spec §4): Diff follows the worktree.
    #[must_use]
    pub fn gate(&self) -> Gate {
        if self.page.is_some() || self.surfaces.tab().board.is_some() {
            return Gate::NOTHING;
        }
        let Some(s) = self.surfaces.focused_session().and_then(|id| self.sessions.get(id)) else {
            return Gate::NOTHING;
        };
        let source = self.harnesses.iter().find(|h| h.name == s.kind).map(|h| h.state_source.as_str());
        Gate::of(&s.kind, s.branch.as_deref(), source, None)
    }

    /// Keep the center tab honest: back to Terminal when the focused
    /// session can't have the tab, and the Diff shows the focused session.
    pub fn sync_center(&mut self) {
        self.center = self.gate().resolve(self.center);
        if self.center == CenterTab::Diff {
            let s = self.surfaces.focused_session().and_then(|id| self.sessions.get(id));
            self.diff.show(s.map(|s| (s.id.as_str(), s.kind.as_str())));
        }
    }

    /// Switch the center tab; a disabled one says why instead.
    pub fn view(&mut self, tab: CenterTab) {
        let gate = self.gate();
        if let Some(why) = gate.why_not(tab) {
            self.notice = Some(format!("{tab:?}: {why}"));
            return;
        }
        if !matches!(tab, CenterTab::Terminal | CenterTab::Diff) {
            self.notice = Some(format!("{tab:?} isn't in this build yet"));
            return;
        }
        // Coming back to a session's Diff: it may have moved meanwhile
        // (changes are only followed while the tab is on screen).
        let back = self.center != CenterTab::Diff && tab == CenterTab::Diff && self.diff.session.as_deref() == self.surfaces.focused_session();
        self.center = tab;
        self.sync_center();
        if back {
            self.diff.request();
        }
    }

    fn set_harnesses(&mut self, h: Vec<Harness>) {
        if let Some(sheet) = &mut self.sheet {
            sheet.set_harnesses(&h);
        }
        self.harnesses = h;
    }

    /// A session we asked for arrived: show it where the request said.
    fn open_pending(&mut self, id: &str) {
        let Some(open) = self.pending_open.pop_front() else { return };
        if let OpenIn::Pane(pane) = open {
            // The pane may have been closed meanwhile: it is in the fleet then.
            self.place_in_pane(pane, id);
            return;
        }
        self.page = None;
        let t = self.surfaces.tab();
        if open == OpenIn::Here && t.board.is_none() && self.surfaces.focused_session().is_none() {
            self.surfaces.show(id);
        } else {
            self.surfaces.new_tab(Some(id));
        }
    }

    // ── layout-driven attach ────────────────────────────────────────────

    /// Lay the panes out in `area` (pixels, the window minus the sidebar and
    /// bars), size each one's grid with `metrics`, and attach/resize to match
    /// ([`Self::sync_attach`]). Returns what to draw.
    pub fn layout(&mut self, area: Rect, metrics: CellMetrics) -> Vec<PaneFrame> {
        self.pane_area = area;
        // Whole pixels, so neighbouring panes share an edge exactly.
        let panes = if self.page.is_some() { Vec::new() } else { self.surfaces.visible(area) };
        let frames: Vec<PaneFrame> = panes
            .into_iter()
            .map(|(pane, r)| {
                let (x, y) = (r.x.round(), r.y.round());
                let rect = Rect {
                    x,
                    y,
                    w: (r.x + r.w).round() - x,
                    h: (r.y + r.h).round() - y,
                };
                PaneFrame {
                    pane,
                    rect,
                    grid: metrics.grid(Rect {
                        h: rect.h - f64::from(layout::PANE_HEADER),
                        ..rect
                    }),
                }
            })
            .collect();
        let grids: BTreeMap<PaneId, (usize, usize)> = frames.iter().map(|f| (f.pane, f.grid)).collect();
        self.sync_attach(&grids);
        frames
    }

    /// Attach, resize and detach so every session on screen is attached at
    /// the size its panes allow (`layout::session_sizes`: the smallest pane
    /// showing it). Sessions no longer on screen are detached.
    pub fn sync_attach(&mut self, grids: &BTreeMap<PaneId, (usize, usize)>) {
        let wanted = layout::session_sizes(grids.iter().filter_map(|(pane, size)| {
            let s = self.surfaces.session_of(*pane)?;
            self.can_attach(s).then_some((s, *size))
        }));
        if self.connection != Connection::Connected {
            return;
        }
        for gone in self.attached.keys().filter(|id| !wanted.contains_key(*id)).cloned().collect::<Vec<_>>() {
            self.attached.remove(&gone);
            self.out.send(frames::detach(&gone));
        }
        for (id, (cols, rows)) in wanted {
            let (c16, r16) = (u16::try_from(cols).unwrap_or(u16::MAX), u16::try_from(rows).unwrap_or(u16::MAX));
            let term = self
                .terminals
                .entry(id.clone())
                .or_insert_with(|| TerminalModel::new(cols, rows, &theme::current().terminal));
            match self.attached.get(&id) {
                None => {
                    term.resize(cols, rows);
                    self.out.send(frames::attach(&id, c16, r16));
                    self.attached.insert(id, (cols, rows));
                }
                Some(size) if *size != (cols, rows) => {
                    term.resize(cols, rows);
                    self.out.send(frames::resize(&id, c16, r16));
                    // An in-band size report (mode 2048) the resize produced.
                    let replies = term.take_replies();
                    if !replies.is_empty() {
                        self.out.send(frames::input(&id, &replies));
                    }
                    self.attached.insert(id, (cols, rows));
                }
                Some(_) => {}
            }
        }
    }

    // ── keyboard ────────────────────────────────────────────────────────

    /// A keystroke: the dialog, then the sheet, then the keymap, else bytes
    /// to the focused pane's session (when it is attached).
    pub fn key(&mut self, key: keys::Key<'_>) -> Vec<Fetch> {
        if self.dialog.is_some() {
            if matches!(key.key, "escape" | "enter") {
                self.dialog = None;
            }
            return Vec::new();
        }
        if let Some(sheet) = &mut self.sheet {
            let effects = sheet.key(key.key, key.shift);
            return self.run_effects(effects);
        }
        if self.pearl.is_some() && self.search.is_none() {
            if key.key == "escape" {
                self.pearl = None;
            }
            return Vec::new();
        }
        if self.search.is_some() {
            // Its field has the keyboard; what comes here is left over.
            if key.key == "escape" {
                self.search = None;
            }
            return Vec::new();
        }
        let diff = self.center == CenterTab::Diff;
        // A comment being typed gets every key, chords included (Ctrl+U).
        if diff && self.diff.draft.is_some() {
            self.diff_key(key);
            return Vec::new();
        }
        if let Some(action) = self.keymap.action_for(&keys::chord(key)) {
            return self.act(action);
        }
        if diff {
            // The Diff tab's bare keys; nothing reaches the terminal.
            self.diff_key(key);
            return Vec::new();
        }
        if self.page.is_some() || self.scroll_key(key) {
            return Vec::new();
        }
        let Some(id) = self.surfaces.focused_session().filter(|id| self.attached.contains_key(*id)).map(str::to_string) else {
            return Vec::new();
        };
        if let Some(bytes) = keys::press(key)
            .and_then(|p| Some(self.terminals.get_mut(&id)?.key(p)))
            .filter(|b| !b.is_empty())
        {
            // Typing snaps a scrolled-back pane to the live screen; output
            // never does (Ghostty's `scroll-to-bottom = keystroke`).
            self.type_into(&id, &bytes);
        }
        Vec::new()
    }

    /// Shift+PageUp / PageDown / Home / End scroll the focused pane's
    /// history, as in Ghostty. Not on the alternate screen: it has no
    /// history, so there the keys are the program's (less, vim). `true` when
    /// the key was taken.
    fn scroll_key(&mut self, key: keys::Key<'_>) -> bool {
        if !key.shift || key.control || key.alt || key.platform {
            return false;
        }
        let Some(t) = self.surfaces.focused_session().and_then(|id| self.terminals.get_mut(id)) else {
            return false;
        };
        let page = isize::try_from(t.size().1.saturating_sub(1).max(1)).unwrap_or(isize::MAX);
        let to = match key.key {
            "pageup" => Scroll::Delta(-page),
            "pagedown" => Scroll::Delta(page),
            "home" => Scroll::Top,
            "end" => Scroll::Bottom,
            _ => return false,
        };
        if t.alt_screen() {
            return false;
        }
        t.scroll(to);
        true
    }

    /// A wheel or trackpad over `pane`: `lines` rows, up (into the history)
    /// positive, fractions carried to the next event; (`col`, `row`) is the
    /// cell under the pointer. By Ghostty's rules ([`crate::terminal::WheelRoute`])
    /// it scrolls the history, or — when the program tracks the mouse, or on
    /// the alternate screen — becomes mouse reports or arrow keys typed into
    /// the session (only when it is attached). `true` when something changed.
    pub fn wheel(&mut self, pane: PaneId, lines: f32, col: usize, row: usize) -> bool {
        let Some(id) = self.surfaces.session_of(pane).map(str::to_string) else {
            return false;
        };
        let rest = self.wheel_rest.entry(pane).or_insert(0.0);
        // A change of direction drops what was left of the other one.
        if rest.signum() * lines.signum() < 0.0 {
            *rest = 0.0;
        }
        *rest += lines;
        let whole = rest.trunc();
        *rest -= whole;
        #[allow(clippy::cast_possible_truncation, reason = "whole lines from a wheel event")]
        let whole = whole as isize;
        if whole == 0 {
            return false;
        }
        let Some(t) = self.terminals.get_mut(&id) else { return false };
        let bytes = t.wheel(whole, col, row);
        if !bytes.is_empty() && self.attached.contains_key(&id) {
            self.out.send(frames::input(&id, &bytes));
        }
        true
    }

    fn diff_key(&mut self, key: keys::Key<'_>) {
        if let KeyOutcome::Revert(ask) = self.diff.key(key.key, key.key_char, key.shift, key.control || key.alt || key.platform) {
            self.ask_revert(ask);
        }
    }

    /// The Revert confirmation (a hunk's button, or `r`). Cancel is the default.
    pub fn ask_revert(&mut self, ask: crate::diff::RevertAsk) {
        self.dialog = Some(Dialog {
            title: ask.title,
            message: ask.message,
            buttons: vec![(
                "Revert".into(),
                Confirmed::DiffRevert {
                    session: ask.session,
                    base: ask.base,
                    hunk_id: ask.hunk_id,
                },
            )],
            offers_dont_ask: false,
            cancel: "Cancel".into(),
        });
    }

    /// Run a keymap action (also what the buttons call).
    pub fn act(&mut self, action: Action) -> Vec<Fetch> {
        let area = self.pane_area;
        if self.page.is_some() && needs_panes(action) {
            // What it would act on is out of sight.
            return Vec::new();
        }
        match action {
            Action::NewProject => self.show_new(None),
            Action::Overview => self.show_page(Page::Home),
            Action::Pearls => self.show_page(Page::Pearls),
            Action::CommandPalette => self.toggle_search(),
            Action::TogglePearlRail => self.save(|s| s.panel_visible = !s.panel_visible),
            Action::NewSession => return self.open_sheet(),
            Action::Settings => self.show_page(Page::Settings),
            Action::Find => self.open_find(),
            Action::FindNext => self.step_find(true),
            Action::FindPrevious => self.step_find(false),
            Action::NewShell => self.new_shell_here(),
            Action::Allow => self.approve(Decision::Allow),
            Action::Deny => self.approve(Decision::Deny),
            Action::Kill | Action::KillResume => self.ask_kill(action == Action::KillResume),
            Action::CloseOut => match self.surfaces.focused_session().map(str::to_string) {
                Some(id) => self.close_out(&id),
                None => self.notice = Some("Close Out: the focused pane shows no session".into()),
            },
            Action::NewTab => {
                // On a page or a project there is no session to start from.
                let is_plain = self.page.is_none() && self.surfaces.tab().board.is_none();
                let s = self.surfaces.focused_session().filter(|_| is_plain).map(str::to_string);
                self.page = None;
                self.surfaces.new_tab(s.as_deref());
                self.relist();
            }
            Action::ClosePane => self.close(false),
            Action::CloseTab => self.close(true),
            Action::PreviousTab | Action::NextTab => {
                self.surfaces.cycle(if action == Action::NextTab { 1 } else { -1 });
                self.select_tab(self.surfaces.active);
            }
            Action::SplitRight => self.split(Direction::Right),
            Action::SplitDown => self.split(Direction::Down),
            Action::SplitLeft => self.split(Direction::Left),
            Action::SplitUp => self.split(Direction::Up),
            Action::FocusPaneLeft => self.surfaces.focus(Direction::Left, area),
            Action::FocusPaneRight => self.surfaces.focus(Direction::Right, area),
            Action::FocusPaneUp => self.surfaces.focus(Direction::Up, area),
            Action::FocusPaneDown => self.surfaces.focus(Direction::Down, area),
            Action::ZoomPane => self.toggle_zoom(),
            Action::EqualizePanes => self.surfaces.equalize(),
            Action::ToggleSidebar => self.save(|s| s.sidebar_visible = !s.sidebar_visible),
            Action::ViewTerminal => self.view(CenterTab::Terminal),
            Action::ViewDiff => self.view(CenterTab::Diff),
            Action::ViewPr => self.view(CenterTab::Pr),
            Action::ViewActivity => self.view(CenterTab::Activity),
            other => {
                if let Some(i) = other.focus_session_index() {
                    if let Some(id) = self.sidebar_order().get(i).cloned() {
                        self.show_session(&id);
                    }
                } else {
                    self.notice = Some(format!("{} isn't in this build yet", other.title().trim_end_matches('…')));
                }
            }
        }
        self.sync_center();
        Vec::new()
    }

    /// A fleet row was picked: the focused pane shows it.
    pub fn show_session(&mut self, id: &str) {
        self.reveal(id);
        if let Some(s) = self.sessions.get_mut(id) {
            if s.unread {
                s.unread = false;
                self.out.send(serde_json::json!({ "type": "flow.mark_read", "id": id }).to_string());
            }
        }
    }

    fn focused_worktree(&self) -> Option<String> {
        if self.page.is_some() {
            return self.board_folder();
        }
        let Some(s) = self.sessions.get(self.surfaces.focused_session()?) else {
            return self.board_folder();
        };
        Some(if s.worktree.is_empty() { s.project.clone() } else { s.worktree.clone() }).filter(|w| !w.is_empty())
    }

    fn new_shell_here(&mut self) {
        let source = self.shell_source();
        self.ask_shell(source, OpenIn::NewTab);
    }

    fn approve(&mut self, decision: Decision) {
        match self.focused_approval() {
            Some((id, a)) => self.out.send(frames::approve(&id, &a.request_id, decision)),
            None => self.notice = Some("nothing to approve in the focused pane".into()),
        }
    }

    fn ask_kill(&mut self, resume: bool) {
        let Some(s) = self.surfaces.focused_session().and_then(|id| self.sessions.get(id)).filter(|s| s.is_live()) else {
            return;
        };
        let state = format!("{:?}", s.state).to_lowercase();
        let verb = if resume { "Kill & Resume" } else { "Kill" };
        self.dialog = Some(Dialog {
            title: format!("{verb} {}?", s.kind),
            message: format!("It is {state}. An agent killed mid-turn loses its in-flight work."),
            buttons: vec![(verb.to_string(), Confirmed::Kill { session: s.id.clone(), resume })],
            offers_dont_ask: false,
            cancel: "Cancel".into(),
        });
    }

    /// Close Out `id` (spec §7): the `closeOut` action on the focused
    /// session, and a middle-click on a fleet row. It always asks first
    /// ([`close_out_dialog`]); confirming sends `flow.close`.
    pub fn close_out(&mut self, id: &str) {
        if let Some(s) = self.sessions.get(id) {
            self.dialog = Some(close_out_dialog(s, &self.home));
        }
    }

    /// `closePane` / `closeTab` with the spec's asking rule.
    fn close(&mut self, whole_tab: bool) {
        if self.page.is_some() {
            return self.leave_page();
        }
        if !whole_tab && self.close_agent_pane() {
            return;
        }
        let (scope, subject, elsewhere) = if whole_tab {
            let scope = if self.surfaces.tabs.len() > 1 { Scope::Tab } else { Scope::Last };
            let at_risk = self
                .surfaces
                .tab_only_sessions()
                .into_iter()
                .find(|id| self.sessions.get(id).is_some_and(close::has_running_process));
            (scope, at_risk, false)
        } else {
            (
                self.surfaces.close_scope(),
                self.surfaces.focused_session().map(str::to_string),
                self.surfaces.shown_elsewhere(),
            )
        };
        let session = subject.as_ref().and_then(|id| self.sessions.get(id));
        match (close::decide(session, scope, elsewhere, self.saved.confirm_close), subject) {
            (Some(p), Some(id)) => {
                self.dialog = Some(Dialog {
                    title: p.title,
                    message: "The session keeps running in the fleet unless you end it.".into(),
                    buttons: vec![
                        (p.close_title, Confirmed::Close { whole_tab }),
                        (p.kill_title, Confirmed::EndAndClose { session: id, whole_tab }),
                    ],
                    offers_dont_ask: true,
                    cancel: "Cancel".into(),
                });
            }
            _ => self.close_now(whole_tab),
        }
    }

    fn close_now(&mut self, whole_tab: bool) {
        if whole_tab {
            self.surfaces.close_tab();
        } else {
            let is_board = self.surfaces.tab().board.is_some();
            if is_board && self.surfaces.tab().panes().len() == 1 {
                self.surfaces.close_tab();
            } else {
                self.surfaces.close_pane();
            }
        }
        self.sync_board_tabs();
        self.select_tab(self.surfaces.active);
    }

    /// A dialog button.
    pub fn confirm(&mut self, c: Confirmed) {
        self.dialog = None;
        match c {
            Confirmed::Close { whole_tab } => self.close_now(whole_tab),
            Confirmed::EndAndClose { session, whole_tab } => {
                self.out.send(frames::kill(&session, false));
                self.close_now(whole_tab);
            }
            Confirmed::Kill { session, resume } => self.out.send(frames::kill(&session, resume)),
            Confirmed::CloseOut {
                session,
                close_pearl,
                remove_worktree,
                force,
            } => {
                let seq = self.next_seq;
                self.next_seq += 1;
                let name = self.sessions.get(&session).map_or_else(|| session.clone(), |s| title::tab_title(s, &self.home));
                self.out.send(frames::close(&session, close_pearl, remove_worktree, force, seq));
                self.notice = Some(format!("{} {name}…", if force { "Force closing" } else { "Closing out" }));
                self.closing.insert(
                    seq,
                    Closing {
                        session,
                        name,
                        close_pearl,
                        remove_worktree,
                        force,
                    },
                );
            }
            Confirmed::DiffRevert { session, base, hunk_id } => self.diff.revert(&session, base, &hunk_id),
        }
    }

    /// "Don't ask again": stop confirming closes, and take the dialog's
    /// first (non-destructive) choice.
    pub fn dont_ask_again(&mut self) {
        self.save(|s| s.confirm_close = false);
        if let Some(Dialog { buttons, .. }) = self.dialog.take() {
            if let Some((_, c)) = buttons.into_iter().next() {
                self.confirm(c);
            }
        }
    }

    // ── Settings ────────────────────────────────────────────────────────

    /// Where the daemon is.
    #[must_use]
    pub fn address(&self) -> Option<String> {
        self.endpoint.as_ref().map(|e| e.addr.clone())
    }

    /// What is wrong with the person's own shortcuts.
    #[must_use]
    pub fn keymap_problems(&self) -> Vec<String> {
        let twice = self.keymap.conflicts().into_iter().map(|(chord, actions)| {
            let names: Vec<&str> = actions.iter().map(|a| a.name()).collect();
            format!(
                "{} is used for {}. The first one gets it.",
                chord.display(Platform::current()),
                names.join(", ")
            )
        });
        self.keymap.problems.iter().cloned().chain(twice).collect()
    }

    /// Ask for every harness, hidden ones too.
    pub fn read_harnesses(&mut self) {
        self.ask_harnesses(None);
    }

    fn ask_harnesses(&mut self, prefs: Option<String>) {
        if let Some(endpoint) = self.endpoint.clone() {
            self.queue.push(Fetch::Harnesses { endpoint, prefs });
        }
    }

    fn harnesses_loaded(&mut self, r: Result<Vec<http::HarnessRow>, String>) {
        match (r, &self.all_harnesses) {
            // What is on screen stays; the change didn't happen.
            (Err(why), Some(Ok(_))) => self.notice = Some(format!("The agents' list couldn't be changed: {why}")),
            (r, _) => self.all_harnesses = Some(r),
        }
    }

    /// Move a harness up (-1) or down (1) in every list.
    pub fn move_harness(&mut self, i: usize, by: isize) {
        let Some(Ok(all)) = &self.all_harnesses else { return };
        let mut order: Vec<&str> = all.iter().map(|h| h.harness.name.as_str()).collect();
        let Some(to) = i.checked_add_signed(by).filter(|to| i.max(*to) < order.len()) else {
            return;
        };
        order.swap(i, to);
        let prefs = serde_json::json!({ "order": order }).to_string();
        self.ask_harnesses(Some(prefs));
    }

    /// Show a harness in the lists, or hide it.
    pub fn toggle_harness(&mut self, name: &str) {
        let Some(Ok(all)) = &self.all_harnesses else { return };
        let hidden: Vec<&str> = all
            .iter()
            .filter(|h| h.harness.hidden != (h.harness.name == name))
            .map(|h| h.harness.name.as_str())
            .collect();
        let prefs = serde_json::json!({ "hidden": hidden }).to_string();
        self.ask_harnesses(Some(prefs));
    }

    // ── New Session ─────────────────────────────────────────────────────

    /// Open the New Session sheet; returns its first loads.
    pub fn open_sheet(&mut self) -> Vec<Fetch> {
        let seed = self.focused_worktree();
        let (sheet, effects) = Sheet::open(&self.harnesses, &self.home, seed.as_deref());
        self.sheet = Some(sheet);
        self.run_effects(effects)
    }

    /// Carry out the sheet's effects: Start sends `flow.new`, Cancel closes
    /// it, and the two reads come back as [`Fetch`]es for the caller to run
    /// off the UI thread.
    pub fn run_effects(&mut self, effects: Vec<Effect>) -> Vec<Fetch> {
        let mut fetches = Vec::new();
        for e in effects {
            match e {
                Effect::Start(n) => {
                    self.out.send(frames::new_session(&n));
                    self.pending_open.push_back(OpenIn::Here);
                    self.sheet = None;
                }
                Effect::Cancel => self.sheet = None,
                effect @ (Effect::Search { .. } | Effect::Infer { .. }) => {
                    if let Some(endpoint) = self.endpoint.clone() {
                        fetches.push(Fetch::Sheet { endpoint, effect });
                    }
                }
            }
        }
        if self.endpoint.is_none() {
            if let Some(s) = &mut self.sheet {
                s.error = Some("not connected to a flow engine".into());
            }
        }
        fetches
    }

    /// A [`Fetch`] answered. Dropped when the sheet has closed since.
    pub fn loaded(&mut self, l: Loaded) {
        match (l, &mut self.sheet) {
            (Loaded::Board(a), _) => self.board_answered(*a),
            (Loaded::Harnesses(r), _) => self.harnesses_loaded(r),
            (Loaded::Repos { generation, result }, Some(s)) => s.repos_loaded(generation, result),
            (Loaded::Inferred { generation, result }, Some(s)) => s.inferred_loaded(generation, result),
            (_, None) => {}
        }
    }
}

/// Actions on the panes or the session in them.
const fn needs_panes(action: Action) -> bool {
    matches!(
        action,
        Action::Allow
            | Action::Deny
            | Action::Kill
            | Action::KillResume
            | Action::CloseOut
            | Action::SplitRight
            | Action::SplitDown
            | Action::SplitLeft
            | Action::SplitUp
            | Action::FocusPaneLeft
            | Action::FocusPaneRight
            | Action::FocusPaneUp
            | Action::FocusPaneDown
            | Action::ZoomPane
            | Action::EqualizePanes
            | Action::ViewTerminal
            | Action::ViewDiff
            | Action::ViewPr
            | Action::ViewActivity
            | Action::Find
            | Action::FindNext
            | Action::FindPrevious
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::Value;

    /// What a click on the first row does.
    pub(super) fn open_first(c: &mut Core) {
        if let Some(first) = c.sidebar_order().into_iter().find(|id| c.sessions.get(id).is_some_and(Session::is_live)) {
            c.show_session(&first);
        }
    }

    fn core() -> (Core, tokio::sync::mpsc::UnboundedReceiver<String>) {
        let (out, rx) = Outbox::channel();
        (Core::new(out, Keymap::defaults(Platform::Other), "/home/me".into()), rx)
    }

    pub(super) fn sent(rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>) -> Vec<Value> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|t| serde_json::from_str(&t).ok())
            .collect()
    }

    fn hello(sessions: &str) -> Event {
        let text = format!(r#"{{"type":"flow.hello","daemon":{{"machine_label":"m","home":"/home/d"}},"sessions":[{sessions}],"harnesses":[]}}"#);
        Event::Frame(frames::parse(&text).expect("hello"))
    }

    fn session(id: &str) -> Event {
        let text = format!(r#"{{"type":"flow.session","session":{{"id":"{id}","kind":"shell","state":"starting"}}}}"#);
        Event::Frame(frames::parse(&text).expect("session"))
    }

    const METRICS: CellMetrics = CellMetrics { width: 8.0, height: 16.0 };
    /// A pane area whose grid is exactly 80×24 at [`METRICS`].
    const AREA: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 80.0 * 8.0 + 12.0,
        h: 24.0 * 16.0 + 12.0 + layout::PANE_HEADER as f64,
    };

    #[test]
    fn new_session_sends_flow_new_opens_the_reply_and_attaches_at_the_pane_size() {
        let (mut c, mut rx) = core();
        c.apply(Event::Connected(Endpoint {
            addr: "127.0.0.1:1".into(),
            token: None,
        }));
        c.apply(hello(""));
        assert_eq!(c.home, "/home/d", "titles use the daemon's home");
        let fetches = c.act(Action::NewSession);
        assert_eq!(fetches.len(), 2, "inference + the repo list");
        let sheet = c.sheet.as_mut().expect("sheet");
        sheet.kind = sheet.rows.iter().position(|r| r.kind == "shell").expect("shell row");
        assert!(c
            .key(keys::Key {
                key: "enter",
                ..keys::Key::default()
            })
            .is_empty());
        assert!(c.sheet.is_none(), "Start closes the sheet");
        let new = sent(&mut rx);
        assert_eq!((new[0]["type"].as_str(), new[0]["kind"].as_str()), (Some("flow.new"), Some("shell")));

        c.apply(session("fs-1"));
        assert_eq!(c.surfaces.focused_session(), Some("fs-1"), "the reply opens in the empty focused pane");
        let panes = c.layout(AREA, METRICS);
        assert_eq!(panes.len(), 1);
        assert_eq!(panes[0].grid, (80, 24));
        let attach = sent(&mut rx);
        assert_eq!(attach[0]["type"], "flow.attach");
        assert_eq!((attach[0]["cols"].as_u64(), attach[0]["rows"].as_u64()), (Some(80), Some(24)));
        assert_eq!(c.attached_size("fs-1"), Some((80, 24)));
        c.layout(AREA, METRICS);
        assert!(sent(&mut rx).is_empty(), "an unchanged layout sends nothing");

        c.key(keys::Key {
            key: "a",
            key_char: Some("a"),
            ..keys::Key::default()
        });
        let input = sent(&mut rx);
        assert_eq!((input[0]["type"].as_str(), input[0]["data_b64"].as_str()), (Some("flow.input"), Some("YQ==")));

        c.apply(Event::Frame(Inbound::Output {
            id: "fs-1".into(),
            seq: 1,
            bytes: b"$ hi".to_vec(),
        }));
        assert_eq!(c.terminals["fs-1"].line_text(0), "$ hi");

        c.apply(Event::Offline("gone".into()));
        assert_eq!(c.attached_size("fs-1"), None, "a reconnect attaches again");
    }

    #[test]
    fn keys_go_nowhere_until_attached_and_fetches_need_an_endpoint() {
        let (mut c, mut rx) = core();
        c.apply(hello(r#"{"id":"fs-1","kind":"shell","state":"idle"}"#));
        open_first(&mut c);
        assert_eq!(c.surfaces.focused_session(), Some("fs-1"));
        c.key(keys::Key {
            key: "a",
            key_char: Some("a"),
            ..keys::Key::default()
        });
        assert!(sent(&mut rx).is_empty(), "not connected, not attached: nothing is typed");
        assert!(c.open_sheet().is_empty());
        assert_eq!(c.sheet.as_ref().and_then(|s| s.error.as_deref()), Some("not connected to a flow engine"));
        c.loaded(Loaded::Repos {
            generation: 99,
            result: Err("stale".into()),
        });
        assert_eq!(
            c.sheet.as_ref().and_then(|s| s.error.as_deref()),
            Some("not connected to a flow engine"),
            "stale answers drop"
        );
    }

    fn row(json: &str) -> Event {
        Event::Frame(frames::parse(&format!(r#"{{"type":"flow.session","session":{json}}}"#)).expect("session"))
    }

    fn connected(c: &mut Core) {
        c.apply(Event::Connected(Endpoint {
            addr: "127.0.0.1:1".into(),
            token: None,
        }));
    }

    #[test]
    fn harnesses_change_their_place_and_hide_through_the_daemon() {
        let (mut c, _rx) = core();
        c.read_harnesses();
        assert!(c.take_fetches().is_empty(), "nobody to ask");
        connected(&mut c);
        let _ = c.take_fetches();
        c.read_harnesses();
        assert!(matches!(&c.take_fetches()[..], [Fetch::Harnesses { prefs: None, .. }]));
        let row = |name: &str, hidden| http::HarnessRow {
            harness: Harness { hidden, ..Harness::new(name) },
            ..http::HarnessRow::default()
        };
        c.loaded(Loaded::Harnesses(Ok(vec![row("claude", false), row("codex", true), row("cursor", false)])));
        let asked = |c: &mut Core| match c.take_fetches().pop() {
            Some(Fetch::Harnesses { prefs: Some(p), .. }) => p,
            other => panic!("{other:?}"),
        };
        c.move_harness(2, -1);
        assert_eq!(asked(&mut c), r#"{"order":["claude","cursor","codex"]}"#);
        c.toggle_harness("cursor");
        assert_eq!(asked(&mut c), r#"{"hidden":["codex","cursor"]}"#);
        c.toggle_harness("codex");
        assert_eq!(asked(&mut c), r#"{"hidden":[]}"#);
        c.move_harness(0, -1);
        c.move_harness(2, 1);
        assert!(c.take_fetches().is_empty(), "no further than the ends");
        c.loaded(Loaded::Harnesses(Err("HTTP 500".into())));
        assert!(matches!(&c.all_harnesses, Some(Ok(all)) if all.len() == 3), "the list stays");
        assert!(c.notice.is_some());
    }

    #[test]
    fn close_out_asks_then_sends_an_unforced_close_and_the_row_leaves() {
        let (mut c, mut rx) = core();
        connected(&mut c);
        c.apply(hello(
            r#"{"id":"fs-1","kind":"claude","state":"working","title":"fix it","project":"/home/d/r","worktree":"/home/d/r-th-1","branch":"th-1-x","pearl_id":"th-1"}"#,
        ));
        sent(&mut rx);
        c.close_out("fs-1");
        let d = c.dialog.clone().expect("Close Out always asks");
        assert_eq!(d.cancel, "Cancel", "Cancel is offered (and is the Enter/Esc default)");
        assert!(d.message.contains("kills it first"), "a live session says it will be killed: {}", d.message);
        assert!(d.message.contains("Closes pearl th-1"));
        assert!(d.message.contains("~/r-th-1") && d.message.contains("branch th-1-x"), "{}", d.message);
        assert_eq!(d.buttons.len(), 1);
        assert_eq!(d.buttons[0].0, "Kill and Close Out");
        assert!(sent(&mut rx).is_empty(), "nothing is sent before you confirm");

        c.confirm(d.buttons[0].1.clone());
        let v = sent(&mut rx);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0]["type"], "flow.close");
        assert_eq!(v[0]["id"], "fs-1");
        assert_eq!((v[0]["close_pearl"].as_bool(), v[0]["remove_worktree"].as_bool()), (Some(true), Some(true)));
        assert_eq!(v[0]["force"], false, "Close Out never forces");
        assert!(v[0]["seq"].as_u64().is_some(), "the seq the engine echoes on a refusal");

        c.apply(Event::Frame(Inbound::Removed("fs-1".into())));
        assert!(c.sessions.is_empty() && c.order.is_empty(), "the row leaves the fleet");
        assert_eq!(c.surfaces.focused_session(), None);
        assert_eq!(c.notice.as_deref(), Some("Closed out fix it."), "titled like its tab");
        assert!(c.dialog.is_none());
    }

    #[test]
    fn a_refused_close_out_is_shown_verbatim_then_force_is_offered() {
        let (mut c, mut rx) = core();
        connected(&mut c);
        c.apply(hello(
            r#"{"id":"fs-1","kind":"claude","state":"done","title":"t","project":"/p","worktree":"/p-wt","branch":"b"}"#,
        ));
        sent(&mut rx);
        c.close_out("fs-1");
        let d = c.dialog.clone().expect("dialog");
        assert_eq!(d.buttons[0].0, "Close Out", "a finished session isn't killed");
        assert!(!d.message.contains("kills it first"));
        assert!(d.message.contains("No pearl on this session."));
        c.confirm(d.buttons[0].1.clone());
        let first = sent(&mut rx);
        assert_eq!(first[0]["force"], false, "the first Close Out never forces");
        let seq = first[0]["seq"].as_u64().expect("seq");

        // An unrelated error stays in the footer.
        c.apply(Event::Frame(Inbound::Error {
            reference: Some(seq + 100),
            code: None,
            message: "other".into(),
        }));
        assert!(c.dialog.is_none());
        assert_eq!(c.notice.as_deref(), Some("other"));

        let refuse = |c: &mut Core, seq: u64| {
            c.apply(Event::Frame(Inbound::Error {
                reference: Some(seq),
                code: None,
                message: "branch b is not merged into /p — merge the PR first, or close with force".into(),
            }));
        };
        refuse(&mut c, seq);
        let r = c.dialog.clone().expect("the refusal gets a dialog");
        assert!(r.title.starts_with("Not closed"), "{}", r.title);
        assert!(r.message.starts_with("branch b is not merged into /p"), "verbatim: {}", r.message);
        assert!(
            r.message.contains("Nothing was touched") && r.message.contains("worktree and its branch"),
            "{}",
            r.message
        );
        assert_eq!(r.cancel, "Keep it", "keeping it is the Enter/Esc default");
        assert_eq!(r.buttons.len(), 1);
        assert_eq!(r.buttons[0].0, "Force close");
        assert_eq!(
            r.buttons[0].1,
            Confirmed::CloseOut {
                session: "fs-1".into(),
                close_pearl: false,
                remove_worktree: true,
                force: true,
            },
            "force repeats the refused request"
        );
        assert!(c.sessions.contains_key("fs-1"), "a refused close keeps the row");
        assert!(sent(&mut rx).is_empty(), "nothing is forced until you press it");

        // Enter keeps it: nothing is sent.
        c.key(keys::Key {
            key: "enter",
            ..keys::Key::default()
        });
        assert!(c.dialog.is_none());
        assert!(sent(&mut rx).is_empty(), "dismissing a refusal sends nothing (no forced retry)");

        // Refused again; this time Force close.
        c.close_out("fs-1");
        let d = c.dialog.clone().expect("dialog");
        c.confirm(d.buttons[0].1.clone());
        let seq = sent(&mut rx)[0]["seq"].as_u64().expect("seq");
        refuse(&mut c, seq);
        let force = c.dialog.clone().expect("refusal").buttons[0].1.clone();
        c.confirm(force);
        let v = sent(&mut rx);
        assert_eq!(v.len(), 1);
        assert_eq!((v[0]["type"].as_str(), v[0]["force"].as_bool()), (Some("flow.close"), Some(true)));
        assert_eq!(v[0]["remove_worktree"], true);
        assert_eq!(c.notice.as_deref(), Some("Force closing t…"));

        // A forced close refused anyway offers nothing further.
        let seq = v[0]["seq"].as_u64().expect("seq");
        c.apply(Event::Frame(Inbound::Error {
            reference: Some(seq),
            code: None,
            message: "git worktree remove failed".into(),
        }));
        let r = c.dialog.clone().expect("dialog");
        assert!(r.buttons.is_empty(), "no second Force");
        assert_eq!((r.cancel.as_str(), r.title.as_str()), ("OK", "Couldn't close out t"));

        // An accepted force drops the row like any Close Out.
        c.dialog = None;
        c.close_out("fs-1");
        c.confirm(c.dialog.clone().expect("dialog").buttons[0].1.clone());
        let seq = sent(&mut rx)[0]["seq"].as_u64().expect("seq");
        refuse(&mut c, seq);
        c.confirm(c.dialog.clone().expect("refusal").buttons[0].1.clone());
        sent(&mut rx);
        c.apply(Event::Frame(Inbound::Removed("fs-1".into())));
        assert!(c.sessions.is_empty());
        assert_eq!(c.notice.as_deref(), Some("Closed out t."));
    }

    #[test]
    fn force_on_a_session_with_no_worktree_says_only_that_it_closes() {
        let c = Closing {
            session: "fs-1".into(),
            name: "x".into(),
            close_pearl: true,
            remove_worktree: false,
            force: false,
        };
        let d = close_refused_dialog(
            &c,
            "session fs-1 is adopted and still working — stop it where it is running, or close with force",
        );
        assert!(d.message.ends_with("Force closes it out anyway."), "{}", d.message);
        assert!(matches!(
            &d.buttons[0].1,
            Confirmed::CloseOut {
                close_pearl: true,
                remove_worktree: false,
                force: true,
                ..
            }
        ));
    }

    /// A shell with `n` numbered lines of output, attached and focused.
    /// The engine sent output of `fs-1`.
    pub(super) fn output(c: &mut Core, seq: u64, text: &str) {
        c.apply(Event::Frame(Inbound::Output {
            id: "fs-1".into(),
            seq,
            bytes: text.as_bytes().to_vec(),
        }));
    }

    pub(super) fn scrolled_shell(n: usize) -> (Core, tokio::sync::mpsc::UnboundedReceiver<String>, PaneId) {
        let (mut c, mut rx) = core();
        connected(&mut c);
        c.apply(hello(r#"{"id":"fs-1","kind":"shell","state":"idle"}"#));
        open_first(&mut c);
        c.layout(AREA, METRICS);
        let out: String = (1..=n).map(|i| format!("line {i}\r\n")).collect();
        c.apply(Event::Frame(Inbound::Output {
            id: "fs-1".into(),
            seq: 1,
            bytes: out.into_bytes(),
        }));
        sent(&mut rx);
        let pane = c.surfaces.focused_pane();
        (c, rx, pane)
    }

    fn shift(key: &str) -> keys::Key<'_> {
        keys::Key {
            key,
            shift: true,
            ..keys::Key::default()
        }
    }

    #[test]
    fn shift_page_keys_scroll_the_history_and_typing_snaps_back() {
        let (mut c, mut rx, _) = scrolled_shell(100);
        let term = |c: &Core| c.terminals["fs-1"].line_text(0);
        assert_eq!(term(&c), "line 78", "24 rows: lines 78–100 and the prompt row");
        c.key(shift("pageup"));
        assert_eq!(term(&c), "line 55", "a page is the screen less one line");
        c.key(shift("home"));
        assert_eq!(term(&c), "line 1");
        c.key(shift("pagedown"));
        assert_eq!(term(&c), "line 24");
        c.key(shift("end"));
        assert!(c.terminals["fs-1"].at_bottom());
        assert!(sent(&mut rx).is_empty(), "scrolling sends nothing");

        c.key(shift("pageup"));
        // Output does not move a scrolled-back pane…
        c.apply(Event::Frame(Inbound::Output {
            id: "fs-1".into(),
            seq: 2,
            bytes: b"more\r\n".to_vec(),
        }));
        assert!(!c.terminals["fs-1"].at_bottom());
        // …typing does, and the key still goes to the session.
        c.key(keys::Key {
            key: "a",
            key_char: Some("a"),
            ..keys::Key::default()
        });
        assert!(c.terminals["fs-1"].at_bottom());
        assert_eq!(sent(&mut rx)[0]["type"], "flow.input");
        // Ctrl+PageUp is still Previous Tab, never a scroll.
        c.key(keys::Key {
            key: "pageup",
            control: true,
            ..keys::Key::default()
        });
        assert!(c.terminals["fs-1"].at_bottom());
    }

    #[test]
    fn shift_page_keys_belong_to_a_full_screen_program() {
        let (mut c, mut rx, _) = scrolled_shell(100);
        c.apply(Event::Frame(Inbound::Output {
            id: "fs-1".into(),
            seq: 2,
            bytes: b"\x1b[?1049h".to_vec(),
        }));
        c.key(shift("pageup"));
        let v = sent(&mut rx);
        assert_eq!(v.len(), 1, "less/vim get Shift+PageUp on the alternate screen");
        assert_eq!(v[0]["data_b64"], "G1s1OzJ+", "ESC [5;2~");
    }

    #[test]
    fn the_wheel_accumulates_trackpad_fractions_and_routes_like_ghostty() {
        let (mut c, mut rx, pane) = scrolled_shell(100);
        let top = |c: &Core| c.terminals["fs-1"].line_text(0);
        assert!(!c.wheel(pane, 0.4, 0, 0), "under a line: nothing yet");
        assert!(c.wheel(pane, 0.7, 0, 0));
        assert_eq!(top(&c), "line 77", "0.4 + 0.7 is one line");
        assert!(!c.wheel(pane, -0.5, 0, 0), "a reversal drops the leftover");
        assert!(c.wheel(pane, -1.5, 0, 0));
        assert!(c.terminals["fs-1"].at_bottom());
        assert!(sent(&mut rx).is_empty(), "history scrolling sends nothing");

        // A program that tracks the mouse gets reports instead.
        c.apply(Event::Frame(Inbound::Output {
            id: "fs-1".into(),
            seq: 2,
            bytes: b"\x1b[?1000h\x1b[?1006h".to_vec(),
        }));
        assert!(c.wheel(pane, 2.0, 4, 1));
        let v = sent(&mut rx);
        assert_eq!(v.len(), 1);
        // base64 of ESC[<64;5;2M twice.
        assert_eq!(v[0]["data_b64"], "G1s8NjQ7NTsyTRtbPDY0OzU7Mk0=");
        assert!(c.terminals["fs-1"].at_bottom());

        // An empty pane ignores the wheel.
        c.surfaces.new_tab(None);
        let empty = c.surfaces.focused_pane();
        assert_eq!(c.surfaces.session_of(empty), None);
        assert!(!c.wheel(empty, 3.0, 0, 0));
    }

    #[test]
    fn close_out_from_the_keymap_targets_the_focused_session_and_cancel_keeps_it() {
        let (mut c, mut rx) = core();
        connected(&mut c);
        c.act(Action::CloseOut);
        assert!(c.dialog.is_none());
        assert!(c.notice.as_deref().is_some_and(|n| n.contains("no session")));
        c.apply(hello(
            r#"{"id":"fs-1","kind":"shell","state":"idle"},{"id":"fs-2","kind":"shell","state":"idle"}"#,
        ));
        open_first(&mut c);
        sent(&mut rx);
        assert_eq!(c.surfaces.focused_session(), Some("fs-1"));
        // Ctrl+Alt+W, as Linux/Windows bind closeOut.
        c.key(keys::Key {
            key: "w",
            key_char: Some("w"),
            control: true,
            alt: true,
            ..keys::Key::default()
        });
        let d = c.dialog.clone().expect("closeOut asks");
        assert!(matches!(&d.buttons[0].1, Confirmed::CloseOut { session, close_pearl: false, remove_worktree: false, force: false } if session == "fs-1"));
        assert!(d.message.contains("kills it first"), "a live shell is killed first — it says so: {}", d.message);
        c.key(keys::Key {
            key: "escape",
            ..keys::Key::default()
        });
        assert!(c.dialog.is_none());
        assert!(sent(&mut rx).is_empty(), "cancel sends nothing");
        assert_eq!(c.sessions.len(), 2);
    }

    #[test]
    fn close_out_never_offers_to_remove_the_main_checkout_or_home() {
        let s = |json: &str| match row(json) {
            Event::Frame(Inbound::Session(r)) => r.session,
            _ => unreachable!(),
        };
        let main = s(r#"{"id":"a","kind":"claude","state":"done","project":"/p","worktree":"/p"}"#);
        let home_shell = s(r#"{"id":"b","kind":"shell","state":"done","worktree":"/home/me"}"#);
        let own = s(r#"{"id":"c","kind":"claude","state":"done","project":"/p","worktree":"/p-wt"}"#);
        assert!(!has_own_worktree(&main) && !has_own_worktree(&home_shell) && has_own_worktree(&own));
        for x in [&main, &home_shell] {
            let d = close_out_dialog(x, "/home/me");
            assert!(matches!(d.buttons[0].1, Confirmed::CloseOut { remove_worktree: false, .. }));
            assert!(d.message.contains("nothing on disk is removed"));
        }
    }

    #[test]
    fn a_reconnect_settles_close_outs_whose_row_is_gone() {
        let (mut c, mut rx) = core();
        connected(&mut c);
        c.apply(hello(r#"{"id":"fs-1","kind":"shell","state":"done","title":"sh"}"#));
        open_first(&mut c);
        c.close_out("fs-1");
        let d = c.dialog.clone().expect("dialog");
        c.confirm(d.buttons[0].1.clone());
        sent(&mut rx);
        c.apply(Event::Offline("gone".into()));
        c.apply(hello(""));
        assert_eq!(c.notice.as_deref(), Some("Closed out sh."));
        assert!(c.closing.is_empty());
    }

    #[test]
    fn the_diff_tab_is_gated_by_the_worktree_and_owns_the_keys() {
        let (mut c, mut rx) = core();
        connected(&mut c);
        c.apply(hello(
            r#"{"id":"fs-1","kind":"shell","state":"idle"},{"id":"fs-2","kind":"claude","state":"working","branch":"th-1-x","worktree":"/w"}"#,
        ));
        c.show_session("fs-1");
        sent(&mut rx);
        c.act(Action::ViewDiff);
        assert_eq!(c.center, CenterTab::Terminal, "no repo, no Diff");
        assert_eq!(c.notice.as_deref(), Some("Diff: Not in a git repository"));
        assert!(sent(&mut rx).is_empty());

        c.show_session("fs-2");
        c.act(Action::ViewDiff);
        assert_eq!(c.center, CenterTab::Diff);
        let r = sent(&mut rx);
        assert_eq!((r[0]["type"].as_str(), r[0]["base"].as_str()), (Some("flow.diff"), Some("turn")));
        let seq = r[0]["seq"].as_u64().expect("seq");

        // Bare keys are the viewer's, never typed into the terminal.
        c.attached.insert("fs-2".into(), (80, 24));
        c.key(keys::Key {
            key: "j",
            key_char: Some("j"),
            ..keys::Key::default()
        });
        assert!(sent(&mut rx).is_empty(), "no flow.input from the Diff tab");

        // The engine refusing the diff request lands in the Diff's status, not the footer.
        c.notice = None;
        c.apply(Event::Frame(Inbound::Error {
            reference: Some(seq),
            code: Some("failed".into()),
            message: "not a git repository".into(),
        }));
        assert_eq!(c.diff.status.as_deref(), Some("not a git repository"));
        assert_eq!(c.notice, None);

        // A changed diff on screen refetches; the terminal tab ignores it.
        c.apply(Event::Frame(Inbound::DiffChanged("fs-2".into())));
        assert_eq!(sent(&mut rx).len(), 1);
        let reply = r#"{"type":"flow.diff","id":"fs-2","base":"turn","diff":{"base":"turn","files":[],"legend":[]}}"#;
        c.apply(Event::Frame(frames::parse(reply).expect("diff")));
        c.act(Action::ViewTerminal);
        c.apply(Event::Frame(Inbound::DiffChanged("fs-2".into())));
        assert!(sent(&mut rx).is_empty());
        c.act(Action::ViewDiff);
        assert_eq!(sent(&mut rx).len(), 1, "coming back refreshes");

        // Focusing a shell outside a repo drops back to the terminal.
        c.show_session("fs-1");
        assert_eq!(c.center, CenterTab::Terminal);
    }

    #[test]
    fn revert_from_the_diff_tab_confirms_with_cancel_as_default() {
        let (mut c, mut rx) = core();
        connected(&mut c);
        c.apply(hello(r#"{"id":"fs-1","kind":"shell","state":"idle","branch":"main"}"#));
        open_first(&mut c);
        c.act(Action::ViewDiff);
        sent(&mut rx);
        let diff = r#"{"type":"flow.diff","id":"fs-1","base":"uncommitted","diff":{"base":"uncommitted","files":[{"path":"a.rs","status":"modified","added":1,"deleted":0,
            "hunks":[{"id":"h1","old_start":1,"old_lines":0,"new_start":1,"new_lines":1,"lines":[{"kind":"add","new":1,"text":"x"}]}]}],"legend":[]}}"#;
        c.apply(Event::Frame(frames::parse(diff).expect("diff")));
        let press = |c: &mut Core, k: &str| {
            c.key(keys::Key {
                key: k,
                key_char: Some(k),
                ..keys::Key::default()
            })
        };
        press(&mut c, "n");
        press(&mut c, "r");
        let d = c.dialog.clone().expect("Revert asks");
        assert_eq!((d.cancel.as_str(), d.buttons[0].0.as_str()), ("Cancel", "Revert"));
        assert!(sent(&mut rx).is_empty());
        c.key(keys::Key {
            key: "enter",
            ..keys::Key::default()
        });
        assert!(c.dialog.is_none() && sent(&mut rx).is_empty(), "Enter cancels");
        press(&mut c, "r");
        let d = c.dialog.clone().expect("Revert asks");
        c.confirm(d.buttons[0].1.clone());
        let r = sent(&mut rx);
        assert_eq!((r[0]["type"].as_str(), r[0]["hunk_id"].as_str()), (Some("flow.diff.revert"), Some("h1")));
    }

    #[test]
    fn the_terminals_answers_go_back_as_input() {
        let (mut c, mut rx) = core();
        let output = |bytes: &[u8]| {
            Event::Frame(Inbound::Output {
                id: "fs-1".into(),
                seq: 1,
                bytes: bytes.to_vec(),
            })
        };
        c.apply(output(b"plain text"));
        assert!(sent(&mut rx).is_empty(), "no query, no answer");
        c.apply(output(b"\x1b[2;3H\x1b[6n"));
        let answer = sent(&mut rx);
        assert_eq!(answer.len(), 1);
        assert_eq!((answer[0]["type"].as_str(), answer[0]["id"].as_str()), (Some("flow.input"), Some("fs-1")));
        // base64 of ESC [2;3R: the DSR cursor-position reply.
        assert_eq!(answer[0]["data_b64"].as_str(), Some("G1syOzNS"));
    }

    #[test]
    fn a_pane_says_why_its_session_ended() {
        let (mut c, _rx) = core();
        let pane = c.surfaces.focused_pane();
        assert!(c.pane_hint(pane).is_some_and(|h| h.starts_with("No sessions yet")));
        c.apply(hello(r#"{"id":"fs-1","kind":"shell","state":"starting"}"#));
        open_first(&mut c);
        assert_eq!(c.pane_hint(pane).as_deref(), Some("attaching…"));
        let dead = r#"{"type":"flow.session","session":{"id":"fs-1","kind":"shell","state":"dead","attention":{"reason":"launch_failed","detail":"launch failed: tmux not found"}}}"#;
        c.apply(Event::Frame(frames::parse(dead).expect("session")));
        assert_eq!(c.pane_hint(pane).as_deref(), Some("shell is dead: launch failed: tmux not found"));
        c.terminals.insert("fs-1".into(), TerminalModel::new(10, 2, &theme::DARK.terminal));
        assert!(c.pane_hint(pane).is_some(), "a reason beats a stale terminal");
        c.attention.clear();
        assert_eq!(c.pane_hint(pane), None, "an ended session with no reason keeps its last screen");
    }
}
