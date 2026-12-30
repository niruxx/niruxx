//! Motion: numbers that move over time, with the shell's curves.

use std::time::{Duration, Instant};

/// The two handles of a CSS-style cubic Bézier.
pub type Curve = [f32; 4];

/// The shell's motion styles, with the curves from its Theme.qml.
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    Expressive,
    Smooth,
    Snappy,
    Minimal,
}

impl Style {
    pub fn named(name: &str) -> Self {
        match name {
            "smooth" => Self::Smooth,
            "snappy" => Self::Snappy,
            "minimal" => Self::Minimal,
            _ => Self::Expressive,
        }
    }

    /// Snappy and minimal also shorten everything a bit.
    pub fn pace(self) -> f32 {
        match self {
            Self::Snappy => 0.7,
            Self::Minimal => 0.85,
            _ => 1.0,
        }
    }

    /// For things that travel or change color.
    pub fn standard(self) -> Curve {
        if self == Self::Snappy { [0.2, 0.0, 0.0, 1.0] } else { [0.3, 0.0, 0.2, 1.0] }
    }

    /// For things that appear or follow.
    pub fn decel(self) -> Curve {
        if self == Self::Snappy { [0.12, 0.45, 0.18, 1.0] } else { [0.24, 0.08, 0.24, 1.0] }
    }

    /// For things that leave.
    pub fn accel(self) -> Curve {
        if self == Self::Snappy { [0.3, 0.0, 0.8, 0.15] } else { [0.36, 0.0, 0.62, 1.0] }
    }

    /// Goes a little too far and settles, in the expressive style. `strength` is from 0 to 1.
    pub fn spring(self, strength: f32) -> Curve {
        match self {
            Self::Expressive => [0.24, 0.2, 0.2, 1.0 + 0.28 * strength],
            Self::Snappy => [0.1, 0.6, 0.2, 1.0],
            _ => self.decel(),
        }
    }
}

/// The curve's height at the point where it's `t` across.
pub fn ease(c: Curve, t: f32) -> f32 {
    if t <= 0.0 || t >= 1.0 {
        return t.clamp(0.0, 1.0);
    }
    let at = |a: f32, b: f32, s: f32| {
        let r = 1.0 - s;
        3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..20 {
        let mid = (lo + hi) / 2.0;
        if at(c[0], c[2], mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(c[1], c[3], (lo + hi) / 2.0)
}

/// A number on its way somewhere. Changing course starts from wherever it is now.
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
        now < self.start + self.length
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    /// Head for `to` from wherever it is now. Asking for the same target again changes nothing.
    pub fn go(&mut self, to: f32, now: Instant, length: Duration, curve: Curve) {
        if to != self.to {
            *self = Self { from: self.get(now), to, start: now, length, curve };
        }
    }

    /// The same, with the length in milliseconds.
    pub fn to(&mut self, to: f32, now: Instant, (ms, curve): (f32, Curve)) {
        self.go(to, now, Duration::from_secs_f32(ms.max(0.0) / 1000.0), curve);
    }

    pub fn jump(&mut self, to: f32) {
        *self = Self::new(to);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves() {
        assert!((ease([0.0, 0.0, 1.0, 1.0], 0.5) - 0.5).abs() < 0.001);
        let peak = |s: Style| (0..=100).map(|i| ease(s.spring(0.65), i as f32 / 100.0)).fold(0.0, f32::max);
        assert!(peak(Style::Expressive) > 1.01, "springs overshoot");
        assert!(peak(Style::Smooth) <= 1.001);
        assert_eq!(ease(Style::Expressive.spring(0.65), 1.0), 1.0);
    }

    #[test]
    fn retargets_from_where_it_is() {
        let t = Instant::now();
        let mut a = Anim::new(0.0);
        a.to(10.0, t, (100.0, [0.0, 0.0, 1.0, 1.0]));
        let mid = t + Duration::from_millis(50);
        assert!(a.active(mid) && (a.get(mid) - 5.0).abs() < 0.1);
        a.to(0.0, mid, (100.0, [0.0, 0.0, 1.0, 1.0]));
        assert!((a.get(mid) - 5.0).abs() < 0.1);
        assert_eq!(a.get(mid + Duration::from_millis(100)), 0.0);
    }
}
