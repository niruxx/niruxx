//! Per-PTY extensions. Always lock Term before Extensions when both are needed.
use alacritty_terminal::{
    event::{Event, EventListener},
    grid::Dimensions,
    index::{Column, Line, Point},
    term::{cell::Flags, Term, TermMode},
    vte::ansi::Processor,
};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};
/// Lines kept past the scrollback's limit before they're trimmed in one go. While there's
/// room, the history's growth tells exactly how far marks and pictures have moved.
const SLACK: usize = 4096;
const PIECE: usize = 2048;
pub type Shared = Arc<Mutex<Extensions>>;
#[derive(Default)]
pub struct Extensions {
    pending: Vec<u8>,
    discard: bool,
    pub progress: Option<(u8, u8)>,
    pub cwd: Option<PathBuf>,
    pub remote: Option<(String, String)>,
    pub marks: VecDeque<(Point, char, bool)>,
    pub messages: VecDeque<String>,
    notification: String,
    pub replies: Vec<u8>,
    pub report: bool,
    pub light: bool,
    pub graphics: crate::graphics::Graphics,
    /// Lines of scrollback to keep
    pub scrollback: usize,
    /// Size of a cell in pixels
    pub cell: (f32, f32),
    started: Option<Instant>,
    /// Where things were on the main screen when a full-screen program took over
    before_alt: Option<Vec<Anchor>>,
    resized: bool,
    pub finished: bool,
}
pub fn decode(value: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut it = value.bytes();
    while let Some(b) = it.next() {
        out.push(if b == b'%' { ((it.next()? as char).to_digit(16)? * 16 + (it.next()? as char).to_digit(16)?) as u8 } else { b });
    }
    String::from_utf8(out).ok().filter(|s| !s.chars().any(char::is_control))
}
pub fn file_uri(s: &str) -> Option<(&str, String)> {
    let tail = s.strip_prefix("file://")?;
    let i = tail.find('/')?;
    Some((&tail[..i], decode(&tail[i..])?))
}
pub fn local(host: &str) -> bool {
    host.is_empty() || host == "localhost" || std::fs::read_to_string("/proc/sys/kernel/hostname").is_ok_and(|name| name.trim() == host)
}
/// A place in the text that survives wrapping it anew: how many whole lines above the one
/// with the cursor (below if negative), and how many cells into its line.
type Anchor = (i32, usize);

fn ends<T>(t: &Term<T>, line: i32) -> bool {
    !t.grid()[Line(line)][t.last_column()].flags.contains(Flags::WRAPLINE)
}
/// The first row of each whole line, and which of them has the cursor.
fn whole_lines<T>(t: &Term<T>) -> (Vec<i32>, i32) {
    let top = t.topmost_line().0;
    let starts: Vec<i32> = (top..=t.bottommost_line().0).filter(|&l| l == top || ends(t, l - 1)).collect();
    let cursor = starts.partition_point(|&s| s <= t.grid().cursor.point.line.0) as i32 - 1;
    (starts, cursor)
}

impl Extensions {
    fn anchors<T>(&mut self, t: &Term<T>) -> Vec<Anchor> {
        let mut places: Vec<_> = self.marks.iter_mut().map(|m| &mut m.0).chain(self.graphics.points()).collect();
        if places.is_empty() {
            return Vec::new();
        }
        let (starts, cursor) = whole_lines(t);
        let find = |p: &mut &mut Point| {
            let i = starts.partition_point(|&s| s <= p.line.0).max(1) - 1;
            (cursor - i as i32, (p.line.0 - starts[i]).max(0) as usize * t.columns() + p.column.0)
        };
        places.iter_mut().map(find).collect()
    }
    fn put_back<T>(&mut self, t: &Term<T>, anchors: Vec<Anchor>) {
        if anchors.is_empty() {
            return;
        }
        let (starts, cursor) = whole_lines(t);
        let gone = t.topmost_line().0 - 1;
        for (p, (up, cells)) in self.marks.iter_mut().map(|m| &mut m.0).chain(self.graphics.points()).zip(anchors) {
            p.line = Line(usize::try_from(cursor - up).ok().and_then(|i| starts.get(i)).map_or(gone, |s| s + (cells / t.columns()) as i32));
            p.column = Column(cells % t.columns());
        }
        self.scrolled(0, t.topmost_line().0);
    }
    /// Resize the terminal, keeping marks and pictures with their text.
    pub fn resize<T: EventListener>(&mut self, t: &mut Term<T>, size: impl Dimensions) {
        if t.mode().contains(TermMode::ALT_SCREEN) {
            self.resized = true; // the main screen is out of reach until the program leaves
            t.resize(size);
        } else {
            let anchors = self.anchors(t);
            t.resize(size);
            self.put_back(t, anchors);
        }
    }
    pub fn scheme(&mut self, light: bool) {
        self.light = light;
        if self.report {
            self.reply_scheme();
        }
    }
    fn reply_scheme(&mut self) {
        if self.replies.len() < 4096 {
            self.replies.extend_from_slice(if self.light { b"\x1b[?997;2n" } else { b"\x1b[?997;1n" });
        }
    }
    fn notify(&mut self, text: &str) {
        let s: String = text.chars().filter(|c| !c.is_control()).take(512).collect();
        if !s.is_empty() && self.messages.len() < 4 {
            self.messages.push_back(s);
        }
    }
    fn osc(&mut self, s: &str, at: Point) {
        let Some((kind, body)) = s.split_once(';') else { return };
        match kind {
            "9" if body.starts_with("4;") => {
                let mut fields = body[2..].split(';');
                let state = fields.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let value = fields.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0).min(100) as u8;
                self.progress = (1..=4).contains(&state).then_some((state, value));
            }
            "9" => self.notify(body),
            "777" => {
                if let Some(s) = body.strip_prefix("notify;") {
                    self.notify(&s.replacen(';', " — ", 1));
                }
            }
            "99" => {
                if let Some((meta, text)) = body.split_once(';') {
                    let flag = |v| meta.split(':').any(|s| s == v);
                    if meta.split(':').any(|s| s.starts_with("p=")) && !flag("p=title") && !flag("p=body") {
                        return;
                    }
                    let decoded;
                    let text = if flag("e=1") {
                        use base64::Engine;
                        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(text) else { return };
                        decoded = String::from_utf8_lossy(&bytes).into_owned();
                        &decoded
                    } else {
                        text
                    };
                    if flag("p=body") && !self.notification.is_empty() && self.notification.len() < 512 {
                        self.notification.push_str(" — ");
                    }
                    self.notification.extend(text.chars().take(512usize.saturating_sub(self.notification.len())));
                    if !flag("d=0") {
                        let msg = std::mem::take(&mut self.notification);
                        self.notify(&msg);
                    }
                }
            }
            "7" => {
                if let Some((host, path)) = file_uri(body) {
                    if local(host) {
                        self.remote = None;
                        self.cwd = Some(path.into());
                    } else if host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)) && !host.starts_with('-') {
                        self.remote = Some((host.to_string(), path));
                        self.cwd = None;
                    }
                }
            }
            "133" => {
                let mut fields = body.split(';');
                let Some(kind @ ('A'..='D')) = fields.next().and_then(|s| s.chars().next()) else { return };
                if kind == 'C' {
                    self.started = Some(Instant::now());
                }
                let mut failed = false;
                if kind == 'D' {
                    // Enter on an empty line runs nothing, but shells repeat the last result
                    let Some(time) = self.started.take() else { return };
                    self.finished |= time.elapsed().as_secs() >= 10;
                    failed = fields.next().is_some_and(|s| s != "0" && !s.is_empty());
                    // shown beside the prompt the command was typed at
                    if let Some(prompt) = self.marks.iter_mut().rev().find(|m| m.1 == 'A').filter(|_| failed) {
                        prompt.2 = true;
                        failed = false;
                    }
                }
                if self.marks.len() >= 4096 {
                    self.marks.pop_front();
                }
                self.marks.push_back((at, kind, failed));
            }
            _ => {}
        }
    }
    /// Answers go out through `events`, in line with the terminal core's own.
    pub fn advance<T: EventListener>(&mut self, p: &mut Processor, t: &mut Term<T>, bytes: &[u8], events: &impl EventListener) {
        let mut i = 0;
        while i < bytes.len() {
            if self.pending.is_empty() && bytes[i] != 27 {
                let end = bytes[i..].iter().position(|&b| b == 27).map_or(bytes.len(), |n| i + n);
                self.feed(p, t, &bytes[i..end]);
                i = end;
                continue;
            }
            let b = bytes[i];
            i += 1;
            let st = b == b'\\' && self.pending.last() == Some(&27);
            if self.pending.len() < 16 * 1024 * 1024 {
                self.pending.push(b);
            } else {
                self.discard = true;
                *self.pending.last_mut().unwrap() = b;
            }
            if self.pending.len() < 2 {
                continue;
            }
            let kind = self.pending[1];
            let done = match kind {
                b']' | b'P' | b'_' => st || (kind == b']' && b == 7) || matches!(b, 24 | 26),
                b'[' => self.pending.len() > 2 && ((64..=126).contains(&b) || self.pending.len() > 1024),
                _ => true,
            };
            if !done {
                continue;
            }
            let seq = std::mem::take(&mut self.pending);
            if std::mem::take(&mut self.discard) {
                continue;
            }
            let at = t.grid().cursor.point;
            let end = seq.len() - if st { 2 } else { 1 };
            match seq.as_slice() {
                b"\x1b[?2031h" => self.report = true,
                b"\x1b[?2031l" => self.report = false,
                b"\x1b[?996n" => self.reply_scheme(),
                b"\x1b[?2031$p" => {
                    if self.replies.len() < 4096 {
                        self.replies.extend_from_slice(if self.report { b"\x1b[?2031;1$y" } else { b"\x1b[?2031;2$y" });
                    }
                }
                b"\x1b[2J" => self.graphics.clear(t.mode().contains(TermMode::ALT_SCREEN)),
                b"\x1bc" => {
                    self.graphics = Default::default();
                    self.marks.clear();
                }
                // what this terminal is: the core doesn't know about sixels (4)
                b"\x1b[c" | b"\x1b[0c" => {
                    self.replies.extend_from_slice(b"\x1b[?62;4;22c");
                    self.answer(events);
                    continue;
                }
                _ => {}
            }
            self.answer(events);
            if kind == b']' && end >= 2 {
                if let Ok(s) = std::str::from_utf8(&seq[2..end]) {
                    self.osc(s, at);
                }
            }
            if st && kind == b'_' && seq.starts_with(b"\x1b_G") {
                let alt = t.mode().contains(TermMode::ALT_SCREEN);
                let moved = self.graphics.kitty(&seq[3..end], at, alt, self.cell, &mut self.replies);
                self.answer(events);
                if let Some((columns, rows)) = moved {
                    self.pass(p, t, rows.saturating_sub(1), columns);
                }
                continue;
            }
            if st && kind == b'P' {
                let alt = t.mode().contains(TermMode::ALT_SCREEN);
                if let Some(placed) = self.graphics.sixel(&seq[2..end], at, alt, self.cell) {
                    if let Some((_, rows)) = placed {
                        // full-screen programs may draw down to the last line, which mustn't scroll
                        self.pass(p, t, if alt { rows.saturating_sub(1) } else { rows }, 0);
                    }
                    continue;
                }
            }
            self.feed(p, t, &seq);
        }
    }
    fn answer(&mut self, events: &impl EventListener) {
        if !self.replies.is_empty() {
            let text = String::from_utf8_lossy(&std::mem::take(&mut self.replies)).into_owned();
            events.send_event(Event::PtyWrite(text));
        }
    }
    /// Move the cursor past the picture just placed at it, scrolling to make room.
    fn pass<T: EventListener>(&mut self, p: &mut Processor, t: &mut Term<T>, rows: usize, columns: usize) {
        let rows = rows.min(1000);
        self.feed(p, t, &vec![b'\n'; rows]);
        if columns > 0 {
            self.feed(p, t, format!("\x1b[{columns}C").as_bytes());
        }
        self.graphics.settle(t.grid().cursor.point.line.0 - rows as i32);
    }
    fn feed<T: EventListener>(&mut self, p: &mut Processor, t: &mut Term<T>, bytes: &[u8]) {
        for piece in bytes.chunks(PIECE) {
            let alt = t.mode().contains(TermMode::ALT_SCREEN);
            if !alt && t.history_size() + PIECE + t.screen_lines() > self.scrollback + SLACK {
                self.trim(t);
            }
            if !alt {
                // also undoes the core's own limit after a change of settings
                let size = t.history_size().max(self.scrollback);
                t.grid_mut().update_history(size + SLACK);
            }
            if !alt && matches!(piece, b"\x1b[?1049h" | b"\x1b[?1047h" | b"\x1b[?47h") {
                self.before_alt = Some(self.anchors(t));
                self.resized = false;
            }
            let old = t.history_size() as i32;
            p.advance(t, piece);
            if alt != t.mode().contains(TermMode::ALT_SCREEN) {
                self.graphics.leave_alt();
                if let Some(anchors) = self.before_alt.take_if(|_| alt).filter(|_| self.resized) {
                    self.put_back(t, anchors);
                }
                continue;
            }
            let delta = t.history_size() as i32 - old;
            if alt || delta == 0 {
                continue;
            }
            // it shrinks only when it's cleared, which moves nothing
            self.scrolled(delta.max(0), t.topmost_line().0);
            if self.scrollback == 0 {
                self.trim(t);
            }
        }
    }
    fn trim<T>(&mut self, t: &mut Term<T>) {
        t.grid_mut().update_history(self.scrollback);
        self.scrolled(0, t.topmost_line().0);
    }
    fn scrolled(&mut self, delta: i32, top: i32) {
        self.marks.retain_mut(|(at, _, _)| {
            at.line.0 -= delta;
            at.line.0 >= top
        });
        self.graphics.scroll(delta, top);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::{
        event::VoidListener,
        term::{test::TermSize, Config, TermMode},
    };
    #[derive(Default)]
    struct Heard(std::cell::RefCell<String>);
    impl EventListener for Heard {
        fn send_event(&self, event: Event) {
            if let Event::PtyWrite(s) = event {
                self.0.borrow_mut().push_str(&s);
            }
        }
    }
    fn setup(scrollback: usize) -> (Extensions, Term<VoidListener>, Processor) {
        let ext = Extensions { scrollback, cell: (10.0, 20.0), ..Default::default() };
        let config = Config { scrolling_history: scrollback, kitty_keyboard: true, ..Default::default() };
        (ext, Term::new(config, &TermSize::new(40, 5), VoidListener), Processor::default())
    }
    #[test]
    fn marks_stay_on_their_line() {
        for scrollback in [0, 3, 50, 10_000] {
            let (mut ext, mut t, mut p) = setup(scrollback);
            let find = |t: &Term<VoidListener>| {
                (t.topmost_line().0..=t.bottommost_line().0).find(|l| t.grid()[Point::new(Line(*l), Column(0))].c == '#')
            };
            // far past the limit, then the mark, then a few lines, a full-screen program, and more
            ext.advance(&mut p, &mut t, "x\r\n".repeat(20_000).as_bytes(), &VoidListener);
            ext.advance(&mut p, &mut t, b"\x1b]133;A\x07#\r\nx\r\nx\r\n\x1b[?1049h\n\n\n\n\n\n\n\x1b[?1049l", &VoidListener);
            assert_eq!(Some(ext.marks[0].0.line.0), find(&t), "scrollback {scrollback}");
            for _ in 0..12_000 {
                ext.advance(&mut p, &mut t, b"y\r\n", &VoidListener);
                assert_eq!(ext.marks.front().map(|m| m.0.line.0), find(&t), "scrollback {scrollback}");
            }
            assert!(t.history_size() <= scrollback + SLACK);
        }
    }
    #[test]
    fn marks_follow_their_text_through_a_resize() {
        let (mut ext, mut t, mut p) = setup(1000);
        let long = "a long line that wraps in a narrow window\r\n".repeat(20);
        let text = format!("{long}\x1b]133;A\x07#prompt\r\n{long}$ ");
        ext.advance(&mut p, &mut t, text.as_bytes(), &VoidListener);
        let row = |t: &Term<VoidListener>| {
            (t.topmost_line().0..=t.bottommost_line().0).find(|l| t.grid()[Point::new(Line(*l), Column(0))].c == '#').unwrap()
        };
        for alt in [false, true] {
            for (w, h) in [(17, 5), (90, 12), (30, 3), (40, 5)] {
                if alt {
                    ext.advance(&mut p, &mut t, b"\x1b[?1049h", &VoidListener);
                }
                ext.resize(&mut t, TermSize::new(w, h));
                if alt {
                    ext.advance(&mut p, &mut t, b"\x1b[?1049l", &VoidListener);
                }
                assert_eq!(ext.marks[0].0, Point::new(Line(row(&t)), Column(0)), "{w}x{h} {alt}");
            }
        }
    }
    #[test]
    fn pictures_make_room_for_themselves() {
        let picture = format!("\x1b_Ga=T,f=24,s=30,v=70;{}\x1b\\", {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD.encode(vec![9; 30 * 70 * 3])
        });
        let (mut ext, mut t, mut p) = setup(100);
        ext.advance(&mut p, &mut t, format!("a\r\nb\r\nc\r\n{picture}").as_bytes(), &VoidListener);
        // four rows, of which two had to be scrolled in, and three columns
        assert_eq!((t.grid().cursor.point.line.0, t.grid().cursor.point.column.0), (4, 3));
        assert_eq!(ext.graphics.places(), [1]);
        ext.advance(&mut p, &mut t, b"\x1b[?1049h\x1b[H", &VoidListener);
        ext.advance(&mut p, &mut t, picture.replace("a=T", "a=T,C=1").as_bytes(), &VoidListener);
        assert_eq!(t.grid().cursor.point, Point::default());
        assert_eq!(ext.graphics.places(), [1, 0]);
        ext.advance(&mut p, &mut t, b"\x1b[?1049l\r\n", &VoidListener);
        assert_eq!(ext.graphics.places(), [0]);
        ext.advance(&mut p, &mut t, b"\x1bPq!30~-!30~-!30~-!30~\x1b\\", &VoidListener);
        assert_eq!((t.grid().cursor.point.line.0, t.grid().cursor.point.column.0), (4, 0));
        assert_eq!(ext.graphics.places(), [-2, 2]);
    }
    #[test]
    fn answers_keep_their_order() {
        let (mut ext, mut t, mut p) = setup(0);
        let heard = Heard::default();
        ext.advance(&mut p, &mut t, b"\x1b_Ga=q,i=1,f=24,s=1,v=1;/wAA\x1b\\\x1b[?996n\x1b[c", &heard);
        assert_eq!(*heard.0.borrow(), "\x1b_Gi=1;OK\x1b\\\x1b[?997;1n\x1b[?62;4;22c");
    }
    #[test]
    fn every_possible_read_boundary() {
        let bytes=b"foo\x1b]133;C\x07bar\r\n\x1b]133;D;2\x1b\\\x1b]9;4;1;57\x07\x1b[?2031h\x1b[?996n\x1b[>1u\x1b_Ga=T,i=5,f=24,s=1,v=1;/wAA\x1b\\ok";
        for split in 0..=bytes.len() {
            let mut ext = Extensions { cell: (10.0, 20.0), ..Default::default() };
            let mut t = Term::new(Config { kitty_keyboard: true, ..Default::default() }, &TermSize::new(40, 5), VoidListener);
            let mut parser = Processor::default();
            let heard = Heard::default();
            for chunk in [&bytes[..split], &bytes[split..]] {
                ext.advance(&mut parser, &mut t, chunk, &heard);
            }
            assert_eq!(ext.progress, Some((1, 57)));
            assert!(t.mode().contains(TermMode::DISAMBIGUATE_ESC_CODES));
            assert_eq!(ext.marks[0].0.column.0, 3);
            assert!(ext.marks[1].2);
            assert_eq!(t.grid().cursor.point.column.0, 3); // past the picture
            assert_eq!(*heard.0.borrow(), "\x1b[?997;1n\x1b_Gi=5;OK\x1b\\");
            ext.scheme(true);
            assert_eq!(ext.replies, b"\x1b[?997;2n");
        }
    }
    #[test]
    fn notifications_and_progress_are_distinct() {
        let mut ext = Extensions::default();
        for s in ["9;hello", "777;notify;job;done", "99;d=0;test", "99;p=body:e=1;ZG9uZQ==", "9;4;2;500"] {
            ext.osc(s, Point::default());
        }
        assert_eq!(ext.messages, ["hello", "job — done", "test — done"]);
        assert_eq!(ext.progress, Some((2, 100)));
        ext.osc("9;4;0", Point::default());
        assert_eq!(ext.progress, None);
    }
    #[test]
    fn remote_directories_do_not_override_local_paths() {
        let mut ext = Extensions::default();
        ext.osc("7;file:///tmp/a%20b", Point::default());
        assert_eq!(ext.cwd, Some("/tmp/a b".into()));
        ext.osc("7;file://remote.example/path", Point::default());
        assert!(ext.cwd.is_none());
        assert_eq!(ext.remote, Some(("remote.example".into(), "/path".into())));
        assert!(file_uri("file:///tmp/%00").is_none());
    }
}
