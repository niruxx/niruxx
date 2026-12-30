//! One shell: its PTY, its thread, its screen, and how that screen is drawn.

use crate::anim::{Anim, Curve, Motion};
use crate::layout::{Id, Rect};
use crate::pty::{EventLoop, EventLoopSender, Msg};
use crate::render::{Ink, Letters, Renderer};
use crate::text::{Fonts, Metrics};
use crate::theme::{Rgb, Theme};
use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Boundary, Column, Direction, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::search::{Match, RegexIter, RegexSearch};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{fs::File, path::PathBuf, sync::Arc, time::Instant};
use swash::text::Codepoint;

/// Enough to show "many" without stalling on a search for one letter
const MAX_MATCHES: usize = 100_000;

#[derive(Clone)]
pub struct Proxy(Id, Sender<(Id, Event)>);

impl EventListener for Proxy {
    fn send_event(&self, event: Event) {
        let _ = self.1.send((self.0, event)); // the window is gone: nothing left to tell
    }
}

struct Size(WindowSize);

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }
    fn screen_lines(&self) -> usize {
        self.0.num_lines as usize
    }
    fn columns(&self) -> usize {
        self.0.num_cols as usize
    }
}

pub struct Terminal {
    pub extra: crate::protocol::Shared,
    pub explicit: bool,
    pub running: Option<(Instant, String)>,
    fraction: f32,
    pub blink_off: bool,
    term: Arc<FairMutex<Term<Proxy>>>,
    io: EventLoopSender,
    pub size: WindowSize,
    /// Set by the program inside
    pub title: Option<String>,
    /// 1 with the keyboard focus, else 0; panes fade between the two
    pub lit: Anim,
    glide: Option<Glide>,
    /// Lines the text is still away from where scrolling has taken it
    slip: Anim,
    /// How visible the scrollbar is
    bar: Anim,
    /// Fades from 1 when the bell rings
    bell: Anim,
    search: Option<Search>,
    /// Where the cursor was last drawn, for input methods
    pub cursor_rect: Rect,
    pty: File,
    shell: u32,
}

/// The cursor on its way to (column, line)
struct Glide {
    from: (f32, f32),
    to: (f32, f32),
    t: Anim,
}

struct Search {
    whole: bool,
    filter: bool,
    lines: Vec<i32>,
    regex: RegexSearch,
    matches: Vec<Match>,
    current: usize,
}

/// How to draw a pane
pub struct Look<'a> {
    pub minimum_contrast: f32,
    pub theme: &'a Theme,
    pub now: Instant,
    pub motion: &'a Motion,
    /// Typing goes here
    pub focused: bool,
    /// The link under the pointer
    pub link: Option<&'a Match>,
    /// Unfinished text from an input method
    pub preedit: &'a str,
    pub bar_hover: bool,
}

/// What's running in the foreground
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Process {
    pub name: String,
    pub cwd: PathBuf,
    /// Something other than the shell itself
    pub busy: bool,
}

fn history(config: &crate::config::Terminal) -> Config {
    Config {
        kitty_keyboard: true,
        scrolling_history: config.scrollback,
        default_cursor_style: alacritty_terminal::vte::ansi::CursorStyle {
            shape: match config.cursor.as_str() {
                "beam" | "line" => CursorShape::Beam,
                "underline" => CursorShape::Underline,
                _ => CursorShape::Block,
            },
            blinking: config.blink,
        },
        ..Config::default()
    }
}

impl Terminal {
    pub fn spawn(
        id: Id,
        options: &tty::Options,
        scrollback: &crate::config::Terminal,
        size: WindowSize,
        events: Sender<(Id, Event)>,
    ) -> std::io::Result<Self> {
        let proxy = Proxy(id, events);
        let term = Arc::new(FairMutex::new(Term::new(history(scrollback), &Size(size), proxy.clone())));
        let pty = tty::new(options, size, id)?;
        let (master, shell) = (pty.file().try_clone()?, pty.child().id());
        let extra = crate::protocol::Shared::default();
        {
            let mut ext = extra.lock().unwrap();
            ext.scrollback = scrollback.scrollback;
            ext.cell = (size.cell_width as f32, size.cell_height as f32);
        }
        let io = EventLoop::new(term.clone(), proxy, pty, options.drain_on_exit, false, extra.clone())?;
        let sender = io.channel();
        // Never joined: closing the PTY hangs up the shell, however long it takes to leave.
        io.spawn();
        Ok(Self {
            term,
            extra,
            blink_off: false,
            explicit: false,
            running: None,
            fraction: 0.0,
            io: sender,
            size,
            title: None,
            lit: Anim::new(0.0),
            glide: None,
            slip: Anim::new(0.0),
            bar: Anim::new(0.0),
            bell: Anim::new(0.0),
            search: None,
            cursor_rect: Rect::default(),
            pty: master,
            shell,
        })
    }

    pub fn configure(&self, lines: &crate::config::Terminal) {
        let mut term = self.term.lock();
        self.extra.lock().unwrap().scrollback = lines.scrollback;
        term.set_options(history(lines));
    }

    pub fn resize(&mut self, size: WindowSize) {
        let same = |f: fn(&WindowSize) -> u16| f(&self.size) == f(&size);
        if same(|s| s.num_cols) && same(|s| s.num_lines) && same(|s| s.cell_width) && same(|s| s.cell_height) {
            return;
        }
        self.size = size;
        {
            let mut term = self.term.lock();
            let mut ext = self.extra.lock().unwrap();
            ext.cell = (size.cell_width as f32, size.cell_height as f32);
            ext.resize(&mut term, Size(size));
        }
        let _ = self.io.send(Msg::Resize(size));
    }

    pub fn write(&self, bytes: Vec<u8>) {
        let _ = self.io.send(Msg::Input(bytes.into()));
    }

    /// Typing: also jumps back down from the scrollback, and lets go of the selection.
    pub fn input(&mut self, bytes: Vec<u8>) {
        {
            let mut term = self.term.lock();
            term.scroll_display(Scroll::Bottom);
            term.selection = None;
        }
        self.fraction = 0.0;
        self.blink_off = false;
        self.slip = Anim::new(0.0);
        self.write(bytes);
    }

    // ── Selecting ──

    /// The cell at a spot measured from the first cell, and which half of it.
    pub fn cell_at(&self, x: f32, y: f32, m: Metrics) -> (Point, Side) {
        let y = y - self.fraction * m.height;
        let term = self.term.lock();
        let (columns, rows) = (term.columns() as i32, term.screen_lines() as i32);
        let column = (x / m.width).floor() as i32;
        let line = ((y / m.height).floor() as i32).clamp(0, rows - 1) - term.grid().display_offset() as i32;
        let line =
            self.filtered().and_then(|rows| rows.get((line + term.grid().display_offset() as i32) as usize)).copied().unwrap_or(line);
        let side = if column >= columns || (column >= 0 && x / m.width - column as f32 >= 0.5) { Side::Right } else { Side::Left };
        (Point::new(Line(line), Column(column.clamp(0, columns - 1) as usize)), side)
    }

    /// The same, as the screen position programs are told about.
    pub fn screen_cell(&self, x: f32, y: f32, m: Metrics) -> (usize, usize) {
        let fit = |v: f32, n: u16| (v.floor().max(0.0) as usize).min(n as usize - 1);
        (fit(x / m.width, self.size.num_cols), fit(y / m.height, self.size.num_lines))
    }

    pub fn select(&self, kind: SelectionType, (point, side): (Point, Side)) {
        self.term.lock().selection = Some(Selection::new(kind, point, side));
    }

    pub fn select_to(&self, (point, side): (Point, Side)) {
        if let Some(s) = &mut self.term.lock().selection {
            s.update(point, side);
        }
    }

    pub fn selected(&self) -> Option<String> {
        self.term.lock().selection_to_string().filter(|s| !s.is_empty())
    }

    // ── Searching ──

    /// Look for `text` everywhere, starting from the newest. Small letters match capitals too.
    pub fn find(&mut self, text: &str, options: [bool; 5], now: Instant, motion: &Motion) {
        self.search = if text.is_empty() {
            None
        } else {
            let body = if options[2] { text.to_owned() } else { literal(text) };
            let flag = if options[0] { "-i" } else { "i" };
            RegexSearch::new(&format!("(?{flag}:{body})")).ok().map(|regex| Search {
                whole: options[1],
                filter: options[4],
                lines: Vec::new(),
                regex,
                matches: Vec::new(),
                current: 0,
            })
        };
        self.find_again();
        if let Some(s) = &mut self.search {
            s.current = s.matches.len().saturating_sub(1);
        }
        self.show_match(now, motion);
    }

    /// Search again after the text has changed.
    pub fn find_again(&mut self) {
        let Some(s) = &mut self.search else { return };
        let term = self.term.lock();
        let (start, end) = (Point::new(term.topmost_line(), Column(0)), Point::new(term.bottommost_line(), term.last_column()));
        let last = s.current + 1 >= s.matches.len();
        let word = |at: Point| {
            let c = term.grid()[at].c;
            c.is_alphanumeric() || c == '_'
        };
        let whole = s.whole;
        s.matches = RegexIter::new(start, end, Direction::Right, &term, &mut s.regex)
            .filter(|m| {
                if !whole {
                    return true;
                }
                let a = *m.start();
                let b = *m.end();
                let left = a.sub(&*term, Boundary::Grid, 1);
                let right = b.add(&*term, Boundary::Grid, 1);
                (a == start || (a.column.0 == 0 && !term.grid()[left].flags.contains(Flags::WRAPLINE)) || !word(left))
                    && (b == end || (b.column == term.last_column() && !term.grid()[b].flags.contains(Flags::WRAPLINE)) || !word(right))
            })
            .take(MAX_MATCHES)
            .collect();
        s.lines.clear();
        for m in &s.matches {
            for line in m.start().line.0..=m.end().line.0 {
                if s.lines.last() != Some(&line) {
                    s.lines.push(line);
                }
            }
        }
        let end = s.matches.len().saturating_sub(1);
        s.current = if last { end } else { s.current.min(end) };
    }

    /// Go to a later (or earlier) match, around the end if need be.
    pub fn find_step(&mut self, by: isize, now: Instant, motion: &Motion) {
        if let Some(s) = self.search.as_mut().filter(|s| !s.matches.is_empty()) {
            s.current = (s.current as isize + by).rem_euclid(s.matches.len() as isize) as usize;
        }
        self.show_match(now, motion);
    }

    fn show_match(&mut self, now: Instant, motion: &Motion) {
        let Some(at) = self.search.as_ref().and_then(|s| s.matches.get(s.current)).map(|m| *m.start()) else { return };
        let by = {
            let term = self.term.lock();
            let (offset, rows) = (term.grid().display_offset() as i32, term.screen_lines() as i32);
            let row = at.line.0 + offset;
            // leave it alone if it's in view, else bring it to the middle
            if (0..rows).contains(&row) {
                0
            } else {
                rows / 2 - row
            }
        };
        self.scroll(Scroll::Delta(by), now, motion);
    }

    /// Which match this is, from 1, and how many there are.
    pub fn found(&self) -> Option<(usize, usize)> {
        self.search.as_ref().map(|s| (if s.matches.is_empty() { 0 } else { s.current + 1 }, s.matches.len()))
    }

    pub fn clear_search(&mut self) {
        self.search = None;
    }
    fn filtered(&self) -> Option<&[i32]> {
        let s = self.search.as_ref().filter(|s| s.filter)?;
        let rows = self.size.num_lines as usize;
        let line = s.matches.get(s.current).map_or(0, |m| m.start().line.0);
        let first = s.lines.partition_point(|&l| l < line).saturating_sub(rows / 2).min(s.lines.len().saturating_sub(rows));
        Some(&s.lines[first..])
    }
    pub fn toggle_vi(&mut self) {
        let mut t = self.term.lock();
        t.toggle_vi_mode();
        t.selection = None;
        self.fraction = 0.0;
    }
    pub fn vi_key(&mut self, k: smithay_client_toolkit::seat::keyboard::Keysym) -> Option<String> {
        use alacritty_terminal::vi_mode::ViMotion as V;
        use smithay_client_toolkit::seat::keyboard::Keysym as K;
        let mut t = self.term.lock();
        let motion = match k {
            K::Escape | K::q | K::y => {
                let text = (k == K::y).then(|| t.selection_to_string()).flatten();
                t.toggle_vi_mode();
                t.selection = None;
                return text;
            }
            K::v | K::V => {
                let point = t.vi_mode_cursor.point;
                t.selection = if t.selection.is_some() {
                    None
                } else {
                    let mut s = Selection::new(if k == K::V { SelectionType::Lines } else { SelectionType::Simple }, point, Side::Left);
                    s.update(point, Side::Right);
                    Some(s)
                };
                return None;
            }
            K::g | K::G => {
                let at = Point::new(if k == K::g { t.topmost_line() } else { t.bottommost_line() }, Column(0));
                t.vi_goto_point(at);
                return None;
            }
            K::h | K::Left => V::Left,
            K::l | K::Right => V::Right,
            K::j | K::Down => V::Down,
            K::k | K::Up => V::Up,
            K::b => V::SemanticLeft,
            K::w => V::SemanticRight,
            K::e => V::SemanticRightEnd,
            K::_0 => V::First,
            K::dollar => V::Last,
            K::H => V::High,
            K::M => V::Middle,
            K::L => V::Low,
            K::percent => V::Bracket,
            _ => return None,
        };
        t.vi_motion(motion);
        None
    }
    /// Write everything to a file: at home, or for a look only, where it's gone after logging out.
    pub fn export(&self, passing: bool) -> std::io::Result<PathBuf> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let folder = std::env::var_os("XDG_RUNTIME_DIR").filter(|_| passing).map_or_else(crate::config::home, PathBuf::from);
        let path = folder.join(format!(
            "vesper-{}.txt",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
        ));
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        let text = {
            let t = self.term.lock();
            t.bounds_to_string(Point::new(t.topmost_line(), Column(0)), Point::new(t.bottommost_line(), t.last_column()))
        };
        file.write_all(text.as_bytes())?;
        Ok(path)
    }
    pub fn command(&mut self, select: bool) {
        let mut t = self.term.lock();
        let ext = self.extra.lock().unwrap();
        let visible = -(t.grid().display_offset() as i32);
        let mut iter = ext
            .marks
            .iter()
            .rev()
            .filter(|(p, _, _)| p.line >= t.topmost_line() && p.line <= t.bottommost_line() && p.column <= t.last_column());
        if select {
            let Some((end, _, _)) = iter.find(|(_, k, _)| *k == 'D') else { return };
            let Some((start, _, _)) = iter.find(|(_, k, _)| *k == 'C') else { return };
            if end <= start {
                return;
            }
            let mut s = Selection::new(SelectionType::Simple, *start, Side::Left);
            s.update(*end, Side::Left);
            t.selection = Some(s);
            t.scroll_to_point(*start);
        } else if let Some((at, _, _)) = iter.find(|(at, k, _)| *k == 'A' && at.line.0 < visible) {
            t.scroll_display(Scroll::Delta(visible - at.line.0));
        }
    }

    /// Stop searching; the match you were at stays selected, ready to copy.
    pub fn find_done(&mut self) {
        if let Some(m) = self.search.take().and_then(|s| s.matches.get(s.current).cloned()) {
            let mut selection = Selection::new(SelectionType::Simple, *m.start(), Side::Left);
            selection.update(*m.end(), Side::Right);
            self.term.lock().selection = Some(selection);
        }
    }

    // ── Links ──

    pub fn hints(&self) -> Vec<(Point, String)> {
        let t = self.term.lock();
        let first = Line(-(t.grid().display_offset() as i32));
        let last = Line(first.0 + t.screen_lines() as i32 - 1);
        let mut out = Vec::new();
        let mut prev = None;
        for line in first.0..=last.0 {
            for col in 0..t.columns() {
                let at = Point::new(Line(line), Column(col));
                let link = t.grid()[at].hyperlink();
                if let Some(link) = link.as_ref().filter(|l| Some(*l) != prev.as_ref() && can_open(l.uri())) {
                    out.push((at, link.uri().to_owned()));
                }
                prev = link;
            }
        }
        let mut regex = RegexSearch::new(&format!(r"{}|[A-Za-z0-9_./~+-]+(:[0-9]+)?", URLS)).unwrap();
        let mut candidates = Vec::new();
        for m in
            RegexIter::new(Point::new(first, Column(0)), Point::new(last, t.last_column()), Direction::Right, &t, &mut regex).take(4096)
        {
            if t.grid()[*m.start()].hyperlink().is_some() {
                continue;
            }
            let text = t.bounds_to_string(*m.start(), *m.end());
            candidates.push((*m.start(), trim_link(&text).to_string()));
        }
        drop(t);
        let cwd = self.process().cwd;
        for (at, text) in candidates {
            if can_open(&text) || commit(&text) || file_target(&cwd, &text).is_some() {
                out.push((at, text));
            }
        }
        out.sort_by_key(|h| h.0);
        out.truncate(676);
        out
    }

    /// The address at a point: one the program marked as a link, or one that looks like it.
    pub fn link_at(&self, at: Point, urls: &mut RegexSearch) -> Option<(String, Match)> {
        let term = self.term.lock();
        let grid = term.grid();
        if at.line < term.topmost_line() || at.line > term.bottommost_line() {
            return None;
        }
        if let Some(link) = grid[at].hyperlink() {
            let same = |p: Point| grid[p].hyperlink().is_some_and(|l| l == link);
            let (mut a, mut b) = (at, at);
            while a > Point::new(term.topmost_line(), Column(0)) {
                let prev = a.sub(&*term, Boundary::Grid, 1);
                if !same(prev) {
                    break;
                }
                a = prev;
            }
            while b < Point::new(term.bottommost_line(), term.last_column()) {
                let next = b.add(&*term, Boundary::Grid, 1);
                if !same(next) {
                    break;
                }
                b = next;
            }
            return Some((link.uri().to_owned(), a..=b)).filter(|(uri, _)| can_open(uri));
        }
        let (start, end) = (term.line_search_left(at), term.line_search_right(at));
        let Some(found) = RegexIter::new(start, end, Direction::Right, &term, urls).find(|m| m.contains(&at)) else {
            let mut paths = RegexSearch::new(r"[A-Za-z0-9_./~+-]+:[0-9]+").ok()?;
            let m = RegexIter::new(start, end, Direction::Right, &term, &mut paths).find(|m| m.contains(&at))?;
            let text = term.bounds_to_string(*m.start(), *m.end());
            drop(term);
            file_target(&self.process().cwd, &text)?;
            return Some((text, m));
        };
        let mut uri = term.bounds_to_string(*found.start(), *found.end());
        let cut = uri.chars().count() - trim_link(&uri).chars().count();
        uri.truncate(trim_link(&uri).len());
        let end = found.end().sub(&*term, Boundary::Grid, cut);
        (at <= end).then_some((uri, *found.start()..=end))
    }

    pub fn ring(&mut self, now: Instant, motion: &Motion) {
        self.bell = Anim::new(1.0);
        self.bell.go(0.0, now, motion.fade(600.0), motion.curve(Curve::Standard));
    }

    pub fn process(&self) -> Process {
        let front = rustix::termios::tcgetpgrp(&self.pty).map_or(self.shell, |p| p.as_raw_nonzero().get() as u32);
        let read = |pid: u32| {
            let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
            // another user's process (sudo) hides its folder: show the shell's
            let cwd = [pid, self.shell].iter().find_map(|p| std::fs::read_link(format!("/proc/{p}/cwd")).ok());
            Some(Process { name: name.trim().into(), cwd: cwd.unwrap_or_default(), busy: self.explicit || pid != self.shell })
        };
        let mut info = read(front).or_else(|| read(self.shell)).unwrap_or_default();
        if let Some(dir) = self.extra.lock().unwrap().cwd.clone().filter(|p| p.is_dir()) {
            info.cwd = dir;
        }
        info
    }
    /// Reuse the destination of a live, simple SSH invocation. Never derive
    /// a destination or SSH options from untrusted terminal output.
    pub fn ssh_folder(&self) -> Option<(String, String)> {
        let pid = rustix::termios::tcgetpgrp(&self.pty).ok()?.as_raw_nonzero().get();
        let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
        if exe.file_name()? != "ssh" {
            return None;
        }
        let bytes = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        let args: Vec<_> = std::str::from_utf8(&bytes).ok()?.trim_end_matches('\0').split('\0').collect();
        let [_, host] = args.as_slice() else { return None };
        if host.starts_with('-') || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b"@._:-".contains(&b)) {
            return None;
        }
        let (_, dir) = self.extra.lock().unwrap().remote.clone()?;
        Some((host.to_string(), dir))
    }
    pub fn closing_process(&self) -> Process {
        let mut info = self.process();
        if !info.busy {
            let pid = self.shell;
            if let Ok(children) = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")) {
                if let Some(name) =
                    children.split_whitespace().find_map(|child| std::fs::read_to_string(format!("/proc/{child}/comm")).ok())
                {
                    info.name = name.trim().into();
                    info.busy = true;
                }
            }
        }
        info
    }
    pub fn blink(&mut self) -> bool {
        let active = self.term.lock().cursor_style().blinking;
        let before = self.blink_off;
        self.blink_off = active && !before;
        before != self.blink_off
    }
    pub fn pixels(&mut self, delta: f32) {
        let mut t = self.term.lock();
        let target = (t.grid().display_offset() as f32 + self.fraction - delta).clamp(0.0, t.history_size() as f32);
        let by = target.floor() as i32 - t.grid().display_offset() as i32;
        t.scroll_display(Scroll::Delta(by));
        self.fraction = target.fract();
        self.slip = Anim::new(0.0);
    }

    pub fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    pub fn scroll(&mut self, by: Scroll, now: Instant, motion: &Motion) {
        self.fraction = 0.0;
        let (before, after) = {
            let mut term = self.term.lock();
            let before = term.grid().display_offset();
            term.scroll_display(by);
            (before, term.grid().display_offset())
        };
        if before != after {
            // start from where the text was, but never glide further than one screen
            let far = self.size.num_lines as f32;
            let from = self.slip.get(now) + before as f32 - after as f32;
            self.slip = Anim::new(from.clamp(-far, far));
            self.slip.go(0.0, now, motion.travel(140.0), motion.curve(Curve::Decel));
        }
    }

    /// Lines scrolled up, and how many there are to scroll.
    pub fn scrolled(&self) -> (usize, usize) {
        let term = self.term.lock();
        (term.grid().display_offset(), term.history_size())
    }

    /// The scrollbar's handle in a pane, if there's anything to scroll.
    pub fn handle(&self, pane: Rect, scale: f32) -> Option<Rect> {
        let (offset, history) = self.scrolled();
        let rows = self.size.num_lines as f32;
        let total = history as f32 + rows;
        let edge = 4.0 * scale;
        let track = pane.h - 2.0 * edge;
        let h = (track * rows / total).max(28.0 * scale).min(track);
        let y = (track - h) * (1.0 - offset as f32 / history.max(1) as f32);
        (history > 0).then(|| Rect::new(pane.x + pane.w - 9.0 * scale, pane.y + edge + y, 5.0 * scale, h))
    }

    /// Put the handle's top at `y`.
    pub fn drag_handle(&mut self, y: f32, pane: Rect, scale: f32) {
        self.fraction = 0.0;
        let Some(handle) = self.handle(pane, scale) else { return };
        let (offset, history) = self.scrolled();
        let room = (pane.h - 8.0 * scale - handle.h).max(1.0);
        let k = 1.0 - ((y - pane.y - 4.0 * scale) / room).clamp(0.0, 1.0);
        self.term.lock().scroll_display(Scroll::Delta((k * history as f32).round() as i32 - offset as i32));
    }

    /// Draw into `pane`, with the first cell at `left`, `top`. True while something is moving.
    pub fn draw(&mut self, r: &mut Renderer, fonts: &mut Fonts, pane: Rect, (left, top): (f32, f32), scale: f32, look: &Look) -> bool {
        let Look { theme, now, motion, focused, .. } = *look;
        let handle = self.handle(pane, scale);
        let m = fonts.metrics;
        let filtered_rows = self.filtered().map(<[i32]>::to_vec);
        let filtered = filtered_rows.as_deref();
        let slip = if filtered.is_some() { 0.0 } else { self.slip.get(now) + self.fraction };
        let mut moving = self.slip.active(now);
        let mut cursor_rect = self.cursor_rect;
        let term = self.term.lock();
        let content = term.renderable_content();
        let rows = term.screen_lines();
        let lookup = |i: usize| content.colors[i].map(|c| [c.r, c.g, c.b]).unwrap_or_else(|| indexed(theme, i));
        let color = |c: Color| match c {
            Color::Spec(c) => [c.r, c.g, c.b],
            Color::Indexed(i) => lookup(i as usize),
            Color::Named(n) => lookup(n as usize),
        };
        let bg_default = lookup(NamedColor::Background as usize);

        let offset = content.display_offset as i32;
        let top = top + (slip * m.height).round();
        let cursor_shape = if filtered.is_some() || focused && self.blink_off && term.cursor_style().blinking {
            CursorShape::Hidden
        } else if focused || content.cursor.shape == CursorShape::Hidden {
            content.cursor.shape
        } else {
            CursorShape::HollowBlock
        };
        let cursor_color = lookup(NamedColor::Cursor as usize);
        let pos = |line: i32, col: usize| (left + col as f32 * m.width, top + line as f32 * m.height);

        // Backgrounds first, so no cell cuts into its neighbor's letters
        let mut run: Option<(i32, usize, usize, Rgb)> = None; // line, first column, end, color
        let mut letters = Vec::with_capacity(rows * term.columns());
        let select_bg = crate::theme::mix(theme.bg, theme.accent, 0.38);
        let match_bg = crate::theme::mix(theme.bg, theme.warning, 0.34);
        let mut matches = self
            .search
            .iter()
            .flat_map(|s| s.matches.iter().enumerate())
            .skip_while(|(_, m)| filtered.is_none() && m.end().line.0 + offset < -1)
            .peekable();
        let current = self.search.as_ref().map(|s| s.current);

        // Lines just out of view too, while text glides past the edge
        let grid = term.grid();
        let lines = (-slip.max(0.0).ceil() as i32)..(rows as i32 + (-slip).max(0.0).ceil() as i32);
        let lines = lines.filter(|l| (term.topmost_line()..=term.bottommost_line()).contains(&Line(l - offset)));
        for (line, col) in lines.flat_map(|l| (0..term.columns()).map(move |c| (l, c))) {
            let source = if let Some(lines) = filtered {
                let Some(&l) = lines.get(line as usize) else { continue };
                l
            } else {
                line - offset
            };
            if source < term.topmost_line().0 || source > term.bottommost_line().0 {
                continue;
            }
            let at = Point::new(Line(source), Column(col));
            let cell = &grid[at];
            let f = cell.flags;
            let (mut fg, mut bg) = (color(cell.fg), color(cell.bg));
            if f.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            while matches.peek().is_some_and(|(_, m)| *m.end() < at) {
                matches.next();
            }
            if content.selection.is_some_and(|s| s.contains(at)) {
                bg = select_bg;
            } else if let Some((i, _)) = matches.peek().filter(|(_, m)| m.contains(&at)) {
                (fg, bg) = if current == Some(*i) { (theme.bg, theme.warning) } else { (theme.fg, match_bg) };
            }
            match &mut run {
                Some(r) if r.0 == line && r.2 == col && r.3 == bg => r.2 = col + 1,
                _ => {
                    flush(r, run.take(), &pos, m, bg_default);
                    run = Some((line, col, col + 1, bg));
                }
            }
            let decorated = f.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT);
            // a tab leaves its own character in the grid
            let blank = matches!(cell.c, ' ' | '\t') && cell.zerowidth().is_none();
            if !f.intersects(Flags::HIDDEN | Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                && (decorated || !blank || look.link.is_some_and(|l| l.contains(&at)))
            {
                letters.push((line, col, cell, contrast(fg, bg, look.minimum_contrast)));
            }
        }
        flush(r, run, &pos, m, bg_default);

        let mut covered = None;
        let p = content.cursor.point;
        if p.line.0 + offset < rows as i32 {
            let to = (p.column.0 as f32, p.line.0 as f32);
            let g = self.glide.get_or_insert(Glide { from: to, to, t: Anim::new(1.0) });
            if g.to != to {
                let mut t = Anim::new(0.0);
                t.go(1.0, now, motion.travel(90.0), motion.curve(Curve::Decel));
                *g = Glide { from: g.at(now), to, t };
            }
            moving |= g.t.active(now);
            let arrived = g.t.get(now) > 0.6;
            let at = g.at(now);
            let (x, y) = ((left + at.0 * m.width).round(), (top + (at.1 + offset as f32) * m.height).round());
            cursor_rect = Rect::new(x, y, m.width, m.height);
            let wide = term.grid()[content.cursor.point].flags.contains(Flags::WIDE_CHAR);
            let w = if wide { 2.0 * m.width } else { m.width };
            let s = (m.stroke * 1.5).round().max(1.0);
            let c = cursor_color;
            match cursor_shape {
                CursorShape::Block => {
                    r.rect(Rect::new(x, y, w, m.height), 2.0 * m.stroke, c, 1.0);
                    covered = arrived.then_some((p.line.0 + offset, p.column.0));
                }
                CursorShape::Beam => r.rect(Rect::new(x, y, s, m.height), 0.0, c, 1.0),
                CursorShape::Underline => r.rect(Rect::new(x, y + m.height - s, w, s), 0.0, c, 1.0),
                CursorShape::HollowBlock => {
                    r.rect(Rect::new(x, y, w, s), 0.0, c, 1.0);
                    r.rect(Rect::new(x, y + m.height - s, w, s), 0.0, c, 1.0);
                    r.rect(Rect::new(x, y + s, s, m.height - 2.0 * s), 0.0, c, 1.0);
                    r.rect(Rect::new(x + w - s, y + s, s, m.height - 2.0 * s), 0.0, c, 1.0);
                }
                CursorShape::Hidden => {}
            }
        }

        let mut run_end = 0;
        for (i, &(line, col, cell, mut fg)) in letters.iter().enumerate() {
            let f = cell.flags;
            if covered == Some((line, col)) {
                fg = theme.bg;
            }
            let (x, y) = pos(line, col);
            let baseline = y + m.ascent;
            let alpha = if f.contains(Flags::DIM) { 0.66 } else { 1.0 };
            let (bold, italic) = (f.contains(Flags::BOLD), f.contains(Flags::ITALIC));
            let w = if f.contains(Flags::WIDE_CHAR) { 2.0 * m.width } else { m.width };
            if crate::symbols::contains(cell.c) {
                crate::symbols::draw(r, cell.c, Rect::new(x, y, w, m.height), m.stroke, fg, alpha);
            } else if i >= run_end && !matches!(cell.c, ' ' | '\t') {
                let mut next = col;
                let mut text = String::new();
                let mut columns = Vec::new();
                let style = Flags::BOLD | Flags::ITALIC | Flags::DIM;
                for &(l, c, ch, ink) in letters[i..].iter().take(256) {
                    if l != line
                        || c != next
                        || ch.flags & style != f & style
                        || crate::symbols::contains(ch.c)
                        || matches!(ch.c, ' ' | '\t')
                        || (c != col && (covered == Some((l, c)) || ink != fg))
                    {
                        break;
                    }
                    columns.push((text.len(), c - col));
                    text.push(ch.c);
                    text.extend(ch.zerowidth().unwrap_or_default());
                    next += if ch.flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
                }
                run_end = i + columns.len();
                let ink = Ink { bold, italic, color: fg, alpha };
                if columns.len() == 1 && !text.contains(['\u{200d}', '\u{fe0f}']) {
                    let (c, marks) = compose(cell.c, cell.zerowidth().unwrap_or_default());
                    r.letter(fonts, c, x, baseline, ink);
                    for mark in marks {
                        r.mark(fonts, mark, x + w / 2.0, baseline, ink);
                    }
                } else {
                    let glyphs = fonts.shape(text, &columns, bold, italic);
                    r.run(fonts, &glyphs, (x, baseline), ink);
                }
            }
            if f.intersects(Flags::ALL_UNDERLINES) {
                let c = cell.underline_color().map(color).unwrap_or(fg);
                let stroke = m.stroke.min((m.height / 3.0).floor().max(1.0));
                let patterned = f.intersects(Flags::UNDERCURL | Flags::DOUBLE_UNDERLINE);
                let bottom = y + m.height - if patterned { 3.0 * stroke } else { stroke };
                let top = (baseline + 2.0 * stroke).min(bottom);
                if f.intersects(Flags::UNDERCURL | Flags::DOTTED_UNDERLINE | Flags::DASHED_UNDERLINE) {
                    // Keep the phase across cell boundaries and color changes.
                    for dx in 0..w as usize {
                        let phase = (col * m.width as usize + dx) / stroke as usize;
                        let dy = if f.contains(Flags::UNDERCURL) {
                            [0.0, 1.0, 2.0, 1.0][phase % 4] * stroke
                        } else {
                            let len = if f.contains(Flags::DOTTED_UNDERLINE) { 1 } else { 3 };
                            if phase % (2 * len) >= len {
                                continue;
                            }
                            0.0
                        };
                        r.rect(Rect::new(x + dx as f32, top + dy, 1.0, stroke), 0.0, c, alpha);
                    }
                } else {
                    r.rect(Rect::new(x, top, w, stroke), 0.0, c, alpha);
                    if f.contains(Flags::DOUBLE_UNDERLINE) {
                        r.rect(Rect::new(x, top + 2.0 * stroke, w, stroke), 0.0, c, alpha);
                    }
                }
            }
            if look.link.is_some_and(|l| l.contains(&Point::new(Line(line - offset), Column(col)))) {
                r.rect(Rect::new(x, baseline + 2.0 * m.stroke, w, m.stroke), 0.0, theme.accent2, 1.0);
            }
            if f.contains(Flags::STRIKEOUT) {
                r.rect(Rect::new(x, baseline - (m.ascent * 0.3).round(), w, m.stroke), 0.0, fg, alpha);
            }
        }

        // What an input method is still composing, over the text at the cursor
        if focused && !look.preedit.is_empty() {
            let width = |c: char| unicode_width::UnicodeWidthChar::width(c).unwrap_or(0) as f32 * m.width;
            let total: f32 = look.preedit.chars().map(width).sum();
            let (mut x, y) = (cursor_rect.x.min(pane.x + pane.w - total).max(pane.x), cursor_rect.y);
            r.rect(Rect::new(x, y, total, m.height), 0.0, theme.surface_highest, 1.0);
            r.rect(Rect::new(x, y + m.height - m.stroke, total, m.stroke), 0.0, theme.accent, 1.0);
            for c in look.preedit.chars() {
                r.letter(fonts, c, x, y + m.ascent, Ink { bold: false, italic: false, color: theme.fg, alpha: 1.0 });
                x += width(c);
            }
        }
        if filtered.is_none() {
            let ext = self.extra.lock().unwrap();
            ext.graphics.draw(r, left, top, offset, m, term.mode().contains(TermMode::ALT_SCREEN));
            for (at, _, failed) in &ext.marks {
                if *failed {
                    r.rect(
                        Rect::new(left - 5.0 * scale, top + (at.line.0 + offset) as f32 * m.height, 3.0 * scale, m.height),
                        0.0,
                        theme.error,
                        1.0,
                    );
                }
            }
        }
        if let Some(s) = &self.search {
            let mut last_y = -1.0;
            for &l in &s.lines {
                let y = pane.y + ((l - term.topmost_line().0) as f32 / term.total_lines() as f32 * (pane.h - 2.0 * scale)).round();
                if y != last_y {
                    r.rect(Rect::new(pane.x + pane.w - 10.0 * scale, y, 7.0 * scale, 2.0 * scale), 0.0, theme.warning, 0.9);
                    last_y = y;
                }
            }
        }
        drop(term);
        self.cursor_rect = cursor_rect;

        let shown = offset > 0 || look.bar_hover;
        self.bar.go(shown as u8 as f32, now, motion.fade(if shown { 120.0 } else { 500.0 }), motion.curve(Curve::Decel));
        moving |= self.bar.active(now) || self.bell.active(now);
        if let Some(h) = handle {
            let color = if look.bar_hover { theme.accent } else { theme.dim };
            r.rect(h, h.w / 2.0, color, 0.7 * self.bar.get(now));
        }
        r.outline(pane, 0.0, 2.0 * scale, theme.accent, self.bell.get(now));
        moving
    }
}

/// `text` as a pattern that matches just that.
fn literal(text: &str) -> String {
    text.chars()
        .flat_map(|c| (!c.is_alphanumeric() && c.is_ascii() && !matches!(c, ' ' | '<' | '>')).then_some('\\').into_iter().chain([c]))
        .collect()
}

pub const URLS: &str = r#"(https?://|ftp://|mailto:)[^\s<>"'`{}|\\^⟨⟩]+"#;

/// Programs can put any address behind a link: only open the kinds a browser or mail app handles.
pub fn commit(s: &str) -> bool {
    (7..=40).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_hexdigit())
}
pub fn file_target(cwd: &std::path::Path, text: &str) -> Option<(PathBuf, Option<u32>)> {
    let (path, line) = text.rsplit_once(':').and_then(|(p, l)| Some((p, Some(l.parse::<u32>().ok()?)))).unwrap_or((text, None));
    let path = if let Some(name) = path.strip_prefix("~/") { crate::config::home().join(name) } else { cwd.join(path) };
    if path.is_absolute() && path.is_file() {
        Some((path, line))
    } else {
        None
    }
}
pub fn can_open(uri: &str) -> bool {
    ["https://", "http://", "ftp://", "mailto:"].iter().any(|s| uri.starts_with(s)) && !uri.chars().any(char::is_control)
}

/// Without the punctuation that follows an address in a sentence.
fn trim_link(uri: &str) -> &str {
    let mut u = uri;
    while let Some(c) = u.chars().last() {
        let unmatched = |open: char| u.matches(c).count() > u.matches(open).count();
        let extra = matches!(c, '.' | ',' | ';' | ':' | '!' | '?') || (c == ')' && unmatched('(')) || (c == ']' && unmatched('['));
        if !extra {
            break;
        }
        u = &u[..u.len() - c.len_utf8()];
    }
    u
}

impl Glide {
    fn at(&self, now: Instant) -> (f32, f32) {
        let t = self.t.get(now);
        (self.from.0 + (self.to.0 - self.from.0) * t, self.from.1 + (self.to.1 - self.from.1) * t)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.io.send(Msg::Shutdown);
    }
}

/// Put accents on their letter (e + ´ = é). Returns the marks that have no combined form,
/// without the invisible ones such as joiners and variation selectors.
fn compose(base: char, zerowidth: &[char]) -> (char, Vec<char>) {
    let (mut c, mut marks) = (base, Vec::new());
    for &z in zerowidth {
        match <char as Codepoint>::compose(c, z) {
            Some(whole) if marks.is_empty() => c = whole,
            _ if matches!(z, '\u{200b}'..='\u{200f}' | '\u{fe00}'..='\u{fe0f}' | '\u{2060}'..='\u{2064}') => {}
            _ => marks.push(z),
        }
    }
    (c, marks)
}

fn flush(r: &mut Renderer, run: Option<(i32, usize, usize, Rgb)>, pos: &impl Fn(i32, usize) -> (f32, f32), m: Metrics, default: Rgb) {
    if let Some((line, from, to, bg)) = run.filter(|r| r.3 != default) {
        let (x, y) = pos(line, from);
        r.rect(Rect::new(x, y, (to - from) as f32 * m.width, m.height), 0.0, bg, 1.0);
    }
}

/// The color of a palette slot: 16 from the theme, xterm's cube and grays, then the named ones.
pub fn indexed(t: &Theme, i: usize) -> Rgb {
    const DIM: usize = NamedColor::DimBlack as usize;
    match i {
        0..=15 => t.ansi[i],
        16..=231 => {
            let level = |v: usize| if v == 0 { 0 } else { (55 + 40 * v) as u8 };
            let n = i - 16;
            [level(n / 36), level(n / 6 % 6), level(n % 6)]
        }
        232..=255 => [(8 + 10 * (i - 232)) as u8; 3],
        257 => t.bg,
        258 => t.accent,
        DIM..=266 => crate::theme::mix(t.ansi[i - DIM], t.bg, 0.34),
        _ => t.fg,
    }
}

fn contrast(fg: Rgb, bg: Rgb, min: f32) -> Rgb {
    if min <= 1.0 {
        return fg;
    }
    fn luminance(rgb: Rgb) -> f32 {
        let [r, g, b] = rgb.map(|v| {
            let c = v as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    }
    let base = luminance(bg);
    let ratio = |c| {
        let l = luminance(c);
        l.max(base) / l.min(base)
    };
    if ratio(fg) >= min {
        return fg;
    }
    let black = [0; 3];
    let white = [255; 3];
    let target = if ratio(black) > ratio(white) { black } else { white };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..9 {
        let mid = (low + high) / 2.0;
        if ratio(crate::theme::mix(fg, target, mid)) >= min {
            high = mid;
        } else {
            low = mid;
        }
    }
    crate::theme::mix(fg, target, high)
}

#[test]
fn contrast_preserves_readable_colors() {
    assert_eq!(contrast([1; 3], [0; 3], 1.0), [1; 3]);
    assert_eq!(contrast([250; 3], [0; 3], 4.5), [250; 3]);
    assert!(contrast([0; 3], [0; 3], 4.5)[0] >= 117);
    assert!(contrast([255; 3], [255; 3], 4.5)[0] <= 118);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_end_where_they_should() {
        assert_eq!(trim_link("https://a.b/c)."), "https://a.b/c");
        assert_eq!(trim_link("https://a.b/x_(y)"), "https://a.b/x_(y)");
        assert!(can_open("mailto:a@b.c") && !can_open("file:///etc/passwd") && !can_open("-x"));
        assert!(RegexSearch::new(URLS).is_ok());
    }

    #[test]
    fn searches_for_the_text_itself() {
        assert_eq!(literal("a.b [x]é"), "a\\.b \\[x\\]é");
        for odd in ["\\", "((", "*", "a{2", "é^$", "-&~", "<b>_\"/#"] {
            assert!(RegexSearch::new(&literal(odd)).is_ok(), "{odd}");
        }
    }

    #[test]
    fn composes_accents() {
        assert_eq!(compose('e', &['\u{301}']), ('é', vec![]));
        assert_eq!(compose('x', &['\u{301}']), ('x', vec!['\u{301}']));
        assert_eq!(compose('✓', &['\u{fe0f}']), ('✓', vec![]));
    }

    #[test]
    fn xterm_colors() {
        let mut config = crate::config::Config::default();
        config.theme.follow_shell = false;
        let t = crate::theme::load(&mut Default::default(), &config, |_| ());
        assert_eq!(indexed(&t, 196), [255, 0, 0]);
        assert_eq!(indexed(&t, 255), [238; 3]);
        assert_eq!(indexed(&t, NamedColor::Cursor as usize), t.accent);
        assert_eq!(indexed(&t, NamedColor::DimForeground as usize), t.fg);
    }
}
