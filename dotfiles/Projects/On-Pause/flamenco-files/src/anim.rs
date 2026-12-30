//! Animated numbers, with the shell's curves and durations.

use std::time::{Duration, Instant};

pub type Curve = [f32; 4];

/// A CSS-style cubic Bézier: y at the point where x is `t`.
pub fn ease(c: Curve, t: f32) -> f32 {
    if t <= 0.0 || t >= 1.0 {
        return t.clamp(0.0, 1.0);
    }
    let at = |a: f32, b: f32, s: f32| {
        let r = 1.0 - s;
        3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..18 {
        let mid = (lo + hi) / 2.0;
        if at(c[0], c[2], mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(c[1], c[3], (lo + hi) / 2.0)
}

#[derive(Clone, Copy, Debug)]
pub struct Anim {
    from: f32,
    to: f32,
    start: Instant,
    length: Duration,
    curve: Curve,
}

impl Anim {
    pub fn new(v: f32) -> Self {
        Self { from: v, to: v, start: Instant::now(), length: Duration::ZERO, curve: [0.0, 0.0, 1.0, 1.0] }
    }

    pub fn get(&self, now: Instant) -> f32 {
        if !self.active(now) {
            return self.to;
        }
        let t = now.saturating_duration_since(self.start).as_secs_f32() / self.length.as_secs_f32();
        self.from + (self.to - self.from) * ease(self.curve, t)
    }

    pub fn active(&self, now: Instant) -> bool {
        // a value made during a frame starts after that frame's `now`, but isn't moving
        !self.length.is_zero() && now < self.start + self.length
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    /// Head for `to` from wherever it is now. Asking for the same target again changes nothing.
    pub fn to(&mut self, to: f32, now: Instant, (ms, curve): (f32, Curve)) {
        if to != self.to {
            let from = self.get(now);
            *self = Self { from, to, start: now, length: Duration::from_secs_f32(ms.max(0.0) / 1000.0), curve };
        }
    }

    pub fn jump(&mut self, to: f32) {
        *self = Self::new(to);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_ones_stand_still() {
        let before = Instant::now();
        assert!(!Anim::new(1.0).active(before));
    }

    #[test]
    fn curves() {
        assert!((ease([0.0, 0.0, 1.0, 1.0], 0.5) - 0.5).abs() < 0.001);
        assert!(ease([0.24, 0.2, 0.2, 1.18], 0.8) > 1.0, "springs overshoot");
        assert_eq!(ease([0.24, 0.2, 0.2, 1.18], 1.0), 1.0);
    }

    #[test]
    fn retargets_from_where_it_is() {
        let t = Instant::now();
        let mut a = Anim::new(0.0);
        a.to(10.0, t, (100.0, [0.0, 0.0, 1.0, 1.0]));
        let mid = t + Duration::from_millis(50);
        assert!((a.get(mid) - 5.0).abs() < 0.1);
        a.to(0.0, mid, (100.0, [0.0, 0.0, 1.0, 1.0]));
        assert!((a.get(mid) - 5.0).abs() < 0.1);
        assert_eq!(a.get(mid + Duration::from_millis(100)), 0.0);
    }
}
