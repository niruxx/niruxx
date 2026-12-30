//! Files opened lately, in the list GTK programs share.

use crate::config;
use crate::files;
use crate::system;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

fn list() -> PathBuf {
    config::data_home().join("recently-used.xbel")
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// The value of an attribute in a tag.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = tag.split_once(&format!(" {name}=\""))?;
    rest.split('"').next()
}

/// The opening tag of each bookmark, and where it is.
fn tags(xml: &str) -> impl Iterator<Item = (usize, &str)> {
    xml.match_indices("<bookmark ").filter_map(|(i, _)| Some((i, &xml[i..i + xml[i..].find('>')? + 1])))
}

fn read(xml: &str) -> Vec<PathBuf> {
    let mut v: Vec<(&str, PathBuf)> = tags(xml)
        .filter_map(|(i, tag)| {
            let body = &xml[i..i + xml[i..].find("</bookmark>").unwrap_or(0)];
            // pictures and films are recent too, but not for a text editor
            let kind = body.split_once("<mime:mime-type type=\"").and_then(|(_, r)| r.split('"').next()).unwrap_or("");
            let text = kind.starts_with("text/") || body.contains("flamenco-edit") || {
                ["json", "xml", "toml", "yaml", "script", "javascript", "x-sh", "sql", "x-php", "x-perl", "x-ruby"].iter().any(|k| kind.contains(k))
                    && !kind.contains("officedocument")
                    && !kind.starts_with("image/")
            };
            let path = files::from_uri(&unescape(attribute(tag, "href")?)).filter(|_| text)?;
            Some((attribute(tag, "modified").unwrap_or(""), path))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(a.0));
    v.into_iter().map(|(_, p)| p).collect()
}

/// Newest first, without files that are gone.
pub fn load(most: usize) -> Vec<PathBuf> {
    let xml = std::fs::read_to_string(list()).unwrap_or_default();
    read(&xml).into_iter().filter(|p| p.is_file()).take(most).collect()
}

fn with(xml: &str, path: &Path, now: &str) -> Option<String> {
    let href = escape(&files::to_uri(path));
    let own = tags(xml).find(|(_, t)| attribute(t, "href").is_some_and(|h| unescape(h) == unescape(&href)));
    if let Some((i, tag)) = own {
        // keep what other programs noted about it
        let mut new = tag.to_owned();
        for k in ["modified", "visited"] {
            if let Some(old) = attribute(tag, k) {
                new = new.replacen(&format!(" {k}=\"{old}\""), &format!(" {k}=\"{now}\""), 1);
            }
        }
        return Some([&xml[..i], &new, &xml[i + tag.len()..]].concat());
    }
    let end = xml.rfind("</xbel>")?;
    let entry = format!(
        r#"  <bookmark href="{href}" added="{now}" modified="{now}" visited="{now}">
    <info>
      <metadata owner="http://freedesktop.org">
        <mime:mime-type type="text/plain"/>
        <bookmark:applications>
          <bookmark:application name="Quill" exec="&apos;flamenco-edit %u&apos;" modified="{now}" count="1"/>
        </bookmark:applications>
      </metadata>
    </info>
  </bookmark>
"#
    );
    Some([&xml[..end], &entry, &xml[end..]].concat())
}

const EMPTY: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<xbel version="1.0"
      xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks"
      xmlns:mime="http://www.freedesktop.org/standards/shared-mime-info"
>
</xbel>
"#;

/// Losing an entry is harmless, damaging the list isn't: anything odd is left alone.
pub fn add(path: &Path) {
    let list = list();
    let old = match std::fs::read_to_string(&list) {
        Ok(t) if !t.trim().is_empty() => t,
        Err(e) if e.kind() != io::ErrorKind::NotFound => return,
        _ => EMPTY.to_owned(),
    };
    if let Some(new) = with(&old, path, &system::utc(SystemTime::now())) {
        let _ = replace(&list, new.as_bytes());
    }
}

/// Write a private file so that it's always either the old one or the new one.
pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp = dir.join(format!(".{name}.{}", std::process::id()));
    let write = || {
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&temp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&temp, path)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_and_adds() {
        let one = with(EMPTY, Path::new("/a & b.txt"), "2026-01-01T00:00:00Z").unwrap();
        let two = with(&one, Path::new("/c'd.rs"), "2026-01-02T00:00:00Z").unwrap();
        assert_eq!(read(&two), [Path::new("/c'd.rs"), Path::new("/a & b.txt")]);
        let again = with(&two, Path::new("/a & b.txt"), "2026-01-03T00:00:00Z").unwrap();
        assert_eq!(read(&again), [Path::new("/a & b.txt"), Path::new("/c'd.rs")]);
        assert_eq!(again.matches("<bookmark ").count(), 2);
        assert!(again.contains("added=\"2026-01-01"), "the rest of an entry stays");
        let film = two.replace("type=\"text/plain\"", "type=\"video/mp4\"").replace("flamenco-edit", "mpv");
        assert!(read(&film).is_empty());
        assert_eq!(with("not a list", Path::new("/x"), ""), None);
    }
}
