//! Work on files: copying, moving, the trash, archives. Each job has its own thread.

use crate::loc::{self, Loc};
use crate::lang::tr;
use crate::util;
use crate::vfs::{self, Entry, Fail, Vfs};
use crate::{trf, trn};
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    /// for two folders: merge them
    Replace,
    Skip,
    KeepBoth,
    Cancel,
}

pub struct Question {
    pub old: Entry,
    pub new: Entry,
    /// both are folders
    pub merge: bool,
    /// one is a folder and the other isn't, so neither can replace the other
    pub mixed: bool,
    /// the choice, and whether it goes for the rest too
    pub reply: mpsc::Sender<(Choice, bool)>,
}

#[derive(Clone, Debug)]
pub enum Undo {
    /// (where it is, where it was)
    Move(Vec<(Loc, Loc)>),
    /// (where it was, where it is in the trash)
    Trash(Vec<(PathBuf, PathBuf)>),
    /// new things to put in the trash
    Copy(Vec<PathBuf>),
}

/// What a finished job was, for the lists of what can be undone and redone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    New,
    /// it took something back: its undo is a redo
    Undone,
    Redone,
}

pub enum Event {
    Start { id: u64, title: String, icon: &'static str, cancel: Arc<AtomicBool> },
    /// progress is 0 to 1, or less than 0 when there's no telling
    Step { id: u64, progress: f32, detail: String },
    End { id: u64, error: Option<String>, note: Option<String>, undo: Option<Undo>, way: Way, touched: Vec<Loc> },
    Ask(Question),
}

pub type Tx = Arc<dyn Fn(Event) + Send + Sync>;
static NEXT: AtomicU64 = AtomicU64::new(1);

struct Job {
    id: u64,
    tx: Tx,
    vfs: Vfs,
    cancel: Arc<AtomicBool>,
    done: u64,
    total: u64,
    last: Instant,
    name: String,
    /// the answer for the rest, for folders and for files
    rest: [Option<Choice>; 2],
    /// originals of a move that had to copy, to delete once it all worked
    copied: Vec<(Loc, bool)>,
}

#[derive(Default)]
struct Outcome {
    errors: Vec<String>,
    note: Option<String>,
    undo: Option<Undo>,
    touched: Vec<Loc>,
}

fn spawn(tx: &Tx, title: String, icon: &'static str, work: impl FnOnce(&mut Job) -> Outcome + Send + 'static) {
    spawn_as(tx, Way::New, title, icon, work);
}

fn spawn_as(tx: &Tx, way: Way, title: String, icon: &'static str, work: impl FnOnce(&mut Job) -> Outcome + Send + 'static) {
    let id = NEXT.fetch_add(1, Relaxed);
    let cancel = Arc::new(AtomicBool::new(false));
    tx(Event::Start { id, title, icon, cancel: cancel.clone() });
    let tx = tx.clone();
    std::thread::spawn(move || {
        let mut job = Job {
            id,
            tx: tx.clone(),
            vfs: Vfs::for_job(),
            cancel: cancel.clone(),
            done: 0,
            total: 0,
            last: Instant::now(),
            name: String::new(),
            rest: [None; 2],
            copied: Vec::new(),
        };
        let mut o = work(&mut job);
        let stopped = cancel.load(Relaxed);
        if stopped {
            o.note = None;
        }
        let more = o.errors.len().saturating_sub(3);
        o.errors.truncate(3);
        if more > 0 {
            o.errors.push(trf!("…and {more} more", more));
        }
        let error = (!o.errors.is_empty()).then(|| o.errors.join("\n"));
        tx(Event::End { id, error, note: o.note, undo: o.undo, way, touched: o.touched });
    });
}

fn what(items: &[Loc]) -> String {
    match items {
        [one] => format!("“{}”", one.file_name()),
        _ => util::items(items.len()),
    }
}

/// The name under `dir`, byte for byte when both are on this computer.
fn inside(dir: &Loc, of: &Loc) -> Loc {
    match (dir, of) {
        (Loc::Local(d), Loc::Local(p)) => Loc::Local(d.join(p.file_name().unwrap_or_default())),
        _ => dir.join(&of.file_name()),
    }
}

/// `at`, or the first "name (2)" that's free
pub fn free_name(v: &mut Vfs, at: &Loc) -> Result<Loc, Fail> {
    let (mut at, dir) = (at.clone(), at.parent().ok_or(Fail::NotFound)?);
    let mut name = at.file_name();
    while v.exists(&at)? {
        name = util::next_name(&name);
        at = dir.join(&name);
    }
    Ok(at)
}

impl Job {
    fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }

    fn step(&mut self, bytes: u64) -> bool {
        self.done += bytes;
        if self.last.elapsed() > Duration::from_millis(60) {
            self.last = Instant::now();
            let progress = if self.total > 0 { (self.done as f32 / self.total as f32).min(1.0) } else { -1.0 };
            let detail = if self.total > 0 {
                trf!("{name} · {done} of {all}", name = self.name, done = util::size(self.done.min(self.total)), all = util::size(self.total))
            } else {
                self.name.clone()
            };
            (self.tx)(Event::Step { id: self.id, progress, detail });
        }
        !self.cancelled()
    }

    fn ask(&mut self, old: Entry, new: &Entry) -> Choice {
        let merge = old.dir && new.dir && !new.link;
        let mixed = old.dir != new.dir || (old.dir && new.link);
        if let Some(c) = self.rest[merge as usize].filter(|c| !(mixed && *c == Choice::Replace)) {
            return c;
        }
        let (reply, answer) = mpsc::channel();
        (self.tx)(Event::Ask(Question { old, new: new.clone(), merge, mixed, reply }));
        // a closed window drops the question
        let (choice, all) = answer.recv().unwrap_or((Choice::Cancel, false));
        if all {
            self.rest[merge as usize] = Some(choice);
        }
        if choice == Choice::Cancel {
            self.cancel.store(true, Relaxed);
        }
        choice
    }

    /// Put one thing at `to`. Returns where it ended up, and if that's a new place
    /// (nothing merged, replaced or left out), so it can be undone.
    fn place(&mut self, e: &Entry, to: Loc, mv: bool) -> Result<Option<(Loc, bool)>, Fail> {
        let (mut to, mut replace, mut merge) = (to, false, false);
        self.name = e.name.clone();
        loop {
            if self.cancelled() {
                return Err(Fail::Cancelled);
            }
            match self.vfs.stat(&to) {
                Err(Fail::NotFound) => {}
                Err(e) => return Err(e),
                Ok(_) if replace || merge => {}
                Ok(old) => {
                    if same(&e.loc, &to) {
                        if mv {
                            return Ok(None);
                        }
                        to = free_name(&mut self.vfs, &to)?;
                        continue;
                    }
                    match self.ask(old, e) {
                        Choice::Cancel => return Err(Fail::Cancelled),
                        Choice::Skip => return Ok(None),
                        Choice::KeepBoth => to = free_name(&mut self.vfs, &to)?,
                        Choice::Replace if e.dir => merge = true,
                        Choice::Replace => replace = true,
                    }
                    continue;
                }
            }
            if mv && !merge {
                match self.vfs.rename(&e.loc, &to, replace) {
                    Ok(Some(())) => return Ok(Some((to, !replace))),
                    Ok(None) => {}
                    Err(Fail::Exists) if !replace => continue,
                    Err(e) => return Err(e),
                }
            }
            if e.dir && !e.link {
                return self.place_folder(e, to, mv, merge);
            }
            if e.dir && !(e.loc.local().is_some() && to.local().is_some()) {
                return Err(Fail::Other(tr("links to folders can't be copied there").into()));
            }
            // written under another name, so a half-copied file never looks like the real one
            let dir = to.parent().ok_or(Fail::NotFound)?;
            let part = dir.join(&format!(".sombra-{}-{}.part", std::process::id(), NEXT.fetch_add(1, Relaxed)));
            let mut vfs = std::mem::take(&mut self.vfs);
            let r = vfs.copy_file(&e.loc, &part, &mut |n| self.step(n));
            self.vfs = vfs;
            r?;
            match self.vfs.rename(&part, &to, replace) {
                Ok(_) => {}
                Err(f) => {
                    let _ = self.vfs.remove_file(&part);
                    if f == Fail::Exists && !replace {
                        continue; // it appeared while we were copying
                    }
                    return Err(f);
                }
            }
            if mv {
                self.copied.push((e.loc.clone(), false));
            }
            return Ok(Some((to, !replace)));
        }
    }

    fn place_folder(&mut self, e: &Entry, to: Loc, mv: bool, merge: bool) -> Result<Option<(Loc, bool)>, Fail> {
        if !merge {
            self.vfs.mkdir(&to)?;
        }
        let mut whole = !merge;
        let r = (|| {
            for child in self.vfs.list(&e.loc)? {
                let at = inside(&to, &child.loc);
                whole &= self.place(&child, at, mv)?.is_some_and(|(_, new)| new);
            }
            Ok(())
        })();
        if let Err(f) = r {
            if !merge {
                // it's all ours, and the originals are still there
                let _ = self.vfs.remove_tree(&to, &|| false);
            }
            return Err(f);
        }
        if let (Loc::Local(p), false) = (&to, merge) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(p, fs::Permissions::from_mode(e.mode & 0o777));
        }
        if mv {
            self.copied.push((e.loc.clone(), true));
        }
        Ok(Some((to, whole)))
    }

    /// The copies are complete: remove what they were made from.
    fn clear_originals(&mut self) -> Result<(), Fail> {
        for (at, dir) in std::mem::take(&mut self.copied) {
            if dir {
                // still has what was skipped: then it stays
                let _ = self.vfs.remove_dir(&at);
            } else {
                self.vfs.remove_file(&at)?;
            }
        }
        Ok(())
    }

    fn put(&mut self, from: &Loc, to: Loc, mv: bool, o: &mut Outcome, placed: &mut Vec<(Loc, Loc)>) {
        let name = from.file_name();
        self.copied.clear();
        let r = self.vfs.stat(from).and_then(|e| {
            if e.dir && !e.link && to.parent().is_some_and(|d| within(&d, from)) {
                return Err(Fail::Other(tr("a folder can't go inside itself").into()));
            }
            self.place(&e, to, mv)
        });
        match r {
            Ok(Some((at, new))) => {
                if new {
                    placed.push((at, from.clone()));
                }
                if let Err(e) = self.clear_originals() {
                    o.errors.push(trf!("Copied “{name}”, but couldn't remove the original: {e}", name, e));
                }
            }
            Ok(None) | Err(Fail::Cancelled) => {}
            Err(e) => o.errors.push(if mv { trf!("Couldn't move “{name}”: {e}", name, e) } else { trf!("Couldn't copy “{name}”: {e}", name, e) }),
        }
    }
}

/// The same file on disk, by whatever path.
fn same(a: &Loc, b: &Loc) -> bool {
    a == b
        || match (a, b) {
            (Loc::Local(a), Loc::Local(b)) => match (fs::symlink_metadata(a), fs::symlink_metadata(b)) {
                (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
                _ => false,
            },
            _ => false,
        }
}

fn within(dir: &Loc, of: &Loc) -> bool {
    dir.starts_with(of)
        || match (dir, of) {
            (Loc::Local(d), Loc::Local(o)) => match (fs::canonicalize(d), fs::canonicalize(o)) {
                (Ok(d), Ok(o)) => d.starts_with(o),
                _ => false,
            },
            _ => false,
        }
}

pub fn transfer(tx: &Tx, items: Vec<Loc>, dir: Loc, mv: bool) {
    if items.is_empty() {
        return;
    }
    let name = what(&items);
    let title = if mv { trf!("Moving {name}", name) } else { trf!("Copying {name}", name) };
    spawn(tx, title, if mv { "drive_file_move" } else { "file_copy" }, move |job| {
        let mut o = Outcome { touched: items.iter().filter_map(Loc::parent).chain([dir.clone()]).collect(), ..Default::default() };
        let quick = mv && items.iter().all(|i| same_drive(i, &dir));
        if !quick {
            let mut sum = (0, 0, 0);
            let cancel = job.cancel.clone();
            for i in &items {
                let _ = job.vfs.measure(i, &mut sum, &|| cancel.load(Relaxed));
            }
            job.total = sum.0;
        }
        let mut placed = Vec::new();
        for i in &items {
            if job.cancelled() {
                break;
            }
            job.put(i, inside(&dir, i), mv, &mut o, &mut placed);
        }
        if !placed.is_empty() {
            let copies: Vec<PathBuf> = placed.iter().filter_map(|(at, _)| at.local().map(Path::to_owned)).collect();
            o.undo = if mv { Some(Undo::Move(placed)) } else { (!copies.is_empty()).then_some(Undo::Copy(copies)) };
        }
        o
    });
}

/// Moving between these is only a rename.
pub fn same_drive(a: &Loc, b: &Loc) -> bool {
    match (a, b) {
        (Loc::Local(a), Loc::Local(b)) => match (fs::symlink_metadata(a), fs::metadata(b)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev(),
            _ => false,
        },
        (Loc::Smb { host: h, share: s, .. }, Loc::Smb { host: h2, share: s2, .. }) => h == h2 && s == s2,
        _ => false,
    }
}

// ── Trash (freedesktop.org Trash specification 1.0) ──

fn uid() -> u32 {
    // SAFETY: getuid has no preconditions and can't fail
    unsafe { libc::getuid() }
}

fn private_dir(p: &Path) -> std::io::Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(p)
}

/// The trash for a file: at home, or at the top of the drive it's on.
fn trash_for(p: &Path) -> Result<(PathBuf, Option<PathBuf>), Fail> {
    let home = loc::data_home().join("Trash");
    private_dir(&home)?;
    let dev = fs::symlink_metadata(p)?.dev();
    if fs::metadata(&home)?.dev() == dev {
        return Ok((home, None));
    }
    let mut top = p.parent().ok_or(Fail::NotFound)?;
    while let Some(up) = top.parent().filter(|u| fs::metadata(u).is_ok_and(|m| m.dev() == dev)) {
        top = up;
    }
    // a .Trash made by the administrator has to be sticky and not a link
    let shared = top.join(".Trash");
    let ok = fs::symlink_metadata(&shared).is_ok_and(|m| m.is_dir() && m.mode() & 0o1000 != 0);
    let dir = if ok { shared.join(uid().to_string()) } else { top.join(format!(".Trash-{}", uid())) };
    Ok((dir, Some(top.to_owned())))
}

pub fn trash_one(p: &Path) -> Result<PathBuf, Fail> {
    let name = p.file_name().ok_or_else(|| Fail::Other(tr("that can't go in the trash").into()))?;
    let (trash, top) = trash_for(p)?;
    if p.starts_with(&trash) || trash.starts_with(p) {
        return Err(Fail::Other(tr("that can't go in the trash").into()));
    }
    private_dir(&trash.join("files"))?;
    private_dir(&trash.join("info"))?;
    let origin = top.and_then(|t| p.strip_prefix(t).ok().map(Path::to_owned)).unwrap_or_else(|| p.to_owned());
    let text = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        loc::encode(origin.as_os_str().as_bytes()),
        util::date(util::now(), "%Y-%m-%dT%H:%M:%S")
    );
    let mut name = name.to_owned();
    for _ in 0..10_000 {
        let mut info = name.clone();
        info.push(".trashinfo");
        let info = trash.join("info").join(info);
        // making the info file is what reserves the name
        match fs::File::create_new(&info) {
            Ok(mut f) => {
                let to = trash.join("files").join(&name);
                let r = f.write_all(text.as_bytes()).and_then(|()| vfs::rename_new(p, &to));
                match r {
                    Ok(()) => return Ok(to),
                    Err(e) => {
                        let _ = fs::remove_file(&info);
                        if e.kind() != std::io::ErrorKind::AlreadyExists {
                            return Err(e.into());
                        }
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        name = util::next_name(&name.to_string_lossy()).into();
    }
    Err(Fail::Exists)
}

fn info_file(trashed: &Path) -> Option<PathBuf> {
    let mut name = trashed.file_name()?.to_owned();
    name.push(".trashinfo");
    Some(trashed.parent()?.parent()?.join("info").join(name))
}

pub fn trash_origin(trashed: &Path) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let text = fs::read_to_string(info_file(trashed)?).ok()?;
    let raw = text.lines().find_map(|l| l.strip_prefix("Path="))?;
    let path = PathBuf::from(std::ffi::OsString::from_vec(loc::decode(raw)));
    if path.is_absolute() {
        return Some(path);
    }
    // relative to the top of the drive: above .Trash-1000, or .Trash/1000
    let trash = trashed.parent()?.parent()?;
    let up = trash.parent()?;
    let top = if up.file_name().is_some_and(|n| n == ".Trash") { up.parent()? } else { up };
    Some(top.join(path))
}

pub fn trash(tx: &Tx, items: Vec<PathBuf>) {
    trash_as(tx, Way::New, items);
}

fn trash_as(tx: &Tx, way: Way, items: Vec<PathBuf>) {
    let locs: Vec<Loc> = items.iter().cloned().map(Loc::Local).collect();
    let name = what(&locs);
    spawn_as(tx, way, trf!("Moving {name} to the trash", name), "delete", move |job| {
        let mut o = Outcome { touched: locs.iter().filter_map(Loc::parent).collect(), ..Default::default() };
        let mut done = Vec::new();
        for p in items {
            if job.cancelled() {
                break;
            }
            match trash_one(&p) {
                Ok(to) => done.push((p, to)),
                Err(e) => o.errors.push(trf!("Couldn't trash “{name}”: {e}", name = Loc::Local(p).file_name(), e)),
            }
        }
        if !done.is_empty() {
            o.note = Some(match &done[..] {
                [one] => trf!("Moved “{name}” to the trash", name = Loc::Local(one.0.clone()).file_name()),
                _ => trn!(done.len(), "Moved {n} item to the trash", "Moved {n} items to the trash"),
            });
            o.undo = Some(Undo::Trash(done));
        }
        o
    });
}

/// Move things back to where they were.
fn put_back(tx: &Tx, way: Way, title: String, pairs: Vec<(Loc, Loc)>, from_trash: bool) {
    spawn_as(tx, way, title, "restore_from_trash", move |job| {
        let mut o = Outcome { touched: pairs.iter().flat_map(|(a, b)| [a.parent(), b.parent()]).flatten().collect(), ..Default::default() };
        let mut placed = Vec::new();
        let n = pairs.len();
        for (at, to) in pairs {
            if job.cancelled() {
                break;
            }
            if let Some(p) = to.local().and_then(Path::parent) {
                let _ = fs::create_dir_all(p);
            }
            job.put(&at, to, true, &mut o, &mut placed);
            if let (true, Loc::Local(p)) = (from_trash, &at) {
                if fs::symlink_metadata(p).is_err() {
                    let _ = info_file(p).map(fs::remove_file);
                }
            }
        }
        if o.errors.is_empty() {
            o.note = Some(match way {
                Way::Redone => tr("Did it again").into(),
                _ => trn!(n, "Put back {n} item", "Put back {n} items"),
            });
        }
        if !placed.is_empty() {
            let local = || placed.iter().filter_map(|(at, _)| at.local().map(Path::to_owned)).collect();
            o.undo = Some(if from_trash { Undo::Copy(local()) } else { Undo::Move(placed) });
        }
        o
    });
}

pub fn restore(tx: &Tx, items: Vec<PathBuf>) -> Result<(), String> {
    let mut pairs = Vec::new();
    for p in items {
        let Some(to) = trash_origin(&p) else {
            return Err(trf!("There's no record of where “{name}” came from", name = Loc::Local(p).file_name()));
        };
        pairs.push((Loc::Local(p), Loc::Local(to)));
    }
    put_back(tx, Way::New, tr("Restoring").into(), pairs, true);
    Ok(())
}

/// Take something back, or with `Way::Redone` do it again. Either ends with its opposite.
pub fn undo(tx: &Tx, u: Undo, way: Way) {
    match u {
        Undo::Move(pairs) => put_back(tx, way, if way == Way::Redone { tr("Moving again") } else { tr("Moving back") }.into(), pairs, false),
        Undo::Trash(done) => {
            let pairs = done.into_iter().map(|(orig, now)| (Loc::Local(now), Loc::Local(orig))).collect();
            put_back(tx, way, tr("Restoring").into(), pairs, true);
        }
        Undo::Copy(copies) => trash_as(tx, way, copies),
    }
}

/// For good. Things already in the trash lose their record too.
pub fn delete(tx: &Tx, items: Vec<Loc>, mounts: Vec<PathBuf>) {
    if items.is_empty() { return; }
    remove(tx, Some(items), mounts);
}

pub fn empty_trash(tx: &Tx, mounts: Vec<PathBuf>) {
    remove(tx, None, mounts);
}

fn remove(tx: &Tx, items: Option<Vec<Loc>>, mounts: Vec<PathBuf>) {
    let title = items.as_ref().map_or_else(|| tr("Emptying the trash").into(), |items| trf!("Deleting {name}", name = what(items)));
    spawn(tx, title, "delete_forever", move |job| {
        let roots = crate::actions::trash_roots(&mounts);
        let items = match items {
            Some(items) => items,
            None => match crate::actions::trash_entries(&mounts) {
                Ok(entries) => entries.into_iter().map(|e| e.loc).collect(),
                Err(e) => return Outcome { errors: vec![e.to_string()], ..Default::default() },
            },
        };
        let name = what(&items);
        let mut o = Outcome { touched: items.iter().filter_map(Loc::parent).collect(), ..Default::default() };
        let (cancel, n) = (job.cancel.clone(), items.len());
        for (i, at) in items.iter().enumerate() {
            let step = Event::Step { id: job.id, progress: i as f32 / n as f32, detail: at.file_name() };
            (job.tx)(step);
            match job.vfs.remove_tree(at, &|| cancel.load(Relaxed)) {
                Ok(()) => {
                    if let Loc::Local(p) = at {
                        if p.parent().is_some_and(|dir| roots.iter().any(|root| dir == root)) {
                            let _ = info_file(p).map(fs::remove_file);
                        }
                    }
                }
                Err(Fail::Cancelled) => break,
                Err(e) => o.errors.push(trf!("Couldn't delete “{name}”: {e}", name = at.file_name(), e)),
            }
        }
        if o.errors.is_empty() {
            o.note = Some(trf!("Deleted {name}", name));
        }
        o
    });
}

/// Small changes that finish at once here, but may take a while on a server.
pub fn quick(tx: &Tx, title: String, work: impl FnOnce(&mut Vfs) -> Result<(Option<Undo>, Vec<Loc>), Fail> + Send + 'static) {
    spawn(tx, title.clone(), "edit", move |job| match work(&mut job.vfs) {
        Ok((undo, touched)) => Outcome { undo, touched, ..Default::default() },
        Err(e) => Outcome { errors: vec![format!("{title}: {e}")], ..Default::default() },
    });
}

// ── Archives ──

pub fn is_archive(name: &str) -> bool {
    let n = name.to_lowercase();
    [
        ".zip", ".tar", ".gz", ".tgz", ".bz2", ".tbz2", ".xz", ".txz", ".zst", ".tzst", ".7z", ".rar", ".cpio", ".iso", ".jar", ".lzma",
    ]
    .iter()
    .any(|e| n.ends_with(e))
}

fn bsdtar(job: &mut Job, args: &[&std::ffi::OsStr], dir: &Path, password: &str) -> Result<(), Fail> {
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new("bsdtar");
    // Detach from the terminal so libarchive prompts on the private pipe.
    // SAFETY: setsid is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 { return Err(std::io::Error::last_os_error()); }
            Ok(())
        });
    }
    let mut child = cmd
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Fail::Other(tr("bsdtar (libarchive) isn't installed").into()),
            _ => e.into(),
        })?;
    if let Some(mut pipe) = child.stdin.take() {
        if !password.is_empty() {
            let _ = writeln!(pipe, "{password}");
        }
    }
    // read as it comes, or a talkative bsdtar would fill the pipe and stop
    let mut pipe = child.stderr.take().expect("piped");
    let log = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = std::io::Read::read_to_end(&mut pipe, &mut s);
        String::from_utf8_lossy(&s).into_owned()
    });
    loop {
        if job.cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Fail::Cancelled);
        }
        if let Some(status) = child.try_wait()? {
            let log = log.join().unwrap_or_default();
            let last = log.trim().lines().rfind(|l| !l.contains("Error exit delayed")).unwrap_or(tr("it failed"));
            return if status.success() { Ok(()) } else { Err(Fail::Other(last.trim_start_matches("bsdtar: ").to_owned())) };
        }
        std::thread::sleep(Duration::from_millis(60));
    }
}

pub fn extract(tx: &Tx, archives: Vec<PathBuf>, password: String) {
    for a in archives {
        let name = Loc::Local(a.clone()).file_name();
        let dir = a.parent().unwrap_or(Path::new("/")).to_owned();
        let password = password.clone();
        spawn(tx, trf!("Extracting “{name}”", name), "unarchive", move |job| {
            let mut o = Outcome { touched: vec![Loc::Local(dir.clone())], ..Default::default() };
            let stem = util::split_ext(&name).0;
            let stem = if stem == name { trf!("{name} contents", name) } else { stem.to_owned() };
            let r = free_name(&mut job.vfs, &Loc::Local(dir.join(stem))).and_then(|to| {
                job.vfs.mkdir(&to)?;
                let Loc::Local(p) = &to else { return Err(Fail::NotFound) };
                bsdtar(job, &["-xf".as_ref(), a.as_os_str(), "-C".as_ref(), p.as_os_str()], &dir, &password).inspect_err(|_| {
                    let _ = Vfs::for_job().remove_tree(&to, &|| false);
                })?;
                Ok(p.clone())
            });
            match r {
                Ok(p) => {
                    o.note = Some(trf!("Extracted “{name}”", name));
                    o.undo = Some(Undo::Copy(vec![p]));
                }
                Err(Fail::Cancelled) => {}
                Err(e) => o.errors.push(trf!("Couldn't extract “{name}”: {e}", name, e)),
            }
            o
        });
    }
}

pub fn compress(tx: &Tx, items: Vec<PathBuf>, archive: PathBuf, password: String) {
    let name = Loc::Local(archive.clone()).file_name();
    spawn(tx, trf!("Compressing to “{name}”", name), "archive", move |job| {
        let dir = archive.parent().unwrap_or(Path::new("/")).to_owned();
        let mut o = Outcome { touched: vec![Loc::Local(dir.clone())], ..Default::default() };
        let r = free_name(&mut job.vfs, &Loc::Local(archive)).and_then(|to| {
            let Loc::Local(to) = to else { return Err(Fail::NotFound) };
            // ./name: a plain "@name" would mean "the contents of that archive"
            let names: Vec<PathBuf> = items.iter().filter_map(|p| Some(Path::new(".").join(p.file_name()?))).collect();
            let mut args: Vec<&std::ffi::OsStr> = if password.is_empty() {
                vec!["-a".as_ref()]
            } else {
                vec!["--format".as_ref(), "zip".as_ref(), "--options".as_ref(), "zip:encryption=aes256".as_ref()]
            };
            args.extend(["-cf".as_ref(), to.as_os_str(), "--".as_ref()]);
            args.extend(names.iter().map(|n| n.as_os_str()));
            bsdtar(job, &args, &dir, &password).inspect_err(|_| {
                let _ = fs::remove_file(&to);
            })?;
            Ok(to)
        });
        match r {
            Ok(to) => {
                o.note = Some(trf!("Created “{name}”", name));
                o.undo = Some(Undo::Copy(vec![to]));
            }
            Err(Fail::Cancelled) => {}
            Err(e) => o.errors.push(trf!("Couldn't create “{name}”: {e}", name, e)),
        }
        o
    });
}

// ── Files on a server ──

/// Apps can't open smb:// themselves, so they get a local copy. When an app saves it,
/// it goes back to the server, unless someone changed the file there meanwhile.
pub fn open_remote(tx: &Tx, at: Loc, open: impl FnOnce(&Path) + Send + 'static) {
    let name = at.file_name();
    let tx2 = tx.clone();
    spawn(tx, trf!("Opening “{name}”", name), "download", move |job| {
        let r = (|| {
            let e = job.vfs.stat(&at)?;
            job.total = e.size;
            job.name = e.name.clone();
            let dir = loc::cache_home().join("flamenco-files/open").join(format!("{:x}-{}", md5::compute(at.uri()), std::process::id()));
            private_dir(&dir)?;
            let to = Loc::Local(dir.join(&e.name));
            let _ = job.vfs.remove_file(&to);
            let mut vfs = std::mem::take(&mut job.vfs);
            let r = vfs.copy_file(&at, &to, &mut |n| job.step(n));
            job.vfs = vfs;
            r.map(|()| (e, dir.join(at.file_name())))
        })();
        match r {
            Ok((e, copy)) => {
                open(&copy);
                std::thread::spawn(move || send_back(&tx2, e, copy));
                Outcome::default()
            }
            Err(Fail::Cancelled) => Outcome::default(),
            Err(e) => Outcome { errors: vec![trf!("Couldn't open “{name}”: {e}", name, e)], ..Default::default() },
        }
    });
}

fn send_back(tx: &Tx, mut remote: Entry, copy: PathBuf) {
    let look = |p: &Path| fs::metadata(p).ok().map(|m| (m.mtime(), m.mtime_nsec(), m.len()));
    let mut seen = look(&copy);
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let now = look(&copy);
        if now.is_none() || now == seen {
            continue;
        }
        // still being written?
        std::thread::sleep(Duration::from_millis(700));
        if look(&copy) != now {
            continue;
        }
        seen = now;
        let (at, copy2) = (remote.loc.clone(), copy.clone());
        let before = (remote.size, remote.modified);
        let (done, result) = mpsc::channel();
        spawn(tx, trf!("Saving “{name}” to the server", name = remote.name), "drive_file_move", move |job| {
            let mut save = || -> Result<Entry, Fail> {
                let there = job.vfs.stat(&at)?;
                if (there.size, there.modified) != before {
                    return Err(Fail::Other(trf!("someone else changed it there. Your version is in {place}", place = copy2.display())));
                }
                let part = at.parent().ok_or(Fail::NotFound)?.join(&format!(".sombra-{}-{}.part", std::process::id(), job.id));
                let mut vfs = std::mem::take(&mut job.vfs);
                let r = vfs.copy_file(&Loc::Local(copy2.clone()), &part, &mut |n| job.step(n));
                job.vfs = vfs;
                r?;
                if let Err(e) = job.vfs.rename(&part, &at, true) {
                    let _ = job.vfs.remove_file(&part);
                    return Err(e);
                }
                job.vfs.stat(&at)
            };
            let mut o = Outcome { touched: at.parent().into_iter().collect(), ..Default::default() };
            match save() {
                Ok(e) => {
                    o.note = Some(trf!("Saved “{name}” to the server", name = e.name));
                    let _ = done.send(e);
                }
                Err(Fail::Cancelled) => {}
                Err(e) => o.errors.push(trf!("Couldn't save “{name}”: {e}", name = at.file_name(), e)),
            }
            o
        });
        if let Ok(e) = result.recv() {
            remote = e;
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::sync::Mutex;

    pub struct Bench {
        pub dir: PathBuf,
        pub tx: Tx,
        rx: Mutex<mpsc::Receiver<Event>>,
    }

    impl Bench {
        pub fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("sombra-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let (s, rx) = mpsc::channel();
            let s = Mutex::new(s);
            Self { dir, tx: Arc::new(move |e| s.lock().unwrap().send(e).unwrap()), rx: Mutex::new(rx) }
        }
        pub fn file(&self, p: &str, text: &str) -> Loc {
            let p = self.dir.join(p);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, text).unwrap();
            Loc::Local(p)
        }
        pub fn at(&self, p: &str) -> Loc {
            Loc::Local(self.dir.join(p))
        }
        pub fn read(&self, p: &str) -> Option<String> {
            fs::read_to_string(self.dir.join(p)).ok()
        }
        /// Run to the end, answering questions. Gives the error and the undo.
        pub fn wait(&self, answers: &[(Choice, bool)]) -> (Option<String>, Option<Undo>) {
            let mut answers = answers.iter();
            loop {
                match self.rx.lock().unwrap().recv_timeout(Duration::from_secs(20)).expect("the job hung") {
                    Event::Ask(q) => q.reply.send(*answers.next().expect("an unexpected question")).unwrap(),
                    Event::End { error, undo, .. } => {
                        assert!(answers.next().is_none(), "a question wasn't asked");
                        return (error, undo);
                    }
                    _ => {}
                }
            }
        }
        pub fn no_parts(&self) {
            fn walk(d: &Path) {
                for e in fs::read_dir(d).unwrap().flatten() {
                    assert!(!e.file_name().to_string_lossy().ends_with(".part"), "{e:?} left behind");
                    if e.file_type().unwrap().is_dir() {
                        walk(&e.path());
                    }
                }
            }
            walk(&self.dir);
        }
    }

    #[test]
    fn copies_and_conflicts() {
        let b = Bench::new("copy");
        let (a, d) = (b.file("s/a.txt", "new"), b.at("d"));
        b.file("s/sub/x", "x");
        b.file("d/a.txt", "old");
        transfer(&b.tx, vec![a.clone()], d.clone(), false);
        b.wait(&[(Choice::Skip, false)]);
        assert_eq!(b.read("d/a.txt").unwrap(), "old");
        transfer(&b.tx, vec![a.clone()], d.clone(), false);
        b.wait(&[(Choice::KeepBoth, false)]);
        assert_eq!((b.read("d/a.txt").unwrap(), b.read("d/a (2).txt").unwrap()), ("old".into(), "new".into()));
        transfer(&b.tx, vec![a.clone()], d.clone(), false);
        b.wait(&[(Choice::Replace, false)]);
        assert_eq!(b.read("d/a.txt").unwrap(), "new");
        // pasting next to the original makes a copy, without asking
        transfer(&b.tx, vec![a.clone()], b.at("s"), false);
        b.wait(&[]);
        assert_eq!(b.read("s/a (2).txt").unwrap(), "new");
        // and moving to where it is does nothing
        transfer(&b.tx, vec![a], b.at("s"), true);
        b.wait(&[]);
        assert_eq!(b.read("s/a.txt").unwrap(), "new");
        b.no_parts();
    }

    #[test]
    fn merging_folders() {
        let b = Bench::new("merge");
        b.file("s/f/same", "new");
        b.file("s/f/only-new", "n");
        b.file("d/f/same", "old");
        b.file("d/f/only-old", "o");
        transfer(&b.tx, vec![b.at("s/f")], b.at("d"), true);
        b.wait(&[(Choice::Replace, false), (Choice::Skip, false)]);
        assert_eq!(b.read("d/f/same").unwrap(), "old");
        assert_eq!(b.read("d/f/only-old").unwrap(), "o");
        assert_eq!(b.read("d/f/only-new").unwrap(), "n");
        // what was skipped is still where it was
        assert_eq!(b.read("s/f/same").unwrap(), "new");
        assert_eq!(b.read("s/f/only-new"), None);
    }

    #[test]
    fn not_into_itself() {
        let b = Bench::new("self");
        b.file("f/sub/x", "x");
        std::os::unix::fs::symlink(b.dir.join("f/sub"), b.dir.join("link")).unwrap();
        for to in ["f", "f/sub", "link"] {
            for mv in [true, false] {
                transfer(&b.tx, vec![b.at("f")], b.at(to), mv);
                assert!(b.wait(&[]).0.unwrap().contains("inside itself"));
            }
        }
        assert_eq!(b.read("f/sub/x").unwrap(), "x");
    }

    #[test]
    fn links_stay_links() {
        let b = Bench::new("links");
        b.file("out/keep", "k");
        fs::create_dir_all(b.dir.join("s")).unwrap();
        std::os::unix::fs::symlink(b.dir.join("out"), b.dir.join("s/l")).unwrap();
        transfer(&b.tx, vec![b.at("s")], b.at("out"), false);
        assert_eq!(b.wait(&[]).0, None);
        assert!(fs::symlink_metadata(b.dir.join("out/s/l")).unwrap().is_symlink());
        delete(&b.tx, vec![b.at("s")], vec![]);
        b.wait(&[]);
        assert_eq!(b.read("out/keep").unwrap(), "k");
        assert!(!b.dir.join("s").exists());
    }

    /// /dev/shm is another drive on nearly every Linux
    #[test]
    fn moves_between_drives() {
        let b = Bench::new("drives");
        let far = PathBuf::from(format!("/dev/shm/sombra-{}", std::process::id()));
        if fs::create_dir_all(&far).is_err() || same_drive(&Loc::Local(b.dir.clone()), &Loc::Local(far.clone())) {
            return;
        }
        b.file("s/f/a", "a");
        b.file("s/f/g/b", "b");
        transfer(&b.tx, vec![b.at("s/f")], Loc::Local(far.clone()), true);
        let (error, undo_it) = b.wait(&[]);
        assert_eq!(error, None);
        assert_eq!(fs::read_to_string(far.join("f/g/b")).unwrap(), "b");
        assert!(!b.dir.join("s/f").exists());
        undo(&b.tx, undo_it.unwrap(), Way::Undone);
        assert_eq!(b.wait(&[]).0, None);
        assert_eq!(b.read("s/f/g/b").unwrap(), "b");
        assert!(!far.join("f").exists());

        // something unreadable halfway: the originals stay and the copy goes
        std::os::unix::net::UnixListener::bind(b.dir.join("s/f/sock")).unwrap();
        transfer(&b.tx, vec![b.at("s/f")], Loc::Local(far.clone()), true);
        assert!(b.wait(&[]).0.is_some());
        assert_eq!((b.read("s/f/a").unwrap(), b.read("s/f/g/b").unwrap()), ("a".into(), "b".into()));
        assert!(!far.join("f").exists());
        fs::remove_dir_all(far).unwrap();
    }

    #[test]
    fn archives() {
        if Command::new("bsdtar").arg("--version").output().is_err() {
            return;
        }
        let b = Bench::new("tar");
        b.file("@a.txt", "hello");
        b.file("d/-b", "there");
        compress(&b.tx, vec![b.dir.join("@a.txt"), b.dir.join("d")], b.dir.join("x.tar.gz"), String::new());
        assert_eq!(b.wait(&[]).0, None);
        extract(&b.tx, vec![b.dir.join("x.tar.gz")], String::new());
        assert_eq!(b.wait(&[]).0, None);
        assert_eq!((b.read("x/@a.txt").unwrap(), b.read("x/d/-b").unwrap()), ("hello".into(), "there".into()));
        compress(&b.tx, vec![b.dir.join("@a.txt")], b.dir.join("locked.zip"), " secret ".into());
        assert_eq!(b.wait(&[]).0, None);
        extract(&b.tx, vec![b.dir.join("locked.zip")], "wrong".into());
        assert!(b.wait(&[]).0.is_some());
        assert!(!b.dir.join("locked").exists());
        extract(&b.tx, vec![b.dir.join("locked.zip")], " secret ".into());
        assert_eq!(b.wait(&[]).0, None);
        assert_eq!(b.read("locked/@a.txt").unwrap(), "hello");
        b.file("bad.zip", "not a zip");
        extract(&b.tx, vec![b.dir.join("bad.zip")], String::new());
        assert!(b.wait(&[]).0.is_some());
        assert!(!b.dir.join("bad").exists());
    }

    #[test]
    fn trash_and_back() {
        // the only test that touches XDG_DATA_HOME
        let b = Bench::new("trash");
        std::env::set_var("XDG_DATA_HOME", b.dir.join("data"));
        b.file("50% é.txt", "1");
        trash(&b.tx, vec![b.dir.join("50% é.txt")]);
        let (_, first) = b.wait(&[]);
        b.file("50% é.txt", "2");
        trash(&b.tx, vec![b.dir.join("50% é.txt")]);
        let (_, second) = b.wait(&[]);
        assert_eq!(b.read("data/Trash/files/50% é.txt").unwrap(), "1");
        assert_eq!(trash_origin(&b.dir.join("data/Trash/files/50% é.txt")).unwrap(), b.dir.join("50% é.txt"));
        undo(&b.tx, second.unwrap(), Way::Undone);
        let (_, again) = b.wait(&[]);
        assert_eq!(b.read("50% é.txt").unwrap(), "2");
        // redo, and undo that
        undo(&b.tx, again.unwrap(), Way::Redone);
        let (_, back) = b.wait(&[]);
        assert!(b.read("50% é.txt").is_none());
        undo(&b.tx, back.unwrap(), Way::Undone);
        b.wait(&[]);
        assert_eq!(b.read("50% é.txt").unwrap(), "2");
        undo(&b.tx, first.unwrap(), Way::Undone);
        b.wait(&[(Choice::KeepBoth, false)]);
        assert_eq!(b.read("50% é (2).txt").unwrap(), "1");
        assert_eq!(fs::read_dir(b.dir.join("data/Trash/info")).unwrap().count(), 0);
        let mount = b.dir.join("disk");
        let root = mount.join(format!(".Trash-{}", uid()));
        fs::create_dir_all(root.join("files")).unwrap();
        fs::create_dir_all(root.join("info")).unwrap();
        let file = root.join("files/a");
        let info = root.join("info/a.trashinfo");
        fs::write(&file, "test").unwrap();
        fs::write(&info, "[Trash Info]\nPath=old/a\n").unwrap();
        assert_eq!(trash_origin(&file), Some(mount.join("old/a")));
        trash(&b.tx, vec![b.dir.join("50% é.txt")]);
        b.wait(&[]);
        assert_eq!(crate::actions::trash_entries(std::slice::from_ref(&mount)).unwrap().len(), 2);
        empty_trash(&b.tx, vec![mount]);
        assert_eq!(b.wait(&[]).0, None);
        assert!(!file.exists() && !info.exists());
        assert_eq!(fs::read_dir(b.dir.join("data/Trash/files")).unwrap().count(), 0);
    }
}

/// Against a real server: FLAMENCO_FILES_SMB=user:password@host:port/share cargo test samba
#[cfg(test)]
mod samba {
    use super::tests::Bench;
    use super::*;
    use crate::vfs::{set_login, Login};

    #[test]
    fn round_trip() {
        let Ok(spec) = std::env::var("FLAMENCO_FILES_SMB") else { return };
        let (who, place) = spec.split_once('@').unwrap();
        let (user, password) = who.split_once(':').unwrap();
        let (host, share) = place.split_once('/').unwrap();
        let mut v = Vfs::default();
        set_login(host, Login { user: user.into(), password: "wrong".into(), ..Default::default() });
        assert_eq!(v.list(&Loc::server(host).join(share)), Err(Fail::Auth(host.into())));
        set_login(host, Login { user: user.into(), password: password.into(), ..Default::default() });
        let shares = v.list(&Loc::server(host)).unwrap();
        assert!(shares.iter().any(|s| s.name.eq_ignore_ascii_case(share)), "{shares:?}");

        let top = Loc::server(host).join(share).join(&format!("sombra test {}", std::process::id()));
        v.mkdir(&top).unwrap();
        assert!(v.exists(&top).unwrap() && !v.exists(&top.join("nope")).unwrap());
        let b = Bench::new("samba");
        let big: String = (0..700_000).map(|i| format!("{i} ")).collect();
        b.file("f/big é.bin", &big);
        b.file("f/sub/small", "s");
        b.file("f/empty", "");
        let run = |items: Vec<Loc>, to: &Loc, mv: bool, answers: &[(Choice, bool)]| {
            transfer(&b.tx, items, to.clone(), mv);
            assert_eq!(b.wait(answers).0, None);
        };
        run(vec![b.at("f")], &top, false, &[]);
        let there = v.stat(&top.join("f").join("big é.bin")).unwrap();
        assert_eq!(there.size, big.len() as u64);
        fs::create_dir(b.dir.join("back")).unwrap();
        run(vec![top.join("f")], &b.at("back"), false, &[]);
        assert!(b.read("back/f/big é.bin").unwrap() == big && b.read("back/f/empty").unwrap().is_empty());
        // on the server: copy next to itself, move, replace, delete
        run(vec![top.join("f").join("sub").join("small")], &top.join("f").join("sub"), false, &[]);
        assert!(v.exists(&top.join("f").join("sub").join("small (2)")).unwrap());
        run(vec![top.join("f").join("sub")], &top, true, &[]);
        assert!(v.exists(&top.join("sub").join("small")).unwrap());
        b.file("small", "newer");
        run(vec![b.at("small")], &top.join("sub"), false, &[(Choice::Replace, false)]);
        assert_eq!(v.stat(&top.join("sub").join("small")).unwrap().size, 5);
        run(vec![top.join("sub")], &b.at("back"), true, &[]);
        assert_eq!(b.read("back/sub/small").unwrap(), "newer");
        assert!(!v.exists(&top.join("sub")).unwrap());
        let _ = v.space(&top); // test servers make these numbers up
        v.new_file(&top.join("n")).unwrap();
        assert_eq!(v.new_file(&top.join("n")), Err(Fail::Exists));
        delete(&b.tx, vec![top.clone()], vec![]);
        assert_eq!(b.wait(&[]).0, None);
        assert!(!v.exists(&top).unwrap());
        b.no_parts();
    }
}
