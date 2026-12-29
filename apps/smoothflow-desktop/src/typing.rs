//! A terminal's keyboard, mouse and clipboard, and the find bar. What they do
//! is [`smoothflow_desktop::app_core::Core`]'s to say; this translates between
//! it and GPUI.

use std::ops::Range;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::*;
use smooth_flow_client::keymap::Action;
use smooth_flow_client::pane::PaneId;

use smoothflow_desktop::app_core::{At, Core};
use smoothflow_desktop::ghostty::{self, mods};
use smoothflow_desktop::layout::{PANE_HEADER, PANE_PADDING};
use smoothflow_desktop::links::{Target, ThisComputer};
use smoothflow_desktop::paste;
use smoothflow_desktop::terminal::Link;

use crate::sidebar::with_chord;
use crate::ui::{self, *};
use crate::workspace::{Workspace, FIND};

const FIND_WIDTH: f32 = 320.0;
/// One or two letters are found all over: wait whether more come.
const FIND_WAIT: Duration = Duration::from_millis(250);
/// How often there is a look for new output while the find bar is open.
const FIND_AGAIN: Duration = Duration::from_millis(250);
/// How often a terminal scrolls a row while the mouse is held outside.
const SCROLL_ON: Duration = Duration::from_millis(50);

/// What this window knows about the mouse and the input method.
#[derive(Default)]
pub struct Typing {
    /// Text the input method is still composing.
    pub composing: String,
    /// The link under the mouse.
    pub link: Option<(PaneId, Link)>,
    /// The last place of the mouse, by the pane it was counted from.
    at: Option<(PaneId, At)>,
    is_scrolling: bool,
    is_finding: bool,
    /// The needle's changes, to know the last one.
    needle: usize,
}

#[cfg(not(feature = "drive"))]
mod clipboard {
    use gpui_kit::{App, ClipboardItem};

    pub fn write(item: ClipboardItem, cx: &App) {
        cx.write_to_clipboard(item);
    }

    pub fn read(cx: &App) -> Option<ClipboardItem> {
        cx.read_from_clipboard()
    }
}

/// While the window is driven for tests, the person's clipboard is theirs.
#[cfg(feature = "drive")]
pub mod clipboard {
    use std::sync::Mutex;

    use gpui_kit::{App, ClipboardItem};

    static KEPT: Mutex<Option<ClipboardItem>> = Mutex::new(None);

    pub fn write(item: ClipboardItem, _: &App) {
        if let Ok(mut kept) = KEPT.lock() {
            *kept = Some(item);
        }
    }

    pub fn read(_: &App) -> Option<ClipboardItem> {
        KEPT.lock().ok()?.clone()
    }
}

fn mod_bits(m: Modifiers) -> u16 {
    let all = [(m.shift, mods::SHIFT), (m.control, mods::CTRL), (m.alt, mods::ALT)];
    all.iter().filter(|(is, _)| *is).map(|(_, bit)| bit).sum()
}

const fn button_of(b: MouseButton) -> Option<ghostty::MouseButton> {
    match b {
        MouseButton::Left => Some(ghostty::MouseButton::Left),
        MouseButton::Right => Some(ghostty::MouseButton::Right),
        MouseButton::Middle => Some(ghostty::MouseButton::Middle),
        MouseButton::Navigate(_) => None,
    }
}

impl Workspace {
    /// Where the mouse is, counted from the terminal in `pane`.
    fn at(&self, pane: PaneId, to: Point<Pixels>, m: Modifiers) -> Option<At> {
        let f = self.frames.iter().find(|f| f.pane == pane)?;
        let cell = self.metrics?;
        let (left, top) = self.pane_origin;
        let from = |at: Pixels, origin: f32, edge: f64| f64::from(f32::from(at) - origin - PANE_PADDING) - edge;
        Some(At {
            x: from(to.x, left, f.rect.x) / f64::from(cell.width),
            y: from(to.y, top + PANE_HEADER, f.rect.y) / f64::from(cell.height),
            mods: mod_bits(m),
        })
    }

    // ── the mouse ───────────────────────────────────────────────────────

    pub(crate) fn mouse_down(&mut self, pane: PaneId, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus.clone(), cx);
        if self.surfaces.focused_pane() != pane {
            self.focus_pane(pane);
            self.changed(cx);
        }
        let (Some(at), Some(button)) = (self.at(pane, ev.position, ev.modifiers), button_of(ev.button)) else {
            return;
        };
        if ev.button == MouseButton::Left && ev.modifiers.secondary() {
            if let Some(link) = self.link_at(pane, at) {
                self.open_link(pane, &link.text, cx);
                return;
            }
        }
        if ev.button == MouseButton::Middle && (!self.tracks_mouse(pane) || ev.modifiers.shift) {
            self.paste_selection(cx);
            return;
        }
        let now = self.started.elapsed();
        self.press(pane, button, at, now);
        cx.notify();
    }

    /// The mouse moved anywhere, also outside the window while a button is
    /// held.
    pub(crate) fn mouse_moved(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((pane, _)) = self.held() else { return };
        let Some(at) = self.at(pane, ev.position, ev.modifiers) else { return };
        let now = self.started.elapsed();
        if ev.pressed_button.is_none() {
            // The release went to another window.
            self.let_go(at, cx);
            return;
        }
        self.typing.at = Some((pane, at));
        if self.moved(pane, at, now) {
            cx.notify();
        }
        self.keep_scrolling(cx);
    }

    /// The mouse moved over the terminal in `pane` with nothing held.
    pub(crate) fn mouse_over(&mut self, pane: PaneId, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.held().is_some() {
            return;
        }
        let Some(at) = self.at(pane, ev.position, ev.modifiers) else { return };
        let is_same_cell = |(p, was): (PaneId, At)| p == pane && was.x.floor() == at.x.floor() && was.y.floor() == at.y.floor();
        if self.typing.at.replace((pane, at)).is_some_and(is_same_cell) {
            return;
        }
        let now = self.started.elapsed();
        self.moved(pane, at, now);
        let link = self.link_at(pane, at).map(|l| (pane, l));
        if self.typing.link != link {
            self.typing.link = link;
            cx.notify();
        }
    }

    pub(crate) fn mouse_left(&mut self, cx: &mut Context<Self>) {
        self.typing.at = None;
        if self.typing.link.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn mouse_up(&mut self, ev: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some((pane, _)) = self.held() else { return };
        if let Some(at) = self.at(pane, ev.position, ev.modifiers) {
            self.let_go(at, cx);
        }
    }

    fn let_go(&mut self, at: At, cx: &mut Context<Self>) {
        let now = self.started.elapsed();
        let _selected = self.released(at, now);
        // Text that is selected can be pasted with the middle button there.
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if let Some(text) = _selected {
            cx.write_to_primary(ClipboardItem::new_string(text));
        }
        cx.notify();
    }

    fn keep_scrolling(&mut self, cx: &Context<Self>) {
        if self.typing.is_scrolling || !self.held().is_some_and(|(_, scrolls)| scrolls) {
            return;
        }
        self.typing.is_scrolling = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(SCROLL_ON).await;
            let goes_on = this.update(cx, |ws, cx| {
                let at = ws.typing.at.filter(|(p, _)| ws.held() == Some((*p, true)));
                if let Some((_, at)) = at {
                    let now = ws.started.elapsed();
                    ws.scroll_on(at, now);
                    cx.notify();
                }
                ws.typing.is_scrolling = at.is_some();
                at.is_some()
            });
            if !goes_on.unwrap_or(false) {
                break;
            }
        })
        .detach();
    }

    // ── links ───────────────────────────────────────────────────────────

    pub(crate) fn open_link(&mut self, pane: PaneId, link: &str, cx: &mut Context<Self>) {
        match self.link_target(pane, link, &ThisComputer) {
            Target::Web(url) => cx.open_url(&url),
            Target::Open(path) => cx.open_with_system(&path),
            Target::Reveal(path) => cx.reveal_path(&path),
            Target::Refused => {
                self.notice = Some(format!("“{link}” isn't a web address or a file that is there."));
                self.changed(cx);
            }
        }
    }

    // ── the clipboard ───────────────────────────────────────────────────

    /// Copy what is selected in the terminal. `false` when nothing is.
    pub(crate) fn copy_selected(&self, cx: &App) -> bool {
        let text = self.copied();
        if let Some(text) = &text {
            clipboard::write(ClipboardItem::new_string(text.clone()), cx);
        }
        text.is_some()
    }

    pub(crate) fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(item) = clipboard::read(cx) {
            self.paste_item(item, cx);
        }
    }

    /// What the middle button pastes.
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn paste_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_primary() {
            self.paste_item(item, cx);
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    #[allow(clippy::unused_self, clippy::needless_pass_by_ref_mut, reason = "only Linux has such a selection")]
    fn paste_selection(&mut self, _: &mut Context<Self>) {}

    fn paste_item(&mut self, item: ClipboardItem, cx: &mut Context<Self>) {
        if self.typing_to().is_none() {
            return;
        }
        let mut files = Vec::new();
        let mut picture = None;
        for e in &item.entries {
            match e {
                ClipboardEntry::ExternalPaths(p) => files.extend(p.paths().iter().cloned()),
                ClipboardEntry::Image(i) => picture = picture.or(Some(i)),
                ClipboardEntry::String(_) => {}
            }
        }
        if !files.is_empty() {
            self.paste_files(&files, false);
            self.changed(cx);
        } else if let Some(text) = item.text().filter(|t| !t.is_empty()) {
            Core::paste(self, &text);
            cx.notify();
        } else if let Some(i) = picture {
            self.paste_picture(i.clone(), cx);
        }
    }

    /// A picture is saved, and the program gets its path: that is how the
    /// agents take one.
    fn paste_picture(&mut self, picture: Image, cx: &mut Context<Self>) {
        if !self.is_this_computer() {
            self.notice = Some("Your agents run on another computer, which can't see a picture of this one.".into());
            self.changed(cx);
            return;
        }
        let to = self.typing_to().map(str::to_string);
        cx.spawn(async move |this, cx| {
            let saved = cx
                .background_spawn(async move {
                    let ending = picture.format.extension();
                    let (bytes, ending) = paste::for_agents(picture.bytes, ending).ok_or("it can't be read")?;
                    paste::save(&bytes, ending, &paste::folder()).map_err(|e| e.to_string())
                })
                .await;
            this.update(cx, |ws, cx| {
                match saved {
                    // Somebody who went on elsewhere doesn't want it there.
                    Ok(path) if ws.typing_to().map(str::to_string) == to => ws.paste_files(&[path], false),
                    Ok(_) => {}
                    Err(why) => ws.notice = Some(format!("The picture couldn't be pasted: {why}")),
                }
                ws.changed(cx);
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn drop_files(&mut self, pane: PaneId, files: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus.clone(), cx);
        self.focus_pane(pane);
        self.paste_files(files.paths(), true);
        self.changed(cx);
    }

    // ── find ────────────────────────────────────────────────────────────

    /// The find bar is open or was closed: look for new output meanwhile.
    pub(crate) fn follow_find(&mut self, cx: &Context<Self>) {
        if self.typing.is_finding || self.finding().is_none() {
            return;
        }
        self.typing.is_finding = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(FIND_AGAIN).await;
            let goes_on = this.update(cx, |ws, cx| {
                if ws.find_again() {
                    cx.notify();
                }
                ws.typing.is_finding = ws.finding().is_some();
                ws.typing.is_finding
            });
            if !goes_on.unwrap_or(false) {
                break;
            }
        })
        .detach();
    }

    pub(crate) fn needle_typed(&mut self, needle: String, cx: &Context<Self>) {
        self.typing.needle += 1;
        let mine = self.typing.needle;
        if !(1..=2).contains(&needle.chars().count()) {
            self.find(&needle);
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FIND_WAIT).await;
            this.update(cx, |ws, cx| {
                if ws.typing.needle == mine {
                    ws.find(&needle);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn stop_finding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_find();
        window.focus(&self.focus.clone(), cx);
        self.changed(cx);
    }

    /// The bar over the terminal's top right.
    pub(crate) fn find_bar(&mut self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        self.finding()?;
        let p = t();
        let field = self.line(FIND, "Find", "", window, cx);
        let count = self.found().and_then(|t| t.find()).filter(|f| !f.needle.is_empty()).map(|f| f.count());
        let button = |id: &'static str, icon: IconName, about: String| {
            let el = div()
                .id(id)
                .size(px(20.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(|s| s.bg(c(p.hover)))
                .child(ui::icon(icon, 12.0, p.muted));
            hint(el, about)
        };
        let step = |action: Action| Self::on(cx, move |ws, _, cx| ws.act(action, cx));
        let previous = with_chord("Find Previous", &self.chord_hint(Action::FindPrevious));
        let next = with_chord("Find Next", &self.chord_hint(Action::FindNext));
        Some(
            row(2.0)
                .key_context("Find")
                .w(px(FIND_WIDTH.min(width - 24.0)))
                .h(px(32.0))
                .pl(px(8.0))
                .pr(px(5.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(c(p.border_strong))
                .bg(c(p.panel_ground))
                .shadow_md()
                .occlude()
                .child(ui::icon(IconName::Search, 12.0, p.muted))
                .child(plain_field(&field))
                .children(count.map(|n| text(MICRO, p.muted, n).flex_none().px(px(4.0))))
                .child(button("find-older", IconName::ChevronUp, next).on_click(step(Action::FindNext)))
                .child(button("find-newer", IconName::ChevronDown, previous).on_click(step(Action::FindPrevious)))
                .child(button("find-close", IconName::X, "Close".into()).on_click(Self::on(cx, |ws, window, cx| ws.stop_finding(window, cx)))),
        )
    }

    // ── what is drawn over a terminal ───────────────────────────────────

    /// Takes the input method's text and follows a held mouse. It covers the
    /// window and draws nothing.
    pub(crate) fn listener(&self, cx: &Context<Self>) -> Canvas<()> {
        let ws = cx.entity();
        let focus = self.focus.clone();
        let is_typed_into = self.typing_to().is_some();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                if is_typed_into {
                    window.handle_input(&focus, ElementInputHandler::new(bounds, ws.clone()), cx);
                }
                let on = ws.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        on.update(cx, |ws, cx| ws.mouse_moved(ev, cx));
                    }
                });
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        ws.update(cx, |ws, cx| ws.mouse_up(ev, cx));
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }

    /// The focused terminal's cursor in the window.
    fn caret(&self) -> Option<Bounds<Pixels>> {
        let m = self.metrics?;
        let pane = self.surfaces.focused_pane();
        let f = self.frames.iter().find(|f| f.pane == pane)?;
        let (row, col) = self.terminals.get(self.typing_to()?)?.cursor();
        #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss, reason = "pixels and small grid indices")]
        let at = point(
            px(self.pane_origin.0 + f.rect.x as f32 + PANE_PADDING + col as f32 * m.width),
            px(self.pane_origin.1 + f.rect.y as f32 + PANE_HEADER + PANE_PADDING + row as f32 * m.height),
        );
        Some(Bounds::new(at, size(px(m.width), px(m.height))))
    }
}

fn utf16(s: &str) -> usize {
    s.encode_utf16().count()
}

/// A terminal has no text to edit: only what is being composed can change.
impl EntityInputHandler for Workspace {
    fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let end = utf16(&self.typing.composing);
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        Some(0..utf16(&self.typing.composing)).filter(|r| !r.is_empty())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        // What was composed so far counts as typed.
        let said = std::mem::take(&mut self.typing.composing);
        self.text(&said);
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, said: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.typing.composing.clear();
        self.text(said);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, said: &str, _: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        self.typing.composing = said.to_string();
        cx.notify();
    }

    fn bounds_for_range(&mut self, _: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        self.caret()
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}
