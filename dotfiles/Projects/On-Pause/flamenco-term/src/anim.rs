//! Motion: values that move over time, with the feel of Flamenco Shell's own curves.

pub use flamenco_ui::anim::{Anim, Style};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// Eases out: things that appear, fade or follow.
    Decel,
    /// Eases in and out: things that travel.
    Standard,
    /// Goes a little too far and settles.
    Spring,
}

#[derive(Clone, Copy, Debug)]
pub struct Motion {
    pub style: Style,
    pub speed: f32,
}

impl Motion {
    /// For fades and colors: these stay in the minimal style.
    pub fn fade(&self, ms: f32) -> Duration {
        if self.speed <= 0.0 {
            return Duration::ZERO;
        }
        Duration::from_secs_f32(ms * self.style.pace() / self.speed / 1000.0)
    }

    /// For anything that moves or changes size: off in the minimal style.
    pub fn travel(&self, ms: f32) -> Duration {
        if self.style == Style::Minimal {
            Duration::ZERO
        } else {
            self.fade(ms)
        }
    }

    pub fn curve(&self, c: Curve) -> flamenco_ui::anim::Curve {
        match c {
            Curve::Decel => self.style.decel(),
            Curve::Standard => self.style.standard(),
            Curve::Spring => self.style.spring(0.65),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_zero_and_minimal_do_not_move() {
        assert!(Motion { style: Style::Smooth, speed: 0.0 }.fade(100.0).is_zero());
        let m = Motion { style: Style::Minimal, speed: 1.0 };
        assert!(m.travel(100.0).is_zero() && !m.fade(100.0).is_zero());
    }
}
