//! Background work on files outside the current buffer.
use crate::document::{Doc, Encoding};
use crate::ui::{Event, Post};
use ropey::Rope;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

/// A place where the text was found, counted in characters.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub file: PathBuf,
    pub line: usize,
    pub column: usize,
    pub len: usize,
    /// part of the line, and where in it the match is
    pub excerpt: String,
    pub mark: Range<usize>,
}

pub const LIMIT: usize = 1000;
const BIG: u64 = 8 << 20;

/// The files of a project: what git knows and doesn't ignore, or else all but hidden ones.
fn files(root: &Path, cancelled: &impl Fn() -> bool) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let git = Command::new("git").arg("-C").arg(root).args(["ls-files", "-z", "-co", "--exclude-standard"]).stderr(Stdio::null()).output();
    if let Some(out) = git.ok().filter(|o| o.status.success()) {
        let mut all: Vec<PathBuf> = out.stdout.split(|b| *b == 0).filter(|b| !b.is_empty()).map(|b| root.join(std::ffi::OsStr::from_bytes(b))).collect();
        all.sort();
        all.dedup();
        // a whole folder can be ignored, and then it's still the one that was asked for
        if !all.is_empty() {
            return all;
        }
    }
    let (mut all, mut dirs) = (Vec::new(), vec![root.to_owned()]);
    while let Some(dir) = dirs.pop() {
        if cancelled() || all.len() > 200_000 {
            break;
        }
        for e in dir.read_dir().into_iter().flatten().flatten() {
            let hidden = e.file_name().as_encoded_bytes().starts_with(b".");
            match e.file_type() {
                Ok(t) if t.is_dir() && !hidden => dirs.push(e.path()),
                Ok(t) if t.is_file() && !hidden => all.push(e.path()),
                _ => {}
            }
        }
    }
    all.sort();
    all
}

/// Look for a text in every file of a folder. Capitals only count if it has any itself.
/// `open` has the files with unsaved changes, as they are now.
pub fn search(root: &Path, query: &str, open: &HashMap<PathBuf, Rope>, cancelled: impl Fn() -> bool) -> Vec<Hit> {
    let mut hits = Vec::new();
    let any = !query.chars().any(char::is_uppercase);
    let Ok(find) = regex::RegexBuilder::new(&regex::escape(query)).case_insensitive(any).build() else { return hits };
    if query.is_empty() {
        return hits;
    }
    for file in files(root, &cancelled) {
        if cancelled() {
            break;
        }
        let text = match open.get(&file) {
            Some(t) => t.to_string(),
            None => {
                if !file.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() <= BIG) {
                    continue;
                }
                let Some((text, _)) = std::fs::read(&file).ok().and_then(|b| Encoding::decode(&b).ok()) else { continue };
                text
            }
        };
        for (n, line) in text.lines().enumerate() {
            for m in find.find_iter(line) {
                let count = |s: &str| s.chars().count();
                let (column, len) = (count(&line[..m.start()]), count(m.as_str()));
                // the line from its first letter, or from just before the match in a long one
                let lead = count(line) - count(line.trim_start());
                let from = if column > lead + 60 { column - 30 } else { lead.min(column) };
                let excerpt: String = line.chars().skip(from).take(160).map(|c| if c == '\t' { ' ' } else { c }).collect();
                let mark = column - from..(column - from + len).min(count(&excerpt));
                hits.push(Hit { file: file.clone(), line: n, column, len, excerpt, mark });
                if hits.len() == LIMIT {
                    return hits;
                }
            }
        }
    }
    hits
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Added,
    Changed,
    Deleted,
}

fn diff(old: &str, new: &str) -> Vec<(usize, Mark)> {
    use similar::{DiffTag, TextDiff};
    let diff = TextDiff::configure()
        .timeout(Duration::from_millis(350))
        .diff_lines(old, new);
    let mut marks = Vec::new();
    let last = new.lines().count().saturating_sub(1);
    for op in diff.ops() {
        let range = op.new_range();
        match op.tag() {
            DiffTag::Equal => {}
            DiffTag::Delete => marks.push((
                range.start.min(last),
                Mark::Deleted,
            )),
            DiffTag::Insert => marks.extend(range.map(|i| (i, Mark::Added))),
            DiffTag::Replace => marks.extend(range.map(|i| (i, Mark::Changed))),
        }
    }
    marks
}

#[derive(Default)]
pub struct Git {
    pub marks: Vec<(usize, Mark)>,
    last: Option<(PathBuf, u64)>,
    index: Option<(PathBuf, Option<SystemTime>)>,
    busy: bool,
}

pub struct Comparison {
    pub id: u64,
    key: (PathBuf, u64),
    index: Option<(PathBuf, Option<SystemTime>)>,
    marks: Vec<(usize, Mark)>,
}

fn modified(path: &Path) -> Option<SystemTime> {
    path.metadata().ok()?.modified().ok()
}

impl Git {
    pub fn check(&mut self, id: u64, doc: &Doc, post: Post) {
        let Some(path) = doc.path.clone() else { return };
        let key = (path.clone(), doc.version);
        if self.busy || doc.text.len_bytes() > 16 << 20 {
            return;
        }
        if self.last.as_ref() == Some(&key)
            && self.index.as_ref().is_none_or(|(p, t)| modified(p) == *t)
        {
            return;
        }
        self.busy = true;
        let text = doc.text.clone();
        std::thread::spawn(move || {
            let run = |args: &[&str]| {
                let out = Command::new("git")
                    .current_dir(path.parent()?)
                    .args(args)
                    .output()
                    .ok()?;
                out.status.success().then_some(out.stdout)
            };
            let index = run(&["rev-parse", "--path-format=absolute", "--git-path", "index"])
                .and_then(|b| String::from_utf8(b).ok())
                .map(|s| PathBuf::from(s.trim_end()))
                .map(|p| {
                    let time = modified(&p);
                    (p, time)
                });
            let mut marks = Vec::new();
            if let (Some(_), Some(name)) = (&index, path.file_name().and_then(|n| n.to_str())) {
                if let Some((old, _)) = run(&["cat-file", "blob", &format!(":./{name}")])
                    .and_then(|b| Encoding::decode(&b).ok())
                {
                    marks = diff(&old.replace("\r\n", "\n"), &text.to_string());
                }
            }
            let _ = post.send(Event::Git(Comparison {
                id,
                key,
                index,
                marks,
            }));
        });
    }

    pub fn finish(&mut self, doc: &Doc, result: Comparison) {
        self.busy = false;
        if doc.path.as_ref() == Some(&result.key.0) && doc.version == result.key.1 {
            self.last = Some(result.key);
            self.index = result.index;
            self.marks = result.marks;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_are_in_buffer_coordinates() {
        assert_eq!(
            diff("a\nb\nc\n", "a\nx\nc\nd\n"),
            [(1, Mark::Changed), (3, Mark::Added)]
        );
        assert_eq!(diff("a\nb\n", "b\n"), [(0, Mark::Deleted)]);
    }

    #[test]
    fn finds_in_files() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("file"), "\t\u{e9}\u{1f34f}X x").unwrap();
        std::fs::write(sub.join("open"), "nothing").unwrap();
        std::fs::write(sub.join("binary"), "x\0").unwrap();
        std::fs::write(dir.path().join(".hidden"), "x").unwrap();
        std::os::unix::fs::symlink(dir.path(), sub.join("loop")).unwrap();
        let open = HashMap::from([(sub.join("open"), Rope::from_str("a\nax"))]);
        let hits = search(dir.path(), "x", &open, || false);
        let places: Vec<_> = hits.iter().map(|h| (h.line, h.column, h.mark.clone())).collect();
        assert_eq!(places, [(0, 3, 2..3), (0, 5, 4..5), (1, 1, 1..2)]);
        assert_eq!(hits[0].excerpt, "\u{e9}\u{1f34f}X x");
        assert_eq!(search(dir.path(), "X", &open, || false).len(), 1, "a capital is meant");
        assert!(search(dir.path(), "x", &open, || true).is_empty());
    }

    #[test]
    fn leaves_out_what_git_ignores() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| Command::new("git").arg("-C").arg(dir.path()).args(args).stdout(Stdio::null()).status().is_ok_and(|s| s.success());
        if !git(&["init", "-q"]) {
            return;
        }
        for (name, text) in [(".gitignore", "target\n"), ("a", "word"), ("target", "word")] {
            std::fs::write(dir.path().join(name), text).unwrap();
        }
        let hits = search(dir.path(), "word", &HashMap::new(), || false);
        assert_eq!(hits.iter().map(|h| h.file.clone()).collect::<Vec<_>>(), [dir.path().join("a")]);
    }
}
