//! The few things asked of the C library and the system: other encodings, dates, the trash.

use crate::config;
use crate::files;
use std::ffi::{CStr, CString};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Convert between encodings by name. None if a character has no place in the new one.
pub fn convert(bytes: &[u8], from: &str, to: &str) -> Option<Vec<u8>> {
    let (from, to) = (CString::new(from).ok()?, CString::new(to).ok()?);
    // SAFETY: both names are C strings; the result is checked before use
    let cd = unsafe { libc::iconv_open(to.as_ptr(), from.as_ptr()) };
    if cd as isize == -1 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() * 2 + 16);
    let mut left = bytes.len();
    let mut input = bytes.as_ptr() as *mut libc::c_char; // iconv only reads it
    let mut finish = false;
    let ok = loop {
        let mut buffer = [0u8; 8192];
        let (mut to, mut room) = (buffer.as_mut_ptr() as *mut libc::c_char, buffer.len());
        // SAFETY: the pointers and lengths describe `bytes` and `buffer`; a null input ends the text
        let r = unsafe {
            let from = if finish { std::ptr::null_mut() } else { &mut input };
            libc::iconv(cd, from, &mut left, &mut to, &mut room)
        };
        out.extend_from_slice(&buffer[..buffer.len() - room]);
        let full = r == usize::MAX && io::Error::last_os_error().raw_os_error() == Some(libc::E2BIG);
        // a count above 0 means characters were swapped for similar ones
        if r != 0 && !full {
            break false;
        }
        if full {
            continue;
        }
        if finish {
            break true;
        }
        finish = true;
    };
    // SAFETY: `cd` is open, and not used again
    unsafe { libc::iconv_close(cd) };
    ok.then_some(out)
}

/// The time now, in a strftime format and the user's language.
pub fn date(format: &str) -> String {
    static LOCALE: std::sync::Once = std::sync::Once::new();
    // SAFETY: called once, from the main thread, with constant arguments
    LOCALE.call_once(|| unsafe {
        libc::setlocale(libc::LC_TIME, c"".as_ptr());
    });
    let Ok(f) = CString::new(format) else { return String::new() };
    let mut out = [0u8; 512];
    // SAFETY: `tm` is written by localtime_r before strftime reads it, and `out` has the length given
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return String::new();
        }
        if libc::strftime(out.as_mut_ptr().cast(), out.len(), f.as_ptr(), &tm) == 0 {
            return String::new();
        }
    }
    CStr::from_bytes_until_nul(&out).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// `2026-01-31T12:00:00Z`, as desktop files store it.
pub fn utc(t: SystemTime) -> String {
    let s = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, s) = (s / 86_400, s % 86_400);
    // Howard Hinnant's civil_from_days
    let z = days + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + (month <= 2) as u64;
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

pub use flamenco_ui::paths::has;

/// Move a file or folder to the trash, as freedesktop.org describes it.
pub fn trash(path: &Path) -> io::Result<()> {
    let home = config::data_home().join("Trash");
    match trash_in(path, &home, path) {
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            // another file system has its own trash, at its top
            let device = |p: &Path| std::fs::symlink_metadata(p).map(|m| m.dev()).ok();
            let own = device(path);
            let top = path.ancestors().skip(1).take_while(|p| device(p) == own).last().ok_or(e)?;
            // SAFETY: getuid can't fail
            let uid = unsafe { libc::getuid() };
            trash_in(path, &top.join(format!(".Trash-{uid}")), path.strip_prefix(top).unwrap_or(path))
        }
        r => r,
    }
}

fn trash_in(path: &Path, bin: &Path, shown: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    for d in ["files", "info"] {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(bin.join(d))?;
    }
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let text = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", files::escape(shown), date("%Y-%m-%dT%H:%M:%S"));
    for n in 1..10_000 {
        let mut free = name.to_owned();
        if n > 1 {
            free.push(format!(".{n}"));
        }
        let mut note = free.clone();
        note.push(".trashinfo");
        let (info, to): (PathBuf, PathBuf) = (bin.join("info").join(note), bin.join("files").join(free));
        // making the note first reserves the name
        match std::fs::File::create_new(&info) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
            Ok(mut f) => {
                let done = if to.symlink_metadata().is_ok() {
                    Err(io::ErrorKind::AlreadyExists.into())
                } else {
                    io::Write::write_all(&mut f, text.as_bytes()).and_then(|()| std::fs::rename(path, &to))
                };
                if done.is_err() {
                    let _ = std::fs::remove_file(&info);
                }
                match done {
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    r => return r,
                }
            }
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodings() {
        assert_eq!(convert("Привет".as_bytes(), "UTF-8", "WINDOWS-1251").unwrap(), b"\xcf\xf0\xe8\xe2\xe5\xf2");
        assert_eq!(convert(b"\x93\xfa\x96\x7b", "SHIFT_JIS", "UTF-8").unwrap(), "日本".as_bytes());
        assert_eq!(convert("日".as_bytes(), "UTF-8", "WINDOWS-1251"), None);
        let long = "é".repeat(20_000);
        let there = convert(long.as_bytes(), "UTF-8", "ISO-8859-15").unwrap();
        assert_eq!((there.len(), convert(&there, "ISO-8859-15", "UTF-8").unwrap()), (20_000, long.into_bytes()));
    }

    #[test]
    fn dates() {
        let at = |s| utc(UNIX_EPOCH + std::time::Duration::from_secs(s));
        assert_eq!((at(0).as_str(), at(1_709_210_096).as_str()), ("1970-01-01T00:00:00Z", "2024-02-29T12:34:56Z"));
        assert_eq!(date("%Y").len(), 4);
    }

    #[test]
    fn trash_keeps_everything() {
        let d = std::env::temp_dir().join(format!("flamenco-edit-trash-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for text in ["one", "two"] {
            std::fs::write(d.join("a b.txt"), text).unwrap();
            trash_in(&d.join("a b.txt"), &d.join("bin"), &d.join("a b.txt")).unwrap();
        }
        assert_eq!(std::fs::read_to_string(d.join("bin/files/a b.txt")).unwrap(), "one");
        assert_eq!(std::fs::read_to_string(d.join("bin/files/a b.txt.2")).unwrap(), "two");
        assert!(std::fs::read_to_string(d.join("bin/info/a b.txt.trashinfo")).unwrap().contains("a%20b.txt\nDeletionDate=20"));
        std::fs::remove_dir_all(d).unwrap();
    }
}
