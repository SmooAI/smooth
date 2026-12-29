//! What lies on top of the window: Search, the New Session sheet, questions
//! that need an answer first, a new name, and what came of the last click.

use gpui_kit::assets::IconName;
use gpui_kit::*;
use smooth_flow_client::directory::abbreviate;

use smoothflow_desktop::board_store::StoryKey;
use smoothflow_desktop::layout::PANE_HEADER;
use smoothflow_desktop::sheet::{Effect, Focus};

use crate::panel::{story_lines, work_name, Log};
use crate::sidebar::eid;
use crate::ui::{self, *};
use crate::workspace::{Rename, Workspace, RENAME, SEARCH, SHEET, SHEET_DIR, SHEET_PROMPT};

const SEARCH_WIDTH: f32 = 560.0;
const SEARCH_HEIGHT: f32 = 380.0;
const ROW: f32 = 34.0;
/// The sheet's kinds before they scroll.
const KINDS_HEIGHT: f32 = 236.0;

/// Darkens the window. Clicks don't reach what is below.
fn scrim() -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .justify_center()
        .bg(Hsla { a: 0.4, ..solid(0x0000_0000) })
        .occlude()
}

fn dialog(width: f32) -> Div {
    let p = t();
    column(12.0)
        .w(px(width))
        .p(px(20.0))
        .rounded(px(12.0))
        .border_1()
        .border_color(c(p.border_strong))
        .bg(c(p.panel_ground))
        .shadow_lg()
}

impl Workspace {
    /// What came of the last thing a person did, at the top of the center.
    pub(crate) fn notice_bar(&self, cx: &Context<Self>) -> Option<Div> {
        let p = t();
        let (said, is_bad) = match (&self.store.notice, &self.notice) {
            (Some(n), _) => (n.text.clone(), n.is_bad),
            (None, Some(said)) => (said.clone(), true),
            _ => return None,
        };
        let (mark, color) = if is_bad {
            (IconName::TriangleAlert, p.danger)
        } else {
            (IconName::Check, p.online)
        };
        let close = div()
            .id("close-notice")
            .size(px(18.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .cursor_pointer()
            .hover(|s| s.bg(c(p.hover)))
            .child(ui::icon(IconName::X, 11.0, p.muted))
            .on_click(Self::on(cx, |ws, _, _| {
                ws.store.notice = None;
                ws.notice = None;
            }));
        // Below the tabs and the names of the terminals.
        let top = if self.page.is_some() {
            self.menu_height + 12.0
        } else {
            self.pane_origin.1 + PANE_HEADER + 10.0
        };
        let ground = c(p.surface_elevated);
        let bar = row(10.0)
            .items_start()
            .max_w(px(560.0))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(c(p.border_strong))
            .bg(if is_bad { ground.blend(c(p.danger_wash)) } else { ground })
            .shadow_md()
            .occlude()
            .child(div().pt(px(2.0)).child(ui::icon(mark, 13.0, color)))
            .child(text(CALLOUT, p.ink, said).flex_1().min_w_0())
            .child(close);
        Some(div().absolute().top(px(top)).left_0().w_full().px(px(24.0)).flex().justify_center().child(bar))
    }

    /// One pearl nobody is on: what it is about, what happened, and a way to
    /// start.
    pub(crate) fn pearl_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let open = self.pearl.clone()?;
        let p = t();
        let story = self.store.stories.get(&StoryKey::new(&open.root, &open.pearl.id));
        let problem = self.store.story_problem.clone().filter(|_| story.is_none());
        let log = Log {
            about: story.map(|s| s.about.clone()).unwrap_or_default(),
            lines: story.map(|s| s.lines.clone()).or_else(|| problem.is_some().then(Vec::new)),
        };
        let done = medium(button("pearl-done", "Done", Kind::Other, cx)).on_click(Self::on(cx, |ws, _, _| ws.pearl = None));
        let title = column(3.0)
            .flex_1()
            .min_w_0()
            .child(text(PANEL, p.ink, work_name(&open.pearl.title)))
            .child(text(CAPTION, p.muted, open.note()));
        let body = story_lines(column(12.0).p(px(16.0)), &log, 0).children(problem.map(|why| text(CALLOUT, p.muted, why)));
        let mut card = dialog(560.0)
            .key_context("Pearl")
            .h(px(560.0))
            .max_h(relative(0.9))
            .gap_0()
            .p_0()
            .child(row(12.0).items_start().flex_none().p(px(16.0)).child(title).child(done.flex_none()))
            .child(divider())
            .child(div().id("pearl-story").flex_1().min_h_0().overflow_y_scroll().child(body));
        if open.pearl.is_live() {
            let draft = smoothflow_desktop::app_core::draft_start(&open.pearl.id);
            let write = self.composer(&draft, &[], None, "Anything it should know? Or just: go", window, cx);
            card = card.child(divider()).child(div().flex_none().p(px(12.0)).child(write));
        }
        Some(scrim().items_center().child(card))
    }

    pub(crate) fn search_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        self.search.as_ref()?;
        let p = t();
        let field = self.line(SEARCH, "Search projects, agents, sessions and actions", "", window, cx);
        let search = self.search.as_ref()?;
        let rows = search.found.iter().enumerate().map(|(i, it)| {
            let is_on = i == search.index;
            let el = row(10.0).id(("found", i)).flex_none().h(px(ROW)).px(px(12.0)).rounded(px(6.0)).cursor_pointer();
            let el = if is_on { el.bg(c(p.selection)) } else { el.hover(|s| s.bg(c(p.hover))) };
            let mark = it.glyph.map_or_else(
                || ui::icon(IconName::ChevronRight, 11.0, p.faint).into_any_element(),
                |g| glyph(g).into_any_element(),
            );
            el.child(div().w(px(12.0)).flex_none().child(mark))
                .child(line(BODY_STRONG, p.ink, it.title.clone()).flex_shrink_0().max_w(px(340.0)))
                .child(line(CAPTION, p.muted, it.detail.clone()).flex_1())
                .children(it.chord.clone().map(|k| pill(MICRO, p.muted, k)))
                .on_click(Self::on(cx, move |ws, _, cx| {
                    if let Some(s) = &mut ws.search {
                        s.index = i;
                    }
                    ws.choose_found(cx);
                }))
        });
        let body = if search.found.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(text(CALLOUT, p.muted, "No matches"))
                .into_any_element()
        } else {
            column(0.0)
                .id("found-rows")
                .flex_1()
                .min_h_0()
                .p(px(6.0))
                .overflow_y_scroll()
                .track_scroll(&self.ui.found)
                .children(rows)
                .into_any_element()
        };
        let head = row(8.0)
            .key_context("Search")
            .flex_none()
            .px(px(12.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(c(p.border))
            .child(ui::icon(IconName::Search, 14.0, p.muted))
            .child(plain_field(&field));
        let window_card = column(0.0)
            .w(px(SEARCH_WIDTH))
            .h(px(SEARCH_HEIGHT))
            .mt(px(72.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(c(p.border_strong))
            .bg(c(p.surface))
            .shadow_lg()
            .overflow_hidden()
            .child(head)
            .child(body)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        Some(
            scrim()
                .on_mouse_down(MouseButton::Left, cx.listener(|ws, _: &MouseDownEvent, window, cx| ws.leave(window, cx)))
                .child(window_card),
        )
    }

    /// A new name, unless the panel already asks for it where the old one is.
    pub(crate) fn rename_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let what = self.ui.renaming.clone()?;
        if let Rename::Project(place) = &what {
            if self.saved.panel_visible && self.page.is_none() && self.subject().as_ref() == Some(place) {
                return None;
            }
        }
        let p = t();
        let now = self.renamed_now(&what);
        let (title, hint) = match &what {
            Rename::Project(_) => ("Rename the project", None),
            Rename::Session(_) => ("Rename the session", Some("Leave it empty for the automatic name.")),
        };
        let field = self.line(RENAME, "Name", &now, window, cx);
        let rename = medium(button("do-rename", "Rename", Kind::Main, cx)).on_click(Self::on(cx, |ws, _, cx| {
            let name = ws.value(RENAME, cx);
            ws.finish_rename(&name);
        }));
        let cancel = medium(button("no-rename", "Cancel", Kind::Other, cx)).on_click(Self::on(cx, |ws, window, cx| ws.leave(window, cx)));
        let card = dialog(420.0)
            .key_context("Rename")
            .child(text(SECTION, p.ink, title))
            .child(line_field(&field, false, window, cx))
            .children(hint.map(|h| text(CAPTION, p.muted, h)))
            .child(row(8.0).justify_end().child(cancel).child(rename));
        Some(scrim().items_center().child(card))
    }

    pub(crate) fn sheet_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let Some(s) = self.sheet.as_ref() else {
            self.drop_fields(SHEET);
            return None;
        };
        let inferred = s
            .inferred
            .as_ref()
            .map(|i| abbreviate(&i.worktree, &self.home))
            .filter(|w| !w.is_empty())
            .unwrap_or_else(|| "Search your repos, or type ~/… or /…".into());
        let picked = s.directory.clone();
        let dir = self.line(SHEET_DIR, &inferred, "", window, cx);
        self.set(SHEET_DIR, &picked, window, cx);
        let prompt = self.line(SHEET_PROMPT, "Prompt (optional)", "", window, cx);
        let s = self.sheet.as_ref()?;
        let p = t();
        let mut kinds = column(2.0)
            .id("sheet-kinds")
            .max_h(px(KINDS_HEIGHT))
            .overflow_y_scroll()
            .track_scroll(&self.ui.kinds)
            .p(px(4.0))
            .rounded(px(8.0))
            .border_1()
            .bg(c(p.field_ground))
            .border_color(c(if s.focus == Focus::Kind { p.border_focused } else { p.border }));
        for (i, r) in s.rows.iter().enumerate() {
            let color = match (r.enabled, r.needs_setup) {
                (false, _) => p.faint,
                (_, true) => p.amber,
                _ => p.ink,
            };
            let el = line(BODY, color, r.label.clone())
                .id(("kind", i))
                .flex_none()
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .cursor_pointer();
            let el = if i == s.kind { el.bg(c(p.selection)) } else { el.hover(|s| s.bg(c(p.hover))) };
            kinds = kinds.child(el.on_click(Self::on(cx, move |ws, _, _| {
                if let Some(s) = &mut ws.sheet {
                    s.kind = i;
                    s.focus = Focus::Kind;
                }
            })));
        }
        let mut detail = column(2.0);
        if let Some(r) = s.selected() {
            if let Some(reason) = r.reason.clone().filter(|_| !r.enabled || r.needs_setup) {
                detail = detail.child(text(CAPTION, if r.enabled { p.amber } else { p.muted }, reason));
            }
            if let Some(fix) = r.fix.clone() {
                detail = detail.child(text(CAPTION, p.muted, format!("fix: {fix}")).font_family(mono_family()));
            }
        }
        let browse = medium(button("sheet-browse", "Browse…", Kind::Other, cx)).on_click(Self::on(cx, |ws, _, cx| {
            ws.pick_folder(cx, |ws, dir, cx| {
                let effects = ws.sheet.as_mut().map(|s| vec![s.pick(&dir)]).unwrap_or_default();
                ws.run_effects(effects, cx);
            });
        }));
        let dir = row(8.0).child(line_field(&dir, true, window, cx).flex_1()).child(browse.flex_none());
        let prompt = line_field(&prompt, false, window, cx);
        let mut matches = column(0.0);
        if s.focus == Focus::Directory {
            for (i, r) in s.matches.iter().take(8).enumerate() {
                let path = r.path.clone();
                let branch = r.branch.as_deref().map(|b| format!("  ({b})")).unwrap_or_default();
                let el = line(CAPTION, p.ink, format!("{}{branch}", abbreviate(&r.path, &self.home)))
                    .id(eid("match", &r.path))
                    .px(px(8.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .font_family(mono_family())
                    .cursor_pointer();
                let el = if i == s.highlighted {
                    el.bg(c(p.selection))
                } else {
                    el.hover(|s| s.bg(c(p.hover)))
                };
                matches = matches.child(el.on_click(Self::on(cx, move |ws, _, cx| {
                    let effects = ws.sheet.as_mut().map(|s| vec![s.pick(&path)]).unwrap_or_default();
                    ws.run_effects(effects, cx);
                })));
            }
            if s.scanning {
                matches = matches.child(text(CAPTION, p.muted, "indexing repos…").px(px(8.0)));
            }
        }
        let context = s.context_lines().map_or_else(
            || text(CAPTION, p.muted, "reading the context…"),
            |(title, facts, note)| {
                column(2.0)
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(c(p.surface))
                    .border_1()
                    .border_color(c(p.border))
                    .child(text(BODY, p.ink, title))
                    .child(text(CAPTION, p.muted, facts).font_family(mono_family()))
                    .children(note.map(|n| text(CAPTION, p.muted, n)))
            },
        );
        let cancel = medium(button("sheet-cancel", "Cancel", Kind::Other, cx)).on_click(Self::on(cx, |ws, _, _| ws.sheet = None));
        let start = enabled(button("sheet-start", "Start", Kind::Main, cx), s.can_start());
        let start = medium(start).on_click(Self::on(cx, |ws, _, cx| {
            let effects = ws.sheet.as_ref().and_then(|s| s.new_session()).map(Effect::Start).into_iter().collect();
            ws.run_effects(effects, cx);
        }));
        let foot = row(8.0)
            .child(text(CAPTION, p.faint, "Tab moves · ↑↓ choose · Enter starts · Esc cancels").flex_1())
            .child(cancel)
            .child(start);
        let card = dialog(560.0)
            .key_context("NewSession")
            .child(text(SECTION, p.ink, "New session"))
            .child(column(4.0).child(text(LABEL, p.muted, "Kind")).child(kinds).child(detail))
            .child(column(4.0).child(text(LABEL, p.muted, "Directory")).child(dir).child(matches))
            .child(context)
            .child(prompt)
            .children(s.error.clone().map(|e| text(CAPTION, p.danger, e)))
            .child(foot);
        Some(scrim().items_center().child(card))
    }

    pub(crate) fn dialog_view(&self, cx: &mut Context<Self>) -> Option<Div> {
        let d = self.dialog.as_ref()?;
        let p = t();
        let mut buttons = row(8.0).justify_end();
        if d.offers_dont_ask {
            let quiet = medium(button("dont-ask", "Don't ask again", Kind::Quiet, cx));
            buttons = buttons
                .child(quiet.on_click(Self::on(cx, |ws, _, cx| ws.dont_ask_again(cx))))
                .child(div().flex_1());
        }
        let cancel = medium(button("dialog-cancel", format!("{} (Enter)", d.cancel), Kind::Other, cx));
        buttons = buttons.child(cancel.on_click(Self::on(cx, |ws, _, _| ws.dialog = None)));
        for (i, (label, does)) in d.buttons.iter().enumerate() {
            let does = does.clone();
            let kind = if i + 1 == d.buttons.len() { Kind::Danger } else { Kind::Other };
            let b = medium(button(("dialog", i), label.clone(), kind, cx));
            buttons = buttons.child(b.on_click(Self::on(cx, move |ws, _, cx| ws.confirm(does.clone(), cx))));
        }
        let message = column(4.0).children(d.message.lines().map(|l| text(CALLOUT, p.muted, l.to_string())));
        let card = dialog(460.0).child(text(SECTION, p.ink, d.title.clone())).child(message).child(buttons);
        Some(scrim().items_center().child(card))
    }
}
