//! How Quill looks. Every frame draws everything and notes what can be clicked.

use flamenco_ui::anim::Anim;
use crate::files::Entry;
use crate::document::{Doc, Row};
use crate::menu::{name_of, Press, Sheet, KEYS};
use flamenco_ui::render::{Rect, Renderer};
use crate::settings::{Card, Kind as Setting};
use crate::spell;
use crate::syntax::Kind;
use crate::theme::{mix, Rgb};
use crate::ui::{Action, Answer, Dialog, Focus, PickMode, Ui, Zone};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub const PICK_ROWS: usize = 8;
const HEADER: f32 = 56.0;
const STATUS: f32 = 38.0;
const MAP: f32 = 92.0;
const PANEL: f32 = 190.0;
const ROW: f32 = 34.0;

// Material Symbols
const ADD: char = '\u{e145}';
const CLOSE: char = '\u{e14c}';
const CHEVRON: char = '\u{e409}';
const UP: char = '\u{e316}';
const DOWN: char = '\u{e313}';
const FILE: char = '\u{e873}';
const FOLDER: char = '\u{e2c7}';
const SEARCH: char = '\u{e8b6}';
const TUNE: char = '\u{e429}';
const MINIMIZE: char = '\u{e15b}';
const EXPAND: char = '\u{f830}';
const COLLAPSE: char = '\u{f507}';
const CASE: char = '\u{f6f1}';
const WORD: char = '\u{f6f0}';
const REGEX: char = '\u{f750}';
const SCOPE: char = '\u{e162}';
const MENU: char = '\u{e5d4}';
const CHECK: char = '\u{e5ca}';

struct Look {
    size: f32,
    weight: u16,
    color: Rgb,
}

/// Where the visible text is, for boxes behind it and lines under it.
struct Grid {
    left: f32,
    top: f32,
    cell: (f32, f32),
    /// visible lines and rows
    lines: Range<usize>,
    rows: Range<usize>,
    /// each visible line's rows, and the row it starts at
    flows: Vec<(usize, Vec<Row>)>,
}

impl Grid {
    /// A range of text as a box on each visible row.
    fn boxes(&self, doc: &Doc, range: &Range<usize>) -> Vec<Rect> {
        let mut out = Vec::new();
        let (from, to) = (doc.text.char_to_line(range.start), doc.text.char_to_line(range.end) + 1);
        for n in self.lines.start.max(from)..self.lines.end.min(to) {
            let (row, rows) = &self.flows[n - self.lines.start];
            let (start, end) = (doc.text.line_to_char(n), doc.line_end(n));
            for (i, r) in rows.iter().enumerate().filter(|(i, _)| self.rows.contains(&(row + i))) {
                let until = rows.get(i + 1).map_or(end, |r| start + r.start);
                let (from, to) = (range.start.max(start + r.start), range.end.min(until));
                // a selected line break shows as a bit of extra width
                let more = if until == end && range.end > end { 0.6 } else { 0.0 };
                if from < to || from == to && more > 0.0 {
                    let cell = |p: usize| (r.hang + doc.column(p) - r.col) as f32;
                    let (x, x2) = (cell(from), cell(to) + more);
                    let (w, h) = self.cell;
                    out.push(Rect::new(self.left + x * w, self.top + (row + i) as f32 * h, (x2 - x) * w, h));
                }
            }
        }
        out
    }
}

/// A picker's title, and what to type in it.
pub fn picker_texts(mode: PickMode) -> (&'static str, &'static str) {
    match mode {
        PickMode::Open => ("Open", "Type a path"),
        PickMode::SaveAs => ("Save as", "Type a path"),
        PickMode::Line => ("Go to line", "Line number"),
        PickMode::Recent => ("Recent files", "Part of a name"),
        PickMode::Pdf => ("Save as PDF", "Type a path"),
        PickMode::NewFile => ("New file", "Name"),
        PickMode::NewFolder => ("New folder", "Name"),
        PickMode::Rename => ("Rename", "New name"),
    }
}

/// Other places in a line where a word stands alone.
fn copies(line: &[char], word: &[char]) -> Vec<Range<usize>> {
    let edge = |c: Option<&char>| !c.is_some_and(|c| crate::document::is_word(*c));
    (0..(line.len() + 1).saturating_sub(word.len()))
        .filter(|i| line[*i..].starts_with(word) && edge(i.checked_sub(1).map(|p| &line[p])) && edge(line.get(i + word.len())))
        .map(|i| i..i + word.len())
        .collect()
}

impl Ui {
    fn side_width(&self) -> f32 {
        self.px(self.view.side)
    }

    pub fn tint(&self, k: Kind) -> (Rgb, bool) {
        let t = &self.theme;
        let c = match k {
            Kind::Text => t.fg,
            Kind::Comment => t.dim,
            Kind::Str => t.success,
            Kind::Number => t.warning,
            Kind::Keyword | Kind::Key | Kind::Strong => t.keyword,
            Kind::Type => t.cyan,
            Kind::Call | Kind::Code => t.blue,
            Kind::Heading => t.accent2,
            Kind::Removed => t.error,
            Kind::Punct => mix(t.fg, t.dim, 0.6),
        };
        (c, k.bold())
    }

    fn px(&self, v: f32) -> f32 {
        (v * self.scale).round()
    }

    fn rad(&self, v: f32) -> f32 {
        v * self.scale * self.theme.round.min(1.6)
    }

    fn zone(&mut self, r: &Renderer, rect: Rect, radius: f32, action: Action) {
        let rect = r.visible(rect);
        if rect.w > 0.0 && rect.h > 0.0 {
            self.zones.push(Zone { rect, radius, action });
        }
    }

    /// How hovered and how pressed something is, 0 to 1.
    fn feel(&mut self, action: &Action, now: Instant) -> (f32, f32) {
        let hovered = self.hover_action.as_ref() == Some(action);
        let held = hovered && self.held.as_ref() == Some(action);
        let m = &self.theme.motion;
        let one = |map: &mut std::collections::HashMap<Action, Anim>, on: bool, m| {
            if !on && !map.contains_key(action) {
                return 0.0;
            }
            let a = map.entry(action.clone()).or_insert(Anim::new(0.0));
            a.to(on as u8 as f32, now, m);
            a.get(now)
        };
        (one(&mut self.hover, hovered, m.color), one(&mut self.press, held, m.spring))
    }

    /// Text centered on `cy`. Returns its width.
    fn label(&mut self, r: &mut Renderer, text: &str, x: f32, cy: f32, l: Look) -> f32 {
        let size = l.size * self.scale;
        let (glyphs, width) = self.fonts.shape(text, size, l.weight).clone();
        for (face, id, gx) in glyphs {
            let g = crate::text::Glyph { face, id, weight: l.weight, size: (size * 64.0) as u32, shift: 0, fill: false };
            r.glyph(&mut self.fonts, g, x + gx, cy + size * 0.36, l.color, 1.0);
        }
        width
    }

    fn translated(&self,text:&str) -> String {
        self.source.tr(text).to_owned()
    }

    fn width(&mut self, text: &str, size: f32, weight: u16) -> f32 {
        self.fonts.shape(text, size * self.scale, weight).1
    }

    /// Shortened with an ellipsis to fit. Paths lose their start, names their end.
    fn fit(&mut self, text: &str, size: f32, weight: u16, max: f32, path: bool) -> String {
        if self.width(text, size, weight) <= max {
            return text.to_owned();
        }
        let chars: Vec<char> = text.chars().collect();
        let cut = |n: usize| -> String {
            if path {
                std::iter::once('…').chain(chars[chars.len() - n..].iter().copied()).collect()
            } else {
                chars[..n].iter().copied().chain(['…']).collect()
            }
        };
        let (mut lo, mut hi) = (0, chars.len());
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if self.width(&cut(mid), size, weight) <= max { lo = mid } else { hi = mid }
        }
        cut(lo)
    }

    fn icon(&mut self, r: &mut Renderer, c: char, (cx, cy): (f32, f32), size: f32, fill: bool, color: Rgb) {
        // whole pixels, so icons don't shimmer while they grow
        let px = (size * self.scale * 2.0).round() / 2.0;
        let g = self.fonts.icon(c, px, fill);
        r.glyph(&mut self.fonts, g, cx - px / 2.0, cy + px / 2.0, color, 1.0);
    }

    fn icon_button(&mut self, r: &mut Renderer, rect: Rect, c: char, action: Action, on: bool, now: Instant) {
        let t = self.theme.clone();
        let (hover, press) = self.feel(&action, now);
        let danger = action == Action::Close || matches!(action, Action::CloseTab(_));
        let radius = self.rad(11.0);
        let shrink = if t.motion.spatial { press * self.px(3.0) } else { 0.0 };
        let shape = rect.inset(shrink);
        let base = if on { mix(t.surface_high, t.accent, 0.28) } else { t.surface_highest };
        let (fill, ink) = if danger { (t.error, mix(t.fg, t.bg, hover)) } else { (base, t.fg) };
        if hover > 0.0 && !danger {
            r.glow(shape, radius, self.px(14.0), t.accent, 0.20 * hover);
        }
        r.rect(shape, radius, fill, if on { 1.0 } else { hover });
        let size = 20.0 * (rect.h / self.px(38.0)).min(1.0) * (1.0 - 0.12 * press);
        self.icon(r, c, rect.center(), size, false, ink);
        self.zone(r, rect, radius, action);
    }

    /// The ripple of a click, above what was clicked.
    fn ripples(&mut self, r: &mut Renderer, now: Instant) {
        self.ripples.retain(|p| p.grow.active(now));
        for p in &self.ripples {
            let (rect, radius) = p.zone;
            let far = (rect.w.hypot(rect.h)) * p.grow.get(now);
            let old = r.clip(rect, radius);
            let c = Rect::new(p.at.0 - far, p.at.1 - far, 2.0 * far, 2.0 * far);
            r.glow(c, far, self.scale * 6.0, self.theme.accent2, 0.30 * (1.0 - p.grow.get(now)));
            r.unclip(old);
        }
    }

    pub fn draw(&mut self, r: &mut Renderer, (w, h): (f32, f32), now: Instant) {
        if std::mem::take(&mut self.stale_glyphs) {
            r.clear_glyphs();
        }
        self.size = (w, h);
        self.update_matches();
        let t = self.theme.clone();
        self.hover_action = self.hovered();
        self.zones.clear();

        r.rect(Rect::new(0.0, 0.0, w, h), 0.0, t.bg, 1.0);
        let (head, foot) = (self.px(HEADER), self.px(STATUS));
        let body = Rect::new(0.0, head, w, (h - head - foot).max(0.0));
        let side = (self.side_width() * self.side.get(now)).round();
        let panel = (self.px(PANEL).min(body.h * 0.5) * self.panel_card.get(now).clamp(0.0, 1.0)).round();
        self.panes(r, Rect::new(side, body.y, w - side, body.h - panel), now);
        if panel > 0.0 {
            self.output(r, Rect::new(side, body.y + body.h - panel, w - side, panel), now);
        }
        if side > 0.0 {
            self.sidebar(r, Rect::new(0.0, body.y, side, body.h), now);
        }
        self.header(r, Rect::new(0.0, 0.0, w, head), now);
        self.status(r, Rect::new(0.0, h - foot, w, foot), now);
        self.find_bar(r, body, now);
        self.options(r, body, now);
        self.toast_bar(r, body, now);
        self.menu_box(r, now);
        self.sheet_box(r, now);
        self.picker_box(r, now);
        self.dialog_box(r, now);
        self.ripples(r, now);
        if let Some(zone) = self.zones.iter().find(|z| self.keyboard.as_ref()==Some(&z.action)) {
            r.outline(zone.rect, zone.radius, self.px(2.0), t.accent2, 1.0);
        }
        self.hover.retain(|_, a| a.active(now) || a.target() > 0.0);
        self.press.retain(|_, a| a.active(now) || a.target() > 0.0);
        if self.outline {
            let radius = if self.round { self.rad(12.0) } else { 0.0 };
            let c = if self.focused { mix(t.border, t.accent2, 0.55) } else { t.border };
            r.outline(Rect::new(0.0, 0.0, w, h), radius, self.px(1.0).max(1.0), c, 1.0);
        }
    }

    fn header(&mut self, r: &mut Renderer, a: Rect, now: Instant) {
        let t = self.theme.clone();
        r.rect(a, 0.0, t.surface, 1.0);
        self.zone(r, a, 0.0, Action::Title);
        let cy = a.y + a.h / 2.0;
        let (gap, b) = (self.px(4.0), self.px(38.0));
        let top = (cy - b / 2.0).round();

        // the feather hides and shows the sidebar
        let name = self.width("Quill", 16.0, 600);
        let logo = Rect::new(self.px(10.0), top, self.px(10.0 + 24.0 + 9.0 + 12.0) + name, b);
        let (hover, press) = self.feel(&Action::Side, now);
        r.rect(logo.inset(press * self.px(2.0)), self.rad(11.0), t.surface_highest, hover);
        if hover > 0.0 {
            r.glow(logo, self.rad(11.0), self.px(14.0), t.accent, 0.16 * hover);
        }
        let size = self.px(24.0);
        let (lx, ly) = (logo.x + self.px(10.0), (cy - size / 2.0).round());
        for (slit, color) in [(0, t.accent), (1, mix(t.surface, t.surface_highest, hover))] {
            let g = self.fonts.drawing(slit, size);
            r.glyph(&mut self.fonts, g, lx, ly, color, 1.0);
        }
        self.label(r, "Quill", lx + self.px(33.0), cy, Look { size: 16.0, weight: 600, color: t.fg });
        self.zone(r, logo, self.rad(11.0), Action::Side);

        // from the right: window buttons, then tools
        let mut x = a.w - self.px(10.0);
        let expand = if self.maximized { COLLAPSE } else { EXPAND };
        for (c, action, on) in [
            (CLOSE, Action::Close, false),
            (expand, Action::Maximize, false),
            (MINIMIZE, Action::Minimize, false),
            (' ', Action::Block, false),
            (MENU, Action::Menu, self.menu_open() && self.menu.main()),
            (TUNE, Action::Options, self.options_card.target() == 1.0),
            (SEARCH, Action::Find, self.finding()),
        ] {
            if c == ' ' {
                x -= self.px(8.0);
                r.rect(Rect::new(x, cy - self.px(10.0), self.px(1.0).max(1.0), self.px(20.0)), 0.0, t.border, 1.0);
                x -= self.px(8.0) - gap;
                continue;
            }
            x -= b;
            self.icon_button(r, Rect::new(x, top, b, b), c, action, on, now);
            x -= gap;
        }

        // tabs, as wide as fits
        let left = logo.x + logo.w + self.px(10.0);
        let room = (x - left - b - 2.0 * gap).max(0.0);
        let n = self.tabs.len() as f32;
        let tw = (room / n).clamp(self.px(124.0), self.px(176.0)).floor();
        let spill = (tw * n - room).max(0.0);
        let offset = (tw * (self.cur as f32 + 0.5) - room / 2.0).clamp(0.0, spill).round();
        let m = t.motion.clone();
        let alone = self.tabs.len() == 1;
        for i in 0..self.tabs.len() {
            let to = tw * i as f32;
            if self.tab_drag.is_some_and(|d| d.0 == self.tabs[i].id) {
                continue; // it follows the pointer
            }
            let x = &mut self.tabs[i].x;
            // a new tab appears in place, the others make room
            if x.target() < -9e5 || alone {
                x.jump(to);
            } else {
                x.to(to, now, m.enter);
            }
        }
        self.strip.to(offset, now, m.enter);
        let from = left - self.strip.get(now);
        (self.tab_left, self.tab_wide) = (from, tw);
        if self.tab_drag.is_some_and(|d| d.0 == self.tabs[self.cur].id) {
            self.pill.jump(self.tabs[self.cur].x.get(now));
        } else {
            self.pill.to(tw * self.cur as f32, now, (m.enter.0, m.spring.1));
        }
        let strip = Rect::new(left, a.y, room.min(tw * n), a.h);
        let old = r.clip(strip, 0.0);
        let pill = Rect::new(from + self.pill.get(now), top, tw - gap, b);
        let radius = self.rad(11.0);
        // a dragged tab goes over the others, so it's drawn last
        let dragged = self.tab_drag.and_then(|d| self.tabs.iter().position(|t| t.id == d.0));
        let order: Vec<usize> = (0..self.tabs.len()).filter(|i| Some(*i) != dragged).chain(dragged).collect();
        for (n, i) in order.into_iter().enumerate() {
            if dragged.map_or(n == 0, |d| d == i) {
                r.glow(pill, radius, self.px(16.0), t.accent, 0.35);
                r.rect(pill, radius, t.accent, 1.0);
            }
            let name = self.name_of(i);
            let tab = &mut self.tabs[i];
            let (id, shown, dirty) = (tab.id, tab.shown.get(now), tab.doc.dirty());
            tab.dot.to(dirty as u8 as f32, now, m.spring);
            let dot = tab.dot.get(now);
            let rect = Rect::new((from + tab.x.get(now)).round(), top, tw - gap, b);
            // letters turn as the pill passes under them
            let under = (1.0 - (pill.x - rect.x).abs() / tw).clamp(0.0, 1.0);
            let (hover, _) = self.feel(&Action::Tab(id), now);
            let (close, _) = self.feel(&Action::CloseTab(id), now);
            // about to leave for a window of its own
            let leaving = self.tab_drag.is_some_and(|d| d.0 == id && d.2);
            r.alpha = if leaving { 0.35 } else { shown };
            if self.split.as_ref().is_some_and(|s| s.id == id) && self.splitting() {
                r.outline(rect, radius, self.px(1.0).max(1.0), t.accent, 0.45);
            }
            r.rect(rect, radius, t.surface_highest, 0.9 * hover.max(close) * (1.0 - under));
            let ink = mix(mix(t.dim, t.fg, hover), t.on_accent, under);
            self.zone(r, rect, radius, Action::Tab(id));
            let (pad, x_size) = (self.px(13.0), self.px(24.0));
            let text = self.fit(&name, 13.5, 500, rect.w - pad - x_size - self.px(20.0), false);
            let tx = rect.x + pad;
            let wide = self.label(r, &text, tx, cy, Look { size: 13.5, weight: 500, color: ink });
            let d = self.px(7.0) * dot.max(0.0);
            r.rect(Rect::new(tx + wide + self.px(11.0) - d / 2.0, cy - d / 2.0, d, d), d, ink, 1.0);
            let cross = Rect::new(rect.x + rect.w - x_size - self.px(7.0), cy - x_size / 2.0, x_size, x_size);
            r.rect(cross, self.rad(8.0), t.error, close);
            self.icon(r, CLOSE, cross.center(), 15.0, false, mix(ink, t.bg, close));
            self.zone(r, cross, self.rad(8.0), Action::CloseTab(id));
            r.alpha = 1.0;
        }
        r.unclip(old);
        let plus = Rect::new(strip.x + strip.w + gap, top, b, b);
        self.icon_button(r, plus, ADD, Action::NewTab, false, now);

        let line = self.px(1.0).max(1.0);
        r.rect(Rect::new(0.0, a.h - line, a.w, line), 0.0, t.border, 1.0);
        // a light runs along the edge when a file is saved
        if self.sweep.active(now) {
            let at = self.sweep.get(now) * 1.6 - 0.3;
            let (half, thick) = (a.w * 0.3, self.px(2.0));
            let (y, x) = (a.h - thick, a.w * at);
            r.glow(Rect::new(x - half * 0.5, y, half, thick), 1.0, self.px(9.0), t.accent2, 0.6);
            r.gradient(Rect::new(x - half, y, half, thick), 0.0, t.accent2, 0.0, 1.0);
            r.gradient(Rect::new(x, y, half, thick), 0.0, t.accent2, 1.0, 0.0);
        }
    }

    fn sidebar(&mut self, r: &mut Renderer, a: Rect, now: Instant) {
        let t = self.theme.clone();
        let old = r.clip(a, 0.0);
        r.rect(a, 0.0, t.surface, 1.0);
        self.zone(r, a, 0.0, Action::Sidebar);
        let full = self.side_width();
        // slides in from the left edge, instead of being squeezed
        let x = a.x + a.w - full;
        let root = self.root.clone();
        let scroll = self.side_scroll.get(now).round();
        let mut y = a.y + self.px(10.0) - scroll;
        let title = root.file_name().map_or("/".into(), |n| n.to_string_lossy().into_owned());
        let title = self.fit(&title, 13.5, 600, full - self.px(56.0), false);
        self.icon(r, FOLDER, (x + self.px(26.0), y + self.px(ROW) / 2.0), 19.0, true, t.accent);
        self.label(r, &title, x + self.px(44.0), y + self.px(ROW) / 2.0, Look { size: 13.5, weight: 600, color: t.fg });
        y += self.px(ROW);
        let current = self.tabs[self.cur].doc.path.clone();
        let end = self.folder(r, &root, (x, y, 1), (a.y, a.y + a.h), current.as_deref(), now);
        self.side_height = (end + scroll - a.y - a.h + self.px(10.0)).max(0.0);
        if self.side_scroll.target() > self.side_height && !self.open_dirs.values().any(|d| d.active(now)) {
            self.side_scroll.to(self.side_height, now, t.motion.shift);
        }
        r.unclip(old);
        let line = self.px(1.0).max(1.0);
        let edge = Rect::new(a.x + a.w - self.px(5.0), a.y, self.px(8.0), a.h);
        let (hover, _) = self.feel(&Action::SideEdge, now);
        r.rect(Rect::new(a.x + a.w - line, a.y, line, a.h), 0.0, mix(t.border, t.accent, hover), 1.0);
        self.zone(r, edge, 0.0, Action::SideEdge);
    }

    /// The rows of one folder. Returns where the next row goes.
    fn folder(&mut self, r: &mut Renderer, dir: &Path, (x, mut y, depth): (f32, f32, usize), view: (f32, f32), current: Option<&Path>, now: Instant) -> f32 {
        let t = self.theme.clone();
        let entries: Vec<Entry> = self.tree.get(dir, self.view.hidden).to_vec();
        let (row, full) = (self.px(ROW), self.side_width());
        for e in entries {
            let rect = Rect::new(x + self.px(8.0), y, full - self.px(16.0), row - self.px(2.0));
            if y + row > view.0 && y < view.1 {
                let action = Action::Path(e.path.clone(), e.dir);
                let (hover, press) = self.feel(&action, now);
                let on = current == Some(e.path.as_path());
                let radius = self.rad(9.0);
                if on {
                    r.rect(rect, radius, mix(t.surface_high, t.accent, 0.22), 1.0);
                    r.outline(rect, radius, self.scale, t.accent, 0.35);
                } else {
                    r.rect(rect, radius, t.surface_highest, hover);
                }
                let cy = rect.y + rect.h / 2.0;
                let push = if t.motion.spatial { self.px(3.0) * hover.max(press) } else { 0.0 };
                let ix = rect.x + self.px(6.0 + 14.0 * depth as f32) + push;
                let ink = if on { t.fg } else { mix(t.dim, t.fg, hover) };
                if e.dir {
                    let open = self.open_dirs.get(&e.path).map_or(0.0, |a| a.get(now));
                    self.icon(r, if open > 0.5 { DOWN } else { CHEVRON }, (ix, cy), 16.0, false, t.dim);
                }
                self.icon(r, if e.dir { FOLDER } else { FILE }, (ix + self.px(17.0), cy), 17.0 + hover, e.dir, if e.dir { t.accent } else { ink });
                let tx = ix + self.px(33.0);
                let name = self.fit(&e.name, 13.0, 500, rect.x + rect.w - tx - self.px(8.0), false);
                self.label(r, &name, tx, cy, Look { size: 13.0, weight: 500, color: ink });
                self.zone(r, rect, radius, action);
            }
            y += row;
            let open = self.open_dirs.get(&e.path).map_or(0.0, |a| a.get(now)).clamp(0.0, 1.0);
            if e.dir && open > 0.0 && depth < 24 {
                // how tall it is inside, then only part of that while it opens
                let tall = self.height(&e.path, depth + 1, now);
                let part = (tall * open).round();
                let clip = r.clip(Rect::new(x, y, full, part), 0.0);
                let alpha = r.alpha;
                r.alpha *= open;
                self.folder(r, &e.path, (x, y - (tall - part) * 0.35, depth + 1), view, current, now);
                r.alpha = alpha;
                r.unclip(clip);
                y += part;
            }
        }
        y
    }

    fn height(&mut self, dir: &Path, depth: usize, now: Instant) -> f32 {
        let dirs: Vec<PathBuf> = self.tree.get(dir, self.view.hidden).iter().filter(|e| e.dir).map(|e| e.path.clone()).collect();
        let mut h = self.tree.get(dir, self.view.hidden).len() as f32 * self.px(ROW);
        for d in dirs {
            let open = self.open_dirs.get(&d).map_or(0.0, |a| a.get(now)).clamp(0.0, 1.0);
            if open > 0.0 && depth < 24 {
                h += (self.height(&d, depth + 1, now) * open).round();
            }
        }
        h
    }

    /// One text, or two side by side.
    fn panes(&mut self, r: &mut Renderer, e: Rect, now: Instant) {
        let s = self.split_card.get(now).clamp(0.0, 1.0);
        if s == 0.0 && !self.splitting() {
            self.split = None;
        }
        let Some(right) = self.split.as_ref().map(|s| s.right) else {
            let half = (e.w / 2.0).floor();
            let part = (half * self.preview_card.get(now).clamp(0.0, 1.0)).round();
            self.editor(r, Rect::new(e.x, e.y, e.w - part, e.h), true, now);
            if part > 0.0 {
                self.draw_preview(r, Rect::new(e.x + e.w - part, e.y, part, e.h), half, now);
            }
            return;
        };
        let half = (e.w / 2.0).floor();
        let part = (half * s).round();
        let (own, other) = if right {
            (Rect::new(e.x + part, e.y, e.w - part, e.h), Rect::new(e.x + part - half, e.y, half, e.h))
        } else {
            (Rect::new(e.x, e.y, e.w - part, e.h), Rect::new(e.x + e.w - part, e.y, half, e.h))
        };
        let old = r.clip(e, 0.0);
        // the other side is drawn as if it were in use, for as long as that takes
        let (here, follow) = (self.tabs[self.cur].id, std::mem::take(&mut self.follow));
        self.flip();
        let foreign = self.tabs[self.cur].id != here;
        let matches = if foreign { std::mem::take(&mut self.matches) } else { Vec::new() };
        self.editor(r, other, false, now);
        if foreign {
            self.matches = matches;
        }
        self.flip();
        self.follow = follow;
        if self.splitting() {
            self.zone(r, other, 0.0, Action::Pane);
        }
        self.editor(r, own, true, now);
        let t = &self.theme;
        let line = self.px(1.0).max(1.0);
        let x = if right { own.x } else { other.x };
        r.rect(Rect::new(x - line, e.y, line, e.h), 0.0, t.border, 1.0);
        r.gradient(Rect::new(own.x, e.y, own.w, self.px(2.0)), 0.0, t.accent, 0.8 * s, 0.1 * s);
        r.unclip(old);
    }

    fn editor(&mut self, r: &mut Renderer, a: Rect, active: bool, now: Instant) {
        let t = self.theme.clone();
        let (m, motion) = (self.fonts.metrics, t.motion.clone());
        let old = r.clip(a, 0.0);
        if active {
            self.zone(r, a, 0.0, Action::Editor);
        }

        let lines = self.tabs[self.cur].doc.text.len_lines();
        let digits = lines.to_string().len().max(3) as f32;
        let g = self.gutter.get(now);
        let gutter = (self.px(22.0) + g * (digits * m.width * 0.88 + self.px(22.0))).round();
        let pad = self.px(12.0);
        let map = (self.px(MAP) * self.knobs[5].get(now)).round();
        let area = Rect::new(a.x + gutter, a.y + pad, (a.w - gutter - map - self.px(16.0)).max(m.width), (a.h - pad).max(m.height));
        self.text_area = area;
        self.areas[0] = area;
        self.flow(digits);
        self.settle(area, now);

        let content = if active { self.content.get(now) } else { 1.0 };
        let drop = if motion.spatial { ((1.0 - content) * self.px(12.0)).round() } else { 0.0 };
        let (cur, focused) = (self.cur, active && self.focused && self.focus == Focus::Editor);
        let tab = &self.tabs[cur];
        let (sx, sy) = (tab.scroll.0.get(now).round(), tab.scroll.1.get(now).round());
        let (cx, cy) = (tab.caret.0.get(now), tab.caret.1.get(now));
        let sel = tab.doc.selection();
        let top = area.y - sy + drop;
        r.alpha = content;

        // the current line
        let glow = self.glow.get(now) * if sel.is_empty() { 1.0 } else { 0.35 } * if active { 1.0 } else { 0.4 };
        let band = Rect::new(a.x, (top + cy).round(), a.w, m.height);
        r.gradient(band, 0.0, t.accent, 0.20 * glow, 0.03 * glow);
        r.rect(Rect::new(a.x, band.y, self.px(3.0), m.height), self.px(1.5), t.accent, glow);

        let top_row = ((sy - pad) / m.height).floor().max(0.0) as usize;
        let end_row = ((sy + a.h) / m.height).ceil() as usize + 1;
        let (first, last) = (tab.doc.line_at(top_row).0, tab.doc.line_at(end_row).0 + 1);
        let left = area.x - sx;
        let grid = Grid {
            left,
            top,
            cell: (m.width, m.height),
            lines: first..last,
            rows: top_row..end_row,
            flows: (first..last).map(|n| (tab.doc.row_of(n), if tab.doc.hidden(n) { Vec::new() } else { tab.doc.rows_in(n) })).collect(),
        };
        // blocks that fold: a chevron while the pointer is in the margin, or for as long as it's folded
        let gut = Rect::new(a.x, a.y, gutter, a.h);
        let near = active && self.pointer.is_some_and(|p| gut.has(p));
        let folds: Vec<(usize, bool)> = (first..last)
            .filter(|n| !tab.doc.hidden(*n))
            .map(|n| (n, tab.doc.folded(n)))
            .filter(|(n, shut)| *shut || near && tab.doc.foldable(*n))
            .collect();
        let changes = &tab.git.marks;
        for &(n, mark) in &changes[changes.partition_point(|(n,_)| *n < first)..changes.partition_point(|(n,_)| *n < last)] {
            if !(first..last).contains(&n) || tab.doc.hidden(n) { continue; }
            use crate::project::Mark;
            let y = top + tab.doc.row_of(n) as f32 * m.height;
            let (color, y, h) = match mark {
                Mark::Added => (t.success, y, grid.flows[n - first].1.len() as f32 * m.height),
                Mark::Changed => (t.blue, y, grid.flows[n - first].1.len() as f32 * m.height),
                // lines are gone here, so it only points between two
                Mark::Deleted => (t.error, y - self.px(3.0), self.px(6.0)),
            };
            let w = self.px(if mark == Mark::Deleted { 7.0 } else { 3.0 });
            r.rect(Rect::new(a.x + self.px(4.0), y, w, h), self.px(1.5), color, 0.9);
        }
        let marks = tab.doc.marked_lines();
        for n in marks.into_iter().filter(|n| (first..last).contains(n) && !tab.doc.hidden(*n)) {
            let y = top + grid.flows[n - first].0 as f32 * m.height + m.height / 2.0;
            let g = self.fonts.drawing(2, self.px(15.0));
            let (x, y) = (a.x + self.px(5.0), (y - self.px(7.5)).round());
            r.glyph(&mut self.fonts, g, x, y, t.accent, 1.0);
        }
        if g > 0.0 {
            for n in first..last {
                if tab.doc.hidden(n) { continue; }
                let s = (n + 1).to_string();
                let step = m.width * 0.88;
                let x = a.x + self.px(22.0) + (digits - s.len() as f32) * step - (1.0 - g) * self.px(20.0);
                let (row, rows) = &grid.flows[n - first];
                let y = *row as f32 * m.height;
                let end = y + (rows.len() - 1) as f32 * m.height;
                let near = 1.0 - ((cy.clamp(y, end) - cy).abs() / m.height).min(1.0);
                let color = mix(mix(t.dim, t.bg, 0.38), t.accent2, near);
                for (i, c) in s.chars().enumerate() {
                    let mut glyph = self.fonts.code(c, false);
                    glyph.size = (glyph.size as f32 * 0.88) as u32;
                    r.glyph(&mut self.fonts, glyph, x + i as f32 * step, top + y + m.ascent, color, g);
                }
            }
        }

        for &(n, shut) in &folds {
            let (y, side) = (top + grid.flows[n - first].0 as f32 * m.height, self.px(20.0));
            let b = Rect::new(a.x + gutter - side - self.px(1.0), y, side, m.height);
            let action = Action::Fold(n);
            let (hover, _) = if active { self.feel(&action, now) } else { (0.0, 0.0) };
            self.icon(r, if shut { CHEVRON } else { DOWN }, b.center(), 16.0 + 2.0 * hover, false, mix(if shut { t.accent2 } else { t.dim }, t.fg, hover));
            if active {
                self.zone(r, b, self.rad(5.0), action);
            }
        }

        let text_clip = r.clip(Rect::new(a.x + gutter - self.px(4.0), a.y, a.w - gutter - map + self.px(4.0), a.h), 0.0);
        let margin = self.knobs[6].get(now);
        if margin > 0.0 {
            let column = self.tabs[cur].doc.style.margin.unwrap_or(self.config.editor.margin);
            let x = (left + column as f32 * m.width).round();
            r.rect(Rect::new(x, a.y, self.px(1.0).max(1.0), a.h), 0.0, mix(t.border, t.accent, 0.25), margin);
        }

        // the visible lines, with their colors
        let texts: Vec<(Vec<char>, Vec<Kind>)> = (first..last).map(|n| if self.tabs[cur].doc.hidden(n) { Default::default() } else { self.tabs[cur].doc.colors(n) }).collect();
        // misspelled words, and copies of the selected one
        let (mut wrong, mut same) = (Vec::new(), Vec::new());
        let doc = &self.tabs[cur].doc;
        let word: Vec<char> = if self.view.copies && (2..200).contains(&sel.len()) { doc.selected().chars().collect() } else { Vec::new() };
        let word = if word.iter().all(|c| crate::document::is_word(*c)) { word } else { Vec::new() };
        let mut unknown = Vec::new();
        for (n, (line, kinds)) in (first..last).zip(&texts) {
            let start = doc.text.line_to_char(n);
            let place = |r: Range<usize>| start + r.start..start + r.end;
            if let Some(s) = self.speller.as_mut().filter(|_| line.len() < 20_000) {
                let words = spell::words(line, kinds, doc.lang.prose());
                wrong.extend(s.check(line, words, &mut unknown).into_iter().map(place));
            }
            if !word.is_empty() {
                same.extend(copies(line, &word).into_iter().map(place).filter(|r| *r != sel));
            }
        }
        if let Some(s) = &self.speller {
            s.ask(unknown);
        }

        // behind the text: where find looks, matches, brackets, the selection
        let doc = &self.tabs[cur].doc;
        let (from, to) = (doc.text.line_to_char(first), doc.text.line_to_char(last));
        if let Some((a, b)) = doc.scope.filter(|_| active) {
            for b in grid.boxes(doc, &(a..b)) {
                r.rect(b, 0.0, t.accent2, 0.09);
            }
        }
        for b in same.iter().flat_map(|s| grid.boxes(doc, s)) {
            r.outline(b.inset(self.px(1.0)), self.rad(4.0), self.px(1.0).max(1.0), t.accent, 0.6);
            r.rect(b.inset(self.px(1.0)), self.rad(4.0), t.accent, 0.12);
        }
        let start = self.matches.partition_point(|m| m.end < from);
        for hit in self.matches[start..].iter().take_while(|m| m.start < to) {
            let on = *hit == sel;
            for b in grid.boxes(doc, hit) {
                let b = b.inset(self.px(1.0));
                if on {
                    r.glow(b, self.rad(5.0), self.px(12.0), t.accent, 0.6);
                }
                r.rect(b, self.rad(5.0), t.accent, if on { 0.55 } else { 0.24 });
            }
        }
        if let Some((p, q)) = doc.brackets().filter(|_| focused && sel.is_empty()) {
            for p in [p, q].into_iter().filter(|p| !doc.hidden(doc.text.char_to_line(*p))) {
                let (row, cell) = doc.spot(p);
                let b = Rect::new(left + cell as f32 * m.width, top + row as f32 * m.height, m.width, m.height).inset(self.px(1.0));
                r.outline(b, self.rad(4.0), self.px(1.0).max(1.0), t.accent2, 0.75);
            }
        }
        if !sel.is_empty() && !self.matches.contains(&sel) {
            for b in grid.boxes(doc, &sel) {
                r.rect(b, self.rad(4.0), t.accent, if focused { 0.36 } else { 0.22 });
            }
        }
        for c in doc.extra.iter().filter(|_| active) {
            for b in grid.boxes(doc, &c.range()).into_iter().filter(|b| b.w > 0.0 && !c.range().is_empty()) {
                r.rect(b, self.rad(4.0), t.accent, 0.36);
            }
        }
        // places a snippet leaves to fill in
        for (a, b) in doc.stops.iter().filter(|(a, b)| active && *a >= from && *b <= to) {
            for b in grid.boxes(doc, &(*a..*b)) {
                r.outline(b, self.rad(4.0), self.px(1.0).max(1.0), t.accent2, 0.5);
            }
        }
        for b in wrong.iter().flat_map(|w| grid.boxes(doc, w)) {
            // a wave, out of small steps
            let step = self.px(3.0);
            for i in 0..(b.w / step) as usize {
                let y = b.y + m.ascent + self.px(3.0) + if i % 2 == 0 { 0.0 } else { self.px(1.5) };
                r.rect(Rect::new(b.x + i as f32 * step, y, step, self.px(1.5)), self.px(0.7), t.error, 0.9);
            }
        }

        let lit = if self.matches.contains(&sel) { sel.clone() } else { 0..0 };
        let blanks = self.knobs[7].get(now);
        for (n, (line, kinds)) in (first..last).zip(&texts) {
            let start = self.tabs[cur].doc.text.line_to_char(n);
            let (row, rows) = &grid.flows[n - first];
            let mut sub = 0;
            let (mut col, mut last_x) = (0, 0.0);
            for (i, c) in line.iter().enumerate() {
                let wide = self.tabs[cur].doc.advance(*c, col);
                if rows.get(sub + 1).is_some_and(|r| r.start == i) {
                    sub += 1;
                }
                if row + sub > end_row {
                    break;
                }
                let cell = rows[sub].hang + col - rows[sub].col;
                let x = if wide == 0 { last_x } else { left + cell as f32 * m.width };
                if x > a.x + a.w && rows.len() == 1 {
                    break;
                }
                last_x = x;
                col += wide;
                if row + sub < top_row || x + wide.max(2) as f32 * m.width < a.x + gutter {
                    continue;
                }
                let y = top + (row + sub) as f32 * m.height;
                if c.is_whitespace() {
                    if blanks > 0.0 {
                        let (cy, dot) = ((y + m.height / 2.0).round(), self.px(2.0));
                        if *c == '\t' {
                            let w = wide as f32 * m.width - self.px(5.0);
                            r.gradient(Rect::new(x + self.px(2.0), cy, w, self.px(1.0).max(1.0)), 0.0, t.dim, 0.15 * blanks, 0.7 * blanks);
                        } else {
                            r.rect(Rect::new(x + (m.width - dot) / 2.0, cy, dot, dot), dot, t.dim, 0.6 * blanks);
                        }
                    }
                    continue;
                }
                let (mut color, bold) = self.tint(kinds.get(i).copied().unwrap_or(Kind::Text));
                if lit.contains(&(start + i)) {
                    color = t.fg;
                }
                let glyph = self.fonts.code(*c, bold);
                r.glyph(&mut self.fonts, glyph, x, y + m.ascent, color, 1.0);
            }
        }

        // a folded block ends in a pill that says how much is in it
        for n in folds.iter().filter(|f| f.1).map(|f| f.0) {
            let doc = &self.tabs[cur].doc;
            let Some(hidden) = doc.folds.iter().find(|f| f.start == n + 1).map(|f| f.len()) else { continue };
            let (row, cell) = doc.spot(doc.line_end(n));
            let text = format!("⋯ {hidden}");
            let w = self.width(&text, 11.5, 600) + self.px(14.0);
            let b = Rect::new(left + (cell as f32 + 1.0) * m.width, top + row as f32 * m.height + self.px(2.0), w, m.height - self.px(4.0));
            let action = Action::Fold(n);
            let (hover, _) = if active { self.feel(&action, now) } else { (0.0, 0.0) };
            r.glow(b, b.h, self.px(8.0), t.accent, 0.3 * hover);
            r.rect(b, self.rad(7.0), mix(t.surface_highest, t.accent, 0.2 + 0.3 * hover), 1.0);
            self.label(r, &text, b.x + self.px(7.0), b.y + b.h / 2.0, Look { size: 11.5, weight: 600, color: mix(t.accent2, t.fg, hover) });
            if active {
                self.zone(r, b, self.rad(7.0), action);
            }
        }

        // where dragged text would go
        if let Some(at) = self.drop_at.filter(|_| active) {
            let (row, cell) = self.tabs[cur].doc.spot(at);
            let bar = Rect::new(left + cell as f32 * m.width - self.scale, top + row as f32 * m.height, self.px(2.0), m.height);
            r.glow(bar, self.scale, self.px(10.0), t.accent2, 0.8);
            r.rect(bar, self.scale, t.accent2, 1.0);
        }

        // the caret glides
        let mut at = left + cx;
        if active && !self.ime.0.is_empty() && self.focus == Focus::Editor {
            // what's being composed, over the text until it's done
            let ime = self.ime.clone();
            let cells: Vec<usize> = ime.0.chars().map(|c| self.tabs[cur].doc.advance(c, 0)).collect();
            let y = (top + cy).round();
            let b = Rect::new(at, y, cells.iter().sum::<usize>() as f32 * m.width, m.height);
            r.rect(b, self.rad(3.0), mix(t.bg, t.accent, 0.22), 1.0);
            r.rect(Rect::new(b.x, y + m.height - self.px(4.0), b.w, self.px(1.5)), 0.0, t.accent2, 1.0);
            let mut x = at;
            for (i, c) in ime.0.chars().enumerate() {
                let glyph = self.fonts.code(c, false);
                r.glyph(&mut self.fonts, glyph, x, y + m.ascent, t.fg, 1.0);
                x += cells[i] as f32 * m.width;
                if i + 1 == ime.1 {
                    at = x;
                }
            }
        }
        let light = if focused { self.blink.get(now) } else { 0.35 };
        for c in self.tabs[cur].doc.extra.iter().filter(|c| active && c.at >= from && c.at <= to) {
            let (row, cell) = self.tabs[cur].doc.spot(c.at);
            let bar = Rect::new((left + cell as f32 * m.width).round() - self.scale, (top + row as f32 * m.height).round() + m.height * 0.12, self.px(2.0), m.height * 0.76);
            r.glow(bar, self.scale, self.px(8.0), t.accent, 0.5 * light);
            r.rect(bar, self.scale, t.accent2, light);
        }
        let bar = Rect::new(at.round() - self.scale, (top + cy).round() + m.height * 0.12, self.px(2.0), m.height * 0.76);
        r.glow(bar, self.scale, self.px(8.0), t.accent, 0.75 * light);
        r.rect(bar, self.scale, t.accent2, light);
        r.unclip(text_clip);
        if active && self.focus == Focus::Editor {
            self.caret_box = Rect::new(at, top + cy, self.px(2.0), m.height);
        }

        let doc = &self.tabs[cur].doc;
        if doc.path.is_none() && doc.text.len_chars() == 0 && a.w > self.px(420.0) && a.h > self.px(330.0) && self.ime.0.is_empty() {
            self.welcome(r, a, active, now);
        }
        r.alpha = 1.0;

        if map > 0.0 {
            self.overview(r, Rect::new(a.x + a.w - map, a.y, self.px(MAP), a.h), active, now);
        } else if let Some((len, room)) = self.thumb() {
            let track = Rect::new(a.x + a.w - self.px(14.0), a.y, self.px(14.0), a.h);
            let (hover, _) = if active { self.feel(&Action::ScrollBar, now) } else { (0.0, 0.0) };
            let wide = self.px(4.0) + self.px(4.0) * hover;
            let y = area.y + room * (sy / self.scroll_range()).clamp(0.0, 1.0);
            let thumb = Rect::new(a.x + a.w - self.px(3.0) - wide, y, wide, len - self.px(4.0));
            r.rect(thumb, wide, mix(t.border, t.accent, 0.35 + 0.65 * hover), 0.9);
            if active {
                self.zone(r, track, 0.0, Action::ScrollBar);
            }
        }
        r.unclip(old);
    }

    /// An empty page: the feather, a few keys, and recent files.
    fn welcome(&mut self, r: &mut Renderer, a: Rect, active: bool, now: Instant) {
        let t = self.theme.clone();
        let recents: Vec<PathBuf> = self.recents.iter().take(((a.h / self.scale - 330.0) / 32.0).clamp(0.0, 5.0) as usize).cloned().collect();
        let rows = [("Open a file", "Ctrl O"), ("Recent files", "Ctrl Shift O"), ("All shortcuts", "F1"), ("Menu", "F10")];
        let tall = self.px(94.0 + 30.0 * rows.len() as f32 + 32.0 * recents.len() as f32);
        let (cx, mut y) = (a.x + a.w / 2.0, a.y + (a.h - tall) / 2.0 + self.px(64.0));
        let size = self.px(64.0);
        for (slit, c) in [(0, mix(t.accent, t.bg, 0.35)), (1, t.bg)] {
            let g = self.fonts.drawing(slit, size);
            r.glyph(&mut self.fonts, g, cx - size / 2.0, y - size, c, 1.0);
        }
        y += self.px(30.0);
        for (what, keys) in rows {
            let what = self.source.tr(what).to_owned();
            let w = self.width(&what, 14.0, 500);
            self.label(r, &what, cx - self.px(14.0) - w, y, Look { size: 14.0, weight: 500, color: t.dim });
            self.label(r, keys, cx + self.px(14.0), y, Look { size: 14.0, weight: 600, color: t.fg });
            y += self.px(30.0);
        }
        y += self.px(4.0);
        let w = self.px(380.0).min(a.w - self.px(40.0));
        for p in recents {
            let rect = Rect::new((cx - w / 2.0).round(), y.round(), w, self.px(30.0));
            let action = Action::File(p.clone());
            let (hover, _) = if active { self.feel(&action, now) } else { (0.0, 0.0) };
            r.rect(rect, self.rad(9.0), t.surface_highest, hover);
            self.file_row(r, rect, &p);
            if active {
                self.zone(r, rect, self.rad(9.0), action);
            }
            y += self.px(32.0);
        }
    }

    /// A file's name, and dimmed after it, the folder it's in.
    fn file_row(&mut self, r: &mut Renderer, rect: Rect, p: &Path) {
        let t = self.theme.clone();
        let cy = rect.y + rect.h / 2.0;
        self.icon(r, FILE, (rect.x + self.px(18.0), cy), 17.0, false, t.dim);
        let name = self.fit(&name_of(p), 13.0, 500, rect.w * 0.6, false);
        let x = rect.x + self.px(36.0);
        let w = self.label(r, &name, x, cy, Look { size: 13.0, weight: 500, color: t.fg });
        let room = rect.w - self.px(36.0 + 14.0 + 10.0) - w;
        let folder = self.fit(&crate::files::short(p.parent().unwrap_or(p)), 12.0, 500, room, true);
        let fw = self.width(&folder, 12.0, 500);
        self.label(r, &folder, rect.x + rect.w - fw - self.px(10.0), cy, Look { size: 12.0, weight: 500, color: mix(t.dim, t.bg, 0.25) });
    }

    /// The whole text, tiny, with the part in view marked.
    fn overview(&mut self, r: &mut Renderer, a: Rect, active: bool, now: Instant) {
        let t = self.theme.clone();
        let old = r.clip(a, 0.0);
        r.rect(a, 0.0, t.bg, 0.6);
        r.rect(Rect::new(a.x, a.y, self.px(1.0).max(1.0), a.h), 0.0, t.border, 0.7);
        let (row, shift, at, seen) = self.map_view();
        let top = a.y + self.px(12.0);
        let (hover, _) = if active { self.feel(&Action::Map, now) } else { (0.0, 0.0) };
        let view = Rect::new(a.x, top + at, a.w, seen);
        r.rect(view, 0.0, t.accent, 0.10 + 0.08 * hover);
        r.rect(Rect::new(a.x, view.y, self.px(2.0), seen), 0.0, t.accent, 0.5 + 0.5 * hover);
        let cell = (self.scale * 0.9).max(0.75);
        let most = ((a.w - self.px(10.0)) / cell) as usize;
        let count = self.tabs[self.cur].doc.row_count();
        let first = (shift / row) as usize;
        let last = (((shift + a.h) / row) as usize + 1).min(count);
        let mut line = self.tabs[self.cur].doc.line_at(first).0;
        while line < self.tabs[self.cur].doc.text.len_lines() && self.tabs[self.cur].doc.row_of(line) < last {
            let doc = &mut self.tabs[self.cur].doc;
            if doc.hidden(line) { line += 1; continue; }
            let (start, rows) = (doc.row_of(line), doc.rows_in(line));
            let (chars, kinds) = doc.colors(line);
            let (mut sub, mut col) = (0, 0);
            // runs of one color become one bar
            let mut run: Option<(usize, usize, usize, Kind)> = None;
            let mut bars = Vec::new();
            for (i, c) in chars.iter().enumerate() {
                if rows.get(sub + 1).is_some_and(|r| r.start == i) {
                    sub += 1;
                }
                if start + sub >= last {
                    break;
                }
                let wide = doc.advance(*c, col);
                let x = rows[sub].hang + col - rows[sub].col;
                col += wide;
                let kind = kinds.get(i).copied().unwrap_or(Kind::Text);
                let more = !c.is_whitespace() && x < most;
                match &mut run {
                    Some((s, _, end, k)) if more && *s == sub && *k == kind && *end == x => *end = x + wide,
                    _ => {
                        bars.extend(run.take());
                        run = more.then_some((sub, x, x + wide, kind));
                    }
                }
            }
            bars.extend(run);
            for (sub, from, to, kind) in bars {
                let y = top + (start + sub) as f32 * row - shift;
                let b = Rect::new(a.x + self.px(7.0) + from as f32 * cell, y, (to.min(most) - from) as f32 * cell, (row * 0.62).max(1.0));
                r.rect(b, 0.0, self.tint(kind).0, 0.55);
            }
            line += 1;
        }
        // matches and bookmarks along the edge
        let doc = &self.tabs[self.cur].doc;
        let tick = |p: usize| top + doc.spot(p).0 as f32 * row - shift;
        let marks = doc.bookmarks.iter().map(|p| (*p, t.accent2)).chain(self.matches.iter().take(3000).map(|m| (m.start, t.warning)));
        for (p, c) in marks.filter(|(p, _)| *p <= doc.text.len_chars()) {
            r.rect(Rect::new(a.x + a.w - self.px(4.0), tick(p), self.px(4.0), row.max(self.px(2.0))), 0.0, c, 0.9);
        }
        if active {
            self.zone(r, a, 0.0, Action::Map);
        }
        r.unclip(old);
    }

    /// What a tool said, below the text.
    fn output(&mut self, r: &mut Renderer, a: Rect, now: Instant) {
        let t = self.theme.clone();
        let old = r.clip(a, 0.0);
        r.rect(a, 0.0, t.surface, 1.0);
        self.zone(r, a, 0.0, Action::Panel);
        r.rect(Rect::new(a.x, a.y, a.w, self.px(1.0).max(1.0)), 0.0, t.border, 1.0);
        let head = self.px(40.0);
        let title = self.fit(&self.panel.title.clone(), 13.5, 600, a.w - self.px(150.0), false);
        let w = self.label(r, &title, a.x + self.px(20.0), a.y + head / 2.0, Look { size: 13.5, weight: 600, color: t.fg });
        let b = self.px(30.0);
        let y = a.y + (head - b) / 2.0;
        self.icon_button(r, Rect::new(a.x + a.w - b - self.px(10.0), y, b, b), CLOSE, Action::HidePanel, false, now);
        if self.running.is_some() {
            self.label(r, &self.translated("Running…"), a.x + self.px(36.0) + w, a.y + head / 2.0, Look { size: 12.5, weight: 500, color: t.accent2 });
            let bw = self.px(64.0);
            self.text_button(r, Rect::new(a.x + a.w - b - bw - self.px(18.0), y, bw, b), "Stop", Action::StopTool, false, now);
        }
        let m = self.fonts.metrics;
        let body = Rect::new(a.x + self.px(20.0), a.y + head, a.w - self.px(40.0), a.h - head - self.px(8.0));
        let step = (m.height * 0.86).round();
        self.panel.most = (self.panel.lines.len() as f32 * step - body.h).max(0.0);
        let scroll = self.panel.scroll.get(now).min(self.panel.most).round();
        let clip = r.clip(body, 0.0);
        let from = (scroll / step) as usize;
        for i in from..(from + (body.h / step) as usize + 2).min(self.panel.lines.len()) {
            let y = body.y + i as f32 * step - scroll + m.ascent * 0.92;
            let line: Vec<char> = self.panel.lines[i].chars().take((body.w / m.width) as usize + 1).collect();
            for (k, c) in line.into_iter().enumerate().filter(|(_, c)| !c.is_whitespace()) {
                let g = self.fonts.code(c, false);
                r.glyph(&mut self.fonts, g, body.x + k as f32 * m.width, y, mix(t.fg, t.dim, 0.3), 1.0);
            }
        }
        r.unclip(clip);
        r.unclip(old);
    }

    /// Wrap to the width the text will have once panels stop sliding.
    fn flow(&mut self, digits: f32) {
        let m = self.fonts.metrics;
        let side = (self.side_width() * self.side.target()).round();
        let gutter = self.px(22.0) + self.gutter.target() * (digits * m.width * 0.88 + self.px(22.0));
        let panes = if self.splitting() || self.previewing() { 2.0 } else { 1.0 };
        let map = (self.px(MAP) * self.knobs[5].target()).round();
        let room = ((self.size.0 - side) / panes).floor() - gutter.round() - map - self.px(16.0);
        let cells = if self.view.wrap { ((room / m.width) as usize).max(12) } else { 0 };
        let tab = &mut self.tabs[self.cur];
        // keep the same line at the top
        let y = &mut tab.scroll.1;
        let (line, _) = tab.doc.line_at((y.target() / m.height) as usize);
        let into = y.target() - tab.doc.row_of(line) as f32 * m.height;
        if tab.doc.flow(cells) {
            let last = (tab.doc.rows_in(line).len() as f32) * m.height - 1.0;
            y.jump((tab.doc.row_of(line) as f32 * m.height + into.min(last)).round());
            tab.caret.0.jump(-1.0);
        }
        if let Some(line) = tab.top.take() {
            let line = line.min(tab.doc.text.len_lines() - 1);
            tab.scroll.1.jump((tab.doc.row_of(line) as f32 * m.height).round());
        }
    }

    /// Send the caret and the scroll position where they belong.
    fn settle(&mut self, area: Rect, now: Instant) {
        let (m, motion) = (self.fonts.metrics, self.theme.motion.clone());
        let follow = std::mem::take(&mut self.follow);
        let max = self.scroll_range();
        let tab = &mut self.tabs[self.cur];
        let (row, cell) = tab.doc.spot(tab.doc.caret);
        let (x, y) = (cell as f32 * m.width, row as f32 * m.height);
        if tab.caret.0.target() < 0.0 {
            tab.caret.0.jump(x);
            tab.caret.1.jump(y);
        }
        let glide = if motion.spatial { motion.caret } else { (0.0, motion.caret.1) };
        tab.caret.0.to(x, now, glide);
        tab.caret.1.to(y, now, glide);
        let (sx, sy) = (&mut tab.scroll.0, &mut tab.scroll.1);
        let quick = (motion.exit.0, motion.enter.1);
        if tab.doc.wraps() {
            sx.to(0.0, now, quick);
        }
        if follow {
            let edge = (m.height * 2.0).min((area.h - m.height) / 2.0).max(0.0);
            let to = sy.target().clamp((y + m.height + edge - area.h).max(0.0), (y - edge).max(0.0).max(y + m.height + edge - area.h));
            sy.to(to.round(), now, quick);
            if !tab.doc.wraps() {
                let edge = (m.width * 4.0).min(area.w / 4.0);
                let least = (x + edge - area.w).max(0.0);
                sx.to(sx.target().clamp(least, (x - edge).max(least)).round(), now, quick);
            }
        }
        if sy.target() > max.max(0.0) && !follow {
            sy.to(max.max(0.0).round(), now, quick);
        }
    }

    fn status(&mut self, r: &mut Renderer, a: Rect, now: Instant) {
        let t = self.theme.clone();
        r.rect(a, 0.0, t.surface, 1.0);
        self.zone(r, a, 0.0, Action::Block);
        r.rect(Rect::new(a.x, a.y, a.w, self.px(1.0).max(1.0)), 0.0, t.border, 1.0);
        let cy = a.y + a.h / 2.0;
        let d = &self.tabs[self.cur].doc;
        let line = d.line();
        let mut at = self.source.fill("Ln {}, Col {}", &[&(line + 1).to_string(), &(d.caret - d.text.line_to_char(line) + 1).to_string()]);
        let n = d.selection().len();
        if n > 0 {
            at = format!("{}   {at}", self.source.fill("{} selected", &[&n.to_string()]));
        }
        if !d.extra.is_empty() {
            at = format!("{}   {at}", self.source.fill("{} carets", &[&(d.extra.len() + 1).to_string()]));
        }
        let indent = format!("{} {}", if d.spaces { self.source.tr("Spaces") } else { self.source.tr("Tabs") }, d.tab);
        let left = [d.lang.name, d.encoding.name(), if d.crlf { "CRLF" } else { "LF" }, &indent];
        let left = left.map(str::to_owned);
        let saved = !d.dirty() && d.path.is_some();
        let mut x = self.px(10.0);
        for (i, s) in left.into_iter().enumerate() {
            let action = Action::Status(i as u8);
            let (hover, _) = self.feel(&action, now);
            let color = if i == 0 { t.fg } else { mix(t.dim, t.fg, hover) };
            let w = self.width(&s, 12.5, 500) + self.px(20.0);
            let b = Rect::new(x, a.y + self.px(5.0), w, a.h - self.px(9.0));
            r.rect(b, self.rad(9.0), t.surface_highest, hover);
            self.label(r, &s, x + self.px(10.0), cy, Look { size: 12.5, weight: 500, color });
            self.zone(r, b, self.rad(9.0), action);
            x += w;
        }
        let text = &if saved { self.translated("Saved") } else { self.translated("Save") };
        let w = self.width(text, 12.5, 500) + self.px(40.0);
        let b = Rect::new(a.w - w - self.px(8.0), a.y + self.px(5.0), w, a.h - self.px(9.0));
        let (hover, _) = self.feel(&Action::Save, now);
        let radius = self.rad(9.0);
        r.rect(b, radius, t.surface_highest, hover);
        let dot = self.tabs[self.cur].dot.get(now).clamp(0.0, 1.0);
        let color = if saved || dot > 0.0 { mix(t.success, t.warning, dot) } else { t.dim };
        let s = self.px(7.0);
        let spot = Rect::new(b.x + self.px(13.0), cy - s / 2.0, s, s);
        r.glow(spot, s, self.px(6.0), color, 0.5);
        r.rect(spot, s, color, 1.0);
        self.label(r, text, b.x + self.px(28.0), cy, Look { size: 12.5, weight: 500, color: t.fg });
        self.zone(r, b, radius, Action::Save);
        let w = self.width(&at, 12.5, 500);
        self.label(r, &at, b.x - w - self.px(14.0), cy, Look { size: 12.5, weight: 500, color: t.dim });
    }

    /// The surface cards and dialogs sit on.
    fn card(&mut self, r: &mut Renderer, a: Rect) {
        let t = self.theme.clone();
        let radius = self.rad(14.0);
        let mut shadow = a;
        shadow.y += self.px(10.0);
        r.glow(shadow, radius, self.px(30.0), [0; 3], if t.dark { 0.75 } else { 0.28 });
        r.rect(a, radius, t.surface_high, 1.0);
        r.outline(a, radius, self.px(1.0).max(1.0), t.border, 1.0);
        self.zone(r, a, radius, Action::Block);
    }

    /// Fade and slide a card. None when it's gone. Zones only count while it's wanted.
    fn enter(&self, r: &mut Renderer, a: &Anim, now: Instant) -> Option<f32> {
        let v = a.get(now);
        r.alpha = v.clamp(0.0, 1.0);
        (v > 0.0).then(|| if self.theme.motion.spatial { ((v - 1.0) * self.px(16.0)).round() } else { 0.0 })
    }

    fn leave(&mut self, r: &mut Renderer, wanted: bool, zones: usize) {
        r.alpha = 1.0;
        if !wanted {
            self.zones.truncate(zones);
        }
    }

    fn field(&mut self, r: &mut Renderer, a: Rect, which: Focus, hint: &str, now: Instant) {
        let t = self.theme.clone();
        let radius = self.rad(9.0);
        let on = self.focus == which;
        r.rect(a, radius, t.bg, 1.0);
        r.outline(a, radius, self.px(1.0).max(1.0), if on { t.accent } else { t.border }, 1.0);
        self.zone(r, a, radius, Action::Focus(which));
        let f = match which {
            Focus::Find => &self.find,
            Focus::Replace => &self.replace,
            _ => &self.picker.field,
        };
        let (mut text, mut before, all) = (f.text.clone(), f.before().to_owned(), f.all);
        let composing = if on { self.ime.0.clone() } else { String::new() };
        let start = self.width(&before, 13.5, 500);
        text.insert_str(before.len(), &composing);
        before.extend(composing.chars().take(self.ime.1));
        let inner = a.inset(self.px(3.0));
        let old = r.clip(inner, 0.0);
        let (pad, cy) = (self.px(9.0), a.y + a.h / 2.0);
        let caret = self.width(&before, 13.5, 500);
        let shift = (caret - (inner.w - 2.0 * pad)).max(0.0);
        let x = inner.x + pad - shift;
        if text.is_empty() {
            let hint = self.source.tr(hint).to_owned();
            self.label(r, &hint, x, cy, Look { size: 13.5, weight: 500, color: t.dim });
        }
        if all && on {
            let w = self.width(&text, 13.5, 500);
            r.rect(Rect::new(x, a.y + self.px(8.0), w, a.h - self.px(16.0)), self.rad(4.0), t.accent, 0.4);
        }
        self.label(r, &text, x, cy, Look { size: 13.5, weight: 500, color: t.fg });
        if !composing.is_empty() {
            let w = self.width(&composing, 13.5, 500);
            r.rect(Rect::new(x + start, cy + self.px(9.0), w, self.px(1.5)), 0.0, t.accent2, 1.0);
        }
        if on {
            self.caret_box = Rect::new(x + caret, cy - self.px(9.0), self.px(2.0), self.px(18.0));
        }
        if on && self.focused {
            let bar = Rect::new((x + caret).round(), cy - self.px(9.0), self.px(2.0), self.px(18.0));
            r.rect(bar, self.scale, t.accent2, self.blink.get(now));
        }
        r.unclip(old);
    }

    fn find_bar(&mut self, r: &mut Renderer, body: Rect, now: Instant) {
        let zones = self.zones.len();
        let card = self.find_card;
        let Some(slide) = self.enter(r, &card, now) else { return self.leave(r, false, zones) };
        let t = self.theme.clone();
        let more = self.replace_row.get(now).clamp(0.0, 1.0);
        let (pad, gap, b) = (self.px(8.0), self.px(4.0), self.px(36.0));
        let w = self.px(560.0).min(body.w - self.px(32.0));
        let row = b + pad;
        let a = Rect::new(body.w - w - self.px(18.0), body.y + self.px(12.0) + slide, w, b + 2.0 * pad + (row * more).round());
        self.card(r, a);
        let y = a.y + pad;
        let mut x = a.x + a.w - pad;
        for (c, action, on) in [
            (CLOSE, Action::HideFind, false),
            (DOWN, Action::Step(true), false),
            (UP, Action::Step(false), false),
            (SCOPE, Action::Scope, self.tabs[self.cur].doc.scope.is_some()),
            (REGEX, Action::Regex, self.regex),
            (WORD, Action::Word, self.word),
            (CASE, Action::Case, self.case),
        ] {
            x -= b;
            self.icon_button(r, Rect::new(x, y, b, b), c, action, on, now);
            x -= gap;
        }
        let count = match (self.at_match(), self.matches.len()) {
            _ if self.find.text.is_empty() => String::new(),
            _ if self.find_error.is_some() => self.translated("Error"),
            (_, 0) => self.translated("None"),
            (Some(i), n) => self.source.fill("{} of {}", &[&(i + 1).to_string(), &n.to_string()]),
            (None, n) => format!("{n}"),
        };
        let cw = self.width(&count, 12.5, 500);
        let slot = self.px(62.0).max(cw + self.px(12.0));
        x -= slot;
        let color = if self.matches.is_empty() { t.error } else { t.dim };
        self.label(r, &count, x + (slot - cw) / 2.0, y + b / 2.0, Look { size: 12.5, weight: 500, color });
        let left = a.x + pad;
        self.field(r, Rect::new(left, y, x - left, b), Focus::Find, "Find", now);
        if more > 0.0 {
            let old = r.clip(a.inset(self.px(1.0)), self.rad(14.0));
            r.alpha *= more;
            let y = y + row;
            let mut right = a.x + a.w - pad;
            for (text, all) in [("All", true), ("Replace", false)] {
                let bw = self.width(&self.translated(text), 13.0, 600) + self.px(26.0);
                right -= bw;
                self.text_button(r, Rect::new(right, y, bw, b), text, Action::Replace(all), false, now);
                right -= gap;
            }
            self.field(r, Rect::new(left, y, right - left - gap, b), Focus::Replace, "Replace with", now);
            r.unclip(old);
        }
        if let Some(e) = self.find_error.clone().filter(|_| more == 0.0) {
            let e = self.fit(&e, 12.5, 500, a.w - self.px(24.0), false);
            let ew = self.width(&e, 12.5, 500) + self.px(24.0);
            let b = Rect::new(a.x + a.w - ew, a.y + a.h + self.px(6.0), ew, self.px(30.0));
            self.card(r, b);
            self.label(r, &e, b.x + self.px(12.0), b.y + b.h / 2.0, Look { size: 12.5, weight: 500, color: t.error });
        }
        self.leave(r, self.finding(), zones);
    }

    fn text_button(&mut self, r: &mut Renderer, a: Rect, text: &str, action: Action, main: bool, now: Instant) {
        let t = self.theme.clone();
        let (hover, press) = self.feel(&action, now);
        let radius = self.rad(10.0);
        let shape = a.inset(if t.motion.spatial { press * self.px(2.0) } else { 0.0 });
        r.glow(shape, radius, self.px(14.0), t.accent, if main { 0.25 + 0.3 * hover } else { 0.2 * hover });
        let (fill, ink) = if main { (mix(t.accent, t.accent2, 0.35 * hover), t.on_accent) } else { (mix(t.surface_highest, t.accent, 0.18 * hover), t.fg) };
        r.rect(shape, radius, fill, 1.0);
        let label = self.source.tr(text).to_owned();
        let label = self.fit(&label,13.0,600,a.w-self.px(8.0),false);
        let w = self.width(&label, 13.0, 600);
        self.label(r, &label, a.x + (a.w - w) / 2.0, a.y + a.h / 2.0, Look { size: 13.0, weight: 600, color: ink });
        self.zone(r, a, radius, action);
    }

    fn options(&mut self, r: &mut Renderer, body: Rect, now: Instant) {
        let zones = self.zones.len();
        let card = self.options_card;
        let Some(slide) = self.enter(r, &card, now) else { return self.leave(r, false, zones) };
        let t = self.theme.clone();
        let (pad, row, w) = (self.px(8.0), self.px(38.0), self.px(286.0));
        let views = self.views();
        let a = Rect::new(body.w - w - self.px(18.0), body.y + self.px(12.0) + slide, w, (2.0 * pad + row * views.len() as f32).min(body.h - self.px(24.0)));
        self.card(r, a);
        // it scrolls in a low window
        self.options_scroll = self.options_scroll.clamp(0.0, 2.0 * pad + row * views.len() as f32 - a.h);
        let old = r.clip(a.inset(self.px(1.0)), self.rad(14.0));
        for (i, (name, _)) in views.into_iter().enumerate() {
            let rect = Rect::new(a.x + pad, a.y + pad + row * i as f32 - self.options_scroll, a.w - 2.0 * pad, row);
            let action = Action::Toggle(i);
            let (hover, _) = self.feel(&action, now);
            r.rect(rect, self.rad(9.0), t.surface_highest, hover);
            let cy = rect.y + rect.h / 2.0;
            let name = self.source.tr(name).to_owned();
            let name = self.fit(&name, 13.5, 500, rect.w - self.px(72.0), false);
            self.label(r, &name, rect.x + self.px(12.0), cy, Look { size: 13.5, weight: 500, color: t.fg });
            let v = self.knobs[i].get(now);
            self.switch(r, rect.x + rect.w - self.px(12.0), cy, v);
            self.zone(r, rect, self.rad(9.0), action);
        }
        r.unclip(old);
        self.leave(r, card.target() == 1.0, zones);
    }

    fn menu_box(&mut self, r: &mut Renderer, now: Instant) {
        let zones = self.zones.len();
        let card = self.menu_card;
        let Some(_) = self.enter(r, &card, now) else { return self.leave(r, false, zones) };
        let t = self.theme.clone();
        let v = card.get(now);
        let all = Rect::new(0.0, 0.0, self.size.0, self.size.1);
        self.zone(r, all, 0.0, Action::Away);
        let (pad, row, gap) = (self.px(6.0), self.px(32.0), self.px(11.0));
        let texts: Vec<(String, &str)> = self.menu.items.iter().map(|i| (i.text.clone(), i.keys)).collect();
        let checks = self.menu.items.iter().any(|i| i.on.is_some());
        let lead = self.px(if checks { 34.0 } else { 14.0 });
        let (mut w, mut tall) = (self.px(170.0), 2.0 * pad);
        for (text, keys) in &texts {
            let k = if keys.is_empty() { 0.0 } else { self.width(keys, 12.0, 500) + self.px(28.0) };
            w = w.max(self.width(text, 13.0, 500) + k + lead + self.px(14.0) + 2.0 * pad);
            tall += if text.is_empty() { gap } else { row };
        }
        let w = w.min(self.size.0 - self.px(16.0)).round();
        let edge = self.px(8.0);
        let (at, up) = (self.menu.at, self.menu.up);
        let h = tall.min(if up { at.1 - edge } else { self.size.1 - 2.0 * edge });
        let y = if up { at.1 - h } else { at.1.min(self.size.1 - h - edge) };
        let x = at.0.min(self.size.0 - w - edge).max(edge);
        // unrolls from where it was opened
        let part = if t.motion.spatial { h * (0.6 + 0.4 * v.min(1.0)) } else { h };
        let a = Rect::new(x.round(), if up { y + h - part } else { y }.round(), w, part.round());
        self.card(r, a);
        let old = r.clip(a.inset(self.px(1.0)), self.rad(14.0));
        // keep the chosen item in view, when they don't all fit
        let heights: Vec<f32> = texts.iter().map(|t| if t.0.is_empty() { gap } else { row }).collect();
        let below = |from: usize| heights[from.min(heights.len())..].iter().sum::<f32>() + 2.0 * pad;
        let mut first = self.menu.scroll;
        if let Some(i) = self.menu.index.filter(|i| *i < heights.len() && !matches!(self.hover_action,Some(Action::Item(_)))) {
            let fits = |f: usize| heights[f..=i].iter().sum::<f32>() + 2.0 * pad <= h;
            first = first.min(i);
            while first < i && !fits(first) {
                first += 1;
            }
        }
        while first > 0 && below(first - 1) <= h {
            first -= 1;
        }
        self.menu.scroll = first;
        let mut y = a.y + pad;
        for i in first..texts.len() {
            let (text, keys) = &texts[i];
            if text.is_empty() {
                r.rect(Rect::new(a.x + pad, y + (gap / 2.0).floor(), a.w - 2.0 * pad, self.px(1.0).max(1.0)), 0.0, t.border, 1.0);
                y += gap;
                continue;
            }
            let rect = Rect::new(a.x + pad, y, a.w - 2.0 * pad, row);
            let cy = y + row / 2.0;
            y += row;
            if rect.y > a.y + a.h {
                break;
            }
            let real = self.menu.items[i].cmd.is_some();
            let action = Action::Item(i);
            let (hover, _) = if real { self.feel(&action, now) } else { (0.0, 0.0) };
            let on = if self.menu.index == Some(i) { 1.0 } else { hover };
            r.rect(rect, self.rad(8.0), mix(t.surface_high, t.accent, 0.28), on);
            if self.menu.items[i].on == Some(true) {
                self.icon(r, CHECK, (rect.x + self.px(16.0), cy), 16.0, false, t.accent);
            }
            let color = if real { t.fg } else { t.dim };
            let x = rect.x + if real { lead - pad } else { self.px(8.0) } + self.px(2.0);
            let kw = self.width(keys, 12.0, 500);
            let text = self.fit(text, 13.0, 500, rect.x + rect.w - x - kw - self.px(10.0), false);
            let mark = self.menu.items[i].mark.clone();
            if !mark.is_empty() && mark.end < text.chars().count() + 1 {
                let part = |to: usize| text.chars().take(to).collect::<String>();
                let (from, to) = (self.width(&part(mark.start), 13.0, 500), self.width(&part(mark.end), 13.0, 500));
                r.rect(Rect::new(x + from - self.px(1.0), cy - self.px(10.0), to - from + self.px(2.0), self.px(20.0)), self.rad(4.0), t.accent, 0.4);
            }
            self.label(r, &text, x, cy, Look { size: 13.0, weight: 500, color });
            self.label(r, keys, rect.x + rect.w - kw - self.px(8.0), cy, Look { size: 12.0, weight: 500, color: t.dim });
            if real {
                self.zone(r, rect, self.rad(8.0), action);
            }
        }
        r.unclip(old);
        self.leave(r, self.menu_open(), zones);
    }

    fn sheet_box(&mut self, r: &mut Renderer, now: Instant) {
        let zones = self.zones.len();
        self.sheet_moves = false;
        let card = self.sheet_card;
        let Some(slide) = self.enter(r, &card, now) else {
            if !self.sheet_open() {
                self.sheet = None;
            }
            return self.leave(r, false, zones);
        };
        let Some(sheet) = self.sheet.take() else { return self.leave(r, false, zones) };
        self.shade(r);
        if let Some(z) = self.zones.last_mut() {
            z.action = Action::Away;
        }
        let sheet = match sheet {
            Sheet::Settings(mut card) => {
                self.settings_sheet(r, slide, &mut card, now);
                Sheet::Settings(card)
            }
            Sheet::Keys => {
                self.keys_sheet(r, slide);
                Sheet::Keys
            }
            Sheet::Stats(rows) => {
                self.stats_sheet(r, slide, &rows);
                Sheet::Stats(rows)
            }
            Sheet::Print(mut job, page) => {
                self.print_sheet(r, slide, &mut job, page, now);
                Sheet::Print(job, page)
            }
        };
        self.sheet = Some(sheet);
        self.leave(r, self.sheet_open(), zones);
    }

    /// A card in the middle of the window.
    fn middle(&mut self, r: &mut Renderer, (w, h): (f32, f32), slide: f32) -> Rect {
        let (w, h) = (w.min(self.size.0 - self.px(24.0)), h.min(self.size.1 - self.px(24.0)));
        let a = Rect::new(((self.size.0 - w) / 2.0).round(), ((self.size.1 - h) / 2.0).round() + slide, w.round(), h.round());
        self.card(r, a);
        a
    }

    fn settings_sheet(&mut self, r: &mut Renderer, slide: f32, card: &mut Card, now: Instant) {
        let t = self.theme.clone();
        let (pad, row, head) = (self.px(16.0), self.px(38.0), self.px(40.0));
        let a = self.middle(r, (self.px(620.0), self.px(660.0)), slide);
        let foot = self.px(40.0);
        let title = self.translated("Settings");
        self.label(r, &title, a.x + self.px(26.0), a.y + self.px(28.0), Look { size: 17.0, weight: 600, color: t.fg });
        let body = Rect::new(a.x, a.y + self.px(48.0), a.w, a.h - self.px(48.0) - foot);
        // where each row is, and how tall all of it is
        let mut y = 0.0;
        let tops: Vec<f32> = card.rows.iter().map(|r| {
            y += if r.head.is_some() { head } else { 0.0 } + row;
            y - row
        }).collect();
        let most = (y + self.px(8.0) - body.h).max(0.0);
        if std::mem::take(&mut card.follow) {
            let top = tops[card.index];
            let to = card.scroll.target().clamp((top + row + self.px(12.0) - body.h).max(0.0), (top - head).max(0.0).max(top + row + self.px(12.0) - body.h));
            card.scroll.to(to.min(most).round(), now, t.motion.shift);
        }
        if card.scroll.target() > most {
            card.scroll.jump(most);
        }
        self.sheet_moves = card.scroll.active(now) || card.rows.iter().any(|r| r.knob.active(now));
        let scroll = card.scroll.get(now).round();
        let old = r.clip(body, 0.0);
        for (i, top) in tops.iter().enumerate() {
            let y = body.y + top - scroll;
            if y + row < body.y - head || y - head > body.y + body.h {
                continue;
            }
            if let Some(h) = &card.rows[i].head {
                let name = if h.is_empty() { self.translated("Your own tools") } else { self.translated(h) };
                self.label(r, &name, a.x + self.px(26.0), y - self.px(14.0), Look { size: 13.0, weight: 600, color: t.accent2 });
            }
            let rect = Rect::new(a.x + pad, y, a.w - 2.0 * pad, row - self.px(2.0));
            let radius = self.rad(9.0);
            let action = Action::Sheet(Press::Row(i));
            let (hover, _) = self.feel(&action, now);
            let on = card.index == i;
            r.rect(rect, radius, t.surface_highest, hover);
            if on {
                r.rect(rect, radius, mix(t.surface_high, t.accent, 0.22), 1.0);
                r.outline(rect, radius, self.scale, t.accent, 0.35);
            }
            self.zone(r, rect, radius, action);
            let cy = rect.y + rect.h / 2.0;
            let button = matches!(card.rows[i].kind, Setting::AddTool | Setting::RemoveTool | Setting::OpenFile);
            let name = self.translated(card.rows[i].label);
            let name = self.fit(&name, 13.5, 500, rect.w * if button { 0.9 } else { 0.5 }, false);
            let ink = if button { mix(t.accent2, t.fg, hover) } else { t.fg };
            self.label(r, &name, rect.x + self.px(12.0), cy, Look { size: 13.5, weight: 500, color: ink });
            let right = rect.x + rect.w - self.px(10.0);
            match &card.rows[i].kind {
                Setting::Switch => {
                    let v = card.rows[i].knob.get(now);
                    self.switch(r, right, cy, v);
                }
                Setting::Number(..) | Setting::Choice(_) if card.edit.is_none() || !on => {
                    let b = self.px(26.0);
                    let (less, more) = if matches!(card.rows[i].kind, Setting::Choice(_)) { (UP, DOWN) } else { (MINIMIZE, ADD) };
                    self.icon_button(r, Rect::new(right - b, cy - b / 2.0, b, b), more, Action::Sheet(Press::Step(i, true)), false, now);
                    self.icon_button(r, Rect::new(right - self.px(196.0), cy - b / 2.0, b, b), less, Action::Sheet(Press::Step(i, false)), false, now);
                    let value = card.shown(i);
                    let value = if matches!(card.rows[i].kind, Setting::Choice(_)) { self.translated(&value) } else { value };
                    let value = self.fit(&value, 13.5, 600, self.px(196.0) - 2.0 * b, false);
                    let w = self.width(&value, 13.5, 600);
                    self.label(r, &value, right - self.px(98.0) - w / 2.0, cy, Look { size: 13.5, weight: 600, color: t.accent2 });
                }
                _ if button => {}
                _ => {
                    let w = rect.w * 0.46;
                    let b = Rect::new(right - w, rect.y + self.px(3.0), w, rect.h - self.px(6.0));
                    let edit = card.edit.as_ref().filter(|_| on);
                    r.rect(b, self.rad(7.0), t.bg, if edit.is_some() { 1.0 } else { 0.55 });
                    r.outline(b, self.rad(7.0), self.px(1.0).max(1.0), if edit.is_some() { t.accent } else { t.border }, 1.0);
                    let inner = r.clip(b.inset(self.px(3.0)), 0.0);
                    let x = b.x + self.px(9.0);
                    if let Some(f) = edit {
                        let before = self.width(f.before(), 13.0, 500);
                        let x = x - (before - b.w + self.px(20.0)).max(0.0);
                        if f.all {
                            let w = self.width(&f.text, 13.0, 500);
                            r.rect(Rect::new(x, b.y + self.px(5.0), w, b.h - self.px(10.0)), self.rad(4.0), t.accent, 0.4);
                        }
                        self.label(r, &f.text, x, cy, Look { size: 13.0, weight: 500, color: t.fg });
                        let bar = Rect::new((x + before).round(), cy - self.px(9.0), self.px(2.0), self.px(18.0));
                        r.rect(bar, self.scale, t.accent2, self.blink.get(now));
                        self.caret_box = bar;
                    } else {
                        let value = card.shown(i);
                        let empty = value.is_empty();
                        let value = if empty { self.translated("Default") } else { value };
                        let value = self.fit(&value, 13.0, 500, b.w - self.px(18.0), false);
                        self.label(r, &value, x, cy, Look { size: 13.0, weight: 500, color: if empty { t.dim } else { t.fg } });
                    }
                    r.unclip(inner);
                }
            }
        }
        r.unclip(old);
        r.rect(Rect::new(a.x, body.y + body.h, a.w, self.px(1.0).max(1.0)), 0.0, t.border, 1.0);
        let (text, color) = if card.error.is_empty() { ("Enter changes   Delete restores the default   Esc closes", t.dim) } else { (card.error.as_str(), t.error) };
        let text = self.fit(&self.translated(text), 12.5, 500, a.w - self.px(52.0), false);
        self.label(r, &text, a.x + self.px(26.0), a.y + a.h - foot / 2.0, Look { size: 12.5, weight: 500, color });
    }

    /// A switch, its right end at `right`. `v` is how far it's on.
    fn switch(&mut self, r: &mut Renderer, right: f32, cy: f32, v: f32) {
        let t = self.theme.clone();
        let (tw, th, k) = (self.px(40.0), self.px(23.0), self.px(15.0));
        let track = Rect::new(right - tw, cy - th / 2.0, tw, th);
        r.glow(track, th, self.px(10.0), t.accent, 0.35 * v);
        r.rect(track, th, mix(mix(t.border, t.surface_highest, 0.3), t.accent, v), 1.0);
        let inset = (th - k) / 2.0;
        r.rect(Rect::new(track.x + inset + (tw - k - 2.0 * inset) * v, track.y + inset, k, k), k, mix(t.dim, t.on_accent, v), 1.0);
    }

    fn keys_sheet(&mut self, r: &mut Renderer, slide: f32) {
        let t = self.theme.clone();
        let names = crate::snippets::names(self.tabs[self.cur].doc.lang.name);
        // two columns of two groups each
        let group = |i: usize| KEYS[i].1.len() as f32 + 1.6;
        let rows = (group(0) + group(1)).max(group(2) + group(3));
        // smaller, rather than cut off, in a low window
        let foot = if names.is_empty() { 0.0 } else { 1.0 };
        let room = (self.size.1 - self.px(24.0 + 44.0)) / (rows + foot);
        let row = self.px(27.0).min(room);
        let size = 13.0 * (row / self.px(27.0)).max(0.7);
        let a = self.middle(r, (self.px(760.0), row * (rows + foot) + self.px(44.0)), slide);
        let old = r.clip(a, 0.0);
        let pad = self.px(26.0);
        let wide = (a.w - 3.0 * pad) / 2.0;
        for (c, groups) in [[0, 1], [2, 3]].into_iter().enumerate() {
            let x = a.x + pad + c as f32 * (wide + pad);
            let mut y = a.y + self.px(18.0);
            for g in groups {
                self.label(r, &self.translated(KEYS[g].0), x, y + row / 2.0, Look { size: size + 0.5, weight: 600, color: t.accent2 });
                y += row;
                for (what, keys) in KEYS[g].1 {
                    let kw = self.width(keys, size, 600);
                    let what = self.source.tr(what).to_owned();
                    let what = self.fit(&what, size, 500, wide - kw - self.px(10.0), false);
                    self.label(r, &what, x, y + row / 2.0, Look { size, weight: 500, color: t.fg });
                    self.label(r, keys, x + wide - kw, y + row / 2.0, Look { size, weight: 600, color: t.dim });
                    y += row;
                }
                y += row * 0.6;
            }
        }
        if !names.is_empty() {
            let text = self.source.fill("Snippets here: {}", &[&names.join(", ")]);
            let text = self.fit(&text, size, 500, a.w - 2.0 * pad, false);
            self.label(r, &text, a.x + pad, a.y + a.h - self.px(14.0) - row / 2.0, Look { size, weight: 500, color: t.dim });
        }
        r.unclip(old);
    }

    fn stats_sheet(&mut self, r: &mut Renderer, slide: f32, rows: &[(&'static str, usize, Option<usize>)]) {
        let t = self.theme.clone();
        let some = rows.iter().any(|r| r.2.is_some());
        let row = self.px(32.0);
        let a = self.middle(r, (self.px(if some { 420.0 } else { 320.0 }), row * (rows.len() as f32 + 1.0) + self.px(44.0)), slide);
        let (pad, right) = (self.px(24.0), a.x + a.w - self.px(24.0));
        let mut y = a.y + self.px(20.0) + row / 2.0;
        let name = self.name_of(self.cur);
        let name = self.fit(&name, 15.0, 600, self.px(170.0), false);
        self.label(r, &name, a.x + pad, y, Look { size: 15.0, weight: 600, color: t.fg });
        if some {
            for (text, x) in [("Selected", right), ("All", right - self.px(110.0))] {
                let text = self.translated(text);
                let w = self.width(&text, 12.5, 500);
                self.label(r, &text, x - w, y, Look { size: 12.5, weight: 500, color: t.dim });
            }
        }
        for (what, all, part) in rows {
            y += row;
            self.label(r, &self.translated(what), a.x + pad, y, Look { size: 13.5, weight: 500, color: t.dim });
            for (n, x) in [(part.or((!some).then_some(*all)), right), (some.then_some(*all), right - self.px(110.0))] {
                let Some(n) = n else { continue };
                // digits in threes
                let s = n.to_string();
                let s: String = s.chars().enumerate().flat_map(|(i, c)| [(i > 0 && (s.len() - i) % 3 == 0).then_some('\u{202f}'), Some(c)]).flatten().collect();
                let w = self.width(&s, 13.5, 600);
                self.label(r, &s, x - w, y, Look { size: 13.5, weight: 600, color: t.fg });
            }
        }
    }

    fn print_sheet(&mut self, r: &mut Renderer, slide: f32, job: &mut crate::print::Job, page: usize, now: Instant) {
        let t = self.theme.clone();
        let (pad, side, b) = (self.px(22.0), self.px(210.0), self.px(38.0));
        let h = (self.size.1 - self.px(60.0)).min(self.px(720.0));
        let zoom = (h - 2.0 * pad) / job.paper.1;
        let zoom = zoom.min((self.size.0 - self.px(24.0) - side - 3.0 * pad) / job.paper.0).max(0.1);
        let paper = ((job.paper.0 * zoom).round(), (job.paper.1 * zoom).round());
        let a = self.middle(r, (paper.0 + side + 3.0 * pad, h), slide);
        let sheet = Rect::new(a.x + pad, a.y + ((a.h - paper.1) / 2.0).round(), paper.0, paper.1);
        r.glow(sheet, 0.0, self.px(12.0), [0; 3], 0.4);
        r.rect(sheet, 0.0, [255; 3], 1.0);
        let size = (job.options.size * zoom * 64.0) as u32;
        for m in job.page(page) {
            let mut g = self.fonts.code(m.c, m.kind.bold());
            g.size = size;
            let kind = if job.options.colors || m.kind == Kind::Comment { m.kind } else { Kind::Text };
            let c = self.ink(kind);
            r.glyph(&mut self.fonts, g, sheet.x + m.x * zoom, sheet.y + m.y * zoom, c, 1.0);
        }
        let x = sheet.x + sheet.w + pad;
        let mut y = a.y + pad;
        self.label(r, &self.translated("Print"), x, y + self.px(10.0), Look { size: 17.0, weight: 600, color: t.fg });
        y += self.px(36.0);
        let paper = if job.options.paper == crate::config::Paper::A4 { "A4" } else { "Letter" };
        for (text, value, press) in [
            ("Line numbers", if job.options.numbers { "On" } else { "Off" }, Press::Numbers),
            ("Colors", if job.options.colors { "On" } else { "Off" }, Press::Colors),
            ("Paper", paper, Press::Paper),
        ] {
            let rect = Rect::new(x - self.px(10.0), y, side + self.px(20.0), self.px(36.0));
            let (hover, _) = self.feel(&Action::Sheet(press), now);
            r.rect(rect, self.rad(9.0), t.surface_highest, hover);
            let cy = rect.y + rect.h / 2.0;
            self.label(r, &self.translated(text), x, cy, Look { size: 13.5, weight: 500, color: t.fg });
            let off = value == "Off";
            let value = self.translated(value);
            let w = self.width(&value, 13.5, 600);
            self.label(r, &value, x + side - w, cy, Look { size: 13.5, weight: 600, color: if off { t.dim } else { t.accent2 } });
            self.zone(r, rect, self.rad(9.0), Action::Sheet(press));
            y += self.px(38.0);
        }
        y += self.px(8.0);
        let text = self.source.fill("Page {} of {}", &[&(page + 1).to_string(), &job.pages.to_string()]);
        self.label(r, &text, x, y + b / 2.0, Look { size: 13.0, weight: 500, color: t.dim });
        self.icon_button(r, Rect::new(x + side - 2.0 * b, y, b, b), UP, Action::Sheet(Press::Turn(false)), false, now);
        self.icon_button(r, Rect::new(x + side - b, y, b, b), DOWN, Action::Sheet(Press::Turn(true)), false, now);
        let mut y = a.y + a.h - pad - b;
        let buttons = if self.has.1 { vec![("Save as PDF", Press::Pdf), ("Print", Press::Print)] } else { vec![("Save as PDF", Press::Pdf)] };
        let main = buttons.len() - 1;
        for (i, (text, press)) in buttons.into_iter().enumerate() {
            self.text_button(r, Rect::new(x, y, side, b), text, Action::Sheet(press), i == main, now);
            y -= b + self.px(8.0);
        }
    }

    fn toast_bar(&mut self, r: &mut Renderer, body: Rect, now: Instant) {
        let card = self.toast_card;
        let Some(slide) = self.enter(r, &card, now) else { return self.leave(r, true, 0) };
        let t = self.theme.clone();
        let text = self.toast.clone();
        let text = self.fit(&text, 13.0, 500, body.w - self.px(80.0), false);
        let w = self.width(&text, 13.0, 500) + self.px(36.0);
        let h = self.px(38.0);
        let a = Rect::new(((body.w - w) / 2.0).round(), body.y + body.h - h - self.px(16.0) - slide, w, h);
        let zones = self.zones.len();
        self.card(r, a);
        self.zones.truncate(zones); // clicks go through it
        self.label(r, &text, a.x + self.px(18.0), a.y + h / 2.0, Look { size: 13.0, weight: 500, color: t.fg });
        r.alpha = 1.0;
    }

    /// Dim everything behind a dialog, and take its clicks.
    fn shade(&mut self, r: &mut Renderer) {
        let all = Rect::new(0.0, 0.0, self.size.0, self.size.1);
        r.rect(all, 0.0, mix([0; 3], self.theme.bg, 0.5), 0.5);
        self.zone(r, all, 0.0, Action::Block);
    }

    fn picker_box(&mut self, r: &mut Renderer, now: Instant) {
        let zones = self.zones.len();
        let card = self.picker_card;
        let Some(slide) = self.enter(r, &card, now) else { return self.leave(r, false, zones) };
        let t = self.theme.clone();
        self.shade(r);
        let line_mode = self.picker.mode.small();
        let (pad, b, row) = (self.px(10.0), self.px(42.0), self.px(ROW));
        let w = self.px(if line_mode { 340.0 } else { 560.0 }).min(self.size.0 - self.px(40.0));
        let head = self.px(34.0);
        let rows = self.picker.entries.len().min(PICK_ROWS);
        let list = if line_mode { 0.0 } else { pad + row * rows.max(1) as f32 };
        let a = Rect::new(((self.size.0 - w) / 2.0).round(), (self.size.1 * 0.16).round() + slide, w, pad + head + b + list + pad);
        self.card(r, a);
        let (title, hint) = picker_texts(self.picker.mode);
        let title = self.source.tr(title).to_owned();
        let hint = self.source.tr(hint).to_owned();
        self.label(r, &title, a.x + pad + self.px(4.0), a.y + pad + head * 0.4, Look { size: 14.0, weight: 600, color: t.fg });
        let keys = match self.picker.mode {
            m if m.small() => "",
            PickMode::Recent => "Enter opens   Esc cancels",
            _ => "Tab completes   Enter accepts   Esc cancels",
        };
        if self.picker.mode == PickMode::Open {
            let x = a.x + pad + self.width(&title, 14.0, 600) + self.px(16.0);
            let bw = self.width(&self.translated("Recent"), 13.0, 600) + self.px(22.0);
            self.text_button(r, Rect::new(x, a.y + self.px(8.0), bw, self.px(28.0)), "Recent", Action::Recent, false, now);
        }
        let keys = self.source.tr(keys).to_owned();
        let kw = self.width(&keys, 12.0, 500);
        self.label(r, &keys, a.x + a.w - pad - kw - self.px(4.0), a.y + pad + head * 0.4, Look { size: 12.0, weight: 500, color: t.dim });
        let y = a.y + pad + head;
        self.field(r, Rect::new(a.x + pad, y, a.w - 2.0 * pad, b), Focus::Picker, &hint, now);
        if !line_mode {
            let mut y = y + b + pad;
            if rows == 0 {
                let text = match self.picker.mode {
                    PickMode::Open => "Nothing here by that name. Enter starts a new file.",
                    PickMode::Recent => "No recent files by that name",
                    _ => "A new file",
                };
                self.label(r, &self.translated(text), a.x + pad + self.px(10.0), y + row / 2.0, Look { size: 13.0, weight: 500, color: t.dim });
            }
            let (from, on) = (self.picker.scroll, self.picker.index);
            for i in from..(from + rows).min(self.picker.entries.len()) {
                let e = self.picker.entries[i].clone();
                let rect = Rect::new(a.x + pad, y, a.w - 2.0 * pad, row - self.px(2.0));
                let (hover, _) = self.feel(&Action::Pick(i), now);
                if i == on {
                    r.rect(rect, self.rad(9.0), mix(t.surface_high, t.accent, 0.28), 1.0);
                }
                r.rect(rect, self.rad(9.0), t.surface_highest, 0.8 * hover);
                let cy = rect.y + rect.h / 2.0;
                if self.picker.mode == PickMode::Recent {
                    self.file_row(r, rect, &e.path);
                    self.zone(r, rect, self.rad(9.0), Action::Pick(i));
                    y += row;
                    continue;
                }
                self.icon(r, if e.dir { FOLDER } else { FILE }, (rect.x + self.px(18.0), cy), 17.0, e.dir, if e.dir { t.accent } else { t.dim });
                let name = self.fit(&e.name, 13.0, 500, rect.w - self.px(50.0), false);
                self.label(r, &name, rect.x + self.px(36.0), cy, Look { size: 13.0, weight: 500, color: t.fg });
                self.zone(r, rect, self.rad(9.0), Action::Pick(i));
                y += row;
            }
        }
        self.leave(r, card.target() == 1.0, zones);
    }

    /// What a dialog asks, and the buttons to answer it.
    pub fn dialog_texts(&self) -> (String, &'static str, Vec<(Answer, &'static str)>) {
        let own = self.tabs[self.cur].doc.path.clone();
        let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let Some(dialog) = &self.dialog else { return Default::default() };
        match dialog {
            Dialog::Admin(path, _) => (
                self.source.fill("Save {} as administrator?", &[&name(path)]),
                "It belongs to the system. You'll be asked for a password.",
                vec![(Answer::Yes, "Authorize"), (Answer::Cancel, "Cancel")],
            ),
            Dialog::Unsaved(id) => {
                let n = self.tabs.iter().position(|t| t.id == *id).map_or(String::new(), |i| self.name_of(i));
                (self.source.fill("Save {}?", &[&n]), "Changes you don't save are lost.", vec![(Answer::Yes, "Save"), (Answer::No, "Discard"), (Answer::Cancel, "Cancel")])
            }
            Dialog::Overwrite(p) if own.as_deref() == Some(p) => (
                self.source.fill("{} changed on disk", &[&name(p)]),
                "Another program wrote to it since you opened it.",
                vec![(Answer::Yes, "Overwrite"), (Answer::No, "Reload"), (Answer::Cancel, "Cancel")],
            ),
            Dialog::Overwrite(p) => (
                self.source.fill("Replace {}?", &[&name(p)]),
                "A file with that name is already there.",
                vec![(Answer::Yes, "Replace"), (Answer::Cancel, "Cancel")],
            ),
        }
    }

    fn dialog_box(&mut self, r: &mut Renderer, now: Instant) {
        let zones = self.zones.len();
        let card = self.dialog_card;
        let Some(slide) = self.enter(r, &card, now) else { return self.leave(r, false, zones) };
        if self.dialog.is_none() {
            return self.leave(r, false, zones);
        }
        let t = self.theme.clone();
        self.shade(r);
        let (title, text, buttons) = self.dialog_texts();
        let (pad, w, b) = (self.px(22.0), self.px(400.0).min(self.size.0 - self.px(40.0)), self.px(38.0));
        let a = Rect::new(((self.size.0 - w) / 2.0).round(), (self.size.1 * 0.34).round() + slide, w, self.px(148.0));
        self.card(r, a);
        let title = self.fit(&title, 17.0, 600, w - 2.0 * pad, false);
        self.label(r, &title, a.x + pad, a.y + self.px(34.0), Look { size: 17.0, weight: 600, color: t.fg });
        self.label(r, &self.translated(text), a.x + pad, a.y + self.px(62.0), Look { size: 13.5, weight: 500, color: t.dim });
        let mut x = a.x + a.w - self.px(16.0);
        for (answer, text) in buttons {
            let bw = self.width(&self.translated(text), 13.0, 600) + self.px(34.0);
            x -= bw;
            let rect = Rect::new(x, a.y + a.h - b - self.px(16.0), bw, b);
            self.text_button(r, rect, text, Action::Answer(answer), answer == Answer::Yes, now);
            x -= self.px(8.0);
        }
        self.leave(r, self.asking(), zones);
    }
}
