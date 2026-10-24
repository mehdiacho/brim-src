//! Damped springs, stepped with semi-implicit Euler at a fixed 250 Hz substep.
//!
//! The model (and the settle thresholds) mirror what the Nusa teardown measured, so the clone
//! animates — and stays awake — the same way. Constants are our own tuning against that table.

/// Physics substep in seconds (250 Hz).
pub const SUBSTEP: f32 = 0.004;
/// Largest frame delta fed to the integrator; longer gaps are treated as 50 ms.
pub const MAX_DT: f32 = 0.05;

const SETTLE_X: f32 = 0.002;
const SETTLE_V: f32 = 0.05;

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub x: f32,
    pub v: f32,
    pub target: f32,
    k: f32,
    c: f32,
}

/// (stiffness, damping) pairs. ζ = c / 2√k.
pub mod preset {
    pub const DEFAULT: (f32, f32) = (230.0, 19.0); // ζ≈0.63, slight overshoot
    pub const FAST: (f32, f32) = (420.0, 26.0); // same feel, quicker
    pub const CRITICAL: (f32, f32) = (420.0, 41.0); // no overshoot
    pub const INTRO: (f32, f32) = (150.0, 17.0);
}

impl Spring {
    pub const fn new(x: f32, (k, c): (f32, f32)) -> Self {
        Self { x, v: 0.0, target: x, k, c }
    }

    pub fn set(&mut self, target: f32) {
        self.target = target;
    }

    /// Jump straight to `x`, at rest there.
    pub fn snap(&mut self, x: f32) {
        self.x = x;
        self.v = 0.0;
        self.target = x;
    }

    pub fn step(&mut self, dt: f32) {
        if self.settled() {
            return;
        }
        self.v += (-self.k * (self.x - self.target) - self.c * self.v) * dt;
        self.x += self.v * dt;
        if self.v.abs() < SETTLE_V && (self.x - self.target).abs() < SETTLE_X {
            self.x = self.target;
            self.v = 0.0;
        }
    }

    pub fn settled(&self) -> bool {
        self.v == 0.0 && self.x == self.target
    }
}

/// Split a frame delta into (substep count, substep length).
pub fn substeps(dt: f32) -> (u32, f32) {
    let dt = dt.clamp(0.0, MAX_DT);
    let n = (dt / SUBSTEP).ceil().max(1.0) as u32;
    (n, dt / n as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settles_on_target() {
        let mut s = Spring::new(0.0, preset::DEFAULT);
        s.set(100.0);
        for _ in 0..2000 {
            s.step(SUBSTEP);
        }
        assert!(s.settled());
        assert_eq!(s.x, 100.0);
    }

    #[test]
    fn default_preset_overshoots_slightly() {
        let mut s = Spring::new(0.0, preset::DEFAULT);
        s.set(1.0);
        let mut peak: f32 = 0.0;
        for _ in 0..2000 {
            s.step(SUBSTEP);
            peak = peak.max(s.x);
        }
        assert!(peak > 1.0 && peak < 1.2, "peak {peak}");
    }

    #[test]
    fn substeps_clamp() {
        assert_eq!(substeps(1.0), (13, MAX_DT / 13.0));
        assert_eq!(substeps(0.0).0, 1);
    }
}
