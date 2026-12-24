//! `th team`: the screen a person starts a team from. It only collects a
//! [`Plan`]; [`crate::team`] carries it out.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Padding, Paragraph};
use ratatui::Frame;
use smooth_pearls::team_store::MAX_GOAL_CHARS;

use crate::mail_picker::{harness, put, wrap, AMBER, BOLD, DIM, TEAL};
use crate::mail_roster::Entry;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub name: String,
    pub harness: String,
    /// The session the person saw. `None` = to be started.
    pub session: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub goal: String,
    pub leader: Pick,
    pub members: Vec<Pick>,
}

impl Plan {
    /// Members first, so that they are there when the leader begins.
    pub fn everyone(&self) -> impl Iterator<Item = &Pick> {
        self.members.iter().chain(std::iter::once(&self.leader))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Goal,
    Agents,
    Start,
}

/// What a click on a screen row means.
#[derive(Debug, Clone, Copy)]
enum Target {
    Goal,
    Row(usize),
    Start,
}

struct Agent {
    pick: Pick,
    title: String,
    detail: String,
    is_working: bool,
    is_in: bool,
}

struct App {
    goal: String,
    agents: Vec<Agent>,
    /// Harnesses a new agent can run on; each is a row below the agents.
    harnesses: Vec<&'static str>,
    taken: HashSet<String>,
    dir: String,
    leader: Option<String>,
    focus: Focus,
    at: usize,
    first: usize,
    error: Option<String>,
    targets: HashMap<u16, Target>,
    /// Where "make leader" starts, for clicks.
    lead_from: u16,
}

/// Show the screen. `None` when the person closes it without starting.
///
/// # Errors
/// Returns an error when the terminal can't be read or drawn on.
pub fn run(agents: Vec<Entry>, harnesses: Vec<&'static str>, taken: HashSet<String>, dir: &Path, leader: Option<&str>, goal: &str) -> Result<Option<Plan>> {
    let mut app = App::new(agents, harnesses, taken, dir, leader);
    app.goal = goal.to_string();
    let mut terminal = ratatui::init();
    let _ = crossterm::execute!(std::io::stdout(), event::EnableMouseCapture, event::EnableBracketedPaste);
    let result = main_loop(&mut terminal, &mut app);
    let _ = crossterm::execute!(std::io::stdout(), event::DisableMouseCapture, event::DisableBracketedPaste);
    ratatui::restore();
    result
}

fn main_loop(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> Result<Option<Plan>> {
    loop {
        terminal.draw(|f| app.draw(f))?;
        let step = match event::read()? {
            Event::Key(k) if k.kind != KeyEventKind::Release => app.key(k),
            Event::Paste(text) => {
                app.insert(&text);
                Step::Stay
            }
            Event::Mouse(m) => match m.kind {
                MouseEventKind::Down(MouseButton::Left) => app.click(m.column, m.row),
                MouseEventKind::ScrollUp => app.step(-1),
                MouseEventKind::ScrollDown => app.step(1),
                _ => Step::Stay,
            },
            _ => Step::Stay,
        };
        match step {
            Step::Stay => {}
            Step::Close => return Ok(None),
            Step::Start(plan) => return Ok(Some(plan)),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Stay,
    Close,
    Start(Plan),
}

impl App {
    fn new(agents: Vec<Entry>, harnesses: Vec<&'static str>, taken: HashSet<String>, dir: &Path, leader: Option<&str>) -> Self {
        let agents: Vec<Agent> = agents
            .into_iter()
            // Quiet for a day is still a choice when asked for by name.
            .filter(|a| !a.is_closed && a.session.is_some() && (!a.is_quiet || leader == Some(a.name.as_str())))
            .map(|a| Agent {
                title: if a.title.is_empty() { a.name.clone() } else { a.title },
                detail: format!("{} · {} · {}", a.name, a.place, harness(&a.harness)),
                is_working: a.is_working,
                is_in: leader == Some(a.name.as_str()),
                pick: Pick {
                    name: a.name,
                    harness: a.harness,
                    session: a.session,
                },
            })
            .collect();
        Self {
            leader: agents.iter().find(|a| a.is_in).map(|a| a.pick.name.clone()),
            goal: String::new(),
            agents,
            harnesses,
            taken,
            dir: dir.display().to_string(),
            focus: Focus::Goal,
            at: 0,
            first: 0,
            error: None,
            targets: HashMap::new(),
            lead_from: u16::MAX,
        }
    }

    fn plan(&self) -> Result<Plan, &'static str> {
        let goal = self.goal.trim();
        if goal.is_empty() {
            return Err("Say what the team is for.");
        }
        if goal.chars().count() > MAX_GOAL_CHARS {
            return Err("That goal is too long. Keep it to a few sentences.");
        }
        let (mut leader, mut members) = (None, Vec::new());
        for a in self.agents.iter().filter(|a| a.is_in) {
            if self.leader.as_ref() == Some(&a.pick.name) {
                leader = Some(a.pick.clone());
            } else {
                members.push(a.pick.clone());
            }
        }
        match leader {
            Some(leader) if !members.is_empty() => Ok(Plan {
                goal: goal.to_string(),
                leader,
                members,
            }),
            _ => Err("Pick at least two agents: one leads, the others do the work."),
        }
    }

    fn start(&mut self) -> Step {
        match self.plan() {
            Ok(p) => Step::Start(p),
            Err(e) => {
                self.focus = if self.goal.trim().is_empty() { Focus::Goal } else { Focus::Agents };
                self.error = Some(e.to_string());
                Step::Stay
            }
        }
    }

    fn step(&mut self, by: isize) -> Step {
        let last = (self.agents.len() + self.harnesses.len()).saturating_sub(1);
        self.focus = Focus::Agents;
        self.at = self.at.saturating_add_signed(by).min(last);
        Step::Stay
    }

    /// Put a running agent in or out, or add a new one.
    fn toggle(&mut self, row: usize) {
        self.at = row;
        if let Some(h) = row.checked_sub(self.agents.len()).and_then(|i| self.harnesses.get(i)).copied() {
            self.add(h);
            return;
        }
        let Some(a) = self.agents.get_mut(row) else { return };
        a.is_in = !a.is_in;
        let (name, is_in, is_new) = (a.pick.name.clone(), a.is_in, a.pick.session.is_none());
        if is_in {
            self.leader.get_or_insert(name);
            return;
        }
        if is_new {
            self.agents.remove(row);
        }
        if self.leader.as_ref() == Some(&name) {
            self.leader = self.agents.iter().find(|a| a.is_in).map(|a| a.pick.name.clone());
        }
    }

    fn add(&mut self, kind: &str) {
        let is_free = |n: &String| !self.taken.contains(n) && self.agents.iter().all(|a| a.pick.name != *n);
        let Some(name) = (1..).map(|i| format!("{kind}-{i}")).find(is_free) else {
            return;
        };
        self.leader.get_or_insert_with(|| name.clone());
        let label = harness(if kind == "claude" { "claude-code" } else { kind });
        self.agents.push(Agent {
            title: format!("New {label} agent"),
            detail: format!("{name} · starts in {}", self.dir),
            is_working: false,
            is_in: true,
            pick: Pick {
                name,
                harness: kind.to_string(),
                session: None,
            },
        });
        // Stay on the same "+" row, to add another.
        self.at += 1;
    }

    fn lead(&mut self, row: usize) {
        if let Some(a) = self.agents.get_mut(row) {
            a.is_in = true;
            self.leader = Some(a.pick.name.clone());
        }
    }

    fn insert(&mut self, text: &str) {
        if self.focus == Focus::Goal {
            let one_line = text.replace(['\r', '\n', '\t'], " ");
            self.goal.extend(one_line.chars().filter(|c| !c.is_control()));
        }
    }

    fn click(&mut self, column: u16, row: u16) -> Step {
        self.error = None;
        match self.targets.get(&row).copied() {
            Some(Target::Goal) => self.focus = Focus::Goal,
            Some(Target::Row(i)) => {
                self.focus = Focus::Agents;
                if column >= self.lead_from && self.agents.get(i).is_some_and(|a| a.is_in) {
                    self.lead(i);
                } else {
                    self.toggle(i);
                }
            }
            Some(Target::Start) => return self.start(),
            None => {}
        }
        Step::Stay
    }

    fn key(&mut self, k: KeyEvent) -> Step {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        self.error = None;
        match (k.code, self.focus) {
            (KeyCode::Esc, _) => return Step::Close,
            (KeyCode::Char('c' | 'd'), _) if ctrl => return Step::Close,
            (KeyCode::Char('s'), _) if ctrl => return self.start(),
            (KeyCode::Char('u'), Focus::Goal) if ctrl => self.goal.clear(),
            (KeyCode::Tab, Focus::Goal) | (KeyCode::BackTab, Focus::Start) | (KeyCode::Enter | KeyCode::Down, Focus::Goal) | (KeyCode::Up, Focus::Start) => {
                self.focus = Focus::Agents;
            }
            (KeyCode::Tab, Focus::Agents) | (KeyCode::BackTab, Focus::Goal) => self.focus = Focus::Start,
            (KeyCode::Tab, Focus::Start) | (KeyCode::BackTab, Focus::Agents) => self.focus = Focus::Goal,
            (KeyCode::Up, Focus::Agents) if self.at == 0 => self.focus = Focus::Goal,
            (KeyCode::Down, Focus::Agents) if self.at + 1 >= self.agents.len() + self.harnesses.len() => self.focus = Focus::Start,
            (KeyCode::Up, Focus::Agents) => return self.step(-1),
            (KeyCode::Down, Focus::Agents) => return self.step(1),
            (KeyCode::Enter | KeyCode::Char(' '), Focus::Agents) => self.toggle(self.at),
            (KeyCode::Char('l'), Focus::Agents) if !ctrl => self.lead(self.at),
            (KeyCode::Enter, Focus::Start) => return self.start(),
            (KeyCode::Backspace, Focus::Goal) => {
                self.goal.pop();
            }
            (KeyCode::Char(c), Focus::Goal) if !ctrl => self.insert(&c.to_string()),
            _ => {}
        }
        Step::Stay
    }

    // ── Drawing ────────────────────────────────────────────────────

    fn draw(&mut self, f: &mut Frame) {
        let area = f.area();
        let area = Rect {
            x: area.x + 1,
            width: area.width.saturating_sub(2),
            ..area
        };
        self.targets.clear();
        if area.width < 40 || area.height < 18 {
            f.render_widget(Paragraph::new("Make this window a little bigger."), area);
            return;
        }
        let width = usize::from(area.width);
        put(f, area, 0, Line::styled("✦ Start a team", BOLD.fg(TEAL)));

        // The goal: a box that grows to three lines.
        let is_goal = self.focus == Focus::Goal;
        let mut typed = wrap(&format!("{}{}", self.goal, if is_goal { "▏" } else { "" }), width - 4);
        let rows = typed.len().clamp(1, 3);
        typed.drain(..typed.len() - rows);
        let goal_height = u16::try_from(rows).unwrap_or(1) + 2;
        let text: Vec<Line> = if self.goal.is_empty() {
            vec![Line::styled(format!("{}What should they get done?", if is_goal { "▏" } else { "" }), DIM)]
        } else {
            typed.into_iter().map(Line::raw).collect()
        };
        let edge = if is_goal { Style::new().fg(TEAL) } else { DIM };
        f.render_widget(
            Paragraph::new(text).block(
                Block::bordered()
                    .title(" Goal ")
                    .border_type(BorderType::Rounded)
                    .border_style(edge)
                    .padding(Padding::horizontal(1)),
            ),
            Rect {
                y: area.y + 1,
                height: goal_height,
                ..area
            },
        );
        for y in 1..=goal_height {
            self.targets.insert(area.y + y, Target::Goal);
        }

        let plan = self.plan();
        let mut foot = consent(plan.as_ref().ok(), width);
        let is_start = self.focus == Focus::Start;
        let button = match (&plan, is_start) {
            (Ok(_), true) => Style::new()
                .bg(TEAL)
                .fg(ratatui::style::Color::Black)
                .add_modifier(ratatui::style::Modifier::BOLD),
            (Ok(_), false) => BOLD.fg(TEAL),
            (Err(_), _) => DIM,
        };
        foot.push(Line::from(vec![
            Span::styled(if is_start { "▌ " } else { "  " }, Style::new().fg(TEAL)),
            Span::styled(" Start the team ", button),
        ]));
        foot.push(match &self.error {
            Some(e) => Line::styled(e.clone(), Style::new().fg(AMBER)),
            None => Line::styled(
                match self.focus {
                    Focus::Goal => "⏎ pick agents · ^S start · esc close",
                    Focus::Agents => "space add or remove · l make leader · tab to start · esc close",
                    Focus::Start => "⏎ start · tab back to the goal · esc close",
                },
                DIM,
            ),
        });
        let foot_at = area.height - u16::try_from(foot.len()).unwrap_or(0);
        self.targets.insert(area.y + area.height - 2, Target::Start);
        for (y, l) in (foot_at..).zip(foot) {
            put(f, area, y, l);
        }
        self.draw_agents(f, area, goal_height + 1, foot_at.saturating_sub(1));
    }

    fn draw_agents(&mut self, f: &mut Frame, area: Rect, top: u16, bottom: u16) {
        let width = usize::from(area.width);
        self.lead_from = area.x + area.width - 12;
        put(f, area, top, Line::styled("Who's on it", BOLD));
        let mut blocks: Vec<Vec<Line<'static>>> = Vec::new();
        for (i, a) in self.agents.iter().enumerate() {
            blocks.push(self.card(i, a, width));
        }
        for (i, h) in self.harnesses.iter().enumerate() {
            let is_at = self.focus == Focus::Agents && self.at == self.agents.len() + i;
            let label = harness(if *h == "claude" { "claude-code" } else { h });
            blocks.push(vec![Line::from(vec![
                bar(is_at),
                Span::styled("+ ", Style::new().fg(TEAL)),
                Span::raw(format!("Start a new {label} agent")),
            ])]);
        }
        let room = usize::from(bottom.saturating_sub(top + 1));
        let mut first = self.first.min(self.at);
        while first < self.at && blocks[first..=self.at].iter().map(Vec::len).sum::<usize>() > room {
            first += 1;
        }
        self.first = first;
        let mut y = top + 1;
        for (i, lines) in blocks.into_iter().enumerate().skip(first) {
            for l in lines {
                if y >= bottom {
                    return;
                }
                put(f, area, y, l);
                self.targets.insert(area.y + y, Target::Row(i));
                y += 1;
            }
        }
    }

    fn card(&self, i: usize, a: &Agent, width: usize) -> Vec<Line<'static>> {
        let is_at = self.focus == Focus::Agents && self.at == i;
        let is_leader = self.leader.as_ref() == Some(&a.pick.name);
        let right = match (a.is_in, is_leader, a.is_working) {
            (true, true, _) => Span::styled("★ leads", Style::new().fg(TEAL)),
            (true, false, _) => Span::styled("make leader", DIM),
            (false, _, true) => Span::styled("working", DIM),
            (false, _, false) => Span::raw(""),
        };
        let room = width.saturating_sub(6 + 13);
        let title = wrap(&a.title, room).into_iter().next().unwrap_or_default();
        let gap = (width - 5).saturating_sub(Span::raw(title.as_str()).width() + right.width() + 1);
        let check = if a.is_in {
            Span::styled("✓ ", Style::new().fg(TEAL))
        } else {
            Span::styled("○ ", DIM)
        };
        let detail = wrap(&a.detail, width.saturating_sub(5)).into_iter().next().unwrap_or_default();
        vec![
            Line::from(vec![
                bar(is_at),
                check,
                Span::styled(title, if a.is_in { BOLD } else { Style::new() }),
                Span::raw(" ".repeat(gap)),
                right,
            ]),
            Line::from(vec![bar(is_at), Span::raw("  "), Span::styled(detail, DIM)]),
        ]
    }
}

fn bar(is_at: bool) -> Span<'static> {
    Span::styled(if is_at { "▌ " } else { "  " }, Style::new().fg(TEAL))
}

/// What pressing start agrees to.
fn consent(plan: Option<&Plan>, width: usize) -> Vec<Line<'static>> {
    let who = plan.map_or_else(|| "the leader".to_string(), |p| p.leader.name.clone());
    let text = format!(
        "Starting lets {who} give the others work towards this goal without asking you each time. They still ask before they merge, deploy, publish, spend, delete, or change permissions."
    );
    wrap(&text, width).into_iter().map(|l| Line::styled(l, DIM)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn entry(name: &str, title: &str) -> Entry {
        Entry {
            name: name.into(),
            title: title.into(),
            harness: "codex".into(),
            place: "smooth".into(),
            session: Some(format!("s-{name}")),
            ..Entry::default()
        }
    }

    fn app(leader: Option<&str>) -> App {
        let mut closed = entry("gone", "Closed work");
        closed.is_closed = true;
        let mut nameless = entry("nosession", "No session");
        nameless.session = None;
        App::new(
            vec![entry("bob", "Fix login"), entry("al", "Write docs"), closed, nameless],
            vec!["claude", "antigravity"],
            HashSet::from(["claude-1".to_string()]),
            Path::new("/code/smooth"),
            leader,
        )
    }

    fn screen(a: &mut App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| a.draw(f)).unwrap();
        let b = t.backend().buffer().clone();
        (0..h).map(|y| (0..w).map(|x| b[(x, y)].symbol()).collect::<String>() + "\n").collect()
    }

    fn press(a: &mut App, code: KeyCode) -> Step {
        a.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn type_text(a: &mut App, s: &str) {
        for c in s.chars() {
            press(a, KeyCode::Char(c));
        }
    }

    fn names(p: &Plan) -> (String, Vec<String>) {
        (p.leader.name.clone(), p.members.iter().map(|m| m.name.clone()).collect())
    }

    #[test]
    fn keyboard_only_from_goal_to_start() {
        let mut a = app(None);
        type_text(&mut a, "Ship the login fix");
        press(&mut a, KeyCode::Enter);
        press(&mut a, KeyCode::Char(' '));
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Char(' '));
        press(&mut a, KeyCode::Char('l'));
        press(&mut a, KeyCode::Tab);
        let Step::Start(p) = press(&mut a, KeyCode::Enter) else {
            panic!("should start")
        };
        assert_eq!(p.goal, "Ship the login fix");
        assert_eq!(names(&p), ("al".into(), vec!["bob".into()]));
        assert_eq!(p.leader.session.as_deref(), Some("s-al"));
        assert_eq!(p.everyone().last().unwrap().name, "al", "the leader starts last");
    }

    #[test]
    fn new_agents_get_free_names_and_can_be_taken_out_again() {
        let mut a = app(None);
        a.goal = "x".into();
        a.toggle(2);
        a.toggle(a.at);
        assert_eq!(names(&a.plan().unwrap()), ("claude-2".into(), vec!["claude-3".into()]));
        assert!(a.plan().unwrap().leader.session.is_none());
        a.toggle(2);
        assert_eq!(a.agents.len(), 3);
        assert_eq!(a.leader.as_deref(), Some("claude-3"), "someone still leads");
        assert!(a.plan().is_err());
    }

    #[test]
    fn it_says_what_is_missing_instead_of_starting() {
        let mut a = app(None);
        assert_eq!(a.start(), Step::Stay);
        assert!(screen(&mut a, 80, 30).contains("Say what the team is for."));
        a.goal = "x".into();
        a.start();
        assert!(screen(&mut a, 80, 30).contains("Pick at least two agents"));
        a.goal = "x".repeat(MAX_GOAL_CHARS + 1);
        assert!(a.plan().is_err());
    }

    #[test]
    fn clicks_add_choose_the_leader_and_start() {
        let mut a = app(None);
        a.goal = "x".into();
        let s = screen(&mut a, 80, 30);
        let row = |s: &str, t: &str| u16::try_from(s.lines().position(|l| l.contains(t)).unwrap_or_else(|| panic!("{t} in {s}"))).unwrap();
        a.click(5, row(&s, "Fix login"));
        a.click(5, row(&s, "Write docs"));
        let s = screen(&mut a, 80, 30);
        a.click(75, row(&s, "make leader"));
        let s = screen(&mut a, 80, 30);
        assert!(s.contains("lets al give the others work"), "{s}");
        let Step::Start(p) = a.click(5, row(&s, "Start the team")) else {
            panic!("should start")
        };
        assert_eq!(names(&p), ("al".into(), vec!["bob".into()]));
    }

    #[test]
    fn only_agents_that_can_join_are_offered() {
        let mut a = app(Some("al"));
        let s = screen(&mut a, 80, 30);
        assert!(!s.contains("Closed work") && !s.contains("No session"), "{s}");
        assert!(s.contains("Start a new Antigravity agent") && s.contains("★ leads"), "{s}");
        assert_eq!(a.leader.as_deref(), Some("al"));
    }

    #[test]
    fn odd_sizes_do_not_panic() {
        let mut a = app(None);
        a.goal = "words ".repeat(60);
        for _ in 0..12 {
            a.add("claude");
        }
        a.at = a.agents.len() + 1;
        for (w, h) in [(1, 1), (42, 18), (60, 19), (200, 60)] {
            screen(&mut a, w, h);
        }
        a.focus = Focus::Agents;
        assert!(screen(&mut a, 60, 20).contains("new Antigravity"), "the highlighted row stays in view");
    }
}
