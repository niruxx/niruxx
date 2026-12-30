//! What was open, with its unsaved text: to go on after quitting, or after a crash.
//! The main window's is `session.json`. Others keep `window-PID.json` only while they run.

use crate::config;
use crate::document::{Doc, Encoding};
use crate::files;
use crate::recent;
use crate::syntax;
use ropey::Rope;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Page {
    /// as a file:// address, so any name survives
    pub file: Option<String>,
    /// only if it isn't saved
    pub text: Option<String>,
    #[serde(skip)]
    rope: Option<Rope>,
    pub caret: usize,
    pub anchor: usize,
    /// the line at the top of the window
    pub top: usize,
    pub lang: String,
    pub encoding: String,
    pub crlf: bool,
    pub tab: usize,
    pub spaces: bool,
    pub bookmarks: Vec<usize>,
    /// the file's time stamp when it was read
    stamp: Option<(u64, u32)>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Session {
    pid: u32,
    pub pages: Vec<Page>,
    pub current: usize,
    pub root: Option<String>,
}

impl Page {
    pub fn new(d: &Doc, top: usize) -> Self {
        let stamp = d.stamp.and_then(|s| s.duration_since(UNIX_EPOCH).ok()).map(|t| (t.as_secs(), t.subsec_nanos()));
        Self {
            file: d.path.as_deref().map(files::to_uri),
            text: None,
            rope: d.dirty().then(|| d.text.clone()), // shares its memory with the document
            caret: d.caret,
            anchor: d.anchor,
            top,
            lang: d.lang.name.into(),
            encoding: d.encoding.name().into(),
            crlf: d.crlf,
            tab: d.tab,
            spaces: d.spaces,
            bookmarks: d.bookmarks.clone(),
            stamp,
        }
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.file.as_deref().and_then(files::from_uri)
    }

    /// None if there's nothing left to open: a saved file that's gone.
    pub fn open(&self) -> Option<Doc> {
        let path = self.path();
        let mut d = match &path {
            Some(p) if self.text.is_none() && !p.is_file() => return None,
            // unsaved text is kept even if its file can't be read any more
            Some(p) => Doc::load(p, self.tab, self.spaces).ok().or_else(|| self.text.is_some().then(|| Doc::new(self.tab, self.spaces)))?,
            None => Doc::new(self.tab, self.spaces),
        };
        if let Some(text) = &self.text {
            let stamp = self.stamp.map(|(s, n)| UNIX_EPOCH + Duration::new(s, n));
            d.restore(text, stamp, Encoding::named(&self.encoding).unwrap_or(Encoding::Utf8), self.crlf);
        }
        if let Some(l) = syntax::named(&self.lang) {
            d.set_lang(l);
        }
        if self.tab > 0 {
            d.set_indent(self.tab, self.spaces);
        }
        let len = d.text.len_chars();
        d.bookmarks = self.bookmarks.iter().map(|b| (*b).min(len)).collect();
        d.go(self.anchor, false);
        d.go(self.caret, true);
        Some(d)
    }
}

impl Session {
    pub fn new(pages: Vec<Page>, current: usize, root: &Path) -> Self {
        Self { pid: std::process::id(), pages, current, root: Some(files::to_uri(root)) }
    }

    pub fn write(mut self, to: &Path) -> std::io::Result<()> {
        for p in &mut self.pages {
            p.text = p.rope.take().map(|r| r.to_string());
        }
        recent::replace(to, &serde_json::to_vec(&self)?)
    }

    pub fn read(from: &Path) -> Option<Self> {
        let bytes = std::fs::read(from).ok()?;
        match serde_json::from_slice(&bytes) {
            Ok(s) => Some(s),
            Err(e) => {
                // someone's text may be in there: put it aside, don't write over it
                let mut aside = from.as_os_str().to_owned();
                aside.push(".damaged");
                eprintln!("flamenco-edit: {}: {e}. It was renamed.", from.display());
                let _ = std::fs::rename(from, aside);
                None
            }
        }
    }

    /// Is the window that wrote this still open?
    fn alive(&self) -> bool {
        let name = std::fs::read_to_string(format!("/proc/{}/comm", self.pid)).unwrap_or_default();
        self.pid != std::process::id() && name.trim() == "flamenco-edit"
    }
}

/// Writes the session as it changes, and knows which file is this window's.
pub struct Keeper {
    pub file: PathBuf,
    /// this window's session is the one that comes back
    pub main: bool,
    busy: Option<JoinHandle<bool>>,
    last: Option<Session>,
    /// left by windows that crashed, and opened here
    adopted: Vec<PathBuf>,
}

impl Keeper {
    /// The keeper for this window, and what to open.
    pub fn start(main: bool, restore: bool, adopt: Option<PathBuf>) -> (Self, Vec<Session>) {
        let dir = config::state_dir();
        let shared = dir.join("session.json");
        let old = main.then(|| Session::read(&shared)).flatten();
        let first = main;
        let main = main && restore && !old.as_ref().is_some_and(Session::alive);
        let mut found: Vec<Session> = old.filter(|_| main).into_iter().collect();
        let mut adopted: Vec<PathBuf> = adopt.into_iter().collect();
        found.extend(adopted.iter().filter_map(|p| Session::read(p)));
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten().filter(|_| first) {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.starts_with("window-") || !name.ends_with(".json") {
                continue;
            }
            if let Some(mut s) = Session::read(&e.path()).filter(|s| !s.alive()) {
                s.pages.retain(|p| p.text.is_some());
                found.push(s);
                adopted.push(e.path());
            }
        }
        let file = if main { shared } else { dir.join(format!("window-{}.json", std::process::id())) };
        (Self { file, main, busy: None, last: None, adopted }, found)
    }

    /// A file that hands a page to a new window.
    pub fn parcel(&self) -> PathBuf {
        let n = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_nanos());
        config::state_dir().join(format!("window-{}-{n}.json", std::process::id()))
    }

    /// Write in the background, if something changed. Never two at once.
    pub fn keep(&mut self, now: Session) {
        if self.busy.as_ref().is_some_and(|b| !b.is_finished()) || self.last.as_ref() == Some(&now) {
            return;
        }
        if self.busy.take().is_some_and(|b| !b.join().unwrap_or(false)) {
            self.last = None; // the last try failed, so this one counts whatever is in it
        }
        self.last = Some(now.clone());
        let (file, adopted) = (self.file.clone(), std::mem::take(&mut self.adopted));
        self.busy = Some(std::thread::spawn(move || {
            let done = now.write(&file).is_ok();
            // what was in these is safe in the new file
            for p in adopted.iter().filter(|_| done) {
                let _ = std::fs::remove_file(p);
            }
            done
        }));
    }

    /// The last word, before closing.
    pub fn finish(&mut self, now: Option<Session>) -> std::io::Result<()> {
        if let Some(b) = self.busy.take() {
            let _ = b.join();
        }
        match now {
            Some(s) => s.write(&self.file)?,
            None => match std::fs::remove_file(&self.file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            },
        }
        for p in self.adopted.drain(..) {
            let _ = std::fs::remove_file(p);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comes_back_with_unsaved_text() {
        let dir = std::env::temp_dir().join(format!("flamenco-edit-session-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, store) = (dir.join("a é.py"), dir.join("s.json"));
        std::fs::write(&file, "one\r\ntwo\r\n").unwrap();
        let mut d = Doc::load(&file, 4, true).unwrap();
        d.go(4, false);
        d.toggle_bookmark();
        d.type_text("x");
        let mut note = Doc::new(4, true);
        note.type_text("never saved");
        let clean = Doc::load(&file, 4, true).unwrap();
        let s = Session::new(vec![Page::new(&d, 1), Page::new(&note, 0), Page::new(&clean, 0)], 1, &dir);
        s.write(&store).unwrap();
        let s = Session::read(&store).unwrap();
        assert_eq!((s.current, s.pages.len(), s.pages[2].text.is_none()), (1, 3, true));
        let mut back = s.pages[0].open().unwrap();
        assert_eq!((back.text.to_string().as_str(), back.caret, back.crlf), ("one\nxtwo\n", 5, true));
        assert!(back.dirty() && !back.changed_on_disk());
        assert_eq!(back.marked_lines(), [1]);
        back.undo();
        assert_eq!(back.text, "one\ntwo\n", "undo leads to what's on disk");
        assert_eq!(s.pages[1].open().unwrap().text, "never saved");
        // gone from disk: only the unsaved one is left
        std::fs::remove_file(&file).unwrap();
        assert_eq!(s.pages[0].open().unwrap().text, "one\nxtwo\n");
        assert!(s.pages[2].open().is_none());
        std::fs::write(&store, "{").unwrap();
        assert!(Session::read(&store).is_none() && dir.join("s.json.damaged").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
