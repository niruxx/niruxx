//! Letters in cells, on top of the drawing Vesper shares with Quill.

use crate::text::{Fonts, Positioned};
pub use flamenco_ui::render::{Look, Renderer, EVERYWHERE};
use flamenco_ui::Rgb;

/// How a letter looks
#[derive(Clone, Copy)]
pub struct Ink {
    pub bold: bool,
    pub italic: bool,
    pub color: Rgb,
    pub alpha: f32,
}

pub trait Letters {
    /// `x` is the cell's left edge, `baseline` where the letters stand.
    fn letter(&mut self, fonts: &mut Fonts, c: char, x: f32, baseline: f32, ink: Ink);
    /// An accent, centered on `center`: fonts disagree on where a lone one goes.
    fn mark(&mut self, fonts: &mut Fonts, c: char, center: f32, baseline: f32, ink: Ink);
    fn run(&mut self, fonts: &mut Fonts, glyphs: &[Positioned], origin: (f32, f32), ink: Ink);
}

impl Letters for Renderer {
    fn letter(&mut self, fonts: &mut Fonts, c: char, x: f32, baseline: f32, ink: Ink) {
        let g = fonts.pick(c, ink.bold, ink.italic);
        if let Some(s) = self.slot(fonts, g) {
            self.image(s, x + s.left, baseline - s.top, ink.color, ink.alpha);
        }
    }

    fn mark(&mut self, fonts: &mut Fonts, c: char, center: f32, baseline: f32, ink: Ink) {
        let g = fonts.pick(c, ink.bold, ink.italic);
        if let Some(s) = self.slot(fonts, g) {
            self.image(s, center - s.w / 2.0, baseline - s.top, ink.color, ink.alpha);
        }
    }

    fn run(&mut self, fonts: &mut Fonts, glyphs: &[Positioned], origin: (f32, f32), ink: Ink) {
        for g in glyphs {
            if let Some(s) = self.slot(fonts, g.glyph) {
                self.image(s, origin.0 + g.x + s.left, origin.1 + g.y - s.top, ink.color, ink.alpha);
            }
        }
    }
}
