//! Bounded, in-band image transfers only. Never read a path supplied by a PTY.
use crate::{
    layout::Rect,
    render::Renderer,
    text::{Image, Metrics},
};
use alacritty_terminal::index::Point;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{
    io::{Cursor, Read},
    sync::atomic::{AtomicU64, Ordering},
};
/// For one transfer, and for all of a pane's pictures: 4096 x 4096 in full color
const LIMIT: usize = 64 * 1024 * 1024;
static NEXT: AtomicU64 = AtomicU64::new(1);
#[derive(Default)]
pub struct Graphics {
    pictures: Vec<Picture>,
    chunks: Option<(String, Vec<u8>)>,
}
struct Picture {
    key: u64,
    id: u32,
    at: Point,
    cols: u32,
    rows: u32,
    image: Image,
    visible: bool,
    /// Belongs to a full-screen program
    alt: bool,
}
impl Picture {
    fn size(&self, cell: (f32, f32)) -> (f32, f32) {
        let (w, h) = (self.image.width as f32, self.image.height as f32);
        match (self.cols as f32 * cell.0, self.rows as f32 * cell.1) {
            (0.0, 0.0) => (w, h),
            (0.0, y) => (w * y / h, y),
            (x, 0.0) => (x, h * x / w),
            both => both,
        }
    }
    /// In cells, rounded up
    fn cells(&self, cell: (f32, f32)) -> (usize, usize) {
        let (w, h) = self.size(cell);
        ((w / cell.0.max(1.0)).ceil() as usize, (h / cell.1.max(1.0)).ceil() as usize)
    }
}
fn field<'a>(s: &'a str, k: &str) -> Option<&'a str> {
    s.split(',').filter_map(|f| f.split_once('=')).find(|(n, _)| *n == k).map(|(_, v)| v)
}
fn num(s: &str, k: &str) -> u32 {
    field(s, k).and_then(|v| v.parse().ok()).unwrap_or(0)
}
fn raw(w: u32, h: u32, n: usize, bytes: &[u8]) -> Option<Image> {
    if w == 0 || h == 0 || w > 4096 || h > 4096 || bytes.len() != (w * h) as usize * n {
        return None;
    }
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for p in bytes.chunks_exact(n) {
        pixels.extend_from_slice(&match p {
            [r, g, b, a] => [*r, *g, *b, *a],
            [r, g, b] => [*r, *g, *b, 255],
            [g, a] => [*g, *g, *g, *a],
            [g] => [*g, *g, *g, 255],
            _ => return None,
        });
    }
    Some(Image { width: w, height: h, pixels, color: true, left: 0, top: 0 })
}
fn decode(header: &str, data: &[u8]) -> Option<Image> {
    let mut bytes = STANDARD.decode(data).ok()?;
    if field(header, "o") == Some("z") {
        let mut out = Vec::new();
        flate2::read::ZlibDecoder::new(bytes.as_slice()).take(LIMIT as u64 + 1).read_to_end(&mut out).ok()?;
        if out.len() > LIMIT {
            return None;
        }
        bytes = out;
    }
    match num(header, "f") {
        100 => {
            let mut d = png::Decoder::new(Cursor::new(bytes));
            d.set_transformations(png::Transformations::normalize_to_color8());
            let mut r = d.read_info().ok()?;
            let mut buf = vec![0; r.output_buffer_size().filter(|&n| n <= LIMIT)?];
            let info = r.next_frame(&mut buf).ok()?;
            raw(info.width, info.height, info.color_type.samples(), &buf[..info.buffer_size()])
        }
        n @ (0 | 24 | 32) => raw(num(header, "s"), num(header, "v"), if n == 24 { 3 } else { 4 }, &bytes),
        _ => None,
    }
}
impl Graphics {
    /// The screen was cleared; what's in the scrollback stays.
    pub fn clear(&mut self, alt: bool) {
        self.pictures.retain(|p| !p.visible || p.alt != alt || p.at.line.0 < 0);
    }
    /// Where the main screen's pictures are
    pub fn points(&mut self) -> impl Iterator<Item = &mut Point> {
        self.pictures.iter_mut().filter(|p| p.visible && !p.alt).map(|p| &mut p.at)
    }
    pub fn leave_alt(&mut self) {
        self.pictures.retain(|p| !p.alt);
    }
    /// The picture placed last turned out to start at this line.
    pub fn settle(&mut self, line: i32) {
        if let Some(p) = self.pictures.last_mut() {
            p.at.line.0 = line;
        }
    }
    #[cfg(test)]
    pub fn places(&self) -> Vec<i32> {
        self.pictures.iter().map(|p| p.at.line.0).collect()
    }
    pub fn scroll(&mut self, delta: i32, top: i32) {
        self.pictures.retain_mut(|p| {
            if p.alt || !p.visible {
                return true;
            }
            p.at.line.0 -= delta;
            p.at.line.0 >= top
        });
    }
    fn put(&mut self, header: &str, at: Point, alt: bool, image: Image) {
        let id = num(header, "i");
        if id != 0 {
            self.pictures.retain(|p| p.id != id);
        }
        while self.pictures.len() >= 16 || self.pictures.iter().map(|p| p.image.pixels.len()).sum::<usize>() + image.pixels.len() > LIMIT {
            self.pictures.remove(0);
        }
        self.pictures.push(Picture {
            key: NEXT.fetch_add(1, Ordering::Relaxed),
            id,
            at,
            cols: num(header, "c"),
            rows: num(header, "r"),
            image,
            visible: field(header, "a") == Some("T") || header.is_empty(),
            alt,
        });
    }
    /// Returns how many cells the cursor has to move to pass a new picture.
    pub fn kitty(&mut self, seq: &[u8], at: Point, alt: bool, cell: (f32, f32), replies: &mut Vec<u8>) -> Option<(usize, usize)> {
        let seq = std::str::from_utf8(seq).ok()?;
        let (h, data) = seq.split_once(';').unwrap_or((seq, ""));
        let (header, mut bytes) = self.chunks.take().unwrap_or_else(|| (h.to_owned(), Vec::new()));
        if bytes.len() + data.len() > LIMIT {
            return None;
        }
        bytes.extend_from_slice(data.as_bytes());
        if num(h, "m") == 1 {
            self.chunks = Some((header, bytes));
            return None;
        }
        let id = num(&header, "i");
        let action = field(&header, "a").unwrap_or("t");
        let ok = match action {
            "d" => {
                self.pictures.retain(|p| id != 0 && p.id != id);
                true
            }
            "p" => {
                if let Some(i) = self.pictures.iter().position(|p| p.id == id) {
                    let mut pic = self.pictures.remove(i);
                    pic.at = at;
                    pic.alt = alt;
                    pic.visible = true;
                    pic.cols = num(&header, "c");
                    pic.rows = num(&header, "r");
                    self.pictures.push(pic);
                    true
                } else {
                    false
                }
            }
            "q" | "t" | "T" if field(&header, "t").unwrap_or("d") == "d" => {
                if let Some(img) = decode(&header, &bytes) {
                    if action != "q" {
                        self.put(&header, at, alt, img);
                    }
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if id != 0 && num(&header, "q") < if ok { 1 } else { 2 } && replies.len() < 4096 {
            let status = if ok { "OK" } else { "EINVAL:unsupported image" };
            replies.extend(format!("\x1b_Gi={id};{status}\x1b\\").bytes());
        }
        let placed = ok && matches!(action, "T" | "p") && num(&header, "C") != 1;
        self.pictures.last().filter(|_| placed).map(|p| p.cells(cell))
    }
    /// None if this isn't a sixel picture, Some(None) if it's a broken one.
    pub fn sixel(&mut self, data: &[u8], at: Point, alt: bool, cell: (f32, f32)) -> Option<Option<(usize, usize)>> {
        let i = data.iter().position(|b| !b.is_ascii_digit() && *b != b';')?;
        if data[i] != b'q' {
            return None;
        }
        Some(sixel(&data[i + 1..]).map(|img| {
            self.put("", at, alt, img);
            self.pictures[self.pictures.len() - 1].cells(cell)
        }))
    }
    pub fn draw(&self, r: &mut Renderer, left: f32, top: f32, offset: i32, m: Metrics, alt: bool) {
        for p in self.pictures.iter().filter(|p| p.visible && p.alt == alt) {
            let (w, h) = p.size((m.width, m.height));
            let rect = Rect::new(left + p.at.column.0 as f32 * m.width, top + (p.at.line.0 + offset) as f32 * m.height, w, h);
            if rect.y + h >= r.clip.y && rect.y < r.clip.y + r.clip.h {
                r.picture(p.key, &p.image, rect);
            }
        }
    }
}
fn sixel(data: &[u8]) -> Option<Image> {
    fn number(data: &[u8], i: &mut usize) -> usize {
        let mut n = 0;
        while let Some(b) = data.get(*i).filter(|b| b.is_ascii_digit()) {
            n = (n * 10 + (*b - b'0') as usize).min(4097);
            *i += 1;
        }
        n
    }
    let mut palette = [[255; 4]; 256];
    palette[0] = [0, 0, 0, 255];
    let (mut x, mut y, mut w, mut h, mut i, mut index, mut repeat) = (0usize, 0usize, 0, 0, 0, 1, 1);
    let mut rows: Vec<Vec<[u8; 4]>> = Vec::new();
    let mut budget = 8_000_000usize;
    while i < data.len() {
        let b = data[i];
        i += 1;
        match b {
            b'$' => x = 0,
            b'-' => {
                y += 6;
                x = 0;
            }
            b'!' => repeat = number(data, &mut i).max(1),
            b'#' | b'"' => {
                let mut args = [0; 5];
                for n in &mut args {
                    *n = number(data, &mut i);
                    if data.get(i) != Some(&b';') {
                        break;
                    }
                    i += 1;
                }
                if b == b'#' {
                    index = args[0].min(255);
                    if args[1] == 2 {
                        for j in 0..3 {
                            palette[index][j] = (args[j + 2].min(100) * 255 / 100) as u8;
                        }
                    }
                } else {
                    w = w.max(args[2]);
                    h = h.max(args[3]);
                }
            }
            63..=126 => {
                budget = budget.checked_sub(repeat)?;
                w = w.max(x + repeat);
                h = h.max(y + 6);
                if w > 2048 || h > 2048 || w * h > 4194304 {
                    return None;
                }
                if rows.len() < h {
                    rows.resize_with(h, Vec::new);
                }
                for j in 0..6 {
                    if (b - 63) & (1 << j) != 0 {
                        let row = &mut rows[y + j];
                        if row.len() < w {
                            row.resize(w, [0; 4]);
                        }
                        row[x..x + repeat].fill(palette[index]);
                    }
                }
                x += repeat;
                repeat = 1;
            }
            _ => {}
        }
    }
    if w == 0 || h == 0 || w > 2048 || h > 2048 {
        return None;
    }
    rows.resize_with(h, Vec::new);
    let mut pixels = Vec::new();
    for mut row in rows {
        row.resize(w, [0; 4]);
        pixels.extend_from_slice(row.as_flattened());
    }
    raw(w as u32, h as u32, 4, &pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multipart_images_and_delete() {
        let mut g = Graphics::default();
        let mut replies = Vec::new();
        g.kitty(b"a=T,i=7,s=2,v=1,f=24,m=1;/wAA", Point::default(), false, (10.0, 20.0), &mut replies);
        assert!(replies.is_empty());
        g.kitty(b"m=0;AP8A", Point::default(), false, (10.0, 20.0), &mut replies);
        assert_eq!(g.pictures[0].image.pixels, [255, 0, 0, 255, 0, 255, 0, 255]);
        g.kitty(b"a=d,d=i,i=7", Point::default(), false, (10.0, 20.0), &mut replies);
        assert!(g.pictures.is_empty());
    }
    #[test]
    fn sixel_repeat_palette_and_bounds() {
        let img = sixel(b"#1;2;100;0;0!4~-#2;2;0;100;0@").unwrap();
        assert_eq!((img.width, img.height), (4, 12));
        assert_eq!(&img.pixels[..4], &[255, 0, 0, 255]);
        assert_eq!(&img.pixels[96..100], &[0, 255, 0, 255]);
        assert!(sixel(b"!9999999999~").is_none());
        assert!(raw(u32::MAX, 10, 3, &[]).is_none());
    }
}
