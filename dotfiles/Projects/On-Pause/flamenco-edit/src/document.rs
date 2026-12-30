//! One open file: its text, caret, undo history, and reading and writing it.

use crate::indent::Style;
use crate::syntax::{self, Cache, Lang};
use crate::system;
use ropey::Rope;
use std::fs::{self, File};
use std::io::{self, Write};
use std::ops::Range;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};
use unicode_width::UnicodeWidthChar;

const MAX_SIZE: u64 = 256 << 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Latin1,
    /// anything else the C library can convert, by its name there
    Other(&'static str),
}

impl Encoding {
    pub const ALL: [Self; 15] = [
        Self::Utf8,
        Self::Utf8Bom,
        Self::Utf16Le,
        Self::Utf16Be,
        Self::Latin1,
        Self::Other("ISO-8859-2"),
        Self::Other("ISO-8859-15"),
        Self::Other("WINDOWS-1251"),
        Self::Other("WINDOWS-1252"),
        Self::Other("KOI8-R"),
        Self::Other("SHIFT_JIS"),
        Self::Other("EUC-JP"),
        Self::Other("EUC-KR"),
        Self::Other("GB18030"),
        Self::Other("BIG5"),
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Latin1 => "Latin-1",
            Self::Other(n) => n,
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.name() == name)
    }

    /// Read bytes as this encoding, whatever they look like.
    fn decode_as(self, bytes: &[u8]) -> Result<String, String> {
        let bad = || format!("it isn't valid {}", self.name());
        let wide = |bom: [u8; 2], f: fn([u8; 2]) -> u16| {
            let b = bytes.strip_prefix(&bom[..]).unwrap_or(bytes);
            let (pairs, rest) = b.as_chunks::<2>();
            String::from_utf16(&pairs.iter().map(|p| f(*p)).collect::<Vec<_>>()).ok().filter(|_| rest.is_empty()).ok_or_else(bad)
        };
        match self {
            Self::Utf8 => std::str::from_utf8(bytes).map(str::to_owned).map_err(|_| bad()),
            Self::Utf8Bom => std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).map(str::to_owned).map_err(|_| bad()),
            Self::Utf16Le => wide([0xff, 0xfe], u16::from_le_bytes),
            Self::Utf16Be => wide([0xfe, 0xff], u16::from_be_bytes),
            Self::Latin1 => Ok(bytes.iter().map(|b| *b as char).collect()),
            Self::Other(n) => system::convert(bytes, n, "UTF-8").and_then(|b| String::from_utf8(b).ok()).ok_or_else(bad),
        }
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<(String, Self), String> {
        let wide = |f: fn([u8; 2]) -> u16| {
            let odd = bytes.len() % 2 != 0;
            let units: Vec<u16> = bytes[2..].as_chunks::<2>().0.iter().map(|p| f(*p)).collect();
            String::from_utf16(&units).ok().filter(|_| !odd).ok_or("not valid UTF-16 text")
        };
        if let Some(rest) = bytes.strip_prefix(b"\xef\xbb\xbf") {
            if let Ok(s) = std::str::from_utf8(rest) {
                return Ok((s.to_owned(), Self::Utf8Bom));
            }
        }
        if bytes.starts_with(b"\xff\xfe") {
            return Ok((wide(u16::from_le_bytes)?, Self::Utf16Le));
        }
        if bytes.starts_with(b"\xfe\xff") {
            return Ok((wide(u16::from_be_bytes)?, Self::Utf16Be));
        }
        if bytes.contains(&0) {
            return Err("this looks like a binary file".into());
        }
        Ok(match std::str::from_utf8(bytes) {
            Ok(s) => (s.to_owned(), Self::Utf8),
            Err(_) => (bytes.iter().map(|b| *b as char).collect(), Self::Latin1),
        })
    }

    /// None if the text has characters this encoding can't hold.
    fn encode(self, s: &str) -> Option<Vec<u8>> {
        let wide = |bom: [u8; 2], f: fn(u16) -> [u8; 2]| bom.into_iter().chain(s.encode_utf16().flat_map(f)).collect();
        Some(match self {
            Self::Utf8 => s.as_bytes().to_vec(),
            Self::Utf8Bom => [b"\xef\xbb\xbf", s.as_bytes()].concat(),
            Self::Utf16Le => wide([0xff, 0xfe], u16::to_le_bytes),
            Self::Utf16Be => wide([0xfe, 0xff], u16::to_be_bytes),
            Self::Latin1 => s.chars().map(|c| u8::try_from(c as u32).ok()).collect::<Option<_>>()?,
            Self::Other(n) => system::convert(s.as_bytes(), "UTF-8", n)?,
        })
    }
}

struct Edit {
    at: usize,
    removed: String,
    added: String,
}

struct Step {
    id: u64,
    edits: Vec<Edit>,
    before: (usize, usize),
    after: (usize, usize),
    /// the other carets, before and after
    extra: (Vec<Caret>, Vec<Caret>),
    /// typing goes on in the same step until a pause or a new word
    typing: Option<Instant>,
}

/// A caret besides the main one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Caret {
    pub at: usize,
    pub anchor: usize,
    goal: Option<usize>,
}

impl Caret {
    pub fn range(&self) -> Range<usize> {
        self.at.min(self.anchor)..self.at.max(self.anchor)
    }
}

/// One row on screen of a wrapped line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    /// its first character, counted from the start of the line
    pub start: usize,
    /// the cell that character would have without wrapping
    pub col: usize,
    /// cells it's moved in, to line up with the start of the text
    pub hang: usize,
}

pub struct Doc {
    pub path: Option<PathBuf>,
    pub text: Rope,
    pub caret: usize,
    pub anchor: usize,
    /// the column up and down try to keep
    goal: Option<usize>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    open: Option<Step>,
    next_id: u64,
    saved: u64,
    pub encoding: Encoding,
    pub crlf: bool,
    /// the file's time stamp when last read or written
    pub stamp: Option<SystemTime>,
    pub lang: &'static Lang,
    pub cache: Cache,
    pub tab: usize,
    pub spaces: bool,
    /// cells in a row, or 0 for no wrapping
    wrap: usize,
    /// how many rows each line takes, and the row each starts at. Empty without wrapping.
    rows: Vec<u32>,
    tops: Vec<usize>,
    stale: bool,
    /// counts changes, so others know when to look again
    pub version: u64,
    /// encoding and line endings as they are on disk
    form: (Encoding, bool),
    /// caret and anchor of a second view of this file
    other: (usize, usize),
    /// where find looks, if not everywhere
    pub scope: Option<(usize, usize)>,
    /// positions in bookmarked lines
    pub bookmarks: Vec<usize>,
    /// carets besides the main one
    pub extra: Vec<Caret>,
    /// while every caret has its turn: whose turn it is in `extra`
    turn: Option<usize>,
    /// hidden lines. The line before each stays, to open it from.
    pub folds: Vec<Range<usize>>,
    /// places left to fill in after a snippet, the current one first
    pub stops: Vec<(usize, usize)>,
    /// what .editorconfig and modelines ask for
    pub style: Style,
}

/// Where a position ends up after `removed` characters at `at` became `added`.
/// One exactly at `at` stays before the new text, or goes after it.
fn moved(p: usize, (at, removed, added): (usize, usize, usize), stay: bool) -> usize {
    if p < at || p == at && (stay || removed > 0) {
        p
    } else if p < at + removed {
        at
    } else {
        p - removed + added
    }
}

pub(crate) fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if is_word(c) {
        1
    } else {
        2
    }
}

/// Characters drawn on top of the one before.
fn joins(c: char) -> bool {
    c != '\t' && c != '\n' && c != '\r' && c.width() == Some(0)
}

fn closer(c: char) -> Option<char> {
    Some(match c {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '"' => '"',
        '\'' => '\'',
        '`' => '`',
        _ => return None,
    })
}

impl Doc {
    pub fn new(tab: usize, spaces: bool) -> Self {
        Self {
            path: None,
            text: Rope::new(),
            caret: 0,
            anchor: 0,
            goal: None,
            undo: Vec::new(),
            redo: Vec::new(),
            open: None,
            next_id: 1,
            saved: 0,
            encoding: Encoding::Utf8,
            crlf: false,
            stamp: None,
            lang: syntax::detect("", ""),
            cache: Cache::default(),
            tab,
            spaces,
            wrap: 0,
            rows: Vec::new(),
            tops: Vec::new(),
            stale: false,
            version: 0,
            form: (Encoding::Utf8, false),
            other: (0, 0),
            scope: None,
            bookmarks: Vec::new(),
            extra: Vec::new(),
            turn: None,
            folds: Vec::new(),
            stops: Vec::new(),
            style: Style::default(),
        }
    }

    /// A path that doesn't exist yet gives an empty document that will be saved there.
    pub fn load(path: &Path, tab: usize, spaces: bool) -> Result<Self, String> {
        let mut doc = Self::new(tab, spaces);
        doc.path = Some(path.to_owned());
        match doc.read(path, None) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            r => r.map_err(|e| e.to_string())?,
        }
        doc.relang();
        doc.restyle(doc.stamp.is_none());
        Ok(doc)
    }

    /// Indentation and saving rules, from the file and the .editorconfig files above it.
    fn restyle(&mut self, new: bool) {
        let Some(path) = &self.path else { return };
        let own = Style::modeline(&self.text);
        if let Some(l) = own.lang.as_deref().and_then(syntax::named) {
            self.lang = l;
        }
        self.style = own.or(Style::editorconfig(path)).or(Style::detect(&self.text));
        self.set_indent(self.style.tab.unwrap_or(self.tab), self.style.spaces.unwrap_or(self.spaces));
        if let Some(crlf) = self.style.crlf.filter(|_| new) {
            self.crlf = crlf;
            self.form.1 = crlf;
        }
    }

    pub fn set_indent(&mut self, tab: usize, spaces: bool) {
        (self.tab, self.spaces) = (tab.clamp(1, 16), spaces);
        // tabs may be wider now, so lines may break elsewhere
        let wrap = std::mem::take(&mut self.wrap);
        self.flow(wrap);
    }

    fn read(&mut self, path: &Path, encoding: Option<Encoding>) -> io::Result<()> {
        let bad = |s: &str| io::Error::other(s.to_owned());
        let meta = fs::metadata(path)?;
        if !meta.is_file() {
            return Err(bad("not a regular file"));
        }
        if meta.len() > MAX_SIZE {
            return Err(bad("larger than 256 MB"));
        }
        let bytes = fs::read(path)?;
        let (text, encoding) = match encoding {
            Some(e) => (e.decode_as(&bytes).map_err(|e| bad(&e))?, e),
            None => Encoding::decode(&bytes).map_err(|e| bad(&e))?,
        };
        let breaks = text.matches('\n').count();
        // mixed line endings stay as they are, with the \r in the text
        self.crlf = breaks > 0 && text.matches("\r\n").count() == breaks;
        self.extra.clear();
        self.unfold();
        self.text = Rope::from_str(&if self.crlf { text.replace("\r\n", "\n") } else { text });
        self.encoding = encoding;
        self.form = (encoding, self.crlf);
        self.stamp = meta.modified().ok();
        self.cache = Cache::default();
        self.version += 1;
        let wrap = std::mem::take(&mut self.wrap);
        self.flow(wrap);
        Ok(())
    }

    /// Take over what another program wrote, or read the file again in another encoding.
    pub fn reload(&mut self, encoding: Option<Encoding>) -> Result<(), String> {
        let path = self.path.clone().ok_or("this file has no name")?;
        let line = self.line();
        self.read(&path, encoding).map_err(|e| e.to_string())?;
        (self.undo, self.redo, self.open) = (Vec::new(), Vec::new(), None);
        self.saved = 0;
        self.caret = self.text.line_to_char(line.min(self.text.len_lines() - 1));
        self.anchor = self.caret;
        self.goal = None;
        let len = self.text.len_chars();
        self.other = (self.other.0.min(len), self.other.1.min(len));
        self.bookmarks.iter_mut().for_each(|b| *b = (*b).min(len));
        self.scope = None;
        self.stops.clear();
        Ok(())
    }

    /// Unsaved text from an earlier run, as an edit of what's on disk. `stamp` is when
    /// the file was last read back then, so changes made since are noticed.
    pub fn restore(&mut self, text: &str, stamp: Option<SystemTime>, encoding: Encoding, crlf: bool) {
        self.edit(0..self.text.len_chars(), text);
        self.place(0);
        self.commit();
        (self.encoding, self.crlf, self.stamp) = (encoding, crlf, stamp);
        self.relang();
    }

    /// Did the file on disk change since we last read or wrote it?
    pub fn changed_on_disk(&self) -> bool {
        let Some(p) = &self.path else { return false };
        let now = fs::metadata(p).ok().and_then(|m| m.modified().ok());
        now.is_some() && now != self.stamp
    }

    /// A line and its colors. Very long lines are data, not code.
    pub fn colors(&mut self, line: usize) -> (Vec<char>, Vec<syntax::Kind>) {
        let chars = syntax::chars(&self.text, line);
        let kinds = if chars.len() > 20_000 {
            Vec::new()
        } else {
            let state = self.cache.state(self.lang, &self.text, line);
            self.lang.scan(&chars, state).0
        };
        (chars, kinds)
    }

    /// Another document with the same text, to lay out on its own.
    pub fn sheet(&self) -> Self {
        let mut d = Self::new(self.tab, self.spaces);
        (d.text, d.lang) = (self.text.clone(), self.lang);
        d
    }

    pub fn set_lang(&mut self, lang: &'static Lang) {
        self.lang = lang;
        self.cache = Cache::default();
    }

    pub fn relang(&mut self) {
        let first: String = self.text.line(0).chars().take(80).collect();
        self.lang = syntax::detect(&self.name(), &first);
        self.cache = Cache::default();
    }

    pub fn name(&self) -> String {
        let n = self.path.as_ref().and_then(|p| p.file_name());
        n.map_or("Untitled".into(), |n| n.to_string_lossy().into_owned())
    }

    /// Write to `path`. The old file stays whole until the new one is safely on disk.
    /// Gives a remark for the user if something had to change.
    pub fn save(&mut self, path: &Path, backup: bool) -> Result<Option<&'static str>, String> {
        self.save_io(path,backup).map_err(|e| e.to_string())
    }

    pub fn encoded(&mut self) -> (Vec<u8>,Option<&'static str>) {
        let mut text = self.text.to_string();
        if self.crlf {
            text = text.replace('\n', "\r\n");
        }
        let mut note = None;
        let bytes = self.encoding.encode(&text).unwrap_or_else(|| {
            self.encoding = Encoding::Utf8;
            note = Some("Saved as UTF-8: the text has characters the old encoding can't hold");
            text.into_bytes()
        });
        (bytes,note)
    }

    pub fn save_io(&mut self, path: &Path, backup: bool) -> io::Result<Option<&'static str>> {
        let (bytes,mut note) = self.encoded();
        if backup && fs::metadata(path).is_ok_and(|m| m.is_file()) {
            let mut copy = path.as_os_str().to_owned();
            copy.push("~");
            if fs::copy(path, copy).is_err() {
                note = Some("Saved, but the backup copy could not be made");
            }
        }
        write_file(path, &bytes)?;
        self.mark_saved(path);
        Ok(note)
    }

    pub fn mark_saved(&mut self,path:&Path) {
        self.stamp = fs::metadata(path).ok().and_then(|m| m.modified().ok());
        self.commit();
        self.saved = self.state_id();
        self.form = (self.encoding, self.crlf);
        if let Some(s) = self.undo.last_mut() {
            s.typing = None;
        }
        if self.path.as_deref() != Some(path) {
            self.path = Some(path.to_owned());
            self.relang();
            self.style = Style::modeline(&self.text).or(Style::editorconfig(path));
        }
    }

    fn state_id(&self) -> u64 {
        self.open.as_ref().or(self.undo.last()).map_or(0, |s| s.id)
    }

    pub fn dirty(&self) -> bool {
        self.state_id() != self.saved || (self.encoding, self.crlf) != self.form
    }

    // ── Positions ──

    pub fn line(&self) -> usize {
        self.text.char_to_line(self.caret)
    }

    pub fn line_end(&self, line: usize) -> usize {
        let end = self.text.line_to_char(line + 1);
        if line + 1 < self.text.len_lines() { end - 1 } else { end }
    }

    pub fn advance(&self, c: char, col: usize) -> usize {
        match c {
            '\t' => self.tab - col % self.tab,
            c => c.width().unwrap_or(1),
        }
    }

    /// The cell a position is drawn at.
    pub fn column(&self, pos: usize) -> usize {
        let start = self.text.line_to_char(self.text.char_to_line(pos));
        self.text.slice(start..pos).chars().fold(0, |col, c| col + self.advance(c, col))
    }

    /// The position in `line` nearest to a cell.
    pub fn at_column(&self, line: usize, target: f32) -> usize {
        let (start, end) = (self.text.line_to_char(line), self.line_end(line));
        let mut col = 0;
        for (i, c) in self.text.slice(start..end).chars().enumerate() {
            let w = self.advance(c, col);
            if w > 0 && target < col as f32 + w as f32 / 2.0 {
                return start + i;
            }
            col += w;
        }
        end
    }

    // ── Rows: what lines become on screen ──

    /// Wrap at this many cells, 0 for not at all. True if that changed anything.
    pub fn flow(&mut self, cells: usize) -> bool {
        if cells == self.wrap {
            return false;
        }
        self.wrap = cells;
        self.layout_rows();
        true
    }

    pub fn hidden(&self, line: usize) -> bool {
        self.rows.get(line) == Some(&0)
    }

    fn layout_rows(&mut self) {
        self.rows = if self.wrap == 0 && self.folds.is_empty() { Vec::new() }
            else { (0..self.text.len_lines()).map(|l| self.count(l)).collect() };
        for range in &self.folds {
            self.rows[range.clone()].fill(0);
        }
        self.stale = true;
        self.restack();
    }

    pub fn unfold(&mut self) {
        if !self.folds.is_empty() {
            self.folds.clear();
            self.layout_rows();
        }
    }

    /// Open the folds a line is hidden in.
    fn reveal(&mut self, line: usize) {
        if self.hidden(line) {
            self.folds.retain(|f| !f.contains(&line));
            self.layout_rows();
        }
    }

    /// How far a line is indented, in cells. None if it's blank.
    fn depth(&self, line: usize) -> Option<usize> {
        let mut col = 0;
        for c in self.text.line(line).chars() {
            if !c.is_whitespace() {
                return Some(col);
            }
            col += self.advance(c, col);
        }
        None
    }

    /// Is there a deeper block below this line?
    pub fn foldable(&self, line: usize) -> bool {
        let below = (line + 1..self.text.len_lines()).take(50).find_map(|l| self.depth(l));
        self.depth(line).zip(below).is_some_and(|(a, b)| b > a)
    }

    /// The deeper lines below this one.
    fn below(&self, line: usize) -> Option<Range<usize>> {
        let own = self.depth(line).filter(|_| self.foldable(line))?;
        let mut end = line + 1;
        for l in line + 1..self.text.len_lines() {
            match self.depth(l) {
                None => {}
                Some(d) if d > own => end = l + 1,
                Some(_) => break,
            }
        }
        Some(line + 1..end)
    }

    pub fn folded(&self, line: usize) -> bool {
        self.folds.iter().any(|f| f.start == line + 1)
    }

    /// Fold or open the block below a line.
    pub fn fold_at(&mut self, line: usize) -> bool {
        if self.folded(line) {
            self.folds.retain(|f| f.start != line + 1);
        } else if let Some(block) = self.below(line) {
            self.folds.push(block);
        } else {
            return false;
        }
        self.folded_now();
        true
    }

    /// The same for the caret's line, or else the block it's in.
    pub fn toggle_fold(&mut self) -> bool {
        let line = self.line();
        if self.folded(line) || self.foldable(line) {
            return self.fold_at(line);
        }
        let own = self.depth(line).unwrap_or(usize::MAX);
        let above = (0..line).rev().find(|l| self.depth(*l).is_some_and(|d| d < own) && self.foldable(*l));
        above.is_some_and(|l| self.fold_at(l))
    }

    /// Fold every outermost block.
    pub fn fold_all(&mut self) {
        self.folds.clear();
        let mut line = 0;
        while line < self.text.len_lines() {
            let block = self.below(line);
            line = block.as_ref().map_or(line + 1, |b| b.end);
            self.folds.extend(block);
        }
        self.folded_now();
    }

    /// Lay out new folds, and take carets out of them.
    fn folded_now(&mut self) {
        self.extra.clear();
        let out = |d: &Self, c: (usize, usize)| {
            let line = d.text.char_to_line(c.0.min(d.text.len_chars()));
            let above = d.folds.iter().filter(|f| f.contains(&line)).map(|f| d.line_end(f.start - 1)).min();
            above.map_or(c, |p| (p, p))
        };
        (self.caret, self.anchor) = out(self, (self.caret, self.anchor));
        self.other = out(self, self.other);
        self.goal = None;
        self.layout_rows();
    }

    /// The text is about to change: open what it touches, and move the folds below along.
    fn shift_folds(&mut self, range: &Range<usize>, with: &str) {
        if self.folds.is_empty() {
            return;
        }
        let (first, last) = (self.text.char_to_line(range.start), self.text.char_to_line(range.end));
        let (gone, new) = (last - first, with.matches('\n').count());
        let before = self.folds.len();
        // a line break added on the line above a fold would part the two
        let split = |f: &Range<usize>| gone + new > 0 && last + 1 == f.start;
        self.folds.retain(|f| last + 1 < f.start || first >= f.end || last + 1 == f.start && !split(f));
        if self.folds.len() != before {
            self.layout_rows();
        }
        for f in self.folds.iter_mut().filter(|f| f.start > last) {
            *f = f.start - gone + new..f.end - gone + new;
        }
    }

    // ── Several carets ──

    fn many(&self) -> bool {
        self.turn.is_none() && !self.extra.is_empty()
    }

    fn main_caret(&self) -> Caret {
        Caret { at: self.caret, anchor: self.anchor, goal: self.goal }
    }

    fn become_caret(&mut self, c: Caret) {
        (self.caret, self.anchor, self.goal) = (c.at, c.anchor, c.goal);
    }

    /// Every caret, in the order of the text.
    fn carets(&self) -> Vec<Caret> {
        let mut all = self.extra.clone();
        all.push(self.main_caret());
        all.sort_by_key(|c| (c.at, c.anchor));
        all
    }

    /// Do something at every caret, the last one first, as one step to undo.
    pub fn each(&mut self, mut f: impl FnMut(&mut Self)) {
        if !self.many() {
            return f(self);
        }
        self.commit();
        let (main, before) = (self.main_caret(), self.extra.clone());
        // they all wait in `extra`, where changes move them along
        self.extra = self.carets();
        let own = self.extra.iter().position(|c| *c == main).unwrap_or(0);
        for i in (0..self.extra.len()).rev() {
            self.turn = Some(i);
            self.become_caret(self.extra[i]);
            f(self);
            self.extra[i] = self.main_caret();
        }
        self.turn = None;
        // carets that met become one
        let mut all: Vec<(Caret, bool)> = std::mem::take(&mut self.extra).into_iter().enumerate().map(|(i, c)| (c, i == own)).collect();
        all.sort_by_key(|(c, _)| (c.range().start, c.range().end));
        let mut kept: Vec<(Caret, bool)> = Vec::new();
        for (c, own) in all {
            match kept.last_mut() {
                Some((k, main)) if c.range().start < k.range().end || c.at == k.at => {
                    let (start, end) = (k.range().start, k.range().end.max(c.range().end));
                    let ahead = k.at > k.anchor || c.at > c.anchor;
                    *k = if ahead { Caret { at: end, anchor: start, goal: k.goal } } else { Caret { at: start, anchor: end, goal: k.goal } };
                    *main |= own;
                }
                _ => kept.push((c, own)),
            }
        }
        for (c, own) in kept {
            if own { self.become_caret(c) } else { self.extra.push(c) }
        }
        if let Some(s) = &mut self.open {
            (s.before, s.extra.0) = ((main.at, main.anchor), before);
        }
        let goal = self.goal;
        self.commit();
        self.goal = goal;
    }

    /// The same for commands on whole lines, which one line only gets once.
    pub fn each_line(&mut self, mut f: impl FnMut(&mut Self)) {
        let mut below = usize::MAX;
        self.each(|d| {
            let lines = d.lines();
            if lines.end <= below {
                below = lines.start;
                f(d);
            }
        });
    }

    /// Another caret, a row above the first or below the last.
    pub fn add_caret(&mut self, down: bool) {
        let all = self.carets();
        let edge = if down { all[all.len() - 1] } else { all[0] };
        let (row, cell) = self.spot(edge.at);
        let next = if down { row + 1 } else { row.wrapping_sub(1) };
        if next >= self.row_count() {
            return;
        }
        let goal = edge.goal.unwrap_or(cell);
        let at = self.at_spot(next, goal as f32);
        self.new_caret(Caret { at, anchor: at, goal: Some(goal) });
    }

    /// Alt and a click: a caret there, or one less.
    pub fn caret_at(&mut self, at: usize) {
        if let Some(i) = self.extra.iter().position(|c| c.at == at) {
            self.extra.remove(i);
        } else if at != self.caret {
            self.new_caret(Caret { at, anchor: at, goal: None });
        } else if let Some(c) = self.extra.pop() {
            self.become_caret(c);
        }
    }

    fn new_caret(&mut self, c: Caret) {
        self.commit();
        self.stops.clear();
        self.extra.push(self.main_caret());
        self.become_caret(c);
        self.reveal(self.line());
    }

    /// Select the word at the caret, then its next copy too, each time.
    pub fn select_copy(&mut self) -> bool {
        if self.selection().is_empty() {
            self.select_word(self.caret);
            return !self.selection().is_empty();
        }
        let q = crate::ops::Query { text: self.selected(), case: true, word: false, regex: false };
        let scope = self.scope.take();
        // a line break in a query can't be found, and that's fine
        let found = self.find(&q).unwrap_or_default();
        self.scope = scope;
        let taken: Vec<Range<usize>> = self.carets().iter().map(Caret::range).collect();
        let free = |r: &&Range<usize>| taken.iter().all(|t| r.start >= t.end || r.end <= t.start);
        let end = self.selection().end;
        let Some(r) = found.iter().filter(free).find(|r| r.start >= end).or(found.iter().find(free)) else { return false };
        self.new_caret(Caret { at: r.end, anchor: r.start, goal: None });
        true
    }

    /// What's selected at every caret, a line for each.
    pub fn copied(&self) -> String {
        let all = self.carets();
        let bare = all.iter().all(|c| c.range().is_empty());
        let mut lines: Vec<usize> = all.iter().map(|c| self.text.char_to_line(c.at)).collect();
        lines.dedup();
        if bare {
            // with nothing selected, whole lines
            return lines.into_iter().map(|l| self.text.line(l).to_string()).collect();
        }
        all.iter().map(|c| self.text.slice(c.range()).to_string()).collect::<Vec<_>>().join("\n")
    }

    /// Insert at every caret: a line for each if there are as many, or else all of it.
    pub fn paste(&mut self, text: &str) {
        let parts: Vec<&str> = text.strip_suffix('\n').unwrap_or(text).split('\n').collect();
        if self.many() && parts.len() == self.extra.len() + 1 {
            let mut parts = parts.into_iter().rev();
            return self.each(|d| d.insert(parts.next().unwrap_or_default()));
        }
        self.insert(text);
    }

    pub fn wraps(&self) -> bool {
        self.wrap > 0
    }

    fn count(&self, line: usize) -> u32 {
        self.rows_in(line).len() as u32
    }

    fn restack(&mut self) {
        if std::mem::take(&mut self.stale) {
            self.tops.clear();
            let mut at = 0;
            self.tops.extend(self.rows.iter().map(|n| {
                at += *n as usize;
                at - *n as usize
            }));
            self.tops.push(at);
        }
    }

    /// The text changed from `first` on: `old` lines are now `new` lines.
    fn rewrap(&mut self, first: usize, old: usize, new: usize) {
        if !self.rows.is_empty() {
            let counts: Vec<u32> = (first..first + new).map(|l| self.count(l)).collect();
            self.rows.splice(first..first + old, counts);
            self.stale = true;
        }
    }

    /// Where a line breaks: after spaces, dashes and slashes, or anywhere in a very long word.
    pub fn rows_in(&self, line: usize) -> Vec<Row> {
        let mut out = vec![Row { start: 0, col: 0, hang: 0 }];
        if self.wrap == 0 {
            return out;
        }
        let (mut col, mut hang, mut lead) = (0, 0, true);
        let mut place: Option<(usize, usize)> = None;
        for (i, c) in self.text.line(line).chars().enumerate() {
            if c == '\n' {
                break;
            }
            let wide = self.advance(c, col);
            if c.is_whitespace() {
                // spaces may stick out, so a row never starts with the one it broke at
                if lead {
                    hang = (col + wide).min(self.wrap / 2);
                }
            } else {
                lead = false;
                loop {
                    let row = out[out.len() - 1];
                    if row.hang + col - row.col + wide <= self.wrap || i == row.start {
                        break;
                    }
                    let (start, col) = place.take().filter(|p| p.0 > row.start).unwrap_or((i, col));
                    out.push(Row { start, col, hang });
                }
            }
            col += wide;
            if !lead && (c.is_whitespace() || matches!(c, '-' | '/')) {
                place = Some((i + 1, col));
            }
        }
        out
    }

    pub fn row_count(&self) -> usize {
        self.tops.last().copied().filter(|_| !self.rows.is_empty()).unwrap_or(self.text.len_lines())
    }

    pub fn row_of(&self, line: usize) -> usize {
        if !self.rows.is_empty() { self.tops[line] } else { line }
    }

    /// The line a row belongs to, and which of its rows it is.
    pub fn line_at(&self, row: usize) -> (usize, usize) {
        let row = row.min(self.row_count() - 1);
        if self.rows.is_empty() {
            return (row, 0);
        }
        let line = self.tops.partition_point(|t| *t <= row) - 1;
        (line, row - self.tops[line])
    }

    /// The row and cell a position is drawn at.
    pub fn spot(&self, pos: usize) -> (usize, usize) {
        let line = self.text.char_to_line(pos);
        let off = pos - self.text.line_to_char(line);
        let rows = self.rows_in(line);
        let sub = rows.partition_point(|r| r.start <= off) - 1;
        (self.row_of(line) + sub, rows[sub].hang + self.column(pos) - rows[sub].col)
    }

    /// First and last caret position in a row.
    fn row_span(&self, line: usize, rows: &[Row], sub: usize) -> (usize, usize) {
        let start = self.text.line_to_char(line);
        let end = rows.get(sub + 1).map_or(self.line_end(line), |r| self.prev(start + r.start));
        (start + rows[sub].start, end)
    }

    /// The position in a row nearest to a cell.
    pub fn at_spot(&self, row: usize, cell: f32) -> usize {
        let (line, sub) = self.line_at(row);
        let rows = self.rows_in(line);
        let (start, end) = self.row_span(line, &rows, sub);
        let target = (cell - rows[sub].hang as f32).max(0.0) + rows[sub].col as f32;
        self.at_column(line, target).clamp(start, end)
    }

    pub fn selection(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    pub fn selected(&self) -> String {
        self.text.slice(self.selection()).to_string()
    }

    pub(crate) fn char_at(&self, pos: usize) -> Option<char> {
        self.text.get_char(pos)
    }

    pub fn next(&self, mut p: usize) -> usize {
        p = (p + 1).min(self.text.len_chars());
        while self.char_at(p).is_some_and(joins) {
            p += 1;
        }
        p
    }

    pub fn prev(&self, mut p: usize) -> usize {
        p = p.saturating_sub(1);
        while p > 0 && self.char_at(p).is_some_and(joins) {
            p -= 1;
        }
        p
    }

    pub fn next_word(&self, mut p: usize) -> usize {
        let Some(k) = self.char_at(p).map(class) else { return p };
        while self.char_at(p).is_some_and(|c| class(c) == k && k != 0) {
            p += 1;
        }
        while self.char_at(p).is_some_and(|c| class(c) == 0) {
            p += 1;
        }
        p
    }

    pub fn prev_word(&self, mut p: usize) -> usize {
        while p > 0 && self.char_at(p - 1).is_some_and(|c| class(c) == 0) {
            p -= 1;
        }
        let k = if p > 0 { self.char_at(p - 1).map(class) } else { None };
        while p > 0 && self.char_at(p - 1).map(class) == k {
            p -= 1;
        }
        p
    }

    pub fn go(&mut self, pos: usize, select: bool) {
        self.commit();
        if let Some(s) = self.undo.last_mut() {
            s.typing = None;
        }
        if self.turn.is_none() {
            self.extra.clear();
        }
        self.caret = pos.min(self.text.len_chars());
        self.reveal(self.line());
        if !select {
            self.anchor = self.caret;
        }
        self.goal = None;
    }

    pub fn vertical(&mut self, by: isize, select: bool) {
        let (row, cell) = self.spot(self.caret);
        let goal = self.goal.unwrap_or(cell);
        let row = row as isize + by;
        let pos = if row < 0 {
            0
        } else if row as usize >= self.row_count() {
            self.text.len_chars()
        } else {
            self.at_spot(row as usize, goal as f32)
        };
        self.go(pos, select);
        self.goal = Some(goal);
    }

    /// The caret's row in its line, as `row_span` gives it.
    fn here(&self) -> (usize, usize, usize) {
        let line = self.line();
        let sub = self.spot(self.caret).0 - self.row_of(line);
        let (a, b) = self.row_span(line, &self.rows_in(line), sub);
        (sub, a, b)
    }

    /// End: of the row, then of the line.
    pub fn end(&mut self, select: bool) {
        let (_, _, end) = self.here();
        self.go(if self.caret == end { self.line_end(self.line()) } else { end }, select);
    }

    /// Home: the start of the row, then the first letter, then the start of the line.
    pub fn home(&mut self, select: bool) {
        let (sub, row, _) = self.here();
        if sub > 0 && self.caret != row {
            return self.go(row, select);
        }
        let start = self.text.line_to_char(self.line());
        let first = start + self.indent(self.line()).chars().count();
        self.go(if self.caret == first { start } else { first }, select);
    }

    pub fn select_word(&mut self, pos: usize) {
        let k = self.char_at(pos).filter(|c| *c != '\n').or_else(|| self.char_at(pos.checked_sub(1)?)).map(class);
        let (mut a, mut b) = (pos, pos);
        while a > 0 && self.char_at(a - 1).is_some_and(|c| c != '\n' && Some(class(c)) == k) {
            a -= 1;
        }
        while self.char_at(b).is_some_and(|c| c != '\n' && Some(class(c)) == k) {
            b += 1;
        }
        self.go(a, false);
        self.go(b, true);
    }

    pub fn select_line(&mut self, line: usize) {
        self.go(self.text.line_to_char(line), false);
        self.go(self.text.line_to_char(line + 1), true);
    }

    /// The bracket next to the caret and its partner.
    pub fn brackets(&self) -> Option<(usize, usize)> {
        const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];
        for p in [Some(self.caret), self.caret.checked_sub(1)].into_iter().flatten() {
            let Some(c) = self.char_at(p) else { continue };
            let Some((open, close)) = PAIRS.into_iter().find(|(a, b)| c == *a || c == *b) else { continue };
            let mut depth = 0;
            let mut step = |q: usize, x: char| {
                depth += (x == c) as i32 - ((x == open || x == close) && x != c) as i32;
                (depth == 0).then_some((p, q))
            };
            // far enough for any screen, and quick
            let found = if c == open {
                self.text.chars_at(p).take(50_000).enumerate().find_map(|(i, x)| step(p + i, x))
            } else {
                let mut back = self.text.chars_at(p + 1);
                (0..=p.min(50_000)).find_map(|i| step(p - i, back.prev()?))
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }

    // ── Changes ──

    /// Move everything that points into the text along with a change.
    fn shift(&mut self, at: usize, removed: usize, added: usize) {
        let go = |p: &mut usize, stay: bool| *p = moved(*p, (at, removed, added), stay);
        go(&mut self.other.0, true);
        go(&mut self.other.1, true);
        if let Some((a, b)) = &mut self.scope {
            go(a, true);
            go(b, false);
        }
        self.bookmarks.iter_mut().for_each(|b| go(b, true));
        for (i, c) in self.extra.iter_mut().enumerate() {
            let stay = self.turn.is_none_or(|t| i < t);
            go(&mut c.at, stay);
            go(&mut c.anchor, stay);
        }
        for (i, (a, b)) in self.stops.iter_mut().enumerate() {
            go(a, i == 0);
            go(b, false);
        }
    }

    /// Several changes, last first in the text, that leave the caret on its letter.
    pub(crate) fn edit_around(&mut self, changes: &[(Range<usize>, String)]) {
        for (r, with) in changes {
            self.edit(r.clone(), with);
            let change = (r.start, r.len(), with.chars().count());
            self.caret = moved(self.caret, change, true);
            self.anchor = moved(self.anchor, change, true);
        }
        self.commit();
    }

    /// Change to the other view of this file, and back.
    pub fn swap_view(&mut self) {
        self.go(self.caret.min(self.text.len_chars()), true);
        let len = self.text.len_chars();
        let now = (self.caret, self.anchor);
        (self.caret, self.anchor) = (self.other.0.min(len), self.other.1.min(len));
        self.other = now;
    }

    pub fn copy_view(&mut self) {
        self.other = (self.caret, self.anchor);
    }

    /// Everything until `commit` undoes as one.
    pub(crate) fn edit(&mut self, range: Range<usize>, with: &str) {
        if self.turn.is_none() {
            self.extra.clear();
        }
        if range.is_empty() && with.is_empty() {
            return;
        }
        self.shift_folds(&range, with);
        let first = self.text.char_to_line(range.start);
        let removed = self.text.slice(range.clone()).to_string();
        self.text.remove(range.clone());
        self.text.insert(range.start, with);
        self.shift(range.start, range.len(), with.chars().count());
        self.cache.invalidate(first);
        self.rewrap(first, removed.matches('\n').count() + 1, with.matches('\n').count() + 1);
        self.version += 1;
        self.redo.clear();
        let now = (self.caret, self.anchor);
        let id = self.next_id;
        self.next_id += 1;
        let step = self.open.get_or_insert(Step { id, edits: Vec::new(), before: now, after: now, extra: Default::default(), typing: None });
        step.edits.push(Edit { at: range.start, removed, added: with.to_owned() });
    }

    pub(crate) fn commit(&mut self) {
        if self.turn.is_none() {
            if let Some(mut s) = self.open.take() {
                (s.after, s.extra.1) = ((self.caret, self.anchor), self.extra.clone());
                self.undo.push(s);
            }
        }
        self.restack();
    }

    pub(crate) fn place(&mut self, pos: usize) {
        (self.caret, self.anchor, self.goal) = (pos, pos, None);
    }

    /// Replace the selection, as one step to undo.
    pub fn insert(&mut self, s: &str) {
        if self.many() {
            return self.each(|d| d.insert(s));
        }
        let r = self.selection();
        self.edit(r.clone(), s);
        self.place(r.start + s.chars().count());
        self.commit();
    }

    pub fn replace(&mut self, range: Range<usize>, with: &str) {
        self.edit(range.clone(), with);
        self.place(range.start + with.chars().count());
        self.commit();
    }

    pub fn replace_all(&mut self, ranges: &[Range<usize>], with: &[String]) {
        for (r, with) in ranges.iter().zip(with).rev() {
            self.edit(r.clone(), with);
        }
        self.place(ranges.first().map_or(self.caret, |r| r.start).min(self.text.len_chars()));
        self.commit();
    }

    pub fn type_text(&mut self, s: &str) {
        let mut it = s.chars();
        let one = it.next().filter(|_| it.next().is_none());
        if !self.many() && one.is_some_and(|c| self.type_pair(c)) {
            return;
        }
        if self.turn.is_some() {
            return self.insert(s);
        }
        // continue the last step while typing one word
        let r = self.selection();
        let goes_on = r.is_empty()
            && self.undo.last().is_some_and(|u| {
                u.id != self.saved
                    && u.after == (self.caret, self.anchor)
                    && u.extra.1 == self.extra
                    && u.typing.is_some_and(|t| t.elapsed().as_millis() < 1500)
                    && !(s.starts_with(char::is_whitespace)
                        && u.edits.last().is_some_and(|e| !e.added.ends_with(char::is_whitespace)))
            });
        let steps = self.undo.len();
        if self.many() {
            self.each(|d| d.type_text(s));
        } else {
            self.insert(s);
        }
        if self.undo.len() == steps {
            return; // only went past a closing bracket
        }
        let mut step = self.undo.pop().expect("there's one more now");
        step.typing = Some(Instant::now());
        if goes_on {
            let last = self.undo.last_mut().expect("checked above");
            last.id = step.id;
            last.after = step.after;
            last.typing = step.typing;
            last.extra.1 = std::mem::take(&mut step.extra.1);
            if step.edits.len() > 1 {
                return last.edits.append(&mut step.edits);
            }
            let (Some(a), Some(b)) = (last.edits.last_mut(), step.edits.pop()) else { return };
            if b.removed.is_empty() && a.at + a.added.chars().count() == b.at {
                a.added.push_str(&b.added);
            } else {
                last.edits.push(b);
            }
        } else {
            self.undo.push(step);
        }
    }

    fn type_pair(&mut self, c: char) -> bool {
        let next = self.char_at(self.caret);
        let r = self.selection();
        if r.is_empty() && next == Some(c) && matches!(c, ')' | ']' | '}' | '"' | '\'' | '`') {
            self.go(self.caret + 1, false);
            return true;
        }
        let Some(close) = closer(c) else { return false };
        if !r.is_empty() {
            self.edit(r.end..r.end, &close.to_string());
            self.edit(r.start..r.start, &c.to_string());
            (self.anchor, self.caret) = (r.start + 1, r.end + 1);
            self.commit();
            return true;
        }
        let prev = r.start.checked_sub(1).and_then(|p| self.char_at(p));
        let quote = c == close;
        let prose = matches!(self.lang.name, "Markdown" | "Plain text");
        if !next.is_none_or(|n| n.is_whitespace() || ")]},;".contains(n))
            || quote && (prose || prev.is_some_and(|p| is_word(p) || p == c))
        {
            return false;
        }
        self.edit(r.clone(), &format!("{c}{close}"));
        self.place(r.start + 1);
        self.commit();
        true
    }

    pub(crate) fn indent(&self, line: usize) -> String {
        self.text.line(line).chars().take_while(|c| matches!(c, ' ' | '\t')).collect()
    }

    pub(crate) fn unit(&self) -> String {
        if self.spaces { " ".repeat(self.tab) } else { "\t".into() }
    }

    pub fn newline(&mut self) {
        if self.many() {
            return self.each(Self::newline);
        }
        let r = self.selection();
        let line = self.text.char_to_line(r.start);
        let typed = r.start - self.text.line_to_char(line);
        let indent: String = self.indent(line).chars().take(typed).collect();
        let before = r.start.checked_sub(1).and_then(|p| self.char_at(p));
        let opens = matches!(before, Some('{' | '[' | '(')) || before == Some(':') && self.lang.name == "Python";
        let deeper = if opens { self.unit() } else { String::new() };
        let first = format!("\n{indent}{deeper}");
        let pos = r.start + first.chars().count();
        let between = opens && self.char_at(r.end).is_some_and(|c| before.and_then(closer) == Some(c));
        self.edit(r, &if between { format!("{first}\n{indent}") } else { first });
        self.place(pos);
        self.commit();
    }

    pub fn delete(&mut self, word: bool, back: bool) {
        if self.many() {
            return self.each(|d| d.delete(word, back));
        }
        let mut r = self.selection();
        if r.is_empty() {
            let p = self.caret;
            r = match (word, back) {
                (true, true) => self.prev_word(p)..p,
                (true, false) => p..self.next_word(p),
                (false, false) => p..self.next(p),
                (false, true) => {
                    let start = self.text.line_to_char(self.line());
                    let col = p - start;
                    let lead = self.spaces && col > 0 && self.text.slice(start..p).chars().all(|c| c == ' ');
                    let open = p.checked_sub(1).and_then(|q| self.char_at(q)).and_then(closer);
                    if lead {
                        p - ((col - 1) % self.tab + 1)..p
                    } else if open.is_some() && open == self.char_at(p) {
                        p - 1..p + 1
                    } else {
                        self.prev(p)..p
                    }
                }
            };
        }
        self.edit(r.clone(), "");
        self.place(r.start);
        self.commit();
    }

    /// The lines the selection touches. One that ends at the start of a line leaves it out.
    pub(crate) fn lines(&self) -> Range<usize> {
        let r = self.selection();
        let (a, mut b) = (self.text.char_to_line(r.start), self.text.char_to_line(r.end));
        if b > a && self.text.line_to_char(b) == r.end {
            b -= 1;
        }
        a..b + 1
    }

    /// Change the start of a line, and keep the caret and selection on their letters.
    fn at_line_start(&mut self, pos: usize, remove: usize, add: &str) {
        self.edit(pos..pos + remove, add);
        let n = add.chars().count();
        for p in [&mut self.caret, &mut self.anchor] {
            if *p > pos || *p == pos && remove == 0 {
                *p = (*p).saturating_sub(remove).max(pos) + n;
            }
        }
    }

    pub fn tab(&mut self) {
        if self.many() {
            return self.each_line(Self::tab);
        }
        let r = self.selection();
        if self.text.char_to_line(r.start) == self.text.char_to_line(r.end) {
            let n = self.tab - self.column(r.start) % self.tab;
            return self.type_text(&if self.spaces { " ".repeat(n) } else { "\t".into() });
        }
        for l in self.lines() {
            if self.line_end(l) > self.text.line_to_char(l) {
                self.at_line_start(self.text.line_to_char(l), 0, &self.unit());
            }
        }
        self.commit();
    }

    pub fn untab(&mut self) {
        for l in self.lines() {
            let lead = self.indent(l);
            let n = if lead.starts_with('\t') { 1 } else { lead.chars().take(self.tab).take_while(|c| *c == ' ').count() };
            self.at_line_start(self.text.line_to_char(l), n, "");
        }
        self.commit();
    }

    pub fn toggle_comment(&mut self) {
        let Some(mark) = self.lang.comment() else { return };
        let with = format!("{mark} ");
        let lines: Vec<usize> = self.lines().filter(|l| !syntax::chars(&self.text, *l).iter().all(|c| c.is_whitespace())).collect();
        let body = |d: &Self, l: usize| d.text.line_to_char(l) + d.indent(l).chars().count();
        let starts = |d: &Self, l: usize, s: &str| {
            let p = body(d, l);
            s.chars().enumerate().all(|(i, c)| d.char_at(p + i) == Some(c))
        };
        let off = lines.iter().all(|l| starts(self, *l, mark));
        let col = lines.iter().map(|l| self.indent(*l).chars().count()).min().unwrap_or(0);
        for l in lines {
            if off {
                let n = if starts(self, l, &with) { with.len() } else { mark.len() };
                self.at_line_start(body(self, l), n, "");
            } else {
                self.at_line_start(self.text.line_to_char(l) + col, 0, &with);
            }
        }
        self.commit();
    }

    pub fn duplicate(&mut self) {
        let lines = self.lines();
        let (a, b) = (self.text.line_to_char(lines.start), self.line_end(lines.end - 1));
        let copy = format!("{}\n", self.text.slice(a..b));
        self.edit(a..a, &copy);
        let n = copy.chars().count();
        (self.caret, self.anchor) = (self.caret + n, self.anchor + n);
        self.commit();
    }

    pub fn delete_lines(&mut self) {
        let lines = self.lines();
        let (mut a, b) = (self.text.line_to_char(lines.start), self.text.line_to_char(lines.end));
        if lines.end == self.text.len_lines() && a > 0 {
            a -= 1; // the last line takes the break before it along
        }
        self.edit(a..b, "");
        self.place(a);
        self.commit();
    }

    pub fn move_lines(&mut self, down: bool) {
        let lines = self.lines();
        if if down { lines.end >= self.text.len_lines() } else { lines.start == 0 } {
            return;
        }
        let (top, mid, last) = if down { (lines.start, lines.end, lines.end) } else { (lines.start - 1, lines.start, lines.end - 1) };
        let (a, m, b) = (self.text.line_to_char(top), self.text.line_to_char(mid), self.line_end(last));
        let (first, second) = (self.text.slice(a..m - 1).to_string(), self.text.slice(m..b).to_string());
        self.edit(a..b, &format!("{second}\n{first}"));
        let by = if down { second.chars().count() + 1 } else { first.chars().count() + 1 };
        for p in [&mut self.caret, &mut self.anchor] {
            *p = if down { *p + by } else { *p - by };
        }
        // a selection that ended after the last line's break
        let len = self.text.len_chars();
        (self.caret, self.anchor) = (self.caret.min(len), self.anchor.min(len));
        self.commit();
    }

    pub fn undo(&mut self) -> bool {
        self.commit();
        let Some(s) = self.undo.pop() else { return false };
        for e in s.edits.iter().rev() {
            self.put(e.at, &e.added, &e.removed);
        }
        self.restack();
        (self.caret, self.anchor) = s.before;
        self.extra = s.extra.0.clone();
        self.reveal(self.line());
        self.redo.push(s);
        self.goal = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        self.commit();
        let Some(s) = self.redo.pop() else { return false };
        for e in &s.edits {
            self.put(e.at, &e.removed, &e.added);
        }
        self.restack();
        (self.caret, self.anchor) = s.after;
        self.extra = s.extra.1.clone();
        self.reveal(self.line());
        self.undo.push(s);
        self.goal = None;
        true
    }

    fn put(&mut self, at: usize, old: &str, new: &str) {
        self.extra.clear();
        self.shift_folds(&(at..at + old.chars().count()), new);
        let first = self.text.char_to_line(at);
        self.cache.invalidate(first);
        self.text.remove(at..at + old.chars().count());
        self.text.insert(at, new);
        self.shift(at, old.chars().count(), new.chars().count());
        self.rewrap(first, old.matches('\n').count() + 1, new.matches('\n').count() + 1);
        self.version += 1;
    }
}

pub(crate) fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // write through symlinks, so dotfiles stay links
    let real = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let write = |f: &mut File| f.write_all(bytes).and_then(|()| f.sync_all());
    let in_place = || File::create(&real).and_then(|mut f| write(&mut f));
    let old = fs::metadata(&real).ok();
    let (Some(dir), Some(name)) = (real.parent(), real.file_name()) else { return in_place() };
    let temp = dir.join(format!(".{}.{}.tmp", name.to_string_lossy(), std::process::id()));
    let Ok(mut f) = File::options().write(true).create_new(true).open(&temp) else { return in_place() };
    // a new file would lose another owner or other hard links
    let ours = f.metadata()?;
    if old.as_ref().is_some_and(|o| o.nlink() > 1 || o.uid() != ours.uid() || o.gid() != ours.gid()) {
        fs::remove_file(&temp)?;
        return in_place();
    }
    // a read-only file should stay that way
    let done = match &old {
        Some(o) => File::options().write(true).open(&real).and_then(|_| f.set_permissions(o.permissions())),
        None => Ok(()),
    }
    .and_then(|()| write(&mut f))
    .and_then(|()| fs::rename(&temp, &real));
    if done.is_err() {
        let _ = fs::remove_file(&temp);
    }
    done
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    fn doc(s: &str) -> Doc {
        let mut d = Doc::new(4, true);
        d.text = Rope::from_str(s);
        d
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("flamenco-edit-{}-{name}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn undo_goes_by_words_and_tracks_saved() {
        let mut d = doc("");
        for c in "one two".chars() {
            d.type_text(&c.to_string());
        }
        assert!(d.dirty());
        d.undo();
        assert_eq!(d.text, "one");
        d.undo();
        assert_eq!(d.text, "");
        assert!(!d.dirty());
        d.redo();
        d.redo();
        assert_eq!((d.text.to_string().as_str(), d.caret), ("one two", 7));
    }

    #[test]
    fn pairs() {
        let mut d = doc("");
        d.type_text("(");
        d.type_text(")");
        assert_eq!((d.text.to_string().as_str(), d.caret), ("()", 2));
        d.go(1, false);
        d.newline();
        assert_eq!((d.text.to_string().as_str(), d.caret), ("(\n    \n)", 6));
        let mut d = doc("[]");
        d.go(1, false);
        d.delete(false, true);
        assert_eq!(d.text, "");
        let mut d = doc("don");
        d.go(3, false);
        d.type_text("'");
        assert_eq!(d.text, "don'");
        let mut d = doc("ab");
        d.go(2, true);
        d.type_text("(");
        assert_eq!((d.text.to_string().as_str(), d.selected().as_str()), ("(ab)", "ab"));
    }

    #[test]
    fn lines_move_copy_and_go() {
        let mut d = doc("a\nb\nc");
        d.go(2, false);
        d.move_lines(true);
        assert_eq!((d.text.to_string().as_str(), d.caret), ("a\nc\nb", 4));
        d.move_lines(false);
        d.move_lines(false);
        assert_eq!((d.text.to_string().as_str(), d.caret), ("b\na\nc", 0));
        d.duplicate();
        assert_eq!(d.text, "b\nb\na\nc");
        d.go(6, false);
        d.delete_lines();
        assert_eq!(d.text, "b\nb\na");
        while d.undo() {}
        assert_eq!(d.text, "a\nb\nc");
    }

    #[test]
    fn indents_and_comments() {
        let mut d = doc("a\n\nb\n");
        d.lang = syntax::detect("x.rs", "");
        d.go(5, true);
        d.tab();
        assert_eq!(d.text, "    a\n\n    b\n");
        d.toggle_comment();
        assert_eq!(d.text, "    // a\n\n    // b\n");
        d.toggle_comment();
        d.untab();
        assert_eq!(d.text, "a\n\nb\n");
    }

    #[test]
    fn moves_by_what_is_seen() {
        let mut d = doc("e\u{301}\tx\n漢字");
        assert_eq!((d.next(0), d.prev(2)), (2, 0));
        assert_eq!((d.column(3), d.column(6)), (4, 2));
        d.go(4, false);
        d.vertical(1, false);
        assert_eq!(d.caret, 7);
        d.vertical(-1, false);
        assert_eq!(d.caret, 4, "up returns to the same column");
    }

    #[test]
    fn folds() {
        let mut d = doc("block\n  one\n\n  two\nend\nlast");
        assert!(d.foldable(0) && !d.foldable(1) && !d.foldable(4));
        assert!(d.toggle_fold());
        assert_eq!((d.row_count(), d.line_at(1)), (3, (4, 0)));
        d.flow(20);
        d.vertical(1, false);
        assert_eq!(d.line(), 4);
        d.insert("x\ny");
        assert_eq!((d.row_count(), d.folds.clone()), (4, vec![1..4]), "changes elsewhere leave it folded");
        d.go(0, false);
        d.insert("new\n");
        assert!(d.folds.is_empty(), "the line above it was cut in two");
        d.undo();
        d.go(9, false);
        assert!(d.toggle_fold(), "from inside the block");
        assert_eq!((d.caret, d.folds.clone()), (5, vec![1..4]));
        d.go(0, false);
        d.type_text("a");
        assert_eq!(d.folds, [1..4]);
        d.go(8, false);
        assert!(d.folds.is_empty(), "going there opens it");
        d.fold_all();
        assert_eq!(d.folds, [1..4]);
    }

    #[test]
    fn many_carets() {
        let mut d = doc("a\nb\nc");
        d.go(1, false);
        d.add_caret(true);
        d.add_caret(true);
        d.type_text("\u{3c0}");
        d.type_text("x");
        assert_eq!(d.text, "a\u{3c0}x\nb\u{3c0}x\nc\u{3c0}x");
        d.undo();
        assert_eq!((d.text.to_string().as_str(), d.extra.len()), ("a\nb\nc", 2), "typing undoes as one, and they stay");
        d.each(|d| d.home(true));
        assert_eq!(d.copied(), "a\nb\nc");
        d.type_text("(");
        assert_eq!(d.text, "(a)\n(b)\n(c)");
        d.each(|d| d.end(false));
        d.newline();
        d.paste("1\n2\n3");
        assert_eq!(d.text, "(a)\n1\n(b)\n2\n(c)\n3");
        d.each(|d| d.go(0, false));
        assert!(d.extra.is_empty(), "met at the start");
    }

    #[test]
    fn copies_and_clicks() {
        let mut d = doc("one two one one");
        d.go(1, false);
        assert!(d.select_copy() && d.select_copy() && d.select_copy());
        assert!(!d.select_copy());
        d.insert("1");
        assert_eq!(d.text, "1 two 1 1");
        d.go(0, false);
        d.caret_at(2);
        d.caret_at(6);
        d.caret_at(2);
        assert_eq!((d.caret, d.extra.len()), (6, 1));
        d.delete(false, false);
        assert_eq!(d.text, " two  1");
        let mut d = doc("a\n  b\nc");
        d.go(0, false);
        d.caret_at(4);
        d.each_line(Doc::duplicate);
        assert_eq!(d.text, "a\na\n  b\n  b\nc");
    }

    #[test]
    fn folds_and_carets_survive_any_edit() {
        let mut seed = 11u32;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 8) as usize % n
        };
        let start = "fn a() {\n    if b {\n        c();\n\n    }\n    d();\n}\nfn e() {\n    f\n}";
        for wrap in [0, 12] {
            let mut d = doc(start);
            d.flow(wrap);
            for _ in 0..3000 {
                let len = d.text.len_chars();
                match next(16) {
                    0 => d.go(next(len + 1), false),
                    1 => d.caret_at(next(len + 1)),
                    2 => d.add_caret(next(2) == 0),
                    3 => drop(d.toggle_fold()),
                    4 => d.fold_all(),
                    5 => d.newline(),
                    6 => d.type_text("("),
                    7 => d.delete(next(2) == 0, true),
                    8 => d.delete(false, false),
                    9 => d.each(|d| d.vertical(1, true)),
                    10 => d.each(|d| d.end(false)),
                    11 => drop(d.undo()),
                    12 => drop(d.redo()),
                    13 => drop(d.select_copy()),
                    14 => d.each_line(Doc::duplicate),
                    _ => d.paste("x\ny"),
                }
                if d.text.len_chars() > 3000 {
                    while d.undo() {}
                }
                let (rows, tops) = (d.rows.clone(), d.tops.clone());
                assert!(rows.is_empty() || rows.len() == d.text.len_lines());
                d.layout_rows();
                assert_eq!(rows, d.rows);
                assert!(rows.is_empty() || tops == d.tops);
                assert!(!d.hidden(d.line()));
                assert!(d.carets().iter().all(|c| c.at.max(c.anchor) <= d.text.len_chars()));
                assert!(d.carets().windows(2).all(|w| w[0].at < w[1].at));
                d.spot(d.caret);
            }
            while d.undo() {}
            assert_eq!(d.text, start);
        }
    }

    #[test]
    fn wraps_at_words() {
        let mut d = doc("  one two three\nx\nabcdefghijklmnop");
        assert!(d.flow(10) && !d.flow(10));
        assert_eq!(d.rows_in(0), [Row { start: 0, col: 0, hang: 0 }, Row { start: 10, col: 10, hang: 2 }]);
        assert_eq!((d.row_count(), d.row_of(1), d.line_at(3)), (5, 2, (2, 0)));
        assert_eq!(d.spot(10), (1, 2));
        assert_eq!(d.at_spot(0, 99.0), 9, "the end of a row stays in that row");
        d.go(4, false);
        d.vertical(1, false);
        assert_eq!(d.caret, 12, "down goes by rows");
        d.home(false);
        assert_eq!(d.caret, 10);
        d.home(false);
        assert_eq!(d.caret, 2);
        d.end(false);
        assert_eq!(d.caret, 9);
        d.end(false);
        assert_eq!(d.caret, 15);
    }

    #[test]
    fn wrapping_survives_any_edit() {
        // a small fixed random sequence, so a failure can be repeated
        let mut seed = 7u32;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 8) as usize % n
        };
        let mut d = doc("fn main() {\n\tlet a = \"some words here\";\n}\n\u{6f22}\u{5b57} e\u{301}nd");
        d.flow(9);
        for _ in 0..1500 {
            let len = d.text.len_chars();
            d.go(next(len + 1), false);
            match next(9) {
                0 => d.newline(),
                1 => d.insert("two\nlines of text "),
                2 => {
                    d.go(next(len + 1), true);
                    d.delete(false, true);
                }
                3 => d.move_lines(true),
                4 => d.duplicate(),
                5 | 6 => {
                    d.undo();
                }
                7 => {
                    d.redo();
                }
                _ => d.type_text("w"),
            }
            let mut fresh = doc(&d.text.to_string());
            fresh.flow(9);
            assert_eq!((&d.rows, &d.tops), (&fresh.rows, &fresh.tops));
            let p = next(d.text.len_chars() + 1);
            if d.text.get_char(p).is_none_or(|c| !joins(c)) {
                let (row, cell) = d.spot(p);
                assert_eq!(d.at_spot(row, cell as f32), p);
            }
        }
    }

    #[test]
    fn brackets_match() {
        let mut d = doc("f(a[1], (b))");
        d.go(1, false);
        assert_eq!(d.brackets(), Some((1, 11)));
        d.go(12, false);
        assert_eq!(d.brackets(), Some((11, 1)));
    }

    #[test]
    fn files_come_back_byte_for_byte() {
        let dir = dir("bytes");
        for bytes in [
            &b"a\r\nb\r\n"[..],
            b"a\r\nb\n",
            b"\xef\xbb\xbfhi\n",
            b"\xff\xfeh\0\n\0",
            b"\xfe\xff\0h\0\n",
            b"caf\xe9\n",
            b"no newline",
            b"",
        ] {
            let p = dir.join("f.txt");
            fs::write(&p, bytes).unwrap();
            let mut d = Doc::load(&p, 4, true).unwrap();
            assert_eq!(d.save(&p, false), Ok(None));
            assert_eq!(fs::read(&p).unwrap(), bytes);
        }
        fs::write(dir.join("b"), b"\x7fELF\0").unwrap();
        assert!(Doc::load(&dir.join("b"), 4, true).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saving_keeps_links_modes_and_read_only_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = dir("links");
        let (real, link) = (dir.join("real.sh"), dir.join("link.sh"));
        fs::write(&real, "x").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o750)).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut d = Doc::load(&link, 4, true).unwrap();
        d.type_text("y");
        d.save(&link, false).unwrap();
        assert!(!d.dirty() && !d.changed_on_disk());
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "yx");
        assert_eq!(fs::metadata(&real).unwrap().mode() & 0o777, 0o750);
        fs::set_permissions(&real, fs::Permissions::from_mode(0o440)).unwrap();
        d.type_text("z");
        assert!(d.save(&link, false).is_err());
        assert!(d.dirty());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "no temporary files left");
        fs::remove_dir_all(dir).unwrap();
    }
}
