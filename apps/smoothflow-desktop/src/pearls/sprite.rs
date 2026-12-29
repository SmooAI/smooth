//! What one body looks like: a port of the Mac's Metal shader that runs once
//! per kind of body, not once per pixel and frame. Every body is lit from the
//! same side whatever the camera does, so a picture of it stays right and a
//! frame only has to put thousands of small pictures in their places.
//!
//! A [`Base`] is one body, lit, in high resolution. A [`Look`] is what of it a
//! frame needs: how big, how far in the haze, and whether it is dimmed.

use super::space::Shape;
use super::vec3::{mix, smoothstep, vec3, Vec3};

/// The colours of the space, light or dark (the Mac's `Look.Palette`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colors {
    pub is_dark: bool,
    pub sky_top: Vec3,
    pub horizon: Vec3,
    pub sky_bottom: Vec3,
    pub fog: Vec3,
    pub needs_you: Vec3,
    pub in_progress: Vec3,
    pub open: Vec3,
    pub finished: Vec3,
    pub project: Vec3,
    pub you: Vec3,
    pub glow: Vec3,
    pub coral: Vec3,
    pub link_project: Vec3,
    pub link_live: Vec3,
    pub link_finished: Vec3,
    pub link_selected: Vec3,
    pub link_asks: Vec3,
}

pub const DARK: Colors = Colors {
    is_dark: true,
    sky_top: vec3(0.068, 0.060, 0.055),
    horizon: vec3(0.122, 0.108, 0.096),
    sky_bottom: vec3(0.054, 0.048, 0.044),
    fog: vec3(0.102, 0.091, 0.082),
    needs_you: vec3(0.95, 0.68, 0.18),
    in_progress: vec3(0.26, 0.80, 0.58),
    open: vec3(0.68, 0.63, 0.58),
    finished: vec3(0.34, 0.30, 0.27),
    project: vec3(0.74, 0.66, 0.56),
    you: vec3(0.99, 0.96, 0.90),
    glow: vec3(0.96, 0.89, 0.76),
    coral: vec3(0.88, 0.37, 0.24),
    link_project: vec3(0.86, 0.78, 0.67),
    link_live: vec3(0.76, 0.70, 0.62),
    link_finished: vec3(0.42, 0.38, 0.34),
    link_selected: vec3(0.90, 0.40, 0.26),
    link_asks: vec3(0.92, 0.66, 0.20),
};

pub const LIGHT: Colors = Colors {
    is_dark: false,
    sky_top: vec3(0.976, 0.965, 0.941),
    horizon: vec3(0.945, 0.929, 0.896),
    sky_bottom: vec3(0.902, 0.878, 0.835),
    fog: vec3(0.945, 0.929, 0.896),
    needs_you: vec3(0.80, 0.49, 0.04),
    in_progress: vec3(0.11, 0.56, 0.38),
    open: vec3(0.48, 0.44, 0.40),
    finished: vec3(0.76, 0.72, 0.67),
    project: vec3(0.34, 0.29, 0.25),
    you: vec3(0.15, 0.13, 0.11),
    glow: vec3(0.24, 0.20, 0.16),
    coral: vec3(0.78, 0.27, 0.14),
    link_project: vec3(0.24, 0.20, 0.17),
    link_live: vec3(0.34, 0.30, 0.26),
    link_finished: vec3(0.68, 0.64, 0.58),
    link_selected: vec3(0.78, 0.27, 0.14),
    link_asks: vec3(0.76, 0.47, 0.04),
};

#[must_use]
pub const fn colors(is_dark: bool) -> &'static Colors {
    if is_dark {
        &DARK
    } else {
        &LIGHT
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Pearl(Shape),
    Project,
    You,
}

/// One of the few pictures there are of a body. No two pearls look stamped,
/// but nobody can tell that every eighth one is the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Body {
    pub kind: Kind,
    pub variant: u8,
    /// A band around it: priority 0.
    pub is_urgent: bool,
    pub is_dark: bool,
}

pub const VARIANTS: u8 = 8;

impl Body {
    /// Everything there is to see in one theme.
    #[must_use]
    pub fn all(is_dark: bool) -> Vec<Self> {
        let one = |kind, variant, is_urgent| Self {
            kind,
            variant,
            is_urgent,
            is_dark,
        };
        let mut all = vec![one(Kind::You, 0, false), one(Kind::Project, 0, false)];
        for variant in 0..VARIANTS {
            for shape in [Shape::NeedsYou, Shape::InProgress, Shape::Open, Shape::Finished] {
                all.push(one(Kind::Pearl(shape), variant, false));
            }
            all.extend([Shape::InProgress, Shape::Open].map(|s| one(Kind::Pearl(s), variant, true)));
        }
        all
    }

    /// How far the picture reaches, in radiuses of the body.
    #[must_use]
    pub const fn reach(&self) -> f32 {
        match self.kind {
            Kind::You => 1.56,
            Kind::Project | Kind::Pearl(Shape::NeedsYou) => 1.32,
            Kind::Pearl(_) => 1.12,
        }
    }

    /// Where its ring goes when it is the selected one.
    #[must_use]
    pub const fn ring(&self) -> f32 {
        match self.kind {
            Kind::You | Kind::Project | Kind::Pearl(Shape::NeedsYou) => 1.40,
            Kind::Pearl(_) => 1.26,
        }
    }

    const fn color(&self, c: &Colors) -> Vec3 {
        match self.kind {
            Kind::You => c.you,
            Kind::Project => c.project,
            Kind::Pearl(Shape::NeedsYou) => c.needs_you,
            Kind::Pearl(Shape::InProgress) => c.in_progress,
            Kind::Pearl(Shape::Open) => c.open,
            Kind::Pearl(Shape::Finished) => c.finished,
        }
    }

    /// What makes this one a little different, -1 to 1.
    fn chance(&self) -> Vec3 {
        const SPREAD: [Vec3; VARIANTS as usize] = [
            vec3(-0.71, 0.33, 0.12),
            vec3(0.52, -0.84, 0.67),
            vec3(0.08, 0.91, -0.58),
            vec3(-0.35, -0.42, -0.93),
            vec3(0.94, 0.15, 0.38),
            vec3(-0.90, -0.77, 0.81),
            vec3(0.31, 0.58, -0.24),
            vec3(0.70, -0.21, -0.75),
        ];
        match self.kind {
            Kind::Pearl(_) => SPREAD[usize::from(self.variant % VARIANTS)],
            _ => Vec3::ZERO,
        }
    }
}

fn turned(p: Vec3, ax: f32, ay: f32) -> Vec3 {
    let (sx, cx) = ax.sin_cos();
    let (sy, cy) = ay.sin_cos();
    let q = vec3(p.x, p.y * cx - p.z * sx, p.y * sx + p.z * cx);
    vec3(q.x * cy + q.z * sy, q.y, -q.x * sy + q.z * cy)
}

/// How far `p` is from a ring in the ground plane.
fn ring(p: Vec3, radius: f32, thick: f32) -> f32 {
    (p.x.hypot(p.z) - radius).hypot(p.y) - thick
}

/// How far `p` is from the body, more or less.
fn distance(p: Vec3, kind: Kind, chance: Vec3) -> f32 {
    let uneven = vec3(1.0 + chance.x * 0.06, 1.0 + chance.y * 0.055, 1.0 + chance.z * 0.05);
    let egg = |q: Vec3, s: Vec3| vec3(q.x / s.x, q.y / s.y, q.z / s.z).length();
    match kind {
        // An amber pearl in a tilted collar.
        Kind::Pearl(Shape::NeedsYou) => {
            let orb = (egg(turned(p, chance.x * 0.35, chance.y * 0.5), uneven) - 0.82) * 0.92;
            orb.min(ring(turned(p, 0.58 + chance.z * 0.15, 0.38), 1.12, 0.085))
        }
        // Full and round.
        Kind::Pearl(Shape::InProgress) => (egg(turned(p, chance.x * 0.6, chance.y * 0.8), uneven) - 0.96) * 0.94,
        // Quiet, parted by a seam.
        Kind::Pearl(Shape::Open) => {
            let q = open_turn(p, chance);
            let orb = (egg(q, uneven.times(vec3(0.95, 1.03, 0.95))) - 0.90) * 0.92;
            let seam = ring(q, 0.92, 0.125);
            let h = (0.5 - 0.5 * (orb + seam) / 0.065).clamp(0.0, 1.0);
            mix(orb, -seam, h) + 0.065 * h * (1.0 - h)
        }
        // A flat river stone.
        Kind::Pearl(Shape::Finished) => {
            let q = turned(p, 0.36 + chance.x * 0.25, chance.y * 0.6);
            (egg(q, uneven.times(vec3(0.96, 0.68, 0.96))) - 0.88) * 0.68
        }
        // A ringed planet.
        Kind::Project => (p.length() - 0.72).min(ring(turned(p, 0.42, 0.30), 1.12, 0.105)),
        // A compass: a core in three rings.
        Kind::You => (p.length() - 0.66)
            .min(ring(turned(p, 1.18, 0.12), 1.42, 0.048))
            .min(ring(turned(p, 0.50, 0.34), 1.12, 0.082))
            .min(ring(turned(p, -0.84, 0.62), 1.12, 0.082)),
    }
}

fn open_turn(p: Vec3, chance: Vec3) -> Vec3 {
    turned(p, 0.42 + chance.x * 0.28, chance.y * 0.7)
}

/// Where a look straight at the body from (`x`, `y`) meets it.
fn meet(x: f32, y: f32, kind: Kind, chance: Vec3) -> Option<Vec3> {
    let start = match kind {
        Kind::You | Kind::Project | Kind::Pearl(Shape::NeedsYou) => 1.85,
        Kind::Pearl(_) => 1.45,
    };
    let mut p = vec3(x, y, start);
    for _ in 0..48 {
        let d = distance(p, kind, chance);
        if d < 0.006 {
            return Some(p);
        }
        p.z -= d;
        if p.z < -start * 1.15 {
            return None;
        }
    }
    None
}

fn normal(p: Vec3, kind: Kind, chance: Vec3) -> Vec3 {
    const E: f32 = 0.012;
    [vec3(1.0, -1.0, -1.0), vec3(-1.0, -1.0, 1.0), vec3(-1.0, 1.0, -1.0), vec3(1.0, 1.0, 1.0)]
        .into_iter()
        .fold(Vec3::ZERO, |n, k| n + k * distance(p + k * E, kind, chance))
        .normalized()
}

/// How a kind of body takes the light.
struct Matter {
    ambient: f32,
    diffuse: f32,
    sheen: f32,
    glint: f32,
    rim: f32,
    /// The bigger, the smaller the glint.
    polish: f32,
}

const fn matter(kind: Kind, is_dark: bool) -> Matter {
    let (ambient, diffuse, sheen, glint, rim, polish) = match (kind, is_dark) {
        (Kind::You, true) => (0.40, 0.56, 0.24, 0.42, 0.34, 84.0),
        (Kind::Project, true) => (0.32, 0.66, 0.26, 0.44, 0.26, 62.0),
        (Kind::Pearl(Shape::NeedsYou), true) => (0.32, 0.66, 0.26, 0.44, 0.34, 62.0),
        (Kind::Pearl(Shape::InProgress), true) => (0.32, 0.66, 0.28, 0.46, 0.28, 84.0),
        (Kind::Pearl(Shape::Open), true) => (0.27, 0.58, 0.16, 0.20, 0.14, 38.0),
        (Kind::Pearl(Shape::Finished), true) => (0.25, 0.52, 0.09, 0.08, 0.06, 38.0),
        (Kind::You, false) => (0.42, 0.56, 0.34, 0.68, 0.26, 84.0),
        (Kind::Project | Kind::Pearl(Shape::NeedsYou), false) => (0.46, 0.56, 0.28, 0.52, 0.26, 62.0),
        (Kind::Pearl(Shape::InProgress), false) => (0.46, 0.56, 0.34, 0.68, 0.26, 84.0),
        (Kind::Pearl(Shape::Open), false) => (0.52, 0.48, 0.18, 0.24, 0.22, 38.0),
        (Kind::Pearl(Shape::Finished), false) => (0.58, 0.56, 0.10, 0.12, 0.16, 38.0),
    };
    Matter {
        ambient,
        diffuse,
        sheen,
        glint,
        rim,
        polish,
    }
}

/// The colour of `body` at (`x`, `y`), or none beside it.
fn shade(x: f32, y: f32, body: &Body, is_close: bool) -> Option<Vec3> {
    let c = colors(body.is_dark);
    let chance = body.chance();
    let p = meet(x, y, body.kind, chance)?;
    let mut n = normal(p, body.kind, chance);
    let is_pearl = matches!(body.kind, Kind::Pearl(_));
    if is_close && is_pearl {
        // Nacre isn't perfectly smooth from nearby.
        let g = p * 4.4 + chance * 7.5;
        let rough = vec3(g.x.cos() * (g.y * 1.15).sin(), g.y.sin() * (g.z * 1.15).cos(), g.z.cos() * (g.x * 1.15).sin());
        n = (n + rough * 0.040).normalized();
    }
    let mut base = body.color(c);
    if is_pearl {
        let by = if body.kind == Kind::Pearl(Shape::Finished) { 0.55 } else { 1.0 };
        base += vec3(chance.x * 0.048, chance.y * 0.026, chance.x * -0.036) * by;
        base = base.max(vec3(0.04, 0.04, 0.04)).min(vec3(0.98, 0.98, 0.98));
    }
    let seam = if body.kind == Kind::Pearl(Shape::Open) {
        1.0 - (1.0 - smoothstep(0.05, 0.19, open_turn(p, chance).y.abs())) * if body.is_dark { 0.36 } else { 0.42 }
    } else {
        1.0
    };

    let key = vec3(-0.42, 0.72, 0.55).normalized();
    let m = matter(body.kind, body.is_dark);
    let wrapped = ((n.dot(key) + 0.46) / 1.46).clamp(0.0, 1.0);
    let fill = n.dot(vec3(0.58, -0.32, 0.44).normalized()).max(0.0);
    let halfway = n.dot((key + vec3(0.0, 0.0, 1.0)).normalized()).max(0.0);
    let edge = (1.0 - n.z.max(0.0)).powf(2.3);
    let sheen = halfway.powf(if body.kind == Kind::Pearl(Shape::Finished) { 9.0 } else { 14.0 }) * m.sheen;
    let glint = halfway.powf(m.polish) * m.glint;
    let nacre = vec3(1.0, 0.97, 0.92).mix(vec3(0.96, 0.98, 1.0), chance.z * 0.5 + 0.5);
    let band = if body.is_urgent {
        1.0 - smoothstep(0.03, 0.095, turned(p, 0.32, 0.25).y.abs())
    } else {
        0.0
    };

    let fill = fill * if body.is_dark { 0.18 } else { 0.16 };
    let mut color = base * ((m.ambient + wrapped * m.diffuse + fill) * seam);
    if body.is_dark {
        color += base.mix(nacre, 0.52) * sheen + nacre * glint + base.mix(nacre, 0.35) * (edge * m.rim);
        color += base
            * match body.kind {
                Kind::Pearl(Shape::NeedsYou | Shape::InProgress) => 0.07,
                Kind::You => 0.05,
                _ => 0.0,
            };
        color = color.mix(nacre * 0.92, band * 0.38);
    } else {
        color += base.mix(nacre, 0.65) * sheen + vec3(1.0, 0.99, 0.97) * glint;
        color = color * (1.0 - edge * m.rim);
        color = color.mix(vec3(0.96, 0.94, 0.90), band * 0.34);
    }
    Some(color)
}

/// Colour times how much of the pixel it covers, and that.
type Pixel = [f32; 4];

/// One body in high resolution, and smaller and smaller.
#[derive(Debug, Clone)]
pub struct Base {
    body: Body,
    /// The biggest first, each half as wide as the one before.
    levels: Vec<(usize, Vec<Pixel>)>,
}

/// How wide a [`Base`] is that every body has from the start.
pub const SMALL: usize = 128;
/// And one for those that somebody flies up to.
pub const LARGE: usize = 512;

impl Base {
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn render(body: Body, wide: usize) -> Self {
        let reach = body.reach();
        let at = |i: f32| (i / wide as f32 * 2.0 - 1.0) * reach;
        let sample = |x: f32, y: f32| shade(at(x), -at(y), &body, wide >= LARGE).map_or([0.0; 4], |c| [c.x, c.y, c.z, 1.0]);
        let mut pixels = vec![[0.0; 4]; wide * wide];
        for y in 0..wide {
            for x in 0..wide {
                pixels[y * wide + x] = sample(x as f32 + 0.5, y as f32 + 0.5);
            }
        }
        // Only where something ends or changes fast is one look per pixel too few.
        let rough: Vec<usize> = (0..wide * wide)
            .filter(|i| {
                let (x, y) = (i % wide, i / wide);
                let near = [
                    (x > 0).then(|| i - 1),
                    (x + 1 < wide).then(|| i + 1),
                    (y > 0).then(|| i - wide),
                    (y + 1 < wide).then(|| i + wide),
                ];
                near.into_iter()
                    .flatten()
                    .any(|n| pixels[*i].iter().zip(&pixels[n]).any(|(a, b)| (a - b).abs() > 0.08))
            })
            .collect();
        for i in rough {
            let (x, y) = ((i % wide) as f32, (i / wide) as f32);
            let mut sum = [0.0; 4];
            for sy in 0..4_u8 {
                for sx in 0..4_u8 {
                    let one = sample(x + (f32::from(sx) + 0.5) / 4.0, y + (f32::from(sy) + 0.5) / 4.0);
                    sum = [sum[0] + one[0], sum[1] + one[1], sum[2] + one[2], sum[3] + one[3]];
                }
            }
            pixels[i] = sum.map(|v| v / 16.0);
        }
        let mut levels = vec![(wide, pixels)];
        while let Some((w, last)) = levels.last().filter(|(w, _)| *w > 4) {
            let half = w / 2;
            let next = scaled(last, *w, half);
            levels.push((half, next));
        }
        Self { body, levels }
    }

    #[must_use]
    pub const fn body(&self) -> Body {
        self.body
    }

    /// The picture a frame draws.
    #[must_use]
    pub fn picture(&self, look: &Look) -> Picture {
        let wide = usize::from(look.wide);
        let (from, pixels) = self.levels.iter().rev().find(|(w, _)| *w >= wide).unwrap_or(&self.levels[0]);
        let scaled = scaled(pixels, *from, wide);
        let c = colors(self.body.is_dark);
        let mut color = Mix::default();
        match look.tint {
            Tint::Plain => {}
            Tint::Selected => color.add(c.coral, 0.16),
            Tint::Found => color.add(vec3(1.0, 0.98, 0.93), if c.is_dark { 0.15 } else { 0.09 }),
            Tint::Dimmed => color.add(c.fog, if c.is_dark { 0.72 } else { 0.68 }),
        }
        color.add(c.fog, look.haze());
        Picture::of(wide, scaled.iter().map(|p| color.over(*p)))
    }
}

/// Colours over a colour, worked out once for all pixels.
struct Mix {
    keep: f32,
    add: Vec3,
}

impl Default for Mix {
    fn default() -> Self {
        Self { keep: 1.0, add: Vec3::ZERO }
    }
}

impl Mix {
    fn add(&mut self, color: Vec3, part: f32) {
        self.keep *= 1.0 - part;
        self.add = self.add.mix(color, part);
    }

    fn over(&self, p: Pixel) -> Pixel {
        let a = p[3];
        [
            p[0] * self.keep + self.add.x * a,
            p[1] * self.keep + self.add.y * a,
            p[2] * self.keep + self.add.z * a,
            a,
        ]
    }
}

/// Every new pixel is the mean of the old ones it covers.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn scaled(pixels: &[Pixel], from: usize, to: usize) -> Vec<Pixel> {
    if from == to {
        return pixels.to_vec();
    }
    let step = from as f32 / to as f32;
    // Which old ones, and how much of each.
    let covers: Vec<Vec<(usize, f32)>> = (0..to)
        .map(|i| {
            let (a, b) = (i as f32 * step, (i + 1) as f32 * step);
            (a as usize..(b.ceil() as usize).min(from))
                .map(|o| (o, ((o + 1) as f32).min(b) - (o as f32).max(a)))
                .filter(|(_, part)| *part > 1e-4)
                .collect()
        })
        .collect();
    let all = step * step;
    let mut out = Vec::with_capacity(to * to);
    for rows in &covers {
        for columns in &covers {
            let mut sum = [0.0_f32; 4];
            for (y, h) in rows {
                for (x, w) in columns {
                    let (p, part) = (&pixels[y * from + x], h * w / all);
                    for (s, v) in sum.iter_mut().zip(p) {
                        *s += v * part;
                    }
                }
            }
            out.push(sum);
        }
    }
    out
}

/// How something stands out from the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tint {
    Plain,
    Selected,
    Found,
    /// Others are looked at.
    Dimmed,
}

/// One picture of a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Look {
    pub body: Body,
    pub tint: Tint,
    pub haze: u8,
    /// In pixels of the screen.
    pub wide: u16,
}

/// The haze takes at most this much of a colour.
const HAZIEST: f32 = 0.88;
const HAZES: f32 = 10.0;
/// Pictures are this wide, and drawn a bit smaller if need be.
const WIDTHS: [u16; 15] = [4, 6, 8, 11, 16, 23, 32, 45, 64, 90, 128, 181, 256, 362, 512];

/// The part of a colour that the haze takes at this distance.
#[must_use]
pub fn haze(distance: f32, end: f32) -> f32 {
    (1.0 - (-(distance / end).powf(1.85)).exp()).clamp(0.0, HAZIEST)
}

impl Look {
    #[must_use]
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn new(body: Body, tint: Tint, haze: f32, wide: f32) -> Self {
        let clear = body.kind == Kind::You || matches!(tint, Tint::Selected | Tint::Found);
        let haze = haze * if clear { 0.25 } else { 1.0 };
        Self {
            body: Body {
                // At this size nobody sees which one it is.
                variant: if wide < 7.0 { body.variant % 2 } else { body.variant },
                ..body
            },
            tint,
            haze: (haze * HAZES).round() as u8,
            wide: WIDTHS.into_iter().find(|w| f32::from(*w) >= wide * 0.98).unwrap_or(WIDTHS[WIDTHS.len() - 1]),
        }
    }

    fn haze(&self) -> f32 {
        f32::from(self.haze) / HAZES
    }

    /// Whether a dot of its colour says as much at a few pixels. What goes on
    /// or waits for somebody keeps its shine.
    #[must_use]
    pub const fn is_plain(&self) -> bool {
        matches!(self.body.kind, Kind::Pearl(Shape::Open | Shape::Finished)) && matches!(self.tint, Tint::Plain | Tint::Dimmed)
    }

    /// Whether the small [`Base`] is too coarse for it.
    #[must_use]
    pub fn needs_large(&self) -> bool {
        usize::from(self.wide) > SMALL
    }

    /// The same, as big as the small [`Base`] gives.
    #[must_use]
    pub fn from_small(self) -> Self {
        #[allow(clippy::cast_possible_truncation)]
        let most = SMALL as u16;
        Self {
            wide: self.wide.min(most),
            ..self
        }
    }
}

/// A square of pixels: blue, green, red, and how much of what is behind they hide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub wide: usize,
    pub high: usize,
    pub bgra: Vec<u8>,
}

impl Picture {
    /// What it looks like from afar.
    #[must_use]
    pub fn tone(&self) -> Vec3 {
        let (mut sum, mut all) = (Vec3::ZERO, 0.0);
        for p in self.bgra.as_chunks::<4>().0 {
            let [b, g, r, a] = [0, 1, 2, 3].map(|i| f32::from(p[i]) / 255.0);
            sum += vec3(r, g, b) * a;
            all += a;
        }
        sum / f32::max(all, 0.001)
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

impl Picture {
    /// The colours come multiplied by how much they cover, and leave without.
    fn of(wide: usize, pixels: impl Iterator<Item = Pixel>) -> Self {
        let all: Vec<Pixel> = pixels.collect();
        let mut bgra = vec![0; all.len() * 4];
        for (i, p) in all.iter().enumerate() {
            let from = if p[3] > 0.0 {
                *p
            } else {
                // Drawn smaller, an edge takes some colour from next to it.
                let (x, y) = (i % wide, i / wide);
                let mut sum = [0.0; 4];
                for ny in y.saturating_sub(1)..(y + 2).min(all.len() / wide) {
                    for nx in x.saturating_sub(1)..(x + 2).min(wide) {
                        for (s, v) in sum.iter_mut().zip(&all[ny * wide + nx]) {
                            *s += v;
                        }
                    }
                }
                sum
            };
            let by = if from[3] > 0.0 { 1.0 / from[3] } else { 0.0 };
            bgra[i * 4..i * 4 + 4].copy_from_slice(&[byte(from[2] * by), byte(from[1] * by), byte(from[0] * by), byte(p[3])]);
        }
        Self {
            wide,
            high: all.len() / wide,
            bgra,
        }
    }

    /// How far [`Picture::glow`] reaches, in your radiuses.
    pub const GLOW: f32 = 3.55;

    /// The light around you and the rings of a compass, behind everything.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn glow(is_dark: bool, wide: usize) -> Self {
        let c = colors(is_dark);
        let (light, fall, inner, outer) = if is_dark { (0.42, 1.18, 0.34, 0.18) } else { (0.14, 1.35, 0.36, 0.20) };
        let at = |i: usize| ((i as f32 + 0.5) / wide as f32 * 2.0 - 1.0) * Self::GLOW;
        let pixel = Self::GLOW * 2.0 / wide as f32;
        let circle = |far: f32, r: f32, soft: f32| 1.0 - smoothstep(0.013, soft.max(0.013 + pixel), (far - r).abs());
        Self::of(
            wide,
            (0..wide * wide).map(|i| {
                let far = at(i % wide).hypot(at(i / wide));
                let a = ((-far * fall).exp() * light + circle(far, 1.92, 0.047) * inner + circle(far, 2.68, 0.041) * outer) * smoothstep(3.52, 2.75, far);
                [c.glow.x * a, c.glow.y * a, c.glow.z * a, a]
            }),
        )
    }

    /// What is behind everything: lighter where the horizon would be.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn sky(is_dark: bool) -> Self {
        const WIDE: usize = 160;
        const HIGH: usize = 128;
        let c = colors(is_dark);
        Self::of(
            WIDE,
            (0..WIDE * HIGH).map(|i| {
                let (x, y) = (((i % WIDE) as f32 + 0.5) / WIDE as f32, 1.0 - ((i / WIDE) as f32 + 0.5) / HIGH as f32);
                let color = if y > 0.44 {
                    c.horizon.mix(c.sky_top, smoothstep(0.44, 1.0, y))
                } else {
                    c.horizon.mix(c.sky_bottom, smoothstep(0.44, 0.0, y))
                };
                let far = (x - 0.5) * (x - 0.5) + (y - 0.48) * (y - 0.48);
                let color = color * (1.0 - far * if is_dark { 0.24 } else { 0.08 });
                [color.x, color.y, color.z, 1.0]
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pearl(shape: Shape) -> Body {
        Body {
            kind: Kind::Pearl(shape),
            variant: 1,
            is_urgent: false,
            is_dark: true,
        }
    }

    fn covered(p: &Picture) -> f32 {
        #[allow(clippy::cast_precision_loss)]
        let n = (p.wide * p.high) as f32;
        p.bgra.chunks(4).map(|p| f32::from(p[3]) / 255.0).sum::<f32>() / n
    }

    #[test]
    fn from_afar_a_picture_is_one_colour() {
        let two = Picture {
            wide: 2,
            high: 1,
            bgra: vec![0, 0, 255, 255, 255, 0, 0, 0],
        };
        assert_eq!(two.tone(), vec3(1.0, 0.0, 0.0), "what isn't there has no colour");
        let look = |shape, tint| {
            Look::new(
                Body {
                    kind: Kind::Pearl(shape),
                    variant: 0,
                    is_urgent: false,
                    is_dark: true,
                },
                tint,
                0.0,
                8.0,
            )
        };
        assert!(look(Shape::Finished, Tint::Plain).is_plain() && look(Shape::Open, Tint::Dimmed).is_plain());
        assert!(!look(Shape::NeedsYou, Tint::Plain).is_plain() && !look(Shape::InProgress, Tint::Plain).is_plain());
        assert!(!look(Shape::Finished, Tint::Found).is_plain());
    }

    #[test]
    fn every_body_is_inside_its_picture_and_none_is_empty() {
        for is_dark in [false, true] {
            for body in Body::all(is_dark) {
                let p = Base::render(body, 32).picture(&Look::new(body, Tint::Plain, 0.0, 32.0));
                assert!((0.2..0.9).contains(&covered(&p)), "{body:?} covers {}", covered(&p));
                let border = (0..32).flat_map(|i| [i, i * 32, i * 32 + 31, 31 * 32 + i]);
                assert!(border.into_iter().all(|i| p.bgra[i * 4 + 3] < 40), "{body:?} is cut off");
            }
        }
    }

    #[test]
    fn states_differ_in_form_not_only_in_colour() {
        let shapes = [Shape::NeedsYou, Shape::InProgress, Shape::Open, Shape::Finished];
        let grey: Vec<Vec<f32>> = shapes
            .iter()
            .map(|s| {
                let body = pearl(*s);
                let p = Base::render(body, 32).picture(&Look::new(body, Tint::Plain, 0.0, 32.0));
                // Brightness against its own mean, on a common scale.
                let bright: Vec<f32> = p.bgra.chunks(4).map(|p| f32::from(p[1]) * f32::from(p[3])).collect();
                let most = bright.iter().copied().fold(1.0, f32::max);
                bright.into_iter().map(|v| v / most).collect()
            })
            .collect();
        for a in 0..4 {
            for b in a + 1..4 {
                let differ = grey[a].iter().zip(&grey[b]).filter(|(a, b)| (*a - *b).abs() > 0.15).count();
                assert!(differ > 80, "{:?} and {:?}: {differ}", shapes[a], shapes[b]);
            }
        }
    }

    #[test]
    fn a_smaller_one_covers_as_much() {
        let body = pearl(Shape::InProgress);
        let base = Base::render(body, SMALL);
        let full = covered(&base.picture(&Look::new(body, Tint::Plain, 0.0, 128.0)));
        for wide in [4.0, 11.0, 23.0, 90.0] {
            let p = base.picture(&Look::new(body, Tint::Plain, 0.0, wide));
            assert_eq!(p.bgra.len(), p.wide * p.wide * 4);
            assert!((covered(&p) - full).abs() < 0.01, "{wide}: {} not {full}", covered(&p));
        }
    }

    #[test]
    fn haze_and_dimming_take_the_colour_away() {
        let body = pearl(Shape::InProgress);
        let base = Base::render(body, 32);
        let middle = |tint, haze| {
            let p = base.picture(&Look::new(body, tint, haze, 32.0));
            let i = (16 * 32 + 16) * 4;
            vec3(f32::from(p.bgra[i + 2]), f32::from(p.bgra[i + 1]), f32::from(p.bgra[i])) / 255.0
        };
        let near = middle(Tint::Plain, 0.0);
        assert!(near.y > near.x + 0.2, "jade: {near:?}");
        assert!(middle(Tint::Plain, HAZIEST).distance(DARK.fog) < near.distance(DARK.fog) * 0.2);
        assert!(middle(Tint::Dimmed, 0.0).distance(DARK.fog) < near.distance(DARK.fog) * 0.35);
        assert!(middle(Tint::Selected, 0.0).x > near.x);
        assert!(middle(Tint::Found, HAZIEST).distance(DARK.fog) > middle(Tint::Plain, HAZIEST).distance(DARK.fog) * 3.0);
        assert_eq!(haze(0.0, 400.0), 0.0);
        assert!(haze(200.0, 400.0) < haze(400.0, 400.0) && haze(9000.0, 400.0) <= HAZIEST);
    }

    #[test]
    fn a_look_is_never_smaller_than_it_is_drawn() {
        for wide in 1..500_u16 {
            let look = Look::new(pearl(Shape::Open), Tint::Plain, 0.3, f32::from(wide));
            assert!(f32::from(look.wide) >= f32::from(wide) * 0.98, "{wide}");
            assert_eq!(look.needs_large(), look.wide > 128);
            assert!(look.from_small().wide <= 128);
        }
        assert_eq!(Look::new(pearl(Shape::Open), Tint::Plain, 0.3, 4000.0).wide, 512);
    }

    #[test]
    fn the_sky_hides_all_and_the_glow_ends_softly() {
        for is_dark in [false, true] {
            let sky = Picture::sky(is_dark);
            assert!(sky.bgra.chunks(4).all(|p| p[3] == 255 && (p[2] > 128) != is_dark));
            let glow = Picture::glow(is_dark, 64);
            assert_eq!((glow.wide, glow.high), (64, 64));
            assert_eq!(glow.bgra[3], 0);
            assert!(glow.bgra[(32 * 64 + 32) * 4 + 3] > 20);
        }
    }
}
