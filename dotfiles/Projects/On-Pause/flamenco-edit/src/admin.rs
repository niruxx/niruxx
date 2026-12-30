//! Saving files that belong to the system. Quill itself never gets more rights: polkit asks
//! for the password, and then only GLib's own `gio save` runs with them.

use crate::document::Encoding;
use std::io::{self, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

const PKEXEC: &str = "/usr/bin/pkexec";
const GIO: &str = "/usr/bin/gio";

pub struct Save {
    pub id: u64,
    pub version: u64,
    pub path: PathBuf,
    pub format: (Encoding, bool),
    /// when the file was written last, or None for a new one
    pub stamp: Option<SystemTime>,
    pub bytes: Vec<u8>,
    pub backup: bool,
}

pub fn available() -> bool {
    Path::new(PKEXEC).is_file() && Path::new(GIO).is_file()
}

/// What GLib knows a version of a file by.
fn etag(path: &Path) -> io::Result<String> {
    let info = Command::new(GIO).args(["info", "-a", "etag::value", "--"]).arg(path).output()?;
    let said = String::from_utf8_lossy(&info.stdout);
    let tag = said.lines().find_map(|l| l.trim().strip_prefix("etag::value: ")).filter(|t| !t.is_empty());
    tag.map(str::to_owned).ok_or_else(|| io::Error::other("the file's version can't be checked"))
}

impl Save {
    /// The command that writes the file, once it's sure the file is still the one we know.
    fn command(&self) -> io::Result<Command> {
        let mut c = Command::new(PKEXEC);
        c.args(["--disable-internal-agent", GIO, "save"]);
        let path = match self.stamp {
            Some(stamp) => {
                let path = self.path.canonicalize()?;
                let tag = etag(&path)?;
                let meta = path.metadata()?;
                if !meta.is_file() || meta.modified()? != stamp {
                    return Err(io::Error::other("the file changed meanwhile"));
                }
                // checked again after the password, which can take a while
                c.args(["--etag", &tag]);
                if self.backup {
                    c.arg("--backup");
                }
                path
            }
            None => {
                let (Some(dir), Some(name)) = (self.path.parent(), self.path.file_name()) else {
                    return Err(io::Error::other("that isn't a file name"));
                };
                c.arg("--create");
                dir.canonicalize()?.join(name)
            }
        };
        c.arg("--").arg(path);
        Ok(c)
    }

    pub fn write(&self) -> io::Result<()> {
        let mut c = self.command()?;
        // all of it in a file first, so a failed transfer can't leave half of it there
        let mut input = tempfile::tempfile()?;
        input.write_all(&self.bytes)?;
        input.rewind()?;
        if !c.stdin(input).status()?.success() {
            return Err(io::Error::other("it wasn't allowed, or it couldn't be written"));
        }
        if std::fs::read(&self.path)? != self.bytes {
            return Err(io::Error::other("the file isn't what was written"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(path: &Path, stamp: Option<SystemTime>) -> Save {
        Save { id: 0, version: 0, path: path.to_owned(), format: (Encoding::Utf8, false), stamp, bytes: vec![], backup: true }
    }

    #[test]
    fn asks_only_for_the_file_it_knows() {
        if !available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("-f");
        std::fs::write(&file, "x").unwrap();
        assert!(job(&file, Some(SystemTime::UNIX_EPOCH)).command().unwrap_err().to_string().contains("changed"));
        let known = file.metadata().unwrap().modified().unwrap();
        let c = job(&file, Some(known)).command().unwrap();
        let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!((&args[..4], &args[5..7]), (&["--disable-internal-agent", GIO, "save", "--etag"].map(String::from)[..], &["--backup", "--"].map(String::from)[..]));
        let c = job(&dir.path().join("new"), None).command().unwrap();
        assert!(c.get_args().any(|a| a == "--create"));
    }

    /// What would run with the rights, here without them.
    #[test]
    fn gio_writes_what_it_gets() {
        if !available() {
            return;
        }
        let run = |s: &Save| {
            let c = s.command().unwrap();
            let mut args = c.get_args().skip(1);
            let mut plain = Command::new(args.next().unwrap());
            let mut input = tempfile::tempfile().unwrap();
            input.write_all(&s.bytes).unwrap();
            input.rewind().unwrap();
            plain.args(args).stdin(input).stderr(std::process::Stdio::null()).status().unwrap().success()
        };
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a conf");
        std::fs::write(&file, "old").unwrap();
        let stamp = file.metadata().unwrap().modified().unwrap();
        assert!(run(&Save { bytes: b"new\n".to_vec(), ..job(&file, Some(stamp)) }));
        assert_eq!(std::fs::read(&file).unwrap(), b"new\n");
        assert_eq!(std::fs::read(dir.path().join("a conf~")).unwrap(), b"old");
        let fresh = job(&dir.path().join("fresh"), None);
        assert!(run(&Save { bytes: b"1".to_vec(), ..job(&fresh.path, None) }));
        assert_eq!(std::fs::read(&fresh.path).unwrap(), b"1");
        // a file that turned up meanwhile stays as it is
        assert!(!run(&Save { bytes: b"2".to_vec(), ..job(&fresh.path, None) }));
        assert_eq!(std::fs::read(&fresh.path).unwrap(), b"1");
    }
}
