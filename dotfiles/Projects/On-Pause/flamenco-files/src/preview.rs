//! Space: a look at a file without opening an app. Pictures, text, PDF pages, sound,
//! video and what's in a folder.

use crate::anim::Anim;
use crate::apps;
use crate::draw::{Look, BODY, HEAD, SMALL, STRONG};
use crate::lang::tr;
use crate::loc::{self, Loc};
use crate::render::{Picture, Rect, Renderer, Type};
use crate::theme::{mix, Theme};
use crate::thumbs;
use crate::ui::{id, next, Act, Cmd, Cursor, Msg, Ui};
use crate::util;
use crate::vfs::{Entry, Vfs};
use crate::trf;
use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MONO: Type = Type { px: 13.0, weight: 430, mono: true };
const LINE: f32 = 19.0;
const HEAD_H: f32 = 56.0;
/// the longest side of a picture, in pixels
const SIDE: u32 = 2048;
/// Files on a server are fetched first, up to this many bytes.
const FETCH: u64 = 40_000_000;
/// "First pages": more is what a PDF reader is for
const PAGES: usize = 30;

/// A file to read from, deleted again if it's our copy of one on a server.
pub struct Source {
    path: PathBuf,
    copy: bool,
}

impl Drop for Source {
    fn drop(&mut self) {
        if self.copy {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[derive(Default)]
pub struct Info {
    length: f32,
    /// size and frames each second
    video: Option<(u32, u32, f32)>,
    title: String,
    by: String,
}

/// What a loader sends.
pub enum Part {
    Picture(Picture, Option<(u32, u32)>),
    Text { lines: Vec<String>, more: bool },
    Pdf { file: Arc<Source>, count: Option<usize> },
    Page(usize, Option<Picture>),
    Folder(Vec<Entry>),
    Sum((u64, u64, u64), bool),
    Media(PathBuf, Info),
    /// there's a new video frame, or None: it's over
    Frame(Option<()>),
    Nothing(&'static str),
}

enum Body {
    Loading,
    Picture { p: Picture, size: Option<(u32, u32)> },
    Text { lines: Vec<String>, more: bool, wrapped: Option<(usize, Vec<(usize, String)>)> },
    Pdf { file: Arc<Source>, count: Option<usize>, at: usize, pages: HashMap<usize, Option<Picture>> },
    Folder { items: Vec<Entry>, sum: (u64, u64, u64), done: bool },
    Media { file: PathBuf, info: Info, player: Option<Player>, at: f32, frame: Option<(u64, Picture)> },
    Nothing(&'static str),
}

pub struct Preview {
    pub entry: Entry,
    pub show: Anim,
    /// where it grew out of
    from: Rect,
    body: Body,
    turn: u64,
    stop: Arc<AtomicBool>,
    since: Instant,
    scroll: f32,
    /// wheel movement not yet enough for a page
    pull: f32,
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

// ── Loading ──

fn fetch(e: &Entry, stop: &AtomicBool) -> Result<Arc<Source>, &'static str> {
    if let Some(p) = e.loc.local() {
        return Ok(Arc::new(Source { path: p.to_owned(), copy: false }));
    }
    if e.size > FETCH {
        return Err(tr("It's too big to fetch from the server for a preview."));
    }
    use std::os::unix::fs::DirBuilderExt;
    let dir = loc::cache_home().join("flamenco-files/preview");
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
    let ext = Path::new(&e.name).extension().map(|x| format!(".{}", x.to_string_lossy())).unwrap_or_default();
    let path = dir.join(format!("{}-{}{ext}", std::process::id(), next()));
    Vfs::for_job()
        .copy_file(&e.loc, &Loc::Local(path.clone()), &mut |_| !stop.load(Relaxed))
        .map(|()| Arc::new(Source { path, copy: true }))
        .map_err(|_| tr("It couldn't be fetched from the server."))
}

/// Text, unless it's something else. The end may cut a letter in half.
fn text(p: &Path) -> Option<Part> {
    const MOST: usize = 400_000;
    let mut bytes = Vec::new();
    std::fs::File::open(p).ok()?.take(MOST as u64 + 1).read_to_end(&mut bytes).ok()?;
    let more = bytes.len() > MOST;
    if bytes.iter().take(8000).any(|b| *b == 0) {
        return None;
    }
    let s = match std::str::from_utf8(&bytes) {
        Ok(s) => s.to_owned(),
        Err(e) if more && e.valid_up_to() + 4 > bytes.len() => String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned(),
        // an old encoding is still text if there's little that isn't plain
        Err(_) if bytes.iter().filter(|b| **b < 9).count() == 0 && bytes.iter().filter(|b| **b > 127).count() * 5 < bytes.len() => {
            bytes.iter().map(|b| *b as char).collect()
        }
        Err(_) => return None,
    };
    let clean = |l: &str| l.replace('\t', "    ").chars().filter(|c| !c.is_control()).collect();
    let s = s.strip_prefix('\u{feff}').unwrap_or(&s);
    Some(Part::Text { lines: s.lines().map(clean).collect(), more })
}

fn picture(p: &Path) -> Option<Part> {
    let svg = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    let i = thumbs::load_at(p, 1400).or_else(|| thumbs::big(p, 1024)).or_else(|| thumbs::draw(p))?;
    let size = (!svg).then(|| (i.width(), i.height()));
    let i = if i.width().max(i.height()) > SIDE { i.resize(SIDE, SIDE, image::imageops::FilterType::Triangle) } else { i };
    Some(Part::Picture(thumbs::premultiplied(i), size))
}

fn page(p: &Path, n: usize) -> Option<Picture> {
    let part = std::env::temp_dir().join(format!("flamenco-files-{}-page-{}", std::process::id(), next()));
    let png = part.with_extension("png");
    let nr = (n + 1).to_string();
    let made = thumbs::run(Command::new("pdftoppm").args(["-png", "-singlefile", "-scale-to", "1600", "-f", &nr, "-l", &nr]).arg(p).arg(&part))
        || thumbs::run(Command::new("mutool").args(["draw", "-w", "1600", "-h", "1600", "-o"]).arg(&png).arg(p).arg(&nr));
    let i = if made { thumbs::load_at(&png, SIDE) } else { None };
    let _ = std::fs::remove_file(&png);
    i.map(thumbs::premultiplied)
}

fn pdf_pages(p: &Path) -> Option<usize> {
    let o = Command::new("pdfinfo").arg(p).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    String::from_utf8_lossy(&o.stdout).lines().find_map(|l| l.strip_prefix("Pages:")?.trim().parse().ok())
}

fn media(p: &Path) -> Option<Info> {
    let o = Command::new("ffprobe")
        .args(["-v", "error", "-of", "json", "-show_entries"])
        .arg("format=duration:format_tags=title,artist,album:stream=codec_type,width,height,avg_frame_rate:stream_disposition=attached_pic:stream_side_data=rotation")
        .arg(p)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    read_media(&serde_json::from_slice(&o.stdout).ok()?)
}

fn read_media(v: &serde_json::Value) -> Option<Info> {
    let f = &v["format"];
    let tag = |k: &str| {
        let t = f["tags"].as_object().and_then(|t| t.iter().find(|x| x.0.eq_ignore_ascii_case(k))).and_then(|x| x.1.as_str());
        t.unwrap_or("").to_owned()
    };
    let by: Vec<String> = [tag("artist"), tag("album")].into_iter().filter(|s| !s.is_empty()).collect();
    let mut info = Info { length: f["duration"].as_str()?.parse().ok()?, video: None, title: tag("title"), by: by.join(" · ") };
    for s in v["streams"].as_array()? {
        // a cover isn't a video
        if s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1 && info.video.is_none() {
            let (mut w, mut h) = (s["width"].as_u64()? as u32, s["height"].as_u64()? as u32);
            let turned = s["side_data_list"].as_array().and_then(|l| l.iter().find_map(|d| d["rotation"].as_i64())).unwrap_or(0);
            if turned % 180 != 0 {
                std::mem::swap(&mut w, &mut h);
            }
            let rate = s["avg_frame_rate"].as_str().and_then(|r| r.split_once('/')).and_then(|(a, b)| Some(a.parse::<f32>().ok()? / b.parse::<f32>().ok()?));
            let rate = rate.filter(|r| r.is_finite() && *r > 0.0).unwrap_or(30.0).min(30.0);
            info.video = (w > 0 && h > 0).then_some((w, h, rate));
        }
    }
    Some(info)
}

fn load(e: &Entry, stop: &AtomicBool, send: &dyn Fn(Part)) {
    // holding an arrow key goes through many files: only the last one matters
    std::thread::sleep(Duration::from_millis(40));
    if stop.load(Relaxed) {
        return;
    }
    if e.dir {
        let mut v = Vfs::for_job();
        let mut items = v.list(&e.loc).unwrap_or_default();
        items.retain(|e| !e.hidden);
        items.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| util::natural(&a.name, &b.name)));
        send(Part::Folder(items));
        if e.loc.local().is_some() {
            let mut sum = (0, 0, 0);
            if v.measure(&e.loc, &mut sum, &|| stop.load(Relaxed)).is_ok() {
                send(Part::Sum(sum, true));
            }
        }
        return;
    }
    let kind = apps::kind(&e.name, false).icon;
    let watch = matches!(kind, "movie" | "music_note");
    if watch && e.loc.local().is_none() {
        return send(Part::Nothing(tr("Sound and video on a server can't be previewed. Open it instead.")));
    }
    // a pipe would make us wait forever
    if e.loc.local().is_some() && e.mode & libc::S_IFMT != libc::S_IFREG {
        return send(Part::Nothing(tr("It isn't an ordinary file.")));
    }
    let file = match fetch(e, stop) {
        Ok(f) => f,
        Err(why) => return send(Part::Nothing(why)),
    };
    let p = &file.path;
    let whole = match kind {
        "image" => picture(p),
        "picture_as_pdf" => match page(p, 0) {
            Some(first) => {
                send(Part::Pdf { file: file.clone(), count: pdf_pages(p) });
                Some(Part::Page(0, Some(first)))
            }
            None => picture(p),
        },
        "movie" | "music_note" => match media(p) {
            Some(i) => {
                // a still, or the cover, until it plays
                let still = thumbs::draw(p).map(|i| Part::Picture(thumbs::premultiplied(i), None));
                still.into_iter().for_each(send);
                Some(Part::Media(p.clone(), i))
            }
            None => picture(p),
        },
        _ => text(p).or_else(|| picture(p)),
    };
    send(whole.unwrap_or(Part::Nothing(match kind {
        "picture_as_pdf" => tr("Install poppler to see PDF files here."),
        "movie" | "music_note" => tr("Install ffmpeg to play sound and video here."),
        _ => tr("There's no preview for this type of file."),
    })));
}

// ── Playing ──

/// Two programs from ffmpeg: one gives us frames, the other makes the sound.
struct Player {
    children: Vec<Child>,
    /// the newest frame that wasn't shown yet
    slot: Arc<Mutex<Option<Picture>>>,
    from: f32,
    start: Instant,
}

impl Drop for Player {
    fn drop(&mut self) {
        for c in &mut self.children {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn spawn(c: &mut Command) -> Option<Child> {
    use std::os::unix::process::CommandExt;
    // SAFETY: prctl is safe to call between fork and exec. Without us, it stops too.
    unsafe {
        c.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    c.stdin(Stdio::null()).stderr(Stdio::null()).spawn().ok()
}

/// At most 1280 wide, and even as video likes it.
fn frame_size(w: u32, h: u32) -> (u32, u32) {
    let s = (1280.0 / w as f32).min(800.0 / h as f32).min(1.0);
    let even = |v: u32| ((v as f32 * s / 2.0).round() as u32 * 2).max(2);
    (even(w), even(h))
}

/// Call this on the window's thread: the programs end with the thread that started them.
fn play(file: &Path, info: &Info, from: f32, send: impl Fn(Part) + Send + 'static) -> Player {
    let at = format!("{from:.2}");
    let slot: Arc<Mutex<Option<Picture>>> = Default::default();
    let mut children = Vec::new();
    // tests are silent
    let quiet = std::env::var_os("FLAMENCO_FILES_HEADLESS").is_some();
    let sound = if quiet {
        None
    } else {
        spawn(Command::new("ffplay").args(["-nodisp", "-autoexit", "-vn", "-loglevel", "quiet", "-ss", &at]).arg(file).stdout(Stdio::null()))
            .or_else(|| spawn(Command::new("mpv").args(["--no-video", "--really-quiet", &format!("--start={at}")]).arg(file).stdout(Stdio::null())))
    };
    children.extend(sound);
    if let Some((w, h, rate)) = info.video {
        let (w, h) = frame_size(w, h);
        let mut c = Command::new("ffmpeg");
        c.args(["-v", "error", "-ss", &at, "-i"]).arg(file);
        c.args(["-an", "-sn", "-vf", &format!("fps={rate},scale={w}:{h}"), "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"]).stdout(Stdio::piped());
        if let Some(mut child) = spawn(&mut c) {
            let mut out = child.stdout.take().expect("piped");
            children.push(child);
            let slot = slot.clone();
            std::thread::spawn(move || {
                let mut start = None;
                for n in 0.. {
                    let mut pixels = vec![0; (w * h * 4) as usize];
                    if out.read_exact(&mut pixels).is_err() {
                        break;
                    }
                    let start = *start.get_or_insert_with(Instant::now);
                    let due = start + Duration::from_secs_f32(n as f32 / rate);
                    std::thread::sleep(due.saturating_duration_since(Instant::now()));
                    *slot.lock().unwrap() = Some(Picture { w, h, pixels });
                    send(Part::Frame(Some(())));
                }
                send(Part::Frame(None));
            });
        }
    }
    Player { children, slot, from, start: Instant::now() }
}

fn clock(s: f32) -> String {
    let s = s.max(0.0) as u32;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// Break long lines, with the number of the line each piece is from.
fn wrap(lines: &[String], cols: usize) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (n, l) in lines.iter().enumerate() {
        let chars: Vec<char> = l.chars().collect();
        let mut at = 0;
        loop {
            let mut end = (at + cols).min(chars.len());
            // at a space, if there's one not too far back
            if end < chars.len() {
                if let Some(s) = chars[at..end].iter().rposition(|c| *c == ' ').filter(|s| *s > cols / 2) {
                    end = at + s + 1;
                }
            }
            out.push((n, chars[at..end].iter().collect()));
            at = end;
            if at >= chars.len() {
                break;
            }
        }
    }
    out
}

impl Ui {
    /// Look at the selected item, or stop.
    pub fn toggle_preview(&mut self) {
        if self.preview.is_some() {
            return self.close_preview();
        }
        if self.cur().at.is_none() || self.cur().selected.is_empty() {
            let first = self.first_chosen();
            if self.cur().items.is_empty() {
                return;
            }
            self.select_only(first);
        }
        let Some(e) = self.cur().at.and_then(|i| self.cur().items.get(i)).cloned() else { return };
        let t = self.cur();
        let l = t.layout;
        let from = t.at.map_or(l.view, |i| l.cell(i).moved(l.view.x, l.view.y - t.scroll.target()));
        self.close_menu();
        self.old_preview = None;
        let mut show = Anim::new(0.0);
        show.to(1.0, Instant::now(), self.theme.motion.enter);
        self.start_preview(e, show, from);
    }

    fn start_preview(&mut self, entry: Entry, show: Anim, from: Rect) {
        let (turn, stop, tx) = (next(), Arc::new(AtomicBool::new(false)), self.tx.clone());
        let (e, halt) = (entry.clone(), stop.clone());
        std::thread::spawn(move || {
            let send = |part| tx(Msg::Preview { turn, part });
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load(&e, &halt, &send))).is_err() {
                send(Part::Nothing(tr("This file is broken.")));
            }
        });
        self.preview = Some(Preview { entry, show, from, body: Body::Loading, turn, stop, since: Instant::now(), scroll: 0.0, pull: 0.0 });
        self.dirty = true;
    }

    /// The selection moved: look at that instead.
    fn follow_preview(&mut self) {
        let Some(e) = self.cur().at.and_then(|i| self.cur().items.get(i)).cloned() else { return };
        if let Some(p) = self.preview.take() {
            if p.entry.loc == e.loc {
                self.preview = Some(p);
                return;
            }
            let (show, l, t) = (p.show, self.cur().layout, self.cur());
            let from = t.at.map_or(p.from, |i| l.cell(i).moved(l.view.x, l.view.y - t.scroll.target()));
            drop(p);
            self.start_preview(e, show, from);
        }
    }

    pub fn close_preview(&mut self) {
        if let Some(mut p) = self.preview.take() {
            p.stop.store(true, Relaxed);
            if let Body::Media { player, .. } = &mut p.body {
                *player = None;
            }
            p.show.to(0.0, Instant::now(), self.theme.motion.exit);
            self.old_preview = Some(p);
            self.dirty = true;
        }
    }

    pub fn tell_preview(&mut self, turn: u64, part: Part) {
        let tx = self.tx.clone();
        let Some(p) = self.preview.as_mut().filter(|p| p.turn == turn) else { return };
        match (part, &mut p.body) {
            (Part::Picture(i, size), b) => *b = Body::Picture { p: i, size },
            (Part::Text { lines, more }, b) => *b = Body::Text { lines, more, wrapped: None },
            (Part::Pdf { file, count }, b) => *b = Body::Pdf { file, count, at: 0, pages: HashMap::new() },
            (Part::Page(n, i), Body::Pdf { at, pages, count, .. }) => {
                if i.is_none() && count.is_none() {
                    // that was one too many
                    *count = Some(n);
                    *at = (*at).min(n.saturating_sub(1));
                }
                pages.insert(n, i);
                pages.retain(|k, _| k.abs_diff(*at) <= 2);
            }
            (Part::Folder(items), b) => *b = Body::Folder { items, sum: (0, 0, 0), done: false },
            (Part::Sum(s, d), Body::Folder { sum, done, .. }) => (*sum, *done) = (s, d),
            (Part::Media(file, info), b) => {
                let still = match std::mem::replace(b, Body::Loading) {
                    Body::Picture { p, .. } => Some((next(), p)),
                    _ => None,
                };
                let player = play(&file, &info, 0.0, move |part| tx(Msg::Preview { turn, part }));
                *b = Body::Media { file, info, player: Some(player), at: 0.0, frame: still };
            }
            (Part::Frame(f), Body::Media { player, at, info, frame, .. }) => {
                if let (Some(()), Some(p)) = (f, player.as_ref()) {
                    if let Some(new) = p.slot.lock().unwrap().take() {
                        *frame = Some((next(), new));
                    }
                } else if f.is_none() && player.as_ref().is_some_and(|p| p.from + p.start.elapsed().as_secs_f32() > info.length - 1.0) {
                    (*player, *at) = (None, 0.0);
                }
            }
            (Part::Nothing(why), b @ Body::Loading) => *b = Body::Nothing(why),
            _ => {}
        }
        self.dirty = true;
    }

    fn page_by(&mut self, by: i32) {
        let tx = self.tx.clone();
        let Some(Preview { body: Body::Pdf { file, count, at, pages }, turn, .. }) = &mut self.preview else { return };
        let last = count.unwrap_or(PAGES).clamp(1, PAGES) - 1;
        let to = (*at as i32 + by).clamp(0, last as i32) as usize;
        if to == *at {
            return;
        }
        *at = to;
        if !pages.contains_key(&to) {
            let (file, turn) = (file.clone(), *turn);
            std::thread::spawn(move || tx(Msg::Preview { turn, part: Part::Page(to, page(&file.path, to)) }));
        }
        self.dirty = true;
    }

    /// Play from there, or None: pause or go on.
    pub fn play(&mut self, to: Option<f32>) {
        let tx = self.tx.clone();
        let Some(Preview { body: Body::Media { file, info, player, at, .. }, turn, .. }) = &mut self.preview else { return };
        if let Some(p) = player.take() {
            *at = (p.from + p.start.elapsed().as_secs_f32()).min(info.length);
            if to.is_none() {
                return;
            }
        }
        *at = to.map_or(*at, |t| t * info.length);
        if *at > info.length - 0.2 {
            *at = 0.0;
        }
        let turn = *turn;
        *player = Some(play(file, info, *at, move |part| tx(Msg::Preview { turn, part })));
        self.dirty = true;
    }

    pub fn scroll_preview(&mut self, dy: f32) {
        if let Some(p) = &mut self.preview {
            if matches!(p.body, Body::Pdf { .. }) {
                p.pull += dy;
                if p.pull.abs() > 40.0 {
                    let by = p.pull.signum() as i32;
                    p.pull = 0.0;
                    self.page_by(by);
                }
            } else {
                p.scroll = (p.scroll + dy).max(0.0); // drawing knows where the end is
            }
        }
    }

    pub fn preview_key(&mut self, key: Keysym, mods: Modifiers) {
        let pages = matches!(&self.preview, Some(Preview { body: Body::Pdf { .. }, .. }));
        match key {
            Keysym::space | Keysym::Escape => return self.close_preview(),
            Keysym::Return | Keysym::KP_Enter => {
                self.close_preview();
                return self.run(Cmd::Open);
            }
            Keysym::Page_Down if pages => return self.page_by(1),
            Keysym::Page_Up if pages => return self.page_by(-1),
            Keysym::Page_Down => return self.scroll_preview(300.0),
            Keysym::Page_Up => return self.scroll_preview(-300.0),
            Keysym::p | Keysym::P if !mods.ctrl => return self.play(None),
            Keysym::Left => self.step((-1, 0), false, false),
            Keysym::Right => self.step((1, 0), false, false),
            Keysym::Up => self.step((0, -1), false, false),
            Keysym::Down => self.step((0, 1), false, false),
            Keysym::Home if !self.cur().items.is_empty() => self.select_only(0),
            Keysym::End if !self.cur().items.is_empty() => self.select_only(self.cur().items.len() - 1),
            _ => return,
        }
        self.follow_preview();
    }

    // ── Drawing ──

    pub fn draw_preview(&mut self, r: &mut Renderer, t: &Theme, w: f32, h: f32) {
        let now = self.now;
        if self.old_preview.as_ref().is_some_and(|p| !p.show.active(now)) {
            self.old_preview = None;
        }
        if self.preview.is_none() && self.old_preview.is_none() {
            return r.drop_photo();
        }
        let live = self.preview.is_some();
        let Some(mut p) = (if live { self.preview.take() } else { self.old_preview.take() }) else { return };
        let hits = self.hits.len();
        let k = p.show.get(now);
        self.busy |= p.show.active(now) || !live;
        self.spot(Rect::new(0.0, 0.0, w, h), 0.0, "dismiss preview", Act::ClosePreview, Cursor::Default);
        let alpha = std::mem::replace(&mut r.alpha, k.clamp(0.0, 1.0));
        r.glass(Rect::new(0.0, 0.0, w, h), 0.0, t.bg, 0.55);

        // as big as what's in it, within the window
        let most = (w - 48.0, h - 48.0);
        let fit = |pw: f32, ph: f32, up: f32| {
            let s = ((most.0 - 24.0) / pw).min((most.1 - HEAD_H - 24.0) / ph).min(up);
            ((pw * s + 24.0).max(440.0f32.min(most.0)), (ph * s + HEAD_H + 24.0).max(320.0f32.min(most.1)))
        };
        let (bw, bh) = match &p.body {
            Body::Picture { p, .. } => fit(p.w as f32 / r.scale, p.h as f32 / r.scale, 1.0 + 3.0 * (p.w.max(p.h) < 64) as u8 as f32),
            Body::Pdf { at, pages, .. } => match pages.get(at) {
                Some(Some(p)) => fit(p.w as f32, p.h as f32, 1.0),
                _ => fit(1130.0, 1600.0, 1.0),
            },
            Body::Media { info: Info { video: Some((vw, vh, _)), .. }, .. } => {
                let s = (960.0 / *vw as f32).max(1.0);
                let (a, b) = fit(*vw as f32 * s, *vh as f32 * s + 60.0, 1.0);
                (a, b.min(most.1))
            }
            Body::Media { .. } => (520.0f32.min(most.0), 400.0f32.min(most.1)),
            Body::Text { lines, .. } => (860.0f32.min(most.0), (HEAD_H + 36.0 + lines.len().max(12) as f32 * LINE).min(most.1)),
            Body::Folder { items, .. } => (560.0f32.min(most.0), (HEAD_H + 40.0 + items.len().clamp(3, 14) as f32 * 32.0).min(most.1)),
            Body::Loading | Body::Nothing(_) => (520.0f32.min(most.0), 380.0f32.min(most.1)),
        };
        // it changes shape smoothly from one file to the next
        let bw = self.follow("preview w", bw, t.motion.enter);
        let bh = self.follow("preview h", bh, t.motion.enter);
        let at = Rect::new((w - bw) / 2.0, (h - bh) / 2.0, bw, bh);
        let b = if t.motion.spatial {
            let mix = |a: f32, b: f32| a + (b - a) * k;
            Rect::new(mix(p.from.x, at.x), mix(p.from.y, at.y), mix(p.from.w, at.w), mix(p.from.h, at.h))
        } else {
            at
        };
        self.sheet(r, t, b, t.r(16.0));
        self.spot(b, 0.0, "preview", Act::Nothing, Cursor::Default);
        let clip = r.clip(b, t.r(16.0));
        // laid out at its full size, and scaled while it grows
        let s = (b.w / at.w).min(b.h / at.h);
        let zoom = r.form(at.center(), s, b.center().0 - at.center().0, b.center().1 - at.center().1);
        self.preview_head(r, t, &p, at);
        let inside = Rect::new(at.x + 12.0, at.y + HEAD_H, at.w - 24.0, at.h - HEAD_H - 12.0);
        self.preview_body(r, t, &mut p, inside);
        r.unform(zoom);
        r.unclip(clip);
        r.alpha = alpha;
        if live {
            self.preview = Some(p);
        } else {
            self.hits.truncate(hits);
            self.old_preview = Some(p);
        }
    }

    fn preview_head(&mut self, r: &mut Renderer, t: &Theme, p: &Preview, b: Rect) {
        let e = &p.entry;
        let y = b.y + HEAD_H / 2.0;
        self.picture_of(r, t, e, Rect::new(b.x + 16.0, y - 15.0, 34.0, 30.0), 0.0, 0.0);
        let close = Rect::new(b.right() - 46.0, y - 17.0, 34.0, 34.0);
        let hot = self.spot(close, t.r(8.0), "close preview", Act::ClosePreview, Cursor::Pointer);
        r.rect(close, t.r(8.0), t.highest, hot);
        r.icon("close", close.center().0, close.center().1, 20.0, false, 400, t.fg, 1.0);
        let label = tr("Open");
        let bw = self.button(r, t, close.x - 8.0, y - 19.0, label, Act::Do(Cmd::Open), Look::Plain);
        let room = close.x - bw - 24.0 - b.x - 62.0;
        let name = r.fit(&e.name, STRONG, room, !e.dir);
        r.text(&name, b.x + 62.0, y - 9.0, STRONG, t.fg, 1.0);
        let mut sub = vec![apps::kind(&e.name, e.dir).label.to_owned()];
        match &p.body {
            Body::Folder { items, sum, done } => {
                sub[0] = util::items(items.len());
                if *done {
                    sub.push(util::size(sum.0));
                }
            }
            _ if e.size > 0 => sub.push(util::size(e.size)),
            _ => {}
        }
        match &p.body {
            Body::Picture { size: Some((w, h)), .. } => sub.push(format!("{w} × {h}")),
            Body::Media { info: Info { video: Some((w, h, _)), .. }, .. } => sub.push(format!("{w} × {h}")),
            Body::Pdf { at, count, .. } => sub.push(match count {
                Some(n) => trf!("Page {page} of {count}", page = at + 1, count = n),
                None => trf!("Page {page}", page = at + 1),
            }),
            _ => {}
        }
        let sub = r.fit(&sub.join("  ·  "), SMALL, room, false);
        r.text(&sub, b.x + 62.0, y + 10.0, SMALL, t.dim, 1.0);
        self.read_out(&format!("{} {sub}", e.name));
    }

    fn preview_body(&mut self, r: &mut Renderer, t: &Theme, p: &mut Preview, b: Rect) {
        let key = |n: u64| id(("preview", p.turn, n));
        let place = |pw: f32, ph: f32, b: Rect, up: f32| {
            let s = (b.w / pw).min(b.h / ph).min(up);
            Rect::new(b.center().0 - pw * s / 2.0, b.center().1 - ph * s / 2.0, pw * s, ph * s)
        };
        // new contents fade in
        let shown = |ui: &mut Self, what: u64| {
            let k = id((what, "preview in"));
            if !ui.anims.contains_key(&k) {
                let frame = ui.frame;
                ui.anims.insert(k, (Anim::new(0.0), frame));
            }
            ui.follow((what, "preview in"), 1.0, t.motion.fade).clamp(0.0, 1.0)
        };
        match &mut p.body {
            Body::Loading => {
                if self.now - p.since > Duration::from_millis(180) {
                    self.spinner(r, t, b.center(), 22.0, 1.0);
                }
                self.busy = true;
            }
            Body::Nothing(why) => {
                let c = b.center();
                self.picture_of(r, t, &p.entry, Rect::new(c.0 - 48.0, c.1 - 86.0, 96.0, 88.0), 0.3, 0.0);
                for (i, l) in r.wrap(why, BODY, b.w - 60.0, 3, false).iter().enumerate() {
                    r.centered(l, c.0, c.1 + 34.0 + i as f32 * 20.0, BODY, t.dim, 1.0);
                }
                self.read_out(why);
            }
            Body::Picture { p: i, .. } => {
                let v = shown(self, key(0));
                let up = (1.0 / r.scale) * if i.w.max(i.h) < 64 { 4.0 } else { 1.0 };
                let at = place(i.w as f32, i.h as f32, b, up);
                r.photo(key(0), i, at, t.r(8.0).min(at.h / 8.0), v);
            }
            Body::Pdf { at, pages, .. } => match pages.get(at) {
                Some(Some(i)) => {
                    let n = *at as u64;
                    let v = shown(self, key(n));
                    let paper = place(i.w as f32, i.h as f32, b, 1.0);
                    r.rect(paper, 2.0, [255; 3], v);
                    r.photo(key(n), i, paper, 2.0, v);
                }
                Some(None) => r.centered(tr("This page couldn't be drawn"), b.center().0, b.center().1, BODY, t.dim, 1.0),
                None => self.spinner(r, t, b.center(), 22.0, 1.0),
            },
            Body::Text { lines, more, wrapped } => {
                r.rect(b, t.r(10.0), mix(t.bg, t.surface, 0.3), 0.9);
                if self.reading {
                    self.read_out(&lines[..lines.len().min(200)].join("\n"));
                }
                let digits = lines.len().max(100).to_string().len();
                let cw = r.width("0000000000", MONO) / 10.0;
                let gutter = (digits as f32 + 2.0) * cw;
                let cols = (((b.w - gutter - 22.0) / cw).floor() as usize).max(20);
                if wrapped.as_ref().is_none_or(|w| w.0 != cols) {
                    *wrapped = Some((cols, wrap(lines, cols)));
                }
                let rows = &wrapped.as_ref().expect("just made").1;
                let all = rows.len() as f32 * LINE + 24.0 + if *more { 30.0 } else { 0.0 };
                p.scroll = p.scroll.min((all - b.h).max(0.0));
                let scroll = self.follow(("preview scroll", p.turn), p.scroll, t.motion.shift);
                let clip = r.clip(b, t.r(10.0));
                let first = (((scroll - 12.0) / LINE).floor().max(0.0) as usize).min(rows.len());
                let mut last = first.checked_sub(1).map(|i| rows[i].0);
                for (i, (n, l)) in rows.iter().enumerate().skip(first).take((b.h / LINE) as usize + 2) {
                    let y = b.y + 12.0 + (i as f32 + 0.5) * LINE - scroll;
                    if last != Some(*n) {
                        let nr = (n + 1).to_string();
                        r.text(&nr, b.x + gutter - (nr.len() as f32 + 1.0) * cw, y, MONO, mix(t.dim, t.accent, 0.4), 0.7);
                    }
                    last = Some(*n);
                    r.text(l, b.x + gutter + 6.0, y, MONO, t.fg, 0.95);
                }
                if *more {
                    r.centered(tr("There's more. Open it to see the rest."), b.center().0, b.y + all - 20.0 - scroll, SMALL, t.dim, 1.0);
                }
                if lines.is_empty() {
                    r.centered(tr("This file is empty"), b.center().0, b.center().1, BODY, t.dim, 1.0);
                }
                if all > b.h {
                    let len = (b.h * b.h / all).max(30.0);
                    let y = b.y + (b.h - len) * scroll / (all - b.h);
                    r.rect(Rect::new(b.right() - 8.0, y + 3.0, 4.0, len - 6.0), 2.0, mix(t.highest, t.accent, 0.4), 0.9);
                }
                r.unclip(clip);
            }
            Body::Folder { items, .. } => {
                p.scroll = p.scroll.min((items.len() as f32 * 32.0 + 16.0 - b.h).max(0.0));
                let scroll = self.follow(("preview scroll", p.turn), p.scroll, t.motion.shift);
                let clip = r.clip(b, 0.0);
                for (i, e) in items.iter().enumerate() {
                    let y = b.y + 8.0 + i as f32 * 32.0 - scroll;
                    if y + 32.0 < b.y || y > b.bottom() {
                        continue;
                    }
                    self.picture_of(r, t, e, Rect::new(b.x + 8.0, y + 4.0, 26.0, 23.0), 0.0, 0.0);
                    let size = if e.dir { String::new() } else { util::size(e.size) };
                    let sw = r.width(&size, SMALL);
                    r.text(&size, b.right() - 12.0 - sw, y + 16.0, SMALL, t.dim, 1.0);
                    let name = r.fit(&e.name, BODY, b.w - 74.0 - sw, !e.dir);
                    r.text(&name, b.x + 46.0, y + 16.0, BODY, t.fg, 1.0);
                }
                if items.is_empty() {
                    r.centered(tr("This folder is empty"), b.center().0, b.center().1, BODY, t.dim, 1.0);
                }
                r.unclip(clip);
            }
            Body::Media { info, player, at, frame, .. } => {
                let bar_h = 52.0;
                let pic = Rect::new(b.x, b.y, b.w, b.h - bar_h);
                let playing = player.is_some();
                let mut time = player.as_ref().map_or(*at, |p| p.from + p.start.elapsed().as_secs_f32());
                if info.video.is_none() && playing && time >= info.length {
                    (*player, *at, time) = (None, 0.0, 0.0);
                }
                let time = time.min(info.length);
                if info.video.is_some() {
                    if let Some((k, i)) = frame {
                        let s = (pic.w / i.w as f32).min(pic.h / i.h as f32);
                        let q = place(i.w as f32, i.h as f32, pic, s);
                        r.photo(*k, i, q, t.r(8.0), 1.0);
                    }
                    self.spot(pic, 0.0, "play picture", Act::Play, Cursor::Pointer);
                } else {
                    self.sound(r, t, info, frame.as_ref(), pic, time, playing);
                }
                let y = b.bottom() - bar_h / 2.0 + 4.0;
                let button = Rect::new(b.x + 6.0, y - 19.0, 38.0, 38.0);
                let hot = self.spot(button, 19.0, "play", Act::Play, Cursor::Pointer);
                r.rect(button, 19.0, mix(t.accent, t.accent2, hot * 0.5), 1.0);
                r.icon(if playing { "pause" } else { "play_arrow" }, button.center().0, y, 24.0, true, 500, t.on_accent, 1.0);
                let (a, z) = (clock(time), clock(info.length));
                let tw = r.width(&z, SMALL).max(r.width(&a, SMALL));
                r.text(&a, button.right() + 12.0, y, SMALL, t.dim, 1.0);
                r.text(&z, b.right() - 8.0 - tw, y, SMALL, t.dim, 1.0);
                let track = Rect::new(button.right() + 24.0 + tw, y - 12.0, b.w - 92.0 - 2.0 * tw, 24.0);
                let hot = self.spot(track, 0.0, "seek", Act::Seek, Cursor::Pointer);
                self.seek = track;
                let thick = 4.0 + 2.0 * hot;
                r.rect(Rect::new(track.x, y - thick / 2.0, track.w, thick), thick / 2.0, t.highest, 1.0);
                let done = track.w * (time / info.length.max(0.01)).clamp(0.0, 1.0);
                r.gradient(Rect::new(track.x, y - thick / 2.0, done.max(thick), thick), thick / 2.0, (t.accent, 1.0), (t.accent2, 1.0), false);
                let knob = 6.0 + 2.0 * hot;
                r.rect(Rect::new(track.x + done - knob, y - knob, knob * 2.0, knob * 2.0), knob, t.accent2, 1.0);
            }
        }
    }

    /// A cover, or bars that dance.
    fn sound(&mut self, r: &mut Renderer, t: &Theme, info: &Info, cover: Option<&(u64, Picture)>, b: Rect, time: f32, playing: bool) {
        let side = (b.h - 74.0).clamp(80.0, 220.0);
        let c = Rect::new(b.center().0 - side / 2.0, b.y + 4.0, side, side);
        if let Some((k, i)) = cover {
            let s = (side / i.w as f32).min(side / i.h as f32);
            let q = Rect::new(c.center().0 - i.w as f32 * s / 2.0, c.center().1 - i.h as f32 * s / 2.0, i.w as f32 * s, i.h as f32 * s);
            r.photo(*k, i, q, t.r(14.0), 1.0);
        } else {
            r.gradient(c, t.r(24.0), (mix(t.high, t.accent, 0.40), 1.0), (mix(t.high, t.accent, 0.14), 1.0), true);
            let loud = self.follow("loud", playing as u8 as f32, t.motion.enter);
            let n = 9;
            for i in 0..n {
                let f = i as f32;
                let wave = ((time * (3.1 + f * 0.37) + f * 1.7).sin() * 0.5 + 0.5) * ((time * 1.3 + f).cos() * 0.25 + 0.75);
                let tall = side * (0.06 + 0.44 * wave * loud);
                let x = c.x + side * (0.18 + 0.64 * f / (n - 1) as f32);
                r.rect(Rect::new(x - 4.0, c.center().1 - tall / 2.0, 8.0, tall), 4.0, mix(t.accent, t.accent2, f / n as f32), 1.0);
            }
        }
        self.busy |= playing;
        if !info.title.is_empty() {
            let title = r.fit(&info.title, HEAD, b.w - 20.0, false);
            r.centered(&title, b.center().0, c.bottom() + 26.0, HEAD, t.fg, 1.0);
        }
        let by = r.fit(&info.by, BODY, b.w - 20.0, false);
        r.centered(&by, b.center().0, c.bottom() + 50.0, BODY, t.dim, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::tests::Bench;

    #[test]
    fn long_lines_break() {
        let l = |s: &str| s.to_owned();
        assert_eq!(wrap(&[l("one two three"), l(""), l("abcdefghijk")], 8), [(0, l("one two ")), (0, l("three")), (1, l("")), (2, l("abcdefgh")), (2, l("ijk"))]);
    }

    #[test]
    fn what_is_text() {
        let b = Bench::new("preview");
        let of = |bytes: &[u8]| {
            let p = b.dir.join("x");
            std::fs::write(&p, bytes).unwrap();
            match text(&p) {
                Some(Part::Text { lines, more }) => Some((lines, more)),
                _ => None,
            }
        };
        assert_eq!(of("a\tb\né".as_bytes()).unwrap(), (vec!["a    b".into(), "é".into()], false));
        assert_eq!(of(b"caf\xe9 au lait").unwrap().0, ["café au lait"]);
        assert!(of(b"\x7fELF\0\0").is_none());
        let long = "é".repeat(300_000);
        assert!(of(long.as_bytes()).unwrap().1);
    }

    #[test]
    fn media_facts() {
        let v = serde_json::json!({"streams": [
            {"codec_type": "video", "width": 600, "height": 600, "avg_frame_rate": "0/0", "disposition": {"attached_pic": 1}},
            {"codec_type": "audio"},
        ], "format": {"duration": "61.5", "tags": {"TITLE": "Song", "artist": "Me"}}});
        let i = read_media(&v).unwrap();
        assert!(i.video.is_none() && i.title == "Song" && i.by == "Me" && clock(i.length) == "1:01");
        let v = serde_json::json!({"streams": [{"codec_type": "video", "width": 1920, "height": 1080, "avg_frame_rate": "60000/1001", "side_data_list": [{"rotation": -90}]}], "format": {"duration": "3700"}});
        let i = read_media(&v).unwrap();
        assert_eq!(i.video, Some((1080, 1920, 30.0)));
        assert_eq!((clock(i.length).as_str(), frame_size(1080, 1920)), ("1:01:40", (450, 800)));
    }
}
