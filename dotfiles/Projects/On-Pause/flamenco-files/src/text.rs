//! Fonts: finding them, shaping interface text, and turning glyphs into images.

use fontdb::{Database, Family, Query, Source as FontSource, Weight, ID};
use std::collections::HashMap;
use std::sync::Arc;
use swash::scale::{image::Content, Render, ScaleContext, Source, StrikeWith};
use swash::shape::ShapeContext;
use swash::zeno::{Format, Mask, Transform, Vector};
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

/// Which glyph, exactly: what an atlas entry is filed under.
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

type Run = (Vec<(ID, GlyphId, f32)>, f32);

pub struct Fonts {
    db: Database,
    faces: HashMap<ID, Option<Face>>,
    ui: ID,
    mono: ID,
    icons: ID,
    own: (ID, ID),
    fallback: HashMap<char, Option<ID>>,
    runs: HashMap<(String, u32, u16, bool), Run>,
    scaler: ScaleContext,
    shaper: ShapeContext,
    names: HashMap<String, char>,
}

/// Shapes of our own, on a 24 x 24 grid.
const ART: [&str; 4] = [
    // a folder's back, with its tab
    "M0 5.4A2.4 2.4 0 0 1 2.4 3H8.3A2.4 2.4 0 0 1 10 3.7L11.9 5.6A1.6 1.6 0 0 0 13 6.1H21.6A2.4 2.4 0 0 1 24 8.5V14H0Z",
    // a page with a corner cut off, and that corner folded over
    "M4.4 0H14.4L21 6.6V21.6A2.4 2.4 0 0 1 18.6 24H5.4A2.4 2.4 0 0 1 3 21.6V1.6A1.6 1.6 0 0 1 4.6 0Z",
    "M14.4 0L21 6.6H16.2A1.8 1.8 0 0 1 14.4 4.8Z",
    // the page's outline
    "M4.6 0H14.4L21 6.6V21.6A2.4 2.4 0 0 1 18.6 24H5.4A2.4 2.4 0 0 1 3 21.6V1.6A1.6 1.6 0 0 1 4.6 0ZM4.8 .5A1.3 1.3 0 0 0 3.5 1.8V21.6A1.9 1.9 0 0 0 5.4 23.5H18.6A1.9 1.9 0 0 0 20.5 21.6V6.8L14.2 .5Z",
];
const ART_ID: GlyphId = GlyphId::MAX - 8;

#[derive(Clone, Copy)]
pub enum Art {
    FolderBack,
    Page,
    PageFold,
    PageEdge,
}

const SANS: &[u8] = include_bytes!("../data/fonts/GoogleSansFlex.ttf");
const CODE: &[u8] = include_bytes!("../data/fonts/GoogleSansCode.ttf");
const NAMES: &str = include_str!("../data/icons.json");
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
            db,
            faces: HashMap::new(),
            ui: own_ui,
            mono: own_mono,
            icons,
            own: (own_ui, own_mono),
            fallback: HashMap::new(),
            runs: HashMap::new(),
            scaler: ScaleContext::new(),
            shaper: ShapeContext::new(),
            names: serde_json::from_str::<HashMap<String, u32>>(NAMES)
                .map_err(|e| e.to_string())?
                .into_iter()
                .filter_map(|(k, v)| Some((k, char::from_u32(v)?)))
                .collect(),
        };
        fonts.set_families(ui, mono, (own_ui, own_mono));
        Ok(fonts)
    }

    pub fn follow(&mut self, ui: &str, mono: &str) {
        self.set_families(ui, mono, self.own);
        self.runs.clear();
    }

    fn set_families(&mut self, ui: &str, mono: &str, own: (ID, ID)) {
        let find = |name: &str, own: ID| {
            let q = Query { families: &[Family::Name(name)], weight: Weight::NORMAL, ..Query::default() };
            self.db.query(&q).unwrap_or_else(|| {
                if !name.starts_with("Google Sans") {
                    eprintln!("flamenco-files: font \"{name}\" not found, using the built-in one");
                }
                own
            })
        };
        (self.ui, self.mono) = (find(ui, own.0), find(mono, own.1));
    }

    fn load(&mut self, id: ID) {
        if !self.faces.contains_key(&id) {
            // SAFETY: a mapped font file must not be truncated while we run; package
            // managers replace files by renaming, which keeps the old mapping valid.
            let face = unsafe { self.db.make_shared_face_data(id) }.map(|(data, index)| Face {
                data,
                index,
                key: CacheKey::new(),
            });
            self.faces.insert(id, face);
        }
    }

    fn map(&mut self, id: ID, c: char) -> GlyphId {
        self.load(id);
        self.faces[&id].as_ref().and_then(Face::font).map_or(0, |f| f.charmap().map(c))
    }

    /// The preferred face if it has this character, or any other that does.
    fn face_for(&mut self, c: char, main: ID) -> (ID, GlyphId) {
        let g = self.map(main, c);
        if g != 0 {
            return (main, g);
        }
        if !self.fallback.contains_key(&c) {
            let emoji = ('\u{1f000}'..'\u{20000}').contains(&c);
            let mut ids: Vec<_> = self
                .db
                .faces()
                .filter(|f| f.style == fontdb::Style::Normal && f.id != self.icons)
                .map(|f| {
                    let is_emoji = f.families.iter().any(|(n, _)| n.contains("Emoji"));
                    ((is_emoji != emoji, !f.monospaced, f.weight.0.abs_diff(400)), f.id)
                })
                .collect();
            ids.sort_by_key(|(rank, _)| *rank);
            let has = |id: ID| {
                self.db
                    .with_face_data(id, |d, i| FontRef::from_index(d, i as usize).is_some_and(|f| f.charmap().map(c) != 0))
                    .unwrap_or(false)
            };
            let found = ids.into_iter().map(|(_, id)| id).find(|id| has(*id));
            self.fallback.insert(c, found);
        }
        match self.fallback[&c] {
            Some(id) => (id, self.map(id, c)),
            None => (main, 0),
        }
    }

    pub fn icon(&mut self, name: &str, px: f32, fill: bool, weight: u16) -> Glyph {
        let c = self.names.get(name).copied().unwrap_or_else(|| {
            debug_assert!(false, "icon not in the font: {name} (run tools/subset-fonts.py)");
            ' '
        });
        let id = self.map(self.icons, c);
        Glyph { face: self.icons, id, weight, size: (px * 64.0) as u32, shift: 0, fill }
    }

    pub fn art(&self, art: Art, px: f32) -> Glyph {
        Glyph { face: self.icons, id: ART_ID + art as u16, weight: 0, size: (px * 64.0) as u32, shift: 0, fill: false }
    }

    /// Glyphs and where they go, and the width of it all.
    pub fn shape(&mut self, text: &str, px: f32, weight: u16, mono: bool) -> &Run {
        let key = (text.to_owned(), (px * 64.0) as u32, weight, mono);
        if !self.runs.contains_key(&key) {
            if self.runs.len() > 6000 {
                self.runs.clear();
            }
            let run = self.shape_new(text, px, weight, mono);
            self.runs.insert(key.clone(), run);
        }
        &self.runs[&key]
    }

    fn shape_new(&mut self, text: &str, px: f32, weight: u16, mono: bool) -> Run {
        let main = if mono { self.mono } else { self.ui };
        let faces: Vec<_> = text.chars().map(|c| self.face_for(c, main).0).collect();
        let (mut out, mut x) = (Vec::new(), 0.0);
        let mut chars = text.char_indices().zip(faces).peekable();
        while let Some(((start, _), id)) = chars.next() {
            while chars.peek().is_some_and(|(_, next)| *next == id) {
                chars.next();
            }
            let end = chars.peek().map_or(text.len(), |((i, _), _)| *i);
            let Some(font) = self.faces[&id].as_ref().and_then(Face::font) else { continue };
            let mut shaper =
                self.shaper.builder(font).size(px).variations([Setting::from(("wght", weight as f32))]).build();
            shaper.add_str(&text[start..end]);
            shaper.shape_with(|cluster| {
                for g in cluster.glyphs {
                    out.push((id, g.id, x + g.x));
                    x += g.advance;
                }
            });
        }
        (out, x)
    }

    pub fn render(&mut self, g: Glyph) -> Option<Image> {
        if g.id >= ART_ID && g.face == self.icons {
            let scale = g.size as f32 / 64.0 / 24.0;
            let (mask, p) = Mask::new(*ART.get((g.id - ART_ID) as usize)?).style(swash::zeno::Fill::EvenOdd).transform(Some(Transform::scale(scale, scale))).render();
            let pixels = mask.iter().flat_map(|a| [255, 255, 255, *a]).collect();
            // zeno's rows go down here, as the path does
            return Some(Image { left: p.left, top: -p.top, width: p.width, height: p.height, pixels, color: false });
        }
        self.load(g.face);
        let font = self.faces.get(&g.face)?.as_ref()?.font()?;
        let mut scaler = self
            .scaler
            .builder(font)
            .size(g.size as f32 / 64.0)
            .variations([
                Setting::from(("wght", g.weight as f32)),
                Setting::from(("FILL", if g.fill { 1.0 } else { 0.0 })),
            ])
            .build();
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
