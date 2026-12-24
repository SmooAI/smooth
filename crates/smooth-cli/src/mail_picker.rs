//! `th msg`: pick an agent by what it is doing, and talk to it.
//!
//! For any terminal. Claude Code and `OpenCode` can draw this inside themselves;
//! Codex can't, so there it runs in a split or a tmux popup.

use std::collections::HashMap;
use std::io::IsTerminal as _;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use anyhow::{bail, Result};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};
use ratatui::Frame;
use smooth_pearls::MessageKind;

use crate::mail_backend::Mail;
use crate::mail_roster::{roster, summarize, with_closed, Dirs, Entry, Roster};

pub const TEAL: Color = Color::Rgb(0x00, 0xa6, 0xa6);
/// Only for something that wants the reader: a reply they haven't seen.
pub const AMBER: Color = Color::Rgb(0xf4, 0x9f, 0x0a);
pub const DIM: Style = Style::new().add_modifier(Modifier::DIM);
pub const BOLD: Style = Style::new().add_modifier(Modifier::BOLD);
const REFRESH: Duration = Duration::from_secs(3);
/// Rows of the list view above the first agent.
const LIST_TOP: u16 = 4;

enum Update {
    Roster(Roster),
    Sent(String),
    Failed(String),
}

struct Outgoing {
    to: String,
    body: String,
}

/// What the person left the picker for.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    /// Open this agent's session.
    Open(String),
    StartTeam,
    /// Start a team for this project.
    StartTeamFor(String),
}

/// Run the picker until the person leaves it.
///
/// # Errors
/// Returns an error when there is no terminal to draw on.
pub fn run(me: String, is_agent: bool) -> Result<Option<Next>> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        bail!("`th msg` on its own opens a list you can click, so it needs a terminal. For scripts: th msg agents --json, th msg send <name> \"…\"");
    }
    let (updates_tx, updates) = std::sync::mpsc::channel();
    let (outbox, outgoing) = std::sync::mpsc::channel();
    let (name, tx) = (me.clone(), updates_tx);
    std::thread::spawn(move || worker(&name, is_agent, &tx, &outgoing));
    let name = me.clone();
    std::thread::spawn(move || summarizer(&name));

    let mut app = App::new(me);
    let mut terminal = ratatui::init();
    let _ = crossterm::execute!(std::io::stdout(), event::EnableMouseCapture, event::EnableBracketedPaste);
    let result = main_loop(&mut terminal, &mut app, &updates, &outbox);
    let _ = crossterm::execute!(std::io::stdout(), event::DisableMouseCapture, event::DisableBracketedPaste);
    ratatui::restore();
    result.map(|()| app.next)
}

fn main_loop(terminal: &mut ratatui::DefaultTerminal, app: &mut App, updates: &Receiver<Update>, outbox: &Sender<Outgoing>) -> Result<()> {
    while !app.is_done {
        while let Ok(u) = updates.try_recv() {
            app.update(u);
        }
        terminal.draw(|f| app.draw(f))?;
        if !event::poll(Duration::from_millis(200))? {
            continue;
        }
        let send = match event::read()? {
            Event::Key(k) if k.kind != KeyEventKind::Release => app.key(k),
            Event::Paste(text) => {
                app.insert(&text);
                None
            }
            Event::Mouse(m) => {
                match m.kind {
                    MouseEventKind::Down(MouseButton::Left) => app.click(m.row),
                    MouseEventKind::ScrollUp => app.scroll(-1),
                    MouseEventKind::ScrollDown => app.scroll(1),
                    _ => {}
                }
                None
            }
            _ => None,
        };
        if let Some(out) = send {
            let _ = outbox.send(out);
        }
    }
    Ok(())
}

/// Owns the mail store: refreshes the list, and sends what was typed.
fn worker(me: &str, is_agent: bool, updates: &Sender<Update>, outgoing: &Receiver<Outgoing>) {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
        return;
    };
    rt.block_on(async {
        let dirs = Dirs::real();
        let store = match Mail::open().await {
            Ok(s) => s,
            Err(e) => {
                let _ = updates.send(Update::Failed(format!("{e:#}")));
                return;
            }
        };
        loop {
            let update = with_closed(&store, me, &dirs)
                .await
                .map_or_else(|e| Update::Failed(format!("{e:#}")), Update::Roster);
            // A person reading their own mail here has read it. An agent's mail
            // is only read once the agent has seen it.
            if !is_agent && matches!(update, Update::Roster(_)) {
                let _ = store.ack_all(me).await;
            }
            if updates.send(update).is_err() {
                return;
            }
            match outgoing.recv_timeout(REFRESH) {
                Ok(Outgoing { to, body }) => {
                    let done = match store.send(me, &to, &body, MessageKind::Request, 0, None).await {
                        Ok(id) => Update::Sent(crate::mail_delivery::after_send(store.local(), &to, &id)),
                        Err(e) => Update::Failed(format!("{e:#}")),
                    };
                    let _ = updates.send(done);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    });
}

/// Fills in missing summaries while the list is open; the worker picks them up
/// from the cache. Stops at the first round that gets nowhere (no model, offline).
fn summarizer(me: &str) {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else {
        return;
    };
    rt.block_on(async {
        let dirs = Dirs::real();
        let Ok(store) = Mail::open().await else { return };
        while let Ok(mut r) = roster(&store, me, &dirs).await {
            let is_due = r.agents.iter().any(|a| a.needs_summary && !a.is_quiet);
            if is_due && summarize(&mut r, &dirs).await == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_secs(if is_due { 5 } else { 60 })).await;
        }
    });
}

struct App {
    me: String,
    roster: Option<Roster>,
    /// Newest message already looked at, per peer.
    seen: HashMap<String, i64>,
    search: String,
    /// The highlighted agent, by name: the list reorders as agents work.
    selected: Option<String>,
    show_quiet: bool,
    /// The agent whose conversation is open.
    peer: Option<String>,
    drafts: HashMap<String, String>,
    notice: Option<(String, bool)>,
    /// Lines scrolled up from the newest message.
    back: usize,
    /// Agent drawn at each screen row, for clicks.
    rows: HashMap<u16, String>,
    first: usize,
    is_done: bool,
    next: Option<Next>,
}

impl App {
    fn new(me: String) -> Self {
        Self {
            me,
            roster: None,
            seen: HashMap::new(),
            search: String::new(),
            selected: None,
            show_quiet: false,
            peer: None,
            drafts: HashMap::new(),
            notice: None,
            back: 0,
            rows: HashMap::new(),
            first: 0,
            is_done: false,
            next: None,
        }
    }

    fn update(&mut self, u: Update) {
        match u {
            Update::Roster(r) => {
                if self.roster.is_none() {
                    for m in &r.messages {
                        self.seen.insert(m.peer.clone(), m.seq);
                    }
                }
                self.roster = Some(r);
                self.mark_seen();
            }
            Update::Sent(note) => {
                let note = note.trim().trim_matches(['(', ')']).to_string();
                self.notice = Some((if note.is_empty() { "sent".into() } else { note }, false));
            }
            Update::Failed(e) => self.notice = Some((e, true)),
        }
    }

    fn mark_seen(&mut self) {
        if let (Some(peer), Some(r)) = (&self.peer, &self.roster) {
            if let Some(m) = r.messages.iter().rev().find(|m| m.peer == *peer) {
                self.seen.insert(peer.clone(), m.seq);
            }
        }
    }

    fn unseen(&self, name: &str) -> bool {
        self.roster
            .as_ref()
            .and_then(|r| r.messages.iter().rev().find(|m| m.peer == name && !m.is_mine))
            .is_some_and(|m| m.seq > self.seen.get(name).copied().unwrap_or(0))
    }

    fn shown(&self) -> Vec<&Entry> {
        let q = self.search.to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        let mut out: Vec<&Entry> = self
            .roster
            .iter()
            .flat_map(|r| &r.agents)
            .filter(|a| {
                let text = format!("{} {} {} {} {}", a.name, a.title, a.summary, a.place, a.harness).to_lowercase();
                // A search covers everyone, quiet or not.
                (self.show_quiet || !words.is_empty() || !a.is_quiet || self.unseen(&a.name)) && words.iter().all(|w| text.contains(w))
            })
            .collect();
        // Someone called alice comes before someone who mentions alice.
        out.sort_by_key(|a| {
            let name = format!("{} {}", a.name, a.title).to_lowercase();
            !words.iter().all(|w| name.contains(w))
        });
        out
    }

    fn position(&self, shown: &[&Entry]) -> usize {
        self.selected.as_ref().and_then(|s| shown.iter().position(|a| a.name == *s)).unwrap_or(0)
    }

    fn step(&mut self, by: isize) {
        let shown = self.shown();
        let at = self.position(&shown).saturating_add_signed(by).min(shown.len().saturating_sub(1));
        self.selected = shown.get(at).map(|a| a.name.clone());
    }

    fn scroll(&mut self, by: isize) {
        if self.peer.is_some() {
            self.back = self.back.saturating_add_signed(-by * 3);
        } else {
            self.step(by);
        }
    }

    fn open(&mut self, name: String) {
        self.selected = Some(name.clone());
        self.peer = Some(name);
        self.back = 0;
        self.notice = None;
        self.mark_seen();
    }

    fn click(&mut self, row: u16) {
        if self.peer.is_some() {
            if row == 0 {
                self.peer = None;
            }
        } else if let Some(name) = self.rows.get(&row).cloned() {
            self.open(name);
        }
    }

    fn field(&mut self) -> &mut String {
        match &self.peer {
            Some(p) => self.drafts.entry(p.clone()).or_default(),
            None => &mut self.search,
        }
    }

    fn insert(&mut self, text: &str) {
        let is_chat = self.peer.is_some();
        let clean: String = text.replace("\r\n", "\n").replace('\r', "\n");
        self.field().extend(clean.chars().filter(|c| !c.is_control() || (is_chat && *c == '\n')));
    }

    fn key(&mut self, k: KeyEvent) -> Option<Outgoing> {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Char('c' | 'd') if ctrl => self.is_done = true,
            KeyCode::Char('o') if ctrl => {
                let shown = self.shown();
                let pick = self.peer.clone().or_else(|| shown.get(self.position(&shown)).map(|a| a.name.clone()));
                self.is_done = pick.is_some();
                self.next = pick.map(Next::Open);
            }
            KeyCode::Char('t') if ctrl => {
                self.is_done = true;
                self.next = Some(Next::StartTeam);
            }
            KeyCode::Char('u') if ctrl => self.field().clear(),
            KeyCode::Char('n') if ctrl => self.scroll(1),
            KeyCode::Char('p') if ctrl => self.scroll(-1),
            KeyCode::Char('j') if ctrl => self.insert("\n"),
            KeyCode::Char(c) if !ctrl => self.insert(&c.to_string()),
            KeyCode::Backspace => {
                self.field().pop();
            }
            KeyCode::Up => self.scroll(-1),
            KeyCode::Down => self.scroll(1),
            KeyCode::PageUp => self.scroll(-5),
            KeyCode::PageDown => self.scroll(5),
            KeyCode::Tab if self.peer.is_none() => self.show_quiet = !self.show_quiet,
            KeyCode::Esc if self.peer.is_some() => self.peer = None,
            KeyCode::Esc if !self.search.is_empty() => self.search.clear(),
            KeyCode::Esc => self.is_done = true,
            KeyCode::Enter if k.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) => self.insert("\n"),
            KeyCode::Enter => return self.enter(),
            _ => {}
        }
        None
    }

    fn enter(&mut self) -> Option<Outgoing> {
        let Some(to) = self.peer.clone() else {
            let shown = self.shown();
            if let Some(name) = shown.get(self.position(&shown)).map(|a| a.name.clone()) {
                self.open(name);
            }
            return None;
        };
        let body = std::mem::take(self.field()).trim().to_string();
        if body.is_empty() {
            return None;
        }
        self.back = 0;
        self.notice = Some(("sending…".into(), false));
        Some(Outgoing { to, body })
    }

    // ── Drawing ────────────────────────────────────────────────────

    fn draw(&mut self, f: &mut Frame) {
        let area = f.area();
        let area = Rect {
            x: area.x + 1,
            width: area.width.saturating_sub(2),
            ..area
        };
        if area.width < 20 || area.height < 8 {
            f.render_widget(Paragraph::new("Make this window a little bigger."), area);
            return;
        }
        match self.peer.clone() {
            Some(p) => self.draw_chat(f, area, &p),
            None => self.draw_list(f, area),
        }
    }

    fn draw_list(&mut self, f: &mut Frame, area: Rect) {
        let width = usize::from(area.width);
        let shown = self.shown();
        let at = self.position(&shown);
        let working = shown.iter().filter(|a| a.is_working).count();
        let quiet = self.roster.iter().flat_map(|r| &r.agents).filter(|a| a.is_quiet).count();

        let mut head = vec![Span::styled("✉ Agents", BOLD.fg(TEAL)), Span::raw("  ")];
        head.push(Span::styled(
            if self.roster.is_none() {
                "looking…".into()
            } else {
                format!("{working} working · {} open", shown.iter().filter(|a| !a.is_closed).count())
            },
            DIM,
        ));
        let search = if self.search.is_empty() {
            Line::from(vec![Span::styled("› ", Style::new().fg(TEAL)), Span::styled("type to search", DIM)])
        } else {
            Line::from(vec![Span::styled("› ", Style::new().fg(TEAL)), Span::raw(self.search.clone()), Span::raw("▏")])
        };
        let rule = Line::styled("─".repeat(width), DIM);
        put(f, area, 0, Line::from(head));
        put(f, area, 1, search);
        put(f, area, 2, rule);

        let blocks: Vec<(String, Vec<Line<'static>>)> = shown
            .iter()
            .enumerate()
            .map(|(i, a)| (a.name.clone(), card(a, width, i == at, self.unseen(&a.name))))
            .collect();
        let is_empty = blocks.is_empty();
        let bottom = area.height - 2;
        // Keep the highlighted agent whole on screen.
        let mut first = self.first.min(at);
        let height = |from: usize| blocks.get(from..=at).map_or(0, |b| b.iter().map(|(_, l)| l.len() + 1).sum::<usize>());
        while first < at && height(first) > usize::from(bottom - LIST_TOP + 1) {
            first += 1;
        }
        self.first = first;
        self.rows.clear();
        let mut y = LIST_TOP - 1;
        for (name, lines) in blocks.into_iter().skip(first) {
            for l in lines {
                if y >= bottom {
                    break;
                }
                put(f, area, y, l);
                self.rows.insert(area.y + y, name.clone());
                y += 1;
            }
            y += 1;
        }
        if is_empty && self.roster.is_some() {
            let text = if self.search.is_empty() {
                "No other agents are running."
            } else {
                "Nobody matches that."
            };
            put(f, area, LIST_TOP, Line::styled(text, DIM));
        }
        let mut foot = String::from("⏎ message · ^O open · ^T start a team · esc close");
        if quiet > 0 && self.search.is_empty() {
            foot = format!("{foot} · tab {} {quiet} older", if self.show_quiet { "hide" } else { "show" });
        }
        let foot = match &self.notice {
            Some((n, true)) => Line::styled(n.clone(), Style::new().fg(AMBER)),
            _ => Line::styled(foot, DIM),
        };
        put(f, area, area.height - 1, foot);
    }

    fn draw_chat(&mut self, f: &mut Frame, area: Rect, peer: &str) {
        let width = usize::from(area.width);
        let entry = self.roster.iter().flat_map(|r| &r.agents).find(|a| a.name == peer);
        let mut top = vec![Line::styled("‹ all agents", Style::new().fg(TEAL))];
        if let Some(a) = entry {
            if !a.title.is_empty() {
                top.push(Line::styled(a.title.clone(), BOLD));
            }
            top.push(Line::from(vec![
                state(a),
                Span::styled(format!(" {} · {} · {}", a.name, a.place, harness(&a.harness)), DIM),
            ]));
            top.extend(wrap(&a.summary, width).into_iter().take(3).map(Line::raw));
        } else {
            top.push(Line::styled(peer.to_string(), BOLD));
            top.push(Line::styled("○ no longer running; it will get this when it is back", DIM));
        }
        top.push(Line::styled("─".repeat(width), DIM));

        let draft = self.drafts.get(peer).cloned().unwrap_or_default();
        let mut typed = wrap(&format!("{draft}▏"), width.saturating_sub(4));
        let input_rows = typed.len().clamp(1, 6);
        typed.drain(..typed.len() - input_rows);
        let input_height = u16::try_from(input_rows).unwrap_or(1) + 2;

        let mut log = Vec::new();
        for m in self.roster.iter().flat_map(|r| &r.messages).filter(|m| m.peer == peer) {
            let who = if m.is_mine {
                Span::styled("You", BOLD)
            } else {
                Span::styled(peer.to_string(), BOLD.fg(TEAL))
            };
            log.push(Line::from(vec![who, Span::styled(format!("  {}", m.at), DIM)]));
            log.extend(wrap(&m.body, width).into_iter().map(Line::raw));
            log.push(Line::raw(""));
        }
        if log.is_empty() {
            log.push(Line::styled("No messages yet.", DIM));
        }

        let top_height = u16::try_from(top.len()).unwrap_or(0).min(area.height.saturating_sub(input_height + 2));
        for (y, l) in (0..top_height).zip(top) {
            put(f, area, y, l);
        }
        let room = usize::from(area.height.saturating_sub(top_height + input_height + 1));
        self.back = self.back.min(log.len().saturating_sub(room));
        let end = log.len() - self.back;
        for (y, l) in (top_height..).zip(log[end.saturating_sub(room)..end].iter().cloned()) {
            put(f, area, y, l);
        }
        let input = Rect {
            y: area.y + area.height - 1 - input_height,
            height: input_height,
            ..area
        };
        let text: Vec<Line> = if draft.is_empty() {
            vec![Line::styled(format!("▏Message {peer}"), DIM)]
        } else {
            typed.into_iter().map(Line::raw).collect()
        };
        f.render_widget(
            Paragraph::new(text).block(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .border_style(Style::new().fg(TEAL))
                    .padding(ratatui::widgets::Padding::horizontal(1)),
            ),
            input,
        );
        let foot = match &self.notice {
            Some((n, is_error)) => Line::styled(n.clone(), Style::new().fg(if *is_error { AMBER } else { TEAL })),
            None => Line::styled(format!("⏎ send · ⇧⏎ or ^J new line · esc back · sending as {}", self.me), DIM),
        };
        put(f, area, area.height - 1, foot);
    }
}

pub fn put(f: &mut Frame, area: Rect, y: u16, line: Line<'static>) {
    if y < area.height {
        f.render_widget(
            line,
            Rect {
                y: area.y + y,
                height: 1,
                ..area
            },
        );
    }
}

pub fn harness(h: &str) -> &str {
    match h {
        "claude-code" => "Claude Code",
        "codex" => "Codex",
        "opencode" => "OpenCode",
        "antigravity" => "Antigravity",
        other => other,
    }
}

fn state(a: &Entry) -> Span<'static> {
    if a.is_working {
        Span::styled("● working", Style::new().fg(TEAL))
    } else if a.is_closed {
        Span::styled(format!("○ closed {}", a.ago), DIM)
    } else {
        Span::styled(format!("○ idle {}", a.ago), DIM)
    }
}

fn card(a: &Entry, width: usize, is_selected: bool, is_unseen: bool) -> Vec<Line<'static>> {
    let bar = || Span::styled(if is_selected { "▌ " } else { "  " }, Style::new().fg(TEAL));
    let dot = if is_unseen {
        Span::styled("✉ ", Style::new().fg(AMBER))
    } else if a.is_working {
        Span::styled("● ", Style::new().fg(TEAL))
    } else {
        Span::styled("○ ", DIM)
    };
    let right = if is_unseen {
        "replied".to_string()
    } else if a.is_working {
        "working".into()
    } else if a.is_closed {
        format!("closed {}", a.ago)
    } else {
        a.ago.clone()
    };
    let room = width.saturating_sub(6 + right.chars().count());
    let title = if a.title.is_empty() { &a.name } else { &a.title };
    let title = wrap(title, room).into_iter().next().unwrap_or_default();
    let gap = room.saturating_sub(Span::raw(title.as_str()).width()) + 2;
    let mut out = vec![Line::from(vec![
        bar(),
        dot,
        Span::styled(title, BOLD),
        Span::raw(" ".repeat(gap)),
        Span::styled(right, if is_unseen { Style::new().fg(AMBER) } else { DIM }),
    ])];
    let detail = format!("{} · {} · {}", a.name, a.place, harness(&a.harness));
    let detail = wrap(&detail, width.saturating_sub(4)).into_iter().next().unwrap_or_default();
    out.push(Line::from(vec![bar(), Span::raw("  "), Span::styled(detail, DIM)]));
    let mut lines = wrap(&a.summary, width.saturating_sub(4));
    if lines.len() > 2 {
        lines.truncate(2);
        lines[1].push('…');
    }
    out.extend(
        lines
            .into_iter()
            .filter(|l| !l.is_empty())
            .map(|l| Line::from(vec![bar(), Span::raw("  "), Span::raw(l)])),
    );
    out
}

/// Break text at spaces to fit `width` columns, keeping its own line breaks.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let cols = |s: &str| Span::raw(s).width();
    let mut out = Vec::new();
    for raw in text.lines() {
        // Tabs and escape codes would throw off the columns.
        let raw: String = raw.replace('\t', "    ").chars().filter(|c| !c.is_control()).collect();
        let mut line = String::new();
        for word in raw.split_inclusive(' ') {
            if !line.is_empty() && cols(&line) + cols(word.trim_end()) > width {
                out.push(std::mem::take(&mut line).trim_end().to_string());
            }
            for c in word.chars() {
                if cols(&line) + cols(c.encode_utf8(&mut [0; 4])) > width && c != ' ' {
                    out.push(std::mem::take(&mut line));
                }
                line.push(c);
            }
        }
        out.push(line.trim_end().to_string());
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail_roster::Line as Message;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn entry(name: &str, title: &str, summary: &str) -> Entry {
        Entry {
            name: name.into(),
            title: title.into(),
            summary: summary.into(),
            harness: "codex".into(),
            place: "smooth".into(),
            ago: "5m".into(),
            ..Entry::default()
        }
    }

    fn message(seq: i64, peer: &str, is_mine: bool, body: &str) -> Message {
        Message {
            seq,
            id: format!("m{seq}"),
            peer: peer.into(),
            is_mine,
            body: body.into(),
            at: "2:00 PM".into(),
            time: chrono::Utc::now(),
        }
    }

    fn app(messages: Vec<Message>) -> App {
        let mut a = App::new("me@host".into());
        let mut old = entry("old", "Ancient work", "");
        old.is_quiet = true;
        a.update(Update::Roster(Roster {
            me: "me@host".into(),
            agents: vec![entry("bob", "Fix login", "Two tests still fail."), entry("al", "Write docs", "Done."), old],
            messages,
        }));
        a
    }

    fn screen(a: &mut App) -> String {
        let mut t = Terminal::new(TestBackend::new(70, 24)).unwrap();
        t.draw(|f| a.draw(f)).unwrap();
        let b = t.backend().buffer().clone();
        (0..24).map(|y| (0..70).map(|x| b[(x, y)].symbol()).collect::<String>() + "\n").collect()
    }

    fn press(a: &mut App, code: KeyCode) -> Option<Outgoing> {
        a.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn type_text(a: &mut App, s: &str) {
        for c in s.chars() {
            press(a, KeyCode::Char(c));
        }
    }

    #[test]
    fn ctrl_o_leaves_to_open_the_highlighted_agent() {
        let ctrl_o = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL);
        let mut a = app(vec![]);
        press(&mut a, KeyCode::Down);
        a.key(ctrl_o);
        assert!(a.is_done && a.next == Some(Next::Open("al".into())));
        let mut a = app(vec![]);
        type_text(&mut a, "nobody at all");
        a.key(ctrl_o);
        assert!(!a.is_done && a.next.is_none());
        a.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL));
        assert!(a.is_done && a.next == Some(Next::StartTeam));
    }

    #[test]
    fn the_list_says_what_each_agent_is_doing() {
        let mut a = app(vec![]);
        let s = screen(&mut a);
        for want in [
            "Fix login",
            "Two tests still fail.",
            "bob · smooth · Codex",
            "Write docs",
            "^O open",
            "tab show 1 older",
        ] {
            assert!(s.contains(want), "missing {want:?} in\n{s}");
        }
        assert!(!s.contains("Ancient work"));
        press(&mut a, KeyCode::Tab);
        assert!(screen(&mut a).contains("Ancient work"));
    }

    #[test]
    fn searching_by_what_it_does_then_enter_then_send() {
        let mut a = app(vec![]);
        type_text(&mut a, "docs write");
        assert!(press(&mut a, KeyCode::Enter).is_none());
        assert_eq!(a.peer.as_deref(), Some("al"), "words match in any order");
        type_text(&mut a, "hi there");
        let out = press(&mut a, KeyCode::Enter).unwrap();
        assert_eq!((out.to.as_str(), out.body.as_str()), ("al", "hi there"));
        assert!(press(&mut a, KeyCode::Enter).is_none(), "an empty box sends nothing");
        press(&mut a, KeyCode::Esc);
        assert!(a.peer.is_none() && !a.is_done);
    }

    #[test]
    fn a_name_match_comes_before_a_mention() {
        let mut a = app(vec![]);
        a.roster.as_mut().unwrap().agents = vec![entry("bob", "Claim a name", "Waiting on alice"), entry("alice", "Email", "Idle")];
        type_text(&mut a, "alice");
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.peer.as_deref(), Some("alice"));
    }

    #[test]
    fn a_click_opens_the_agent_under_it() {
        let mut a = app(vec![]);
        let s = screen(&mut a);
        let row = s.lines().position(|l| l.contains("Write docs")).unwrap();
        a.click(u16::try_from(row).unwrap() + 1);
        assert_eq!(a.peer.as_deref(), Some("al"));
        a.click(0);
        assert!(a.peer.is_none(), "the top line goes back");
    }

    #[test]
    fn a_new_reply_is_marked_until_it_is_opened() {
        let mut a = app(vec![message(1, "bob", false, "old news")]);
        assert!(!a.unseen("bob"), "mail from before the list opened is not new");
        let Some(mut r) = a.roster.take() else { panic!() };
        r.messages.push(message(2, "bob", false, "fixed it"));
        a.roster = Some(r);
        assert!(screen(&mut a).contains("replied"));
        a.open("bob".into());
        assert!(screen(&mut a).contains("fixed it") && !a.unseen("bob"));
    }

    #[test]
    fn a_draft_waits_while_you_look_elsewhere() {
        let mut a = app(vec![]);
        a.open("bob".into());
        type_text(&mut a, "half a thou");
        press(&mut a, KeyCode::Esc);
        a.open("al".into());
        assert!(!screen(&mut a).contains("half a thou"));
        press(&mut a, KeyCode::Esc);
        a.open("bob".into());
        assert!(screen(&mut a).contains("half a thou"));
    }

    #[test]
    fn a_long_conversation_shows_its_end_and_scrolls_back() {
        let mut a = app((1..40).map(|i| message(i, "bob", true, &format!("message {i}."))).collect());
        a.open("bob".into());
        assert!(screen(&mut a).contains("message 39."));
        a.scroll(-1000);
        assert!(screen(&mut a).contains("message 1."));
    }

    #[test]
    fn tiny_windows_do_not_panic() {
        for (w, h) in [(1, 1), (22, 8), (30, 9), (200, 5)] {
            let mut a = app(vec![message(1, "bob", true, &"long ".repeat(200))]);
            for _ in 0..2 {
                Terminal::new(TestBackend::new(w, h)).unwrap().draw(|f| a.draw(f)).unwrap();
                a.open("bob".into());
            }
        }
    }

    #[test]
    fn wrapping_counts_columns_and_keeps_line_breaks() {
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("a\n\nb", 9), ["a", "", "b"]);
        assert_eq!(wrap("abcdefgh", 3), ["abc", "def", "gh"]);
        assert_eq!(wrap("日本語", 4), ["日本", "語"]);
        assert_eq!(wrap("x\u{1b}[2Jy", 9), ["x[2Jy"]);
    }
}
