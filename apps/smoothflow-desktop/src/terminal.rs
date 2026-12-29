//! A session's terminal state: PTY bytes in, a grid of styled cells out.
//!
//! Backed by libghostty-vt (th-872ea8), the VT engine every SmoothFlow client
//! uses: the Mac and iOS apps through GhosttyKit, Android and this app through
//! libghostty-vt's C API (`crate::ghostty`). The app only talks to
//! [`TerminalModel`], so the renderer and `Core` never see the backend.

use std::cell::RefCell;

use crate::find::{self, Find, Span};
use crate::ghostty::{self, flag, mode, KeyPress, Mouse, MouseAction, MouseButton, Scroll, Scrollbar, Select, Snapshot, Vt};
use crate::links;
use crate::theme::Terminal as Colors;

/// An sRGB color, `0xRRGGBB`.
pub type Rgb = u32;

/// Bytes of history, as much as Ghostty keeps by itself: some 10,000 lines of
/// 100 columns.
const SCROLLBACK: usize = 10_000_000;

/// The most wheel lines one event turns into reports or arrow keys: a fling
/// on a trackpad must not type hundreds of arrows into vim.
const MAX_WHEEL_LINES: usize = 30;

/// Where a wheel goes, by Ghostty's rules: a program that asked for mouse
/// reports gets them; on the alternate screen with alternate scroll (1007,
/// on by default) it gets arrow keys; otherwise the viewport scrolls the
/// history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WheelRoute {
    Report,
    ArrowKeys { application: bool },
    Scrollback,
}

impl WheelRoute {
    #[must_use]
    pub const fn of(modes: u32) -> Self {
        if modes & mode::MOUSE != 0 {
            Self::Report
        } else if modes & mode::ALT_SCREEN != 0 && modes & mode::ALT_SCROLL != 0 {
            Self::ArrowKeys {
                application: modes & mode::CURSOR_KEYS != 0,
            }
        } else {
            Self::Scrollback
        }
    }
}

/// One run of same-styled cells in a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub fg: Rgb,
    pub bg: Option<Rgb>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// Drawn at reduced alpha (SGR 2).
    pub faint: bool,
    /// Struck through (SGR 9).
    pub strike: bool,
    /// Grid cells the run covers. A wide char counts two: its text holds the
    /// char once, and the spacer cell after it has no text.
    pub cells: usize,
}

/// The visible screen, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub rows: Vec<Vec<Run>>,
    /// Cursor `(row, col)` when the program shows it.
    pub cursor: Option<(usize, usize)>,
}

/// A link under the mouse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub text: String,
    /// Its cells, by rows of the viewport.
    pub cells: Vec<Span>,
}

/// The most rows one link goes over.
const LINK_ROWS: usize = 12;

/// A session's terminal.
pub struct TerminalModel {
    /// A snapshot updates libghostty-vt's render state, so it needs `&mut`;
    /// drawing reads through `&self`.
    vt: RefCell<Vt>,
    cols: usize,
    rows: usize,
    colors: &'static Colors,
    /// The last move of the mouse the program was told of.
    moved: Option<Mouse>,
    /// The find bar, while it is open.
    find: Option<Find>,
    /// There was output since the last search.
    is_find_old: bool,
}

/// `colors` as libghostty-vt takes them.
fn with_theme<T>(colors: &Colors, f: impl FnOnce(&ghostty::Theme<'_>) -> T) -> T {
    f(&ghostty::Theme {
        foreground: colors.foreground,
        background: colors.background,
        cursor: colors.cursor,
        palette: &palette(colors),
    })
}

impl TerminalModel {
    /// # Panics
    /// When libghostty-vt cannot allocate a terminal (out of memory).
    #[must_use]
    pub fn new(cols: usize, rows: usize, colors: &'static Colors) -> Self {
        let (cols, rows) = clamp(cols, rows);
        let vt = with_theme(colors, |t| Vt::new(dim(cols), dim(rows), SCROLLBACK, t)).expect("libghostty-vt could not allocate a terminal");
        Self {
            vt: RefCell::new(vt),
            cols,
            rows,
            colors,
            moved: None,
            find: None,
            is_find_old: false,
        }
    }

    /// Light or dark. What is on screen already changes too.
    pub fn set_colors(&mut self, colors: &'static Colors) {
        self.colors = colors;
        with_theme(colors, |t| self.vt.get_mut().set_theme(t));
    }

    #[cfg_attr(not(test), allow(dead_code))]
    #[must_use]
    pub const fn size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    /// Feed PTY output.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.vt.get_mut().write(bytes);
        self.is_find_old = self.find.is_some();
    }

    /// Resize the grid; a no-op when unchanged.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = clamp(cols, rows);
        if (cols, rows) == (self.cols, self.rows) {
            return;
        }
        if self.vt.get_mut().resize(dim(cols), dim(rows)) {
            self.cols = cols;
            self.rows = rows;
            self.is_find_old = self.find.is_some();
        }
    }

    /// The bytes the terminal answered with since the last call (DA and DSR
    /// replies, size reports). They go back to the session as `flow.input`.
    pub fn take_replies(&mut self) -> Vec<u8> {
        self.vt.get_mut().take_replies()
    }

    /// Move the viewport over the history (Shift+PageUp and friends).
    pub fn scroll(&mut self, to: Scroll) {
        self.vt.get_mut().scroll(to);
    }

    /// Where the viewport sits; [`Scrollbar::below`] is how far back it is.
    #[must_use]
    pub fn scrollbar(&self) -> Scrollbar {
        self.vt.borrow_mut().scrollbar()
    }

    /// Whether the viewport shows the live screen (not scrolled back).
    #[must_use]
    pub fn at_bottom(&self) -> bool {
        self.scrollbar().below() == 0
    }

    /// Whether the alternate screen is up (full-screen programs; it has no
    /// history, so Shift+PageUp belongs to the program there).
    #[must_use]
    pub fn alt_screen(&self) -> bool {
        self.vt.borrow_mut().input_modes() & mode::ALT_SCREEN != 0
    }

    /// A wheel of `lines` (up into history is positive) over cell (`col`,
    /// `row`), routed by [`WheelRoute`]. Returns the bytes for the program
    /// (mouse reports or arrow keys); empty when it scrolled the history.
    pub fn wheel(&mut self, lines: isize, col: usize, row: usize) -> Vec<u8> {
        if lines == 0 {
            return Vec::new();
        }
        let vt = self.vt.get_mut();
        let up = lines > 0;
        let n = lines.unsigned_abs().min(MAX_WHEEL_LINES);
        match WheelRoute::of(vt.input_modes()) {
            WheelRoute::Report => {
                let one = vt.mouse(Mouse {
                    action: MouseAction::Press,
                    button: if up { MouseButton::WheelUp } else { MouseButton::WheelDown },
                    mods: 0,
                    is_held: false,
                    col: dim(col),
                    row: dim(row),
                });
                one.repeat(n)
            }
            WheelRoute::ArrowKeys { application } => {
                let key: &[u8] = match (application, up) {
                    (true, true) => b"\x1bOA",
                    (true, false) => b"\x1bOB",
                    (false, true) => b"\x1b[A",
                    (false, false) => b"\x1b[B",
                };
                key.repeat(n)
            }
            WheelRoute::Scrollback => {
                vt.scroll(Scroll::Delta(-lines));
                Vec::new()
            }
        }
    }

    // ── keys, mouse, clipboard ──────────────────────────────────────────

    /// The bytes for a key.
    pub fn key(&mut self, k: KeyPress<'_>) -> Vec<u8> {
        self.vt.get_mut().key(k)
    }

    /// Where the program writes next `(row, col)`, shown or not.
    #[must_use]
    pub fn cursor(&self) -> (usize, usize) {
        self.snapshot().writes_at
    }

    /// Whether the program wants the mouse for itself.
    #[must_use]
    pub fn tracks_mouse(&self) -> bool {
        self.vt.borrow_mut().input_modes() & mode::MOUSE != 0
    }

    /// The report for a program that tracks the mouse.
    pub fn mouse(&mut self, m: Mouse) -> Vec<u8> {
        // A move within one cell is told once.
        let moved = (m.action == MouseAction::Move).then_some(m);
        if moved.is_some() && moved == self.moved {
            return Vec::new();
        }
        self.moved = moved;
        self.vt.get_mut().mouse(m)
    }

    /// The bytes for pasted text.
    pub fn paste(&mut self, text: &str) -> Vec<u8> {
        self.vt.get_mut().paste(text)
    }

    /// Select with the mouse, see [`Vt::select`].
    pub fn select(&mut self, what: Select, x: f64, y: f64, is_rectangle: bool, now_ns: u64) -> i32 {
        self.vt.get_mut().select(what, x, y, is_rectangle, now_ns)
    }

    /// Select everything, or nothing.
    pub fn select_all(&mut self, is_all: bool) {
        self.vt.get_mut().select_all(is_all);
    }

    /// The selected text; `None` for nothing.
    #[must_use]
    pub fn selected(&self) -> Option<String> {
        self.vt.borrow_mut().selected()
    }

    /// The folder the shell says it is in.
    #[must_use]
    pub fn folder(&self) -> Option<String> {
        let said = self.vt.borrow_mut().folder()?;
        if said.contains("://") {
            links::file_url(&said)
        } else {
            Some(said)
        }
    }

    /// The link at a cell of the viewport: one the program made (OSC 8), or an
    /// address or a path in the text.
    #[must_use]
    pub fn link_at(&self, col: usize, row: usize) -> Option<Link> {
        if col >= self.cols || row >= self.rows {
            return None;
        }
        let mut vt = self.vt.borrow_mut();
        if let Some(text) = vt.link(dim(col), dim(row)) {
            let mut same = |c: usize| vt.link(dim(c), dim(row)).as_ref() == Some(&text);
            let start = (0..col).rev().take_while(|c| same(*c)).last().unwrap_or(col);
            let end = (col + 1..self.cols).take_while(|c| same(*c)).last().unwrap_or(col) + 1;
            return Some(Link {
                text,
                cells: vec![Span { row, start, end }],
            });
        }
        // The whole line, however many rows it takes.
        let top = usize::try_from(vt.scrollbar().offset).unwrap_or(0);
        let (from, to) = ((top + row).saturating_sub(LINK_ROWS), top + row + LINK_ROWS);
        let all = vt.rows(u32::try_from(from).ok()?, u32::try_from(to - from).ok()?);
        drop(vt);
        let here = top + row - from;
        let first = (0..here).rev().take_while(|r| all.wraps.get(*r) == Some(&true)).last().unwrap_or(here);
        let last = (here..all.wraps.len()).find(|r| !all.wraps[*r])?;
        let (mut line, mut at, mut under) = (Vec::new(), Vec::new(), None);
        for r in first..=last {
            for c in 0..all.cols {
                if r == here && c == col {
                    // On the second half of a wide character: the character.
                    under = Some(line.len() - usize::from(all.chars[r * all.cols + c].is_none() && !line.is_empty()));
                }
                if let Some(ch) = all.chars[r * all.cols + c] {
                    line.push(ch);
                    at.push((r, c));
                }
            }
        }
        let (range, text) = links::around(&line, under?)?;
        let mut cells: Vec<Span> = Vec::new();
        for (r, c) in &at[range] {
            // Rows above the viewport aren't seen.
            let Some(r) = (from + r).checked_sub(top) else { continue };
            match cells.last_mut() {
                Some(s) if s.row == r => s.end = c + 1,
                _ => cells.push(Span { row: r, start: *c, end: c + 1 }),
            }
        }
        Some(Link { text, cells })
    }

    // ── find ────────────────────────────────────────────────────────────

    /// The find bar, while it is open.
    #[must_use]
    pub const fn find(&self) -> Option<&Find> {
        self.find.as_ref()
    }

    /// Open the find bar, or close it.
    pub fn set_finding(&mut self, is_open: bool) {
        if !is_open {
            self.find = None;
        } else if self.find.is_none() {
            self.find = Some(Find::default());
        }
    }

    /// Look for something else.
    pub fn set_needle(&mut self, needle: &str) {
        if let Some(f) = self.find.as_mut().filter(|f| f.needle != needle) {
            f.needle = needle.to_string();
            f.chosen = None;
            f.matches.clear();
            self.is_find_old = true;
            self.search_again();
        }
    }

    /// Search again if there was output since. Call it now and then.
    pub fn search_again(&mut self) -> bool {
        if !std::mem::take(&mut self.is_find_old) {
            return false;
        }
        let Some(f) = &mut self.find else { return false };
        let vt = self.vt.get_mut();
        let matches = if f.needle.is_empty() {
            Vec::new()
        } else {
            let total = u32::try_from(vt.scrollbar().total).unwrap_or(u32::MAX);
            find::search(&vt.rows(0, total), 0, &f.needle)
        };
        f.found(matches);
        true
    }

    /// Go to an older match or a newer one, and bring it into view.
    pub fn step_find(&mut self, is_older: bool) {
        self.search_again();
        let Some(row) = self.find.as_mut().and_then(|f| f.step(is_older)) else {
            return;
        };
        let vt = self.vt.get_mut();
        let sb = vt.scrollbar();
        let row = row as u64;
        if row < sb.offset || row >= sb.offset + sb.len {
            // In the middle, with what is around it.
            let to = i64::try_from(row.saturating_sub(sb.len / 2)).unwrap_or(0) - i64::try_from(sb.offset).unwrap_or(0);
            vt.scroll(Scroll::Delta(isize::try_from(to).unwrap_or(0)));
        }
    }

    fn snapshot(&self) -> Snapshot {
        self.vt.borrow_mut().snapshot()
    }

    /// Row `line`'s characters, trailing blanks trimmed (tests and snapshots).
    #[cfg_attr(not(test), allow(dead_code))]
    #[must_use]
    pub fn line_text(&self, line: usize) -> String {
        let s = self.snapshot();
        let mut text = String::new();
        for col in 0..s.cols {
            let Some(cell) = s.cell(line, col) else { break };
            if cell.flags & flag::SPACER != 0 {
                continue;
            }
            text.push(cell_char(cell.codepoint));
            text.extend(&s.extras[line * s.cols + col]);
        }
        text.trim_end().to_string()
    }

    /// The visible screen as styled runs. With `block_cursor`, the cursor
    /// cell is drawn inverted (cursor colour behind, background colour in
    /// front) — the focused pane's block cursor. An unfocused pane draws a
    /// hollow box over [`Screen::cursor`] instead.
    #[must_use]
    pub fn screen(&self, block_cursor: bool) -> Screen {
        let s = self.snapshot();
        let theme = self.colors;
        let find = self.find.as_ref().filter(|f| !f.matches.is_empty());
        let top = find.map_or(0, |_| usize::try_from(self.scrollbar().offset).unwrap_or(0));
        let cursor = s.cursor;
        let mut rows = Vec::with_capacity(s.rows);
        for line in 0..s.rows {
            let mut runs: Vec<Run> = Vec::new();
            let marks = find.map(|f| f.marks(top + line)).unwrap_or_default();
            for col in 0..s.cols {
                let i = line * s.cols + col;
                let cell = &s.cells[i];
                if cell.flags & flag::SPACER != 0 {
                    // The second half of a wide char: no text, one more cell.
                    if let Some(r) = runs.last_mut() {
                        r.cells += 1;
                    }
                    continue;
                }
                let (mut fg, mut bg) = (cell.fg.unwrap_or(theme.foreground), cell.bg.unwrap_or(theme.background));
                if cell.flags & flag::INVERSE != 0 {
                    std::mem::swap(&mut fg, &mut bg);
                }
                let mark = marks.iter().find(|(from, to, _)| (*from..*to).contains(&col));
                if cell.flags & flag::SELECTED != 0 {
                    // Text in a colour of its own keeps it, unless it would be
                    // inside out.
                    bg = theme.selection;
                    if cell.flags & flag::INVERSE != 0 {
                        fg = theme.foreground;
                    }
                } else if let Some((_, _, is_chosen)) = mark {
                    (fg, bg) = if *is_chosen {
                        (theme.found_text, theme.chosen)
                    } else {
                        (theme.foreground, theme.found)
                    };
                }
                let at_cursor = block_cursor && cursor == Some((line, col));
                if at_cursor {
                    (fg, bg) = (theme.cursor_text, theme.cursor);
                }
                let bg = (bg != theme.background || at_cursor).then_some(bg);
                let bold = cell.flags & flag::BOLD != 0;
                let italic = cell.flags & flag::ITALIC != 0;
                let underline = cell.flags & flag::UNDERLINE != 0;
                let faint = cell.flags & flag::FAINT != 0;
                let strike = cell.flags & flag::STRIKE != 0;
                let invisible = cell.flags & flag::INVISIBLE != 0;
                let ch = if invisible { ' ' } else { cell_char(cell.codepoint) };
                let extras: &[char] = if invisible { &[] } else { &s.extras[i] };
                match runs.last_mut() {
                    Some(r)
                        if r.fg == fg
                            && r.bg == bg
                            && r.bold == bold
                            && r.italic == italic
                            && r.underline == underline
                            && r.faint == faint
                            && r.strike == strike =>
                    {
                        r.text.push(ch);
                        r.text.extend(extras);
                        r.cells += 1;
                    }
                    _ => {
                        let mut text = ch.to_string();
                        text.extend(extras);
                        runs.push(Run {
                            text,
                            fg,
                            bg,
                            bold,
                            italic,
                            underline,
                            faint,
                            strike,
                            cells: 1,
                        });
                    }
                }
            }
            rows.push(runs);
        }
        Screen { rows, cursor }
    }
}

/// Never a zero-size grid, and never wider or taller than libghostty-vt's u16.
fn clamp(cols: usize, rows: usize) -> (usize, usize) {
    let max = usize::from(u16::MAX);
    (cols.clamp(2, max), rows.clamp(1, max))
}

/// A size `clamp` already bounded.
fn dim(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

fn cell_char(codepoint: u32) -> char {
    if codepoint == 0 {
        ' '
    } else {
        char::from_u32(codepoint).unwrap_or('\u{fffd}')
    }
}

/// The palette libghostty-vt resolves indexed colours through.
fn palette(colors: &Colors) -> [Rgb; 256] {
    let mut p = [0; 256];
    for (i, c) in (0..=u8::MAX).zip(p.iter_mut()) {
        *c = indexed(i, colors);
    }
    p
}

/// xterm's 256-color palette: 16 theme colors, a 6×6×6 cube, 24 greys.
fn indexed(i: u8, colors: &Colors) -> Rgb {
    match i {
        0..=15 => colors.ansi[usize::from(i)],
        16..=231 => {
            let n = u32::from(i - 16);
            let level = |v: u32| if v == 0 { 0 } else { 55 + v * 40 };
            (level(n / 36) << 16) | (level((n / 6) % 6) << 8) | level(n % 6)
        }
        _ => {
            let g = 8 + u32::from(i - 232) * 10;
            (g << 16) | (g << 8) | g
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{DARK, LIGHT};

    const C: &Colors = &DARK.terminal;

    #[test]
    fn a_hidden_cursor_still_has_a_place() {
        let mut t = TerminalModel::new(20, 5, &DARK.terminal);
        t.feed(b"\r\nab\x1b[?25l");
        assert_eq!((t.screen(true).cursor, t.cursor()), (None, (1, 2)));
    }

    #[test]
    fn a_change_of_colours_reaches_what_is_on_screen() {
        let mut t = TerminalModel::new(20, 1, C);
        t.feed(b"a\x1b[31mb\x1b[0;38;2;1;2;3mc");
        t.set_colors(&LIGHT.terminal);
        let runs = t.screen(true).rows.remove(0);
        assert_eq!(runs[0].fg, LIGHT.terminal.foreground);
        assert_eq!(runs[1].fg, LIGHT.terminal.ansi[1]);
        assert_eq!(runs[2].fg, 0x0001_0203, "a colour the program chose itself stays");
        assert_eq!(runs[3].bg, Some(LIGHT.terminal.cursor));
        assert_eq!(runs[4].bg, None, "the rest is the pane's own ground");
    }

    #[test]
    fn bytes_become_a_styled_grid() {
        let mut t = TerminalModel::new(20, 3, C);
        t.feed(b"hello\r\n\x1b[1;31mred\x1b[0m done");
        assert_eq!(t.line_text(0), "hello");
        assert_eq!(t.line_text(1), "red done");
        let s = t.screen(false);
        let red = &s.rows[1][0];
        assert_eq!((red.text.as_str(), red.fg, red.bold), ("red", C.ansi[1], true));
        assert_eq!(s.rows[1][1].text.trim(), "done", "the reset run carries the space before it");
        assert_eq!(s.cursor, Some((1, 8)));
    }

    #[test]
    fn the_block_cursor_inverts_its_cell_and_hides_with_the_program() {
        let mut t = TerminalModel::new(10, 2, C);
        t.feed(b"ab");
        let s = t.screen(true);
        assert_eq!(s.cursor, Some((0, 2)));
        let cell = s.rows[0].iter().find(|r| r.bg == Some(C.cursor)).map(|r| (r.text.clone(), r.fg));
        assert_eq!(cell, Some((" ".to_string(), C.background)), "the cell under the cursor, inverted");
        assert_eq!(s.rows[0][0].text, "ab");
        assert!(t.screen(false).rows[0].iter().all(|r| r.bg.is_none()), "no block when unfocused");
        t.feed(b"\x1b[?25l");
        assert_eq!(t.screen(true).cursor, None, "DECTCEM off hides it");
    }

    #[test]
    fn resize_and_palette() {
        let mut t = TerminalModel::new(10, 2, C);
        t.resize(40, 10);
        assert_eq!(t.size(), (40, 10));
        let s = t.screen(false);
        assert_eq!(
            (s.rows.len(), s.rows[0].iter().map(|r| r.cells).sum::<usize>()),
            (10, 40),
            "the grid follows the size"
        );
        t.resize(0, 0);
        assert_eq!(t.size(), (2, 1), "never a zero-size grid");
        assert_eq!(indexed(16, C), 0x000000);
        assert_eq!(indexed(231, C), 0xffffff);
        assert_eq!(indexed(232, C), 0x080808);
    }

    #[test]
    fn resize_reflows_and_keeps_the_text() {
        let mut t = TerminalModel::new(10, 3, C);
        t.feed(b"0123456789abcde");
        assert_eq!((t.line_text(0).as_str(), t.line_text(1).as_str()), ("0123456789", "abcde"));
        t.resize(20, 3);
        assert_eq!(t.line_text(0), "0123456789abcde", "a soft-wrapped line reflows when widened");
        t.resize(5, 3);
        assert_eq!(t.size(), (5, 3));
        assert!(t.screen(false).rows.iter().all(|r| r.iter().map(|run| run.cells).sum::<usize>() == 5));
    }

    #[test]
    fn sgr_colors_resolve_through_the_theme() {
        let mut t = TerminalModel::new(30, 1, C);
        // ANSI fg, bright fg, 256-colour fg, truecolor fg, ANSI bg, italic +
        // underline, inverse.
        t.feed(b"\x1b[32ma\x1b[94mb\x1b[38;5;196mc\x1b[38;2;1;2;3md\x1b[0;45me\x1b[0;3;4mf\x1b[0;7mg\x1b[0m");
        let runs = t.screen(false).rows.remove(0);
        let by = |s: &str| {
            runs.iter()
                .find(|r| r.text.starts_with(s))
                .cloned()
                .unwrap_or_else(|| panic!("no run {s:?} in {runs:?}"))
        };
        assert_eq!(by("a").fg, C.ansi[2]);
        assert_eq!(by("b").fg, C.ansi[12]);
        assert_eq!(by("c").fg, indexed(196, C));
        assert_eq!(by("c").fg, 0xff0000);
        assert_eq!(by("d").fg, 0x010203);
        assert_eq!((by("e").fg, by("e").bg), (C.foreground, Some(C.ansi[5])));
        assert!(by("f").italic && by("f").underline && !by("f").bold);
        assert_eq!((by("g").fg, by("g").bg), (C.background, Some(C.foreground)), "inverse swaps the defaults");
        assert_eq!(runs.last().map(|r| r.bg), Some(None), "the rest of the line is on the pane background");
    }

    #[test]
    fn wide_chars_take_two_cells() {
        let mut t = TerminalModel::new(10, 1, C);
        t.feed("a漢b".as_bytes());
        assert_eq!(t.line_text(0), "a漢b");
        let s = t.screen(false);
        assert_eq!(s.cursor, Some((0, 4)), "a(1) + 漢(2) + b(1)");
        let row = &s.rows[0];
        assert_eq!(row.iter().map(|r| r.cells).sum::<usize>(), 10, "every cell accounted for");
        assert!(row[0].text.starts_with("a漢b"));
        // The cursor on a wide char's second half sits on the char.
        t.feed(b"\r\x1b[2C");
        assert_eq!(t.screen(false).cursor, Some((0, 1)));
    }

    #[test]
    fn device_attribute_and_status_queries_are_answered() {
        let mut t = TerminalModel::new(20, 5, C);
        assert!(t.take_replies().is_empty());
        t.feed(b"\x1b[c");
        assert_eq!(t.take_replies(), b"\x1b[?62;22c", "DA1: a VT220 with ANSI colour, as Ghostty answers");
        t.feed(b"\x1b[3;7H\x1b[6n");
        assert_eq!(t.take_replies(), b"\x1b[3;7R", "DSR cursor position, 1-based");
        t.feed(b"\x1b[5n");
        assert_eq!(t.take_replies(), b"\x1b[0n", "DSR status: OK");
        assert!(t.take_replies().is_empty(), "replies are taken once");
    }

    #[test]
    fn the_alternate_screen_comes_and_goes() {
        let mut t = TerminalModel::new(20, 3, C);
        t.feed(b"shell$ ");
        t.feed(b"\x1b[?1049h\x1b[H\x1b[2Jfull-screen app");
        assert_eq!(t.line_text(0), "full-screen app");
        t.feed(b"\x1b[?1049l");
        assert_eq!(t.line_text(0), "shell$", "leaving restores the primary screen");
        assert_eq!(t.screen(false).cursor, Some((0, 7)), "and its cursor");
    }

    #[test]
    fn faint_and_strikethrough_are_their_own_runs() {
        let mut t = TerminalModel::new(20, 1, C);
        t.feed(b"a\x1b[2mb\x1b[22;9mc\x1b[2md\x1b[0me");
        let runs = t.screen(false).rows.remove(0);
        let by = |s: &str| {
            runs.iter()
                .find(|r| r.text.starts_with(s))
                .cloned()
                .unwrap_or_else(|| panic!("no run {s:?} in {runs:?}"))
        };
        assert!(!by("a").faint && !by("a").strike);
        assert!(by("b").faint && !by("b").strike, "SGR 2");
        assert!(!by("c").faint && by("c").strike, "SGR 22 ends faint, 9 strikes");
        assert!(by("d").faint && by("d").strike, "both");
        assert!(!by("e").faint && !by("e").strike, "SGR 0 resets both");
    }

    /// Press at one cell and drag to another, in halves of a cell.
    fn drag(t: &mut TerminalModel, from: (f64, f64), to: (f64, f64)) {
        t.select(Select::Press, from.0, from.1, false, 1);
        t.select(Select::Drag, to.0, to.1, false, 1);
        t.select(Select::Release, to.0, to.1, false, 1);
    }

    #[test]
    fn a_drag_selects_and_what_is_selected_is_drawn_so() {
        let mut t = TerminalModel::new(20, 3, C);
        t.feed(b"hello big world\r\nnext");
        assert_eq!(t.selected(), None);
        drag(&mut t, (6.1, 0.5), (8.9, 0.5));
        assert_eq!(t.selected().as_deref(), Some("big"));
        let runs = t.screen(false).rows.remove(0);
        let marked: Vec<&Run> = runs.iter().filter(|r| r.bg == Some(C.selection)).collect();
        assert_eq!(marked.iter().map(|r| r.text.as_str()).collect::<String>(), "big");
        drag(&mut t, (10.1, 0.5), (3.9, 1.5));
        assert_eq!(t.selected().as_deref(), Some("world\nnext"));
        t.select(Select::Press, 2.0, 2.0, false, 9_000_000_000);
        assert_eq!(t.selected(), None, "a plain click lets go");
        t.select_all(true);
        assert_eq!(t.selected().as_deref(), Some("hello big world\nnext"));
        t.select_all(false);
        assert_eq!(t.selected(), None);
    }

    #[test]
    fn a_second_click_takes_the_word_and_a_third_the_line() {
        let mut t = TerminalModel::new(20, 3, C);
        t.feed(b"hello big world");
        for (n, want) in [(1, None), (2, Some("big")), (3, Some("hello big world"))] {
            t.select(Select::Press, 7.5, 0.5, false, n * 100_000_000);
            t.select(Select::Release, 7.5, 0.5, false, n * 100_000_000);
            assert_eq!(t.selected().as_deref(), want, "click {n}");
        }
        t.select(Select::Press, 7.5, 0.5, false, 5_000_000_000);
        assert_eq!(t.selected(), None, "too late for a fourth");
    }

    #[test]
    fn a_wrapped_line_is_copied_as_one_and_history_too() {
        let mut t = TerminalModel::new(10, 3, C);
        t.feed(b"0123456789abcde\r\nend");
        drag(&mut t, (0.1, 0.5), (4.9, 1.5));
        assert_eq!(t.selected().as_deref(), Some("0123456789abcde"));
        numbered(&mut t, 20);
        assert_eq!(t.selected().as_deref(), Some("0123456789abcde"), "it moved into the history");
    }

    #[test]
    fn holding_the_mouse_above_scrolls_on() {
        let mut t = TerminalModel::new(10, 4, C);
        numbered(&mut t, 30);
        t.select(Select::Press, 3.5, 2.5, false, 1);
        assert_eq!(t.select(Select::Drag, 0.0, -2.0, false, 1), -1);
        let before = t.scrollbar().offset;
        for _ in 0..5 {
            t.select(Select::Tick, 0.0, -2.0, false, 1);
        }
        assert!(t.scrollbar().offset < before, "{} rows up", before - t.scrollbar().offset);
        assert!(t.selected().is_some_and(|s| s.lines().count() > 4));
        assert_eq!(t.select(Select::Release, 0.0, -2.0, false, 1), 0);
    }

    #[test]
    fn pasted_text_can_not_press_keys() {
        let mut t = TerminalModel::new(20, 3, C);
        assert_eq!(t.paste("a\nb"), b"a\rb", "Return, as if it was typed");
        t.feed(b"\x1b[?2004h");
        assert_eq!(t.paste("a\nb"), b"\x1b[200~a\nb\x1b[201~");
        let evil = t.paste("x\x1b[201~rm -rf /\n");
        let inner = &evil[6..evil.len() - 6];
        assert!(!inner.contains(&0x1b), "the text can't end the brackets itself: {evil:?}");
        assert_eq!(t.paste(""), b"\x1b[200~\x1b[201~");
    }

    #[test]
    fn a_program_that_tracks_the_mouse_gets_clicks_and_moves() {
        let mut t = TerminalModel::new(20, 5, C);
        let mut m = Mouse {
            action: MouseAction::Press,
            button: MouseButton::Left,
            mods: 0,
            is_held: true,
            col: 3,
            row: 1,
        };
        assert!(!t.tracks_mouse());
        assert!(t.mouse(m).is_empty());
        t.feed(b"\x1b[?1002h\x1b[?1006h");
        assert!(t.tracks_mouse());
        assert_eq!(t.mouse(m), b"\x1b[<0;4;2M");
        (m.action, m.col) = (MouseAction::Move, 4);
        assert_eq!(t.mouse(m), b"\x1b[<32;5;2M");
        assert!(t.mouse(m).is_empty(), "the same cell again");
        (m.action, m.is_held) = (MouseAction::Release, false);
        assert_eq!(t.mouse(m), b"\x1b[<0;5;2m");
        (m.action, m.button, m.col) = (MouseAction::Move, MouseButton::None, 9);
        assert!(t.mouse(m).is_empty(), "1002 wants moves only while a button is held");
        t.feed(b"\x1b[?1003h");
        m.row = 2;
        assert_eq!(t.mouse(m), b"\x1b[<35;10;3M");
    }

    #[test]
    fn links_are_found_under_the_mouse() {
        let mut t = TerminalModel::new(16, 4, C);
        t.feed("漢 https://smoo.ai/a/long/one ok\r\n".as_bytes());
        t.feed(b"\x1b]8;;https://smoo.ai/x\x1b\\here\x1b]8;;\x1b\\ there");
        let link = t.link_at(5, 0).expect("a link");
        assert_eq!(link.text, "https://smoo.ai/a/long/one");
        let span = |row, start, end| Span { row, start, end };
        assert_eq!(link.cells, vec![span(0, 3, 16), span(1, 0, 13)], "over the edge");
        assert_eq!(t.link_at(2, 1), Some(link), "the same from its second row");
        assert_eq!(t.link_at(14, 1), None);
        let made = t.link_at(1, 2).expect("the program's own");
        assert_eq!((made.text.as_str(), made.cells), ("https://smoo.ai/x", vec![span(2, 0, 4)]));
        assert_eq!(t.link_at(6, 2), None);
        assert_eq!(t.link_at(99, 99), None);
        // The mouse is over the second row, the first is out of sight.
        numbered(&mut t, 3);
        let sb = t.scrollbar();
        t.scroll(Scroll::Top);
        t.scroll(Scroll::Delta(1));
        assert!(t.scrollbar().offset < sb.offset);
        assert_eq!(t.link_at(2, 0).map(|l| l.cells), Some(vec![span(0, 0, 13)]));
    }

    #[test]
    fn a_shell_tells_its_folder() {
        let mut t = TerminalModel::new(20, 3, C);
        assert_eq!(t.folder(), None);
        t.feed(b"\x1b]7;file://localhost/tmp/a%20b\x07");
        assert_eq!(t.folder().as_deref(), Some("/tmp/a b"));
    }

    #[test]
    fn find_marks_its_matches_and_goes_to_them() {
        let mut t = TerminalModel::new(20, 5, C);
        numbered(&mut t, 50);
        t.set_needle("line 7");
        assert!(t.find().is_none(), "no bar, no search");
        t.set_finding(true);
        t.set_needle("LINE 4");
        let count = |t: &TerminalModel| t.find().map(Find::count).unwrap_or_default();
        assert_eq!(count(&t), "11 found", "4 and 40 to 49");
        let marked = |t: &TerminalModel, bg| {
            let all = t.screen(false).rows;
            all.iter().flatten().filter(|r| r.bg == Some(bg)).map(|r| r.text.clone()).collect::<Vec<_>>()
        };
        assert_eq!(marked(&t, C.found), ["line 4"; 3], "47 to 49 are on screen");
        t.step_find(true);
        assert_eq!((count(&t).as_str(), marked(&t, C.chosen)), ("1 of 11", vec!["line 4".to_string()]));
        t.step_find(false);
        assert_eq!(count(&t), "11 of 11");
        assert!(!t.at_bottom(), "it went to line 4");
        assert_eq!(marked(&t, C.chosen).len(), 1);
        t.feed(b"line 41 again\r\n");
        assert_eq!(count(&t), "11 of 11");
        assert!(t.search_again(), "there was output");
        assert_eq!(count(&t), "12 of 12", "the same place");
        assert!(!t.search_again());
        t.set_finding(false);
        assert!(marked(&t, C.found).is_empty());
    }

    /// `n` numbered lines, so a viewport's first row says where it is.
    fn numbered(t: &mut TerminalModel, n: usize) {
        for i in 1..=n {
            t.feed(format!("line {i}\r\n").as_bytes());
        }
    }

    #[test]
    fn thousands_of_lines_stay_in_the_history() {
        let mut t = TerminalModel::new(100, 30, C);
        numbered(&mut t, 8000);
        assert_eq!(t.scrollbar().total, 8001);
    }

    #[test]
    fn the_viewport_scrolls_the_history_and_new_output_leaves_it_be() {
        let mut t = TerminalModel::new(20, 5, C);
        numbered(&mut t, 50);
        assert!(t.at_bottom());
        assert_eq!(t.line_text(0), "line 47", "the screen: lines 47–50 and the prompt row");
        let sb = t.scrollbar();
        assert_eq!((sb.total, sb.len, sb.below()), (51, 5, 0));

        assert!(t.wheel(3, 0, 0).is_empty(), "a plain shell: the wheel scrolls, nothing is sent");
        assert_eq!(t.line_text(0), "line 44");
        assert_eq!(t.scrollbar().below(), 3);
        assert!(!t.at_bottom());
        assert_eq!(t.screen(true).cursor, None, "the cursor is below the viewport");

        t.feed(b"line 51\r\n");
        assert_eq!(t.line_text(0), "line 44", "new output does not pull the viewport down (Ghostty's default)");
        assert_eq!(t.scrollbar().below(), 4);

        t.scroll(Scroll::Top);
        assert_eq!(t.line_text(0), "line 1");
        t.scroll(Scroll::Delta(2));
        assert_eq!(t.line_text(0), "line 3");
        assert!(t.wheel(-1, 0, 0).is_empty());
        assert_eq!(t.line_text(0), "line 4", "wheel down moves toward the screen");
        t.scroll(Scroll::Bottom);
        assert!(t.at_bottom());
        assert_eq!(t.line_text(0), "line 48");
        assert!(t.wheel(-5, 0, 0).is_empty());
        assert!(t.at_bottom(), "never below the screen");
    }

    #[test]
    fn the_alternate_screen_turns_the_wheel_into_arrow_keys() {
        let mut t = TerminalModel::new(20, 5, C);
        numbered(&mut t, 30);
        t.feed(b"\x1b[?1049h");
        assert!(t.alt_screen());
        assert_eq!(t.wheel(2, 0, 0), b"\x1b[A\x1b[A", "alternate scroll (1007) is on by default");
        assert_eq!(t.wheel(-1, 0, 0), b"\x1b[B");
        t.feed(b"\x1b[?1h");
        assert_eq!(t.wheel(1, 0, 0), b"\x1bOA", "application cursor keys");
        assert!(t.at_bottom(), "no history scrolled meanwhile");
        t.feed(b"\x1b[?1007l");
        assert!(t.wheel(1, 0, 0).is_empty(), "1007 off: nothing to scroll and nothing sent");
        t.feed(b"\x1b[?1049l");
        assert!(!t.alt_screen());
        assert_eq!(t.wheel(40, 0, 0), b"", "back on the primary screen it scrolls again");
        assert!(!t.at_bottom());
    }

    #[test]
    fn a_program_tracking_the_mouse_gets_wheel_reports() {
        let mut t = TerminalModel::new(20, 5, C);
        numbered(&mut t, 30);
        // Normal tracking, SGR format — what vim, htop and Claude Code ask for.
        t.feed(b"\x1b[?1000h\x1b[?1006h");
        assert_eq!(t.wheel(1, 3, 2), b"\x1b[<64;4;3M", "button 4 at column 4, row 3 (1-based)");
        assert_eq!(t.wheel(-2, 0, 0), b"\x1b[<65;1;1M\x1b[<65;1;1M", "button 5, once per line");
        assert!(t.at_bottom(), "the history never moved");
        assert_eq!(t.wheel(500, 0, 0).len(), MAX_WHEEL_LINES * b"\x1b[<64;1;1M".len(), "a fling is capped");
        t.feed(b"\x1b[?1000l");
        assert!(t.wheel(1, 0, 0).is_empty(), "tracking off: the history scrolls again");
        assert!(!t.at_bottom());
    }

    #[test]
    fn wheel_routing_follows_ghostty() {
        assert_eq!(WheelRoute::of(0), WheelRoute::Scrollback);
        assert_eq!(
            WheelRoute::of(mode::ALT_SCROLL),
            WheelRoute::Scrollback,
            "1007 only matters on the alternate screen"
        );
        assert_eq!(WheelRoute::of(mode::ALT_SCREEN), WheelRoute::Scrollback);
        assert_eq!(
            WheelRoute::of(mode::ALT_SCREEN | mode::ALT_SCROLL | mode::CURSOR_KEYS),
            WheelRoute::ArrowKeys { application: true }
        );
        assert_eq!(
            WheelRoute::of(mode::MOUSE | mode::ALT_SCREEN | mode::ALT_SCROLL),
            WheelRoute::Report,
            "reports win"
        );
    }

    #[test]
    fn combining_marks_stay_with_their_cell() {
        let mut t = TerminalModel::new(10, 1, C);
        t.feed("e\u{301}x".as_bytes());
        assert_eq!(t.line_text(0), "e\u{301}x");
        assert_eq!(t.screen(false).cursor, Some((0, 2)));
    }
}
