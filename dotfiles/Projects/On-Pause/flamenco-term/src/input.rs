//! Key presses to the bytes a terminal program expects (xterm's encoding).

use crate::layout::Direction;
use alacritty_terminal::term::TermMode;
use smithay_client_toolkit::seat::keyboard::{KeyEvent, Keysym, Modifiers};

/// What Vesper's own shortcuts and buttons do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Vi,
    Save,
    Edit,
    Prompt,
    Output,
    Hints,
    CopyHints,
    Zoom(i8),
    Fullscreen,
    Expand,
    Resize(Direction),
    Reopen,
    MoveTab(isize),
    NewTab,
    SplitRight,
    SplitDown,
    ClosePane,
    NextTab,
    PreviousTab,
    /// Counted from 0; the last tab if there are fewer
    Tab(usize),
    Focus(Direction),
    Copy,
    Paste,
    PastePrimary,
    Search,
    Settings,
}

pub fn shortcut(key: &KeyEvent, m: Modifiers) -> Option<Action> {
    use Keysym as K;
    match (m.ctrl, m.shift, m.alt, m.logo) {
        (false, false, false, false) if key.keysym == K::F11 => Some(Action::Fullscreen),
        (true, _, false, false) if matches!(key.keysym, K::plus | K::KP_Add) => Some(Action::Zoom(1)),
        (true, true, false, false) => Some(match key.keysym {
            K::space => Action::Vi,
            K::S | K::s => Action::Save,
            K::O | K::o => Action::Edit,
            K::P | K::p => Action::Prompt,
            K::Y | K::y => Action::Output,
            K::H | K::h => Action::Hints,
            K::Z | K::z => Action::Expand,
            K::Page_Up => Action::MoveTab(-1),
            K::Page_Down => Action::MoveTab(1),
            K::T | K::t => Action::NewTab,
            K::W | K::w => Action::ClosePane,
            K::D | K::d => Action::SplitRight,
            K::E | K::e => Action::SplitDown,
            K::Tab | K::ISO_Left_Tab => Action::PreviousTab,
            K::C | K::c => Action::Copy,
            K::V | K::v => Action::Paste,
            K::F | K::f => Action::Search,
            K::Left => Action::Focus(Direction::Left),
            K::Right => Action::Focus(Direction::Right),
            K::Up => Action::Focus(Direction::Up),
            K::Down => Action::Focus(Direction::Down),
            _ => return None,
        }),
        (true, true, true, false) => Some(match key.keysym {
            K::H | K::h => Action::CopyHints,
            K::Left => Action::Resize(Direction::Left),
            K::Right => Action::Resize(Direction::Right),
            K::Up => Action::Resize(Direction::Up),
            K::Down => Action::Resize(Direction::Down),
            K::T | K::t => Action::Reopen,
            _ => return None,
        }),
        (true, false, false, false) => match key.keysym {
            K::Tab | K::Page_Down => Some(Action::NextTab),
            K::Page_Up => Some(Action::PreviousTab),
            K::equal => Some(Action::Zoom(1)),
            K::minus | K::KP_Subtract => Some(Action::Zoom(-1)),
            K::_0 | K::KP_0 => Some(Action::Zoom(0)),
            K::comma => Some(Action::Settings),
            _ => None,
        },
        (false, true, false, false) if key.keysym == K::Insert => Some(Action::PastePrimary),
        (false, false, true, false) => {
            let n = key.keysym.raw().checked_sub(K::_1.raw()).filter(|n| *n < 9)?;
            Some(Action::Tab(n as usize))
        }
        _ => None,
    }
}

pub fn encode(key: &KeyEvent, mods: Modifiers, mode: TermMode) -> Option<Vec<u8>> {
    use Keysym as K;
    if mods.logo {
        return None; // the compositor's
    }
    let m = 1 + mods.shift as u8 + 2 * mods.alt as u8 + 4 * mods.ctrl as u8;
    let letter = |c: char| {
        Some(if m > 1 {
            format!("\x1b[1;{m}{c}")
        } else if mode.contains(TermMode::APP_CURSOR) {
            format!("\x1bO{c}")
        } else {
            format!("\x1b[{c}")
        })
    };
    let tilde = |n: u8| Some(if m > 1 { format!("\x1b[{n};{m}~") } else { format!("\x1b[{n}~") });
    let f1_4 = |c: char| Some(if m > 1 { format!("\x1b[1;{m}{c}") } else { format!("\x1bO{c}") });

    let special = match key.keysym {
        K::Up | K::KP_Up => letter('A'),
        K::Down | K::KP_Down => letter('B'),
        K::Right | K::KP_Right => letter('C'),
        K::Left | K::KP_Left => letter('D'),
        K::Home | K::KP_Home => letter('H'),
        K::End | K::KP_End => letter('F'),
        K::Insert | K::KP_Insert => tilde(2),
        K::Delete | K::KP_Delete => tilde(3),
        K::Page_Up | K::KP_Page_Up => tilde(5),
        K::Page_Down | K::KP_Page_Down => tilde(6),
        K::F1 => f1_4('P'),
        K::F2 => f1_4('Q'),
        K::F3 => f1_4('R'),
        K::F4 => f1_4('S'),
        K::F5 => tilde(15),
        K::F6 => tilde(17),
        K::F7 => tilde(18),
        K::F8 => tilde(19),
        K::F9 => tilde(20),
        K::F10 => tilde(21),
        K::F11 => tilde(23),
        K::F12 => tilde(24),
        K::ISO_Left_Tab => Some("\x1b[Z".into()),
        K::Tab if mods.shift => Some("\x1b[Z".into()),
        _ => None,
    };
    if let Some(s) = special {
        return Some(s.into_bytes());
    }

    let text: Vec<u8> = match key.keysym {
        K::BackSpace => vec![if mods.ctrl { 0x08 } else { 0x7f }],
        K::Return | K::KP_Enter => vec![b'\r'],
        K::Escape => vec![0x1b],
        K::space if mods.ctrl => vec![0],
        _ => key.utf8.as_ref().filter(|t| !t.is_empty())?.clone().into_bytes(),
    };
    Some(if mods.alt { [vec![0x1b], text].concat() } else { text })
}

pub const BINDINGS: &[(&str, Action, &str)] = &[
    ("new_tab", Action::NewTab, "Ctrl+Shift+T"),
    ("close_pane", Action::ClosePane, "Ctrl+Shift+W"),
    ("split_right", Action::SplitRight, "Ctrl+Shift+D"),
    ("split_down", Action::SplitDown, "Ctrl+Shift+E"),
    ("next_tab", Action::NextTab, "Ctrl+Tab"),
    ("previous_tab", Action::PreviousTab, "Ctrl+Shift+Tab"),
    ("copy", Action::Copy, "Ctrl+Shift+C"),
    ("paste", Action::Paste, "Ctrl+Shift+V"),
    ("paste_selection", Action::PastePrimary, "Shift+Insert"),
    ("search", Action::Search, "Ctrl+Shift+F"),
    ("settings", Action::Settings, "Ctrl+comma"),
    ("fullscreen", Action::Fullscreen, "F11"),
    ("expand", Action::Expand, "Ctrl+Shift+Z"),
    ("reopen", Action::Reopen, "Ctrl+Alt+Shift+T"),
    ("zoom_in", Action::Zoom(1), "Ctrl+plus"),
    ("zoom_out", Action::Zoom(-1), "Ctrl+minus"),
    ("zoom_reset", Action::Zoom(0), "Ctrl+0"),
    ("move_left", Action::MoveTab(-1), "Ctrl+Shift+Page_Up"),
    ("move_right", Action::MoveTab(1), "Ctrl+Shift+Page_Down"),
    ("copy_mode", Action::Vi, "Ctrl+Shift+space"),
    ("save", Action::Save, "Ctrl+Shift+S"),
    ("edit", Action::Edit, "Ctrl+Shift+O"),
    ("previous_prompt", Action::Prompt, "Ctrl+Shift+P"),
    ("select_output", Action::Output, "Ctrl+Shift+Y"),
    ("hints", Action::Hints, "Ctrl+Shift+H"),
    ("copy_hints", Action::CopyHints, "Ctrl+Alt+Shift+H"),
    ("focus_left", Action::Focus(Direction::Left), "Ctrl+Shift+Left"),
    ("focus_right", Action::Focus(Direction::Right), "Ctrl+Shift+Right"),
    ("focus_up", Action::Focus(Direction::Up), "Ctrl+Shift+Up"),
    ("focus_down", Action::Focus(Direction::Down), "Ctrl+Shift+Down"),
    ("resize_left", Action::Resize(Direction::Left), "Ctrl+Alt+Shift+Left"),
    ("resize_right", Action::Resize(Direction::Right), "Ctrl+Alt+Shift+Right"),
    ("resize_up", Action::Resize(Direction::Up), "Ctrl+Alt+Shift+Up"),
    ("resize_down", Action::Resize(Direction::Down), "Ctrl+Alt+Shift+Down"),
    ("tab_1", Action::Tab(0), "Alt+1"),
    ("tab_2", Action::Tab(1), "Alt+2"),
    ("tab_3", Action::Tab(2), "Alt+3"),
    ("tab_4", Action::Tab(3), "Alt+4"),
    ("tab_5", Action::Tab(4), "Alt+5"),
    ("tab_6", Action::Tab(5), "Alt+6"),
    ("tab_7", Action::Tab(6), "Alt+7"),
    ("tab_8", Action::Tab(7), "Alt+8"),
    ("tab_9", Action::Tab(8), "Alt+9"),
];
/// The keys for an action, for people to read; empty if it has none.
pub fn shown(a: Action, keys: &crate::config::Keys) -> String {
    let Some((name, _, default)) = BINDINGS.iter().find(|b| b.1 == a) else { return String::new() };
    readable(keys.bindings.get(*name).map_or(*default, String::as_str))
}
pub fn readable(chord: &str) -> String {
    let (mods, key) = chord.rsplit_once('+').map_or(("", chord), |(m, k)| (m, k));
    let key = match key {
        "comma" => ",",
        "period" => ".",
        "plus" => "Plus",
        "minus" => "Minus",
        "space" => "Space",
        "Page_Up" => "Page Up",
        "Page_Down" => "Page Down",
        k => k,
    };
    [mods, if mods.is_empty() { "" } else { "+" }, key].concat()
}
pub fn chord(key: Keysym, m: Modifiers) -> String {
    let mut s = String::new();
    for (on, name) in [(m.ctrl, "Ctrl+"), (m.alt, "Alt+"), (m.shift, "Shift+"), (m.logo, "Super+")] {
        if on {
            s.push_str(name);
        }
    }
    let name = match key {
        Keysym::ISO_Left_Tab => "Tab",
        Keysym::Page_Up => "Page_Up",
        Keysym::Page_Down => "Page_Down",
        _ => key.name().unwrap_or("Unknown"),
    };
    s.push_str(name.trim_start_matches("XK_"));
    s
}
pub fn binding(key: &KeyEvent, m: Modifiers, keys: &crate::config::Keys) -> Option<Action> {
    let default = shortcut(key, m).filter(|a| keys.alt_numbers || !matches!(a, Action::Tab(_)));
    if keys.bindings.is_empty() {
        return default;
    }
    let name = chord(key.keysym, m);
    for &(id, action, _) in BINDINGS {
        if let Some(value) = keys.bindings.get(id) {
            if value.eq_ignore_ascii_case(&name) {
                return Some(action);
            }
        }
    }
    default.filter(|a| !BINDINGS.iter().any(|(id, b, _)| a == b && keys.bindings.contains_key(*id)))
}

/// Kitty progressive enhancement. Event codes are 1 press, 2 repeat, 3 release.
pub fn kitty(key: &KeyEvent, m: Modifiers, mode: TermMode, event: u8) -> Option<Vec<u8>> {
    use Keysym as K;
    let events = mode.contains(TermMode::REPORT_EVENT_TYPES);
    let all = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    if !mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL) || event == 3 && !events {
        return None;
    }
    let k = key.keysym;
    if !all && matches!(k, K::Return | K::Tab | K::BackSpace) && !(m.ctrl || m.alt || m.shift || m.logo) {
        return None;
    }
    let mut suffix = 'u';
    let mut alternate = String::new();
    let code = match k {
        K::Escape => 27,
        K::Return | K::KP_Enter => 13,
        K::Tab | K::ISO_Left_Tab => 9,
        K::BackSpace => 127,
        K::Left | K::Right | K::Up | K::Down | K::Home | K::End | K::F1 | K::F2 | K::F4 => {
            suffix = match k {
                K::Left => 'D',
                K::Right => 'C',
                K::Up => 'A',
                K::Down => 'B',
                K::Home => 'H',
                K::End => 'F',
                K::F1 => 'P',
                K::F2 => 'Q',
                _ => 'S',
            };
            1
        }
        K::Insert | K::Delete | K::Page_Up | K::Page_Down => {
            suffix = '~';
            match k {
                K::Insert => 2,
                K::Delete => 3,
                K::Page_Up => 5,
                _ => 6,
            }
        }
        K::F3 => {
            suffix = '~'; // R would look like a cursor report
            13
        }
        _ if (K::F5..=K::F12).contains(&k) => {
            suffix = '~';
            [15, 17, 18, 19, 20, 21, 23, 24][(k.raw() - K::F5.raw()) as usize]
        }
        _ if (K::F13..=K::F35).contains(&k) => 57376 + k.raw() - K::F13.raw(),
        K::Shift_L if all => 57441,
        K::Control_L if all => 57442,
        K::Alt_L if all => 57443,
        K::Super_L if all => 57444,
        K::Shift_R if all => 57447,
        K::Control_R if all => 57448,
        K::Alt_R if all => 57449,
        K::Super_R if all => 57450,
        _ => {
            if !all && !(m.ctrl || m.alt || m.logo) {
                return None;
            }
            let c = k.key_char()?;
            let base = if m.shift {
                "~!@#$%^&*()_+{}|:\"<>?"
                    .find(c)
                    .and_then(|i| "`1234567890-=[]\\;',./".chars().nth(i))
                    .unwrap_or_else(|| c.to_lowercase().next().unwrap_or(c))
            } else {
                c.to_lowercase().next().unwrap_or(c)
            };
            if mode.contains(TermMode::REPORT_ALTERNATE_KEYS) && base != c {
                alternate = format!(":{}", c as u32);
            }
            base as u32
        }
    };
    let mods =
        1 + m.shift as u32 + 2 * m.alt as u32 + 4 * m.ctrl as u32 + 8 * m.logo as u32 + 64 * m.caps_lock as u32 + 128 * m.num_lock as u32;
    let mut args = String::new();
    if mods != 1 || events && event != 1 {
        args = format!(";{mods}");
    }
    if events && event != 1 {
        args.push_str(&format!(":{event}"));
    }
    if mode.contains(TermMode::REPORT_ASSOCIATED_TEXT) && event != 3 {
        if let Some(text) = key.utf8.as_ref().filter(|s| !s.is_empty() && !s.chars().any(char::is_control)) {
            if args.is_empty() {
                args.push(';');
            }
            args.push(';');
            args.push_str(&text.chars().map(|c| (c as u32).to_string()).collect::<Vec<_>>().join(":"));
        }
    }
    if suffix != 'u' && code == 1 && args.is_empty() {
        return Some(format!("\x1b[{suffix}").into_bytes());
    }
    Some(format!("\x1b[{code}{alternate}{args}{suffix}").into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(keysym: Keysym, utf8: Option<&str>, mods: Modifiers, mode: TermMode) -> Option<String> {
        let e = KeyEvent { time: 0, raw_code: 0, keysym, utf8: utf8.map(Into::into) };
        encode(&e, mods, mode).map(|b| String::from_utf8(b).unwrap())
    }

    #[test]
    fn shortcuts() {
        let e = |keysym| KeyEvent { time: 0, raw_code: 0, keysym, utf8: None };
        let cs = Modifiers { ctrl: true, shift: true, ..Default::default() };
        let alt = Modifiers { alt: true, ..Default::default() };
        let ctrl = Modifiers { shift: false, ..cs };
        assert_eq!(shortcut(&e(Keysym::plus), cs), Some(Action::Zoom(1)));
        assert_eq!(shortcut(&e(Keysym::minus), ctrl), Some(Action::Zoom(-1)));
        assert_eq!(shortcut(&e(Keysym::_0), ctrl), Some(Action::Zoom(0)));
        assert_eq!(shortcut(&e(Keysym::Page_Down), cs), Some(Action::MoveTab(1)));
        assert_eq!(shortcut(&e(Keysym::F11), Modifiers::default()), Some(Action::Fullscreen));
        assert_eq!(shortcut(&e(Keysym::T), cs), Some(Action::NewTab));
        assert_eq!(shortcut(&e(Keysym::t), Modifiers { ctrl: true, ..Default::default() }), None);
        assert_eq!(shortcut(&e(Keysym::_3), alt), Some(Action::Tab(2)));
        assert_eq!(shortcut(&e(Keysym::_0), alt), None);
        assert_eq!(shortcut(&e(Keysym::a), alt), None);
    }

    #[test]
    fn encodes() {
        let (none, off) = (Modifiers::default(), TermMode::NONE);
        let ctrl = Modifiers { ctrl: true, ..none };
        let alt = Modifiers { alt: true, ..none };
        let logo = Modifiers { logo: true, ..none };
        assert_eq!(key(Keysym::Up, None, none, off).unwrap(), "\x1b[A");
        assert_eq!(key(Keysym::Up, None, none, TermMode::APP_CURSOR).unwrap(), "\x1bOA");
        assert_eq!(key(Keysym::Left, None, ctrl, off).unwrap(), "\x1b[1;5D");
        assert_eq!(key(Keysym::Delete, None, none, off).unwrap(), "\x1b[3~");
        assert_eq!(key(Keysym::a, Some("a"), alt, off).unwrap(), "\x1ba");
        assert_eq!(key(Keysym::c, Some("\x03"), ctrl, off).unwrap(), "\x03");
        assert_eq!(key(Keysym::BackSpace, Some("\x08"), none, off).unwrap(), "\x7f");
        assert_eq!(key(Keysym::t, Some("t"), logo, off), None);
        assert_eq!(key(Keysym::Shift_L, None, none, off), None);
    }
}

#[test]
fn kitty_disambiguates_and_reports_events() {
    let ctrl = Modifiers { ctrl: true, ..Default::default() };
    let key = |keysym| KeyEvent { time: 0, raw_code: 0, keysym, utf8: None };
    let mode = TermMode::DISAMBIGUATE_ESC_CODES | TermMode::REPORT_EVENT_TYPES;
    assert_eq!(kitty(&key(Keysym::i), ctrl, mode, 1).unwrap(), b"\x1b[105;5u");
    assert_eq!(kitty(&key(Keysym::Return), ctrl, mode, 1).unwrap(), b"\x1b[13;5u");
    assert_eq!(kitty(&key(Keysym::Left), ctrl, mode, 2).unwrap(), b"\x1b[1;5:2D");
    assert_eq!(kitty(&key(Keysym::i), ctrl, mode, 3).unwrap(), b"\x1b[105;5:3u");
    assert_eq!(kitty(&key(Keysym::Tab), Modifiers::default(), mode, 1), None);
}
#[test]
fn overrides_release_old_shortcuts() {
    let config = crate::config::Config::parse("[keys.bindings]\nnew_tab='Ctrl+Alt+t'\ncopy=''").unwrap();
    let key = |keysym| KeyEvent { time: 0, raw_code: 0, keysym, utf8: None };
    let cs = Modifiers { ctrl: true, shift: true, ..Default::default() };
    assert_eq!(binding(&key(Keysym::T), cs, &config.keys), None);
    assert_eq!(binding(&key(Keysym::C), cs, &config.keys), None);
    assert_eq!(binding(&key(Keysym::t), Modifiers { shift: false, alt: true, ..cs }, &config.keys), Some(Action::NewTab));
}
