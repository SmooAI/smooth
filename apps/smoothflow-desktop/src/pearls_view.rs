//! Every pearl of this computer as a place to fly through (the Mac's
//! `PearlsPage.swift` and `SpaceView.swift`). What is where and what a click
//! does is in `smoothflow_desktop::pearls`; this puts the pictures on the
//! window, names over them, and cards beside them.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use smoothflow_desktop::pearls::camera::{spot, Hit, Spot};
use smoothflow_desktop::pearls::controller::{label_width, short, Controller, Escaped, Go, Label, PEARL_LABEL};
use smoothflow_desktop::pearls::scene::{Drawn, Scene};
use smoothflow_desktop::pearls::space::{Graph, Layout, Shape};
use smoothflow_desktop::pearls::sprite::{self, colors, Base, Body, Look, Picture, LARGE, SMALL};
use smoothflow_desktop::pearls::vec3::Vec3;

use crate::sidebar::eid;
use crate::ui::{self, *};
use crate::workspace::Workspace;

/// A hand that moves less than this clicks.
const STEADY: f32 = 4.0;
const CARD: f32 = 336.0;
/// Round enough for a few pixels.
const CIRCLE: [(f32, f32); 8] = [
    (-1.0, 0.0),
    (-0.71, -0.71),
    (0.0, -1.0),
    (0.71, -0.71),
    (1.0, 0.0),
    (0.71, 0.71),
    (0.0, 1.0),
    (-0.71, 0.71),
];
/// Pictures kept, seen or not.
const KEPT: usize = 1600;
const LARGE_KEPT: usize = 16;

/// Bodies as the window draws them.
struct Pictures {
    is_dark: bool,
    small: HashMap<Body, Base>,
    /// None while it is being drawn.
    large: Vec<(Body, Option<Arc<Base>>)>,
    made: HashMap<Look, (Arc<RenderImage>, u64)>,
    tones: HashMap<Look, Vec3>,
    sky: Arc<RenderImage>,
    glow: Arc<RenderImage>,
    frame: u64,
}

fn image_of(p: Picture) -> Option<Arc<RenderImage>> {
    let size = |n: usize| u32::try_from(n).ok();
    let pixels = image::RgbaImage::from_raw(size(p.wide)?, size(p.high)?, p.bgra)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
}

impl Pictures {
    fn new(is_dark: bool, small: Vec<Base>, sky: Picture, glow: Picture) -> Option<Self> {
        Some(Self {
            is_dark,
            small: small.into_iter().map(|b| (b.body(), b)).collect(),
            large: Vec::new(),
            made: HashMap::new(),
            tones: HashMap::new(),
            sky: image_of(sky)?,
            glow: image_of(glow)?,
            frame: 0,
        })
    }

    /// The picture for `look`, and whether a sharper one has to be drawn.
    fn get(&mut self, look: Look) -> (Option<Arc<RenderImage>>, bool) {
        let large = self.large.iter().find(|(b, _)| look.needs_large() && *b == look.body);
        let is_missing = look.needs_large() && large.is_none();
        let (look, base) = match large {
            Some((_, Some(base))) => (look, Some(base.as_ref())),
            _ => (look.from_small(), self.small.get(&look.body)),
        };
        if let Some((image, seen)) = self.made.get_mut(&look) {
            *seen = self.frame;
            return (Some(image.clone()), is_missing);
        }
        let image = base.and_then(|b| image_of(b.picture(&look)));
        if let Some(image) = &image {
            self.made.insert(look, (image.clone(), self.frame));
        }
        (image, is_missing)
    }

    /// All dots as few shapes: one per colour.
    fn dust(&mut self, dots: &[Drawn], o: Point<Pixels>, window: &mut Window) {
        let mut paths: HashMap<[u8; 3], (Vec3, Path<Pixels>)> = HashMap::new();
        let solid = point(0.0, 1.0);
        for dot in dots {
            let look = Look { wide: 16, ..dot.look };
            let tone = match self.tones.get(&look) {
                Some(tone) => *tone,
                None => {
                    let Some(base) = self.small.get(&look.body) else { continue };
                    *self.tones.entry(look).or_insert(base.picture(&look).tone())
                }
            };
            // As far as the picture goes, without its soft edge.
            let (x, y) = if look.body.kind == sprite::Kind::Pearl(Shape::Finished) {
                (0.76, 0.56)
            } else {
                (0.84, 0.84)
            };
            let edge = CIRCLE.map(|(dx, dy)| point_of(spot(dot.at.x + dx * x * dot.half, dot.at.y + dy * y * dot.half), o));
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let key = [tone.x, tone.y, tone.z].map(|v| (v * 64.0).round() as u8);
            let (_, path) = paths.entry(key).or_insert_with(|| (tone, Path::new(edge[0])));
            for i in 1..edge.len() - 1 {
                path.push_triangle((edge[0], edge[i], edge[i + 1]), (solid, solid, solid));
            }
        }
        // The same order in every frame, the dark ones at the back.
        let mut paths: Vec<_> = paths.into_iter().collect();
        paths.sort_unstable_by_key(|(key, _)| *key);
        for (_, (tone, path)) in paths {
            window.paint_path(path, color(tone, 1.0));
        }
    }

    /// Give back what wasn't drawn for a while.
    fn tidy(&mut self, window: &mut Window) {
        if self.made.len() <= KEPT {
            return;
        }
        let now = self.frame;
        self.made.retain(|_, (image, seen)| {
            let is_kept = now - *seen < 30;
            if !is_kept {
                window.drop_image(image.clone()).ok();
            }
            is_kept
        });
    }

    fn drop_all(self, window: &mut Window) {
        let made = self.made.into_values().map(|(image, _)| image);
        for image in made.chain([self.sky, self.glow]) {
            window.drop_image(image).ok();
        }
    }
}

struct Drag {
    from: Point<Pixels>,
    last: Point<Pixels>,
    is_drag: bool,
}

pub struct PearlsView {
    ws: WeakEntity<Workspace>,
    pub focus: FocusHandle,
    field: Entity<InputState>,
    /// What the field said last.
    typed: String,
    control: Option<Controller>,
    /// Something has been asked to work out the places.
    is_placing: bool,
    pictures: Option<Pictures>,
    /// The theme pictures are being drawn for.
    drawing: Option<bool>,
    window: Option<Spot>,
    drag: Option<Drag>,
    started: Instant,
    /// Fly out from the middle, once.
    is_first: bool,
    _events: Vec<Subscription>,
}

/// The state of a pearl, by its form.
fn state(shape: Shape) -> Div {
    let p = t();
    let mark = div().flex_none().size(px(12.0)).flex().items_center().justify_center();
    match shape {
        Shape::NeedsYou => glyph(smooth_flow_client::palette::Glyph::Ask),
        Shape::InProgress => mark.child(div().size(px(8.0)).rounded_full().bg(c(p.online))),
        Shape::Open => mark.child(
            div()
                .size(px(9.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border(px(1.5))
                .border_color(c(p.muted))
                .child(div().w(px(4.0)).h(px(1.0)).bg(c(p.muted))),
        ),
        Shape::Finished => mark.child(div().w(px(8.0)).h(px(5.0)).rounded_full().bg(c(p.faint))),
    }
}

fn heading_in(s: impl Into<SharedString>) -> Div {
    text(MICRO_STRONG, t().faint, s)
}

/// Something over the picture. The wheel still goes to the picture.
fn floating(is_on: bool) -> Div {
    let p = t();
    row(6.0)
        .bg(c(if is_on { p.surface_elevated } else { p.panel_ground }))
        .border_1()
        .border_color(c(if is_on { p.border_strong } else { p.border }))
        .block_mouse_except_scroll()
}

fn sheet() -> Div {
    let p = t();
    column(12.0)
        .rounded(px(12.0))
        .border_1()
        .border_color(c(p.border_strong))
        .bg(c(p.surface))
        .shadow_md()
        .occlude()
}

fn list_box() -> Div {
    let p = t();
    column(0.0)
        .rounded(px(8.0))
        .border_1()
        .border_color(c(p.border))
        .bg(c(p.field_ground))
        .overflow_hidden()
}

fn day(at: &str) -> String {
    at.chars().take(10).collect()
}

fn point_of(at: Spot, o: Point<Pixels>) -> Point<Pixels> {
    point(o.x + px(at.x), o.y + px(at.y))
}

fn color(v: Vec3, alpha: f32) -> Hsla {
    Hsla::from(Rgba {
        r: v.x,
        g: v.y,
        b: v.z,
        a: alpha,
    })
}

impl PearlsView {
    pub fn new(ws: WeakEntity<Workspace>, is_first: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Find a pearl or project…"));
        let events = vec![
            cx.subscribe_in(&field, window, Self::typed),
            cx.on_blur(&focus, window, |v, _, cx| v.let_go(cx)),
            cx.observe_window_activation(window, |v, window, cx| {
                if !window.is_window_active() {
                    v.let_go(cx);
                }
            }),
        ];
        Self {
            ws,
            focus,
            field,
            typed: String::new(),
            control: None,
            is_placing: false,
            pictures: None,
            drawing: None,
            window: None,
            drag: None,
            started: Instant::now(),
            is_first,
            _events: events,
        }
    }

    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.control {
            s.let_go();
        }
        cx.notify();
    }

    /// The pearls are there: find them their places, off the UI thread.
    pub fn place(&mut self, graph: &Graph, asking: &[&str], cx: &mut Context<Self>) {
        if self.is_placing {
            return;
        }
        self.is_placing = true;
        let graph = graph.clone();
        let asking: Vec<String> = asking.iter().map(ToString::to_string).collect();
        let layout = cx.background_spawn(async move {
            let asking: Vec<&str> = asking.iter().map(String::as_str).collect();
            Layout::build(&graph, &asking)
        });
        cx.spawn(async move |this, cx| {
            let layout = layout.await;
            this.update(cx, |v, cx| {
                v.control = Some(Controller::new(layout));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn follow_theme(&mut self, cx: &mut Context<Self>) {
        if self.drawing.is_some_and(|d| d != t().is_dark) {
            cx.notify();
        }
    }

    /// Leave nothing behind on the graphics card.
    pub fn rest(&mut self, window: &mut Window) {
        if let Some(p) = self.pictures.take() {
            p.drop_all(window);
        }
        self.control = None;
    }

    /// Draw every body once for this theme, on all the cores there are.
    fn draw_bodies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_dark = t().is_dark;
        if self.drawing == Some(is_dark) {
            return;
        }
        self.drawing = Some(is_dark);
        if let Some(p) = self.pictures.take() {
            p.drop_all(window);
        }
        let bodies: Vec<_> = Body::all(is_dark)
            .into_iter()
            .map(|b| cx.background_spawn(async move { Base::render(b, SMALL) }))
            .collect();
        let around = cx.background_spawn(async move { (Picture::sky(is_dark), Picture::glow(is_dark, 384)) });
        cx.spawn(async move |this, cx| {
            let mut small = Vec::with_capacity(bodies.len());
            for b in bodies {
                small.push(b.await);
            }
            let (sky, glow) = around.await;
            this.update(cx, |v, cx| {
                if v.drawing == Some(is_dark) {
                    v.pictures = Pictures::new(is_dark, small, sky, glow);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Somebody is close to `body`: draw it bigger.
    fn draw_large(&mut self, body: Body, cx: &Context<Self>) {
        let Some(p) = &mut self.pictures else { return };
        if p.large.len() >= LARGE_KEPT {
            p.large.remove(0);
        }
        p.large.push((body, None));
        let base = cx.background_spawn(async move { Arc::new(Base::render(body, LARGE)) });
        cx.spawn(async move |this, cx| {
            let base = base.await;
            this.update(cx, |v, cx| {
                let all = v.pictures.iter_mut().flat_map(|p| &mut p.large);
                for (_, slot) in all.filter(|(b, _)| *b == body) {
                    *slot = Some(base.clone());
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ── the picture ─────────────────────────────────────────────────────

    fn resized(&mut self, to: Spot, cx: &mut Context<Self>) {
        if self.window == Some(to) {
            return;
        }
        let Some(s) = &mut self.control else { return };
        s.resize(to);
        if self.window.replace(to).is_none() && std::mem::take(&mut self.is_first) {
            let now = self.started.elapsed().as_secs_f64();
            s.enter(now);
        }
        cx.notify();
    }

    fn paint(&mut self, b: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(control), Some(pictures)) = (&self.control, &mut self.pictures) else {
            return;
        };
        pictures.frame += 1;
        let scale = window.scale_factor();
        let scene = Scene::of(control, pictures.is_dark, scale);
        let place = |at: Spot, half: f32| Bounds::centered_at(point_of(at, b.origin), size(px(half * 2.0), px(half * 2.0)));
        let show = |at: Bounds<Pixels>, image: Arc<RenderImage>, window: &mut Window| {
            window.paint_image(at, at, Corners::default(), image, 0, false).ok();
        };
        // A little larger than the page: at its edge a stretched picture mixes
        // with whatever lies next to it on the graphics card.
        show(b.dilate(px(16.0)), pictures.sky.clone(), window);
        if let Some((at, half)) = scene.glow {
            show(place(at, half), pictures.glow.clone(), window);
        }
        pictures.dust(&scene.dust, b.origin, window);
        let mut wanted: Vec<Body> = Vec::new();
        for (i, one) in scene.bodies.iter().enumerate() {
            let (image, is_missing) = pictures.get(one.look);
            if is_missing && !wanted.contains(&one.look.body) {
                wanted.push(one.look.body);
            }
            if let Some(image) = image {
                show(place(one.at, one.half), image, window);
            }
            if let Some(ring) = scene.ring.filter(|r| r.after == i) {
                let coral = color(colors(pictures.is_dark).coral, 1.0);
                let around = quad(
                    place(ring.at, ring.radius),
                    px(ring.radius),
                    transparent_black(),
                    px(ring.thick),
                    coral,
                    BorderStyle::Solid,
                );
                window.paint_quad(around);
            }
        }
        for r in &scene.ribbons {
            let Some(first) = r.triangles.first() else { continue };
            let mut path = Path::new(point_of(first[0], b.origin));
            let solid = point(0.0, 1.0);
            for one in &r.triangles {
                let [x, y, z] = one.map(|p| point_of(p, b.origin));
                path.push_triangle((x, y, z), (solid, solid, solid));
            }
            window.paint_path(path, color(r.color, r.alpha));
        }
        pictures.tidy(window);
        // The ones nearest come last, and matter most.
        for body in wanted.into_iter().rev().take(4) {
            self.draw_large(body, cx);
        }
    }

    fn picture(cx: &Context<Self>) -> Stateful<Div> {
        let me = cx.entity();
        let it = me.clone();
        let drawn = canvas(
            move |b, _, cx| me.update(cx, |v, cx| v.resized(spot(b.size.width.into(), b.size.height.into()), cx)),
            move |b, (), window, cx| {
                window.with_content_mask(Some(ContentMask { bounds: b }), |window| it.update(cx, |v, cx| v.paint(b, window, cx)));
                let (moved, up) = (it.downgrade(), it.downgrade());
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        moved.update(cx, |v, cx| v.dragged(ev, cx)).ok();
                    }
                });
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                        up.update(cx, |v, cx| v.released(ev.position - b.origin, cx)).ok();
                    }
                });
            },
        );
        div()
            .id("pearls-picture")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, ev: &MouseDownEvent, window, cx| {
                    window.focus(&v.focus, cx);
                    v.drag = Some(Drag {
                        from: ev.position,
                        last: ev.position,
                        is_drag: false,
                    });
                }),
            )
            .on_scroll_wheel(cx.listener(Self::scrolled))
            .on_pinch(cx.listener(|v, ev: &PinchEvent, _, cx| v.go(ev.delta * 42.0, 0.0, 0.0, cx)))
            .child(drawn.size_full())
    }

    // ── the hand and the keyboard ───────────────────────────────────────

    fn dragged(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(d) = &mut self.drag else { return };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return;
        }
        let way = ev.position - d.from;
        d.is_drag |= f32::from(way.x).hypot(way.y.into()) > STEADY;
        let by = ev.position - std::mem::replace(&mut d.last, ev.position);
        if let (true, Some(s)) = (d.is_drag, &mut self.control) {
            s.look(by.x.into(), by.y.into());
            cx.notify();
        }
    }

    fn released(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.drag.take().is_some_and(|d| !d.is_drag) {
            self.with(cx, |s, now| s.click(spot(at.x.into(), at.y.into()), now));
        }
    }

    fn scrolled(&mut self, ev: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (x, y) = match ev.delta {
            ScrollDelta::Pixels(d) => (f32::from(d.x) * 0.14, f32::from(d.y) * 0.14),
            ScrollDelta::Lines(d) => (d.x * 1.8, d.y * 1.8),
        };
        if ev.modifiers.alt || ev.modifiers.shift {
            self.go(0.0, -x, y, cx);
        } else {
            self.go(y, -x * 0.7, 0.0, cx);
        }
    }

    fn go(&mut self, forward: f32, right: f32, up: f32, cx: &mut Context<Self>) {
        self.with(cx, |s, _| s.step(forward, right, up));
    }

    fn with(&mut self, cx: &mut Context<Self>, does: impl FnOnce(&mut Controller, f64)) {
        let now = self.now();
        if let Some(s) = &mut self.control {
            does(s, now);
            cx.notify();
        }
    }

    fn typed(&mut self, field: &Entity<InputState>, ev: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        let said = field.read(cx).value().to_string();
        match ev {
            InputEvent::Change => {
                self.with(cx, |s, _| s.search(&said));
                self.typed = said;
            }
            InputEvent::PressEnter { .. } => {
                self.with(cx, Controller::fly_to_first);
                window.focus(&self.focus, cx);
            }
            InputEvent::Focus => self.with(cx, |s, _| s.is_searching = true),
            InputEvent::Blur => {}
        }
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
            return;
        }
        if k.key == "escape" {
            cx.stop_propagation();
            self.escape(window, cx);
        } else if self.focus.is_focused(window) {
            if matches!(k.key.as_str(), "h" | "0") {
                cx.stop_propagation();
                self.with(cx, Controller::fly_home);
            } else if let Some(go) = Go::of(&k.key) {
                cx.stop_propagation();
                let is_fast = k.modifiers.shift;
                self.with(cx, |s, now| {
                    s.hold(go, true, now);
                    s.hold(Go::Fast, is_fast, now);
                });
            }
        }
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if self.control.as_mut().is_none_or(|s| s.escape() == Escaped::Page) {
            self.leave(cx);
        }
        cx.notify();
    }

    fn leave(&self, cx: &mut Context<Self>) {
        self.tell(cx, Workspace::leave_pearls);
    }

    /// Have the window do something, once this view is done.
    fn tell(&self, cx: &mut Context<Self>, what: impl FnOnce(&mut Workspace, &mut Context<Workspace>) + 'static) {
        let ws = self.ws.clone();
        cx.defer(move |cx| {
            ws.update(cx, what).ok();
        });
    }

    /// What a click on something over the picture does.
    fn on<F: Fn(&mut Controller, f64) + 'static>(cx: &Context<Self>, does: F) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static + use<F> {
        let me = cx.weak_entity();
        move |_, window, cx| {
            me.update(cx, |v, cx| {
                window.focus(&v.focus, cx);
                v.with(cx, &does);
            })
            .ok();
        }
    }

    fn fly(cx: &Context<Self>, to: Hit) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static + use<> {
        Self::on(cx, move |s, now| {
            s.is_searching = false;
            s.fly_to(to, now);
        })
    }

    // ── what is over the picture ────────────────────────────────────────

    /// `el` with its middle at `at`.
    fn at(at: Spot, width: f32, el: impl IntoElement) -> Div {
        div()
            .absolute()
            .left(px((at.x - width / 2.0).round()))
            .top(px((at.y - 16.0).round()))
            .w(px(width))
            .h(px(32.0))
            .flex()
            .items_center()
            .justify_center()
            .child(el)
    }

    fn you(cx: &Context<Self>, at: Spot) -> Div {
        let p = t();
        let mark = div()
            .size(px(11.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border(px(1.2))
            .border_color(c(p.muted))
            .child(div().size(px(4.5)).rounded_full().bg(c(p.ink)));
        let badge = floating(true)
            .id("pearls-you")
            .px(px(12.0))
            .py(px(4.0))
            .rounded_full()
            .cursor_pointer()
            .child(mark)
            .child(text(ui::CARD, p.ink, "You"))
            .on_click(Self::on(cx, Controller::fly_home));
        Self::at(at, 96.0, badge)
    }

    fn project_label(s: &Controller, l: &Label, cx: &Context<Self>) -> Div {
        let p = t();
        let project = &s.layout.projects[l.index];
        let mut badge = floating(l.is_selected)
            .id(("pearls-project", l.index))
            .px(px(if l.is_compact { 8.0 } else { 10.0 }))
            .py(px(if l.is_compact { 2.0 } else { 3.0 }))
            .rounded_full()
            .cursor_pointer()
            .hover(|s| s.bg(c(p.surface_elevated)))
            .child(text(if l.is_compact { MICRO_STRONG } else { LABEL }, p.ink, short(&project.name)).whitespace_nowrap());
        if l.is_selected {
            badge = badge.border_color(c(p.coral));
        }
        if !l.is_compact && project.live() > 0 {
            badge = badge.child(text(MICRO, p.muted, format!("{} live", project.live())).whitespace_nowrap());
        }
        if project.needs_you > 0 {
            badge = badge.child(
                row(2.0)
                    .child(state(Shape::NeedsYou))
                    .child(text(MICRO_STRONG, p.amber, project.needs_you.to_string())),
            );
        }
        Self::at(l.at, label_width(project, l.is_compact), badge.on_click(Self::fly(cx, Hit::Project(l.index))))
    }

    fn pearl_label(s: &Controller, l: &Label, cx: &Context<Self>) -> Div {
        let p = t();
        let pearl = &s.layout.pearls[l.index];
        let mut badge = floating(l.is_selected)
            .id(("pearls-pearl", l.index))
            .max_w_full()
            .px(px(8.0))
            .py(px(2.0))
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(|s| s.bg(c(p.surface_elevated)))
            .child(state(pearl.shape))
            .child(line(if l.is_selected { LABEL } else { CAPTION }, p.ink, pearl.pearl.title.clone()));
        if l.is_selected {
            badge = badge.border_color(c(p.coral));
        }
        Self::at(l.at, PEARL_LABEL, badge.on_click(Self::fly(cx, Hit::Pearl(l.index))))
    }

    fn chip(id: &'static str, icon: IconName, said: &str, is_on: bool) -> Stateful<Div> {
        let p = t();
        floating(is_on)
            .id(id)
            .h(px(30.0))
            .px(px(10.0))
            .rounded(px(8.0))
            .cursor_pointer()
            .hover(|s| s.bg(c(p.surface_elevated)))
            .child(ui::icon(icon, 12.0, p.muted))
            .child(text(CAPTION_STRONG, p.ink, said.to_string()))
    }

    fn filter(s: &Controller, cx: &Context<Self>) -> Div {
        let p = t();
        let half = |id: &'static str, said: &str, is_on: bool, finished: bool| {
            let el = div().id(id).px(px(10.0)).py(px(3.0)).rounded(px(6.0)).cursor_pointer().child(text(
                if is_on { CAPTION_STRONG } else { CAPTION },
                if is_on { p.ink } else { p.muted },
                said.to_string(),
            ));
            let el = if is_on { el.bg(c(p.selection)) } else { el.hover(|s| s.bg(c(p.hover))) };
            el.on_click(Self::on(cx, move |s, _| s.shows_finished = finished))
        };
        floating(false)
            .gap(px(2.0))
            .h(px(30.0))
            .p(px(2.0))
            .rounded(px(8.0))
            .child(half("pearls-all", "All", s.shows_finished, true))
            .child(half("pearls-live", "Live", !s.shows_finished, false))
    }

    fn toolbar(&self, s: &Controller, cx: &Context<Self>) -> Div {
        let p = t();
        let mut find = floating(false).h(px(30.0)).px(px(10.0)).rounded(px(8.0));
        find = if s.is_narrow() { find.flex_1() } else { find.w(px(268.0)) };
        find = find.child(ui::icon(IconName::Search, 12.0, p.muted)).child(plain_field(&self.field));
        if !s.query().is_empty() {
            let clear = div()
                .id("pearls-clear")
                .cursor_pointer()
                .child(ui::icon(IconName::X, 11.0, p.muted))
                .on_click(Self::on(cx, |s, _| {
                    s.search("");
                    s.is_searching = false;
                }));
            find = find.child(clear);
        }
        let home = Self::chip("pearls-home", IconName::House, "Home", false).on_click(Self::on(cx, Controller::fly_home));
        let list = Self::chip("pearls-list", IconName::List, "In view", s.lists_in_view).on_click(Self::on(cx, |s, _| s.lists_in_view = !s.lists_in_view));
        let done = Self::chip("pearls-done", IconName::X, "Done", false).on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.leave(cx)));
        let gap = || div().flex_1();
        let bar = column(8.0).absolute().top_0().left_0().w_full().p(px(16.0));
        let bar = if s.is_narrow() {
            bar.child(row(8.0).child(find).child(done))
                .child(row(8.0).child(Self::filter(s, cx)).child(gap()).child(home).child(list))
        } else {
            bar.child(row(8.0).child(find).child(gap()).child(Self::filter(s, cx)).child(home).child(list).child(done))
        };
        bar.children(s.lists_hits().then(|| Self::hits(s, cx)))
    }

    /// One line of a list.
    fn item(id: ElementId) -> Stateful<Div> {
        let p = t();
        row(8.0)
            .id(id)
            .w_full()
            .flex_none()
            .px(px(10.0))
            .py(px(5.0))
            .cursor_pointer()
            .hover(|s| s.bg(c(p.hover)))
    }

    fn project_row(s: &Controller, i: usize, side: String, cx: &Context<Self>) -> Stateful<Div> {
        let p = t();
        Self::item(("pearls-in-project", i).into())
            .child(ui::icon(IconName::CircleDot, 11.0, p.muted))
            .child(line(BODY_STRONG, p.ink, s.layout.projects[i].name.clone()).flex_1())
            .child(text(MICRO, p.muted, side).flex_none())
            .on_click(Self::fly(cx, Hit::Project(i)))
    }

    fn pearl_row(s: &Controller, i: usize, note: Option<String>, cx: &Context<Self>) -> Stateful<Div> {
        let p = t();
        let pearl = &s.layout.pearls[i];
        let said = column(1.0)
            .flex_1()
            .min_w_0()
            .child(line(CALLOUT, p.ink, pearl.pearl.title.clone()))
            .children(note.map(|n| line(MICRO, p.muted, n)));
        Self::item(("pearls-in", i).into())
            .child(state(pearl.shape))
            .child(said)
            .on_click(Self::fly(cx, Hit::Pearl(i)))
    }

    fn hits(s: &Controller, cx: &Context<Self>) -> Div {
        let p = t();
        let all = sheet().gap_0().w(px(344.0)).max_w_full();
        let query = s.query().trim();
        let say = |said: String| text(CAPTION, p.muted, said).p(px(12.0));
        if query.is_empty() {
            return all.child(say("Type a pearl title or project name to fly straight there.".into()));
        }
        if s.found.is_empty() && s.found_projects.is_empty() {
            return all.child(say(format!("Nothing matches “{query}”.")));
        }
        let mut all = all;
        if !s.found_projects.is_empty() {
            all = all.child(heading_in("PROJECTS").px(px(12.0)).pt(px(8.0)).pb(px(2.0)));
            all = all.children(
                s.found_projects
                    .iter()
                    .map(|i| Self::project_row(s, *i, format!("{} live", s.layout.projects[*i].live()), cx)),
            );
        }
        if !s.found.is_empty() {
            let n = s.found.len();
            let said = format!("{n}{} MATCHING {}", if n == 24 { "+" } else { "" }, if n == 1 { "PEARL" } else { "PEARLS" });
            let rows = s.found.iter().map(|i| {
                let one = &s.layout.pearls[*i];
                let note = format!("{} · {} · {}", one.pearl.project, one.shape.label(), day(&one.pearl.created));
                Self::pearl_row(s, *i, Some(note), cx)
            });
            all = all
                .children((!s.found_projects.is_empty()).then(divider))
                .child(
                    row(8.0)
                        .px(px(12.0))
                        .py(px(7.0))
                        .child(heading_in(said).flex_1())
                        .child(text(MICRO, p.faint, "Enter to fly")),
                )
                .child(divider())
                .child(column(0.0).id("pearls-hits").max_h(px(300.0)).py(px(4.0)).overflow_y_scroll().children(rows));
        }
        all
    }

    fn in_view(s: &Controller, cx: &Context<Self>) -> Div {
        let (projects, pearls) = s.in_view();
        let some = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "S" });
        let head = format!("IN VIEW · {} · {}", some(projects.len(), "PROJECT"), some(pearls.len(), "PEARL"));
        let rows = projects.iter().take(12).map(|i| {
            let p = &s.layout.projects[*i];
            Self::project_row(s, *i, format!("{} live / {}", p.live(), p.total()), cx).into_any_element()
        });
        let below = pearls.iter().map(|i| {
            let one = &s.layout.pearls[*i];
            Self::pearl_row(s, *i, Some(format!("{} · {}", one.pearl.project, one.shape.label())), cx).into_any_element()
        });
        let list = column(0.0)
            .id("pearls-in-view")
            .max_h(px(360.0))
            .py(px(4.0))
            .overflow_y_scroll()
            .children(rows)
            .children((!projects.is_empty() && !pearls.is_empty()).then(|| divider().my(px(4.0))))
            .children(below);
        let close = Self::close("pearls-close-list").on_click(Self::on(cx, |s, _| s.lists_in_view = false));
        sheet()
            .gap_0()
            .absolute()
            .left(px(16.0))
            .top(px(if s.is_narrow() { 98.0 } else { 58.0 }))
            .w(px(316.0))
            .child(row(8.0).px(px(12.0)).py(px(8.0)).child(heading_in(head).flex_1()).child(close))
            .child(divider())
            .child(list)
    }

    fn close(id: &'static str) -> Stateful<Div> {
        let p = t();
        div()
            .id(id)
            .size(px(20.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .cursor_pointer()
            .hover(|s| s.bg(c(p.hover)))
            .child(ui::icon(IconName::X, 11.0, p.muted))
    }

    // ── cards ───────────────────────────────────────────────────────────

    fn card(&self, s: &Controller, cx: &Context<Self>) -> Option<Div> {
        let body = match s.selected? {
            Hit::Pearl(i) => self.pearl_card(s, i, cx),
            Hit::Project(i) => Self::project_card(s, i, cx),
            Hit::You => return None,
        };
        let body = sheet().p(px(16.0)).child(body);
        let around = div().absolute().flex();
        Some(if s.is_narrow() {
            around.bottom(px(12.0)).left_0().w_full().px(px(12.0)).child(body.w_full())
        } else {
            around
                .top(px(62.0))
                .bottom(px(16.0))
                .right(px(16.0))
                .w(px(CARD))
                .flex_col()
                .justify_center()
                .child(body.w_full())
        })
    }

    fn project_card(s: &Controller, i: usize, cx: &Context<Self>) -> Div {
        let p = t();
        let project = &s.layout.projects[i];
        let parent = project.parent.map_or_else(
            || text(CAPTION, p.muted, "Top-level project").into_any_element(),
            |up| {
                crate::panel::link("pearls-parent", CAPTION, format!("Part of {}", s.layout.projects[up].name))
                    .on_click(Self::fly(cx, Hit::Project(up)))
                    .into_any_element()
            },
        );
        let close = Self::close("pearls-close-card").on_click(Self::on(cx, |s, _| s.selected = None));
        let head = row(8.0)
            .child(ui::icon(IconName::CircleDot, 12.0, p.muted))
            .child(div().flex_1().min_w_0().child(parent))
            .child(close);
        let mut name = row(8.0).child(text(SECTION, p.ink, project.name.clone()).min_w_0());
        if project.needs_you > 0 {
            name = name.child(needs_you_pill(project.needs_you).flex_none());
        }
        let count = |n: usize, said: &str, color| {
            column(1.0)
                .flex_1()
                .child(text(ui::CARD, color, n.to_string()))
                .child(text(MICRO, p.muted, said.to_string()))
        };
        let counts = list_box()
            .flex_row()
            .px(px(10.0))
            .py(px(8.0))
            .child(count(project.live(), "Live", p.ink))
            .child(count(project.in_progress, "In progress", p.online))
            .child(count(project.open, "Open", p.muted))
            .child(count(project.finished, "Finished", p.muted));
        let mut all = column(12.0).child(head).child(name).child(counts);
        let n = project.children.len();
        if n > 0 {
            let children = project.children.iter().take(4).map(|i| {
                pill(MICRO, p.ink, short(&s.layout.projects[*i].name))
                    .id(("pearls-child", *i))
                    .cursor_pointer()
                    .hover(|s| s.bg(c(p.hover)))
                    .on_click(Self::fly(cx, Hit::Project(*i)))
            });
            all = all.child(
                column(6.0)
                    .child(heading_in(format!("INCLUDES {n} PROJECT{}", if n == 1 { "" } else { "S" })))
                    .child(div().flex().flex_wrap().gap(px(6.0)).children(children)),
            );
        }
        let newest = s.layout.newest(i, 4);
        if !newest.is_empty() {
            let rows = newest.into_iter().enumerate().map(|(at, i)| {
                let day = day(s.layout.pearls[i].pearl.day());
                let el = Self::pearl_row(s, i, None, cx).child(text(MICRO, p.muted, day).flex_none());
                column(0.0).children((at > 0).then(divider)).child(el)
            });
            all = all.child(column(6.0).child(heading_in("NEWEST")).child(list_box().children(rows)));
        }
        all
    }

    fn pearl_card(&self, s: &Controller, i: usize, cx: &Context<Self>) -> Div {
        let p = t();
        let one = &s.layout.pearls[i];
        let project = &s.layout.projects[one.project];
        let ink = match one.shape {
            Shape::NeedsYou => p.amber,
            Shape::InProgress => p.online,
            _ => p.muted,
        };
        let close = Self::close("pearls-close-card").on_click(Self::on(cx, |s, _| s.selected = None));
        let mut head = row(6.0).child(state(one.shape)).child(text(LABEL, ink, one.shape.label())).child(text(
            CAPTION,
            p.muted,
            format!("· {}", one.pearl.kind.replace(['_', '-'], " ")),
        ));
        if one.pearl.priority <= 1 {
            let is_first = one.pearl.priority == 0;
            head = head.child(pill(MICRO_STRONG, if is_first { p.ink } else { p.muted }, format!("P{}", one.pearl.priority)));
        }
        let home = project.parent.map_or_else(
            || short(&project.name),
            |up| format!("{} · in {}", short(&project.name), short(&s.layout.projects[up].name)),
        );
        let home = pill(CAPTION, p.ink, home)
            .id("pearls-home-of")
            .cursor_pointer()
            .on_click(Self::fly(cx, Hit::Project(one.project)));
        let mut all = column(12.0)
            .child(head.child(div().flex_1()).child(close))
            .child(text(SECTION, p.ink, one.pearl.title.clone()))
            .child(row(8.0).child(home).child(text(MICRO, p.muted, day(&one.pearl.created))));
        let groups = s.layout.relations(i);
        if !groups.is_empty() {
            let groups = groups.into_iter().map(|g| {
                let head = heading_in(format!("{} · {}", g.title.to_uppercase(), g.pearls.len()));
                let rows = g.pearls.iter().take(5).enumerate().map(|(at, i)| {
                    let other = &s.layout.pearls[*i];
                    let note = (other.project != one.project).then(|| other.pearl.project.clone());
                    let el = Self::pearl_row(s, *i, note, cx).id(eid(&g.title, &i.to_string()));
                    column(0.0)
                        .children((at > 0).then(divider))
                        .child(el.child(ui::icon(IconName::ArrowRight, 10.0, p.faint)))
                });
                column(6.0).flex_none().child(head).child(list_box().children(rows))
            });
            all = all.child(column(10.0).id("pearls-relations").max_h(px(280.0)).overflow_y_scroll().children(groups));
        }
        let id = one.pearl.id.clone();
        let open = button("pearls-open", "Open", Kind::Main, cx).on_click(cx.listener(move |v, _: &ClickEvent, _, cx| {
            let id = id.clone();
            v.tell(cx, move |ws, cx| {
                ws.open_pearl(&id);
                ws.changed(cx);
            });
        }));
        all.child(medium(open).w_full())
    }

    fn legend(s: &Controller) -> Div {
        let p = t();
        let part = |shape: Shape| row(4.0).child(state(shape)).child(text(MICRO, p.muted, shape.label()));
        let said = |s: Div| s.px(px(12.0)).py(px(5.0)).rounded_full();
        let legend = said(floating(false).gap(px(12.0)))
            .children((s.layout.needs_you > 0).then(|| part(Shape::NeedsYou)))
            .child(part(Shape::InProgress))
            .child(part(Shape::Open))
            .children(s.shows_finished.then(|| part(Shape::Finished)));
        let hint = (s.selected.is_none() && !s.lists_hits() && !s.is_narrow())
            .then(|| said(floating(false)).child(text(MICRO, p.muted, "Drag to look · Scroll or WASD to fly · H home")));
        row(12.0)
            .absolute()
            .bottom(px(16.0))
            .left(px(16.0))
            .right(px(16.0))
            .child(legend)
            .child(div().flex_1())
            .children(hint)
    }
}

impl Render for PearlsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.draw_bodies(window, cx);
        let now = self.now();
        let base = div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(c(t().ground))
            .track_focus(&self.focus)
            .key_context("Pearls")
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(|v, ev: &KeyUpEvent, _, cx| {
                if let Some(go) = Go::of(&ev.keystroke.key) {
                    v.with(cx, |s, now| s.hold(go, false, now));
                }
            }))
            .on_modifiers_changed(cx.listener(|v, ev: &ModifiersChangedEvent, _, cx| {
                let is_fast = ev.modifiers.shift;
                v.with(cx, |s, now| s.hold(Go::Fast, is_fast, now));
            }));
        if self.pictures.is_none() {
            return base.child(waiting("Reading your pearls…".into()));
        }
        let Some(control) = &mut self.control else {
            return base.child(waiting("Reading your pearls…".into()));
        };
        // Whoever types elsewhere never lets go of the key here.
        if !self.focus.is_focused(window) {
            control.let_go();
        }
        control.tick(now);
        if control.is_moving() {
            window.request_animation_frame();
        }
        // Escape and the cross empty the search too.
        let query = control.query().to_string();
        if self.typed != query {
            self.typed.clone_from(&query);
            self.field.update(cx, |f, cx| f.set_value(query, window, cx));
        }
        let base = base.child(Self::picture(cx));
        // Nothing has a place before the size of the window is known.
        let Some(s) = self.control.as_ref().filter(|_| self.window.is_some()) else {
            return base;
        };
        let is_covered = s.is_narrow() && s.selected.is_some();
        base.children(s.pearl_labels().iter().map(|l| Self::pearl_label(s, l, cx)))
            .children(s.project_labels().iter().map(|l| Self::project_label(s, l, cx)))
            .children(s.you().map(|at| Self::you(cx, at)))
            .children((!is_covered).then(|| Self::legend(s)))
            .children(self.card(s, cx))
            .children(s.lists_in_view.then(|| Self::in_view(s, cx)))
            .child(self.toolbar(s, cx))
    }
}

/// Said where the picture will be.
pub fn waiting(said: String) -> Div {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p(px(32.0))
        .child(text(CALLOUT, t().muted, said))
}
