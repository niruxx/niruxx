//! The cards that open over the terminal: settings, and the question before closing.

use super::*;
use crate::config::Config;
use crate::input::Action;
use crate::settings::{self, Choices, Value};

pub struct SettingsView<'a> {
    pub keys: bool,
    pub recording: bool,
    pub config: &'a Config,
    pub choices: &'a Choices,
    pub open: f32,
    /// The row chosen with the keyboard
    pub row: Option<usize>,
    /// Why the last change couldn't be saved
    pub problem: Option<&'a str>,
}

pub struct AskView<'a> {
    pub confirm: &'static str,
    pub title: &'a str,
    pub text: &'a str,
    pub open: f32,
    /// Enter closes, rather than cancels
    pub yes: bool,
}

/// How far the settings are scrolled, in logical pixels
pub struct Scroll {
    at: Anim,
    end: f32,
    /// Bring the chosen row into view with the next frame
    pub reveal: bool,
}

impl Scroll {
    pub fn new() -> Self {
        Self { at: Anim::new(0.0), end: 0.0, reveal: false }
    }

    pub fn by(&mut self, lines: f32, now: Instant, m: &Motion) {
        self.go(self.at.target() + lines * 18.0, now, m);
    }

    fn go(&mut self, to: f32, now: Instant, m: &Motion) {
        self.at.go(to.clamp(0.0, self.end), now, m.travel(160.0), m.curve(Curve::Decel));
    }
}

const ROW: f32 = 36.0;
const GAP: f32 = 13.0;

impl Chrome {
    /// A card in the middle, over a darkened window. Leaves drawing clipped to nothing in
    /// particular and faded with the card; `close_card` puts things back.
    fn open_card(&mut self, r: &mut Renderer, t: &Theme, v: &View, (w, h): (f32, f32), open: f32, m: &Motion) -> Rect {
        let s = v.scale;
        let px = |x: f32| (x * s).round();
        let top = px(TITLE_BAR);
        let below = Rect::new(0.0, top, v.width, v.height - top);
        r.alpha = open.clamp(0.0, 1.0);
        r.rect(below, 0.0, [0; 3], 0.5);
        let rise = if m.travel(1.0).is_zero() { 0.0 } else { (1.0 - open) * 22.0 * s };
        let card = Rect::new(((v.width - w) / 2.0).round(), (top + (below.h - h) / 2.0 + rise).round(), w, h);
        let radius = px(16.0);
        r.halo(Rect::new(card.x, card.y + px(5.0), w, h), radius, 24.0 * s, [0; 3], 0.55);
        r.rect(card, radius, t.surface_high, 1.0);
        r.outline(card, radius, s.max(1.0), mix(t.border, t.accent, 0.4), 1.0);
        card
    }

    fn close_card(&mut self, r: &mut Renderer, card: Rect, v: &View, behind: Vec<(Hit, Rect)>) {
        r.alpha = 1.0;
        let top = (TITLE_BAR * v.scale).round();
        self.areas.push((Hit::Card, card));
        self.areas.push((Hit::Backdrop, Rect::new(0.0, top, v.width, v.height - top)));
        self.areas.extend(behind);
    }

    /// True while it's still moving.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn settings_card(
        &mut self,
        r: &mut Renderer,
        fonts: &mut Fonts,
        t: &Theme,
        q: &SettingsView,
        v: &View,
        now: Instant,
        m: &Motion,
    ) -> bool {
        let s = v.scale;
        let px = |x: f32| (x * s).round();
        let behind = std::mem::take(&mut self.areas);
        let (head, foot) = (px(52.0), px(38.0));
        let bindings = crate::input::BINDINGS;
        let rows = if q.keys {
            bindings.len() as f32 * ROW
        } else {
            settings::items().count() as f32 * ROW + (settings::GROUPS.len() - 1) as f32 * GAP
        };
        let room = v.height - px(TITLE_BAR) - px(24.0);
        let (w, h) = (px(480.0).min(v.width - px(24.0)), (head + px(rows) + foot).min(room).round());
        let card = self.open_card(r, t, v, (w, h), q.open, m);
        let (left, right) = (card.x + px(20.0), card.x + w - px(14.0));
        let baseline = |f: &Fonts, y: f32| y + (f.metrics.ascent - f.metrics.height * 0.22) / 2.0;

        let middle = card.y + px(27.0);
        let y = baseline(fonts, middle);
        text(r, fonts, if q.keys { "Shortcuts" } else { "Settings" }, left, y, t.fg, 1.0, true, f32::MAX);
        let page = Rect::new(right - px(132.0), middle - px(14.0), px(96.0), px(28.0));
        r.rect(page, px(7.0), t.accent, 0.16);
        text(r, fonts, if q.keys { "Settings" } else { "Shortcuts" }, page.x + px(12.0), y, t.accent2, 1.0, false, page.w);
        self.areas.push((Hit::KeysPage, page));
        let b = px(28.0);
        self.button(r, t, Hit::SettingsClose, Rect::new(right - b, middle - b / 2.0, b, b), s, v, 1.0, now, m);

        let list = Rect::new(card.x, card.y + head, w, (h - head - foot).max(0.0));
        self.scroll.end = (rows - list.h / s).max(0.0);
        if std::mem::take(&mut self.scroll.reveal) {
            if let Some(row) = q.row {
                let group = if q.keys {
                    0
                } else {
                    settings::GROUPS
                        .iter()
                        .scan(0, |n, g| {
                            *n += g.len();
                            Some(*n)
                        })
                        .filter(|n| row >= *n)
                        .count()
                };
                let y = row as f32 * ROW + group as f32 * GAP;
                let to = self.scroll.at.target().clamp((y + ROW - list.h / s).max(0.0), y);
                self.scroll.go(to, now, m);
            }
        }
        let to = self.scroll.at.target();
        self.scroll.go(to, now, m); // the window may have grown
        let mut moving = self.scroll.at.active(now);

        let whole = r.clip;
        r.clip = list;
        let mut y = list.y - px(self.scroll.at.get(now));
        let mut i = 0;
        if q.keys {
            for (i, &(key, _, default)) in bindings.iter().enumerate() {
                let row = Rect::new(card.x + px(10.0), y, w - px(20.0), px(ROW));
                y += row.h;
                if row.y + row.h <= list.y || row.y >= list.y + list.h {
                    continue;
                }
                let hit = Hit::Setting(i);
                let selected = q.row == Some(i);
                if selected || self.hover == Some(hit) {
                    r.rect(row, px(6.0), t.accent, 0.18);
                }
                let mut label = key.replace('_', " ");
                label[..1].make_ascii_uppercase();
                let value = if selected && q.recording {
                    "Press keys…".to_string()
                } else {
                    match crate::input::readable(q.config.keys.bindings.get(key).map(String::as_str).unwrap_or(default)) {
                        s if s.is_empty() => "Off".into(),
                        s => s,
                    }
                };
                let value = value.as_str();
                let y = baseline(fonts, row.center().1);
                text(r, fonts, &label, left, y, t.fg, 1.0, false, row.w * 0.43);
                text(
                    r,
                    fonts,
                    if value.is_empty() { "Disabled" } else { value },
                    row.x + row.w * 0.47,
                    y,
                    t.accent2,
                    1.0,
                    false,
                    row.w * 0.51,
                );
                self.areas.push((hit, row));
            }
        } else {
            for (n, group) in settings::GROUPS.iter().enumerate() {
                if n > 0 {
                    r.rect(Rect::new(left, y + px(GAP / 2.0), right - left, s.round().max(1.0)), 0.0, t.border, 1.0);
                    y += px(GAP);
                }
                for item in *group {
                    let row = Rect::new(card.x + px(10.0), y, w - px(20.0), px(ROW));
                    y += row.h;
                    let seen = row.y + row.h > list.y && row.y < list.y + list.h;
                    if seen {
                        let on = item.enabled(q.config);
                        moving |= self.setting(r, fonts, t, q, v, (i, *item), row, on, now, m);
                    }
                    i += 1;
                }
            }
        }
        r.clip = whole;
        // a hint that there's more
        let more = Rect::new(card.x + px(1.0), list.y + list.h, w - px(2.0), s.round().max(1.0));
        if self.scroll.end > 1.0 {
            r.rect(more, 0.0, t.border, 1.0);
        }

        let y = baseline(fonts, card.y + h - foot / 2.0);
        let (note, color) = q.problem.map_or(
            (if q.keys { "Click to bind · Backspace disables · Esc cancels" } else { "Saved in ~/.config/vesper/config.toml" }, t.dim),
            |p| (p, t.error),
        );
        text(r, fonts, note, left, y, color, 0.85, false, right - left);
        self.close_card(r, card, v, behind);
        moving
    }

    #[allow(clippy::too_many_arguments)]
    fn setting(
        &mut self,
        r: &mut Renderer,
        fonts: &mut Fonts,
        t: &Theme,
        q: &SettingsView,
        v: &View,
        (i, item): (usize, settings::Item),
        row: Rect,
        on: bool,
        now: Instant,
        m: &Motion,
    ) -> bool {
        let s = v.scale;
        let px = |x: f32| (x * s).round();
        let middle = row.y + row.h / 2.0;
        let y = middle + (fonts.metrics.ascent - fonts.metrics.height * 0.22) / 2.0;
        let (less, more, whole) = (Hit::Less(i), Hit::More(i), Hit::Setting(i));
        let hover = [less, more, whole].into_iter().map(|h| self.level(h, false, now, m)).fold(0.0, f32::max);
        let strong = if on { 1.0 } else { 0.38 };
        let shape = row.grow(-px(1.0));
        r.rect(shape, px(9.0), t.fg, 0.05 * hover * strong);
        if q.row == Some(i) {
            r.outline(shape, px(9.0), 1.5 * s, t.accent, 0.9);
        }
        if on {
            self.ripple(r, whole, shape, px(9.0), t.fg, now);
        }
        let mut moving = false;
        let (left, right) = (row.x + px(10.0), row.x + row.w - px(6.0));
        let end = match item.value(q.config, q.choices) {
            Value::Switch(set) => {
                let track = Rect::new(right - px(40.0), middle - px(10.0), px(36.0), px(20.0));
                let a = self.switches.entry(i).or_insert(Anim::new(set as u8 as f32));
                a.go(set as u8 as f32, now, m.travel(240.0), m.curve(Curve::Spring));
                moving = a.active(now);
                let k = a.get(now);
                let c = k.clamp(0.0, 1.0);
                r.halo(track, px(10.0), 7.0 * s, t.accent, 0.25 * c);
                r.rect(track, px(10.0), mix(t.surface_highest, t.accent, c), strong);
                r.outline(track, px(10.0), s.max(1.0), mix(t.border, t.accent, c), strong);
                let d = px(14.0) + px(1.5) * hover;
                let x = track.x + px(10.0) + k * px(16.0);
                r.rect(Rect::new(x - d / 2.0, middle - d / 2.0, d, d), d / 2.0, mix(t.dim, t.on_accent, c), strong);
                track.x
            }
            Value::Text(value) => {
                let b = px(28.0);
                // names of fonts are long; a narrow window has less space for them
                let w = px(166.0).min(row.w * 0.4);
                let start = right - w - 2.0 * b;
                let (from, to) = (Rect::new(start, middle - b / 2.0, b, b), Rect::new(right - b, middle - b / 2.0, b, b));
                let room = w - px(8.0);
                let used = measure(fonts, &value, false).min(room);
                text(r, fonts, &value, start + b + (w - used) / 2.0, y, t.accent2, strong, false, room);
                if on {
                    self.button(r, t, less, from, s, v, 0.55 + 0.45 * hover, now, m);
                    self.button(r, t, more, to, s, v, 0.55 + 0.45 * hover, now, m);
                }
                start
            }
        };
        text(r, fonts, item.label(), left, y, t.fg, strong, false, end - left - px(8.0));
        self.areas.push((whole, row));
        moving
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn ask_card(&mut self, r: &mut Renderer, fonts: &mut Fonts, t: &Theme, q: &AskView, v: &View, now: Instant, m: &Motion) {
        let s = v.scale;
        let px = |x: f32| (x * s).round();
        let behind = std::mem::take(&mut self.areas);
        let need = measure(fonts, q.text, false).max(px(300.0)) + px(44.0);
        let w = need.min(px(520.0)).min(v.width - px(24.0)).round();
        let card = self.open_card(r, t, v, (w, px(136.0)), q.open, m);
        let left = card.x + px(22.0);
        let room = w - px(44.0);
        let baseline = |f: &Fonts, y: f32| y + (f.metrics.ascent - f.metrics.height * 0.22) / 2.0;
        let y = baseline(fonts, card.y + px(31.0));
        text(r, fonts, q.title, left, y, t.fg, 1.0, true, room);
        let y = baseline(fonts, card.y + px(57.0));
        text(r, fonts, q.text, left, y, t.dim, 1.0, false, room);

        let mut x = card.x + w - px(18.0);
        for (hit, label, chosen) in [(Hit::Yes, q.confirm, q.yes), (Hit::No, "Cancel", !q.yes)] {
            let (hover, press) = (self.level(hit, false, now, m), self.level(hit, true, now, m));
            let width = measure(fonts, label, false).round() + px(36.0);
            x -= width;
            let area = Rect::new(x, card.y + card.h - px(48.0), width, px(32.0));
            x -= px(8.0);
            let shrink = if m.travel(1.0).is_zero() { 0.0 } else { press * 1.5 * s };
            let shape = area.grow(-shrink);
            let radius = (9.0 + 7.0 * press) * s;
            let (fill, ink) = if hit == Hit::Yes { (t.error, crate::theme::readable_on(t.error)) } else { (t.surface_highest, t.fg) };
            r.halo(shape, radius, 9.0 * s, fill, 0.3 * hover);
            r.rect(shape, radius, mix(fill, t.fg, 0.12 * hover), 1.0);
            if chosen {
                r.outline(shape.grow(px(3.0)), radius + px(3.0), 1.5 * s, t.accent, 1.0);
            }
            self.ripple(r, hit, shape, radius, ink, now);
            let y = baseline(fonts, area.center().1);
            text(r, fonts, label, area.x + px(18.0), y, ink, 1.0, false, f32::MAX);
            self.areas.push((hit, area));
        }
        self.close_card(r, card, v, behind);
    }
}

/// What a menu entry does
#[derive(Clone, Copy, PartialEq)]
pub enum Pick {
    Do(Action),
    OpenLink,
    CopyLink,
}

pub struct Entry {
    pub pick: Pick,
    pub label: &'static str,
    pub keys: String,
    pub enabled: bool,
    /// Starts a new group, with a line above it
    pub group: bool,
}

pub struct MenuView<'a> {
    pub entries: &'a [Entry],
    /// Where it was asked for
    pub at: (f32, f32),
    pub open: f32,
    /// False while it fades away, when it no longer takes clicks
    pub on: bool,
    pub row: Option<usize>,
}

impl Chrome {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn menu(&mut self, r: &mut Renderer, fonts: &mut Fonts, t: &Theme, q: &MenuView, v: &View, now: Instant, m: &Motion) {
        let s = v.scale;
        let px = |x: f32| (x * s).round();
        let (row, gap, pad, margin) = (px(32.0), px(9.0), px(6.0), px(6.0));
        let widest = |f: &mut Fonts, of: fn(&Entry) -> &str| q.entries.iter().map(|e| measure(f, of(e), false)).fold(0.0, f32::max);
        let w = (widest(fonts, |e| e.label) + widest(fonts, |e| &e.keys) + px(64.0)).min(v.width - 2.0 * margin).round();
        let h = q.entries.len() as f32 * row + q.entries.iter().filter(|e| e.group).count() as f32 * gap + 2.0 * pad;
        // beside the pointer, on whichever side has the space
        let x = q.at.0.min(v.width - w - margin).max(margin).round();
        let up = q.at.1 + h + margin > v.height && q.at.1 - h > margin;
        let y = if up { q.at.1 - h } else { q.at.1.min(v.height - h - margin).max(margin) };
        let slide = if m.travel(1.0).is_zero() { 0.0 } else { (1.0 - q.open) * 8.0 * s };
        let card = Rect::new(x, (y + if up { slide } else { -slide }).round(), w, h);

        r.alpha = q.open.clamp(0.0, 1.0);
        let radius = px(12.0);
        r.halo(Rect::new(card.x, card.y + px(3.0), w, h), radius, 16.0 * s, [0; 3], 0.55);
        r.rect(card, radius, t.surface_high, 1.0);
        r.outline(card, radius, s.max(1.0), mix(t.border, t.accent, 0.4), 1.0);
        let behind = std::mem::take(&mut self.areas);
        let mut y = card.y + pad;
        for (i, e) in q.entries.iter().enumerate() {
            if e.group {
                let line = s.round().max(1.0);
                r.rect(Rect::new(card.x + px(12.0), y + (gap - line) / 2.0, w - px(24.0), line), 0.0, t.border, 1.0);
                y += gap;
            }
            let area = Rect::new(card.x + pad, y, w - 2.0 * pad, row);
            y += row;
            let hit = Hit::Menu(i);
            let hover = if e.enabled { self.level(hit, false, now, m) } else { 0.0 };
            let chosen = if q.row == Some(i) { 1.0 } else { hover };
            r.rect(area, px(8.0), t.accent, 0.22 * chosen);
            if e.enabled {
                self.ripple(r, hit, area, px(8.0), t.fg, now);
            }
            let base = area.center().1 + (fonts.metrics.ascent - fonts.metrics.height * 0.22) / 2.0;
            let strong = if e.enabled { 1.0 } else { 0.38 };
            let keys = area.x + area.w - px(12.0) - measure(fonts, &e.keys, false);
            text(r, fonts, e.label, area.x + px(12.0), base, mix(t.fg, t.accent2, chosen), strong, false, keys - area.x - px(20.0));
            text(r, fonts, &e.keys, keys, base, t.dim, 0.8 * strong, false, f32::MAX);
            if q.on {
                self.areas.push((hit, area));
            }
        }
        r.alpha = 1.0;
        if q.on {
            self.areas.push((Hit::Card, card));
            self.areas.push((Hit::Backdrop, Rect::new(0.0, 0.0, v.width, v.height)));
        }
        self.areas.extend(behind);
    }
}
