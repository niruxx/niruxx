//! Quill's own settings, `~/.config/flamenco-edit/config.toml`, and what it remembers.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub font: Font,
    pub editor: Editor,
    pub window: Window,
    pub theme: Theme,
    pub spelling: Spelling,
    pub print: Print,
    pub tools: Vec<Tool>,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Font {
    /// empty: the shell's monospace font
    pub family: String,
    pub size: f32,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Editor {
    pub tab_width: usize,
    pub spaces: bool,
    /// the column of the right margin
    pub margin: usize,
    pub autosave_minutes: u64,
    /// reopen the last session's files, with their unsaved text
    pub restore_session: bool,
    /// dates to choose from, as `date` formats
    pub date_formats: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Spelling {
    /// a hunspell dictionary; empty: the system language's
    pub language: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Paper {
    A4,
    Letter,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Print {
    pub paper: Paper,
    /// text size, in points
    pub size: f32,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Input {
    /// the selected text, or the whole file
    #[default]
    Selection,
    File,
    None,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Output {
    #[default]
    Panel,
    /// in place of what went in
    Replace,
    Insert,
    Tab,
    None,
}

/// A command of the user's own.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tool {
    pub name: String,
    pub command: String,
    pub input: Input,
    pub output: Output,
    /// save the file first
    pub save: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Fade {
    /// Quill fades itself, except on Umbriel, which fades windows already
    Auto,
    Always,
    Never,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Window {
    pub width: u32,
    pub height: u32,
    pub fade: Fade,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub follow_shell: bool,
    pub palette: String,
    pub mode: String,
}

impl Default for Font {
    fn default() -> Self {
        Self { family: String::new(), size: 11.5 }
    }
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            tab_width: 4,
            spaces: true,
            margin: 80,
            autosave_minutes: 5,
            restore_session: true,
            date_formats: ["%x", "%x %X", "%Y-%m-%d", "%Y-%m-%d %H:%M", "%A, %e %B %Y", "%H:%M"].map(String::from).to_vec(),
        }
    }
}

impl Default for Print {
    fn default() -> Self {
        Self { paper: Paper::A4, size: 9.0 }
    }
}

impl Default for Window {
    fn default() -> Self {
        Self { width: 1180, height: 760, fade: Fade::Auto }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self { follow_shell: true, palette: "noir".into(), mode: "dark".into() }
    }
}

pub use flamenco_ui::paths::{config_home, home, xdg};

pub fn file() -> PathBuf {
    config_home().join("flamenco-edit/config.toml")
}

pub fn data_home() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share")
}

pub fn state_dir() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("flamenco-edit")
}

impl Config {
    /// A missing file means the defaults. A broken one is reported, never fatal.
    pub fn load() -> Self {
        Self::read().unwrap_or_else(|e| {
            eprintln!("flamenco-edit: {}: {e}\nflamenco-edit: using the default settings", file().display());
            Self::default()
        })
    }

    pub fn read() -> Result<Self, toml::de::Error> {
        std::fs::read_to_string(file()).map_or_else(|_| Ok(Self::default()), |text| Self::parse(&text))
    }

    pub(crate) fn parse(text: &str) -> Result<Self, toml::de::Error> {
        let mut c: Self = toml::from_str(text)?;
        c.font.size = c.font.size.clamp(5.0, 72.0);
        c.editor.tab_width = c.editor.tab_width.clamp(1, 16);
        c.editor.margin = c.editor.margin.clamp(1, 1000);
        c.editor.autosave_minutes = c.editor.autosave_minutes.clamp(1, 1440);
        c.print.size = c.print.size.clamp(4.0, 36.0);
        c.window.width = c.window.width.clamp(480, 10_000);
        c.window.height = c.window.height.clamp(320, 10_000);
        Ok(c)
    }
}

/// The view switches, kept between runs.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct View {
    pub sidebar: bool,
    pub numbers: bool,
    pub glow: bool,
    pub wrap: bool,
    pub hidden: bool,
    pub map: bool,
    pub margin: bool,
    pub blanks: bool,
    pub copies: bool,
    pub spell: bool,
    pub autosave: bool,
    pub backup: bool,
    pub trim: bool,
    pub end_break: bool,
    pub zoom: f32,
    pub side: f32,
    /// the date format used last
    pub date: String,
    pub sort_fold: bool,
    pub sort_unique: bool,
    pub print_numbers: bool,
    pub print_colors: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            sidebar: true,
            numbers: true,
            glow: true,
            wrap: true,
            hidden: false,
            map: false,
            margin: false,
            blanks: false,
            copies: true,
            spell: false,
            autosave: false,
            backup: false,
            trim: false,
            end_break: false,
            zoom: 1.0,
            side: 236.0,
            date: "%Y-%m-%d %H:%M".into(),
            sort_fold: true,
            sort_unique: false,
            print_numbers: true,
            print_colors: true,
        }
    }
}

impl View {
    fn path() -> PathBuf {
        state_dir().join("view.json")
    }

    pub fn load() -> Self {
        let read = std::fs::read(Self::path()).ok();
        let mut v: Self = read.and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
        v.zoom = if v.zoom.is_finite() { v.zoom.clamp(0.5, 4.0) } else { 1.0 };
        v.side = if v.side.is_finite() { v.side.clamp(160.0, 600.0) } else { 236.0 };
        v
    }

    /// Losing this is harmless, so errors are ignored.
    pub fn save(&self) {
        let path = Self::path();
        if let (Some(dir), Ok(text)) = (path.parent(), serde_json::to_vec(self)) {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(path, text);
        }
    }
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
    fn typos_are_errors() {
        assert!(Config::parse("[font]\nsizee = 3").is_err());
        let c = Config::parse("[[tools]]\nname = 'x'\ncommand = 'sort'\noutput = 'replace'").unwrap();
        assert_eq!((c.tools[0].input, c.tools[0].output), (Input::Selection, Output::Replace));
    }
}
