//! Where things are: a folder on this computer, or on a Samba server.

use crate::lang::tr;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Loc {
    Local(PathBuf),
    /// A volume on Other Locations, before it has a mount point.
    Device(String),
    /// No host: the network page. No share: a server's list of shares.
    /// `path` has no leading or trailing slash.
    Smb { host: String, share: String, path: String },
    /// What was opened lately, in any app.
    Recent,
    /// What was given a star here.
    Starred,
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from)
}

fn xdg(var: &str, default: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(default))
}
pub fn config_home() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config")
}
pub fn data_home() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share")
}
pub fn state_home() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state")
}
pub fn cache_home() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache")
}

pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    for b in bytes {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => out.push(*b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn decode(s: &str) -> Vec<u8> {
    let raw = s.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < raw.len() {
        let code = raw.get(i + 1..i + 3).filter(|_| raw[i] == b'%').and_then(|h| std::str::from_utf8(h).ok());
        match code.filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit())).and_then(|h| u8::from_str_radix(h, 16).ok()) {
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
    out
}

/// `/a/./b/../c` → `/a/c`, without asking the disk
fn clean(p: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    for c in p.components() {
        match c {
            Component::Normal(n) => out.push(n),
            Component::ParentDir => {
                out.pop();
            }
            _ => {}
        }
    }
    out
}

impl Loc {
    pub fn network() -> Self {
        Self::Smb { host: String::new(), share: String::new(), path: String::new() }
    }

    pub fn server(host: &str) -> Self {
        Self::Smb { host: host.to_lowercase(), share: String::new(), path: String::new() }
    }

    fn smb(rest: &str, decoded: bool) -> Self {
        let text = if decoded { rest.to_owned() } else { String::from_utf8_lossy(&decode(rest)).into_owned() };
        let mut parts: Vec<&str> = Vec::new();
        for p in text.split('/') {
            match p {
                "" | "." => {}
                // never above the server
                ".." if parts.len() > 1 => {
                    parts.pop();
                }
                ".." => {}
                p => parts.push(p),
            }
        }
        // user names and passwords don't belong in an address
        let host = parts.first().map_or("", |h| h.rsplit('@').next().unwrap_or(h)).to_lowercase();
        Self::Smb {
            host,
            share: parts.get(1).copied().unwrap_or_default().to_owned(),
            path: parts.get(2..).unwrap_or_default().join("/"),
        }
    }

    /// From an address or path as typed, dropped or given on the command line.
    pub fn parse(text: &str, base: Option<&Loc>) -> Option<Self> {
        let t = text.trim();
        if t.is_empty() {
            return None;
        }
        if t.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("smb://")) {
            return Some(Self::smb(&t[6..], false));
        }
        match t {
            "recent:" | "recent:///" => return Some(Self::Recent),
            "starred:" | "starred:///" => return Some(Self::Starred),
            _ => {}
        }
        if let Some(rest) = t.strip_prefix("\\\\") {
            return Some(Self::smb(&rest.replace('\\', "/"), true));
        }
        if let Some(rest) = t.strip_prefix("file://") {
            let path = &rest[rest.find('/')?..];
            return Some(Self::Local(clean(Path::new(OsStr::from_bytes(&decode(path))))));
        }
        if t.split_once("://").is_some_and(|(s, _)| s.bytes().all(|b| b.is_ascii_alphanumeric())) {
            return None;
        }
        if t == "~" || t.starts_with("~/") {
            return Some(Self::Local(clean(&home().join(t[1..].trim_start_matches('/')))));
        }
        if t.starts_with('/') {
            return Some(Self::Local(clean(Path::new(t))));
        }
        match base? {
            Self::Device(_) | Self::Recent | Self::Starred => None,
            Self::Local(b) => Some(Self::Local(clean(&b.join(t)))),
            Self::Smb { host, share, path } => Some(Self::smb(&format!("{host}/{share}/{path}/{t}"), true)),
        }
    }

    pub fn uri(&self) -> String {
        match self {
            Self::Local(p) => format!("file://{}", encode(p.as_os_str().as_bytes())),
            Self::Smb { host, share, path } => {
                let tail = [share, path].into_iter().filter(|s| !s.is_empty()).map(|s| encode(s.as_bytes())).collect::<Vec<_>>();
                format!("smb://{host}/{}", tail.join("/"))
            }
            Self::Device(id) => format!("volume:///{}",encode(id.as_bytes())),
            Self::Recent => "recent:///".into(),
            Self::Starred => "starred:///".into(),
        }
    }

    /// As people write it.
    pub fn text(&self) -> String {
        match self {
            Self::Local(p) => p.to_string_lossy().into_owned(),
            Self::Smb { host, share, path } => {
                let parts: Vec<&str> = [host, share, path].into_iter().map(|s| s.as_str()).filter(|s| !s.is_empty()).collect();
                format!("smb://{}", parts.join("/"))
            }
            Self::Device(_) | Self::Recent | Self::Starred => self.uri(),
        }
    }

    pub fn local(&self) -> Option<&Path> {
        match self {
            Self::Local(p) => Some(p),
            _ => None,
        }
    }

    pub fn is_network(&self) -> bool {
        matches!(self, Self::Smb { host, .. } if host.is_empty())
    }

    /// Inside a share or on this computer: somewhere files can be put.
    pub fn holds_files(&self) -> bool {
        match self {
            Self::Local(_) => true,
            Self::Smb { share, .. } => !share.is_empty(),
            Self::Device(_) | Self::Recent | Self::Starred => false,
        }
    }

    /// Not a folder: a list of files that are elsewhere.
    pub fn is_list(&self) -> bool {
        matches!(self, Self::Recent | Self::Starred)
    }

    /// The top of a share, which can't be renamed or deleted.
    pub fn is_root(&self) -> bool {
        match self {
            Self::Local(p) => p.parent().is_none(),
            Self::Smb { path, .. } => path.is_empty(),
            Self::Device(_) | Self::Recent | Self::Starred => true,
        }
    }

    pub fn name(&self) -> String {
        match self {
            Self::Local(p) if *p == home() => tr("Home").into(),
            Self::Local(p) if *p == trash_files() => tr("Trash").into(),
            Self::Local(p) => p.file_name().map_or_else(|| tr("File system").into(), |n| n.to_string_lossy().into_owned()),
            Self::Smb { host, share, path } => {
                if let Some(last) = path.rsplit('/').next().filter(|s| !s.is_empty()) {
                    last.into()
                } else if !share.is_empty() {
                    share.clone()
                } else if !host.is_empty() {
                    host.clone()
                } else {
                    tr("Other Locations").into()
                }
            }
            Self::Device(id) => id.clone(),
            Self::Recent => tr("Recent").into(),
            Self::Starred => tr("Starred").into(),
        }
    }

    /// The real name on disk, also for Home.
    pub fn file_name(&self) -> String {
        match self {
            Self::Local(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            _ => self.name(),
        }
    }

    pub fn parent(&self) -> Option<Self> {
        match self {
            Self::Device(_) | Self::Recent | Self::Starred => None,
            Self::Local(p) => p.parent().map(|p| Self::Local(p.to_owned())),
            Self::Smb { host, share, path } => {
                let (share, path) = match (share.is_empty(), path.rsplit_once('/')) {
                    (true, _) if host.is_empty() => return None,
                    (true, _) => return Some(Self::network()),
                    (_, Some((up, _))) => (share.clone(), up.to_owned()),
                    (_, None) if path.is_empty() => Default::default(),
                    (_, None) => (share.clone(), String::new()),
                };
                Some(Self::Smb { host: host.clone(), share, path })
            }
        }
    }

    /// `name` must be one name, not a path.
    pub fn join(&self, name: &str) -> Self {
        match self {
            Self::Device(_) | Self::Recent | Self::Starred => self.clone(),
            Self::Local(p) => Self::Local(p.join(name)),
            Self::Smb { host, share, .. } if host.is_empty() || share.is_empty() => {
                let (host, share) = if host.is_empty() { (name, "") } else { (host.as_str(), name) };
                Self::Smb { host: host.into(), share: share.into(), path: String::new() }
            }
            Self::Smb { host, share, path } => {
                let path = if path.is_empty() { name.into() } else { format!("{path}/{name}") };
                Self::Smb { host: host.clone(), share: share.clone(), path }
            }
        }
    }

    pub fn starts_with(&self, base: &Loc) -> bool {
        let mut at = Some(self.clone());
        while let Some(l) = at {
            if l == *base {
                return true;
            }
            at = l.parent();
        }
        false
    }

    /// Every step from the start to here. Paths under home start at Home.
    pub fn crumbs(&self) -> Vec<Loc> {
        let stop = Self::Local(home());
        let mut out = vec![self.clone()];
        while *out.last().unwrap() != stop && *out.last().unwrap() != Self::Local(trash_files()) {
            match out.last().unwrap().parent() {
                Some(p) => out.push(p),
                None => break,
            }
        }
        out.reverse();
        out
    }
}

pub fn trash_files() -> PathBuf {
    data_home().join("Trash/files")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let p = |s: &str| Loc::parse(s, None).unwrap();
        assert_eq!(p("file:///a%20b/%C3%A9.md"), Loc::Local("/a b/é.md".into()));
        assert_eq!(p("/x/../y/100%.txt"), Loc::Local("/y/100%.txt".into()));
        let s = p("smb://me:pw@NAS/Media/a%20b/");
        assert_eq!(s, Loc::Smb { host: "nas".into(), share: "Media".into(), path: "a b".into() });
        assert_eq!(s.uri(), "smb://nas/Media/a%20b");
        assert_eq!(p("\\\\nas\\Media\\a b"), s);
        assert_eq!(p(&s.uri()), s);
        assert_eq!(p("smb://nas/a/../../../b"), p("smb://nas/b"));
        assert_eq!(Loc::parse("c d", Some(&s)).unwrap(), s.join("c d"));
        assert_eq!(Loc::parse("https://x.y/z", None), None);
        for l in [Loc::Recent, Loc::Starred] {
            assert_eq!(p(&l.uri()), l);
            assert!(!l.holds_files() && l.parent().is_none() && l.crumbs() == [l]);
        }
        assert_eq!(p("file:///a%+1.txt"), Loc::Local("/a%+1.txt".into()));
    }

    #[test]
    fn walking_up() {
        let s = Loc::parse("smb://nas/m/a/b", None).unwrap();
        let names: Vec<_> = s.crumbs().iter().map(Loc::name).collect();
        assert_eq!(names, ["Other Locations", "nas", "m", "a", "b"]);
        assert!(s.starts_with(&Loc::parse("smb://nas/m/a", None).unwrap()));
        assert!(!s.starts_with(&Loc::parse("smb://nas/m/ab", None).unwrap()));
        assert_eq!(Loc::network().join("nas").join("m").join("a").join("b"), s);
    }
}
