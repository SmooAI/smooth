//! The `th board` screen: work by lane on the left, one card's story and a box to
//! write in on the right (or in its place, when the window is narrow).
//!
//! What is typed goes to whoever the box names. Tab changes that: the agent on
//! the card, the team's leader, or a new agent, which starts on the pearl.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use anyhow::{Context as _, Result};
use chrono::Utc;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};
use ratatui::Frame;
use smooth_flow_client::title::split_reference;
use smooth_pearls::{AgentStatus, MessageKind, NewPearl, PearlStore, PearlType, Priority};

use crate::board::{agent_name, collect, detail, start_prompt, Board, Card, Detail, Kind, Lane, Who};
use crate::mail_backend::Mail;
use crate::mail_picker::{harness, put, wrap, Next, AMBER, BOLD, DIM, TEAL};
use crate::mail_roster::{with_closed, Dirs, Line as Message};
use crate::project_team::Seat;

const REFRESH: Duration = Duration::from_secs(3);
/// From this width the list and the open card are side by side.
const WIDE: u16 = 110;
const HARNESSES: [&str; 4] = ["claude", "codex", "opencode", "antigravity"];

enum Update {
    Board(Board, Vec<Message>),
    Detail(Detail),
    Notice(String, bool),
}

#[derive(Debug)]
pub enum Job {
    Look(Option<String>),
    Send {
        to: String,
        body: String,
    },
    Start {
        card: Box<Card>,
        /// `None`: the project's own leader, else Claude Code.
        seat: Option<Seat>,
        said: String,
    },
    Create {
        title: String,
        is_project: bool,
    },
}

/// What an open project shows. Other cards have only the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Chat,
    Tasks,
    Docs,
}

/// Who the box writes to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum To {
    Agent(String),
    Leader(String),
    New(&'static str),
}

/// Harnesses on this computer that a new agent can run on.
pub fn usable_harnesses() -> Vec<&'static str> {
    HARNESSES
        .into_iter()
        .filter(|h| crate::agent_session::harness_of(h).and_then(|m| crate::agent_session::installed(&m)).is_ok())
        .collect()
}

/// Show the board until the person leaves it.
///
/// # Errors
/// Returns an error when the terminal can't be read or drawn on.
pub fn run(me: String, cwd: PathBuf) -> Result<Option<Next>> {
    let (updates_tx, updates) = std::sync::mpsc::channel();
    let (jobs, jobs_rx) = std::sync::mpsc::channel();
    let name = me.clone();
    std::thread::spawn(move || worker(&name, &cwd, &updates_tx, &jobs_rx));
    let mut app = App::new(me, usable_harnesses());
    let mut terminal = ratatui::init();
    let _ = crossterm::execute!(std::io::stdout(), event::EnableMouseCapture, event::EnableBracketedPaste);
    let result = main_loop(&mut terminal, &mut app, &updates, &jobs);
    let _ = crossterm::execute!(std::io::stdout(), event::DisableMouseCapture, event::DisableBracketedPaste);
    ratatui::restore();
    result.map(|()| app.next)
}

fn main_loop(terminal: &mut ratatui::DefaultTerminal, app: &mut App, updates: &Receiver<Update>, jobs: &Sender<Job>) -> Result<()> {
    let mut looking = None;
    while !app.is_done {
        while let Ok(u) = updates.try_recv() {
            app.update(u);
        }
        terminal.draw(|f| app.draw(f))?;
        // The card on show may change through a key, a click or the list moving.
        let look = app.on_show();
        if look != looking {
            looking.clone_from(&look);
            let _ = jobs.send(Job::Look(look));
        }
        if !event::poll(Duration::from_millis(200))? {
            continue;
        }
        let job = match event::read()? {
            Event::Key(k) if k.kind != KeyEventKind::Release => app.key(k),
            Event::Paste(text) => {
                app.insert(&text);
                None
            }
            Event::Mouse(m) => {
                match m.kind {
                    MouseEventKind::Down(MouseButton::Left) => app.click(m.column, m.row),
                    MouseEventKind::ScrollUp => app.scroll(-1),
                    MouseEventKind::ScrollDown => app.scroll(1),
                    _ => {}
                }
                None
            }
            _ => None,
        };
        if let Some(job) = job {
            let _ = jobs.send(job);
        }
    }
    Ok(())
}

/// Owns both stores: refreshes the board and does what the person asked for.
fn worker(me: &str, cwd: &std::path::Path, updates: &Sender<Update>, jobs: &Receiver<Job>) {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
        return;
    };
    let failed = |e: anyhow::Error| Update::Notice(format!("{e:#}"), true);
    rt.block_on(async {
        let dirs = Dirs::real();
        let stores = async { anyhow::Ok((Mail::open().await?, PearlStore::open(cwd)?)) }.await;
        let (mail, pearls) = match stores {
            Ok(s) => s,
            Err(e) => {
                let _ = updates.send(failed(e));
                return;
            }
        };
        let mut looking: Option<String> = None;
        loop {
            let found = match with_closed(&mail, me, &dirs).await {
                Ok(r) => {
                    let _ = mail.ack_all(me).await;
                    collect(&pearls, mail.local(), &r, &crate::board::asking(&r), Utc::now()).map(|b| Update::Board(b, r.messages))
                }
                Err(e) => Err(e),
            };
            if updates.send(found.unwrap_or_else(failed)).is_err() {
                return;
            }
            // Moving through the list only asks for another card, not a new board.
            let mut wait = Some(());
            while wait.take().is_some() {
                if let Some(id) = &looking {
                    let _ = updates.send(detail(&pearls, mail.local(), id, Utc::now()).map_or_else(failed, Update::Detail));
                }
                match jobs.recv_timeout(REFRESH) {
                    Ok(Job::Look(id)) => {
                        looking = id;
                        wait = Some(());
                    }
                    Ok(job) => {
                        let _ = updates.send(act(&mail, &pearls, me, cwd, job).await.map_or_else(failed, |note| Update::Notice(note, false)));
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        }
    });
}

/// # Errors
/// Returns an error if a store or the harness refuses.
pub async fn act(mail: &Mail, pearls: &PearlStore, me: &str, cwd: &std::path::Path, job: Job) -> Result<String> {
    match job {
        Job::Look(_) => Ok(String::new()),
        Job::Send { to, body } => {
            let id = match mail.local() {
                Some(s) => s.send_from_user(me, &to, &body)?,
                None => mail.send(me, &to, &body, MessageKind::Request, 0, None).await?,
            };
            // It has its answer, so it is no longer waiting for one.
            if let Some(s) = mail.local() {
                if s.get_agent(&to)?.is_some_and(|a| a.status == AgentStatus::Waiting) {
                    s.set_status(&to, AgentStatus::Working, Some(""))?;
                }
            }
            let note = crate::mail_delivery::after_send(mail.local(), &to, &id);
            let note = note.trim().trim_matches(['(', ')']);
            Ok(if note.is_empty() { format!("sent to {to}") } else { note.to_string() })
        }
        Job::Create { title, is_project: true } => {
            let p = crate::project::create(pearls, &title, "")?;
            Ok(format!("started project {}. Open it to put an agent on it.", p.id))
        }
        Job::Create { title, .. } => {
            let p = pearls.create(&NewPearl {
                title,
                description: String::new(),
                pearl_type: PearlType::Task,
                priority: Priority::Medium,
                assigned_to: None,
                parent_id: None,
                labels: vec![],
            })?;
            Ok(format!("added {}", p.id))
        }
        Job::Start { card, seat, said } => {
            let store = mail
                .local()
                .context("starting an agent needs the mailbox on this computer: th agent backend set sqlite")?;
            let taken: HashSet<String> = store.list_agents()?.into_iter().map(|a| a.name).collect();
            let name = agent_name(&card.title, &taken);
            let team = crate::project_team::of(pearls, &card.id)?.unwrap_or_else(crate::project_team::Lineup::usual);
            // A task is worked on where its project is.
            let whole = match &card.project {
                Some(p) => crate::project_team::of(pearls, p)?.unwrap_or_else(crate::project_team::Lineup::usual),
                None => team.clone(),
            };
            let seat = match seat {
                // The board offers harnesses. Its own one comes with a model.
                Some(s) if s.model.is_none() && s.effort.is_none() && s.on == team.lead.on => team.lead.clone(),
                Some(s) => s,
                None => team.lead.clone(),
            };
            let harness = crate::agent_session::harness_of(&seat.on)?;
            let prompt = start_prompt(&card, &said, &team.helpers);
            crate::agent_session::start_in_background(
                store,
                &name,
                &harness,
                &whole.engine(&seat),
                whole.dir.clone().unwrap_or_else(|| cwd.to_path_buf()),
                &prompt,
            )?;
            // On record at once, so that nobody else picks it up meanwhile.
            crate::project::claim(pearls, &card.id, &name)?;
            Ok(format!("started {name} on {}", seat.runs_on()))
        }
    }
}

/// What a click on a row of the list means.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Row {
    Card(String),
    More(Lane),
}

struct App {
    me: String,
    harnesses: Vec<&'static str>,
    board: Option<Board>,
    messages: Vec<Message>,
    detail: Option<Detail>,
    search: String,
    selected: Option<Row>,
    expanded: HashSet<Lane>,
    /// The box is where the keys go; otherwise the list is.
    is_open: bool,
    drafts: HashMap<String, String>,
    /// Steps taken through the possible recipients, per card.
    turns: HashMap<String, usize>,
    notice: Option<(String, bool)>,
    view: View,
    /// Lines scrolled up from the end. More than there are means the top.
    back: usize,
    first: usize,
    rows: HashMap<u16, Row>,
    /// Rows and labels of the open card that lead somewhere.
    links: HashMap<u16, String>,
    tabs: Vec<(u16, u16, u16, View)>,
    /// Where the list ends, for clicks.
    split: u16,
    is_done: bool,
    next: Option<Next>,
}

impl App {
    fn new(me: String, harnesses: Vec<&'static str>) -> Self {
        Self {
            me,
            harnesses,
            board: None,
            messages: Vec::new(),
            detail: None,
            search: String::new(),
            selected: None,
            expanded: HashSet::new(),
            is_open: false,
            drafts: HashMap::new(),
            turns: HashMap::new(),
            notice: None,
            view: View::Chat,
            back: 0,
            first: 0,
            rows: HashMap::new(),
            links: HashMap::new(),
            tabs: Vec::new(),
            split: u16::MAX,
            is_done: false,
            next: None,
        }
    }

    fn update(&mut self, u: Update) {
        match u {
            Update::Board(b, messages) => {
                self.board = Some(b);
                self.messages = messages;
                if self.is_open && self.card().is_none() {
                    self.is_open = false;
                }
            }
            Update::Detail(d) => self.detail = Some(d),
            Update::Notice(n, is_error) => self.notice = Some((n, is_error)),
        }
    }

    /// The rows of the list: every card shown, and "more" where a lane is cut.
    fn list(&self) -> Vec<Row> {
        let q = self.search.to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        let mut out = Vec::new();
        for lane in Lane::ALL {
            let cards: Vec<&Card> = self
                .cards()
                .filter(|c| c.lane == lane)
                .filter(|c| {
                    let name = c.who.as_ref().map_or("", |w| w.name.as_str());
                    let text = format!("{} {} {name}", c.id, c.title).to_lowercase();
                    words.iter().all(|w| text.contains(w))
                })
                .collect();
            let limit = match lane {
                Lane::NeedsYou | Lane::Teams | Lane::Working => usize::MAX,
                Lane::Projects => 5,
                Lane::Ready => 8,
                Lane::LeftUnfinished | Lane::Blocked | Lane::Done => 4,
            };
            let is_cut = words.is_empty() && !self.expanded.contains(&lane) && cards.len() > limit.saturating_add(1);
            out.extend(cards.iter().take(if is_cut { limit } else { usize::MAX }).map(|c| Row::Card(c.id.clone())));
            if is_cut {
                out.push(Row::More(lane));
            }
        }
        out
    }

    fn cards(&self) -> impl Iterator<Item = &Card> {
        self.board.iter().flat_map(|b| &b.cards)
    }

    fn position(&self, list: &[Row]) -> usize {
        self.selected.as_ref().and_then(|s| list.iter().position(|r| r == s)).unwrap_or(0)
    }

    /// The highlighted card.
    fn card(&self) -> Option<&Card> {
        let list = self.list();
        let id = match (self.is_open, &self.selected) {
            // An open card stays open when it moves lane or the search hides it.
            (true, Some(Row::Card(id))) => id.clone(),
            _ => match list.get(self.position(&list))? {
                Row::Card(id) => id.clone(),
                Row::More(_) => return None,
            },
        };
        self.cards().find(|c| c.id == id)
    }

    fn on_show(&self) -> Option<String> {
        self.card().map(|c| c.id.clone())
    }

    fn recipients(&self, card: &Card) -> Vec<To> {
        let mut out = Vec::new();
        if let Some(w) = card.who.as_ref().filter(|w| w.is_live) {
            out.push(To::Agent(w.name.clone()));
        }
        if let Some(l) = card.leader.as_ref().filter(|l| card.who.as_ref().is_none_or(|w| w.name != **l)) {
            out.push(To::Leader(l.clone()));
        }
        if matches!(card.kind, Kind::Pearl | Kind::Project) && card.lane != Lane::Done {
            let mut on = self.harnesses.clone();
            // The one chosen for the project comes first.
            on.sort_by_key(|h| card.led_on.as_deref() != Some(*h));
            out.extend(on.into_iter().map(To::New));
        }
        out
    }

    fn to(&self, card: &Card) -> Option<To> {
        let all = self.recipients(card);
        let turn = self.turns.get(&card.id).copied().unwrap_or(0);
        (!all.is_empty()).then(|| all[turn % all.len()].clone())
    }

    fn step(&mut self, by: isize) {
        let list = self.list();
        let at = self.position(&list).saturating_add_signed(by).min(list.len().saturating_sub(1));
        self.selected = list.get(at).cloned();
        self.back = 0;
    }

    fn scroll(&mut self, by: isize) {
        if self.is_open {
            self.back = self.back.saturating_add_signed(-by * 3);
        } else {
            self.step(by);
        }
    }

    fn open(&mut self, row: Row) {
        match &row {
            Row::More(lane) => {
                // Stay in place: the first card that was hidden takes the highlight.
                let at = self.position(&self.list());
                self.expanded.insert(*lane);
                self.selected = self.list().get(at).cloned();
            }
            Row::Card(_) => {
                self.selected = Some(row);
                self.is_open = true;
                self.show(View::Chat);
                self.notice = None;
            }
        }
    }

    fn show(&mut self, view: View) {
        self.view = view;
        // Messages are read from the end, a list or a document from the start.
        self.back = if view == View::Chat { 0 } else { usize::MAX };
    }

    fn turn(&mut self, by: usize) {
        if self.card().is_some_and(|c| c.kind == Kind::Project) {
            let all = [View::Chat, View::Tasks, View::Docs];
            let at = all.iter().position(|v| *v == self.view).unwrap_or(0);
            self.show(all[(at + by) % all.len()]);
        }
    }

    fn click(&mut self, column: u16, row: u16) {
        if self.is_open && column >= self.split {
            if let Some(t) = self.tabs.iter().find(|t| t.0 == row && (t.1..t.2).contains(&column)) {
                self.show(t.3);
                return;
            }
            if let Some(id) = self.links.get(&row).cloned() {
                self.open(Row::Card(id));
                return;
            }
            if self.split > 0 {
                return;
            }
        }
        if self.is_open && self.split == 0 {
            self.is_open = row != 0;
        } else if let Some(r) = self.rows.get(&row).cloned() {
            self.selected = Some(r.clone());
            self.open(r);
        } else if column >= self.split && self.card().is_some() {
            self.is_open = true;
        }
    }

    fn field(&mut self) -> &mut String {
        match (&self.selected, self.is_open) {
            (Some(Row::Card(id)), true) => self.drafts.entry(id.clone()).or_default(),
            _ => &mut self.search,
        }
    }

    fn insert(&mut self, text: &str) {
        let is_open = self.is_open;
        let clean = text.replace("\r\n", "\n").replace('\r', "\n");
        self.field().extend(clean.chars().filter(|c| !c.is_control() || (is_open && *c == '\n')));
    }

    fn key(&mut self, k: KeyEvent) -> Option<Job> {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Char('c' | 'd') if ctrl => self.is_done = true,
            KeyCode::Char('o') if ctrl => {
                let name = self.card().and_then(|c| c.who.as_ref()).map(|w| w.name.clone());
                self.is_done = name.is_some();
                self.next = name.map(Next::Open);
            }
            KeyCode::Char('t') if ctrl => {
                let project = self.card().filter(|c| c.kind == Kind::Project).map(|c| c.id.clone());
                self.is_done = true;
                self.next = Some(project.map_or(Next::StartTeam, Next::StartTeamFor));
            }
            KeyCode::Char(c @ ('n' | 'p')) if ctrl && !self.is_open => {
                let title = std::mem::take(&mut self.search).trim().to_string();
                if title.is_empty() {
                    self.notice = Some(("Type a name first. Then ^N adds it as a pearl, ^P as a project.".into(), false));
                } else {
                    return Some(Job::Create { title, is_project: c == 'p' });
                }
            }
            KeyCode::Right if self.is_open => self.turn(1),
            KeyCode::Left if self.is_open => self.turn(2),
            KeyCode::Char('u') if ctrl => self.field().clear(),
            KeyCode::Char('j') if ctrl => self.insert("\n"),
            KeyCode::Char(c) if !ctrl => self.insert(&c.to_string()),
            KeyCode::Backspace => {
                self.field().pop();
            }
            KeyCode::Up => self.scroll(-1),
            KeyCode::Down => self.scroll(1),
            KeyCode::PageUp => self.scroll(-5),
            KeyCode::PageDown => self.scroll(5),
            KeyCode::Tab if self.is_open => {
                if let Some(id) = self.on_show() {
                    *self.turns.entry(id).or_default() += 1;
                }
            }
            KeyCode::Esc if self.is_open => self.is_open = false,
            KeyCode::Esc if !self.search.is_empty() => self.search.clear(),
            KeyCode::Esc => self.is_done = true,
            KeyCode::Enter if k.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) => self.insert("\n"),
            KeyCode::Enter => return self.enter(),
            _ => {}
        }
        None
    }

    fn enter(&mut self) -> Option<Job> {
        if !self.is_open {
            let list = self.list();
            if let Some(row) = list.get(self.position(&list)).cloned() {
                self.open(row);
            }
            return None;
        }
        let card = self.card()?.clone();
        let to = self.to(&card)?;
        let said = self.field().trim().to_string();
        if said.is_empty() {
            return None;
        }
        self.field().clear();
        self.back = 0;
        // Which work it is about, unless that is all the reader has.
        let about = |to: String| Job::Send {
            to,
            body: match card.kind {
                Kind::Pearl => format!("About pearl {} ({}): {said}", card.id, card.title),
                Kind::Project => format!("About project {} ({}): {said}", card.id, card.title),
                Kind::Team | Kind::Task => said.clone(),
            },
        };
        Some(match to {
            To::Agent(name) | To::Leader(name) => {
                self.notice = Some(("sending…".into(), false));
                about(name)
            }
            To::New(harness) => {
                self.notice = Some(("starting…".into(), false));
                self.turns.remove(&card.id);
                Job::Start {
                    card: Box::new(card),
                    seat: Seat::parse("lead", harness).ok(),
                    said,
                }
            }
        })
    }

    // ── Drawing ────────────────────────────────────────────────────

    fn draw(&mut self, f: &mut Frame) {
        let area = f.area();
        let area = Rect {
            x: area.x + 1,
            width: area.width.saturating_sub(2),
            ..area
        };
        if area.width < 30 || area.height < 10 {
            f.render_widget(Paragraph::new("Make this window a little bigger."), area);
            return;
        }
        self.rows.clear();
        self.links.clear();
        self.tabs.clear();
        if area.width >= WIDE {
            let left = area.width / 2 - 1;
            self.split = area.x + left;
            self.draw_list(f, Rect { width: left, ..area });
            for y in 0..area.height {
                f.render_widget(Span::styled("│", DIM), Rect::new(area.x + left + 1, area.y + y, 1, 1));
            }
            let right = Rect {
                x: area.x + left + 3,
                width: area.width - left - 3,
                ..area
            };
            self.draw_card(f, right, true);
        } else if self.is_open {
            self.split = 0;
            self.draw_card(f, area, false);
        } else {
            self.split = u16::MAX;
            self.draw_list(f, area);
        }
    }

    fn count(&self, lane: Lane) -> usize {
        // Finished projects stay for a week, so they are not what was done today.
        self.cards()
            .filter(|c| c.lane == lane && (lane != Lane::Done || c.kind != Kind::Project))
            .count()
    }

    fn draw_list(&mut self, f: &mut Frame, area: Rect) {
        let width = usize::from(area.width);
        let mut head = vec![Span::styled("Board", BOLD)];
        if let Some(b) = &self.board {
            head.push(Span::raw(format!("  {}  ", b.project)));
            let needs = self.count(Lane::NeedsYou);
            if needs > 0 {
                head.push(Span::styled(
                    format!("{needs} need{} you · ", if needs == 1 { "s" } else { "" }),
                    BOLD.fg(AMBER),
                ));
            }
            head.push(Span::styled(
                format!("{} in progress · {} done today", self.count(Lane::Working), self.count(Lane::Done)),
                DIM,
            ));
        } else {
            head.push(Span::styled("  looking…", DIM));
        }
        put(f, area, 0, Line::from(head));
        let cursor = if self.is_open { "" } else { "▏" };
        let search = if self.search.is_empty() {
            Span::styled("type to search, or to name something new", DIM)
        } else {
            Span::raw(format!("{}{cursor}", self.search))
        };
        put(f, area, 1, Line::from(vec![Span::raw("› "), search]));
        put(f, area, 2, Line::styled("─".repeat(width), DIM));

        let list = self.list();
        let at = self.position(&list);
        // Every line, and which row it belongs to: headings belong to none.
        let mut lines: Vec<(Option<usize>, Line)> = Vec::new();
        let mut lane = None;
        for (i, row) in list.iter().enumerate() {
            let (this, body) = match row {
                Row::Card(id) => {
                    let Some(c) = self.cards().find(|c| c.id == *id) else { continue };
                    (c.lane, card_lines(c, width, i == at))
                }
                Row::More(l) => {
                    let hidden = self.count(*l).saturating_sub(list.iter().filter(|r| self.lane_of(r) == Some(*l)).count());
                    (
                        *l,
                        vec![Line::from(vec![
                            bar(i == at),
                            Span::styled(format!("  … {hidden} more"), if i == at { BOLD } else { DIM }),
                        ])],
                    )
                }
            };
            if lane != Some(this) {
                if lane.is_some() {
                    lines.push((None, Line::raw("")));
                }
                let style = if this == Lane::NeedsYou { BOLD.fg(AMBER) } else { BOLD };
                lines.push((
                    None,
                    Line::from(vec![Span::styled(this.title(), style), Span::styled(format!("  {}", self.count(this)), DIM)]),
                ));
                lane = Some(this);
            }
            lines.extend(body.into_iter().map(|l| (Some(i), l)));
        }
        let room = usize::from(area.height.saturating_sub(5));
        let top = lines.iter().position(|(r, _)| *r == Some(at)).unwrap_or(0);
        let end = lines.iter().rposition(|(r, _)| *r == Some(at)).unwrap_or(0) + 1;
        // Going up brings the lane's heading back into view too.
        let mut above = top;
        while above > 0 && lines[above - 1].0.is_none() {
            above -= 1;
        }
        self.first = self.first.min(above).max(end.saturating_sub(room)).min(lines.len().saturating_sub(1));
        for (y, (row, line)) in (3u16..).zip(lines.into_iter().skip(self.first).take(room)) {
            put(f, area, y, line);
            if let Some(r) = row {
                self.rows.insert(area.y + y, list[r].clone());
            }
        }
        if list.is_empty() && self.board.is_some() {
            let text = if self.search.is_empty() {
                "Nothing here yet. Type a name, then ^P for a project or ^N for a pearl."
            } else {
                "Nothing matches. ^N adds it as a pearl, ^P as a project."
            };
            put(f, area, 3, Line::styled(text, DIM));
        }
        let foot = match &self.notice {
            Some((n, is_error)) if !self.is_open => Line::styled(n.clone(), if *is_error { Style::new().fg(AMBER) } else { DIM }),
            _ => Line::styled("⏎ open · ^N new pearl · ^P new project · ^T start a team · esc close", DIM),
        };
        put(f, area, area.height - 1, foot);
    }

    fn lane_of(&self, row: &Row) -> Option<Lane> {
        match row {
            Row::Card(id) => self.cards().find(|c| c.id == *id).map(|c| c.lane),
            Row::More(_) => None,
        }
    }

    fn draw_card(&mut self, f: &mut Frame, area: Rect, is_beside: bool) {
        let Some(card) = self.card().cloned() else {
            return;
        };
        let width = usize::from(area.width);
        let mut top = Vec::new();
        if !is_beside {
            top.push(Line::raw("‹ board"));
        }
        top.extend(wrap(split_reference(&card.title).1, width).into_iter().take(2).map(|l| Line::styled(l, BOLD)));
        let mut meta = vec![card.id.clone()];
        let key = split_reference(&card.title).0.trim_matches([' ', ':', '-', '·']);
        meta.extend((!key.is_empty() && key != card.id).then(|| key.to_string()));
        meta.extend(card.priority.map(|p| format!("P{p}")));
        meta.push(match card.kind {
            Kind::Team | Kind::Project => format!("{} of {} tasks done", card.done, card.total),
            _ => card.lane.title().to_lowercase(),
        });
        meta.push(card.ago.clone());
        top.push(Line::styled(meta.join(" · "), DIM));
        if !card.waits_for.is_empty() {
            top.push(Line::raw(format!("Waits for {}", card.waits_for.join(", "))));
        }
        if let Some(w) = &card.who {
            let mut line = vec![state(w), Span::raw(format!(" {}", w.name))];
            if !w.harness.is_empty() {
                let model = w.model.as_deref().map(|m| format!(", {}", crate::project_team::model_name(m)));
                line.push(Span::styled(format!(" · {}{}", harness(&w.harness), model.unwrap_or_default()), DIM));
            }
            top.push(Line::from(line));
            if w.needs_you {
                let question = w.question.as_deref().unwrap_or("It has a question on its screen. ^O opens it.");
                top.extend(
                    wrap(question, width.saturating_sub(2))
                        .into_iter()
                        .take(5)
                        .map(|l| Line::styled(format!("  {l}"), Style::new().fg(AMBER))),
                );
            }
            top.extend(
                wrap(&w.summary, width.saturating_sub(2))
                    .into_iter()
                    .filter(|l| !l.is_empty())
                    .take(3)
                    .map(|l| Line::raw(format!("  {l}"))),
            );
        }
        if card.kind == Kind::Project {
            let docs = self.detail.as_ref().filter(|d| d.id == card.id).map_or(0, |d| d.docs.len());
            let mut spans = Vec::new();
            let mut x = area.x;
            for (view, text) in [
                (View::Chat, "Chat".to_string()),
                (View::Tasks, format!("Tasks {}/{}", card.done, card.total)),
                (View::Docs, format!("Docs {docs}")),
            ] {
                let is_on = view == self.view;
                let text = if is_on { format!("[{text}]") } else { format!(" {text} ") };
                let end = x + u16::try_from(text.len()).unwrap_or(0);
                self.tabs.push((area.y + u16::try_from(top.len()).unwrap_or(0), x, end, view));
                spans.push(Span::styled(text, if is_on { BOLD } else { DIM }));
                spans.push(Span::raw(" "));
                x = end + 1;
            }
            if self.is_open {
                spans.push(Span::styled(" ←→", DIM));
            }
            top.push(Line::from(spans));
        }
        top.push(Line::styled("─".repeat(width), DIM));

        let to = self.to(&card);
        let draft = self.drafts.get(&card.id).cloned().unwrap_or_default();
        let mut typed = wrap(&format!("{draft}{}", if self.is_open { "▏" } else { "" }), width.saturating_sub(4));
        let input_rows = typed.len().clamp(1, 6);
        typed.drain(..typed.len() - input_rows);
        let input_height = if to.is_some() { u16::try_from(input_rows).unwrap_or(1) + 2 } else { 0 };

        // Each line, and the card a click on it opens.
        let log: Vec<(Option<String>, Line)> = match self.view {
            View::Tasks if card.kind == Kind::Project => self.tasks(&card, width),
            View::Docs if card.kind == Kind::Project => self.docs(&card, width).into_iter().map(|l| (None, l)).collect(),
            _ => self.log(&card, to.as_ref(), width).into_iter().map(|l| (None, l)).collect(),
        };
        let top_height = u16::try_from(top.len()).unwrap_or(0).min(area.height.saturating_sub(input_height + 2));
        for (y, l) in (0..top_height).zip(top) {
            put(f, area, y, l);
        }
        let room = usize::from(area.height.saturating_sub(top_height + input_height + 1));
        self.back = self.back.min(log.len().saturating_sub(room));
        let end = log.len() - self.back;
        for (y, (link, l)) in (top_height..).zip(log[end.saturating_sub(room)..end].iter().cloned()) {
            put(f, area, y, l);
            if let Some(id) = link {
                self.links.insert(area.y + y, id);
            }
        }

        let foot = |text: String| Line::styled(text, DIM);
        let Some(to) = to else {
            put(f, area, area.height - 1, foot("esc back".into()));
            return;
        };
        let (title, hint) = match &to {
            To::Agent(n) if card.who.as_ref().is_some_and(|w| w.needs_you) => (format!(" to {n} "), format!("Answer {n}")),
            To::Agent(n) => (format!(" to {n} "), format!("Message {n}")),
            To::New(h) if card.kind == Kind::Project => (format!(" have a new {} agent lead it ", label(h)), "What should it start with?".to_string()),
            To::Leader(n) => (format!(" to {n}, who leads the team "), format!("Message {n}")),
            To::New(h) => (format!(" start a new {} agent on this ", label(h)), "What should it do?".to_string()),
        };
        let input = Rect {
            y: area.y + area.height - 1 - input_height,
            height: input_height,
            ..area
        };
        let text: Vec<Line> = if draft.is_empty() {
            vec![Line::styled(format!("{}{hint}", if self.is_open { "▏" } else { "" }), DIM)]
        } else {
            typed.into_iter().map(Line::raw).collect()
        };
        let border = if self.is_open { Style::new().fg(TEAL) } else { DIM };
        f.render_widget(
            Paragraph::new(text).block(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .border_style(border)
                    .title(Span::styled(title, if self.is_open { BOLD } else { DIM }))
                    .padding(ratatui::widgets::Padding::horizontal(1)),
            ),
            input,
        );
        let line = match &self.notice {
            Some((n, is_error)) if self.is_open => Line::styled(n.clone(), if *is_error { Style::new().fg(AMBER) } else { Style::new().fg(TEAL) }),
            _ if !self.is_open => foot("⏎ to write".into()),
            _ => {
                let verb = if matches!(to, To::New(_)) { "start" } else { "send" };
                let tab = if self.recipients(&card).len() > 1 { " · tab someone else" } else { "" };
                foot(format!("⏎ {verb}{tab} · ^J new line · esc back"))
            }
        };
        put(f, area, area.height - 1, line);
    }

    fn tasks(&self, card: &Card, width: usize) -> Vec<(Option<String>, Line<'static>)> {
        let Some(d) = self.detail.as_ref().filter(|d| d.id == card.id) else {
            return Vec::new();
        };
        if d.tasks.is_empty() {
            return vec![(None, Line::styled("No tasks yet. Ask the agent leading this to plan them.", DIM))];
        }
        let mut out = Vec::new();
        for t in &d.tasks {
            // The board knows who is on it; what is long finished isn't there.
            let lines = self.cards().find(|c| c.id == t.id).map_or_else(
                || {
                    let glyph = if t.is_done { "✓ " } else { "○ " };
                    vec![Line::styled(
                        format!("  {glyph}{}", fit(split_reference(&t.title).1, width.saturating_sub(4))),
                        DIM,
                    )]
                },
                |c| card_lines(c, width, false),
            );
            let is_known = self.cards().any(|c| c.id == t.id);
            out.extend(lines.into_iter().map(|l| (is_known.then(|| t.id.clone()), l)));
        }
        out
    }

    fn docs(&self, card: &Card, width: usize) -> Vec<Line<'static>> {
        let Some(d) = self.detail.as_ref().filter(|d| d.id == card.id) else {
            return Vec::new();
        };
        if d.docs.is_empty() {
            return vec![Line::styled("No documents yet. The agents write them as they go: a plan, decisions.", DIM)];
        }
        let mut out = Vec::new();
        for doc in &d.docs {
            out.push(Line::from(vec![
                Span::styled(doc.name.clone(), BOLD),
                Span::styled(format!("  {}", doc.by), DIM),
            ]));
            out.extend(wrap(doc.content.trim(), width).into_iter().map(Line::raw));
            out.push(Line::raw(""));
        }
        out
    }

    /// What the card is about, what has happened, and the messages with whoever
    /// the box writes to.
    fn log(&self, card: &Card, to: Option<&To>, width: usize) -> Vec<Line<'static>> {
        let mut out = Vec::new();
        let entry = |out: &mut Vec<Line<'static>>, who: Span<'static>, at: &str, body: &str| {
            out.push(Line::from(vec![who, Span::styled(format!("  {at}"), DIM)]));
            out.extend(wrap(body, width).into_iter().map(Line::raw));
            out.push(Line::raw(""));
        };
        if let Some(d) = self.detail.as_ref().filter(|d| d.id == card.id) {
            if !d.about.trim().is_empty() {
                out.extend(wrap(d.about.trim(), width).into_iter().map(Line::raw));
                out.push(Line::raw(""));
            }
            for crate::board::Noted { at, text, .. } in &d.log {
                let mut lines = wrap(text, width.saturating_sub(10)).into_iter();
                out.push(Line::from(vec![
                    Span::styled(format!("{at:<9} "), DIM),
                    Span::raw(lines.next().unwrap_or_default()),
                ]));
                out.extend(lines.map(|l| Line::raw(format!("{}{l}", " ".repeat(10)))));
            }
            if !d.log.is_empty() {
                out.push(Line::raw(""));
            }
        }
        if let Some(To::Agent(peer) | To::Leader(peer)) = to {
            let talk: Vec<&Message> = self.messages.iter().filter(|m| m.peer == *peer).collect();
            if !talk.is_empty() {
                out.push(Line::styled(format!("Messages with {peer}, as {}", self.me), DIM));
            }
            for m in talk {
                let who = if m.is_mine { "You".to_string() } else { peer.clone() };
                entry(&mut out, Span::styled(who, BOLD), &m.at, &m.body);
            }
        }
        out
    }
}

fn label(h: &str) -> &str {
    if h == "claude" {
        "Claude Code"
    } else {
        harness(h)
    }
}

fn bar(is_selected: bool) -> Span<'static> {
    Span::styled(if is_selected { "▌ " } else { "  " }, Style::new().fg(TEAL))
}

fn state(w: &Who) -> Span<'static> {
    if w.needs_you {
        Span::styled("◆ needs you", BOLD.fg(AMBER))
    } else if w.is_working {
        Span::styled("● working", Style::new().fg(TEAL))
    } else if w.is_live {
        Span::styled(format!("○ idle {}", w.ago), DIM)
    } else {
        Span::styled("○ not running", DIM)
    }
}

fn fit(text: &str, width: usize) -> String {
    if Span::raw(text).width() <= width {
        return text.to_string();
    }
    let mut out = String::new();
    for c in text.chars() {
        if Span::raw(format!("{out}{c}…")).width() > width {
            break;
        }
        out.push(c);
    }
    format!("{}…", out.trim_end())
}

fn card_lines(c: &Card, width: usize, is_selected: bool) -> Vec<Line<'static>> {
    let live = c.who.as_ref().filter(|w| w.is_live);
    let glyph = match c.lane {
        Lane::NeedsYou => Span::styled("◆ ", Style::new().fg(AMBER)),
        Lane::Projects => Span::styled("◈ ", if live.is_some() { Style::new().fg(TEAL) } else { DIM }),
        Lane::Teams => Span::raw("✦ "),
        Lane::Working if live.is_some_and(|w| w.is_working) => Span::styled("● ", Style::new().fg(TEAL)),
        Lane::Working => Span::raw("◐ "),
        Lane::LeftUnfinished => Span::styled("◐ ", DIM),
        Lane::Ready => Span::raw("○ "),
        Lane::Blocked => Span::styled("⊘ ", DIM),
        Lane::Done => Span::styled("✓ ", DIM),
    };
    let right = match c.lane {
        Lane::Projects if c.total == 0 => "no tasks yet".into(),
        Lane::Teams | Lane::Projects if c.total > 0 => {
            let filled = c.done * 8 / c.total;
            format!("{}{} {}/{}", "█".repeat(filled), "░".repeat(8 - filled), c.done, c.total)
        }
        Lane::Teams | Lane::Projects => "planning".into(),
        Lane::Ready => c.priority.map_or_else(String::new, |p| format!("P{p}")),
        Lane::Blocked => format!(
            "waits for {}{}",
            c.waits_for.first().map_or("", String::as_str),
            if c.waits_for.len() > 1 { " +" } else { "" }
        ),
        _ => c.ago.clone(),
    };
    let room = width.saturating_sub(5 + Span::raw(right.as_str()).width());
    let title = fit(split_reference(&c.title).1, room);
    let gap = room.saturating_sub(Span::raw(title.as_str()).width()) + 1;
    let is_loud = matches!(c.lane, Lane::NeedsYou | Lane::Projects | Lane::Teams | Lane::Working);
    let style = match (is_selected || is_loud, c.lane) {
        (true, _) => BOLD,
        (_, Lane::Done | Lane::LeftUnfinished | Lane::Blocked) => DIM,
        _ => Style::new(),
    };
    let mut out = vec![Line::from(vec![
        bar(is_selected),
        glyph,
        Span::styled(title, style),
        Span::raw(" ".repeat(gap)),
        Span::styled(right, DIM),
    ])];
    if !is_loud {
        return out;
    }
    if let Some(w) = &c.who {
        let role = if matches!(c.kind, Kind::Team | Kind::Project) { "led by " } else { "" };
        let detail = format!("{role}{} · {}", w.name, if w.is_live { harness(&w.harness) } else { "not running" });
        out.push(Line::from(vec![
            bar(is_selected),
            Span::raw("  "),
            Span::styled(fit(&detail, width.saturating_sub(4)), DIM),
        ]));
        let doing = match &w.question {
            Some(q) if w.needs_you => q.as_str(),
            _ if w.needs_you => "Stopped on a question for you.",
            _ => w.summary.lines().next().unwrap_or_default(),
        };
        if !doing.is_empty() {
            out.push(Line::from(vec![
                bar(is_selected),
                Span::raw("  "),
                Span::raw(fit(doing, width.saturating_sub(4))),
            ]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn who(name: &str, is_working: bool) -> Who {
        Who {
            name: name.into(),
            harness: "codex".into(),
            is_live: true,
            is_working,
            ago: "4m".into(),
            summary: "Two tests still fail.".into(),
            ..Who::default()
        }
    }

    fn card(id: &str, lane: Lane, title: &str) -> Card {
        Card {
            id: id.into(),
            kind: Kind::Pearl,
            lane,
            title: title.into(),
            priority: Some(2),
            who: None,
            project: None,
            team: None,
            leader: None,
            led_on: None,
            helpers: Vec::new(),
            waits_for: vec![],
            ago: "5m".into(),
            active_at: 0,
            done: 0,
            total: 0,
        }
    }

    fn app() -> App {
        let mut a = App::new("me".into(), vec!["claude", "codex"]);
        let mut cards = vec![
            Card {
                who: Some(Who {
                    needs_you: true,
                    ..who("cy", false)
                }),
                ..card("th-ask", Lane::NeedsYou, "Rename the table")
            },
            Card {
                kind: Kind::Team,
                priority: None,
                who: Some(who("lead", false)),
                leader: Some("lead".into()),
                led_on: None,
                helpers: Vec::new(),
                done: 1,
                total: 4,
                ..card("team-1", Lane::Teams, "Ship the login fix")
            },
            Card {
                who: Some(who("bob", true)),
                leader: Some("lead".into()),
                led_on: None,
                helpers: Vec::new(),
                ..card("th-login", Lane::Working, "Fix login redirect")
            },
        ];
        cards.extend((0..12).map(|i| card(&format!("th-r{i}"), Lane::Ready, &format!("Ready number {i}"))));
        cards.push(Card {
            waits_for: vec!["th-r1".into()],
            ..card("th-wait", Lane::Blocked, "Write the docs")
        });
        cards.push(card("th-done", Lane::Done, "Old thing"));
        a.update(Update::Board(
            Board {
                project: "smooth".into(),
                cards,
            },
            vec![Message {
                seq: 1,
                id: "m".into(),
                peer: "bob".into(),
                is_mine: false,
                body: "On it".into(),
                at: "2:00 PM".into(),
                time: Utc::now(),
            }],
        ));
        a
    }

    fn screen(a: &mut App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| a.draw(f)).unwrap();
        let b = t.backend().buffer().clone();
        (0..h).map(|y| (0..w).map(|x| b[(x, y)].symbol()).collect::<String>() + "\n").collect()
    }

    fn press(a: &mut App, code: KeyCode) -> Option<Job> {
        a.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn ctrl(a: &mut App, c: char) -> Option<Job> {
        a.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
    }

    fn type_text(a: &mut App, s: &str) {
        for c in s.chars() {
            press(a, KeyCode::Char(c));
        }
    }

    #[test]
    fn the_list_puts_what_needs_you_first_and_cuts_long_lanes() {
        let mut a = app();
        let s = screen(&mut a, 80, 40);
        let at = |t: &str| s.find(t).unwrap_or_else(|| panic!("missing {t:?} in\n{s}"));
        assert!(at("Needs you") < at("Teams") && at("Teams") < at("In progress") && at("In progress") < at("Ready to start"));
        for want in [
            "1 needs you",
            "██░░░░░░ 1/4",
            "led by lead",
            "● Fix login redirect",
            "Two tests still fail.",
            "… 4 more",
            "waits for th-r1",
            "✓ Old thing",
        ] {
            at(want);
        }
        assert!(!s.contains("Ready number 9"));
        a.selected = Some(Row::More(Lane::Ready));
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.selected, Some(Row::Card("th-r8".into())));
        assert!(!a.is_open && screen(&mut a, 80, 40).contains("Ready number 11"));
    }

    #[test]
    fn a_message_goes_to_the_agent_then_the_leader_then_a_new_agent() {
        let mut a = app();
        a.open(Row::Card("th-login".into()));
        let s = screen(&mut a, 80, 30);
        assert!(s.contains("to bob") && s.contains("On it") && s.contains("● working"), "{s}");
        type_text(&mut a, "how far?");
        let Some(Job::Send { to, body }) = press(&mut a, KeyCode::Enter) else {
            panic!()
        };
        assert_eq!((to.as_str(), body.as_str()), ("bob", "About pearl th-login (Fix login redirect): how far?"));
        press(&mut a, KeyCode::Tab);
        assert!(screen(&mut a, 80, 30).contains("to lead, who leads the team"));
        press(&mut a, KeyCode::Tab);
        press(&mut a, KeyCode::Tab);
        a.notice = None;
        let s = screen(&mut a, 80, 30);
        assert!(s.contains("start a new Codex agent on this") && s.contains("⏎ start"), "{s}");
        assert!(press(&mut a, KeyCode::Enter).is_none(), "an empty box starts nothing");
        type_text(&mut a, "take over");
        let Some(Job::Start { card, seat, said }) = press(&mut a, KeyCode::Enter) else {
            panic!()
        };
        assert_eq!((card.id.as_str(), seat.unwrap().on.as_str(), said.as_str()), ("th-login", "codex", "take over"));
        assert_eq!(a.to(&card), Some(To::Agent("bob".into())));
    }

    #[test]
    fn a_team_card_talks_to_its_leader_and_a_done_one_to_nobody() {
        let mut a = app();
        a.open(Row::Card("team-1".into()));
        type_text(&mut a, "add tests");
        let Some(Job::Send { to, body }) = press(&mut a, KeyCode::Enter) else {
            panic!()
        };
        assert_eq!((to.as_str(), body.as_str()), ("lead", "add tests"));
        a.open(Row::Card("th-done".into()));
        type_text(&mut a, "hm");
        assert!(press(&mut a, KeyCode::Enter).is_none());
        screen(&mut a, 80, 30);
    }

    #[test]
    fn typing_searches_and_ctrl_n_adds_a_pearl() {
        let mut a = app();
        assert!(ctrl(&mut a, 'n').is_none());
        type_text(&mut a, "bob");
        assert_eq!(a.list(), [Row::Card("th-login".into())]);
        type_text(&mut a, " new thing");
        assert!(screen(&mut a, 80, 24).contains("Nothing matches"));
        let Some(Job::Create { title, is_project }) = ctrl(&mut a, 'n') else {
            panic!()
        };
        assert_eq!((title.as_str(), is_project), ("bob new thing", false));
        assert!(a.search.is_empty());
    }

    #[test]
    fn a_wide_window_shows_both_and_the_mouse_works() {
        let mut a = app();
        a.update(Update::Detail(Detail {
            id: "th-login".into(),
            about: "Safari drops the cookie.".into(),
            log: vec![crate::board::Noted {
                time: Utc::now(),
                at: "Dec 1".into(),
                text: "Moved to in progress".into(),
            }],
            ..Detail::default()
        }));
        let s = screen(&mut a, 140, 40);
        let y = u16::try_from(s.lines().position(|l| l.contains("Fix login redirect")).unwrap()).unwrap();
        a.click(5, y);
        let s = screen(&mut a, 140, 40);
        assert!(
            a.is_open && s.contains("Safari drops the cookie.") && s.contains("Dec 1") && s.contains("Rename the table"),
            "{s}"
        );
        let y = u16::try_from(s.lines().position(|l| l.contains("Rename the table")).unwrap()).unwrap();
        a.click(5, y);
        let s = screen(&mut a, 140, 40);
        assert!(s.contains("It has a question on its screen"), "{s}");
        ctrl(&mut a, 'o');
        assert_eq!(a.next, Some(Next::Open("cy".into())));
    }

    #[test]
    fn a_project_shows_its_chat_tasks_and_documents() {
        let mut a = app();
        let mut b = a.board.clone().unwrap();
        b.cards.push(Card {
            kind: Kind::Project,
            priority: None,
            who: Some(Who {
                needs_you: true,
                question: Some("Redis or memory?".into()),
                ..who("lead", false)
            }),
            done: 1,
            total: 2,
            ..card("th-proj", Lane::NeedsYou, "Faster login")
        });
        a.update(Update::Board(b, vec![]));
        let task = |id: &str, title: &str, is_done| crate::board::Task {
            id: id.into(),
            title: title.into(),
            is_done,
        };
        a.update(Update::Detail(Detail {
            id: "th-proj".into(),
            about: "Under a second.".into(),
            log: vec![crate::board::Noted {
                time: Utc::now(),
                at: "Dec 1".into(),
                text: "lead: measured it".into(),
            }],
            tasks: vec![task("th-login", "Fix login redirect", false), task("th-gone", "Long finished", true)],
            docs: vec![crate::board::Doc {
                name: "plan".into(),
                by: "lead, Dec 1".into(),
                content: "First measure.\n".repeat(60),
            }],
        }));
        a.open(Row::Card("th-proj".into()));
        let s = screen(&mut a, 80, 30);
        for want in [
            "Redis or memory?",
            "[Chat]",
            "Tasks 1/2",
            "Docs 1",
            "Under a second.",
            "lead: measured it",
            "Answer lead",
        ] {
            assert!(s.contains(want), "missing {want:?} in\n{s}");
        }
        type_text(&mut a, "memory");
        press(&mut a, KeyCode::Right);
        let s = screen(&mut a, 80, 30);
        assert!(
            s.contains("● Fix login redirect") && s.contains("✓ Long finished") && s.contains("memory"),
            "{s}"
        );
        // A click on a tab, then on a task.
        let (y, x, _, _) = a.tabs[2];
        a.click(x, y);
        let s = screen(&mut a, 80, 30);
        assert!(s.contains("plan  lead, Dec 1"), "a document starts at its top\n{s}");
        press(&mut a, KeyCode::Left);
        screen(&mut a, 80, 30);
        let y = *a.links.iter().find(|(_, id)| *id == "th-login").unwrap().0;
        a.click(10, y);
        assert_eq!(a.on_show().as_deref(), Some("th-login"));
        a.open(Row::Card("th-proj".into()));
        let Some(Job::Send { to, body }) = press(&mut a, KeyCode::Enter) else {
            panic!()
        };
        assert_eq!((to.as_str(), body.as_str()), ("lead", "About project th-proj (Faster login): memory"));
        ctrl(&mut a, 't');
        assert_eq!(a.next, Some(Next::StartTeamFor("th-proj".into())));
    }

    #[test]
    fn an_open_card_survives_moving_lane_and_vanishing() {
        let mut a = app();
        a.open(Row::Card("th-login".into()));
        a.update(Update::Board(
            Board {
                project: "smooth".into(),
                cards: vec![card("th-login", Lane::Done, "Fix login redirect")],
            },
            vec![],
        ));
        assert!(a.is_open && screen(&mut a, 60, 20).contains("done today"));
        a.update(Update::Board(
            Board {
                project: "smooth".into(),
                cards: vec![],
            },
            vec![],
        ));
        assert!(!a.is_open);
        for (w, h) in [(1, 1), (30, 10), (31, 11), (112, 10), (200, 60)] {
            screen(&mut a, w, h);
            let mut b = app();
            for _ in 0..30 {
                press(&mut b, KeyCode::Down);
                screen(&mut b, w, h);
            }
            press(&mut b, KeyCode::Enter);
            screen(&mut b, w, h);
        }
    }
}
