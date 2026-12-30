//! Folder listings for the sidebar and the open and save cards.

use crate::config;
use std::collections::HashMap;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub dir: bool,
}

/// Folders first, then by name. Unreadable folders are empty.
pub fn list(dir: &Path, hidden: bool) -> Vec<Entry> {
    let mut v: Vec<Entry> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| {
            let path = e.path();
            Entry { name: e.file_name().to_string_lossy().into_owned(), dir: path.is_dir(), path }
        })
        .filter(|e| hidden || !e.name.starts_with('.'))
        .collect();
    v.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase()));
    v
}

/// Listings, read again when a folder's time stamp changes.
#[derive(Default)]
pub struct Tree {
    seen: HashMap<PathBuf, (Option<SystemTime>, Vec<Entry>)>,
}

fn stamp(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir).ok()?.modified().ok()
}

impl Tree {
    pub fn get(&mut self, dir: &Path, hidden: bool) -> &[Entry] {
        &self.seen.entry(dir.to_owned()).or_insert_with(|| (stamp(dir), list(dir, hidden))).1
    }

    /// Forget folders that changed. True if any did.
    pub fn refresh(&mut self) -> bool {
        let before = self.seen.len();
        self.seen.retain(|d, (s, _)| stamp(d) == *s);
        before != self.seen.len()
    }

    pub fn clear(&mut self) {
        self.seen.clear();
    }
}

/// What was typed, as a path: `~` is home, and relative paths start at `base`.
pub fn expand(typed: &str, base: &Path) -> PathBuf {
    match typed.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => config::home().join(rest.trim_start_matches('/')),
        _ => base.join(typed),
    }
}

/// Percent-encoded, as in a file:// address.
pub fn escape(path: &Path) -> String {
    path.as_os_str().as_bytes().iter().fold(String::new(), |mut s, b| {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => s.push(*b as char),
            _ => s.push_str(&format!("%{b:02X}")),
        }
        s
    })
}

pub fn to_uri(path: &Path) -> String {
    format!("file://{}", escape(path))
}

/// None for addresses of anything but a local file.
pub fn from_uri(uri: &str) -> Option<PathBuf> {
    let url = uri.strip_prefix("file://")?;
    let raw = &url.as_bytes()[url.find('/')?..];
    let (mut out, mut i) = (Vec::new(), 0);
    while i < raw.len() {
        let code = raw.get(i + 1..i + 3).filter(|_| raw[i] == b'%').and_then(|h| std::str::from_utf8(h).ok());
        match code.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(raw[i]);
                i += 1;
            }
        }
    }
    Some(PathBuf::from(std::ffi::OsString::from_vec(out)))
}

pub fn short(path: &Path) -> String {
    match path.strip_prefix(config::home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(from_uri("file:///a%20b/%C3%A9.md").unwrap(), Path::new("/a b/é.md"));
        assert_eq!(from_uri("file://host/x/100%.txt").unwrap(), Path::new("/x/100%.txt"));
        assert_eq!(from_uri("https://a/b"), None);
        assert_eq!(to_uri(Path::new("/a b/é.md")), "file:///a%20b/%C3%A9.md");
    }
}
