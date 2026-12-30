//! Markdown as it's meant to be read, beside the text it comes from.

use flamenco_ui::anim::Anim;
use flamenco_ui::render::{Rect, Renderer};
use crate::syntax::{self, Kind, State};
use crate::text::Fonts;
use crate::theme::mix;
use crate::ui::{Action, Ui};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::path::Path;
use std::time::{Duration, Instant};

const TEXT: f32 = 15.0;
const CODE: f32 = 13.0;
/// more than this is data, not something to read
const MOST: usize = 2 << 20;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ink {
    Text,
    Dim,
    Heading,
    Emphasis,
    Link,
    Code(Kind),
}

#[derive(Clone, Debug, PartialEq)]
struct Span {
    text: String,
    bold: bool,
    mono: bool,
    strike: bool,
    ink: Ink,
    /// which of the page's links it is
    link: Option<usize>,
}

#[derive(Debug, PartialEq)]
enum Shape {
    Text,
    Heading(u8),
    Code(String),
    Rule,
    Table(Vec<Alignment>, Vec<Vec<Vec<Span>>>),
}

#[derive(Debug, PartialEq)]
struct Block {
    /// the line it starts at in the source
    line: usize,
    /// how many lists and quotes it's in
    depth: usize,
    quotes: usize,
    marker: Option<String>,
    shape: Shape,
    spans: Vec<Span>,
}

/// Read Markdown into blocks from top to bottom, and the addresses of its links.
fn parse(text: &str) -> (Vec<Block>, Vec<String>) {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_FOOTNOTES | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let (mut blocks, mut links): (Vec<Block>, Vec<String>) = Default::default();
    let mut lists: Vec<Option<u64>> = Vec::new();
    let (mut quotes, mut marker) = (0, None);
    let (mut bold, mut emphasis, mut strike, mut link) = (0, 0, 0, None);
    let (mut at, mut line) = (0, 0);
    // text goes to the block that's open, which a list item may only get with its first words
    let mut open = false;
    let mut meta = false;
    for (e, range) in Parser::new_ext(text, options).into_offset_iter() {
        if range.start > at {
            line += text[at..range.start].matches('\n').count();
            at = range.start;
        }
        let depth = lists.len() + quotes;
        let block = |shape: Shape, marker: &mut Option<String>| Block { line, depth, quotes, marker: marker.take(), shape, spans: Vec::new() };
        let mut add = |s: &str, mono: bool, ink: Option<Ink>, open: &mut bool| {
            if !*open {
                blocks.push(block(Shape::Text, &mut marker));
                *open = true;
            }
            let ink = ink.unwrap_or(match () {
                _ if link.is_some() => Ink::Link,
                _ if mono => Ink::Code(Kind::Code),
                _ if emphasis > 0 => Ink::Emphasis,
                _ => Ink::Text,
            });
            let span = Span { text: s.to_owned(), bold: bold > 0, mono, strike: strike > 0, ink, link };
            let Some(b) = blocks.last_mut() else { return };
            match &mut b.shape {
                Shape::Table(_, rows) => {
                    if let Some(cell) = rows.last_mut().and_then(|r| r.last_mut()) {
                        cell.push(span);
                    }
                }
                _ => b.spans.push(span),
            }
        };
        match e {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    // the first one in a list item sits beside its marker
                    blocks.push(block(Shape::Text, &mut marker));
                    open = true;
                }
                Tag::Heading { level, .. } => {
                    blocks.push(block(Shape::Heading(level as u8), &mut marker));
                    open = true;
                }
                Tag::CodeBlock(kind) => {
                    let lang = match kind {
                        CodeBlockKind::Fenced(l) => l.split([' ', ',', '{']).next().unwrap_or("").to_owned(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    blocks.push(block(Shape::Code(lang), &mut marker));
                    open = true;
                }
                Tag::BlockQuote(_) => {
                    quotes += 1;
                    open = false;
                }
                Tag::List(first) => {
                    lists.push(first);
                    open = false;
                }
                Tag::Item => {
                    marker = Some(match lists.last_mut() {
                        Some(Some(n)) => {
                            *n += 1;
                            format!("{}.", *n - 1)
                        }
                        _ => "•".into(),
                    });
                    open = false;
                }
                Tag::Table(sides) => {
                    blocks.push(block(Shape::Table(sides, Vec::new()), &mut marker));
                    open = true;
                }
                Tag::TableHead | Tag::TableRow | Tag::TableCell => {
                    if matches!(tag, Tag::TableHead) {
                        bold += 1;
                    }
                    if let Some(Block { shape: Shape::Table(_, rows), .. }) = blocks.last_mut() {
                        match tag {
                            Tag::TableCell => if let Some(r) = rows.last_mut() { r.push(Vec::new()) },
                            _ => rows.push(Vec::new()),
                        }
                    }
                }
                Tag::FootnoteDefinition(name) => {
                    marker = Some(format!("[{name}]"));
                    lists.push(None);
                    open = false;
                }
                Tag::Strong => bold += 1,
                Tag::Emphasis => emphasis += 1,
                Tag::Strikethrough => strike += 1,
                Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                    links.push(dest_url.into_string());
                    link = Some(links.len() - 1);
                }
                Tag::MetadataBlock(_) => meta = true,
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::CodeBlock | TagEnd::Table | TagEnd::Item => {
                    if tag == TagEnd::Item && marker.is_some() {
                        blocks.push(block(Shape::Text, &mut marker)); // an empty one
                    }
                    open = false;
                }
                TagEnd::BlockQuote(_) => {
                    quotes -= 1;
                    open = false;
                }
                TagEnd::List(_) | TagEnd::FootnoteDefinition => {
                    lists.pop();
                    open = false;
                }
                TagEnd::TableHead | TagEnd::Strong => bold -= 1,
                TagEnd::Emphasis => emphasis -= 1,
                TagEnd::Strikethrough => strike -= 1,
                TagEnd::Link | TagEnd::Image => link = None,
                TagEnd::MetadataBlock(_) => meta = false,
                _ => {}
            },
            Event::Text(_) if meta => {}
            Event::Text(s) => add(&s, false, None, &mut open),
            Event::Code(s) => add(&s, true, None, &mut open),
            // HTML isn't run, only shown
            Event::Html(s) | Event::InlineHtml(s) => add(s.trim_end(), true, Some(Ink::Dim), &mut open),
            Event::FootnoteReference(s) => add(&format!("[{s}]"), false, Some(Ink::Dim), &mut open),
            Event::SoftBreak => add(" ", false, None, &mut open),
            Event::HardBreak => add("\n", false, None, &mut open),
            Event::TaskListMarker(done) => marker = Some(if done { "☑" } else { "☐" }.into()),
            Event::Rule => {
                blocks.push(block(Shape::Rule, &mut marker));
                open = false;
            }
            _ => {}
        }
    }
    (blocks, links)
}

/// Something to draw, placed on the page.
enum Piece {
    Text { x: f32, cy: f32, size: f32, bold: bool, ink: Ink, text: String },
    /// letters of the code font, with the baseline in the middle
    Code { x: f32, cy: f32, size: f32, ink: Ink, text: String },
    /// behind code, and the head of a table
    Box(Rect, f32),
    Line(Rect, Ink),
    Link(Rect, usize),
}

impl Piece {
    fn span(&self) -> (f32, f32) {
        match self {
            Self::Text { cy, size, .. } | Self::Code { cy, size, .. } => (cy - size, cy + size),
            Self::Box(r, _) | Self::Line(r, _) | Self::Link(r, _) => (r.y, r.y + r.h),
        }
    }

    fn shift(&mut self, by: f32) {
        match self {
            Self::Text { x, .. } | Self::Code { x, .. } => *x += by,
            Self::Box(r, _) | Self::Line(r, _) | Self::Link(r, _) => r.x += by,
        }
    }
}

#[derive(Default)]
struct Page {
    pieces: Vec<Piece>,
    height: f32,
    /// source lines, and where on the page they are
    marks: Vec<(usize, f32)>,
    links: Vec<String>,
    /// what links inside the page go by
    headings: Vec<(String, f32)>,
}

/// Lays out blocks at a scale.
struct Layout<'a> {
    fonts: &'a mut Fonts,
    s: f32,
    page: Page,
}

impl Layout<'_> {
    fn wide(&mut self, text: &str, size: f32, bold: bool, mono: bool) -> f32 {
        if mono {
            text.chars().map(|c| unicode_width::UnicodeWidthChar::width(c).unwrap_or(1)).sum::<usize>() as f32 * self.fonts.ratio.0 * size
        } else {
            self.fonts.shape(text, size, if bold { 700 } else { 450 }).1
        }
    }

    /// Words in lines from (x, y), `w` wide. Returns the width used, and where the next line would go.
    fn words(&mut self, spans: &[Span], (x, mut y, w): (f32, f32, f32), size: f32) -> (f32, f32) {
        let tall = (size * 1.62).round();
        let (mut at, mut used) = (x, 0.0f32);
        for span in spans {
            let size = if span.mono { size * 0.92 } else { size };
            for (n, part) in span.text.split('\n').enumerate() {
                if n > 0 {
                    (at, y) = (x, y + tall);
                }
                for word in part.split_inclusive(' ') {
                    let bare = self.wide(word.trim_end(), size, span.bold, span.mono);
                    if at > x && at + bare > x + w {
                        (at, y) = (x, y + tall);
                        if word == " " {
                            continue;
                        }
                    }
                    if bare <= w {
                        at += self.word(word, span, (at, y + tall / 2.0), size);
                    } else {
                        // longer than a line: break it anywhere
                        for c in word.chars() {
                            let c = c.to_string();
                            if at + self.wide(&c, size, span.bold, span.mono) > x + w {
                                (at, y) = (x, y + tall);
                            }
                            at += self.word(&c, span, (at, y + tall / 2.0), size);
                        }
                    }
                    used = used.max(at - x);
                }
            }
        }
        (used, y + tall)
    }

    fn word(&mut self, text: &str, span: &Span, (x, cy): (f32, f32), size: f32) -> f32 {
        let w = self.wide(text, size, span.bold, span.mono);
        let line = (1.2 * self.s).max(1.0);
        if span.mono && span.link.is_none() && span.ink != Ink::Dim {
            self.page.pieces.push(Piece::Box(Rect::new(x - self.s, cy - size * 0.75, w + 2.0 * self.s, size * 1.5), 3.0 * self.s));
        }
        if let Some(l) = span.link {
            self.page.pieces.push(Piece::Link(Rect::new(x, cy - size * 0.8, w, size * 1.6), l));
        }
        if span.strike {
            self.page.pieces.push(Piece::Line(Rect::new(x, cy, w, line), span.ink));
        }
        let text = text.to_owned();
        self.page.pieces.push(if span.mono {
            Piece::Code { x, cy, size, ink: span.ink, text }
        } else {
            Piece::Text { x, cy, size, bold: span.bold, ink: span.ink, text }
        });
        w
    }

    fn block(&mut self, b: &Block, before: Option<&Block>, (left, w): (f32, f32), y: f32) -> f32 {
        let s = self.s;
        let step = 26.0 * s;
        // items of a list are closer to each other than paragraphs
        let tight = before.is_some_and(|p| p.depth > 0 && b.depth > 0 && b.marker.is_some());
        let gap = match b.shape {
            _ if before.is_none() => 0.0,
            Shape::Heading(n) => if n < 3 { 30.0 } else { 22.0 },
            _ if tight => 4.0,
            _ => 14.0,
        } * s;
        let y = y + gap;
        let x = left + step * b.depth as f32;
        let w = (left + w - x).max(80.0 * s);
        self.page.marks.push((b.line, y));
        let size = TEXT * s;
        if let Some(m) = &b.marker {
            let mw = self.wide(m, size, false, false);
            let done = m == "☑";
            let ink = if done { Ink::Link } else { Ink::Heading };
            self.page.pieces.push(Piece::Text { x: x - mw - 9.0 * s, cy: y + (size * 1.62).round() / 2.0, size, bold: false, ink, text: m.clone() });
        }
        let end = match &b.shape {
            Shape::Text => self.words(&b.spans, (x, y, w), size).1,
            Shape::Heading(n) => {
                let size = [28.0, 23.0, 19.0, 17.0, 15.5, 15.0][(*n as usize).clamp(1, 6) - 1] * s;
                let spans: Vec<Span> = b.spans.iter().map(|p| Span { bold: true, ink: if p.ink == Ink::Text { Ink::Heading } else { p.ink }, ..p.clone() }).collect();
                let name: String = spans.iter().map(|p| p.text.as_str()).collect();
                self.page.headings.push((slug(&name), y));
                let end = self.words(&spans, (x, y, w), size).1;
                if *n < 3 {
                    self.page.pieces.push(Piece::Line(Rect::new(x, end + 4.0 * s, w, s.max(1.0)), Ink::Dim));
                    end + 8.0 * s
                } else {
                    end
                }
            }
            Shape::Rule => {
                self.page.pieces.push(Piece::Line(Rect::new(x, y + 8.0 * s, w, s.max(1.0)), Ink::Dim));
                y + 16.0 * s
            }
            Shape::Code(lang) => self.code(b, lang, (x, y, w)),
            Shape::Table(sides, rows) => self.table(sides, rows, (x, y, w)),
        };
        // a bar for each quote it's in, joined to the one above
        for q in 0..b.quotes {
            let joined = before.is_some_and(|p| p.quotes > q);
            let top = if joined { y - gap } else { y };
            let bar = Rect::new(left + step * q as f32 + 8.0 * s, top, 3.0 * s, end - top);
            self.page.pieces.push(Piece::Line(bar, Ink::Link));
        }
        end
    }

    fn code(&mut self, b: &Block, lang: &str, (x, y, w): (f32, f32, f32)) -> f32 {
        let s = self.s;
        let text: String = b.spans.iter().map(|p| p.text.as_str()).collect();
        let lang = syntax::named(lang).unwrap_or_else(|| syntax::detect(&format!("x.{lang}"), text.lines().next().unwrap_or("")));
        let (size, pad) = (CODE * s, 12.0 * s);
        let (tall, cell) = ((size * 1.55).round(), self.fonts.ratio.0 * size);
        let fit = (((w - 2.0 * pad) / cell) as usize).max(8);
        let at = self.page.pieces.len();
        let mut state = State::Normal;
        let mut row = y + pad;
        for line in text.trim_end_matches('\n').split('\n') {
            let chars: Vec<char> = line.replace('\t', "    ").chars().collect();
            let (kinds, next) = lang.scan(&chars, state);
            state = next;
            // long lines go on below
            for (part, kinds) in chars.chunks(fit).zip(kinds.chunks(fit)) {
                let mut i = 0;
                while i < part.len() {
                    let n = kinds[i..].iter().take_while(|k| **k == kinds[i]).count();
                    let text: String = part[i..i + n].iter().collect();
                    if !text.trim().is_empty() {
                        self.page.pieces.push(Piece::Code { x: x + pad + i as f32 * cell, cy: row + tall / 2.0, size, ink: Ink::Code(kinds[i]), text });
                    }
                    i += n;
                }
                row += tall;
            }
            if chars.is_empty() {
                row += tall;
            }
        }
        let b = Rect::new(x, y, w, row + pad - y);
        self.page.pieces.insert(at, Piece::Box(b, 9.0 * s));
        b.y + b.h
    }

    fn table(&mut self, sides: &[Alignment], rows: &[Vec<Vec<Span>>], (x, y, w): (f32, f32, f32)) -> f32 {
        let s = self.s;
        let (size, pad) = (TEXT * s * 0.95, 10.0 * s);
        let count = rows.iter().map(Vec::len).max().unwrap_or(0);
        if count == 0 {
            return y;
        }
        // as wide as the longest cell, or a fair share if that's too much
        let mut wide = vec![0.0f32; count];
        for r in rows {
            for (i, cell) in r.iter().enumerate() {
                let own: f32 = cell.iter().map(|p| self.wide(&p.text, if p.mono { size * 0.92 } else { size }, p.bold, p.mono)).sum();
                wide[i] = wide[i].max(own + 2.0 * pad + 2.0);
            }
        }
        let all: f32 = wide.iter().sum();
        if all > w {
            let fair = w / count as f32;
            let small: f32 = wide.iter().filter(|c| **c <= fair).sum();
            let large: f32 = all - small;
            wide.iter_mut().filter(|c| **c > fair).for_each(|c| *c *= (w - small) / large);
        }
        let all: f32 = wide.iter().sum();
        let line = s.max(1.0);
        let mut top = y;
        for (n, r) in rows.iter().enumerate() {
            let at = self.page.pieces.len();
            let mut end = top + size * 1.62;
            let mut left = x;
            for (i, cell) in r.iter().enumerate() {
                let (first, room) = (self.page.pieces.len(), wide[i] - 2.0 * pad);
                let (used, low) = self.words(cell, (left + pad, top + 4.0 * s, room), size);
                end = end.max(low);
                let shift = (room - used).max(0.0) * match sides.get(i) {
                    Some(Alignment::Right) => 1.0,
                    Some(Alignment::Center) => 0.5,
                    _ => 0.0,
                };
                self.page.pieces[first..].iter_mut().for_each(|p| p.shift(shift));
                left += wide[i];
            }
            end += 4.0 * s;
            if n == 0 {
                self.page.pieces.insert(at, Piece::Box(Rect::new(x, top, all, end - top), 6.0 * s));
            }
            self.page.pieces.push(Piece::Line(Rect::new(x, end, all, line), Ink::Dim));
            top = end + line;
        }
        top
    }
}

/// How GitHub names a heading in links.
fn slug(heading: &str) -> String {
    heading.to_lowercase().chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).map(|c| if c == ' ' { '-' } else { c }).collect()
}

#[derive(Default)]
pub struct Preview {
    key: Option<(u64, u64, u32, u32)>,
    page: Page,
    /// how long the page took to lay out, and when that was
    cost: Duration,
    at: Option<Instant>,
    pub late: bool,
    pub scroll: Option<Anim>,
    /// the line at the top of the text when they were last lined up
    top: Option<(u64, usize)>,
}

impl Preview {
    pub fn most(&self, h: f32) -> f32 {
        (self.page.height - h).max(0.0)
    }

    /// Where a line of the source is.
    fn place(&self, line: usize) -> f32 {
        let m = &self.page.marks;
        let i = m.partition_point(|(l, _)| *l <= line);
        let (l0, y0) = i.checked_sub(1).map_or((0, 0.0), |i| m[i]);
        let (l1, y1) = m.get(i).copied().unwrap_or((l0 + 1, y0));
        y0 + (y1 - y0) * ((line - l0) as f32 / (l1 - l0).max(1) as f32).min(1.0)
    }
}

impl Ui {
    pub fn previewing(&self) -> bool {
        self.preview_card.target() == 1.0
    }

    pub fn toggle_preview(&mut self) {
        let on = !self.previewing();
        if on {
            if self.tabs[self.cur].doc.text.len_bytes() > MOST {
                return self.say("This file is too big to preview");
            }
            if self.splitting() {
                self.toggle_split(); // there's room for one of them
            }
            self.preview = Preview::default();
        }
        self.preview_card.to(on as u8 as f32, Instant::now(), self.theme.motion.enter);
        self.follow = true;
        self.dirty = true;
    }

    pub fn follow_link(&mut self, link: &str) {
        if let Some(name) = link.strip_prefix('#') {
            let to = self.preview.page.headings.iter().find(|h| h.0 == name.to_lowercase()).map(|h| h.1);
            if let (Some(y), Some(scroll)) = (to, &mut self.preview.scroll) {
                scroll.to(y, Instant::now(), self.theme.motion.shift);
                self.dirty = true;
            }
            return;
        }
        let web = ["https://", "http://", "mailto:"].iter().any(|p| link.to_ascii_lowercase().starts_with(p));
        if web {
            match std::process::Command::new("xdg-open").arg(link).spawn() {
                Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
                Err(e) => self.say(e.to_string()),
            }
            return;
        }
        // a file next to this one
        let name = link.split(['#', '?']).next().unwrap_or(link);
        let base = self.tabs[self.cur].doc.path.as_deref().and_then(Path::parent).unwrap_or(&self.root).to_owned();
        let path = base.join(crate::files::from_uri(&format!("file:///{name}")).map_or_else(|| name.into(), |p| p.strip_prefix("/").unwrap_or(&p).to_owned()));
        if path.exists() {
            self.open(&path);
        } else {
            self.say_with("{} isn't there", &[name]);
        }
    }

    /// The page, in the other half of the window.
    pub fn draw_preview(&mut self, r: &mut Renderer, a: Rect, full: f32, now: Instant) {
        let t = self.theme.clone();
        let px = |v: f32| (v * self.scale).round();
        let old = r.clip(a, 0.0);
        r.rect(a, 0.0, t.surface, 1.0);
        self.zones.push(crate::ui::Zone { rect: a, radius: 0.0, action: Action::Preview });
        let zoom = self.scale * self.view.zoom;
        let pad = px(30.0);
        let doc = &self.tabs[self.cur].doc;
        let key = Some((self.tabs[self.cur].id, doc.version, full as u32, (zoom * 100.0) as u32));
        let p = &mut self.preview;
        p.late = false;
        if p.key != key {
            // a page that takes long isn't laid out for every letter typed
            let soon = p.at.is_some_and(|at| p.cost.as_millis() > 6 && at.elapsed() < p.cost * 8);
            if soon && p.key.map(|k| k.0) == key.map(|k| k.0) {
                p.late = true;
            } else {
                let start = Instant::now();
                let (blocks, links) = parse(&doc.text.to_string());
                // lines are easier to read when they aren't too long
                let w = (full - 2.0 * pad).min(760.0 * zoom).max(100.0);
                let mut l = Layout { fonts: &mut self.fonts, s: zoom, page: Page { links, ..Page::default() } };
                let mut y = px(24.0);
                for (i, b) in blocks.iter().enumerate() {
                    y = l.block(b, i.checked_sub(1).map(|i| &blocks[i]), (pad, w), y);
                }
                l.page.height = y + px(60.0);
                p.page = l.page;
                (p.key, p.cost, p.at) = (key, start.elapsed(), Some(now));
            }
        }
        // keep the same part in view as the text beside it
        let most = p.most(a.h);
        let line = self.top_line(self.cur);
        let end = self.tabs[self.cur].scroll.1.target() >= self.scroll_range() - 1.0 && self.scroll_range() > 0.0;
        let p = &mut self.preview;
        let want = if end { most } else if line == 0 { 0.0 } else { (p.place(line) - px(12.0)).clamp(0.0, most) };
        let top = Some((self.tabs[self.cur].id, line + end as usize * 1_000_000_000));
        let scroll = p.scroll.get_or_insert(Anim::new(want));
        if p.top != top {
            p.top = top;
            scroll.to(want.round(), now, t.motion.shift);
        } else if scroll.target() > most {
            scroll.jump(most.round());
        }
        let dy = a.y - scroll.get(now).round();
        let page = std::mem::take(&mut self.preview.page);
        for piece in &page.pieces {
            let (from, to) = piece.span();
            if to + dy < a.y || from + dy > a.y + a.h {
                continue;
            }
            let color = |ui: &Self, ink: Ink| match ink {
                Ink::Text => t.fg,
                Ink::Dim => t.dim,
                Ink::Heading => t.accent2,
                Ink::Emphasis => mix(t.fg, t.accent2, 0.55),
                Ink::Link => t.accent,
                Ink::Code(k) => ui.tint(k).0,
            };
            match piece {
                Piece::Text { x, cy, size, bold, ink, text } => {
                    let weight = if *bold { 700 } else { 450 };
                    let c = color(self, *ink);
                    let glyphs = self.fonts.shape(text, *size, weight).0.clone();
                    for (face, id, gx) in glyphs {
                        let g = crate::text::Glyph { face, id, weight, size: (size * 64.0) as u32, shift: 0, fill: false };
                        r.glyph(&mut self.fonts, g, a.x + x + gx, cy + dy + size * 0.36, c, 1.0);
                    }
                }
                Piece::Code { x, cy, size, ink, text } => {
                    let c = color(self, *ink);
                    let cell = self.fonts.ratio.0 * size;
                    let mut at = a.x + x;
                    for ch in text.chars() {
                        let mut g = self.fonts.code(ch, false);
                        g.size = (size * 64.0) as u32;
                        if !ch.is_whitespace() {
                            r.glyph(&mut self.fonts, g, at, cy + dy + size * 0.34, c, 1.0);
                        }
                        at += cell * unicode_width::UnicodeWidthChar::width(ch).unwrap_or(1) as f32;
                    }
                }
                Piece::Box(b, radius) => {
                    let b = Rect::new(a.x + b.x, b.y + dy, b.w, b.h);
                    r.rect(b, radius * t.round.min(1.6), t.surface_highest, 0.7);
                }
                Piece::Line(b, ink) => {
                    let c = color(self, *ink);
                    r.rect(Rect::new(a.x + b.x, b.y + dy, b.w, b.h), b.w.min(b.h) / 2.0, c, if *ink == Ink::Dim { 0.35 } else { 0.8 });
                }
                Piece::Link(b, n) => {
                    let b = Rect::new(a.x + b.x, b.y + dy, b.w, b.h);
                    let action = Action::Link(page.links[*n].clone());
                    let on = self.hover_action.as_ref() == Some(&action);
                    r.rect(Rect::new(b.x, b.y + b.h - self.scale, b.w, self.scale.max(1.0)), 0.0, t.accent, if on { 1.0 } else { 0.35 });
                    let rect = r.visible(b);
                    if rect.w > 0.0 && rect.h > 0.0 {
                        self.zones.push(crate::ui::Zone { rect, radius: 0.0, action });
                    }
                }
            }
        }
        self.preview.page = page;
        if most > 0.0 {
            let h = (a.h * a.h / (a.h + most)).max(px(36.0));
            let y = a.y + (a.h - h) * ((a.y - dy) / most).clamp(0.0, 1.0);
            r.rect(Rect::new(a.x + a.w - px(7.0), y, px(4.0), h), px(2.0), mix(t.border, t.accent, 0.35), 0.9);
        }
        r.rect(Rect::new(a.x, a.y, px(1.0).max(1.0), a.h), 0.0, t.border, 1.0);
        r.unclip(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(b: &Block) -> String {
        b.spans.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn reads_blocks() {
        let (b, links) = parse("# Hi *you*\n\ntext [a](b.md)\nmore\n\n- [x] one\n- two\n  1. in\n\n> quote\n\n```rs\nfn a()\n```\n\n| a | b |\n|-|-|\n| 1 | `2` |\n\n---\n<b>x</b>");
        let seen: Vec<_> = b.iter().map(|b| (b.line, b.depth, b.marker.as_deref(), text(b))).collect();
        assert_eq!(&seen[..6], [
            (0, 0, None, "Hi you".into()),
            (2, 0, None, "text a more".into()),
            (5, 1, Some("☑"), "one".into()),
            (6, 1, Some("•"), "two".into()),
            (7, 2, Some("1."), "in".into()),
            (9, 1, None, "quote".into()),
        ] as [(usize, usize, Option<&str>, String); 6]);
        assert_eq!((b[5].quotes, &b[6].shape), (1, &Shape::Code("rs".into())));
        let Shape::Table(_, rows) = &b[7].shape else { panic!("{:?}", b[7]) };
        assert!(rows.len() == 2 && rows[0][0][0].bold && rows[1][1][0].mono);
        assert_eq!((&b[8].shape, text(&b[9]).as_str()), (&Shape::Rule, "<b>x</b>"));
        assert_eq!(links, ["b.md"]);
        assert_eq!(slug("What's new: 2.0"), "whats-new-20");
    }

    #[test]
    fn lays_out() {
        let mut fonts = Fonts::new("Google Sans Flex", "Google Sans Code").unwrap();
        fonts.set_mono_size(15.0).unwrap();
        let (blocks, _) = parse(&format!("{}\n\n```\n{}\n```\n\n| {} | b |\n|-|-|\n| 1 | 2 |\n", "word ".repeat(60), "x".repeat(300), "long ".repeat(50)));
        let mut l = Layout { fonts: &mut fonts, s: 1.0, page: Page::default() };
        let mut y = 0.0;
        for (i, b) in blocks.iter().enumerate() {
            let next = l.block(b, i.checked_sub(1).map(|i| &blocks[i]), (20.0, 300.0), y);
            assert!(next > y + 20.0);
            y = next;
        }
        for p in &l.page.pieces {
            if let Piece::Box(r, _) | Piece::Line(r, _) = p {
                assert!(r.x >= 19.0 && r.x + r.w <= 321.0, "{r:?}");
            }
        }
    }
}
