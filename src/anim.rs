//! Animation primitives: springs, monotone interpolation and particles.

/// Critically damped spring: follows a target without overshooting.
#[derive(Clone, Copy, Debug, Default)]
pub struct Spring {
    pub value: f32,
    velocity: f32,
    pub target: f32,
}

impl Spring {
    pub fn new(value: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
            target: value,
        }
    }

    /// Advance by `dt` seconds. `stiffness` is the angular frequency in rad/s.
    pub fn step(&mut self, dt: f32, stiffness: f32) {
        // Closed-form solution, so large frame times stay stable.
        let x = self.value - self.target;
        let decay = (-stiffness * dt).exp();
        let c = self.velocity + stiffness * x;
        self.value = self.target + (x + c * dt) * decay;
        self.velocity = (self.velocity - stiffness * c * dt) * decay;
    }

    pub fn snap(&mut self) {
        self.value = self.target;
        self.velocity = 0.0;
    }
}

/// Catmull-Rom interpolation between `p1` and `p2`, clamped to that segment.
pub fn smooth(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    let v = 0.5
        * (2.0 * p1
            + (p2 - p0) * t
            + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
            + (3.0 * p1 - p0 - 3.0 * p2 + p3) * t3);
    v.clamp(p1.min(p2), p1.max(p2))
}

/// Small deterministic pseudo random generator (xorshift), enough for sparks.
#[derive(Clone, Debug)]
pub struct Rng(u32);

impl Default for Rng {
    fn default() -> Self {
        Self(0x9E37_79B9)
    }
}

impl Rng {
    /// Next value in `0.0..1.0`.
    pub fn next_f32(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
}

/// A spark in normalised panel space: x and y in `0.0..=1.0`, y grows upwards.
#[derive(Clone, Copy, Debug)]
pub struct Particle {
    pub x: f32,
    pub y: f32,
    vx: f32,
    vy: f32,
    pub life: f32,
    pub heat: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Particles {
    pub items: Vec<Particle>,
    rng: Rng,
}

impl Particles {
    const MAX: usize = 240;

    pub fn burst(&mut self, x: f32, y: f32, count: usize, heat: f32) {
        for _ in 0..count {
            if self.items.len() >= Self::MAX {
                break;
            }
            let p = Particle {
                x: x - self.rng.next_f32() * 0.04,
                y,
                vx: (self.rng.next_f32() - 0.7) * 0.16,
                vy: 0.15 + self.rng.next_f32() * 0.45,
                life: 0.6 + self.rng.next_f32() * 0.4,
                heat,
            };
            self.items.push(p);
        }
    }

    pub fn step(&mut self, dt: f32) {
        for p in &mut self.items {
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            p.vy -= 0.35 * dt;
            p.life -= dt * 0.9;
        }
        self.items
            .retain(|p| p.life > 0.0 && (0.0..=1.0).contains(&p.x) && p.y >= 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_reaches_target_without_overshoot() {
        let mut s = Spring::new(0.0);
        s.target = 100.0;
        for _ in 0..240 {
            s.step(1.0 / 60.0, 8.0);
            assert!(s.value <= 100.001, "overshoot: {}", s.value);
        }
        assert!((s.value - 100.0).abs() < 0.01);
    }

    #[test]
    fn spring_survives_a_long_frame() {
        let mut s = Spring::new(0.0);
        s.target = 1.0;
        s.step(30.0, 12.0);
        assert!((s.value - 1.0).abs() < 1e-3);
    }

    #[test]
    fn smoothing_stays_inside_segment() {
        for i in 0..=10 {
            let v = smooth(0.0, 10.0, 90.0, 0.0, i as f32 / 10.0);
            assert!((10.0..=90.0).contains(&v));
        }
        assert_eq!(smooth(1.0, 2.0, 3.0, 4.0, 0.0), 2.0);
        assert_eq!(smooth(1.0, 2.0, 3.0, 4.0, 1.0), 3.0);
    }

    #[test]
    fn particles_die_and_are_capped() {
        let mut p = Particles::default();
        p.burst(0.5, 0.5, 10_000, 1.0);
        assert_eq!(p.items.len(), Particles::MAX);
        for _ in 0..200 {
            p.step(1.0 / 60.0);
        }
        assert!(p.items.is_empty());
    }
}
