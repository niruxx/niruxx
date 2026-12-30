//! Local file actions shared by the menus and background jobs.
use crate::lang::tr;
use crate::loc::{self, Loc};
use crate::vfs::{self, Fail, Res};
use crate::{trf, util};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn candidates(dir: PathBuf, executable: bool) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().as_encoded_bytes().starts_with(b"."))
        .filter(|e| e.metadata().is_ok_and(|m| m.is_file() && (!executable || m.mode() & 0o111 != 0)))
        .map(|e| e.path())
        .collect();
    paths.sort();
    paths
}

pub fn template(source: &Path, dest: &Path) -> Res<()> {
    let mut input = fs::File::open(source)?;
    let mut output = fs::File::create_new(dest)?;
    std::io::copy(&mut input, &mut output).inspect_err(|_| {
        let _ = fs::remove_file(dest);
    })?;
    Ok(())
}

pub fn batch_name(name: &str, dir: bool, index: usize, pattern: &str, find: &str, replacement: &str, date: &str) -> String {
    if !find.is_empty() {
        return name.replace(find, replacement);
    }
    let (stem, ext) = if dir { (name, "") } else { util::split_ext(name) };
    pattern.replace("[n]", &index.to_string()).replace("[date]", date).replace("[original]", stem) + ext
}

pub fn rename(pairs: Vec<(PathBuf, PathBuf)>) -> Res<()> {
    for (_, to) in &pairs {
        if fs::symlink_metadata(to).is_ok() {
            return Err(Fail::Exists);
        }
    }
    for (i, (from, to)) in pairs.iter().enumerate() {
        if let Err(e) = vfs::rename_new(from, to) {
            let mut failed = false;
            for (old, new) in pairs[..i].iter().rev() {
                failed |= vfs::rename_new(new, old).is_err();
            }
            return Err(if failed { Fail::Other(tr("Some files could not be renamed back").into()) } else { e.into() });
        }
    }
    Ok(())
}

// Traverse directories first, before potentially taking away search permission.
// Never follow links or make a data file executable just because its folder is.
pub fn permissions(root: &Path, mode: u32) -> Res<()> {
    if !fs::symlink_metadata(root)?.is_dir() {
        return Err(Fail::NotFound);
    }
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            permissions(&path, mode)?;
        } else if !meta.is_file() {
            continue;
        }
        let bits = if meta.is_file() && meta.mode() & 0o111 == 0 { mode & !0o111 } else { mode };
        fs::set_permissions(path, fs::Permissions::from_mode(bits))?;
    }
    Ok(())
}

// GVFS handles authentication. Keep the window and all launched editors unprivileged.
pub fn admin(path: &Path) -> Result<PathBuf, String> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or(tr("No runtime directory"))?;
    let gvfs = PathBuf::from(runtime).join("gvfs");
    let mounted = || {
        fs::read_dir(&gvfs)
            .ok()?
            .flatten()
            .find(|e| e.file_name().as_encoded_bytes().starts_with(b"admin:") && e.path().is_dir())
            .map(|e| e.path())
    };
    let root = if let Some(root) = mounted() {
        root
    } else {
        let result = Command::new("gio").args(["mount", "admin:///"]).output().map_err(|e| e.to_string())?;
        mounted().ok_or_else(|| {
            let error = String::from_utf8_lossy(&result.stderr);
            trf!("Could not mount admin:/// with GVFS: {error}", error = error.trim())
        })?
    };
    Ok(root.join(path.strip_prefix("/").map_err(|e| e.to_string())?))
}

pub fn trash_roots(mounts: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots = vec![loc::trash_files()];
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    let private = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.uid() == uid);
    for mount in mounts {
        let shared = mount.join(".Trash");
        let mut dirs = vec![mount.join(format!(".Trash-{uid}"))];
        if fs::symlink_metadata(&shared).is_ok_and(|m| m.is_dir() && m.mode() & 0o1000 != 0) {
            dirs.push(shared.join(uid.to_string()));
        }
        for dir in dirs {
            let files = dir.join("files");
            if private(&dir) && private(&files) && private(&dir.join("info")) && !roots.contains(&files) {
                roots.push(files);
            }
        }
    }
    roots
}

pub fn trash_entries(mounts: &[PathBuf]) -> Res<Vec<vfs::Entry>> {
    let mut entries = Vec::new();
    for root in trash_roots(mounts) {
        match vfs::Vfs::default().list(&Loc::Local(root)) {
            Ok(list) => entries.extend(list),
            Err(Fail::NotFound) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::tests::Bench;

    #[test]
    fn batch_names_and_rollback() {
        assert_eq!(batch_name("a.tar.gz", false, 2, "[original] [n] [date]", "", "", "2026-12-28"), "a 2 2026-12-28.tar.gz");
        assert_eq!(batch_name("a.txt", true, 1, "Folder [n]", "", "", ""), "Folder 1");
        assert_eq!(batch_name("a b.txt", false, 2, "", " ", "-", ""), "a-b.txt");
        let b = Bench::new("batch");
        b.file("a", "one");
        b.file("b", "two");
        let pair = |a: &str, c: &str| (b.dir.join(a), b.dir.join(c));
        assert_eq!(rename(vec![pair("a", "x"), pair("b", "a")]), Err(Fail::Exists));
        assert!(rename(vec![pair("a", "x"), pair("missing", "y")]).is_err());
        assert_eq!(b.read("a").as_deref(), Some("one"));
        rename(vec![pair("a", "x"), pair("b", "y")]).unwrap();
        assert_eq!(b.read("y").as_deref(), Some("two"));
    }

    #[test]
    fn templates_scripts_and_permissions() {
        let b = Bench::new("actions");
        b.file("sub/document", "sample");
        b.file("outside", "private");
        let dir = b.dir.join("sub");
        let source = dir.join("document");
        let script = dir.join("script");
        template(&source, &script).unwrap();
        assert!(template(&source, &script).is_err());
        assert_eq!(b.read("sub/script").as_deref(), Some("sample"));
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(candidates(dir.clone(), true), vec![script.clone()]);
        let outside = b.dir.join("outside");
        std::os::unix::fs::symlink(&outside, dir.join("link")).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().mode() & 0o777;
        let before = mode(&outside);
        permissions(&dir, 0o750).unwrap();
        assert_eq!(mode(&outside), before);
        assert_eq!(mode(&source), 0o640);
        assert_eq!(mode(&script), 0o750);
    }
}
