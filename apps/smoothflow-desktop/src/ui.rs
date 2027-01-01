//! What the window is made of: colours, text sizes, buttons, marks, fields and
//! Markdown. The Mac app's `UI/Theme.swift` and `Board/BoardParts.swift`.

use std::cell::Cell;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable, Icon, Sizable, Theme as KitTheme, ThemeMode};
use gpui_kit::*;

use smooth_flow_client::palette::Glyph;
use smooth_flow_client::story::is_web_link;
use smoothflow_desktop::pages::without_pictures;
use smoothflow_desktop::theme::{self, Ink};

gpui_kit::assets::icon_assets!(
    MoreIcons,
    [
        House,
        GitBranch,
        GitPullRequest,
        Pencil,
        Link,
        Image,
        Sheet,
        X,
        Check,
        SquarePen,
        ChevronUp,
        ChevronDown,
        Settings,
        CircleArrowUp,
        MessageSquare,
        List,
        Circle,
        CircleDot,
        ArrowRight,
        Orbit,
        Paperclip,
        CircleAlert
    ]
);

/// The kit's icons and the few more this window shows.
pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        match MoreIcons.load(path)? {
            Some(found) => Ok(Some(found)),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut all = gpui_kit::assets::Assets.list(path)?;
        all.extend(MoreIcons.list(path)?);
        Ok(all)
    }
}

/// The colours the window is drawn with now.
pub fn t() -> &'static theme::Theme {
    theme::current()
}

pub fn solid(rgb24: u32) -> Hsla {
    rgb(rgb24).into()
}

pub fn c(i: Ink) -> Hsla {
    Hsla { a: i.alpha, ..solid(i.rgb) }
}

static MONO: OnceLock<&'static str> = OnceLock::new();

/// The Mac app's own font for code, which this one brings along too: the
/// agents' programs draw with its symbols.
pub fn load_fonts(cx: &App) {
    macro_rules! face {
        ($name:literal) => {
            std::borrow::Cow::Borrowed(&include_bytes!(concat!("../../smoothflow/Resources/Fonts/JetBrainsMonoNerdFont-", $name, ".ttf"))[..])
        };
    }
    const FAMILY: &str = "JetBrainsMono Nerd Font";
    let faces = vec![face!("Regular"), face!("Bold"), face!("Italic"), face!("BoldItalic")];
    match cx.text_system().add_fonts(faces) {
        Ok(()) if cx.text_system().all_font_names().iter().any(|n| n == FAMILY) => {
            let _ = MONO.set(FAMILY);
        }
        Ok(()) => eprintln!("smoothflow: {FAMILY} isn't there; using the system's font"),
        Err(why) => eprintln!("smoothflow: could not load {FAMILY}: {why}"),
    }
}

pub fn mono_family() -> &'static str {
    if let Some(family) = MONO.get() {
        family
    } else if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(windows) {
        "Consolas"
    } else {
        "DejaVu Sans Mono"
    }
}

/// The kit's own parts (fields, menus, buttons, scrollbars) in our colours.
pub fn dress(is_dark: bool, window: &mut Window, cx: &mut App) {
    KitTheme::change(if is_dark { ThemeMode::Dark } else { ThemeMode::Light }, Some(window), cx);
    let p = theme::of(is_dark);
    let k = KitTheme::global_mut(cx);
    k.font_size = px(15.0);
    k.mono_font_family = mono_family().into();
    k.radius = px(8.0);
    k.radius_lg = px(10.0);
    let n = &mut k.colors;
    n.background = c(p.ground);
    n.foreground = c(p.ink);
    n.muted = c(p.surface_elevated);
    n.muted_foreground = c(p.muted);
    n.border = c(p.border);
    n.input = c(p.border_strong);
    n.ring = c(p.border_focused);
    n.caret = c(p.coral);
    n.selection = Hsla { a: 0.28, ..c(p.coral) };
    n.link = c(p.ink);
    n.link_hover = c(p.coral);
    n.link_active = c(p.coral);
    n.accent = c(p.selection);
    n.accent_foreground = c(p.ink);
    n.popover = c(p.surface);
    n.popover_foreground = c(p.ink);
    n.primary = c(p.coral);
    n.primary_hover = c(p.coral_hover);
    n.primary_active = c(p.coral_hover);
    n.primary_foreground = solid(0x00ff_ffff);
    n.secondary = c(p.surface);
    n.secondary_hover = c(p.surface_elevated);
    n.secondary_active = c(p.surface_elevated);
    n.secondary_foreground = c(p.ink);
    n.danger = c(p.danger);
    n.scrollbar = Hsla::transparent_black();
    n.scrollbar_thumb = c(p.border_strong);
    n.scrollbar_thumb_hover = c(p.border_focused);
    n.list_hover = c(p.hover);
    n.list_active = c(p.selection);
    n.table_head = c(p.surface_elevated);
    n.table_head_foreground = c(p.muted);
    n.overlay = Hsla { a: 0.45, ..solid(0x0000_0000) };
    KitTheme::sync_base(cx);
    window.refresh();
}

// ── text ────────────────────────────────────────────────────────────────

/// A text style: size and weight.
#[derive(Clone, Copy)]
pub struct Type(pub f32, pub FontWeight);

pub const PAGE: Type = Type(26.0, FontWeight::BOLD);
pub const SECTION: Type = Type(16.0, FontWeight::SEMIBOLD);
pub const PANEL: Type = Type(15.0, FontWeight::SEMIBOLD);
pub const CARD: Type = Type(13.5, FontWeight::SEMIBOLD);
pub const BODY: Type = Type(13.0, FontWeight::NORMAL);
pub const BODY_STRONG: Type = Type(13.0, FontWeight::MEDIUM);
pub const CALLOUT: Type = Type(12.5, FontWeight::NORMAL);
pub const LABEL: Type = Type(12.0, FontWeight::MEDIUM);
pub const CAPTION: Type = Type(11.5, FontWeight::NORMAL);
pub const CAPTION_STRONG: Type = Type(11.5, FontWeight::MEDIUM);
pub const MICRO: Type = Type(10.5, FontWeight::NORMAL);
pub const MICRO_STRONG: Type = Type(10.5, FontWeight::SEMIBOLD);

pub trait Typed: Styled + Sized {
    fn typed(self, t: Type, color: Ink) -> Self {
        self.text_size(px(t.0)).line_height(relative(1.35)).font_weight(t.1).text_color(c(color))
    }
}

impl<E: Styled> Typed for E {}

pub fn text(t: Type, color: Ink, s: impl Into<SharedString>) -> Div {
    div().typed(t, color).child(s.into())
}

/// One line that ends in "…" when there is no room.
pub fn line(ty: Type, color: Ink, s: impl Into<SharedString>) -> Div {
    text(ty, color, s).min_w_0().truncate()
}

/// `PROJECTS`
pub fn heading(s: &str) -> Div {
    text(MICRO_STRONG, t().faint, s.to_uppercase())
}

// ── boxes ───────────────────────────────────────────────────────────────

pub fn column(gap: f32) -> Div {
    div().flex().flex_col().gap(px(gap)).min_w_0()
}

pub fn row(gap: f32) -> Div {
    div().flex().items_center().gap(px(gap)).min_w_0()
}

pub fn card() -> Div {
    column(8.0)
        .p(px(16.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(c(t().border))
        .bg(c(t().surface))
}

pub fn divider() -> Div {
    div().h(px(1.0)).w_full().flex_none().bg(c(t().border))
}

pub fn pill(ty: Type, color: Ink, s: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .px(px(7.0))
        .py(px(1.5))
        .rounded_full()
        .border_1()
        .border_color(c(t().border))
        .bg(c(t().surface))
        .typed(ty, color)
        .child(s.into())
}

/// "Needs you · 2"
pub fn needs_you_pill(n: usize) -> Div {
    pill(MICRO_STRONG, t().amber, format!("Needs you · {n}"))
        .bg(c(t().amber_wash))
        .border_color(c(t().amber_border))
}

pub fn icon(name: IconName, size: f32, color: Ink) -> Icon {
    Icon::new(name).with_size(px(size)).text_color(c(color)).flex_none()
}

thread_local! {
    static CLICKED: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// A click opened a menu or did its work: a hint on its way would only cover it.
pub fn clicked() {
    CLICKED.set(Some(Instant::now()));
}

pub fn hint<E: StatefulInteractiveElement>(e: E, said: impl Into<SharedString>) -> E {
    let said = said.into();
    if said.is_empty() {
        return e;
    }
    e.tooltip(move |window, cx| {
        if CLICKED.get().is_some_and(|at| at.elapsed() < Duration::from_millis(900)) {
            return cx.new(|_| Empty).into();
        }
        Tooltip::new(said.clone()).build(window, cx)
    })
}

/// A mark that says its meaning by its shape: a diamond needs you, a dot
/// works, a ring is quiet, a check is done and a cross has failed.
pub fn glyph(g: Glyph) -> Div {
    let p = t();
    let spot = div().flex_none().size(px(12.0)).flex().items_center().justify_center();
    match g {
        Glyph::Ask => {
            let color = c(p.amber);
            spot.child(
                canvas(
                    |_, _, _| (),
                    move |b, (), window, _| {
                        let r = px(5.0);
                        let m = b.center();
                        let mut path = PathBuilder::fill();
                        path.move_to(point(m.x, m.y - r));
                        path.line_to(point(m.x + r, m.y));
                        path.line_to(point(m.x, m.y + r));
                        path.line_to(point(m.x - r, m.y));
                        path.close();
                        if let Ok(path) = path.build() {
                            window.paint_path(path, color);
                        }
                    },
                )
                .size(px(12.0)),
            )
        }
        Glyph::On => spot.child(div().size(px(7.5)).rounded_full().bg(c(p.online))),
        Glyph::Quiet => spot.child(div().size(px(7.5)).rounded_full().border(px(1.5)).border_color(c(p.faint))),
        Glyph::Done => spot.child(icon(IconName::Check, 11.0, p.muted)),
        Glyph::Dead => spot.child(icon(IconName::X, 11.0, p.danger)),
    }
}

// ── buttons ─────────────────────────────────────────────────────────────

/// What a button is for. There is one main thing to do on a page.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Main,
    Other,
    Quiet,
    Danger,
}

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: Kind, cx: &App) -> Button {
    let p = t();
    let v = ButtonCustomVariant::new(cx);
    let (v, border) = match kind {
        Kind::Main => (
            v.color(c(p.coral))
                .foreground(solid(0x00ff_ffff))
                .hover(c(p.coral_hover))
                .active(c(p.coral_hover)),
            Hsla::transparent_black(),
        ),
        Kind::Other => (
            v.color(c(p.surface))
                .foreground(c(p.ink))
                .hover(c(p.surface_elevated))
                .active(c(p.surface_elevated)),
            c(p.border),
        ),
        Kind::Quiet => (v.foreground(c(p.muted)).hover(c(p.hover)).active(c(p.selection)), Hsla::transparent_black()),
        Kind::Danger => (
            v.color(c(p.surface)).foreground(c(p.danger)).hover(c(p.danger_wash)).active(c(p.danger_wash)),
            Hsla { a: 0.32, ..c(p.danger) },
        ),
    };
    let label = label.into();
    let weight = if kind == Kind::Main { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM };
    let b = Button::new(id).custom(v).border_1().border_color(border).rounded(px(8.0)).font_weight(weight);
    // The kit thins a button's own colour out, so it is said once more.
    let b = match kind {
        Kind::Main => b.bg(c(p.coral)),
        Kind::Other | Kind::Danger => b.bg(c(p.surface)),
        Kind::Quiet => b,
    };
    if label.is_empty() {
        b
    } else {
        b.label(label)
    }
}

/// A button's size: 24 high, or 30.
pub fn small(b: Button) -> Button {
    b.xsmall().h(px(24.0)).px(px(10.0))
}

pub fn medium(b: Button) -> Button {
    b.small().h(px(30.0)).px(px(14.0))
}

/// A main button that can't be pressed yet looks like it.
pub fn enabled(b: Button, is: bool) -> Button {
    if is {
        b
    } else {
        let p = t();
        b.disabled(true).bg(c(p.surface_elevated)).text_color(c(p.faint)).border_color(c(p.border))
    }
}

// ── fields ──────────────────────────────────────────────────────────────

fn field_box(is_focused: bool) -> Div {
    let p = t();
    div()
        .w_full()
        .min_w_0()
        .rounded(px(8.0))
        .border_1()
        .border_color(c(if is_focused { p.border_focused } else { p.border_strong }))
        .bg(c(p.field_ground))
        .typed(BODY, p.ink)
}

pub fn line_field(state: &Entity<InputState>, is_mono: bool, window: &Window, cx: &App) -> Div {
    let is_focused = state.read(cx).focus_handle(cx).is_focused(window);
    let f = field_box(is_focused).px(px(4.0));
    let f = if is_mono { f.font_family(mono_family()) } else { f };
    f.child(Input::new(state).appearance(false).text_size(px(13.0)).h(px(30.0)))
}

/// A field without a box of its own.
pub fn plain_field(state: &Entity<InputState>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .typed(BODY, t().ink)
        .child(Input::new(state).appearance(false).text_size(px(14.0)).h(px(28.0)))
}

pub fn text_field(state: &Entity<TextareaState>, height: Option<f32>, window: &Window, cx: &App) -> Div {
    let is_focused = state.read(cx).focus_handle(cx).is_focused(window);
    let mut area = Textarea::new(state).appearance(false).text_size(px(13.0));
    if let Some(h) = height {
        area = area.h(px(h));
    }
    field_box(is_focused).px(px(4.0)).py(px(2.0)).child(area)
}

// ── Markdown ────────────────────────────────────────────────────────────

/// Markdown an agent wrote. Pictures are links, and only the web opens.
pub fn prose(id: impl Into<ElementId>, said: &str, ty: Type, color: Ink) -> Div {
    let p = t();
    let style = TextViewStyle {
        paragraph_gap: rems(0.6),
        heading_base_font_size: px(ty.0 + 1.0),
        is_dark: p.is_dark,
        ..TextViewStyle::default()
    }
    .heading_font_size(|level, base| match level {
        1 => base + px(5.0),
        2 => base + px(3.0),
        3 => base + px(1.0),
        _ => base,
    })
    .code_block(
        StyleRefinement::default()
            .bg(c(p.field_ground))
            .border_1()
            .border_color(c(p.border))
            .rounded(px(6.0))
            .text_size(px(ty.0 - 1.0)),
    )
    .inline_code(HighlightStyle {
        background_color: Some(c(p.selection)),
        ..HighlightStyle::default()
    });
    let view = TextView::markdown(id, without_pictures(said)).style(style).selectable(true).on_link_click(
        |url: &SharedString, _: &ClickEvent, _: &mut Window, cx: &mut App| {
            if is_web_link(url) {
                cx.open_url(url);
            }
        },
    );
    div()
        .min_w_0()
        .text_size(px(ty.0))
        .line_height(relative(1.45))
        .font_weight(ty.1)
        .text_color(c(color))
        .child(view)
}

#[cfg(test)]
mod tests {
    use super::{AssetSource as _, Icons};

    /// One that isn't in the list above is an empty space, and nothing says so.
    #[test]
    fn every_icon_used_is_brought_along() {
        let src = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        let (mut seen, mut missing) = (0, Vec::new());
        for file in std::fs::read_dir(src)
            .expect("src")
            .filter_map(|f| f.ok().map(|f| f.path()))
            .filter(|f| f.is_file())
        {
            let code = std::fs::read_to_string(&file).expect("code");
            for after in code.split("IconName::").skip(1) {
                let name: String = after.chars().take_while(char::is_ascii_alphanumeric).collect();
                if !name.starts_with(|c: char| c.is_ascii_uppercase()) {
                    continue;
                }
                let kebab: String = name
                    .chars()
                    .enumerate()
                    .flat_map(|(i, c)| (i > 0 && c.is_ascii_uppercase()).then_some('-').into_iter().chain([c.to_ascii_lowercase()]))
                    .collect();
                if !matches!(Icons.load(&format!("icons/{kebab}.svg")), Ok(Some(_))) {
                    missing.push(name);
                }
                seen += 1;
            }
        }
        assert!(missing.is_empty(), "{missing:?}");
        assert!(seen > 20, "{seen}");
    }
}
