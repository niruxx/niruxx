//! The sidebar's contents: standard folders, bookmarks shared with GTK apps, drives,
//! and servers found on the network.

use crate::lang::tr;
use crate::loc::{self, Loc};
use crate::trf;
use crate::util;
use crate::vfs::{self, Entry};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub loc: Loc,
    pub icon: &'static str,
}

/// Home and the folders in user-dirs.dirs, those that exist.
pub fn standard() -> Vec<Place> {
    let home = loc::home();
    let mut out = vec![Place { name: tr("Home").into(), loc: Loc::Local(home.clone()), icon: "home" }];
    let text = std::fs::read_to_string(loc::config_home().join("user-dirs.dirs")).unwrap_or_default();
    for (key, default, icon) in [
        ("DESKTOP", "Desktop", "desktop_windows"),
        ("DOCUMENTS", "Documents", "article"),
        ("DOWNLOAD", "Downloads", "download"),
        ("PICTURES", "Pictures", "image"),
        ("MUSIC", "Music", "music_note"),
        ("VIDEOS", "Videos", "movie"),
    ] {
        let own = text.lines().find_map(|l| {
            let v = l.trim().strip_prefix("XDG_")?.strip_prefix(key)?.strip_prefix("_DIR=")?.trim_matches('"');
            Some(v.strip_prefix("$HOME").map_or_else(|| PathBuf::from(v), |r| home.join(r.trim_start_matches('/'))))
        });
        let p = own.unwrap_or_else(|| home.join(default));
        if p != home && p.is_dir() {
            out.push(Place { name: Loc::Local(p.clone()).file_name(), loc: Loc::Local(p), icon });
        }
    }
    out
}

pub fn icon_for(loc: &Loc, standard: &[Place]) -> &'static str {
    if let Some(p) = standard.iter().find(|p| p.loc == *loc) {
        return p.icon;
    }
    match loc {
        Loc::Local(p) if *p == loc::trash_files() => "delete",
        Loc::Local(p) if p.parent().is_none() => "hard_drive",
        Loc::Local(p) if *p == loc::home().join("Templates") => "note_stack",
        Loc::Local(p) if *p == loc::home().join("Public") => "folder_shared",
        Loc::Local(_) => "folder",
        Loc::Device(_) => "hard_drive",
        Loc::Recent => "history",
        Loc::Starred => "star",
        Loc::Smb { host, .. } if host.is_empty() => "lan",
        Loc::Smb { share, .. } if share.is_empty() => "dns",
        Loc::Smb { path, .. } if path.is_empty() => "folder_shared",
        _ => "folder",
    }
}

// ── Bookmarks ──

pub fn bookmarks_file() -> PathBuf {
    loc::config_home().join("gtk-3.0/bookmarks")
}

pub fn bookmarks(standard: &[Place]) -> Vec<Place> {
    let text = std::fs::read_to_string(bookmarks_file()).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let (uri, label) = l.trim().split_once(' ').unwrap_or((l.trim(), ""));
            let at = Loc::parse(uri, None).filter(|_| uri.contains("://"))?;
            let name = if label.trim().is_empty() { at.file_name() } else { label.trim().into() };
            Some(Place { name, icon: icon_for(&at, standard), loc: at })
        })
        .collect()
}

/// Add or remove one line, leaving the others (also ones we can't show) as they are.
pub fn set_bookmark(at: &Loc, on: bool) -> std::io::Result<()> {
    let file = bookmarks_file();
    let text = match std::fs::read_to_string(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        r => r?,
    };
    let is = |l: &&str| Loc::parse(l.split(' ').next().unwrap_or(""), None).as_ref() == Some(at);
    let mut lines: Vec<&str> = text.lines().filter(|l| !l.is_empty() && !is(l)).collect();
    let uri = at.uri();
    if on {
        lines.push(&uri);
    }
    std::fs::create_dir_all(file.parent().expect("has a folder"))?;
    // it may be a link into someone's dotfiles, so write through it
    std::fs::write(file, lines.join("\n") + "\n")
}

// ── Recent files, shared with GTK apps ──

pub fn recent_file() -> PathBuf {
    loc::data_home().join("recently-used.xbel")
}

/// Each file with when it was last opened, and its place in the text.
fn read_recent(text: &str) -> Vec<(Loc, i64, std::ops::Range<usize>)> {
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let Ok(doc) = roxmltree::Document::parse_with_options(text, options) else { return Vec::new() };
    let read = |n: roxmltree::Node| {
        let uri = n.attribute("href")?;
        let at = Loc::parse(uri, None).filter(|_| uri.contains("://"))?;
        let when = ["visited", "modified", "added"].iter().filter_map(|a| util::stamp(n.attribute(*a)?)).max()?;
        Some((at, when, n.range()))
    };
    doc.descendants().filter(|n| n.has_tag_name("bookmark")).filter_map(read).collect()
}

/// Files opened lately that are still there, newest first. Ones on servers are left
/// out: asking about them would mean connecting.
pub fn recent() -> Vec<Entry> {
    let text = std::fs::read_to_string(recent_file()).unwrap_or_default();
    let mut list = read_recent(&text);
    list.sort_by_key(|r| std::cmp::Reverse(r.1));
    let mut seen = HashSet::new();
    list.into_iter()
        .filter_map(|(at, when, _)| {
            let e = vfs::entry(at.local()?).filter(|e| !e.dir)?;
            seen.insert(at).then_some(Entry { accessed: when, ..e })
        })
        .take(300)
        .collect()
}

fn without_recent(text: &str, gone: &[Loc]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (l, _, range) in read_recent(text) {
        if gone.contains(&l) {
            // the space before it goes along
            out.push_str(text[at..range.start].trim_end_matches([' ', '\t']).trim_end_matches('\n'));
            at = range.end;
        }
    }
    out + &text[at..]
}

/// Take files off the list. The files themselves stay.
pub fn forget_recent(gone: &[Loc]) -> std::io::Result<()> {
    let file = recent_file();
    let text = std::fs::read_to_string(&file)?;
    replace_private(&file, &without_recent(&text, gone))
}

/// Never half-written, and only readable by the user.
fn replace_private(file: &Path, text: &str) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    // it may be a link to somewhere else
    let file = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_owned());
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new("/")))?;
    let mut name = file.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.part", std::process::id()));
    let part = file.with_file_name(name);
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&part)?;
    f.write_all(text.as_bytes())?;
    std::fs::rename(&part, &file)
}

// ── Stars ──

/// One address on each line. Folders end in a slash.
pub fn stars_file() -> PathBuf {
    loc::data_home().join("flamenco-files/starred")
}

/// What has a star, and if it's a folder, oldest first.
pub fn stars() -> Vec<(Loc, bool)> {
    let text = std::fs::read_to_string(stars_file()).unwrap_or_default();
    let mut out: Vec<(Loc, bool)> = Vec::new();
    for l in text.lines().map(str::trim).filter(|l| l.contains("://")) {
        if let Some(at) = Loc::parse(l, None).filter(|at| !out.iter().any(|o| o.0 == *at)) {
            out.push((at, l.ends_with('/')));
        }
    }
    out
}

/// Read, change, write: another window may have changed them too.
pub fn change_stars(change: impl FnOnce(&mut Vec<(Loc, bool)>)) -> std::io::Result<Vec<(Loc, bool)>> {
    let before = stars();
    let mut list = before.clone();
    change(&mut list);
    if list != before {
        let text: String = list.iter().map(|(at, dir)| at.uri().trim_end_matches('/').to_owned() + if *dir { "/\n" } else { "\n" }).collect();
        replace_private(&stars_file(), &text)?;
    }
    Ok(list)
}

/// Something moved: its star, and those on things inside it, go along.
pub fn stars_follow(list: &mut [(Loc, bool)], was: &Loc, now: &Loc) {
    for (at, _) in list {
        if at.starts_with(was) {
            let mut names = Vec::new();
            let mut up = at.clone();
            while up != *was {
                names.push(up.file_name());
                up = up.parent().expect("below `was`");
            }
            *at = names.iter().rev().fold(now.clone(), |l, n| l.join(n));
        }
    }
}

/// Those that are there now. Drives that aren't plugged in keep their stars.
pub fn starred() -> Vec<Entry> {
    stars()
        .into_iter()
        .filter_map(|(at, dir)| match at.local() {
            Some(p) => vfs::entry(p),
            None => Some(Entry::bare(at, dir)),
        })
        .collect()
}

// ── Drives ──

#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub name: String,
    pub device: String,
    /// where it's mounted, if it is
    pub path: Option<PathBuf>,
    pub removable: bool,
    pub locked: bool,
    /// bytes free and in total
    pub space: Option<(u64, u64)>,
}

impl Drive {
    pub fn sidebar(&self) -> bool {
        self.device.is_empty()
            || self.device.contains("://")
            || self.path.as_ref().is_none_or(|m| ["/run/media", "/media", "/mnt"].iter().any(|p| m.starts_with(p)))
    }

    pub fn ejectable(&self) -> bool {
        self.sidebar() && self.device.starts_with("/dev/") && self.path.is_some()
    }

    pub fn location(&self) -> Loc {
        self.path.clone().map(Loc::Local).unwrap_or_else(|| Loc::Device(self.device.clone()))
    }
}

pub fn drives() -> Vec<Drive> {
    let mut out = vec![Drive {
        name: tr("File system").into(),
        device: String::new(),
        path: Some("/".into()),
        removable: false,
        locked: false,
        space: vfs::local_space(Path::new("/")),
    }];
    let json = Command::new("lsblk")
        .args(["--json", "-o", "NAME,PATH,LABEL,SIZE,FSTYPE,MOUNTPOINTS,RM,HOTPLUG,TYPE"])
        .stderr(Stdio::null())
        .output()
        .ok()
        .and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok());
    if let Some(list) = json.as_ref().and_then(|j| j["blockdevices"].as_array()) {
        walk(list, false, &mut out);
    }
    remote_drives(&mut out);
    out
}

fn walk(list: &[Value], parent_removable: bool, out: &mut Vec<Drive>) {
    for d in list {
        let removable = parent_removable || d["rm"] == true || d["hotplug"] == true;
        if let Some(c) = d["children"].as_array() {
            walk(c, removable, out);
        }
        let fs = d["fstype"].as_str().unwrap_or("");
        let locked = fs == "crypto_LUKS";
        if locked && d["children"].as_array().is_some_and(|c| !c.is_empty()) {
            continue;
        }
        if matches!(fs, "" | "swap" | "LVM2_member" | "linux_raid_member") {
            continue;
        }
        let mount = d["mountpoints"].as_array().and_then(|m| m.iter().find_map(|m| m.as_str().filter(|s| !s.is_empty())));
        if mount == Some("/") {
            continue;
        }
        if mount.is_none() && !removable && !locked && d["type"] != "crypt" && d["type"] != "part" {
            continue;
        }
        let label = d["label"].as_str().filter(|l| !l.is_empty());
        out.push(Drive {
            name: label.map_or_else(|| trf!("{size} drive", size = d["size"].as_str().unwrap_or("")).trim().to_owned(), str::to_owned),
            device: d["path"].as_str().unwrap_or("").into(),
            path: mount.map(PathBuf::from),
            removable,
            locked,
            space: mount.and_then(|m| vfs::local_space(Path::new(m))),
        });
    }
}

fn udisks(args: &[&str]) -> Result<String, String> {
    let o =
        Command::new("udisksctl").env("LC_ALL", "C").args(args).arg("--no-user-interaction").stdin(Stdio::null()).output().map_err(|e| {
            match e.kind() {
                std::io::ErrorKind::NotFound => tr("udisks2 isn't installed").to_owned(),
                _ => e.to_string(),
            }
        })?;
    if o.status.success() {
        return Ok(String::from_utf8_lossy(&o.stdout).trim().to_owned());
    }
    let e = String::from_utf8_lossy(&o.stderr);
    let last = e.trim().lines().last().unwrap_or("");
    Err(last.rsplit_once(": ").map_or(last, |(_, m)| m).to_owned())
}

pub fn mount(device: &str) -> Result<PathBuf, String> {
    // "Mounted /dev/sdb1 at /run/media/me/STICK"
    let said = udisks(&["mount", "-b", device]).map_err(|e| trf!("Couldn't mount the drive: {e}", e))?;
    let at = said.split_once(" at ").map(|(_, p)| p.trim_end_matches('.'));
    at.map(PathBuf::from).ok_or_else(|| tr("The drive is mounted, but udisks didn't say where").into())
}

pub fn eject(device: &str, power_off: bool) -> Result<String, String> {
    udisks(&["unmount", "-b", device]).map_err(|e| trf!("Couldn't unmount the drive. Is a file on it still open? ({e})", e))?;
    if power_off {
        udisks(&["power-off", "-b", device]).map_err(|e| trf!("Unmounted, but couldn't power the drive off: {e}", e))?;
        return Ok(tr("It's safe to unplug the drive now").into());
    }
    Ok(tr("Unmounted the drive").into())
}

pub fn edit_bookmark(at: &Loc, label: Option<&str>, before: Option<&Loc>) -> std::io::Result<()> {
    let file = bookmarks_file();
    let text = match std::fs::read_to_string(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        r => r?,
    };
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(file, edited(&text, at, label, before))
}

fn edited(text: &str, at: &Loc, label: Option<&str>, before: Option<&Loc>) -> String {
    let mut lines: Vec<_> = text.lines().map(str::to_owned).collect();
    let index = |lines: &[String], target: &Loc| {
        lines.iter().position(|s| Loc::parse(s.split_whitespace().next().unwrap_or(""), None).as_ref() == Some(target))
    };
    let old = index(&lines, at);
    let mut line = old.map_or_else(|| at.uri(), |i| lines.remove(i));
    let pos = if let Some(label) = label {
        line = at.uri();
        if !label.trim().is_empty() {
            line.push(' ');
            line.push_str(&label.trim().replace(['\n', '\r'], " "));
        }
        old.unwrap_or(lines.len())
    } else if before == Some(at) {
        old.unwrap_or(lines.len())
    } else {
        before.and_then(|b| index(&lines, b)).unwrap_or(lines.len())
    };
    lines.insert(pos, line);
    lines.join("\n") + "\n"
}

pub fn remote_uri(address: &str) -> Option<String> {
    let (scheme, rest) = address.split_once("://")?;
    let scheme = match scheme {
        "webdav" => "dav",
        "webdavs" => "davs",
        "sftp" | "ftp" | "ftps" | "dav" | "davs" | "mtp" | "gphoto2" | "google-drive" | "onedrive" | "afc" => scheme,
        _ => return None,
    };
    Some(format!("{scheme}://{rest}"))
}

fn gio() -> Command {
    let mut c = Command::new("python3");
    c.args(["-I", "-c", include_str!("gvfs.py")]);
    c
}

pub fn connect_remote(uri: &str, user: &str, password: &str, remember: bool) -> Result<PathBuf, String> {
    let mut child = gio().arg(uri).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    serde_json::to_writer(child.stdin.take().unwrap(), &(user, password, remember)).map_err(|e| e.to_string())?;
    let result = child.wait_with_output().map_err(|e| e.to_string())?;
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr).trim().to_owned());
    }
    serde_json::from_slice(&result.stdout).map_err(|e| e.to_string())
}

fn remote_drives(out: &mut Vec<Drive>) {
    type Devices = BTreeMap<String, (String, Option<PathBuf>)>;
    if let Some(devices) = gio().output().ok().and_then(|o| serde_json::from_slice::<Devices>(&o.stdout).ok()) {
        for (device, (name, path)) in devices {
            let space = path.as_deref().and_then(vfs::local_space);
            out.push(Drive { device, name, path, space, removable: false, locked: false });
        }
    }
    for line in std::fs::read_to_string("/proc/self/mounts").unwrap_or_default().lines() {
        let mut fields = line.split_whitespace();
        if let (Some(name), Some(at), Some("fuse.rclone")) = (fields.next(), fields.next(), fields.next()) {
            let path = PathBuf::from(at.replace("\\040", " ").replace("\\134", "\\"));
            out.push(Drive {
                name: name.replace("\\040", " "),
                device: String::new(),
                space: vfs::local_space(&path),
                path: Some(path),
                removable: false,
                locked: false,
            });
        }
    }
}

pub fn unlock(device: &str, password: &str) -> Result<PathBuf, String> {
    let mut child = Command::new("udisksctl")
        .env("LC_ALL", "C")
        .args(["unlock", "-b", device, "--key-file", "/dev/stdin", "--no-user-interaction"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    child.stdin.take().unwrap().write_all(password.as_bytes()).map_err(|e| e.to_string())?;
    let result = child.wait_with_output().map_err(|e| e.to_string())?;
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr).trim().to_owned());
    }
    let text = String::from_utf8_lossy(&result.stdout);
    let mapped = text.split_whitespace().rev().find(|s| s.starts_with("/dev/") && *s != device).ok_or_else(|| text.to_string())?;
    mount(mapped.trim_end_matches('.'))
}

// ── Network ──

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub name: String,
    pub host: String,
}

/// Listen for servers that announce themselves (Bonjour / Avahi), for as long as the app runs.
pub fn discover(tell: impl Fn(Vec<Found>) + Send + 'static) {
    std::thread::spawn(move || {
        let Ok(daemon) = mdns_sd::ServiceDaemon::new() else { return };
        let Ok(events) = daemon.browse("_smb._tcp.local.") else { return };
        let mut found = BTreeMap::new();
        while let Ok(e) = events.recv() {
            match e {
                mdns_sd::ServiceEvent::ServiceResolved(s) => {
                    let host = s.get_hostname().trim_end_matches('.').to_lowercase();
                    let mut v4: Vec<_> = s.get_addresses_v4().into_iter().collect();
                    v4.sort();
                    if let Some(ip) = v4.first() {
                        // names under .local often don't resolve without extra setup
                        vfs::remember_address(&host, &ip.to_string());
                    }
                    let name = mdns_sd::instance_name_unescaped(&s.fullname).to_string();
                    found.insert(s.fullname.clone(), Found { name, host });
                }
                mdns_sd::ServiceEvent::ServiceRemoved(_, full) => {
                    found.remove(&full);
                }
                _ => continue,
            }
            tell(found.values().cloned().collect());
        }
    });
}

// ── Passwords, in the desktop's keyring ──

pub fn keyring_store(host: &str, user: &str, password: &str) -> bool {
    let child = Command::new("secret-tool")
        .args(["store", "--label", &format!("Files: {user} on {host}"), "service", "flamenco-files", "host", host, "user", user])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut c) = child else { return false };
    // on stdin, so it's never in a process list; closing it ends the password
    let sent = c.stdin.take().is_some_and(|mut i| i.write_all(password.as_bytes()).is_ok());
    c.wait().is_ok_and(|s| s.success()) && sent
}

pub fn keyring_find(host: &str, user: &str) -> Option<String> {
    let o = Command::new("secret-tool")
        .args(["lookup", "service", "flamenco-files", "host", host, "user", user])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    String::from_utf8(o.stdout).ok().map(|s| s.trim_end_matches('\n').to_owned()).filter(|s| !s.is_empty())
}

pub fn keyring_clear(host: &str, user: &str) {
    let _ = Command::new("secret-tool")
        .args(["clear", "service", "flamenco-files", "host", host, "user", user])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locked_volume() {
        let mut out = Vec::new();
        walk(&[serde_json::json!({"path":"/dev/test","fstype":"crypto_LUKS","type":"part","label":"Vault"})], false, &mut out);
        assert!(out[0].locked);
        assert_eq!(out[0].location(), Loc::Device("/dev/test".into()));
        assert_eq!(remote_uri("webdavs://host/x").unwrap(), "davs://host/x");
        assert!(remote_uri("file:///etc").is_none());
    }

    #[test]
    fn bookmark_edits_keep_labels_and_unknown_lines() {
        let a = Loc::Local("/one".into());
        let b = Loc::Local("/two".into());
        let text = "file:///one First\nother://opaque Custom\nfile:///two Second\n";
        let moved = edited(text, &b, None, Some(&a));
        assert_eq!(moved, "file:///two Second\nfile:///one First\nother://opaque Custom\n");
        assert_eq!(edited(&moved, &a, Some("A\nB"), None), "file:///two Second\nfile:///one A B\nother://opaque Custom\n");
    }

    #[test]
    fn drives_from_lsblk() {
        let j: Value = serde_json::from_str(
            r#"[{"path":"/dev/sda","rm":true,"type":"disk","children":[
                {"path":"/dev/sda1","label":"STICK","fstype":"vfat","mountpoints":["/run/media/me/STICK"],"type":"part"},
                {"path":"/dev/sda2","size":"4G","fstype":"ext4","mountpoints":[null],"type":"part"}]},
               {"path":"/dev/nvme0n1","children":[{"path":"/dev/nvme0n1p1","fstype":"btrfs","mountpoints":["/home"],"type":"part"},
                {"path":"/dev/nvme0n1p2","fstype":"swap","mountpoints":["[SWAP]"],"type":"part"}]}]"#,
        )
        .unwrap();
        let mut out = Vec::new();
        walk(j.as_array().unwrap(), false, &mut out);
        let names: Vec<_> = out.iter().map(|d| (d.name.as_str(), d.removable, d.path.is_some())).collect();
        assert_eq!(names.len(), 3);
        assert_eq!(&names[..2], &[("STICK", true, true), ("4G drive", true, false)]);
        assert!(!out[2].sidebar());
        assert!(!out[2].ejectable());
    }
}

#[cfg(test)]
mod list_tests {
    use super::*;

    const XBEL: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE xbel>
<xbel version="1.0" xmlns:mime="http://www.freedesktop.org/standards/shared-mime-info">
  <bookmark href="file:///a%20b.txt" added="2026-01-02T03:04:05Z" modified="2026-01-02T03:04:05Z" visited="2026-02-02T03:04:05.123456Z">
    <info><metadata owner="http://freedesktop.org"><mime:mime-type type="text/plain"/></metadata></info>
  </bookmark>
  <bookmark href="file:///c&amp;d.txt" added="2026-03-02T00:00:00Z" modified="2026-03-02T00:00:00Z" visited="1969-12-31T23:59:59Z"/>
</xbel>
"#;

    #[test]
    fn recent_list() {
        let l = read_recent(XBEL);
        assert_eq!(l.len(), 2);
        assert_eq!((&l[0].0, l[0].1), (&Loc::Local("/a b.txt".into()), 1770001445));
        assert_eq!(l[1].1, 1772409600, "a visit before 1970 means never");
        let left = without_recent(XBEL, &[l[0].0.clone()]);
        assert!(left.contains("c&amp;d.txt") && !left.contains("mime-type"));
        assert_eq!(read_recent(&left).len(), 1);
        assert_eq!(without_recent(XBEL, &[]), XBEL);
        assert!(read_recent("<broken").is_empty());
    }

    #[test]
    fn stars_move_along() {
        let l = |s: &str| Loc::Local(s.into());
        let mut s = vec![(l("/a/b"), true), (l("/a/b/c/d"), false), (l("/a/bc"), false)];
        stars_follow(&mut s, &l("/a/b"), &l("/x/y"));
        assert_eq!(s, [(l("/x/y"), true), (l("/x/y/c/d"), false), (l("/a/bc"), false)]);
    }
}
