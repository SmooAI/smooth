//! Drawing the window (Client Spec §4): the tab bar, the approval bar and the
//! pane tree of GPU-rendered terminals, with the sidebar at the left, the
//! panel at the right and what lies on top ([`crate::overlay`]). Nothing here
//! decides anything; it reads `Workspace` and calls back into it.

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Copy, Paste, SelectAll};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::*;
use smooth_flow_client::board::harness_title;
use smooth_flow_client::board_tab::agent_of;
use smooth_flow_client::gate::CenterTab;
use smooth_flow_client::keymap::Action;
use smooth_flow_client::pane::{Divider, PaneId, Rect};
use smooth_flow_client::title;

use smoothflow_desktop::app_core::{unix_now, PaneFrame};
use smoothflow_desktop::layout::{CellMetrics, PANE_HEADER, PANE_PADDING};
use smoothflow_desktop::pages;

use crate::menus::{CheckForUpdates, Run};
use crate::panel::PANEL_WIDTH;
use crate::sidebar::{eid, menu_item, with_chord, SIDEBAR_WIDTH};
use crate::ui::{self, *};
use crate::workspace::{FieldBack, FieldNext, Leave, SearchDown, SearchUp, What, Workspace};

const TAB_BAR_HEIGHT: f32 = 34.0;
const APPROVAL_HEIGHT: f32 = 76.0;
const CENTER_TABS_HEIGHT: f32 = 32.0;
/// How wide a divider is for the pointer.
const GRAB: f32 = 7.0;

/// How faint (SGR 2) text is drawn: the run's colour at this alpha.
const FAINT_ALPHA: f32 = 0.5;

/// Measure one terminal cell from the font, through GPUI's text system.
fn measure(font_size: f32, window: &Window) -> CellMetrics {
    let ts = window.text_system();
    let id = ts.resolve_font(&font(mono_family()));
    let size = px(font_size);
    let advance = ts.advance(id, size, 'm').ok().map(|s| f32::from(s.width));
    CellMetrics::measured(font_size, advance, f32::from(ts.ascent(id, size)), f32::from(ts.descent(id, size)))
}

/// An element placed at `r` inside the pane area.
#[allow(clippy::cast_possible_truncation, reason = "pixel coordinates")]
fn placed(r: Rect) -> Div {
    div()
        .absolute()
        .left(px(r.x as f32))
        .top(px(r.y as f32))
        .w(px(r.w as f32))
        .h(px(r.h as f32))
        .overflow_hidden()
}

/// Whether the window is the one that is used. Driven for tests, it stays in
/// the back and counts as used.
fn is_active(window: &Window) -> bool {
    window.is_window_active() || cfg!(feature = "drive")
}

/// What a right click on a terminal offers.
fn pane_menu(menu: PopupMenu, ws: &WeakEntity<Workspace>, has_selection: bool) -> PopupMenu {
    let run = |label: &str, a: Action| menu_item(ws, label.to_string(), move |ws, _, cx| ws.act(a, cx));
    let copy = menu_item(ws, "Copy", |ws, _, cx| {
        ws.copy_selected(cx);
    });
    menu.item(copy.disabled(!has_selection))
        .item(menu_item(ws, "Paste", |ws, _, cx| ws.paste_clipboard(cx)))
        .item(menu_item(ws, "Select All", |ws, _, _| ws.select_all()))
        .item(PopupMenuItem::separator())
        .item(run("Find…", Action::Find))
        .item(PopupMenuItem::separator())
        .item(run("Split Right", Action::SplitRight))
        .item(run("Split Down", Action::SplitDown))
        .item(PopupMenuItem::separator())
        .item(run("Close Pane", Action::ClosePane))
}

impl Workspace {
    fn tab_title(&self, i: usize) -> String {
        let Some(tab) = self.surfaces.tabs.get(i) else { return String::new() };
        if let Some(b) = &tab.board {
            return b.title.clone();
        }
        tab.sessions
            .get(&tab.focused)
            .and_then(|id| self.sessions.get(id))
            .map_or_else(|| "empty".to_string(), |s| title::tab_title(s, &self.home))
    }

    fn tab_bar(&self, cx: &Context<Self>) -> Div {
        let p = t();
        let tabs = (0..self.surfaces.tabs.len()).map(|i| {
            let title = self.tab_title(i);
            let is_on = i == self.surfaces.active;
            let look = Type(12.0, if is_on { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM });
            let close = div()
                .id(("close-tab", i))
                .size(px(16.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .hover(|s| s.bg(c(p.hover)))
                .child(ui::icon(IconName::X, 10.0, p.faint))
                .on_click(cx.listener(move |ws, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    ws.select_tab(i);
                    ws.act(Action::CloseTab, cx);
                }));
            let el = row(6.0)
                .id(("tab", i))
                .flex_1()
                .min_w(px(96.0))
                .max_w(px(220.0))
                .h(px(24.0))
                .pl(px(10.0))
                .pr(px(5.0))
                .rounded(px(6.0))
                .border_1()
                .cursor_pointer()
                .child(line(look, if is_on { p.ink } else { p.muted }, title.clone()).flex_1())
                .child(close);
            let el = if is_on {
                el.bg(c(p.surface)).border_color(c(p.border_strong))
            } else {
                el.border_color(Hsla::transparent_black()).hover(|s| s.bg(c(p.hover)))
            };
            hint(el, title).on_click(Self::on(cx, move |ws, _, _| ws.select_tab(i)))
        });
        let new = div()
            .id("new-tab")
            .size(px(24.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(|s| s.bg(c(p.hover)))
            .child(ui::icon(IconName::Plus, 12.0, p.muted));
        let new = hint(new, with_chord("New Tab", &self.chord_hint(Action::NewTab)));
        let strip = row(4.0)
            .id("tabs")
            .flex_1()
            .overflow_x_scroll()
            .children(tabs)
            .child(new.on_click(Self::on(cx, |ws, _, cx| ws.act(Action::NewTab, cx))));
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(TAB_BAR_HEIGHT))
            .px(px(8.0))
            .bg(c(p.ground))
            .border_b_1()
            .border_color(c(p.border))
            .child(strip)
    }

    /// Terminal | Diff for the focused session (spec §4). A tab the session
    /// can't have is greyed, with why, never hidden.
    fn center_tabs(&self, cx: &Context<Self>) -> Div {
        let p = t();
        let gate = self.gate();
        let mut bar = row(4.0)
            .flex_none()
            .h(px(CENTER_TABS_HEIGHT))
            .px(px(8.0))
            .bg(c(p.ground))
            .border_b_1()
            .border_color(c(p.border));
        for (tab, action, label) in [
            (CenterTab::Terminal, Action::ViewTerminal, "Terminal"),
            (CenterTab::Diff, Action::ViewDiff, "Diff"),
        ] {
            let is_on = self.center == tab;
            let color = match (is_on, gate.allows(tab)) {
                (true, _) => p.ink,
                (_, true) => p.muted,
                _ => p.faint,
            };
            let el = text(LABEL, color, label)
                .id(eid("center", label))
                .px(px(10.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .cursor_pointer();
            let el = if is_on { el.bg(c(p.selection)) } else { el.hover(|s| s.bg(c(p.hover))) };
            let why = gate.why_not(tab).map_or_else(|| with_chord(label, &self.chord_hint(action)), Into::into);
            bar = bar.child(hint(el, why).on_click(Self::on(cx, move |ws, _, cx| ws.act(action, cx))));
        }
        bar
    }

    fn approval_bar(&self, cx: &Context<Self>) -> Option<Div> {
        let p = t();
        let (id, a) = self.focused_approval()?;
        let who = self.sessions.get(&id).map(|s| title::tab_title(s, &self.home)).unwrap_or_default();
        let answer = |id: &'static str, label: &'static str, action: Action, kind: Kind| {
            medium(button(id, label, kind, cx))
                .flex_none()
                .tooltip(with_chord(label, &self.chord_hint(action)))
                .on_click(Self::on(cx, move |ws, _, cx| ws.act(action, cx)))
        };
        Some(
            row(12.0)
                .flex_none()
                .h(px(APPROVAL_HEIGHT))
                .px(px(16.0))
                .bg(c(p.ground).blend(c(p.amber_wash)))
                .border_b_1()
                .border_color(c(p.amber_border))
                .child(glyph(smooth_flow_client::palette::Glyph::Ask))
                .child(
                    column(3.0)
                        .flex_1()
                        .child(line(CAPTION_STRONG, p.amber, format!("{} · {who}", a.heading)))
                        .child(text(CALLOUT, p.ink, a.text).font_family(mono_family()).line_clamp(2)),
                )
                .child(answer("deny", "Deny", Action::Deny, Kind::Danger))
                .child(answer("allow", "Allow", Action::Allow, Kind::Main)),
        )
    }

    /// Whose terminal it is, above it.
    fn pane_header(&self, pane: PaneId, is_focused: bool, cx: &Context<Self>) -> Stateful<Div> {
        let p = t();
        let look = Type(12.0, if is_focused { FontWeight::SEMIBOLD } else { FontWeight::NORMAL });
        let ink = if is_focused { p.ink } else { p.muted };
        let session = self.surfaces.session_of(pane);
        let name = session.and_then(agent_of);
        let agent = name.and_then(|n| self.store.board.as_ref()?.known(n));
        let mut all = row(8.0)
            .id(("pane-header", pane))
            .relative()
            .flex_none()
            .h(px(PANE_HEADER))
            .w_full()
            .px(px(12.0))
            .border_b_1()
            .border_color(c(p.border))
            .bg(c(if is_focused { p.surface } else { p.sidebar_ground }));
        if is_focused {
            all = all.child(div().absolute().top_0().left_0().w_full().h(px(1.5)).bg(c(p.border_focused)));
        }
        let (mark, said) = if let Some(a) = agent {
            let mark = if a.is_live {
                smooth_flow_client::palette::Glyph::of_agent(a)
            } else {
                smooth_flow_client::palette::Glyph::Quiet
            };
            (Some(mark), vec![a.name.clone(), a.runs_on(), a.doing()])
        } else if let Some(s) = session.and_then(|id| self.sessions.get(id)) {
            let note = self.attention.get(&s.id);
            let said = vec![
                title::tab_title(s, &self.home),
                harness_title(&s.kind).to_string(),
                pages::state_label(s.state, note, unix_now()),
                pages::reference(s),
            ];
            (Some(pages::state_glyph(s.state, note)), said)
        } else if let Some(name) = name {
            (None, vec![name.to_string()])
        } else {
            (None, vec!["empty · pick a session in the sidebar".to_string()])
        };
        let said: Vec<String> = said.into_iter().filter(|s| !s.is_empty()).collect();
        all = all.children(mark.map(glyph)).child(line(look, ink, said.join(" · ")).flex_1());
        let board = self.surfaces.tab().board.as_ref().filter(|_| agent.is_some());
        if let Some(b) = board.filter(|b| self.store.crew(&b.place).len() > 1) {
            let (label, about) = if b.only.is_some() {
                ("Show all", "Show everybody on this project")
            } else {
                ("Only this", "Give this agent the whole tab")
            };
            let el = pill(MICRO, p.muted, label)
                .id(("zoom", pane))
                .cursor_pointer()
                .hover(|s| s.border_color(c(p.border_focused)).text_color(c(p.ink)));
            let el = hint(el, with_chord(about, &self.chord_hint(Action::ZoomPane)));
            all = all.child(el.on_click(Self::on(cx, move |ws, _, cx| {
                ws.focus_pane(pane);
                ws.act(Action::ZoomPane, cx);
            })));
        }
        all
    }

    /// One pane: its header, then its session's terminal or a note.
    fn pane(&mut self, f: &PaneFrame, is_focused: bool, m: CellMetrics, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = t();
        let pane = f.pane;
        let body = Rect {
            y: f.rect.y + f64::from(PANE_HEADER),
            ..f.rect
        };
        let el = placed(f.rect)
            .flex()
            .flex_col()
            .bg(solid(p.terminal.background))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ws, _: &MouseDownEvent, window, cx| {
                    window.focus(&ws.focus.clone(), cx);
                    if ws.surfaces.focused_pane() != pane {
                        ws.focus_pane(pane);
                        ws.changed(cx);
                    }
                }),
            )
            // Wheel and trackpad: the history, or the program's mouse
            // reports / arrow keys (Ghostty's rules, `Core::wheel`).
            .on_scroll_wheel(cx.listener(move |ws, ev: &ScrollWheelEvent, _, cx| {
                let lines = f32::from(ev.delta.pixel_delta(px(m.height)).y) / m.height;
                let (col, row) = ws.cell_at(body, ev.position, m);
                if ws.wheel(pane, lines, col, row) {
                    cx.notify();
                }
            }))
            .child(self.pane_header(pane, is_focused, cx));
        let note = self.pane_hint(pane);
        let term = self.surfaces.session_of(pane).and_then(|id| self.terminals.get(id));
        let (Some(term), None) = (term, &note) else {
            let note = note.unwrap_or_else(|| "attaching…".to_string());
            let note = text(CALLOUT, p.muted, note).max_w(px(360.0)).text_center();
            return el.child(div().flex_1().flex().items_center().justify_center().p(px(16.0)).child(note));
        };
        let has_selection = term.selected().is_some_and(|s| !s.is_empty());
        let has_keyboard = is_focused && self.focus.is_focused(window) && is_active(window);
        let screen = self.screen(pane, term, has_keyboard, window, m);
        let is_programs = self.tracks_mouse(pane) && !window.modifiers().shift;
        let is_link = self.typing.link.as_ref().is_some_and(|(p, _)| *p == pane) && window.modifiers().secondary();
        let mut screen = screen.id(("screen", pane));
        for b in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
            screen = screen.on_mouse_down(b, cx.listener(move |ws, ev: &MouseDownEvent, window, cx| ws.mouse_down(pane, ev, window, cx)));
        }
        let screen = screen
            .cursor(if is_link {
                CursorStyle::PointingHand
            } else if is_programs {
                CursorStyle::Arrow
            } else {
                CursorStyle::IBeam
            })
            .on_mouse_move(cx.listener(move |ws, ev: &MouseMoveEvent, _, cx| ws.mouse_over(pane, ev, cx)))
            .on_hover(cx.listener(|ws, is: &bool, _, cx| {
                if !is {
                    ws.mouse_left(cx);
                }
            }))
            .drag_over::<ExternalPaths>(|s, _, _, _| s.border_2().border_color(c(t().border_focused)))
            .on_drop(cx.listener(move |ws, files: &ExternalPaths, window, cx| ws.drop_files(pane, files, window, cx)));
        // A program that uses the mouse has menus of its own.
        let el = if is_programs {
            el.child(screen)
        } else {
            let ws = cx.weak_entity();
            el.child(screen.context_menu(move |menu, _, _| pane_menu(menu, &ws, has_selection)))
        };
        let is_found = self.finding().is_some() && self.finding() == self.surfaces.session_of(pane);
        let bar = if is_found { self.find_bar(f.rect.w as f32, window, cx) } else { None };
        el.children(bar.map(|b| b.absolute().top(px(PANE_HEADER + 8.0)).right(px(12.0))))
    }

    /// The cell of a pane whose terminal is at `body` that is under `at`.
    fn cell_at(&self, body: Rect, at: Point<Pixels>, m: CellMetrics) -> (usize, usize) {
        let (ox, oy) = self.pane_origin;
        let cell = |at: f32, from: f64, origin: f32, size: f32| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a clamped, non-negative cell index")]
            let i = ((at - origin - from as f32 - PANE_PADDING) / size).max(0.0) as usize;
            i
        };
        (cell(f32::from(at.x), body.x, ox, m.width), cell(f32::from(at.y), body.y, oy, m.height))
    }

    /// A terminal's text, its cursor, and how far back it is scrolled.
    fn screen(&self, pane: PaneId, term: &smoothflow_desktop::terminal::TerminalModel, has_keyboard: bool, window: &Window, m: CellMetrics) -> Div {
        let p = t();
        let screen = term.screen(has_keyboard);
        let family = mono_family();
        let mut body = div()
            .absolute()
            .left(px(PANE_PADDING))
            .top(px(PANE_PADDING))
            .flex()
            .flex_col()
            .font_family(family)
            .text_size(px(self.saved.font_size))
            .line_height(px(m.height));
        for runs in &screen.rows {
            let mut text = String::new();
            let mut text_runs = Vec::with_capacity(runs.len() + 1);
            for run in runs {
                text.push_str(&run.text);
                let mut color = solid(run.fg);
                if run.faint {
                    color.a = FAINT_ALPHA;
                }
                text_runs.push(TextRun {
                    len: run.text.len(),
                    font: Font {
                        weight: if run.bold { FontWeight::BOLD } else { FontWeight::NORMAL },
                        style: if run.italic { FontStyle::Italic } else { FontStyle::Normal },
                        ..font(family)
                    },
                    color,
                    background_color: run.bg.map(solid),
                    underline: run.underline.then(|| UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(color),
                        wavy: false,
                    }),
                    strikethrough: run.strike.then(|| StrikethroughStyle {
                        thickness: px(1.0),
                        color: Some(color),
                    }),
                });
            }
            if text.is_empty() {
                text.push(' ');
                text_runs.push(TextRun {
                    len: 1,
                    font: font(family),
                    color: solid(p.terminal.foreground),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            body = body.child(div().h(px(m.height)).whitespace_nowrap().child(StyledText::new(text).with_runs(text_runs)));
        }
        let mut el = div().relative().flex_1().overflow_hidden().child(body);
        // Scrolled back: a quiet note of how far, top right, until typing
        // or Shift+End brings the screen back.
        let below = term.scrollbar().below();
        if below > 0 && self.finding() != self.surfaces.session_of(pane) {
            let s = if below == 1 { "" } else { "s" };
            let note = pill(MICRO, p.muted, format!("↑ {below} line{s} back · Shift+End"));
            el = el.child(note.absolute().top(px(6.0)).right(px(10.0)));
        }
        if let Some((row, col)) = screen.cursor.filter(|_| !has_keyboard) {
            #[allow(clippy::cast_precision_loss, reason = "small grid indices")]
            let (x, y) = (PANE_PADDING + col as f32 * m.width, PANE_PADDING + row as f32 * m.height);
            el = el.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(m.width))
                    .h(px(m.height))
                    .border_1()
                    .border_color(solid(p.terminal.cursor)),
            );
        }
        if has_keyboard && !self.typing.composing.is_empty() {
            let (row, col) = term.cursor();
            #[allow(clippy::cast_precision_loss, reason = "small grid indices")]
            let (x, y) = (PANE_PADDING + col as f32 * m.width, PANE_PADDING + row as f32 * m.height);
            el = el.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .h(px(m.height))
                    .whitespace_nowrap()
                    .font_family(family)
                    .text_size(px(self.saved.font_size))
                    .line_height(px(m.height))
                    .bg(solid(p.terminal.background))
                    .text_color(solid(p.terminal.foreground))
                    .underline()
                    .child(self.typing.composing.clone()),
            );
        }
        if let Some((_, link)) = self.typing.link.as_ref().filter(|(on, _)| *on == pane) {
            let is_ready = window.modifiers().secondary();
            if is_ready {
                #[allow(clippy::cast_precision_loss, reason = "small grid indices")]
                let lines = link.cells.iter().map(|s| {
                    div()
                        .absolute()
                        .left(px(PANE_PADDING + s.start as f32 * m.width))
                        .top(px(PANE_PADDING + (s.row + 1) as f32 * m.height - 1.0))
                        .w(px((s.end - s.start) as f32 * m.width))
                        .h(px(1.0))
                        .bg(solid(p.terminal.foreground))
                });
                el = el.children(lines);
            }
            let key = if cfg!(target_os = "macos") { "⌘-click opens" } else { "Ctrl+click opens" };
            let said = format!("{key} {}", link.text);
            let note = line(MICRO, p.muted, said).max_w(relative(0.8)).px(px(8.0)).py(px(3.0)).rounded(px(6.0));
            let note = note.border_1().border_color(c(p.border_strong)).bg(c(p.panel_ground));
            el = el.child(note.absolute().left(px(6.0)).bottom(px(6.0)));
        }
        el
    }

    /// The line between two panes, which can be dragged.
    fn divider(&self, i: usize, d: Divider, cx: &Context<Self>) -> Stateful<Div> {
        let p = t();
        let half = f64::from(GRAB) / 2.0;
        let (r, w) = (d.within, f64::from(GRAB));
        let (at, is_dragged) = (d.at.round(), self.ui.drag.is_some_and(|g| (g.a, g.b) == (d.a, d.b)));
        let grab = if d.is_horizontal {
            Rect { x: at - half, w, ..r }
        } else {
            Rect { y: at - half, h: w, ..r }
        };
        let mark = div().bg(c(if is_dragged { p.border_focused } else { p.border_strong }));
        let el = placed(grab).id(("divider", i)).flex().items_center().justify_center();
        let el = if d.is_horizontal {
            el.cursor_col_resize().child(mark.w(px(1.0)).h_full())
        } else {
            el.cursor_row_resize().child(mark.h(px(1.0)).w_full())
        };
        el.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if ev.click_count > 1 {
                    ws.move_divider(d, 0.5);
                } else {
                    ws.ui.drag = Some(d);
                }
                cx.notify();
            }),
        )
    }

    fn move_divider(&mut self, d: Divider, to: f64) {
        let tab = self.surfaces.tab_mut();
        tab.root = tab.root.setting_fraction(to, d.a, d.b);
    }

    fn drag(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.ui.drag else { return };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.ui.drag = None;
        } else {
            let (x, y) = (f32::from(ev.position.x) - self.pane_origin.0, f32::from(ev.position.y) - self.pane_origin.1);
            self.move_divider(d, d.fraction_at(f64::from(x), f64::from(y)));
        }
        cx.notify();
    }

    /// The page, or the tabs with their terminals.
    fn center(&mut self, size: (f32, f32), window: &mut Window, m: CellMetrics, cx: &mut Context<Self>) -> Div {
        let base = div().relative().flex().flex_col().w(px(size.0)).flex_none().h_full().overflow_hidden();
        if self.page.is_some() {
            // Nothing is attached while a page covers the terminals.
            self.layout(
                Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 0.0,
                    h: 0.0,
                },
                m,
            );
            return base.children(self.part(What::Page).map(|v| v.cached(StyleRefinement::default().size_full())));
        }
        // A click may have moved the focus to a session the tab can't show.
        self.sync_center();
        let has_tabs = self.surfaces.tabs.len() > 1;
        let approval = self.approval_bar(cx);
        let has_views = self.surfaces.tab().board.is_none() && self.surfaces.focused_session().is_some();
        let top = [
            (has_tabs, TAB_BAR_HEIGHT),
            (approval.is_some(), APPROVAL_HEIGHT),
            (has_views, CENTER_TABS_HEIGHT),
        ]
        .iter()
        .map(|(is, h)| if *is { *h } else { 0.0 })
        .sum::<f32>();
        self.pane_origin.1 = self.menu_height + top;
        let mut area = div().relative().flex_1().overflow_hidden();
        if self.center == CenterTab::Diff {
            // The terminals stay attached at their size while the Diff is up.
            area = area.child(self.diff_panel(window, cx));
        } else {
            let bounds = Rect {
                x: 0.0,
                y: 0.0,
                w: f64::from(size.0),
                h: f64::from((size.1 - top).max(0.0)),
            };
            // Lays the panes out and attaches/resizes their sessions to match.
            let frames = self.layout(bounds, m);
            self.frames.clone_from(&frames);
            let focused = self.surfaces.focused_pane();
            for f in &frames {
                area = area.child(self.pane(f, f.pane == focused, m, window, cx));
            }
            if frames.len() > 1 {
                let all = self.surfaces.tab().root.dividers(bounds);
                area = area.children(all.into_iter().enumerate().map(|(i, d)| self.divider(i, d, cx)));
            }
        }
        base.children(has_tabs.then(|| self.tab_bar(cx)))
            .children(approval)
            .children(has_views.then(|| self.center_tabs(cx)))
            .child(area)
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = t();
        self.clear_sent(window, cx);
        self.settle(window, cx);
        #[allow(clippy::float_cmp, reason = "the size it was measured at")]
        let m = match self.metrics {
            Some(m) if self.measured_at == self.saved.font_size => m,
            _ => {
                self.measured_at = self.saved.font_size;
                *self.metrics.insert(measure(self.saved.font_size, window))
            }
        };
        let viewport = window.viewport_size();
        let left = if self.saved.sidebar_visible { SIDEBAR_WIDTH } else { 0.0 };
        let has_panel = self.page.is_none() && self.saved.panel_visible && self.subject().is_some();
        let right = if has_panel { PANEL_WIDTH } else { 0.0 };
        self.pane_origin = (left, self.menu_height);
        let width = (f32::from(viewport.width) - left - right).max(0.0);
        let center = self.center((width, f32::from(viewport.height) - self.menu_height), window, m, cx);
        let side = |w: f32| StyleRefinement::default().w(px(w)).h_full().flex_none();
        let sidebar = self.part(What::Sidebar).filter(|_| left > 0.0).map(|v| v.cached(side(left)));
        let panel = self.part(What::Panel).filter(|_| has_panel).map(|v| v.cached(side(right)));

        // The terminal, and what is modal, take every key; on a page Tab moves
        // from field to field.
        let is_modal = self.sheet.is_some() || self.dialog.is_some();
        let takes_keys = self.focus.is_focused(window) && (is_modal || self.page.is_none());
        let menus = self.menus.clone().map(|m| {
            div()
                .flex_none()
                .h(px(self.menu_height))
                .w_full()
                .px(px(6.0))
                .flex()
                .items_center()
                .bg(c(p.sidebar_ground))
                .border_b_1()
                .border_color(c(p.border))
                .child(m)
        });
        let main = div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .children(sidebar)
            .child(center.children(self.notice_bar(cx)))
            .children(panel);
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(c(p.ground))
            .text_color(c(p.ink))
            .track_focus(&self.focus)
            .key_context(if takes_keys { "Terminal" } else { "Workspace" })
            .capture_any_mouse_down(|_, _, _| ui::clicked())
            .on_key_down(cx.listener(Self::on_key))
            .on_action(cx.listener(|ws, _: &SearchUp, _, cx| ws.step_search(-1, cx)))
            .on_action(cx.listener(|ws, _: &SearchDown, _, cx| ws.step_search(1, cx)))
            .on_action(cx.listener(|ws, _: &Leave, window, cx| ws.leave(window, cx)))
            .on_mouse_move(cx.listener(Self::drag))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|ws, _: &MouseUpEvent, _, cx| {
                    if ws.ui.drag.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_action(cx.listener(|ws, _: &FieldNext, _, cx| ws.sheet_key("tab", false, cx)))
            .on_action(cx.listener(|ws, _: &FieldBack, _, cx| ws.sheet_key("tab", true, cx)))
            .on_action(cx.listener(|ws, run: &Run, _, cx| ws.run(run.0, cx)))
            .on_action(cx.listener(|ws, _: &CheckForUpdates, _, cx| ws.check_for_updates(cx)))
            .on_action(cx.listener(|ws, _: &Copy, _, cx| {
                if ws.typing_to().is_some() {
                    ws.copy_selected(cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|ws, _: &Paste, _, cx| ws.paste_clipboard(cx)))
            .on_action(cx.listener(|ws, _: &SelectAll, _, cx| {
                ws.select_all();
                cx.notify();
            }))
            .on_modifiers_changed(cx.listener(|ws, _: &ModifiersChangedEvent, _, cx| {
                // Links can be opened and programs give the mouse back while
                // one is held.
                if ws.page.is_none() {
                    cx.notify();
                }
            }))
            .children(menus)
            .child(main)
            .child(self.listener(cx))
            .children(self.pearl_view(window, cx))
            .children(self.search_view(window, cx))
            .children(self.rename_view(window, cx))
            .children(self.sheet_view(window, cx))
            .children(self.dialog_view(cx))
    }
}
