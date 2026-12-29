//! Three numbers that belong together.

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[must_use]
pub const fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { x, y, z }
}

impl Vec3 {
    pub const ZERO: Self = vec3(0.0, 0.0, 0.0);
    pub const UP: Self = vec3(0.0, 1.0, 0.0);

    #[must_use]
    pub fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    #[must_use]
    pub fn cross(self, o: Self) -> Self {
        vec3(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }

    #[must_use]
    pub fn length_squared(self) -> f32 {
        self.dot(self)
    }

    #[must_use]
    pub fn length(self) -> f32 {
        self.length_squared().sqrt()
    }

    #[must_use]
    pub fn distance(self, o: Self) -> f32 {
        (self - o).length()
    }

    /// The same way, one long. Nothing stays nothing.
    #[must_use]
    pub fn normalized(self) -> Self {
        let l = self.length();
        if l > 0.0 {
            self / l
        } else {
            Self::ZERO
        }
    }

    /// `self` at 0, `o` at 1.
    #[must_use]
    pub fn mix(self, o: Self, t: f32) -> Self {
        self * (1.0 - t) + o * t
    }

    #[must_use]
    pub fn min(self, o: Self) -> Self {
        vec3(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }

    #[must_use]
    pub fn max(self, o: Self) -> Self {
        vec3(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }

    /// Each number by its own.
    #[must_use]
    pub fn times(self, o: Self) -> Self {
        vec3(self.x * o.x, self.y * o.y, self.z * o.z)
    }
}

impl Add for Vec3 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        vec3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for Vec3 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        vec3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f32> for Vec3 {
    type Output = Self;
    fn mul(self, s: f32) -> Self {
        vec3(self.x * s, self.y * s, self.z * s)
    }
}

impl Div<f32> for Vec3 {
    type Output = Self;
    fn div(self, s: f32) -> Self {
        vec3(self.x / s, self.y / s, self.z / s)
    }
}

impl Neg for Vec3 {
    type Output = Self;
    fn neg(self) -> Self {
        self * -1.0
    }
}

impl AddAssign for Vec3 {
    fn add_assign(&mut self, o: Self) {
        *self = *self + o;
    }
}

impl SubAssign for Vec3 {
    fn sub_assign(&mut self, o: Self) {
        *self = *self - o;
    }
}

/// 0 below `from`, 1 above `to`, soft between; also when `from` is the bigger.
#[must_use]
pub fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `a` at 0, `b` at 1.
#[must_use]
pub fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directions_are_one_long_and_nothing_stays_nothing() {
        assert!((vec3(3.0, 4.0, 12.0).normalized().length() - 1.0).abs() < 1e-6);
        assert_eq!(Vec3::ZERO.normalized(), Vec3::ZERO);
        assert_eq!(vec3(1.0, 0.0, 0.0).cross(Vec3::UP), vec3(0.0, 0.0, 1.0));
        assert_eq!(vec3(1.0, 5.0, 3.0).min(vec3(2.0, 4.0, 3.0)), vec3(1.0, 4.0, 3.0));
        assert_eq!(vec3(1.0, 5.0, 3.0).max(vec3(2.0, 4.0, 3.0)), vec3(2.0, 5.0, 3.0));
        assert_eq!(vec3(1.0, 2.0, 3.0).times(vec3(2.0, 0.5, 1.0)), vec3(2.0, 1.0, 3.0));
        assert_eq!(Vec3::ZERO.mix(vec3(2.0, 4.0, 6.0), 0.5), vec3(1.0, 2.0, 3.0));
    }

    #[test]
    fn a_soft_step_goes_both_ways() {
        assert_eq!(
            (smoothstep(0.0, 1.0, -1.0), smoothstep(0.0, 1.0, 0.5), smoothstep(0.0, 1.0, 2.0)),
            (0.0, 0.5, 1.0)
        );
        assert_eq!((smoothstep(1.0, 0.0, 0.0), smoothstep(1.0, 0.0, 1.0)), (1.0, 0.0));
        assert_eq!(mix(2.0, 4.0, 0.5), 3.0);
    }
}
