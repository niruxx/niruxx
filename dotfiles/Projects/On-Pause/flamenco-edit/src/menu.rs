//! Menus, and every command in them.

use flamenco_ui::anim::Anim;
use crate::config::{Input, Output, Paper};
use crate::document::Encoding;
use crate::files;
use crate::ops::Letters;
use crate::print::{Job, Options};
use crate::session::{Page, Session};
use crate::snippets;
use crate::syntax;
use crate::system;
use crate::tools;
use crate::ui::{PickMode, Request, Ui};
use smithay_client_toolkit::seat::keyboard::Keysym;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Clone, Debug, PartialEq)]
pub enum Which {
    Main,
    Palette,
    Search,
    View,
    Document,
    Edit,
    Case,
    Sort,
    Date,
    Tools,
    Lang,
    Encoding,
    Reopen,
    Breaks,
    Indent,
    Tab(u64),
    Path(PathBuf, bool),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Show(Which),
    Search,
    Palette,
    Hit(crate::project::Hit),
    Key(Keysym, bool, bool, bool),
    Control(crate::ui::Action),
    Preview,
    Fold,
    Unfold,
    FoldAll,
    Copies,
    Caret(bool),
    New,
    Pick(PickMode),
    Save,
    Print,
    Quit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    All,
    Case(Letters),
    Sort(bool),
    SortFold,
    SortUnique,
    Date(String),
    Stats,
    Keys,
    EditSnippets,
    EditTools,
    Toggle(usize),
    Settings(Option<usize>),
    Tool(usize),
    Lang(&'static str),
    Encode(Encoding),
    Reopen(Encoding),
    Breaks(bool),
    Indent(usize),
    Spaces(bool),
    Convert,
    Split,
    Bookmark,
    NextMark,
    Close(u64),
    CloseOthers(u64),
    Detach(u64),
    ReopenTab,
    CopyText(String),
    Terminal(PathBuf),
    Folder(PathBuf),
    Name(PickMode, PathBuf),
    Trash(PathBuf),
    Fix(std::ops::Range<usize>, String),
    Learn(String, bool),
}

#[derive(Clone)]
pub struct Item {
    pub text: String,
    pub keys: &'static str,
    /// None is a line between groups, or a heading if it has text
    pub cmd: Option<Cmd>,
    pub on: Option<bool>,
    /// letters to point out
    pub mark: std::ops::Range<usize>,
}

#[derive(Default)]
pub struct Menu {
    which: Option<Which>,
    query: String,
    commands: Vec<Item>,
    search: Option<std::sync::Arc<()>>,
    /// the results of the last search in files, for the next time: the folder, what was looked for, and the one chosen
    found: Option<(PathBuf, String, Vec<Item>, Option<usize>)>,
    pub items: Vec<Item>,
    pub at: (f32, f32),
    /// grows upward, from the status bar
    pub up: bool,
    pub index: Option<usize>,
    /// the first item shown, when they don't all fit
    pub scroll: usize,
    /// letters typed one after another, and when the last came
    typed: Option<(String, Instant)>,
}

impl Menu {
    pub fn main(&self) -> bool {
        self.which == Some(Which::Main)
    }
}

fn item(text: impl Into<String>, keys: &'static str, cmd: Cmd) -> Item {
    Item { text: text.into(), keys, cmd: Some(cmd), on: None, mark: 0..0 }
}

fn check(text: impl Into<String>, on: bool, cmd: Cmd) -> Item {
    Item { on: Some(on), ..item(text, "", cmd) }
}

fn line() -> Item {
    head("")
}

fn head(text: &str) -> Item {
    Item { text: text.into(), keys: "", cmd: None, on: None, mark: 0..0 }
}

pub enum Sheet {
    Settings(Box<crate::settings::Card>),
    Keys,
    /// a heading and rows of names and numbers for the file, and for the selection
    Stats(Vec<(&'static str, usize, Option<usize>)>),
    Print(Box<Job>, usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Press {
    /// a row of the settings card, and the arrows in it
    Row(usize),
    Step(usize, bool),
    Numbers,
    Colors,
    Paper,
    Turn(bool),
    Print,
    Pdf,
}

/// For the shortcuts card.
pub const KEYS: [(&str, &[(&str, &str)]); 4] = [
    (
        "Files",
        &[
            ("Command palette", "Ctrl Shift P"),
            ("Find in files", "Ctrl Shift F"),
            ("Settings", "Ctrl ,"),
            ("New tab", "Ctrl N"),
            ("Open", "Ctrl O"),
            ("Open recent", "Ctrl Shift O"),
            ("Save", "Ctrl S"),
            ("Save as", "Ctrl Shift S"),
            ("Print", "Ctrl P"),
            ("Close tab", "Ctrl W"),
            ("Reopen closed tab", "Ctrl Shift T"),
            ("Next tab", "Ctrl Tab"),
            ("Move tab", "Ctrl Shift PgUp PgDn"),
            ("Quit", "Ctrl Q"),
        ],
    ),
    (
        "Finding",
        &[
            ("Find", "Ctrl F"),
            ("Replace", "Ctrl H"),
            ("Next match", "F3"),
            ("Previous match", "Shift F3"),
            ("Go to line", "Ctrl L"),
            ("Set a bookmark", "Ctrl F2"),
            ("Next bookmark", "F2"),
        ],
    ),
    (
        "Editing",
        &[
            ("Undo", "Ctrl Z"),
            ("Redo", "Ctrl Shift Z"),
            ("Toggle comment", "Ctrl /"),
            ("Add caret", "Ctrl Alt ↑ ↓"),
            ("Add caret at the pointer", "Alt click"),
            ("Select the next copy", "Ctrl Shift D"),
            ("Fold, expand all", "Ctrl Shift [ ]"),
            ("Duplicate line", "Ctrl D"),
            ("Delete line", "Ctrl Shift K"),
            ("Move line", "Alt ↑ ↓"),
            ("Indent, expand snippet", "Tab"),
            ("Insert date and time", "F5"),
            ("Your own tools", "Ctrl Alt 1 – 9"),
            ("Menu for the text", "Shift F10"),
        ],
    ),
    (
        "Viewing",
        &[
            ("Focus controls", "F8"),
            ("Main menu", "F10"),
            ("Sidebar", "F9"),
            ("Split view", "Ctrl \\"),
            ("Markdown preview", "Ctrl Shift M"),
            ("Other side", "F6"),
            ("Wrap lines", "Alt Z"),
            ("Spelling", "F7"),
            ("Zoom", "Ctrl + − 0"),
            ("Full screen", "F11"),
        ],
    ),
];

impl Ui {
    fn terminal_item(&self, items: &mut Vec<Item>, folder: &Path) {
        if self.source.terminal().is_some() {
            items.push(item("Terminal here", "", Cmd::Terminal(folder.to_owned())));
        }
    }

    pub fn launcher(&mut self, which: Which) {
        self.open_menu(which, ((self.size.0 * 0.5 - 260.0 * self.scale).max(0.0), 60.0 * self.scale), false);
        self.filter_commands();
        if self.menu.which != Some(Which::Search) {
            return;
        }
        // what's selected, or else the last search
        let selected = self.doc().selected();
        match self.menu.found.take().filter(|f| f.0 == self.root) {
            Some((root, query, items, index)) if selected.is_empty() || selected == query => {
                self.menu.query.clone_from(&query);
                self.menu.items.clone_from(&items);
                self.menu.index = index;
                self.menu.found = Some((root, query, items, index));
            }
            _ if !selected.is_empty() && !selected.contains('\n') => {
                self.menu.query = selected;
                self.filter_commands();
            }
            _ => {}
        }
    }

    fn filter_commands(&mut self) {
        let m = &mut self.menu;
        let search = m.which == Some(Which::Search);
        let prompt = if search { self.source.tr("Find in files") } else { self.source.tr("Command palette") };
        m.items = vec![head(&format!("{prompt}   ›   {}▏", m.query))];
        if search {
            m.items.push(head(&format!("{}   ·   {}", self.root.display(),self.source.tr("Enter to search"))));
        } else {
            let query = m.query.to_lowercase();
            m.items.extend(m.commands.iter().filter(|i| {
                let name = i.text.to_lowercase();
                query.split_whitespace().all(|w| name.contains(w))
            }).cloned());
        }
        m.index = (m.items.len() > 1 && !search).then_some(1);
        m.scroll = 0;
        self.dirty = true;
    }

    fn palette_items(&mut self) -> Vec<Item> {
        let mut commands = Vec::new();
        let mut pending = vec![(Which::Main, String::new()), (Which::Edit, String::new())];
        let mut seen = Vec::new();
        while let Some((which,prefix)) = pending.pop() {
            if seen.contains(&which) { continue; }
            seen.push(which.clone());
            for mut entry in self.items(&which) {
                let Some(cmd) = &entry.cmd else { continue };
                if let Cmd::Show(sub) = cmd {
                    pending.push((sub.clone(), format!("{}  ›  ", entry.text)));
                } else if !commands.iter().any(|i: &Item| i.cmd == entry.cmd) {
                    entry.text = format!("{prefix}{}",entry.text);
                    commands.push(entry);
                }
            }
        }
        for (name, key, ctrl, shift, alt) in [
            ("Find",Keysym::f,true,false,false), ("Replace",Keysym::h,true,false,false),
            ("Next match",Keysym::F3,false,false,false), ("Previous match",Keysym::F3,false,true,false),
            ("Go to line",Keysym::g,true,false,false), ("Duplicate line",Keysym::d,true,false,false),
            ("Delete line",Keysym::k,true,true,false), ("Toggle comment",Keysym::slash,true,false,false),
            ("Move line up",Keysym::Up,false,false,true), ("Move line down",Keysym::Down,false,false,true),
            ("Indent",Keysym::Tab,false,false,false), ("Unindent",Keysym::ISO_Left_Tab,false,true,false),
            ("Full screen",Keysym::F11,false,false,false), ("Other side",Keysym::F6,false,false,false),
            ("Zoom in",Keysym::plus,true,false,false), ("Zoom out",Keysym::minus,true,false,false),
            ("Reset zoom",Keysym::_0,true,false,false), ("Previous bookmark",Keysym::F2,false,true,false),
            ("Next tab",Keysym::Page_Down,true,false,false), ("Previous tab",Keysym::Page_Up,true,false,false),
            ("Move tab left",Keysym::Page_Up,true,true,false), ("Move tab right",Keysym::Page_Down,true,true,false),
        ] {
            commands.push(item(self.source.tr(name),"",Cmd::Key(key,ctrl,shift,alt)));
        }
        for (i, name) in crate::settings::labels() {
            let name = format!("{}  ›  {}", self.source.tr("Settings"), self.source.tr(name));
            commands.push(item(name, "", Cmd::Settings(Some(i))));
        }
        use crate::ui::Action;
        for (name, action) in [
            ("Match case",Action::Case),("Whole words",Action::Word),("Regular expression",Action::Regex),
            ("Selection only",Action::Scope),("Minimize",Action::Minimize),("Maximize",Action::Maximize),
            ("Close output",Action::HidePanel),("Stop tool",Action::StopTool),
        ] {
            commands.push(item(self.source.tr(name),"",Cmd::Control(action)));
        }
        if self.finding() {
            commands.push(item(self.source.tr("Replace all"),"",Cmd::Control(Action::Replace(true))));
            commands.push(item(self.source.tr("Close find"),"",Cmd::Control(Action::HideFind)));
        }
        commands.sort_by_key(|i| i.text.to_lowercase());
        commands
    }

    fn search_folder(&mut self) {
        if self.menu.query.is_empty() { return; }
        let root = self.root.clone();
        let query = self.menu.query.clone();
        let post = self.post.clone();
        let open = self.tabs.iter().filter(|t| t.doc.dirty()).filter_map(|t| Some((t.doc.path.clone()?, t.doc.text.clone()))).collect();
        let generation = std::sync::Arc::new(());
        self.menu.search = Some(generation.clone());
        self.menu.items.truncate(1);
        self.menu.items.push(head(self.source.tr("Searching…")));
        self.menu.index = None;
        self.menu.scroll = 0;
        std::thread::spawn(move || {
            let hits = crate::project::search(&root, &query, &open, || std::sync::Arc::strong_count(&generation) == 1);
            let _ = post.send(crate::ui::Event::Hits(generation, hits));
        });
    }

    pub fn search_results(&mut self, generation: std::sync::Arc<()>, hits: Vec<crate::project::Hit>) {
        if !self.menu.search.as_ref().is_some_and(|s| std::sync::Arc::ptr_eq(s,&generation)) { return; }
        self.menu.search = None;
        self.menu.items.truncate(1);
        if hits.is_empty() {
            self.menu.items.push(head(self.source.tr("No matches")));
        } else {
            self.menu.index = Some(2);
        }
        if hits.len() == crate::project::LIMIT {
            self.menu.items.push(head(self.source.tr("Only the first 1000 matches are here")));
            self.menu.index = Some(3);
        }
        // a heading for each file, then its lines
        for (i, hit) in hits.iter().enumerate() {
            if i == 0 || hits[i - 1].file != hit.file {
                let path = hit.file.strip_prefix(&self.root).unwrap_or(&hit.file).display();
                let n = hits[i..].iter().take_while(|h| h.file == hit.file).count();
                self.menu.items.push(head(&format!("{path}   ·   {n}")));
            }
            let number = format!("{}   ", hit.line + 1);
            let lead = number.len();
            let mark = hit.mark.start + lead..hit.mark.end + lead;
            self.menu.items.push(Item { mark, ..item(number + &hit.excerpt, "", Cmd::Hit(hit.clone())) });
        }
        self.menu.found = Some((self.root.clone(), self.menu.query.clone(), self.menu.items.clone(), self.menu.index));
        self.dirty = true;
    }

    pub fn menu_open(&self) -> bool {
        self.menu_card.target() == 1.0
    }

    pub fn open_menu(&mut self, which: Which, at: (f32, f32), up: bool) {
        let commands = if which == Which::Palette { self.palette_items() } else { Vec::new() };
        let items = self.items(&which);
        let found = self.menu.found.take();
        self.menu = Menu { commands, found, query: String::new(), search: None, which: Some(which), items, at, up, index: None, scroll: 0, typed: None };
        self.menu_card = Anim::new(0.0);
        self.menu_card.to(1.0, Instant::now(), self.theme.motion.shift);
        self.options_card.to(0.0, Instant::now(), self.theme.motion.exit);
        self.dirty = true;
    }

    pub fn close_menu(&mut self) {
        self.menu.search = None;
        self.menu_card.to(0.0, Instant::now(), self.theme.motion.exit);
        self.dirty = true;
    }

    fn items(&mut self, which: &Which) -> Vec<Item> {
        let mut items = self.raw_items(which);
        for item in &mut items {
            if !matches!(item.cmd, Some(Cmd::Tool(_) | Cmd::Fix(..) | Cmd::Date(_) | Cmd::Lang(_))) {
                let translated = self.source.tr(&item.text);
                if translated != item.text {
                    item.text = translated.to_owned();
                }
            }
        }
        items
    }

    fn raw_items(&mut self, which: &Which) -> Vec<Item> {
        let selected = !self.doc().selection().is_empty();
        let v = self.view.clone();
        match which {
            Which::Palette | Which::Search => Vec::new(),
            Which::Main => {
                let mut m = vec![
                    item("New", "Ctrl N", Cmd::New),
                    item("Open…", "Ctrl O", Cmd::Pick(PickMode::Open)),
                    item("Open recent…", "Ctrl Shift O", Cmd::Pick(PickMode::Recent)),
                    line(),
                    item("Save", "Ctrl S", Cmd::Save),
                    item("Save as…", "Ctrl Shift S", Cmd::Pick(PickMode::SaveAs)),
                    item("Print…", "Ctrl P", Cmd::Print),
                    line(),
                    item("Command palette", "Ctrl Shift P", Cmd::Palette),
                    item("Find in files", "Ctrl Shift F", Cmd::Search),
                    item("View", "›", Cmd::Show(Which::View)),
                    item("Document", "›", Cmd::Show(Which::Document)),
                    check("Split view", self.splitting(), Cmd::Split),
                    item("Document statistics", "", Cmd::Stats),
                    item("Tools", "›", Cmd::Show(Which::Tools)),
                    item("Edit snippets", "", Cmd::EditSnippets),
                ];
                if self.doc().lang.name == "Markdown" || self.previewing() {
                    m.push(check("Markdown preview", self.previewing(), Cmd::Preview));
                    if let Some(i) = m.last_mut() {
                        i.keys = "Ctrl Shift M";
                    }
                }
                if let Some(folder) = self.tabs[self.cur].doc.path.as_deref().and_then(Path::parent) {
                    self.terminal_item(&mut m, folder);
                }
                m.extend([
                    line(),
                    item("Settings", "Ctrl ,", Cmd::Settings(None)),
                    item("Shortcuts", "F1", Cmd::Keys),
                    item("Quit", "Ctrl Q", Cmd::Quit),
                ]);
                if !self.closed.is_empty() {
                    m.insert(3, item("Reopen closed tab", "Ctrl Shift T", Cmd::ReopenTab));
                }
                m
            }
            Which::View => self.views().into_iter().enumerate()
                .map(|(i, (label, on))| check(label, on, Cmd::Toggle(i))).collect(),
            Which::Document => vec![
                item("Fold or expand block", "Ctrl Shift [", Cmd::Fold),
                item("Fold all blocks", "", Cmd::FoldAll),
                item("Expand all blocks", "Ctrl Shift ]", Cmd::Unfold),
                item("Add caret above", "Ctrl Alt ↑", Cmd::Caret(false)),
                item("Add caret below", "Ctrl Alt ↓", Cmd::Caret(true)),
                item("Select the next copy", "Ctrl Shift D", Cmd::Copies),
                line(),
                item("Language", "›", Cmd::Show(Which::Lang)),
                item("Encoding", "›", Cmd::Show(Which::Encoding)),
                item("Line endings", "›", Cmd::Show(Which::Breaks)),
                item("Indentation", "›", Cmd::Show(Which::Indent)),
                item("Tab", "›", Cmd::Show(Which::Tab(self.tabs[self.cur].id))),
                item("Folder", "›", Cmd::Show(Which::Path(self.root.clone(), true))),
            ],
            Which::Edit => {
                let mut m = self.fixes();
                if selected {
                    m.extend([item("Cut", "Ctrl X", Cmd::Cut), item("Copy", "Ctrl C", Cmd::Copy)]);
                }
                m.extend([
                    item("Paste", "Ctrl V", Cmd::Paste),
                    item("Select all", "Ctrl A", Cmd::All),
                    line(),
                    item("Undo", "Ctrl Z", Cmd::Undo),
                    item("Redo", "Ctrl Shift Z", Cmd::Redo),
                    line(),
                    item("Change case", "›", Cmd::Show(Which::Case)),
                    item("Sort lines", "›", Cmd::Show(Which::Sort)),
                    item("Insert date and time", "›", Cmd::Show(Which::Date)),
                    item("Tools", "›", Cmd::Show(Which::Tools)),
                    line(),
                ]);
                let line = self.doc().line();
                m.push(check("Bookmark this line", self.doc().marked_lines().contains(&line), Cmd::Bookmark));
                if !self.doc().bookmarks.is_empty() {
                    m.push(item("Next bookmark", "F2", Cmd::NextMark));
                }
                m
            }
            Which::Case => vec![
                item("UPPER CASE", "", Cmd::Case(Letters::Upper)),
                item("lower case", "", Cmd::Case(Letters::Lower)),
                item("Title Case", "", Cmd::Case(Letters::Title)),
                item("iNVERTED", "", Cmd::Case(Letters::Invert)),
            ],
            Which::Sort => vec![
                item("Sort A to Z", "", Cmd::Sort(false)),
                item("Sort Z to A", "", Cmd::Sort(true)),
                line(),
                check("Ignore case", v.sort_fold, Cmd::SortFold),
                check("Remove duplicates", v.sort_unique, Cmd::SortUnique),
            ],
            Which::Date => {
                let formats = self.config.editor.date_formats.clone();
                formats.into_iter().map(|f| check(system::date(&f), f == v.date, Cmd::Date(f))).collect()
            }
            Which::Tools => {
                const KEYS: [&str; 9] = [
                    "Ctrl Alt 1", "Ctrl Alt 2", "Ctrl Alt 3", "Ctrl Alt 4", "Ctrl Alt 5", "Ctrl Alt 6", "Ctrl Alt 7", "Ctrl Alt 8", "Ctrl Alt 9",
                ];
                let tools = self.config.tools.iter().enumerate();
                let mut m: Vec<Item> = tools.map(|(i, t)| item(&t.name, KEYS.get(i).copied().unwrap_or(""), Cmd::Tool(i))).collect();
                if m.is_empty() {
                    m.push(head("Commands of your own go here"));
                }
                m.extend([line(), item("Edit tools", "", Cmd::EditTools)]);
                m
            }
            Which::Lang => {
                let now = self.doc().lang.name;
                let mut names: Vec<&'static str> = syntax::all().map(|l| l.name).collect();
                names.sort_by_key(|n| (*n != "Plain text", n.to_lowercase()));
                names.into_iter().map(|n| check(n, n == now, Cmd::Lang(n))).collect()
            }
            Which::Encoding => {
                let now = self.doc().encoding;
                let mut m = vec![head("Save as")];
                m.extend(Encoding::ALL.map(|e| check(e.name(), e == now, Cmd::Encode(e))));
                if self.doc().path.is_some() {
                    m.insert(0, item("Reopen as", "›", Cmd::Show(Which::Reopen)));
                    m.insert(1, line());
                }
                m
            }
            Which::Reopen => {
                let mut m = vec![head("Reopen as")];
                m.extend(Encoding::ALL.map(|e| item(e.name(), "", Cmd::Reopen(e))));
                m
            }
            Which::Breaks => {
                let crlf = self.doc().crlf;
                vec![check("LF: Linux, macOS", !crlf, Cmd::Breaks(false)), check("CRLF: Windows", crlf, Cmd::Breaks(true))]
            }
            Which::Indent => {
                let (tab, spaces) = (self.doc().tab, self.doc().spaces);
                let mut m = vec![check("Spaces", spaces, Cmd::Spaces(true)), check("Tabs", !spaces, Cmd::Spaces(false)), line()];
                m.extend([2, 3, 4, 8].map(|n| check(self.source.fill("{} wide", &[&n.to_string()]), n == tab, Cmd::Indent(n))));
                m.extend([line(), item("Convert the file to this", "", Cmd::Convert)]);
                m
            }
            Which::Tab(id) => {
                let path = self.tabs.iter().find(|t| t.id == *id).and_then(|t| t.doc.path.clone());
                let mut m = vec![item("Close", "Ctrl W", Cmd::Close(*id))];
                if self.tabs.len() > 1 {
                    m.push(item("Close the others", "", Cmd::CloseOthers(*id)));
                    m.push(item("Move to a new window", "", Cmd::Detach(*id)));
                }
                if let Some(p) = path {
                    m.extend([line(), item("Copy path", "", Cmd::CopyText(p.display().to_string()))]);
                    if let Some(d) = p.parent() {
                        self.terminal_item(&mut m, d);
                        m.push(item("Show folder in sidebar", "", Cmd::Folder(d.to_owned())));
                    }
                }
                m
            }
            Which::Path(p, dir) => {
                let into = if *dir { p.clone() } else { p.parent().unwrap_or(p).to_owned() };
                let mut m = vec![
                    item("New file…", "", Cmd::Name(PickMode::NewFile, into.clone())),
                    item("New folder…", "", Cmd::Name(PickMode::NewFolder, into.clone())),
                    line(),
                ];
                self.terminal_item(&mut m, &into);
                if *p != self.root {
                    if *dir {
                        m.push(item("Show only this folder", "", Cmd::Folder(p.clone())));
                    }
                    m.push(item("Rename…", "", Cmd::Name(PickMode::Rename, p.clone())));
                    m.push(item("Move to trash", "", Cmd::Trash(p.clone())));
                } else if let Some(up) = p.parent() {
                    m.push(item("Go up a folder", "", Cmd::Folder(up.to_owned())));
                }
                m.push(item("Copy path", "", Cmd::CopyText(p.display().to_string())));
                m
            }
        }
    }

    /// Corrections for the word at the caret, if it's marked.
    fn fixes(&mut self) -> Vec<Item> {
        if !self.view.spell || !self.doc().selection().is_empty() {
            return Vec::new();
        }
        let (n, prose) = (self.doc().line(), self.doc().lang.prose());
        let start = self.doc().text.line_to_char(n);
        let at = self.doc().caret - start;
        let (chars, kinds) = self.doc().colors(n);
        let Some(r) = crate::spell::words(&chars, &kinds, prose).into_iter().find(|r| (r.start..=r.end).contains(&at)) else { return Vec::new() };
        let word: String = chars[r.clone()].iter().collect();
        let Some(list) = self.speller.as_ref().and_then(|s| s.suggestions(&word)) else { return Vec::new() };
        let range = start + r.start..start + r.end;
        let mut m: Vec<Item> = list.iter().take(5).map(|w| item(w, "", Cmd::Fix(range.clone(), w.clone()))).collect();
        if m.is_empty() {
            m.push(head("No suggestions"));
        }
        m.extend([
            item("Add to dictionary", "", Cmd::Learn(word.clone(), true)),
            item("Ignore", "", Cmd::Learn(word, false)),
            line(),
        ]);
        m
    }

    pub fn menu_key(&mut self, key: Keysym, typed: Option<&str>) {
        let m = &mut self.menu;
        if matches!(m.which, Some(Which::Search | Which::Palette)) {
            if typed.is_some() || key == Keysym::BackSpace {
                m.search = None;
                if let Some(text) = typed { m.query.push_str(text); } else { m.query.pop(); }
                return self.filter_commands();
            }
            if m.which == Some(Which::Search) && m.index.is_none() && matches!(key, Keysym::Return | Keysym::KP_Enter) {
                return self.search_folder();
            }
        }
        let real: Vec<usize> = (0..m.items.len()).filter(|i| m.items[*i].cmd.is_some()).collect();
        let at = m.index.and_then(|i| real.iter().position(|r| *r == i));
        let last = real.len().saturating_sub(1);
        let to = match key {
            Keysym::Escape | Keysym::F10 | Keysym::Left => return self.close_menu(),
            Keysym::Return | Keysym::KP_Enter | Keysym::Right | Keysym::space => {
                return if let Some(i) = m.index { self.choose_item(i) };
            }
            Keysym::Down | Keysym::Tab => at.map_or(0, |a| if a == last { 0 } else { a + 1 }),
            Keysym::Up => at.map_or(last, |a| if a == 0 { last } else { a - 1 }),
            Keysym::Home => 0,
            Keysym::End => last,
            _ => {
                // the next one that starts with what was typed
                let Some(c) = typed.map(str::to_lowercase).filter(|t| !t.is_empty()) else { return };
                let n = real.len();
                let from = |start: usize, t: &str| (start..start + n).map(|i| i % n).find(|i| m.items[real[*i]].text.to_lowercase().starts_with(t));
                // letters typed quickly spell a name, or go on to the next one
                let before = m.typed.take().filter(|(_, when)| when.elapsed().as_millis() < 900).map(|(t, _)| t + &c);
                let spelled = before.and_then(|t| from(at.unwrap_or(0), &t).map(|i| (i, t)));
                let (to, text) = match spelled {
                    Some((i, t)) => (Some(i), t),
                    None => (from(at.map_or(0, |a| a + 1), &c), c),
                };
                m.typed = Some((text, Instant::now()));
                match to {
                    Some(i) => i,
                    None => return,
                }
            }
        };
        m.index = real.get(to).copied();
        self.dirty = true;
    }

    pub fn choose_item(&mut self, i: usize) {
        if !self.menu_open() {
            return;
        }
        let Some(cmd) = self.menu.items.get(i).and_then(|i| i.cmd.clone()) else { return };
        if let (Cmd::Hit(_), Some(f)) = (&cmd, &mut self.menu.found) {
            f.3 = Some(i);
        }
        match cmd {
            Cmd::Show(which) => {
                let (at, up) = (self.menu.at, self.menu.up);
                self.open_menu(which, at, up);
            }
            Cmd::Toggle(_) | Cmd::SortFold | Cmd::SortUnique | Cmd::Spaces(_) | Cmd::Indent(_) if self.menu.which != Some(Which::Palette) => {
                // switches: the menu stays, to go on
                self.run(cmd);
                if let Some(w) = self.menu.which.clone() {
                    self.menu.items = self.items(&w);
                }
            }
            _ => {
                self.close_menu();
                self.run(cmd);
            }
        }
        self.dirty = true;
    }

    pub fn run(&mut self, c: Cmd) {
        match c {
            Cmd::Show(_) => {}
            Cmd::Control(action) => self.act(action),
            Cmd::Key(key,ctrl,shift,alt) => self.key(key,None,smithay_client_toolkit::seat::keyboard::Modifiers { ctrl,shift,alt,..Default::default() }),
            Cmd::Search => self.launcher(Which::Search),
            Cmd::Palette => self.launcher(Which::Palette),
            Cmd::Hit(hit) => {
                self.open(&hit.file);
                let d = self.doc();
                if d.path.as_ref() == Some(&hit.file) && hit.line < d.text.len_lines() {
                    // go to the exact place, if the file is still as it was
                    let end = d.line_end(hit.line);
                    let start = (d.text.line_to_char(hit.line) + hit.column).min(end);
                    d.go(start,false);
                    d.go((start + hit.len).min(end),true);
                    self.moved();
                }
            }
            Cmd::Preview => self.toggle_preview(),
            Cmd::Caret(down) => { self.doc().add_caret(down); self.moved(); }
            Cmd::Fold => {
                if !self.doc().toggle_fold() { self.say("There's no block here to fold"); }
                self.moved();
            }
            Cmd::FoldAll => { self.doc().fold_all(); self.moved(); }
            Cmd::Copies => {
                if !self.doc().select_copy() {
                    self.say("No other copies of it");
                }
                self.moved();
            }
            Cmd::Unfold => { self.doc().unfold(); self.moved(); }
            Cmd::Toggle(i) => self.set_view(i, !self.views()[i].1),
            Cmd::New => self.new_tab(),
            Cmd::Pick(m) => self.pick(m),
            Cmd::Save => self.save(),
            Cmd::Print => self.show_print(),
            Cmd::Quit => self.quit(),
            Cmd::Undo => {
                self.doc().undo();
                self.moved();
            }
            Cmd::Redo => {
                self.doc().redo();
                self.moved();
            }
            Cmd::Cut | Cmd::Copy => {
                let text = self.doc().copied();
                self.requests.push(Request::Copy(text));
                if c == Cmd::Cut {
                    self.doc().insert("");
                    self.moved();
                }
            }
            Cmd::Paste => self.requests.push(Request::Paste),
            Cmd::All => {
                let d = self.doc();
                d.go(0, false);
                d.go(d.text.len_chars(), true);
            }
            Cmd::Case(l) => {
                self.doc().change_case(l);
                self.moved();
            }
            Cmd::Sort(down) => {
                let (fold, unique) = (self.view.sort_fold, self.view.sort_unique);
                self.doc().sort_lines(down, fold, unique);
                self.moved();
            }
            Cmd::SortFold => {
                self.view.sort_fold ^= true;
                self.view.save();
            }
            Cmd::SortUnique => {
                self.view.sort_unique ^= true;
                self.view.save();
            }
            Cmd::Date(f) => {
                self.doc().insert(&system::date(&f));
                self.view.date = f;
                self.view.save();
                self.moved();
            }
            Cmd::Stats => self.show_stats(),
            Cmd::Keys => self.show_sheet(Sheet::Keys),
            Cmd::EditSnippets => self.open_own(&snippets::file(), snippets::EXAMPLE),
            Cmd::Settings(at) => self.show_settings(at),
            Cmd::EditTools => {
                let first = matches!(self.config.tools.len(), 0);
                self.show_settings(None);
                if let Some(Sheet::Settings(card)) = &mut self.sheet {
                    let tool = |r: &crate::settings::Row| matches!(r.place, crate::settings::Place::Tool(_)) || r.kind == crate::settings::Kind::AddTool;
                    card.index = card.rows.iter().position(tool).unwrap_or(0);
                    if first {
                        self.say("Tools run a command on the file or the selection");
                    }
                }
            }
            Cmd::Tool(i) => self.run_tool(i),
            Cmd::Lang(n) => {
                if let Some(l) = syntax::named(n) {
                    self.doc().set_lang(l);
                }
            }
            Cmd::Encode(e) => {
                self.doc().encoding = e;
                if self.doc().dirty() {
                    self.say_with("{} is used when you save", &[e.name()]);
                }
            }
            Cmd::Reopen(e) => {
                if self.doc().dirty() {
                    return self.say("Save or undo your changes first");
                }
                match self.doc().reload(Some(e)) {
                    Ok(()) => self.moved(),
                    Err(m) => self.say_with("Can't reopen: {}", &[&m.to_string()]),
                }
            }
            Cmd::Breaks(crlf) => self.doc().crlf = crlf,
            Cmd::Indent(n) => {
                let spaces = self.doc().spaces;
                self.doc().set_indent(n, spaces);
                self.follow = true;
            }
            Cmd::Spaces(on) => {
                let tab = self.doc().tab;
                self.doc().set_indent(tab, on);
            }
            Cmd::Convert => {
                self.doc().convert_indent();
                self.moved();
            }
            Cmd::Split => self.toggle_split(),
            Cmd::Bookmark => self.doc().toggle_bookmark(),
            Cmd::NextMark => self.next_mark(true),
            Cmd::Close(id) => self.close_tab(id),
            Cmd::CloseOthers(id) => {
                let others: Vec<u64> = self.tabs.iter().filter(|t| t.id != id && !t.doc.dirty()).map(|t| t.id).collect();
                others.into_iter().for_each(|id| self.close_tab(id));
                if self.tabs.len() > 1 {
                    self.say("Files with unsaved changes stay open");
                }
            }
            Cmd::Detach(id) => self.detach(id),
            Cmd::ReopenTab => {
                if let Some((path, caret)) = self.closed.pop() {
                    self.open(&path);
                    if self.doc().path.as_deref() == Some(&path) {
                        self.doc().go(caret, false);
                        self.moved();
                    }
                }
            }
            Cmd::CopyText(t) => {
                self.requests.push(Request::Copy(t));
                self.say("Copied");
            }
            Cmd::Terminal(folder) => {
                let Some(mut terminal) = self.source.terminal() else { return };
                // most terminals start where they're started from, but Vesper may have a window open already
                if terminal.get_program() == "vesper" {
                    terminal.arg("--working-directory").arg(&folder);
                }
                match terminal.current_dir(&folder).env_remove("FLAMENCO_EDIT_SCRIPT").spawn() {
                    Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
                    Err(e) => self.say_with("Can't open a terminal: {}", &[&e.to_string()]),
                }
            }
            Cmd::Folder(p) => self.open(&p),
            Cmd::Name(mode, target) => {
                self.pick(mode);
                let name = target.file_name().unwrap_or_default().to_string_lossy().into_owned();
                self.picker.field.set(if mode == PickMode::Rename { name } else { String::new() }, true);
                self.picker.target = target;
            }
            Cmd::Trash(p) => match system::trash(&p) {
                Ok(()) => {
                    // unsaved changes to it stay open, to save somewhere
                    while let Some(i) = self.tabs.iter().position(|t| !t.doc.dirty() && t.doc.path.as_ref().is_some_and(|f| f.starts_with(&p))) {
                        if self.tabs.len() == 1 {
                            self.add_tab();
                        }
                        self.remove(i);
                    }
                    self.tree.refresh();
                    self.say_with("{} is in the trash", &[&name_of(&p)]);
                }
                Err(e) => self.say_with("Can't move {} to the trash: {}", &[&name_of(&p), &e.to_string()]),
            },
            Cmd::Fix(r, with) => {
                if r.end <= self.doc().text.len_chars() {
                    self.doc().replace(r, &with);
                    self.moved();
                }
            }
            Cmd::Learn(w, keep) => {
                if let Some(s) = &mut self.speller {
                    s.accept(&w, keep);
                }
            }
        }
        self.dirty = true;
    }

    pub fn next_mark(&mut self, forward: bool) {
        if self.doc().next_bookmark(forward) {
            self.moved();
        } else {
            self.say("No bookmarks in this file. Ctrl+F2 sets one.");
        }
    }

    /// Open one of our own settings files, with an example in it if it's new.
    pub fn open_own(&mut self, path: &Path, example: &str) {
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        self.open(path);
        let d = self.doc();
        if d.path.as_deref() == Some(path) && !path.exists() && d.text.len_chars() == 0 {
            d.insert(example);
            d.go(0, false);
            self.moved();
        }
    }

    // ── Sheets: cards over everything ──

    pub fn show_sheet(&mut self, s: Sheet) {
        self.sheet = Some(s);
        self.sheet_card.to(1.0, Instant::now(), self.theme.motion.spring);
        self.options_card.to(0.0, Instant::now(), self.theme.motion.exit);
        self.dirty = true;
    }

    pub fn sheet_open(&self) -> bool {
        self.sheet_card.target() == 1.0
    }

    pub fn close_sheet(&mut self) {
        self.sheet_card.to(0.0, Instant::now(), self.theme.motion.exit);
        self.dirty = true;
    }

    fn show_stats(&mut self) {
        let d = self.doc();
        let sel = d.selection();
        let all = d.stats(0..d.text.len_chars());
        let some = (!sel.is_empty()).then(|| d.stats(sel));
        let get = |f: fn(&crate::ops::Stats) -> usize| (f(&all), some.as_ref().map(f));
        let row = |name, f| (name, get(f).0, get(f).1);
        let rows = vec![
            row("Lines", |s| s.lines),
            row("Words", |s| s.words),
            row("Characters", |s| s.chars),
            row("Without spaces", |s| s.letters),
            row("Bytes in UTF-8", |s| s.bytes),
        ];
        self.show_sheet(Sheet::Stats(rows));
    }

    fn show_print(&mut self) {
        let options = Options {
            numbers: self.view.print_numbers,
            colors: self.view.print_colors,
            paper: self.config.print.paper,
            size: self.config.print.size,
        };
        let ratio = self.fonts.ratio;
        let job = Job::new(self.doc(), options, ratio);
        self.show_sheet(Sheet::Print(Box::new(job), 0));
    }

    /// The colors for paper: the theme's own, dark enough to read.
    pub fn ink(&self, k: syntax::Kind) -> crate::theme::Rgb {
        let c = if k == syntax::Kind::Text { [0; 3] } else { self.tint(k).0 };
        let luma = (0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * c[2] as f32) / 255.0;
        crate::theme::mix(c, [0; 3], ((luma - 0.38) / luma.max(0.01)).max(0.0))
    }

    pub fn sheet_press(&mut self, p: Press) {
        match p {
            Press::Row(i) => return self.setting_press(i),
            Press::Step(i, on) => return self.setting_step(i, on),
            _ => {}
        }
        let Some(Sheet::Print(job, page)) = &mut self.sheet else { return };
        let (pages, mut o) = (job.pages, job.options);
        match p {
            Press::Row(_) | Press::Step(..) => return,
            Press::Turn(on) => *page = if on { (*page + 1).min(pages - 1) } else { page.saturating_sub(1) },
            Press::Pdf => {
                self.close_sheet();
                self.pick(PickMode::Pdf);
            }
            Press::Print => {
                let title = job.title.clone();
                let pdf = self.make_pdf();
                tools::print(pdf, title, self.post.clone());
                self.close_sheet();
            }
            Press::Numbers | Press::Colors | Press::Paper => {
                match p {
                    Press::Numbers => o.numbers ^= true,
                    Press::Colors => o.colors ^= true,
                    _ => o.paper = if o.paper == Paper::A4 { Paper::Letter } else { Paper::A4 },
                }
                (self.view.print_numbers, self.view.print_colors) = (o.numbers, o.colors);
                self.config.print.paper = o.paper;
                self.view.save();
                self.show_print();
            }
        }
        self.dirty = true;
    }

    pub fn make_pdf(&mut self) -> Vec<u8> {
        let Some(Sheet::Print(mut job, page)) = self.sheet.take() else { return Vec::new() };
        let colors: Vec<_> = syntax::Kind::ALL.iter().map(|k| (*k, self.ink(*k))).collect();
        let pdf = job.pdf(&mut self.fonts, |k| colors.iter().find(|c| c.0 == k).map_or([0; 3], |c| c.1));
        self.sheet = Some(Sheet::Print(job, page));
        pdf
    }

    // ── The user's tools ──

    pub fn run_tool(&mut self, i: usize) {
        let Some(tool) = self.config.tools.get(i).cloned() else { return };
        if self.running.is_some() {
            return self.say("A tool is still running");
        }
        if tool.save {
            self.save();
            if self.doc().dirty() || self.doc().path.is_none() {
                return; // the user is being asked something
            }
        }
        let (tab, d) = (self.tabs[self.cur].id, &mut self.tabs[self.cur].doc);
        let (sel, all) = (d.selection(), 0..d.text.len_chars());
        let range = match tool.input {
            Input::Selection if sel.is_empty() => all,
            Input::File => all,
            _ => sel,
        };
        let input = (tool.input != Input::None).then(|| d.text.slice(range.clone()).to_string());
        let at = d.caret;
        let mut word = d.selected();
        if word.is_empty() {
            word = d.trigger().unwrap_or_default();
        }
        let vars = [("QUILL_LINE", (d.line() + 1).to_string()), ("QUILL_WORD", word)];
        let range = if tool.output == Output::Insert { at..at } else { range };
        let place = tools::Place { tab, version: d.version, range, output: tool.output };
        let path = d.path.clone();
        match tools::run(&tool, path.as_deref(), &vars, input, place, self.post.clone()) {
            Ok(id) => {
                self.running = Some(id);
                if tool.output == Output::Panel {
                    self.show_panel(tool.name, String::new());
                }
            }
            Err(e) => self.say_with("{} can't run: {}", &[&tool.name, &e.to_string()]),
        }
    }

    pub fn tool_done(&mut self, done: tools::Done) {
        self.running = None;
        self.dirty = true;
        let both = [done.out.trim_end(), done.err.trim_end()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
        let place = done.place;
        if !done.ok {
            self.show_panel(done.name.clone(), both);
            return self.say_with(if done.stopped { "{} was stopped" } else { "{} failed" }, &[&done.name]);
        }
        match place.output {
            Output::None => self.say_with("{} is done", &[&done.name]),
            Output::Panel => self.show_panel(done.name, if both.is_empty() { "Done, without any output.".into() } else { both }),
            Output::Tab => {
                self.new_tab();
                self.doc().insert(&done.out);
                self.doc().go(0, false);
                self.moved();
            }
            Output::Replace | Output::Insert => {
                let Some(i) = self.tabs.iter().position(|t| t.id == place.tab && t.doc.version == place.version) else {
                    self.show_panel(done.name, both);
                    return self.say("The text changed meanwhile, so it was left alone");
                };
                let d = &mut self.tabs[i].doc;
                let whole = place.range == (0..d.text.len_chars());
                let (line, col) = (d.line(), d.caret - d.text.line_to_char(d.line()));
                d.replace(place.range, &done.out);
                if whole {
                    // a formatter, most likely: stay on the same line
                    let line = line.min(d.text.len_lines() - 1);
                    d.go((d.text.line_to_char(line) + col).min(d.line_end(line)), false);
                }
                self.moved();
            }
        }
    }

    pub fn show_panel(&mut self, title: String, text: String) {
        self.panel.title = title;
        self.panel.lines = text.lines().map(|l| l.replace('\t', "    ")).collect();
        self.panel.scroll.jump(0.0);
        self.panel_card.to(1.0, Instant::now(), self.theme.motion.enter);
        self.dirty = true;
    }

    // ── Windows ──

    /// Hand a tab over to a window of its own.
    pub fn detach(&mut self, id: u64) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id).filter(|_| self.tabs.len() > 1) else { return };
        let page = Page::new(&self.tabs[i].doc, self.top_line(i));
        let parcel = self.keeper.parcel();
        let root = self.root.clone();
        let sent = Session::new(vec![page], 0, &root).write(&parcel).and_then(|()| {
            let own = std::env::current_exe()?;
            let mut child = std::process::Command::new(own).args(["-n", "--adopt"]).arg(&parcel).env_remove("FLAMENCO_EDIT_SCRIPT").spawn()?;
            std::thread::spawn(move || child.wait());
            Ok(())
        });
        match sent {
            Ok(()) => self.remove(i),
            Err(e) => self.say_with("Can't open a new window: {}", &[&e.to_string()]),
        }
    }

    /// New file, new folder and rename, once there's a name.
    pub fn name(&mut self) {
        let (mode, target) = (self.picker.mode, self.picker.target.clone());
        let name = self.picker.field.text.trim().to_owned();
        if name.is_empty() || name.contains('/') || name == "." || name == ".." {
            return self.say("Type a name, without a slash");
        }
        let path = if mode == PickMode::Rename { target.with_file_name(&name) } else { target.join(&name) };
        if path.symlink_metadata().is_ok() {
            return if path == target { self.close_picker() } else { self.say_with("{} is already there", &[&name]) };
        }
        let done = match mode {
            PickMode::NewFile => std::fs::File::create_new(&path).map(|_| ()),
            PickMode::NewFolder => std::fs::create_dir(&path),
            _ => std::fs::rename(&target, &path),
        };
        if let Err(e) = done {
            return self.say_with("That didn't work: {}", &[&e.to_string()]);
        }
        self.close_picker();
        self.tree.refresh();
        if mode != PickMode::Rename && target != self.root {
            let m = self.theme.motion.shift;
            self.open_dirs.entry(target).or_insert(Anim::new(0.0)).to(1.0, Instant::now(), m);
        } else if mode == PickMode::Rename {
            // open files go along, also when a folder above them was renamed
            for t in &mut self.tabs {
                let Some(rest) = t.doc.path.as_ref().and_then(|p| p.strip_prefix(&target).ok()) else { continue };
                let new = if rest.as_os_str().is_empty() { path.clone() } else { path.join(rest) };
                t.doc.path = Some(new);
                t.doc.relang();
            }
        }
        if mode == PickMode::NewFile {
            self.open(&path);
        }
    }

    pub fn save_pdf(&mut self, path: &Path) {
        if path.exists() {
            return self.say_with("{} is already there", &[&name_of(path)]);
        }
        let pdf = self.make_pdf();
        match std::fs::write(path, pdf) {
            Ok(()) => {
                self.close_picker();
                self.tree.refresh();
                self.say_with("Saved {}", &[&files::short(path)]);
            }
            Err(e) => self.say_with("Not saved: {}", &[&e.to_string()]),
        }
    }
}

pub fn name_of(p: &Path) -> String {
    p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned()
}
