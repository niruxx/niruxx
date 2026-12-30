//! How sizes, dates and names are written.

use crate::{trf, trn};

/// Decimal, as drives are sold: 412.6 GB
pub fn size(bytes: u64) -> String {
    if bytes < 1000 {
        return trn!(bytes, "{n} byte", "{n} bytes");
    }
    let (mut v, mut unit) = (bytes as f64 / 1000.0, 0);
    while v >= 999.95 && unit < 4 {
        v /= 1000.0;
        unit += 1;
    }
    format!("{v:.1} {}", ["KB", "MB", "GB", "TB", "PB"][unit])
}

pub fn items(n: usize) -> String {
    trn!(n, "{n} item", "{n} items")
}
pub fn files(n: usize) -> String {
    trn!(n, "{n} file", "{n} files")
}
pub fn folders(n: usize) -> String {
    trn!(n, "{n} folder", "{n} folders")
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// `2026-01-02T03:04:05.678Z` or `2026-01-02T03:04:05+01:00`
pub fn stamp(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i32>().ok();
    // SAFETY: tm is plain numbers, and timegm only reads and tidies them
    let secs = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        (tm.tm_year, tm.tm_mon, tm.tm_mday) = (n(0, 4)? - 1900, n(5, 7)? - 1, n(8, 10)?);
        (tm.tm_hour, tm.tm_min, tm.tm_sec) = (n(11, 13)?, n(14, 16)?, n(17, 19)?);
        libc::timegm(&mut tm) as i64
    };
    let zone = s.get(19..)?.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let away = match zone.split_once(':') {
        Some((h, m)) => h.parse::<i64>().ok()? * 3600 + m.parse::<i64>().ok()? * 60 * if h.starts_with('-') { -1 } else { 1 },
        None => 0,
    };
    Some(secs - away)
}

/// Midnight, here, at the start of a day written as 2026-01-31.
pub fn day(s: &str) -> Option<i64> {
    let mut p = s.trim().splitn(3, '-').map(|n| n.parse::<i32>().ok());
    let (y, m, d) = (p.next()??, p.next()??, p.next()??);
    if !(1970..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let (at, back) = midnight(y, m, d);
    // 31 February would be a day in March
    (back == d).then_some(at)
}

/// Midnight at the end of a day.
pub fn day_after(s: &str) -> Option<i64> {
    let at = day(s)?;
    let d = |f| date(at, f).parse().unwrap_or(1);
    Some(midnight(d("%Y"), d("%m"), d("%d") + 1).0)
}

/// Midnight on a day that may be out of the month's range, and which day that is.
fn midnight(y: i32, m: i32, d: i32) -> (i64, i32) {
    // SAFETY: tm is plain numbers, and mktime only reads and tidies them
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        (tm.tm_year, tm.tm_mon, tm.tm_mday, tm.tm_isdst) = (y - 1900, m - 1, d, -1);
        let t = libc::mktime(&mut tm);
        (t as i64, tm.tm_mday)
    }
}

/// Midnight today, moved by some days, and the firsts of this month and this year.
pub fn days_ago(n: i32) -> i64 {
    let d = |f| date(now(), f).parse().unwrap_or(1);
    midnight(d("%Y"), d("%m"), d("%d") - n).0
}
pub fn month_start() -> i64 {
    day(&date(now(), "%Y-%m-01")).unwrap_or(0)
}
pub fn year_start() -> i64 {
    day(&date(now(), "%Y-01-01")).unwrap_or(0)
}

/// rwxr-xr-x, with a d for folders, as ls writes it
pub fn mode(mode: u32, dir: bool) -> String {
    let bits = (0..9).map(|i| if mode & (0o400 >> i) != 0 { "rwx".as_bytes()[i % 3] as char } else { '-' });
    std::iter::once(if dir { 'd' } else { '-' }).chain(bits).collect()
}

/// strftime in local time
pub fn date(secs: i64, format: &str) -> String {
    let Ok(f) = std::ffi::CString::new(format) else { return String::new() };
    let mut buf = [0u8; 128];
    // SAFETY: localtime_r fills `tm`; strftime writes at most buf.len() bytes and says how many
    let n = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&(secs as libc::time_t), &mut tm).is_null() {
            return String::new();
        }
        libc::strftime(buf.as_mut_ptr().cast(), buf.len(), f.as_ptr(), &tm)
    };
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// For lists: a time today, a day this year, or the whole date.
pub fn when(secs: i64, h24: bool) -> String {
    if secs <= 0 {
        return "—".into();
    }
    let now = now();
    let day = |s| date(s, "%Y-%j");
    let clock = if h24 { "%H:%M" } else { "%-I:%M %p" };
    if day(secs) == day(now) {
        trf!("Today, {time}", time = date(secs, clock))
    } else if day(secs) == day(now - 86400) {
        trf!("Yesterday, {time}", time = date(secs, clock))
    } else if date(secs, "%Y") == date(now, "%Y") {
        date(secs, &format!("%-d %b, {clock}"))
    } else {
        date(secs, "%-d %b %Y")
    }
}

/// `photo.tar.gz` → (`photo`, `.tar.gz`)
pub fn split_ext(name: &str) -> (&str, &str) {
    let Some(i) = name.rfind('.').filter(|i| *i > 0) else { return (name, "") };
    let ext = &name[i + 1..];
    if ext.is_empty() || ext.len() > 5 || !ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return (name, "");
    }
    let i = name[..i].strip_suffix(".tar").filter(|s| !s.is_empty()).map_or(i, str::len);
    name.split_at(i)
}

/// `name (2).ext`, and after that `name (3).ext`
pub fn next_name(name: &str) -> String {
    let (base, ext) = split_ext(name);
    let numbered = base.strip_suffix(')').and_then(|b| b.rsplit_once(" (")).and_then(|(b, n)| Some((b, n.parse::<u32>().ok()?)));
    match numbered {
        Some((b, n)) if n < u32::MAX => format!("{b} ({}){ext}", n + 1),
        _ => format!("{base} (2){ext}"),
    }
}

/// a2 before a10, ignoring case
pub fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let key = |s: &str| s.chars().flat_map(char::to_lowercase).collect::<Vec<_>>();
    let (x, y) = (key(a), key(b));
    let (mut i, mut j) = (0, 0);
    while i < x.len() && j < y.len() {
        if x[i].is_ascii_digit() && y[j].is_ascii_digit() {
            let run = |v: &[char], mut k: usize| {
                let start = k;
                while v.get(k).is_some_and(char::is_ascii_digit) {
                    k += 1;
                }
                let digits: String = v[start..k].iter().collect();
                (digits.trim_start_matches('0').to_owned(), k)
            };
            let ((m, ni), (n, nj)) = (run(&x, i), run(&y, j));
            let o = m.len().cmp(&n.len()).then(m.cmp(&n));
            if o.is_ne() {
                return o;
            }
            (i, j) = (ni, nj);
        } else if x[i] != y[j] {
            return x[i].cmp(&y[j]);
        } else {
            i += 1;
            j += 1;
        }
    }
    (x.len() - i).cmp(&(y.len() - j)).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(next_name("a.tar.gz"), "a (2).tar.gz");
        assert_eq!(next_name("a (2).txt"), "a (3).txt");
        assert_eq!(next_name(".bashrc"), ".bashrc (2)");
        assert_eq!(next_name("v1. final draft"), "v1. final draft (2)");
        let mut v = ["a10", "B1", "a2", "a02b", "A2"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["A2", "a2", "a02b", "a10", "B1"]);
    }

    #[test]
    fn dates() {
        assert_eq!(stamp("2026-01-02T03:04:05.5Z"), Some(1767323045));
        assert_eq!(stamp("2026-01-02T03:04:05+01:00"), Some(1767323045 - 3600));
        assert_eq!(stamp("2026-01-02"), None);
        assert_eq!(date(day("2026-3-1").unwrap(), "%Y-%m-%d %H:%M"), "2026-03-01 00:00");
        assert_eq!((day("2026-02-31"), day("2026-13-01"), day("soon")), (None, None, None));
        assert!(days_ago(0) <= now() && now() - days_ago(0) < 90_000 && days_ago(1) < days_ago(0));
        assert!(year_start() <= month_start() && month_start() <= days_ago(0));
    }

    #[test]
    fn sizes() {
        assert_eq!((mode(0o755, true).as_str(), mode(0o100640, false).as_str()), ("drwxr-xr-x", "-rw-r-----"));
        assert_eq!(size(1), "1 byte");
        assert_eq!(size(5400), "5.4 KB");
        assert_eq!(size(412_600_000_000), "412.6 GB");
        assert_eq!(size(999_999), "1.0 MB");
    }
}
