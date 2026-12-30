//! The terminal's own settings: `~/.config/vesper/config.toml`. People edit it by hand and
//! the settings card edits it too, so saving changes one value and leaves the rest alone.

use crate::anim::Style;
use serde::Deserialize;
use std::{io::ErrorKind, path::PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub keys: Keys,
    pub font: Font,
    pub window: Window,
    pub terminal: Terminal,
    pub theme: Theme,
    pub motion: Motion,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Keys {
    pub bindings: std::collections::BTreeMap<String, String>,
    pub alt_numbers: bool,
}
impl Default for Keys {
    fn default() -> Self {
        Self { bindings: Default::default(), alt_numbers: true }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Font {
    pub family: String,
    pub size: f32,
    pub line_height: f32,
    pub letter_spacing: f32,
    pub minimum_contrast: f32,
    pub fallback: Vec<String>,
    pub bold_family: String,
    pub italic_family: String,
    pub ui_family: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Window {
    pub columns: u16,
    pub rows: u16,
    pub padding: f32,
    pub status_bar: bool,
    pub hide_single_tab: bool,
    pub opacity: f32,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Terminal {
    pub cursor: String,
    pub blink: bool,
    pub scrollback: usize,
    pub shell: Option<String>,
    /// Ask first when something is still running
    pub confirm_close: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub follow_shell: bool,
    pub palette: String,
    pub mode: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Motion {
    pub style: Style,
    pub speed: f32,
}

impl Default for Motion {
    fn default() -> Self {
        Self { style: Style::Expressive, speed: 1.0 }
    }
}

impl Default for Font {
    fn default() -> Self {
        Self {
            family: "Google Sans Code".into(),
            size: 11.0,
            line_height: 1.0,
            letter_spacing: 0.0,
            minimum_contrast: 1.0,
            fallback: Vec::new(),
            bold_family: String::new(),
            italic_family: String::new(),
            ui_family: "Google Sans Flex".into(),
        }
    }
}

impl Default for Window {
    fn default() -> Self {
        Self { columns: 100, rows: 28, padding: 14.0, status_bar: true, hide_single_tab: false, opacity: 1.0 }
    }
}

impl Default for Terminal {
    fn default() -> Self {
        Self { cursor: "block".into(), blink: false, scrollback: 10_000, shell: None, confirm_close: true }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self { follow_shell: true, palette: "noir".into(), mode: "dark".into() }
    }
}

pub use flamenco_ui::paths::{config_home, home};

/// Vesper's folder, and the settings file in it
pub fn folder() -> PathBuf {
    config_home().join("vesper")
}

impl Config {
    /// A broken file is reported, never fatal.
    pub fn load() -> Self {
        Self::read().unwrap_or_else(|e| {
            eprintln!("vesper: {e}\nvesper: using the default settings");
            Self::default()
        })
    }

    /// A missing file means the defaults.
    pub fn read() -> Result<Self, String> {
        let path = folder().join("config.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        let mut c: Self = toml::from_str(text)?;
        for (v, min, max) in
            [(&mut c.font.line_height, 0.75, 3.0), (&mut c.font.letter_spacing, -3.0, 20.0), (&mut c.font.minimum_contrast, 1.0, 21.0)]
        {
            if !v.is_finite() {
                *v = min;
            }
            *v = v.clamp(min, max);
        }
        c.font.size = c.font.size.clamp(4.0, 96.0);
        c.window.columns = c.window.columns.clamp(10, 1000);
        c.window.rows = c.window.rows.clamp(3, 500);
        c.window.padding = c.window.padding.clamp(0.0, 200.0);
        c.window.opacity = c.window.opacity.clamp(0.0, 1.0);
        c.motion.speed = c.motion.speed.clamp(0.0, 10.0);
        Ok(c)
    }
}

/// Write one setting to the file. The error is short enough to show in the settings card.
pub fn save(section: &str, key: &str, value: &str) -> Result<(), String> {
    let path = folder().join("config.toml");
    // a linked file (dotfiles in a repository) stays a link
    let path = path.canonicalize().unwrap_or(path);
    let old = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("Not saved: {e}")),
    };
    let text = set_key(&old, section, key, value);
    if Config::parse(&text).is_err() {
        return Err("Not saved: config.toml has a mistake in it".into());
    }
    let write = || {
        std::fs::create_dir_all(folder())?;
        // all or nothing, so a full disk can't leave half a file
        let new = path.with_extension(format!("toml.{}", std::process::id()));
        std::fs::write(&new, &text)?;
        if let Ok(m) = std::fs::metadata(&path) {
            std::fs::set_permissions(&new, m.permissions())?;
        }
        std::fs::rename(&new, &path).inspect_err(|_| drop(std::fs::remove_file(&new)))
    };
    write().map_err(|e| format!("Not saved: {e}"))
}

/// A TOML string
pub fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Set a value, keeping comments, order and spacing. `value` is already TOML.
fn set_key(text: &str, section: &str, key: &str, value: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(Into::into).collect();
    let header = |l: &str| l.trim_start().strip_prefix('[').and_then(|l| l.split_once(']')).map(|(name, _)| name.trim().to_string());
    let Some(start) = lines.iter().position(|l| header(l).as_deref() == Some(section)) else {
        if lines.last().is_some_and(|l| !l.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.extend([format!("[{section}]"), format!("{key} = {value}")]);
        return lines.join("\n") + "\n";
    };
    let end = lines[start + 1..].iter().position(|l| header(l).is_some()).map_or(lines.len(), |n| start + 1 + n);
    let own = |l: &String| l.split_once('=').is_some_and(|(k, _)| k.trim() == key);
    if let Some(line) = lines[start..end].iter_mut().find(|l| own(l)) {
        let (before, old) = line.split_once('=').expect("just found");
        let after = comment(old).map_or("", |at| &old[old[..at].trim_end().len()..]);
        *line = format!("{before}= {value}{after}");
    } else {
        // after the section's last line, before the gap to the next one
        let last = (start..end).rev().find(|i| !lines[*i].trim().is_empty()).unwrap_or(start);
        lines.insert(last + 1, format!("{key} = {value}"));
    }
    lines.join("\n") + "\n"
}

/// Where a value's trailing comment starts
fn comment(value: &str) -> Option<usize> {
    let (mut quote, mut escaped) = (None, false);
    for (i, c) in value.char_indices() {
        match (quote, c) {
            _ if escaped => escaped = false,
            (Some('"'), '\\') => escaped = true,
            (Some(q), _) if q == c => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '#') => return Some(i),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_matches_defaults() {
        let c = Config::parse(include_str!("../data/config.example.toml")).unwrap();
        assert_eq!(format!("{c:?}"), format!("{:?}", Config::default()));
    }

    #[test]
    fn saving_changes_one_value() {
        let example = include_str!("../data/config.example.toml");
        let text = set_key(example, "font", "family", &quoted("A \"b\" # c"));
        let text = set_key(&text, "font", "size", "12.5");
        let c = Config::parse(&text).unwrap();
        assert_eq!((c.font.family.as_str(), c.font.size), ("A \"b\" # c", 12.5));
        assert!(text.contains("size = 12.5              # points"));
        assert_eq!(text.lines().count(), example.lines().count());
        // again over a value with a # and quotes in it
        assert_eq!(Config::parse(&set_key(&text, "font", "family", "\"X\"")).unwrap().font.family, "X");
    }

    #[test]
    fn saving_adds_what_is_missing() {
        assert_eq!(set_key("", "font", "size", "9.0"), "[font]\nsize = 9.0\n");
        let text = "# mine\n[font]\nfamily = \"X\"\n\n[motion] # moves\nspeed = 2";
        assert_eq!(set_key(text, "font", "size", "9.0"), "# mine\n[font]\nfamily = \"X\"\nsize = 9.0\n\n[motion] # moves\nspeed = 2\n");
        assert_eq!(set_key(text, "motion", "speed", "1.0").lines().last(), Some("speed = 1.0"));
        assert!(set_key(text, "window", "opacity", "0.9").ends_with("speed = 2\n\n[window]\nopacity = 0.9\n"));
    }

    #[test]
    fn typos_are_errors() {
        assert!(Config::parse("[font]\nsizee = 3").is_err());
    }
}
