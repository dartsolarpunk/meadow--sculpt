//! Scene-wide environment for animated simulation: gravity, gusty wind with seeded
//! turbulence, air drag and a ground plane, shared by cloth and hair.
//!
//! The Tessera Projection add-on drove its solvers with one constant wind vector. For
//! animation the wind here varies in time (gusts) and space (turbulence), from smooth value
//! noise keyed by a seed, so the same settings always give the same simulation: a bake can be
//! repeated and a test can compare runs exactly. Value noise with a quintic fade follows
//! Perlin, "Improving Noise" (SIGGRAPH 2002); no noise library is used.

use glam::Vec3;

/// A sphere of wind: full strength within `inner` of `center`, fading smoothly to none at `radius`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindZone {
    pub center: Vec3,
    pub radius: f32,
    /// Fraction of `radius` (0..1) that blows at full strength.
    pub inner: f32,
}

impl WindZone {
    pub fn weight(&self, p: Vec3) -> f32 {
        let r = self.radius.max(1e-6);
        let inner = (self.inner.clamp(0.0, 1.0) * r).min(r - 1e-6);
        let d = p.distance(self.center);
        if d <= inner {
            1.0
        } else if d >= r {
            0.0
        } else {
            let t = (d - inner) / (r - inner);
            1.0 - t * t * (3.0 - 2.0 * t)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wind {
    /// Mean direction (need not be unit length; zero means no wind).
    pub direction: Vec3,
    /// Mean speed in metres per second.
    pub speed: f32,
    /// How much the speed rises and falls over time, 0 (steady) to 1 (gusts from calm to double).
    pub gust: f32,
    /// Gusts per second, roughly.
    pub gust_rate: f32,
    /// Size of the swirls, as a fraction of the mean speed (0 = laminar).
    pub turbulence: f32,
    /// Length (metres) over which the swirls change.
    pub turbulence_scale: f32,
    pub seed: u32,
    pub zone: Option<WindZone>,
}

impl Default for Wind {
    fn default() -> Self {
        Self {
            direction: Vec3::Z,
            speed: 0.0,
            gust: 0.0,
            gust_rate: 0.4,
            turbulence: 0.0,
            turbulence_scale: 0.5,
            seed: 1,
            zone: None,
        }
    }
}

impl Wind {
    pub fn steady(velocity: Vec3) -> Self {
        Self { direction: velocity.normalize_or_zero(), speed: velocity.length(), ..Default::default() }
    }

    /// The mean speed's multiplier at time `t`: `1 ± gust`, never negative.
    pub fn gust_factor(&self, t: f32) -> f32 {
        if self.gust <= 0.0 {
            return 1.0;
        }
        let x = t * self.gust_rate.max(0.0);
        // Two octaves so gusts build and die irregularly.
        let n = 0.7 * noise1(self.seed, x) + 0.3 * noise1(self.seed ^ 0x9e37_79b9, 2.3 * x);
        (1.0 + self.gust.clamp(0.0, 1.0) * n).max(0.0)
    }

    /// Air velocity at `p` and time `t`.
    pub fn at(&self, p: Vec3, t: f32) -> Vec3 {
        let Some(dir) = self.direction.try_normalize() else { return Vec3::ZERO };
        if self.speed <= 0.0 {
            return Vec3::ZERO;
        }
        let zone = self.zone.map_or(1.0, |z| z.weight(p));
        if zone <= 0.0 {
            return Vec3::ZERO;
        }
        let speed = self.speed * self.gust_factor(t);
        let mut v = dir * speed;
        if self.turbulence > 0.0 {
            // The swirl field drifts downwind with the mean flow (frozen turbulence).
            let q = (p - dir * self.speed * t) / self.turbulence_scale.max(1e-4);
            let swirl = Vec3::new(
                noise3(self.seed.wrapping_add(11), q),
                noise3(self.seed.wrapping_add(23), q),
                noise3(self.seed.wrapping_add(37), q),
            );
            v += swirl * self.turbulence * self.speed;
        }
        v * zone
    }
}

/// Everything that acts on simulated objects besides their own material.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Environment {
    /// Acceleration (m/s²).
    pub gravity: Vec3,
    pub wind: Wind,
    /// Linear air drag: the fraction of velocity lost per second (0 = none).
    pub air_drag: f32,
    /// Height of a ground plane along `up`, if any.
    pub ground: Option<f32>,
    pub up: Vec3,
}

impl Default for Environment {
    fn default() -> Self {
        Self { gravity: Vec3::new(0.0, -9.81, 0.0), wind: Wind::default(), air_drag: 0.0, ground: None, up: Vec3::Y }
    }
}

impl Environment {
    /// Air velocity at every point at time `t`, into `out` (resized to fit).
    pub fn wind_field(&self, points: &[Vec3], t: f32, out: &mut Vec<Vec3>) {
        out.clear();
        out.extend(points.iter().map(|p| self.wind.at(*p, t)));
    }
}

fn hash(seed: u32, x: i32, y: i32, z: i32) -> f32 {
    let mut h = seed.wrapping_mul(0x27d4_eb2d)
        ^ (x as u32).wrapping_mul(0x85eb_ca6b)
        ^ (y as u32).wrapping_mul(0xc2b2_ae35)
        ^ (z as u32).wrapping_mul(0x1656_67b1);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    (h as f32 / u32::MAX as f32) * 2.0 - 1.0
}

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Smooth value noise in `-1..=1`.
pub fn noise1(seed: u32, x: f32) -> f32 {
    let i = x.floor();
    let t = fade(x - i);
    let i = i as i32;
    let a = hash(seed, i, 0, 0);
    let b = hash(seed, i + 1, 0, 0);
    a + (b - a) * t
}

/// Smooth 3D value noise in `-1..=1`.
pub fn noise3(seed: u32, p: Vec3) -> f32 {
    let f = p.floor();
    let t = p - f;
    let (u, v, w) = (fade(t.x), fade(t.y), fade(t.z));
    let (x, y, z) = (f.x as i32, f.y as i32, f.z as i32);
    let c = |dx, dy, dz| hash(seed, x + dx, y + dy, z + dz);
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = lerp(c(0, 0, 0), c(1, 0, 0), u);
    let x10 = lerp(c(0, 1, 0), c(1, 1, 0), u);
    let x01 = lerp(c(0, 0, 1), c(1, 0, 1), u);
    let x11 = lerp(c(0, 1, 1), c(1, 1, 1), u);
    lerp(lerp(x00, x10, v), lerp(x01, x11, v), w)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gusty(seed: u32) -> Wind {
        Wind {
            direction: Vec3::X,
            speed: 4.0,
            gust: 0.6,
            turbulence: 0.3,
            turbulence_scale: 0.5,
            seed,
            ..Default::default()
        }
    }

    #[test]
    fn wind_is_repeatable_for_a_seed_and_differs_between_seeds() {
        let a = gusty(7);
        let b = gusty(7);
        let c = gusty(8);
        let mut differs = false;
        for i in 0..200 {
            let t = i as f32 * 0.05;
            let p = Vec3::new(i as f32 * 0.03, 0.2, -0.1);
            assert_eq!(a.at(p, t), b.at(p, t), "same seed, same wind");
            differs |= a.at(p, t).distance(c.at(p, t)) > 1e-3;
        }
        assert!(differs, "another seed gives other gusts");
    }

    #[test]
    fn gusts_vary_but_average_near_the_mean_speed() {
        let w = gusty(3);
        let samples: Vec<f32> = (0..2000).map(|i| w.gust_factor(i as f32 * 0.05)).collect();
        let mean = samples.iter().sum::<f32>() / samples.len() as f32;
        let (lo, hi) = samples.iter().fold((f32::MAX, f32::MIN), |(l, h), s| (l.min(*s), h.max(*s)));
        assert!((mean - 1.0).abs() < 0.15, "mean factor {mean}");
        assert!(hi - lo > 0.4, "gusts rise and fall: {lo}..{hi}");
        assert!(lo >= 0.0);
        // Smooth: consecutive 1/60 s samples change little.
        for i in 0..600 {
            let t = i as f32 / 60.0;
            assert!((w.gust_factor(t + 1.0 / 60.0) - w.gust_factor(t)).abs() < 0.08);
        }
    }

    #[test]
    fn steady_wind_without_gusts_or_turbulence_is_constant() {
        let w = Wind::steady(Vec3::new(0.0, 0.0, 3.0));
        assert_eq!(w.at(Vec3::ZERO, 0.0), Vec3::new(0.0, 0.0, 3.0));
        assert_eq!(w.at(Vec3::splat(5.0), 9.0), Vec3::new(0.0, 0.0, 3.0));
        assert_eq!(Wind::default().at(Vec3::ZERO, 1.0), Vec3::ZERO);
    }

    #[test]
    fn a_wind_zone_fades_out_with_distance() {
        let mut w = Wind::steady(Vec3::X * 2.0);
        w.zone = Some(WindZone { center: Vec3::ZERO, radius: 2.0, inner: 0.5 });
        assert_eq!(w.at(Vec3::new(0.5, 0.0, 0.0), 0.0), Vec3::X * 2.0);
        let mid = w.at(Vec3::new(1.5, 0.0, 0.0), 0.0).x;
        assert!(mid > 0.0 && mid < 2.0, "{mid}");
        assert_eq!(w.at(Vec3::new(3.0, 0.0, 0.0), 0.0), Vec3::ZERO);
    }

    #[test]
    fn noise_stays_in_range() {
        for i in 0..1000 {
            let p = Vec3::new(i as f32 * 0.37, i as f32 * -0.21, i as f32 * 0.11);
            let n = noise3(5, p);
            assert!((-1.0..=1.0).contains(&n));
            assert!((-1.0..=1.0).contains(&noise1(5, p.x)));
        }
    }
}
