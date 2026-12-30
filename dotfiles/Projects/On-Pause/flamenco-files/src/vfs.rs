//! One set of file operations for this computer and Samba servers.
//! Everything here blocks, so it runs on worker threads.

use crate::lang::tr;
use crate::trf;
use crate::loc::Loc;
use smb2::{ClientConfig, ErrorKind, FileTimes, RenameOptions, SmbClient, Tree};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq)]
pub enum Fail {
    /// the server wants a (different) name and password
    Auth(String),
    Exists,
    NotFound,
    Cancelled,
    Other(String),
}
pub type Res<T> = Result<T, Fail>;

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Fail::Auth(h) => write!(f, "{}", trf!("{h} needs you to sign in", h)),
            Fail::Exists => write!(f, "{}", tr("that name is already taken")),
            Fail::NotFound => write!(f, "{}", tr("it isn't there any more")),
            Fail::Cancelled => write!(f, "{}", tr("cancelled")),
            Fail::Other(s) => write!(f, "{s}"),
        }
    }
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        use std::io::ErrorKind as K;
        match e.kind() {
            K::AlreadyExists => Fail::Exists,
            K::NotFound => Fail::NotFound,
            K::PermissionDenied => Fail::Other(tr("you don't have permission").into()),
            K::StorageFull => Fail::Other(tr("the drive is full").into()),
            K::ReadOnlyFilesystem => Fail::Other(tr("the drive is read-only").into()),
            _ => {
                let s = e.to_string();
                Fail::Other(s.split(" (os error").next().unwrap_or(&s).to_lowercase())
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub loc: Loc,
    pub name: String,
    pub dir: bool,
    pub link: bool,
    pub hidden: bool,
    pub size: u64,
    /// seconds since 1970
    pub modified: i64,
    /// 0 when it isn't known
    pub created: i64,
    pub accessed: i64,
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
    /// how far inside an opened folder, in the list
    pub depth: u8,
    /// what's in a folder, once counted
    pub count: Option<u32>,
    /// shown under the name, for servers and shares
    pub note: String,
}

impl Entry {
    /// Nothing known but where it is.
    pub fn bare(loc: Loc, dir: bool) -> Self {
        let name = loc.file_name();
        Self {
            hidden: name.starts_with('.'),
            loc,
            name,
            dir,
            link: false,
            size: 0,
            modified: 0,
            created: 0,
            accessed: 0,
            uid: 0,
            gid: 0,
            mode: if dir { 0o755 } else { 0o644 },
            depth: 0,
            count: None,
            note: String::new(),
        }
    }
}

/// Recent and Starred only list files, they don't hold any.
fn nowhere() -> Fail {
    Fail::Other(tr("this isn't a folder").into())
}

fn secs(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

// ── Samba ──

#[derive(Clone, Default, PartialEq)]
pub struct Login {
    pub user: String,
    pub password: String,
    pub domain: String,
}

struct Session {
    client: SmbClient,
    trees: HashMap<String, Tree>,
}
type Shared = Arc<tokio::sync::Mutex<Session>>;

static RT: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("async runtime")
});
/// Kept in memory only, for this window.
static LOGINS: LazyLock<Mutex<HashMap<String, Login>>> = LazyLock::new(Default::default);
static SESSIONS: LazyLock<Mutex<HashMap<String, Shared>>> = LazyLock::new(Default::default);

/// Where discovered names live, for systems that can't look up .local themselves.
static ADDRESSES: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

pub fn remember_address(host: &str, ip: &str) {
    ADDRESSES.lock().unwrap().insert(host.into(), ip.into());
}

pub fn set_login(host: &str, login: Login) {
    LOGINS.lock().unwrap().insert(host.into(), login);
    SESSIONS.lock().unwrap().remove(host);
}
pub fn connected_hosts() -> Vec<String> {
    SESSIONS.lock().unwrap().keys().cloned().collect()
}

pub fn login(host: &str) -> Option<Login> {
    LOGINS.lock().unwrap().get(host).cloned()
}
pub fn forget(host: &str) {
    LOGINS.lock().unwrap().remove(host);
    SESSIONS.lock().unwrap().remove(host);
}

fn smb_fail(host: &str, e: &smb2::Error) -> Fail {
    match e.kind() {
        ErrorKind::AuthRequired | ErrorKind::GuestSessionRefused => Fail::Auth(host.into()),
        ErrorKind::AccessDenied => Fail::Other(tr("you don't have permission").into()),
        ErrorKind::NotFound => Fail::NotFound,
        ErrorKind::AlreadyExists => Fail::Exists,
        ErrorKind::DiskFull => Fail::Other(tr("the server's drive is full").into()),
        ErrorKind::SharingViolation => Fail::Other(tr("someone else is using it").into()),
        ErrorKind::HostLookupFailed => Fail::Other(trf!("there's no server called {host}", host)),
        ErrorKind::TimedOut => Fail::Other(trf!("{host} isn't answering", host)),
        ErrorKind::ConnectionLost => Fail::Other(trf!("the connection to {host} was lost", host)),
        _ => Fail::Other(e.to_string()),
    }
}

async fn sign_in(host: &str, l: &Login) -> Result<SmbClient, smb2::Error> {
    let with_port = host.rsplit_once(':').is_some_and(|(h, p)| !h.contains(':') && p.parse::<u16>().is_ok());
    let known = ADDRESSES.lock().unwrap().get(host).cloned();
    SmbClient::connect(ClientConfig {
        addr: if with_port { host.into() } else { format!("{}:445", known.as_deref().unwrap_or(host)) },
        timeout: Duration::from_secs(8),
        username: l.user.clone(),
        password: l.password.clone(),
        domain: l.domain.clone(),
        auto_reconnect: true,
        ..Default::default()
    })
    .await
}

fn connect(host: &str) -> Res<Shared> {
    let client = RT.block_on(async {
        match login(host) {
            Some(l) => sign_in(host, &l).await,
            // no name given: anonymous, then the guest account
            None => match sign_in(host, &Login::default()).await {
                Err(e) if matches!(e.kind(), ErrorKind::AuthRequired | ErrorKind::AccessDenied | ErrorKind::GuestSessionRefused) => {
                    sign_in(host, &Login { user: "Guest".into(), ..Default::default() }).await
                }
                r => r,
            },
        }
    });
    match client {
        Ok(client) => Ok(Arc::new(tokio::sync::Mutex::new(Session { client, trees: HashMap::new() }))),
        // at sign-in, "access denied" is about the account
        Err(e) if e.kind() == ErrorKind::AccessDenied => Err(Fail::Auth(host.into())),
        Err(e) => Err(smb_fail(host, &e)),
    }
}

/// Connections. Browsing shares one per server; each job has its own `Vfs`, so a long
/// copy never holds up the window.
#[derive(Default)]
pub struct Vfs {
    own: Option<HashMap<String, Shared>>,
}

macro_rules! smb {
    ($self:ident, $host:expr, $share:expr, |$c:ident, $t:ident| $body:expr) => {{
        let host: &str = $host;
        let session = $self.session(host)?;
        let share: &str = $share;
        let r: Result<_, smb2::Error> = RT.block_on(async {
            let s = &mut *session.lock().await;
            if !s.trees.contains_key(share) {
                let tree = s.client.connect_share(share).await?;
                s.trees.insert(share.to_owned(), tree);
            }
            #[allow(unused_mut)]
            let mut $t = s.trees[share].clone();
            let $c = &mut s.client;
            $body
        });
        match r {
            Ok(v) => Ok(v),
            Err(e) => {
                if matches!(e.kind(), ErrorKind::ConnectionLost | ErrorKind::TimedOut | ErrorKind::SessionExpired) {
                    $self.drop_session(host);
                }
                // a guest who may not look: ask who they are
                if e.kind() == ErrorKind::AccessDenied && login(host).is_none() {
                    Err(Fail::Auth(host.into()))
                } else {
                    Err(smb_fail(host, &e))
                }
            }
        }
    }};
}

impl Vfs {
    pub fn for_job() -> Self {
        Self { own: Some(HashMap::new()) }
    }

    fn session(&mut self, host: &str) -> Res<Shared> {
        let known = match &self.own {
            Some(own) => own.get(host).cloned(),
            None => SESSIONS.lock().unwrap().get(host).cloned(),
        };
        if let Some(s) = known {
            return Ok(s);
        }
        let s = connect(host)?;
        match &mut self.own {
            Some(own) => own.insert(host.into(), s.clone()),
            None => SESSIONS.lock().unwrap().insert(host.into(), s.clone()),
        };
        Ok(s)
    }

    fn drop_session(&mut self, host: &str) {
        match &mut self.own {
            Some(own) => own.remove(host),
            None => SESSIONS.lock().unwrap().remove(host),
        };
    }

    fn shares(&mut self, host: &str) -> Res<Vec<Entry>> {
        let session = self.session(host)?;
        let list = RT.block_on(async { session.lock().await.client.list_shares().await });
        let list = list.map_err(|e| {
            self.drop_session(host);
            if e.kind() == ErrorKind::AccessDenied { Fail::Auth(host.into()) } else { smb_fail(host, &e) }
        })?;
        Ok(list
            .into_iter()
            .filter(|s| !s.name.ends_with('$'))
            .map(|s| Entry {
                hidden: false,
                note: if s.comment.is_empty() { tr("Shared folder").into() } else { s.comment },
                ..Entry::bare(Loc::server(host).join(&s.name), true)
            })
            .collect())
    }

    pub fn list(&mut self, at: &Loc) -> Res<Vec<Entry>> {
        match at {
            Loc::Local(p) => {
                let mut out = Vec::new();
                for e in fs::read_dir(p)? {
                    out.extend(e.ok().and_then(|e| entry(&e.path())));
                }
                Ok(out)
            }
            Loc::Smb { host, .. } if host.is_empty() => Ok(Vec::new()),
            Loc::Smb { host, share, .. } if share.is_empty() => self.shares(host),
            Loc::Smb { host, share, path } => {
                let list = smb!(self, host, share, |c, t| c.list_directory(&mut t, path).await)?;
                Ok(list
                    .into_iter()
                    .filter(|e| e.name != "." && e.name != ".." && !e.name.contains('/'))
                    .map(|e| Entry {
                        hidden: e.name.starts_with('.') || e.attributes.is_hidden(),
                        link: e.is_link(),
                        size: if e.is_directory { 0 } else { e.size },
                        modified: e.modified.to_system_time().map_or(0, secs),
                        created: e.created.to_system_time().map_or(0, secs),
                        ..Entry::bare(at.join(&e.name), e.is_directory)
                    })
                    .collect())
            }
            Loc::Device(_) => Err(nowhere()),
            Loc::Recent => Ok(crate::places::recent()),
            Loc::Starred => Ok(crate::places::starred()),
        }
    }

    pub fn stat(&mut self, at: &Loc) -> Res<Entry> {
        match at {
            Loc::Local(p) => {
                fs::symlink_metadata(p)?;
                entry(p).ok_or(Fail::NotFound)
            }
            Loc::Smb { host, share, path } => {
                let base = Entry { name: at.name(), hidden: false, ..Entry::bare(at.clone(), true) };
                if path.is_empty() {
                    return Ok(base);
                }
                let i = smb!(self, host, share, |c, t| c.stat(&mut t, path).await)?;
                Ok(Entry {
                    dir: i.is_directory,
                    link: i.is_link(),
                    size: i.size,
                    modified: i.modified.to_system_time().map_or(0, secs),
                    created: i.created.to_system_time().map_or(0, secs),
                    accessed: i.accessed.to_system_time().map_or(0, secs),
                    mode: if i.is_directory { 0o755 } else { 0o644 },
                    ..base
                })
            }
            _ => Err(nowhere()),
        }
    }

    /// Something has this name. Being unable to tell is an error, never a "no".
    pub fn exists(&mut self, at: &Loc) -> Res<bool> {
        match self.stat(at) {
            Ok(_) => Ok(true),
            Err(Fail::NotFound) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Bytes free and in total.
    pub fn space(&mut self, at: &Loc) -> Option<(u64, u64)> {
        match at {
            Loc::Local(p) => local_space(p),
            Loc::Smb { share, .. } if share.is_empty() => None,
            Loc::Smb { host, share, .. } => {
                let r: Res<smb2::FsInfo> = (|| smb!(self, host, share, |c, t| c.fs_info(&mut t).await))();
                r.ok().map(|i| (i.free_bytes, i.total_bytes)).filter(|(free, total)| free <= total && *total > 0)
            }
            _ => None,
        }
    }

    pub fn mkdir(&mut self, at: &Loc) -> Res<()> {
        match at {
            Loc::Local(p) => Ok(fs::create_dir(p)?),
            Loc::Smb { host, share, path } => smb!(self, host, share, |c, t| c.create_directory(&t, path).await),
            _ => Err(nowhere()),
        }
    }

    pub fn new_file(&mut self, at: &Loc) -> Res<()> {
        match at {
            Loc::Local(p) => Ok(fs::File::create_new(p).map(drop)?),
            Loc::Smb { host, share, path } => smb!(self, host, share, |c, t| {
                match c.create_file_writer_exclusive(&t, path).await {
                    Ok(w) => w.finish().await.map(drop),
                    Err(e) => Err(e),
                }
            }),
            _ => Err(nowhere()),
        }
    }

    /// Fails with `Exists` rather than replace anything, unless told to.
    /// None: these two places can't be renamed between; copy instead.
    pub fn rename(&mut self, from: &Loc, to: &Loc, replace: bool) -> Res<Option<()>> {
        match (from, to) {
            (Loc::Local(a), Loc::Local(b)) => {
                let r = if replace { fs::rename(a, b) } else { rename_new(a, b) };
                match r {
                    Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => Ok(None),
                    r => Ok(Some(r?)),
                }
            }
            (Loc::Smb { host, share, path }, Loc::Smb { host: h2, share: s2, path: to }) if host == h2 && share == s2 => {
                let how = RenameOptions::new().replace_if_exists(replace);
                smb!(self, host, share, |c, t| c.rename_with(&t, path, to, how).await).map(Some)
            }
            _ => Ok(None),
        }
    }

    pub fn remove_file(&mut self, at: &Loc) -> Res<()> {
        match at {
            Loc::Local(p) => Ok(fs::remove_file(p)?),
            Loc::Smb { host, share, path } => smb!(self, host, share, |c, t| c.delete_file(&t, path).await),
            _ => Err(nowhere()),
        }
    }

    /// Only an empty one.
    pub fn remove_dir(&mut self, at: &Loc) -> Res<()> {
        match at {
            Loc::Local(p) => Ok(fs::remove_dir(p)?),
            Loc::Smb { host, share, path } => smb!(self, host, share, |c, t| c.delete_directory(&t, path).await),
            _ => Err(nowhere()),
        }
    }

    /// Delete it and what's in it. Links go, what they point to stays.
    pub fn remove_tree(&mut self, at: &Loc, cancel: &dyn Fn() -> bool) -> Res<()> {
        if cancel() {
            return Err(Fail::Cancelled);
        }
        if at.is_root() {
            return Err(Fail::Other(tr("that can't be deleted").into()));
        }
        match at {
            Loc::Local(p) => {
                if fs::symlink_metadata(p)?.is_dir() {
                    for e in fs::read_dir(p)? {
                        self.remove_tree(&Loc::Local(e?.path()), cancel)?;
                    }
                    return self.remove_dir(at);
                }
                self.remove_file(at)
            }
            Loc::Smb { host, share, path } => {
                // listings can show a link as the folder it points to, so ask about each one
                let e = self.stat(at)?;
                if e.link {
                    return smb!(self, host, share, |c, t| c.delete_link(&t, path).await);
                }
                if e.dir {
                    for e in self.list(at)? {
                        self.remove_tree(&e.loc, cancel)?;
                    }
                    return self.remove_dir(at);
                }
                self.remove_file(at)
            }
            _ => Err(nowhere()),
        }
    }

    /// Bytes, files and folders in all of these.
    pub fn measure(&mut self, at: &Loc, sum: &mut (u64, u64, u64), cancel: &dyn Fn() -> bool) -> Res<()> {
        if cancel() {
            return Err(Fail::Cancelled);
        }
        let e = self.stat(at)?;
        self.measure_entry(&e, sum, cancel)
    }

    fn measure_entry(&mut self, e: &Entry, sum: &mut (u64, u64, u64), cancel: &dyn Fn() -> bool) -> Res<()> {
        if cancel() {
            return Err(Fail::Cancelled);
        }
        if e.dir && !e.link {
            sum.2 += 1;
            // a folder we can't read counts as empty here; copying it reports the error
            for e in self.list(&e.loc).unwrap_or_default() {
                self.measure_entry(&e, sum, cancel)?;
            }
        } else {
            sum.1 += 1;
            sum.0 += if e.link { 0 } else { e.size };
        }
        Ok(())
    }

    /// Copy one file's contents to a new file, with its date (and mode, here).
    /// `step` hears how many more bytes are done, and returns false to stop.
    /// On any failure nothing is left at `to`.
    pub fn copy_file(&mut self, from: &Loc, to: &Loc, step: &mut dyn FnMut(u64) -> bool) -> Res<()> {
        let r = self.copy_contents(from, to, step);
        // "exists" is someone else's file, not our half-written one
        if r.is_err() && r != Err(Fail::Exists) {
            let _ = self.remove_file(to);
        }
        r
    }

    fn copy_contents(&mut self, from: &Loc, to: &Loc, step: &mut dyn FnMut(u64) -> bool) -> Res<()> {
        match (from, to) {
            (Loc::Local(a), Loc::Local(b)) => copy_local(a, b, step),
            (Loc::Local(a), Loc::Smb { host, share, path }) => {
                let mut file = fs::File::open(a)?;
                let modified = file.metadata()?.modified().ok();
                let mut w = smb!(self, host, share, |c, t| c.create_file_writer_exclusive(&t, path).await)?;
                let mut buf = vec![0; 1 << 20];
                loop {
                    let n = match file.read(&mut buf) {
                        Ok(n) => n,
                        Err(e) => {
                            let _ = RT.block_on(w.abort());
                            return Err(e.into());
                        }
                    };
                    if n == 0 {
                        break;
                    }
                    if let Err(e) = RT.block_on(w.write_chunk(&buf[..n])) {
                        let _ = RT.block_on(w.abort());
                        return Err(smb_fail(host, &e));
                    }
                    if !step(n as u64) {
                        let _ = RT.block_on(w.abort());
                        return Err(Fail::Cancelled);
                    }
                }
                RT.block_on(w.finish()).map_err(|e| smb_fail(host, &e))?;
                self.set_modified(to, modified);
                Ok(())
            }
            (Loc::Smb { host, share, path }, Loc::Local(b)) => {
                let modified = self.stat(from)?.modified;
                let mut out = fs::File::create_new(b)?;
                let mut d = smb!(self, host, share, |c, t| c.open_file_download(&t, path).await)?;
                while let Some(chunk) = RT.block_on(d.next_chunk()) {
                    let bytes = chunk.map_err(|e| smb_fail(host, &e))?;
                    out.write_all(&bytes)?;
                    if !step(bytes.len() as u64) {
                        return Err(Fail::Cancelled);
                    }
                }
                out.sync_all()?;
                if modified > 0 {
                    let _ = out.set_modified(UNIX_EPOCH + Duration::from_secs(modified as u64));
                }
                Ok(())
            }
            (Loc::Smb { host, share, path }, Loc::Smb { host: h2, share: s2, path: p2 }) => {
                if self.exists(to)? {
                    return Err(Fail::Exists);
                }
                let info = self.stat(from)?;
                if host == h2 && share == s2 {
                    // the server can do it without the data coming here
                    let done = smb!(self, host, share, |c, t| c.server_side_copy_file(&t, path, p2).await);
                    if done.is_ok() {
                        return if step(info.size) { Ok(()) } else { Err(Fail::Cancelled) };
                    }
                    let _ = self.remove_file(to);
                }
                let mut d = smb!(self, host, share, |c, t| c.open_file_download(&t, path).await)?;
                let mut w = smb!(self, h2, s2, |c, t| c.create_file_writer_exclusive(&t, p2).await)?;
                while let Some(chunk) = RT.block_on(d.next_chunk()) {
                    let sent = match chunk {
                        Ok(bytes) => match RT.block_on(w.write_chunk(&bytes)) {
                            Ok(()) if step(bytes.len() as u64) => Ok(()),
                            Ok(()) => Err(Fail::Cancelled),
                            Err(e) => Err(smb_fail(h2, &e)),
                        },
                        Err(e) => Err(smb_fail(host, &e)),
                    };
                    if let Err(e) = sent {
                        let _ = RT.block_on(w.abort());
                        return Err(e);
                    }
                }
                RT.block_on(w.finish()).map_err(|e| smb_fail(h2, &e))?;
                self.set_modified(to, Some(UNIX_EPOCH + Duration::from_secs(info.modified.max(0) as u64)));
                Ok(())
            }
            _ => Err(nowhere()),
        }
    }

    /// Best effort: a copy with today's date is still a good copy.
    fn set_modified(&mut self, at: &Loc, when: Option<SystemTime>) {
        if let (Loc::Smb { host, share, path }, Some(t)) = (at, when) {
            let mut times = FileTimes::default();
            times.modified = Some(smb2::pack::FileTime::from_system_time(t));
            let _: Res<()> = (|| smb!(self, host, share, |c, tr| c.set_times(&tr, path, times).await))();
        }
    }
}

pub fn local_space(p: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
    // SAFETY: statvfs only writes to the struct we give it, and c is NUL-terminated
    let s = unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c.as_ptr(), &mut s) != 0 {
            return None;
        }
        s
    };
    (s.f_blocks > 0).then(|| (s.f_bavail as u64 * s.f_frsize as u64, s.f_blocks as u64 * s.f_frsize as u64))
}

pub fn entry(p: &Path) -> Option<Entry> {
    let own = fs::symlink_metadata(p).ok()?;
    let link = own.is_symlink();
    // a broken link still shows, as itself
    let m = if link { fs::metadata(p).unwrap_or(own) } else { own };
    let name = p.file_name().map_or_else(|| "/".into(), |n| n.to_string_lossy().into_owned());
    Some(Entry {
        loc: Loc::Local(p.to_owned()),
        hidden: name.starts_with('.'),
        name,
        dir: m.is_dir(),
        link,
        size: if m.is_dir() { 0 } else { m.len() },
        modified: m.mtime(),
        created: m.created().map_or(0, secs),
        accessed: m.atime(),
        uid: m.uid(),
        gid: m.gid(),
        mode: m.mode(),
        depth: 0,
        count: None,
        note: String::new(),
    })
}

/// Rename, but never over something.
pub fn rename_new(a: &Path, b: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(std::io::Error::other);
    let (ca, cb) = (c(a)?, c(b)?);
    // SAFETY: both strings are NUL-terminated and outlive the call
    let r = unsafe { libc::renameat2(libc::AT_FDCWD, ca.as_ptr(), libc::AT_FDCWD, cb.as_ptr(), libc::RENAME_NOREPLACE) };
    if r == 0 {
        return Ok(());
    }
    let e = std::io::Error::last_os_error();
    // some file systems (FAT, network, FUSE) can't promise it: look first, then rename
    if matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP)) {
        if fs::symlink_metadata(b).is_ok() {
            return Err(std::io::ErrorKind::AlreadyExists.into());
        }
        return fs::rename(a, b);
    }
    Err(e)
}

fn copy_local(a: &Path, b: &Path, step: &mut dyn FnMut(u64) -> bool) -> Res<()> {
    use std::os::fd::AsRawFd;
    let meta = fs::symlink_metadata(a)?;
    if meta.is_symlink() {
        return Ok(std::os::unix::fs::symlink(fs::read_link(a)?, b)?);
    }
    if !meta.is_file() {
        return Err(Fail::Other(tr("it's a device or a pipe, not a file").into()));
    }
    let mut src = fs::File::open(a)?;
    // private until it's whole
    let mut dst = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(b)?;
    // SAFETY: both descriptors are open for the whole call
    let cloned = unsafe { libc::ioctl(dst.as_raw_fd(), libc::FICLONE, src.as_raw_fd()) } == 0;
    if cloned {
        if !step(meta.len()) {
            return Err(Fail::Cancelled);
        }
    } else {
        let mut buf = vec![0; 1 << 20];
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            dst.write_all(&buf[..n])?;
            if !step(n as u64) {
                return Err(Fail::Cancelled);
            }
        }
    }
    // FAT and the like have no modes or refuse dates; the contents are what matters
    let _ = dst.set_permissions(fs::Permissions::from_mode(meta.mode() & 0o777));
    if let Ok(t) = meta.modified() {
        let _ = dst.set_modified(t);
    }
    Ok(())
}
