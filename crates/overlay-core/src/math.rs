use std::ops::{Add, Div, Mul, Neg, Sub};

/// A critically-dampable spring, stepped once per frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spring {
    pub x: f64,
    pub v: f64,
}

impl Spring {
    pub const fn new(x: f64) -> Spring {
        Spring { x, v: 0.0 }
    }

    pub fn step(&mut self, target: f64, dt: f64, omega: f64, damping: f64) {
        // Explicit steps go unstable once omega·dt gets large (a stiff spring on a slow frame): substep.
        let n = ((omega * dt / 0.2).ceil() as i64).max(1);
        let h = dt / n as f64;
        for _ in 0..n {
            let a = omega * omega * (target - self.x) - 2.0 * damping * omega * self.v;
            self.v += a * h;
            self.x += self.v * h;
        }
    }

    /// `step` with critical damping.
    pub fn step1(&mut self, target: f64, dt: f64, omega: f64) {
        self.step(target, dt, omega, 1.0)
    }
}

/// Small deterministic RNG for stable hand-drawn details.
#[derive(Clone, Copy, Debug)]
pub struct SplitMix {
    pub state: u64,
}

impl SplitMix {
    pub const fn new(seed: u64) -> SplitMix {
        SplitMix { state: seed }
    }

    /// 0..1.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> f64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }
}

pub fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// IEEE remainder, like Swift's `remainder(_:_:)`: the result lies in -y/2...y/2.
pub fn remainder(x: f64, y: f64) -> f64 {
    x - (x / y).round_ties_even() * y
}

/// "3:07"
pub fn clock(s: f64) -> String {
    let v = s.floor().max(0.0) as i64;
    format!("{}:{:02}", v / 60, v % 60)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

pub const fn v3(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3 { x, y, z }
}

impl Vec3 {
    pub fn dot(self, o: Vec3) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn length(self) -> f64 {
        self.dot(self).sqrt()
    }
    pub fn normalized(self) -> Vec3 {
        self / self.length()
    }
    pub fn mix(self, o: Vec3, t: f64) -> Vec3 {
        self + (o - self) * t
    }
}

impl Add for Vec3 {
    type Output = Vec3;
    fn add(self, o: Vec3) -> Vec3 {
        v3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Sub for Vec3 {
    type Output = Vec3;
    fn sub(self, o: Vec3) -> Vec3 {
        v3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f64> for Vec3 {
    type Output = Vec3;
    fn mul(self, k: f64) -> Vec3 {
        v3(self.x * k, self.y * k, self.z * k)
    }
}
impl Div<f64> for Vec3 {
    type Output = Vec3;
    fn div(self, k: f64) -> Vec3 {
        v3(self.x / k, self.y / k, self.z / k)
    }
}
impl Neg for Vec3 {
    type Output = Vec3;
    fn neg(self) -> Vec3 {
        v3(-self.x, -self.y, -self.z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remainder_matches_ieee() {
        assert!((remainder(3.5, 2.0) - (-0.5)).abs() < 1e-12);
        assert!((remainder(-3.5, 2.0) - 0.5).abs() < 1e-12);
        assert!((remainder(0.3, 2.0 * std::f64::consts::PI) - 0.3).abs() < 1e-12);
    }

    #[test]
    fn clock_formats() {
        assert_eq!(clock(187.9), "3:07");
        assert_eq!(clock(-4.0), "0:00");
    }

    #[test]
    fn spring_settles() {
        let mut s = Spring::new(0.0);
        for _ in 0..600 {
            s.step1(1.0, 1.0 / 60.0, 10.0);
        }
        assert!((s.x - 1.0).abs() < 1e-6);
    }
}
