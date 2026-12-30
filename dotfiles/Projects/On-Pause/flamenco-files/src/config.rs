//! What Files remembers: settings in ~/.config/flamenco/files.json, how folders are
//! shown and which tabs were open in files of their own.

use crate::loc::{self, Loc};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    Name,
    Size,
    Type,
    Modified,
    Created,
    Accessed,
    Permissions,
    Owner,
}

/// A column of the list, with its width.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub kind: Sort,
    pub width: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Server {
    pub host: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub domain: String,
    /// the password is in the keyring
    #[serde(default)]
    pub keyring: bool,
}

/// How a folder is shown.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub grid: bool,
    /// size of the icons in the grid
    pub zoom: f32,
    pub list_zoom: f32,
    pub sort: Sort,
    pub reverse: bool,
}

impl Default for View {
    fn default() -> Self {
        Self { grid: true, zoom: 88.0, list_zoom: 24.0, sort: Sort::Name, reverse: false }
    }
}

impl View {
    fn tidy(mut self) -> Self {
        self.zoom = self.zoom.clamp(48.0, 160.0);
        self.list_zoom = self.list_zoom.clamp(18.0, 48.0);
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// for folders without a view of their own
    #[serde(flatten)]
    pub view: View,
    pub hidden: bool,
    pub folders_first: bool,
    pub sidebar: bool,
    pub columns: Vec<Column>,
    /// each folder keeps its own view
    pub folder_views: bool,
    /// open the last tabs again
    pub restore_tabs: bool,
    /// typing in a folder searches, rather than jumping to a name
    pub type_to_search: bool,
    pub width: u32,
    pub height: u32,
    pub servers: Vec<Server>,
}

pub fn default_width(kind: Sort) -> f32 {
    match kind {
        Sort::Name => 220.0,
        Sort::Size => 110.0,
        Sort::Type => 138.0,
        Sort::Permissions => 112.0,
        Sort::Owner => 110.0,
        Sort::Modified | Sort::Created | Sort::Accessed => 160.0,
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            view: View::default(),
            hidden: false,
            folders_first: true,
            sidebar: true,
            columns: [Sort::Size, Sort::Type, Sort::Modified].map(|kind| Column { kind, width: default_width(kind) }).into(),
            folder_views: true,
            restore_tabs: true,
            type_to_search: false,
            width: 1240,
            height: 720,
            servers: Vec::new(),
        }
    }
}

fn read<T: DeserializeOwned + Default>(file: &Path) -> T {
    let Ok(text) = std::fs::read_to_string(file) else { return T::default() };
    serde_json::from_str(&text).unwrap_or_else(|e| {
        eprintln!("flamenco-files: {}: {e}; using the defaults", file.display());
        T::default()
    })
}

fn write(file: &Path, what: &impl Serialize) {
    let part = file.with_extension(format!("json.{}", std::process::id()));
    let save = || -> std::io::Result<()> {
        std::fs::create_dir_all(file.parent().expect("has a folder"))?;
        std::fs::write(&part, serde_json::to_string_pretty(what)?)?;
        std::fs::rename(&part, file)
    };
    if let Err(e) = save() {
        eprintln!("flamenco-files: couldn't save {}: {e}", file.display());
    }
}

impl Config {
    fn file() -> PathBuf {
        loc::config_home().join("flamenco/files.json")
    }

    pub fn load() -> Self {
        let mut c: Self = read(&Self::file());
        c.view = c.view.tidy();
        c.columns.retain(|c| c.kind != Sort::Name);
        c.columns.iter_mut().for_each(|c| c.width = c.width.clamp(60.0, 500.0));
        (c.width, c.height) = (c.width.clamp(560, 8000), c.height.clamp(360, 8000));
        c
    }

    pub fn save(&self) {
        write(&Self::file(), self);
    }
}

/// The folders shown in a way of their own, by address.
#[derive(Default, Serialize, Deserialize)]
pub struct Views {
    folders: BTreeMap<String, (u64, View)>,
}

impl Views {
    fn file() -> PathBuf {
        loc::data_home().join("flamenco-files/views.json")
    }

    pub fn load() -> Self {
        read(&Self::file())
    }

    pub fn get(&self, at: &Loc) -> Option<View> {
        self.folders.get(&at.uri()).map(|v| v.1.tidy())
    }

    /// None: like the others again.
    pub fn set(&mut self, at: &Loc, view: Option<View>) {
        match view {
            Some(v) => {
                let last = self.folders.values().map(|v| v.0).max().unwrap_or(0);
                self.folders.insert(at.uri(), (last + 1, v));
            }
            None => drop(self.folders.remove(&at.uri())),
        }
        // the ones changed longest ago make room
        while self.folders.len() > 1000 {
            let old = self.folders.iter().min_by_key(|f| f.1 .0).map(|f| f.0.clone()).expect("not empty");
            self.folders.remove(&old);
        }
    }

    pub fn clear(&mut self) {
        self.folders.clear();
    }

    pub fn save(&self) {
        write(&Self::file(), self);
    }
}

/// The tabs that were open.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub tabs: Vec<String>,
    pub tab: usize,
}

impl Session {
    fn file() -> PathBuf {
        loc::state_home().join("flamenco-files/session.json")
    }

    pub fn load() -> Self {
        read(&Self::file())
    }

    /// The folders that are still there, and which one was in front.
    pub fn places(&self) -> (Vec<Loc>, usize) {
        let mut front = 0;
        let mut out = Vec::new();
        for (i, uri) in self.tabs.iter().take(50).enumerate() {
            if let Some(l) = Loc::parse(uri, None).filter(|l| l.local().is_none_or(Path::is_dir)) {
                if i <= self.tab {
                    front = out.len();
                }
                out.push(l);
            }
        }
        (out, front)
    }

    pub fn save(&self) {
        write(&Self::file(), self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_still_work() {
        let c: Config = serde_json::from_str(r#"{"grid": false, "zoom": 104.0, "list_zoom": 30.0, "sort": "size", "reverse": true, "hidden": true, "width": 900}"#).unwrap();
        assert_eq!(c.view, View { grid: false, zoom: 104.0, list_zoom: 30.0, sort: Sort::Size, reverse: true });
        assert!(c.hidden && c.folder_views && c.columns.len() == 3);
        let again: Config = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(again, c);
    }

    #[test]
    fn session_skips_what_is_gone() {
        let s = Session { tabs: vec!["file:///no/such/folder".into(), "file:///".into(), "smb://nas/a".into(), "?".into()], tab: 2 };
        let (tabs, front) = s.places();
        assert_eq!((tabs.len(), front), (2, 1));
        assert_eq!(tabs[1].uri(), "smb://nas/a");
    }

    #[test]
    fn views_make_room() {
        let mut v = Views::default();
        for i in 0..1005 {
            v.set(&Loc::Local(format!("/{i}").into()), Some(View::default()));
        }
        assert_eq!(v.folders.len(), 1000);
        assert!(v.get(&Loc::Local("/0".into())).is_none() && v.get(&Loc::Local("/1004".into())).is_some());
    }
}
