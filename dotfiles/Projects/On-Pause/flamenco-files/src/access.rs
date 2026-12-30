//! For screen readers: what's in the window, in words, and what they do with it.
//! It's made from what was drawn last, so it can't say anything that isn't there.

use crate::lang::tr;
use crate::ui::{Act, Cmd, Focus, Kind, Ui, FORMATS};
use crate::{apps, search, util};
use accesskit::{Action, ActionData, ActionRequest, Live, Node, NodeId, Rect, Role, TextPosition, TextSelection, Toggled, TreeId, TreeInfo, TreeUpdate};
use std::collections::HashSet;

const WINDOW: NodeId = NodeId(1);
const FILES: NodeId = NodeId(2);
const TABS: NodeId = NodeId(3);
const MENU: NodeId = NodeId(4);
const DIALOG: NodeId = NodeId(5);
const FIELD: NodeId = NodeId(6);
const RUN: NodeId = NodeId(7);
const TOAST: NodeId = NodeId(8);
const ERROR: NodeId = NodeId(9);
/// and up: texts
const TEXTS: u64 = 100;

/// What a button without a text of its own does.
fn name(a: &Act) -> &'static str {
    tr(match a {
        Act::Back => "Back",
        Act::Forward => "Forward",
        Act::Up => "Up one folder",
        Act::MainMenu => "Menu",
        Act::ClearSearch => "Clear the search",
        Act::DeepSearch => "Folders inside",
        Act::Minimize => "Minimize",
        Act::Maximize => "Maximize",
        Act::Close => "Close the window",
        Act::CloseTab(_) => "Close the tab",
        Act::CancelJob(_) => "Stop",
        Act::ClosePreview => "Close the preview",
        Act::Play => "Play or pause",
        Act::Do(Cmd::Search) => "Search",
        Act::Do(Cmd::EditPath) => "Type a path",
        Act::Do(Cmd::Grid(true)) => "Grid",
        Act::Do(Cmd::Grid(false)) => "List",
        Act::Do(Cmd::NewTab) => "New tab",
        Act::Do(Cmd::Eject(..)) => "Eject",
        Act::Do(Cmd::Connect) => "Connect to a server",
        Act::Do(Cmd::Sidebar) => "Sidebar",
        Act::Do(Cmd::Open) => "Open",
        _ => return "",
    })
}

/// The field being typed in.
fn field(ui: &mut Ui, scale: f64) -> Option<(Node, Node)> {
    let caret = ui.caret?;
    let secret = ui.secret();
    let (text, at) = ui.around().unwrap_or_default();
    let (role, label) = match (&ui.dialog, ui.focus) {
        (Some(d), _) => (if secret { Role::PasswordInput } else { Role::TextInput }, d.fields.get(d.focus)?.0),
        (_, Focus::Search) => (Role::SearchInput, tr("Search")),
        (_, Focus::Path) => (Role::TextInput, tr("Type a path")),
        (_, Focus::Name) => (Role::TextInput, tr("Name")),
        (_, Focus::Files) => return None,
    };
    let mut n = Node::new(role);
    n.set_label(label);
    n.set_bounds(bounds(caret, scale));
    n.add_action(Action::Focus);
    n.add_action(Action::SetValue);
    n.set_children(vec![RUN]);
    let place = TextPosition { node: RUN, character_index: text[..at].chars().count() };
    n.set_text_selection(TextSelection { anchor: place, focus: place });
    let mut run = Node::new(Role::TextRun);
    run.set_character_lengths(text.chars().map(|c| c.len_utf8() as u8).collect::<Vec<_>>());
    run.set_bounds(bounds(caret, scale));
    run.set_value(text);
    Some((n, run))
}

fn bounds(r: crate::render::Rect, scale: f64) -> Rect {
    let px = |v: f32| v as f64 * scale;
    Rect { x0: px(r.x), y0: px(r.y), x1: px(r.right()), y1: px(r.bottom()) }
}

pub fn tree(ui: &mut Ui, (w, h): (f32, f32), scale: f64) -> TreeUpdate {
    let mut nodes: Vec<(NodeId, Node)> = Vec::new();
    let mut window = Node::new(Role::Window);
    window.set_label(ui.title());
    window.set_bounds(bounds(crate::render::Rect::new(0.0, 0.0, w, h), scale));
    let mut top: Vec<NodeId> = Vec::new();
    let (mut files, mut tabs, mut menu) = (Vec::new(), Vec::new(), Vec::new());
    let mut focus = WINDOW;
    let typing = field(ui, scale);

    // what's behind an open menu, dialog or preview can't be reached
    let covers = |h: &crate::ui::Hit| h.rect.w >= w && matches!(h.act, Act::Dismiss | Act::ClosePreview | Act::Nothing);
    let from = ui.hits.iter().rposition(covers).map_or(0, |i| i + 1);
    let behind = from > 0;
    let mut seen = HashSet::new();
    let tab = ui.cur();
    let count = tab.items.len();
    for hit in &ui.hits[from..] {
        let label = if hit.label.is_empty() { name(&hit.act) } else { &hit.label };
        if label.is_empty() || matches!(hit.act, Act::Name | Act::Twist(_) | Act::Nothing) || !seen.insert(hit.id) {
            continue;
        }
        let id = NodeId(hit.id);
        let mut n = Node::new(Role::Button);
        n.set_label(label);
        n.set_bounds(bounds(hit.rect, scale));
        n.add_action(Action::Click);
        let mut place = &mut top;
        let on = |n: &mut Node, role, on: bool| {
            n.set_role(role);
            n.set_toggled(if on { Toggled::True } else { Toggled::False });
        };
        match &hit.act {
            Act::Item(i) => {
                let Some(e) = tab.items.get(*i) else { continue };
                n.set_role(Role::ListBoxOption);
                n.set_selected(tab.selected.contains(&e.loc));
                n.set_position_in_set(i + 1);
                n.set_size_of_set(count);
                n.add_action(Action::Focus);
                let kind = apps::kind(&e.name, e.dir).label;
                n.set_description(if e.dir { kind.to_owned() } else { format!("{kind}, {}", util::size(e.size)) });
                if e.dir && tab.tree() {
                    let open = tab.open.contains(&e.loc);
                    n.set_expanded(open);
                    n.add_action(if open { Action::Collapse } else { Action::Expand });
                    n.set_level(e.depth as usize + 1);
                }
                if tab.at == Some(*i) && ui.focus == Focus::Files {
                    focus = id;
                }
                place = &mut files;
            }
            Act::Tab(i) => {
                n.set_role(Role::Tab);
                n.set_selected(*i == ui.tab);
                place = &mut tabs;
            }
            Act::Go(l) => {
                n.set_role(Role::Link);
                if *l == tab.loc {
                    n.set_selected(true);
                }
            }
            Act::SortBy(_) => n.set_role(Role::ColumnHeader),
            Act::DeepSearch => on(&mut n, Role::Button, tab.deep),
            Act::InText => on(&mut n, Role::Button, tab.filter.text),
            Act::WhenMenu if tab.filter.when != search::When::Any => n.set_value(tr("On")),
            Act::WhatMenu if tab.filter.what != search::What::Anything => n.set_value(tr("On")),
            Act::Do(Cmd::Grid(g)) if ui.menu.is_none() => on(&mut n, Role::RadioButton, tab.view.grid == *g),
            Act::Do(Cmd::Search) if ui.menu.is_none() && ui.dialog.is_none() => {
                if ui.focus == Focus::Search && typing.is_some() {
                    continue;
                }
                n.set_role(Role::SearchInput);
                n.set_value(&*tab.query.text);
            }
            Act::Do(Cmd::EditPath) if ui.menu.is_none() && ui.focus == Focus::Path && typing.is_some() => continue,
            Act::Setting(i) => {
                let c = &ui.config;
                on(&mut n, Role::Switch, [c.folder_views, c.restore_tabs, c.type_to_search][(*i).min(2)]);
            }
            Act::Check(_) => on(&mut n, Role::CheckBox, ui.dialog.as_ref().and_then(|d| d.check).is_some_and(|c| c.1)),
            Act::Mode(bit) => {
                let mode = match ui.dialog.as_ref().map(|d| &d.kind) {
                    Some(Kind::Properties { mode: Some(m), .. }) => *m,
                    _ => 0,
                };
                on(&mut n, Role::Switch, mode & bit != 0);
            }
            Act::Pick(_) if matches!(ui.dialog.as_ref().map(|d| &d.kind), Some(Kind::Properties { .. })) => n.set_role(Role::Button),
            Act::Pick(i) => {
                n.set_role(Role::ListBoxOption);
                if let Some(Kind::Compress(_, f)) = ui.dialog.as_ref().map(|d| &d.kind) {
                    n.set_selected(*f == (*i).min(FORMATS.len() - 1));
                }
            }
            Act::Field(i) => {
                let Some(d) = &ui.dialog else { continue };
                if d.focus == *i && typing.is_some() {
                    continue;
                }
                n.set_role(Role::TextInput);
                if let Some(f) = d.fields.get(*i).filter(|f| !f.2) {
                    n.set_value(&*f.1.text);
                }
                n.add_action(Action::Focus);
            }
            _ => {}
        }
        if let (Some(m), Act::Do(c)) = (&ui.menu, &hit.act) {
            let item = m.items.iter().position(|i| i.cmd.as_ref() == Some(c) && i.label == label);
            n.set_role(Role::MenuItem);
            if let Some(v) = item.and_then(|i| m.items[i].on) {
                on(&mut n, Role::MenuItemCheckBox, v);
            }
            if item.is_some() && m.sel == item {
                focus = id;
            }
            place = &mut menu;
        }
        place.push(id);
        nodes.push((id, n));
    }

    for (i, t) in ui.read.iter().enumerate() {
        let mut n = Node::new(Role::Label);
        n.set_value(&**t);
        let id = NodeId(TEXTS + i as u64);
        nodes.push((id, n));
        top.push(id);
    }
    if let Some((n, run)) = typing {
        nodes.extend([(FIELD, n), (RUN, run)]);
        top.push(FIELD);
        if ui.menu.is_none() {
            focus = FIELD;
        }
    }
    let mut group = |id, role, label: &str, children: Vec<NodeId>, always: bool| {
        if children.is_empty() && !always {
            return None;
        }
        let mut n = Node::new(role);
        n.set_label(label);
        n.set_children(children);
        nodes.push((id, n));
        Some(id)
    };
    let title = ui.read.first().map_or("", |s| s);
    let error = ui.dialog.as_ref().and_then(|d| d.error.as_deref()).and_then(|e| group(ERROR, Role::Alert, e, Vec::new(), true));
    let mut all: Vec<NodeId> = Vec::new();
    if ui.menu.is_some() {
        all.extend(group(MENU, Role::Menu, tr("Menu"), menu, true));
        if focus == WINDOW || focus == FIELD {
            focus = MENU;
        }
        all.extend(top);
    } else if ui.dialog.is_some() || ui.preview.is_some() {
        top.extend(error);
        all.extend(group(DIALOG, Role::Dialog, title, top, true));
        if focus != FIELD {
            focus = DIALOG;
        }
    } else {
        all.extend(group(TABS, Role::TabList, tr("Tabs"), tabs, false));
        all.extend(top);
        if !behind {
            all.extend(group(FILES, Role::ListBox, &tab.loc.name(), files, true));
            if focus == WINDOW {
                focus = FILES;
            }
        }
    }
    if let Some(t) = &ui.toast {
        let mut n = Node::new(if t.error { Role::Alert } else { Role::Status });
        n.set_value(&*t.text);
        n.set_live(if t.error { Live::Assertive } else { Live::Polite });
        nodes.push((TOAST, n));
        all.push(TOAST);
    }
    window.set_children(all.clone());
    nodes.push((WINDOW, window));
    // only what hangs on the tree may be in it
    let mut reach: HashSet<NodeId> = HashSet::from([WINDOW]);
    let mut next = vec![WINDOW];
    while let Some(id) = next.pop() {
        if let Some((_, n)) = nodes.iter().find(|n| n.0 == id) {
            next.extend(n.children().iter().filter(|c| reach.insert(**c)));
        }
    }
    nodes.retain(|n| reach.contains(&n.0));
    let mut info = TreeInfo::new(WINDOW);
    info.toolkit_name = Some("flamenco-files".into());
    TreeUpdate { nodes, tree: Some(info), tree_id: TreeId::ROOT, focus }
}

pub fn act(ui: &mut Ui, r: ActionRequest) {
    ui.dirty = true;
    if let (FIELD, Action::SetValue, Some(ActionData::Value(v))) = (r.target_node, r.action, &r.data) {
        return ui.replace_text(v);
    }
    let Some(act) = ui.hits.iter().find(|h| h.id == r.target_node.0).map(|h| h.act.clone()) else { return };
    match (r.action, act) {
        (Action::Focus, Act::Item(i)) => ui.focus_item(i),
        (Action::Click, Act::Item(i)) => {
            ui.focus_item(i);
            ui.run(Cmd::Open);
        }
        (Action::Expand, Act::Item(i)) => ui.twist(i, true),
        (Action::Collapse, Act::Item(i)) => ui.twist(i, false),
        (Action::Click | Action::Focus, Act::Field(i)) => {
            if let Some(d) = &mut ui.dialog {
                d.focus = i;
            }
        }
        (Action::Click, a) => ui.act(a),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loc::Loc;
    use crate::render::Rect as Area;
    use crate::ui::{Cursor, Hit};
    use std::sync::Arc;

    fn hit(ui: &mut Ui, id: u64, act: Act, label: &str, w: f32) {
        ui.hits.push(Hit { rect: Area::new(0.0, 0.0, w, 20.0), radius: 0.0, id, act, cursor: Cursor::Default, label: label.into() });
    }

    #[test]
    fn a_screen_reader_can_use_it() {
        let dir = std::env::temp_dir().join(format!("flamenco-access-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("inside")).unwrap();
        let mut ui = Ui::new(vec![Loc::Local(dir.clone())], Arc::new(|_| {}));
        ui.tabs[0].items = Arc::new(vec![crate::vfs::entry(&dir.join("inside")).unwrap()]);
        ui.reading = true;
        hit(&mut ui, 1000, Act::Back, "", 30.0);
        hit(&mut ui, 1001, Act::Item(0), "inside", 90.0);
        hit(&mut ui, 1001, Act::Item(0), "inside", 90.0); // drawn twice
        hit(&mut ui, 1002, Act::Empty, "", 90.0);
        let find = |t: &accesskit_consumer::Tree, id: u64| {
            t.state().node_by_tree_local_id(NodeId(id), TreeId::ROOT).map(|n| (n.role(), n.label()))
        };
        let up = tree(&mut ui, (800.0, 600.0), 1.0);
        let mut t = accesskit_consumer::Tree::new(up, true);
        assert_eq!(find(&t, 1000), Some((Role::Button, Some("Back".into()))));
        assert_eq!(find(&t, 1001), Some((Role::ListBoxOption, Some("inside".into()))));
        assert_eq!(find(&t, 1002), None);

        // moving there selects it, and it has the focus
        let ask = |action, node| ActionRequest { action, target_tree: TreeId::ROOT, target_node: NodeId(node), data: None };
        act(&mut ui, ask(Action::Focus, 1001));
        assert_eq!(ui.tabs[0].selected.len(), 1);
        assert_eq!(tree(&mut ui, (800.0, 600.0), 1.0).focus, NodeId(1001));

        // a dialog hides what's behind it, and its field can be typed in
        ui.run(Cmd::NewFolder);
        hit(&mut ui, 1003, Act::Dismiss, "", 800.0);
        hit(&mut ui, 1004, Act::Accept, "Create", 60.0);
        ui.caret = Some(Area::new(1.0, 1.0, 2.0, 20.0));
        ui.read = vec!["New folder".into()];
        t.update_and_process_changes(tree(&mut ui, (800.0, 600.0), 1.0), &mut Quiet);
        assert_eq!(find(&t, 1001), None);
        assert_eq!(find(&t, 1004), Some((Role::Button, Some("Create".into()))));
        assert_eq!(find(&t, DIALOG.0), Some((Role::Dialog, Some("New folder".into()))));
        act(&mut ui, ActionRequest { data: Some(ActionData::Value("Bücher".into())), ..ask(Action::SetValue, FIELD.0) });
        t.update_and_process_changes(tree(&mut ui, (800.0, 600.0), 1.0), &mut Quiet);
        let f = t.state().focus().unwrap();
        assert_eq!((f.role(), f.value().as_deref()), (Role::TextInput, Some("Bücher")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    struct Quiet;
    impl accesskit_consumer::TreeChangeHandler for Quiet {
        fn node_added(&mut self, _: &accesskit_consumer::NodeRef) {}
        fn node_updated(&mut self, _: &accesskit_consumer::NodeRef, _: &accesskit_consumer::NodeRef) {}
        fn focus_moved(&mut self, _: Option<&accesskit_consumer::NodeRef>, _: Option<&accesskit_consumer::NodeRef>) {}
        fn node_removed(&mut self, _: &accesskit_consumer::NodeRef) {}
    }
}
