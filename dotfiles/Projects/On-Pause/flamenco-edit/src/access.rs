//! For people who don't use a pointer or can't see the window: everything that can be clicked
//! can be reached with the keyboard, and is described to screen readers through AT-SPI.
//! Nothing is described until a screen reader asks.

use crate::menu::{self, Press, Sheet, Which};
use crate::settings::Kind;
use crate::ui::{Action, Event, Focus, Post, Ui, Zone};
use accesskit::{ActionRequest, Live, Node, NodeId, Role, Toggled, TreeId, TreeInfo, TreeUpdate};
use accesskit_unix::Adapter;
use smithay_client_toolkit::seat::keyboard::Keysym;
use std::ops::Range;

struct Handler(Post);

impl accesskit::ActivationHandler for Handler {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        let _ = self.0.send(Event::Access(None));
        None
    }
}

impl accesskit::ActionHandler for Handler {
    fn do_action(&mut self, request: ActionRequest) {
        let _ = self.0.send(Event::Access(Some(request)));
    }
}

impl accesskit::DeactivationHandler for Handler {
    fn deactivate_accessibility(&mut self) {}
}

pub fn adapter(post: Post) -> Adapter {
    Adapter::new(Handler(post.clone()), Handler(post.clone()), Handler(post))
}

const ROOT: NodeId = NodeId(1);
/// the text, or the card or field that's in use
const MAIN: NodeId = NodeId(2);
const SAID: NodeId = NodeId(3);
/// lines of text are numbered from here, and controls from the other half on
const LINES: u64 = 1 << 32;
/// more lines than this are described in part, around the caret
const PART: usize = 1000;

fn id(action: &Action) -> NodeId {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    action.hash(&mut hash);
    NodeId(hash.finish() | (1 << 63))
}

fn line_id(line: usize) -> NodeId {
    NodeId(LINES + line as u64)
}

fn bounds(r: flamenco_ui::render::Rect) -> accesskit::Rect {
    accesskit::Rect { x0: r.x as f64, y0: r.y as f64, x1: (r.x + r.w) as f64, y1: (r.y + r.h) as f64 }
}

/// One line of the text, with its line break.
fn line_node(text: &str) -> Node {
    let mut n = Node::new(Role::TextRun);
    n.set_character_lengths(text.chars().map(|c| c.len_utf8() as u8).collect::<Vec<_>>());
    let mut words = Vec::new();
    let mut before = ' ';
    for (i, c) in text.chars().enumerate().take(256) {
        if !c.is_whitespace() && (before.is_whitespace() || crate::document::is_word(c) != crate::document::is_word(before)) {
            words.push(i as u8);
        }
        before = c;
    }
    n.set_word_starts(words);
    n.set_value(text);
    n
}

impl Ui {
    /// What can be used now, in the order it's drawn.
    fn controls(&self) -> impl Iterator<Item = &Zone> {
        use Action::*;
        let mut seen = std::collections::HashSet::new();
        self.zones.iter().filter(move |z| {
            let fits = if self.asking() {
                matches!(z.action, Answer(_))
            } else if self.sheet_open() {
                matches!(z.action, Sheet(_))
            } else if self.menu_open() {
                matches!(z.action, Item(_))
            } else if self.focus == crate::ui::Focus::Picker {
                matches!(z.action, Pick(_) | Recent)
            } else {
                !matches!(z.action, Block | Title | Editor | ScrollBar | Sidebar | Away | Map | SideEdge | Panel | Preview | Item(_) | Sheet(_) | Answer(_) | Pick(_))
            };
            fits && seen.insert(z.action.clone())
        })
    }

    /// Move the keyboard's frame to the next control, or the one before.
    pub fn traverse(&mut self, back: bool) {
        let all: Vec<_> = self.controls().map(|z| (z.action.clone(), z.rect)).collect();
        if all.is_empty() {
            return;
        }
        let n = all.len();
        let at = self.keyboard.as_ref().and_then(|a| all.iter().position(|b| b.0 == *a));
        let i = match (at, back) {
            (Some(i), true) => (i + n - 1) % n,
            (Some(i), false) => (i + 1) % n,
            (None, true) => n - 1,
            (None, false) => 0,
        };
        // the list of files goes on past its edge
        if let Action::Path(..) = all[i].0 {
            let (r, view) = (all[i].1, self.text_area);
            let by = if r.y + r.h * 2.0 > view.y + view.h { r.h * 3.0 } else if r.y < view.y + r.h { -r.h * 3.0 } else { 0.0 };
            let to = (self.side_scroll.target() + by).clamp(0.0, self.side_height);
            self.side_scroll.to(to, std::time::Instant::now(), self.theme.motion.shift);
        }
        self.keyboard = Some(all[i].0.clone());
        self.dirty = true;
    }

    /// Keys for the keyboard's frame. True if the key was one.
    pub fn frame_key(&mut self, key: Keysym, shift: bool) -> bool {
        let cards = self.asking() || self.sheet_open() && !matches!(self.sheet, Some(Sheet::Settings(_)));
        let on = self.keyboard.is_some();
        match key {
            Keysym::F8 => self.traverse(shift),
            Keysym::Tab | Keysym::ISO_Left_Tab if on || cards => self.traverse(shift || key == Keysym::ISO_Left_Tab),
            Keysym::Down | Keysym::Right if on => self.traverse(false),
            Keysym::Up | Keysym::Left if on => self.traverse(true),
            Keysym::Escape if on && !cards => self.keyboard = None,
            Keysym::Return | Keysym::KP_Enter | Keysym::space if on => {
                if let Some(a) = self.keyboard.clone() {
                    self.activate_control(a);
                }
            }
            Keysym::Menu | Keysym::F10 if on && (shift || key == Keysym::Menu) => {
                let Some(a) = self.keyboard.clone() else { return true };
                let which = match &a {
                    Action::Tab(id) | Action::CloseTab(id) => Which::Tab(*id),
                    Action::Path(p, dir) => Which::Path(p.clone(), *dir),
                    _ => return true,
                };
                let r = self.zones.iter().find(|z| z.action == a).map(|z| z.rect).unwrap_or_default();
                // the menu takes the keys from here, so that Esc closes it
                self.keyboard = None;
                self.open_menu(which, (r.x + r.h, r.y + r.h), false);
            }
            _ => {
                self.keyboard = None;
                return false;
            }
        }
        self.dirty = true;
        true
    }

    fn activate_control(&mut self, action: Action) {
        if !self.controls().any(|z| z.action == action) {
            return;
        }
        // the frame stays on things that stay
        let stays = matches!(action, Action::Toggle(_) | Action::Path(_, true) | Action::Step(_) | Action::Case | Action::Word | Action::Regex | Action::Scope | Action::Fold(_) | Action::Side | Action::Sheet(_) | Action::Options);
        if !stays {
            self.keyboard = None;
        }
        match action {
            Action::Tab(id) => {
                if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                    self.show(i);
                }
            }
            Action::Pane => self.flip(),
            Action::Focus(f) => self.focus = f,
            _ => self.act(action),
        }
        self.wake();
    }

    /// Something a screen reader asks for.
    pub fn access_action(&mut self, request: ActionRequest) {
        match request.action {
            accesskit::Action::Click => {
                let action = self.controls().find(|z| id(&z.action) == request.target_node).map(|z| z.action.clone());
                if let Some(a) = action {
                    self.activate_control(a);
                }
            }
            accesskit::Action::Focus => {
                let action = self.controls().find(|z| id(&z.action) == request.target_node).map(|z| z.action.clone());
                self.keyboard = action;
            }
            accesskit::Action::SetTextSelection if request.target_node == MAIN && self.reading() => {
                let Some(accesskit::ActionData::SetTextSelection(sel)) = request.data else { return };
                let d = self.doc();
                let place = |p: accesskit::TextPosition| {
                    let line = p.node.0.checked_sub(LINES).filter(|l| *l < d.text.len_lines() as u64)? as usize;
                    Some((d.text.line_to_char(line) + p.character_index).min(d.line_end(line)))
                };
                if let (Some(a), Some(b)) = (place(sel.anchor), place(sel.focus)) {
                    d.go(a, false);
                    d.go(b, true);
                    self.moved();
                }
            }
            _ => {}
        }
    }

    /// The text itself is in use, with nothing over it.
    fn reading(&self) -> bool {
        self.focus == Focus::Editor && !self.sheet_open() && !self.menu_open() && !self.asking()
    }

    /// What a control is: its role, its name and its state.
    fn control(&self, action: &Action) -> Node {
        use Action::*;
        let tr = |s: &str| self.source.tr(s).to_owned();
        let switch = |role: Role, name: String, on: bool| {
            let mut n = Node::new(role);
            n.set_label(name);
            n.set_toggled(if on { Toggled::True } else { Toggled::False });
            n
        };
        let plain = |role: Role, name: String| {
            let mut n = Node::new(role);
            n.set_label(name);
            n
        };
        let button = |name: &str| plain(Role::Button, tr(name));
        match action {
            Tab(id) | CloseTab(id) => {
                let i = self.tabs.iter().position(|t| t.id == *id).unwrap_or(self.cur);
                let name = self.name_of(i);
                if matches!(action, CloseTab(_)) {
                    return plain(Role::Button, self.source.fill("Close {}", &[&name]));
                }
                let mut n = plain(Role::Tab, name);
                n.set_selected(i == self.cur);
                if self.tabs[i].doc.dirty() {
                    n.set_description(tr("Not saved"));
                }
                n
            }
            Path(p, dir) => {
                let mut n = plain(Role::TreeItem, crate::menu::name_of(p));
                if *dir {
                    n.set_expanded(self.open_dirs.get(p).is_some_and(|a| a.target() == 1.0));
                }
                n
            }
            File(p) => plain(Role::Link, p.display().to_string()),
            Link(l) => plain(Role::Link, l.clone()),
            Item(i) => {
                let Some(item) = self.menu.items.get(*i) else { return Node::new(Role::MenuItem) };
                let mut n = match item.on {
                    Some(on) => switch(Role::MenuItemCheckBox, item.text.clone(), on),
                    None => plain(Role::MenuItem, item.text.clone()),
                };
                if !item.keys.is_empty() && item.keys != "›" {
                    n.set_keyboard_shortcut(item.keys);
                }
                n
            }
            Pick(i) => {
                let mut n = plain(Role::ListBoxOption, self.picker.entries.get(*i).map(|e| e.name.clone()).unwrap_or_default());
                n.set_selected(self.picker.index == *i);
                n
            }
            Toggle(i) => switch(Role::Switch, tr(self.views()[*i].0), self.views()[*i].1),
            Status(i) => {
                let d = &self.tabs[self.cur].doc;
                let indent = format!("{} {}", tr(if d.spaces { "Spaces" } else { "Tabs" }), d.tab);
                let (name, value) = [
                    ("Language", d.lang.name),
                    ("Encoding", d.encoding.name()),
                    ("Line endings", if d.crlf { "CRLF" } else { "LF" }),
                    ("Indentation", &indent),
                ][*i as usize];
                plain(Role::Button, format!("{}: {value}", tr(name)))
            }
            Fold(line) => {
                let mut n = plain(Role::Button, self.source.fill("Fold line {}", &[&(line + 1).to_string()]));
                n.set_expanded(!self.tabs[self.cur].doc.folded(*line));
                n
            }
            Case => switch(Role::Button, tr("Match case"), self.case),
            Word => switch(Role::Button, tr("Whole words"), self.word),
            Regex => switch(Role::Button, tr("Regular expression"), self.regex),
            Scope => switch(Role::Button, tr("Selection only"), self.tabs[self.cur].doc.scope.is_some()),
            Side => switch(Role::Button, tr("Sidebar"), self.view.sidebar),
            Step(true) => button("Next match"),
            Step(false) => button("Previous match"),
            Replace(true) => button("Replace all"),
            Replace(false) => button("Replace"),
            NewTab => button("New tab"),
            Find => button("Find"),
            Menu => button("Main menu"),
            Options => button("View"),
            Save => button("Save"),
            Recent => button("Recent files"),
            HideFind => button("Close find"),
            HidePanel => button("Close output"),
            StopTool => button("Stop tool"),
            Pane => button("Other side"),
            Minimize => button("Minimize"),
            Maximize => button("Maximize"),
            Close => button("Close the window"),
            Focus(f) => {
                let mut n = plain(Role::TextInput, self.field_name(*f));
                n.set_value(self.field_text(*f));
                n
            }
            Action::Answer(a) => {
                let (_, _, buttons) = self.dialog_texts();
                button(buttons.iter().find(|b| b.0 == *a).map_or("Cancel", |b| b.1))
            }
            Action::Sheet(p) => match (p, &self.sheet) {
                (Press::Row(i), Some(menu::Sheet::Settings(card))) => {
                    let name = tr(card.rows[*i].label);
                    match card.rows[*i].kind {
                        Kind::Switch => switch(Role::Switch, name, card.on(*i)),
                        Kind::AddTool | Kind::RemoveTool | Kind::OpenFile => plain(Role::Button, name),
                        _ => plain(Role::Button, format!("{name}: {}", tr(&card.shown(*i)))),
                    }
                }
                (Press::Step(i, on), Some(menu::Sheet::Settings(card))) => {
                    plain(Role::Button, self.source.fill(if *on { "More: {}" } else { "Less: {}" }, &[&tr(card.rows[*i].label)]))
                }
                (Press::Numbers, _) => switch(Role::Switch, tr("Line numbers"), self.view.print_numbers),
                (Press::Colors, _) => switch(Role::Switch, tr("Colors"), self.view.print_colors),
                (Press::Paper, _) => button("Paper"),
                (Press::Turn(true), _) => button("Next page"),
                (Press::Turn(false), _) => button("Previous page"),
                (Press::Pdf, _) => button("Save as PDF"),
                _ => button("Print"),
            },
            _ => Node::new(Role::GenericContainer),
        }
    }

    fn field_name(&self, f: Focus) -> String {
        match f {
            Focus::Find => self.source.tr("Find").to_owned(),
            Focus::Replace => self.source.tr("Replace with").to_owned(),
            Focus::Picker => self.source.tr(crate::view::picker_texts(self.picker.mode).0).to_owned(),
            Focus::Editor => self.name_of(self.cur),
        }
    }

    fn field_text(&self, f: Focus) -> String {
        match f {
            Focus::Find => &self.find.text,
            Focus::Replace => &self.replace.text,
            _ => &self.picker.field.text,
        }
        .clone()
    }

    /// The lines that are described: all of them, or those around the caret.
    fn described(&self) -> Range<usize> {
        let d = &self.tabs[self.cur].doc;
        let n = d.text.len_lines();
        if n <= PART * 3 {
            return 0..n;
        }
        // in steps, so it doesn't change with every line the caret moves
        let from = (d.line() / PART).saturating_sub(1) * PART;
        from..(from + PART * 3).min(n)
    }

    /// The text, or whatever has taken its place.
    fn main_node(&mut self, nodes: &mut Vec<(NodeId, Node)>) -> Node {
        let last = self.access_document.take();
        let name = |r: Role, name: String| {
            let mut n = Node::new(r);
            n.set_label(name);
            n
        };
        if self.asking() {
            let (title, text, _) = self.dialog_texts();
            return name(Role::AlertDialog, format!("{title} {text}"));
        }
        if self.sheet_open() {
            return match &self.sheet {
                Some(Sheet::Settings(card)) if card.edit.is_some() => {
                    let mut n = name(Role::TextInput, self.source.tr(card.rows[card.index].label).to_owned());
                    n.set_value(card.edit.as_ref().map(|f| f.text.clone()).unwrap_or_default());
                    n.set_description(card.error.clone());
                    n
                }
                Some(Sheet::Settings(_)) => name(Role::Dialog, self.source.tr("Settings").to_owned()),
                Some(Sheet::Keys) => {
                    let mut n = name(Role::Dialog, self.source.tr("Shortcuts").to_owned());
                    let all: Vec<String> = crate::menu::KEYS.iter().flat_map(|g| g.1).map(|(what, keys)| format!("{}: {keys}", self.source.tr(what))).collect();
                    n.set_description(all.join(". "));
                    n
                }
                Some(Sheet::Stats(rows)) => {
                    let mut n = name(Role::Dialog, self.source.tr("Document statistics").to_owned());
                    let all: Vec<String> = rows.iter().map(|(what, n, _)| format!("{}: {n}", self.source.tr(what))).collect();
                    n.set_description(all.join(". "));
                    n
                }
                _ => name(Role::Dialog, self.source.tr("Print").to_owned()),
            };
        }
        if self.menu_open() {
            let first = self.menu.items.first().filter(|i| i.cmd.is_none() && !i.text.is_empty());
            return name(Role::Menu, first.map_or_else(|| self.source.tr("Menu").to_owned(), |i| i.text.clone()));
        }
        if self.focus != Focus::Editor {
            let mut n = name(Role::TextInput, self.field_name(self.focus));
            n.set_value(self.field_text(self.focus));
            return n;
        }
        let lines = self.described();
        let doc = &self.tabs[self.cur].doc;
        let mut n = name(Role::MultilineTextInput, self.name_of(self.cur));
        n.add_action(accesskit::Action::SetTextSelection);
        n.set_children(lines.clone().map(line_id).collect::<Vec<_>>());
        let key = Some((self.tabs[self.cur].id, doc.version, lines.start));
        // lines are only sent again when they changed, not for every move of the caret
        if key != last {
            nodes.extend(lines.clone().map(|l| (line_id(l), line_node(&doc.text.line(l).to_string()))));
        }
        self.access_document = key;
        let place = |p: usize| {
            let line = doc.text.char_to_line(p).clamp(lines.start, lines.end - 1);
            let at = p.clamp(doc.text.line_to_char(line), doc.line_end(line)) - doc.text.line_to_char(line);
            accesskit::TextPosition { node: line_id(line), character_index: at }
        };
        n.set_text_selection(accesskit::TextSelection { anchor: place(doc.anchor), focus: place(doc.caret) });
        n
    }

    pub fn access_tree(&mut self) -> TreeUpdate {
        let mut nodes = Vec::new();
        let mut main = self.main_node(&mut nodes);
        main.set_bounds(bounds(self.text_area));
        let mut focus = MAIN;
        let mut root = Node::new(Role::Window);
        root.set_label(self.title());
        root.push_child(MAIN);
        let chosen = match &self.sheet {
            Some(Sheet::Settings(c)) if self.sheet_open() && !self.asking() && c.edit.is_none() => Some(Action::Sheet(Press::Row(c.index))),
            _ if self.menu_open() && !self.asking() => self.menu.index.map(Action::Item),
            _ => None,
        };
        let frame = self.keyboard.clone().or(chosen);
        for z in self.controls() {
            let key = id(&z.action);
            let mut n = self.control(&z.action);
            n.set_bounds(bounds(z.rect));
            n.add_action(accesskit::Action::Click);
            n.add_action(accesskit::Action::Focus);
            if frame.as_ref() == Some(&z.action) {
                focus = key;
            }
            // what's typed picks from this list, without leaving the field
            if self.focus == Focus::Picker && z.action == Action::Pick(self.picker.index) {
                main.set_active_descendant(key);
            }
            root.push_child(key);
            nodes.push((key, n));
        }
        let mut said = Node::new(Role::Status);
        said.set_live(Live::Polite);
        if self.toast_card.target() == 1.0 {
            said.set_label(self.toast.clone());
            said.set_value(self.toast.clone());
        }
        root.push_child(SAID);
        nodes.extend([(SAID, said), (MAIN, main), (ROOT, root)]);
        TreeUpdate { nodes, focus, tree: Some(TreeInfo::new(ROOT)), tree_id: TreeId::ROOT }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_lines() {
        let n = line_node("  let é = 1;\n");
        assert_eq!(n.character_lengths().len(), 13);
        assert_eq!(n.word_starts(), [2, 6, 8, 10, 11]);
        assert_eq!(n.character_lengths()[6], 2);
    }
}
