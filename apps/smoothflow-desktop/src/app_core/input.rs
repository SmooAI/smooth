//! What typing, the mouse and the clipboard do to a terminal, and finding in
//! it. The Mac's `TerminalSurfaceView`, `TerminalPaste`, `TerminalFind` and
//! `TerminalLink`.

use std::path::PathBuf;
use std::time::Duration;

use smooth_flow_client::gate::CenterTab;
use smooth_flow_client::pane::PaneId;

use super::Core;
use crate::frames;
use crate::ghostty::{mods, KeyPress, Mouse, MouseAction, MouseButton, Scroll, Select};
use crate::links::{self, Target};
use crate::paste::Shell;
use crate::terminal::{Link, TerminalModel};

/// The mouse over a terminal, in cells from its top left; a fraction is a place
/// in a cell, and it may be outside.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct At {
    pub x: f64,
    pub y: f64,
    /// [`mods`] bits.
    pub mods: u16,
}

/// A button that went down in a terminal and is still held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub pane: PaneId,
    id: String,
    button: MouseButton,
    /// The program is told of it. Else it selects.
    is_programs: bool,
    /// It is above (-1) or below (1): the terminal scrolls on.
    scrolls: i32,
}

fn report(at: At, size: (usize, usize), action: MouseAction, button: MouseButton, is_held: bool) -> Mouse {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped to the grid")]
    let cell = |v: f64, n: usize| v.clamp(0.0, n.saturating_sub(1) as f64) as u16;
    Mouse {
        action,
        button,
        mods: at.mods,
        is_held,
        col: cell(at.x, size.0),
        row: cell(at.y, size.1),
    }
}

impl Core {
    // ── typing ──────────────────────────────────────────────────────────

    /// The session that gets what is typed, if one does.
    #[must_use]
    pub fn typing_to(&self) -> Option<&str> {
        let is_covered = self.dialog.is_some() || self.sheet.is_some() || self.search.is_some() || self.page.is_some();
        if is_covered || self.center != CenterTab::Terminal {
            return None;
        }
        let id = self.surfaces.focused_session()?;
        (self.attached.contains_key(id) && self.terminals.contains_key(id)).then_some(id)
    }

    /// Send what somebody typed or pasted. That brings the live screen back
    /// and lets go of the selection.
    pub(super) fn type_into(&mut self, id: &str, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if let Some(t) = self.terminals.get_mut(id) {
            t.scroll(Scroll::Bottom);
            t.select_all(false);
        }
        self.out.send(frames::input(id, bytes));
    }

    fn typed(&mut self, bytes: impl FnOnce(&mut TerminalModel) -> Vec<u8>) {
        let Some(id) = self.typing_to().map(str::to_string) else { return };
        let bytes = self.terminals.get_mut(&id).map(bytes).unwrap_or_default();
        self.type_into(&id, &bytes);
    }

    /// Text the system's input method is done with.
    pub fn text(&mut self, said: &str) {
        self.typed(|t| {
            t.key(KeyPress {
                text: said,
                ..KeyPress::default()
            })
        });
    }

    // ── the clipboard ───────────────────────────────────────────────────

    /// The text selected in the terminal that has the keyboard.
    #[must_use]
    pub fn copied(&self) -> Option<String> {
        self.terminals.get(self.typing_to()?)?.selected().filter(|s| !s.is_empty())
    }

    pub fn paste(&mut self, text: &str) {
        if !text.is_empty() {
            self.typed(|t| t.paste(text));
        }
    }

    pub fn select_all(&mut self) {
        if let Some(id) = self.typing_to().map(str::to_string) {
            if let Some(t) = self.terminals.get_mut(&id) {
                t.select_all(true);
            }
        }
    }

    pub fn select_none(&mut self) {
        if let Some(id) = self.typing_to().map(str::to_string) {
            if let Some(t) = self.terminals.get_mut(&id) {
                t.select_all(false);
            }
        }
    }

    /// Whether the agents run on this computer, so that a file here is a file
    /// there.
    #[must_use]
    pub fn is_this_computer(&self) -> bool {
        self.endpoint.as_ref().is_some_and(crate::discovery::Endpoint::is_this_computer)
    }

    /// Files as their paths. A dropped one gets a blank after it, to go on
    /// typing.
    pub fn paste_files(&mut self, files: &[PathBuf], is_dropped: bool) {
        if files.is_empty() || self.typing_to().is_none() {
            return;
        }
        if !self.is_this_computer() {
            self.notice = Some("Your agents run on another computer, which can't see files of this one.".into());
            return;
        }
        let typed = Shell::of(&self.home, cfg!(windows)).all_typed(files);
        self.paste(&if is_dropped { format!("{typed} ") } else { typed });
    }

    // ── the mouse ───────────────────────────────────────────────────────

    /// Whether the program in `pane` wants the mouse for itself.
    #[must_use]
    pub fn tracks_mouse(&self, pane: PaneId) -> bool {
        let id = self.surfaces.session_of(pane).filter(|id| self.attached.contains_key(*id));
        id.and_then(|id| self.terminals.get(id)).is_some_and(TerminalModel::tracks_mouse)
    }

    /// A button went down over `pane`. The program gets it if it asked for the
    /// mouse, unless Shift is held; else the left one selects.
    pub fn press(&mut self, pane: PaneId, button: MouseButton, at: At, now: Duration) {
        let Some(id) = self.surfaces.session_of(pane).map(str::to_string) else {
            return;
        };
        let is_programs = at.mods & mods::SHIFT == 0 && self.tracks_mouse(pane);
        let Some(t) = self.terminals.get_mut(&id) else { return };
        if is_programs {
            let bytes = t.mouse(report(at, t.size(), MouseAction::Press, button, true));
            t.select_all(false);
            self.out_mouse(&id, &bytes);
        } else if button == MouseButton::Left {
            t.select(Select::Press, at.x, at.y, at.mods & mods::ALT != 0, nanos(now));
        } else {
            return;
        }
        self.held = Some(Held {
            pane,
            id,
            button,
            is_programs,
            scrolls: 0,
        });
    }

    /// The mouse moved to `at`, counted from `pane`: the one the button went
    /// down in, or without one the pane below the mouse. `true` when it changed
    /// what is on screen.
    pub fn moved(&mut self, pane: PaneId, at: At, now: Duration) -> bool {
        if let Some(h) = self.held.clone() {
            let Some(t) = self.terminals.get_mut(&h.id) else { return false };
            if h.is_programs {
                let bytes = t.mouse(report(at, t.size(), MouseAction::Move, h.button, true));
                self.out_mouse(&h.id, &bytes);
                return false;
            }
            let scrolls = t.select(Select::Drag, at.x, at.y, at.mods & mods::ALT != 0, nanos(now));
            self.held = Some(Held { scrolls, ..h });
            return true;
        }
        if at.mods & mods::SHIFT == 0 && self.tracks_mouse(pane) {
            if let Some(id) = self.surfaces.session_of(pane).map(str::to_string) {
                let bytes = self
                    .terminals
                    .get_mut(&id)
                    .map(|t| t.mouse(report(at, t.size(), MouseAction::Move, MouseButton::None, false)));
                self.out_mouse(&id, &bytes.unwrap_or_default());
            }
        }
        false
    }

    /// The button that is held, and whether the terminal scrolls meanwhile.
    #[must_use]
    pub fn held(&self) -> Option<(PaneId, bool)> {
        self.held.as_ref().map(|h| (h.pane, h.scrolls != 0))
    }

    /// The mouse is held above or below the terminal: a row further.
    pub fn scroll_on(&mut self, at: At, now: Duration) {
        let Some(h) = self.held.clone().filter(|h| h.scrolls != 0) else { return };
        if let Some(t) = self.terminals.get_mut(&h.id) {
            let scrolls = t.select(Select::Tick, at.x, at.y, at.mods & mods::ALT != 0, nanos(now));
            self.held = Some(Held { scrolls, ..h });
        }
    }

    /// The button is up again. Returns the text it selected.
    pub fn released(&mut self, at: At, now: Duration) -> Option<String> {
        let h = self.held.take()?;
        let t = self.terminals.get_mut(&h.id)?;
        if h.is_programs {
            let bytes = t.mouse(report(at, t.size(), MouseAction::Release, h.button, false));
            self.out_mouse(&h.id, &bytes);
            return None;
        }
        t.select(Select::Release, at.x, at.y, at.mods & mods::ALT != 0, nanos(now));
        t.selected().filter(|s| !s.is_empty())
    }

    fn out_mouse(&self, id: &str, bytes: &[u8]) {
        if !bytes.is_empty() && self.attached.contains_key(id) {
            self.out.send(frames::input(id, bytes));
        }
    }

    // ── links ───────────────────────────────────────────────────────────

    /// The link in `pane` that is under the mouse.
    #[must_use]
    pub fn link_at(&self, pane: PaneId, at: At) -> Option<Link> {
        if at.x < 0.0 || at.y < 0.0 {
            return None;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "not negative, and link_at checks the rest")]
        let (col, row) = (at.x as usize, at.y as usize);
        self.terminals.get(self.surfaces.session_of(pane)?)?.link_at(col, row)
    }

    /// What a click on a link in `pane` does.
    #[must_use]
    pub fn link_target(&self, pane: PaneId, link: &str, files: &dyn links::Files) -> Target {
        let id = self.surfaces.session_of(pane);
        let said = id.and_then(|id| self.terminals.get(id)).and_then(TerminalModel::folder).map(PathBuf::from);
        let folder = said.or_else(|| self.folder_of(id?).map(PathBuf::from));
        let home = Some(PathBuf::from(&self.home)).filter(|h| h.is_absolute());
        match links::resolve(link, folder.as_deref(), home.as_deref(), files) {
            // The same path here is another file.
            Target::Open(_) | Target::Reveal(_) if !self.is_this_computer() => Target::Refused,
            target => target,
        }
    }

    /// The folder a session or an agent works in.
    fn folder_of(&self, id: &str) -> Option<String> {
        if let Some(s) = self.sessions.get(id) {
            return [&s.worktree, &s.project].into_iter().find(|f| !f.is_empty()).cloned();
        }
        let b = self.store.board.as_ref()?;
        b.root_of(b.known(smooth_flow_client::board_tab::agent_of(id)?)?)
    }

    // ── find ────────────────────────────────────────────────────────────

    /// The session the find bar is on.
    #[must_use]
    pub fn finding(&self) -> Option<&str> {
        self.finding.as_deref()
    }

    /// The terminal the find bar is on.
    #[must_use]
    pub fn found(&self) -> Option<&TerminalModel> {
        self.terminals.get(self.finding.as_deref()?)
    }

    pub(super) fn open_find(&mut self) {
        let Some(id) = self.typing_to().map(str::to_string) else { return };
        if self.finding.as_ref() != Some(&id) {
            self.close_find();
        }
        if let Some(t) = self.terminals.get_mut(&id) {
            // A selection is drawn over the matches.
            t.select_all(false);
            t.set_finding(true);
        }
        self.finding = Some(id);
    }

    pub fn close_find(&mut self) {
        if let Some(t) = self.finding.take().and_then(|id| self.terminals.get_mut(&id)) {
            t.set_finding(false);
        }
    }

    /// Look for something else.
    pub fn find(&mut self, needle: &str) {
        if let Some(t) = self.finding.as_ref().and_then(|id| self.terminals.get_mut(id)) {
            t.set_needle(needle);
        }
    }

    /// Next is the older one: what was said last is found first.
    pub fn step_find(&mut self, is_older: bool) {
        if self.finding.is_none() {
            self.open_find();
        } else if let Some(t) = self.finding.as_ref().and_then(|id| self.terminals.get_mut(id)) {
            t.step_find(is_older);
        }
    }

    /// Search again if there was output. `true` when something changed.
    pub fn find_again(&mut self) -> bool {
        self.finding
            .as_ref()
            .and_then(|id| self.terminals.get_mut(id))
            .is_some_and(TerminalModel::search_again)
    }
}

fn nanos(at: Duration) -> u64 {
    u64::try_from(at.as_nanos()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::path::Path;

    use base64::Engine as _;
    use smooth_flow_client::keymap::Action;

    use super::super::tests::{output, scrolled_shell, sent};
    use super::*;
    use crate::discovery::Endpoint;

    fn typed(rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>) -> String {
        let all = sent(rx);
        let one = |v: &serde_json::Value| base64::engine::general_purpose::STANDARD.decode(v["data_b64"].as_str().unwrap_or_default());
        all.iter().map(|v| String::from_utf8(one(v).expect("base64")).expect("text")).collect()
    }

    const fn at(x: f64, y: f64) -> At {
        At { x, y, mods: 0 }
    }

    const NOW: Duration = Duration::from_secs(1);

    #[test]
    fn text_of_an_input_method_is_typed_and_lets_go_of_the_selection() {
        let (mut c, mut rx, _) = scrolled_shell(3);
        c.select_all();
        assert!(c.copied().is_some_and(|s| s.starts_with("line 1\nline 2")));
        c.text("漢字");
        assert_eq!(typed(&mut rx), "漢字");
        assert_eq!(c.copied(), None);
        c.text("");
        assert!(sent(&mut rx).is_empty());
        c.page = Some(crate::pages::Page::Home);
        assert_eq!(c.typing_to(), None);
        c.text("a");
        c.paste("a");
        assert!(sent(&mut rx).is_empty(), "nobody types into what is covered");
    }

    #[test]
    fn a_drag_selects_and_scrolls_on_outside() {
        let (mut c, mut rx, pane) = scrolled_shell(100);
        c.press(pane, MouseButton::Left, at(0.1, 20.5), NOW);
        assert!(c.moved(pane, at(5.9, 20.5), NOW));
        assert_eq!(c.held(), Some((pane, false)));
        assert_eq!(c.released(at(5.9, 20.5), NOW).as_deref(), Some("line 9"));
        assert_eq!(c.copied().as_deref(), Some("line 9"));
        assert_eq!(c.held(), None);

        let later = Duration::from_secs(9);
        c.press(pane, MouseButton::Left, at(3.0, 5.5), later);
        c.moved(pane, at(3.0, -1.0), later);
        assert_eq!(c.held(), Some((pane, true)));
        c.scroll_on(at(3.0, -1.0), later);
        assert!(!c.terminals["fs-1"].at_bottom());
        assert!(c.released(at(3.0, -1.0), later).is_some());
        c.scroll_on(at(3.0, -1.0), later);
        assert!(sent(&mut rx).is_empty(), "none of it is the program's");
        assert_eq!(c.released(at(0.0, 0.0), later), None, "nothing was held");
    }

    #[test]
    fn a_program_gets_its_mouse_unless_shift_is_held() {
        let (mut c, mut rx, pane) = scrolled_shell(3);
        output(&mut c, 2, "\x1b[?1003h\x1b[?1006h");
        assert!(c.tracks_mouse(pane));
        c.press(pane, MouseButton::Right, at(2.5, 1.5), NOW);
        assert_eq!(typed(&mut rx), "\x1b[<2;3;2M");
        c.moved(pane, at(-4.0, 900.0), NOW);
        assert_eq!(typed(&mut rx), "\x1b[<34;1;24M", "outside counts as the edge");
        assert_eq!(c.released(at(1.0, 1.0), NOW), None);
        assert_eq!(typed(&mut rx), "\x1b[<2;2;2m");
        c.moved(pane, at(7.0, 1.0), NOW);
        assert_eq!(typed(&mut rx), "\x1b[<35;8;2M");
        let shifted = At {
            mods: mods::SHIFT,
            ..at(0.1, 0.5)
        };
        c.press(pane, MouseButton::Left, shifted, NOW);
        c.moved(pane, At { x: 3.9, ..shifted }, NOW);
        assert_eq!(c.released(At { x: 3.9, ..shifted }, NOW).as_deref(), Some("line"));
        assert!(sent(&mut rx).is_empty());
    }

    #[test]
    fn files_are_pasted_as_paths_only_where_the_agents_can_see_them() {
        let (mut c, mut rx, _) = scrolled_shell(1);
        c.paste_files(&["/a b".into(), "/c".into()], false);
        let one = Shell::of("/home/d", cfg!(windows)).all_typed(&["/a b".into(), "/c".into()]);
        assert_eq!(typed(&mut rx), one);
        c.paste_files(&["/c".into()], true);
        assert_eq!(typed(&mut rx), "/c ", "go on typing after a drop");
        c.paste_files(&[], true);
        c.endpoint = Some(Endpoint {
            addr: "192.0.2.7:80".into(),
            token: None,
        });
        c.paste_files(&["/c".into()], true);
        assert!(sent(&mut rx).is_empty());
        assert!(c.notice.as_deref().is_some_and(|n| n.contains("another computer")));
    }

    #[test]
    #[cfg(unix)]
    fn a_link_is_looked_for_where_the_shell_is() {
        struct Only(&'static str);
        impl links::Files for Only {
            fn exists(&self, p: &Path) -> bool {
                p == Path::new(self.0)
            }
            fn is_dir(&self, _: &Path) -> bool {
                false
            }
            fn is_program(&self, _: &Path) -> bool {
                false
            }
        }
        let (mut c, _rx, pane) = scrolled_shell(1);
        output(&mut c, 2, "see src/a.rs:3 ok");
        let link = c.link_at(pane, at(6.5, 1.5)).expect("a link");
        assert_eq!(link.text, "src/a.rs:3");
        assert_eq!(c.link_at(pane, at(-1.0, 1.0)), None);
        assert_eq!(c.link_target(pane, &link.text, &Only("/w/src/a.rs")), Target::Refused, "no folder is known");
        output(&mut c, 3, "\x1b]7;file:///w\x07");
        assert_eq!(c.link_target(pane, &link.text, &Only("/w/src/a.rs")), Target::Open("/w/src/a.rs".into()));
        c.endpoint = None;
        assert_eq!(
            c.link_target(pane, &link.text, &Only("/w/src/a.rs")),
            Target::Refused,
            "another computer's file"
        );
        assert!(matches!(c.link_target(pane, "https://smoo.ai", &Only("")), Target::Web(_)));
    }

    #[test]
    fn find_opens_on_the_focused_terminal_and_steps() {
        let (mut c, _rx, _) = scrolled_shell(100);
        c.act(Action::Find);
        assert_eq!(c.finding(), Some("fs-1"));
        c.find("line 5");
        let count = |c: &Core| c.found().and_then(|t| t.find()).map(crate::find::Find::count);
        assert_eq!(count(&c).as_deref(), Some("11 found"));
        c.act(Action::FindNext);
        assert_eq!(count(&c).as_deref(), Some("1 of 11"));
        c.act(Action::FindPrevious);
        assert_eq!(count(&c).as_deref(), Some("11 of 11"));
        output(&mut c, 2, "line 5!\r\n");
        assert!(c.find_again());
        assert!(!c.find_again());
        c.close_find();
        assert_eq!((c.finding(), count(&c)), (None, None));
        c.act(Action::FindNext);
        assert_eq!(c.finding(), Some("fs-1"), "it asks what for");
        c.apply(crate::net::Event::Frame(frames::Inbound::Removed("fs-1".into())));
        assert_eq!(c.finding(), None, "the terminal is gone");
    }
}
