//! An agent's terminal in this one.
//!
//! The agent's terminal has one size, that of the window somebody last typed
//! in. While this window has it, everything passes straight through. While
//! another one has it, this one shows as much as fits, and the first key typed
//! here makes the terminal fit again.

use std::io::{Read as _, Write as _};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use smooth_flow::replies::is_reply_only;
use smooth_flow::session_host::client::{HostClient, HostEvent};
use smooth_flow::session_host::record::HostRecord;
use smooth_flow::vt::Vt;
use unicode_width::UnicodeWidthChar as _;

use super::Window;

/// Ctrl-\, as it is and as the Kitty keyboard protocol writes it.
const LEAVE: u8 = 0x1c;
const LEAVE_KITTY: &[u8] = b"\x1b[92;5u";
/// Ctrl-Z.
const SUSPEND: u8 = 0x1a;
const SUSPEND_KITTY: &[u8] = b"\x1b[122;5u";
const HINT: &str = "Sized for another window. Type to fit this one.";
/// Output waiting for a slow terminal. Past this, only the latest screen counts.
const MAX_WAITING: usize = 4 * 1024 * 1024;
const MAX_SNAPSHOT: usize = 4 * 1024 * 1024;
const FRAME: Duration = Duration::from_millis(33);
const LOOK_AT_SIZE: Duration = Duration::from_millis(150);

/// Everything a program may have switched on, back to how a shell wants it.
const PLAIN: &[u8] = b"\x1b[?2026l\x1b[0m\x1b]8;;\x1b\\\x1b[=0u\x1b[?1049l\x1b[=0u\x1b[?1l\x1b>\x1b[?9l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1005l\x1b[?1006l\x1b[?1015l\x1b[?1016l\x1b[?1004l\x1b[?2004l\x1b[?2031l\x1b[?2048l\x1b[>4;0m\x1b[4l\x1b[?6l\x1b[?7h\x1b[r\x1b[?25h\x1b[0 q";

enum Event {
    Host(HostEvent),
    Typed(Vec<u8>),
    /// Nothing more can be typed: the window is gone.
    Unplugged,
}

#[derive(Debug, PartialEq, Eq)]
pub enum End {
    /// The person left, and the agent goes on.
    Left,
    /// With its exit code, unless a signal ended it.
    AgentEnded(Option<i32>),
    Lost,
}

struct Raw;

impl Raw {
    fn on() -> Result<Self> {
        crossterm::terminal::enable_raw_mode().context("this needs a terminal")?;
        Ok(Self)
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

pub fn show(record: &HostRecord, window: Window) -> Result<End> {
    let (tx, rx) = mpsc::channel();
    let waiting = Arc::new(AtomicUsize::new(0));
    let behind = Arc::new(AtomicBool::new(false));
    let client = {
        let (tx, waiting, behind) = (tx.clone(), waiting.clone(), behind.clone());
        let on_event = move |e| {
            if let HostEvent::Output { data, .. } = &e {
                if waiting.load(Ordering::Relaxed) > MAX_WAITING {
                    behind.store(true, Ordering::Relaxed);
                    return;
                }
                waiting.fetch_add(data.len(), Ordering::Relaxed);
            }
            let _ = tx.send(Event::Host(e));
        };
        HostClient::view(&record.socket, &record.token, Arc::new(on_event)).context("open its terminal")?
    };
    let raw = Raw::on()?;
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match stdin.read(&mut buf) {
                // Going on after ctrl-z interrupts it.
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Ok(n) if n > 0 && tx.send(Event::Typed(buf[..n].to_vec())).is_ok() => {}
                _ => break,
            }
        }
        let _ = tx.send(Event::Unplugged);
    });
    let mut view = View {
        client,
        window,
        size: crossterm::terminal::size().unwrap_or((80, 24)),
        seen: 0,
        shown: Shown::Nothing,
        has_history: false,
    };
    let end = view.run(&rx, &waiting, &behind);
    let last = view.last_line();
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(PLAIN);
    let _ = write!(out, "\x1b[{last};1H\r\n");
    let _ = out.flush();
    drop(out);
    drop(raw);
    end
}

enum Shown {
    Nothing,
    /// The agent's terminal has this window's size.
    Same,
    /// It has another one, so it is drawn from a copy.
    Part {
        copy: Vt,
        is_drawn: bool,
        drawn_at: Option<Instant>,
    },
}

struct View {
    client: HostClient,
    window: Window,
    size: (u16, u16),
    /// The last output that is on screen.
    seen: u64,
    shown: Shown,
    /// What scrolled off before is above the screen here too.
    has_history: bool,
}

impl View {
    fn run(&mut self, rx: &mpsc::Receiver<Event>, waiting: &AtomicUsize, behind: &AtomicBool) -> Result<End> {
        let hello = self.client.hello();
        let ended = (!hello.running).then(|| hello.exit.as_ref().and_then(|e| e.code));
        // One that has ended keeps its last screen, but takes no size. If it
        // ends right now, its exit is the next thing that comes in.
        let _ = self.client.resize(self.size.0, self.size.1);
        if self.refresh()?.is_none() {
            return Ok(End::Lost);
        }
        if let Some(code) = ended {
            self.draw_part()?;
            return Ok(End::AgentEnded(code));
        }
        let mut size_at = Instant::now();
        loop {
            let first = match rx.recv_timeout(if self.is_due() { FRAME } else { LOOK_AT_SIZE }) {
                Ok(e) => Some(e),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(End::Lost),
            };
            let mut is_stale = false;
            let mut end = None;
            let mut out: Vec<u8> = Vec::new();
            for event in first.into_iter().chain(rx.try_iter().take(256)) {
                match event {
                    Event::Host(HostEvent::Output { seq, data }) => {
                        waiting.fetch_sub(data.len(), Ordering::Relaxed);
                        if seq > self.seen {
                            self.seen = seq;
                            self.take(&data, &mut out);
                        }
                    }
                    Event::Host(HostEvent::Size { cols, rows, seq }) => is_stale |= seq > self.seen || !self.has_size((cols, rows)),
                    Event::Host(HostEvent::Overrun { .. }) => is_stale = true,
                    Event::Host(HostEvent::Exit { code, .. }) => end = Some(End::AgentEnded(code)),
                    Event::Host(HostEvent::Closed) => end = end.or(Some(End::Lost)),
                    Event::Host(HostEvent::Error { .. }) => {}
                    Event::Typed(keys) => {
                        if self.window == Window::Persons && leaves(&keys) {
                            return Ok(End::Left);
                        }
                        // The shell this was started from is on this side, so
                        // this is what has to stop, not the agent.
                        if self.window == Window::Persons && has_key(&keys, SUSPEND, SUSPEND_KITTY) {
                            put(&out)?;
                            out.clear();
                            suspend(self.size)?;
                            is_stale = true;
                            continue;
                        }
                        // This terminal answers what the program asks, and so
                        // does the agent's own. One answer is enough.
                        if !is_reply_only(&keys) && self.client.input(&keys).is_err() {
                            end = end.or(Some(End::Lost));
                        }
                    }
                    Event::Unplugged => return Ok(End::Left),
                }
            }
            put(&out)?;
            if let Some(end) = end {
                return Ok(end);
            }
            if size_at.elapsed() >= LOOK_AT_SIZE {
                size_at = Instant::now();
                let now = crossterm::terminal::size().unwrap_or(self.size);
                if now != self.size && now.0 > 0 && now.1 > 0 {
                    self.size = now;
                    if self.client.resize(now.0, now.1).is_err() {
                        return Ok(End::Lost);
                    }
                    is_stale = true;
                }
            }
            if (is_stale || behind.swap(false, Ordering::Relaxed)) && self.refresh()?.is_none() {
                return Ok(End::Lost);
            }
            self.draw_part()?;
        }
    }

    fn take(&mut self, data: &[u8], out: &mut Vec<u8>) {
        match &mut self.shown {
            Shown::Part { copy, is_drawn, .. } => {
                copy.feed(data);
                *is_drawn = false;
            }
            Shown::Same | Shown::Nothing => out.extend_from_slice(data),
        }
    }

    fn has_size(&mut self, size: (u16, u16)) -> bool {
        match &mut self.shown {
            Shown::Nothing => false,
            Shown::Same => self.size == size,
            Shown::Part { copy, .. } => copy.size() == size,
        }
    }

    /// Where the shell goes on: below what the agent left on screen.
    fn last_line(&self) -> u16 {
        if !matches!(self.shown, Shown::Same) {
            return self.size.1;
        }
        let Some(screen) = self.client.screen().ok().filter(|s| !s.alternate_on) else {
            return self.size.1;
        };
        let lines = screen.text.lines().collect::<Vec<_>>();
        let used = lines.iter().rposition(|l| !l.trim().is_empty()).map_or(1, |i| i + 1);
        u16::try_from(used).unwrap_or(u16::MAX).clamp(1, self.size.1)
    }

    const fn is_due(&self) -> bool {
        matches!(self.shown, Shown::Part { is_drawn: false, .. })
    }

    /// Draw everything anew. `None` when the host is gone.
    fn refresh(&mut self) -> Result<Option<()>> {
        // Bringing the history again would put it here twice, unless the window
        // is ours to clear.
        let with_history = self.window == Window::Its || !self.has_history;
        let snap = if with_history {
            self.client.snapshot(MAX_SNAPSHOT)
        } else {
            self.client.snapshot_screen(MAX_SNAPSHOT)
        };
        let Ok(snap) = snap else { return Ok(None) };
        self.seen = snap.seq;
        let mut out = Vec::new();
        if (snap.cols, snap.rows) == self.size {
            let is_first = matches!(self.shown, Shown::Nothing);
            if self.window == Window::Persons && is_first {
                // What the person had on screen moves up instead of going away.
                out.extend(std::iter::repeat_n(b'\n', usize::from(self.size.1).saturating_sub(1)));
            }
            // Also closes the other screen that a part is drawn on.
            out.extend_from_slice(PLAIN);
            out.extend_from_slice(b"\x1b[H\x1b[2J");
            if self.window == Window::Its {
                out.extend_from_slice(b"\x1b[3J");
            }
            out.extend_from_slice(&snap.data);
            self.shown = Shown::Same;
            self.has_history = true;
        } else {
            if !matches!(self.shown, Shown::Part { .. }) {
                out.extend_from_slice(PLAIN);
                out.extend_from_slice(b"\x1b[?1049h");
            }
            let mut copy = Vt::new(snap.cols, snap.rows, 0).context("draw the terminal")?;
            copy.feed(&snap.data);
            self.shown = Shown::Part {
                copy,
                is_drawn: false,
                drawn_at: None,
            };
        }
        put(&out)?;
        Ok(Some(()))
    }

    fn draw_part(&mut self) -> Result<()> {
        if let Shown::Part { copy, is_drawn, drawn_at } = &mut self.shown {
            // The agent's own terminal answers questions, not this copy.
            let _ = copy.take_replies();
            if !*is_drawn && drawn_at.is_none_or(|at| at.elapsed() >= FRAME) {
                put(&part(copy, self.size))?;
                *is_drawn = true;
                *drawn_at = Some(Instant::now());
            }
        }
        Ok(())
    }
}

fn put(bytes: &[u8]) -> Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    let mut out = std::io::stdout().lock();
    out.write_all(bytes).and_then(|()| out.flush()).context("write to the terminal")
}

fn leaves(keys: &[u8]) -> bool {
    has_key(keys, LEAVE, LEAVE_KITTY)
}

/// A paste may contain anything.
fn has_key(keys: &[u8], plain: u8, kitty: &[u8]) -> bool {
    let is_paste = keys.windows(6).any(|w| w == b"\x1b[200~");
    !is_paste && (keys.contains(&plain) || keys.windows(kitty.len()).any(|w| w == kitty))
}

/// Hand the terminal back to the shell until the person says `fg`.
fn suspend((_, rows): (u16, u16)) -> Result<()> {
    put(PLAIN)?;
    put(format!("\x1b[{rows};1H\r\n").as_bytes())?;
    let _ = crossterm::terminal::disable_raw_mode();
    // The whole job, as the terminal would have done.
    let _ = nix::sys::signal::kill(nix::unistd::Pid::from_raw(0), nix::sys::signal::Signal::SIGTSTP);
    crossterm::terminal::enable_raw_mode().context("this needs a terminal")
}

/// As much of `copy` as fits a window of this size: the lines around the cursor
/// and the start of each, with a hint below them.
fn part(copy: &mut Vt, (cols, rows): (u16, u16)) -> Vec<u8> {
    let (cols, rows) = (usize::from(cols), usize::from(rows));
    let room = rows.saturating_sub(1).max(1);
    let lines = copy.styled_rows();
    let (x, y) = copy.cursor();
    let (x, y) = (usize::from(x), usize::from(y));
    let top = lines.len().max(y + 1).saturating_sub(room).min(y);
    // Drawn in one go, so nothing flickers.
    let mut out = b"\x1b[?2026h\x1b[?25l".to_vec();
    let mut style = Vec::new();
    let none = Vec::new();
    for (i, line) in lines.iter().take(top).enumerate() {
        let _ = (i, fit(line, 0, &mut style));
    }
    for row in 0..room {
        out.extend_from_slice(format!("\x1b[{};1H\x1b[0m\x1b[K", row + 1).as_bytes());
        out.extend_from_slice(&style.clone());
        out.extend_from_slice(&fit(lines.get(top + row).unwrap_or(&none), cols, &mut style));
        out.extend_from_slice(b"\x1b]8;;\x1b\\");
    }
    if rows > 1 {
        out.extend_from_slice(format!("\x1b[{rows};1H\x1b[0m\x1b[K\x1b[2m").as_bytes());
        out.extend_from_slice(&fit(HINT.as_bytes(), cols, &mut Vec::new()));
        out.extend_from_slice(b"\x1b[0m");
    }
    if copy.dec_mode(25) != Some(false) && x < cols && y - top < room {
        out.extend_from_slice(format!("\x1b[{};{}H\x1b[?25h", y - top + 1, x + 1).as_bytes());
    }
    // Keys go straight to the program. It has to know a paste from typing.
    for mode in [1, 2004] {
        let is_on = copy.dec_mode(mode) == Some(true);
        out.extend_from_slice(format!("\x1b[?{mode}{}", if is_on { 'h' } else { 'l' }).as_bytes());
    }
    out.extend_from_slice(b"\x1b[?2026l");
    out
}

/// The start of `line`, `cols` wide, with every sequence in it. `style` carries
/// the colours from one line to the next.
fn fit(line: &[u8], cols: usize, style: &mut Vec<u8>) -> Vec<u8> {
    let text = String::from_utf8_lossy(line);
    let mut out = Vec::new();
    let mut left = cols;
    let mut is_full = false;
    let mut rest = text.as_ref();
    while let Some(c) = rest.chars().next() {
        if c == '\x1b' {
            let len = sequence(rest);
            let (seq, after) = rest.split_at(len);
            if seq.starts_with("\x1b[") && seq.ends_with('m') {
                if matches!(seq, "\x1b[0m" | "\x1b[m") {
                    style.clear();
                } else {
                    style.extend_from_slice(seq.as_bytes());
                }
            }
            out.extend_from_slice(seq.as_bytes());
            rest = after;
            continue;
        }
        let width = c.width().unwrap_or(0);
        is_full |= width > left;
        if !is_full && !c.is_control() {
            left -= width;
            out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        }
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// How long the escape sequence is that `s` starts with.
fn sequence(s: &str) -> usize {
    let b = s.as_bytes();
    match b.get(1) {
        Some(b'[') => b[2..].iter().position(|c| (0x40..=0x7e).contains(c)).map_or(s.len(), |i| i + 3),
        Some(b']') => b[2..]
            .iter()
            .enumerate()
            .find_map(|(i, c)| match c {
                0x07 => Some(i + 3),
                b'\\' if b[i + 1] == 0x1b => Some(i + 3),
                _ => None,
            })
            .unwrap_or(s.len()),
        // The byte after it may be the start of a longer character.
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a terminal of this size shows after `bytes`.
    fn seen(bytes: &[u8], (cols, rows): (u16, u16)) -> Vt {
        let mut t = Vt::new(cols, rows, 0).unwrap();
        t.feed(bytes);
        t
    }

    #[test]
    fn a_smaller_window_shows_the_part_around_the_cursor() {
        let mut agent = Vt::new(40, 10, 0).unwrap();
        for i in 0..10 {
            agent.feed(format!("\x1b[{};1Hrow {i} is quite a bit longer than that", i + 1).as_bytes());
        }
        agent.feed(b"\x1b[9;3H");
        let mut t = seen(&part(&mut agent, (12, 5)), (12, 5));
        assert_eq!(t.plain_screen(), "row 6 is qui\nrow 7 is qui\nrow 8 is qui\nrow 9 is qui\nSized for an");
        assert_eq!(t.cursor(), (2, 2));
        agent.feed(b"\x1b[1;1H");
        let mut t = seen(&part(&mut agent, (12, 5)), (12, 5));
        assert!(t.plain_screen().starts_with("row 0"), "{}", t.plain_screen());
        assert_eq!(t.cursor(), (0, 0));
    }

    #[test]
    fn a_bigger_window_shows_all_of_it() {
        let mut agent = Vt::new(10, 3, 0).unwrap();
        agent.feed(b"0123456789wrapped\r\nend");
        let mut t = seen(&part(&mut agent, (60, 6)), (60, 6));
        assert_eq!(t.plain_screen(), format!("0123456789\nwrapped\nend\n\n\n{HINT}"));
        assert_eq!(t.cursor(), (3, 2));
        assert_eq!(t.dec_mode(2004), Some(false));
        agent.feed(b"\x1b[?2004h");
        t.feed(&part(&mut agent, (60, 6)));
        assert_eq!(t.dec_mode(2004), Some(true));
        let mut old = seen(b"\x1b[3;1Hleft over from before", (60, 6));
        old.feed(&part(&mut agent, (60, 6)));
        assert!(!old.plain_screen().contains("before"));
    }

    #[test]
    fn colours_carry_over_and_wide_characters_are_not_cut_in_half() {
        let mut style = Vec::new();
        assert_eq!(fit(b"ab\x1b[31mcdef\x1b[1m", 3, &mut style), b"ab\x1b[31mc\x1b[1m");
        assert_eq!(style, b"\x1b[31m\x1b[1m");
        fit(b"\x1b[0m", 3, &mut style);
        assert!(style.is_empty());
        assert_eq!(fit("a\u{6f22}\u{5b57}b".as_bytes(), 4, &mut style), "a\u{6f22}".as_bytes());
        assert_eq!(
            fit(b"\x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\", 2, &mut style),
            b"\x1b]8;;http://x\x1b\\li\x1b]8;;\x1b\\"
        );
        for broken in ["\x1b", "\x1b[", "\x1b[31", "\x1b]8;;", "\x1b\u{e9}"] {
            fit(broken.as_bytes(), 5, &mut style);
        }
    }

    #[test]
    fn only_that_key_leaves() {
        assert!(leaves(b"\x1c") && leaves(b"\x1b[92;5u"));
        assert!(!leaves(b"\x1b[200~a\x1cb\x1b[201~"), "pasted");
        assert!(has_key(b"\x1a", SUSPEND, SUSPEND_KITTY) && has_key(b"\x1b[122;5u", SUSPEND, SUSPEND_KITTY));
        assert!(!leaves(b"\\") && !leaves(b"\x03") && !leaves(b"\x1b[92u"));
    }

    #[test]
    fn leaving_switches_everything_off_again() {
        let mut t = seen(b"\x1b[?1049h\x1b[?1003h\x1b[?1006h\x1b[?2004h\x1b[?1h\x1b[>1u\x1b[?25l", (20, 5));
        t.feed(PLAIN);
        for mode in [1049, 1003, 1006, 2004, 1] {
            assert_eq!(t.dec_mode(mode), Some(false), "{mode}");
        }
        assert_eq!((t.dec_mode(25), t.kitty_keyboard_flags()), (Some(true), 0));
    }
}
