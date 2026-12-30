//! What the window knows and does. How it looks is in draw.rs; Wayland is in app.rs.

use crate::{access, actions};
use crate::anim::Anim;
use crate::apps::{self, App};
use crate::bus::Ask;
use crate::config::{self, Column, Config, Server, Session, Sort, View, Views};
use crate::field::Field;
use crate::lang::{mark, tr};
use crate::loc::{self, Loc};
use crate::ops::{self, Choice, Event, Question, Undo, Way};
use crate::places::{self, Drive, Found, Place};
use crate::preview::{Part, Preview};
use crate::render::{Picture, Rect};
use crate::search::{self, Filter, What, When, WHATS, WHENS};
use crate::theme::{self, Theme};
use crate::thumbs::{self, Thumbs};
use crate::util;
use crate::vfs::{self, Entry, Fail, Login, Res, Vfs};
use crate::{trf, trn};
use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;
const MIDDLE: u32 = 0x112;
const BACK: u32 = 0x113;
const FORWARD: u32 = 0x114;
const SIDE_BACK: u32 = 0x116;
const SIDE_FORWARD: u32 = 0x115;

/// From worker threads to the window.
pub enum Msg {
    Job(Event),
    Listed { tab: u64, turn: u64, result: Res<Vec<Entry>>, space: Option<(u64, u64)> },
    Counts { tab: u64, turn: u64, counts: Vec<(Loc, u32)> },
    Found { tab: u64, search: u64, items: Vec<Entry>, done: bool },
    Drives(Vec<Drive>),
    Shares(u64, u64, Vec<Entry>),
    Servers(Vec<Found>),
    Thumb(u64, Option<Picture>),
    /// something in this folder changed
    Disk(PathBuf),
    Measured { id: u64, sum: (u64, u64, u64), done: bool },
    Theme(Box<Theme>),
    Notice(Result<String, String>),
    Mounted(PathBuf),
    AdminFile(PathBuf),
    Apps(Vec<App>),
    Paste { items: Vec<Loc>, cut: bool },
    PasteText(String),
    Keyring { host: String, login: Option<Login>, then: Loc },
    /// what's in a folder opened inside the list
    Branch { tab: u64, at: Loc, result: Res<Vec<Entry>> },
    Preview { turn: u64, part: Part },
    /// another program wants something
    Ask(Ask),
    /// a screen reader wants something
    Access(accesskit::ActionRequest),
}
pub type Tx = Arc<dyn Fn(Msg) + Send + Sync>;

/// From the interface to whoever owns the window.
#[derive(Debug, PartialEq)]
pub enum Request {
    CopyFiles { items: Vec<Loc>, cut: bool },
    CopyText(String),
    ClearClipboard,
    PasteFiles,
    PasteText,
    Drag(Vec<Loc>),
    Close,
    Minimize,
    Maximize,
    Fullscreen,
    Move,
    Menu,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cursor {
    Default,
    Pointer,
    Text,
    /// between two columns
    Resize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Choose,
    Options,
    Filter(usize),
    Choice(usize,String),
    Open,
    OpenTab,
    OpenWith,
    OpenIn(usize),
    Cut,
    Copy,
    Paste,
    CopyPath,
    Rename,
    NewDocument,
    Template(PathBuf),
    Scripts,
    Script(PathBuf),
    Admin(Loc, bool),
    UnlockArchive,
    Trash,
    Delete,
    Restore,
    EmptyTrash,
    NewFolder,
    NewFile,
    Link,
    Extract,
    Compress,
    Properties,
    Terminal,
    Bookmark,
    Label(Loc),
    MountLocked(String),
    Unbookmark(Loc),
    SelectAll,
    Hidden,
    FoldersFirst,
    SortBy(Sort),
    Reverse,
    Grid(bool),
    Zoom(i32),
    Refresh,
    Undo,
    Redo,
    Connect,
    Disconnect(String),
    Forget(String),
    Eject(String, bool),
    Mount(String),
    Sidebar,
    Search,
    EditPath,
    NewTab,
    CloseTab,
    NewWindow,
    Shortcuts,
    ShellSettings,
    Fullscreen,
    Quit,
    GoTab(Loc),
    Preview,
    /// go to the folder it's in
    Reveal,
    Star(bool),
    ForgetRecent,
    Settings,
    /// all folders like this one
    ViewEverywhere,
    /// the menu of columns, and one of them
    Columns,
    Column(Sort),
    When(When),
    What(What),
    Dates,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// takes the click and does nothing
    Nothing,
    Do(Cmd),
    Go(Loc),
    BookmarkArea,
    Back,
    Forward,
    Up,
    Item(usize),
    /// the space around the items
    Empty,
    SortBy(Sort),
    Tab(usize),
    CloseTab(usize),
    MainMenu,
    ClearSearch,
    DeepSearch,
    TitleBar,
    Minimize,
    Maximize,
    Close,
    Scroll,
    Dismiss,
    Accept,
    Field(usize),
    Check(usize),
    Pick(usize),
    Mode(u32),
    Answer(Choice),
    CancelJob(u64),
    /// the button on the message at the bottom
    Toast,
    /// in the field a name is edited in
    Name,
    /// open or close a folder inside the list
    Twist(usize),
    Header,
    Resize(Sort),
    WhenMenu,
    WhatMenu,
    InText,
    Setting(usize),
    ClosePreview,
    Play,
    Seek,
}

pub struct Hit {
    pub rect: Rect,
    pub radius: f32,
    pub id: u64,
    pub act: Act,
    pub cursor: Cursor,
    /// for screen readers, where the act alone doesn't say it
    pub label: String,
}

pub fn id(t: impl Hash) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    t.hash(&mut h);
    h.finish()
}

static NEXT: AtomicU64 = AtomicU64::new(1);
pub fn next() -> u64 {
    NEXT.fetch_add(1, Relaxed)
}

/// Where items are, from the last time they were drawn, in the scrolled area.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Layout {
    pub grid: bool,
    pub cols: usize,
    pub w: f32,
    pub h: f32,
    pub top: f32,
    pub view: Rect,
}

impl Layout {
    pub fn cell(&self, i: usize) -> Rect {
        let c = self.cols.max(1);
        Rect::new((i % c) as f32 * self.w, self.top + (i / c) as f32 * self.h, self.w, self.h)
    }
    pub fn height(&self, n: usize) -> f32 {
        self.top * 2.0 + n.div_ceil(self.cols.max(1)) as f32 * self.h
    }
}

pub struct Tab {
    pub id: u64,
    pub loc: Loc,
    back: Vec<Loc>,
    forward: Vec<Loc>,
    /// everything in the folder
    all: Vec<Entry>,
    /// what's shown, in order
    pub items: Arc<Vec<Entry>>,
    pub selected: HashSet<Loc>,
    /// where the keyboard is, and where a Shift selection starts
    pub at: Option<usize>,
    anchor: usize,
    pub scroll: Anim,
    pub layout: Layout,
    /// the listing being waited for, since when
    turn: u64,
    pub waiting: Option<Instant>,
    pub fail: Option<Fail>,
    pub space: Option<(u64, u64)>,
    pub view: View,
    pub query: Field,
    pub deep: bool,
    pub filter: Filter,
    pub searching: bool,
    search: u64,
    stop: Arc<AtomicBool>,
    found: Vec<Entry>,
    /// select these when they show up: new and pasted things
    expect: Vec<Loc>,
    /// folders opened inside the list, and what's in them
    pub open: HashSet<Loc>,
    branches: HashMap<Loc, Vec<Entry>>,
    /// from the last session, and not looked at yet
    asleep: bool,
    // animation: when it appeared and from which side; where items were before a change
    pub entered: Instant,
    pub from: f32,
    pub flow: Anim,
    pub before: HashMap<u64, (f32, f32)>,
    pub places: HashMap<u64, (f32, f32)>,
}

impl Tab {
    fn new(loc: Loc) -> Self {
        Self {
            id: next(),
            loc,
            back: Vec::new(),
            forward: Vec::new(),
            all: Vec::new(),
            items: Default::default(),
            selected: HashSet::new(),
            at: None,
            anchor: 0,
            scroll: Anim::new(0.0),
            layout: Layout::default(),
            turn: 0,
            waiting: None,
            fail: None,
            space: None,
            view: View::default(),
            query: Field::default(),
            deep: false,
            filter: Filter::default(),
            searching: false,
            search: 0,
            stop: Default::default(),
            found: Vec::new(),
            expect: Vec::new(),
            open: HashSet::new(),
            branches: HashMap::new(),
            asleep: false,
            entered: Instant::now(),
            from: 0.0,
            flow: Anim::new(1.0),
            before: HashMap::new(),
            places: HashMap::new(),
        }
    }
    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }
    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }
    /// Only some things are shown.
    pub fn seeking(&self) -> bool {
        !self.query.text.trim().is_empty() || self.filter.on()
    }
    /// The results come from the folders inside, too.
    pub fn digging(&self) -> bool {
        self.deep && self.seeking() && self.loc.holds_files()
    }
    /// Folders can be opened inside the list.
    pub fn tree(&self) -> bool {
        !self.view.grid && !self.seeking() && self.loc.holds_files()
    }
}

pub struct JobView {
    pub id: u64,
    pub title: String,
    pub icon: &'static str,
    pub detail: String,
    pub progress: Anim,
    /// no telling how far along it is
    pub vague: bool,
    pub started: Instant,
    pub cancel: Arc<AtomicBool>,
    /// when it ended
    pub ended: Option<Instant>,
    pub show: Anim,
}

fn should_notify(icon: &str, elapsed: Duration, focused: bool, cancelled: bool) -> bool {
    !focused && !cancelled && elapsed >= Duration::from_secs(5) && matches!(icon, "file_copy" | "drive_file_move" | "unarchive")
}

pub struct Toast {
    pub text: String,
    pub error: bool,
    /// Undo or Redo
    pub button: Option<Cmd>,
    pub until: Instant,
    pub show: Anim,
}

pub struct MenuItem {
    pub icon: &'static str,
    pub label: String,
    pub hint: &'static str,
    pub cmd: Option<Cmd>,
    pub on: Option<bool>,
    pub danger: bool,
}

pub struct Menu {
    pub items: Vec<MenuItem>,
    pub at: (f32, f32),
    pub sel: Option<usize>,
    pub show: Anim,
}

pub enum Kind {
    SaveAs(Loc),
    Overwrite(Loc),
    NewFolder(Loc),
    NewFile(Loc),
    Template(Loc, PathBuf),
    Batch(Vec<Entry>, String),
    Unlock(Vec<PathBuf>),
    Luks(String),
    Label(Loc),
    Ownership(PathBuf, u32, String),
    Compress(Vec<PathBuf>, usize),
    /// a server, or where on it to go afterwards
    Connect(Option<Loc>),
    Delete(Vec<Loc>),
    Empty,
    Properties { entries: Vec<Entry>, sum: (u64, u64, u64), done: bool, id: u64, stop: Arc<AtomicBool>, lines: Vec<(String, String)>, mode: Option<u32> },
    OpenWith { files: Vec<PathBuf>, mime: String, shown: Vec<App> },
    Conflict(Question),
    Shortcuts,
    Settings,
    /// from and to, for a search
    Dates,
}

pub struct Dialog {
    pub kind: Kind,
    pub fields: Vec<(&'static str, Field, bool)>,
    pub focus: usize,
    pub check: Option<(&'static str, bool)>,
    pub error: Option<String>,
    pub scroll: f32,
    pub show: Anim,
    /// shakes its head at a wrong answer
    pub shake: Option<Instant>,
}

/// A name being edited where it stands.
pub struct Rename {
    pub entry: Entry,
    pub field: Field,
    pub error: Option<&'static str>,
    pub shake: Option<Instant>,
}

pub const FORMATS: [&str; 4] = [".zip", ".tar.zst", ".tar.xz", ".7z"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Focus {
    Files,
    Path,
    Search,
    /// editing an item's name
    Name,
}

pub struct Press {
    pub act: Act,
    pub id: u64,
    pub at: (f32, f32),
    /// the item was already selected, so a plain click narrows the selection on release
    narrow: bool,
    moved: bool,
}

pub struct Band {
    /// in the scrolled area
    pub from: (f32, f32),
    base: HashSet<Loc>,
}

pub struct Ripple {
    pub rect: Rect,
    pub radius: f32,
    pub at: (f32, f32),
    pub start: Instant,
    pub dark: bool,
}

/// A drag of files over the window, ours or another app's.
pub enum Destination {
    Folder(Loc),
    Bookmarks,
}

pub struct Over {
    pub target: Option<(u64, Destination)>,
    since: Instant,
}

pub struct Ui {
    pub chooser: Option<crate::chooser::Chooser>,
    pub theme: Theme,
    old_theme: Theme,
    new_theme: Theme,
    fade: Anim,
    stamp: Option<std::time::SystemTime>,
    pub config: Config,
    saved: Config,
    pub tx: Tx,
    jobs_tx: ops::Tx,
    pub requests: Vec<Request>,
    pub dirty: bool,
    pub focused: bool,
    pub maximized: bool,
    pub round: bool,
    pub outline: bool,

    pub standard: Vec<Place>,
    pub bookmarks: Vec<Place>,
    pub drives: Vec<Drive>,
    pub found: Vec<Found>,
    apps: Vec<App>,
    last_apps: Vec<App>,

    pub tabs: Vec<Tab>,
    pub tab: usize,
    pub focus: Focus,
    pub path: Field,
    typed: (String, Instant),
    pub cut: HashSet<Loc>,
    undo: Vec<Undo>,
    redo: Vec<Undo>,
    pub stars: Vec<(Loc, bool)>,
    views: Views,
    /// not in the file yet
    new_views: Vec<(Loc, Option<View>)>,
    session: Session,
    save_at: Option<Instant>,

    pub rename: Option<Rename>,
    /// a second, slow click on a name: edit it, unless something else happens first
    slow: Option<(Loc, Instant)>,
    /// where the names were drawn
    pub names: Vec<(usize, Rect)>,
    /// a column being resized: its width and where the pointer was
    resize: Option<(f32, f32)>,
    pub preview: Option<Preview>,
    pub old_preview: Option<Preview>,
    /// the bar to click on for another moment
    pub seek: Rect,

    /// what an input method is still putting together
    pub preedit: String,
    /// where text goes in, if somewhere
    pub caret: Option<Rect>,
    /// a screen reader is there: collect names and texts for it
    pub reading: bool,
    pub read: Vec<String>,

    pub hits: Vec<Hit>,
    /// what the pointer was over when this frame started
    pub hover: u64,
    pub pointer: Option<(f32, f32)>,
    pub mods: Modifiers,
    pub press: Option<Press>,
    last_click: Option<(u64, Instant)>,
    pub band: Option<Band>,
    pub over: Option<Over>,
    pub dragging: Vec<Loc>,
    pub ripples: Vec<Ripple>,
    pub anims: HashMap<u64, (Anim, u64)>,
    pub frame: u64,
    /// something drawn in the last frame was still on its way
    pub busy: bool,
    pub now: Instant,
    pub blink: Instant,
    pub side: Anim,
    pub side_scroll: f32,

    pub menu: Option<Menu>,
    /// on their way out
    pub old_menu: Option<Menu>,
    pub dialog: Option<Dialog>,
    pub old_dialog: Option<Dialog>,
    questions: Vec<Question>,
    pub jobs: Vec<JobView>,
    pub toast: Option<Toast>,

    thumbs: Thumbs,
    /// None: asked for, or can't be made
    pub pictures: HashMap<u64, Option<Picture>>,
    watcher: Option<notify::RecommendedWatcher>,
    watched: HashSet<PathBuf>,
    changed: HashMap<PathBuf, Instant>,
    poll: Instant,
    drive_poll: Arc<AtomicBool>,
}

fn sort_items(v: &mut [Entry], c: View, folders_first: bool) {
    v.sort_by(|a, b| {
        let by_kind = if folders_first { b.dir.cmp(&a.dir) } else { std::cmp::Ordering::Equal };
        let o = match c.sort {
            Sort::Name => std::cmp::Ordering::Equal,
            Sort::Size => (a.size, a.count).cmp(&(b.size, b.count)),
            Sort::Type => apps::kind(&a.name, a.dir).label.cmp(apps::kind(&b.name, b.dir).label),
            Sort::Modified => b.modified.cmp(&a.modified),
            Sort::Created => b.created.cmp(&a.created),
            Sort::Accessed => b.accessed.cmp(&a.accessed),
            Sort::Permissions => (a.mode & 0o7777).cmp(&(b.mode & 0o7777)),
            Sort::Owner => owner(a.uid).cmp(&owner(b.uid)),
        };
        let o = o.then_with(|| util::natural(&a.name, &b.name));
        by_kind.then(if c.reverse { o.reverse() } else { o })
    });
}

/// What's wrong with a name for a file, if anything.
impl Dialog {
    pub fn preview_name(&self, e: &Entry, i: usize, date: &str) -> String {
        actions::batch_name(&e.name, e.dir, i + 1, &self.fields[0].1.text, &self.fields[1].1.text, &self.fields[2].1.text, date)
    }
}

fn name_problem(name: &str) -> Option<&'static str> {
    Some(match name {
        "" => tr("Give it a name"),
        "." | ".." => tr("That name is reserved"),
        n if n.contains('/') => tr("Names can't contain “/”"),
        n if n.len() > 255 => tr("That name is too long"),
        _ => return None,
    })
}

/// Put what's in opened folders below them.
fn grow(items: Vec<Entry>, t: &Tab, sort: &dyn Fn(&mut [Entry]), hidden: bool, depth: u8, out: &mut Vec<Entry>) {
    for mut e in items {
        e.depth = depth;
        let inside = t.branches.get(&e.loc).filter(|_| e.dir && depth < 60 && t.open.contains(&e.loc));
        out.push(e);
        if let Some(b) = inside {
            let mut b: Vec<Entry> = b.iter().filter(|e| hidden || !e.hidden).cloned().collect();
            sort(&mut b);
            grow(b, t, sort, hidden, depth + 1, out);
        }
    }
}

/// Count what's in these folders, a few at a time.
fn count_in(folders: Vec<Loc>, tab: u64, turn: u64, tx: &Tx) {
    let mut counts = Vec::new();
    for f in folders {
        if let Some(n) = f.local().and_then(|p| std::fs::read_dir(p).ok()) {
            counts.push((f, n.take(100_000).count() as u32));
        }
        if counts.len() == 200 {
            tx(Msg::Counts { tab, turn, counts: std::mem::take(&mut counts) });
        }
    }
    tx(Msg::Counts { tab, turn, counts });
}

impl Ui {
    /// Without places to start at, the tabs of the last session.
    pub fn new(start: Vec<Loc>, tx: Tx) -> Self {
        let config = Config::load();
        let theme = theme::load();
        let t = tx.clone();
        let jobs_tx: ops::Tx = Arc::new(move |e| t(Msg::Job(e)));
        let t = tx.clone();
        let thumbs = Thumbs::new(move |k, p| t(Msg::Thumb(k, p)));
        let t = tx.clone();
        let watcher = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
            let Ok(e) = e else { return };
            if matches!(e.kind, notify::EventKind::Access(_)) {
                return;
            }
            let mut dirs: Vec<PathBuf> = e.paths.iter().filter_map(|p| p.parent().map(Path::to_owned)).collect();
            dirs.dedup();
            dirs.into_iter().for_each(|d| t(Msg::Disk(d)));
        });
        let standard = places::standard();
        let now = Instant::now();
        let mut ui = Self {
            chooser: crate::chooser::REQUEST.get().cloned(),
            old_theme: theme.clone(),
            new_theme: theme.clone(),
            theme,
            fade: Anim::new(1.0),
            stamp: theme::stamp(),
            side: Anim::new(config.sidebar as u8 as f32),
            saved: config.clone(),
            config,
            jobs_tx,
            requests: Vec::new(),
            dirty: true,
            focused: true,
            maximized: false,
            round: true,
            outline: true,
            bookmarks: places::bookmarks(&standard),
            standard,
            drives: Vec::new(),
            found: Vec::new(),
            apps: Vec::new(),
            last_apps: Vec::new(),
            tabs: Vec::new(),
            tab: 0,
            focus: Focus::Files,
            path: Field::default(),
            typed: (String::new(), now),
            cut: HashSet::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            stars: places::stars(),
            views: Views::load(),
            new_views: Vec::new(),
            session: Session::default(),
            save_at: None,
            rename: None,
            slow: None,
            names: Vec::new(),
            resize: None,
            preview: None,
            old_preview: None,
            seek: Rect::default(),
            preedit: String::new(),
            caret: None,
            reading: false,
            read: Vec::new(),
            hits: Vec::new(),
            hover: 0,
            pointer: None,
            mods: Modifiers::default(),
            press: None,
            last_click: None,
            band: None,
            over: None,
            dragging: Vec::new(),
            ripples: Vec::new(),
            anims: HashMap::new(),
            frame: 0,
            busy: false,
            now,
            blink: now,
            side_scroll: 0.0,
            menu: None,
            old_menu: None,
            dialog: None,
            old_dialog: None,
            questions: Vec::new(),
            jobs: Vec::new(),
            toast: None,
            thumbs,
            pictures: HashMap::new(),
            watcher: watcher.map_err(|e| eprintln!("flamenco-files: can't watch folders: {e}")).ok(),
            watched: HashSet::new(),
            changed: HashMap::new(),
            poll: now,
            drive_poll: Default::default(),
            tx,
        };
        let (last, front) = if start.is_empty() && ui.config.restore_tabs { Session::load().places() } else { Default::default() };
        if !last.is_empty() {
            for l in last {
                let mut t = Tab::new(l);
                t.view = ui.view_for(&t.loc);
                // read when it's looked at: a server may be slow, or want a password
                t.asleep = true;
                ui.tabs.push(t);
            }
            ui.tab = front;
        } else {
            for l in if start.is_empty() { vec![Loc::Local(loc::home())] } else { start } {
                ui.open_tab(l);
            }
            ui.tab = 0;
        }
        ui.session = ui.session_now();
        ui.poll_drives();
        let t = ui.tx.clone();
        places::discover(move |f| t(Msg::Servers(f)));
        let t = ui.tx.clone();
        std::thread::spawn(move || t(Msg::Apps(apps::all())));
        ui
    }

    pub fn cur(&self) -> &Tab {
        &self.tabs[self.tab]
    }
    fn cur_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.tab]
    }
    pub fn title(&self) -> String {
        if let Some(c) = &self.chooser {
            return format!("{} — Sombra Files", c.title);
        }
        format!("{} — Sombra Files", self.cur().loc.name())
    }
    fn mounts(&self) -> Vec<PathBuf> {
        self.drives.iter().filter(|d| !d.device.contains("://") && d.sidebar()).filter_map(|d| d.path.clone()).collect()
    }

    pub fn in_trash(&self) -> bool {
        let Some(p) = self.cur().loc.local() else { return false };
        p.starts_with(loc::trash_files())
            || self.drives.iter().filter_map(|d| d.path.as_ref()).any(|mount| {
                let Ok(relative) = p.strip_prefix(mount) else { return false };
                relative.as_os_str().as_encoded_bytes().starts_with(b".Trash")
                    && actions::trash_roots(std::slice::from_ref(mount)).iter().any(|root| p.starts_with(root))
            })
    }

    // ── Going places ──

    pub fn open_tab(&mut self, at: Loc) {
        if self.mount_location(&at) { return; }
        // a file: the folder it's in, with it selected
        let file = at.local().filter(|p| p.is_file()).and_then(|_| at.parent());
        let mut t = Tab::new(file.clone().unwrap_or(at.clone()));
        if file.is_some() {
            t.expect = vec![at];
        }
        t.view = self.view_for(&t.loc);
        t.from = 0.0;
        let place = if self.tabs.is_empty() { 0 } else { self.tab + 1 };
        self.tabs.insert(place, t);
        self.tab = place;
        self.load(place);
        self.back_to_files();
    }

    fn close_tab(&mut self, i: usize) {
        if self.tabs.len() == 1 {
            return self.requests.push(Request::Close);
        }
        self.tabs[i].stop.store(true, Relaxed);
        self.tabs.remove(i);
        if self.tab > i || self.tab == self.tabs.len() {
            self.tab -= 1;
        }
        self.back_to_files();
        self.watch();
    }

    /// The keyboard is for the files again. A name being edited stays as it was.
    fn back_to_files(&mut self) {
        self.focus = Focus::Files;
        self.rename = None;
        self.slow = None;
    }

    /// Go to the tab that shows this, or open one.
    fn show_tab(&mut self, at: Loc) {
        let folder = at.local().filter(|p| p.is_file()).and_then(|_| at.parent()).unwrap_or(at.clone());
        match self.tabs.iter().position(|t| t.loc == folder) {
            Some(i) => {
                self.act(Act::Tab(i));
                if folder != at {
                    self.cur_mut().expect = vec![at];
                }
                self.load(i);
            }
            None => self.open_tab(at),
        }
    }

    /// Another program asked for something.
    fn ask(&mut self, a: Ask) {
        if !matches!(a, Ask::Light(_)) {
            self.close_menu();
            self.close_preview();
        }
        match a {
            Ask::Open(l) if l.is_empty() => self.show_tab(Loc::Local(loc::home())),
            Ask::Open(l) => l.into_iter().take(20).for_each(|l| self.show_tab(l)),
            Ask::Show(items) => {
                let mut dirs: Vec<Loc> = Vec::new();
                for d in items.iter().filter_map(Loc::parent) {
                    if !dirs.contains(&d) {
                        dirs.push(d);
                    }
                }
                for d in dirs.into_iter().take(20) {
                    let mine = items.iter().filter(|i| i.parent().as_ref() == Some(&d)).cloned().collect();
                    self.show_tab(d);
                    self.cur_mut().expect = mine;
                }
            }
            Ask::Properties(items) => {
                let entries: Vec<Entry> = items.iter().filter_map(|l| vfs::entry(l.local()?)).collect();
                if !entries.is_empty() && self.dialog.is_none() {
                    self.properties(entries);
                }
            }
            Ask::Light(on) => {
                if theme::prefer_light(on) {
                    let tx = self.tx.clone();
                    std::thread::spawn(move || tx(Msg::Theme(Box::new(theme::load()))));
                }
            }
        }
    }

    fn session_now(&self) -> Session {
        Session { tabs: self.tabs.iter().map(|t| t.loc.uri()).collect(), tab: self.tab }
    }

    // ── How folders are shown ──

    fn view_for(&self, at: &Loc) -> View {
        let own = self.views.get(at).filter(|_| self.config.folder_views);
        own.unwrap_or(match at {
            // newest first, or it wouldn't be what's recent
            Loc::Recent => View { sort: Sort::Accessed, reverse: false, ..self.config.view },
            _ => self.config.view,
        })
    }

    /// Change how this folder is shown, or all of them.
    fn change_view(&mut self, change: impl FnOnce(&mut View)) {
        let at = self.cur().loc.clone();
        let mut v = self.cur().view;
        change(&mut v);
        if self.config.folder_views || at == Loc::Recent {
            self.views.set(&at, None);
            let own = Some(v).filter(|v| *v != self.view_for(&at));
            self.views.set(&at, own);
            self.new_views.retain(|n| n.0 != at);
            self.new_views.push((at.clone(), own));
            self.save_at.get_or_insert(Instant::now() + Duration::from_millis(1500));
        } else {
            self.config.view = v;
        }
        for i in 0..self.tabs.len() {
            let v = if self.tabs[i].loc == at { v } else { self.view_for(&self.tabs[i].loc) };
            if self.tabs[i].view != v {
                self.tabs[i].view = v;
                self.arrange(i, true);
            }
        }
        self.dirty = true;
    }

    fn save_state(&mut self) {
        self.save_at = None;
        if !self.new_views.is_empty() {
            // another window may have changed other folders
            self.views = Views::load();
            for (at, v) in std::mem::take(&mut self.new_views) {
                self.views.set(&at, v);
            }
            self.views.save();
        }
        let now = self.session_now();
        if now != self.session {
            self.session = now;
            if self.chooser.is_none() { self.session.save(); }
        }
    }

    fn mount_location(&mut self, loc: &Loc) -> bool {
        if !matches!(loc, Loc::Device(_)) {
            return false;
        }
        if let Some(d) = self.drives.iter().find(|d| d.path.is_none() && d.location() == *loc) {
            self.run(if d.locked { Cmd::MountLocked(d.device.clone()) } else { Cmd::Mount(d.device.clone()) });
        }
        true
    }

    pub fn go(&mut self, to: Loc) {
        if self.mount_location(&to) {
            return;
        }
        let t = self.cur_mut();
        if t.loc == to {
            let i = self.tab;
            return self.load(i);
        }
        let old = std::mem::replace(&mut t.loc, to);
        t.from = if t.loc.starts_with(&old) { 1.0 } else if old.starts_with(&t.loc) { -1.0 } else { 0.0 };
        // coming up out of a folder leaves it selected
        t.expect = if t.from < 0.0 { old.crumbs().into_iter().filter(|c| c.parent().as_ref() == Some(&t.loc)).collect() } else { Vec::new() };
        t.back.push(old);
        t.forward.clear();
        self.arrive();
    }

    fn history(&mut self, back: bool) {
        let t = self.cur_mut();
        let Some(to) = (if back { t.back.pop() } else { t.forward.pop() }) else { return };
        let old = std::mem::replace(&mut t.loc, to);
        t.from = if back { -1.0 } else { 1.0 };
        t.expect = vec![old.clone()];
        (if back { &mut t.forward } else { &mut t.back }).push(old);
        self.arrive();
    }

    fn arrive(&mut self) {
        let t = self.cur_mut();
        t.stop.store(true, Relaxed);
        t.query.set("", false);
        t.filter = Filter::default();
        t.open.clear();
        t.branches.clear();
        (t.searching, t.fail, t.space) = (false, None, None);
        t.selected.clear();
        (t.at, t.anchor) = (None, 0);
        t.all.clear();
        t.found.clear();
        t.items = Default::default();
        t.places.clear();
        t.before.clear();
        t.scroll.jump(0.0);
        self.back_to_files();
        self.band = None;
        let i = self.tab;
        self.tabs[i].view = self.view_for(&self.tabs[i].loc);
        self.load(i);
    }

    /// Read the folder, somewhere else. What's shown stays until the answer comes.
    fn load(&mut self, i: usize) {
        let t = &mut self.tabs[i];
        t.turn = next();
        t.asleep = false;
        t.waiting.get_or_insert(Instant::now());
        let (tab, turn, at, tx) = (t.id, t.turn, t.loc.clone(), self.tx.clone());
        let mounts = self.mounts();
        self.watch();
        if at.is_network() {
            let list = self.servers();
            let hosts = vfs::connected_hosts().into_iter().map(|host| Loc::server(&host));
            tx(Msg::Listed { tab, turn, result: Ok(list), space: None });
            for server in hosts {
                let reply = tx.clone();
                std::thread::spawn(move || {
                    let mut v = Vfs::default();
                    if let Ok(mut shares) = v.list(&server) {
                        for e in &mut shares {
                            e.note = match v.space(&e.loc) {
                                Some((free, total)) => trf!("{free} free of {total}", free = util::size(free), total = util::size(total)),
                                None => server.name(),
                            };
                        }
                        reply(Msg::Shares(tab, turn, shares));
                    }
                });
            }
            return;
        }
        std::thread::spawn(move || {
            let mut v = Vfs::default();
            let result = if at.local() == Some(&loc::trash_files()) { actions::trash_entries(&mounts) } else { v.list(&at) };
            let folders: Vec<Loc> = match &result {
                Ok(l) if at.local().is_some() => l.iter().filter(|e| e.dir).map(|e| e.loc.clone()).collect(),
                _ => Vec::new(),
            };
            let space = result.is_ok().then(|| v.space(&at)).flatten();
            tx(Msg::Listed { tab, turn, result, space });
            // counting can take a moment in big folders, so it comes in later
            count_in(folders, tab, turn, &tx);
        });
        for b in self.tabs[i].open.clone() {
            self.load_branch(i, b);
        }
    }

    /// Read a folder that's opened inside the list.
    fn load_branch(&self, i: usize, at: Loc) {
        let (tab, turn, tx) = (self.tabs[i].id, self.tabs[i].turn, self.tx.clone());
        std::thread::spawn(move || {
            let result = Vfs::default().list(&at);
            let folders = result.iter().flatten().filter(|e| e.dir && e.loc.local().is_some()).map(|e| e.loc.clone()).collect();
            tx(Msg::Branch { tab, at, result });
            count_in(folders, tab, turn, &tx);
        });
    }

    /// Open or close a folder inside the list.
    pub fn twist(&mut self, i: usize, open: bool) {
        let tab = self.tab;
        let t = &mut self.tabs[tab];
        let Some(e) = t.items.get(i).filter(|e| e.dir && t.tree()).cloned() else { return };
        if open && t.open.insert(e.loc.clone()) {
            if !t.branches.contains_key(&e.loc) {
                self.load_branch(tab, e.loc);
            }
        } else if !open && t.open.remove(&e.loc) {
            // what was selected in there would be out of sight
            t.selected.retain(|l| *l == e.loc || !l.starts_with(&e.loc));
            t.branches.remove(&e.loc);
        }
        self.arrange(tab, true);
        self.watch();
    }

    /// Other Locations lists drives and known servers before their shares arrive.
    fn servers(&self) -> Vec<Entry> {
        let known = self.config.servers.iter().map(|s| (s.host.clone(), s.host.clone(), tr("Saved server")));
        let near = self.found.iter().filter(|f| !self.config.servers.iter().any(|s| s.host == f.host));
        let near = near.map(|f| (f.host.clone(), f.name.clone(), tr("Found nearby")));
        let entry =
            |(host, name, note): (String, String, &str)| Entry { name, hidden: false, note: note.into(), ..Entry::bare(Loc::server(&host), true) };
        let mut list: Vec<_> = known.chain(near).map(entry).collect();
        for d in &self.drives {
            let loc = d.location();
            let note = match d.space {
                Some((free, total)) => trf!("{free} free of {total}", free = util::size(free), total = util::size(total)),
                None if d.locked => tr("Locked").into(),
                None if d.path.is_some() => d.path.as_deref().unwrap_or(Path::new("/")).display().to_string(),
                None => tr("Not mounted").into(),
            };
            list.push(Entry { name: d.name.clone(), hidden: false, note, ..Entry::bare(loc, true) });
        }
        list
    }

    /// Keep an eye on the folders in the tabs, and on files that change the interface.
    fn watch(&mut self) {
        use notify::Watcher;
        let mut want: HashSet<PathBuf> = self.tabs.iter().filter_map(|t| t.loc.local().map(Path::to_owned)).collect();
        want.extend(places::bookmarks_file().parent().map(Path::to_owned));
        want.insert(loc::config_home().join("flamenco"));
        want.insert(loc::trash_files());
        want.extend(places::stars_file().parent().map(Path::to_owned));
        want.extend(self.tabs.iter().flat_map(|t| &t.open).filter_map(|l| l.local().map(Path::to_owned)));
        if self.tabs.iter().any(|t| t.loc == Loc::Recent) {
            want.insert(loc::data_home());
        }
        let Some(w) = &mut self.watcher else { return };
        for old in self.watched.difference(&want) {
            let _ = w.unwatch(old);
        }
        self.watched.retain(|p| want.contains(p));
        for new in want {
            if !self.watched.contains(&new) && w.watch(&new, notify::RecursiveMode::NonRecursive).is_ok() {
                self.watched.insert(new);
            }
        }
    }

    /// Work out what's shown again. `flow`: things move to their new places.
    fn arrange(&mut self, i: usize, flow: bool) {
        let (now, spring) = (Instant::now(), self.theme.motion.enter);
        let (hidden, folders_first) = (self.config.hidden, self.config.folders_first);
        let t = &mut self.tabs[i];
        let q = t.query.text.trim().to_owned();
        let (view, fits) = (t.view, t.filter.test());
        let sort = |v: &mut [Entry]| sort_items(v, view, folders_first && t.loc != Loc::Recent);
        let mut items: Vec<Entry> = if t.digging() {
            t.found.iter().filter(|e| hidden || !e.hidden).cloned().collect()
        } else {
            let named = |e: &Entry| q.is_empty() || search::find(&e.name, &q).is_some();
            t.all.iter().filter(|e| (hidden || !e.hidden) && named(e) && fits(e)).cloned().collect()
        };
        sort(&mut items);
        if t.tree() && !t.open.is_empty() {
            let mut out = Vec::new();
            grow(items, t, &sort, hidden, 0, &mut out);
            items = out;
        }
        if let Some(c) = &self.chooser { items.retain(|e| c.visible(e)); }
        let at = t.at.and_then(|i| t.items.get(i)).map(|e| e.loc.clone());
        let had = !t.items.is_empty();
        if items.len() != t.items.len() || items.iter().zip(t.items.iter()).any(|(a, b)| a.loc != b.loc) {
            if flow && had && !t.places.is_empty() {
                t.before = std::mem::take(&mut t.places);
                t.flow.jump(0.0);
                t.flow.to(1.0, now, spring);
            }
            let there: HashSet<&Loc> = items.iter().map(|e| &e.loc).collect();
            t.selected.retain(|l| there.contains(l));
        }
        t.items = Arc::new(items);
        t.at = at.and_then(|l| t.items.iter().position(|e| e.loc == l));
        t.anchor = t.at.unwrap_or(0);
        if i == self.tab && self.rename.as_ref().is_some_and(|r| !self.tabs[i].items.iter().any(|e| e.loc == r.entry.loc)) {
            self.back_to_files();
        }
        self.dirty = true;
    }

    fn arrange_all(&mut self) {
        (0..self.tabs.len()).for_each(|i| self.arrange(i, true));
    }

    fn start_search(&mut self) {
        let hidden = self.config.hidden;
        let i = self.tab;
        let tx = self.tx.clone();
        let t = &mut self.tabs[i];
        t.stop.store(true, Relaxed);
        t.found.clear();
        t.searching = false;
        if t.digging() {
            t.searching = true;
            t.search = next();
            t.stop = Default::default();
            let (tab, search, stop) = (t.id, t.search, t.stop.clone());
            let what = search::Search { at: t.loc.clone(), query: t.query.text.trim().to_owned(), filter: t.filter, hidden };
            std::thread::spawn(move || {
                // typing another letter within this time starts over
                std::thread::sleep(Duration::from_millis(180));
                search::run(&what, &stop, &mut |items| tx(Msg::Found { tab, search, items, done: false }));
                tx(Msg::Found { tab, search, items: Vec::new(), done: true });
            });
        }
        self.tabs[i].scroll.jump(0.0);
        self.arrange(i, true);
    }

    // ── News from elsewhere ──

    pub fn tell(&mut self, m: Msg) {
        self.dirty = true;
        match m {
            Msg::Job(e) => self.job(e),
            Msg::Listed { tab, turn, result, space } => {
                let Some(i) = self.tabs.iter().position(|t| t.id == tab && t.turn == turn) else { return };
                let t = &mut self.tabs[i];
                let first = t.all.is_empty();
                t.waiting = None;
                t.space = space;
                t.fail = None;
                match result {
                    Ok(mut list) => {
                        let known: HashMap<&Loc, u32> = t.all.iter().filter_map(|e| Some((&e.loc, e.count?))).collect();
                        for e in &mut list {
                            e.count = known.get(&e.loc).copied();
                        }
                        t.all = list;
                        if first {
                            t.entered = Instant::now();
                        }
                        self.arrange(i, !first);
                        let t = &mut self.tabs[i];
                        let expect = std::mem::take(&mut t.expect);
                        let hits: Vec<usize> = t.items.iter().enumerate().filter(|(_, e)| expect.contains(&e.loc)).map(|(i, _)| i).collect();
                        if let Some(last) = hits.last() {
                            t.selected = hits.iter().map(|i| t.items[*i].loc.clone()).collect();
                            (t.at, t.anchor) = (Some(*last), *last);
                            if i == self.tab {
                                self.show_item(*last);
                            }
                        } else {
                            t.expect = expect;
                        }
                    }
                    Err(Fail::Auth(host)) => {
                        let to = t.loc.clone();
                        t.fail = Some(Fail::Auth(host.clone()));
                        t.all.clear();
                        t.items = Default::default();
                        if i == self.tab {
                            self.sign_in(&host, to);
                        }
                    }
                    Err(Fail::NotFound) if !first || t.loc.local().is_some() => {
                        // the folder went away: up to the nearest one still there
                        let up = t.loc.crumbs().into_iter().rev().skip(1).find(|l| l.local().is_some_and(Path::is_dir));
                        match up {
                            Some(up) if !first => {
                                t.loc = up;
                                t.all.clear();
                                self.load(i);
                            }
                            _ => t.fail = Some(Fail::NotFound),
                        }
                    }
                    Err(f) => {
                        t.fail = Some(f);
                        t.all.clear();
                        t.items = Default::default();
                    }
                }
            }
            Msg::Counts { tab, turn, counts } => {
                                let Some(i) = self.tabs.iter().position(|t| t.id == tab && t.turn == turn) else { return };
                let counts: HashMap<Loc, u32> = counts.into_iter().collect();
                let t = &mut self.tabs[i];
                let by_size = t.view.sort == Sort::Size;
                for e in t.all.iter_mut().chain(t.branches.values_mut().flatten()).chain(Arc::make_mut(&mut t.items)) {
                    e.count = counts.get(&e.loc).copied().or(e.count);
                }
                if by_size {
                    self.arrange(i, true);
                }
            }
            Msg::Found { tab, search, items, done } => {
                let Some(i) = self.tabs.iter().position(|t| t.id == tab && t.search == search && t.deep) else { return };
                self.tabs[i].found.extend(items);
                self.tabs[i].searching = !done;
                self.arrange(i, true);
            }
            Msg::Shares(tab,turn,shares) => {
                if let Some(i) = self.tabs.iter().position(|t| t.id == tab && t.turn == turn && t.loc.is_network()) {
                    self.tabs[i].all.extend(shares);
                    self.arrange(i,true);
                }
            }
            Msg::Drives(d) => {
                self.drive_poll.store(false, Relaxed);
                if self.drives != d {
                    self.drives = d;
                    for i in 0..self.tabs.len() {
                        if self.tabs[i].loc.local() == Some(&loc::trash_files()) || self.tabs[i].loc.is_network() {
                            self.load(i);
                        }
                    }
                }
            }
            Msg::Servers(s) => {
                self.found = s;
                for i in 0..self.tabs.len() {
                    if self.tabs[i].loc.is_network() {
                        self.load(i);
                    }
                }
            }
            Msg::Thumb(k, p) => {
                self.pictures.insert(k, p);
            }
            Msg::Disk(dir) => {
                // changes come in bursts
                self.changed.entry(dir).or_insert(Instant::now() + Duration::from_millis(140));
            }
            Msg::Measured { id, sum: s, done: d } => {
                if let Some(Dialog { kind: Kind::Properties { sum, done, id: mine, .. }, .. }) = &mut self.dialog {
                    if *mine == id {
                        (*sum, *done) = (s, d);
                    }
                }
            }
            Msg::Theme(t) => {
                if *t != self.new_theme {
                    self.old_theme = self.theme.clone();
                    self.new_theme = *t;
                    self.fade.jump(0.0);
                    self.fade.to(1.0, Instant::now(), self.new_theme.motion.palette);
                }
            }
            Msg::Notice(r) => {
                match r {
                    Ok(s) => self.say(s, false),
                    Err(s) => self.say(s, true),
                }
                self.poll_drives();
            }
            Msg::AdminFile(p) => self.open_file(p),
            Msg::Mounted(p) => {
                self.poll_drives();
                self.go(Loc::Local(p));
            }
            Msg::Apps(a) => {
                self.apps = a;
                if let Some(Dialog { kind: Kind::OpenWith { .. }, .. }) = self.dialog {
                    self.filter_apps();
                }
            }
            Msg::Paste { items, cut } => {
                if items.is_empty() {
                    return self.say(tr("There are no files on the clipboard").into(), false);
                }
                let to = self.cur().loc.clone();
                self.put(items, to, cut);
                if cut {
                    self.cut.clear();
                    self.requests.push(Request::ClearClipboard);
                }
            }
            Msg::PasteText(s) => {
                self.blink = Instant::now();
                if let Some(f) = self.field() {
                    f.insert(&s);
                    self.typed_in_field();
                }
            }
            Msg::Keyring { host, login, then } => match login {
                Some(l) => {
                    vfs::set_login(&host, l);
                    self.retry(&then);
                }
                None => self.connect_dialog(&host, Some(then)),
            },
            Msg::Branch { tab, at, result } => {
                let Some(i) = self.tabs.iter().position(|t| t.id == tab && t.open.contains(&at)) else { return };
                match result {
                    Ok(mut l) => {
                        let old = self.tabs[i].branches.remove(&at).unwrap_or_default();
                        let known: HashMap<Loc, u32> = old.into_iter().filter_map(|e| Some((e.loc, e.count?))).collect();
                        l.iter_mut().for_each(|e| e.count = known.get(&e.loc).copied());
                        self.tabs[i].branches.insert(at, l);
                    }
                    Err(e) => {
                        self.tabs[i].open.remove(&at);
                        self.tabs[i].branches.remove(&at);
                        if e != Fail::NotFound {
                            self.say(trf!("Couldn't open “{name}”: {e}", name = at.name(), e), true);
                        }
                    }
                }
                self.arrange(i, true);
            }
            Msg::Preview { turn, part } => self.tell_preview(turn, part),
            Msg::Ask(a) => self.ask(a),
            Msg::Access(r) => access::act(self, r),
        }
    }

    fn job(&mut self, e: Event) {
        let now = Instant::now();
        match e {
            Event::Start { id, title, icon, cancel } => self.jobs.push(JobView {
                id,
                title,
                icon,
                detail: String::new(),
                progress: Anim::new(0.0),
                vague: true,
                started: now,
                cancel,
                ended: None,
                show: Anim::new(0.0),
            }),
            Event::Step { id, progress, detail } => {
                if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
                    j.vague = progress < 0.0;
                    j.progress.to(progress.max(0.0), now, (180.0, [0.3, 0.0, 0.2, 1.0]));
                    j.detail = detail;
                }
            }
            Event::End { id, error, mut note, undo, way, touched } => {
                if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
                    if should_notify(j.icon, now - j.started, self.focused, j.cancel.load(Relaxed)) {
                        let message = error.clone().or_else(|| note.clone()).unwrap_or_else(|| tr("Completed").to_owned());
                        let title = j.title.clone();
                        std::thread::spawn(move || {
                            let _ = std::process::Command::new("notify-send")
                                .args(["-a", "Sombra Files", "-i", "flamenco-files", "--", &title, &message])
                                .status();
                        });
                    }
                    j.ended = Some(now);
                    j.vague = false;
                    j.progress.to(1.0, now, (180.0, [0.3, 0.0, 0.2, 1.0]));
                }
                let button = undo.is_some().then_some(if way == Way::Undone { Cmd::Redo } else { Cmd::Undo });
                let can_undo = button.is_some();
                // its card is still up and can say it, unless there's something to press
                if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id && j.show.target() > 0.0 && !can_undo && error.is_none()) {
                    j.title = note.take().unwrap_or(std::mem::take(&mut j.title));
                }
                if let Some(u) = undo {
                    // show what was just put here
                    let new: Vec<Loc> = match &u {
                        Undo::Move(v) => v.iter().map(|(at, _)| at.clone()).collect(),
                        Undo::Copy(v) => v.iter().cloned().map(Loc::Local).collect(),
                        Undo::Trash(_) => Vec::new(),
                    };
                    let t = self.cur_mut();
                    if new.first().and_then(Loc::parent).as_ref() == Some(&t.loc) {
                        t.expect = new;
                    }
                    // stars go along with what they're on
                    if let Undo::Move(v) = &u {
                        if v.iter().any(|(_, was)| self.stars.iter().any(|s| s.0.starts_with(was))) {
                            let r = places::change_stars(|s| v.iter().for_each(|(now, was)| places::stars_follow(s, was, now)));
                            self.stars = r.unwrap_or_else(|_| places::stars());
                        }
                    }
                    if way == Way::New {
                        self.redo.clear();
                    }
                    let list = if way == Way::Undone { &mut self.redo } else { &mut self.undo };
                    list.push(u);
                    if list.len() > 50 {
                        list.remove(0);
                    }
                }
                for i in 0..self.tabs.len() {
                    let t = &self.tabs[i];
                    if touched.contains(&t.loc) || t.loc.is_list() || t.loc.local() == Some(&loc::trash_files()) {
                        self.load(i);
                    } else {
                        t.open.iter().filter(|o| touched.contains(o)).for_each(|o| self.load_branch(i, o.clone()));
                    }
                }
                if let Some(e) = error {
                    self.say(e, true);
                } else if let Some(n) = note {
                    self.say(n, false);
                    self.toast.as_mut().expect("just made").button = button;
                }
            }
            Event::Ask(q) => {
                self.questions.push(q);
                self.next_question();
            }
        }
    }

    fn next_question(&mut self) {
        if self.dialog.is_none() && !self.questions.is_empty() {
            let q = self.questions.remove(0);
            self.open_dialog(Kind::Conflict(q), Vec::new());
            self.dialog.as_mut().unwrap().check = Some((tr("Do the same for the rest"), false));
        }
    }

    pub fn say(&mut self, text: String, error: bool) {
        let mut show = self.toast.take().map_or(Anim::new(0.0), |t| t.show);
        show.to(1.0, Instant::now(), self.theme.motion.enter);
        let time = Duration::from_millis(if error { 7000 } else { 4500 });
        self.toast = Some(Toast { text, error, button: None, until: Instant::now() + time, show });
        self.dirty = true;
    }

    fn poll_drives(&mut self) {
        if !self.drive_poll.swap(true, Relaxed) {
            let tx = self.tx.clone();
            std::thread::spawn(move || tx(Msg::Drives(places::drives())));
        }
    }

    /// Between events: things that happen with time.
    pub fn tick(&mut self, now: Instant) {
        let due: Vec<PathBuf> = self.changed.iter().filter(|(_, t)| **t <= now).map(|(p, _)| p.clone()).collect();
        for dir in due {
            self.changed.remove(&dir);
            if Some(dir.as_path()) == places::bookmarks_file().parent() {
                self.bookmarks = places::bookmarks(&self.standard);
                self.dirty = true;
            }
            for i in 0..self.tabs.len() {
                let here = Loc::Local(dir.clone());
                if self.tabs[i].loc == here {
                    self.load(i);
                } else if self.tabs[i].open.contains(&here) {
                    self.load_branch(i, here);
                }
            }
            if Some(dir.as_path()) == places::stars_file().parent() {
                let stars = places::stars();
                if stars != self.stars {
                    self.stars = stars;
                    self.reload(&Loc::Starred);
                }
            }
            if dir == loc::data_home() {
                self.reload(&Loc::Recent);
            }
        }
        if self.cur().asleep {
            self.load(self.tab);
        }
        if self.slow.as_ref().is_some_and(|s| now >= s.1) {
            let at = self.slow.take().expect("just seen").0;
            let t = self.cur();
            if t.selected.len() == 1 && t.selected.contains(&at) && self.focus == Focus::Files && self.dialog.is_none() && self.menu.is_none() {
                self.run(Cmd::Rename);
            }
        }
        if self.save_at.is_none() && self.session_now() != self.session {
            self.save_at = Some(now + Duration::from_millis(1500));
        }
        if self.save_at.is_some_and(|t| now >= t) {
            self.save_state();
        }
        if now >= self.poll {
            self.poll = now + Duration::from_secs(4);
            self.poll_drives();
            // servers don't tell us about changes, so look now and then
            let i = self.tab;
            let t = &self.tabs[i];
            if self.focused && t.loc.local().is_none() && t.loc.holds_files() && t.fail.is_none() && t.waiting.is_none() {
                self.load(i);
            }
        }
        let stamp = theme::stamp();
        if stamp != self.stamp {
            self.stamp = stamp;
            let tx = self.tx.clone();
            std::thread::spawn(move || tx(Msg::Theme(Box::new(theme::load()))));
        }
        let exit = self.theme.motion.exit;
        if let Some(t) = &mut self.toast {
            if now >= t.until && t.show.target() > 0.0 {
                t.show.to(0.0, now, exit);
                self.dirty = true;
            }
        }
        if self.toast.as_ref().is_some_and(|t| t.show.target() == 0.0 && !t.show.active(now)) {
            self.toast = None;
        }
        for j in &mut self.jobs {
            // quick ones never show up at all
            let long = now - j.started > Duration::from_millis(350);
            let show = match j.ended {
                Some(e) => now - e < Duration::from_millis(1300) && j.show.target() > 0.0,
                None => long,
            };
            if show as u8 as f32 != j.show.target() {
                j.show.to(show as u8 as f32, now, if show { self.theme.motion.enter } else { exit });
                self.dirty = true;
            }
        }
        self.jobs.retain(|j| j.ended.is_none() || j.show.target() > 0.0 || j.show.active(now));
        if let Some(Over { target: Some((_, Destination::Folder(to))), since, .. }) = &self.over {
            // held over a folder: open it
            if now - *since > Duration::from_millis(850) && *to != self.cur().loc && to.holds_files() {
                let to = to.clone();
                // the pointer may not move again before the drop, so aim at the new folder now
                self.over.as_mut().unwrap().target = Some((0, Destination::Folder(to.clone())));
                self.go(to);
            }
        }
        if self.band.is_some() {
            self.stretch_band();
        }
        if self.config != self.saved && self.press.is_none() {
            self.saved = self.config.clone();
            self.saved.save();
        }
    }

    fn reload(&mut self, at: &Loc) {
        for i in 0..self.tabs.len() {
            if self.tabs[i].loc == *at && !self.tabs[i].asleep {
                self.load(i);
            }
        }
    }

    /// How long nothing needs doing, if no event comes.
    pub fn next_wake(&self, now: Instant) -> Duration {
        let mut at = self.poll.min(now + Duration::from_millis(900));
        at = self.changed.values().fold(at, |a, b| a.min(*b));
        if let Some(t) = &self.toast {
            at = at.min(t.until);
        }
        if let Some((_, t)) = &self.slow {
            at = at.min(*t);
        }
        if self.over.is_some() || !self.jobs.is_empty() || self.band.is_some() {
            at = at.min(now + Duration::from_millis(60));
        }
        if self.typing() {
            at = at.min(now + Duration::from_millis(250));
        }
        // a folder that takes long gets a spinner
        if self.cur().waiting.is_some() {
            at = at.min(now + Duration::from_millis(100));
        }
        at.saturating_duration_since(now)
    }

    pub fn moving(&self) -> bool {
        self.busy
    }

    pub fn update_theme(&mut self, now: Instant) -> bool {
        let t = self.fade.get(now);
        let families = (self.theme.ui_font.clone(), self.theme.mono_font.clone());
        self.theme = if t >= 1.0 { self.new_theme.clone() } else { self.old_theme.blend(&self.new_theme, t) };
        self.busy |= self.fade.active(now);
        families != (self.theme.ui_font.clone(), self.theme.mono_font.clone())
    }

    // ── Pictures ──

    pub fn thumbnail(&mut self, e: &Entry) -> Option<u64> {
        if e.dir
            || e.link
            || e.modified <= 0
            || (e.loc.local().is_some() && e.mode & libc::S_IFMT != libc::S_IFREG)
            || (e.loc.local().is_none() && e.size > thumbs::REMOTE_LIMIT)
            || !thumbs::possible(&e.name, e.size)
        {
            return None;
        }
        let k = thumbs::key(&e.loc, e.modified);
        self.picture_for(k, e.loc.clone(), e.modified)
    }

    pub fn app_icon(&mut self, app: &App) -> Option<u64> {
        let k = id(("app", &app.icon));
        if let Some(p) = self.pictures.get(&k) {
            return p.as_ref().map(|_| k);
        }
        match apps::icon_file(&app.icon) {
            Some(f) => self.picture_for(k, Loc::Local(f), 0),
            None => {
                self.pictures.insert(k, None);
                None
            }
        }
    }

    fn picture_for(&mut self, k: u64, file: Loc, modified: i64) -> Option<u64> {
        match self.pictures.get(&k) {
            Some(p) => p.as_ref().map(|_| k),
            None => {
                if self.pictures.len() > 1200 {
                    self.pictures.clear();
                }
                self.pictures.insert(k, None);
                self.thumbs.want(thumbs::Wanted { key: k, file, modified });
                None
            }
        }
    }

    // ── Selection ──

    pub fn first_chosen(&self) -> usize {
        let t = self.cur();
        t.items.iter().position(|e| t.selected.contains(&e.loc)).unwrap_or(0)
    }

    pub fn select_only(&mut self, i: usize) {
        let t = self.cur_mut();
        let Some(e) = t.items.get(i) else { return };
        t.selected = HashSet::from([e.loc.clone()]);
        (t.at, t.anchor) = (Some(i), i);
    }

    fn select_range(&mut self, to: usize, add: bool) {
        let t = self.cur_mut();
        if !add {
            t.selected.clear();
        }
        let (a, b) = (t.anchor.min(to), t.anchor.max(to));
        t.selected.extend(t.items.iter().skip(a).take(b - a + 1).map(|e| e.loc.clone()));
        t.at = Some(to);
    }

    /// Scroll just enough to see an item.
    fn show_item(&mut self, i: usize) {
        let (now, m) = (Instant::now(), self.theme.motion.shift);
        let t = self.cur_mut();
        let (c, view) = (t.layout.cell(i), t.layout.view.h);
        if view <= 0.0 {
            return;
        }
        let at = t.scroll.target();
        let to = at.min(c.y - 12.0).max(c.bottom() + 12.0 - view).max(0.0);
        t.scroll.to(to, now, m);
    }

    /// What commands work on: the selection, in the order shown.
    pub fn chosen(&self) -> Vec<Entry> {
        let t = self.cur();
        t.items.iter().filter(|e| t.selected.contains(&e.loc)).cloned().collect()
    }

    pub fn step(&mut self, by: (i32, i32), shift: bool, ctrl: bool) {
        let t = self.cur();
        let n = t.items.len() as i32;
        if n == 0 {
            return;
        }
        let cols = t.layout.cols.max(1) as i32;
        let to = match t.at {
            None if by.1 < 0 || by.0 < 0 => n - 1,
            None => 0,
            Some(at) => {
                let to = at as i32 + by.0 + by.1 * cols;
                // down from the row above a short last row goes to its end
                if by.1 > 0 && to >= n && at as i32 / cols < (n - 1) / cols { n - 1 } else if (0..n).contains(&to) { to } else { at as i32 }
            }
        } as usize;
        if shift {
            self.select_range(to, false);
        } else if ctrl {
            self.cur_mut().at = Some(to);
        } else {
            self.select_only(to);
        }
        self.show_item(to);
    }

    fn stretch_band(&mut self) {
        let Some(p) = self.pointer else { return };
        let now = Instant::now();
        let t = &mut self.tabs[self.tab];
        let (v, Some(b)) = (t.layout.view, &self.band) else { return };
        // near an edge, the view follows
        let pull = if p.1 < v.y + 20.0 { p.1 - v.y - 20.0 } else if p.1 > v.bottom() - 20.0 { p.1 - v.bottom() + 20.0 } else { 0.0 };
        if pull != 0.0 {
            let max = (t.layout.height(t.items.len()) - v.h).max(0.0);
            t.scroll.jump((t.scroll.get(now) + pull * 0.4).clamp(0.0, max));
            self.dirty = true;
        }
        let s = t.scroll.get(now);
        let r = Rect::span(b.from, (p.0 - v.x, p.1 - v.y + s));
        t.selected = b.base.clone();
        for (i, e) in t.items.iter().enumerate() {
            if t.layout.cell(i).inset(if t.layout.grid { 10.0 } else { 1.0 }).touches(r) {
                t.selected.insert(e.loc.clone());
            }
        }
    }

    // ── Doing things ──

    fn put(&mut self, items: Vec<Loc>, to: Loc, mv: bool) {
        if !to.holds_files() {
            return self.say(tr("Files can't go there. Open a folder first.").into(), true);
        }
        ops::transfer(&self.jobs_tx, items, to, mv);
    }

    fn choose(&mut self) {
        let Some(c) = &self.chooser else { return };
        let here = self.cur().loc.clone();
        let selected = self.chosen();
        if c.save {
            if here.local().is_none() {
                return self.say(tr("Choose a local folder").into(), true);
            }
            let mut f = Field::default();
            let name = selected.first().filter(|e| !e.dir).map_or(&c.name, |e| &e.name);
            f.set(name, false);
            f.select_first(util::split_ext(name).0.chars().count());
            return self.open_dialog(Kind::SaveAs(here), vec![(tr("Name"), f, false)]);
        }
        if !c.directory && selected.len() == 1 && selected[0].dir {
            return self.go(selected[0].loc.clone());
        }
        let files: Vec<_> = if c.directory && selected.is_empty() { vec![here] } else { selected.into_iter().map(|e| e.loc).collect() };
        if files.is_empty()
            || (!c.multiple && files.len() != 1)
            || !files.iter().all(|l| l.local().is_some_and(|p| if c.directory { p.is_dir() } else { p.is_file() }))
        {
            return self.say(tr("Check the selection and try again").into(), true);
        }
        c.finish(&files);
        self.requests.push(Request::Close);
    }

    fn open(&mut self, e: &Entry) {
        if e.dir {
            return self.go(e.loc.clone());
        }
        if self.chooser.is_some() { return self.choose(); }
        match &e.loc {
            Loc::Local(p) => self.open_file(p.clone()),
            _ => {
                let tx = self.tx.clone();
                ops::open_remote(&self.jobs_tx, e.loc.clone(), move |p| open_path(p, &tx));
            }
        }
    }

    fn open_file(&mut self, p: PathBuf) {
        let mime = apps::mime(&Loc::Local(p.clone()).file_name(), false);
        // the app we'd name in the menu is the one that opens it
        if let Some(app) = apps::for_mime(&mime, &self.apps).first() {
            if apps::launch(app, std::slice::from_ref(&p), &self.terminal()).is_ok() {
                return;
            }
        }
        open_path(&p, &self.tx);
    }

    fn terminal(&self) -> String {
        if self.theme.terminal.is_empty() { "xterm".into() } else { self.theme.terminal.clone() }
    }

    fn local_paths(&self, entries: &[Entry]) -> Option<Vec<PathBuf>> {
        entries.iter().map(|e| e.loc.local().map(Path::to_owned)).collect::<Option<Vec<_>>>().filter(|v| !v.is_empty())
    }

    pub fn run(&mut self, c: Cmd) {
        let here = self.cur().loc.clone();
        let chosen = self.chosen();
        let locs: Vec<Loc> = chosen.iter().map(|e| e.loc.clone()).collect();
        let files = here.holds_files();
        // in a list, the files are real even if the place isn't
        let real = files || here.is_list();
        self.dirty = true;
        match c {
            Cmd::Choose => self.choose(),
            Cmd::Options => {
                let Some(c) = &self.chooser else { return };
                let mut menu = Vec::new();
                for (i, (label, _)) in c.filters.iter().enumerate() {
                    menu.push(item("description", "", "", Cmd::Filter(i)).called(label.clone()).on(c.filter == i));
                }
                for (i, (_, label, values, current)) in c.choices.iter().enumerate() {
                    menu.push(line());
                    if values.is_empty() {
                        let on = current == "true";
                        menu.push(item("edit", "", "", Cmd::Choice(i, (!on).to_string())).called(label.clone()).on(on));
                    }
                    for (value, text) in values {
                        menu.push(item("edit", "", "", Cmd::Choice(i, value.clone())).called(format!("{label} · {text}")).on(value == current));
                    }
                }
                self.open_menu(self.pointer.unwrap_or_default(), menu);
            }
            Cmd::Filter(i) => {
                if let Some(c) = &mut self.chooser {
                    c.filter = i;
                    self.arrange_all();
                }
            }
            Cmd::Choice(i, value) => {
                if let Some(c) = &mut self.chooser {
                    c.choices[i].3 = value;
                }
            }
            Cmd::Open if self.chooser.is_some() && !(chosen.len() == 1 && chosen[0].dir) => self.choose(),
            Cmd::Open => {
                if let [one] = &chosen[..] {
                    return self.open(one);
                }
                let (dirs, files): (Vec<_>, Vec<_>) = chosen.into_iter().partition(|e| e.dir);
                if dirs.len() + files.len() > 20 {
                    return self.say(tr("That's a lot to open at once. Pick 20 or fewer.").into(), true);
                }
                files.iter().for_each(|e| self.open(e));
                dirs.into_iter().for_each(|e| self.open_tab(e.loc));
            }
            Cmd::OpenTab => chosen.into_iter().filter(|e| e.dir).take(20).for_each(|e| self.open_tab(e.loc)),
            Cmd::GoTab(l) => self.open_tab(l),
            Cmd::OpenWith => {
                if let Some(files) = self.local_paths(&chosen) {
                    let mime = apps::mime(&chosen[0].name, chosen[0].dir);
                    let tx = self.tx.clone();
                    std::thread::spawn(move || tx(Msg::Apps(apps::all()))); // something may be newly installed
                    self.open_dialog(Kind::OpenWith { files, mime, shown: Vec::new() }, vec![(tr("Search apps"), Field::default(), false)]);
                    self.dialog.as_mut().unwrap().check = Some((tr("Always use it for this type of file"), false));
                    self.filter_apps();
                }
            }
            Cmd::OpenIn(i) => {
                if let (Some(app), Some(files)) = (self.last_apps.get(i).cloned(), self.local_paths(&chosen)) {
                    if let Err(e) = apps::launch(&app, &files, &self.terminal()) {
                        self.say(trf!("Couldn't start {name}: {e}", name = app.name, e), true);
                    }
                }
            }
            Cmd::Cut | Cmd::Copy => {
                if !locs.is_empty() && real {
                    let cut = c == Cmd::Cut;
                    self.cut = if cut { locs.iter().cloned().collect() } else { HashSet::new() };
                    let n = locs.len();
                    self.say(if cut { trn!(n, "{n} item ready to move", "{n} items ready to move") } else { trn!(n, "{n} item ready to paste", "{n} items ready to paste") }, false);
                    self.requests.push(Request::CopyFiles { items: locs, cut });
                }
            }
            Cmd::Paste => self.requests.push(Request::PasteFiles),
            Cmd::CopyPath => {
                let from = if locs.is_empty() { vec![here] } else { locs };
                self.requests.push(Request::CopyText(from.iter().map(Loc::text).collect::<Vec<_>>().join("\n")));
                self.say(tr("Copied the path").into(), false);
            }
            Cmd::Admin(at, dir) => {
                let Some(path) = at.local().map(Path::to_owned) else { return };
                let tx = self.tx.clone();
                std::thread::spawn(move || tx(match actions::admin(&path) {
                    Ok(p) if dir => Msg::Mounted(p),
                    Ok(p) => Msg::AdminFile(p),
                    Err(e) => Msg::Notice(Err(e)),
                }));
            }
            Cmd::NewDocument | Cmd::Scripts => {
                let scripts = c == Cmd::Scripts;
                let dir = if scripts { loc::data_home().join("flamenco-files/scripts") } else { loc::home().join("Templates") };
                let mut menu = Vec::new();
                if !scripts { menu.push(item("note_add", "Empty file", "", Cmd::NewFile)); }
                for path in actions::candidates(dir, scripts) {
                    let name = Loc::Local(path.clone()).file_name();
                    let action = if scripts { Cmd::Script(path) } else { Cmd::Template(path) };
                    menu.push(item(if scripts { "terminal" } else { "note_add" }, "", "", action).called(name));
                }
                self.open_menu(self.pointer.unwrap_or_default(), menu);
            }
            Cmd::Script(path) => {
                let mut args = vec![path.into_os_string()];
                args.extend(self.local_paths(&chosen).into_iter().flatten().map(PathBuf::into_os_string));
                if let Err(e) = apps::start(&args, here.local()) { self.say(e.to_string(), true); }
            }
            Cmd::Template(path) => {
                let mut f = Field::default();
                let name = Loc::Local(path.clone()).file_name();
                f.set(&name, false);
                f.select_first(util::split_ext(&name).0.chars().count());
                self.open_dialog(Kind::Template(here, path), vec![(tr("Name"), f, false)]);
            }
            Cmd::Rename if chosen.len() > 1 && real && !self.in_trash() && self.local_paths(&chosen).is_some() => {
                let mut f = Field::default();
                f.set("[original] [n]", true);
                self.open_dialog(Kind::Batch(chosen, util::date(util::now(), "%Y-%m-%d")), vec![
                    (tr("Pattern  [original]  [n]  [date]"), f, false),
                    (tr("Find instead of using a pattern"), Field::default(), false),
                    (tr("Replace with"), Field::default(), false),
                ]);
            }
            Cmd::Rename => {
                if let ([one], true, false) = (&chosen[..], real, self.in_trash()) {
                    if one.loc.is_root() {
                        return;
                    }
                    let mut f = Field::default();
                    f.set(one.name.clone(), false);
                    // the extension usually stays
                    let stem = if one.dir { &one.name } else { util::split_ext(&one.name).0 };
                    f.select_first(stem.chars().count());
                    let (one, at) = (one.clone(), self.first_chosen());
                    self.back_to_files();
                    self.show_item(at);
                    self.rename = Some(Rename { entry: one, field: f, error: None, shake: None });
                    self.focus = Focus::Name;
                    self.blink = Instant::now();
                }
            }
            Cmd::Trash if !real => {}
            Cmd::Trash if self.in_trash() => self.run(Cmd::Delete),
            Cmd::Trash => match self.local_paths(&chosen) {
                Some(p) => ops::trash(&self.jobs_tx, p),
                // servers have no trash
                None => self.run(Cmd::Delete),
            },
            Cmd::Delete => {
                if !locs.is_empty() && real {
                    self.open_dialog(Kind::Delete(locs), Vec::new());
                }
            }
            Cmd::Restore => {
                if let Some(p) = self.local_paths(&chosen) {
                    if let Err(e) = ops::restore(&self.jobs_tx, p) {
                        self.say(e, true);
                    }
                }
            }
            Cmd::EmptyTrash => self.open_dialog(Kind::Empty, Vec::new()),
            Cmd::NewFolder | Cmd::NewFile if files && !self.in_trash() => {
                let folder = c == Cmd::NewFolder;
                let mut name = if folder { tr("New folder") } else { tr("New file.txt") }.to_owned();
                while self.cur().all.iter().any(|e| e.name == name) {
                    name = util::next_name(&name);
                }
                let mut f = Field::default();
                f.set(name, true);
                self.open_dialog(if folder { Kind::NewFolder(here) } else { Kind::NewFile(here) }, vec![(tr("Name"), f, false)]);
            }
            Cmd::NewFolder | Cmd::NewFile => {}
            Cmd::Link => {
                for e in chosen {
                    let (Some(dir), Loc::Local(p)) = (e.loc.parent(), e.loc) else { continue };
                    let to = dir.join(&trf!("Link to {name}", name = e.name));
                    ops::quick(&self.jobs_tx, tr("Creating a link").into(), move |v| {
                        let to = ops::free_name(v, &to)?;
                        let Loc::Local(at) = &to else { return Err(Fail::NotFound) };
                        std::os::unix::fs::symlink(&p, at)?;
                        Ok((Some(Undo::Copy(vec![at.clone()])), to.parent().into_iter().collect()))
                    });
                }
            }
            Cmd::Extract | Cmd::UnlockArchive => {
                let paths = self.local_paths(&chosen).into_iter().flatten().filter(|p| ops::is_archive(&p.to_string_lossy())).collect();
                if c == Cmd::Extract { ops::extract(&self.jobs_tx, paths, String::new()); }
                else { self.open_dialog(Kind::Unlock(paths), vec![(tr("Password"), Field::default(), true)]); }
            }
            Cmd::Compress => {
                if let Some(p) = self.local_paths(&chosen) {
                    let name = if chosen.len() == 1 { chosen[0].name.clone() } else if files { here.name() } else { tr("Files").into() };
                    let mut f = Field::default();
                    f.set(if chosen.len() == 1 && !chosen[0].dir { util::split_ext(&name).0 } else { &name }, true);
                    self.open_dialog(Kind::Compress(p, 0), vec![(tr("Name"), f, false), (tr("Password (optional, ZIP only)"), Field::default(), true)]);
                }
            }
            Cmd::Properties => self.properties(chosen),
            Cmd::Terminal => {
                let at = match &chosen[..] {
                    [e] if e.dir => e.loc.clone(),
                    [e, ..] if !files => e.loc.parent().unwrap_or(here),
                    _ => here,
                };
                match at.local() {
                    Some(dir) => {
                        if let Err(e) = apps::open_terminal(&self.theme.terminal, dir) {
                            self.say(trf!("Couldn't start the terminal: {e}", e), true);
                        }
                    }
                    None => self.say(tr("Terminals can't start here").into(), true),
                }
            }
            Cmd::Bookmark => {
                let at = match &chosen[..] {
                    [e] if e.dir => e.loc.clone(),
                    _ => here,
                };
                let on = !self.bookmarks.iter().any(|b| b.loc == at);
                self.bookmark(&at, on);
            }
            Cmd::Label(at) => {
                let mut f = Field::default();
                if let Some(b) = self.bookmarks.iter().find(|b| b.loc == at) { f.set(&b.name,true); }
                self.open_dialog(Kind::Label(at), vec![(tr("Name"),f,false)]);
            }
            Cmd::Unbookmark(l) => self.bookmark(&l, false),
            Cmd::SelectAll => {
                let t = self.cur_mut();
                t.selected = t.items.iter().map(|e| e.loc.clone()).collect();
            }
            Cmd::Hidden => {
                self.config.hidden ^= true;
                self.arrange_all();
                if self.cur().digging() {
                    self.start_search();
                }
            }
            Cmd::FoldersFirst => {
                self.config.folders_first ^= true;
                self.arrange_all();
            }
            Cmd::SortBy(s) => {
                self.change_view(|v| (v.sort, v.reverse) = (s, false));
            }
            Cmd::Reverse => {
                self.change_view(|v| v.reverse ^= true);
            }
            Cmd::Grid(g) => {
                if self.cur().view.grid != g {
                    self.back_to_files();
                    self.change_view(|v| v.grid = g);
                    // opened folders only show in the list
                    self.arrange(self.tab, false);
                    let t = self.cur_mut();
                    (t.entered, t.from) = (Instant::now(), 0.0);
                    t.scroll.jump(0.0);
                }
            }
            Cmd::Zoom(z) => {
                self.change_view(|v| {
                    let (size, step, min, max, default) = if v.grid { (&mut v.zoom, 16.0, 48.0, 160.0, 88.0) } else { (&mut v.list_zoom, 6.0, 18.0, 48.0, 24.0) };
                    *size = if z == 0 { default } else { (*size + step * z as f32).clamp(min, max) };
                });
            }
            Cmd::Refresh => {
                self.pictures.retain(|_, p| p.is_some());
                self.load(self.tab);
            }
            Cmd::Undo | Cmd::Redo => {
                let back = c == Cmd::Undo;
                let Some(u) = (if back { self.undo.pop() } else { self.redo.pop() }) else {
                    return self.say(if back { tr("There's nothing to undo") } else { tr("There's nothing to redo") }.into(), false);
                };
                if let Some(t) = &mut self.toast {
                    t.until = Instant::now();
                }
                ops::undo(&self.jobs_tx, u, if back { Way::Undone } else { Way::Redone });
            }
            Cmd::Preview => self.toggle_preview(),
            Cmd::Reveal => {
                if let Some((at, dir)) = locs.first().and_then(|l| Some((l.clone(), l.parent()?))) {
                    self.go(dir);
                    self.cur_mut().expect = vec![at];
                }
            }
            Cmd::Star(on) => {
                let r = places::change_stars(|s| {
                    s.retain(|s| !locs.contains(&s.0));
                    if on {
                        s.extend(chosen.iter().map(|e| (e.loc.clone(), e.dir)));
                    }
                });
                match r {
                    Ok(s) => self.stars = s,
                    Err(e) => return self.say(trf!("Couldn't save the stars: {e}", e = Fail::from(e)), true),
                }
                self.watch(); // the folder they're in may be new
                self.reload(&Loc::Starred);
            }
            Cmd::ForgetRecent => {
                if let Err(e) = places::forget_recent(&locs) {
                    return self.say(trf!("Couldn't change the list: {e}", e = Fail::from(e)), true);
                }
                self.reload(&Loc::Recent);
            }
            Cmd::Settings => self.open_dialog(Kind::Settings, Vec::new()),
            Cmd::ViewEverywhere => {
                self.config.view = self.cur().view;
                self.new_views.clear();
                self.views.clear();
                self.views.save();
                for i in 0..self.tabs.len() {
                    self.tabs[i].view = self.view_for(&self.tabs[i].loc);
                }
                self.arrange_all();
                self.close_dialog();
                self.say(tr("Every folder now looks like this one").into(), false);
            }
            Cmd::Columns => {
                let at = self.hits.iter().find(|h| h.act == Act::MainMenu).map(|h| (h.rect.right(), h.rect.bottom() + 6.0));
                let items = self.columns_menu();
                self.open_menu(at.unwrap_or_default(), items);
            }
            Cmd::Column(kind) => {
                let c = &mut self.config.columns;
                match c.iter().position(|c| c.kind == kind) {
                    Some(i) => drop(c.remove(i)),
                    None => {
                        c.push(Column { kind, width: config::default_width(kind) });
                        // always in the same order
                        c.sort_by_key(|c| COLUMNS.iter().position(|k| k.0 == c.kind));
                    }
                }
            }
            Cmd::When(w) => self.change_filter(|f| f.when = w),
            Cmd::What(w) => self.change_filter(|f| f.what = w),
            Cmd::Dates => {
                let (from, to) = match self.cur().filter.when {
                    When::Between(a, b) => (Some(a).filter(|a| *a > i64::MIN), Some(b).filter(|b| *b < i64::MAX).map(|b| b - 1)),
                    _ => (Some(util::days_ago(6)), Some(util::now())),
                };
                let field = |d: Option<i64>| {
                    let mut f = Field::default();
                    f.set(d.map_or(String::new(), |d| util::date(d, "%Y-%m-%d")), true);
                    f
                };
                self.open_dialog(Kind::Dates, vec![(tr("From, like 2026-01-31"), field(from), false), (tr("Until, or empty for today"), field(to), false)]);
            }
            Cmd::Connect => self.connect_dialog("", None),
            Cmd::Disconnect(host) => {
                vfs::forget(&host);
                self.leave_server(&host);
                self.say(trf!("Signed out of {host}", host), false);
            }
            Cmd::Forget(host) => {
                vfs::forget(&host);
                for s in self.config.servers.iter().filter(|s| s.host == host && s.keyring) {
                    let (h, u) = (s.host.clone(), s.user.clone());
                    std::thread::spawn(move || places::keyring_clear(&h, &u));
                }
                self.config.servers.retain(|s| s.host != host);
                self.leave_server(&host);
            }
            Cmd::MountLocked(device) => self.open_dialog(Kind::Luks(device), vec![(tr("Password"), Field::default(), true)]),
            Cmd::Mount(device) => {
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let result = if device.contains("://") { places::connect_remote(&device, "", "", false) } else { places::mount(&device) };
                    tx(match result {
                        Ok(p) => Msg::Mounted(p),
                        Err(e) => Msg::Notice(Err(e)),
                    })
                });
            }
            Cmd::Eject(device, off) => {
                // a watched folder keeps the drive busy
                let at = self.drives.iter().find(|d| d.device == device).and_then(|d| d.path.clone());
                for i in 0..self.tabs.len() {
                    if at.as_ref().is_some_and(|a| self.tabs[i].loc.local().is_some_and(|p| p.starts_with(a))) {
                        let was = std::mem::replace(&mut self.tab, i);
                        self.go(Loc::Local(loc::home()));
                        self.tab = was;
                    }
                }
                let tx = self.tx.clone();
                std::thread::spawn(move || tx(Msg::Notice(places::eject(&device, off))));
            }
            Cmd::Sidebar => {
                self.config.sidebar ^= true;
                self.side.to(self.config.sidebar as u8 as f32, Instant::now(), self.theme.motion.enter);
            }
            Cmd::Search => {
                self.focus = Focus::Search;
                self.blink = Instant::now();
                let q = &mut self.cur_mut().query;
                q.all = !q.text.is_empty();
            }
            Cmd::EditPath => {
                self.path.set(here.text(), true);
                self.focus = Focus::Path;
                self.blink = Instant::now();
            }
            Cmd::NewTab => self.open_tab(here),
            Cmd::CloseTab => self.close_tab(self.tab),
            Cmd::NewWindow => {
                let me = std::env::current_exe().unwrap_or_else(|_| "flamenco-files".into());
                let at = here.uri();
                if let Err(e) = apps::start(&[me.into(), "--new-window".into(), at.into()], None) {
                    self.say(trf!("Couldn't open a window: {e}", e), true);
                }
            }
            Cmd::Shortcuts => self.open_dialog(Kind::Shortcuts, Vec::new()),
            Cmd::ShellSettings => {
                if apps::start(&["flamenco".into(), "settings".into(), "appearance".into()], None).is_err() {
                    self.say(tr("Flamenco Shell isn't installed").into(), true);
                }
            }
            Cmd::Fullscreen => self.requests.push(Request::Fullscreen),
            Cmd::Quit => self.requests.push(Request::Close),
        }
    }

    fn change_filter(&mut self, change: impl FnOnce(&mut Filter)) {
        let t = self.cur_mut();
        change(&mut t.filter);
        if t.filter.text {
            t.deep = true;
        }
        self.start_search();
    }

    /// Enter, or a click somewhere else (`gently`: then a bad name is dropped).
    fn finish_rename(&mut self, gently: bool) {
        let Some(r) = &self.rename else { return };
        let (name, from, was) = (r.field.text.trim().to_owned(), r.entry.loc.clone(), r.entry.name.clone());
        let Some(dir) = from.parent().filter(|_| name != was) else { return self.back_to_files() };
        let to = dir.join(&name);
        let t = self.cur();
        let taken = || t.all.iter().chain(t.branches.values().flatten()).chain(t.items.iter()).any(|e| e.loc == to);
        let problem = name_problem(&name).or_else(|| taken().then_some(tr("Something here already has that name")));
        if let Some(p) = problem {
            if gently {
                self.back_to_files();
                return self.say(trf!("“{name}” keeps its name: {why}", name = was, why = p), true);
            }
            let r = self.rename.as_mut().expect("seen above");
            (r.error, r.shake) = (Some(p), Some(Instant::now()));
            return;
        }
        self.back_to_files();
        self.cur_mut().expect = vec![to.clone()];
        ops::quick(&self.jobs_tx, trf!("Renaming to “{name}”", name), move |v| {
            v.rename(&from, &to, false)?.ok_or(Fail::Other(tr("it's on another drive").into()))?;
            Ok((Some(Undo::Move(vec![(to, from)])), vec![dir]))
        });
    }

    fn leave_server(&mut self, host: &str) {
        for i in 0..self.tabs.len() {
            if matches!(&self.tabs[i].loc, Loc::Smb { host: h, .. } if h == host) {
                let was = std::mem::replace(&mut self.tab, i);
                self.go(Loc::network());
                self.tab = was;
            }
        }
    }

    fn bookmark(&mut self, at: &Loc, on: bool) {
        if let Err(e) = places::set_bookmark(at, on) {
            return self.say(trf!("Couldn't change the bookmarks: {e}", e), true);
        }
        self.bookmarks = places::bookmarks(&self.standard);
        let name = at.name();
        self.say(if on { trf!("Bookmarked “{name}”", name) } else { trf!("Removed the bookmark for “{name}”", name) }, false);
    }

    fn properties(&mut self, mut entries: Vec<Entry>) {
        if entries.is_empty() {
            match Vfs::default().stat(&self.cur().loc) {
                Ok(e) if self.cur().loc.local().is_some() => entries.push(e),
                _ => return,
            }
        }
        let (id, stop) = (next(), Arc::new(AtomicBool::new(false)));
        let locs: Vec<Loc> = entries.iter().map(|e| e.loc.clone()).collect();
        let (tx, halt) = (self.tx.clone(), stop.clone());
        std::thread::spawn(move || {
            let (mut v, mut sum) = (Vfs::for_job(), (0, 0, 0));
            for l in &locs {
                if v.measure(l, &mut sum, &|| halt.load(Relaxed)) == Err(Fail::Cancelled) {
                    return;
                }
                tx(Msg::Measured { id, sum, done: false });
            }
            tx(Msg::Measured { id, sum, done: true });
        });
        let mut lines = Vec::new();
        let mut mode = None;
        let h24 = self.theme.h24;
        let full = |s| util::date(s, if h24 { "%-d %B %Y, %H:%M" } else { "%-d %B %Y, %-I:%M %p" });
        if let [e] = &entries[..] {
            let label = apps::kind(&e.name, e.dir).label;
            lines.push((tr("Type").into(), if e.dir { label.into() } else { format!("{label} ({})", apps::mime(&e.name, false)) }));
            if let Some(p) = e.loc.parent() {
                lines.push((tr("Location").into(), p.text()));
            }
            if e.modified > 0 {
                lines.push((tr("Modified").into(), full(e.modified)));
            }
            if let Some(p) = e.loc.local() {
                use std::os::unix::fs::MetadataExt;
                if let Ok(t) = std::fs::read_link(p) {
                    lines.push((tr("Links to").into(), t.to_string_lossy().into_owned()));
                }
                if let Some(o) = ops::trash_origin(p).filter(|_| self.in_trash()) {
                    lines.push((tr("Came from").into(), o.to_string_lossy().into_owned()));
                }
                if let Ok(m) = std::fs::symlink_metadata(p) {
                    if let Some(c) = m.created().ok().and_then(|c| c.duration_since(std::time::UNIX_EPOCH).ok()) {
                        lines.push((tr("Created").into(), full(c.as_secs() as i64)));
                    }
                    lines.push((tr("Owner").into(), format!("{} · {}", user_name(m.uid()), group_name(m.gid()))));
                    mode = (!m.is_symlink()).then_some(m.mode() & 0o777);
                }
            }
        }
        self.open_dialog(Kind::Properties { entries, sum: (0, 0, 0), done: false, id, stop, lines, mode }, Vec::new());
    }

    // ── Servers ──

    fn sign_in(&mut self, host: &str, then: Loc) {
        let saved = self.config.servers.iter().find(|s| s.host == host).cloned();
        match saved {
            // it said no to nobody, so ask the keyring who we are
            Some(s) if s.keyring && vfs::login(host).is_none() => {
                let (tx, host) = (self.tx.clone(), host.to_owned());
                std::thread::spawn(move || {
                    let login = places::keyring_find(&host, &s.user).map(|password| Login { user: s.user, password, domain: s.domain });
                    tx(Msg::Keyring { host, login, then });
                });
            }
            _ => {
                let again = vfs::login(host).is_some();
                self.connect_dialog(host, Some(then));
                if let (true, Some(d)) = (again, &mut self.dialog) {
                    d.error = Some(tr("The server didn't accept that name and password").into());
                    d.shake = Some(Instant::now());
                }
            }
        }
    }

    fn connect_dialog(&mut self, host: &str, then: Option<Loc>) {
        if self.dialog.is_some() {
            return;
        }
        let saved = self.config.servers.iter().find(|s| s.host == host).cloned();
        let known = vfs::login(host);
        let user = known.as_ref().map(|l| l.user.clone()).or(saved.as_ref().map(|s| s.user.clone())).unwrap_or_default();
        let domain = known.map(|l| l.domain).or(saved.as_ref().map(|s| s.domain.clone())).unwrap_or_default();
        let field = |s: &str| {
            let mut f = Field::default();
            f.set(s, false);
            f
        };
        let focus = if host.is_empty() { 0 } else if user.is_empty() { 1 } else { 2 };
        self.open_dialog(
            Kind::Connect(then),
            vec![
                (tr("Server (SMB, SFTP, FTP or WebDAV URL)"), field(host), false),
                (tr("User name (empty for a guest)"), field(&user), false),
                (tr("Password"), Field::default(), true),
                (tr("Workgroup or domain (optional)"), field(&domain), false),
            ],
        );
        let d = self.dialog.as_mut().unwrap();
        d.focus = focus;
        d.check = Some((tr("Remember the password in the keyring"), saved.is_some_and(|s| s.keyring)));
    }

    /// Signed in: try again wherever we were stopped, or go there.
    fn retry(&mut self, to: &Loc) {
        let mut any = false;
        for i in 0..self.tabs.len() {
            if self.tabs[i].loc == *to {
                self.tabs[i].fail = None;
                self.load(i);
                any = true;
            }
        }
        if !any {
            self.go(to.clone());
        }
    }

    // ── Dialogs ──

    fn open_dialog(&mut self, kind: Kind, fields: Vec<(&'static str, Field, bool)>) {
        self.close_menu();
        let mut show = Anim::new(0.0);
        show.to(1.0, Instant::now(), self.theme.motion.enter);
        self.blink = Instant::now();
        self.dialog = Some(Dialog { kind, fields, focus: 0, check: None, error: None, scroll: 0.0, show, shake: None });
    }

    fn close_dialog(&mut self) {
        if let Some(mut d) = self.dialog.take() {
            if let Kind::Properties { stop, .. } = &d.kind {
                stop.store(true, Relaxed);
            }
            if let Kind::Conflict(q) = &d.kind {
                let _ = q.reply.send((Choice::Cancel, false)); // no effect if it was answered
            }
            d.show.to(0.0, Instant::now(), self.theme.motion.exit);
            self.old_dialog = Some(d);
        }
        self.dirty = true;
        self.next_question();
    }

    fn refuse(&mut self, why: &str) {
        if let Some(d) = &mut self.dialog {
            d.error = Some(why.into());
            d.shake = Some(Instant::now());
        }
    }

    fn accept(&mut self) {
        let Some(d) = &mut self.dialog else { return };
        let text = |i: usize| d.fields.get(i).map_or(String::new(), |f| f.1.text.trim().to_owned());
        let name = text(0);
        if matches!(d.kind, Kind::Unlock(_) | Kind::Compress(..)) {
            let password = &d.fields.last().unwrap().1.text;
            if password.len() > 1023 || password.contains(['\r', '\n', '\0']) {
                return self.refuse(tr("Use a single line of up to 1023 bytes for the password"));
            }
        }
        if matches!(d.kind, Kind::Batch(..)) && d.fields[0].1.text.is_empty() && d.fields[1].1.text.is_empty() {
            return self.refuse(tr("Give it a name"));
        }
        if matches!(d.kind, Kind::NewFolder(_) | Kind::NewFile(_) | Kind::Template(..) | Kind::Compress(..)) {
            if let Some(problem) = name_problem(&name) {
                return self.refuse(problem);
            }
        }
        let taken = |ui: &Self, n: &str| ui.cur().all.iter().any(|e| e.name == n);
        match &d.kind {
            Kind::SaveAs(dir) => {
                let file_name = &d.fields[0].1.text;
                if let Some(problem) = name_problem(file_name) {
                    return self.refuse(problem);
                }
                let dest = dir.join(file_name);
                let Some(p) = dest.local() else { return };
                if p.is_dir() {
                    return self.refuse(tr("That folder is already there"));
                }
                if p.symlink_metadata().is_ok() {
                    return self.open_dialog(Kind::Overwrite(dest), Vec::new());
                }
                if let Some(c) = &self.chooser {
                    c.finish(&[dest]);
                    self.requests.push(Request::Close);
                }
            }
            Kind::Overwrite(dest) => {
                if let Some(c) = &self.chooser {
                    c.finish(std::slice::from_ref(dest));
                    self.requests.push(Request::Close);
                }
            }
            Kind::Batch(entries, date) => {
                let mut pairs = Vec::new();
                let mut targets = HashSet::new();
                for (i, e) in entries.iter().enumerate() {
                    let new = d.preview_name(e, i, date);
                    if let Some(problem) = name_problem(&new) { return self.refuse(problem); }
                    let Some(from) = e.loc.local() else { return };
                    if from.file_name().is_none() { return self.refuse(tr("That name is reserved")); }
                    let to = from.with_file_name(new);
                    if !targets.insert(to.clone()) { return self.refuse(tr("Two items would have the same name")); }
                    if from != to { pairs.push((from.to_owned(), to)); }
                }
                if pairs.is_empty() { return self.refuse(tr("No names would change")); }
                ops::quick(&self.jobs_tx, tr("Rename").into(), move |_| {
                    let undo: Vec<_> = pairs.iter().map(|(a, b)| (Loc::Local(b.clone()), Loc::Local(a.clone()))).collect();
                    let touched = undo.iter().filter_map(|(a, _)| a.parent()).collect();
                    actions::rename(pairs)?;
                    Ok((Some(Undo::Move(undo)), touched))
                });
            }
            Kind::Template(dir, source) => {
                let (dir, source, at) = (dir.clone(), source.clone(), dir.join(&name));
                ops::quick(&self.jobs_tx, tr("New file").into(), move |_| {
                    let dest = at.local().ok_or(Fail::NotFound)?;
                    actions::template(&source, dest)?;
                    Ok((Some(Undo::Copy(vec![dest.to_owned()])), vec![dir]))
                });
            }
            Kind::Ownership(path, mode, initial) => {
                let (path, mode, change) = (path.clone(), *mode, name != *initial);
                let recursive = d.check.is_some_and(|c| c.1);
                ops::quick(&self.jobs_tx, tr("Permissions").into(), move |_| {
                    if change {
                        let result = std::process::Command::new("chgrp").arg("--").arg(name).arg(&path).output()?;
                        if !result.status.success() { return Err(Fail::Other(String::from_utf8_lossy(&result.stderr).into_owned())); }
                    }
                    if recursive { actions::permissions(&path, mode)?; }
                    let at = Loc::Local(path);
                    Ok((None, at.parent().into_iter().chain([at]).collect()))
                });
            }
            Kind::Unlock(paths) => ops::extract(&self.jobs_tx, paths.clone(), d.fields[0].1.text.clone()),
            Kind::NewFolder(dir) | Kind::NewFile(dir) => {
                let folder = matches!(d.kind, Kind::NewFolder(_));
                let (at, dir) = (dir.join(&name), dir.clone());
                if taken(self, &name) {
                    return self.refuse(tr("Something here already has that name"));
                }
                self.cur_mut().expect = vec![at.clone()];
                ops::quick(&self.jobs_tx, trf!("Creating “{name}”", name), move |v| {
                    if folder { v.mkdir(&at)? } else { v.new_file(&at)? }
                    Ok((at.local().map(|p| Undo::Copy(vec![p.to_owned()])), vec![dir]))
                });
            }
            Kind::Dates => {
                let until = text(1);
                let from = if name.is_empty() { Some(i64::MIN) } else { util::day(&name) };
                let to = if until.is_empty() { Some(i64::MAX) } else { util::day_after(&until) };
                let (Some(from), Some(to)) = (from, to) else { return self.refuse(tr("Write dates like 2026-01-31")) };
                if from >= to {
                    return self.refuse(tr("The first date has to come before the last"));
                }
                self.close_dialog();
                let when = if (from, to) == (i64::MIN, i64::MAX) { When::Any } else { When::Between(from, to) };
                return self.change_filter(|f| f.when = when);
            }
            Kind::Compress(items, format) => {
                let dir = items[0].parent().unwrap_or(Path::new("/"));
                let password = d.fields[1].1.text.clone();
                if !password.is_empty() && *format != 0 {
                    return self.refuse(tr("Choose ZIP to set a password"));
                }
                ops::compress(&self.jobs_tx, items.clone(), dir.join(name + FORMATS[*format]), password);
            }
            Kind::Luks(device) => {
                let (device, password, tx) = (device.clone(), d.fields[0].1.text.clone(), self.tx.clone());
                std::thread::spawn(move || {
                    tx(match places::unlock(&device, &password) {
                        Ok(p) => Msg::Mounted(p),
                        Err(e) => Msg::Notice(Err(e)),
                    })
                });
            }
            Kind::Label(at) => {
                if let Err(e) = places::edit_bookmark(at, Some(&name), None) {
                    return self.refuse(&e.to_string());
                }
                self.bookmarks = places::bookmarks(&self.standard);
            }
            Kind::Connect(then) => {
                if let Some(uri) = places::remote_uri(&name) {
                    let (tx, user, password, keep) = (self.tx.clone(), text(1), d.fields[2].1.text.clone(), d.check.is_some_and(|c| c.1));
                    self.close_dialog();
                    std::thread::spawn(move || {
                        tx(match places::connect_remote(&uri, &user, &password, keep) {
                            Ok(p) => Msg::Mounted(p),
                            Err(e) => Msg::Notice(Err(e)),
                        })
                    });
                    return;
                }
                let address = if name.contains("://") || name.starts_with("\\\\") { name.clone() } else { format!("smb://{name}") };
                let to = match Loc::parse(&address, None) {
                    Some(l @ Loc::Smb { .. }) if !l.is_network() => l,
                    _ => return self.refuse(tr("Type the server's name or address")),
                };
                let Loc::Smb { host, .. } = &to else { return };
                let (host, user, domain) = (host.clone(), text(1), text(3));
                let password = d.fields[2].1.text.clone();
                let keep = d.check.is_some_and(|c| c.1) && !user.is_empty() && !password.is_empty();
                // back to exactly where the server stopped us
                let to = then.clone().filter(|t| matches!(t, Loc::Smb { host: h, .. } if *h == host)).unwrap_or(to);
                if user.is_empty() {
                    vfs::forget(&host);
                } else {
                    vfs::set_login(&host, Login { user: user.clone(), password: password.clone(), domain: domain.clone() });
                }
                self.config.servers.retain(|s| s.host != host);
                self.config.servers.push(Server { host: host.clone(), user: user.clone(), domain, keyring: keep });
                if keep {
                    let tx = self.tx.clone();
                    std::thread::spawn(move || {
                        if !places::keyring_store(&host, &user, &password) {
                            tx(Msg::Notice(Err(tr("Couldn't save the password: secret-tool or a keyring is missing").into())));
                        }
                    });
                }
                self.close_dialog();
                return self.retry(&to);
            }
            Kind::Delete(items) => ops::delete(&self.jobs_tx, items.clone(), self.mounts()),
            Kind::Empty => ops::empty_trash(&self.jobs_tx, self.mounts()),
            Kind::OpenWith { shown, .. } => {
                if !shown.is_empty() {
                    return self.pick(0);
                }
                return;
            }
            Kind::Conflict(q) => {
                let c = if q.mixed { Choice::KeepBoth } else { Choice::Replace };
                return self.answer(c);
            }
            Kind::Properties { .. } | Kind::Shortcuts | Kind::Settings => {}
        }
        self.close_dialog();
    }

    fn answer(&mut self, c: Choice) {
        if let Some(Dialog { kind: Kind::Conflict(q), check, .. }) = &self.dialog {
            let _ = q.reply.send((c, check.is_some_and(|c| c.1)));
            self.close_dialog();
        }
    }

    fn filter_apps(&mut self) {
        let all = &self.apps;
        let Some(d) = &mut self.dialog else { return };
        let q = d.fields.first().map_or(String::new(), |f| f.1.text.trim().to_lowercase());
        d.scroll = 0.0;
        if let Kind::OpenWith { mime, shown, .. } = &mut d.kind {
            let mut list = apps::for_mime(mime, all);
            let rest: Vec<App> = all.iter().filter(|a| !list.iter().any(|l| l.id == a.id)).cloned().collect();
            list.extend(rest);
            list.retain(|a| a.name.to_lowercase().contains(&q));
            *shown = list;
        }
    }

    fn pick(&mut self, i: usize) {
        match &mut self.dialog {
            Some(Dialog { kind: Kind::Properties { entries, mode: Some(mode), .. }, .. }) => {
                use std::os::unix::fs::MetadataExt;
                let Some(path) = entries[0].loc.local().map(Path::to_owned) else { return };
                let Ok(meta) = std::fs::metadata(&path) else { return };
                let group = group_name(meta.gid());
                let mut f = Field::default();
                f.set(&group, true);
                let kind = Kind::Ownership(path, *mode, group);
                self.close_dialog();
                self.open_dialog(kind, vec![(tr("Group name or ID"), f, false)]);
                if meta.is_dir() {
                    self.dialog.as_mut().unwrap().check = Some((tr("Apply folder permissions to all contents"), false));
                }
            }
            Some(Dialog { kind: Kind::Compress(_, format), .. }) => *format = i,
            Some(Dialog { kind: Kind::OpenWith { files, mime, shown }, check, .. }) => {
                let (Some(app), files, mime) = (shown.get(i).cloned(), files.clone(), mime.clone()) else { return };
                let always = check.is_some_and(|c| c.1);
                self.close_dialog();
                if let Err(e) = apps::launch(&app, &files, &self.terminal()) {
                    return self.say(trf!("Couldn't start {name}: {e}", name = app.name, e), true);
                }
                if always {
                    match apps::set_default(&app.id, &mime) {
                        Ok(()) => self.say(trf!("{name} now opens these files", name = app.name), false),
                        Err(e) => self.say(trf!("Couldn't save the choice: {e}", e), true),
                    }
                }
            }
            _ => {}
        }
    }

    fn toggle_mode(&mut self, bit: u32) {
        let Some(Dialog { kind: Kind::Properties { entries, mode: Some(m), .. }, .. }) = &mut self.dialog else { return };
        use std::os::unix::fs::PermissionsExt;
        let Some(p) = entries[0].loc.local() else { return };
        let r = std::fs::metadata(p).and_then(|now| {
            // keep setuid and the like as they are
            let new = now.permissions().mode() & 0o7777 ^ bit;
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(new)).map(|()| new & 0o777)
        });
        match r {
            Ok(new) => *m = new,
            Err(e) => self.refuse(&trf!("Couldn't change it: {e}", e = Fail::from(e))),
        }
    }

    // ── Menus ──

    pub fn close_menu(&mut self) {
        if let Some(mut m) = self.menu.take() {
            m.show.to(0.0, Instant::now(), self.theme.motion.exit);
            self.old_menu = Some(m);
        }
    }

    fn open_menu(&mut self, at: (f32, f32), mut items: Vec<MenuItem>) {
        // no lines at the ends, or two in a row
        let mut last = true;
        items.retain(|i| {
            let line = i.cmd.is_none();
            !(std::mem::replace(&mut last, line) && line)
        });
        if items.last().is_some_and(|i| i.cmd.is_none()) {
            items.pop();
        }
        self.close_menu();
        if items.is_empty() {
            return;
        }
        let mut show = Anim::new(0.0);
        show.to(1.0, Instant::now(), self.theme.motion.enter);
        self.menu = Some(Menu { items, at, sel: None, show });
    }

    fn item_menu(&mut self) -> Vec<MenuItem> {
        let c = self.chosen();
        let (n, one) = (c.len(), c.len() == 1);
        let local = c.iter().all(|e| e.loc.local().is_some());
        let dirs = c.iter().all(|e| e.dir);
        let list = self.cur().loc.is_list();
        if !self.cur().loc.holds_files() && !list {
            return vec![item("folder_open", "Open", "Enter", Cmd::Open), item("tab", "Open in a new tab", "", Cmd::OpenTab)];
        }
        if self.in_trash() {
            return vec![
                item("restore_from_trash", "Put back", "", Cmd::Restore),
                line(),
                item("info", "Properties", "Alt+Enter", Cmd::Properties),
                line(),
                item("delete_forever", "Delete for good", "Del", Cmd::Delete).danger(),
            ];
        }
        let mut m = vec![item(if dirs { "folder_open" } else { "open_in_new" }, "Open", "Enter", Cmd::Open)];
        if dirs {
            m.push(item("tab", "Open in a new tab", "Ctrl+Enter", Cmd::OpenTab));
        }
        if local && !dirs {
            let mime = apps::mime(&c[0].name, c[0].dir);
            self.last_apps = apps::for_mime(&mime, &self.apps);
            self.last_apps.truncate(3);
            if let Some(a) = self.last_apps.first() {
                m[0].label = trf!("Open with {name}", name = a.name);
            }
            for (i, app) in self.last_apps.iter().enumerate().skip(1) {
                m.push(item("apps", "", "", Cmd::OpenIn(i)).called(trf!("Open with {name}", name = app.name)));
            }
        }
        if local {
            m.push(item("apps", "Other app…", "", Cmd::OpenWith));
        }
        if one && real_file(&c[0]) {
            m.push(item("visibility", "Preview", "Space", Cmd::Preview));
        }
        if one && (list || self.cur().digging()) {
            m.push(item("folder_open", "Show the folder it's in", "", Cmd::Reveal));
        }
        if self.cur().loc == Loc::Recent {
            m.push(item("remove", "Remove from recent", "", Cmd::ForgetRecent));
        }
        m.extend([line(), item("content_cut", "Cut", "Ctrl+X", Cmd::Cut), item("content_copy", "Copy", "Ctrl+C", Cmd::Copy)]);
        m.push(item("link", "Copy path", "Ctrl+Shift+C", Cmd::CopyPath));
        m.push(line());
        if one || local {
            m.push(item("edit", "Rename", "F2", Cmd::Rename));
        }
        if local {
            if c.iter().any(|e| !e.dir && ops::is_archive(&e.name)) {
                m.push(item("unarchive", "Extract here", "", Cmd::Extract));
                m.push(item("unarchive", "Extract with password…", "", Cmd::UnlockArchive));
            }
            if one { m.push(item("folder_open", "Open as administrator", "", Cmd::Admin(c[0].loc.clone(), dirs))); }
            if !actions::candidates(loc::data_home().join("flamenco-files/scripts"), true).is_empty() {
                m.push(item("terminal", "Scripts…", "", Cmd::Scripts));
            }
            m.push(item("archive", "Compress…", "", Cmd::Compress));
            m.push(item("add_link", "Create a link", "", Cmd::Link));
        }
        let starred = c.iter().all(|e| self.stars.iter().any(|s| s.0 == e.loc));
        m.push(if starred { item("star", "Remove the star", "", Cmd::Star(false)) } else { item("star", "Add a star", "", Cmd::Star(true)) });
        if one && dirs {
            let on = self.bookmarks.iter().any(|b| b.loc == c[0].loc);
            m.push(item(if on { "bookmark_remove" } else { "bookmark_add" }, if on { mark("Remove bookmark") } else { mark("Bookmark") }, "Ctrl+D", Cmd::Bookmark));
            if local {
                m.push(item("terminal", "Open a terminal here", "F4", Cmd::Terminal));
            }
        }
        m.extend([line(), item("info", "Properties", "Alt+Enter", Cmd::Properties), line()]);
        if local {
            let label = if one { tr("Move to the trash").into() } else { trn!(n, "Move {n} item to the trash", "Move {n} items to the trash") };
            m.push(item("delete", "", "Del", Cmd::Trash).called(label));
        } else {
            let label = if one { tr("Delete for good").into() } else { trn!(n, "Delete {n} item for good", "Delete {n} items for good") };
            m.push(item("delete_forever", "", "Del", Cmd::Delete).called(label).danger());
        }
        m
    }

    fn folder_menu(&self) -> Vec<MenuItem> {
        let l = &self.cur().loc;
        if self.in_trash() {
            return vec![
                item("delete_sweep", "Empty the trash", "", Cmd::EmptyTrash).danger(),
                line(),
                item("select_all", "Select all", "Ctrl+A", Cmd::SelectAll),
                item("refresh", "Refresh", "F5", Cmd::Refresh),
            ];
        }
        if l.is_list() {
            return vec![item("select_all", "Select all", "Ctrl+A", Cmd::SelectAll), item("refresh", "Refresh", "F5", Cmd::Refresh)];
        }
        if !l.holds_files() {
            return vec![item("add_link", "Connect to a server…", "", Cmd::Connect), item("refresh", "Refresh", "F5", Cmd::Refresh)];
        }
        let mut m = vec![
            item("create_new_folder", "New folder", "Ctrl+Shift+N", Cmd::NewFolder),
            if l.local().is_some() { item("note_add", "New document…", "", Cmd::NewDocument) } else { item("note_add", "New file", "", Cmd::NewFile) },
            line(),
            item("content_paste", "Paste", "Ctrl+V", Cmd::Paste),
            item("select_all", "Select all", "Ctrl+A", Cmd::SelectAll),
            line(),
            item("refresh", "Refresh", "F5", Cmd::Refresh),
        ];
        if l.local().is_some() {
            m.push(item("folder_open", "Open as administrator", "", Cmd::Admin(l.clone(), true)));
            m.push(item("terminal", "Open a terminal here", "F4", Cmd::Terminal));
            m.push(item("info", "Properties", "Alt+Enter", Cmd::Properties));
        }
        m
    }

    fn main_menu(&self) -> Vec<MenuItem> {
        let (c, view) = (&self.config, self.cur().view);
        let sort = |icon, label, s| item(icon, label, "", Cmd::SortBy(s)).on(view.sort == s);
        let mut m = Vec::new();
        if self.in_trash() {
            m.extend([item("delete_sweep", "Empty the trash", "", Cmd::EmptyTrash).danger(), line()]);
        } else if self.cur().loc.holds_files() {
            m.push(item("create_new_folder", "New folder", "Ctrl+Shift+N", Cmd::NewFolder));
        }
        m.extend([
            item("tab", "New tab", "Ctrl+T", Cmd::NewTab),
            item("open_in_new", "New window", "Ctrl+N", Cmd::NewWindow),
            line(),
            sort("title", "Sort by name", Sort::Name),
            sort("list", "Sort by size", Sort::Size),
            sort("label", "Sort by type", Sort::Type),
            sort("history", "Sort by date", Sort::Modified),
            item("swap_vert", "Reverse the order", "", Cmd::Reverse).on(view.reverse),
            item("folder", "Folders first", "", Cmd::FoldersFirst).on(c.folders_first),
        ]);
        if !view.grid {
            m.push(item("table_chart", "Columns…", "", Cmd::Columns));
        }
        m.extend([
            line(),
            item("visibility", "Show hidden files", "Ctrl+H", Cmd::Hidden).on(c.hidden),
            item("side_navigation", "Show the sidebar", "F9", Cmd::Sidebar).on(c.sidebar),
            line(),
            item("lan", "Connect to a server…", "", Cmd::Connect),
            item("settings", "Settings", "Ctrl+,", Cmd::Settings),
            item("palette", "Shell appearance", "", Cmd::ShellSettings),
            item("keyboard", "Keyboard shortcuts", "F1", Cmd::Shortcuts),
        ]);
        m
    }

    fn columns_menu(&self) -> Vec<MenuItem> {
        COLUMNS.iter().map(|(k, icon, label)| item(icon, label, "", Cmd::Column(*k)).on(self.config.columns.iter().any(|c| c.kind == *k))).collect()
    }

    fn when_menu(&self) -> Vec<MenuItem> {
        let now = self.cur().filter.when;
        let mut m: Vec<MenuItem> = WHENS.iter().map(|(w, label)| item("history", label, "", Cmd::When(*w)).on(now == *w)).collect();
        m.extend([line(), item("edit", "Between two dates…", "", Cmd::Dates).on(matches!(now, When::Between(..)))]);
        m
    }

    fn what_menu(&self) -> Vec<MenuItem> {
        let now = self.cur().filter.what;
        WHATS.iter().map(|(w, icon, label)| item(icon, label, "", Cmd::What(*w)).on(now == *w)).collect()
    }

    fn place_menu(&self, at: &Loc) -> Vec<MenuItem> {
        let mut m = vec![item("tab", "Open in a new tab", "", Cmd::GoTab(at.clone()))];
        if self.bookmarks.iter().any(|b| b.loc == *at) {
            m.extend([line(), item("edit","Rename bookmark", "",Cmd::Label(at.clone())), item("bookmark_remove", "Remove bookmark", "", Cmd::Unbookmark(at.clone()))]);
        }
        if at.local() == Some(&loc::trash_files()) {
            m.extend([line(), item("delete_sweep", "Empty the trash", "", Cmd::EmptyTrash).danger()]);
        }
        if let Some(d) = self.drives.iter().find(|d| d.path.as_deref() == at.local() && at.local().is_some() && d.ejectable()) {
            m.extend([line(), item("eject", if d.removable { mark("Eject") } else { mark("Unmount") }, "", Cmd::Eject(d.device.clone(), d.removable))]);
        }
        if let Loc::Smb { host, .. } = at {
            if vfs::login(host).is_some() {
                m.push(item("logout", "Sign out", "", Cmd::Disconnect(host.clone())));
            }
            if self.config.servers.iter().any(|s| s.host == *host) {
                m.extend([line(), item("remove", "Forget this server", "", Cmd::Forget(host.clone())).danger()]);
            }
        }
        m
    }

    // ── Pointer ──

    pub fn hit(&self, p: (f32, f32)) -> Option<&Hit> {
        self.hits.iter().rev().find(|h| h.rect.has(p))
    }

    pub fn cursor(&self) -> Cursor {
        self.pointer.and_then(|p| self.hit(p)).map_or(Cursor::Default, |h| h.cursor)
    }

    pub fn motion(&mut self, p: Option<(f32, f32)>) {
        self.pointer = p;
        self.dirty = true;
        let Some(p) = p else { return };
        if self.band.is_some() {
            return self.stretch_band();
        }
        let v = self.cur().layout.view;
        let Some(press) = &mut self.press else {
            if let Some(m) = &mut self.menu {
                m.sel = None; // the pointer takes over from the keyboard
            }
            return;
        };
        let far = (p.0 - press.at.0).hypot(p.1 - press.at.1);
        let (act, from) = (press.act.clone(), press.at);
        if act == Act::Scroll {
            return self.drag_scroll(p.1);
        }
        if let (Act::Resize(kind), Some((width, x))) = (&act, self.resize) {
            // its left edge follows the pointer
            if let Some(c) = self.config.columns.iter_mut().find(|c| c.kind == *kind) {
                c.width = (width + x - p.0).round().clamp(60.0, 500.0);
            }
            return;
        }
        if far < 7.0 || press.moved {
            return;
        }
        press.moved = true;
        match act {
            Act::Item(_) if self.cur().loc.holds_files() || self.cur().loc.is_list() => {
                let items: Vec<Loc> = self.chosen().into_iter().map(|e| e.loc).collect();
                if !items.is_empty() {
                    self.dragging = items.clone();
                    self.press = None;
                    self.requests.push(Request::Drag(items));
                }
            }
            Act::Empty => {
                let s = self.cur().scroll.get(Instant::now());
                let base = if self.mods.ctrl || self.mods.shift { self.cur().selected.clone() } else { HashSet::new() };
                self.band = Some(Band { from: (from.0 - v.x, from.1 - v.y + s), base });
            }
            Act::TitleBar => {
                self.press = None;
                self.requests.push(Request::Move);
            }
            _ => {}
        }
    }

    fn drag_scroll(&mut self, y: f32) {
        let t = self.cur_mut();
        let (v, all) = (t.layout.view, t.layout.height(t.items.len()));
        let thumb = (v.h * v.h / all.max(1.0)).max(36.0);
        let to = (y - v.y - thumb / 2.0) / (v.h - thumb).max(1.0) * (all - v.h);
        t.scroll.jump(to.clamp(0.0, (all - v.h).max(0.0)));
    }

    pub fn press(&mut self, p: (f32, f32), button: u32) {
        self.pointer = Some(p);
        self.dirty = true;
        match button {
            BACK | SIDE_BACK if self.dialog.is_none() && self.preview.is_none() => return self.history(true),
            FORWARD | SIDE_FORWARD if self.dialog.is_none() && self.preview.is_none() => return self.history(false),
            _ => {}
        }
        let Some(h) = self.hit(p) else { return };
        let (act, id, rect, radius) = (h.act.clone(), h.id, h.rect, h.radius);
        let double = self.last_click.take().is_some_and(|(i, t)| i == id && t.elapsed() < Duration::from_millis(420));
        self.slow = None;
        if self.focus == Focus::Name && act != Act::Name {
            self.finish_rename(true);
        }
        let searching = matches!(act, Act::Do(Cmd::Search) | Act::ClearSearch | Act::DeepSearch | Act::WhenMenu | Act::WhatMenu | Act::InText);
        if self.focus != Focus::Files && self.dialog.is_none() && !searching && !matches!(act, Act::Do(Cmd::EditPath) | Act::Name) {
            self.back_to_files();
        }
        if button == RIGHT {
            let items = match &act {
                Act::Dismiss => {
                    self.close_menu();
                    return;
                }
                Act::Item(i) => {
                    if !self.cur().items.get(*i).is_some_and(|e| self.cur().selected.contains(&e.loc)) {
                        self.select_only(*i);
                    }
                    self.item_menu()
                }
                Act::Empty => {
                    self.cur_mut().selected.clear();
                    self.folder_menu()
                }
                Act::Go(l) => self.place_menu(&l.clone()),
                Act::TitleBar => return self.requests.push(Request::Menu),
                Act::Header | Act::SortBy(_) | Act::Resize(_) => self.columns_menu(),
                _ => return,
            };
            return self.open_menu(p, items);
        }
        if button == MIDDLE {
            match act {
                Act::Item(i) => {
                    if let Some(e) = self.cur().items.get(i).filter(|e| e.dir).cloned() {
                        self.open_tab(e.loc);
                    }
                }
                Act::Go(l) => self.open_tab(l),
                Act::Tab(i) => self.close_tab(i),
                _ => {}
            }
            return;
        }
        if button != LEFT {
            return;
        }
        if self.theme.motion.ripple && !matches!(act, Act::Nothing | Act::Empty | Act::TitleBar | Act::Dismiss | Act::Scroll | Act::Field(_) | Act::Name | Act::Header | Act::Resize(_) | Act::ClosePreview | Act::Seek) && rect.w < 420.0 {
            let dark = act == Act::Accept;
            self.ripples.push(Ripple { rect, radius, at: p, start: Instant::now(), dark });
        }
        let mut narrow = false;
        match &act {
            Act::Item(i) => {
                let i = *i;
                let Some(e) = self.cur().items.get(i).cloned() else { return };
                if double {
                    self.select_only(i);
                    return self.open(&e);
                }
                if self.mods.shift {
                    self.select_range(i, self.mods.ctrl);
                } else if self.mods.ctrl {
                    let t = self.cur_mut();
                    if !t.selected.remove(&e.loc) {
                        t.selected.insert(e.loc);
                    }
                    (t.at, t.anchor) = (Some(i), i);
                } else if self.cur().selected.contains(&e.loc) {
                    narrow = true;
                } else {
                    self.select_only(i);
                }
            }
            Act::Empty if !self.mods.ctrl && !self.mods.shift => {
                let t = self.cur_mut();
                t.selected.clear();
                t.at = None;
            }
            Act::TitleBar if double => return self.requests.push(Request::Maximize),
            Act::Scroll => self.drag_scroll(p.1),
            Act::Resize(kind) => {
                if double {
                    if let Some(c) = self.config.columns.iter_mut().find(|c| c.kind == *kind) {
                        c.width = config::default_width(*kind);
                    }
                }
                self.resize = self.config.columns.iter().find(|c| c.kind == *kind).map(|c| (c.width, p.0));
            }
            Act::Name => {
                if let Some(r) = &mut self.rename {
                    (r.field.all, r.field.stem) = (false, false);
                    r.field.caret = r.field.text.chars().count();
                }
                self.blink = Instant::now();
            }
            Act::Field(i) => {
                if let Some(d) = &mut self.dialog {
                    d.focus = *i;
                    (d.fields[*i].1.all, d.fields[*i].1.stem) = (false, false);
                    d.fields[*i].1.caret = d.fields[*i].1.text.chars().count();
                }
                self.blink = Instant::now();
            }
            _ => {}
        }
        self.last_click = (!double).then(|| (id, Instant::now()));
        self.press = Some(Press { act, id, at: p, narrow, moved: false });
    }

    pub fn release(&mut self) {
        self.dirty = true;
        self.band = None;
        let Some(press) = self.press.take() else { return };
        self.resize = None;
        if let (Act::Go(from), true) = (&press.act, press.moved) {
            if self.bookmarks.iter().any(|b| b.loc == *from) {
                let target = self.pointer.and_then(|p| self.hit(p)).map(|h| h.act.clone());
                let before = match target {
                    Some(Act::Go(to)) if self.bookmarks.iter().any(|b| b.loc == to) => Some(to),
                    Some(Act::BookmarkArea) => None,
                    _ => return,
                };
                if let Err(e) = places::edit_bookmark(from, None, before.as_ref()) {
                    return self.say(e.to_string(), true);
                }
                self.bookmarks = places::bookmarks(&self.standard);
                return;
            }
        }
        if let (Act::Item(i), true, false) = (&press.act, press.narrow, press.moved) {
            let on_name = self.names.iter().any(|(n, r)| n == i && r.has(press.at));
            // selected alone already, and clicked on its name: edit that, if no second click comes
            if on_name && self.cur().selected.len() == 1 && self.focused && !self.in_trash() {
                self.slow = self.cur().items.get(*i).map(|e| (e.loc.clone(), Instant::now() + Duration::from_millis(480)));
            }
            return self.select_only(*i);
        }
        // buttons work when let go of, still on them
        let on = self.pointer.and_then(|p| self.hit(p)).is_some_and(|h| h.id == press.id);
        if on {
            self.act(press.act);
        }
    }

    pub fn act(&mut self, a: Act) {
        match a.clone() {
            Act::Do(c) => {
                self.close_menu();
                self.run(c);
            }
            Act::BookmarkArea => {}
            Act::Go(l) => self.go(l),
            Act::Back => self.history(true),
            Act::Forward => self.history(false),
            Act::Up => {
                if let Some(p) = self.cur().loc.parent() {
                    self.go(p);
                }
            }
            Act::SortBy(s) => self.run(if self.cur().view.sort == s { Cmd::Reverse } else { Cmd::SortBy(s) }),
            Act::Tab(i) => {
                if i < self.tabs.len() {
                    self.back_to_files();
                    self.tab = i;
                    let t = self.cur_mut();
                    (t.entered, t.from) = (Instant::now(), 0.0);
                }
            }
            Act::CloseTab(i) if i < self.tabs.len() => self.close_tab(i),
            Act::MainMenu => {
                let at = self.hits.iter().find(|h| h.act == Act::MainMenu).map(|h| (h.rect.right(), h.rect.bottom() + 6.0));
                let items = self.main_menu();
                self.open_menu(at.unwrap_or_default(), items);
            }
            Act::ClearSearch => {
                let t = self.cur_mut();
                t.query.set("", false);
                t.filter = Filter::default();
                self.back_to_files();
                self.start_search();
            }
            Act::DeepSearch => {
                let t = self.cur_mut();
                t.deep ^= true;
                t.filter.text &= t.deep;
                self.start_search();
            }
            Act::Minimize => self.requests.push(Request::Minimize),
            Act::Maximize => self.requests.push(Request::Maximize),
            Act::Close => self.requests.push(Request::Close),
            Act::Dismiss => {
                if self.menu.is_some() {
                    self.close_menu();
                } else {
                    self.close_dialog();
                }
            }
            Act::Accept => self.accept(),
            Act::Check(_) => {
                if let Some(Dialog { check: Some((_, on)), .. }) = &mut self.dialog {
                    *on ^= true;
                }
            }
            Act::Pick(i) => self.pick(i),
            Act::Mode(bit) => self.toggle_mode(bit),
            Act::Answer(c) => self.answer(c),
            Act::CancelJob(id) => {
                if let Some(j) = self.jobs.iter().find(|j| j.id == id) {
                    j.cancel.store(true, Relaxed);
                }
            }
            Act::Toast => {
                if let Some(c) = self.toast.as_ref().and_then(|t| t.button.clone()) {
                    self.run(c);
                }
            }
            Act::Twist(i) => {
                let open = self.cur().items.get(i).is_some_and(|e| !self.cur().open.contains(&e.loc));
                self.twist(i, open);
            }
            Act::WhenMenu | Act::WhatMenu => {
                let at = self.hits.iter().find(|h| h.act == a).map(|h| (h.rect.x, h.rect.bottom() + 6.0));
                let items = if a == Act::WhenMenu { self.when_menu() } else { self.what_menu() };
                self.open_menu(at.unwrap_or_default(), items);
            }
            Act::InText => self.change_filter(|f| f.text ^= true),
            Act::Setting(i) => {
                let c = &mut self.config;
                match i {
                    0 => c.folder_views ^= true,
                    1 => c.restore_tabs ^= true,
                    _ => c.type_to_search ^= true,
                }
                if i == 0 {
                    for i in 0..self.tabs.len() {
                        self.tabs[i].view = self.view_for(&self.tabs[i].loc);
                    }
                    self.arrange_all();
                }
            }
            Act::ClosePreview => self.close_preview(),
            Act::Play => self.play(None),
            Act::Seek => {
                if let Some(p) = self.pointer {
                    self.play(Some(((p.0 - self.seek.x) / self.seek.w.max(1.0)).clamp(0.0, 1.0)));
                }
            }
            _ => {}
        }
    }

    /// `wheel`: in steps, so the movement is smoothed. Distances are logical pixels.
    pub fn scroll(&mut self, dy: f32, wheel: bool) {
        self.dirty = true;
        if self.preview.is_some() && self.dialog.is_none() {
            return self.scroll_preview(dy);
        }
        if self.mods.ctrl && self.dialog.is_none() {
            if wheel {
                self.run(Cmd::Zoom(if dy < 0.0 { 1 } else { -1 }));
            }
            return;
        }
        if let Some(d) = &mut self.dialog {
            d.scroll = (d.scroll + dy).max(0.0); // drawing knows where the end is
            return;
        }
        self.close_menu();
        let p = self.pointer.unwrap_or_default();
        let (now, m) = (Instant::now(), self.theme.motion.shift);
        let t = &mut self.tabs[self.tab];
        if p.0 < t.layout.view.x {
            self.side_scroll = (self.side_scroll + dy).max(0.0);
            return;
        }
        let max = (t.layout.height(t.items.len()) - t.layout.view.h).max(0.0);
        let to = (t.scroll.target() + dy).clamp(0.0, max);
        if wheel {
            t.scroll.to(to, now, m);
        } else {
            t.scroll.jump(to);
        }
    }

    // ── Files dragged over the window ──

    /// Tells if they could be dropped there, and if they'd be moved.
    pub fn drag_over(&mut self, p: Option<(f32, f32)>) -> bool {
        self.dirty = true;
        let Some(p) = p else {
            self.over = None;
            return false;
        };
        self.pointer = Some(p);
        let here = &self.cur().loc;
        let target = self.hit(p).and_then(|h| {
            if h.act == Act::BookmarkArea {
                return Some((h.id, Destination::Bookmarks));
            }
            let l = match &h.act {
                Act::Item(i) => self.cur().items.get(*i).filter(|e| e.dir && !self.dragging.contains(&e.loc)).map(|e| e.loc.clone()),
                Act::Go(l) => Some(l.clone()),
                Act::Tab(i) => self.tabs.get(*i).map(|t| t.loc.clone()),
                _ => None,
            };
            match l {
                Some(l) if l.holds_files() => Some((h.id, Destination::Folder(l))),
                _ if self.cur().layout.view.has(p) && here.holds_files() => Some((0, Destination::Folder(here.clone()))),
                _ => None,
            }
        });
        let since = match &self.over {
            Some(o) if o.target.as_ref().map(|t| t.0) == target.as_ref().map(|t| t.0) => o.since,
            _ => Instant::now(),
        };
        let ok = target.is_some() && self.dialog.is_none();
        self.over = Some(Over { target, since });
        ok
    }

    /// Like other file managers: within a drive things move, between drives they're copied.
    pub fn drop_moves(&self) -> bool {
        match (&self.over, self.dragging.first()) {
            (Some(Over { target: Some((_, Destination::Folder(to))), .. }), Some(first)) => ops::same_drive(first, to),
            _ => false,
        }
    }

    pub fn dropped(&mut self, items: Vec<Loc>, to: Destination, mv: bool) {
        self.over = None;
        self.dragging.clear();
        self.dirty = true;
        let Destination::Folder(to) = to else {
            let known = self.chosen();
            for at in items {
                if self.bookmarks.iter().any(|b| b.loc == at) {
                    continue;
                }
                if at.local().is_some_and(Path::is_dir) || known.iter().any(|e| e.loc == at && e.dir) {
                    self.bookmark(&at, true);
                }
            }
            return;
        };
        let items: Vec<Loc> = items.into_iter().filter(|i| !(mv && i.parent().as_ref() == Some(&to)) && *i != to).collect();
        if items.is_empty() {
            return;
        }
        if to.local() == Some(&loc::trash_files()) {
            return match items.iter().map(|i| i.local().map(Path::to_owned)).collect::<Option<Vec<_>>>() {
                Some(p) => ops::trash(&self.jobs_tx, p),
                None => self.say(tr("Things on a server can't go in the trash").into(), true),
            };
        }
        self.put(items, to, mv);
    }

    // ── Keyboard ──

    pub fn typing(&self) -> bool {
        self.dialog.as_ref().is_some_and(|d| !d.fields.is_empty()) || (self.dialog.is_none() && self.focus != Focus::Files)
    }

    fn field(&mut self) -> Option<&mut Field> {
        if let Some(d) = &mut self.dialog {
            let i = d.focus;
            return d.fields.get_mut(i).map(|f| &mut f.1);
        }
        match self.focus {
            Focus::Files => None,
            Focus::Path => Some(&mut self.path),
            Focus::Search => Some(&mut self.tabs[self.tab].query),
            Focus::Name => self.rename.as_mut().map(|r| &mut r.field),
        }
    }

    fn typed_in_field(&mut self) {
        if let Some(d) = &mut self.dialog {
            d.error = None;
            if matches!(d.kind, Kind::OpenWith { .. }) {
                self.filter_apps();
            }
        } else if self.focus == Focus::Search {
            self.start_search();
        } else if let Some(r) = &mut self.rename {
            r.error = None;
        }
    }

    /// Text from an input method.
    pub fn insert_text(&mut self, text: &str) {
        self.dirty = true;
        self.blink = Instant::now();
        if let Some(f) = self.field() {
            f.insert(text);
            self.typed_in_field();
        }
    }

    /// An input method takes back some of what's there: bytes before and after the caret.
    pub fn delete_text(&mut self, before: usize, after: usize) {
        if let Some(f) = self.field() {
            f.delete(before, after);
            self.typed_in_field();
        }
    }

    pub fn replace_text(&mut self, text: &str) {
        if let Some(f) = self.field() {
            f.set(text, false);
            self.typed_in_field();
        }
    }

    pub fn focus_item(&mut self, i: usize) {
        if i < self.cur().items.len() {
            self.back_to_files();
            self.select_only(i);
        }
    }

    /// The text around the caret, and where the caret is in it, unless it's a secret.
    pub fn around(&mut self) -> Option<(String, usize)> {
        if self.secret() {
            return None;
        }
        self.field().map(|f| (f.text.clone(), f.before().len()))
    }

    pub fn secret(&self) -> bool {
        self.dialog.as_ref().and_then(|d| d.fields.get(d.focus)).is_some_and(|f| f.2)
    }

    pub fn key(&mut self, key: Keysym, text: Option<&str>, mods: Modifiers) {
        self.dirty = true;
        self.mods = mods;
        // Shift gives capitals; shortcuts don't care
        let low = key.key_char().map_or(key, |c| Keysym::from_char(c.to_ascii_lowercase()));
        self.slow = None;
        if self.menu.is_some() {
            return self.menu_key(key);
        }
        if self.preview.is_some() && self.dialog.is_none() {
            return self.preview_key(key, mods);
        }
        if self.dialog.is_some() || self.focus != Focus::Files {
            if self.field_key(key, low, text, mods) {
                return;
            }
            if self.dialog.is_some() {
                return;
            }
        }
        if self.chooser.is_some() && key == Keysym::Escape && !self.cur().seeking() { return self.requests.push(Request::Close); }
        let (ctrl, shift, alt) = (mods.ctrl, mods.shift, mods.alt);
        let cmd = match low {
            Keysym::l if ctrl => Cmd::EditPath,
            Keysym::f if ctrl => Cmd::Search,
            Keysym::t if ctrl => Cmd::NewTab,
            Keysym::w if ctrl => Cmd::CloseTab,
            Keysym::q if ctrl => Cmd::Quit,
            Keysym::n if ctrl && shift => Cmd::NewFolder,
            Keysym::n if ctrl => Cmd::NewWindow,
            Keysym::c if ctrl && shift => Cmd::CopyPath,
            Keysym::c if ctrl => Cmd::Copy,
            Keysym::x if ctrl => Cmd::Cut,
            Keysym::v if ctrl => Cmd::Paste,
            Keysym::z if ctrl && shift => Cmd::Redo,
            Keysym::y if ctrl => Cmd::Redo,
            Keysym::z if ctrl => Cmd::Undo,
            Keysym::comma if ctrl => Cmd::Settings,
            Keysym::a if ctrl => Cmd::SelectAll,
            Keysym::h if ctrl => Cmd::Hidden,
            Keysym::d if ctrl => Cmd::Bookmark,
            Keysym::r if ctrl => Cmd::Refresh,
            Keysym::F5 => Cmd::Refresh,
            Keysym::_1 if ctrl => Cmd::Grid(true),
            Keysym::_2 if ctrl => Cmd::Grid(false),
            Keysym::plus | Keysym::equal | Keysym::KP_Add if ctrl => Cmd::Zoom(1),
            Keysym::minus | Keysym::KP_Subtract if ctrl => Cmd::Zoom(-1),
            Keysym::_0 | Keysym::KP_0 if ctrl => Cmd::Zoom(0),
            Keysym::Return | Keysym::KP_Enter if alt => Cmd::Properties,
            Keysym::Return | Keysym::KP_Enter if ctrl => Cmd::OpenTab,
            Keysym::Return | Keysym::KP_Enter => Cmd::Open,
            Keysym::F1 => Cmd::Shortcuts,
            Keysym::F2 => Cmd::Rename,
            Keysym::F4 => Cmd::Terminal,
            Keysym::F9 => Cmd::Sidebar,
            Keysym::F11 => Cmd::Fullscreen,
            Keysym::Delete | Keysym::KP_Delete if shift => Cmd::Delete,
            Keysym::Delete | Keysym::KP_Delete => Cmd::Trash,
            Keysym::Tab | Keysym::ISO_Left_Tab if ctrl => {
                let (n, back) = (self.tabs.len(), shift || key == Keysym::ISO_Left_Tab);
                return self.act(Act::Tab((self.tab + if back { n - 1 } else { 1 }) % n));
            }
            Keysym::Left if alt => return self.history(true),
            Keysym::Right if alt => return self.history(false),
            Keysym::Up if alt => return self.act(Act::Up),
            Keysym::BackSpace => return self.history(true),
            Keysym::Left | Keysym::Right if self.cur().tree() && !shift && !ctrl => return self.branch_key(key == Keysym::Right),
            Keysym::Left => return self.step((-1, 0), shift, ctrl),
            Keysym::Right => return self.step((1, 0), shift, ctrl),
            Keysym::Up => return self.step((0, -1), shift, ctrl),
            Keysym::Down => return self.step((0, 1), shift, ctrl),
            Keysym::Home | Keysym::End | Keysym::Page_Up | Keysym::Page_Down => {
                let t = self.cur();
                if t.items.is_empty() {
                    return;
                }
                let end = t.items.len() - 1;
                let page = (t.layout.view.h / t.layout.h.max(1.0)).floor().max(1.0) as usize * t.layout.cols.max(1);
                let at = t.at.unwrap_or(0);
                let to = match key {
                    Keysym::Home => 0,
                    Keysym::End => end,
                    Keysym::Page_Up => at.saturating_sub(page),
                    _ => (at + page).min(end),
                };
                if shift { self.select_range(to, false) } else { self.select_only(to) }
                return self.show_item(to);
            }
            Keysym::Menu | Keysym::F10 => {
                let t = self.cur();
                let at = t.at.map(|i| t.layout.cell(i).moved(t.layout.view.x, t.layout.view.y - t.scroll.target()).center());
                let at = at.unwrap_or(t.layout.view.center());
                let items = if self.cur().selected.is_empty() { self.folder_menu() } else { self.item_menu() };
                return self.open_menu(at, items);
            }
            Keysym::Escape => {
                if self.cur().seeking() {
                    return self.act(Act::ClearSearch);
                }
                if !self.cut.is_empty() {
                    self.cut.clear();
                    self.requests.push(Request::ClearClipboard);
                }
                let t = self.cur_mut();
                t.selected.clear();
                t.at = None;
                return;
            }
            Keysym::space if ctrl => {
                let t = self.cur_mut();
                if let Some(e) = t.at.and_then(|i| t.items.get(i)) {
                    let l = e.loc.clone();
                    if !t.selected.remove(&l) {
                        t.selected.insert(l);
                    }
                }
                return;
            }
            Keysym::space if !alt && (self.typed.0.is_empty() || self.typed.1.elapsed() > Duration::from_millis(900)) => Cmd::Preview,
            k if alt => {
                if let Some(n) = k.key_char().and_then(|c| c.to_digit(10)).filter(|n| *n > 0 && *n as usize <= self.tabs.len()) {
                    self.act(Act::Tab(n as usize - 1));
                }
                return;
            }
            _ => {
                if let Some(t) = text.filter(|t| !ctrl && !mods.logo && !t.chars().any(char::is_control)) {
                    self.type_ahead(t);
                }
                return;
            }
        };
        self.run(cmd);
    }

    /// Right opens a folder in the list, or goes into it; left closes it, or goes out.
    fn branch_key(&mut self, right: bool) {
        let t = self.cur();
        let Some((i, e)) = t.at.and_then(|i| Some((i, t.items.get(i)?))) else { return self.step((0, 1), false, false) };
        let open = t.open.contains(&e.loc);
        if right {
            if e.dir && !open {
                self.twist(i, true);
            } else if open && t.items.get(i + 1).is_some_and(|n| n.depth > e.depth) {
                self.step((0, 1), false, false);
            }
        } else if open {
            self.twist(i, false);
        } else if let Some(up) = t.items[..i].iter().rposition(|u| u.depth < e.depth) {
            self.select_only(up);
            self.show_item(up);
        }
    }

    fn type_ahead(&mut self, text: &str) {
        if self.config.type_to_search && !self.cur().loc.is_network() {
            self.back_to_files();
            self.focus = Focus::Search;
            self.blink = Instant::now();
            let t = self.cur_mut();
            t.query.set(text, false);
            return self.start_search();
        }
        let now = Instant::now();
        if now - self.typed.1 > Duration::from_millis(900) {
            self.typed.0.clear();
        }
        if self.typed.0.is_empty() && text == " " {
            return;
        }
        self.typed.1 = now;
        self.typed.0 += &text.to_lowercase();
        let q = &self.typed.0;
        // the same letter again goes to the next one
        let first = q.chars().next().unwrap_or(' ');
        let same = q.chars().count() > 1 && q.chars().all(|c| c == first);
        let t = self.cur();
        let starts = |p: &str| t.items.iter().enumerate().filter(|(_, e)| e.name.to_lowercase().starts_with(p)).map(|(i, _)| i).collect::<Vec<_>>();
        let mut hits = starts(q);
        let mut skip = false;
        if hits.is_empty() && same {
            (hits, skip) = (starts(&first.to_string()), true);
        }
        let at = t.at.unwrap_or(0);
        let to = hits.iter().find(|i| if skip { **i > at } else { **i >= at }).or(hits.first()).copied();
        if let Some(i) = to {
            self.select_only(i);
            self.show_item(i);
        }
    }

    fn menu_key(&mut self, key: Keysym) {
        let Some(m) = &mut self.menu else { return };
        let real: Vec<usize> = (0..m.items.len()).filter(|i| m.items[*i].cmd.is_some()).collect();
        let at = m.sel.and_then(|s| real.iter().position(|r| *r == s));
        match key {
            Keysym::Escape | Keysym::Left => self.close_menu(),
            Keysym::Down => m.sel = Some(real[at.map_or(0, |a| (a + 1) % real.len())]),
            Keysym::Up => m.sel = Some(real[at.map_or(real.len() - 1, |a| (a + real.len() - 1) % real.len())]),
            Keysym::Home => m.sel = real.first().copied(),
            Keysym::End => m.sel = real.last().copied(),
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                if let Some(c) = m.sel.and_then(|s| m.items[s].cmd.clone()) {
                    self.act(Act::Do(c));
                }
            }
            _ => {}
        }
    }

    /// True if the key was for the field or dialog.
    fn field_key(&mut self, key: Keysym, low: Keysym, text: Option<&str>, mods: Modifiers) -> bool {
        self.blink = Instant::now();
        let dialog = self.dialog.is_some();
        match key {
            Keysym::Escape => {
                if dialog {
                    self.close_dialog();
                } else if self.focus == Focus::Search {
                    self.act(Act::ClearSearch);
                }
                self.back_to_files();
                return true;
            }
            Keysym::Return | Keysym::KP_Enter | Keysym::Tab if !dialog && self.focus == Focus::Name => {
                self.finish_rename(false);
                return true;
            }
            Keysym::Return | Keysym::KP_Enter => {
                if dialog {
                    self.accept();
                } else if self.focus == Focus::Path {
                    let here = self.cur().loc.clone();
                    if let Some(uri) = places::remote_uri(self.path.text.trim()) {
                        self.back_to_files();
                        self.connect_dialog(&uri, None);
                        return true;
                    }
                    match Loc::parse(&self.path.text, Some(&here)) {
                        Some(Loc::Local(p)) if p.is_file() => {
                            // a file: go to where it is, with it selected
                            if let Some(dir) = Loc::Local(p.clone()).parent() {
                                self.go(dir);
                                self.cur_mut().expect = vec![Loc::Local(p)];
                            }
                        }
                        Some(l) => self.go(l),
                        None => self.say(tr("That isn't an address Files can open").into(), true),
                    }
                    self.back_to_files();
                } else {
                    self.back_to_files();
                    if self.cur().selected.is_empty() && !self.cur().items.is_empty() {
                        self.select_only(0);
                    }
                }
                return true;
            }
            Keysym::Tab | Keysym::ISO_Left_Tab if !mods.ctrl => {
                if let Some(d) = &mut self.dialog {
                    let n = d.fields.len();
                    if n > 0 {
                        d.focus = (d.focus + if mods.shift || key == Keysym::ISO_Left_Tab { n - 1 } else { 1 }) % n;
                        let f = &mut d.fields[d.focus].1;
                        f.set(f.text.clone(), true);
                    }
                } else if self.focus == Focus::Path {
                    self.complete();
                } else {
                    self.back_to_files();
                }
                return true;
            }
            Keysym::Down if self.focus == Focus::Search && !dialog => {
                self.back_to_files();
                self.step((0, 1), false, false);
                return true;
            }
            _ => {}
        }
        let secret = self.secret();
        let Some(f) = self.field() else { return dialog };
        let copy = matches!(low, Keysym::c | Keysym::x) && mods.ctrl;
        if copy {
            let (all, text) = (f.all, f.text.clone());
            if all && !secret {
                if low == Keysym::x {
                    f.set("", false);
                    self.typed_in_field();
                }
                self.requests.push(Request::CopyText(text));
            }
            return true;
        }
        if low == Keysym::v && mods.ctrl {
            self.requests.push(Request::PasteText);
            return true;
        }
        let before = f.text.clone();
        let mut used = f.key(if mods.ctrl { low } else { key }, mods.ctrl);
        if let Some(t) = text.filter(|t| !used && !mods.ctrl && !mods.alt && !mods.logo && !t.is_empty() && !t.chars().any(char::is_control)) {
            f.insert(t);
            used = true;
        }
        if f.text != before {
            self.typed_in_field();
        }
        used
    }

    /// Tab in the path: as much of the name as is certain.
    fn complete(&mut self) {
        let text = self.path.text.clone();
        let (dir, stem) = text.rsplit_once('/').map_or(("", text.as_str()), |(d, s)| (d, s));
        let here = self.cur().loc.clone();
        let Some(Loc::Local(at)) = Loc::parse(&format!("{dir}/"), Some(&here)) else { return };
        let mut names: Vec<String> = std::fs::read_dir(at)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.to_lowercase().starts_with(&stem.to_lowercase()) && (stem.starts_with('.') || !n.starts_with('.')))
            .collect();
        names.sort();
        let Some(first) = names.first() else { return };
        let same = |n: &String| first.chars().zip(n.chars()).take_while(|(a, b)| a.to_lowercase().eq(b.to_lowercase())).count();
        let common: String = first.chars().take(names.iter().map(same).min().unwrap_or(0)).collect();
        let end = if names.len() == 1 { "/" } else { "" };
        self.path.set(format!("{dir}/{common}{end}"), false);
    }

    /// Before the window goes: stop what can't go on without it.
    pub fn quit(&mut self) {
        self.preview = None;
        self.old_preview = None;
        self.save_state();
        for j in &self.jobs {
            j.cancel.store(true, Relaxed);
        }
        self.questions.clear();
        self.dialog = None;
        if self.config != self.saved {
            self.config.save();
        }
    }

    pub fn working(&self) -> bool {
        self.jobs.iter().any(|j| j.ended.is_none())
    }
}

fn open_path(p: &Path, tx: &Tx) {
    if apps::start(&["xdg-open".into(), p.into()], None).is_err() {
        tx(Msg::Notice(Err(trf!("No app is set to open “{name}”", name = Loc::Local(p.to_owned()).file_name()))));
    }
}

const COLUMNS: [(Sort, &str, &str); 7] = [
    (Sort::Size, "list", mark("Size")),
    (Sort::Type, "label", mark("Type")),
    (Sort::Modified, "history", mark("Modified")),
    (Sort::Created, "history", mark("Created")),
    (Sort::Accessed, "visibility", mark("Last opened")),
    (Sort::Permissions, "lock", mark("Permissions")),
    (Sort::Owner, "label", mark("Owner")),
];

pub fn column_name(s: Sort) -> &'static str {
    COLUMNS.iter().find(|c| c.0 == s).map_or(tr("Name"), |c| tr(c.2))
}

/// Something a preview or a star makes sense for, not a server.
fn real_file(e: &Entry) -> bool {
    e.loc.holds_files()
}

fn item(icon: &'static str, label: &'static str, hint: &'static str, cmd: Cmd) -> MenuItem {
    MenuItem { icon, label: tr(label).into(), hint, cmd: Some(cmd), on: None, danger: false }
}

fn line() -> MenuItem {
    MenuItem { icon: "", label: String::new(), hint: "", cmd: None, on: None, danger: false }
}

impl MenuItem {
    fn called(mut self, label: String) -> Self {
        self.label = label;
        self
    }
    fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    fn on(mut self, on: bool) -> Self {
        self.on = Some(on);
        self
    }
}

fn name_in(file: &str, id: u32) -> String {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let found = text.lines().find_map(|l| {
        let mut p = l.split(':');
        let name = p.next()?;
        (p.nth(1)?.parse() == Ok(id)).then(|| name.to_owned())
    });
    found.unwrap_or_else(|| id.to_string())
}
fn user_name(id: u32) -> String {
    name_in("/etc/passwd", id)
}

/// A user's name, looked up once.
pub fn owner(id: u32) -> Arc<str> {
    static KNOWN: std::sync::LazyLock<std::sync::Mutex<HashMap<u32, Arc<str>>>> = std::sync::LazyLock::new(Default::default);
    KNOWN.lock().unwrap().entry(id).or_insert_with(|| user_name(id).into()).clone()
}
fn group_name(id: u32) -> String {
    name_in("/etc/group", id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifications_are_for_long_background_transfers() {
        for icon in ["file_copy", "drive_file_move", "unarchive"] {
            let long = Duration::from_secs(5);
            assert!(should_notify(icon, long, false, false));
            assert!(!should_notify(icon, long, true, false));
            assert!(!should_notify(icon, long, false, true));
            assert!(!should_notify(icon, Duration::from_secs(4), false, false));
        }
        assert!(!should_notify("edit", Duration::from_secs(15), false, false));
    }
}
