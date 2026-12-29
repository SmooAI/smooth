//! Who looks, from where, and what they see there.

use super::space::Layout;
use super::vec3::{vec3, Vec3};

/// How much a window sees from top to bottom.
pub const FIELD: f32 = 0.88;
const NEAR: f32 = 0.4;
const FAR: f32 = 1400.0;
/// Nobody looks straight up or down: which way is up would be anybody's guess.
pub const STEEPEST: f32 = 1.42;

/// A window's size, or a place in it, in points.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
}

#[must_use]
pub const fn spot(x: f32, y: f32) -> Spot {
    Spot { x, y }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub position: Vec3,
    pub yaw: f32,
    pub pitch: f32,
}

/// What a click hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hit {
    You,
    Project(usize),
    Pearl(usize),
}

impl Pose {
    #[must_use]
    pub fn looking(from: Vec3, at: Vec3) -> Self {
        let d = (at - from).normalized();
        Self {
            position: from,
            yaw: d.x.atan2(-d.z),
            pitch: d.y.clamp(-0.98, 0.98).asin(),
        }
    }

    #[must_use]
    pub fn forward(&self) -> Vec3 {
        let level = self.pitch.cos();
        vec3(self.yaw.sin() * level, self.pitch.sin(), -self.yaw.cos() * level).normalized()
    }

    #[must_use]
    pub fn right(&self) -> Vec3 {
        let r = self.forward().cross(Vec3::UP);
        if r.length() > 1e-4 {
            r.normalized()
        } else {
            vec3(1.0, 0.0, 0.0)
        }
    }

    #[must_use]
    pub fn up(&self) -> Vec3 {
        self.right().cross(self.forward()).normalized()
    }

    #[must_use]
    pub fn eye(&self, window: Spot) -> Eye {
        Eye::new(self, window)
    }

    /// Where `at` is in the window, and how far away. None when it is behind.
    #[must_use]
    pub fn project(&self, at: Vec3, window: Spot) -> Option<(Spot, f32)> {
        self.eye(window).project(at)
    }

    /// What is under the pointer, the nearest first; small ones are forgiving.
    #[must_use]
    pub fn hit(&self, pointer: Spot, window: Spot, layout: &Layout, is_shown: impl Fn(usize) -> bool) -> Option<Hit> {
        if window.x <= 1.0 || window.y <= 1.0 {
            return None;
        }
        let half = (FIELD * 0.5).tan();
        let across = pointer.x / window.x * 2.0 - 1.0;
        let upward = 1.0 - pointer.y / window.y * 2.0;
        let ray = (self.forward() + self.right() * (across * window.x / window.y * half) + self.up() * (upward * half)).normalized();
        let mut best: Option<(f32, Hit)> = None;
        let mut consider = |center: Vec3, radius: f32, hit: Hit| {
            let to = center - self.position;
            let along = to.dot(ray);
            if along <= 0.5 || best.is_some_and(|(b, _)| along >= b) {
                return;
            }
            let reach = (radius * 1.45).max(along * 0.015);
            if (to - ray * along).length_squared() <= reach * reach {
                best = Some((along, hit));
            }
        };
        consider(Vec3::ZERO, layout.you_radius * 1.15, Hit::You);
        for p in &layout.projects {
            consider(p.center, p.core_radius * 1.25, Hit::Project(p.index));
        }
        for p in &layout.pearls {
            if is_shown(p.index) {
                consider(p.position, p.radius, Hit::Pearl(p.index));
            }
        }
        best.map(|(_, h)| h)
    }
}

/// A [`Pose`] with its directions worked out, for the thousands of places of a frame.
#[derive(Debug, Clone, Copy)]
pub struct Eye {
    pub position: Vec3,
    pub forward: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    window: Spot,
    /// Points in the window per unit, one unit away.
    pub scale: f32,
}

impl Eye {
    fn new(pose: &Pose, window: Spot) -> Self {
        let (forward, right) = (pose.forward(), pose.right());
        Self {
            position: pose.position,
            forward,
            right,
            up: right.cross(forward).normalized(),
            window,
            scale: window.y * 0.5 / (FIELD * 0.5).tan(),
        }
    }

    #[must_use]
    pub fn project(&self, at: Vec3) -> Option<(Spot, f32)> {
        if self.window.x <= 1.0 || self.window.y <= 1.0 {
            return None;
        }
        let to = at - self.position;
        let depth = to.dot(self.forward);
        if depth <= NEAR || depth > FAR {
            return None;
        }
        let s = self.scale / depth;
        Some((
            spot(self.window.x * 0.5 + to.dot(self.right) * s, self.window.y * 0.5 - to.dot(self.up) * s),
            depth,
        ))
    }

    /// Something this big at `at` can't be in the window at all.
    #[must_use]
    pub fn misses(&self, at: Spot, reach: f32) -> bool {
        at.x + reach < 0.0 || at.y + reach < 0.0 || at.x - reach > self.window.x || at.y - reach > self.window.y
    }
}

/// From one [`Pose`] to another. Times are seconds of the caller's clock.
#[derive(Debug, Clone, Copy)]
pub struct Flight {
    pub from: Pose,
    pub to: Pose,
    pub start: f64,
    pub takes: f64,
    /// Starts at once and lands softly, for the first look.
    pub is_entrance: bool,
}

impl Flight {
    /// Where the flight is, and whether it has arrived.
    #[must_use]
    pub fn at(&self, now: f64) -> (Pose, bool) {
        use std::f32::consts::{PI, TAU};
        #[allow(clippy::cast_possible_truncation)]
        let raw = (((now - self.start) / self.takes.max(0.001)) as f32).clamp(0.0, 1.0);
        if raw >= 1.0 {
            return (self.to, true);
        }
        let t = if self.is_entrance {
            1.0 - (1.0 - raw).powi(3)
        } else {
            raw * raw * raw * (raw * (raw * 6.0 - 15.0) + 10.0)
        };
        let turn = (self.to.yaw - self.from.yaw + PI).rem_euclid(TAU) - PI;
        let pose = Pose {
            position: self.from.position.mix(self.to.position, t),
            yaw: self.from.yaw + turn * t,
            pitch: self.from.pitch + (self.to.pitch - self.from.pitch) * t,
        };
        (pose, false)
    }
}

#[cfg(test)]
mod tests {
    use super::super::space::tests::{data, pearl};
    use super::*;

    const WINDOW: Spot = spot(1200.0, 800.0);

    #[test]
    fn what_one_looks_at_is_in_the_middle() {
        let pose = Pose::looking(vec3(10.0, 20.0, 30.0), vec3(-4.0, 2.0, 1.0));
        let (at, depth) = pose.project(vec3(-4.0, 2.0, 1.0), WINDOW).unwrap();
        assert!((at.x - 600.0).abs() < 0.1 && (at.y - 400.0).abs() < 0.1, "{at:?}");
        assert!((depth - vec3(10.0, 20.0, 30.0).distance(vec3(-4.0, 2.0, 1.0))).abs() < 0.01);
        let (above, _) = pose.project(vec3(-4.0, 5.0, 1.0), WINDOW).unwrap();
        let (right, _) = pose.project(vec3(-4.0, 2.0, 1.0) + pose.right() * 3.0, WINDOW).unwrap();
        assert!(above.y < at.y && right.x > at.x);
        assert_eq!(pose.project(vec3(24.0, 38.0, 59.0), WINDOW), None, "behind");
        assert_eq!(pose.project(Vec3::ZERO, spot(0.0, 0.0)), None);
    }

    #[test]
    fn a_click_takes_the_nearest_thing_that_is_shown() {
        let layout = Layout::build(&data((0..60).map(|i| pearl(i, "a")).collect()), &[]);
        let target = &layout.pearls[7];
        let out = (target.position - layout.projects[0].center).normalized();
        let pose = Pose::looking(target.position + out * 8.0, target.position);
        assert_eq!(pose.hit(spot(600.0, 400.0), WINDOW, &layout, |_| true), Some(Hit::Pearl(7)));
        assert_ne!(pose.hit(spot(600.0, 400.0), WINDOW, &layout, |i| i != 7), Some(Hit::Pearl(7)));
        let away = Pose::looking(vec3(0.0, 900.0, 0.0), vec3(0.0, 1800.0, 1.0));
        assert_eq!(away.hit(spot(600.0, 400.0), WINDOW, &layout, |_| true), None);
        let you = Pose::looking(vec3(0.0, 0.0, 40.0), Vec3::ZERO);
        assert_eq!(
            you.hit(spot(600.0, 400.0), WINDOW, &Layout::build(&data(vec![]), &[]), |_| true),
            Some(Hit::You)
        );
    }

    #[test]
    fn a_flight_turns_the_short_way_and_ends_exactly_there() {
        let pose = |yaw| Pose {
            position: vec3(yaw, 0.0, 0.0),
            yaw,
            pitch: 0.0,
        };
        for is_entrance in [false, true] {
            let f = Flight {
                from: pose(3.0),
                to: pose(-3.0),
                start: 5.0,
                takes: 0.7,
                is_entrance,
            };
            assert_eq!(f.at(4.0), (pose(3.0), false));
            assert_eq!(f.at(5.7), (pose(-3.0), true));
            let mut last = 3.0;
            for i in 1..70 {
                let yaw = f.at(5.0 + f64::from(i) / 100.0).0.yaw;
                assert!(yaw >= last && yaw < 3.3, "{yaw}");
                last = yaw;
            }
        }
    }
}
