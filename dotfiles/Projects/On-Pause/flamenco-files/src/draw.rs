//! How everything looks: Flamenco Shell's colors, shapes and motion.

use crate::anim::{ease, Anim, Curve};
use crate::apps;
use crate::config::Sort;
use crate::field::Field;
use crate::lang::{mark, tr};
use crate::loc::{self, Loc};
use crate::ops::Choice;
use crate::places;
use crate::render::{sans, Rect, Renderer, Type};
use crate::text::Art;
use crate::theme::{mix, Rgb, Theme};
use crate::ui::*;
use crate::util;
use crate::vfs::{Entry, Fail};
use crate::{search, trf, trn};
use std::hash::Hash;
use std::time::{Duration, Instant};

const TITLE: f32 = 50.0;
const TOOLS: f32 = 58.0;
const STATUS: f32 = 40.0;
const SIDE: f32 = 236.0;
const HEADER: f32 = 34.0;
const CHIPS: f32 = 46.0;

pub const BODY: Type = sans(14.0, 450);
pub const STRONG: Type = sans(14.0, 600);
pub const SMALL: Type = sans(12.0, 430);
pub const LABEL: Type = sans(12.5, 600);
pub const HEAD: Type = sans(19.0, 650);

impl Theme {
    /// Corner radii as in the shell: 4 is small, 8 is normal, 12 is large.
    pub fn r(&self, n: f32) -> f32 {
        n * self.round
    }
    /// Selected things, quieter than the accent itself.
    fn container(&self) -> Rgb {
        mix(self.high, self.accent, if self.dark { 0.30 } else { 0.18 })
    }
    fn line(&self) -> Rgb {
        mix(self.border, self.dim, 0.12)
    }
}

/// One item on its way in: later ones start later.
fn stagger(since: Instant, now: Instant, i: usize, (ms, curve): (f32, Curve)) -> f32 {
    if ms <= 0.0 {
        return 1.0;
    }
    let t = now.saturating_duration_since(since).as_secs_f32() * 1000.0 - (i as f32 * 13.0).min(210.0);
    ease(curve, t / ms)
}

impl Ui {
    /// An animated number that follows `to`. The first time it's simply there.
    pub fn follow(&mut self, key: impl Hash, to: f32, how: (f32, Curve)) -> f32 {
        let (now, frame) = (self.now, self.frame);
        let a = self.anims.entry(id(key)).or_insert((Anim::new(to), frame));
        a.1 = frame;
        a.0.to(to, now, how);
        self.busy |= a.0.active(now);
        a.0.get(now)
    }

    /// Something to click. Returns how much it's hovered, 0 to 1.
    pub fn spot(&mut self, rect: Rect, radius: f32, key: impl Hash, act: Act, cursor: Cursor) -> f32 {
        let id = id(key);
        let on = self.hover == id;
        self.hits.push(Hit { rect, radius, id, act, cursor, label: String::new() });
        let how = self.theme.motion.color;
        self.follow((id, "hover"), on as u8 as f32, how)
    }

    /// What a screen reader calls the thing just added.
    pub fn named(&mut self, label: &str) {
        if self.reading {
            if let Some(h) = self.hits.last_mut() {
                h.label = label.to_owned();
            }
        }
    }

    /// Text to read out that isn't on anything to click.
    pub fn read_out(&mut self, text: &str) {
        if self.reading {
            self.read.push(text.to_owned());
        }
    }

    pub fn draw(&mut self, r: &mut Renderer, (w, h): (f32, f32), now: Instant) {
        self.now = now;
        self.frame += 1;
        self.busy = false;
        if self.update_theme(now) {
            r.fonts.follow(&self.theme.ui_font, &self.theme.mono_font);
        }
        let hover = self.pointer.filter(|_| self.band.is_none()).and_then(|p| self.hits.iter().rev().find(|h| h.rect.has(p)));
        self.hover = hover.map_or(0, |h| h.id);
        self.hits.clear();
        self.names.clear();
        self.read.clear();
        self.caret = None;
        let t = self.theme.clone();

        r.rect(Rect::new(0.0, 0.0, w, h), 0.0, t.bg, 1.0);
        let side = self.side.get(now);
        self.busy |= self.side.active(now);
        let x = (SIDE * side).max(0.0);
        // a row of filters slides in while searching
        let seeking = (self.focus == Focus::Search || self.cur().seeking()) && !self.cur().loc.is_network();
        let chips = self.follow("chips", seeking as u8 as f32, t.motion.enter).clamp(0.0, 1.0);
        let top = TITLE + TOOLS + (CHIPS * chips).round();
        let footer = if self.chooser.is_some() { 62.0 } else { STATUS };
        self.files(r, &t, Rect::new(x, top, w - x, h - top - footer));
        if chips > 0.0 {
            self.chips(r, &t, Rect::new(x, top - CHIPS, w - x, CHIPS), chips, seeking);
        }
        if let Some(c) = &self.chooser {
            let label = if !c.accept.is_empty() {
                &c.accept
            } else if c.save {
                tr("Save")
            } else if c.directory {
                tr("Select folder")
            } else {
                tr("Open")
            };
            let label = r.fit(label, STRONG, (w - x) / 3.0, false);
            let options = !c.filters.is_empty() || !c.choices.is_empty();
            let mut right = w - 14.0;
            right -= self.button(r, &t, right, h - 50.0, &label, Act::Do(Cmd::Choose), Look::Main) + 8.0;
            right -= self.button(r, &t, right, h - 50.0, tr("Cancel"), Act::Close, Look::Plain) + 8.0;
            if options {
                self.button(r, &t, right, h - 50.0, tr("Options"), Act::Do(Cmd::Options), Look::Plain);
            }
        } else {
            self.status(r, &t, Rect::new(x, h - STATUS, w - x, STATUS));
        }
        self.tools(r, &t, Rect::new(x, TITLE, w - x, TOOLS));
        if side > 0.0 {
            self.sidebar(r, &t, Rect::new(x - SIDE, TITLE, SIDE, h - TITLE));
        }
        self.titlebar(r, &t, w);
        self.floating(r, &t, w, h);
        self.draw_ripples(r, &t);
        if self.outline && self.round {
            let on = self.follow("focused", self.focused as u8 as f32, t.motion.color);
            r.outline(Rect::new(0.0, 0.0, w, h), t.r(12.0), 1.5, mix(t.border, t.accent2, 0.15 + 0.75 * on), 0.9);
        }
        let frame = self.frame;
        self.anims.retain(|_, (_, seen)| *seen + 2 > frame);
    }

    fn draw_ripples(&mut self, r: &mut Renderer, t: &Theme) {
        let now = self.now;
        const TIME: f32 = 0.5;
        self.ripples.retain(|p| (now - p.start).as_secs_f32() < TIME);
        self.busy |= !self.ripples.is_empty();
        for p in &self.ripples {
            let f = (now - p.start).as_secs_f32() / TIME;
            let reach = p.rect.w.hypot(p.rect.h) * (0.15 + 0.95 * ease([0.2, 0.0, 0.0, 1.0], f));
            let old = r.clip(p.rect, p.radius);
            let color = if p.dark { t.on_accent } else { t.accent2 };
            r.glow(Rect::new(p.at.0 - reach, p.at.1 - reach, reach * 2.0, reach * 2.0), reach, 8.0, color, 0.2 * (1.0 - f));
            r.unclip(old);
        }
    }

    // ── Pieces ──

    pub fn icon(&self, r: &mut Renderer, t: &Theme, name: &str, (x, y): (f32, f32), px: f32, on: bool, color: Rgb, alpha: f32) {
        r.icon(name, x, y, px, on && t.filled_icons, t.icon_weight.min(if on { 600 } else { 400 }), color, alpha);
    }

    /// A square button with an icon and a border.
    fn icon_button(&mut self, r: &mut Renderer, t: &Theme, rect: Rect, icon: &str, act: Act, enabled: bool) {
        let hot = if enabled { self.spot(rect, t.r(8.0), format!("{act:?}"), act, Cursor::Pointer) } else { 0.0 };
        r.rect(rect, t.r(8.0), mix(t.surface, t.container(), hot), 1.0);
        r.outline(rect, t.r(8.0), 1.0, mix(t.line(), t.accent, hot * 0.7), if enabled { 1.0 } else { 0.6 });
        // arrows lean the way they go
        let lean = 2.0 * hot * t.motion.spatial as u8 as f32;
        let (dx, dy) = match icon {
            "arrow_back" => (-lean, 0.0),
            "arrow_forward" => (lean, 0.0),
            "arrow_upward" => (0.0, -lean),
            _ => (0.0, 0.0),
        };
        let c = rect.center();
        self.icon(r, t, icon, (c.0 + dx, c.1 + dy), 20.0, false, mix(t.fg, t.accent2, hot * 0.5), if enabled { 1.0 } else { 0.35 });
    }

    /// Text on a filled or plain button. Returns its width.
    pub fn button(&mut self, r: &mut Renderer, t: &Theme, right: f32, y: f32, label: &str, act: Act, look: Look) -> f32 {
        let w = r.width(label, STRONG) + 36.0;
        let rect = Rect::new(right - w, y, w, 38.0);
        let hot = self.spot(rect, t.r(8.0), ("button", label), act, Cursor::Pointer);
        self.named(label);
        let (fill, ink) = match look {
            Look::Main => (mix(t.accent, t.accent2, hot * 0.45), t.on_accent),
            Look::Danger => (mix(t.red, [255; 3], hot * 0.15), mix(t.red, [0; 3], 0.85)),
            Look::Plain => (mix(t.high, t.container(), 0.35 + hot * 0.65), t.fg),
        };
        if look == Look::Main && t.shadows {
            r.glow(rect.inset(4.0), t.r(8.0), 14.0, t.accent, 0.35 * hot);
        }
        r.rect(rect, t.r(8.0), fill, 1.0);
        r.centered(label, rect.center().0, rect.center().1, STRONG, ink, 1.0);
        w
    }

    /// On or off, with a knob that slides.
    fn switch(&mut self, r: &mut Renderer, t: &Theme, s: Rect, key: impl Hash, on: bool, hot: f32) {
        let v = self.follow(key, on as u8 as f32, t.motion.spring);
        r.rect(s, 11.0, mix(t.highest, t.accent, v.clamp(0.0, 1.0)), 1.0);
        let knob = 7.0 + hot;
        let kx = s.x + 11.0 + 18.0 * v;
        r.rect(Rect::new(kx - knob, s.center().1 - knob, knob * 2.0, knob * 2.0), knob, mix(t.dim, t.on_accent, v.clamp(0.0, 1.0)), 1.0);
    }

    pub fn input(&mut self, r: &mut Renderer, t: &Theme, x: f32, y: f32, w: f32, f: &Field, on: bool, secret: bool) {
        let mut cut = Field::default();
        let f = if on && !self.preedit.is_empty() && (f.all || f.stem) {
            // it's about to replace what's selected
            cut.text = if f.all { String::new() } else { f.text[f.before().len()..].to_owned() };
            &cut
        } else {
            f
        };
        let text = if secret { "•".repeat(f.text.chars().count()) } else { f.text.clone() };
        let mut before = if secret { "•".repeat(f.caret) } else { f.before().to_owned() };
        let (mut text, mut under) = (text, None);
        if on && !self.preedit.is_empty() {
            // what the input method has so far, underlined
            let from = r.width(&before, BODY);
            text.insert_str(before.len(), &self.preedit);
            before += &self.preedit;
            under = Some(from);
        }
        let caret = r.width(&before, BODY);
        let shift = (caret - w + 6.0).max(0.0);
        let old = r.clip(Rect::new(x - 1.0, y - 14.0, w + 2.0, 28.0), 0.0);
        let full = r.width(&text, BODY);
        if on && (f.all || f.stem) {
            let w = if f.all { full } else { caret };
            r.rect(Rect::new(x - shift - 1.0, y - 11.0, w + 2.0, 22.0), 3.0, t.accent, 0.4);
        }
        r.text(&text, x - shift, y, BODY, t.fg, 1.0);
        if let Some(from) = under {
            r.rect(Rect::new(x + from - shift, y + 10.0, caret - from, 1.5), 0.0, t.accent2, 1.0);
        }
        if on {
            self.caret = Some(Rect::new(x + caret - shift, y - 11.0, 2.0, 22.0));
            let at = self.follow(("caret", w as i32), caret - shift, t.motion.caret);
            // steady while typing, then a soft blink
            let s = (self.now - self.blink).as_secs_f32();
            let show = if s < 0.5 { 1.0 } else { (0.5 + 0.7 * ((s - 0.5) * std::f32::consts::TAU / 1.1).cos()).clamp(0.0, 1.0) };
            r.rect(Rect::new(x + at, y - 9.0, 2.0, 18.0), 1.0, t.accent2, show);
            self.busy |= self.focused && s < 20.0;
        }
        r.unclip(old);
    }

    pub fn spinner(&mut self, r: &mut Renderer, t: &Theme, center: (f32, f32), radius: f32, alpha: f32) {
        let s = self.now.duration_since(self.start_of_time()).as_secs_f32();
        // it grows and shrinks as it goes round
        let long = 0.12 + 0.28 * (0.5 - 0.5 * (s * 3.4).cos());
        r.ring(center, radius, radius * 0.24, 0.0, 1.0, t.highest, alpha);
        r.ring(center, radius, radius * 0.24, (s * 0.85).fract(), long, t.accent, alpha);
        self.busy = true;
    }

    fn start_of_time(&self) -> Instant {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *START.get_or_init(|| self.now)
    }

    fn check(&mut self, r: &mut Renderer, t: &Theme, x: f32, y: f32, label: &str, on: bool, act: Act) -> f32 {
        let w = r.width(label, BODY) + 32.0;
        let hot = self.spot(Rect::new(x - 4.0, y - 15.0, w + 8.0, 30.0), t.r(6.0), ("check", label), act, Cursor::Pointer);
        self.named(label);
        let v = self.follow(("checked", label), on as u8 as f32, t.motion.spring);
        let b = Rect::new(x, y - 9.0, 18.0, 18.0);
        r.outline(b, t.r(5.0), 1.5, mix(t.dim, t.accent2, hot), 1.0);
        let k = v.clamp(0.0, 1.2);
        if k > 0.0 {
            let form = r.form(b.center(), k, 0.0, 0.0);
            r.rect(b, t.r(5.0), t.accent, 1.0);
            r.icon("check", b.center().0, b.center().1, 15.0, false, 700, t.on_accent, 1.0);
            r.unform(form);
        }
        r.text(label, x + 28.0, y, BODY, t.fg, 1.0);
        w
    }

    // ── The parts of the window ──

    fn titlebar(&mut self, r: &mut Renderer, t: &Theme, w: f32) {
        let bar = Rect::new(0.0, 0.0, w, TITLE);
        self.spot(bar, 0.0, "titlebar", Act::TitleBar, Cursor::Default);
        let on = self.follow("focused", self.focused as u8 as f32, t.motion.color);
        let ink = mix(t.dim, t.fg, on);
        r.rect(bar, 0.0, mix(t.bg, t.surface, 0.35), 1.0);
        self.icon(r, t, "folder", (32.0, TITLE / 2.0), 24.0, false, mix(t.dim, t.accent2, on), 1.0);
        let heading = self.chooser.as_ref().map_or("Sombra Files", |c| c.title.as_str());
        let heading = r.fit(heading, sans(16.0, 600), w * 0.32, false);
        let title = r.text(&heading, 54.0, TITLE / 2.0, sans(16.0, 600), ink, 1.0);

        let mut x = w - 14.0;
        for (icon, act) in
            [("close", Act::Close), (if self.maximized { "collapse_content" } else { "crop_square" }, Act::Maximize), ("remove", Act::Minimize)]
        {
            let b = Rect::new(x - 36.0, (TITLE - 34.0) / 2.0, 36.0, 34.0);
            let close = act == Act::Close;
            let hot = self.spot(b, t.r(8.0), format!("{act:?}"), act, Cursor::Default);
            r.rect(b, t.r(8.0), if close { t.red } else { t.highest }, hot);
            let c = if close { mix(ink, mix(t.red, [0; 3], 0.85), hot) } else { ink };
            r.icon(icon, b.center().0, b.center().1, 19.0, false, 400, c, 1.0);
            x -= 42.0;
        }

        if self.tabs.len() > 1 {
            let from = (SIDE + 8.0).max(54.0 + title + 24.0);
            let space = x - from - 44.0;
            let each = (space / self.tabs.len() as f32).clamp(40.0, 210.0);
            let y = 8.0;
            let mark = self.follow("tab mark", self.tab as f32, t.motion.spring);
            let old = r.clip(Rect::new(from, 0.0, space, TITLE), 0.0);
            let pill = Rect::new(from + mark * each, y, each - 6.0, TITLE - 16.0);
            r.rect(pill, t.r(8.0), t.container(), 1.0);
            r.outline(pill, t.r(8.0), 1.0, t.accent, 0.4);
            for i in 0..self.tabs.len() {
                let b = Rect::new(from + i as f32 * each, y, each - 6.0, TITLE - 16.0);
                let (l, key) = (self.tabs[i].loc.clone(), ("tab", self.tabs[i].id));
                let hot = self.spot(b, t.r(8.0), key, Act::Tab(i), Cursor::Pointer);
                self.named(&l.name());
                let drop = self.is_target(id(key));
                r.rect(b, t.r(8.0), t.highest, if i == self.tab { 0.0 } else { 0.5 * hot });
                r.outline(b, t.r(8.0), 2.0, t.accent2, drop);
                let ink = mix(t.dim, t.fg, if i == self.tab { 1.0 } else { hot });
                let c = b.center().1;
                self.icon(r, t, places::icon_for(&l, &self.standard), (b.x + 18.0, c), 17.0, i == self.tab, if i == self.tab { t.accent2 } else { ink }, 1.0);
                let name = r.fit(&l.name(), BODY, b.w - 62.0, false);
                r.text(&name, b.x + 33.0, c, BODY, ink, 1.0);
                if each > 90.0 {
                    let x = Rect::new(b.right() - 27.0, c - 11.0, 22.0, 22.0);
                    let hot = self.spot(x, t.r(6.0), ("close tab", self.tabs[i].id), Act::CloseTab(i), Cursor::Pointer);
                    r.rect(x, t.r(6.0), t.highest, hot);
                    r.icon("close", x.center().0, x.center().1, 15.0, false, 500, ink, 0.6 + 0.4 * hot);
                }
            }
            r.unclip(old);
            let b = Rect::new(from + each * self.tabs.len() as f32 + 2.0, y + 1.0, 32.0, 32.0);
            let hot = self.spot(b, t.r(8.0), "new tab", Act::Do(Cmd::NewTab), Cursor::Pointer);
            r.rect(b, t.r(8.0), t.highest, hot);
            r.icon("add", b.center().0, b.center().1, 19.0, false, 400, t.fg, 1.0);
        }
    }

    fn is_target(&self, key: u64) -> f32 {
        self.over.as_ref().and_then(|o| o.target.as_ref()).is_some_and(|t| t.0 == key) as u8 as f32
    }

    fn sidebar(&mut self, r: &mut Renderer, t: &Theme, side: Rect) {
        r.gradient(side, 0.0, (mix(t.surface, t.high, 0.75), 1.0), (t.surface, 1.0), true);
        r.rect(Rect::new(side.right() - 1.0, side.y, 1.0, side.h), 0.0, t.border, 0.5);
        let clip = r.clip(side, 0.0);
        let here = self.cur().loc.clone();

        enum Row {
            Line,
            Head(&'static str),
            Place { icon: String, name: String, sub: Option<String>, meter: Option<f32>, act: Act, on: bool, eject: Option<Cmd> },
        }
        let place = |icon: &str, name: &str, l: &Loc| Row::Place {
            icon: icon.into(),
            name: name.into(),
            sub: None,
            meter: None,
            act: Act::Go(l.clone()),
            on: here == *l,
            eject: None,
        };
        let mut rows: Vec<Row> = self.standard.iter().map(|p| place(p.icon, &p.name, &p.loc)).collect();
        rows.insert(1, place("history", tr("Recent"), &Loc::Recent));
        rows.insert(2, place("star", tr("Starred"), &Loc::Starred));
        rows.push(place("delete", tr("Trash"), &Loc::Local(loc::trash_files())));
        {
            rows.extend([Row::Line, Row::Head(tr("Bookmarks"))]);
            rows.extend(self.bookmarks.iter().map(|p| place(p.icon, &p.name, &p.loc)));
        }
        rows.extend([Row::Line, Row::Head(tr("Devices"))]);
        for d in self.drives.iter().filter(|d| d.sidebar()) {
            let on = d.path.as_deref().is_some_and(|p| here.local() == Some(p));
            rows.push(Row::Place {
                icon: if d.removable { "usb" } else { "hard_drive" }.into(),
                name: d.name.clone(),
                sub: Some(match d.space {
                    Some((free, total)) => trf!("{free} free of {total}", free = util::size(free), total = util::size(total)),
                    None if d.locked => tr("Locked").into(),
                    None if d.path.is_some() => tr("Connected").into(),
                    None => tr("Not mounted").into(),
                }),
                meter: d.space.map(|(free, total)| 1.0 - free as f32 / total.max(1) as f32),
                act: match &d.path {
                    Some(p) => Act::Go(Loc::Local(p.clone())),
                    None if d.locked => Act::Do(Cmd::MountLocked(d.device.clone())),
                    None => Act::Do(Cmd::Mount(d.device.clone())),
                },
                on,
                eject: d.ejectable().then(|| Cmd::Eject(d.device.clone(), d.removable)),
            });
        }
        rows.extend([Row::Line, Row::Head(tr("Network"))]);
        rows.push(place("lan", tr("Other Locations"), &Loc::network()));
        for s in &self.config.servers {
            let l = Loc::server(&s.host);
            let mut p = place("dns", &s.host, &l);
            if let Row::Place { on, .. } = &mut p {
                *on = matches!(&here, Loc::Smb { host, .. } if *host == s.host);
            }
            rows.push(p);
        }

        let height: f32 = rows
            .iter()
            .map(|r| match r {
                Row::Line => 17.0,
                Row::Head(_) => 28.0,
                Row::Place { sub: Some(_), .. } => 58.0,
                Row::Place { .. } => 43.0,
            })
            .sum::<f32>()
            + 28.0;
        self.side_scroll = self.side_scroll.min((height - side.h).max(0.0));
        let scroll = self.follow("side scroll", self.side_scroll, t.motion.shift);
        let mut y = side.y + 14.0 - scroll;

        // the pill glides between places
        let mut at = y;
        let mut on = None;
        for row in &rows {
            let h = match row {
                Row::Line => 17.0,
                Row::Head(_) => 28.0,
                Row::Place { sub, on: o, .. } => {
                    let h = if sub.is_some() { 58.0 } else { 43.0 };
                    if *o && on.is_none() {
                        on = Some((at + scroll, h - 3.0));
                    }
                    h
                }
            };
            at += h;
        }
        let shown = self.follow("pill shown", on.is_some() as u8 as f32, t.motion.fade);
        let last = self.anims.get(&id("pill y")).map_or((side.y, 40.0), |a| (a.0.target(), 40.0));
        let (py, ph) = on.unwrap_or(last);
        // appearing out of nowhere, it doesn't fly in from its last place
        if shown == 0.0 {
            self.anims.remove(&id("pill y"));
        }
        let py = self.follow("pill y", py, t.motion.spring) - scroll;
        let ph = self.follow("pill h", ph, t.motion.shift);
        let pill = Rect::new(side.x + 10.0, py, side.w - 20.0, ph);
        if t.shadows {
            r.glow(pill.inset(5.0), t.r(10.0), 16.0, t.accent, 0.30 * shown);
        }
        r.gradient(pill, t.r(10.0), (t.accent, shown), (mix(t.accent, t.accent2, 0.55), shown), false);

        for row in rows {
            match row {
                Row::Line => {
                    r.rect(Rect::new(side.x + 14.0, y + 8.0, side.w - 28.0, 1.0), 0.0, t.border, 0.9);
                    y += 17.0;
                }
                Row::Head(text) => {
                    if text == tr("Bookmarks") {
                        let b = Rect::new(side.x + 10.0, y, side.w - 20.0, 28.0).cut(side);
                        self.spot(b, t.r(6.0), "bookmark drop", Act::BookmarkArea, Cursor::Default);
                        self.named(text);
                        r.outline(b, t.r(6.0), 2.0, t.accent2, self.is_target(id("bookmark drop")));
                    }
                    r.text(text, side.x + 22.0, y + 13.0, LABEL, t.accent2, 1.0);
                    y += 28.0;
                }
                Row::Place { icon, name, sub, meter, act, on, eject } => {
                    let h = if sub.is_some() { 55.0 } else { 40.0 };
                    let b = Rect::new(side.x + 10.0, y, side.w - 20.0, h);
                    let key = ("place", format!("{act:?}"));
                    let target = self.is_target(id(&key));
                    let hot = self.spot(b.cut(side), t.r(10.0), key, act, Cursor::Pointer);
                    self.named(&name);
                    let on = on && b.y > pill.y - 30.0 && b.y < pill.y + 30.0;
                    if !on {
                        r.rect(b, t.r(10.0), t.container(), 0.55 * hot);
                    }
                    r.outline(b, t.r(10.0), 2.0, t.accent2, target);
                    let ink = if on { t.on_accent } else { t.fg };
                    let push = 2.0 * hot * t.motion.spatial as u8 as f32 * !on as u8 as f32;
                    let mid = if sub.is_some() { y + 17.0 } else { y + h / 2.0 };
                    self.icon(r, t, &icon, (b.x + 24.0 + push, mid), 21.0, on, if on { ink } else { mix(ink, t.accent2, 0.25 + 0.5 * hot) }, 1.0);
                    let room = b.w - 62.0 - if eject.is_some() { 26.0 } else { 0.0 };
                    let name = r.fit(&name, if on { STRONG } else { BODY }, room, false);
                    r.text(&name, b.x + 48.0 + push, mid, if on { STRONG } else { BODY }, ink, 1.0);
                    if let Some(s) = sub {
                        let s = r.fit(&s, sans(11.5, 430), b.w - 58.0, false);
                        r.text(&s, b.x + 48.0, y + 34.0, sans(11.5, 430), if on { ink } else { t.dim }, if on { 0.8 } else { 1.0 });
                    }
                    if let Some(m) = meter {
                        let bar = Rect::new(b.x + 48.0, y + 45.0, b.w - 64.0, 3.0);
                        r.rect(bar, 1.5, if on { t.on_accent } else { t.highest }, if on { 0.25 } else { 1.0 });
                        let v = self.follow(("meter", &name), m, t.motion.enter);
                        let color = if on { t.on_accent } else if m > 0.92 { t.red } else { t.accent };
                        r.rect(Rect::new(bar.x, bar.y, bar.w * v.clamp(0.0, 1.0), 3.0), 1.5, color, 1.0);
                    }
                    if let Some(c) = eject {
                        let e = Rect::new(b.right() - 32.0, mid - 12.0, 24.0, 24.0);
                        let hot = self.spot(e.cut(side), t.r(6.0), ("eject", &name), Act::Do(c), Cursor::Pointer);
                        r.rect(e, t.r(6.0), t.highest, hot);
                        self.icon(r, t, "eject", e.center(), 17.0, true, if on { ink } else { t.accent2 }, 1.0);
                    }
                    y += h + 3.0;
                }
            }
        }
        r.unclip(clip);
    }

    fn tools(&mut self, r: &mut Renderer, t: &Theme, bar: Rect) {
        r.rect(bar, 0.0, mix(t.bg, t.surface, 0.55), 1.0);
        r.rect(Rect::new(bar.x, bar.bottom() - 1.0, bar.w, 1.0), 0.0, t.border, 0.8);
        let (y, h) = (bar.y + 10.0, 38.0);
        let mut x = bar.x + 14.0;
        let (back, forward, up) = (self.cur().can_back(), self.cur().can_forward(), self.cur().loc.parent().is_some());
        for (icon, act, on) in [("arrow_back", Act::Back, back), ("arrow_forward", Act::Forward, forward), ("arrow_upward", Act::Up, up)] {
            self.icon_button(r, t, Rect::new(x, y, 38.0, h), icon, act, on);
            x += 46.0;
        }
        let mut right = bar.right() - 14.0;
        self.icon_button(r, t, Rect::new(right - 38.0, y, 38.0, h), "more_vert", Act::MainMenu, true);
        right -= 48.0;

        // grid or list, with a thumb that slides
        let sw = Rect::new(right - 88.0, y, 88.0, h);
        r.rect(sw, t.r(8.0), t.surface, 1.0);
        r.outline(sw, t.r(8.0), 1.0, t.line(), 1.0);
        let k = self.follow("view", !self.cur().view.grid as u8 as f32, t.motion.spring);
        r.rect(Rect::new(sw.x + 44.0 * k, y, 44.0, h).inset(1.0), t.r(7.0), mix(t.container(), t.accent, 0.35), 1.0);
        for (i, (icon, grid)) in [("grid_view", true), ("menu", false)].into_iter().enumerate() {
            let b = Rect::new(sw.x + 44.0 * i as f32, y, 44.0, h);
            let hot = self.spot(b, t.r(8.0), ("view", grid), Act::Do(Cmd::Grid(grid)), Cursor::Pointer);
            let on = self.cur().view.grid == grid;
            self.icon(r, t, icon, b.center(), 20.0, false, mix(if on { t.fg } else { t.dim }, t.fg, hot), 1.0);
        }
        right = sw.x - 12.0;

        // search grows when used
        let room = right - x - 4.0;
        let busy = self.focus == Focus::Search || self.cur().seeking();
        // in a narrow window it's a button, and takes over when it's used
        let narrow = room < 420.0;
        let want = match (narrow, busy) {
            (true, true) => room,
            (true, false) => 38.0,
            (false, true) => (room * 0.46).clamp(200.0, 340.0),
            (false, false) => (room * 0.36).clamp(150.0, 340.0),
        };
        let sw = self.follow("search width", want, t.motion.enter);
        let s = Rect::new(right - sw, y, sw, h);
        self.search(r, t, s);
        let path = Rect::new(x + 4.0, y, s.x - x - 16.0, h);
        if path.w > 60.0 {
            self.breadcrumbs(r, t, path);
        }
    }

    fn search(&mut self, r: &mut Renderer, t: &Theme, b: Rect) {
        let on = self.focus == Focus::Search && self.dialog.is_none() && self.preview.is_none();
        let hot = self.spot(b, t.r(8.0), "search", Act::Do(Cmd::Search), Cursor::Text);
        let lit = self.follow("search lit", on as u8 as f32, t.motion.color);
        if t.shadows {
            r.glow(b.inset(3.0), t.r(8.0), 12.0, t.accent, 0.3 * lit);
        }
        r.rect(b, t.r(8.0), mix(t.surface, t.high, hot.max(lit)), 1.0);
        r.outline(b, t.r(8.0), 1.0 + 0.5 * lit, mix(t.line(), t.accent, lit.max(hot * 0.4)), 1.0);
        let c = b.center().1;
        let clip = r.clip(b, t.r(8.0));
        if self.cur().searching {
            self.spinner(r, t, (b.x + 21.0, c), 8.0, 1.0);
        } else {
            self.icon(r, t, "search", (b.x + if b.w < 60.0 { b.w / 2.0 } else { 21.0 }, c), 20.0, false, mix(t.fg, t.accent2, lit), 1.0);
        }
        if b.w < 90.0 {
            return r.unclip(clip);
        }
        let q = &self.cur().query;
        let (text, caret, all) = (q.text.clone(), q.caret, q.all);
        let end = if !on && !self.cur().seeking() { 10.0 } else { 36.0 };
        if text.is_empty() {
            let hint = r.fit(&trf!("Search in {place}…", place = self.cur().loc.name()), BODY, b.w - 40.0 - end, false);
            r.text(&hint, b.x + 40.0, c, BODY, t.dim, 0.85);
        }
        self.input(r, t, b.x + 40.0, c, b.w - 40.0 - end, &Field { text: text.clone(), caret, all, stem: false }, on, false);
        if on || self.cur().seeking() {
            let x = Rect::new(b.right() - 30.0, c - 13.0, 26.0, 26.0);
            let hot = self.spot(x, t.r(6.0), "clear search", Act::ClearSearch, Cursor::Pointer);
            r.rect(x, t.r(6.0), t.highest, hot);
            r.icon("close", x.center().0, x.center().1, 17.0, false, 400, t.dim, 1.0);
        }
        r.unclip(clip);
    }

    /// What to look for besides a name.
    fn chips(&mut self, r: &mut Renderer, t: &Theme, b: Rect, k: f32, live: bool) {
        let clip = r.clip(Rect::new(b.x, TITLE + TOOLS, b.w, b.h), 0.0);
        let alpha = std::mem::replace(&mut r.alpha, k);
        r.rect(b, 0.0, mix(t.bg, t.surface, 0.3), 1.0);
        r.rect(Rect::new(b.x, b.bottom() - 1.0, b.w, 1.0), 0.0, t.border, 0.6);
        let hits = self.hits.len();
        let (f, deep, real) = (self.cur().filter, self.cur().deep, self.cur().loc.holds_files());
        let (icon, what) = f.what.row();
        let mut chips = vec![
            ("history", f.when.label(), Act::WhenMenu, f.when != search::When::Any, true),
            (icon, what.to_owned(), Act::WhatMenu, f.what != search::What::Anything, true),
        ];
        if real {
            chips.push(("account_tree", tr("Folders inside").into(), Act::DeepSearch, deep, false));
        }
        if self.cur().loc.local().is_some() {
            chips.push(("article", tr("Text in files").into(), Act::InText, f.text, false));
        }
        let (mut x, y) = (b.x + 14.0, b.y + 8.0);
        for (icon, label, act, on, more) in chips {
            let w = r.width(&label, BODY) + if more { 66.0 } else { 46.0 };
            let c = Rect::new(x, y, w, 30.0);
            let hot = self.spot(c, 15.0, ("chip", format!("{act:?}")), act, Cursor::Pointer);
            self.named(&label);
            let v = self.follow(("chip on", icon == "account_tree", icon == "article", more, x as i32), on as u8 as f32, t.motion.color);
            r.rect(c, t.r(15.0).min(15.0), mix(mix(t.surface, t.high, hot), t.container(), v), 1.0);
            r.outline(c, t.r(15.0).min(15.0), 1.0, mix(t.line(), t.accent, v.max(hot * 0.5)), 1.0);
            let ink = mix(mix(t.dim, t.fg, hot), t.fg, v);
            self.icon(r, t, icon, (x + 19.0, y + 15.0), 17.0, on, mix(ink, t.accent2, v), 1.0);
            r.text(&label, x + 34.0, y + 15.0, BODY, ink, 1.0);
            if more {
                r.icon("arrow_drop_down", x + w - 17.0, y + 15.0, 20.0, false, 400, ink, 1.0);
            }
            x += w + 8.0;
        }
        if !live {
            self.hits.truncate(hits);
        }
        r.alpha = alpha;
        r.unclip(clip);
    }

    fn breadcrumbs(&mut self, r: &mut Renderer, t: &Theme, b: Rect) {
        let on = self.focus == Focus::Path && self.dialog.is_none();
        let lit = self.follow("path lit", on as u8 as f32, t.motion.color);
        let hot = self.spot(b, t.r(8.0), "path", Act::Do(Cmd::EditPath), Cursor::Text);
        r.rect(b, t.r(8.0), mix(t.surface, t.high, lit), 1.0);
        r.outline(b, t.r(8.0), 1.0 + 0.5 * lit, mix(t.line(), t.accent, lit.max(hot * 0.3)), 1.0);
        let c = b.center().1;
        if on {
            let f = Field { text: self.path.text.clone(), caret: self.path.caret, all: self.path.all, stem: false };
            return self.input(r, t, b.x + 14.0, c, b.w - 28.0, &f, true, false);
        }
        let crumbs = self.cur().loc.crumbs();
        let clip = r.clip(b.inset(1.0), t.r(8.0));
        // names from the end, as many as fit
        let icon = places::icon_for(&crumbs[0], &self.standard).to_owned();
        let names: Vec<String> = crumbs.iter().map(|l| {
            let n = l.name();
            r.fit(&n, BODY, (b.w - 82.0).clamp(30.0, 190.0), false)
        }).collect();
        let widths: Vec<f32> = names.iter().map(|n| r.width(n, BODY) + 20.0).collect();
        let (mut from, mut used) = (names.len() - 1, widths[names.len() - 1] + 48.0);
        while from > 0 && used + widths[from - 1] + 14.0 < b.w - 12.0 {
            from -= 1;
            used += widths[from] + 14.0;
        }
        let mut x = b.x + 12.0;
        self.icon(r, t, if from == 0 { &icon } else { "more_horiz" }, (x + 9.0, c), 19.0, false, t.fg, 1.0);
        if from > 0 {
            self.spot(Rect::new(x - 6.0, b.y, 30.0, b.h), t.r(6.0), "more path", Act::Go(crumbs[from - 1].clone()), Cursor::Pointer);
        }
        x += 22.0;
        for i in from..names.len() {
            let last = i + 1 == names.len();
            let p = Rect::new(x, b.y + 4.0, widths[i], b.h - 8.0);
            let key = ("crumb", i, crumbs[i].text());
            // a new one slides out of the one before
            let seen = self.anims.contains_key(&id((id(&key), "in")));
            if !seen {
                self.anims.insert(id((id(&key), "in")), (Anim::new(if t.motion.spatial { 0.0 } else { 1.0 }), self.frame));
            }
            let k = self.follow((id(&key), "in"), 1.0, t.motion.enter);
            let target = self.is_target(id(&key));
            let hot = self.spot(p, t.r(6.0), &key, Act::Go(crumbs[i].clone()), Cursor::Pointer);
            self.named(&crumbs[i].name());
            let sel = self.follow((id(&key), "last"), last as u8 as f32, t.motion.color);
            let alpha = std::mem::replace(&mut r.alpha, k.clamp(0.0, 1.0));
            let form = r.form(p.center(), 1.0, -12.0 * (1.0 - k), 0.0);
            r.rect(p, t.r(7.0), t.container(), sel.max(hot * 0.6));
            r.outline(p, t.r(7.0), 1.0, t.accent, 0.45 * sel);
            r.outline(p, t.r(7.0), 2.0, t.accent2, target);
            r.text(&names[i], x + 10.0, c, BODY, t.fg, 1.0);
            x += widths[i];
            if !last {
                r.text("/", x + 4.5, c, BODY, t.dim, 0.8);
            }
            r.unform(form);
            r.alpha = alpha;
            x += 14.0;
        }
        r.unclip(clip);
    }

    fn status(&mut self, r: &mut Renderer, t: &Theme, b: Rect) {
        r.rect(b, 0.0, mix(t.bg, t.surface, 0.55), 1.0);
        r.rect(Rect::new(b.x, b.y, b.w, 1.0), 0.0, t.border, 0.8);
        let c = b.center().1;
        let tab = self.cur();
        let mut text = util::items(tab.items.len());
        let chosen = self.chosen();
        if !chosen.is_empty() {
            let dirs = chosen.iter().filter(|e| e.dir).count();
            let size: u64 = chosen.iter().map(|e| e.size).sum();
            let what = match (dirs, chosen.len()) {
                (d, n) if d == n => util::folders(d),
                (0, _) => util::size(size),
                (d, _) => trf!("{folders} and {size}", folders = util::folders(d), size = util::size(size)),
            };
            text += "  ·  ";
            text += &trn!(chosen.len(), "{n} selected ({what})", "{n} selected ({what})", what);
        }
        if tab.searching {
            text += "  ·  ";
            text += tr("searching…");
        }
        let space = tab.space;
        self.read_out(&text);
        r.text(&text, b.x + 18.0, c, sans(13.0, 450), t.fg, 0.92);
        if let Some((free, total)) = space {
            let text = trf!("{free} free of {total}", free = util::size(free), total = util::size(total));
            let w = r.width(&text, sans(13.0, 450));
            if b.w > w + 360.0 {
                r.text(&text, b.right() - 18.0 - w, c, sans(13.0, 450), t.fg, 0.92);
                self.icon(r, t, "hard_drive", (b.right() - 36.0 - w, c), 19.0, false, t.fg, 1.0);
            }
        }
    }

    // ── Files ──

    fn files(&mut self, r: &mut Renderer, t: &Theme, area: Rect) {
        let grid = self.cur().view.grid || self.cur().loc.is_network();
        let view = if grid { area } else { Rect::new(area.x, area.y + HEADER, area.w, area.h - HEADER) };
        self.spot(area, 0.0, "files", Act::Empty, Cursor::Default);
        let n = self.cur().items.len();
        let layout = if grid {
            let z = self.follow("zoom", self.cur().view.zoom, t.motion.enter);
            let cols = ((area.w - 32.0) / (z + 62.0).max(126.0)).floor().max(1.0);
            Layout { grid, cols: cols as usize, w: (area.w - 32.0) / cols, h: (z * 0.9 + 94.0).round(), top: 14.0, view: Rect::new(area.x + 16.0, area.y, area.w - 32.0, area.h) }
        } else {
            let z = self.follow("list zoom", self.cur().view.list_zoom, t.motion.enter);
            Layout { grid, cols: 1, w: area.w - 24.0, h: (z + 18.0).round(), top: 6.0, view: Rect::new(area.x + 12.0, view.y, area.w - 24.0, view.h) }
        };
        let now = self.now;
        let i = self.tab;
        {
            // a different number of columns: everything flows to its new place
            let tab = &mut self.tabs[i];
            if tab.layout.grid == grid && tab.layout.cols != layout.cols && !tab.places.is_empty() && !tab.flow.active(now) {
                tab.before = tab.places.clone();
                tab.flow.jump(0.0);
                tab.flow.to(1.0, now, t.motion.enter);
            }
            tab.layout = layout;
            let max = (layout.height(n) - layout.view.h).max(0.0);
            if tab.scroll.target() > max {
                tab.scroll.to(max, now, t.motion.shift);
            }
        }
        let (scroll, flow) = (self.cur().scroll.get(now), self.cur().flow.get(now));
        self.busy |= self.cur().scroll.active(now) || self.cur().flow.active(now);

        let clip = r.clip(view, 0.0);
        if self.over.as_ref().and_then(|o| o.target.as_ref()).is_some_and(|t| t.0 == 0) {
            let b = view.inset(6.0);
            r.rect(b, t.r(12.0), t.accent, 0.07);
            r.outline(b, t.r(12.0), 2.0, t.accent2, 0.8);
        }
        let items = self.cur().items.clone();
        let (entered, from) = (self.cur().entered, self.cur().from);
        let slow = self.cur().waiting.is_some_and(|w| now - w > Duration::from_millis(160));
        if let Some(f) = self.cur().fail.clone() {
            self.failed(r, t, view, &f);
        } else if items.is_empty() {
            if self.cur().waiting.is_some() {
                if slow {
                    self.spinner(r, t, view.center(), 22.0, 1.0);
                }
            } else {
                self.nothing(r, t, view);
            }
        }

        let cols = layout.cols.max(1);
        let first = ((scroll - layout.top) / layout.h).floor().max(0.0) as usize * cols;
        let last = (((scroll + layout.view.h - layout.top) / layout.h).ceil().max(0.0) as usize * cols + cols).min(n);
        let mut places = std::collections::HashMap::new();
        for i in first.min(n)..last {
            let e = &items[i];
            let key = id(&e.loc);
            let mut c = layout.cell(i);
            places.insert(key, (c.x, c.y));
            let mut pop = 1.0;
            if flow < 1.0 || self.cur().flow.active(now) {
                match self.cur().before.get(&key) {
                    Some(&(x, y)) => (c.x, c.y) = (x + (c.x - x) * flow, y + (c.y - y) * flow),
                    None if flow < 1.0 => pop = flow,
                    None => {}
                }
            }
            let k = stagger(entered, now, i - first.min(i), t.motion.enter);
            self.busy |= k < 1.0;
            let c = c.moved(layout.view.x, layout.view.y - scroll);
            let alpha = std::mem::replace(&mut r.alpha, (k * pop).clamp(0.0, 1.0));
            let spatial = t.motion.spatial as u8 as f32;
            let form = r.form(c.center(), 1.0 - 0.08 * spatial * (1.0 - k * pop), 46.0 * from * spatial * (1.0 - k), if from == 0.0 { 14.0 * spatial * (1.0 - k) } else { 0.0 });
            if grid {
                self.tile(r, t, e, i, c, key);
            } else {
                self.row(r, t, e, i, c, key);
            }
            r.unform(form);
            r.alpha = alpha;
        }
        self.cur_places(places);
        self.edit_name(r, t, layout, scroll);

        if let Some(b) = &self.band {
            if let Some(p) = self.pointer {
                let v = layout.view;
                let s = Rect::span((b.from.0 + v.x, b.from.1 + v.y - scroll), p);
                r.rect(s, t.r(4.0), t.accent, 0.16);
                r.outline(s, t.r(4.0), 1.0, t.accent2, 0.8);
            }
        }
        // scroll bar
        let all = layout.height(n);
        if all > view.h + 1.0 {
            let track = Rect::new(area.right() - 13.0, view.y, 13.0, view.h);
            let hot = self.spot(track, 0.0, "scroll", Act::Scroll, Cursor::Default);
            let held = self.press.as_ref().is_some_and(|p| p.act == Act::Scroll);
            let len = (view.h * view.h / all).max(36.0);
            let y = view.y + (view.h - len) * (scroll / (all - view.h)).clamp(0.0, 1.0);
            let w = 4.0 + 3.0 * hot.max(held as u8 as f32);
            r.rect(Rect::new(area.right() - 4.0 - w, y + 3.0, w, len - 6.0), w / 2.0, mix(t.highest, t.accent, 0.3 + 0.6 * hot), 0.9);
        }
        r.unclip(clip);
        if !grid {
            self.header(r, t, Rect::new(area.x, area.y, area.w, HEADER));
        }
        // still reading a folder that's already shown
        if slow && !items.is_empty() {
            self.spinner(r, t, (area.right() - 34.0, area.bottom() - 28.0), 10.0, 1.0);
        }
    }

    fn cur_places(&mut self, p: std::collections::HashMap<u64, (f32, f32)>) {
        let i = self.tab;
        self.tabs[i].places = p;
    }

    fn state_of(&mut self, e: &Entry, i: usize, key: u64, c: Rect, t: &Theme) -> (f32, f32, f32, bool) {
        let view = self.cur().layout.view;
        let hot = self.spot(c.cut(Rect::new(0.0, view.y, 1e5, view.h)), t.r(12.0), ("item", key), Act::Item(i), Cursor::Default);
        let sel = self.cur().selected.contains(&e.loc);
        let sel = self.follow((key, "sel"), sel as u8 as f32, t.motion.color);
        let target = self.is_target(id(("item", key)));
        let ring = self.cur().at == Some(i) && self.focus == Focus::Files;
        self.named(&e.name);
        (hot, sel, target, ring)
    }

    /// A name, with what was searched for marked in it.
    fn name(&mut self, r: &mut Renderer, t: &Theme, text: &str, x: f32, y: f32, ty: Type, alpha: f32) {
        let q = self.cur().query.text.trim().to_owned();
        if let Some((a, b)) = search::find(text, &q) {
            let (from, to) = (r.width(&text[..a], ty), r.width(&text[..b], ty));
            r.rect(Rect::new(x + from - 1.5, y - 9.5, to - from + 3.0, 19.0), t.r(4.0), t.accent, 0.55);
        }
        r.text(text, x, y, ty, t.fg, alpha);
    }

    fn is_edited(&self, e: &Entry) -> bool {
        self.focus == Focus::Name && self.rename.as_ref().is_some_and(|r| r.entry.loc == e.loc)
    }

    fn starred(&self, e: &Entry) -> bool {
        self.stars.iter().any(|s| s.0 == e.loc)
    }

    /// The name being edited, over everything around it.
    fn edit_name(&mut self, r: &mut Renderer, t: &Theme, l: Layout, scroll: f32) {
        let Some(n) = self.rename.take() else { return };
        let at = self.cur().items.iter().position(|e| e.loc == n.entry.loc);
        if let Some(i) = at {
            let c = l.cell(i).moved(l.view.x, l.view.y - scroll);
            let need = r.width(&n.field.text, BODY) + 28.0;
            let b = if l.grid {
                let z = (c.h - 94.0) / 0.9;
                let w = need.clamp((c.w - 6.0).min(150.0), 340.0f32.min(l.view.w));
                let x = (c.center().0 - w / 2.0).clamp(l.view.x, (l.view.right() - w).max(l.view.x));
                Rect::new(x, c.y + 16.0 + z * 0.9 + 4.0, w, 32.0)
            } else {
                let x = c.x + self.name_at(c.h, n.entry.depth) - 11.0;
                Rect::new(x, c.center().1 - 16.0, need.clamp(180.0, (l.view.right() - x).max(180.0)), 32.0)
            };
            let shake = n.shake.map_or(0.0, |s| (self.now - s).as_secs_f32());
            let dx = if n.shake.is_some() && shake < 0.45 && t.motion.spatial { (shake * 42.0).sin() * 7.0 * (1.0 - shake / 0.45) } else { 0.0 };
            self.busy |= n.shake.is_some() && shake < 0.45;
            let b = b.moved(dx, 0.0);
            let ink = if n.error.is_some() { t.red } else { t.accent };
            if t.shadows {
                r.glow(b.inset(2.0), t.r(8.0), 14.0, ink, 0.45);
            }
            r.rect(b, t.r(8.0), mix(t.bg, t.high, 0.6), 1.0);
            r.outline(b, t.r(8.0), 1.6, ink, 1.0);
            self.spot(b, t.r(8.0), "edit name", Act::Name, Cursor::Text);
            self.named(tr("Name"));
            let on = self.dialog.is_none() && self.menu.is_none();
            self.input(r, t, b.x + 12.0, b.center().1, b.w - 24.0, &n.field, on, false);
            if let Some(e) = n.error {
                let w = r.width(e, SMALL) + 22.0;
                let below = if b.bottom() + 34.0 < l.view.bottom() { b.bottom() + 6.0 } else { b.y - 32.0 };
                let x = b.x.min(l.view.right() - w).max(l.view.x);
                let tip = Rect::new(x, below, w, 26.0);
                r.rect(tip, t.r(7.0), mix(t.surface, t.red, 0.22), 1.0);
                r.outline(tip, t.r(7.0), 1.0, t.red, 0.7);
                r.text(e, tip.x + 11.0, tip.center().1, SMALL, t.fg, 1.0);
                self.read_out(e);
            }
        }
        self.rename = Some(n);
    }

    /// How far into a row its name starts.
    fn name_at(&self, h: f32, depth: u8) -> f32 {
        h - 18.0 + 26.0 + self.indent(depth)
    }

    fn indent(&self, depth: u8) -> f32 {
        if self.cur().tree() { 20.0 + depth as f32 * 20.0 } else { 0.0 }
    }

    fn tile(&mut self, r: &mut Renderer, t: &Theme, e: &Entry, i: usize, c: Rect, key: u64) {
        let z = (c.h - 94.0) / 0.9;
        let w = (z + 62.0).max(126.0).min(c.w - 6.0);
        let lines = r.wrap(&e.name, STRONG, w - 14.0, 2, !e.dir);
        let b = Rect::new(c.center().0 - w / 2.0, c.y + 4.0, w, c.h - 25.5 + 17.5 * (lines.len() as f32 - 1.0));
        let (hot, sel, target, ring) = self.state_of(e, i, key, b, t);
        let faded = if self.cut.contains(&e.loc) || self.dragging.contains(&e.loc) { 0.45 } else { 1.0 };
        let alpha = r.alpha;
        r.alpha *= faded;
        if t.shadows && sel > 0.0 {
            r.glow(b.inset(6.0), t.r(12.0), 18.0, t.accent, 0.16 * sel);
        }
        r.rect(b, t.r(12.0), t.high, 0.75 * hot * (1.0 - sel));
        r.rect(b, t.r(12.0), t.container(), sel);
        if ring && !self.cur().selected.contains(&e.loc) {
            r.outline(b, t.r(12.0), 1.5, t.accent, 0.8);
        }
        r.outline(b, t.r(12.0), 2.0, t.accent2, target);

        let icon = Rect::new(b.center().0 - z / 2.0, b.y + 12.0, z, z * 0.9);
        let zoom = if t.hover_zoom && t.motion.spatial { 1.0 + 0.045 * hot + 0.05 * target } else { 1.0 };
        let form = r.form(icon.center(), zoom, 0.0, -1.5 * hot * (zoom != 1.0) as u8 as f32);
        self.picture_of(r, t, e, icon, hot.max(target), sel);
        r.unform(form);

        let mut y = icon.bottom() + 20.0;
        let mut place = Rect::new(b.center().0, y - 10.0, 0.0, 0.0);
        for l in &lines {
            let w = r.width(l, STRONG);
            if !self.is_edited(e) {
                self.name(r, t, l, b.center().0 - w / 2.0, y, STRONG, if e.hidden { 0.65 } else { 1.0 });
            }
            place = Rect::new(place.x.min(b.center().0 - w / 2.0), place.y, place.w.max(w), y + 10.0 - place.y);
            y += 17.5;
        }
        self.names.push((i, place));
        if self.starred(e) {
            self.icon(r, t, "star", (b.right() - 17.0, b.y + 17.0), 17.0, true, t.accent2, 1.0);
        }
        let sub = r.fit(&self.under(e), SMALL, b.w - 12.0, false);
        r.centered(&sub, b.center().0, y + 1.5, SMALL, mix(t.dim, t.accent2, sel), 1.0);
        r.alpha = alpha;
    }

    /// What's written under a name.
    fn under(&self, e: &Entry) -> String {
        self.where_found(e).unwrap_or_else(|| self.how_big(e))
    }

    /// Results from many folders say which one they're in.
    fn where_found(&self, e: &Entry) -> Option<String> {
        if self.cur().loc.is_list() {
            return Some(trf!("In {place}", place = e.loc.parent().map_or(String::new(), |p| p.name())));
        }
        if !self.cur().digging() {
            return Some(e.note.clone()).filter(|n| !n.is_empty());
        }
        let place = match e.loc.parent() {
            Some(d) if d != self.cur().loc => trf!("In {place}", place = d.name()),
            _ => tr("In this folder").into(),
        };
        Some(if e.note.is_empty() { place } else { format!("{place} · {}", e.note) })
    }

    fn how_big(&self, e: &Entry) -> String {
        match (e.dir, e.count) {
            (true, Some(0)) => tr("Empty").into(),
            (true, Some(n)) => util::items(n as usize),
            (true, None) if e.loc.local().is_none() && e.modified > 0 => util::when(e.modified, self.theme.h24),
            (true, None) => String::new(),
            _ => util::size(e.size),
        }
    }

    /// A folder, a page or a thumbnail, filling `b`.
    pub fn picture_of(&mut self, r: &mut Renderer, t: &Theme, e: &Entry, b: Rect, hot: f32, sel: f32) {
        if matches!(&e.loc, Loc::Smb { share, .. } if share.is_empty()) {
            let c = Rect::new(b.center().0 - b.h * 0.46, b.y + b.h * 0.04, b.h * 0.92, b.h * 0.92);
            r.gradient(c, t.r(14.0), (mix(t.high, t.accent, 0.35 + 0.2 * sel), 1.0), (mix(t.high, t.accent, 0.18), 1.0), true);
            r.outline(c, t.r(14.0), 1.0, t.accent, 0.4);
            return self.icon(r, t, "dns", c.center(), b.h * 0.46, false, t.accent2, 1.0);
        }
        if e.dir {
            let special = places::icon_for(&e.loc, &self.standard);
            return self.folder(r, t, b, hot, sel, (special != "folder").then_some(special));
        }
        if let Some(k) = self.thumbnail(e) {
            let (w, h) = self.pictures[&k].as_ref().map_or((1.0, 1.0), |p| (p.w as f32, p.h as f32));
            let s = (b.w / w).min(b.h / h).min(2.0);
            let p = Rect::new(b.center().0 - w * s / 2.0, b.bottom() - h * s - (b.h - h * s) / 2.0, w * s, h * s);
            let shown = self.anims.contains_key(&id((k, "shown")));
            if !shown {
                self.anims.insert(id((k, "shown")), (Anim::new(0.0), self.frame));
            }
            let v = self.follow((k, "shown"), 1.0, t.motion.enter).clamp(0.0, 1.0);
            let radius = t.r(8.0).min(p.w.min(p.h) / 5.0);
            if t.shadows && t.dark {
                r.glow(p.moved(0.0, 3.0), radius, 9.0, [0; 3], 0.45 * v);
            }
            if let Some(Some(pic)) = self.pictures.get(&k) {
                r.picture(k, pic, p, radius, v);
            }
            r.outline(p, radius, 1.0, mix(t.border, t.accent2, hot.max(sel)), 0.8 * v);
            if apps::kind(&e.name, false).icon == "movie" {
                let c = p.center();
                let s = b.h * 0.17;
                r.rect(Rect::new(c.0 - s, c.1 - s, s * 2.0, s * 2.0), s, [0; 3], 0.55 * v);
                r.icon("play_arrow", c.0, c.1, s * 1.4, true, 500, [255; 3], v);
            }
            if v >= 1.0 {
                return;
            }
            r.alpha *= 1.0 - v;
            self.page(r, t, e, b, hot, sel);
            r.alpha /= (1.0 - v).max(0.001);
            return;
        }
        self.page(r, t, e, b, hot, sel);
    }

    fn folder(&mut self, r: &mut Renderer, t: &Theme, b: Rect, hot: f32, sel: f32, emblem: Option<&str>) {
        let u = b.w / 24.0;
        let y = b.y - 1.2 * u;
        let back = mix(mix(t.bg, t.accent, if t.dark { 0.82 } else { 0.7 }), t.accent2, 0.25 * hot + 0.2 * sel);
        let deep = |k: f32| mix(mix(t.high, t.accent, k), t.bg, 0.06);
        r.art(Art::FolderBack, b.x, y, b.w, back, 1.0);
        let lift = hot * t.motion.spatial as u8 as f32;
        // a sheet looks out when the folder opens
        if lift > 0.0 {
            let s = Rect::new(b.x + 2.6 * u, y + (7.4 - 2.4 * lift) * u, b.w - 5.2 * u, 8.0 * u);
            r.rect(s, u, mix(if t.dark { t.fg } else { [255; 3] }, t.accent2, if t.dark { 0.35 } else { 0.1 }), 0.92 * lift.min(1.0));
        }
        let (k, lit) = (if t.dark { 0.42 } else { 0.5 }, 0.28 * sel + 0.10 * hot);
        let front = Rect::new(b.x - 0.4, y + (7.7 + 1.5 * lift) * u, b.w + 0.8, (15.1 - 1.5 * lift) * u);
        r.gradient(front, 2.2 * u, (deep(k + 0.04 + lit), 1.0), (deep(k - 0.08 + lit), 1.0), true);
        r.gradient(Rect::new(front.x + 1.6 * u, front.y, front.w - 3.2 * u, 1.0), 0.0, (t.accent2, 0.45), (t.accent2, 0.2), false);
        if let Some(i) = emblem {
            let c = front.center();
            self.icon(r, t, i, c, 8.6 * u, true, mix(t.accent2, t.fg, 0.2 * hot), 0.92);
        }
    }

    fn page(&mut self, r: &mut Renderer, t: &Theme, e: &Entry, b: Rect, hot: f32, sel: f32) {
        let s = b.h * 0.98;
        let x = b.center().0 - s / 2.0;
        let paper = mix(t.high, t.accent, 0.10 + 0.10 * hot + 0.16 * sel);
        r.art(Art::Page, x, b.y, s, paper, 1.0);
        r.art(Art::PageEdge, x, b.y, s, mix(t.border, t.accent, 0.35 + 0.4 * hot), 1.0);
        r.art(Art::PageFold, x, b.y, s, mix(t.bg, t.accent, 0.72), 1.0);
        let kind = apps::kind(&e.name, false);
        self.icon(r, t, kind.icon, (b.center().0, b.y + s * 0.58), s * 0.46, false, mix(t.accent, t.accent2, 0.35 + 0.4 * hot), 1.0);
        if e.link {
            self.icon(r, t, "link", (x + s * 0.24, b.y + s * 0.88), s * 0.2, false, t.accent2, 1.0);
        }
    }

    /// The columns that fit, with their left edges and widths.
    fn columns(&self, w: f32) -> Vec<(Sort, f32, f32)> {
        let mut c = self.config.columns.clone();
        // the name needs room: others go, the least useful first
        for k in [Sort::Owner, Sort::Permissions, Sort::Accessed, Sort::Created, Sort::Type, Sort::Modified, Sort::Size] {
            if w - c.iter().map(|c| c.width).sum::<f32>() < 250.0 {
                c.retain(|c| c.kind != k);
            }
        }
        let mut x = w - c.iter().map(|c| c.width).sum::<f32>();
        c.into_iter().map(|c| {
            x += c.width;
            (c.kind, x - c.width, c.width)
        }).collect()
    }

    fn header(&mut self, r: &mut Renderer, t: &Theme, b: Rect) {
        r.rect(Rect::new(b.x + 12.0, b.bottom() - 1.0, b.w - 24.0, 1.0), 0.0, t.border, 0.6);
        self.spot(b, 0.0, "header", Act::Header, Cursor::Default);
        let cols = self.columns(b.w - 24.0);
        let view = self.cur().view;
        let name = view.list_zoom + 26.0 + self.indent(0);
        let first = cols.first().map_or(b.w - 24.0, |c| c.1);
        for (s, x, width) in std::iter::once((Sort::Name, name, first - name)).chain(cols) {
            let on = view.sort == s;
            let label = r.fit(column_name(s), LABEL, width - 34.0, false);
            let w = r.width(&label, LABEL);
            let left = b.x + 12.0 + x;
            let hot = self.spot(Rect::new(left - 8.0, b.y + 3.0, (w + 36.0).min(width), b.h - 7.0), t.r(6.0), ("sort", s as u8), Act::SortBy(s), Cursor::Pointer);
            self.named(&label);
            let ink = mix(t.dim, if on { t.accent2 } else { t.fg }, if on { 1.0 } else { hot });
            r.text(&label, left, b.center().1, LABEL, ink, 1.0);
            if on {
                r.icon(if view.reverse { "arrow_upward" } else { "arrow_downward" }, left + w + 12.0, b.center().1, 14.0, false, 600, ink, 1.0);
            }
            if s != Sort::Name {
                let grip = Rect::new(left - 16.0, b.y, 10.0, b.h);
                let hot = self.spot(grip, 0.0, ("resize", s as u8), Act::Resize(s), Cursor::Resize);
                let held = self.press.as_ref().is_some_and(|p| p.act == Act::Resize(s));
                let v = hot.max(held as u8 as f32);
                r.rect(Rect::new(left - 11.0 - v * 0.5, b.y + 9.0, 1.0 + v, b.h - 18.0), 0.0, mix(t.border, t.accent, v), 0.9);
            }
        }
    }

    fn row(&mut self, r: &mut Renderer, t: &Theme, e: &Entry, i: usize, c: Rect, key: u64) {
        let b = Rect::new(c.x, c.y + 1.0, c.w, c.h - 2.0);
        let (hot, sel, target, ring) = self.state_of(e, i, key, b, t);
        let alpha = r.alpha;
        if self.cut.contains(&e.loc) || self.dragging.contains(&e.loc) {
            r.alpha *= 0.45;
        }
        r.rect(b, t.r(8.0), t.high, 0.75 * hot * (1.0 - sel));
        r.rect(b, t.r(8.0), t.container(), sel);
        if ring && !self.cur().selected.contains(&e.loc) {
            r.outline(b, t.r(8.0), 1.5, t.accent, 0.8);
        }
        r.outline(b, t.r(8.0), 2.0, t.accent2, target);
        let z = c.h - 18.0;
        let indent = self.indent(e.depth);
        if e.dir && self.cur().tree() {
            let turn = Rect::new(b.x + 4.0 + indent - 20.0, b.center().1 - 11.0, 22.0, 22.0);
            let open = self.cur().open.contains(&e.loc);
            let view = self.cur().layout.view;
            let hot = self.spot(turn.cut(Rect::new(0.0, view.y, 1e5, view.h)), t.r(6.0), ("twist", key), Act::Twist(i), Cursor::Pointer);
            self.named(&if open { trf!("Close {name}", name = e.name) } else { trf!("Open {name}", name = e.name) });
            r.rect(turn, t.r(6.0), t.highest, hot);
            r.icon(if open { "arrow_drop_down" } else { "arrow_right" }, turn.center().0, turn.center().1, 22.0, false, 400, mix(t.dim, t.accent2, hot.max(open as u8 as f32)), 1.0);
        }
        self.picture_of(r, t, e, Rect::new(b.x + 10.0 + indent, b.center().1 - z * 0.45, z, z * 0.9), hot.max(target), sel);
        let y = b.center().1;
        let cols = self.columns(b.w);
        let end = cols.first().map_or(b.w, |c| c.1);
        let name = self.name_at(c.h, e.depth);
        let star = self.starred(e);
        let text = r.fit(&e.name, BODY, end - name - if star { 34.0 } else { 14.0 }, !e.dir);
        let w = r.width(&text, BODY);
        if !self.is_edited(e) {
            self.name(r, t, &text, b.x + name, y, BODY, if e.hidden { 0.65 } else { 1.0 });
        }
        self.names.push((i, Rect::new(b.x + name, y - 11.0, w, 22.0)));
        if star {
            self.icon(r, t, "star", (b.x + name + w + 14.0, y), 15.0, true, t.accent2, 1.0);
        }
        let after = name + w + if star { 34.0 } else { 14.0 };
        if let Some(place) = self.where_found(e).filter(|_| !self.is_edited(e) && end - after > 60.0) {
            let place = r.fit(&place, SMALL, end - after - 14.0, false);
            r.text(&place, b.x + after, y + 1.0, SMALL, t.dim, 0.9);
        }
        let ink = mix(t.dim, t.fg, 0.5 * sel);
        let at = |s: i64| util::when(s, t.h24);
        for (kind, x, width) in cols {
            let text = match kind {
                Sort::Size => self.how_big(e),
                Sort::Type => apps::kind(&e.name, e.dir).label.to_owned(),
                Sort::Modified => at(e.modified),
                Sort::Created => at(e.created),
                Sort::Accessed => at(e.accessed),
                Sort::Permissions if e.loc.local().is_some() => util::mode(e.mode, e.dir),
                Sort::Owner if e.loc.local().is_some() => owner(e.uid).to_string(),
                _ => "—".into(),
            };
            let text = r.fit(&text, sans(13.0, 430), width - 14.0, false);
            r.text(&text, b.x + x, y, sans(13.0, 430), ink, 1.0);
        }
        r.alpha = alpha;
    }

    fn message(&mut self, r: &mut Renderer, t: &Theme, view: Rect, icon: &str, title: &str, text: &str, button: Option<(&str, Cmd)>) {
        let (cx, cy) = view.center();
        let k = stagger(self.cur().entered, self.now, 4, t.motion.enter);
        self.busy |= k < 1.0;
        let alpha = std::mem::replace(&mut r.alpha, k.clamp(0.0, 1.0));
        // it breathes a little
        let s = self.now.duration_since(self.start_of_time()).as_secs_f32();
        let breath = if t.motion.spatial { (s * 1.6).sin() * 0.5 + 0.5 } else { 0.5 };
        let c = Rect::new(cx - 46.0, cy - 118.0, 92.0, 92.0);
        r.glow(c.inset(6.0), 40.0, 30.0 + 10.0 * breath, t.accent, 0.16 + 0.10 * breath);
        r.gradient(c, t.r(28.0).min(46.0), (mix(t.high, t.accent, 0.36), 1.0), (mix(t.high, t.accent, 0.16), 1.0), true);
        self.icon(r, t, icon, c.center(), 44.0, false, t.accent2, 1.0);
        self.read_out(title);
        self.read_out(text);
        r.centered(title, cx, cy + 4.0, HEAD, t.fg, 1.0);
        for (i, l) in r.wrap(text, BODY, (view.w - 60.0).min(420.0), 3, false).iter().enumerate() {
            r.centered(l, cx, cy + 32.0 + i as f32 * 20.0, BODY, t.dim, 1.0);
        }
        if let Some((label, cmd)) = button {
            let w = r.width(label, STRONG) + 36.0;
            self.button(r, t, cx + w / 2.0, cy + 72.0, label, Act::Do(cmd), Look::Main);
        }
        r.alpha = alpha;
        self.busy |= self.focused && t.motion.spatial;
    }

    fn nothing(&mut self, r: &mut Renderer, t: &Theme, view: Rect) {
        let query = self.cur().query.text.clone();
        let l = self.cur().loc.clone();
        if self.cur().seeking() {
            if self.cur().searching {
                return self.spinner(r, t, view.center(), 22.0, 1.0);
            }
            let tip = if self.cur().digging() { tr("Nothing in this folder or the ones inside it fits.") } else { tr("Nothing here fits. “Folders inside” looks further.") };
            let title = if query.is_empty() { tr("No matches").into() } else { trf!("No matches for “{name}”", name = r.fit(&query, HEAD, 260.0, false)) };
            return self.message(r, t, view, "search_off", &title, tip, None);
        }
        if l == Loc::Recent {
            return self.message(r, t, view, "history", tr("Nothing recent"), tr("Files you open in any app show up here."), None);
        }
        if l == Loc::Starred {
            return self.message(r, t, view, "star", tr("No stars yet"), tr("Right-click a file or folder and choose “Add a star” to find it here."), None);
        }
        if l.is_network() {
            return self.message(r, t, view, "lan", tr("No servers yet"), tr("Servers that announce themselves show up here. You can also connect to one by its name or address."), Some((tr("Connect to a server"), Cmd::Connect)));
        }
        if self.in_trash() {
            return self.message(r, t, view, "delete", tr("The trash is empty"), tr("Things you delete wait here until you empty it."), None);
        }
        if !l.holds_files() {
            return self.message(r, t, view, "dns", tr("Nothing is shared"), tr("This server has no folders you can open."), None);
        }
        self.message(r, t, view, "folder_open", tr("This folder is empty"), tr("Drop files here, or paste them with Ctrl+V."), None);
    }

    fn failed(&mut self, r: &mut Renderer, t: &Theme, view: Rect, f: &Fail) {
        match f {
            Fail::Auth(h) => {
                let h = h.clone();
                self.message(r, t, view, "lock", &trf!("Sign in to {h}", h), tr("This server wants a user name and password."), Some((tr("Sign in"), Cmd::Refresh)));
            }
            Fail::NotFound => self.message(r, t, view, "folder_off", tr("It isn't there"), tr("This folder was moved, renamed or deleted."), None),
            f => {
                let mut why = f.to_string();
                if let Some(c) = why.get(..1).map(str::to_uppercase) {
                    why.replace_range(..1, &c);
                }
                self.message(r, t, view, "error", tr("Can't open this"), &(why + "."), Some((tr("Try again"), Cmd::Refresh)));
            }
        }
    }

    // ── Things that float ──

    fn floating(&mut self, r: &mut Renderer, t: &Theme, w: f32, h: f32) {
        let now = self.now;
        // what's on its way out, until it's gone
        if self.old_menu.as_ref().is_some_and(|m| !m.show.active(now)) {
            self.old_menu = None;
        }
        if self.old_dialog.as_ref().is_some_and(|d| !d.show.active(now)) {
            self.old_dialog = None;
        }
        self.busy |= self.old_menu.is_some() || self.old_dialog.is_some();
        let glance = self.preview.is_some() || self.old_preview.is_some();
        if !glance {
            r.drop_photo();
        }
        if !glance && self.menu.is_none() && self.dialog.is_none() && self.old_menu.is_none() && self.old_dialog.is_none() && self.jobs.iter().all(|j| j.show.target() == 0.0 && !j.show.active(now)) && self.toast.is_none() {
            return;
        }
        r.float();
        self.job_cards(r, t, w, h);
        self.draw_toast(r, t, w, h);
        if glance {
            self.draw_preview(r, t, w, h);
        }

        for old in [true, false] {
            let slot = if old { self.old_dialog.take() } else { self.dialog.take() };
            let Some(mut d) = slot else { continue };
            let k = d.show.get(now);
            self.busy |= d.show.active(now);
            let hits = self.hits.len();
            self.spot(Rect::new(0.0, 0.0, w, h), 0.0, "dismiss dialog", if matches!(d.kind, Kind::Conflict(_)) { Act::Nothing } else { Act::Dismiss }, Cursor::Default);
            let alpha = std::mem::replace(&mut r.alpha, k.clamp(0.0, 1.0));
            r.glass(Rect::new(0.0, 0.0, w, h), 0.0, t.bg, 0.45);
            self.draw_dialog(r, t, &mut d, w, h, k);
            r.alpha = alpha;
            if old {
                self.hits.truncate(hits);
                self.old_dialog = Some(d);
            } else {
                self.dialog = Some(d);
            }
        }
        for old in [true, false] {
            let slot = if old { self.old_menu.take() } else { self.menu.take() };
            let Some(m) = slot else { continue };
            let hits = self.hits.len();
            self.draw_menu(r, t, &m, w, h, !old);
            if old {
                self.hits.truncate(hits);
                self.old_menu = Some(m);
            } else {
                self.menu = Some(m);
            }
        }
    }

    /// A panel of glass.
    pub fn sheet(&self, r: &mut Renderer, t: &Theme, b: Rect, radius: f32) {
        if t.shadows {
            r.glow(b.inset(2.0).moved(0.0, 8.0), radius, 30.0, [0; 3], if t.dark { 0.6 } else { 0.25 });
        }
        r.glass(b, radius, t.surface, 0.80);
        r.gradient(b, radius, (t.accent2, 0.05), (t.accent, 0.0), true);
        r.outline(b, radius, 1.0, mix(t.border, t.accent2, 0.28), 1.0);
    }

    fn draw_menu(&mut self, r: &mut Renderer, t: &Theme, m: &Menu, w: f32, h: f32, live: bool) {
        self.busy |= m.show.active(self.now);
        let k = m.show.get(self.now).clamp(0.0, 1.1);
        self.spot(Rect::new(0.0, 0.0, w, h), 0.0, "dismiss menu", Act::Dismiss, Cursor::Default);
        const ROW: f32 = 34.0;
        const LINE: f32 = 11.0;
        let hint = sans(11.5, 450);
        let mut wide: f32 = 180.0;
        for i in &m.items {
            wide = wide.max(r.width(&i.label, BODY) + r.width(i.hint, hint) + if i.hint.is_empty() { 66.0 } else { 90.0 });
        }
        let wide = wide.min(w - 16.0);
        let tall = m.items.iter().map(|i| if i.cmd.is_some() { ROW } else { LINE }).sum::<f32>() + 12.0;
        // beside the pointer, on whichever side has room
        let right = m.at.0 + wide > w - 8.0;
        let below = m.at.1 + tall > h - 8.0;
        let x = if right { m.at.0 - wide } else { m.at.0 }.clamp(8.0, (w - wide - 8.0).max(8.0));
        let y = if below { m.at.1 - tall } else { m.at.1 }.clamp(8.0, (h - tall - 8.0).max(8.0));
        let b = Rect::new(x, y, wide, tall);
        // it grows out of where it was asked for
        let from = (m.at.0.clamp(b.x, b.right()), m.at.1.clamp(b.y, b.bottom()));
        let alpha = std::mem::replace(&mut r.alpha, k.min(1.0));
        let form = r.form(from, if t.motion.spatial { 0.86 + 0.14 * k } else { 1.0 }, 0.0, 0.0);
        self.sheet(r, t, b, t.r(12.0));
        self.spot(b, 0.0, "menu", Act::Nothing, Cursor::Default);
        let mut y = b.y + 6.0;
        let mut mark = None;
        let mut rows = Vec::new();
        for (n, i) in m.items.iter().enumerate() {
            let Some(cmd) = &i.cmd else {
                rows.push((y, None));
                y += LINE;
                continue;
            };
            let row = Rect::new(b.x + 6.0, y, b.w - 12.0, ROW);
            let key = ("menu item", n, i.label.clone());
            if live && (m.sel == Some(n) || (m.sel.is_none() && self.hover == id(&key))) {
                mark = Some(row);
            }
            self.spot(row, t.r(8.0), key, Act::Do(cmd.clone()), Cursor::Pointer);
            self.named(&i.label);
            rows.push((y, Some(n)));
            y += ROW;
        }
        // one highlight that glides along
        if let Some(row) = mark {
            let y = self.follow("menu mark", row.y, (t.motion.shift.0 * 0.55, t.motion.shift.1));
            r.rect(Rect::new(row.x, y, row.w, row.h), t.r(8.0), t.container(), 1.0);
        }
        for (y, n) in rows {
            let Some(n) = n else {
                r.rect(Rect::new(b.x + 14.0, y + 5.0, b.w - 28.0, 1.0), 0.0, t.border, 0.9);
                continue;
            };
            let i = &m.items[n];
            let c = y + ROW / 2.0;
            // items follow one after the other
            let late = if live { ((k * 1.5) - n as f32 * 0.03).clamp(0.0, 1.0) } else { 1.0 };
            let ink = if i.danger { t.red } else { t.fg };
            let on = i.on == Some(true);
            let dx = if t.motion.spatial { -6.0 * (1.0 - late) } else { 0.0 };
            self.icon(r, t, i.icon, (b.x + 26.0 + dx, c), 19.0, on, if i.danger { t.red } else if on { t.accent2 } else { mix(t.fg, t.accent2, 0.35) }, late);
            r.text(&i.label, b.x + 46.0 + dx, c, BODY, ink, late);
            if on {
                r.icon("check", b.right() - 24.0, c, 18.0, false, 600, t.accent2, late);
            } else if !i.hint.is_empty() {
                let hw = r.width(i.hint, hint);
                r.text(i.hint, b.right() - 18.0 - hw, c, hint, t.dim, 0.8 * late);
            }
        }
        r.unform(form);
        r.alpha = alpha;
    }

    fn job_cards(&mut self, r: &mut Renderer, t: &Theme, w: f32, h: f32) {
        let now = self.now;
        let mut y = h - STATUS - 12.0;
        let wide = 340.0f32.min(w - 24.0);
        for n in 0..self.jobs.len() {
            let j = &self.jobs[n];
            let k = j.show.get(now);
            self.busy |= j.show.active(now) || j.progress.active(now);
            if k <= 0.0 {
                continue;
            }
            let (done, vague, p) = (j.ended.is_some(), j.vague, j.progress.get(now));
            let (title, detail, icon, job) = (j.title.clone(), j.detail.clone(), j.icon, j.id);
            let tall = 66.0;
            y -= tall * k.min(1.0);
            let b = Rect::new(w - wide - 14.0 + (1.0 - k) * 40.0 * t.motion.spatial as u8 as f32, y, wide, tall);
            let alpha = std::mem::replace(&mut r.alpha, k.clamp(0.0, 1.0));
            self.sheet(r, t, b, t.r(12.0));
            self.spot(b, 0.0, ("job", job), Act::Nothing, Cursor::Default);
            let c = (b.x + 34.0, b.center().1);
            if vague && !done {
                self.spinner(r, t, c, 19.0, 1.0);
            } else {
                r.ring(c, 19.0, 3.5, 0.0, 1.0, t.highest, 1.0);
                r.ring(c, 19.0, 3.5, 0.0, p.clamp(0.0, 0.9999), t.accent, 1.0);
            }
            let ok = self.follow(("job done", job), done as u8 as f32, t.motion.spring);
            self.icon(r, t, icon, c, 18.0, false, t.accent2, 1.0 - ok.clamp(0.0, 1.0));
            if ok > 0.0 {
                let f = r.form(c, ok, 0.0, 0.0);
                r.icon("check", c.0, c.1, 21.0, false, 700, t.green, 1.0);
                r.unform(f);
            }
            let title = r.fit(&title, STRONG, b.w - 108.0, true);
            r.text(&title, b.x + 66.0, b.y + 24.0, STRONG, t.fg, 1.0);
            let detail = if done { tr("Done").into() } else if detail.is_empty() { tr("Getting ready…").into() } else { detail };
            let detail = r.fit(&detail, SMALL, b.w - 108.0, true);
            r.text(&detail, b.x + 66.0, b.y + 44.0, SMALL, t.dim, 1.0);
            if !done {
                let x = Rect::new(b.right() - 38.0, b.center().1 - 14.0, 28.0, 28.0);
                let hot = self.spot(x, t.r(8.0), ("cancel", job), Act::CancelJob(job), Cursor::Pointer);
                r.rect(x, t.r(8.0), t.highest, hot);
                r.icon("close", x.center().0, x.center().1, 18.0, false, 400, t.fg, 1.0);
            }
            r.alpha = alpha;
            y -= 8.0;
        }
    }

    fn draw_toast(&mut self, r: &mut Renderer, t: &Theme, w: f32, h: f32) {
        let Some(m) = &self.toast else { return };
        self.busy |= m.show.active(self.now);
        let label = m.button.as_ref().map(|b| if *b == Cmd::Redo { tr("Redo") } else { tr("Undo") });
        let (k, error, text) = (m.show.get(self.now), m.error, m.text.clone());
        let lines = r.wrap(&text, BODY, (w - 180.0).min(460.0), if error { 5 } else { 2 }, false);
        let tw = lines.iter().fold(0.0f32, |a, l| a.max(r.width(l, BODY)));
        let uw = label.map_or(0.0, |l| r.width(l, STRONG) + 28.0);
        let b_w = tw + 62.0 + uw;
        let b_h = 26.0 + lines.len() as f32 * 19.0;
        let b = Rect::new((w - b_w) / 2.0, h - STATUS - 16.0 - b_h + (1.0 - k) * 30.0 * t.motion.spatial as u8 as f32, b_w, b_h);
        let alpha = std::mem::replace(&mut r.alpha, k.clamp(0.0, 1.0));
        let form = r.form(b.center(), if t.motion.spatial { 0.94 + 0.06 * k } else { 1.0 }, 0.0, 0.0);
        self.sheet(r, t, b, t.r(12.0));
        self.spot(b, 0.0, "toast", Act::Nothing, Cursor::Default);
        self.icon(r, t, if error { "error" } else { "check" }, (b.x + 25.0, b.center().1), 20.0, false, if error { t.red } else { t.accent2 }, 1.0);
        for (i, l) in lines.iter().enumerate() {
            r.text(l, b.x + 44.0, b.y + 22.5 + i as f32 * 19.0, BODY, t.fg, 1.0);
        }
        if let Some(l) = label {
            let u = Rect::new(b.right() - uw - 8.0, b.center().1 - 15.0, uw, 30.0);
            let hot = self.spot(u, t.r(8.0), "toast button", Act::Toast, Cursor::Pointer);
            self.named(l);
            r.rect(u, t.r(8.0), t.container(), 0.5 + 0.5 * hot);
            r.centered(l, u.center().0, u.center().1, STRONG, t.accent2, 1.0);
        }
        r.unform(form);
        r.alpha = alpha;
    }

    // ── Dialogs ──

    fn draw_dialog(&mut self, r: &mut Renderer, t: &Theme, d: &mut Dialog, w: f32, h: f32, k: f32) {
        let (icon, title) = match &d.kind {
            Kind::NewFolder(_) => ("create_new_folder", tr("New folder").to_owned()),
            Kind::Batch(..) => ("edit", tr("Rename").into()),
            Kind::SaveAs(_) => ("note_add",tr("Save as").into()),
            Kind::Overwrite(_) => ("edit",tr("Replace existing file?").into()),
            Kind::Label(_) => ("edit",tr("Rename bookmark").into()),
            Kind::Luks(_) => ("hard_drive",tr("Unlock drive").into()),
            Kind::Unlock(_) => ("unarchive", tr("Extract here").into()),
            Kind::Ownership(..) => ("info", tr("Group and permissions").into()),
            Kind::Template(..) | Kind::NewFile(_) => ("note_add", tr("New file").into()),
            Kind::Compress(..) => ("archive", tr("Compress").into()),
            Kind::Connect(_) => ("lan", tr("Connect to a server").into()),
            Kind::Delete(v) if v.len() == 1 => ("delete_forever", tr("Delete it for good?").into()),
            Kind::Delete(v) => ("delete_forever", trn!(v.len(), "Delete {n} item for good?", "Delete {n} items for good?")),
            Kind::Empty => ("delete_sweep", tr("Empty the trash?").into()),
            Kind::Properties { entries, .. } if entries.len() == 1 => ("", entries[0].name.clone()),
            Kind::Properties { entries, .. } => ("info", util::items(entries.len())),
            Kind::OpenWith { .. } => ("apps", tr("Open with").into()),
            Kind::Conflict(q) if q.merge => ("folder_off", tr("That folder is already there").into()),
            Kind::Conflict(_) => ("file_copy", tr("That name is already taken").into()),
            Kind::Shortcuts => ("keyboard", tr("Keyboard shortcuts").into()),
            Kind::Settings => ("settings", tr("Settings").into()),
            Kind::Dates => ("history", tr("Between two dates").into()),
        };
        self.read.clear(); // what's behind it doesn't matter now
        self.read_out(&title);
        let wide = match d.kind {
            Kind::Shortcuts => 720.0f32,
            Kind::Conflict(_) => 520.0,
            _ => 450.0,
        }
        .min(w - 24.0);
        let fields = d.fields.len() as f32 * 66.0;
        let body = match &d.kind {
            Kind::Batch(..) => fields + 150.0,
            Kind::Ownership(..) => fields + 34.0,
            Kind::SaveAs(_) | Kind::Luks(_) | Kind::Label(_) | Kind::Template(..) | Kind::Unlock(_) | Kind::NewFolder(_) | Kind::NewFile(_) | Kind::Dates => fields,
            Kind::Settings => 3.0 * 58.0 + 62.0,
            Kind::Compress(..) => fields + 48.0,
            Kind::Connect(_) => fields + 30.0,
            Kind::Overwrite(_) | Kind::Delete(_) | Kind::Empty => 46.0,
            Kind::Properties { lines, mode, .. } => 64.0 + 26.0 * (lines.len() + 1) as f32 + if mode.is_some() { 170.0 } else { 0.0 },
            Kind::OpenWith { .. } => fields + 296.0,
            Kind::Conflict(q) => 178.0 + if q.mixed { 0.0 } else { 34.0 },
            Kind::Shortcuts => ROWS as f32 * 28.0 + 10.0,
        };
        let error = if d.error.is_some() { 26.0 } else { 0.0 };
        let tall = (body + 132.0 + error).min(h - 24.0);
        // wrong: it shakes its head
        let shake = d.shake.map_or(0.0, |s| {
            let s = (self.now - s).as_secs_f32();
            if s < 0.45 && t.motion.spatial { (s * 42.0).sin() * 9.0 * (1.0 - s / 0.45) } else { 0.0 }
        });
        self.busy |= d.shake.is_some_and(|s| self.now - s < Duration::from_millis(450));
        let b = Rect::new((w - wide) / 2.0 + shake, (h - tall) / 2.0, wide, tall);
        let form = r.form(b.center(), if t.motion.spatial { 0.92 + 0.08 * k } else { 1.0 }, 0.0, 14.0 * (1.0 - k) * t.motion.spatial as u8 as f32);
        self.sheet(r, t, b, t.r(16.0));
        self.spot(b, 0.0, "dialog", Act::Nothing, Cursor::Default);
        let clip = r.clip(b, t.r(16.0));
        let (x, inner) = (b.x + 24.0, b.w - 48.0);
        let mut y = b.y + 24.0;

        if icon.is_empty() {
            y += 0.0;
        } else {
            let c = Rect::new(x, y, 36.0, 36.0);
            let danger = matches!(d.kind, Kind::Delete(_) | Kind::Empty);
            let tint = if danger { t.red } else { t.accent };
            r.rect(c, t.r(10.0), mix(t.high, tint, 0.28), 1.0);
            self.icon(r, t, icon, c.center(), 21.0, false, if danger { t.red } else { t.accent2 }, 1.0);
            let title = r.fit(&title, HEAD, inner - 50.0, false);
            r.text(&title, x + 50.0, c.center().1, HEAD, t.fg, 1.0);
            y += 52.0;
        }

        for i in 0..d.fields.len() {
            let on = d.focus == i;
            let lit = self.follow(("field", i), on as u8 as f32, t.motion.color);
            let f = Rect::new(x, y + 18.0, inner, 40.0);
            r.text(d.fields[i].0, x + 2.0, y + 7.0, SMALL, mix(t.dim, t.accent2, lit), 1.0);
            let hot = self.spot(f, t.r(8.0), ("field", i), Act::Field(i), Cursor::Text);
            self.named(d.fields[i].0);
            r.rect(f, t.r(8.0), mix(t.bg, t.high, 0.5), 0.8);
            r.outline(f, t.r(8.0), 1.0 + 0.6 * lit, mix(t.line(), t.accent, lit.max(hot * 0.5)), 1.0);
            let secret = d.fields[i].2;
            self.input(r, t, f.x + 13.0, f.center().1, f.w - 26.0, &d.fields[i].1, on, secret);
            y += 66.0;
        }

        let mut main = (tr("OK"), Act::Accept, Look::Main);
        let mut cancel = Some(tr("Cancel"));
        match &d.kind {
            Kind::Batch(entries, date) => {
                main.0 = tr("Rename");
                let list = Rect::new(x, y, inner, 144.0);
                d.scroll = d.scroll.min((entries.len() as f32 * 24.0 - list.h).max(0.0));
                let old = r.clip(list, 0.0);
                for (i, e) in entries.iter().enumerate().skip((d.scroll / 24.0) as usize).take(7) {
                    let cy = y + 12.0 + i as f32 * 24.0 - d.scroll;
                    let new = d.preview_name(e, i, date);
                    self.read_out(&format!("{} → {new}", e.name));
                    let half = inner / 2.0;
                    let before = r.fit(&e.name, BODY, half - 16.0, true);
                    let after = r.fit(&new, BODY, half - 16.0, true);
                    r.text(&before, x, cy, BODY, t.dim, 1.0);
                    r.centered("→", x + half, cy, BODY, t.dim, 1.0);
                    r.text(&after, x + half + 16.0, cy, BODY, t.fg, 1.0);
                }
                r.unclip(old);
            }
            Kind::Ownership(..) => {
                if let Some((label, on)) = d.check {
                    self.check(r, t, x, y + 12.0, label, on, Act::Check(0));
                }
            }
            Kind::SaveAs(_) => main.0 = tr("Save"),
            Kind::Overwrite(at) => {
                let text = r.fit(&at.text(),BODY,inner,true);
                self.read_out(&text);
                r.text(&text,x,y+12.0,BODY,t.fg,1.0);
                main = (tr("Replace"),Act::Accept,Look::Danger);
            }
            Kind::Label(_) => main.0 = tr("Rename"),
            Kind::Luks(_) => main.0 = tr("Unlock drive"),
            Kind::Unlock(_) => main.0 = tr("Extract here"),
            Kind::Template(..) | Kind::NewFolder(_) | Kind::NewFile(_) => main.0 = tr("Create"),
            Kind::Dates => main.0 = tr("Search"),
            Kind::Settings => {
                main.0 = tr("Done");
                cancel = None;
                let c = &self.config;
                let rows = [
                    (c.folder_views, tr("Each folder keeps its view"), tr("Grid or list, size and order")),
                    (c.restore_tabs, tr("Open the last tabs again"), tr("When Files starts without a folder to show")),
                    (c.type_to_search, tr("Typing searches"), tr("Instead of jumping to the name")),
                ];
                for (i, (on, title, sub)) in rows.into_iter().enumerate() {
                    let row = Rect::new(x - 10.0, y + i as f32 * 58.0, inner + 20.0, 54.0);
                    let hot = self.spot(row, t.r(10.0), ("setting", i), Act::Setting(i), Cursor::Pointer);
                    self.named(title);
                    r.rect(row, t.r(10.0), t.high, 0.7 * hot);
                    r.text(title, x, row.y + 18.0, STRONG, t.fg, 1.0);
                    let sub = r.fit(sub, SMALL, inner - 60.0, false);
                    r.text(&sub, x, row.y + 37.0, SMALL, t.dim, 1.0);
                    self.switch(r, t, Rect::new(x + inner - 42.0, row.center().1 - 11.0, 40.0, 22.0), ("setting on", i), on, hot);
                }
                let label = tr("Show every folder like this one");
                let w = r.width(label, STRONG) + 36.0;
                self.button(r, t, x + w, y + 3.0 * 58.0 + 6.0, label, Act::Do(Cmd::ViewEverywhere), Look::Plain);
            }
            Kind::Compress(_, format) => {
                main.0 = tr("Compress");
                let each = inner / FORMATS.len() as f32;
                let track = Rect::new(x, y, inner, 36.0);
                r.rect(track, t.r(8.0), mix(t.bg, t.high, 0.5), 0.8);
                r.outline(track, t.r(8.0), 1.0, t.line(), 1.0);
                let at = self.follow("format", *format as f32, t.motion.spring);
                r.rect(Rect::new(x + at * each, y, each, 36.0).inset(2.0), t.r(7.0), mix(t.container(), t.accent, 0.35), 1.0);
                for (i, f) in FORMATS.iter().enumerate() {
                    let c = Rect::new(x + i as f32 * each, y, each, 36.0);
                    self.spot(c, t.r(8.0), ("format", i), Act::Pick(i), Cursor::Pointer);
                    self.named(f);
                    r.centered(f, c.center().0, c.center().1, BODY, if i == *format { t.fg } else { t.dim }, 1.0);
                }
            }
            Kind::Connect(_) => {
                main.0 = tr("Connect");
                if let Some((label, on)) = d.check {
                    self.check(r, t, x + 2.0, y + 10.0, label, on, Act::Check(0));
                }
            }
            Kind::Delete(items) => {
                main = (tr("Delete"), Act::Accept, Look::Danger);
                let text = match &items[..] {
                    [one] => trf!("“{name}” won't go to the trash, and you can't undo this.", name = one.file_name()),
                    _ => tr("They won't go to the trash, and you can't undo this.").into(),
                };
                self.read_out(&text);
                for (i, l) in r.wrap(&text, BODY, inner, 2, true).iter().enumerate() {
                    r.text(l, x, y + 10.0 + i as f32 * 20.0, BODY, t.dim, 1.0);
                }
            }
            Kind::Empty => {
                main = (tr("Empty"), Act::Accept, Look::Danger);
                r.text(tr("Everything in it is deleted for good. You can't undo this."), x, y + 10.0, BODY, t.dim, 1.0);
            }
            Kind::Properties { entries, sum, done, lines, mode, .. } => {
                main.0 = tr("Done");
                cancel = None;
                if let [e] = &entries[..] {
                    let p = Rect::new(x, y, 58.0, 52.0);
                    self.picture_of(r, t, e, p, 0.0, 0.0);
                    let name = r.wrap(&title, sans(17.0, 650), inner - 78.0, 2, true);
                    for (i, l) in name.iter().enumerate() {
                        r.text(l, x + 76.0, p.center().1 + (i as f32 - (name.len() - 1) as f32 / 2.0) * 21.0, sans(17.0, 650), t.fg, 1.0);
                    }
                    y += 70.0;
                }
                let (bytes, files, dirs) = *sum;
                let mut size = util::size(bytes);
                let folders = if entries.len() == 1 && entries[0].dir { dirs.saturating_sub(1) } else { dirs };
                if files + folders > 1 || entries[0].dir {
                    size += &format!(" · {}, {}", util::files(files as usize), util::folders(folders as usize));
                }
                if !done {
                    size += " …";
                }
                let all = std::iter::once((tr("Size").to_owned(), size)).chain(lines.iter().cloned());
                for (label, value) in all {
                    r.text(&label, x, y + 10.0, sans(13.0, 450), t.dim, 1.0);
                    self.read_out(&format!("{label}: {value}"));
                    let v = r.fit(&value, sans(13.5, 480), inner - 92.0, true);
                    r.text(&v, x + 92.0, y + 10.0, sans(13.5, 480), t.fg, 1.0);
                    y += 26.0;
                }
                if let Some(m) = mode {
                    self.button(r, t, x + inner, y, tr("Group and permissions"), Act::Pick(0), Look::Plain);
                    y += 54.0;
                    for (c, l) in [tr("Read"), tr("Write"), tr("Run")].iter().enumerate() {
                        r.centered(if entries[0].dir && c == 2 { tr("Enter") } else { l }, x + 150.0 + c as f32 * 84.0, y + 6.0, SMALL, t.dim, 1.0);
                    }
                    for (row, who) in [tr("Owner"), tr("Group"), tr("Others")].iter().enumerate() {
                        let ry = y + 34.0 + row as f32 * 32.0;
                        r.text(who, x, ry, sans(13.5, 480), t.fg, 1.0);
                        for c in 0..3 {
                            let bit = 0o400u32 >> (row * 3 + c);
                            let on = m & bit != 0;
                            let s = Rect::new(x + 150.0 + c as f32 * 84.0 - 20.0, ry - 11.0, 40.0, 22.0);
                            let hot = self.spot(s, 11.0, ("mode", bit), Act::Mode(bit), Cursor::Pointer);
                            self.named(&format!("{who}: {}", [tr("Read"), tr("Write"), tr("Run")][c]));
                            self.switch(r, t, s, ("mode on", bit), on, hot);
                        }
                    }
                }
            }
            Kind::OpenWith { shown, .. } => {
                main.0 = tr("Open");
                let list = Rect::new(x - 8.0, y, inner + 16.0, 256.0);
                d.scroll = d.scroll.min((shown.len() as f32 * 42.0 - list.h).max(0.0));
                let at = self.follow("app scroll", d.scroll, t.motion.shift);
                let old = r.clip(list, 0.0);
                for (i, a) in shown.iter().enumerate() {
                    let row = Rect::new(list.x, list.y + i as f32 * 42.0 - at, list.w, 40.0);
                    if row.bottom() < list.y || row.y > list.bottom() {
                        continue;
                    }
                    let hot = self.spot(row.cut(list), t.r(8.0), ("app", &a.id), Act::Pick(i), Cursor::Pointer);
                    self.named(&a.name);
                    r.rect(row, t.r(8.0), t.container(), if i == 0 { 0.45 + 0.55 * hot } else { hot });
                    let pic = Rect::new(row.x + 10.0, row.y + 6.0, 28.0, 28.0);
                    match self.app_icon(a).and_then(|k| self.pictures.get(&k)?.as_ref().map(|p| (k, p))) {
                        Some((k, p)) => r.picture(k, p, pic, 4.0, 1.0),
                        None => self.icon(r, t, "apps", pic.center(), 24.0, false, t.accent2, 1.0),
                    }
                    let name = r.fit(&a.name, BODY, row.w - 64.0, false);
                    r.text(&name, row.x + 50.0, row.center().1, BODY, t.fg, 1.0);
                }
                if shown.is_empty() {
                    r.centered(tr("No app has that name"), list.center().0, list.center().1, BODY, t.dim, 1.0);
                }
                r.unclip(old);
                if let Some((label, on)) = d.check {
                    self.check(r, t, x + 2.0, y + 276.0, label, on, Act::Check(0));
                }
            }
            Kind::Conflict(q) => {
                let name = r.fit(&q.new.name, STRONG, inner, true);
                r.text(&name, x, y + 4.0, STRONG, t.accent2, 1.0);
                let half = (inner - 14.0) / 2.0;
                for (i, (label, e)) in [(tr("Already there"), &q.old), (tr("New one"), &q.new)].into_iter().enumerate() {
                    let c = Rect::new(x + i as f32 * (half + 14.0), y + 22.0, half, 84.0);
                    r.rect(c, t.r(10.0), mix(t.bg, t.high, 0.6), 0.8);
                    r.outline(c, t.r(10.0), 1.0, if i == 1 { t.accent } else { t.line() }, 0.8);
                    self.picture_of(r, t, e, Rect::new(c.x + 12.0, c.y + 20.0, 48.0, 44.0), 0.0, 0.0);
                    r.text(label, c.x + 74.0, c.y + 22.0, LABEL, t.fg, 1.0);
                    let size = if e.dir { tr("Folder").into() } else { util::size(e.size) };
                    r.text(&size, c.x + 74.0, c.y + 42.0, SMALL, t.dim, 1.0);
                    let newer = e.modified > if i == 0 { q.new.modified } else { q.old.modified };
                    let when = util::when(e.modified, t.h24) + &if newer { format!(" · {}", tr("newer")) } else { String::new() };
                    let when = r.fit(&when, SMALL, c.w - 82.0, false);
                    r.text(&when, c.x + 74.0, c.y + 60.0, SMALL, if newer { t.accent2 } else { t.dim }, 1.0);
                }
                let note = if q.merge {
                    tr("Merging keeps what's in both. You're asked about files with the same name.")
                } else if q.mixed {
                    tr("One is a folder and the other is a file, so both have to stay.")
                } else {
                    tr("Replacing deletes the one that's already there.")
                };
                self.read_out(&format!("{} {note}", q.new.name));
                let note = r.fit(note, sans(13.0, 440), inner, false);
                r.text(&note, x, y + 126.0, sans(13.0, 440), t.dim, 1.0);
                if let Some((label, on)) = d.check {
                    self.check(r, t, x + 2.0, y + 156.0, label, on, Act::Check(0));
                }
                let by = b.bottom() - 58.0;
                let mut right = b.right() - 24.0;
                if !q.mixed {
                    right -= self.button(r, t, right, by, if q.merge { tr("Merge") } else { tr("Replace") }, Act::Answer(Choice::Replace), Look::Main) + 8.0;
                }
                right -= self.button(r, t, right, by, tr("Keep both"), Act::Answer(Choice::KeepBoth), if q.mixed { Look::Main } else { Look::Plain }) + 8.0;
                right -= self.button(r, t, right, by, tr("Skip"), Act::Answer(Choice::Skip), Look::Plain) + 8.0;
                self.button(r, t, right, by, tr("Stop"), Act::Answer(Choice::Cancel), Look::Plain);
                cancel = None;
            }
            Kind::Shortcuts => {
                main.0 = tr("Done");
                cancel = None;
                let half = inner / 2.0;
                for (i, (keys, what)) in SHORTCUTS.iter().enumerate() {
                    let (c, row) = (i / ROWS, i % ROWS);
                    let (cx, cy) = (x + c as f32 * (half + 8.0), y + 8.0 + row as f32 * 28.0);
                    let mut kx = cx;
                    for key in keys.split('+') {
                        let kw = r.width(key, sans(11.5, 600)) + 14.0;
                        let cap = Rect::new(kx, cy - 11.0, kw.max(24.0), 22.0);
                        r.rect(cap, t.r(5.0), t.highest, 1.0);
                        r.outline(cap, t.r(5.0), 1.0, t.border, 1.0);
                        r.centered(key, cap.center().0, cap.center().1, sans(11.5, 600), t.accent2, 1.0);
                        kx += cap.w + 4.0;
                    }
                    let what = r.fit(tr(what), sans(13.0, 450), half - 150.0, false);
                    r.text(&what, cx + 142.0, cy, sans(13.0, 450), t.fg, 1.0);
                }
            }
        }
        if let Some(e) = &d.error {
            let e = r.fit(e, sans(13.0, 480), inner - 24.0, false);
            r.icon("error", x + 9.0, b.bottom() - 80.0, 17.0, false, 500, t.red, 1.0);
            r.text(&e, x + 24.0, b.bottom() - 80.0, sans(13.0, 480), t.red, 1.0);
        }
        if !matches!(d.kind, Kind::Conflict(_)) {
            let by = b.bottom() - 58.0;
            let mw = self.button(r, t, b.right() - 24.0, by, main.0, main.1, main.2);
            if let Some(c) = cancel {
                self.button(r, t, b.right() - 24.0 - mw - 8.0, by, c, Act::Dismiss, Look::Plain);
            }
        }
        r.unclip(clip);
        r.unform(form);
    }

    /// The picture that follows the pointer while dragging. Physical size and pixels.
    pub fn ghost(&mut self, r: &mut Renderer) -> Option<(i32, i32, Vec<u8>)> {
        let (t, scale) = (self.theme.clone(), r.scale);
        r.scale = scale.ceil();
        let n = self.dragging.len();
        let e = self.chosen().into_iter().next()?;
        let name = r.fit(&e.name, STRONG, 160.0, !e.dir);
        let w = r.width(&name, STRONG) + 62.0 + if n > 1 { 34.0 } else { 0.0 };
        let b = Rect::new(8.0, 8.0, w, 46.0);
        r.glow(b.inset(2.0), t.r(12.0), 8.0, t.accent, 0.5);
        r.rect(b, t.r(12.0), mix(t.surface, t.accent, 0.18), 0.97);
        r.outline(b, t.r(12.0), 1.5, t.accent2, 0.9);
        self.picture_of(r, &t, &e, Rect::new(b.x + 10.0, b.y + 9.0, 32.0, 29.0), 0.0, 0.5);
        r.text(&name, b.x + 52.0, b.center().1, STRONG, t.fg, 1.0);
        if n > 1 {
            let c = Rect::new(b.right() - 36.0, b.center().1 - 12.0, 26.0, 24.0);
            r.rect(c, 12.0, t.accent, 1.0);
            r.centered(&n.to_string(), c.center().0, c.center().1, LABEL, t.on_accent, 1.0);
        }
        let px = |v: f32| (v * r.scale).ceil() as i32;
        let (w, h) = (px(w + 16.0), px(62.0));
        // a buffer's size has to be a multiple of its scale
        let k = r.scale as i32;
        let (w, h) = ((w + k - 1) / k * k, (h + k - 1) / k * k);
        let shot = r.snapshot(w, h);
        r.scale = scale;
        shot.ok().map(|p| (w, h, p))
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Main,
    Danger,
    Plain,
}

const ROWS: usize = SHORTCUTS.len().div_ceil(2);
const SHORTCUTS: [(&str, &str); 30] = [
    ("Ctrl+L", mark("Type a path (Tab completes)")),
    ("Ctrl+F", mark("Search")),
    ("Alt+Left", mark("Back, also Backspace")),
    ("Alt+Right", mark("Forward")),
    ("Alt+Up", mark("Up one folder")),
    ("Ctrl+T", mark("New tab")),
    ("Ctrl+W", mark("Close the tab")),
    ("Ctrl+Tab", mark("Next tab")),
    ("Ctrl+N", mark("New window")),
    ("Space", mark("Preview")),
    ("Right", mark("Open a folder in the list")),
    ("Ctrl+1", mark("Grid")),
    ("Ctrl+2", mark("List")),
    ("Ctrl+Wheel", mark("Zoom, also Ctrl +, − and 0")),
    ("Ctrl+H", mark("Hidden files")),
    ("Ctrl+C", mark("Copy")),
    ("Ctrl+X", mark("Cut")),
    ("Ctrl+V", mark("Paste")),
    ("Ctrl+Z", mark("Undo")),
    ("Ctrl+Shift+Z", mark("Redo")),
    ("Ctrl+A", mark("Select all")),
    ("F2", mark("Rename, or click the name")),
    ("Del", mark("Move to the trash")),
    ("Shift+Del", mark("Delete for good")),
    ("Ctrl+Shift+N", mark("New folder")),
    ("Alt+Enter", mark("Properties")),
    ("Ctrl+D", mark("Bookmark")),
    ("F4", mark("Terminal here")),
    ("F9", mark("Sidebar")),
    ("Ctrl+,", mark("Settings")),
];
