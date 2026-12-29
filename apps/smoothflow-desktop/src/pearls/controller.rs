//! What a person does in the space, and what of it is on screen (the Mac's
//! `SpaceController`). Times are seconds of the caller's clock; nothing here
//! asks for a frame unless something moves.

use std::collections::HashSet;

use super::camera::{spot, Flight, Hit, Pose, Spot, STEEPEST};
use super::space::{Ball, Layout, Shape, Status};
use super::vec3::{vec3, Vec3};

/// The first look: from right beside you out to everything.
const ENTRANCE: f64 = 2.1;
const FLIGHT: f64 = 0.70;
/// What the controls cover: no name goes under them.
pub const TOP: f32 = 68.0;
pub const BOTTOM: f32 = 58.0;
/// Narrower than this, a card is below and not beside.
const NARROW: f32 = 680.0;

/// A key that moves the camera while it is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Go {
    Forward,
    Back,
    Left,
    Right,
    Up,
    Down,
    Fast,
}

impl Go {
    /// The key's name as the toolkit says it.
    #[must_use]
    pub fn of(key: &str) -> Option<Self> {
        Some(match key {
            "w" | "up" => Self::Forward,
            "s" | "down" => Self::Back,
            "a" | "left" => Self::Left,
            "d" | "right" => Self::Right,
            "e" | "space" => Self::Up,
            "q" | "c" => Self::Down,
            _ => return None,
        })
    }
}

/// What Escape did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Escaped {
    Something,
    /// There was nothing left to close but the page.
    Page,
}

/// A name to draw over the picture, in the middle of `at`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Label {
    pub index: usize,
    pub at: Spot,
    /// Small and far: only its name.
    pub is_compact: bool,
    pub is_selected: bool,
}

pub struct Controller {
    pub layout: Layout,
    pub pose: Pose,
    pub selected: Option<Hit>,
    query: String,
    pub is_searching: bool,
    pub shows_finished: bool,
    pub lists_in_view: bool,
    pub found_projects: Vec<usize>,
    pub found: Vec<usize>,
    window: Spot,
    flight: Option<Flight>,
    held: HashSet<Go>,
    velocity: Vec3,
    ticked: f64,
    pub is_still: bool,
}

impl Controller {
    #[must_use]
    pub fn new(layout: Layout) -> Self {
        let window = spot(1280.0, 800.0);
        Self {
            pose: layout.home_pose(window.x / window.y),
            layout,
            selected: None,
            query: String::new(),
            is_searching: false,
            shows_finished: true,
            lists_in_view: false,
            found_projects: Vec::new(),
            found: Vec::new(),
            window,
            flight: None,
            held: HashSet::new(),
            velocity: Vec3::ZERO,
            ticked: 0.0,
            is_still: false,
        }
    }

    #[must_use]
    pub const fn window(&self) -> Spot {
        self.window
    }

    /// The far view follows the window; where a person went is theirs.
    pub fn resize(&mut self, window: Spot) {
        if window == self.window || window.x < 1.0 || window.y < 1.0 {
            return;
        }
        let was_home = self.flight.is_none() && self.pose == self.home();
        self.window = window;
        if was_home {
            self.pose = self.home();
        } else if let Some(f) = self.flight.as_mut().filter(|f| f.is_entrance) {
            f.to = self.layout.home_pose(window.x / window.y);
        }
    }

    #[must_use]
    pub fn home(&self) -> Pose {
        self.layout.home_pose(self.window.x / self.window.y)
    }

    /// Fly out from yourself, for the first look.
    pub fn enter(&mut self, now: f64) {
        if self.is_still {
            return;
        }
        self.pose = self.layout.entrance_pose(self.window.x / self.window.y);
        self.start(self.home(), now, true);
    }

    fn start(&mut self, to: Pose, now: f64, is_entrance: bool) {
        self.velocity = Vec3::ZERO;
        self.ticked = now;
        if self.is_still {
            self.flight = None;
            self.pose = to;
            return;
        }
        self.flight = Some(Flight {
            from: self.pose,
            to,
            start: now,
            takes: if is_entrance { ENTRANCE } else { FLIGHT },
            is_entrance,
        });
    }

    /// Whether the next frame will be another one.
    #[must_use]
    pub fn is_moving(&self) -> bool {
        self.flight.is_some() || self.held.iter().any(|k| *k != Go::Fast) || self.velocity.length_squared() > 0.0004
    }

    pub fn fly_home(&mut self, now: f64) {
        self.selected = None;
        self.start(self.home(), now, false);
    }

    /// Go to what a click hit, a list named or a card links to.
    pub fn fly_to(&mut self, hit: Hit, now: f64) {
        let beside_card = !self.is_narrow();
        let (pose, about) = match hit {
            Hit::You => return self.fly_home(now),
            Hit::Project(i) if i < self.layout.projects.len() => (self.layout.project_pose(i, beside_card), self.layout.projects[i].center),
            Hit::Pearl(i) if i < self.layout.pearls.len() => (self.layout.pearl_pose(i, beside_card), self.layout.pearls[i].position),
            _ => return,
        };
        self.selected = Some(hit);
        self.is_searching = false;
        let pose = if beside_card {
            pose
        } else {
            // The card is below: back off a bit and look lower.
            Pose {
                position: about - pose.forward() * (pose.position.distance(about) * 1.7),
                pitch: (pose.pitch - 0.16).clamp(-STEEPEST, STEEPEST),
                ..pose
            }
        };
        self.start(pose, now, false);
    }

    /// Names stay below the toolbar, which has two rows in a narrow window.
    fn top(&self) -> f32 {
        if self.is_narrow() {
            TOP + 38.0
        } else {
            TOP
        }
    }

    #[must_use]
    pub fn is_narrow(&self) -> bool {
        self.window.x < NARROW
    }

    #[must_use]
    pub const fn selected_pearl(&self) -> Option<usize> {
        match self.selected {
            Some(Hit::Pearl(i)) => Some(i),
            _ => None,
        }
    }

    #[must_use]
    pub const fn selected_project(&self) -> Option<usize> {
        match self.selected {
            Some(Hit::Project(i)) => Some(i),
            _ => None,
        }
    }

    pub fn escape(&mut self) -> Escaped {
        if self.flight.is_some_and(|f| f.is_entrance) {
            self.flight = None;
            self.pose = self.home();
        } else if self.is_searching || !self.query.is_empty() {
            self.search("");
            self.is_searching = false;
        } else if self.lists_in_view {
            self.lists_in_view = false;
        } else if self.selected.is_some() {
            self.selected = None;
        } else {
            return Escaped::Page;
        }
        Escaped::Something
    }

    /// The camera turns with the hand, by points.
    pub fn look(&mut self, dx: f32, dy: f32) {
        self.flight = None;
        self.pose.yaw += dx * 0.0048;
        self.pose.pitch = (self.pose.pitch + dy * 0.0048).clamp(-STEEPEST, STEEPEST);
    }

    /// The wheel: further steps the further out one is.
    pub fn step(&mut self, forward: f32, right: f32, up: f32) {
        self.flight = None;
        let far = (self.pose.position.length() / 72.0).clamp(0.35, 3.4);
        let by = self.pose.forward() * (forward * far) + self.pose.right() * (right * far) + Vec3::UP * (up * far);
        self.pose.position = self.within(self.pose.position + by);
    }

    pub fn hold(&mut self, key: Go, is_down: bool, now: f64) {
        if !is_down {
            self.held.remove(&key);
            return;
        }
        if key != Go::Fast {
            self.flight = None;
        }
        if !self.is_moving() {
            self.ticked = now;
        }
        self.held.insert(key);
    }

    /// The keyboard went elsewhere: nobody will say that a key came up.
    pub fn let_go(&mut self) {
        self.held.clear();
        self.velocity = Vec3::ZERO;
    }

    /// Move everything on to `now`.
    pub fn tick(&mut self, now: f64) {
        if !self.is_moving() {
            return;
        }
        #[allow(clippy::cast_possible_truncation)]
        let dt = (now - self.ticked).clamp(0.001, 0.05) as f32;
        self.ticked = now;
        if let Some(f) = self.flight {
            let (pose, is_there) = f.at(now);
            self.pose = pose;
            if is_there {
                self.flight = None;
            }
            return;
        }
        let mut wish = Vec3::ZERO;
        for key in &self.held {
            wish += match key {
                Go::Forward => self.pose.forward(),
                Go::Back => -self.pose.forward(),
                Go::Right => self.pose.right(),
                Go::Left => -self.pose.right(),
                Go::Up => Vec3::UP,
                Go::Down => -Vec3::UP,
                Go::Fast => Vec3::ZERO,
            };
        }
        if wish.length_squared() > 1e-4 {
            let speed = (self.pose.position.length() * 0.72).clamp(24.0, 160.0) * if self.held.contains(&Go::Fast) { 2.4 } else { 1.0 };
            self.velocity = self.velocity.mix(wish.normalized() * speed, (dt * 11.0).min(1.0));
        } else {
            self.velocity = self.velocity * (-dt * 12.0).exp();
            if self.velocity.length_squared() < 0.0004 {
                self.velocity = Vec3::ZERO;
            }
        }
        self.pose.position = self.within(self.pose.position + self.velocity * dt);
    }

    /// Not so far out that one gets lost.
    fn within(&self, p: Vec3) -> Vec3 {
        let most = 380.0_f32.max(self.layout.radius * 2.8).max(self.home().position.length() * 1.2);
        let far = p.length();
        if far > most {
            p * (most / far)
        } else {
            p
        }
    }

    pub fn click(&mut self, at: Spot, now: f64) {
        let was_entering = self.flight.is_some_and(|f| f.is_entrance);
        let hit = self.pose.hit(at, self.window, &self.layout, |i| self.is_shown(i));
        match hit {
            Some(hit) => self.fly_to(hit, now),
            None if was_entering => {
                self.flight = None;
                self.pose = self.home();
            }
            None => self.selected = None,
        }
    }

    /// Finished ones can be hidden; what the selected one is linked to, and
    /// what was found, is still there.
    #[must_use]
    pub fn is_shown(&self, pearl: usize) -> bool {
        self.shows_finished
            || self.layout.pearls[pearl].pearl.status != Status::Closed
            || self.selected_pearl() == Some(pearl)
            || self.found.contains(&pearl)
            || self.selected_pearl().is_some_and(|s| self.layout.neighbours(s).any(|n| n == pearl))
    }

    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn search(&mut self, query: &str) {
        if query == self.query {
            return;
        }
        if !query.is_empty() {
            self.flight = self.flight.filter(|f| !f.is_entrance);
            self.is_searching = true;
        }
        self.query = query.to_string();
        self.found_projects = self.layout.find_projects(query, 4);
        self.found = self.layout.find(query, 24);
    }

    /// Return in the search field.
    pub fn fly_to_first(&mut self, now: f64) {
        let first = self.found.first().map(|i| Hit::Pearl(*i));
        if let Some(hit) = first.or_else(|| self.found_projects.first().map(|i| Hit::Project(*i))) {
            self.fly_to(hit, now);
        }
    }

    /// The list of what was found covers the left.
    #[must_use]
    pub fn lists_hits(&self) -> bool {
        self.is_searching || (!self.query.is_empty() && !(self.is_narrow() && self.selected.is_some()))
    }

    /// So close to a project's pearls that project names would only be in the way.
    fn is_close(&self) -> bool {
        if let Some(p) = self.selected_pearl() {
            if self.pose.position.distance(self.layout.pearls[p].position) < 28.0 {
                return true;
            }
        }
        self.selected_project().is_none()
            && self.layout.projects.iter().any(|p| {
                let far = self.pose.position.distance(p.center);
                far < p.radius + 24.0 && far > p.radius - 18.0
            })
    }

    /// Between what covers the left and what covers the right.
    fn free(&self, left: f32, right: f32) -> (f32, f32) {
        let from = if self.lists_hits() { 376.0 } else { left };
        let card = self.selected.is_some() && !self.is_narrow();
        (from, self.window.x - if card { 376.0 } else { right })
    }

    /// Where the badge that says "You" goes.
    #[must_use]
    pub fn you(&self) -> Option<Spot> {
        if self.is_close() {
            return None;
        }
        let (at, _) = self.pose.project(vec3(0.0, self.layout.you_radius * 1.48 + 3.2, 0.0), self.window)?;
        let (left, right) = self.free(64.0, 64.0);
        (at.x > left && at.x < right && at.y > self.top() && at.y < self.window.y - BOTTOM).then_some(at)
    }

    /// Names of projects, none over another one.
    #[must_use]
    pub fn project_labels(&self) -> Vec<Label> {
        if self.is_close() {
            return Vec::new();
        }
        let (left, right) = self.free(12.0, 12.0);
        let eye = self.pose.eye(self.window);
        let mut all: Vec<(i32, Label)> = Vec::new();
        for p in &self.layout.projects {
            let is_selected = self.selected_project() == Some(p.index);
            let above = if is_selected || self.pose.position.distance(p.center) < p.radius * 3.5 {
                p.core_radius + 2.6
            } else {
                p.radius + 3.4
            };
            let Some((at, depth)) = eye.project(p.center + Vec3::UP * above) else {
                continue;
            };
            if at.x <= left || at.x >= right || at.y <= self.top() || at.y >= self.window.y - BOTTOM {
                continue;
            }
            #[allow(clippy::cast_possible_truncation)]
            let near = (320.0 - depth).max(0.0) as i32;
            let size = match () {
                () if is_selected => 1200,
                () if p.depth == 1 => 380,
                () if p.total() >= 20 => 220,
                () if p.total() >= 6 => 130,
                () => 40,
            };
            all.push((
                near + size + if p.live() > 0 { 35 } else { 0 },
                Label {
                    index: p.index,
                    at,
                    is_compact: !is_selected && p.total() < 30 && depth > 140.0,
                    is_selected,
                },
            ));
        }
        all.sort_by_key(|(rank, l)| (-rank, l.index));
        let mut taken: Vec<Box2> = self.you().into_iter().map(|at| Box2::around(at, 96.0, 36.0)).collect();
        let mut out = Vec::new();
        for (_, mut label) in all {
            let wide = label_width(&self.layout.projects[label.index], label.is_compact);
            // A long name near the edge moves in rather than being cut off.
            let edge = wide * 0.5 + 8.0;
            label.at.x = label.at.x.min(self.window.x - edge).max(edge);
            let own = Box2::around(label.at, wide + 6.0, 32.0);
            if taken.iter().any(|t| t.touches(&own)) {
                continue;
            }
            taken.push(own);
            out.push(label);
            if out.len() == 12 {
                break;
            }
        }
        out
    }

    /// Titles of the pearls nearby, and of those that have to do with the selected one.
    #[must_use]
    pub fn pearl_labels(&self) -> Vec<Label> {
        if self.selected_project().is_some() && self.found.is_empty() {
            return Vec::new();
        }
        let (left, right) = self.free(64.0, 70.0);
        let selected = self.selected_pearl();
        let linked: HashSet<usize> = selected.map(|s| self.layout.neighbours(s).collect()).unwrap_or_default();
        let eye = self.pose.eye(self.window);
        let mut all: Vec<(i32, Label)> = Vec::new();
        for p in &self.layout.pearls {
            let (is_selected, is_linked) = (selected == Some(p.index), linked.contains(&p.index));
            let is_found = self.found.contains(&p.index);
            let is_active = matches!(p.shape, Shape::NeedsYou | Shape::InProgress);
            let reach = match () {
                () if is_selected => 260.0,
                () if is_linked || is_found => 140.0,
                () if is_active => 30.0,
                () => 16.0,
            };
            if self.pose.position.distance(p.position) >= reach || !self.is_shown(p.index) {
                continue;
            }
            let Some((at, depth)) = eye.project(p.position + Vec3::UP * (p.radius + 0.72)) else {
                continue;
            };
            if at.x <= left || at.x >= right || at.y <= self.top() + 4.0 || at.y >= self.window.y - BOTTOM - 6.0 {
                continue;
            }
            #[allow(clippy::cast_possible_truncation)]
            let near = (150.0 - depth).max(0.0) as i32;
            let state = match () {
                () if is_selected => 1000,
                () if is_linked => 300,
                () if is_found => 220,
                () if p.needs_you => 160,
                () if is_active => 90,
                () => 0,
            };
            all.push((
                near + state + i32::try_from(p.degree.min(10) * 5).unwrap_or(50),
                Label {
                    index: p.index,
                    at,
                    is_compact: false,
                    is_selected,
                },
            ));
        }
        all.sort_by_key(|(rank, l)| (-rank, l.index));
        let mut taken: Vec<Box2> = Vec::new();
        let mut out = Vec::new();
        for (_, label) in all {
            let own = Box2::around(label.at, PEARL_LABEL, 30.0);
            if taken.iter().any(|t| t.touches(&own)) {
                continue;
            }
            taken.push(own);
            out.push(label);
            if out.len() == 7 {
                break;
            }
        }
        out
    }

    /// What is in the window, as a list: projects, and the pearls that matter most.
    #[must_use]
    pub fn in_view(&self) -> (Vec<usize>, Vec<usize>) {
        let eye = self.pose.eye(self.window);
        let seen = |at: Vec3| eye.project(at).filter(|(at, _)| !eye.misses(*at, 0.0)).map(|(_, depth)| depth);
        let projects = self.layout.projects.iter().filter(|p| seen(p.center).is_some()).map(|p| p.index).collect();
        let mut pearls: Vec<(Shape, f32, usize)> = self
            .layout
            .pearls
            .iter()
            .filter(|p| self.shows_finished || p.pearl.is_live())
            .filter_map(|p| Some((p.shape, seen(p.position)?, p.index)))
            .collect();
        pearls.sort_by(|a, b| (a.0 as u8).cmp(&(b.0 as u8)).then(a.1.total_cmp(&b.1)));
        (projects, pearls.into_iter().take(20).map(|(_, _, i)| i).collect())
    }
}

/// Titles longer than this are cut.
pub const PEARL_LABEL: f32 = 176.0;

/// A name made for a folder can be a whole sentence.
#[must_use]
pub fn short(name: &str) -> String {
    let n = name.chars().count();
    if n <= 26 {
        return name.to_string();
    }
    let (head, tail): (String, String) = (name.chars().take(15).collect(), name.chars().skip(n - 8).collect());
    format!("{head}…{tail}")
}

/// About how wide a project's name is drawn, to keep names off each other.
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn label_width(project: &Ball, is_compact: bool) -> f32 {
    let name = short(&project.name).chars().count() as f32;
    let asks = if project.needs_you > 0 { 34.0 } else { 0.0 };
    if is_compact {
        return name * 6.4 + 18.0 + asks;
    }
    let live = if project.live() > 0 {
        format!("{} live", project.live()).len() as f32 * 6.0 + 8.0
    } else {
        0.0
    };
    name * 7.4 + live + asks + 24.0
}

struct Box2 {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Box2 {
    fn around(at: Spot, w: f32, h: f32) -> Self {
        Self {
            left: at.x - w / 2.0,
            top: at.y - h / 2.0,
            right: at.x + w / 2.0,
            bottom: at.y + h / 2.0,
        }
    }

    fn touches(&self, o: &Self) -> bool {
        self.left < o.right && o.left < self.right && self.top < o.bottom && o.top < self.bottom
    }
}

#[cfg(test)]
mod tests {
    use super::super::space::tests::{data, link, many, pearl};
    use super::super::space::LinkKind;
    use super::*;

    fn space(pearls: usize, projects: usize) -> Controller {
        let mut graph = data((0..pearls).map(|i| pearl(i, &format!("p{}", i % projects))).collect());
        graph.links = (1..pearls).map(|i| link(0, i, LinkKind::Blocks)).take(4).collect();
        Controller::new(Layout::build(&graph, &[]))
    }

    #[test]
    fn a_still_camera_asks_for_nothing() {
        let mut c = space(9, 1);
        assert!(!c.is_moving());
        c.fly_to(Hit::Pearl(3), 10.0);
        let frames = (0..200)
            .take_while(|i| {
                c.tick(10.0 + f64::from(*i) / 60.0);
                c.is_moving()
            })
            .count();
        assert!((40..=43).contains(&frames), "{frames}");
        c.fly_home(20.0);
        c.look(1.0, 1.0);
        assert!(!c.is_moving(), "a hand ends the flight");
        c.hold(Go::Fast, true, 21.0);
        assert!(!c.is_moving(), "Shift alone goes nowhere");
    }

    #[test]
    fn a_held_key_flies_and_lands_softly() {
        let mut c = space(9, 1);
        let from = c.pose;
        c.hold(Go::Forward, true, 1.0);
        for i in 1..=60 {
            c.tick(1.0 + f64::from(i) / 60.0);
        }
        let there = c.pose.position;
        assert!((there - from.position).dot(from.forward()) > 60.0);
        c.hold(Go::Forward, false, 2.0);
        assert!(c.is_moving());
        for i in 1..=120 {
            c.tick(2.0 + f64::from(i) / 60.0);
        }
        assert!(!c.is_moving());
        assert!(c.pose.position.distance(there) < 20.0);
        c.hold(Go::Back, true, 9.0);
        for i in 1..=3000 {
            c.tick(9.0 + f64::from(i) / 60.0);
        }
        assert!(c.pose.position.length() <= 380.1, "nobody gets lost");
        c.let_go();
        assert!(!c.is_moving());
        assert_eq!((Go::of("w"), Go::of("space"), Go::of("x")), (Some(Go::Forward), Some(Go::Up), None));
    }

    #[test]
    fn the_far_view_follows_the_window() {
        let mut c = Controller::new(Layout::build(&many(), &[]));
        c.resize(spot(500.0, 900.0));
        assert_eq!(c.pose, c.home());
        c.look(40.0, 0.0);
        let mine = c.pose;
        c.resize(spot(1500.0, 900.0));
        assert_eq!(c.pose, mine, "where the person looks is theirs");
        c.enter(0.0);
        c.resize(spot(700.0, 700.0));
        c.tick(ENTRANCE + 0.1);
        assert_eq!(c.pose, c.home(), "also while flying out");
    }

    #[test]
    fn names_stay_off_each_other_and_in_the_window() {
        let long = |i: usize| match i % 9 {
            0 => "a".into(),
            n => format!("a-folder-named-after-a-whole-sentence-{n}"),
        };
        let mut c = Controller::new(Layout::build(&data((0..90).map(|i| pearl(i, &long(i))).collect()), &[]));
        c.resize(spot(700.0, 600.0));
        let boxes: Vec<Box2> = c
            .project_labels()
            .iter()
            .map(|l| Box2::around(l.at, label_width(&c.layout.projects[l.index], l.is_compact), 26.0))
            .collect();
        assert!(boxes.len() > 1);
        for (i, b) in boxes.iter().enumerate() {
            assert!(b.left >= 0.0 && b.right <= 700.0);
            assert!(!boxes[i + 1..].iter().any(|o| o.touches(b)));
        }
        assert_eq!(short("a-folder-named-after-a-whole-sentence-1"), "a-folder-named-…ntence-1");
        assert_eq!(short("ünïcödé"), "ünïcödé");
    }

    #[test]
    fn what_is_selected_is_beside_its_card() {
        for (w, h) in [(1280.0, 800.0), (600.0, 900.0)] {
            let mut c = space(40, 2);
            c.resize(spot(w, h));
            c.is_still = true;
            for i in 0..40 {
                c.fly_to(Hit::Pearl(i), 0.0);
                let (at, _) = c.pose.project(c.layout.pearls[i].position, c.window()).unwrap();
                if w > NARROW {
                    assert!(at.x > 200.0 && at.x < w - 376.0 && (at.y - h / 2.0).abs() < 60.0, "pearl {i} at {at:?}");
                } else {
                    assert!((40.0..560.0).contains(&at.x) && (140.0..450.0).contains(&at.y), "pearl {i} at {at:?}");
                }
                assert_eq!(c.selected_pearl(), Some(i));
                assert!(!c.is_moving());
            }
        }
    }

    #[test]
    fn a_click_goes_there_and_one_on_nothing_lets_go() {
        let mut c = space(40, 2);
        let (at, _) = c.pose.project(c.layout.projects[1].center, c.window()).unwrap();
        c.click(at, 0.0);
        assert!(matches!(c.selected, Some(Hit::Project(1) | Hit::Pearl(_))), "{:?}", c.selected);
        c.fly_to(Hit::Project(1), 0.0);
        c.tick(5.0);
        assert!(c.pearl_labels().is_empty(), "a project's card is about the project");
        c.click(spot(2.0, 2.0), 9.0);
        assert_eq!(c.selected, None);
        c.fly_to(Hit::Pearl(999), 9.0);
        assert_eq!(c.selected, None, "there is no such pearl");
        c.enter(10.0);
        c.click(spot(2.0, 2.0), 10.1);
        assert_eq!((c.pose, c.is_moving()), (c.home(), false), "a click ends the entrance");
    }

    #[test]
    fn escape_closes_one_thing_at_a_time() {
        let mut c = space(40, 2);
        c.enter(0.0);
        assert_eq!((c.escape(), c.pose), (Escaped::Something, c.home()));
        c.fly_to(Hit::Pearl(1), 0.0);
        c.search("pearl 1");
        c.lists_in_view = true;
        assert!(c.lists_hits() && !c.found.is_empty());
        assert_eq!(c.escape(), Escaped::Something);
        assert!(!c.lists_hits() && c.found.is_empty() && c.lists_in_view);
        assert_eq!(c.escape(), Escaped::Something);
        assert!(!c.lists_in_view && c.selected.is_some());
        assert_eq!((c.escape(), c.escape()), (Escaped::Something, Escaped::Page));
    }

    #[test]
    fn return_flies_to_the_first_one_found() {
        let mut c = space(40, 2);
        c.search("p1");
        assert_eq!(c.found_projects.len(), 1);
        c.fly_to_first(0.0);
        assert!(matches!(c.selected, Some(Hit::Pearl(_))));
        assert!(!c.is_searching && c.lists_hits(), "the list stays until the words go");
        c.search("nothing like that");
        c.selected = None;
        c.fly_to_first(0.0);
        assert_eq!(c.selected, None);
    }

    #[test]
    fn finished_ones_can_go_but_not_those_one_looks_at() {
        let mut c = space(40, 2);
        c.shows_finished = false;
        assert!(!c.is_shown(6) && c.is_shown(7));
        c.search("th-00006");
        assert!(c.is_shown(6));
        c.search("");
        c.fly_to(Hit::Pearl(0), 0.0);
        assert!(c.is_shown(0) && c.is_shown(3) && !c.is_shown(6), "3 is linked to 0");
        c.shows_finished = true;
        c.fly_home(0.0);
        c.tick(9.0);
        let (projects, pearls) = c.in_view();
        assert_eq!((projects.len(), pearls.len()), (2, 20));
        assert!(pearls.iter().all(|i| c.layout.pearls[*i].shape == Shape::Open), "live ones first");
    }
}
