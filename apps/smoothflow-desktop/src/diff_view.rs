//! Drawing the Diff tab (Client Spec §14): the base picker and toolbar, the
//! file tree, the virtualized diff body, and the comment being written.
//! Everything it shows and does is `smoothflow_desktop::diff::Viewer`; this
//! only draws its rows and calls back into it.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::v_virtual_list;
use gpui_kit::*;
use smooth_flow_client::diff::{Base, LineKind};

use smoothflow_desktop::diff::{palette, styled, Comment, Line, Row, BASES};
use smoothflow_desktop::theme::Ink;

use crate::sidebar::eid;
use crate::ui::{
    button, c, column, enabled, hint, icon, line, mono_family, row, small, solid, t, text, text_field, Kind, CALLOUT, CAPTION, CAPTION_STRONG, MICRO,
};
use crate::workspace::{Workspace, DRAFT};

/// A line of code at the usual font size; a larger font makes it taller.
const LINE_HEIGHT: f32 = 20.0;
const FILE_HEIGHT: f32 = 34.0;
const NOTE_HEIGHT: f32 = 28.0;
const TREE_ROW_HEIGHT: f32 = 26.0;
/// A comment: its own lines, and what is around them.
const COMMENT_LINE: f32 = 17.0;
const COMMENT_PAD: f32 = 30.0;
const TOOLBAR_HEIGHT: f32 = 40.0;
const TREE_WIDTH: f32 = 260.0;
/// Line-number gutter: two 5-digit columns, or one side by side.
const GUTTER_CHARS: (f32, f32) = (12.0, 7.0);
/// The `+`/`-` column after the gutter in unified mode.
const SIGN_WIDTH: f32 = 20.0;
/// Room after a line's last character when scrolled all the way right.
const END_PAD_CHARS: f32 = 2.0;
/// Ctrl/⌘+Enter adds a comment.
const SUBMIT_CHORD: &str = if cfg!(target_os = "macos") { "⌘↩" } else { "Ctrl+Enter" };

fn tint(rgb24: u32, a: f32) -> Hsla {
    Hsla { a, ..solid(rgb24) }
}

/// The wash behind an added or deleted line, and the stronger one behind the
/// words that changed in it.
fn washes(kind: LineKind) -> Option<(Hsla, Hsla)> {
    let is_dark = t().is_dark;
    let (rgb, line, word) = match (kind, is_dark) {
        (LineKind::Add, true) => (0x0052_c17a, 0.11, 0.30),
        (LineKind::Add, false) => (0x001c_8a4b, 0.10, 0.24),
        (LineKind::Del, true) => (0x00e0_5a5a, 0.11, 0.30),
        (LineKind::Del, false) => (0x00c4_3434, 0.09, 0.22),
        (LineKind::Ctx, _) => return None,
    };
    Some((tint(rgb, line), tint(rgb, word)))
}

/// Behind the row the keyboard is on, and behind the selected ones.
fn marked(is_cursor: bool) -> Hsla {
    let p = t();
    let alpha = match (is_cursor, p.is_dark) {
        (true, true) => 0.08,
        (true, false) => 0.065,
        (false, true) => 0.05,
        (false, false) => 0.04,
    };
    tint(p.ink.rgb, alpha)
}

fn ink(i: Ink) -> Hsla {
    c(i)
}

/// How tall a row is.
fn height(row: &Row, line: f32, comments: &[Comment]) -> f32 {
    match row {
        Row::Line { .. } | Row::Pair { .. } => line,
        Row::FileHeader { .. } => FILE_HEIGHT,
        Row::HunkHeader { .. } | Row::Notice { .. } | Row::Banner(_) => NOTE_HEIGHT,
        Row::Comment { index, .. } => {
            #[allow(clippy::cast_precision_loss, reason = "a comment has few lines")]
            let lines = comments.get(*index).map_or(1, |c| c.text.lines().count().max(1)) as f32;
            lines * COMMENT_LINE + COMMENT_PAD
        }
    }
}

/// One choice of a few that belong together.
fn segment(id: &'static str, label: impl Into<SharedString>, is_on: bool) -> Stateful<Div> {
    let p = t();
    let label = label.into();
    let el = text(CAPTION_STRONG, if is_on { p.ink } else { p.muted }, label.clone())
        .id(eid(id, &label))
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .whitespace_nowrap()
        .cursor_pointer();
    if is_on {
        el.bg(c(p.selection))
    } else {
        el.hover(|s| s.bg(c(p.hover)))
    }
}

/// `+12 −3`, or nothing where no line changed.
fn counts(added: u32, deleted: u32) -> Div {
    let el = row(6.0).flex_none().font_family(mono_family());
    if added + deleted == 0 {
        return el;
    }
    el.child(text(MICRO, t().added, format!("+{added}")).text_color(solid(palette::green())))
        .child(text(MICRO, t().danger, format!("−{deleted}")).text_color(solid(palette::red())))
}

/// Code is shown sign by sign: a ligature would hide what changed in it.
fn code_font() -> Font {
    Font {
        features: FontFeatures::disable_ligatures(),
        ..font(mono_family())
    }
}

/// A diff line as `StyledText`: the engine's syntax colors, word spans as a
/// stronger add/del background.
fn line_text(l: &Line, legend: &[String]) -> StyledText {
    let (text, runs) = styled(l, legend);
    let word_bg = washes(l.kind).map(|(_, word)| word);
    let mut text_runs: Vec<TextRun> = runs
        .iter()
        .map(|r| TextRun {
            len: r.len,
            font: code_font(),
            color: solid(r.fg),
            background_color: word_bg.filter(|_| r.word),
            underline: None,
            strikethrough: None,
        })
        .collect();
    let text = if text.is_empty() {
        text_runs.push(TextRun {
            len: 1,
            font: code_font(),
            color: solid(palette::text()),
            background_color: None,
            underline: None,
            strikethrough: None,
        });
        " ".to_string()
    } else {
        text
    };
    StyledText::new(text).with_runs(text_runs)
}

fn number(n: Option<u32>) -> String {
    n.map_or_else(|| " ".repeat(5), |n| format!("{n:>5}"))
}

impl Workspace {
    /// One monospace column, in pixels.
    fn diff_char_width(&self) -> f32 {
        self.metrics.map_or(8.0, |m| m.width).max(6.0)
    }

    fn gutter_width(&self) -> f32 {
        let chars = if self.diff.split { GUTTER_CHARS.1 } else { GUTTER_CHARS.0 };
        chars * self.diff_char_width()
    }

    /// Tell the viewer how many columns of code fit, from the list's width
    /// last frame (one pane's, side by side), so it can clamp the offset.
    fn measure_diff_columns(&mut self) {
        let width = f32::from(self.diff_scroll.base_handle().bounds().size.width);
        if width <= 0.0 {
            return;
        }
        let text = if self.diff.split {
            (width - 1.0) / 2.0 - self.gutter_width()
        } else {
            width - self.gutter_width() - SIGN_WIDTH
        };
        let cw = self.diff_char_width();
        self.diff.set_view_columns(text / cw - END_PAD_CHARS);
    }

    /// The whole Diff tab for the focused session.
    pub(crate) fn diff_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.measure_diff_columns();
        let line = LINE_HEIGHT.max((self.saved.font_size * 1.5).ceil());
        let heights: Vec<f32> = self.diff.rows.iter().map(|r| height(r, line, self.diff.comments())).collect();
        if let Some((row, is_top)) = self.diff.take_scroll() {
            if is_top {
                // A file's header at the top, not just somewhere in sight.
                let above: f32 = heights.iter().take(row).sum();
                self.diff_scroll.base_handle().set_offset(point(px(0.0), px(-above)));
            } else {
                self.diff_scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            }
        }
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .size_full()
            .overflow_hidden()
            .bg(c(t().ground))
            .child(self.diff_toolbar(cx));
        let body = if heights.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(text(CALLOUT, t().muted, if self.diff.loading() { "Loading…" } else { "" }))
                .into_any_element()
        } else {
            let sizes = Rc::new(heights.iter().map(|h| size(px(0.0), px(*h))).collect::<Vec<_>>());
            let list = v_virtual_list(cx.entity(), "diff-rows", sizes, |this, range: Range<usize>, _, cx| {
                // Rows coming on screen page in files the frame left out.
                this.diff.visible(range.clone());
                range.map(|ix| this.diff_row(ix, cx)).collect::<Vec<_>>()
            })
            .track_scroll(&self.diff_scroll)
            .flex_1()
            .text_size(px(self.saved.font_size));
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .relative()
                .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, window, cx| {
                    let d = e.delta.pixel_delta(window.line_height());
                    let (dx, dy) = (f32::from(d.x), f32::from(d.y));
                    let cw = this.diff_char_width();
                    if dx.abs() > dy.abs() && this.diff.scroll_by(-dx / cw) {
                        cx.notify();
                    }
                }))
                .child(list)
                .child(div().absolute().inset_0().child(Scrollbar::vertical(self.diff_scroll.base_handle())))
                .into_any_element()
        };
        let mut middle = div().flex().flex_1().overflow_hidden();
        if !self.diff.tree.is_empty() {
            middle = middle.child(self.diff_tree(cx));
        }
        middle = middle.child(div().flex().flex_col().flex_1().h_full().overflow_hidden().child(body));
        panel = panel.child(middle);
        let place = self.diff.draft.as_ref().map(|d| d.target.place());
        if self.ui.draft_at != place {
            self.drop_fields(DRAFT);
            self.ui.draft_at.clone_from(&place);
        }
        if let Some(place) = place {
            let field = self.area(DRAFT, "What should change here?", (2, 8), window, cx);
            let about = format!("Comment on {place} · {SUBMIT_CHORD} adds it · Esc cancels · all comments go to the agent together, as one review");
            panel = panel.child(
                column(6.0)
                    .key_context("Draft")
                    .p(px(10.0))
                    .bg(c(t().surface))
                    .border_t_1()
                    .border_color(c(t().border_strong))
                    .child(text(CAPTION, t().muted, about))
                    .child(text_field(&field, None, window, cx)),
            );
        }
        panel
    }

    fn diff_toolbar(&self, cx: &mut Context<Self>) -> Div {
        let mut bar = div()
            .flex()
            .items_center()
            .gap_2()
            .h(px(TOOLBAR_HEIGHT))
            .flex_none()
            .px(px(12.0))
            .bg(ink(t().panel_ground))
            .border_b_1()
            .border_color(ink(t().border));
        let mut picker = row(2.0).flex_none();
        for b in BASES {
            picker =
                picker.child(segment("diff-base", self.diff.base_label(b), self.diff.base == b).on_click(Self::on(cx, move |ws, _, _| ws.diff.set_base(b))));
        }
        let is_split = self.diff.split;
        let mut modes = row(2.0).flex_none();
        for (label, is) in [("Unified", false), ("Split", true)] {
            modes = modes.child(
                hint(segment("diff-mode", label, is_split == is), "One below the other, or side by side (U)").on_click(Self::on(cx, move |ws, _, _| {
                    if ws.diff.split != is {
                        ws.diff.toggle_split();
                    }
                })),
            );
        }
        bar = bar
            .child(picker)
            .child(div().flex_none().w(px(1.0)).h(px(16.0)).bg(ink(t().border_strong)))
            .child(modes)
            .child(
                text(CAPTION, t().muted, self.diff.summary())
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis(),
            );
        if let Some(status) = self.diff.status.clone() {
            bar = bar.child(
                text(CAPTION, if self.diff.error { t().danger } else { t().muted }, status)
                    .max_w(px(420.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis(),
            );
        }
        let n = self.diff.comments().len();
        if n > 0 {
            let ok = self.diff.can_review();
            let send = small(enabled(button("diff-review", format!("Send review to agent ({n})"), Kind::Main, cx), ok)).flex_none();
            let send = if ok { send } else { send.tooltip("A review goes to an agent, not a shell") };
            bar = bar.child(send.on_click(Self::on(cx, |ws, _, _| ws.diff.submit_review())));
        }
        bar.child(
            small(button("diff-refresh", "Refresh", Kind::Other, cx))
                .flex_none()
                .on_click(Self::on(cx, |ws, _, _| ws.diff.request())),
        )
    }

    fn diff_tree(&self, cx: &mut Context<Self>) -> Div {
        let current = self.diff.cursor_file();
        let count = self.diff.tree.len();
        div()
            .w(px(TREE_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .bg(ink(t().sidebar_ground))
            .border_r_1()
            .border_color(ink(t().border))
            .child(
                uniform_list(
                    "diff-tree",
                    count,
                    cx.processor(move |this, range: Range<usize>, _window, cx| {
                        range
                            .filter_map(|ix| {
                                let node = this.diff.tree.get(ix)?.clone();
                                #[allow(clippy::cast_precision_loss, reason = "tree depth is small")]
                                let indent = 12.0 + node.depth as f32 * 12.0;
                                let mut el = row(6.0)
                                    .id(eid("diff-tree-row", &node.path))
                                    .h(px(TREE_ROW_HEIGHT))
                                    .w_full()
                                    .pl(px(indent))
                                    .pr(px(12.0))
                                    .overflow_hidden();
                                let name = |color: Ink, said: String| {
                                    text(CAPTION, color, said)
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_nowrap()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                };
                                let Some(fi) = node.file else {
                                    return Some(el.child(name(t().muted, format!("{}/", node.name)).font_weight(FontWeight::MEDIUM)));
                                };
                                let f = this.diff.diff.as_ref()?.files.get(fi)?;
                                el = if current == Some(fi) {
                                    el.bg(ink(t().selection))
                                } else {
                                    el.hover(|s| s.bg(ink(t().hover)))
                                };
                                let is_viewed = this.diff.file_viewed(fi);
                                let badge = text(MICRO, t().muted, f.badge())
                                    .flex_none()
                                    .w(px(10.0))
                                    .text_color(solid(palette::badge(&f.status)));
                                Some(
                                    hint(el, f.path.clone())
                                        .cursor_pointer()
                                        .on_click(Self::on(cx, move |ws, _, _| ws.diff.jump_to_file(fi)))
                                        .child(badge.font_family(mono_family()))
                                        .child(name(if is_viewed { t().faint } else { t().ink }, node.name.clone()))
                                        .child(counts(f.added, f.deleted))
                                        .children(is_viewed.then(|| icon(IconName::Check, 12.0, t().muted))),
                                )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .flex_1()
                .h_full(),
            )
    }

    /// One row of the diff body.
    fn diff_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let (Some(what), Some(d)) = (self.diff.rows.get(ix).cloned(), self.diff.diff.as_ref()) else {
            return div().into_any_element();
        };
        let p = t();
        let tall = height(&what, LINE_HEIGHT.max((self.saved.font_size * 1.5).ceil()), self.diff.comments());
        let is_cursor = self.diff.cursor == Some(ix);
        let el = div()
            .id(("diff-row", ix))
            .relative()
            .flex()
            .items_center()
            .h(px(tall))
            .w_full()
            .whitespace_nowrap()
            .overflow_hidden();
        let el = match what {
            Row::Banner(said) => el.px(px(12.0)).child(text(CAPTION, p.muted, said)),
            Row::FileHeader { file } => {
                let f = &d.files[file];
                let is_viewed = self.diff.file_viewed(file);
                let name = f.old_path.as_ref().map_or_else(|| f.path.clone(), |o| format!("{o} → {}", f.path));
                let fold = if self.diff.is_collapsed(file) {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                };
                let viewed = crate::ui::Typed::typed(div(), MICRO, if is_viewed { p.ink } else { p.muted })
                    .id(("diff-viewed", file))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.0))
                    .h(px(20.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(ink(if is_viewed { p.border_strong } else { p.border }))
                    .bg(ink(if is_viewed { p.selection } else { p.field_ground }))
                    .cursor_pointer()
                    .children(is_viewed.then(|| icon(IconName::Check, 11.0, p.ink)))
                    .child("Viewed");
                el.gap(px(8.0))
                    .px(px(12.0))
                    .bg(ink(p.surface))
                    .border_b_1()
                    .border_color(ink(p.border))
                    .child(
                        div()
                            .id(("diff-fold", file))
                            .flex_none()
                            .cursor_pointer()
                            .child(icon(fold, 13.0, p.muted))
                            .on_click(Self::on(cx, move |ws, _, _| ws.diff.toggle_collapse(file))),
                    )
                    .child(
                        text(CAPTION, p.muted, f.badge())
                            .font_family(mono_family())
                            .flex_none()
                            .text_color(solid(palette::badge(&f.status))),
                    )
                    .child(
                        text(CALLOUT, p.ink, name)
                            .id(("diff-name", file))
                            .font_family(mono_family())
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis_start()
                            .cursor_pointer()
                            .on_click(Self::on(cx, move |ws, _, _| ws.diff.toggle_collapse(file))),
                    )
                    .child(counts(f.added, f.deleted))
                    .children(f.noise.clone().map(|n| text(MICRO, p.faint, n).flex_none()))
                    .child(div().flex_1())
                    .child(hint(viewed, "Fold it and go to the next file (V)").on_click(Self::on(cx, move |ws, _, _| ws.diff.toggle_viewed(file))))
            }
            Row::Notice { file, text: said, .. } => {
                let el = el.gap(px(10.0)).pl(px(33.0)).child(text(CAPTION, p.muted, said));
                if self.diff.is_collapsed(file) {
                    el.child(
                        text(CAPTION_STRONG, p.ink, "Show")
                            .id(("diff-show", file))
                            .px(px(8.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(ink(p.hover)))
                            .on_click(Self::on(cx, move |ws, _, _| ws.diff.toggle_collapse(file))),
                    )
                } else {
                    el
                }
            }
            Row::HunkHeader { file, hunk } => {
                let h = &d.files[file].hunks[hunk];
                let can_stage = self.diff.base == Base::Uncommitted && !d.files[file].binary;
                let act = |id: &str, label: &'static str, color: Ink, why: &'static str| {
                    let el = text(CAPTION, color, label)
                        .id(eid(id, &h.id))
                        .flex_none()
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(ink(p.hover)));
                    hint(el, why)
                };
                let staging = can_stage.then(|| {
                    let (label, why) = if h.staged {
                        ("Unstage", "Leave it out of the next commit (S)")
                    } else {
                        ("Stage", "Put it in the next commit (S)")
                    };
                    act("diff-stage", label, p.ink, why).on_click(Self::on(cx, move |ws, _, _| ws.diff.stage(file, hunk)))
                });
                let revert = (!h.truncated).then(|| {
                    act("diff-revert", "Revert", p.danger, "Take these lines back out of the files (R)").on_click(Self::on(cx, move |ws, _, _| {
                        if let Some(ask) = ws.diff.ask_revert(file, hunk) {
                            ws.ask_revert(ask);
                        }
                    }))
                });
                el.gap(px(4.0))
                    .px(px(12.0))
                    .bg(ink(p.sidebar_ground))
                    .child(
                        text(CAPTION, p.muted, h.header())
                            .font_family(mono_family())
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(solid(palette::sky())),
                    )
                    .children(h.staged.then(|| {
                        row(4.0)
                            .flex_none()
                            .mr(px(4.0))
                            .child(icon(IconName::Check, 11.0, p.muted))
                            .child(text(MICRO, p.muted, "Staged"))
                    }))
                    .children(staging)
                    .children(revert)
            }
            Row::Line { file, hunk, line } => {
                let l = &d.files[file].hunks[hunk].lines[line];
                let el = el.bg(washes(l.kind).map_or(ink(p.ground), |(wash, _)| wash));
                let sign = match l.kind {
                    LineKind::Add => "+",
                    LineKind::Del => "−",
                    LineKind::Ctx => " ",
                };
                el.child(self.gutter(ix, format!("{} {}", number(l.old), number(l.new)), cx))
                    .child(
                        div()
                            .flex_none()
                            .w(px(SIGN_WIDTH))
                            .pl_1()
                            .font_family(mono_family())
                            .text_color(solid(if l.kind == LineKind::Add { palette::green() } else { palette::red() }))
                            .child(sign),
                    )
                    .child(self.text_cell(ix, l, &d.legend, cx))
            }
            Row::Pair { file, hunk, left, right } => {
                let h = &d.files[file].hunks[hunk];
                let half = |side: Option<usize>, old: bool, cx: &mut Context<Self>| {
                    let mut cell = div().flex().items_center().w(relative(0.5)).h_full().overflow_hidden();
                    let Some(l) = side.map(|i| &h.lines[i]) else {
                        return cell.bg(ink(p.sidebar_ground));
                    };
                    if let Some(bg) = washes(l.kind).map(|(line, _)| line) {
                        cell = cell.bg(bg);
                    }
                    cell.child(self.gutter(ix, number(if old { l.old } else { l.new }), cx))
                        .child(self.text_cell(ix, l, &d.legend, cx))
                };
                el.child(half(left, true, cx))
                    .child(div().w(px(1.0)).h_full().bg(ink(t().border)))
                    .child(half(right, false, cx))
            }
            Row::Comment { index, .. } => {
                let Some(said) = self.diff.comments().get(index) else {
                    return el.into_any_element();
                };
                let remove = text(CAPTION, p.muted, "Remove")
                    .id(("diff-remove", index))
                    .flex_none()
                    .px(px(8.0))
                    .py(px(2.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(ink(p.hover)))
                    .on_click(Self::on(cx, move |ws, _, _| ws.diff.remove_comment(index)));
                let lines = said.text.lines().map(|l| line(CALLOUT, p.ink, l.to_string()).h(px(COMMENT_LINE)));
                el.items_start()
                    .gap(px(8.0))
                    .pl(px(self.gutter_width() + SIGN_WIDTH))
                    .pr(px(12.0))
                    .py(px(6.0))
                    .bg(ink(p.surface))
                    .border_y_1()
                    .border_color(ink(p.border))
                    .child(icon(IconName::MessageSquare, 12.0, p.muted).mt(px(2.0)))
                    .child(
                        column(0.0)
                            .flex_1()
                            .min_w_0()
                            .child(text(MICRO, p.muted, said.place()).h(px(15.0)))
                            .children(lines),
                    )
                    .child(remove)
            }
        };
        // Over the row, so an added line stays green under the cursor.
        let is_marked = is_cursor || self.diff.selected(ix);
        let mark = is_marked.then(|| {
            let el = div().absolute().inset_0().bg(marked(is_cursor));
            if is_cursor {
                el.border_l_2().border_color(ink(p.border_focused))
            } else {
                el
            }
        });
        el.children(mark).into_any_element()
    }

    /// The line-number gutter: a click comments on the line (shift extends).
    /// It stays put while the code beside it scrolls sideways.
    fn gutter(&self, ix: usize, numbers: String, cx: &mut Context<Self>) -> Div {
        let w = self.gutter_width();
        let numbers = if numbers.len() < 6 { format!("{numbers:>5}") } else { numbers };
        div()
            .w(px(w))
            .flex_none()
            .cursor_pointer()
            .font_family(mono_family())
            .text_color(ink(t().faint))
            .child(numbers)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.diff.click(ix, true, e.modifiers.shift);
                    cx.notify();
                }),
            )
    }

    /// The code of a line, shifted left by the viewer's horizontal offset
    /// (shared by every row, and by both panes side by side) and clipped.
    fn text_cell(&self, ix: usize, l: &Line, legend: &[String], cx: &mut Context<Self>) -> Div {
        let shift = self.diff.scroll_x() * self.diff_char_width();
        div()
            .flex()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden()
            .child(div().flex_none().ml(px(-shift)).child(line_text(l, legend)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.diff.click(ix, false, e.modifiers.shift);
                    cx.notify();
                }),
            )
    }
}

#[cfg(test)]
mod tests {
    // Not `*`: the toolkit has a `test` of its own.
    use super::{height, Comment, Row, COMMENT_LINE, FILE_HEIGHT, NOTE_HEIGHT};

    #[test]
    fn a_row_is_as_high_as_what_is_in_it() {
        let said = |text: &str| Comment {
            file: "a.rs".into(),
            hunk_id: None,
            range: None,
            side: "new",
            text: text.into(),
        };
        let all = [said("one"), said("one\ntwo\nthree"), said("")];
        let comment = |index| height(&Row::Comment { file: 0, index }, 20.0, &all);
        assert_eq!(height(&Row::Line { file: 0, hunk: 0, line: 0 }, 23.0, &all), 23.0);
        assert_eq!(height(&Row::FileHeader { file: 0 }, 23.0, &all), FILE_HEIGHT);
        assert_eq!(height(&Row::Banner("x".into()), 23.0, &all), NOTE_HEIGHT);
        assert_eq!(comment(1) - comment(0), 2.0 * COMMENT_LINE);
        assert_eq!(comment(2), comment(0), "an empty comment still has its line");
        assert_eq!(comment(9), comment(0), "one that is gone doesn't panic");
    }
}
