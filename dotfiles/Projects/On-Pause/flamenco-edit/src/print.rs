//! Printing: a file laid out on pages, and those pages as a PDF.

use crate::config::Paper;
use crate::document::Doc;
use crate::syntax::Kind;
use crate::text::Fonts;
use crate::theme::Rgb;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use swash::zeno::Command;

/// Everything here is in points, from the top left corner.
const MARGIN: f32 = 45.0;
const HEAD: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub numbers: bool,
    pub colors: bool,
    pub paper: Paper,
    pub size: f32,
}

/// One character on a page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub c: char,
    pub kind: Kind,
    pub x: f32,
    /// the baseline
    pub y: f32,
    pub cells: usize,
}

pub struct Job {
    doc: Doc,
    pub title: String,
    pub options: Options,
    pub paper: (f32, f32),
    pub pages: usize,
    /// width and height of a character
    cell: (f32, f32),
    ascent: f32,
    left: f32,
    rows: usize,
    /// Rows in all, without the empty last line.
    count: usize,
}

impl Kind {
    pub fn bold(self) -> bool {
        matches!(self, Self::Heading | Self::Strong)
    }
}

impl Job {
    /// `ratio` is the font's advance and ascent for a size of 1.
    pub fn new(doc: &Doc, options: Options, ratio: (f32, f32)) -> Self {
        let mut sheet = doc.sheet();
        let paper = match options.paper {
            Paper::A4 => (595.0, 842.0),
            Paper::Letter => (612.0, 792.0),
        };
        let cell = (ratio.0 * options.size, options.size * 1.35);
        let digits = sheet.text.len_lines().to_string().len().max(2) + 2;
        let left = MARGIN + if options.numbers { digits as f32 * cell.0 } else { 0.0 };
        sheet.flow((((paper.0 - MARGIN - left) / cell.0) as usize).max(10));
        let rows = (((paper.1 - 2.0 * MARGIN - HEAD) / cell.1) as usize).max(1);
        // an empty last line needs no paper
        let last = sheet.text.len_lines() - 1;
        let count = sheet.row_count() - (last > 0 && sheet.text.line(last).len_chars() == 0) as usize;
        Self { doc: sheet, title: doc.name(), options, paper, pages: count.div_ceil(rows), cell, ascent: ratio.1 * options.size, left, rows, count }
    }

    pub fn page(&mut self, n: usize) -> Vec<Mark> {
        let mut out = Vec::new();
        let (w, h) = self.cell;
        let mut write = |s: &str, x: f32, y: f32, kind: Kind| {
            out.extend(s.chars().enumerate().filter(|(_, c)| *c != ' ').map(|(i, c)| Mark { c, kind, x: x + i as f32 * w, y, cells: 1 }));
        };
        let count = format!("{} / {}", n + 1, self.pages);
        let room = ((self.paper.0 - 2.0 * MARGIN) / w) as usize - count.len() - 2;
        let title: String = self.title.chars().take(room).collect();
        let y = MARGIN + self.ascent;
        write(&title, MARGIN, y, Kind::Comment);
        write(&count, self.paper.0 - MARGIN - count.len() as f32 * w, y, Kind::Comment);
        let (from, to) = (n * self.rows, ((n + 1) * self.rows).min(self.count));
        let base = |row: usize| MARGIN + HEAD + (row - from) as f32 * h + self.ascent;
        let (first, last) = (self.doc.line_at(from).0, self.doc.line_at(to - 1).0);
        for line in first..=last {
            let top = self.doc.row_of(line);
            if self.options.numbers && top >= from {
                let s = (line + 1).to_string();
                write(&s, self.left - (s.len() + 2) as f32 * w, base(top), Kind::Comment);
            }
        }
        for line in first..=last {
            let (top, rows) = (self.doc.row_of(line), self.doc.rows_in(line));
            let (chars, kinds) = self.doc.colors(line);
            let (mut sub, mut col, mut x) = (0, 0, self.left);
            for (i, c) in chars.into_iter().enumerate() {
                if rows.get(sub + 1).is_some_and(|r| r.start == i) {
                    sub += 1;
                }
                let cells = self.doc.advance(c, col);
                if cells > 0 {
                    x = self.left + (rows[sub].hang + col - rows[sub].col) as f32 * w;
                }
                col += cells;
                if (from..to).contains(&(top + sub)) && !c.is_whitespace() && !c.is_control() {
                    let kind = kinds.get(i).copied().unwrap_or(Kind::Text);
                    out.push(Mark { c, kind, x, y: base(top + sub), cells });
                }
            }
        }
        out
    }

    /// Glyphs go in as drawings, so any font works, and text can still be copied and searched.
    pub fn pdf(&mut self, fonts: &mut Fonts, color: impl Fn(Kind) -> Rgb) -> Vec<u8> {
        let mut used: HashMap<(char, bool, usize), usize> = HashMap::new();
        let mut glyphs: Vec<(char, bool, usize)> = Vec::new();
        let mut contents = Vec::new();
        for n in 0..self.pages {
            let mut s = String::new();
            let (mut font, mut ink) = (usize::MAX, None);
            s.push_str("BT\n");
            for m in self.page(n) {
                let key = (m.c, m.kind.bold(), m.cells);
                let id = *used.entry(key).or_insert_with(|| {
                    glyphs.push(key);
                    glyphs.len() - 1
                });
                if id / 256 != font {
                    font = id / 256;
                    let _ = writeln!(s, "/F{font} {} Tf", self.options.size);
                }
                let c = color(if self.options.colors || m.kind == Kind::Comment { m.kind } else { Kind::Text });
                if ink != Some(c) {
                    ink = Some(c);
                    let f = |v: u8| v as f32 / 255.0;
                    let _ = writeln!(s, "{:.3} {:.3} {:.3} rg", f(c[0]), f(c[1]), f(c[2]));
                }
                let _ = writeln!(s, "1 0 0 1 {:.2} {:.2} Tm <{:02x}> Tj", m.x, self.paper.1 - m.y, id % 256);
            }
            s.push_str("ET\n");
            contents.push(s);
        }

        // 1 is the catalog, 2 the page tree, 3 what pages share
        let mut out = Pdf { next: 4, ..Pdf::default() };
        let mut font_ids = String::new();
        for (n, set) in glyphs.chunks(256).enumerate() {
            let (mut procs, mut names, mut widths, mut map) = (String::new(), String::new(), String::new(), String::new());
            for (i, (c, bold, cells)) in set.iter().enumerate() {
                let wide = self.cell.0 / self.options.size * 1000.0 * *cells as f32;
                let mut path = format!("{wide:.1} 0 -500 -500 2500 1500 d1\n");
                draw(&fonts.outline(*c, *bold).unwrap_or_default(), &mut path);
                let id = out.stream("", path.as_bytes());
                let _ = write!(procs, "/g{i} {id} 0 R ");
                let _ = write!(names, "/g{i} ");
                let _ = write!(widths, "{wide:.1} ");
                let code: String = c.encode_utf16(&mut [0; 2]).iter().map(|u| format!("{u:04x}")).collect();
                let _ = writeln!(map, "<{i:02x}> <{code}>");
            }
            let mut unicode = String::from("/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /Q def /CMapType 2 def\n1 begincodespacerange <00> <ff> endcodespacerange\n");
            for part in map.lines().collect::<Vec<_>>().chunks(100) {
                let _ = writeln!(unicode, "{} beginbfchar\n{}\nendbfchar", part.len(), part.join("\n"));
            }
            unicode.push_str("endcmap end end");
            let unicode = out.stream("", unicode.as_bytes());
            let id = out.object(&format!(
                "<< /Type /Font /Subtype /Type3 /FontBBox [-500 -500 2500 1500] /FontMatrix [0.001 0 0 0.001 0 0] /Resources << >> \
                 /FirstChar 0 /LastChar {} /Widths [{widths}] /Encoding << /Type /Encoding /Differences [0 {names}] >> \
                 /CharProcs << {procs} >> /ToUnicode {unicode} 0 R >>",
                set.len() - 1
            ));
            let _ = write!(font_ids, "/F{n} {id} 0 R ");
        }
        let mut kids = String::new();
        for c in &contents {
            let body = out.stream("", c.as_bytes());
            let id = out.object(&format!("<< /Type /Page /Parent 2 0 R /Resources 3 0 R /Contents {body} 0 R >>"));
            let _ = write!(kids, "{id} 0 R ");
        }
        out.object_at(1, "<< /Type /Catalog /Pages 2 0 R >>");
        out.object_at(2, &format!("<< /Type /Pages /Count {} /MediaBox [0 0 {} {}] /Kids [{kids}] >>", self.pages, self.paper.0, self.paper.1));
        out.object_at(3, &format!("<< /Font << {font_ids}>> >>"));
        out.finish()
    }
}

fn draw(path: &[Command], out: &mut String) {
    let mut at = (0.0, 0.0);
    for c in path {
        let _ = match *c {
            Command::MoveTo(p) => {
                at = (p.x, p.y);
                writeln!(out, "{:.0} {:.0} m", p.x, p.y)
            }
            Command::LineTo(p) => {
                at = (p.x, p.y);
                writeln!(out, "{:.0} {:.0} l", p.x, p.y)
            }
            Command::QuadTo(q, p) => {
                // the same curve, the way PDF writes it
                let third = |a: f32, q: f32| a + (q - a) * 2.0 / 3.0;
                let (a, b) = ((third(at.0, q.x), third(at.1, q.y)), (third(p.x, q.x), third(p.y, q.y)));
                at = (p.x, p.y);
                writeln!(out, "{:.1} {:.1} {:.1} {:.1} {:.0} {:.0} c", a.0, a.1, b.0, b.1, p.x, p.y)
            }
            Command::CurveTo(a, b, p) => {
                at = (p.x, p.y);
                writeln!(out, "{:.1} {:.1} {:.1} {:.1} {:.0} {:.0} c", a.x, a.y, b.x, b.y, p.x, p.y)
            }
            Command::Close => writeln!(out, "h"),
        };
    }
    if !path.is_empty() {
        out.push_str("f\n");
    }
}

#[derive(Default)]
struct Pdf {
    bytes: Vec<u8>,
    places: BTreeMap<usize, usize>,
    next: usize,
}

impl Pdf {
    fn put(&mut self, id: usize, body: &[u8]) {
        if self.bytes.is_empty() {
            self.bytes.extend_from_slice(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n");
        }
        self.places.insert(id, self.bytes.len());
        self.bytes.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        self.bytes.extend_from_slice(body);
        self.bytes.extend_from_slice(b"\nendobj\n");
    }

    fn object_at(&mut self, id: usize, body: &str) {
        self.put(id, body.as_bytes());
    }

    fn object(&mut self, body: &str) -> usize {
        self.next += 1;
        self.put(self.next - 1, body.as_bytes());
        self.next - 1
    }

    fn stream(&mut self, extra: &str, data: &[u8]) -> usize {
        let body = [format!("<< /Length {} {extra}>>\nstream\n", data.len()).as_bytes(), data, b"\nendstream"].concat();
        self.next += 1;
        self.put(self.next - 1, &body);
        self.next - 1
    }

    fn finish(mut self) -> Vec<u8> {
        let start = self.bytes.len();
        let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", self.next);
        for at in self.places.values() {
            let _ = writeln!(table, "{at:010} 00000 n ");
        }
        let _ = write!(table, "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n", self.next);
        self.bytes.extend_from_slice(table.as_bytes());
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages() {
        let mut d = Doc::new(4, true);
        d.insert(&"a line\n".repeat(120));
        let o = Options { numbers: true, colors: true, paper: Paper::A4, size: 9.0 };
        let mut j = Job::new(&d, o, (0.6, 1.0));
        assert_eq!((j.rows, j.pages), (59, 3));
        let last = j.page(2);
        assert!(last.iter().all(|m| m.x >= MARGIN - 0.1 && m.x < j.paper.0 - MARGIN && m.y < j.paper.1 - MARGIN));
        // 119 and 120, and the text of both
        assert_eq!(last.iter().filter(|m| m.y > MARGIN + HEAD).count(), 2 * (3 + 5));
        let empty = Job::new(&Doc::new(4, true), o, (0.6, 1.0)).pages;
        assert_eq!(empty, 1);
    }
}
