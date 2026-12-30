//! The settings card: every key of `config.toml`, changed one at a time, so comments and
//! everything else in the file stay as they are.

use flamenco_ui::anim::Anim;
use crate::config::{self, Config};
use crate::document::write_file;
use crate::field::Field;
use crate::menu::Sheet;
use crate::ui::Ui;
use smithay_client_toolkit::seat::keyboard::Keysym;
use std::time::Instant;
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, TableLike, Value};

pub const EXAMPLE: &str = include_str!("../data/config.example.toml");

/// Where a setting is in the file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    In(&'static str),
    Tool(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Switch,
    /// the least, the most, and one step
    Number(f64, f64, f64),
    Choice(Vec<String>),
    Text,
    /// several texts, with | between them
    List,
    AddTool,
    RemoveTool,
    OpenFile,
}

pub struct Row {
    /// starts a group
    pub head: Option<String>,
    pub place: Place,
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// how far a switch is on
    pub knob: Anim,
}

pub struct Card {
    doc: DocumentMut,
    palettes: Vec<String>,
    pub rows: Vec<Row>,
    pub index: usize,
    pub scroll: Anim,
    /// scroll to the chosen row on the next frame
    pub follow: bool,
    pub edit: Option<Field>,
    pub error: String,
}

fn defaults() -> DocumentMut {
    EXAMPLE.parse().expect("the example is checked by a test")
}

fn choice(of: &[&str]) -> Kind {
    Kind::Choice(of.iter().map(|s| s.to_string()).collect())
}

/// Every key but the tools', in the order of the card.
fn fixed(palettes: &[String]) -> Vec<(&'static str, &'static str, &'static str, Kind)> {
    vec![
        ("font", "family", "Font", Kind::Text),
        ("font", "size", "Font size", Kind::Number(5.0, 72.0, 0.5)),
        ("editor", "tab_width", "Tab width", Kind::Number(1.0, 16.0, 1.0)),
        ("editor", "spaces", "Indent with spaces", Kind::Switch),
        ("editor", "margin", "Right margin at column", Kind::Number(1.0, 1000.0, 1.0)),
        ("editor", "autosave_minutes", "Minutes between saves by itself", Kind::Number(1.0, 1440.0, 1.0)),
        ("editor", "restore_session", "Reopen the last files", Kind::Switch),
        ("editor", "date_formats", "Date formats", Kind::List),
        ("theme", "follow_shell", "Follow the shell's look", Kind::Switch),
        ("theme", "palette", "Palette without the shell", Kind::Choice(palettes.to_vec())),
        ("theme", "mode", "Mode without the shell", choice(&["dark", "light"])),
        ("window", "width", "Width at the start", Kind::Number(480.0, 10_000.0, 20.0)),
        ("window", "height", "Height at the start", Kind::Number(320.0, 10_000.0, 20.0)),
        ("window", "fade", "Fade the window (next start)", choice(&["auto", "always", "never"])),
        ("spelling", "language", "Dictionary", Kind::Text),
        ("print", "paper", "Paper", choice(&["a4", "letter"])),
        ("print", "size", "Text size on paper", Kind::Number(4.0, 36.0, 0.5)),
    ]
}

/// The names of the settings, for the command palette.
pub fn labels() -> impl Iterator<Item = (usize, &'static str)> {
    fixed(&[]).into_iter().map(|f| f.2).enumerate()
}

/// Everything else on the card, for the translations' test.
#[cfg(test)]
pub fn texts() -> Vec<String> {
    let mut card = Card::new("", vec!["noir".into()]).unwrap();
    card.add_tool();
    let mut out = Vec::new();
    for r in &card.rows {
        out.push(r.label.to_owned());
        out.extend(r.head.clone().filter(|h| !h.starts_with("Ctrl")));
        if let (Kind::Choice(of), true) = (&r.kind, r.key != "palette") {
            out.extend(of.clone());
        }
    }
    out
}

fn heading(section: &str) -> &'static str {
    match section {
        "font" => "Text",
        "editor" => "Editing",
        "theme" => "Look",
        "window" => "Window",
        "spelling" => "Spelling",
        _ => "Printing",
    }
}

impl Card {
    pub fn new(text: &str, palettes: Vec<String>) -> Result<Self, String> {
        Config::parse(text).map_err(|e| e.message().to_owned())?;
        let doc = text.parse().map_err(|e: toml_edit::TomlError| e.message().to_owned())?;
        let mut card = Self { doc, palettes, rows: Vec::new(), index: 0, scroll: Anim::new(0.0), follow: false, edit: None, error: String::new() };
        card.list();
        Ok(card)
    }

    fn list(&mut self) {
        self.rows.clear();
        let mut last = "";
        for (section, key, label, kind) in fixed(&self.palettes) {
            let head = (section != last).then(|| heading(section).to_owned());
            last = section;
            self.rows.push(Row { head, place: Place::In(section), key, label, kind, knob: Anim::new(0.0) });
        }
        for i in 0..self.tools() {
            for (n, (key, label, kind)) in [
                ("name", "Name", Kind::Text),
                ("command", "Command", Kind::Text),
                ("input", "Give it", choice(&["selection", "file", "none"])),
                ("output", "Put what it says in", choice(&["panel", "replace", "insert", "tab", "none"])),
                ("save", "Save the file first", Kind::Switch),
                ("", "Remove this tool", Kind::RemoveTool),
            ].into_iter().enumerate() {
                let head = (n == 0).then(|| format!("Ctrl Alt {}", i + 1)).filter(|_| i < 9).or((n == 0).then(String::new));
                self.rows.push(Row { head, place: Place::Tool(i), key, label, kind, knob: Anim::new(0.0) });
            }
        }
        for (key, label, kind) in [("", "Add a tool", Kind::AddTool), ("", "Open config.toml", Kind::OpenFile)] {
            let head = (kind == Kind::AddTool).then(|| "More".to_owned());
            self.rows.push(Row { head, place: Place::In(""), key, label, kind, knob: Anim::new(0.0) });
        }
        for i in 0..self.rows.len() {
            let on = self.on(i);
            self.rows[i].knob.jump(on as u8 as f32);
        }
        self.index = self.index.min(self.rows.len() - 1);
    }

    pub fn text(&self) -> String {
        self.doc.to_string()
    }

    fn tools(&self) -> usize {
        match self.doc.get("tools") {
            Some(Item::ArrayOfTables(a)) => a.len(),
            Some(Item::Value(Value::Array(a))) => a.len(),
            _ => 0,
        }
    }

    fn table(&self, place: Place) -> Option<&dyn TableLike> {
        match place {
            Place::In(section) => self.doc.get(section)?.as_table_like(),
            Place::Tool(i) => match self.doc.get("tools")? {
                Item::ArrayOfTables(a) => a.get(i).map(|t| t as &dyn TableLike),
                Item::Value(Value::Array(a)) => a.get(i)?.as_inline_table().map(|t| t as &dyn TableLike),
                _ => None,
            },
        }
    }

    fn table_mut(&mut self, place: Place) -> Option<&mut dyn TableLike> {
        match place {
            Place::In(section) => self.doc.entry(section).or_insert(Item::Table(Table::new())).as_table_like_mut(),
            Place::Tool(i) => match self.doc.get_mut("tools")? {
                Item::ArrayOfTables(a) => a.get_mut(i).map(|t| t as &mut dyn TableLike),
                Item::Value(Value::Array(a)) => a.get_mut(i)?.as_inline_table_mut().map(|t| t as &mut dyn TableLike),
                _ => None,
            },
        }
    }

    fn default(&self, i: usize) -> Value {
        let r = &self.rows[i];
        match r.place {
            Place::In(section) => defaults()[section][r.key].as_value().cloned().unwrap_or_else(|| "".into()),
            Place::Tool(_) => match r.key {
                "input" => "selection".into(),
                "output" => "panel".into(),
                "save" => false.into(),
                _ => "".into(),
            },
        }
    }

    fn value(&self, i: usize) -> Value {
        let r = &self.rows[i];
        let own = self.table(r.place).and_then(|t| t.get(r.key)).and_then(Item::as_value);
        own.cloned().unwrap_or_else(|| self.default(i))
    }

    pub fn on(&self, i: usize) -> bool {
        self.rows[i].kind == Kind::Switch && self.value(i).as_bool() == Some(true)
    }

    /// A setting as people read it.
    pub fn shown(&self, i: usize) -> String {
        if matches!(self.rows[i].kind, Kind::AddTool | Kind::RemoveTool | Kind::OpenFile) {
            return String::new();
        }
        match self.value(i) {
            Value::String(s) => s.into_value(),
            Value::Integer(n) => n.into_value().to_string(),
            Value::Float(n) => n.into_value().to_string(),
            Value::Boolean(b) => if b.into_value() { "On" } else { "Off" }.into(),
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" | "),
            other => other.to_string(),
        }
    }

    /// Change a setting, unless the result wouldn't be a valid file.
    fn put(&mut self, i: usize, mut value: Value) -> Result<(), String> {
        let (place, key) = (self.rows[i].place, self.rows[i].key);
        let before = self.doc.clone();
        let table = self.table_mut(place).ok_or("config.toml has something else in that place")?;
        match table.get_mut(key).and_then(Item::as_value_mut) {
            Some(old) => {
                // the comment after it stays
                *value.decor_mut() = old.decor().clone();
                *old = value;
            }
            None => {
                table.insert(key, Item::Value(value));
            }
        }
        if let Err(e) = Config::parse(&self.text()) {
            self.doc = before;
            return Err(e.message().to_owned());
        }
        Ok(())
    }

    /// Take what was typed for a setting.
    pub fn set(&mut self, i: usize, text: &str) -> Result<(), String> {
        let text = text.trim();
        let value = match &self.rows[i].kind {
            Kind::Number(least, most, _) => {
                let n: f64 = text.replace(',', ".").parse().ok().filter(|n: &f64| n.is_finite()).ok_or("Type a number")?;
                self.number(i, n.clamp(*least, *most))
            }
            Kind::List => {
                let parts: Array = text.split('|').map(str::trim).filter(|s| !s.is_empty()).collect();
                if parts.is_empty() {
                    return Err("Type at least one, with | between them".into());
                }
                parts.into()
            }
            _ => text.into(),
        };
        self.put(i, value)
    }

    fn number(&self, i: usize, n: f64) -> Value {
        if self.default(i).is_integer() { (n.round() as i64).into() } else { n.into() }
    }

    /// The next or the previous value. False if there's no such thing here.
    pub fn step(&mut self, i: usize, forward: bool) -> Result<bool, String> {
        let value = match &self.rows[i].kind {
            Kind::Switch => Value::from(!self.on(i)),
            Kind::Number(least, most, step) => {
                let v = self.value(i);
                let now = v.as_float().or(v.as_integer().map(|n| n as f64)).unwrap_or(*least);
                self.number(i, (now + if forward { *step } else { -step }).clamp(*least, *most))
            }
            Kind::Choice(of) if !of.is_empty() => {
                let (now, n) = (self.shown(i), of.len());
                let at = of.iter().position(|c| *c == now);
                let to = if forward { at.map_or(0, |a| (a + 1) % n) } else { at.map_or(n - 1, |a| (a + n - 1) % n) };
                of[to].as_str().into()
            }
            _ => return Ok(false),
        };
        self.put(i, value).map(|()| true)
    }

    /// Back to the default.
    pub fn reset(&mut self, i: usize) -> Result<bool, String> {
        let (place, key) = (self.rows[i].place, self.rows[i].key);
        if key.is_empty() || self.table(place).is_none_or(|t| !t.contains_key(key)) {
            return Ok(false);
        }
        let before = self.doc.clone();
        if let Some(t) = self.table_mut(place) {
            t.remove(key);
        }
        if let Err(e) = Config::parse(&self.text()) {
            self.doc = before;
            return Err(e.message().to_owned());
        }
        Ok(true)
    }

    pub fn add_tool(&mut self) {
        match self.doc.entry("tools").or_insert(Item::ArrayOfTables(ArrayOfTables::new())) {
            Item::ArrayOfTables(a) => {
                let mut t = Table::new();
                t.insert("name", toml_edit::value("New tool"));
                t.insert("command", toml_edit::value(""));
                a.push(t);
            }
            Item::Value(Value::Array(a)) => {
                a.push(InlineTable::from_iter([("name", "New tool"), ("command", "")]));
            }
            _ => return,
        }
        self.list();
        let last = Place::Tool(self.tools() - 1);
        self.index = self.rows.iter().position(|r| r.place == last).unwrap_or(0);
        self.follow = true;
    }

    pub fn remove_tool(&mut self, n: usize) {
        match self.doc.get_mut("tools") {
            Some(Item::ArrayOfTables(a)) if n < a.len() => drop(a.remove(n)),
            Some(Item::Value(Value::Array(a))) if n < a.len() => drop(a.remove(n)),
            _ => return,
        }
        self.list();
        self.follow = true;
    }
}

/// What the card does.
impl Ui {
    /// Open the card, at a setting.
    pub fn show_settings(&mut self, at: Option<usize>) {
        let text = match std::fs::read_to_string(config::file()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return self.say(e.to_string()),
            text => text.unwrap_or_default(),
        };
        match Card::new(&text, self.source.palettes()) {
            Ok(mut card) => {
                card.index = at.unwrap_or(0).min(card.rows.len() - 1);
                card.follow = true;
                self.show_sheet(Sheet::Settings(Box::new(card)));
            }
            Err(e) => {
                self.open(&config::file());
                self.say_with("config.toml has a mistake: {}", &[&e]);
            }
        }
    }

    /// Write the file, and use it right away.
    fn keep_settings(&mut self) {
        let Some(Sheet::Settings(card)) = &self.sheet else { return };
        let (text, path) = (card.text(), config::file());
        let open = self.tabs.iter().position(|t| t.doc.path.as_deref() == Some(&path));
        let written = if open.is_some_and(|i| self.tabs[i].doc.dirty()) {
            Err(self.source.tr("config.toml is open with unsaved changes. Save it first.").to_owned())
        } else {
            let dir = path.parent().map_or(Ok(()), std::fs::create_dir_all);
            dir.and_then(|()| write_file(&path, text.as_bytes())).map_err(|e| e.to_string())
        };
        let Some(Sheet::Settings(card)) = &mut self.sheet else { return };
        match written {
            Ok(()) => {
                card.error.clear();
                if let Some(i) = open {
                    let _ = self.tabs[i].doc.reload(None);
                }
                self.reload_config();
            }
            Err(e) => card.error = e,
        }
    }

    fn change(&mut self, f: impl FnOnce(&mut Card) -> Result<bool, String>) {
        let Some(Sheet::Settings(card)) = &mut self.sheet else { return };
        let i = card.index;
        match f(card) {
            Ok(true) => {
                let on = card.on(card.index) as u8 as f32;
                if card.index == i {
                    card.rows[i].knob.to(on, Instant::now(), self.theme.motion.shift);
                }
                self.keep_settings();
            }
            Ok(false) => {}
            Err(e) => card.error = e,
        }
        self.dirty = true;
    }

    /// Enter or a click on a row.
    pub fn setting_press(&mut self, i: usize) {
        self.finish_edit();
        let Some(Sheet::Settings(card)) = &mut self.sheet else { return };
        if i >= card.rows.len() || card.edit.is_some() {
            return;
        }
        card.index = i;
        match card.rows[i].kind.clone() {
            Kind::Switch | Kind::Choice(_) => self.change(|c| c.step(i, true)),
            Kind::Number(..) | Kind::Text | Kind::List => {
                let mut f = Field::default();
                f.set(card.shown(i), true);
                card.edit = Some(f);
            }
            Kind::AddTool => {
                card.add_tool();
                self.keep_settings();
            }
            Kind::RemoveTool => {
                if let Place::Tool(n) = card.rows[i].place {
                    card.remove_tool(n);
                    self.keep_settings();
                }
            }
            Kind::OpenFile => {
                self.close_sheet();
                self.open_own(&config::file(), EXAMPLE);
            }
        }
        self.wake();
    }

    pub fn setting_step(&mut self, i: usize, forward: bool) {
        self.finish_edit();
        if let Some(Sheet::Settings(card)) = &mut self.sheet {
            card.index = i.min(card.rows.len() - 1);
        }
        self.change(|c| c.step(i, forward));
    }

    /// Use what was typed. If it can't be used, the field stays, with the reason below.
    fn finish_edit(&mut self) {
        let Some(Sheet::Settings(card)) = &mut self.sheet else { return };
        let Some(f) = card.edit.take() else { return };
        let i = card.index;
        if f.text == card.shown(i) {
            return card.error.clear();
        }
        match card.set(i, &f.text) {
            Ok(()) => self.keep_settings(),
            Err(e) => (card.error, card.edit) = (e, Some(f)),
        }
    }

    pub fn settings_key(&mut self, key: Keysym, typed: Option<&str>, ctrl: bool) {
        self.dirty = true;
        let Some(Sheet::Settings(card)) = &mut self.sheet else { return };
        let (i, last) = (card.index, card.rows.len() - 1);
        let enter = matches!(key, Keysym::Return | Keysym::KP_Enter);
        if let Some(f) = &mut card.edit {
            match key {
                Keysym::Escape => {
                    card.edit = None;
                    card.error.clear();
                }
                _ if enter => self.finish_edit(),
                Keysym::Up | Keysym::Down | Keysym::Tab | Keysym::ISO_Left_Tab => {
                    self.finish_edit();
                    if matches!(&self.sheet, Some(Sheet::Settings(c)) if c.edit.is_none()) {
                        self.settings_key(key, None, false);
                    }
                }
                _ => if !f.key(key, ctrl) {
                    f.insert(typed.unwrap_or_default());
                }
            }
            return;
        }
        let to = match key {
            Keysym::Escape => return self.close_sheet(),
            Keysym::comma if ctrl => return self.close_sheet(),
            Keysym::Left => return self.setting_step(i, false),
            Keysym::Right => return self.setting_step(i, true),
            Keysym::Delete | Keysym::BackSpace => return self.change(|c| c.reset(i)),
            _ if enter || key == Keysym::space => return self.setting_press(i),
            Keysym::Up | Keysym::ISO_Left_Tab => i.checked_sub(1).unwrap_or(last),
            Keysym::Down | Keysym::Tab => if i == last { 0 } else { i + 1 },
            Keysym::Page_Up => i.saturating_sub(8),
            Keysym::Page_Down => (i + 8).min(last),
            Keysym::Home => 0,
            Keysym::End => last,
            _ => {
                // typing starts a new value
                if let Some(t) = typed.filter(|_| matches!(card.rows[i].kind, Kind::Number(..) | Kind::Text | Kind::List)) {
                    self.setting_press(i);
                    self.settings_input(t);
                }
                return;
            }
        };
        (card.index, card.follow) = (to, true);
        card.error.clear();
    }

    pub fn settings_input(&mut self, text: &str) {
        if let Some(Sheet::Settings(card)) = &mut self.sheet {
            if let Some(f) = &mut card.edit {
                f.insert(text);
                self.dirty = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(text: &str) -> Card {
        Card::new(text, vec!["noir".into(), "rose".into()]).unwrap()
    }

    fn row(c: &Card, key: &str) -> usize {
        c.rows.iter().position(|r| r.key == key).unwrap()
    }

    #[test]
    fn every_key_has_a_row() {
        let c = card("");
        for (section, table) in defaults().iter() {
            for (key, _) in table.as_table().unwrap().iter() {
                assert!(c.rows.iter().any(|r| r.key == key && matches!(r.place, Place::In(s) if s == section)), "{section}.{key}");
            }
        }
    }

    #[test]
    fn changes_keep_the_rest_of_the_file() {
        let text = "# mine\n[editor]\nspaces = true # no tabs\n\n[print]\nsize = 9.0\n";
        let mut c = card(text);
        let i = row(&c, "spaces");
        assert!(c.on(i) && c.step(i, true).unwrap());
        assert_eq!(c.text(), text.replace("true", "false"));
        let i = row(&c, "tab_width");
        c.set(i, "99").unwrap();
        assert_eq!(c.shown(i), "16");
        assert!(c.set(i, "wide").is_err());
        assert!(c.reset(i).unwrap() && !c.reset(i).unwrap());
        assert_eq!(c.text(), text.replace("true", "false"));
        let i = row(&c, "palette");
        c.step(i, true).unwrap();
        assert_eq!(c.shown(i), "rose");
        let i = row(&c, "date_formats");
        c.set(i, "%x | %A, %e").unwrap();
        assert_eq!(Config::parse(&c.text()).unwrap().editor.date_formats, ["%x", "%A, %e"]);
        assert!(Card::new("[editor]\nspaces = 3", Vec::new()).is_err());
    }

    #[test]
    fn tools_come_and_go() {
        for start in ["", "tools = []", "[[tools]]\nname = 'Sort'\ncommand = 'sort' # quick\n"] {
            let mut c = card(start);
            let had = c.tools();
            c.add_tool();
            let i = c.index;
            c.set(i, "Build").unwrap();
            c.set(i + 1, "make -k").unwrap();
            c.step(i + 3, true).unwrap();
            c.step(i + 4, true).unwrap();
            let config = Config::parse(&c.text()).unwrap();
            let t = &config.tools[had];
            assert_eq!((t.name.as_str(), t.command.as_str(), t.output, t.save), ("Build", "make -k", crate::config::Output::Replace, true));
            c.remove_tool(had);
            assert_eq!(Config::parse(&c.text()).unwrap().tools.len(), had);
        }
    }
}
