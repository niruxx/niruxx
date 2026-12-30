//! Searching a folder and what's inside it: by name, contents, kind and date.

use crate::apps;
use crate::lang::{mark, tr};
use crate::loc::Loc;
use crate::util;
use crate::vfs::{self, Entry, Vfs};
use std::collections::{HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum When {
    #[default]
    Any,
    Today,
    Week,
    Month,
    Year,
    /// seconds since 1970: from, and up to but without
    Between(i64, i64),
}

pub const WHENS: [(When, &str); 5] = [
    (When::Any, mark("Any time")),
    (When::Today, mark("Today")),
    (When::Week, mark("The last 7 days")),
    (When::Month, mark("This month")),
    (When::Year, mark("This year")),
];

impl When {
    pub fn label(self) -> String {
        match self {
            When::Between(a, b) => {
                let d = |s| util::date(s, "%-d %b %Y");
                match (a, b) {
                    (a, i64::MAX) => crate::trf!("Since {day}", day = d(a)),
                    (i64::MIN, b) => crate::trf!("Until {day}", day = d(b - 1)),
                    (a, b) if d(a) == d(b - 1) => d(a),
                    (a, b) => format!("{} – {}", d(a), d(b - 1)),
                }
            }
            w => tr(WHENS.iter().find(|x| x.0 == w).expect("all are listed").1).into(),
        }
    }

    fn span(self) -> (i64, i64) {
        match self {
            When::Any => (i64::MIN, i64::MAX),
            When::Today => (util::days_ago(0), i64::MAX),
            When::Week => (util::days_ago(6), i64::MAX),
            When::Month => (util::month_start(), i64::MAX),
            When::Year => (util::year_start(), i64::MAX),
            When::Between(a, b) => (a, b),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum What {
    #[default]
    Anything,
    Folders,
    Documents,
    Images,
    Music,
    Videos,
    Code,
    Archives,
}

pub const WHATS: [(What, &str, &str); 8] = [
    (What::Anything, "draft", mark("Anything")),
    (What::Folders, "folder", mark("Folders")),
    (What::Documents, "description", mark("Documents")),
    (What::Images, "image", mark("Images")),
    (What::Music, "music_note", mark("Music")),
    (What::Videos, "movie", mark("Videos")),
    (What::Code, "code", mark("Code")),
    (What::Archives, "folder_zip", mark("Archives")),
];

impl What {
    pub fn row(self) -> (&'static str, &'static str) {
        let r = WHATS.iter().find(|x| x.0 == self).expect("all are listed");
        (r.1, tr(r.2))
    }

    fn fits(self, e: &Entry) -> bool {
        let icon = apps::kind(&e.name, e.dir).icon;
        match self {
            What::Anything => true,
            What::Folders => e.dir,
            What::Documents => ["article", "markdown", "picture_as_pdf", "description", "table_chart", "slideshow"].contains(&icon),
            What::Images => icon == "image",
            What::Music => icon == "music_note",
            What::Videos => icon == "movie",
            What::Code => ["code", "terminal", "settings"].contains(&icon),
            What::Archives => icon == "folder_zip",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Filter {
    pub when: When,
    pub what: What,
    /// look inside files too
    pub text: bool,
}

impl Filter {
    /// Finds things without any words.
    pub fn on(&self) -> bool {
        self.when != When::Any || self.what != What::Anything
    }

    /// Tells what fits, with today's dates looked up once.
    pub fn test(self) -> impl Fn(&Entry) -> bool {
        let (from, to) = self.when.span();
        move |e: &Entry| self.what.fits(e) && (self.when == When::Any || (from..to).contains(&e.modified))
    }
}

/// Where `query` is in a text, ignoring case: a range of bytes.
pub fn find(text: &str, query: &str) -> Option<(usize, usize)> {
    let mut want = query.chars().flat_map(char::to_lowercase).peekable();
    want.peek()?;
    text.char_indices().find_map(|(i, _)| {
        let mut want = want.clone();
        for (j, c) in text[i..].char_indices() {
            for l in c.to_lowercase() {
                match want.next() {
                    Some(w) if w == l => {}
                    // the last letter may be only part of what this one turns into
                    None => break,
                    _ => return None,
                }
            }
            if want.peek().is_none() {
                return Some((i, i + j + c.len_utf8()));
            }
        }
        None
    })
}

pub struct Search {
    pub at: Loc,
    pub query: String,
    pub filter: Filter,
    pub hidden: bool,
}

const MOST: usize = 5000;

/// Collects what's found and hands it over now and then.
struct Batch<'a> {
    seen: HashSet<Loc>,
    hits: Vec<Entry>,
    last: Instant,
    stop: &'a AtomicBool,
    send: &'a mut dyn FnMut(Vec<Entry>),
}

impl Batch<'_> {
    fn over(&self) -> bool {
        self.stop.load(Relaxed) || self.seen.len() >= MOST
    }
    fn add(&mut self, e: Entry) {
        if self.seen.insert(e.loc.clone()) {
            self.hits.push(e);
        }
    }
    fn flush(&mut self, now: bool) {
        if !self.hits.is_empty() && (now || self.last.elapsed() > Duration::from_millis(120)) {
            self.last = Instant::now();
            (self.send)(std::mem::take(&mut self.hits));
        }
    }
}

/// Runs until everything was looked at, or `stop`.
pub fn run(s: &Search, stop: &Arc<AtomicBool>, send: &mut dyn FnMut(Vec<Entry>)) {
    let mut b = Batch { seen: HashSet::new(), hits: Vec::new(), last: Instant::now(), stop, send };
    let fits = s.filter.test();
    names(s, &fits, &mut b);
    b.flush(true);
    // what's inside: only here, not over the network
    if let (true, Some(dir)) = (s.filter.text && !s.query.is_empty(), s.at.local()) {
        let mut hit = |p: PathBuf, b: &mut Batch| {
            if let Some(mut e) = vfs::entry(&p).filter(|e| !e.dir && fits(e)) {
                e.note = tr("text inside").into();
                b.add(e);
            }
            b.flush(false);
        };
        indexed(s, dir, &mut b, &mut hit);
        if !with_ripgrep(s, dir, &mut b, &mut hit) {
            by_hand(s, dir, &mut b, &mut hit);
        }
        b.flush(true);
    }
}

fn names(s: &Search, fits: &dyn Fn(&Entry) -> bool, b: &mut Batch) {
    let mut v = Vfs::default();
    let mut todo = VecDeque::from([s.at.clone()]);
    while let Some(dir) = todo.pop_front() {
        if b.over() {
            return;
        }
        for e in v.list(&dir).unwrap_or_default() {
            if e.hidden && !s.hidden {
                continue;
            }
            if e.dir && !e.link {
                todo.push_back(e.loc.clone());
            }
            if fits(&e) && (s.query.is_empty() || find(&e.name, &s.query).is_some()) {
                b.add(e);
            }
        }
        b.flush(false);
    }
}

type Hit<'a> = &'a mut dyn FnMut(PathBuf, &mut Batch);

/// Read what a program prints, piece by piece, and stop it when the search stops.
fn pieces(c: &mut Command, end: u8, b: &mut Batch, each: &mut dyn FnMut(&[u8], &mut Batch)) -> bool {
    let child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let Ok(mut child) = child else { return false };
    let mut out = BufReader::new(child.stdout.take().expect("piped"));
    // it may print nothing for a long time, so someone else watches for the end
    let done = Arc::new(AtomicBool::new(false));
    std::thread::scope(|scope| {
        let (over, stop) = (done.clone(), b.stop);
        let child: &mut Child = &mut child;
        scope.spawn(move || {
            while !over.load(Relaxed) && !stop.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(30));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
        let mut piece = Vec::new();
        while !b.over() && out.read_until(end, &mut piece).is_ok_and(|n| n > 0) {
            piece.pop_if(|l| *l == end);
            each(&piece, b);
            piece.clear();
        }
        done.store(true, Relaxed);
    });
    true
}

/// GNOME's index (localsearch, once called tracker3) also knows the text in PDFs and
/// office files, in the folders it covers.
fn indexed(s: &Search, dir: &Path, b: &mut Batch, hit: Hit) {
    for program in ["localsearch", "tracker3"] {
        let mut c = Command::new(program);
        c.args(["search", "--files", "--limit=500", "--disable-snippets", "--disable-color", "--"]).arg(&s.query);
        let ran = pieces(&mut c, b'\n', b, &mut |line, b| {
            let line = String::from_utf8_lossy(line);
            let Some(Loc::Local(p)) = line.split_whitespace().find(|w| w.starts_with("file://")).and_then(|u| Loc::parse(u, None)) else { return };
            let shown = |r: &Path| s.hidden || !r.components().any(|c| c.as_os_str().as_encoded_bytes().starts_with(b"."));
            // it searches names too, which has been done
            if p.strip_prefix(dir).is_ok_and(shown) && find(&Loc::Local(p.clone()).file_name(), &s.query).is_none() {
                hit(p, b);
            }
        });
        if ran {
            return;
        }
    }
}

fn with_ripgrep(s: &Search, dir: &Path, b: &mut Batch, hit: Hit) -> bool {
    let mut c = Command::new("rg");
    c.args(["--no-config", "--files-with-matches", "--null", "--fixed-strings", "--ignore-case", "--no-ignore", "--no-messages", "--max-filesize=50M"]);
    if s.hidden {
        c.arg("--hidden");
    }
    c.arg("--regexp").arg(&s.query).arg("--").arg(dir);
    pieces(&mut c, 0, b, &mut |p, b| {
        use std::os::unix::ffi::OsStrExt;
        hit(PathBuf::from(std::ffi::OsStr::from_bytes(p)), b)
    })
}

/// Without ripgrep: slower, and only text files of a few megabytes.
fn by_hand(s: &Search, dir: &Path, b: &mut Batch, hit: Hit) {
    let mut todo = VecDeque::from([dir.to_owned()]);
    while let Some(d) = todo.pop_front() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            if b.over() {
                return;
            }
            let Ok(kind) = e.file_type() else { continue };
            if !s.hidden && e.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            if kind.is_dir() {
                todo.push_back(e.path());
            } else if kind.is_file() && contains(&e.path(), &s.query) {
                hit(e.path(), b);
            }
        }
    }
}

fn contains(p: &Path, query: &str) -> bool {
    let read = || {
        let mut f = std::fs::File::open(p).ok()?;
        let size = f.metadata().ok()?.len();
        let mut bytes = vec![0; 4096.min(size) as usize];
        f.read_exact(&mut bytes).ok()?;
        // a zero means it isn't text
        if size > 4_000_000 || bytes.contains(&0) {
            return None;
        }
        f.read_to_end(&mut bytes).ok()?;
        Some(bytes)
    };
    read().is_some_and(|t| find(&String::from_utf8_lossy(&t), query).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::tests::Bench;

    #[test]
    fn finds_in_names() {
        assert_eq!(find("Señor ÉCOLE.txt", "école"), Some((7, 13)));
        assert_eq!(find("aab", "ab"), Some((1, 3)));
        assert_eq!(find("ab", "abc"), None);
        assert_eq!(find("ab", ""), None);
        assert_eq!(&"xSTRASSEx"[1..7], &"xSTRASSEx"[find("xSTRASSEx", "strass").unwrap().0..find("xSTRASSEx", "strass").unwrap().1]);
        // İ becomes two letters
        assert_eq!(find("İx", "i"), Some((0, 2)));
    }

    #[test]
    fn searches() {
        let b = Bench::new("search");
        b.file("a/Needle.txt", "nothing");
        b.file("a/deep/notes.md", "a NEEDLE in here");
        b.file("a/deep/photo needle.png", "x");
        b.file("a/.hidden/needle.txt", "x");
        b.file("a/binary", "\0needle");
        std::fs::create_dir_all(b.dir.join("a/needle folder")).unwrap();
        let go = |filter: Filter, hidden: bool| {
            let mut out = Vec::new();
            run(&Search { at: b.at("a"), query: "needle".into(), filter, hidden }, &Default::default(), &mut |v| out.extend(v));
            let mut names: Vec<String> = out.into_iter().map(|e| e.name).collect();
            names.sort();
            names
        };
        let plain = Filter::default();
        assert_eq!(go(plain, false), ["Needle.txt", "needle folder", "photo needle.png"]);
        assert_eq!(go(plain, true).len(), 4);
        assert_eq!(go(Filter { text: true, ..plain }, false), ["Needle.txt", "needle folder", "notes.md", "photo needle.png"]);
        assert_eq!(go(Filter { text: true, what: What::Documents, ..plain }, false), ["Needle.txt", "notes.md"]);
        assert_eq!(go(Filter { what: What::Images, ..plain }, false), ["photo needle.png"]);
        assert_eq!(go(Filter { what: What::Folders, ..plain }, false), ["needle folder"]);
        assert_eq!(go(Filter { when: When::Today, ..plain }, false).len(), 3);
        assert!(go(Filter { when: When::Between(0, 1000), ..plain }, false).is_empty());
        // stopped before it began
        let stop = Arc::new(AtomicBool::new(true));
        run(&Search { at: b.at("a"), query: String::new(), filter: plain, hidden: true }, &stop, &mut |_| panic!("it went on"));
    }
}
