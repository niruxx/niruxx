//! What Quill does: tabs, cards and dialogs, keys and clicks. Drawing is in `view.rs`.

use flamenco_ui::anim::Anim;
use crate::config::{self, Config, View};
use crate::document::Doc;
use crate::field::Field;
use crate::files::{self, Entry, Tree};
use crate::menu::{Cmd, Menu, Press, Sheet, Which};
use crate::ops::Query;
use crate::recent;
use flamenco_ui::render::Rect;
use crate::snippets;
use crate::session::{Keeper, Page, Session};
use crate::spell::{self, Speller};
use crate::system;
use crate::text::Fonts;
use crate::theme::{self, Theme};
use crate::tools;
use smithay_client_toolkit::reexports::calloop::channel;
use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const BLINK: Duration = Duration::from_millis(560);
const POLL: Duration = Duration::from_secs(1);
const KEEP: Duration = Duration::from_secs(3);

/// News from threads.
pub enum Event {
    Admin(crate::admin::Save, std::io::Result<()>),
    Access(Option<accesskit::ActionRequest>),
    Hits(std::sync::Arc<()>, Vec<crate::project::Hit>),
    Git(crate::project::Comparison),
    Wallpaper(flamenco_ui::shell::Wallpaper),
    Paste(String),
    Drop(String, bool),
    Spelled(Vec<(String, spell::Answer)>),
    NoSpeller,
    Tool(Box<tools::Done>),
    /// a text, and what goes into its {}
    Say(&'static str, String),
}

pub const SWITCHES: [&str; 14] = [
    "Sidebar",
    "Line numbers",
    "Current line glow",
    "Wrap lines",
    "Hidden files",
    "Overview map",
    "Right margin",
    "Spaces and tabs",
    "Copies of the selected word",
    "Check spelling",
    "Save by itself",
    "Keep a backup copy",
    "Trim spaces when saving",
    "End files with a line break",
];

pub type Post = channel::Sender<Event>;

/// Things on screen that can be pointed at.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    /// covers what's below it
    Block,
    Title,
    Editor,
    ScrollBar,
    Sidebar,
    Tab(u64),
    CloseTab(u64),
    NewTab,
    Side,
    Find,
    Options,
    Minimize,
    Maximize,
    Close,
    Path(PathBuf, bool),
    /// opens and closes the block below a line
    Fold(usize),
    /// beside the text it's made from
    Preview,
    Link(String),
    Focus(Focus),
    Step(bool),
    Case,
    Word,
    Replace(bool),
    HideFind,
    Toggle(usize),
    Save,
    Pick(usize),
    Answer(Answer),
    Menu,
    Item(usize),
    /// beside a menu or a card
    Away,
    Status(u8),
    Regex,
    Scope,
    /// the side of a split view that isn't in use
    Pane,
    Map,
    SideEdge,
    File(PathBuf),
    Recent,
    Sheet(Press),
    Panel,
    HidePanel,
    StopTool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Focus {
    Editor,
    Find,
    Replace,
    Picker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Answer {
    Yes,
    No,
    Cancel,
}

/// For the window to do.
#[derive(Debug, PartialEq)]
pub enum Request {
    Copy(String),
    Paste,
    Close,
    Minimize,
    Maximize,
    Fullscreen,
    Move,
    Menu,
    /// the selection changed, for middle clicks elsewhere
    Select(String),
    PastePrimary,
    Drag(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cursor {
    Default,
    Text,
    Pointer,
    Resize,
}

pub struct Tab {
    pub git: crate::project::Git,
    pub id: u64,
    pub doc: Doc,
    pub x: Anim,
    pub shown: Anim,
    pub scroll: (Anim, Anim),
    /// the caret, in text pixels
    pub caret: (Anim, Anim),
    pub dot: Anim,
    /// scroll to this line, once it's known how lines wrap
    pub top: Option<usize>,
    /// told about a change on disk already
    warned: bool,
    /// the user chose to drop its changes while quitting
    discard: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PickMode {
    Open,
    SaveAs,
    Line,
    Recent,
    Pdf,
    NewFile,
    NewFolder,
    Rename,
}

impl PickMode {
    /// just a field, without a list
    pub fn small(self) -> bool {
        matches!(self, Self::Line | Self::NewFile | Self::NewFolder | Self::Rename)
    }
}

/// The other side of a split view. If it shows the same file, its place in it is kept here.
pub struct Split {
    pub id: u64,
    pub scroll: (Anim, Anim),
    pub caret: (Anim, Anim),
    /// the side in use is the right one
    pub right: bool,
}

pub struct Panel {
    pub title: String,
    pub lines: Vec<String>,
    pub scroll: Anim,
    pub most: f32,
}

pub struct Picker {
    pub mode: PickMode,
    pub field: Field,
    base: PathBuf,
    /// what a new name is for
    pub target: PathBuf,
    pub entries: Vec<Entry>,
    pub index: usize,
    pub scroll: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    /// the file, and when it was written last if it's there
    Admin(PathBuf, Option<SystemTime>),
    Unsaved(u64),
    Overwrite(PathBuf),
}

#[derive(Clone, Copy, PartialEq)]
enum After {
    Nothing,
    CloseTab(u64),
    Quit,
}

pub struct Zone {
    pub rect: Rect,
    pub radius: f32,
    pub action: Action,
}

pub struct Ripple {
    pub at: (f32, f32),
    pub zone: (Rect, f32),
    pub grow: Anim,
}

pub struct Ui {
    pub config: Config,
    pub view: View,
    pub fonts: Fonts,
    pub theme: Theme,
    themes: (Theme, Theme),
    theme_fade: Anim,
    pub source: theme::Source,
    /// drawn glyphs are out of date
    pub stale_glyphs: bool,

    pub tabs: Vec<Tab>,
    pub cur: usize,
    next_id: u64,
    /// where the tab strip is scrolled to, and the pill in it
    pub strip: Anim,
    pub pill: Anim,
    pub content: Anim,
    pub focus: Focus,
    pub focused: bool,

    pub side: Anim,
    pub gutter: Anim,
    pub glow: Anim,
    pub root: PathBuf,
    pub tree: Tree,
    pub open_dirs: HashMap<PathBuf, Anim>,
    pub side_scroll: Anim,
    pub side_height: f32,

    pub find: Field,
    pub replace: Field,
    pub case: bool,
    pub word: bool,
    pub find_card: Anim,
    pub replace_row: Anim,
    pub options_card: Anim,
    pub matches: Vec<Range<usize>>,
    /// where the caret was before searching
    origin: usize,
    matches_for: (u64, u64, Option<(usize, usize)>, Query),

    pub picker: Picker,
    pub picker_card: Anim,
    pub dialog: Option<Dialog>,
    pub dialog_card: Anim,
    after: After,
    pub toast: String,
    pub toast_card: Anim,
    toast_until: Instant,
    pub sweep: Anim,

    pub zones: Vec<Zone>,
    pub keyboard: Option<Action>,
    pub access_document: Option<(u64, u64, usize)>,
    pub hover: HashMap<Action, Anim>,
    pub press: HashMap<Action, Anim>,
    /// what the pointer is on, settled before each frame
    pub hover_action: Option<Action>,
    pub ripples: Vec<Ripple>,
    pub pointer: Option<(f32, f32)>,
    /// Alt is down, so a click adds a caret
    pub alt: bool,
    pub held: Option<Action>,
    clicks: (u32, Instant, (f32, f32)),
    /// where on the scroll bar's thumb it was grabbed
    grab: f32,

    pub blink: Anim,
    blink_at: Instant,
    last_input: Instant,
    next_poll: Instant,

    /// logical to physical pixels
    pub scale: f32,
    pub size: (f32, f32),
    /// the text area, from the last frame
    pub text_area: Rect,
    /// bring the caret into view on the next frame
    pub follow: bool,
    pub maximized: bool,
    /// draw our own round corners
    pub round: bool,
    pub outline: bool,
    pub dirty: bool,
    pub requests: Vec<Request>,

    pub post: Post,
    pub keeper: Keeper,
    keep_at: Instant,
    autosave_at: Instant,
    pub menu: Menu,
    config_stamp: Option<SystemTime>,
    pub preview: crate::preview::Preview,
    pub preview_card: Anim,
    pub menu_card: Anim,
    pub sheet: Option<Sheet>,
    pub sheet_card: Anim,
    /// something in the card is still moving
    pub sheet_moves: bool,
    pub panel: Panel,
    pub panel_card: Anim,
    /// the process group of the tool that's running
    pub running: Option<i32>,
    pub split: Option<Split>,
    pub split_card: Anim,
    /// the text areas of the side in use and the other one
    pub areas: [Rect; 2],
    /// where tabs start, and how wide they are
    pub tab_left: f32,
    pub tab_wide: f32,
    /// the switches in the options card
    pub knobs: Vec<Anim>,
    pub options_scroll: f32,
    pub regex: bool,
    pub find_error: Option<String>,
    pub recents: Vec<PathBuf>,
    /// closed tabs, and where the caret was
    pub closed: Vec<(PathBuf, usize)>,
    pub speller: Option<Speller>,
    /// hunspell and lp are installed
    pub has: (bool, bool),
    /// a tab being dragged: where it was grabbed, and if it's out of the window's head
    pub tab_drag: Option<(u64, f32, bool)>,
    /// pressed on selected text, which may become a drag
    lift: Option<(usize, (f32, f32))>,
    dragging: Option<(u64, Range<usize>)>,
    pub drop_at: Option<usize>,
    /// text an input method is still composing, and the caret in it
    pub ime: (String, usize),
    /// for the input method's own window
    pub caret_box: Rect,
    told: (u64, u64, Range<usize>),
}

impl Ui {
    pub fn new(config: Config, post: Post, keeper: Keeper) -> Result<Self, String> {
        let now = Instant::now();
        let view = View::load();
        let mut source = theme::Source::default();
        let theme = source.load(&config, &post);
        let on = |b: bool| Anim::new(b as u8 as f32);
        let mut ui = Self {
            fonts: Fonts::new(&theme.ui_font, mono(&config, &theme))?,
            themes: (theme.clone(), theme.clone()),
            theme,
            theme_fade: Anim::new(1.0),
            source,
            stale_glyphs: false,
            tabs: Vec::new(),
            cur: 0,
            next_id: 1,
            strip: Anim::new(0.0),
            pill: Anim::new(0.0),
            content: Anim::new(1.0),
            focus: Focus::Editor,
            focused: false,
            side: on(view.sidebar),
            gutter: on(view.numbers),
            glow: on(view.glow),
            root: std::env::current_dir().unwrap_or_else(|_| config::home()),
            tree: Tree::default(),
            open_dirs: HashMap::new(),
            side_scroll: Anim::new(0.0),
            side_height: 0.0,
            find: Field::default(),
            replace: Field::default(),
            case: false,
            word: false,
            find_card: Anim::new(0.0),
            replace_row: Anim::new(0.0),
            options_card: Anim::new(0.0),
            matches: Vec::new(),
            origin: 0,
            matches_for: Default::default(),
            picker: Picker {
                mode: PickMode::Open,
                field: Field::default(),
                base: config::home(),
                target: PathBuf::new(),
                entries: Vec::new(),
                index: 0,
                scroll: 0,
            },
            picker_card: Anim::new(0.0),
            dialog: None,
            dialog_card: Anim::new(0.0),
            after: After::Nothing,
            toast: String::new(),
            toast_card: Anim::new(0.0),
            toast_until: now,
            sweep: Anim::new(1.0),
            zones: Vec::new(),
            keyboard: None,
            access_document: None,
            hover: HashMap::new(),
            press: HashMap::new(),
            hover_action: None,
            ripples: Vec::new(),
            pointer: None,
            alt: false,
            held: None,
            clicks: (0, now, (0.0, 0.0)),
            grab: 0.0,
            blink: Anim::new(1.0),
            blink_at: now + BLINK,
            last_input: now,
            next_poll: now + POLL,
            scale: 1.0,
            size: (0.0, 0.0),
            text_area: Rect::default(),
            follow: false,
            maximized: false,
            round: true,
            outline: false,
            dirty: true,
            requests: Vec::new(),
            post,
            keeper,
            keep_at: now + KEEP,
            autosave_at: now + Duration::from_secs(config.editor.autosave_minutes * 60),
            menu: Menu::default(),
            config_stamp: stamp(&config::file()),
            preview: Default::default(),
            preview_card: Anim::new(0.0),
            menu_card: Anim::new(0.0),
            sheet: None,
            sheet_card: Anim::new(0.0),
            sheet_moves: false,
            panel: Panel { title: String::new(), lines: Vec::new(), scroll: Anim::new(0.0), most: 0.0 },
            panel_card: Anim::new(0.0),
            running: None,
            split: None,
            split_card: Anim::new(0.0),
            areas: Default::default(),
            tab_left: 0.0,
            tab_wide: 1.0,
            knobs: Vec::new(),
            options_scroll: 0.0,
            regex: false,
            find_error: None,
            recents: recent::load(50),
            closed: Vec::new(),
            speller: None,
            has: (system::has("hunspell"), system::has("lp")),
            tab_drag: None,
            lift: None,
            dragging: None,
            drop_at: None,
            ime: Default::default(),
            caret_box: Rect::default(),
            told: (0, 0, 0..0),
            view,
            config,
        };
        ui.knobs = ui.views().iter().map(|v| Anim::new(v.1 as u8 as f32)).collect();
        ui.set_scale(1.0)?;
        ui.new_tab();
        if ui.view.spell {
            ui.spell(true);
        }
        Ok(ui)
    }

    pub fn set_scale(&mut self, scale: f32) -> Result<(), String> {
        self.scale = scale;
        self.fonts.set_mono_size(self.config.font.size * 4.0 / 3.0 * scale * self.view.zoom)?;
        self.stale_glyphs = true;
        self.dirty = true;
        for t in &mut self.tabs {
            // keep the same line at the top; the next frame puts the caret in place
            t.caret.0.jump(-1.0);
        }
        Ok(())
    }

    fn zoom(&mut self, zoom: f32) {
        let old = self.fonts.metrics.height;
        self.view.zoom = zoom.clamp(0.5, 4.0);
        if self.set_scale(self.scale).is_ok() {
            let by = self.fonts.metrics.height / old;
            for t in &mut self.tabs {
                let y = t.scroll.1.target() * by;
                t.scroll.1.jump(y.round());
            }
            self.follow = true;
        }
        self.view.save();
        self.say_with("Zoom {}%", &[&format!("{:.0}", self.view.zoom * 100.0)]);
    }

    pub fn tab(&mut self) -> &mut Tab {
        &mut self.tabs[self.cur]
    }

    pub fn doc(&mut self) -> &mut Doc {
        &mut self.tabs[self.cur].doc
    }

    /// What a tab is called.
    pub fn name_of(&self, i: usize) -> String {
        let d = &self.tabs[i].doc;
        if d.path.is_some() { d.name() } else { self.source.tr("Untitled").to_owned() }
    }

    pub fn title(&self) -> String {
        let d = &self.tabs[self.cur].doc;
        format!("{}{} – Quill", if d.dirty() { "• " } else { "" }, self.name_of(self.cur))
    }

    pub fn say(&mut self, text: impl Into<String>) {
        let now = Instant::now();
        self.toast = self.source.tr(&text.into()).to_owned();
        self.toast_card.to(1.0, now, self.theme.motion.spring);
        self.toast_until = now + Duration::from_millis(2600);
        self.dirty = true;
    }

    /// The same, with parts that aren't translated.
    pub fn say_with(&mut self, text: &str, parts: &[&str]) {
        let text = self.source.fill(text, parts);
        self.say(text);
    }

    // ── Tabs ──

    fn push(&mut self, doc: Doc) -> usize {
        let now = Instant::now();
        let mut shown = Anim::new(0.0);
        shown.to(1.0, now, self.theme.motion.shift);
        let id = self.next_id;
        self.next_id += 1;
        let zero = || (Anim::new(0.0), Anim::new(0.0));
        let tab = Tab {
            git: Default::default(),
            id,
            doc,
            x: Anim::new(-1e6), // not placed yet
            shown,
            scroll: zero(),
            caret: (Anim::new(-1.0), Anim::new(0.0)),
            dot: Anim::new(0.0),
            top: None,
            warned: false,
            discard: false,
        };
        // an untouched empty tab makes room
        if self.tabs.len() == 1 && self.tabs[0].doc.path.is_none() && !self.tabs[0].doc.dirty() {
            self.tabs.clear();
            self.split = None;
            self.split_card.jump(0.0);
        }
        self.tabs.push(tab);
        self.tabs.len() - 1
    }

    /// A tab that isn't shown yet.
    pub fn add_tab(&mut self) {
        self.push(Doc::new(self.config.editor.tab_width, self.config.editor.spaces));
    }

    pub fn new_tab(&mut self) {
        self.add_tab();
        self.show(self.tabs.len() - 1);
    }

    pub fn show(&mut self, i: usize) {
        let now = Instant::now();
        self.aim(i.min(self.tabs.len() - 1));
        self.content = Anim::new(0.0);
        self.content.to(1.0, now, self.theme.motion.shift);
        self.focus = Focus::Editor;
        self.origin = 0;
        self.wake();
    }

    /// Change which tab the side in use shows. The other side keeps its place.
    fn aim(&mut self, i: usize) {
        if let Some(s) = &mut self.split {
            let (old, new) = (self.tabs[self.cur.min(self.tabs.len() - 1)].id, self.tabs[i].id);
            if old != new && s.id == old {
                let t = &mut self.tabs[self.cur];
                std::mem::swap(&mut t.scroll, &mut s.scroll);
                std::mem::swap(&mut t.caret, &mut s.caret);
                t.doc.swap_view();
            }
            if old != new && s.id == new {
                let t = &mut self.tabs[i];
                (s.scroll, s.caret) = (t.scroll, t.caret);
                t.doc.copy_view();
            }
        }
        self.cur = i;
    }

    pub fn splitting(&self) -> bool {
        self.split_card.target() == 1.0
    }

    pub fn toggle_split(&mut self) {
        let now = Instant::now();
        let on = !self.splitting();
        if on {
            if self.previewing() {
                self.toggle_preview();
            }
            let t = &mut self.tabs[self.cur];
            t.doc.copy_view();
            self.split = Some(Split { id: t.id, scroll: t.scroll, caret: t.caret, right: false });
        }
        self.split_card.to(on as u8 as f32, now, self.theme.motion.enter);
        self.follow = true;
        self.dirty = true;
    }

    /// Go to the other side of a split view.
    pub fn flip(&mut self) {
        let Some(mut s) = self.split.take() else { return };
        let old = self.tabs[self.cur].id;
        if let Some(i) = self.tabs.iter().position(|t| t.id == s.id) {
            if s.id == old {
                let t = &mut self.tabs[i];
                std::mem::swap(&mut t.scroll, &mut s.scroll);
                std::mem::swap(&mut t.caret, &mut s.caret);
                t.doc.swap_view();
            }
            (s.id, self.cur, s.right) = (old, i, !s.right);
            self.areas.swap(0, 1);
            self.text_area = self.areas[0];
        }
        self.split = Some(s);
    }

    /// The line at the top of a tab's view.
    pub fn top_line(&self, i: usize) -> usize {
        let t = &self.tabs[i];
        t.top.unwrap_or_else(|| t.doc.line_at((t.scroll.1.target() / self.fonts.metrics.height) as usize).0)
    }

    fn session(&self) -> Session {
        let kept: Vec<usize> = (0..self.tabs.len()).filter(|i| self.tabs[*i].doc.path.is_some() || self.tabs[*i].doc.dirty()).collect();
        let pages = kept.iter().map(|i| Page::new(&self.tabs[*i].doc, self.top_line(*i))).collect();
        Session::new(pages, kept.iter().position(|i| *i == self.cur).unwrap_or(0), &self.root)
    }

    pub fn restore(&mut self, sessions: &[Session]) {
        let mut rescued = 0;
        for (n, s) in sessions.iter().enumerate() {
            let mut show = None;
            for (i, p) in s.pages.iter().enumerate() {
                let Some(d) = p.open() else { continue };
                let at = self.push(d);
                self.tabs[at].top = Some(p.top);
                rescued += (n > 0 || !self.keeper.main) as usize;
                if i == s.current {
                    show = Some(at);
                }
            }
            if let Some(i) = show.or((!s.pages.is_empty()).then(|| self.tabs.len() - 1)) {
                self.show(i);
            }
            if let Some(r) = s.root.as_deref().and_then(files::from_uri).filter(|r| n == 0 && r.is_dir()) {
                self.root = r;
            }
        }
        if rescued > 0 && self.keeper.main {
            self.say("Unsaved text from a window that crashed is back");
        }
    }

    fn note_recent(&mut self, path: &Path) {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        self.recents.retain(|p| p != path);
        self.recents.insert(0, path.to_owned());
        let path = path.to_owned();
        std::thread::spawn(move || {
            let _one = ONE.lock();
            recent::add(&path);
        });
    }

    pub fn open(&mut self, path: &Path) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        if path.is_dir() {
            self.root = path;
            self.side_scroll.jump(0.0);
            self.set_view(0, true);
            return;
        }
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
        if let Some(i) = self.tabs.iter().position(|t| t.doc.path.as_deref().is_some_and(|p| real(p) == real(&path))) {
            return self.show(i);
        }
        match Doc::load(&path, self.config.editor.tab_width, self.config.editor.spaces) {
            Ok(d) => {
                let i = self.push(d);
                self.show(i);
                if path.exists() {
                    self.note_recent(&path);
                }
            }
            Err(e) => self.say_with("Can't open {}: {}", &[&files::short(&path), &e.to_string()]),
        }
    }

    pub fn close_tab(&mut self, id: u64) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        if self.tabs[i].doc.dirty() {
            self.show(i);
            return self.ask(Dialog::Unsaved(id));
        }
        self.remove(i);
    }

    pub fn remove(&mut self, i: usize) {
        if self.tabs.len() == 1 {
            let none = self.keeper.main.then(|| Session::new(Vec::new(), 0, &self.root));
            let _ = self.keeper.finish(none);
            self.requests.push(Request::Close);
            return;
        }
        if self.split.as_ref().is_some_and(|s| s.id == self.tabs[i].id) {
            self.split = None;
            self.split_card.jump(0.0);
        }
        if i == self.cur {
            self.show(if i + 1 < self.tabs.len() { i + 1 } else { i - 1 });
        }
        let t = self.tabs.remove(i);
        if self.cur > i {
            self.cur -= 1;
        }
        if let Some(p) = t.doc.path {
            self.closed.push((p, t.doc.caret));
        }
        self.dirty = true;
    }

    /// Close the window, once every changed file is saved or given up.
    pub fn quit(&mut self) {
        if self.keeper.main {
            // unsaved text comes back next time, so there's nothing to ask
            let now = self.session();
            match self.keeper.finish(Some(now)) {
                Ok(()) => return self.requests.push(Request::Close),
                Err(e) => self.say_with("The session can't be kept: {}", &[&e.to_string()]),
            }
        }
        match self.tabs.iter().position(|t| t.doc.dirty() && !t.discard) {
            Some(i) => {
                self.show(i);
                self.after = After::Quit;
                self.ask(Dialog::Unsaved(self.tabs[i].id));
            }
            None => {
                if !self.keeper.main {
                    let _ = self.keeper.finish(None);
                }
                self.requests.push(Request::Close);
            }
        }
    }

    // ── Saving ──

    pub fn save(&mut self) {
        let d = self.doc();
        match d.path.clone() {
            Some(p) if d.changed_on_disk() => self.ask(Dialog::Overwrite(p)),
            Some(p) => self.save_to(&p),
            None => self.pick(PickMode::SaveAs),
        }
    }

    fn save_to(&mut self, path: &Path) {
        let now = Instant::now();
        let v = &self.view;
        let (trim, end_break, backup) = (v.trim, v.end_break, v.backup);
        let d = self.doc();
        d.tidy(d.style.trim.unwrap_or(trim), d.style.end_break.unwrap_or(end_break));
        match d.save_io(path, backup) {
            Err(e) if e.kind()==std::io::ErrorKind::PermissionDenied && path.is_file() && crate::admin::available() => {
                let Ok(time) = path.metadata().and_then(|m| m.modified()) else {
                    self.cancel_after();
                    return self.say(e.to_string());
                };
                self.ask(Dialog::Admin(path.to_owned(), Some(time)));
            }
            // a new file in a folder that isn't ours
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && !path.exists() && crate::admin::available() => {
                self.ask(Dialog::Admin(path.to_owned(), None));
            }
            Ok(note) => {
                self.note_recent(path);
                self.tab().warned = false;
                self.sweep = Anim::new(0.0);
                let ms = self.theme.motion.enter.0 * 2.2;
                self.sweep.to(1.0, now, (ms, self.theme.motion.color.1));
                if let Some(n) = note {
                    self.say(n);
                }
                self.tree.refresh();
                match std::mem::replace(&mut self.after, After::Nothing) {
                    After::Nothing => {}
                    After::CloseTab(id) => self.close_tab(id),
                    After::Quit => self.quit(),
                }
            }
            Err(e) => {
                self.cancel_after();
                self.say_with("Not saved: {}", &[&e.to_string()]);
            }
        }
        self.dirty = true;
    }

    fn cancel_after(&mut self) {
        self.after = After::Nothing;
        for t in &mut self.tabs {
            t.discard = false;
        }
    }

    // ── Cards ──

    fn ask(&mut self, d: Dialog) {
        self.dialog = Some(d);
        self.dialog_card.to(1.0, Instant::now(), self.theme.motion.spring);
        self.dirty = true;
    }

    pub fn asking(&self) -> bool {
        self.dialog_card.target() == 1.0
    }

    fn answer(&mut self, a: Answer) {
        if !self.asking() {
            return;
        }
        self.dialog_card.to(0.0, Instant::now(), self.theme.motion.exit);
        match (self.dialog.clone(), a) {
            (_, Answer::Cancel) => self.cancel_after(),
            (Some(Dialog::Unsaved(id)), Answer::Yes) => {
                if self.after == After::Nothing {
                    self.after = After::CloseTab(id);
                }
                self.save();
            }
            (Some(Dialog::Unsaved(id)), Answer::No) => {
                if self.after == After::Quit {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                        t.discard = true;
                    }
                    self.quit();
                } else if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                    self.remove(i);
                }
            }
            (Some(Dialog::Admin(path,stamp)), Answer::Yes) => {
                let backup = self.view.backup;
                let tab = self.tab();
                let (bytes,_) = tab.doc.encoded();
                let save = crate::admin::Save { id:tab.id,version:tab.doc.version,path,stamp,backup,bytes,
                    format:(tab.doc.encoding,tab.doc.crlf) };
                let post = self.post.clone();
                self.cancel_after();
                self.say("Waiting for the password…");
                std::thread::spawn(move || {
                    let result = save.write();
                    let _ = post.send(Event::Admin(save,result));
                });
            }
            (Some(Dialog::Admin(..)), Answer::No) => self.cancel_after(),
            (Some(Dialog::Overwrite(p)), Answer::Yes) => self.save_to(&p),
            (Some(Dialog::Overwrite(_)), Answer::No) => {
                // take the version on disk, if it's this file's own
                self.cancel_after();
                match self.doc().reload(None) {
                    Ok(()) => self.say("Reloaded from disk"),
                    Err(e) => self.say_with("Can't reload: {}", &[&e.to_string()]),
                }
            }
            (None, _) => {}
        }
        self.dirty = true;
    }

    pub fn pick(&mut self, mode: PickMode) {
        let path = self.doc().path.clone();
        let base = path.as_ref().and_then(|p| p.parent()).unwrap_or(&self.root).to_owned();
        let p = &mut self.picker;
        p.mode = mode;
        match mode {
            PickMode::Line | PickMode::Recent | PickMode::NewFile | PickMode::NewFolder | PickMode::Rename => p.field.set("", false),
            PickMode::Open => p.field.set(with_slash(files::short(&base)), false),
            PickMode::SaveAs | PickMode::Pdf => {
                let name = path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
                let name = if mode == PickMode::Pdf { name.unwrap_or("Untitled".into()) + ".pdf" } else { name.unwrap_or_default() };
                p.field.set(with_slash(files::short(&base)) + &name, false);
            }
        }
        p.base = base;
        self.focus = Focus::Picker;
        self.picker_card.to(1.0, Instant::now(), self.theme.motion.spring);
        self.options_card.to(0.0, Instant::now(), self.theme.motion.exit);
        self.list();
    }

    /// The folder being typed, and what's in it that fits.
    fn list(&mut self) {
        let p = &mut self.picker;
        (p.index, p.scroll) = (0, 0);
        p.entries.clear();
        if p.mode.small() {
            return;
        }
        if p.mode == PickMode::Recent {
            let part = p.field.text.to_lowercase();
            let fits = self.recents.iter().filter(|r| files::short(r).to_lowercase().contains(&part));
            p.entries = fits.map(|r| Entry { name: crate::menu::name_of(r), path: r.clone(), dir: false }).collect();
            return;
        }
        let (dir, part) = p.field.text.rsplit_once('/').map_or(("", p.field.text.as_str()), |(d, f)| (&p.field.text[..d.len() + 1], f));
        let part = part.to_lowercase();
        let hidden = self.view.hidden || part.starts_with('.');
        p.entries = files::list(&files::expand(dir, &p.base), hidden);
        p.entries.retain(|e| e.name.to_lowercase().contains(&part));
        p.entries.sort_by_key(|e| !e.name.to_lowercase().starts_with(&part));
    }

    pub fn close_picker(&mut self) {
        self.picker_card.to(0.0, Instant::now(), self.theme.motion.exit);
        self.focus = Focus::Editor;
        self.dirty = true;
    }

    fn choose(&mut self, i: usize) {
        let Some(e) = self.picker.entries.get(i).cloned() else { return };
        if e.dir {
            self.picker.field.set(with_slash(files::short(&e.path)), false);
            self.list();
        } else if matches!(self.picker.mode, PickMode::Open | PickMode::Recent) {
            self.close_picker();
            self.open(&e.path);
        } else {
            self.picker.field.set(files::short(&e.path), false);
        }
        self.dirty = true;
    }

    fn accept(&mut self) {
        let p = &self.picker;
        let path = files::expand(p.field.text.trim_end(), &p.base);
        match p.mode {
            PickMode::NewFile | PickMode::NewFolder | PickMode::Rename => self.name(),
            PickMode::Recent => self.choose(p.index),
            PickMode::Pdf => self.save_pdf(&path),
            PickMode::Line => {
                let line: Option<usize> = p.field.text.trim().parse().ok();
                self.close_picker();
                if let Some(n) = line {
                    let d = self.doc();
                    let line = n.clamp(1, d.text.len_lines()) - 1;
                    d.go(d.text.line_to_char(line), false);
                    self.moved();
                }
            }
            PickMode::SaveAs => {
                if path.is_dir() {
                    self.say("Type a file name");
                } else if path.exists() && self.doc().path.as_ref() != Some(&path) {
                    self.close_picker();
                    self.ask(Dialog::Overwrite(path));
                } else {
                    self.close_picker();
                    self.save_to(&path);
                }
            }
            PickMode::Open if p.field.text.ends_with('/') && p.index == 0 => {
                // a whole folder: show it in the sidebar
                self.close_picker();
                self.open(&path);
            }
            PickMode::Open if !p.entries.is_empty() => self.choose(p.index),
            PickMode::Open => {
                self.close_picker();
                self.open(&path);
            }
        }
    }

    fn show_find(&mut self, replace: bool) {
        let now = Instant::now();
        let sel = self.doc().selected();
        self.origin = self.doc().selection().start;
        if !sel.is_empty() && !sel.contains('\n') {
            self.find.set(sel, true);
        } else {
            self.find.all = !self.find.text.is_empty();
        }
        self.focus = Focus::Find;
        self.find_card.to(1.0, now, self.theme.motion.spring);
        self.replace_row.to(replace as u8 as f32, now, self.theme.motion.shift);
        self.options_card.to(0.0, now, self.theme.motion.exit);
        self.dirty = true;
    }

    fn hide_find(&mut self) {
        self.find_card.to(0.0, Instant::now(), self.theme.motion.exit);
        self.tabs.iter_mut().for_each(|t| t.doc.scope = None);
        self.focus = Focus::Editor;
        self.dirty = true;
    }

    pub fn finding(&self) -> bool {
        self.find_card.target() == 1.0
    }

    pub fn update_matches(&mut self) {
        let t = &self.tabs[self.cur];
        let text = if self.finding() { self.find.text.clone() } else { String::new() };
        let q = Query { text, case: self.case, word: self.word, regex: self.regex };
        let key = (t.id, t.doc.version, t.doc.scope, q);
        if key != self.matches_for {
            let found = t.doc.find(&key.3);
            self.find_error = found.as_ref().err().cloned();
            self.matches = found.unwrap_or_default();
            self.matches_for = key;
        }
    }

    /// The match that's selected now.
    pub fn at_match(&self) -> Option<usize> {
        let sel = self.tabs[self.cur].doc.selection();
        self.matches.iter().position(|m| *m == sel)
    }

    fn jump(&mut self, forward: bool, from: usize) {
        self.update_matches();
        let next = if forward {
            self.matches.iter().find(|m| m.start >= from).or(self.matches.first())
        } else {
            self.matches.iter().rev().find(|m| m.end <= from).or(self.matches.last())
        };
        if let Some(m) = next.cloned() {
            self.doc().go(m.start, false);
            self.doc().go(m.end, true);
            self.moved();
        }
    }

    fn step(&mut self, forward: bool) {
        let sel = self.doc().selection();
        self.jump(forward, if forward { sel.end } else { sel.start });
        self.origin = self.doc().selection().start;
    }

    fn do_replace(&mut self, all: bool) {
        self.update_matches();
        let with = self.replace.text.clone();
        if all {
            let m = std::mem::take(&mut self.matches);
            let q = std::mem::take(&mut self.matches_for).3;
            if !m.is_empty() {
                let with = self.doc().replacements(&q, &m, &with);
                self.doc().replace_all(&m, &with);
            }
            self.say_with("{} replaced", &[&m.len().to_string()]);
        } else {
            if let Some(i) = self.at_match() {
                let (m, q) = (self.matches[i].clone(), self.matches_for.3.clone());
                let with = self.doc().replacements(&q, std::slice::from_ref(&m), &with);
                self.doc().replace(m, &with[0]);
            }
            let from = self.doc().caret;
            self.jump(true, from);
        }
        self.moved();
    }

    /// The switches of the options card.
    pub fn views(&self) -> [(&'static str, bool); 14] {
        let v = &self.view;
        let on = [
            v.sidebar, v.numbers, v.glow, v.wrap, v.hidden, v.map, v.margin, v.blanks, v.copies, v.spell, v.autosave, v.backup, v.trim, v.end_break,
        ];
        std::array::from_fn(|i| (SWITCHES[i], on[i]))
    }

    fn spell(&mut self, on: bool) {
        self.view.spell = on && self.has.0;
        self.speller = self.view.spell.then(|| Speller::start(&self.config.spelling.language, self.post.clone()));
        if on && !self.has.0 {
            self.say("Checking spelling needs hunspell and a dictionary");
        }
    }

    pub fn arrived(&mut self, e: Event) {
        match e {
            Event::Wallpaper(new) => {
                if self.source.accept(new) {
                    self.reload_theme(Instant::now());
                }
            }
            Event::Admin(job, result) => match result {
                Err(e) => self.say_with("Not saved: {}", &[&e.to_string()]),
                Ok(()) => {
                    let Some(tab) = self.tabs.iter_mut().find(|t| t.id == job.id) else { return };
                    let doc = &mut tab.doc;
                    if doc.version == job.version && (doc.encoding,doc.crlf) == job.format {
                        doc.mark_saved(&job.path);
                        tab.warned = false;
                        self.say("Saved with administrator authorization");
                    } else {
                        self.say("Saved the earlier version. Newer edits are still unsaved.");
                    }
                }
            },
            Event::Access(request) => { if let Some(r) = request { self.access_action(r); } else { self.access_document = None; } self.dirty = true; }
            Event::Hits(token, hits) => self.search_results(token,hits),
            Event::Git(result) => {
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == result.id) {
                    t.git.finish(&t.doc,result);
                    self.dirty = true;
                }
            }
            Event::Paste(text) => self.paste(&text),
            Event::Drop(text, true) => {
                let paths: Vec<PathBuf> = text.lines().filter_map(|l| files::from_uri(l.trim())).collect();
                paths.iter().for_each(|p| self.open(p));
                self.drop_at = None;
            }
            Event::Drop(text, false) => self.drop_text(&text),
            Event::Spelled(words) => {
                if let Some(s) = &mut self.speller {
                    s.learned(words);
                }
            }
            Event::NoSpeller if self.speller.is_some() => {
                self.set_view(9, false);
                self.say("hunspell has no dictionary for your language");
            }
            Event::NoSpeller => {}
            Event::Tool(done) => self.tool_done(*done),
            Event::Say(s, part) => self.say_with(s, &[&part]),
        }
        self.dirty = true;
    }

    // ── Dragging text and files ──

    /// Something is dragged over the window: show where it would go.
    pub fn drag_over(&mut self, p: Option<(f32, f32)>, text: bool) {
        self.pointer = p;
        if p.and_then(|p| self.under(p)).is_some_and(|z| z.action == Action::Pane) {
            self.flip();
        }
        let over = p.filter(|p| text && self.text_area.has(*p));
        self.drop_at = over.map(|p| self.text_at(p));
        self.dirty = true;
    }

    fn drop_text(&mut self, text: &str) {
        if let Some(at) = self.drop_at.take() {
            self.doc().go(at, false);
            self.doc().insert(&text.replace("\r\n", "\n"));
            let end = self.doc().caret;
            self.doc().go(at, false);
            self.doc().go(end, true);
            self.focus = Focus::Editor;
            self.moved();
        }
    }

    /// Our own text was dropped here.
    pub fn drop_own(&mut self, copy: bool) {
        let (Some((id, from)), Some(at)) = (self.dragging.take(), self.drop_at.take()) else { return };
        if self.tabs[self.cur].id == id {
            self.doc().move_text(from, at, copy);
        } else if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
            let text = self.tabs[i].doc.text.slice(from.clone()).to_string();
            self.drop_at = Some(at);
            self.drop_text(&text);
            if !copy {
                self.tabs[i].doc.replace(from, "");
            }
        }
        self.focus = Focus::Editor;
        self.moved();
    }

    /// The drag is over. `gone`: another program took the text, and it should leave here.
    pub fn drag_done(&mut self, gone: bool) {
        self.drop_at = None;
        if let Some((id, from)) = self.dragging.take().filter(|_| gone) {
            if let Some(t) = self.tabs.iter_mut().find(|t| t.id == id) {
                t.doc.replace(from, "");
            }
        }
        self.dirty = true;
    }

    // ── Input methods ──

    /// The text next to the caret, with the caret and the selection's other end in bytes.
    pub fn around(&self) -> (String, i32, i32) {
        const MOST: usize = 900; // characters; the protocol allows 4000 bytes
        let f = match self.focus {
            Focus::Editor => {
                let d = &self.tabs[self.cur].doc;
                let line = d.line();
                let from = d.text.line_to_char(line).max(d.caret.saturating_sub(MOST / 2));
                let to = d.line_end(line).min(from + MOST);
                let text = d.text.slice(from..to).to_string();
                let bytes = |p: usize| (d.text.char_to_byte(p.clamp(from, to)) - d.text.char_to_byte(from)) as i32;
                return (text, bytes(d.caret), bytes(d.anchor));
            }
            Focus::Find => &self.find,
            Focus::Replace => &self.replace,
            Focus::Picker => &self.picker.field,
        };
        if f.text.len() > 4000 {
            return Default::default();
        }
        let at = f.before().len() as i32;
        (f.text.clone(), at, at)
    }

    /// `delete` counts bytes before and after the caret.
    pub fn compose(&mut self, delete: (u32, u32), commit: Option<&str>, preedit: (String, usize)) {
        if self.asking() || self.menu_open() || self.sheet_open() {
            if let Some(text) = commit.filter(|c| !c.is_empty()) {
                self.overlay_input(text);
            }
            return;
        }
        if self.focus == Focus::Editor && delete != (0, 0) {
            let d = self.doc();
            let at = d.text.char_to_byte(d.caret);
            let from = d.text.byte_to_char(at.saturating_sub(delete.0 as usize));
            let to = d.text.byte_to_char((at + delete.1 as usize).min(d.text.len_bytes()));
            d.replace(from..to, "");
        }
        if let Some(c) = commit.filter(|c| !c.is_empty()) {
            if self.focus == Focus::Editor {
                self.doc().type_text(c);
            } else {
                self.typed(c);
            }
            self.moved();
        } else if !preedit.0.is_empty() && self.ime.0.is_empty() && self.focus == Focus::Editor && !self.doc().selection().is_empty() {
            self.doc().insert(""); // what's composed replaces the selection
        }
        self.ime = preedit;
        self.wake();
    }

    pub(crate) fn set_view(&mut self, i: usize, on: bool) {
        let (now, m) = (Instant::now(), &self.theme.motion);
        let v = on as u8 as f32;
        match i {
            0 => {
                self.view.sidebar = on;
                self.side.to(v, now, (m.enter.0, m.shift.1));
            }
            1 => {
                self.view.numbers = on;
                self.gutter.to(v, now, m.shift);
            }
            2 => {
                self.view.glow = on;
                self.glow.to(v, now, m.color);
            }
            3 => {
                self.view.wrap = on;
                self.follow = true;
            }
            4 => {
                self.view.hidden = on;
                self.tree.clear();
            }
            5 => {
                self.view.map = on;
                self.follow = true;
            }
            6 => self.view.margin = on,
            7 => self.view.blanks = on,
            8 => self.view.copies = on,
            9 => self.spell(on),
            10 => {
                self.view.autosave = on;
                self.autosave_at = now + Duration::from_secs(self.config.editor.autosave_minutes * 60);
            }
            11 => self.view.backup = on,
            12 => self.view.trim = on,
            _ => self.view.end_break = on,
        }
        let on = self.views()[i].1; // spelling may have refused
        self.knobs[i].to(on as u8 as f32, now, self.theme.motion.shift);
        self.view.save();
        self.dirty = true;
    }

    // ── Time ──

    /// Something was typed or clicked: the caret stays lit for a while.
    pub fn wake(&mut self) {
        let now = Instant::now();
        self.blink.to(1.0, now, (60.0, [0.0, 0.0, 1.0, 1.0]));
        self.blink_at = now + BLINK;
        self.last_input = now;
        self.dirty = true;
    }

    pub fn moved(&mut self) {
        self.follow = true;
        self.wake();
    }

    pub fn next_wake(&self, now: Instant) -> Duration {
        let mut at = self.next_poll.min(self.blink_at.max(now));
        if self.toast_card.target() == 1.0 {
            at = at.min(self.toast_until);
        }
        at.saturating_duration_since(now)
    }

    pub fn tick(&mut self, now: Instant) {
        if now >= self.blink_at {
            self.blink_at = now + BLINK;
            // it rests after a while, so an idle window draws nothing
            let rest = !self.focused || now > self.last_input + Duration::from_secs(12);
            let to = if rest || self.blink.target() == 0.0 { 1.0 } else { 0.0 };
            if to != self.blink.target() {
                self.blink.to(to, now, (160.0, self.theme.motion.color.1));
                self.dirty = true;
            }
        }
        if self.toast_card.target() == 1.0 && now >= self.toast_until {
            self.toast_card.to(0.0, now, self.theme.motion.exit);
            self.dirty = true;
        }
        if now >= self.next_poll {
            self.next_poll = now + POLL;
            self.poll(now);
        }
        if self.theme_fade.active(now) || self.theme != self.themes.1 {
            let t = self.theme_fade.get(now);
            self.theme = if t >= 1.0 { self.themes.1.clone() } else { self.themes.0.blend(&self.themes.1, t) };
            self.dirty = true;
        }
    }

    /// New fonts, or new sizes for them. What's in view stays there.
    fn refont(&mut self) {
        let old = self.fonts.metrics.height;
        if let Ok(f) = Fonts::new(&self.theme.ui_font, mono(&self.config, &self.theme)) {
            self.fonts = f;
        }
        if self.set_scale(self.scale).is_ok() {
            let by = self.fonts.metrics.height / old;
            for t in &mut self.tabs {
                let y = t.scroll.1.target() * by;
                t.scroll.1.jump(y.round());
            }
            self.follow = true;
        }
    }

    /// Use `config.toml` as it is now.
    pub fn reload_config(&mut self) {
        self.config_stamp = stamp(&config::file());
        let new = match Config::read() {
            Ok(c) => c,
            Err(e) => return self.say_with("config.toml has a mistake: {}", &[e.message()]),
        };
        let old = std::mem::replace(&mut self.config, new);
        if (old.font.size, &old.font.family) != (self.config.font.size, &self.config.font.family) {
            self.refont();
        }
        if old.spelling.language != self.config.spelling.language && self.view.spell {
            self.spell(true);
        }
        if old.editor.autosave_minutes != self.config.editor.autosave_minutes {
            self.autosave_at = Instant::now() + Duration::from_secs(self.config.editor.autosave_minutes * 60);
        }
        self.reload_theme(Instant::now());
    }

    fn reload_theme(&mut self, now: Instant) {
        self.dirty = true;
        let new = self.source.load(&self.config, &self.post);
        if new != self.themes.1 {
            let old = &self.themes.1;
            if new.ui_font != old.ui_font || new.mono_font != old.mono_font {
                if let Ok(f) = Fonts::new(&new.ui_font, mono(&self.config, &new)) {
                    self.fonts = f;
                    let _ = self.set_scale(self.scale);
                }
            }
            self.theme_fade = Anim::new(0.0);
            self.theme_fade.to(1.0, now, new.motion.palette);
            self.themes = (self.theme.clone(), new);
        }
    }

    fn poll(&mut self, now: Instant) {
        if let Some(t) = self.tabs.get_mut(self.cur) {
            t.git.check(t.id,&t.doc,self.post.clone());
        }
        if stamp(&config::file()) != self.config_stamp {
            self.reload_config();
        }
        if self.source.changed() {
            self.reload_theme(now);
        }
        if self.tree.refresh() {
            self.dirty = true;
        }
        if now >= self.keep_at {
            self.keep_at = now + KEEP;
            let s = self.session();
            self.keeper.keep(s);
        }
        if self.view.autosave && now >= self.autosave_at {
            self.autosave_at = now + Duration::from_secs(self.config.editor.autosave_minutes * 60);
            let backup = self.view.backup;
            for t in &mut self.tabs {
                let Some(p) = t.doc.path.clone().filter(|_| t.doc.dirty() && !t.doc.changed_on_disk()) else { continue };
                if let Err(e) = t.doc.save(&p, backup) {
                    self.toast = self.source.fill("{} can't be saved: {}", &[&t.doc.name(), &e]);
                    self.toast_card.to(1.0, now, self.theme.motion.spring);
                    self.toast_until = now + Duration::from_secs(4);
                }
                self.dirty = true;
            }
        }
        for i in 0..self.tabs.len() {
            let t = &mut self.tabs[i];
            if t.warned || !t.doc.changed_on_disk() {
                continue;
            }
            let name = t.doc.name();
            if t.doc.dirty() {
                t.warned = true;
                self.say_with("{} changed on disk. Your edits are kept.", &[&name]);
            } else {
                match t.doc.reload(None) {
                    Ok(()) => self.say_with("{} was reloaded", &[&name]),
                    Err(e) => {
                        t.warned = true;
                        self.say_with("{} changed, but can't be read: {}", &[&name, &e.to_string()]);
                    }
                }
            }
        }
    }

    /// Is anything still moving?
    pub fn moving(&self, now: Instant) -> bool {
        let t = &self.tabs[self.cur];
        let own = [
            &self.theme_fade, &self.strip, &self.pill, &self.content, &self.side, &self.gutter, &self.glow, &self.side_scroll,
            &self.find_card, &self.replace_row, &self.options_card, &self.picker_card, &self.dialog_card,
            &self.toast_card, &self.menu_card, &self.sheet_card, &self.preview_card, &self.panel_card, &self.panel.scroll, &self.split_card, &self.sweep, &self.blink, &t.scroll.0, &t.scroll.1, &t.caret.0, &t.caret.1,
        ];
        let other = self.split.as_ref().map(|s| (s, self.tabs.iter().find(|t| t.id == s.id)));
        let other = other.is_some_and(|(s, t)| {
            let t = t.map(|t| [t.scroll.0, t.scroll.1, t.caret.0, t.caret.1]).unwrap_or([s.scroll.0; 4]);
            [s.scroll.0, s.scroll.1, s.caret.0, s.caret.1].iter().chain(&t).any(|a| a.active(now))
        });
        self.sheet_open() && self.sheet_moves || self.previewing() && (self.preview.late || self.preview.scroll.is_some_and(|s| s.active(now))) || own.into_iter().chain(&self.knobs).any(|a| a.active(now))
            || other
            || self.tabs.iter().any(|t| t.x.active(now) || t.shown.active(now) || t.dot.active(now))
            || self.hover.values().chain(self.press.values()).chain(self.open_dirs.values()).any(|a| a.active(now))
            || self.ripples.iter().any(|r| r.grow.active(now))
    }

    // ── Pointer ──

    pub fn under(&self, p: (f32, f32)) -> Option<&Zone> {
        self.zones.iter().rev().find(|z| z.rect.has(p))
    }

    pub fn hovered(&self) -> Option<Action> {
        // while something is held, nothing else lights up
        let z = self.under(self.pointer?)?;
        self.held.as_ref().is_none_or(|h| *h == z.action).then(|| z.action.clone())
    }

    pub fn cursor(&self) -> Cursor {
        match self.held.clone().or_else(|| self.hovered()) {
            Some(Action::Editor | Action::Pane | Action::Focus(_)) => Cursor::Text,
            Some(Action::SideEdge) => Cursor::Resize,
            None | Some(Action::Block | Action::Preview | Action::Title | Action::Sidebar | Action::ScrollBar | Action::Map | Action::Away | Action::Panel) => Cursor::Default,
            Some(_) => Cursor::Pointer,
        }
    }

    pub fn motion(&mut self, p: Option<(f32, f32)>) {
        let before = self.hovered();
        self.pointer = p;
        self.dirty |= before != self.hovered();
        let Some(p) = p else { return };
        match self.held {
            Some(Action::Editor) if self.lift.is_some() => {
                let from = self.lift.map_or(p, |l| l.1);
                if (p.0 - from.0).hypot(p.1 - from.1) > 6.0 * self.scale {
                    self.lift = None;
                    self.held = None;
                    let t = &self.tabs[self.cur];
                    self.dragging = Some((t.id, t.doc.selection()));
                    self.requests.push(Request::Drag(t.doc.selected()));
                }
            }
            Some(Action::Tab(id)) => self.drag_tab(id, p),
            Some(Action::Map) => self.drag_map(p.1),
            Some(Action::SideEdge) => {
                let most = (self.size.0 / self.scale * 0.6).clamp(160.0, 600.0);
                self.view.side = (p.0 / self.scale).round().clamp(160.0, most);
                self.dirty = true;
            }
            Some(Action::Editor) => {
                let at = self.text_at(p);
                if self.clicks.0 == 1 && !self.alt && at != self.doc().caret {
                    self.doc().go(at, true);
                    self.moved();
                }
            }
            Some(Action::ScrollBar) => self.drag_bar(p.1),
            _ => {}
        }
    }

    fn drag_tab(&mut self, id: u64, p: (f32, f32)) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        if self.tab_drag.is_none() {
            if (p.0 - self.clicks.2 .0).hypot(p.1 - self.clicks.2 .1) < 8.0 * self.scale || self.tabs.len() == 1 {
                return;
            }
            self.tab_drag = Some((id, self.clicks.2 .0 - self.tab_left - self.tabs[i].x.target(), false));
        }
        let Some((_, grab, out)) = &mut self.tab_drag else { return };
        *out = p.1 > 110.0 * self.scale || p.1 < -20.0 * self.scale;
        let x = (p.0 - self.tab_left - *grab).max(-self.tab_wide * 0.3);
        self.tabs[i].x.jump(x);
        let to = ((x / self.tab_wide).round().max(0.0) as usize).min(self.tabs.len() - 1);
        self.move_tab(i, to);
    }

    pub fn move_tab(&mut self, from: usize, to: usize) {
        if from != to {
            let id = self.tabs[self.cur].id;
            let t = self.tabs.remove(from);
            self.tabs.insert(to, t);
            self.cur = self.tabs.iter().position(|t| t.id == id).unwrap_or(0);
        }
        self.dirty = true;
    }

    /// Rows of the overview map: how tall one is, how far it's scrolled, and what the window covers.
    pub fn map_view(&self) -> (f32, f32, f32, f32) {
        let (m, a) = (self.fonts.metrics.height, self.text_area);
        let t = &self.tabs[self.cur];
        let row = (2.6 * self.scale).round().max(2.0);
        let range = self.scroll_range();
        let at = if range > 0.0 { (t.scroll.1.get(Instant::now()) / range).clamp(0.0, 1.0) } else { 0.0 };
        let tall = t.doc.row_count() as f32 * row;
        let seen = a.h / m * row;
        let shift = ((tall - a.h).max(0.0) * at).round();
        (row, shift, t.scroll.1.get(Instant::now()) / m * row - shift, seen)
    }

    fn drag_map(&mut self, y: f32) {
        let (row, shift, _, seen) = self.map_view();
        let to = (y - self.text_area.y + shift - seen / 2.0) / row * self.fonts.metrics.height;
        let to = to.clamp(0.0, self.scroll_range()).round();
        let m = (self.theme.motion.exit.0, self.theme.motion.enter.1);
        self.tab().scroll.1.to(to, Instant::now(), m);
        self.dirty = true;
    }

    /// The position in the text at a point in the window.
    fn text_at(&mut self, (x, y): (f32, f32)) -> usize {
        let (a, m) = (self.text_area, self.fonts.metrics);
        let t = self.tab();
        let y = (y - a.y + t.scroll.1.target()) / m.height;
        t.doc.at_spot(y.max(0.0) as usize, (x - a.x + t.scroll.0.target()) / m.width)
    }

    pub fn scroll_range(&self) -> f32 {
        let d = &self.tabs[self.cur].doc;
        let text = d.row_count() as f32 * self.fonts.metrics.height;
        // long files can scroll past their end
        if text > self.text_area.h { text - self.text_area.h * 0.6 } else { 0.0 }
    }

    pub fn thumb(&self) -> Option<(f32, f32)> {
        let (range, h) = (self.scroll_range(), self.text_area.h);
        let len = (h * h / (range + h)).max(36.0 * self.scale);
        (range > 0.0).then_some((len, h - len))
    }

    fn drag_bar(&mut self, y: f32) {
        let Some((_, room)) = self.thumb() else { return };
        let to = ((y - self.grab - self.text_area.y) / room).clamp(0.0, 1.0) * self.scroll_range();
        self.tab().scroll.1.jump(to.round());
        self.dirty = true;
    }

    pub fn press(&mut self, p: (f32, f32), button: u32, shift: bool) {
        self.keyboard = None;
        const LEFT: u32 = 0x110;
        const RIGHT: u32 = 0x111;
        const MIDDLE: u32 = 0x112;
        let now = Instant::now();
        self.pointer = Some(p);
        let Some(z) = self.under(p) else { return };
        let (mut action, rect, radius) = (z.action.clone(), z.rect, z.radius);
        if action == Action::Away {
            self.close_menu();
            return self.close_sheet();
        }
        if action == Action::Pane {
            self.flip();
            let bar = p.0 > rect.x + rect.w - 14.0 * self.scale && !self.view.map && self.thumb().is_some();
            action = if bar { Action::ScrollBar } else { Action::Editor };
        }
        if button == MIDDLE && action == Action::Editor {
            let at = self.text_at(p);
            self.focus = Focus::Editor;
            self.doc().go(at, false);
            self.wake();
            return self.requests.push(Request::PastePrimary);
        }
        if button == RIGHT {
            let which = match &action {
                Action::Editor => {
                    let at = self.text_at(p);
                    self.focus = Focus::Editor;
                    if !self.doc().selection().contains(&at) {
                        self.doc().go(at, false);
                    }
                    self.wake();
                    Which::Edit
                }
                Action::Tab(id) | Action::CloseTab(id) => Which::Tab(*id),
                Action::Path(path, dir) => Which::Path(path.clone(), *dir),
                Action::Sidebar => Which::Path(self.root.clone(), true),
                _ => Which::Main,
            };
            if which != Which::Main {
                return self.open_menu(which, p, false);
            }
        }
        if button == MIDDLE {
            if let Action::Tab(id) | Action::CloseTab(id) = action {
                self.close_tab(id);
            }
            return;
        }
        if button == RIGHT && action == Action::Title {
            self.requests.push(Request::Menu);
        }
        if button != LEFT {
            return;
        }
        let near = (p.0 - self.clicks.2 .0).abs() + (p.1 - self.clicks.2 .1).abs() < 6.0 * self.scale;
        let again = near && now < self.clicks.1 + Duration::from_millis(400);
        self.clicks = (if again { self.clicks.0 % 3 + 1 } else { 1 }, now, p);
        self.held = Some(action.clone());
        let on_card = matches!(action, Action::Toggle(_) | Action::Options | Action::Block);
        if !on_card && self.options_card.target() == 1.0 {
            self.options_card.to(0.0, now, self.theme.motion.exit);
        }
        match action {
            Action::Title if again => self.requests.push(Request::Maximize),
            Action::Title => self.requests.push(Request::Move),
            Action::Editor => {
                self.focus = Focus::Editor;
                let at = self.text_at(p);
                self.doc().stops.clear();
                let on_selection = self.doc().selection().contains(&at);
                match self.clicks.0 {
                    // it's a drag if the pointer moves, or a click if not
                    1 if self.alt => self.doc().caret_at(at),
                    1 if !shift && on_selection => self.lift = Some((at, p)),
                    1 => self.doc().go(at, shift),
                    _ if self.alt => {}
                    2 => self.doc().select_word(at),
                    _ => {
                        let line = self.doc().text.char_to_line(at);
                        self.doc().select_line(line);
                    }
                }
                self.wake();
            }
            Action::ScrollBar => {
                if let Some((len, room)) = self.thumb() {
                    let top = self.text_area.y + room * self.tab().scroll.1.target() / self.scroll_range();
                    self.grab = if (top..top + len).contains(&p.1) { p.1 - top } else { len / 2.0 };
                    self.drag_bar(p.1);
                }
            }
            Action::Focus(f) => {
                self.focus = f;
                self.origin = self.doc().selection().start;
                self.wake();
            }
            Action::Map => self.drag_map(p.1),
            Action::Block | Action::Sidebar | Action::SideEdge | Action::Panel | Action::Preview => {}
            _ => {
                if self.theme.motion.ripple {
                    let mut grow = Anim::new(0.0);
                    grow.to(1.0, now, (520.0 / 320.0 * self.theme.motion.enter.0, self.theme.motion.enter.1));
                    self.ripples.push(Ripple { at: p, zone: (rect, radius), grow });
                }
                if let Action::Tab(id) = action {
                    if let Some(i) = self.tabs.iter().position(|t| t.id == id).filter(|i| *i != self.cur) {
                        self.show(i);
                    }
                }
            }
        }
        self.dirty = true;
    }

    pub fn release(&mut self) {
        let Some(held) = self.held.take() else { return };
        self.dirty = true;
        if let Some((at, _)) = self.lift.take() {
            self.doc().go(at, false);
            self.wake();
        }
        if held == Action::SideEdge {
            self.view.save();
        }
        if let Some((id, _, out)) = self.tab_drag.take() {
            if out {
                self.detach(id);
            }
            return;
        }
        // a button works if it's let go where it was pressed
        if self.hovered().as_ref() == Some(&held) {
            self.act(held);
        }
    }

    pub(crate) fn act(&mut self, a: Action) {
        let now = Instant::now();
        match a {
            Action::CloseTab(id) => self.close_tab(id),
            Action::NewTab => self.new_tab(),
            Action::Side => self.set_view(0, !self.view.sidebar),
            Action::Find if self.finding() => self.hide_find(),
            Action::Find => self.show_find(false),
            Action::HideFind => self.hide_find(),
            Action::Options => {
                let on = 1.0 - self.options_card.target();
                let m = &self.theme.motion;
                self.options_card.to(on, now, if on == 1.0 { m.spring } else { m.exit });
            }
            Action::Toggle(i) => self.set_view(i, !self.views()[i].1),
            Action::Minimize => self.requests.push(Request::Minimize),
            Action::Maximize => self.requests.push(Request::Maximize),
            Action::Close => self.quit(),
            Action::Path(p, true) => {
                let m = self.theme.motion.shift;
                let a = self.open_dirs.entry(p).or_insert(Anim::new(0.0));
                a.to(1.0 - a.target(), now, m);
            }
            Action::Path(p, false) => self.open(&p),
            Action::Fold(line) => {
                self.doc().fold_at(line);
                self.wake();
            }
            Action::Step(forward) => self.step(forward),
            Action::Case => self.case = !self.case,
            Action::Word => self.word = !self.word,
            Action::Replace(all) => self.do_replace(all),
            Action::Save => self.save(),
            Action::Pick(i) => self.choose(i),
            Action::Answer(a) => self.answer(a),
            Action::Menu if self.menu_open() => self.close_menu(),
            Action::Menu => self.main_menu(),
            Action::Item(i) => self.choose_item(i),
            Action::Status(i) => {
                let which = [Which::Lang, Which::Encoding, Which::Breaks, Which::Indent][i as usize].clone();
                let z = self.zones.iter().rev().find(|z| z.action == Action::Status(i)).map(|z| z.rect).unwrap_or_default();
                self.open_menu(which, (z.x, z.y - 6.0 * self.scale), true);
            }
            Action::Regex => self.regex = !self.regex,
            Action::Scope => {
                let sel = self.doc().selection();
                self.doc().scope = match self.doc().scope {
                    None if !sel.is_empty() => Some((sel.start, sel.end)),
                    None => return self.say("Select the text to look in first"),
                    Some(_) => None,
                };
            }
            Action::File(p) => self.open(&p),
            Action::Link(l) => self.follow_link(&l),
            Action::Recent => self.pick(PickMode::Recent),
            Action::Sheet(p) => self.sheet_press(p),
            Action::HidePanel => self.panel_card.to(0.0, now, self.theme.motion.exit),
            Action::StopTool => {
                if let Some(id) = self.running {
                    tools::stop(id);
                }
            }
            _ => {}
        }
        self.dirty = true;
    }

    fn main_menu(&mut self) {
        let z = self.zones.iter().rev().find(|z| z.action == Action::Menu).map(|z| z.rect).unwrap_or_default();
        self.open_menu(Which::Main, (z.x, z.y + z.h + 8.0 * self.scale), false);
    }

    /// Tell other programs about a new selection, once it's settled.
    pub fn settle_selection(&mut self) {
        let t = &self.tabs[self.cur];
        let key = (t.id, t.doc.version, t.doc.selection());
        if self.held.is_none() && key != self.told {
            if !key.2.is_empty() && key.2.len() < 10 << 20 {
                self.requests.push(Request::Select(t.doc.selected()));
            }
            self.told = key;
        }
    }

    /// `lines` for a wheel, `pixels` for a touchpad.
    pub fn scroll(&mut self, (dx, dy): (f32, f32), wheel: bool) {
        let Some(z) = self.pointer.and_then(|p| self.under(p)) else { return };
        let action = z.action.clone();
        if action == Action::Pane {
            self.flip();
            self.scroll_by(Action::Editor, (dx, dy), wheel);
            return self.flip();
        }
        self.scroll_by(action, (dx, dy), wheel);
    }

    fn scroll_by(&mut self, action: Action, (dx, dy): (f32, f32), wheel: bool) {
        let now = Instant::now();
        let m = (self.theme.motion.exit.0, self.theme.motion.enter.1);
        let go = |a: &mut Anim, by: f32, max: f32| {
            let to = (a.target() + by).clamp(0.0, max.max(0.0)).round();
            if wheel { a.to(to, now, m) } else { a.jump(to) }
        };
        match action {
            Action::Editor | Action::ScrollBar | Action::Map | Action::Fold(_) => {
                let max = self.scroll_range();
                let t = self.tab();
                go(&mut t.scroll.1, dy, max);
                if !t.doc.wraps() {
                    go(&mut t.scroll.0, dx, f32::MAX);
                }
            }
            Action::Path(..) | Action::Sidebar => go(&mut self.side_scroll, dy, self.side_height),
            Action::Preview | Action::Link(_) => {
                let most = self.preview.most(self.text_area.h);
                if let Some(s) = &mut self.preview.scroll {
                    go(s, dy, most);
                }
            }
            Action::Panel => go(&mut self.panel.scroll, dy, self.panel.most),
            Action::Item(_) => {
                let by = if dy > 0.0 { 2 } else { -2 };
                self.menu.scroll = self.menu.scroll.saturating_add_signed(by);
            }
            Action::Toggle(_) => self.options_scroll += dy,
            Action::Sheet(_) | Action::Block if matches!(self.sheet, Some(Sheet::Settings(_))) => {
                if let Some(Sheet::Settings(card)) = &mut self.sheet {
                    go(&mut card.scroll, dy, f32::MAX);
                }
            }
            Action::Sheet(_) | Action::Block if self.sheet_open() => self.sheet_press(Press::Turn(dy > 0.0)),
            Action::Pick(_) => {
                let p = &mut self.picker;
                let max = p.entries.len().saturating_sub(crate::view::PICK_ROWS);
                let by = if dy > 0.0 { 1 } else { -1 };
                p.scroll = p.scroll.saturating_add_signed(by).min(max);
                p.index = p.index.clamp(p.scroll, p.scroll + crate::view::PICK_ROWS - 1);
            }
            _ => {}
        }
        self.dirty = true;
    }

    // ── Keyboard ──

    fn overlay_input(&mut self, text: &str) {
        if self.asking() { return; }
        if self.menu_open() { self.menu_key(Keysym::NoSymbol,Some(text)); }
        else { self.settings_input(text); }
    }

    pub fn paste(&mut self, text: &str) {
        if self.menu_open() || self.sheet_open() {
            self.overlay_input(text.lines().next().unwrap_or_default());
            return;
        }
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        match self.focus {
            Focus::Editor if !self.asking() => {
                self.doc().paste(&text);
                self.moved();
            }
            Focus::Editor => {}
            _ => {
                self.typed(&text);
            }
        }
        self.wake();
    }

    fn typed(&mut self, s: &str) {
        match self.focus {
            Focus::Find => {
                self.find.insert(s);
                self.search();
            }
            Focus::Replace => self.replace.insert(s),
            Focus::Picker => {
                self.picker.field.insert(s);
                self.list();
            }
            Focus::Editor => {}
        }
    }

    /// Go to the first match as the query is typed, or back if there's none.
    fn search(&mut self) {
        let from = self.origin;
        self.doc().go(from, false);
        self.moved();
        self.jump(true, from);
    }

    pub fn key(&mut self, key: Keysym, text: Option<&str>, mods: Modifiers) {
        self.wake();
        if (key == Keysym::F8 || self.keyboard.is_some() || matches!(key, Keysym::Tab | Keysym::ISO_Left_Tab)) && !mods.ctrl && self.frame_key(key, mods.shift) {
            return;
        }
        let typed = text.filter(|t| !mods.ctrl && !mods.alt && !mods.logo && !t.chars().any(char::is_control));
        // letters mean the same with shift or caps lock on
        let key = match key.key_char() {
            Some(c) if c.is_ascii_uppercase() => Keysym::from_char(c.to_ascii_lowercase()),
            _ => key,
        };
        if self.asking() {
            match key {
                Keysym::Return | Keysym::KP_Enter => self.answer(Answer::Yes),
                Keysym::Escape => self.answer(Answer::Cancel),
                _ => {}
            }
            return;
        }
        if mods.ctrl && key == Keysym::v && (self.menu_open() || self.sheet_open()) {
            self.requests.push(Request::Paste);
            return;
        }
        if self.menu_open() {
            return self.menu_key(key, typed);
        }
        if self.sheet_open() {
            if matches!(self.sheet, Some(Sheet::Settings(_))) {
                return self.settings_key(key, typed, mods.ctrl);
            }
            match key {
                Keysym::Escape | Keysym::F1 => self.close_sheet(),
                Keysym::Return | Keysym::KP_Enter if matches!(self.sheet, Some(Sheet::Print(..))) => {
                    self.sheet_press(if self.has.1 { Press::Print } else { Press::Pdf })
                }
                Keysym::Return | Keysym::KP_Enter => self.close_sheet(),
                Keysym::Page_Down | Keysym::Right | Keysym::Down => self.sheet_press(Press::Turn(true)),
                Keysym::Page_Up | Keysym::Left | Keysym::Up => self.sheet_press(Press::Turn(false)),
                _ => {}
            }
            return;
        }
        if self.shortcut(key, mods) {
            return;
        }
        if self.focus == Focus::Editor {
            return self.edit_key(key, typed, mods);
        }
        self.field_key(key, typed, mods);
    }

    fn shortcut(&mut self, key: Keysym, m: Modifiers) -> bool {
        if let Some(n) = key.key_char().and_then(|c| c.to_digit(10)).filter(|n| m.ctrl && m.alt && *n > 0) {
            self.run_tool(n as usize - 1);
            return true;
        }
        let n = self.tabs.len();
        match (key, m.ctrl, m.shift, m.alt) {
            (Keysym::m, true, true, _) => self.toggle_preview(),
            (Keysym::p, true, true, _) => self.launcher(Which::Palette),
            (Keysym::f, true, true, _) => self.launcher(Which::Search),
            (Keysym::Up | Keysym::Down, true, _, true) => self.run(Cmd::Caret(key == Keysym::Down)),
            (Keysym::bracketleft | Keysym::braceleft, true, true, _) => self.run(Cmd::Fold),
            (Keysym::bracketright | Keysym::braceright, true, true, _) => self.run(Cmd::Unfold),
            (Keysym::comma, true, ..) => self.show_settings(None),
            (Keysym::F1, ..) => self.run(Cmd::Keys),
            (Keysym::F2, true, ..) => self.run(Cmd::Bookmark),
            (Keysym::F2, _, back, _) => self.next_mark(!back),
            (Keysym::F5, ..) => self.run(Cmd::Date(self.view.date.clone())),
            (Keysym::F6, ..) if self.splitting() => {
                self.flip();
                self.wake();
            }
            (Keysym::F7, ..) => self.set_view(9, !self.view.spell),
            (Keysym::F10, _, true, _) | (Keysym::Menu, ..) => {
                let c = self.caret_box;
                self.open_menu(Which::Edit, (c.x, c.y + c.h), false);
            }
            (Keysym::F10, ..) => self.main_menu(),
            (Keysym::backslash, true, ..) => self.toggle_split(),
            (Keysym::p, true, false, _) => self.run(Cmd::Print),
            (Keysym::o, true, true, _) => self.pick(PickMode::Recent),
            (Keysym::t, true, true, _) => self.run(Cmd::ReopenTab),
            (Keysym::Page_Down, true, true, _) if self.cur + 1 < n => self.move_tab(self.cur, self.cur + 1),
            (Keysym::Page_Up, true, true, _) if self.cur > 0 => self.move_tab(self.cur, self.cur - 1),
            (Keysym::Page_Down, true, false, _) => self.show((self.cur + 1) % n),
            (Keysym::Page_Up, true, false, _) => self.show((self.cur + n - 1) % n),
            (Keysym::n | Keysym::t, true, false, _) => self.new_tab(),
            (Keysym::o, true, false, _) => self.pick(PickMode::Open),
            (Keysym::s, true, false, _) => self.save(),
            (Keysym::s, true, true, _) => self.pick(PickMode::SaveAs),
            (Keysym::l | Keysym::g, true, false, _) => self.pick(PickMode::Line),
            (Keysym::f, true, false, _) => self.show_find(false),
            (Keysym::h, true, false, _) => self.show_find(true),
            (Keysym::w, true, false, _) => self.close_tab(self.tabs[self.cur].id),
            (Keysym::q, true, false, _) => self.quit(),
            (Keysym::Tab, true, ..) => self.show((self.cur + 1) % self.tabs.len()),
            (Keysym::ISO_Left_Tab, true, ..) => self.show((self.cur + self.tabs.len() - 1) % self.tabs.len()),
            (Keysym::F3, _, back, _) => self.step(!back),
            (Keysym::F9, ..) => self.set_view(0, !self.view.sidebar),
            (Keysym::z, false, _, true) => self.set_view(3, !self.view.wrap),
            (Keysym::F11, ..) => self.requests.push(Request::Fullscreen),
            (Keysym::plus | Keysym::equal | Keysym::KP_Add, true, ..) => self.zoom(self.view.zoom * 1.1),
            (Keysym::minus | Keysym::KP_Subtract, true, ..) => self.zoom(self.view.zoom / 1.1),
            (Keysym::_0 | Keysym::KP_0, true, ..) => self.zoom(1.0),
            (Keysym::v, true, false, _) | (Keysym::Insert, false, true, _) => self.requests.push(Request::Paste),
            _ => return false,
        }
        true
    }

    fn field_key(&mut self, key: Keysym, typed: Option<&str>, m: Modifiers) {
        let enter = matches!(key, Keysym::Return | Keysym::KP_Enter);
        match self.focus {
            Focus::Picker => {
                let p = &mut self.picker;
                let last = p.entries.len().saturating_sub(1);
                match key {
                    Keysym::Escape => {
                        self.cancel_after();
                        return self.close_picker();
                    }
                    _ if enter => return self.accept(),
                    Keysym::Tab => {
                        let i = p.index;
                        return self.choose(i);
                    }
                    Keysym::Down | Keysym::Up => {
                        p.index = if key == Keysym::Down { (p.index + 1).min(last) } else { p.index.saturating_sub(1) };
                        p.scroll = p.scroll.clamp((p.index + 1).saturating_sub(crate::view::PICK_ROWS), p.index);
                        return;
                    }
                    _ => {}
                }
            }
            _ => match key {
                Keysym::Escape => return self.hide_find(),
                Keysym::Tab | Keysym::ISO_Left_Tab if self.replace_row.target() == 1.0 => {
                    self.focus = if self.focus == Focus::Find { Focus::Replace } else { Focus::Find };
                    return;
                }
                _ if enter && self.focus == Focus::Replace => return self.do_replace(m.ctrl || m.alt),
                _ if enter => return self.step(!m.shift),
                Keysym::Down => return self.step(true),
                Keysym::Up => return self.step(false),
                _ => {}
            },
        }
        if let Some(t) = typed.filter(|t| !t.is_empty()) {
            return self.typed(t);
        }
        let f = match self.focus {
            Focus::Find => &mut self.find,
            Focus::Replace => &mut self.replace,
            _ => &mut self.picker.field,
        };
        if m.ctrl && matches!(key, Keysym::c | Keysym::x) {
            self.requests.push(Request::Copy(f.text.clone()));
        } else if f.key(key, m.ctrl) && matches!(key, Keysym::BackSpace | Keysym::Delete) {
            match self.focus {
                Focus::Find => self.search(),
                Focus::Picker => self.list(),
                _ => {}
            }
        }
    }

    fn edit_key(&mut self, key: Keysym, typed: Option<&str>, m: Modifiers) {
        let page = ((self.text_area.h / self.fonts.metrics.height) as isize - 2).max(1);
        let finding = self.finding();
        let options = self.options_card.target() == 1.0;
        let copying = matches!(key, Keysym::c | Keysym::x) && m.ctrl;
        let d = &mut self.tabs[self.cur].doc;
        let (ctrl, shift, many) = (m.ctrl, m.shift, !d.extra.is_empty());
        match key {
            Keysym::Escape if options => self.options_card.to(0.0, Instant::now(), self.theme.motion.exit),
            Keysym::Escape if many => {
                d.extra.clear();
                d.go(d.caret, false);
            }
            Keysym::Escape if finding => self.hide_find(),
            Keysym::Escape if self.panel_card.target() == 1.0 => self.panel_card.to(0.0, Instant::now(), self.theme.motion.exit),
            Keysym::Escape => {
                d.stops.clear();
                d.go(d.caret, false);
            }
            Keysym::Up | Keysym::Down if m.alt => d.move_lines(key == Keysym::Down),
            Keysym::Left => d.each(|d| match d.selection() {
                r if !r.is_empty() && !shift && !ctrl => d.go(r.start, false),
                _ => d.go(if ctrl { d.prev_word(d.caret) } else { d.prev(d.caret) }, shift),
            }),
            Keysym::Right => d.each(|d| match d.selection() {
                r if !r.is_empty() && !shift && !ctrl => d.go(r.end, false),
                _ => d.go(if ctrl { d.next_word(d.caret) } else { d.next(d.caret) }, shift),
            }),
            Keysym::Up => d.each(|d| d.vertical(-1, shift)),
            Keysym::Down => d.each(|d| d.vertical(1, shift)),
            Keysym::Page_Up => d.each(|d| d.vertical(-page, shift)),
            Keysym::Page_Down => d.each(|d| d.vertical(page, shift)),
            Keysym::Home if ctrl => d.go(0, shift),
            Keysym::End if ctrl => d.go(d.text.len_chars(), shift),
            Keysym::Home => d.each(|d| d.home(shift)),
            Keysym::End => d.each(|d| d.end(shift)),
            Keysym::BackSpace => d.delete(ctrl, true),
            Keysym::Delete => d.delete(ctrl, false),
            Keysym::Return | Keysym::KP_Enter => d.newline(),
            Keysym::Tab if many => d.tab(),
            Keysym::Tab if !d.stops.is_empty() && d.next_stop() => {}
            Keysym::Tab => match d.trigger().map(|w| (w.chars().count(), snippets::get(d.lang.name, &w))) {
                Some((n, Ok(Some(body)))) => d.expand(n, &body),
                Some((_, Err(e))) => return self.say(e),
                _ => d.tab(),
            },
            Keysym::ISO_Left_Tab => d.each_line(Doc::untab),
            Keysym::a if ctrl => {
                d.go(0, false);
                d.go(d.text.len_chars(), true);
                return; // stay where we're looking
            }
            Keysym::z if ctrl && !shift => {
                d.undo();
            }
            Keysym::z | Keysym::y if ctrl => {
                d.redo();
            }
            _ if copying => {
                // with nothing selected, the whole line
                let text = d.copied();
                if key == Keysym::x {
                    let bare = d.selection().is_empty() && d.extra.iter().all(|c| c.range().is_empty());
                    if bare { d.each_line(Doc::delete_lines) } else { d.insert("") }
                }
                self.requests.push(Request::Copy(text));
                if key == Keysym::c {
                    return;
                }
            }
            Keysym::d if ctrl && shift => {
                if !d.select_copy() {
                    return self.say("No other copies of it");
                }
            }
            Keysym::d if ctrl => d.each_line(Doc::duplicate),
            Keysym::k if ctrl && shift => d.each_line(Doc::delete_lines),
            Keysym::slash if ctrl => d.each_line(Doc::toggle_comment),
            _ => match typed.filter(|t| !t.is_empty()) {
                Some(t) => d.type_text(t),
                None => return,
            },
        }
        self.moved();
    }
}

fn stamp(path: &Path) -> Option<SystemTime> {
    path.metadata().ok()?.modified().ok()
}

fn mono<'a>(c: &'a Config, t: &'a Theme) -> &'a str {
    if c.font.family.is_empty() { &t.mono_font } else { &c.font.family }
}

fn with_slash(mut s: String) -> String {
    if !s.ends_with('/') {
        s.push('/');
    }
    s
}
