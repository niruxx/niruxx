//! Vesper's fonts: picking a face for a character, and shaping runs of cells.

use flamenco_ui::text::{Faces, Glyph, Raster, Shaping};
pub use flamenco_ui::text::Image;
use fontdb::{Database, Family, Query, Weight, ID};
use std::collections::HashMap;
use std::sync::Arc;

/// Cell measurements, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub width: f32,
    pub height: f32,
    pub ascent: f32,
    pub stroke: f32,
}

#[derive(Clone, Copy)]
pub struct Positioned {
    pub glyph: Glyph,
    pub x: f32,
    pub y: f32,
}
type RunCache = HashMap<(String, bool, bool), Arc<[Positioned]>>;
pub struct Fonts {
    runs: RunCache,
    picks: HashMap<(char, bool, bool), Glyph>,
    /// The terminal's, not the interface's
    mono: bool,
    /// Weights for regular and bold
    weights: [u16; 2],
    advances: HashMap<(char, bool), f32>,
    faces: Faces,
    /// regular, bold, italic, bold italic
    styles: [ID; 4],
    px: f32,
    pub metrics: Metrics,
}

impl Fonts {
    /// The terminal's font, and the one for the title bar and tabs.
    pub fn pair(mono: &str, ui: &str) -> Result<(Self, Self), String> {
        let mut db = Database::new();
        db.load_system_fonts();
        let ui = Self::new(false, db.clone(), ui, [500, 650])?;
        Ok((Self::new(true, db, mono, [400, 700])?, ui))
    }

    fn new(mono: bool, db: Database, family: &str, weights: [u16; 2]) -> Result<Self, String> {
        let generic = if mono { Family::Monospace } else { Family::SansSerif };
        let find = |bold: bool, italic: bool| {
            let (own, fallback) = ([Family::Name(family)], [generic]);
            let q = |families| Query {
                families,
                weight: if bold { Weight::BOLD } else { Weight::NORMAL },
                style: if italic { fontdb::Style::Italic } else { fontdb::Style::Normal },
                ..Query::default()
            };
            db.query(&q(&own)).or_else(|| db.query(&q(&fallback))).or_else(|| db.faces().find(|f| !mono || f.monospaced).map(|f| f.id))
        };
        let regular = find(false, false).ok_or("no usable font is installed")?;
        if !db.face(regular).is_some_and(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(family))) {
            eprintln!("vesper: font \"{family}\" not found, using another one");
        }
        let or = |id: Option<ID>| id.unwrap_or(regular);
        let styles = [regular, or(find(true, false)), or(find(false, true)), or(find(true, true))];
        Ok(Self {
            mono,
            weights,
            runs: HashMap::new(),
            picks: HashMap::new(),
            advances: HashMap::new(),
            faces: Faces::new(db, None),
            styles,
            px: 0.0,
            metrics: Metrics { width: 1.0, height: 1.0, ascent: 1.0, stroke: 1.0 },
        })
    }

    /// Use another family, keeping the size. The old one stays if this fails.
    pub fn set_family(&mut self, family: &str) -> Result<(), String> {
        let mut new = Self::new(self.mono, self.faces.db().clone(), family, self.weights)?;
        new.set_size(self.px)?;
        *self = new;
        Ok(())
    }

    pub fn configure(&mut self, font: &crate::config::Font) {
        let find = |name: &str, bold: bool, italic: bool| {
            self.faces.db().query(&Query {
                families: &[Family::Name(name)],
                weight: if bold { Weight::BOLD } else { Weight::NORMAL },
                style: if italic { fontdb::Style::Italic } else { fontdb::Style::Normal },
                ..Query::default()
            })
        };
        for (i, name) in [
            (1, &font.bold_family),
            (2, &font.italic_family),
            (3, if font.italic_family.is_empty() { &font.bold_family } else { &font.italic_family }),
        ] {
            if !name.is_empty() {
                if let Some(id) = find(name, i & 1 != 0, i & 2 != 0) {
                    self.styles[i] = id;
                }
            }
        }
        let fallback = font.fallback.iter().filter_map(|n| find(n, false, false)).collect();
        self.faces.prefer(fallback);
        self.picks.clear();
        self.runs.clear();
        self.advances.clear();
    }

    /// Installed families fit for a terminal
    pub fn monospaced(&self) -> Vec<String> {
        let mut all: Vec<_> = self
            .faces
            .db()
            .faces()
            .filter(|f| f.monospaced && f.style == fontdb::Style::Normal)
            .filter_map(|f| Some((f.families.first()?.0.clone(), f.id)))
            .collect();
        all.sort_by_key(|(name, _)| name.to_lowercase());
        all.dedup_by(|a, b| a.0 == b.0);
        all.retain(|(_, id)| self.faces.has(*id, 'a')); // not the ones with only symbols
        all.into_iter().map(|(name, _)| name).collect()
    }

    pub fn set_size(&mut self, px: f32) -> Result<(), String> {
        self.px = px;
        self.advances.clear();
        self.runs.clear();
        self.picks.clear();
        let m = self.faces.measure(self.styles[0], px)?;
        self.metrics = Metrics {
            width: m.advance.round().max(1.0),
            height: (m.ascent + m.descent + m.leading).ceil().max(1.0),
            ascent: (m.ascent + m.leading / 2.0).round(),
            stroke: m.stroke.round().max(1.0),
        };
        Ok(())
    }

    fn sized(&self, face: ID, id: u16, bold: bool) -> Glyph {
        Glyph { face, id, weight: self.weights[bold as usize], size: (self.px * 64.0).round() as u32, shift: 0, fill: false }
    }

    /// The glyph for a character.
    pub fn pick(&mut self, c: char, bold: bool, italic: bool) -> Glyph {
        if let Some(g) = self.picks.get(&(c, bold, italic)) {
            return *g;
        }
        let (face, id) = self.faces.find(c, self.styles[bold as usize + 2 * italic as usize]);
        let g = self.sized(face, id, bold);
        self.picks.insert((c, bold, italic), g);
        g
    }

    /// How far a character moves the pen, for text that isn't on the grid.
    pub fn advance(&mut self, c: char, bold: bool) -> f32 {
        if let Some(a) = self.advances.get(&(c, bold)) {
            return *a;
        }
        let g = self.pick(c, bold, false);
        let a = self.faces.advance(g.face, g.id, self.px, g.weight);
        self.advances.insert((c, bold), a);
        a
    }

    /// Map cluster byte offsets back to terminal columns, preserving grid alignment.
    pub fn shape(&mut self, text: String, columns: &[(usize, usize)], bold: bool, italic: bool) -> Arc<[Positioned]> {
        use swash::text::{Codepoint, Script};
        let key = (text, bold, italic);
        if let Some(run) = self.runs.get(&key) {
            return run.clone();
        }
        let text = &key.0;
        let mut glyphs = Vec::new();
        let mut start = 0;
        while start < text.len() {
            let c = text[start..].chars().next().unwrap();
            let id = self.pick(c, bold, italic).face;
            let mut script = c.script();
            let mut end = text.len();
            for (i, ch) in text[start..].char_indices().skip(1) {
                if matches!(ch, '\u{200d}' | '\u{fe0f}' | '\u{fe0e}') || ch.script() == Script::Inherited {
                    continue;
                }
                if self.pick(ch, bold, italic).face != id {
                    end = start + i;
                    break;
                }
                if script == Script::Common {
                    script = ch.script();
                }
                if ch.script() != Script::Common && ch.script() != script {
                    end = start + i;
                    break;
                }
            }
            let how = Shaping { px: self.px, weight: self.weights[bold as usize], script, features: &[("liga", 1), ("calt", 1)] };
            let base = self.sized(id, 0, bold);
            let width = self.metrics.width;
            self.faces.shape(id, &text[start..end], &how, |cluster| {
                let byte = start + cluster.source.start as usize;
                let i = columns.partition_point(|(offset, _)| *offset <= byte).saturating_sub(1);
                let mut x = columns[i].1 as f32 * width;
                for g in cluster.glyphs {
                    glyphs.push(Positioned { glyph: Glyph { id: g.id, ..base }, x: x + g.x, y: -g.y });
                    x += g.advance;
                }
            });
            start = end;
        }
        let glyphs: Arc<[Positioned]> = glyphs.into();
        if self.runs.len() >= 2048 {
            self.runs.clear();
        }
        if key.0.len() <= 1024 {
            self.runs.insert(key, glyphs.clone());
        }
        glyphs
    }
}

impl Raster for Fonts {
    fn render(&mut self, g: Glyph) -> Option<Image> {
        self.faces.render(g)
    }
}
