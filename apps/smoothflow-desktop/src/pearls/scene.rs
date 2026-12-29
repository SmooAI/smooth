//! What a frame is made of: which pictures go where, the far ones first, and
//! the lines between them. Lines go on top of all bodies in one go, so they
//! are cut here wherever something nearer hides them.

use std::collections::{HashMap, HashSet};

use super::camera::{spot, Eye, Hit, Spot};
use super::controller::Controller;
use super::space::LinkKind;
use super::sprite::{colors, haze, Body, Colors, Kind, Look, Picture, Tint, VARIANTS};
use super::vec3::{mix, smoothstep, vec3, Vec3};

/// A picture in the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drawn {
    pub look: Look,
    /// Its middle, and from there to its edge, in points.
    pub at: Spot,
    pub half: f32,
}

/// A circle around the selected one, right after the body it is around.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ring {
    pub after: usize,
    pub at: Spot,
    pub radius: f32,
    pub thick: f32,
}

/// Triangles of one colour.
#[derive(Debug, Clone, PartialEq)]
pub struct Ribbon {
    pub color: Vec3,
    pub alpha: f32,
    pub triangles: Vec<[Spot; 3]>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scene {
    /// The light around you, behind everything: its middle and half its width.
    pub glow: Option<(Spot, f32)>,
    /// Pearls too small for a picture of their own, behind the others.
    pub dust: Vec<Drawn>,
    /// The far ones first.
    pub bodies: Vec<Drawn>,
    pub ring: Option<Ring>,
    pub ribbons: Vec<Ribbon>,
}

/// Smaller than this many pixels, a pearl would come and go as it moves.
const LEAST: f32 = 3.0;
/// Half as wide as a pearl that has to be a picture, in pixels. Thousands of
/// pictures take a while; thousands of coloured dots don't.
const DOT: f32 = 4.5;

impl Scene {
    /// What the camera sees; `scale` is how many pixels a point has.
    #[must_use]
    pub fn of(space: &Controller, is_dark: bool, scale: f32) -> Self {
        let window = space.window();
        let eye = space.pose.eye(window);
        let layout = &space.layout;
        let end = 380.0_f32.max(layout.radius * 2.75);
        let focus = Focus::of(space);
        let mut found: Vec<(f32, f32, Drawn, bool)> = Vec::with_capacity(layout.pearls.len() + layout.projects.len() + 1);
        let mut glow = None;

        let mut add = |center: Vec3, radius: f32, body: Body, tint: Tint| {
            let (at, depth) = eye.project(center)?;
            let size = eye.scale / depth * radius;
            let half = (size * body.reach()).max(LEAST / scale / 2.0);
            // The camera is as good as inside it.
            if eye.misses(at, half) || half > window.y * 1.5 {
                return Some((at, size));
            }
            let look = Look::new(body, tint, haze(depth, end), half * 2.0 * scale);
            found.push((depth, size, Drawn { look, at, half }, tint == Tint::Selected));
            Some((at, size))
        };
        let body = |kind, seed: u32, is_urgent| Body {
            kind,
            #[allow(clippy::cast_possible_truncation)]
            variant: ((seed >> 8) % u32::from(VARIANTS)) as u8,
            is_urgent,
            is_dark,
        };
        let dimmed = if focus.is_any { Tint::Dimmed } else { Tint::Plain };
        if let Some((at, size)) = add(Vec3::ZERO, layout.you_radius, body(Kind::You, 0, false), dimmed) {
            let half = size * Picture::GLOW;
            if !focus.is_any && !eye.misses(at, half) && half < window.y * 4.0 {
                glow = Some((at, half));
            }
        }
        for p in &layout.projects {
            let tint = match () {
                () if space.selected == Some(Hit::Project(p.index)) => Tint::Selected,
                () if focus.is_any && !focus.projects.contains(&p.index) => Tint::Dimmed,
                () => Tint::Plain,
            };
            add(p.center, p.core_radius, body(Kind::Project, 0, false), tint);
        }
        for p in &layout.pearls {
            let tint = match () {
                () if focus.pearl == Some(p.index) => Tint::Selected,
                () if focus.found.contains(&p.index) => Tint::Found,
                () if focus.linked.contains(&p.index) => Tint::Plain,
                () => dimmed,
            };
            if !space.shows_finished && !p.pearl.is_live() && !focus.is_on(p.index) {
                continue;
            }
            // A finished one has no band.
            let is_urgent = p.is_urgent();
            add(p.position, p.radius, body(Kind::Pearl(p.shape), p.seed, is_urgent), tint);
        }
        found.sort_by(|a, b| b.0.total_cmp(&a.0));

        let veil = Veil::new(window, &found);
        let mut cover = Cover::new(window);
        let mut dust = Vec::new();
        found.retain(|(_, _, one, _)| {
            let is_dot = one.half * scale < DOT && one.look.is_plain() && !cover.is_over(one.at);
            if is_dot {
                dust.push(*one);
            } else if one.half > BIG {
                cover.add(one);
            }
            !is_dot
        });

        let ring = found.iter().position(|f| f.3).map(|after| {
            let (_, size, drawn, _) = &found[after];
            Ring {
                after,
                at: drawn.at,
                radius: size * drawn.look.body.ring(),
                thick: (size * 0.12).clamp(1.5, 5.0),
            }
        });
        let ribbons = lines(space, &eye, &focus, &veil, colors(is_dark), end);
        Self {
            glow,
            dust,
            bodies: found.into_iter().map(|(_, _, drawn, _)| drawn).collect(),
            ring,
            ribbons,
        }
    }
}

/// What is looked at, so that the rest can step back.
struct Focus {
    is_any: bool,
    pearl: Option<usize>,
    linked: HashSet<usize>,
    found: HashSet<usize>,
    projects: HashSet<usize>,
}

impl Focus {
    fn of(space: &Controller) -> Self {
        let layout = &space.layout;
        let pearl = space.selected_pearl();
        let linked: HashSet<usize> = pearl.map(|p| layout.neighbours(p).collect()).unwrap_or_default();
        let found: HashSet<usize> = space.found.iter().copied().collect();
        let on = pearl.iter().chain(&linked).chain(&found);
        Self {
            is_any: pearl.is_some() || !found.is_empty(),
            projects: on.map(|p| layout.pearls[*p].project).collect(),
            pearl,
            linked,
            found,
        }
    }

    fn is_on(&self, pearl: usize) -> bool {
        self.pearl == Some(pearl) || self.linked.contains(&pearl) || self.found.contains(&pearl)
    }
}

/// Where the bigger pictures drawn so far are: dots go behind all pictures, so
/// a dot in front of one has to be a picture too.
struct Cover {
    tiles: usize,
    big: Vec<Vec<(Spot, f32)>>,
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn tile(v: f32) -> usize {
    (v.max(0.0) / TILE) as usize
}

impl Cover {
    fn new(window: Spot) -> Self {
        let tiles = tile(window.x) + 1;
        Self {
            tiles,
            big: vec![Vec::new(); tiles * (tile(window.y) + 1)],
        }
    }

    fn add(&mut self, one: &Drawn) {
        let (at, half) = (one.at, one.half);
        for row in self.big.chunks_mut(self.tiles).take(tile(at.y + half) + 1).skip(tile(at.y - half)) {
            for one in row.iter_mut().take(tile(at.x + half) + 1).skip(tile(at.x - half)) {
                one.push((at, half));
            }
        }
    }

    fn is_over(&self, at: Spot) -> bool {
        let x = tile(at.x).min(self.tiles - 1);
        let there = self.big.get(tile(at.y) * self.tiles + x);
        there.into_iter().flatten().any(|(c, half)| is_in(at, *c, *half, *half))
    }
}

/// How far away the nearest thing is, everywhere in the window.
struct Veil {
    wide: usize,
    high: usize,
    near: Vec<f32>,
    /// Those whose edge has to be exact, by the tile they touch.
    big: Vec<Vec<(f32, Spot, f32, f32)>>,
    tiles: usize,
}

/// Points per cell of the [`Veil`].
const CELL: f32 = 2.0;
const BIG: f32 = 10.0;
/// Points per tile of the big ones.
const TILE: f32 = 48.0;

impl Veil {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn new(window: Spot, found: &[(f32, f32, Drawn, bool)]) -> Self {
        let cells = |v: f32| (v.max(0.0) / CELL).ceil() as usize + 1;
        let (wide, high) = (cells(window.x), cells(window.y));
        let (tiles, down) = (tile(window.x) + 1, tile(window.y) + 1);
        let mut veil = Self {
            wide,
            high,
            near: vec![f32::MAX; wide * high],
            big: vec![Vec::new(); tiles * down],
            tiles,
        };
        for (depth, size, drawn, _) in found {
            let (across, along) = match drawn.look.body.kind {
                Kind::You => (0.66, 0.66),
                Kind::Project => (0.72, 0.72),
                Kind::Pearl(super::space::Shape::NeedsYou) => (0.82, 0.82),
                Kind::Pearl(super::space::Shape::Finished) => (0.84, 0.60),
                Kind::Pearl(_) => (0.92, 0.92),
            };
            let (rx, ry) = (size * across, size * along);
            if rx > BIG {
                let at = drawn.at;
                for y in tile(at.y - ry)..=tile(at.y + ry).min(down - 1) {
                    for x in tile(at.x - rx)..=tile(at.x + rx).min(tiles - 1) {
                        veil.big[y * tiles + x].push((*depth, at, rx, ry));
                    }
                }
                continue;
            }
            // The far ones come first, so the last to write is the nearest.
            for y in cells(drawn.at.y - ry).saturating_sub(1)..cells(drawn.at.y + ry).min(high) {
                for x in cells(drawn.at.x - rx).saturating_sub(1)..cells(drawn.at.x + rx).min(wide) {
                    #[allow(clippy::cast_precision_loss)]
                    let middle = spot((x as f32 + 0.5) * CELL, (y as f32 + 0.5) * CELL);
                    if is_in(middle, drawn.at, rx, ry) {
                        veil.near[y * wide + x] = *depth;
                    }
                }
            }
        }
        veil
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn hides(&self, at: Spot, depth: f32) -> bool {
        if at.x < 0.0 || at.y < 0.0 {
            return false;
        }
        let (x, y) = ((at.x / CELL) as usize, (at.y / CELL) as usize);
        let near = if x < self.wide && y < self.high {
            self.near[y * self.wide + x]
        } else {
            f32::MAX
        };
        let (x, y) = ((at.x / TILE) as usize, (at.y / TILE) as usize);
        let big = if x < self.tiles { self.big.get(y * self.tiles + x) } else { None };
        near < depth || big.into_iter().flatten().any(|(d, c, rx, ry)| *d < depth && is_in(at, *c, *rx, *ry))
    }
}

fn is_in(p: Spot, center: Spot, rx: f32, ry: f32) -> bool {
    let (dx, dy) = ((p.x - center.x) / rx, (p.y - center.y) / ry);
    dx * dx + dy * dy <= 1.0
}

/// How a line looks at one of its places.
struct Line<'a> {
    from: Vec3,
    to: Vec3,
    /// How high it arches.
    lift: f32,
    width: f32,
    /// None for the ones that hold projects.
    kind: Option<&'a LinkKind>,
    is_live: bool,
    asks: bool,
    is_selected: bool,
    is_found: bool,
    is_dimmed: bool,
    crosses: bool,
    /// From you.
    is_top: bool,
    /// How far its ends are inside a body.
    inside: (f32, f32),
}

impl Line<'_> {
    fn at(&self, t: f32) -> Vec3 {
        let middle = (self.from + self.to) * 0.5 + Vec3::UP * self.lift;
        let u = 1.0 - t;
        self.from * (u * u) + middle * (2.0 * u * t) + self.to * (t * t)
    }

    /// Dashes per line, and how much of each is there.
    fn dashes(&self) -> Option<(u8, f32)> {
        match self.kind {
            Some(LinkKind::Related | LinkKind::Other(_)) => Some((if self.crosses { 22 } else { 12 }, 0.54)),
            Some(LinkKind::Duplicate) => Some((20, 0.34)),
            _ => None,
        }
    }

    /// Its colour, and how much of it shows from `far` when its nearer end is `near` away.
    fn look(&self, c: &Colors, far: f32, near: f32) -> (Vec3, f32) {
        let Some(kind) = self.kind else {
            let base = match (self.is_top, c.is_dark) {
                (true, true) => 0.78,
                (true, false) => 0.72,
                (false, true) => 0.50,
                (false, false) => 0.46,
            };
            return if self.is_selected {
                (c.link_project.mix(c.coral, 0.35), f32::max(base, 0.72))
            } else {
                (c.link_project, base * if self.is_dimmed { 0.28 } else { 1.0 })
            };
        };
        // From nearby only the lines of the pearls right there; from afar only what waits for what.
        let close = 1.0 - smoothstep(11.0, 20.5, near);
        let away = smoothstep(55.0, 120.0, far);
        let by = |live: f32, finished: f32| if self.is_live { live } else { finished };
        let (mut color, mut alpha) = match kind {
            LinkKind::Blocks if self.asks => (c.link_asks, (0.62 * close).max(0.48 * away)),
            LinkKind::Blocks => (by_color(self.is_live, c), (by(0.42, 0.14) * close).max(by(0.24, 0.0) * away)),
            LinkKind::Related | LinkKind::Other(_) if self.crosses => {
                let afar = if c.is_dark { by(0.08, 0.03) } else { by(0.095, 0.04) };
                (c.link_live, (afar * away).max(by(0.32, 0.12) * close))
            }
            LinkKind::PartOf => (by_color(self.is_live, c), by(0.24, 0.08) * close),
            _ => (by_color(self.is_live, c), by(0.30, 0.10) * close),
        };
        if self.is_found {
            (color, alpha) = (c.link_live, alpha.max(0.54));
        }
        if self.is_selected {
            let waits = *kind == LinkKind::Blocks;
            (color, alpha) = (c.link_selected.mix(c.link_live, if waits { 0.0 } else { 0.24 }), 0.90);
        } else if self.is_dimmed {
            alpha *= 0.05;
        }
        (color, alpha)
    }
}

const fn by_color(is_live: bool, c: &Colors) -> Vec3 {
    if is_live {
        c.link_live
    } else {
        c.link_finished
    }
}

/// Fainter than this isn't there.
const FAINTEST: f32 = 0.015;

#[allow(clippy::cast_precision_loss)]
fn lines(space: &Controller, eye: &Eye, focus: &Focus, veil: &Veil, c: &Colors, end: f32) -> Vec<Ribbon> {
    let layout = &space.layout;
    let mut out = Ribbons::default();
    for p in &layout.projects {
        let (from, inside) = p.parent.map_or((Vec3::ZERO, layout.you_radius * 0.66), |i| {
            (layout.projects[i].center, layout.projects[i].core_radius * 0.72)
        });
        let is_top = p.parent.is_none();
        out.add(
            &Line {
                from,
                to: p.center,
                lift: (from.distance(p.center) * 0.09).clamp(2.2, 13.0),
                width: match p.depth {
                    1 => 0.68,
                    2 => 0.36,
                    _ => 0.24,
                },
                kind: None,
                is_live: true,
                asks: false,
                is_selected: space.selected_project().is_some_and(|s| s == p.index || Some(s) == p.parent),
                is_found: false,
                is_dimmed: focus.is_any && !focus.projects.contains(&p.index),
                crosses: false,
                is_top,
                inside: (inside, p.core_radius * 0.72),
            },
            eye,
            veil,
            c,
            end,
        );
    }
    for l in &layout.links {
        let is_selected = focus.pearl.is_some_and(|s| s == l.from || s == l.to);
        let is_found = focus.found.contains(&l.from) || focus.found.contains(&l.to);
        if !space.shows_finished && !l.is_live && !is_selected && !is_found {
            continue;
        }
        let (from, to) = (&layout.pearls[l.from], &layout.pearls[l.to]);
        let far = from.position.distance(to.position);
        let waits = l.kind == LinkKind::Blocks;
        out.add(
            &Line {
                from: from.position,
                to: to.position,
                lift: if l.crosses {
                    (far * 0.22 + ((l.from * 31 + l.to * 17) % 11) as f32 * 1.4).clamp(7.0, 36.0)
                } else {
                    (far * 0.14).clamp(0.85, 6.2)
                },
                width: match () {
                    () if is_selected && l.crosses => 0.20,
                    () if is_selected => 0.16,
                    () if l.needs_you && waits => 0.14,
                    () if l.crosses => 0.08,
                    () if waits && l.is_live => 0.11,
                    () if waits => 0.06,
                    () if l.is_live => 0.075,
                    () => 0.05,
                },
                kind: Some(&l.kind),
                is_live: l.is_live,
                asks: l.needs_you,
                is_selected,
                is_found,
                is_dimmed: focus.is_any && !is_selected && !is_found,
                crosses: l.crosses,
                is_top: false,
                inside: (from.radius * 0.9, to.radius * 0.9),
            },
            eye,
            veil,
            c,
            end,
        );
    }
    out.done()
}

/// Pieces of lines by their colour: a window can have thousands of them, and
/// one shape of many triangles is cheap where thousands of shapes aren't.
#[derive(Default)]
struct Ribbons(HashMap<[u8; 4], Ribbon>);

impl Ribbons {
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn add(&mut self, line: &Line, eye: &Eye, veil: &Veil, c: &Colors, end: f32) {
        let near = line.from.distance(eye.position).min(line.to.distance(eye.position));
        let middle = line.at(0.5);
        let places = [line.from, middle, line.to].map(|p| eye.project(p));
        if places.iter().all(Option::is_none) {
            return;
        }
        let most = [line.from, middle, line.to]
            .into_iter()
            .map(|p| line.look(c, p.distance(eye.position), near).1)
            .fold(0.0, f32::max);
        if most < FAINTEST {
            return;
        }
        // As many pieces as its length in the window asks for.
        let on_screen: Vec<Spot> = places.iter().flatten().map(|(p, _)| *p).collect();
        let long: f32 = on_screen.windows(2).map(|p| (p[1].x - p[0].x).hypot(p[1].y - p[0].y)).sum();
        let pieces = if on_screen.len() < 3 { 64 } else { (long / 9.0).clamp(6.0, 64.0) as usize };
        let steps = (long / pieces as f32 / CELL).clamp(1.0, 5.0) as usize;

        let edge = |t: f32| {
            let at = line.at(t);
            let (place, depth) = eye.project(at)?;
            Some((at, place, depth))
        };
        // A thick line has one colour: each change would show as a crack.
        let is_even = line.kind.is_none() || line.is_selected;
        let dashes = line.dashes();
        // Dashes too short to see are a fainter line.
        let (count, part) = dashes.unwrap_or((1, 1.0));
        let shows_dashes = dashes.is_some() && long / f32::from(count) > 5.0;
        let (count, faint) = if shows_dashes { (usize::from(count), 1.0) } else { (1, part) };
        let part = if shows_dashes { part } else { 1.0 };

        for dash in 0..count {
            let pieces = pieces.div_ceil(count).max(1);
            let from = dash as f32 / count as f32;
            let long = part / count as f32;
            let mut before = edge(from);
            let mut sides: Option<[Spot; 2]> = None;
            for i in 0..pieces {
                let (t0, t1) = (from + long * i as f32 / pieces as f32, from + long * (i + 1) as f32 / pieces as f32);
                let after = edge(t1);
                let last = std::mem::replace(&mut before, after);
                let (Some(a), Some(b)) = (last, after) else {
                    sides = None;
                    continue;
                };
                let t = (t0 + t1) * 0.5;
                let at = a.0.mix(b.0, 0.5);
                if at.distance(line.from) < line.inside.0 || at.distance(line.to) < line.inside.1 || (eye.misses(a.1, 9.0) && eye.misses(b.1, 9.0)) {
                    sides = None;
                    continue;
                }
                let far = at.distance(eye.position);
                let (t, far) = if is_even { (0.5, middle.distance(eye.position)) } else { (t, far) };
                let (mut color, mut alpha) = line.look(c, far, near);
                let fade = if line.kind.is_none() { 0.03 } else { 0.06 };
                alpha *= smoothstep(0.0, fade, t) * smoothstep(1.0, 1.0 - fade, t) * faint;
                let fog = haze(far, end * 0.98);
                alpha *= 1.0 - fog * if is_even { 0.35 } else { 0.85 };
                let boost = match (line.kind.is_some(), line.is_top) {
                    (true, _) => mix(0.84, 1.14, t),
                    (false, true) => mix(1.16, 0.92, t),
                    (false, false) => 1.0,
                };
                color = (color * boost).mix(c.fog, fog * if is_even { 0.40 } else { 0.90 });
                if alpha < FAINTEST {
                    sides = None;
                    continue;
                }

                let (dx, dy) = (b.1.x - a.1.x, b.1.y - a.1.y);
                let l = dx.hypot(dy);
                if l < 0.01 {
                    continue;
                }
                let across = spot(-dy / l, dx / l);
                let half = |t: f32, far: f32, depth: f32| {
                    let taper = match (line.kind.is_some(), line.is_top) {
                        (true, _) => mix(0.75, 1.25, t),
                        (false, true) => mix(1.30, 0.85, t),
                        (false, false) => 1.0,
                    };
                    let (least, most) = if line.kind.is_none() { (0.0024, 0.022) } else { (0.0010, 0.011) };
                    // The Mac's edge is soft: this wide it is as heavy.
                    (line.width * taper).max(far * least).min(far * most) * eye.scale / depth * 0.72
                };
                let pair = |p: Spot, h: f32| [spot(p.x + across.x * h, p.y + across.y * h), spot(p.x - across.x * h, p.y - across.y * h)];
                let first = sides.unwrap_or_else(|| pair(a.1, half(t0, far, a.2)));
                let second = pair(b.1, half(t1, far, b.2));
                sides = Some(second);

                // Only what nothing nearer hides.
                let is_free = |k: usize| {
                    let s = (k as f32 + 0.5) / steps as f32;
                    !veil.hides(spot(mix(a.1.x, b.1.x, s), mix(a.1.y, b.1.y, s)), mix(a.2, b.2, s))
                };
                let mut k = 0;
                while k < steps {
                    if !is_free(k) {
                        k += 1;
                        continue;
                    }
                    let start = k;
                    while k < steps && is_free(k) {
                        k += 1;
                    }
                    let cut = |s: usize| {
                        [0, 1].map(|i| {
                            let s = s as f32 / steps as f32;
                            spot(mix(first[i].x, second[i].x, s), mix(first[i].y, second[i].y, s))
                        })
                    };
                    self.push(color, alpha, cut(start), cut(k));
                }
            }
        }
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn push(&mut self, color: Vec3, alpha: f32, a: [Spot; 2], b: [Spot; 2]) {
        let step = |v: f32, by: f32| (v.clamp(0.0, 1.0) * by).round();
        // Close enough to be the same.
        let (r, g, b_, al) = (step(color.x, 40.0), step(color.y, 40.0), step(color.z, 40.0), step(alpha, 50.0).max(1.0));
        let ribbon = self.0.entry([r as u8, g as u8, b_ as u8, al as u8]).or_insert_with(|| Ribbon {
            color: vec3(r, g, b_) / 40.0,
            alpha: al / 50.0,
            triangles: Vec::new(),
        });
        ribbon.triangles.push([a[0], a[1], b[0]]);
        ribbon.triangles.push([a[1], b[1], b[0]]);
    }

    /// The faint ones first, in the same order in every frame.
    fn done(self) -> Vec<Ribbon> {
        let mut all: Vec<([u8; 4], Ribbon)> = self.0.into_iter().collect();
        all.sort_by_key(|([r, g, b, a], _)| (*a, *r, *g, *b));
        all.into_iter().map(|(_, r)| r).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::camera::Pose;
    use super::super::space::tests::{data, link, many, pearl};
    use super::super::space::Layout;
    use super::*;

    fn controller(links: Vec<super::super::space::Link>, n: usize) -> Controller {
        let mut graph = data((0..n).map(|i| pearl(i, ["a", "b"][i % 2])).collect());
        graph.links = links;
        Controller::new(Layout::build(&graph, &[]))
    }

    fn area(s: &Scene) -> f32 {
        let of = |t: &[Spot; 3]| ((t[1].x - t[0].x) * (t[2].y - t[0].y) - (t[2].x - t[0].x) * (t[1].y - t[0].y)).abs() / 2.0;
        s.ribbons.iter().flat_map(|r| &r.triangles).map(of).sum()
    }

    #[test]
    fn a_frame_has_everything_the_far_ones_first() {
        let c = Controller::new(Layout::build(&many(), &[]));
        let s = Scene::of(&c, true, 2.0);
        assert_eq!(s.bodies.len() + s.dust.len(), 1 + 19 + c.layout.pearls.len(), "the far view shows all");
        assert!(s.dust.len() > 1000 && s.dust.iter().all(|d| d.half * 2.0 < DOT && d.look.is_plain()));
        assert!(
            s.bodies.iter().any(|b| b.half * 2.0 < DOT && b.look.is_plain()),
            "in front of a bigger one it is a picture"
        );
        assert!(s.glow.is_some() && s.ring.is_none());
        let you = s.bodies.iter().position(|b| b.look.body.kind == Kind::You).unwrap();
        assert!(you > 0 && you < s.bodies.len() - 1);
        assert!(s.bodies.iter().all(|b| b.half * 4.0 >= LEAST));
        let looks: HashSet<Look> = s.bodies.iter().map(|b| b.look).collect();
        assert!(looks.len() < 700, "{} pictures", looks.len());
        assert!(!s.ribbons.is_empty() && s.ribbons.len() < 120, "{} colours", s.ribbons.len());
        assert_eq!(s, Scene::of(&c, true, 2.0));
    }

    #[test]
    fn looking_at_one_dims_the_rest_but_not_its_links() {
        let mut c = controller(vec![link(1, 5, LinkKind::Blocks)], 40);
        c.is_still = true;
        c.fly_to(Hit::Pearl(1), 0.0);
        let s = Scene::of(&c, true, 2.0);
        let count = |t: Tint| s.bodies.iter().filter(|b| b.look.tint == t).count();
        assert_eq!(count(Tint::Selected), 1);
        assert!(count(Tint::Dimmed) > 5);
        let ring = s.ring.unwrap();
        assert_eq!(s.bodies[ring.after].look.tint, Tint::Selected);
        assert!(ring.radius > s.bodies[ring.after].half);
        assert!(s.glow.is_none());
        assert!(s.ribbons.iter().any(|r| r.alpha > 0.85 && r.color.x > r.color.z * 2.0), "its line is coral");
    }

    #[test]
    fn a_line_stops_where_something_nearer_is() {
        let mut c = controller(vec![], 2);
        // You are between the camera and one of the projects.
        let p = c.layout.projects[0].center;
        c.pose = Pose::looking(-p.normalized() * 60.0 + vec3(0.0, 3.0, 0.0), Vec3::ZERO);
        let seen = area(&Scene::of(&c, true, 1.0));
        let open = {
            let (window, eye) = (c.window(), c.pose.eye(c.window()));
            let ribbons = lines(&c, &eye, &Focus::of(&c), &Veil::new(window, &[]), colors(true), 400.0);
            area(&Scene { ribbons, ..Scene::default() })
        };
        assert!(seen < open * 0.9 && seen > 0.0, "{seen} of {open}");
    }

    #[test]
    fn from_afar_only_what_waits_is_linked() {
        let kinds = [LinkKind::Blocks, LinkKind::PartOf, LinkKind::Follows, LinkKind::Duplicate];
        let areas = kinds.map(|k| {
            let c = controller((1..30).map(|i| link(i, i + 6, k.clone())).collect(), 40);
            area(&Scene::of(&c, false, 1.0))
        });
        let none = area(&Scene::of(&controller(vec![], 40), false, 1.0));
        assert!(areas[0] > none * 1.05, "{areas:?} {none}");
        // They pull pearls together, which hides the tethers a bit differently.
        assert!(areas[1..].iter().all(|a| (a - none).abs() < none * 0.1), "{areas:?} {none}");
    }

    #[test]
    fn nobody_sees_what_is_behind_or_beside() {
        let mut c = controller(vec![link(0, 1, LinkKind::Related)], 40);
        c.pose = Pose::looking(vec3(0.0, 0.0, 300.0), vec3(0.0, 0.0, 900.0));
        assert_eq!(Scene::of(&c, true, 2.0), Scene::default());
    }
}
