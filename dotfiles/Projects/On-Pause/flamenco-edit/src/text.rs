//! Quill's fonts: the interface's, the code's, the icons and a few drawings.

use flamenco_ui::text::{Faces, Raster, Shaping};
pub use flamenco_ui::text::{Glyph, Image};
use fontdb::{Database, Family, Query, Source as FontSource, Weight, ID};
use std::collections::HashMap;
use std::sync::Arc;
use swash::text::Script;
use swash::zeno::{Command, Mask, Transform};
use swash::GlyphId;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub width: f32,
    pub height: f32,
    pub ascent: f32,
}

type Run = (Vec<(ID, GlyphId, f32)>, f32);

pub struct Fonts {
    faces: Faces,
    ui: ID,
    mono: ID,
    icons: ID,
    runs: HashMap<(String, u32, u16), Run>,
    mono_px: f32,
    pub metrics: Metrics,
    /// the code font's exact advance and ascent, for a size of 1
    pub ratio: (f32, f32),
}

/// The feather, on a 24 x 24 grid: the vane with its shaft, then the slit cut into it.
const LOGO: [&str; 3] = [
    "M21 3C12 3 6 7.5 5.5 16.2L2.4 20.6A.9 .9 0 0 0 3.9 21.6L6.8 17.4C13.5 17.2 19 13 21 3Z",
    "M6.2 17.1C8.6 13.2 11.6 10.2 16.4 7.2L16.8 7.8C12.3 10.9 9.4 13.8 7 17.4Z",
    // a bookmark
    "M8 3H16A2 2 0 0 1 18 5V21L12 17.5L6 21V5A2 2 0 0 1 8 3Z",
];
const LOGO_ID: GlyphId = GlyphId::MAX - 2;

const SANS: &[u8] = include_bytes!("../data/fonts/GoogleSansFlex.ttf");
const CODE: &[u8] = include_bytes!("../data/fonts/GoogleSansCode.ttf");
const ICONS: &[u8] = include_bytes!("../data/fonts/MaterialSymbolsRounded.ttf");

impl Fonts {
    pub fn new(ui: &str, mono: &str) -> Result<Self, String> {
        let mut db = Database::new();
        db.load_system_fonts();
        let mut own = |data: &'static [u8]| {
            let ids = db.load_font_source(FontSource::Binary(Arc::new(data)));
            ids.first().copied().ok_or("a built-in font can't be read")
        };
        let (own_ui, own_mono, icons) = (own(SANS)?, own(CODE)?, own(ICONS)?);
        let mut fonts = Self {
            faces: Faces::new(db, Some(icons)),
            ui: own_ui,
            mono: own_mono,
            icons,
            runs: HashMap::new(),
            mono_px: 0.0,
            metrics: Metrics { width: 1.0, height: 1.0, ascent: 1.0 },
            ratio: (0.6, 1.0),
        };
        fonts.set_families(ui, mono, (own_ui, own_mono));
        Ok(fonts)
    }

    fn set_families(&mut self, ui: &str, mono: &str, own: (ID, ID)) {
        let find = |name: &str, own: ID| {
            let q = Query { families: &[Family::Name(name)], weight: Weight::NORMAL, ..Query::default() };
            self.faces.db().query(&q).unwrap_or_else(|| {
                if !name.starts_with("Google Sans") {
                    eprintln!("flamenco-edit: font \"{name}\" not found, using the built-in one");
                }
                own
            })
        };
        (self.ui, self.mono) = (find(ui, own.0), find(mono, own.1));
    }

    pub fn set_mono_size(&mut self, px: f32) -> Result<(), String> {
        self.mono_px = px;
        let m = self.faces.measure(self.mono, px)?;
        // room to breathe between lines
        let height = ((m.ascent + m.descent) * 1.36).round().max(1.0);
        self.metrics = Metrics {
            width: m.advance.round().max(1.0),
            height,
            ascent: ((height - m.ascent - m.descent) / 2.0 + m.ascent).round(),
        };
        self.ratio = (m.advance / px, m.ascent / px);
        Ok(())
    }

    pub fn code(&mut self, c: char, bold: bool) -> Glyph {
        let (face, id) = self.faces.find(c, self.mono);
        Glyph { face, id, weight: if bold { 700 } else { 400 }, size: (self.mono_px * 64.0) as u32, shift: 0, fill: false }
    }

    pub fn icon(&mut self, c: char, px: f32, fill: bool) -> Glyph {
        let id = self.faces.map(self.icons, c);
        Glyph { face: self.icons, id, weight: 500, size: (px * 64.0) as u32, shift: 0, fill }
    }

    pub fn drawing(&self, n: u16, px: f32) -> Glyph {
        Glyph { face: self.icons, id: LOGO_ID + n, weight: 0, size: (px * 64.0) as u32, shift: 0, fill: false }
    }

    /// Glyphs and where they go, and the width of it all.
    pub fn shape(&mut self, text: &str, px: f32, weight: u16) -> &Run {
        let key = (text.to_owned(), (px * 64.0) as u32, weight);
        if !self.runs.contains_key(&key) {
            if self.runs.len() > 2000 {
                self.runs.clear();
            }
            let run = self.shape_new(text, px, weight);
            self.runs.insert(key.clone(), run);
        }
        &self.runs[&key]
    }

    fn shape_new(&mut self, text: &str, px: f32, weight: u16) -> Run {
        let faces: Vec<_> = text.chars().map(|c| self.faces.find(c, self.ui).0).collect();
        let (mut out, mut x) = (Vec::new(), 0.0);
        let mut chars = text.char_indices().zip(faces).peekable();
        while let Some(((start, _), id)) = chars.next() {
            while chars.peek().is_some_and(|(_, next)| *next == id) {
                chars.next();
            }
            let end = chars.peek().map_or(text.len(), |((i, _), _)| *i);
            let how = Shaping { px, weight, script: Script::Latin, features: &[] };
            self.faces.shape(id, &text[start..end], &how, |cluster| {
                for g in cluster.glyphs {
                    out.push((id, g.id, x + g.x));
                    x += g.advance;
                }
            });
        }
        (out, x)
    }

    /// A code glyph as curves, y up, 1000 units to its size. None for pictures like emoji.
    pub fn outline(&mut self, c: char, bold: bool) -> Option<Vec<Command>> {
        let (face, id) = self.faces.find(c, self.mono);
        self.faces.outline(face, id, if bold { 700 } else { 400 })
    }
}

impl Raster for Fonts {
    fn render(&mut self, g: Glyph) -> Option<Image> {
        if g.id >= LOGO_ID && g.face == self.icons {
            let scale = g.size as f32 / 64.0 / 24.0;
            let (mask, p) = Mask::new(LOGO[(g.id - LOGO_ID) as usize]).transform(Some(Transform::scale(scale, scale))).render();
            let pixels = mask.iter().flat_map(|a| [255, 255, 255, *a]).collect();
            // zeno's rows go down here, as the path does
            return Some(Image { left: p.left, top: -p.top, width: p.width, height: p.height, pixels, color: false });
        }
        self.faces.render(g)
    }
}
