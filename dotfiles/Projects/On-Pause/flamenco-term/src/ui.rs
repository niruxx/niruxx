//! The title bar, tabs and status bar: where things are, and how they look and move.

use crate::anim::{Anim, Curve, Motion};
use crate::layout::{Axis, Id, Rect};
use crate::render::{Ink, Letters, Renderer};
use crate::text::Fonts;
use crate::theme::{mix, Rgb, Theme};
use smithay_client_toolkit::reexports::protocols::xdg::shell::client::xdg_toplevel::ResizeEdge;
use std::collections::HashMap;
use std::time::Instant;

mod cards;
pub use cards::{AskView, Entry, MenuView, Pick, Scroll, SettingsView};

/// In logical pixels
pub const TITLE_BAR: f32 = 46.0;
pub const STATUS_BAR: f32 = 27.0;
pub const FONT: f32 = 13.5;

/// Something under the pointer
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hit {
    Tab(Id),
    CloseTab(Id),
    NewTab,
    Split,
    Minimize,
    Maximize,
    Close,
    Bar,
    Status,
    Divider(Id, Axis),
    Pane(Id),
    Edge(ResizeEdge),
    Scrollbar(Id),
    Search,
    /// The search card itself, so clicks don't go through it
    SearchCard,
    SearchOption(usize),
    SearchUp,
    SearchDown,
    SearchClose,
    Settings,
    SettingsClose,
    KeysPage,
    /// A row of the settings, and the arrows in it
    Setting(usize),
    Less(usize),
    More(usize),
    /// The answers to the question before closing
    Yes,
    No,
    /// An entry of the right-click menu
    Menu(usize),
    /// An open card, and the darkened window around it
    Card,
    Backdrop,
}

pub struct TabView {
    pub progress: Option<(u8, u8)>,
    pub activity: bool,
    pub bell: bool,
    pub id: Id,
    pub label: String,
    /// How far it has opened, 0 to 1
    pub open: f32,
}

pub struct View<'a> {
    pub show_tabs: bool,
    pub status_bar: bool,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub tabs: &'a [TabView],
    pub active: Id,
    pub focused: bool,
    pub maximized: bool,
    pub can_minimize: bool,
    pub can_maximize: bool,
    pub process: &'a str,
    pub folder: &'a str,
    pub busy: bool,
    pub search: Option<SearchView<'a>>,
    pub settings: Option<SettingsView<'a>>,
    pub ask: Option<AskView<'a>>,
    pub menu: Option<MenuView<'a>>,
}

pub struct SearchView<'a> {
    pub options: [bool; 5],
    pub query: &'a str,
    /// Which match, of how many
    pub found: Option<(usize, usize)>,
    pub open: f32,
    /// The pane it's for
    pub pane: Rect,
}

struct Ripple {
    on: Hit,
    /// Measured from the button's corner, so it moves along
    at: (f32, f32),
    t: Anim,
}

pub struct Chrome {
    /// What was drawn where, frontmost first
    areas: Vec<(Hit, Rect)>,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
    levels: HashMap<(Hit, bool), Anim>,
    lit: HashMap<Id, Anim>,
    ripples: Vec<Ripple>,
    pill: Option<(Id, Rect, Anim)>,
    pill_drawn: Rect,
    busy: Anim,
    switches: HashMap<usize, Anim>,
    pub scroll: Scroll,
}

impl Chrome {
    pub fn new() -> Self {
        Self {
            areas: Vec::new(),
            hover: None,
            pressed: None,
            levels: HashMap::new(),
            lit: HashMap::new(),
            ripples: Vec::new(),
            pill: None,
            pill_drawn: Rect::default(),
            busy: Anim::new(0.0),
            switches: HashMap::new(),
            scroll: Scroll::new(),
        }
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        self.areas.iter().find(|(_, r)| r.contains(x, y)).map(|(h, _)| *h)
    }

    pub fn press(&mut self, hit: Hit, x: f32, y: f32, now: Instant, m: &Motion) {
        self.pressed = Some(hit);
        if let Some((_, r)) = self.areas.iter().find(|(h, _)| *h == hit) {
            let mut t = Anim::new(0.0);
            t.go(1.0, now, m.travel(450.0), m.curve(Curve::Decel));
            self.ripples.push(Ripple { on: hit, at: (x - r.x, y - r.y), t });
        }
    }

    /// 0 to 1: how hovered or pressed something is right now.
    fn level(&mut self, hit: Hit, press: bool, now: Instant, m: &Motion) -> f32 {
        let on = if press { self.pressed == Some(hit) && self.hover == Some(hit) } else { self.hover == Some(hit) };
        let a = self.levels.entry((hit, press)).or_insert(Anim::new(0.0));
        a.go(on as u8 as f32, now, m.fade(if on { 120.0 } else { 220.0 }), m.curve(Curve::Decel));
        a.get(now)
    }

    /// True while anything is still moving.
    pub fn draw(&mut self, r: &mut Renderer, fonts: &mut Fonts, t: &Theme, v: &View, now: Instant, m: &Motion) -> bool {
        let s = v.scale;
        let px = |x: f32| (x * s).round();
        let bar = Rect::new(0.0, 0.0, v.width, px(TITLE_BAR));
        let line = s.round().max(1.0);
        let strong = if v.focused { 1.0 } else { 0.62 }; // the whole bar steps back with the focus
        self.areas.clear();

        let baseline = |f: &Fonts, y: f32| y + (f.metrics.ascent - f.metrics.height * 0.22) / 2.0;
        if v.show_tabs {
            r.rect(bar, 0.0, mix(t.surface, t.surface_high, 0.45), 1.0);
            r.rect(Rect::new(0.0, bar.h - line, v.width, line), 0.0, t.border, 1.0);

            let (button, tall, gap) = (px(36.0), px(32.0), px(6.0));
            let top = ((bar.h - line - tall) / 2.0).round();
            let middle = top + tall / 2.0;
            // Window buttons, from the right
            let mut right = v.width - px(8.0);
            for (hit, shown) in [(Hit::Close, true), (Hit::Maximize, v.can_maximize), (Hit::Minimize, v.can_minimize)] {
                if shown {
                    right -= button;
                    let area = Rect::new(right, top, button, tall);
                    self.button(r, t, hit, area, s, v, strong, now, m);
                    right -= px(2.0);
                }
            }
            right -= px(6.0);
            r.rect(Rect::new(right, middle - px(9.0), line, px(18.0)), 0.0, t.border, 1.0);
            right -= px(2.0);
            for hit in [Hit::Settings, Hit::Search] {
                right -= px(2.0) + button;
                self.button(r, t, hit, Rect::new(right, top, button, tall), s, v, strong, now, m);
            }
            right -= px(8.0);

            // Name
            let mut x = px(18.0);
            if v.width > px(560.0) {
                r.moon((x + px(8.0), middle), 8.5 * s, mix(t.accent, t.accent2, 0.35));
                x += px(27.0);
                let y = baseline(fonts, middle);
                x += text(r, fonts, "Vesper", x, y, t.fg, strong, true, f32::MAX) + px(14.0);
                r.rect(Rect::new(x, middle - px(9.0), line, px(18.0)), 0.0, t.border, 1.0);
                x += px(14.0);
            } else {
                x = px(8.0);
            }

            // Tabs share what's left when there are many
            let room = (right - x - 2.0 * (button + gap)).max(0.0);
            let share: f32 = v.tabs.iter().map(|t| t.open).sum::<f32>().max(1.0);
            let width = (room / share - gap).clamp(px(44.0), px(176.0));
            let places: Vec<Rect> = v
                .tabs
                .iter()
                .map(|tab| {
                    let place = Rect::new(x, top, (width * tab.open).max(0.0), tall);
                    x += (width + gap) * tab.open;
                    place
                })
                .collect();
            let whole = r.clip;
            r.clip = Rect::new(0.0, 0.0, right, bar.h);

            let radius = px(9.0);
            for (tab, place) in v.tabs.iter().zip(&places) {
                let hover = self.level(Hit::Tab(tab.id), false, now, m).max(self.level(Hit::CloseTab(tab.id), false, now, m));
                r.rect(*place, radius, mix(t.surface_high, t.surface_highest, 0.35 + 0.65 * hover), tab.open);
            }

            // The highlight slides from tab to tab
            if let Some((tab, place)) = v.tabs.iter().zip(&places).find(|(tab, _)| tab.id == v.active) {
                if self.pill.as_ref().is_none_or(|p| p.0 != tab.id) {
                    let mut slide = Anim::new(1.0);
                    if self.pill.is_some() {
                        slide = Anim::new(0.0);
                        slide.go(1.0, now, m.travel(320.0), m.curve(Curve::Spring));
                    }
                    self.pill = Some((tab.id, self.pill_drawn, slide));
                }
                if let Some((_, from, slide)) = &self.pill {
                    let k = slide.get(now);
                    let mixed = |a: f32, b: f32| a + (b - a) * k;
                    let p = Rect::new(mixed(from.x, place.x), place.y, mixed(from.w, place.w).max(0.0), place.h);
                    self.pill_drawn = p;
                    r.halo(p, radius, 11.0 * s, t.accent, 0.30 * strong * tab.open);
                    r.rect(p, radius, t.accent, tab.open * if v.focused { 1.0 } else { 0.72 });
                }
            }

            for (tab, place) in v.tabs.iter().zip(&places) {
                let on = tab.id == v.active;
                let lit = self.lit.entry(tab.id).or_insert(Anim::new(on as u8 as f32));
                lit.go(on as u8 as f32, now, m.fade(200.0), m.curve(Curve::Decel));
                let ink = mix(t.fg, t.on_accent, lit.get(now));
                let alpha = tab.open * tab.open;
                self.ripple(r, Hit::Tab(tab.id), *place, radius, ink, now);

                r.clip = Rect::new(place.x, 0.0, place.w.min(right - place.x).max(0.0), bar.h);
                if let Some((state, percent)) = tab.progress {
                    let color = match state {
                        2 => t.error,
                        4 => t.warning,
                        _ => t.success,
                    };
                    let extent = if state == 3 { 0.5 } else { percent as f32 / 100.0 };
                    r.rect(
                        Rect::new(place.x + px(8.0), place.y + place.h - px(4.0), (place.w - px(16.0)).max(0.0) * extent, px(3.0)),
                        s,
                        color,
                        alpha,
                    );
                }
                let icon = (place.x + px(13.0), middle);
                if tab.activity && !on {
                    let dot = Rect::new(icon.0 + px(2.0), middle - px(4.0), px(8.0), px(8.0));
                    if tab.bell {
                        r.halo(dot, 4.0 * s, 10.0 * s, t.warning, alpha);
                    }
                    r.rect(dot, 4.0 * s, if tab.bell { t.warning } else { t.accent }, alpha);
                } else {
                    let w = 1.6 * s;
                    r.line((icon.0, middle - 4.5 * s), (icon.0 + 4.5 * s, middle), w, ink, alpha);
                    r.line((icon.0 + 4.5 * s, middle), (icon.0, middle + 4.5 * s), w, ink, alpha);
                    r.line((icon.0 + 6.5 * s, middle + 4.5 * s), (icon.0 + 12.0 * s, middle + 4.5 * s), w, ink, alpha);
                }
                let x_size = px(22.0);
                let close = Rect::new(place.x + place.w - x_size - px(6.0), middle - x_size / 2.0, x_size, x_size);
                let start = icon.0 + px(20.0);
                let y = baseline(fonts, middle);
                let hit = Hit::CloseTab(tab.id);
                let (hover, press) = (self.level(hit, false, now, m), self.level(hit, true, now, m));
                // narrow tabs only have space for the cross when it's wanted
                let narrow = place.w < px(90.0) && !on;
                let shown = if narrow { hover } else { 0.7 + 0.3 * hover };
                let end = if narrow && hover < 0.1 { place.x + place.w - px(5.0) } else { close.x - px(2.0) };
                text(r, fonts, &tab.label, start, y, ink, alpha, false, end - start);

                r.rect(close, x_size / 2.0, ink, 0.16 * hover * alpha);
                cross(r, close.center(), 3.8 * s * (1.0 - 0.2 * press), 1.5 * s, ink, shown * alpha);
                r.clip = Rect::new(0.0, 0.0, right, bar.h);
                if tab.open > 0.5 {
                    self.areas.push((hit, close));
                    self.areas.push((Hit::Tab(tab.id), *place));
                }
            }
            for hit in [Hit::NewTab, Hit::Split] {
                self.button(r, t, hit, Rect::new(x, top, button, tall), s, v, strong, now, m);
                x += button + px(2.0);
            }
            r.clip = whole;
            self.areas.push((Hit::Bar, bar));
        }
        if v.status_bar {
            // Status bar
            let status = Rect::new(0.0, v.height - px(STATUS_BAR), v.width, px(STATUS_BAR));
            r.rect(status, 0.0, mix(t.surface, t.surface_high, 0.3), 1.0);
            r.rect(Rect::new(0.0, status.y, v.width, line), 0.0, t.border, 1.0);
            let center = status.y + (status.h + line) / 2.0;
            let y = baseline(fonts, center);
            self.busy.go(v.busy as u8 as f32, now, m.fade(300.0), m.curve(Curve::Decel));
            let dot = mix(t.success, t.accent, self.busy.get(now));
            let end = v.width - px(18.0);
            r.halo(Rect::new(end - px(8.0), center - px(4.0), px(8.0), px(8.0)), px(4.0), 5.0 * s, dot, 0.35);
            r.rect(Rect::new(end - px(8.0), center - px(4.0), px(8.0), px(8.0)), px(4.0), dot, 1.0);
            let code = end - px(20.0) - measure(fonts, "UTF-8", false);
            text(r, fonts, "UTF-8", code, y, t.dim, strong, false, f32::MAX);
            let mut x = px(18.0);
            x += text(r, fonts, v.process, x, y, t.fg, strong, false, code - x - px(30.0)) + px(10.0);
            r.rect(Rect::new(x, center - px(6.0), line, px(12.0)), 0.0, t.border, 1.0);
            x += px(11.0);
            text(r, fonts, v.folder, x, y, t.dim, strong, false, code - x - px(12.0));
            self.areas.push((Hit::Status, status));
        }

        if let Some(search) = v.search.as_ref().filter(|s| s.open > 0.0) {
            self.search_card(r, fonts, t, search, v, now, m);
        }
        let mut moving = false;
        match v.settings.as_ref().filter(|s| s.open > 0.0) {
            Some(settings) => moving = self.settings_card(r, fonts, t, settings, v, now, m),
            None => {
                self.switches.clear();
                self.scroll = Scroll::new();
            }
        }
        if let Some(ask) = v.ask.as_ref().filter(|a| a.open > 0.0) {
            self.ask_card(r, fonts, t, ask, v, now, m);
        }
        if let Some(menu) = v.menu.as_ref().filter(|m| m.open > 0.0) {
            self.menu(r, fonts, t, menu, v, now, m);
        }

        self.ripples.retain(|r| r.t.active(now));
        self.lit.retain(|id, _| v.tabs.iter().any(|t| t.id == *id));
        self.levels.retain(|_, a| a.target() != 0.0 || a.active(now));
        moving
            || !self.ripples.is_empty()
            || self.levels.values().chain(self.lit.values()).any(|a| a.active(now))
            || self.pill.as_ref().is_some_and(|p| p.2.active(now))
            || self.busy.active(now)
    }

    /// Drops in from under the title bar, over the pane being searched.
    #[allow(clippy::too_many_arguments)]
    fn search_card(&mut self, r: &mut Renderer, fonts: &mut Fonts, t: &Theme, q: &SearchView, v: &View, now: Instant, m: &Motion) {
        let s = v.scale;
        let px = |x: f32| (x * s).round();
        let behind = std::mem::take(&mut self.areas); // the card is in front of everything so far
        let (h, margin) = (px(42.0), px(12.0));
        let w = px(380.0).min(q.pane.w - 2.0 * margin).max(px(180.0));
        let drop = if m.travel(1.0).is_zero() { 0.0 } else { (1.0 - q.open) * (h + margin) };
        let card = Rect::new(q.pane.x + q.pane.w - w - margin, q.pane.y + margin - drop, w, h + px(32.0));
        let radius = px(12.0);
        let whole = r.clip;
        r.clip = Rect::new(0.0, q.pane.y, v.width, v.height);
        r.alpha = q.open.clamp(0.0, 1.0);
        r.halo(Rect::new(card.x, card.y + px(3.0), card.w, card.h), radius, 14.0 * s, [0; 3], 0.5);
        r.rect(card, radius, t.surface_highest, 1.0);
        r.outline(card, radius, s.max(1.0), mix(t.border, t.accent, 0.55), 1.0);

        let middle = card.y + h / 2.0;
        let y = middle + (fonts.metrics.ascent - fonts.metrics.height * 0.22) / 2.0;
        lens(r, (card.x + px(20.0), middle), s, 1.5 * s, t.dim, 1.0);

        let b = px(28.0);
        let mut x = card.x + card.w - px(7.0);
        for hit in [Hit::SearchClose, Hit::SearchDown, Hit::SearchUp] {
            x -= b;
            self.button(r, t, hit, Rect::new(x, middle - b / 2.0, b, b), s, v, 1.0, now, m);
        }
        let none = matches!(q.found, Some((_, 0)));
        let count = match q.found {
            Some((_, 0)) => "No results".into(),
            Some((i, n)) => format!("{i} of {n}"),
            None => String::new(),
        };
        let end = x - px(8.0) - measure(fonts, &count, false);
        text(r, fonts, &count, end, y, if none { t.error } else { t.dim }, 1.0, false, f32::MAX);

        // the end of what you type stays in view
        let start = card.x + px(36.0);
        let room = (end - px(10.0) - start).max(0.0);
        let typed = measure(fonts, q.query, false);
        let field = Rect::new(start, card.y, room, h);
        r.clip = Rect::new(start, r.clip.y.max(card.y), room, (card.y + h - r.clip.y.max(card.y)).max(0.0));
        let from = field.x - (typed + px(3.0) - room).max(0.0);
        if q.query.is_empty() {
            text(r, fonts, "Search", from + px(4.0), y, t.dim, 0.7, false, f32::MAX);
        }
        let used = text(r, fonts, q.query, from, y, t.fg, 1.0, false, f32::MAX);
        r.rect(Rect::new(from + used + px(1.0), middle - px(8.0), px(2.0), px(16.0)), px(1.0), t.accent, 1.0);
        r.clip = whole;
        let width = (w - px(12.0)) / 5.0;
        for (i, label) in ["Aa", "Word", ".*", "All", "Filter"].iter().enumerate() {
            let area = Rect::new(card.x + px(6.0) + i as f32 * width, card.y + h, width - px(2.0), px(25.0));
            let hit = Hit::SearchOption(i);
            let on = q.options[i];
            r.rect(area, px(6.0), if on { t.accent } else { t.surface }, if self.hover == Some(hit) || on { 1.0 } else { 0.65 });
            let left = area.x + ((area.w - measure(fonts, label, false)) / 2.0).max(0.0);
            text(r, fonts, label, left, area.center().1 + y - middle, if on { t.on_accent } else { t.fg }, 1.0, false, area.w);
            self.areas.push((hit, area));
        }
        r.alpha = 1.0;
        self.areas.push((Hit::SearchCard, card));
        self.areas.extend(behind);
    }

    fn ripple(&self, r: &mut Renderer, hit: Hit, area: Rect, radius: f32, color: Rgb, now: Instant) {
        for rip in self.ripples.iter().filter(|r| r.on == hit) {
            let k = rip.t.get(now);
            let at = (area.x + rip.at.0, area.y + rip.at.1);
            r.ripple(area, radius, at, (0.15 + k) * area.w * 1.3, color, 0.22 * (1.0 - k));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn button(&mut self, r: &mut Renderer, t: &Theme, hit: Hit, area: Rect, s: f32, v: &View, strong: f32, now: Instant, m: &Motion) {
        let (hover, press) = (self.level(hit, false, now, m), self.level(hit, true, now, m));
        let danger = hit == Hit::Close;
        let fill = if danger { t.error } else { t.accent };
        // rounder and a little smaller while held, like the shell's buttons
        let shrink = if m.travel(1.0).is_zero() { 0.0 } else { press * 1.5 * s };
        let shape = area.grow(-shrink);
        let radius = (9.0 + 7.0 * press) * s;
        r.rect(shape, radius, fill, hover * if danger { 0.85 } else { 0.20 });
        self.ripple(r, hit, shape, radius, t.fg, now);
        let ink = if danger { mix(t.fg, [255; 3], hover) } else { mix(t.fg, t.accent2, hover) };
        let (x, y) = (area.center().0.round(), area.center().1.round());
        let k = s * (1.0 + 0.08 * hover - 0.16 * press);
        let w = 1.5 * s;
        match hit {
            Hit::NewTab => {
                r.line((x - 5.5 * k, y), (x + 5.5 * k, y), w, ink, strong);
                r.line((x, y - 5.5 * k), (x, y + 5.5 * k), w, ink, strong);
            }
            Hit::Split => {
                r.outline(Rect::new(x - 7.0 * k, y - 6.0 * k, 14.0 * k, 12.0 * k), 2.5 * k, w, ink, strong);
                r.line((x, y - 5.0 * k), (x, y + 5.0 * k), w, ink, strong);
            }
            Hit::Minimize => r.line((x - 5.0 * k, y), (x + 5.0 * k, y), w, ink, strong),
            Hit::Maximize if v.maximized => {
                r.outline(Rect::new(x - 5.5 * k, y - 2.5 * k, 8.0 * k, 8.0 * k), 1.5 * k, w, ink, strong);
                r.line((x - 2.0 * k, y - 5.0 * k), (x + 5.0 * k, y - 5.0 * k), w, ink, strong);
                r.line((x + 5.0 * k, y - 5.0 * k), (x + 5.0 * k, y + 2.0 * k), w, ink, strong);
            }
            Hit::Maximize => r.outline(Rect::new(x - 5.0 * k, y - 5.0 * k, 10.0 * k, 10.0 * k), 2.0 * k, w, ink, strong),
            Hit::Search => lens(r, (x, y), k, w, ink, strong),
            Hit::Settings => {
                // turns a little under the pointer
                let turn = if m.travel(1.0).is_zero() { 0.0 } else { hover * std::f32::consts::FRAC_PI_4 };
                for i in 0..8 {
                    let (sin, cos) = (turn + i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                    r.line((x + 5.0 * k * cos, y + 5.0 * k * sin), (x + 6.6 * k * cos, y + 6.6 * k * sin), 2.2 * s, ink, strong);
                }
                r.outline(Rect::new(x - 5.0 * k, y - 5.0 * k, 10.0 * k, 10.0 * k), 5.0 * k, w, ink, strong);
                r.outline(Rect::new(x - 2.0 * k, y - 2.0 * k, 4.0 * k, 4.0 * k), 2.0 * k, 1.2 * s, ink, strong);
            }
            Hit::Less(_) | Hit::More(_) => {
                let d = if matches!(hit, Hit::Less(_)) { 2.0 * k } else { -2.0 * k };
                r.line((x + d, y - 4.0 * k), (x - d, y), w, ink, strong);
                r.line((x - d, y), (x + d, y + 4.0 * k), w, ink, strong);
            }
            Hit::SearchUp | Hit::SearchDown => {
                let d = if hit == Hit::SearchUp { 2.3 * k } else { -2.3 * k };
                r.line((x - 4.6 * k, y + d), (x, y - d), w, ink, strong);
                r.line((x, y - d), (x + 4.6 * k, y + d), w, ink, strong);
            }
            _ => cross(r, (x, y), if danger { 4.8 } else { 3.8 } * k, w, ink, strong),
        }
        self.areas.push((hit, area));
    }
}

fn lens(r: &mut Renderer, (x, y): (f32, f32), k: f32, w: f32, color: Rgb, alpha: f32) {
    r.outline(Rect::new(x - 6.5 * k, y - 6.5 * k, 10.5 * k, 10.5 * k), 5.25 * k, w, color, alpha);
    r.line((x + 2.6 * k, y + 2.6 * k), (x + 6.0 * k, y + 6.0 * k), w, color, alpha);
}

fn cross(r: &mut Renderer, (x, y): (f32, f32), k: f32, w: f32, color: Rgb, alpha: f32) {
    r.line((x - k, y - k), (x + k, y + k), w, color, alpha);
    r.line((x - k, y + k), (x + k, y - k), w, color, alpha);
}

pub fn measure(fonts: &mut Fonts, s: &str, bold: bool) -> f32 {
    s.chars().map(|c| fonts.advance(c, bold)).sum()
}

/// Draw one line, cut with … to fit `max`. Gives the width used.
#[allow(clippy::too_many_arguments)]
fn text(r: &mut Renderer, fonts: &mut Fonts, s: &str, x: f32, y: f32, color: Rgb, alpha: f32, bold: bool, max: f32) -> f32 {
    let ink = Ink { bold, italic: false, color, alpha };
    let dots = fonts.advance('…', bold);
    let fits = measure(fonts, s, bold) <= max;
    let mut pen = 0.0;
    for c in s.chars().filter(|c| !c.is_control()) {
        let a = fonts.advance(c, bold);
        if !fits && pen + a + dots > max {
            if dots <= max {
                r.letter(fonts, '…', x + pen, y.round(), ink);
                pen += dots;
            }
            break;
        }
        if c != ' ' {
            r.letter(fonts, c, x + pen, y.round(), ink);
        }
        pen += a;
    }
    pen
}
