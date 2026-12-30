//! Fonts: finding characters in them, shaping, and turning glyphs into images.

use fontdb::{Database, ID};
use std::collections::HashMap;
use std::sync::Arc;
use swash::scale::{image::Content, Render, ScaleContext, Source, StrikeWith};
use swash::shape::{cluster::GlyphCluster, Direction, ShapeContext};
use swash::text::Script;
use swash::zeno::{Command, Format, PathData, Vector};
use swash::{CacheKey, FontRef, GlyphId, Setting};

struct Face {
    data: Arc<dyn AsRef<[u8]> + Send + Sync>,
    index: u32,
    key: CacheKey,
}

impl Face {
    fn font(&self) -> Option<FontRef<'_>> {
        let mut f = FontRef::from_index((*self.data).as_ref(), self.index as usize)?;
        f.key = self.key; // stable, so swash's caches work
        Some(f)
    }
}

pub struct Image {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    /// RGBA. Glyphs without colors of their own are white, with coverage in alpha.
    pub pixels: Vec<u8>,
    pub color: bool,
}

impl Image {
    /// Each new pixel is the average of the ones it stands for.
    pub fn shrink(&self, width: u32, height: u32) -> Image {
        let part = |i: u32, new: u32, old: u32| {
            let at = |i: u32| (i as u64 * old as u64 / new as u64) as usize;
            at(i)..at(i + 1).max(at(i) + 1)
        };
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let (mut sum, mut count) = ([0u64; 4], 0);
                for row in part(y, height, self.height) {
                    let across = part(x, width, self.width);
                    let start = row * self.width as usize;
                    for p in self.pixels[(start + across.start) * 4..(start + across.end) * 4].as_chunks::<4>().0 {
                        // see-through pixels must not lend their color
                        (0..3).for_each(|i| sum[i] += p[i] as u64 * p[3] as u64);
                        sum[3] += p[3] as u64;
                        count += 1;
                    }
                }
                let a = sum[3].max(1);
                pixels.extend([(sum[0] / a) as u8, (sum[1] / a) as u8, (sum[2] / a) as u8, (sum[3] / count) as u8]);
            }
        }
        Image { left: 0, top: 0, width, height, pixels, color: self.color }
    }
}

/// Which glyph, exactly: what the renderer files its image under.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Glyph {
    pub face: ID,
    pub id: GlyphId,
    pub weight: u16,
    /// size in 1/64 px
    pub size: u32,
    /// quarter-pixel shift
    pub shift: u8,
    /// Material Symbols' FILL axis, on or off
    pub fill: bool,
}

/// Something that can draw glyphs.
pub trait Raster {
    fn render(&mut self, g: Glyph) -> Option<Image>;
}

/// How to shape a piece of text.
pub struct Shaping<'a> {
    pub px: f32,
    pub weight: u16,
    pub script: Script,
    pub features: &'a [(&'a str, u16)],
}

/// Measurements of a face at a size.
#[derive(Clone, Copy, Debug)]
pub struct Measures {
    pub ascent: f32,
    pub descent: f32,
    pub leading: f32,
    pub stroke: f32,
    /// how wide a 0 is
    pub advance: f32,
}

/// The installed fonts, opened as they're needed.
pub struct Faces {
    db: Database,
    faces: HashMap<ID, Option<Face>>,
    fallback: HashMap<char, Option<ID>>,
    preferred: Vec<ID>,
    /// not for text: an icon font
    icons: Option<ID>,
    scaler: ScaleContext,
    shaper: ShapeContext,
}

impl Faces {
    pub fn new(db: Database, icons: Option<ID>) -> Self {
        Self {
            db,
            faces: HashMap::new(),
            fallback: HashMap::new(),
            preferred: Vec::new(),
            icons,
            scaler: ScaleContext::new(),
            shaper: ShapeContext::new(),
        }
    }

    pub fn db(&self) -> &Database {
        &self.db
    }

    /// Fonts to look in first for characters the main one doesn't have.
    pub fn prefer(&mut self, faces: Vec<ID>) {
        self.preferred = faces;
        self.fallback.clear();
    }

    fn load(&mut self, id: ID) {
        if !self.faces.contains_key(&id) {
            // SAFETY: a mapped font file must not be truncated while we run; package
            // managers replace files by renaming, which keeps the old mapping valid.
            let face = unsafe { self.db.make_shared_face_data(id) }.map(|(data, index)| Face { data, index, key: CacheKey::new() });
            self.faces.insert(id, face);
        }
    }

    fn font(&mut self, id: ID) -> Option<FontRef<'_>> {
        self.load(id);
        self.faces[&id].as_ref()?.font()
    }

    /// The glyph for a character in this face, or 0.
    pub fn map(&mut self, id: ID, c: char) -> GlyphId {
        self.font(id).map_or(0, |f| f.charmap().map(c))
    }

    /// Whether a face has a character, without keeping it open.
    pub fn has(&self, id: ID, c: char) -> bool {
        self.db.with_face_data(id, |d, i| FontRef::from_index(d, i as usize).is_some_and(|f| f.charmap().map(c) != 0)).unwrap_or(false)
    }

    /// The main face if it has this character, or any other that does.
    pub fn find(&mut self, c: char, main: ID) -> (ID, GlyphId) {
        let g = self.map(main, c);
        if g != 0 {
            return (main, g);
        }
        if !self.fallback.contains_key(&c) {
            let found = self.preferred.iter().copied().find(|id| self.has(*id, c)).or_else(|| self.search(c));
            self.fallback.insert(c, found);
        }
        match self.fallback[&c] {
            Some(id) => (id, self.map(id, c)),
            None => (main, 0),
        }
    }

    fn search(&self, c: char) -> Option<ID> {
        let emoji = ('\u{1f000}'..'\u{20000}').contains(&c);
        let mut ids: Vec<_> = self
            .db
            .faces()
            .filter(|f| f.style == fontdb::Style::Normal && Some(f.id) != self.icons)
            .map(|f| {
                let is_emoji = f.families.iter().any(|(n, _)| n.contains("Emoji"));
                ((is_emoji != emoji, !f.monospaced, f.weight.0.abs_diff(400)), f.id)
            })
            .collect();
        ids.sort_by_key(|(rank, _)| *rank);
        ids.into_iter().map(|(_, id)| id).find(|id| self.has(*id, c))
    }

    pub fn measure(&mut self, id: ID, px: f32) -> Result<Measures, String> {
        let font = self.font(id).ok_or("the font can't be read")?;
        let m = font.metrics(&[]).scale(px);
        let advance = font.glyph_metrics(&[]).scale(px).advance_width(font.charmap().map('0'));
        Ok(Measures { ascent: m.ascent, descent: m.descent, leading: m.leading, stroke: m.stroke_size, advance })
    }

    /// How far a glyph moves the pen.
    pub fn advance(&mut self, id: ID, glyph: GlyphId, px: f32, weight: u16) -> f32 {
        self.font(id).map_or(0.0, |f| {
            let coords: Vec<_> = f.variations().normalized_coords([Setting::from(("wght", weight as f32))]).collect();
            f.glyph_metrics(&coords).scale(px).advance_width(glyph)
        })
    }

    /// Shape text that's all in one face.
    pub fn shape(&mut self, id: ID, text: &str, how: &Shaping, each: impl FnMut(&GlyphCluster)) {
        self.load(id);
        let Some(font) = self.faces[&id].as_ref().and_then(Face::font) else { return };
        let mut shaper = self
            .shaper
            .builder(font)
            .size(how.px)
            .script(how.script)
            .direction(if how.script == Script::Arabic { Direction::RightToLeft } else { Direction::LeftToRight })
            .variations([Setting::from(("wght", how.weight as f32))])
            .features(how.features.iter().copied())
            .build();
        shaper.add_str(text);
        shaper.shape_with(each);
    }

    /// A glyph as curves, y up, 1000 units to its size. None for pictures like emoji.
    pub fn outline(&mut self, id: ID, glyph: GlyphId, weight: u16) -> Option<Vec<Command>> {
        self.load(id);
        let font = self.faces.get(&id)?.as_ref()?.font()?;
        let mut scaler = self.scaler.builder(font).size(1000.0).variations([Setting::from(("wght", weight as f32))]).build();
        let outline = scaler.scale_outline(glyph)?;
        let path = outline.path().commands().collect();
        Some(path)
    }
}

impl Raster for Faces {
    fn render(&mut self, g: Glyph) -> Option<Image> {
        self.load(g.face);
        let font = self.faces.get(&g.face)?.as_ref()?.font()?;
        let axes = [Setting::from(("wght", g.weight as f32)), Setting::from(("FILL", if g.fill { 1.0 } else { 0.0 }))];
        let mut scaler = self.scaler.builder(font).size(g.size as f32 / 64.0).variations(axes).build();
        let image = Render::new(&[Source::ColorOutline(0), Source::ColorBitmap(StrikeWith::BestFit), Source::Outline])
            .format(Format::Alpha)
            .offset(Vector::new(g.shift as f32 / 4.0, 0.0))
            .render(&mut scaler, g.id)?;
        let color = image.content == Content::Color;
        let pixels = if color { image.data } else { image.data.iter().flat_map(|a| [255, 255, 255, *a]).collect() };
        let p = image.placement;
        Some(Image { left: p.left, top: p.top, width: p.width, height: p.height, pixels, color })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinking_averages_what_shows() {
        let image = Image { left: 0, top: 0, width: 2, height: 1, pixels: vec![200, 0, 0, 255, 0, 99, 0, 0], color: true };
        let small = image.shrink(1, 1);
        assert_eq!((small.width, small.height, small.pixels), (1, 1, vec![200, 0, 0, 127]));
    }
}
