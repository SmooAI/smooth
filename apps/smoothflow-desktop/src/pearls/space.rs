//! Where every pearl is (the Mac's `Space.swift`). You are in the middle,
//! projects are around you, and each one is a ball of its own pearls: what is
//! finished inside, what is being worked on outside. The same pearls are
//! always in the same places.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;

use super::camera::{Pose, FIELD};
use super::vec3::{vec3, Vec3};

/// Turning by this keeps things apart however many there are.
const GOLDEN: f32 = 2.399_963_2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Open,
    InProgress,
    Closed,
}

/// What a pearl looks like. State is its form, not only its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shape {
    NeedsYou,
    InProgress,
    Open,
    Finished,
}

impl Shape {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::NeedsYou => "Needs you",
            Self::InProgress => "In progress",
            Self::Open => "Open",
            Self::Finished => "Finished",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LinkKind {
    Blocks,
    PartOf,
    Related,
    Follows,
    Duplicate,
    Other(String),
}

impl LinkKind {
    fn of(raw: &str) -> Self {
        match raw {
            "blocks" => Self::Blocks,
            "part-of" | "part_of" | "partOf" => Self::PartOf,
            "related" => Self::Related,
            "follows" => Self::Follows,
            "duplicate" => Self::Duplicate,
            other => Self::Other(other.into()),
        }
    }

    /// What a person can act on comes first.
    const fn order(&self) -> usize {
        match self {
            Self::Blocks => 0,
            Self::PartOf => 1,
            Self::Follows => 2,
            Self::Related => 3,
            Self::Duplicate => 4,
            Self::Other(_) => 5,
        }
    }

    fn named(raw: &str) -> String {
        let words = raw.replace('-', " ");
        let mut c = words.chars();
        c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
    }

    fn outgoing(&self) -> String {
        match self {
            Self::Blocks => "Waits for".into(),
            Self::PartOf => "Part of".into(),
            Self::Related => "Related to".into(),
            Self::Follows => "Follows".into(),
            Self::Duplicate => "Duplicate of".into(),
            Self::Other(s) => Self::named(s),
        }
    }

    fn incoming(&self) -> String {
        match self {
            Self::Blocks => "Waiting on this".into(),
            Self::PartOf => "Contains".into(),
            Self::Related => "Related to".into(),
            Self::Follows => "Followed by".into(),
            Self::Duplicate => "Has duplicate".into(),
            Self::Other(s) => Self::named(s),
        }
    }
}

impl<'de> Deserialize<'de> for LinkKind {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(|s| Self::of(&s))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub name: String,
    #[serde(default)]
    pub part_of: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Pearl {
    pub id: String,
    pub project: String,
    pub title: String,
    pub status: Status,
    pub priority: i32,
    pub kind: String,
    pub created: String,
    pub updated: String,
}

impl Pearl {
    #[must_use]
    pub fn is_live(&self) -> bool {
        self.status != Status::Closed
    }

    /// The day something last happened to it.
    #[must_use]
    pub fn day(&self) -> &str {
        if self.updated.is_empty() {
            &self.created
        } else {
            &self.updated
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Link {
    pub from: String,
    pub to: String,
    pub kind: LinkKind,
}

/// What the daemon says (`/api/board/graph`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Graph {
    #[serde(default)]
    pub projects: Vec<Folder>,
    pub pearls: Vec<Pearl>,
    #[serde(default)]
    pub links: Vec<Link>,
}

impl Graph {
    /// Where each project's folder is.
    #[must_use]
    pub fn root(&self, project: &str) -> Option<&str> {
        self.projects.iter().find(|p| p.name == project)?.path.as_deref()
    }
}

#[derive(Debug, Clone)]
pub struct Placed {
    pub index: usize,
    pub pearl: Pearl,
    pub project: usize,
    pub position: Vec3,
    pub radius: f32,
    /// How many links it has.
    pub degree: usize,
    pub needs_you: bool,
    pub shape: Shape,
    pub seed: u32,
}

impl Placed {
    /// Stands out without being amber.
    #[must_use]
    pub fn is_urgent(&self) -> bool {
        self.pearl.is_live() && self.pearl.priority == 0 && !self.needs_you
    }
}

#[derive(Debug, Clone)]
pub struct PlacedLink {
    pub from: usize,
    pub to: usize,
    pub kind: LinkKind,
    pub is_live: bool,
    pub needs_you: bool,
    /// Between two projects.
    pub crosses: bool,
}

/// A project, as the ball its pearls make.
#[derive(Debug, Clone)]
pub struct Ball {
    pub index: usize,
    pub name: String,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    /// 1 is around you, more hangs on another project.
    pub depth: usize,
    pub center: Vec3,
    pub radius: f32,
    pub core_radius: f32,
    pub members: Vec<usize>,
    pub open: usize,
    pub in_progress: usize,
    pub finished: usize,
    pub needs_you: usize,
}

impl Ball {
    #[must_use]
    pub const fn live(&self) -> usize {
        self.open + self.in_progress
    }

    #[must_use]
    pub fn total(&self) -> usize {
        self.members.len()
    }
}

/// Other pearls that a pearl has the same thing to do with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relations {
    pub title: String,
    pub pearls: Vec<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub you_radius: f32,
    pub pearls: Vec<Placed>,
    pub links: Vec<PlacedLink>,
    /// The biggest first.
    pub projects: Vec<Ball>,
    pub by_id: HashMap<String, usize>,
    outgoing: Vec<Vec<usize>>,
    incoming: Vec<Vec<usize>>,
    pub needs_you: usize,
    pub radius: f32,
    folded: Vec<Folded>,
}

/// What a search looks through.
#[derive(Debug, Clone)]
struct Folded {
    title: String,
    project: String,
    id: String,
}

const YOU: f32 = 8.8;

impl Layout {
    /// `needs_you`: the pearls whose agent waits for a person.
    #[must_use]
    pub fn build(graph: &Graph, needs_you: &[&str]) -> Self {
        if graph.pearls.is_empty() {
            return Self {
                you_radius: YOU,
                radius: 40.0,
                ..Self::default()
            };
        }
        let mut pearls: Vec<&Pearl> = graph.pearls.iter().collect();
        pearls.sort_by(|a, b| a.id.cmp(&b.id));
        pearls.dedup_by(|a, b| a.id == b.id);
        let asking: HashSet<&str> = needs_you.iter().copied().collect();
        let by_id: HashMap<String, usize> = pearls.iter().enumerate().map(|(i, p)| (p.id.clone(), i)).collect();
        let shapes: Vec<Shape> = pearls
            .iter()
            .map(|p| match p.status {
                _ if asking.contains(p.id.as_str()) => Shape::NeedsYou,
                Status::InProgress => Shape::InProgress,
                Status::Open => Shape::Open,
                Status::Closed => Shape::Finished,
            })
            .collect();

        let mut projects = place_projects(graph, &pearls);
        let index: HashMap<String, usize> = projects.iter().map(|p| (p.name.clone(), p.index)).collect();
        let project: Vec<usize> = pearls.iter().map(|p| index[&p.project]).collect();
        let (mut positions, shells) = place_pearls(&mut projects, &pearls, &shapes);

        let mut links = Vec::with_capacity(graph.links.len());
        let mut outgoing = vec![Vec::new(); pearls.len()];
        let mut incoming = vec![Vec::new(); pearls.len()];
        for l in &graph.links {
            let (Some(&from), Some(&to)) = (by_id.get(&l.from), by_id.get(&l.to)) else {
                continue;
            };
            if from == to {
                continue;
            }
            outgoing[from].push(links.len());
            incoming[to].push(links.len());
            links.push(PlacedLink {
                from,
                to,
                kind: l.kind.clone(),
                is_live: pearls[from].is_live() || pearls[to].is_live(),
                needs_you: shapes[from] == Shape::NeedsYou || shapes[to] == Shape::NeedsYou,
                crosses: project[from] != project[to],
            });
        }
        pull_together(&mut positions, &shells, &links, &project, &projects);

        let mut radius = projects.iter().fold(40.0_f32, |r, p| r.max(p.center.length() + p.radius));
        let placed: Vec<Placed> = pearls
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let hash = hash(&p.id);
                #[allow(clippy::cast_possible_truncation)]
                let seed = (hash ^ (hash >> 32)) as u32;
                let degree = outgoing[i].len() + incoming[i].len();
                let size = pearl_radius(p, shapes[i], degree, seed);
                radius = radius.max(positions[i].length() + size);
                Placed {
                    index: i,
                    pearl: (*p).clone(),
                    project: project[i],
                    position: positions[i],
                    radius: size,
                    degree,
                    needs_you: shapes[i] == Shape::NeedsYou,
                    shape: shapes[i],
                    seed,
                }
            })
            .collect();
        let folded = pearls
            .iter()
            .map(|p| Folded {
                title: p.title.to_lowercase(),
                project: p.project.to_lowercase(),
                id: p.id.to_lowercase(),
            })
            .collect();
        Self {
            you_radius: YOU,
            needs_you: shapes.iter().filter(|s| **s == Shape::NeedsYou).count(),
            pearls: placed,
            links,
            projects,
            by_id,
            outgoing,
            incoming,
            radius,
            folded,
        }
    }

    /// The pearls on the other end of its links.
    pub fn neighbours(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        let out = self.outgoing.get(index).into_iter().flatten().map(|l| self.links[*l].to);
        out.chain(self.incoming.get(index).into_iter().flatten().map(|l| self.links[*l].from))
    }

    /// The last ones something happened to in a project.
    #[must_use]
    pub fn newest(&self, project: usize, limit: usize) -> Vec<usize> {
        let Some(ball) = self.projects.get(project) else {
            return Vec::new();
        };
        let mut all = ball.members.clone();
        let key = |i: &usize| {
            let p = &self.pearls[*i].pearl;
            (p.day().to_string(), p.is_live(), p.status == Status::InProgress, p.id.clone())
        };
        all.sort_by_cached_key(|i| std::cmp::Reverse(key(i)));
        all.truncate(limit);
        all
    }

    /// What a pearl has to do with others, the most useful first.
    #[must_use]
    pub fn relations(&self, index: usize) -> Vec<Relations> {
        let mut found: Vec<(usize, Relations)> = Vec::new();
        let mut add = |order: usize, title: String, pearl: usize| match found.iter_mut().find(|(_, r)| r.title == title) {
            Some((_, r)) => {
                if !r.pearls.contains(&pearl) {
                    r.pearls.push(pearl);
                }
            }
            None => found.push((order, Relations { title, pearls: vec![pearl] })),
        };
        for l in self.outgoing.get(index).into_iter().flatten().map(|l| &self.links[*l]) {
            add(l.kind.order() * 2, l.kind.outgoing(), l.to);
        }
        for l in self.incoming.get(index).into_iter().flatten().map(|l| &self.links[*l]) {
            add(l.kind.order() * 2 + 1, l.kind.incoming(), l.from);
        }
        found.sort_by_key(|(order, _)| *order);
        found
            .into_iter()
            .map(|(_, mut r)| {
                r.pearls.sort_by_key(|i| (!self.pearls[*i].pearl.is_live(), &self.pearls[*i].pearl.title));
                r
            })
            .collect()
    }

    #[must_use]
    pub fn find_projects(&self, query: &str, limit: usize) -> Vec<usize> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(bool, usize)> = self
            .projects
            .iter()
            .filter_map(|p| {
                let name = p.name.to_lowercase();
                name.contains(&q).then(|| (!name.starts_with(&q), p.index))
            })
            .collect();
        hits.sort_unstable();
        hits.into_iter().take(limit).map(|(_, i)| i).collect()
    }

    /// Pearls with every word of `query` in their title, project or id.
    #[must_use]
    pub fn find(&self, query: &str, limit: usize) -> Vec<usize> {
        let q = query.to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(i32, usize)> = Vec::new();
        for (p, f) in self.pearls.iter().zip(&self.folded) {
            let score = words.iter().try_fold(0, |sum, w| {
                Some(
                    sum + if f.title.starts_with(w) {
                        36
                    } else if f.title.contains(w) {
                        22
                    } else if f.project.starts_with(w) {
                        14
                    } else if f.project.contains(w) {
                        8
                    } else if f.id.contains(w) {
                        18
                    } else {
                        return None;
                    },
                )
            });
            if let Some(score) = score {
                let state = match p.shape {
                    Shape::NeedsYou => 18,
                    Shape::InProgress => 12,
                    Shape::Open => 8,
                    Shape::Finished => 0,
                };
                hits.push((-(score + state + i32::try_from(p.degree.min(10)).unwrap_or(10)), p.index));
            }
        }
        hits.sort_unstable();
        hits.into_iter().take(limit).map(|(_, i)| i).collect()
    }

    /// Right beside you, where the first look starts.
    #[must_use]
    pub fn entrance_pose(&self, aspect: f32) -> Pose {
        let out = self.home_pose(aspect).position.normalized();
        Pose::looking(out * (self.you_radius * 4.6) + vec3(0.0, 4.0, 0.0), Vec3::ZERO)
    }

    /// Far enough back that you and every project fit in a window of this
    /// shape, with room at the edges for names and controls.
    #[must_use]
    pub fn home_pose(&self, aspect: f32) -> Pose {
        let back = vec3(0.12, 0.34, 0.96).normalized();
        let looking = Pose::looking(back, Vec3::ZERO);
        let balls = || {
            std::iter::once((Vec3::ZERO, self.you_radius * 2.0))
                .chain(self.projects.iter().map(|p| (p.center, p.radius)))
                .map(|(c, r)| (c, r, c.dot(back)))
        };
        // How far back one direction needs the camera, and where its middle is.
        let fit = |axis: Vec3, slope: f32| {
            let high = balls().fold(f32::MIN, |m, (c, r, b)| m.max(c.dot(axis) + r * (1.0 + slope) + b * slope));
            let low = balls().fold(f32::MAX, |m, (c, r, b)| m.min(c.dot(axis) - r * (1.0 + slope) - b * slope));
            ((high - low) / (2.0 * slope), (high + low) / 2.0)
        };
        let slope = (FIELD / 2.0).tan();
        let across = fit(looking.right(), slope * aspect.max(0.3) * 0.88);
        let upward = fit(looking.up(), slope * 0.78);
        // Outside every ball, or the nearest one hides the rest.
        let nearest = balls().fold(0.0_f32, |m, (_, r, b)| m.max(b + r + 40.0));
        let distance = 148.0_f32.max(across.0).max(upward.0).max(nearest).min(1100.0);
        Pose {
            position: looking.right() * across.1 + looking.up() * upward.1 + back * distance,
            ..looking
        }
    }

    /// In front of a project; `beside_card` keeps it clear of its card on the right.
    #[must_use]
    pub fn project_pose(&self, index: usize, beside_card: bool) -> Pose {
        let p = &self.projects[index];
        let parent = p.parent.map_or(Vec3::ZERO, |i| self.projects[i].center);
        let mut inward = parent - p.center;
        if inward.length_squared() < 1e-4 {
            inward = vec3(-1.0, 0.0, 0.0);
        }
        let inward = inward.normalized();
        let side = Vec3::UP.cross(inward).normalized();
        let out = (side * 0.88 - inward * 0.22 + vec3(0.0, 0.30, 0.0)).normalized();
        let far = (p.radius * 2.95).max(30.0);
        let shift = if beside_card {
            (-out).cross(Vec3::UP).normalized() * (far * 0.14)
        } else {
            Vec3::ZERO
        };
        Pose::looking(p.center + out * far + shift, p.center + shift)
    }

    /// Close to a pearl, from where the least is in the way.
    #[must_use]
    pub fn pearl_pose(&self, index: usize, beside_card: bool) -> Pose {
        let p = &self.pearls[index];
        let mut out = p.position - self.projects[p.project].center;
        if out.length_squared() < 1e-4 {
            out = vec3(0.3, 0.3, 1.0);
        }
        let out = out.normalized();
        let upright = if out.y.abs() > 0.9 { vec3(0.0, 0.0, 1.0) } else { Vec3::UP };
        let right = upright.cross(out).normalized();
        let up = out.cross(right).normalized();
        let far = (p.radius * 7.2).max(9.6);

        let mut best = (f32::MIN, Vec3::ZERO);
        for (across, over) in [(0.0, 0.18), (0.32, 0.22), (-0.32, 0.22), (0.58, 0.28), (-0.58, 0.28), (0.0, 0.50_f32)] {
            let eye = p.position + not_steep((out + right * across + up * over).normalized()) * far;
            let ray = (p.position - eye).normalized();
            let clear = self
                .pearls
                .iter()
                .filter(|o| o.index != index)
                .filter_map(|o| {
                    let to = o.position - eye;
                    let along = to.dot(ray);
                    (along > 0.3 && along < far - p.radius * 0.5).then(|| (to - ray * along).length() - o.radius)
                })
                .fold(4.0_f32, f32::min);
            let score = clear * 10.0 - f32::abs(across) * 1.2 - f32::abs(over - 0.18);
            if score > best.0 {
                best = (score, eye);
            }
        }
        let right = Pose::looking(best.1, p.position).right();
        let shift = if beside_card { 1.0 } else { 0.0 };
        Pose::looking(best.1 + right * (2.4 * shift), p.position + right * (2.1 * shift))
    }
}

/// Nearly the same direction, but not so straight up or down that a camera can't look back along it.
fn not_steep(way: Vec3) -> Vec3 {
    const MOST: f32 = 0.9;
    if way.y.abs() <= MOST {
        return way;
    }
    let mut level = vec3(way.x, 0.0, way.z).normalized();
    if level == Vec3::ZERO {
        level = vec3(0.0, 0.0, 1.0);
    }
    level * (1.0 - MOST * MOST).sqrt() + Vec3::UP * (MOST * way.y.signum())
}

/// What is being worked on leads; finished ones are small and calm.
fn pearl_radius(p: &Pearl, shape: Shape, degree: usize, seed: u32) -> f32 {
    #[allow(clippy::cast_precision_loss)]
    let (links, wobble) = ((degree as f32 * 0.024).min(0.32), 0.91 + (seed & 0xFF) as f32 / 255.0 * 0.18);
    let urgent = if p.is_live() && p.priority == 0 { 0.24 } else { 0.0 };
    #[allow(clippy::cast_precision_loss)]
    let lift = (2 - p.priority).max(0) as f32;
    let base = match shape {
        Shape::NeedsYou => 1.56 + links,
        Shape::InProgress => 1.20 + urgent + lift * 0.08 + links,
        Shape::Open => 0.62 + urgent * 0.85 + lift * 0.05 + links * 0.55,
        Shape::Finished => 0.46 + (links * 0.25).min(0.10),
    };
    base * wobble
}

#[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
fn place_projects(graph: &Graph, pearls: &[&Pearl]) -> Vec<Ball> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for p in pearls {
        *counts.entry(&p.project).or_default() += 1;
    }
    let mut part_of: HashMap<&str, Option<&str>> = graph.projects.iter().map(|p| (p.name.as_str(), p.part_of.as_deref())).collect();
    for name in counts.keys() {
        part_of.entry(name).or_insert(None);
    }
    let count = |name: &str| counts.get(name).copied().unwrap_or(0);
    let mut names: Vec<&str> = part_of.keys().copied().collect();
    names.sort_by(|a, b| count(b).cmp(&count(a)).then_with(|| a.cmp(b)));
    let index: HashMap<&str, usize> = names.iter().enumerate().map(|(i, n)| (*n, i)).collect();

    let mut parents: Vec<Option<usize>> = names
        .iter()
        .enumerate()
        .map(|(i, n)| part_of[n].and_then(|p| index.get(p).copied()).filter(|p| *p != i))
        .collect();
    // Nothing is a part of itself, however far around.
    for i in 0..parents.len() {
        let mut seen = HashSet::from([i]);
        let mut at = parents[i];
        while let Some(p) = at {
            if !seen.insert(p) {
                parents[i] = None;
                break;
            }
            at = parents[p];
        }
    }
    let mut balls: Vec<Ball> = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let n = count(name).max(1) as f32;
            Ball {
                index: i,
                name: (*name).to_string(),
                parent: parents[i],
                children: Vec::new(),
                depth: 1,
                center: Vec3::ZERO,
                radius: 4.6 + n.powf(0.36) * 1.92,
                core_radius: 1.65 + n.powf(0.22) * 0.48,
                members: Vec::new(),
                open: 0,
                in_progress: 0,
                finished: 0,
                needs_you: 0,
            }
        })
        .collect();

    // How much is in a project and all that hangs on it.
    let mut weight: Vec<usize> = vec![0; balls.len()];
    for i in 0..balls.len() {
        let own = count(names[i]) + 12;
        weight[i] += own;
        let mut depth = 1;
        let mut at = parents[i];
        while let Some(p) = at {
            weight[p] += own;
            depth += 1;
            at = parents[p];
        }
        balls[i].depth = depth;
    }
    let mut order: Vec<usize> = (0..balls.len()).collect();
    order.sort_by_key(|i| (std::cmp::Reverse(weight[*i]), *i));
    for i in &order {
        if let Some(p) = parents[*i] {
            balls[p].children.push(*i);
        }
    }
    let roots: Vec<usize> = order.into_iter().filter(|i| parents[*i].is_none()).collect();

    let mut placed: Vec<usize> = Vec::with_capacity(balls.len());
    for (nth, &i) in roots.iter().enumerate() {
        let (around, above): (f32, f32) = match roots.len() {
            1 => (0.0, 0.06),
            2 if nth == 0 => (-0.24, 0.06),
            2 => (2.74, -0.04),
            _ => (nth as f32 * GOLDEN - 0.30, if nth % 2 == 0 { 0.12 } else { -0.12 }),
        };
        let way = vec3(around.cos() * above.cos(), above.sin(), around.sin() * above.cos());
        let mut far = YOU + balls[i].radius + 26.0;
        while is_taken(&balls, &placed, way * far, balls[i].radius, None) {
            far += 4.0;
        }
        balls[i].center = way * far;
        placed.push(i);
    }
    for r in roots {
        place_children(&mut balls, &mut placed, r);
    }
    balls
}

/// Whether a ball would come too close to you or to another one.
fn is_taken(balls: &[Ball], placed: &[usize], center: Vec3, radius: f32, parent: Option<usize>) -> bool {
    center.length() < radius + YOU + 22.0
        || placed.iter().any(|&o| {
            let gap = if Some(o) == parent {
                9.5
            } else if radius > 18.0 || balls[o].radius > 18.0 {
                10.5
            } else {
                6.2
            };
            center.distance(balls[o].center) < radius + balls[o].radius + gap
        })
}

#[allow(clippy::cast_precision_loss)]
fn place_children(balls: &mut [Ball], placed: &mut Vec<usize>, parent: usize) {
    let children = balls[parent].children.clone();
    let (center, radius) = (balls[parent].center, balls[parent].radius);
    let before = balls[parent].parent.map_or(Vec3::ZERO, |p| balls[p].center);
    let mut out = center - before;
    if out.length_squared() < 1e-4 {
        out = vec3(1.0, 0.0, 0.0);
    }
    let out = out.normalized();
    let upright = if out.y.abs() > 0.9 { vec3(1.0, 0.0, 0.0) } else { Vec3::UP };
    let u = upright.cross(out).normalized();
    let v = out.cross(u).normalized();

    for (nth, &child) in children.iter().enumerate() {
        let r = balls[child].radius;
        let is_big = r > 18.0;
        let (cone, spin) = if nth == 0 && is_big {
            (0.42, 0.65)
        } else {
            let part = (nth + 1) as f32 / (children.len() + 1) as f32;
            (0.48 + part * 0.98, nth as f32 * GOLDEN + parent as f32 * 1.1 + 1.35)
        };
        let gap = if is_big { 15.5 } else { 10.5 };
        let way = |cone: f32, spin: f32| (out * cone.cos() + (u * spin.cos() + v * spin.sin()) * cone.sin()).normalized();
        let tries = (0..28_u8).map(|ring| {
            let side = if ring % 2 == 0 { 1.0 } else { -1.0 };
            let turn = side * f32::from(ring.div_ceil(2)) * 0.24;
            let wider = (cone + f32::from(ring / 6) * 0.14).min(1.48);
            center + way(wider, spin + turn) * (radius + r + gap + f32::from(ring) * 3.8)
        });
        let found = tries.into_iter().find(|c| !is_taken(balls, placed, *c, r, Some(parent)));
        let mut far = radius + r + gap + 48.0;
        balls[child].center = found.unwrap_or_else(|| {
            while is_taken(balls, placed, center + way(cone, spin) * far, r, Some(parent)) {
                far += 8.0;
            }
            center + way(cone, spin) * far
        });
        placed.push(child);
    }
    for child in children {
        place_children(balls, placed, child);
    }
}

/// Every pearl on a shell around its project's middle. Says where, and how far out.
#[allow(clippy::cast_precision_loss)]
fn place_pearls(projects: &mut [Ball], pearls: &[&Pearl], shapes: &[Shape]) -> (Vec<Vec3>, Vec<f32>) {
    let days: Vec<i64> = pearls.iter().map(|p| day(&p.created)).collect();
    let first = days.iter().copied().min().unwrap_or(0);
    let span = (days.iter().copied().max().unwrap_or(0) - first).max(1) as f32;
    let mut positions = vec![Vec3::ZERO; pearls.len()];
    let mut shells = vec![1.0_f32; pearls.len()];

    let index: HashMap<String, usize> = projects.iter().map(|p| (p.name.clone(), p.index)).collect();
    for (i, p) in pearls.iter().enumerate() {
        projects[index[&p.project]].members.push(i);
    }
    for ball in projects {
        ball.members.sort_by_key(|i| (days[*i], *i));
        let r = ball.radius;
        let inner = ball.core_radius * 1.72 + 2.0;
        // From, to (in radiuses) and where the turn starts.
        let shell = |s: Shape| match (s, ball.members.len() <= 16) {
            (Shape::Finished, true) => (0.60, 0.74, 0.2),
            (Shape::Open, true) => (0.76, 0.92, 1.4),
            (Shape::InProgress, true) => (0.88, 1.02, 2.7),
            (Shape::NeedsYou, true) => (1.05, 1.13, 4.0),
            (Shape::Finished, false) => (0.28, 0.56, 0.2),
            (Shape::Open, false) => (0.65, 0.85, 1.4),
            (Shape::InProgress, false) => (0.90, 1.02, 2.7),
            (Shape::NeedsYou, false) => (1.06, 1.14, 4.0),
        };
        for shape in [Shape::Finished, Shape::Open, Shape::InProgress, Shape::NeedsYou] {
            let group: Vec<usize> = ball.members.iter().copied().filter(|i| shapes[*i] == shape).collect();
            let (from, to, phase) = shell(shape);
            let low = inner.max(r * from);
            let high = (low + 0.8).max(r * to);
            for (rank, &i) in group.iter().enumerate() {
                let age = (days[i] - first) as f32 / span;
                let part = (rank as f32 + 0.5) / group.len() as f32;
                let y = 1.0 - 2.0 * part;
                let ring = (1.0 - y * y).max(0.0).sqrt();
                let around = rank as f32 * GOLDEN + phase + ball.index as f32 * 0.91;
                let way = (vec3(around.cos() * ring, y, around.sin() * ring) + wobble(&pearls[i].id) * 0.08).normalized();
                let lift = (2 - pearls[i].priority).max(0) as f32 * 0.08;
                shells[i] = low + (high - low) * (age * 0.72 + part * 0.28 + lift).clamp(0.0, 1.0);
                positions[i] = ball.center + way * shells[i];
            }
        }
        let of = |status: Status| ball.members.iter().filter(|i| pearls[**i].status == status).count();
        (ball.open, ball.in_progress, ball.finished) = (of(Status::Open), of(Status::InProgress), of(Status::Closed));
        ball.needs_you = ball.members.iter().filter(|i| shapes[**i] == Shape::NeedsYou).count();
    }
    (positions, shells)
}

/// Linked pearls move toward each other, each on its own shell.
fn pull_together(positions: &mut [Vec3], shells: &[f32], links: &[PlacedLink], project: &[usize], projects: &[Ball]) {
    if links.is_empty() {
        return;
    }
    for _ in 0..3 {
        let mut pull = vec![(Vec3::ZERO, 0.0_f32); positions.len()];
        for l in links {
            let (a, b) = (positions[l.from], positions[l.to]);
            if l.crosses {
                let (pa, pb) = (projects[project[l.from]].center, projects[project[l.to]].center);
                let way = (pb - pa).normalized();
                pull[l.from].0 += (pa + way * shells[l.from] - a) * 0.24;
                pull[l.from].1 += 0.6;
                pull[l.to].0 += (pb - way * shells[l.to] - b) * 0.24;
                pull[l.to].1 += 0.6;
            } else {
                let between = b - a;
                let far = between.length();
                if far <= 3.2 {
                    continue;
                }
                let strength = match l.kind {
                    LinkKind::Blocks => 0.34,
                    LinkKind::PartOf => 0.26,
                    LinkKind::Follows => 0.22,
                    LinkKind::Duplicate => 0.30,
                    LinkKind::Related | LinkKind::Other(_) => 0.14,
                };
                let by = between * ((far - 3.2) / far * strength);
                pull[l.from].0 += by;
                pull[l.from].1 += 1.0;
                pull[l.to].0 -= by;
                pull[l.to].1 += 1.0;
            }
        }
        for (i, (by, weight)) in pull.into_iter().enumerate() {
            if weight > 0.0 {
                let center = projects[project[i]].center;
                let way = positions[i] + by / weight - center;
                if way.length() > 1e-3 {
                    positions[i] = center + way.normalized() * shells[i];
                }
            }
        }
    }
}

/// Days on a line; only their order and rough distance count.
fn day(iso: &str) -> i64 {
    let part = |from: usize, to: usize| iso.get(from..to).and_then(|s| s.parse::<i64>().ok());
    match (part(0, 4), part(5, 7), part(8, 10)) {
        (Some(y), Some(m), Some(d)) => y * 365 + m * 31 + d,
        _ => 0,
    }
}

/// FNV-1a: the same on every computer and in every run.
fn hash(key: &str) -> u64 {
    key.bytes()
        .fold(14_695_981_039_346_656_037, |h, b| (h ^ u64::from(b)).wrapping_mul(1_099_511_628_211))
}

/// A little off, each its own way: -1 to 1.
fn wobble(key: &str) -> Vec3 {
    let h = hash(key);
    #[allow(clippy::cast_possible_truncation)]
    let part = |by: u32| f32::from((h >> by) as u16) / 32767.5 - 1.0;
    vec3(part(0), part(16), part(32))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::camera::spot;
    use super::*;

    pub(crate) fn pearl(i: usize, project: &str) -> Pearl {
        Pearl {
            id: format!("th-{i:05}"),
            project: project.into(),
            title: format!("Pearl {i}"),
            status: if i.is_multiple_of(3) { Status::Closed } else { Status::Open },
            priority: 2,
            kind: "task".into(),
            created: format!("2026-12-2{}", i % 5),
            updated: "2026-12-24".into(),
        }
    }

    pub(crate) fn data(pearls: Vec<Pearl>) -> Graph {
        Graph { pearls, ..Graph::default() }
    }

    pub(crate) fn link(from: usize, to: usize, kind: LinkKind) -> Link {
        Link {
            from: format!("th-{from:05}"),
            to: format!("th-{to:05}"),
            kind,
        }
    }

    /// One big project, some smaller ones and many tiny ones that hang on nothing.
    pub(crate) fn many() -> Graph {
        let sizes = [4800, 1800, 600].into_iter().chain([6; 16]);
        let mut next = 0;
        let mut pearls = Vec::new();
        for (p, n) in sizes.enumerate() {
            for _ in 0..n {
                next += 1;
                pearls.push(pearl(next, &format!("p{p}")));
            }
        }
        data(pearls)
    }

    #[test]
    fn reads_what_the_daemon_sends() {
        let graph: Graph = serde_json::from_str(
            r#"{"projects":[{"name":"smooth","partOf":null,"path":"/code/smooth"},{"name":"group","partOf":null}],
                "pearls":[{"id":"th-1","project":"smooth","title":"A","status":"in_progress","priority":0,"kind":"task","parent":null,"created":"2026-12-01","updated":"2026-12-02"}],
                "links":[{"from":"th-1","to":"th-gone","kind":"part-of","why":"x"}]}"#,
        )
        .unwrap();
        assert_eq!((graph.root("smooth"), graph.root("group")), (Some("/code/smooth"), None));
        let layout = Layout::build(&graph, &[]);
        assert_eq!((layout.pearls.len(), layout.projects.len(), layout.links.len()), (1, 2, 0));
        assert_eq!(layout.needs_you, 0, "an urgent pearl is not one that asks");
        assert!(layout.pearls[0].is_urgent());
        let asking = Layout::build(&graph, &["th-1"]);
        assert_eq!(
            (asking.needs_you, asking.projects[0].needs_you, asking.pearls[0].shape),
            (1, 1, Shape::NeedsYou)
        );
        assert!(!asking.pearls[0].is_urgent());
    }

    #[test]
    fn nothing_at_all_still_has_a_view() {
        let layout = Layout::build(&Graph::default(), &[]);
        assert!(layout.home_pose(1.5).position.length() >= 148.0);
        assert!(layout.find("a", 5).is_empty() && layout.newest(0, 4).is_empty() && layout.relations(0).is_empty());
    }

    #[test]
    fn every_project_is_in_sight_in_any_window() {
        let layout = Layout::build(&many(), &[]);
        assert_eq!(layout.projects.len(), 19);
        for (w, h) in [(1280.0, 800.0), (640.0, 900.0), (390.0, 780.0), (1800.0, 500.0)] {
            let pose = layout.home_pose(w / h);
            for p in &layout.projects {
                for edge in [pose.right(), -pose.right(), pose.up(), -pose.up()] {
                    let (at, _) = pose.project(p.center + edge * p.radius, spot(w, h)).expect("in front");
                    assert!((0.0..=w).contains(&at.x) && (0.0..=h).contains(&at.y), "{} at {at:?} in {w}x{h}", p.name);
                }
            }
        }
    }

    #[test]
    fn projects_keep_apart_and_pearls_stay_in_theirs() {
        let mut graph = many();
        graph.projects = (4..12)
            .map(|i| Folder {
                name: format!("p{i}"),
                part_of: Some(format!("p{}", if i < 8 { 1 } else { i - 4 })),
                path: None,
            })
            .collect();
        graph.links = (1..900).map(|i| link(i, i * 7, LinkKind::Blocks)).collect();
        let layout = Layout::build(&graph, &["th-00001"]);
        for (i, a) in layout.projects.iter().enumerate() {
            assert!(a.center.length() > a.radius + YOU + 20.0, "{} is not on you", a.name);
            for b in &layout.projects[i + 1..] {
                assert!(a.center.distance(b.center) > a.radius + b.radius + 5.0, "{} and {}", a.name, b.name);
            }
        }
        for p in &layout.pearls {
            let ball = &layout.projects[p.project];
            let out = p.position.distance(ball.center);
            assert!(
                out > ball.core_radius && out < ball.radius * 1.3 + 3.0,
                "{} is {out} out of {}",
                p.pearl.id,
                ball.radius
            );
        }
        let deep = layout.projects.iter().find(|p| p.name == "p8").unwrap();
        assert_eq!((deep.depth, layout.projects[deep.parent.unwrap()].name.as_str()), (3, "p4"));
    }

    #[test]
    fn projects_that_are_parts_of_each_other_are_all_there() {
        let mut graph = data((0..9).map(|i| pearl(i, ["a", "b", "c"][i % 3])).collect());
        let part = |a: &str, b: &str| Folder {
            name: a.into(),
            part_of: Some(b.into()),
            path: None,
        };
        graph.projects = vec![part("a", "b"), part("b", "c"), part("c", "a"), part("alone", "alone")];
        let layout = Layout::build(&graph, &[]);
        assert_eq!(layout.projects.len(), 4);
        assert!(layout.projects.iter().any(|p| p.parent.is_none()));
        assert!(layout.projects.iter().all(|p| p.center.length() > 20.0));
    }

    #[test]
    fn the_same_pearls_are_in_the_same_places_in_any_order() {
        let mut graph = data((0..80).map(|i| pearl(i, ["a", "b"][i % 2])).collect());
        graph.links = (0..40).map(|i| link(i, i + 7, LinkKind::Related)).collect();
        let one = Layout::build(&graph, &[]);
        graph.pearls.reverse();
        let two = Layout::build(&graph, &[]);
        assert!(one
            .pearls
            .iter()
            .zip(&two.pearls)
            .all(|(a, b)| a.pearl == b.pearl && a.position == b.position && a.radius == b.radius));
    }

    #[test]
    fn relations_are_said_from_this_pearls_side() {
        let mut graph = data((0..6).map(|i| pearl(i, "a")).collect());
        graph.links = vec![
            link(1, 0, LinkKind::Related),
            link(0, 2, LinkKind::Related),
            link(0, 1, LinkKind::Blocks),
            link(3, 0, LinkKind::Blocks),
            link(4, 0, LinkKind::PartOf),
            link(5, 0, LinkKind::Other("caused-by".into())),
            link(0, 0, LinkKind::Blocks),
        ];
        let layout = Layout::build(&graph, &[]);
        let said: Vec<(String, Vec<usize>)> = layout.relations(0).into_iter().map(|r| (r.title, r.pearls)).collect();
        let want = [
            ("Waits for", vec![1]),
            ("Waiting on this", vec![3]),
            ("Contains", vec![4]),
            ("Related to", vec![1, 2]),
            ("Caused by", vec![5]),
        ];
        assert_eq!(said, want.map(|(t, p)| (t.to_string(), p)));
        assert_eq!(layout.pearls[0].degree, 6);
        assert_eq!(layout.neighbours(0).count(), 6);
    }

    #[test]
    fn finds_by_every_word_the_best_first() {
        let mut graph = data((0..30).map(|i| pearl(i, ["Web", "daemon"][i % 2])).collect());
        graph.pearls[4].title = "Dark mode for the web".into();
        graph.pearls[5].title = "The daemon is dark".into();
        graph.pearls[5].status = Status::InProgress;
        graph.pearls[7].title = "Nothing".into();
        let layout = Layout::build(&graph, &[]);
        assert_eq!(layout.find("DARK", 9), vec![4, 5]);
        assert_eq!(layout.find("dark daemon", 9), vec![5]);
        assert_eq!(layout.find("th-00007", 9), vec![7]);
        assert_eq!(layout.find("pearl", 9).len(), 9);
        assert!(layout.find("  ", 9).is_empty() && layout.find("nowhere", 9).is_empty());
        let names = |q| {
            layout
                .find_projects(q, 4)
                .into_iter()
                .map(|i| layout.projects[i].name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names("we"), ["Web"]);
        assert_eq!(names("e"), ["Web", "daemon"], "as big, so by name");
        assert!(names("").is_empty());
    }

    #[test]
    fn the_newest_are_the_last_changed() {
        let mut graph = data((0..12).map(|i| pearl(i, "a")).collect());
        graph.pearls[8].updated = "2026-12-28".into();
        graph.pearls[3].updated = String::new();
        graph.pearls[3].created = "2026-12-29".into();
        assert_eq!(Layout::build(&graph, &[]).newest(0, 2), vec![3, 8]);
    }

    #[test]
    fn days_that_are_not_days_are_no_trouble() {
        assert_eq!(day("2026-12-29T10:00:00Z") - day("2026-12-28"), 1);
        assert_eq!((day(""), day("soon"), day("20é6-12-01")), (0, 0, 0));
    }
}
