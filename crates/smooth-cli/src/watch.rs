//! An agent that runs in a window th can't reach: drawn from its log instead,
//! with a line to write to it, and a way to move it here.
//!
//! This runs in a terminal like any other, so the Mac app and the phone show it
//! where they show an agent's own terminal.

use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use smooth_code::theme;
use smooth_pearls::mail_store::{AgentStatus, MailStore};

use crate::agent_session;
use crate::agent_terminal::Window;
use crate::mail_picker::wrap;
use crate::mail_roster::{transcript, By, Dirs, Transcript};

const REFRESH: Duration = Duration::from_millis(1000);
/// The wheel moves this many lines.
const STEP: usize = 3;

/// Returns the agent's terminal once it has one of its own, or `None` when the
/// person leaves.
pub fn run(store: &MailStore, name: &str, window: Window) -> Result<Option<String>> {
    let harness = store.get_agent(name)?.map(|a| a.harness).unwrap_or_default();
    let mut app = App::new(name, &harness, window);
    let mut terminal = ratatui::init();
    let _ = crossterm::execute!(std::io::stdout(), event::EnableMouseCapture, event::EnableBracketedPaste);
    let result = main_loop(&mut terminal, &mut app, store);
    let _ = crossterm::execute!(std::io::stdout(), event::DisableMouseCapture, event::DisableBracketedPaste);
    ratatui::restore();
    result
}

fn main_loop(terminal: &mut ratatui::DefaultTerminal, app: &mut App, store: &MailStore) -> Result<Option<String>> {
    let dirs = Dirs::real();
    let me = crate::mail::resolve_handle();
    let mut looked: Option<Instant> = None;
    loop {
        if looked.is_none_or(|at| at.elapsed() >= REFRESH) {
            looked = Some(Instant::now());
            // Another device may have moved it.
            if let Some(t) = agent_session::own_terminal(store, &app.name) {
                return Ok(Some(t));
            }
            if let Some(session) = store.session_of(&app.name)? {
                if let Some(log) = transcript(&dirs, &app.harness, &session) {
                    app.log = log;
                }
            }
            store.reap()?;
            app.is_closed = store.get_agent(&app.name)?.is_some_and(|a| a.status == AgentStatus::Offline);
            app.log.is_working &= !app.is_closed;
            if matches!(app.ask, Ask::Waiting) && !app.log.is_working {
                app.ask = Ask::Moving;
            }
        }
        terminal.draw(|f| app.draw(f))?;
        if matches!(app.ask, Ask::Moving) {
            match agent_session::take_over(store, &app.name) {
                Ok(t) => return Ok(Some(t)),
                Err(e) => {
                    app.ask = Ask::Nothing;
                    app.note = Some(format!("{e:#}"));
                }
            }
            continue;
        }
        if !event::poll(Duration::from_millis(200))? {
            continue;
        }
        let act = match event::read()? {
            Event::Key(k) if k.kind != KeyEventKind::Release => app.key(k),
            Event::Paste(text) => {
                app.insert(&text);
                Act::Nothing
            }
            Event::Mouse(m) => match m.kind {
                MouseEventKind::Down(MouseButton::Left) => app.click(m.column, m.row),
                MouseEventKind::ScrollUp => app.scroll(true, STEP),
                MouseEventKind::ScrollDown => app.scroll(false, STEP),
                _ => Act::Nothing,
            },
            _ => Act::Nothing,
        };
        match act {
            Act::Nothing => {}
            Act::Leave => return Ok(None),
            Act::Send(body) => {
                app.note = Some(match store.send_from_user(&me, &app.name, &body) {
                    Ok(_) => {
                        app.sent.push((app.log.said.len(), body));
                        if app.log.is_working {
                            "Sent. It reads it after the step it is on."
                        } else {
                            "Sent."
                        }
                        .into()
                    }
                    Err(e) => format!("Not sent: {e:#}"),
                });
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Act {
    Nothing,
    Leave,
    Send(String),
}

/// Where moving it here stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    Nothing,
    Sure,
    /// For the end of its turn.
    Waiting,
    Moving,
}

struct App {
    name: String,
    harness: String,
    window: Window,
    log: Transcript,
    /// What was written here, and after how much of the log. The log has it as
    /// mail, if at all.
    sent: Vec<(usize, String)>,
    is_closed: bool,
    typed: String,
    note: Option<String>,
    ask: Ask,
    /// Lines scrolled up from the newest.
    back: usize,
    /// What a click on the bar does: columns, and the key it stands for.
    buttons: Vec<(Rect, KeyCode)>,
}

impl App {
    fn new(name: &str, harness: &str, window: Window) -> Self {
        Self {
            name: name.into(),
            harness: harness.into(),
            window,
            log: Transcript {
                said: Vec::new(),
                is_working: false,
            },
            sent: Vec::new(),
            is_closed: false,
            typed: String::new(),
            note: None,
            ask: Ask::Nothing,
            back: 0,
            buttons: Vec::new(),
        }
    }

    fn insert(&mut self, text: &str) {
        if self.ask == Ask::Nothing {
            self.typed.push_str(&text.replace("\r\n", "\n").replace('\r', "\n"));
            self.note = None;
        }
    }

    fn scroll(&mut self, up: bool, lines: usize) -> Act {
        self.back = if up { self.back + lines } else { self.back.saturating_sub(lines) };
        Act::Nothing
    }

    fn click(&mut self, x: u16, y: u16) -> Act {
        // A finger is less exact than a mouse, and the line above does nothing.
        let at = |y: u16| self.buttons.iter().find(|(r, _)| r.contains((x, y).into())).map(|(_, k)| *k);
        let key = at(y).or_else(|| at(y.saturating_add(1)));
        key.map_or(Act::Nothing, |k| self.pressed(k))
    }

    fn key(&mut self, k: KeyEvent) -> Act {
        if k.modifiers.contains(KeyModifiers::CONTROL) {
            match k.code {
                KeyCode::Char('t') => return self.pressed(KeyCode::F(2)),
                KeyCode::Char('u') => self.typed.clear(),
                // In an app's own window there is nowhere to go back to.
                KeyCode::Char('c' | '\\' | '4') if self.window == Window::Persons => return Act::Leave,
                KeyCode::Char('c') => self.typed.clear(),
                _ => {}
            }
            return Act::Nothing;
        }
        self.pressed(k.code)
    }

    /// `F2` stands for the button that asks to move it here.
    fn pressed(&mut self, key: KeyCode) -> Act {
        match (self.ask, key) {
            // Nothing is lost by it then.
            (Ask::Nothing, KeyCode::F(2)) if self.is_closed => self.ask = Ask::Moving,
            (Ask::Nothing, KeyCode::F(2)) => {
                self.ask = Ask::Sure;
                self.note = None;
            }
            (Ask::Sure, KeyCode::Enter) => self.ask = if self.log.is_working { Ask::Waiting } else { Ask::Moving },
            (Ask::Sure | Ask::Waiting, KeyCode::Char('n')) if self.log.is_working => self.ask = Ask::Moving,
            (Ask::Sure | Ask::Waiting, KeyCode::Esc) => self.ask = Ask::Nothing,
            (_, KeyCode::PageUp) => return self.scroll(true, 10),
            (_, KeyCode::PageDown) => return self.scroll(false, 10),
            (_, KeyCode::Up) => return self.scroll(true, 1),
            (_, KeyCode::Down) => return self.scroll(false, 1),
            (_, KeyCode::End) => self.back = 0,
            (Ask::Nothing, KeyCode::Char(c)) => self.insert(c.encode_utf8(&mut [0; 4])),
            (Ask::Nothing, KeyCode::Backspace) => {
                self.typed.pop();
            }
            (Ask::Nothing, KeyCode::Esc) => self.typed.clear(),
            (Ask::Nothing, KeyCode::Enter) => {
                let body = std::mem::take(&mut self.typed).trim().to_string();
                if !body.is_empty() {
                    self.back = 0;
                    return Act::Send(body);
                }
            }
            _ => {}
        }
        Act::Nothing
    }

    fn draw(&mut self, f: &mut Frame) {
        let width = usize::from(f.area().width);
        let typed = wrap(&format!("{}█", self.typed), width.saturating_sub(2));
        let typed = typed[typed.len().saturating_sub(5)..].to_vec();
        let ask = self.asked(width);
        let rows = |n: usize| Constraint::Length(u16::try_from(n).unwrap_or(1));
        let [head, body, note, bar, input] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(1),
            rows(ask.len()),
            Constraint::Length(1),
            rows(typed.len()),
        ])
        .areas(f.area());

        let state = match (self.is_closed, self.log.is_working) {
            (true, _) => ("✕ closed", theme::muted()),
            (_, true) => ("● working", theme::online()),
            _ => ("○ idle", theme::muted()),
        };
        let title = vec![
            Span::styled("Watching ", theme::muted()),
            Span::styled(self.name.clone(), theme::title()),
            Span::raw("  "),
            Span::styled(state.0, state.1),
        ];
        f.render_widget(Paragraph::new(Line::from(title)), head);

        let mut lines = self.lines(width);
        if lines.is_empty() {
            lines.push(Line::styled("Nothing said yet.", theme::muted()));
        }
        let room = usize::from(body.height);
        self.back = self.back.min(lines.len().saturating_sub(room));
        let end = lines.len() - self.back;
        f.render_widget(Paragraph::new(lines[end.saturating_sub(room)..end].to_vec()), body);

        f.render_widget(Paragraph::new(ask), note);
        self.draw_bar(f, bar);
        let mut said: Vec<Line> = Vec::new();
        for (i, l) in typed.into_iter().enumerate() {
            let mark = if i == 0 { "❯ " } else { "  " };
            said.push(Line::from(vec![Span::styled(mark, theme::user_accent()), Span::raw(l)]));
        }
        f.render_widget(Paragraph::new(said), input);
    }

    /// The question or the last note, above the bar.
    fn asked(&self, width: usize) -> Vec<Line<'static>> {
        let name = &self.name;
        let (text, style) = match self.ask {
            Ask::Sure => (
                format!(
                    "Move {name} here? It closes in the window it is in now and goes on here with the same conversation. \
                     Anything else it runs in that window, like a dev server, stops."
                ),
                theme::title(),
            ),
            Ask::Waiting => (format!("{name} moves here as soon as it has finished its turn."), theme::title()),
            Ask::Moving => (format!("Moving {name} here…"), theme::title()),
            Ask::Nothing => match &self.note {
                Some(n) => (n.clone(), theme::muted()),
                None => return Vec::new(),
            },
        };
        wrap(&text, width).into_iter().map(|l| Line::styled(l, style)).collect()
    }

    fn draw_bar(&mut self, f: &mut Frame, area: Rect) {
        // The keys come after the buttons: a phone has room for the buttons only.
        let leave = if self.window == Window::Persons { " · ctrl+c leaves" } else { "" };
        let (choices, keys): (&[(&str, KeyCode)], String) = match self.ask {
            Ask::Nothing => (
                &[("Continue here", KeyCode::F(2))],
                format!("ctrl+t · enter sends{leave} · from its log, not its screen"),
            ),
            Ask::Sure if self.log.is_working => (
                &[("After this turn", KeyCode::Enter), ("Now", KeyCode::Char('n')), ("Cancel", KeyCode::Esc)],
                "enter · n · esc".into(),
            ),
            Ask::Sure => (&[("Continue here", KeyCode::Enter), ("Cancel", KeyCode::Esc)], "enter · esc".into()),
            Ask::Waiting => (&[("Now", KeyCode::Char('n')), ("Cancel", KeyCode::Esc)], "n · esc".into()),
            Ask::Moving => (&[], String::new()),
        };
        self.buttons.clear();
        let mut x = area.x;
        let mut put = |f: &mut Frame, text: String, style: Style, key: Option<KeyCode>| {
            let width = u16::try_from(Span::raw(&text).width()).unwrap_or(0).min(area.right().saturating_sub(x));
            let place = Rect::new(x, area.y, width, 1);
            f.render_widget(Span::styled(text, style), place);
            x += width;
            place_of(key, place)
        };
        for (text, key) in choices {
            let button = put(f, format!("[ {text} ]"), theme::attention(), Some(*key));
            self.buttons.extend(button);
            put(f, " ".into(), Style::default(), None);
        }
        put(f, keys, theme::muted(), None);
    }

    fn lines(&self, width: usize) -> Vec<Line<'static>> {
        let mut out = Vec::new();
        let mut last = None;
        let sent = |at: usize| {
            let is_new = move |t: &str| !self.log.said.iter().skip(at).any(|(by, s)| *by == By::Person && s == t);
            self.sent.iter().filter(move |(i, t)| *i == at && is_new(t)).map(|(_, t)| (By::Person, t))
        };
        let logged = self.log.said.iter().map(|(by, t)| (*by, t)).enumerate();
        let all = logged.flat_map(|(i, one)| sent(i).chain([one])).chain(sent(self.log.said.len()));
        for (by, text) in all {
            if last.is_some_and(|l| l != by || l != By::Tool) {
                out.push(Line::default());
            }
            last = Some(by);
            let (mark, mark_style, style) = match by {
                By::Person => ("❯ ", theme::user_accent(), theme::user_text()),
                By::Agent => ("", Style::default(), Style::default()),
                By::Tool => ("· ", theme::tool_line(), theme::tool_line()),
            };
            for (i, l) in wrap(text, width.saturating_sub(mark.chars().count())).into_iter().enumerate() {
                let mark = if i == 0 { mark.to_string() } else { " ".repeat(mark.chars().count()) };
                out.push(Line::from(vec![Span::styled(mark, mark_style), Span::styled(l, style)]));
            }
        }
        out
    }
}

fn place_of(key: Option<KeyCode>, place: Rect) -> Option<(Rect, KeyCode)> {
    key.map(|k| (place, k))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test assertions")]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn app(is_working: bool) -> App {
        let mut a = App::new("bob", "claude-code", Window::Its);
        a.log = Transcript {
            said: vec![
                (By::Person, "fix the login".into()),
                (By::Tool, "Bash  run the tests".into()),
                (By::Tool, "Edit  src/login.rs".into()),
                (By::Agent, "Fixed. The tests pass.".into()),
            ],
            is_working,
        };
        a
    }

    fn screen(a: &mut App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| a.draw(f)).unwrap();
        let b = t.backend().buffer();
        (0..h)
            .map(|y| (0..w).map(|x| b[(x, y)].symbol()).collect::<String>().trim_end().to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn click(a: &mut App, text: &str) -> Act {
        let s = screen(a, 100, 20);
        let (y, l) = s.lines().enumerate().find(|(_, l)| l.contains(text)).unwrap();
        let x = Span::raw(&l[..l.find(text).unwrap()]).width();
        a.click(u16::try_from(x).unwrap(), u16::try_from(y).unwrap())
    }

    #[test]
    fn it_shows_who_said_what_and_that_it_only_watches() {
        let s = screen(&mut app(true), 90, 14);
        assert!(s.starts_with("Watching bob  ● working"), "{s}");
        assert!(
            s.contains("❯ fix the login\n\n· Bash  run the tests\n· Edit  src/login.rs\n\nFixed. The tests pass."),
            "{s}"
        );
        assert!(s.contains("from its log, not its screen") && !s.contains("ctrl+c leaves"), "{s}");
        // The newest stays in view, down to a phone.
        let s = screen(&mut app(false), 30, 8);
        assert!(s.contains("○ idle") && s.contains("tests pass.") && s.contains("[ Continue here ]"), "{s}");
    }

    #[test]
    fn what_is_typed_is_sent_once() {
        let mut a = app(true);
        a.insert("also the\r\nlogout");
        assert!(screen(&mut a, 60, 14).contains("❯ also the\n  logout█"));
        assert_eq!(a.pressed(KeyCode::Enter), Act::Send("also the\nlogout".into()));
        assert_eq!(a.pressed(KeyCode::Enter), Act::Nothing);
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(a.key(ctrl_c), Act::Nothing, "the app's own window stays");
        a.window = Window::Persons;
        assert_eq!(a.key(ctrl_c), Act::Leave);
    }

    #[test]
    fn what_was_sent_shows_where_it_was_said() {
        let mut a = app(false);
        a.sent.push((4, "and the logout".into()));
        a.log.said.push((By::Agent, "Sure.".into()));
        assert!(screen(&mut a, 60, 20).contains("tests pass.\n\n❯ and the logout\n\nSure."));
        // Some harnesses log it as the person's own.
        a.log.said.push((By::Person, "and the logout".into()));
        assert_eq!(screen(&mut a, 60, 20).matches("and the logout").count(), 1);
    }

    #[test]
    fn moving_it_asks_first_and_can_wait_for_the_turn() {
        let mut a = app(true);
        click(&mut a, "Continue here");
        let s = screen(&mut a, 100, 20);
        assert!(
            s.contains("Move bob here?") && s.contains("dev server, stops") && s.contains("After this turn"),
            "{s}"
        );
        a.insert("not typed into the question");
        assert!(a.typed.is_empty());
        click(&mut a, "After this turn");
        assert_eq!(a.ask, Ask::Waiting);
        click(&mut a, "Cancel");
        assert_eq!(a.ask, Ask::Nothing);
        click(&mut a, "Continue here");
        click(&mut a, "Now");
        assert_eq!(a.ask, Ask::Moving);

        // With nothing to wait for there is only one way.
        let mut a = app(false);
        a.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL));
        a.pressed(KeyCode::Char('n'));
        assert_eq!(a.ask, Ask::Sure);
        a.pressed(KeyCode::Enter);
        assert_eq!(a.ask, Ask::Moving);
    }

    #[test]
    fn every_button_fits_a_phone_and_takes_a_tap_just_above_it() {
        let mut a = app(true);
        a.ask = Ask::Sure;
        let s = screen(&mut a, 44, 20);
        assert!(s.contains("[ After this turn ] [ Now ] [ Cancel ]"), "{s}");

        let mut a = app(false);
        screen(&mut a, 44, 20);
        let button = a.buttons[0].0;
        a.click(button.x, button.y + 1);
        assert_eq!(a.ask, Ask::Nothing, "the line to write on is no button");
        a.click(button.x, button.y - 1);
        assert_eq!(a.ask, Ask::Sure);
    }

    #[test]
    fn one_that_was_closed_opens_without_a_question() {
        let mut a = app(false);
        a.is_closed = true;
        assert!(screen(&mut a, 100, 20).contains("✕ closed"));
        click(&mut a, "Continue here");
        assert_eq!(a.ask, Ask::Moving);
    }

    #[test]
    fn scrolling_stops_at_both_ends() {
        let mut a = app(false);
        a.scroll(true, 500);
        let s = screen(&mut a, 60, 9);
        assert!(s.contains("fix the login") && !s.contains("tests pass"), "{s}");
        a.scroll(false, 500);
        assert!(screen(&mut a, 60, 9).contains("tests pass"));
    }
}
