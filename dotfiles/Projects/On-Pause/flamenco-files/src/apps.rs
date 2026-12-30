//! File types and the apps that open them, from the desktop's shared databases.

use crate::lang::{mark, tr};
use crate::loc;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

/// Most specific first.
pub fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![loc::data_home()];
    let list = std::env::var("XDG_DATA_DIRS").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(list.split(':').filter(|s| !s.is_empty()).map(PathBuf::from));
    dirs.push(loc::home().join(".local/share/flatpak/exports/share"));
    dirs.push("/var/lib/flatpak/exports/share".into());
    let mut seen = HashSet::new();
    dirs.retain(|d| seen.insert(d.clone()));
    dirs
}

// ── Types ──

struct Globs {
    /// file extension, without the dot → type, with its weight
    ext: HashMap<String, (u32, String)>,
    names: HashMap<String, String>,
}

static GLOBS: LazyLock<Globs> = LazyLock::new(|| {
    let mut g = Globs { ext: HashMap::new(), names: HashMap::new() };
    for d in data_dirs() {
        // 50:text/markdown:*.md
        for l in std::fs::read_to_string(d.join("mime/globs2")).unwrap_or_default().lines() {
            let mut p = l.splitn(4, ':');
            let (Some(w), Some(mime), Some(glob)) = (p.next().and_then(|w| w.parse::<u32>().ok()), p.next(), p.next()) else { continue };
            if let Some(ext) = glob.strip_prefix("*.").filter(|e| !e.contains(['*', '?', '['])) {
                let ext = ext.to_lowercase();
                if g.ext.get(&ext).is_none_or(|(have, _)| w > *have) {
                    g.ext.insert(ext, (w, mime.into()));
                }
            } else if !glob.contains(['*', '?', '[']) {
                g.names.entry(glob.to_lowercase()).or_insert_with(|| mime.into());
            }
        }
    }
    g
});

pub fn mime(name: &str, dir: bool) -> String {
    if dir {
        return "inode/directory".into();
    }
    let n = name.to_lowercase();
    if let Some(m) = GLOBS.names.get(&n) {
        return m.clone();
    }
    // the longest known ending: .tar.gz before .gz
    let mut at = 0;
    while let Some(i) = n[at..].find('.') {
        at += i + 1;
        if let Some((_, m)) = GLOBS.ext.get(&n[at..]) {
            return m.clone();
        }
    }
    let kind = kind(name, false);
    match kind.icon {
        "article" | "code" => "text/plain".into(),
        _ => "application/octet-stream".into(),
    }
}

/// How a file is drawn and what its type is called.
#[derive(Clone, Copy, PartialEq)]
pub struct Kind {
    pub icon: &'static str,
    pub label: &'static str,
}

pub fn kind(name: &str, dir: bool) -> Kind {
    let k = |icon, label| Kind { icon, label: tr(label) };
    if dir {
        return k("folder", mark("Folder"));
    }
    let lower = name.to_lowercase();
    match lower.as_str() {
        "makefile" | "dockerfile" | "cmakelists.txt" | "pkgbuild" | "justfile" => return k("code", mark("Build script")),
        "license" | "copying" | "readme" | "authors" => return k("article", mark("Text")),
        _ => {}
    }
    let ext = lower.rsplit_once('.').filter(|(b, _)| !b.is_empty()).map_or("", |(_, e)| e);
    match ext {
        "md" | "markdown" => k("markdown", mark("Markdown")),
        "txt" | "log" | "rst" | "org" | "nfo" => k("article", mark("Text")),
        "rs" | "c" | "h" | "cpp" | "hpp" | "cc" | "py" | "js" | "ts" | "jsx" | "tsx" | "go" | "java" | "kt" | "rb" | "lua" | "qml" | "html"
        | "css" | "scss" | "php" | "swift" | "zig" | "hs" | "nix" | "vue" | "sql" | "cs" | "r" | "ex" | "ml" | "patch" | "diff" => {
            k("code", mark("Source code"))
        }
        "json" | "toml" | "yaml" | "yml" | "xml" | "ini" | "conf" | "cfg" | "lock" | "env" | "desktop" | "service" => k("settings", mark("Configuration")),
        "sh" | "bash" | "zsh" | "fish" | "ps1" | "bat" => k("terminal", mark("Script")),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "avif" | "heic" | "tif" | "tiff" | "ico" | "jxl" | "raw" | "xcf" | "kra"
        | "psd" => k("image", mark("Image")),
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "mpg" | "mpeg" | "wmv" | "flv" | "ogv" => k("movie", mark("Video")),
        "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" | "aac" | "wma" | "mid" | "aiff" => k("music_note", mark("Audio")),
        "pdf" => k("picture_as_pdf", mark("PDF")),
        "doc" | "docx" | "odt" | "rtf" | "tex" | "epub" | "pages" => k("description", mark("Document")),
        "xls" | "xlsx" | "ods" | "csv" | "tsv" => k("table_chart", mark("Spreadsheet")),
        "ppt" | "pptx" | "odp" | "key" => k("slideshow", mark("Presentation")),
        "ttf" | "otf" | "woff" | "woff2" => k("font_download", mark("Font")),
        "iso" | "img" | "qcow2" | "vdi" => k("album", mark("Disk image")),
        "deb" | "rpm" | "appimage" | "flatpakref" | "flatpak" | "apk" | "exe" | "msi" => k("apps", mark("Program")),
        "so" | "o" | "a" | "bin" | "dll" => k("draft", mark("Binary")),
        _ if crate::ops::is_archive(&lower) => k("folder_zip", mark("Archive")),
        _ => k("draft", mark("File")),
    }
}

// ── Apps ──

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub icon: String,
    exec: String,
    terminal: bool,
    mimes: Vec<String>,
    /// shown to people: a hidden entry only shadows one with the same id
    shown: bool,
}

fn read_app(text: &str, id: &str) -> App {
    let lang = std::env::var("LC_MESSAGES").or_else(|_| std::env::var("LANG")).unwrap_or_default();
    let lang = lang.split('.').next().unwrap_or("");
    let short = lang.split('_').next().unwrap_or("");
    let mut e: HashMap<&str, &str> = HashMap::new();
    let mut inside = false;
    for l in text.lines().map(str::trim) {
        if l.starts_with('[') {
            inside = l == "[Desktop Entry]";
        } else if let Some((k, v)) = l.split_once('=').filter(|_| inside && !l.starts_with('#')) {
            e.entry(k.trim()).or_insert(v.trim());
        }
    }
    let get = |k: &str| e.get(k).copied().unwrap_or("").to_owned();
    let local = |l: &str| Some(get(&format!("Name[{l}]"))).filter(|n| !l.is_empty() && !n.is_empty());
    App {
        id: id.into(),
        name: local(lang).or_else(|| local(short)).unwrap_or_else(|| get("Name")),
        icon: get("Icon"),
        terminal: get("Terminal") == "true",
        mimes: get("MimeType").split(';').filter(|m| !m.is_empty()).map(str::to_owned).collect(),
        shown: get("Type") == "Application" && get("NoDisplay") != "true" && get("Hidden") != "true" && !get("Exec").is_empty(),
        exec: get("Exec"),
    }
}

fn scan(dir: &Path, prefix: &str, seen: &mut HashSet<String>, out: &mut Vec<App>, depth: u8) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
        if path.is_dir() {
            if depth < 4 {
                scan(&path, &format!("{prefix}{name}-"), seen, out, depth + 1);
            }
        } else if name.ends_with(".desktop") {
            let id = format!("{prefix}{name}");
            if seen.insert(id.clone()) {
                out.push(read_app(&std::fs::read_to_string(&path).unwrap_or_default(), &id));
            }
        }
    }
}

/// Every app people can start, by name.
pub fn all() -> Vec<App> {
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    for d in data_dirs() {
        scan(&d.join("applications"), "", &mut seen, &mut out, 0);
    }
    out.retain(|a| a.shown);
    out.sort_by(|a, b| crate::util::natural(&a.name, &b.name));
    out
}

/// The user's choices, then each data folder's.
fn mimeapps() -> impl Iterator<Item = String> {
    let files = std::iter::once(loc::config_home().join("mimeapps.list")).chain(data_dirs().into_iter().map(|d| d.join("applications/mimeapps.list")));
    files.filter_map(|f| std::fs::read_to_string(f).ok())
}

fn listed(text: &str, section: &str, mime: &str) -> Vec<String> {
    let mut inside = false;
    for l in text.lines().map(str::trim) {
        if l.starts_with('[') {
            inside = l == section;
        } else if let Some((k, v)) = l.split_once('=').filter(|_| inside) {
            if k.trim() == mime {
                return v.split(';').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect();
            }
        }
    }
    Vec::new()
}

/// Apps for a type, the default first.
pub fn for_mime(mime: &str, all: &[App]) -> Vec<App> {
    let mut ids: Vec<String> = Vec::new();
    // what isn't text or a picture itself may still be a kind of it
    let wider = (mime.starts_with("text/") && mime != "text/plain").then_some("text/plain");
    for m in [Some(mime), wider].into_iter().flatten() {
        let files: Vec<String> = mimeapps().collect();
        for section in ["[Default Applications]", "[Added Associations]"] {
            files.iter().for_each(|f| ids.extend(listed(f, section, m)));
        }
        ids.extend(all.iter().filter(|a| a.mimes.iter().any(|x| x == m)).map(|a| a.id.clone()));
        let removed: Vec<String> = files.iter().flat_map(|f| listed(f, "[Removed Associations]", m)).collect();
        ids.retain(|i| !removed.contains(i));
    }
    let mut seen = HashSet::new();
    ids.into_iter().filter(|i| seen.insert(i.clone())).filter_map(|i| all.iter().find(|a| a.id == i).cloned()).collect()
}

fn set_default_in(text: &str, id: &str, mime: &str) -> String {
    let line = format!("{mime}={id}");
    let (mut out, mut inside, mut done) = (Vec::new(), false, false);
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            if inside && !done {
                out.push(line.clone());
                done = true;
            }
            inside = t == "[Default Applications]";
        } else if inside && t.split_once('=').is_some_and(|(k, _)| k.trim() == mime) {
            if !done {
                out.push(line.clone());
                done = true;
            }
            continue;
        }
        out.push(l.to_owned());
    }
    if !done {
        if !inside {
            out.push("[Default Applications]".into());
        }
        out.push(line);
    }
    out.join("\n") + "\n"
}

pub fn set_default(id: &str, mime: &str) -> std::io::Result<()> {
    let file = loc::config_home().join("mimeapps.list");
    let text = match std::fs::read_to_string(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        r => r?,
    };
    std::fs::write(file, set_default_in(&text, id, mime))
}

/// The words of an Exec line, without their quotes.
pub fn split_exec(exec: &str) -> Vec<String> {
    let (mut words, mut word, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => (quoted, any) = (!quoted, true),
            '\\' if quoted => word.extend(chars.next()),
            ' ' | '\t' if !quoted => {
                if any || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                any = false;
            }
            c => word.push(c),
        }
    }
    if any || !word.is_empty() {
        words.push(word);
    }
    words
}

/// Exec as in the desktop entry specification: words, quotes and % codes. One command
/// for each file when the app takes one at a time.
fn commands(exec: &str, app: &App, files: &[PathBuf]) -> Vec<Vec<std::ffi::OsString>> {
    let words = split_exec(exec);
    let one = words.iter().any(|w| w == "%f" || w == "%u");
    let batches: Vec<&[PathBuf]> = if one && files.len() > 1 { files.chunks(1).collect() } else { vec![files] };
    batches
        .into_iter()
        .map(|files| {
            let mut out: Vec<std::ffi::OsString> = Vec::new();
            let mut given = false;
            for w in &words {
                match w.as_str() {
                    "%f" | "%F" => out.extend(files.iter().map(|f| f.clone().into_os_string())),
                    "%u" | "%U" => out.extend(files.iter().map(|f| loc::Loc::Local(f.clone()).uri().into())),
                    "%i" if !app.icon.is_empty() => out.extend(["--icon".into(), app.icon.clone().into()]),
                    "%c" => out.push(app.name.clone().into()),
                    "%i" | "%k" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => continue,
                    w => {
                        out.push(w.replace("%%", "%").into());
                        continue;
                    }
                }
                given |= w.len() == 2 && "fFuU".contains(&w[1..]);
            }
            if !given {
                out.extend(files.iter().map(|f| f.clone().into_os_string()));
            }
            out
        })
        .collect()
}

/// Start a program that outlives us, with nothing of ours attached.
pub fn start(command: &[std::ffi::OsString], dir: Option<&Path>) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    let Some((program, args)) = command.split_first() else { return Err(std::io::ErrorKind::NotFound.into()) };
    let mut c = Command::new(program);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
    // a script is for this window only: another one running it could open yet another, forever
    for v in ["XDG_ACTIVATION_TOKEN", "FLAMENCO_FILES_SCRIPT", "FLAMENCO_FILES_HEADLESS"] {
        c.env_remove(v);
    }
    if let Some(d) = dir {
        c.current_dir(d);
    }
    let mut child = c.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

pub fn launch(app: &App, files: &[PathBuf], terminal: &str) -> std::io::Result<()> {
    for mut c in commands(&app.exec, app, files) {
        if app.terminal {
            c.splice(0..0, [terminal.into(), "-e".into()]);
        }
        start(&c, files.first().and_then(|f| f.parent()))?;
    }
    Ok(())
}

pub fn open_terminal(terminal: &str, dir: &Path) -> std::io::Result<()> {
    let mut words = terminal.split_whitespace().map(std::ffi::OsString::from).collect::<Vec<_>>();
    if words.is_empty() {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let have = |n: &&str| std::env::split_paths(&path).any(|d| d.join(n).is_file());
        let known = ["kitty", "foot", "alacritty", "ghostty", "wezterm", "kgx", "konsole", "gnome-terminal", "xterm"];
        words.push(known.iter().find(|n| have(n)).ok_or(std::io::ErrorKind::NotFound)?.into());
    }
    // most start in their working folder; a few have to be told
    match Path::new(&words[0]).file_name().and_then(|n| n.to_str()).unwrap_or("") {
        "wezterm" => words.extend(["start".into(), "--cwd".into(), dir.into()]),
        "konsole" => words.extend(["--workdir".into(), dir.into()]),
        "gnome-terminal" | "kgx" | "ptyxis" => {
            let mut a = std::ffi::OsString::from("--working-directory=");
            a.push(dir);
            words.push(a);
        }
        "alacritty" => words.extend(["--working-directory".into(), dir.into()]),
        _ => {}
    }
    start(&words, Some(dir))
}

/// An app icon's file, from the icon themes.
pub fn icon_file(name: &str) -> Option<PathBuf> {
    if name.starts_with('/') {
        return Some(PathBuf::from(name)).filter(|p| p.is_file());
    }
    if name.is_empty() || name.contains('/') {
        return None;
    }
    let mut roots = vec![loc::home().join(".icons")];
    roots.extend(data_dirs().into_iter().map(|d| d.join("icons")));
    for root in &roots {
        for theme in ["hicolor", "breeze", "Papirus", "Adwaita"] {
            for size in ["scalable", "128x128", "256x256", "96x96", "64x64", "48x48", "64", "48", "512x512", "32x32", "32"] {
                for ext in ["svg", "png"] {
                    for p in [format!("{theme}/{size}/apps/{name}.{ext}"), format!("{theme}/apps/{size}/{name}.{ext}")] {
                        let p = root.join(p);
                        if p.is_file() {
                            return Some(p);
                        }
                    }
                }
            }
        }
    }
    data_dirs().iter().flat_map(|d| ["svg", "png"].map(|e| d.join(format!("pixmaps/{name}.{e}")))).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_lines() {
        let app = |exec: &str| App { name: "N".into(), exec: exec.into(), ..Default::default() };
        let run = |exec: &str, files: &[&str]| {
            let files: Vec<_> = files.iter().map(PathBuf::from).collect();
            commands(exec, &app(exec), &files).into_iter().map(|c| c.join(" ".as_ref()).into_string().unwrap()).collect::<Vec<_>>()
        };
        assert_eq!(run("a --x %U", &["/a b", "/c"]), ["a --x file:///a%20b file:///c"]);
        assert_eq!(run("a %f", &["/1", "/2"]), ["a /1", "a /2"]);
        assert_eq!(run("\"/opt/my app/x\" %i 100%%", &["/1"]), ["/opt/my app/x 100% /1"]);
    }

    #[test]
    fn default_apps() {
        let t = "[Default Applications]\na/b=old.desktop\nc/d=x\n\n[Added Associations]\na/b=z\n";
        let n = set_default_in(t, "new.desktop", "a/b");
        assert_eq!(n, "[Default Applications]\na/b=new.desktop\nc/d=x\n\n[Added Associations]\na/b=z\n");
        assert_eq!(listed(&set_default_in(t, "n", "e/f"), "[Default Applications]", "e/f"), ["n"]);
        assert_eq!(set_default_in("", "n", "e/f"), "[Default Applications]\ne/f=n\n");
    }
}
