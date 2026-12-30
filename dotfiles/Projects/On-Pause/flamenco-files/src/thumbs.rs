//! Thumbnails, shared with other file managers through ~/.cache/thumbnails
//! (freedesktop.org Thumbnail Managing Standard), and app icons.

use crate::apps;
use crate::loc::{self, Loc};
use crate::render::{Picture, PICTURE};
use image::{DynamicImage, ImageDecoder, ImageReader};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

pub const REMOTE_LIMIT: u64 = 24 * 1024 * 1024;

pub struct Wanted {
    pub key: u64,
    pub file: Loc,
    /// 0 for an app icon, which isn't cached
    pub modified: i64,
}

type Queue = Arc<(Mutex<Vec<Wanted>>, Condvar)>;

/// Makes pictures on a few threads, newest wish first: that's what's on screen.
pub struct Thumbs(Queue);

pub fn possible(name: &str, size: u64) -> bool {
    let ext = name.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_lowercase());
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "tif" | "tiff" => size < 100_000_000,
        "svg" => size < 5_000_000,
        "pdf" | "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "mpg" | "mpeg" | "ogv" => true,
        _ => size > 0 && THUMBNAILERS.contains_key(&apps::mime(name, false)),
    }
}

/// Programs other packages installed for making thumbnails, by type: their command lines.
static THUMBNAILERS: LazyLock<HashMap<String, Vec<String>>> = LazyLock::new(|| {
    let mut out = HashMap::new();
    let mut seen = HashSet::new();
    for d in apps::data_dirs() {
        let mut files: Vec<PathBuf> = std::fs::read_dir(d.join("thumbnailers")).into_iter().flatten().flatten().map(|e| e.path()).collect();
        files.sort();
        for f in files.into_iter().filter(|f| f.extension().is_some_and(|e| e == "thumbnailer")) {
            // one in the user's folder hides the system's with the same name
            if seen.insert(f.file_name().map(|n| n.to_owned())) {
                if let Some((command, types)) = std::fs::read_to_string(&f).ok().and_then(|t| read_thumbnailer(&t)) {
                    for t in types {
                        out.entry(t).or_insert_with(|| command.clone());
                    }
                }
            }
        }
    }
    out
});

/// The command and the types it's for, if its program is there.
fn read_thumbnailer(text: &str) -> Option<(Vec<String>, Vec<String>)> {
    let mut inside = false;
    let mut found = HashMap::new();
    for l in text.lines().map(str::trim) {
        if l.starts_with('[') {
            inside = l == "[Thumbnailer Entry]";
        } else if let Some((k, v)) = l.split_once('=').filter(|_| inside) {
            found.insert(k.trim(), v.trim());
        }
    }
    let command = apps::split_exec(found.get("Exec")?);
    let there = |p: &str| {
        let p = Path::new(p);
        if p.is_absolute() {
            p.is_file()
        } else {
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|d| d.join(p).is_file())
        }
    };
    if !there(command.first()?) || found.get("TryExec").is_some_and(|t| !there(t)) {
        return None;
    }
    Some((command, found.get("MimeType")?.split(';').filter(|t| !t.is_empty()).map(str::to_owned).collect()))
}

/// The arguments with the file, where to save, and how big filled in.
fn thumbnailer_args(command: &[String], from: &Path, to: &Path, size: u32) -> Vec<OsString> {
    let fill = |a: &String| match a.as_str() {
        "%i" => from.into(),
        "%o" => to.into(),
        "%u" => uri(from).into(),
        a => {
            let a = a.replace("%s", &size.to_string());
            a.replace("%i", &from.to_string_lossy()).replace("%u", &uri(from)).replace("%o", &to.to_string_lossy()).replace("%%", "%").into()
        }
    };
    command.iter().map(fill).collect()
}

fn thumbnailer(from: &Path, to: &Path, size: u32) -> bool {
    let mime = apps::mime(&from.file_name().unwrap_or_default().to_string_lossy(), false);
    THUMBNAILERS.get(&mime).is_some_and(|c| {
        let args = thumbnailer_args(c, from, to, size);
        run(Command::new(&args[0]).args(&args[1..])) && to.exists()
    })
}

impl Thumbs {
    pub fn new(done: impl Fn(u64, Option<Picture>) + Send + Sync + 'static) -> Self {
        let queue: Queue = Default::default();
        let done = Arc::new(done);
        for _ in 0..std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 4) {
            let (queue, done) = (queue.clone(), done.clone());
            std::thread::spawn(move || {
                let mut vfs = crate::vfs::Vfs::for_job();
                loop {
                    let w = {
                        let mut q = queue.0.lock().unwrap();
                        loop {
                            match q.pop() {
                                Some(w) => break w,
                                None => q = queue.1.wait(q).unwrap(),
                            }
                        }
                    };
                    // a broken picture must not take the thread down
                    let p = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make(&w, &mut vfs))).ok().flatten();
                    done(w.key, p);
                }
            });
        }
        Self(queue)
    }

    pub fn want(&self, w: Wanted) {
        self.0 .0.lock().unwrap().push(w);
        self.0 .1.notify_one();
    }
}

fn remote(at: &Loc, cache: &Path, vfs: &mut crate::vfs::Vfs) -> Option<DynamicImage> {
    use std::os::unix::fs::DirBuilderExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    std::fs::create_dir_all(cache).ok()?;
    let dir = cache.join(format!(".fetch-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    std::fs::DirBuilder::new().mode(0o700).create(&dir).ok()?;
    let mut file = dir.join("preview");
    if let Some(ext) = Path::new(&at.file_name()).extension() {
        file.set_extension(ext);
    }
    let mut bytes = 0;
    let result = vfs.copy_file(at, &Loc::Local(file.clone()), &mut |n| {
        bytes += n;
        bytes <= REMOTE_LIMIT
    });
    let image = result.ok().and_then(|_| draw(&file));
    let _ = std::fs::remove_dir_all(dir);
    image
}

fn make(w: &Wanted, vfs: &mut crate::vfs::Vfs) -> Option<Picture> {
    if w.modified == 0 {
        return picture(load(w.file.local()?)?.thumbnail(128, 128));
    }
    let uri = w.file.local().map(uri).unwrap_or_else(|| w.file.uri());
    let cache = loc::cache_home().join("thumbnails");
    let name = format!("{:x}.png", md5::compute(&uri));
    // don't make thumbnails of thumbnails
    if w.file.local().is_some_and(|p| p.starts_with(&cache)) {
        return picture(load(w.file.local()?)?);
    }
    let large = cache.join("large").join(&name);
    if let Some(i) = [large.clone(), cache.join("x-large").join(&name)].iter().find_map(|p| cached(p, w.modified)) {
        return picture(i);
    }
    let i = match w.file.local() {
        Some(p) => draw(p)?,
        None => remote(&w.file, &cache, vfs)?,
    };
    let i = if i.width() > PICTURE || i.height() > PICTURE { i.resize(PICTURE, PICTURE, image::imageops::FilterType::Triangle) } else { i };
    let _ = save(&large, &i, &uri, w.modified);
    picture(i)
}

/// As GLib writes them, so the names in the cache agree with other apps'.
fn uri(p: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for b in p.as_os_str().as_bytes() {
        match b {
            b if b.is_ascii_alphanumeric() || b"-_.!~*'()/&=:@+$,".contains(b) => out.push(*b as char),
            b => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn picture(i: DynamicImage) -> Option<Picture> {
    Some(premultiplied(if i.width() > PICTURE || i.height() > PICTURE { i.thumbnail(PICTURE, PICTURE) } else { i }))
}

/// As big as another program will make it.
pub fn big(p: &Path, size: u32) -> Option<DynamicImage> {
    let png = std::env::temp_dir().join(format!("flamenco-files-{}-big-{:x}.png", std::process::id(), md5::compute(uri(p))));
    let i = if thumbnailer(p, &png, size) { load(&png) } else { None };
    let _ = std::fs::remove_file(&png);
    i
}

pub fn premultiplied(i: DynamicImage) -> Picture {
    let mut i = i.into_rgba8();
    for p in i.pixels_mut() {
        let a = p[3] as u16;
        for c in 0..3 {
            p[c] = ((p[c] as u16 * a + 127) / 255) as u8;
        }
    }
    Picture { w: i.width(), h: i.height(), pixels: i.into_raw() }
}

fn load(p: &Path) -> Option<DynamicImage> {
    load_at(p, PICTURE)
}

/// `side`: how big to draw a picture that has no size of its own.
pub fn load_at(p: &Path, side: u32) -> Option<DynamicImage> {
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
        return svg(&std::fs::read(p).ok()?, side);
    }
    // the reader's own limits stop pictures that would need absurd amounts of memory
    let mut d = ImageReader::open(p).ok()?.with_guessed_format().ok()?.into_decoder().ok()?;
    let turned = d.orientation().ok()?;
    let mut i = DynamicImage::from_decoder(d).ok()?;
    i.apply_orientation(turned);
    Some(i)
}

fn svg(data: &[u8], side: u32) -> Option<DynamicImage> {
    use resvg::{tiny_skia, usvg};
    // pictures inside the file are fine; ones it points to elsewhere on the disk are not
    let mut resolvers = usvg::Resolvers::default();
    resolvers.image_href.resolve_string = Box::new(|_, _, _| None);
    let tree = usvg::Tree::from_data(data, &usvg::Options::default(), &resolvers).ok()?;
    let s = side as f32 / tree.size().width().max(tree.size().height());
    let (w, h) = ((tree.size().width() * s).ceil() as u32, (tree.size().height() * s).ceil() as u32);
    let mut map = tiny_skia::Pixmap::new(w.clamp(1, side), h.clamp(1, side))?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(s, s), &mut map.as_mut());
    let straight: Vec<u8> = map
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    image::RgbaImage::from_raw(map.width(), map.height(), straight).map(DynamicImage::ImageRgba8)
}

/// A picture of what's in a file, at least 256 pixels big if it can be.
pub fn draw(p: &Path) -> Option<DynamicImage> {
    let ext = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let part = std::env::temp_dir().join(format!("flamenco-files-{}-{:x}", std::process::id(), md5::compute(uri(p))));
    let png = PathBuf::from(format!("{}.png", part.display()));
    let made = match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "tif" | "tiff" | "svg" => return load(p),
        _ if thumbnailer(p, &png, 256) => true,
        "pdf" => run(Command::new("pdftoppm").args(["-png", "-singlefile", "-scale-to", "256"]).arg(p).arg(&part)),
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "mpg" | "mpeg" | "ogv" => {
            run(Command::new("ffmpegthumbnailer").args(["-s", "256", "-i"]).arg(p).arg("-o").arg(&png))
                || ["5", "0"].iter().any(|at| {
                    let mut c = Command::new("ffmpeg");
                    c.args(["-v", "error", "-y", "-ss", at, "-i"]).arg(p);
                    run(c.args(["-frames:v", "1", "-vf", "scale=256:256:force_original_aspect_ratio=decrease"]).arg(&png)) && png.exists()
                })
        }
        _ => false,
    };
    let i = if made { load(&png) } else { None };
    let _ = std::fs::remove_file(&png);
    i
}

/// False if it isn't installed, fails, or takes too long.
pub fn run(c: &mut Command) -> bool {
    let Ok(mut child) = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if start.elapsed() < Duration::from_secs(20) => std::thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// One from the cache, if it was made from the file as it is now.
fn cached(p: &Path, modified: i64) -> Option<DynamicImage> {
    let mut r = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(p).ok()?)).read_info().ok()?;
    r.finish().ok();
    let info = r.info();
    let made = info.uncompressed_latin1_text.iter().find(|t| t.keyword == "Thumb::MTime").map(|t| t.text.clone());
    if made?.trim().parse::<f64>().ok()? as i64 != modified {
        return None;
    }
    load(p)
}

fn save(p: &Path, i: &DynamicImage, uri: &str, modified: i64) -> Option<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(p.parent()?).ok()?;
    let part = p.with_extension(format!("{}.part", std::process::id()));
    let i = i.to_rgba8();
    let write = || -> Result<(), Box<dyn std::error::Error>> {
        let f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&part)?;
        let mut e = png::Encoder::new(BufWriter::new(f), i.width(), i.height());
        e.set_color(png::ColorType::Rgba);
        e.add_text_chunk("Thumb::URI".into(), uri.into())?;
        e.add_text_chunk("Thumb::MTime".into(), modified.to_string())?;
        e.add_text_chunk("Software".into(), "flamenco-files".into())?;
        let mut w = e.write_header()?;
        w.write_image_data(&i)?;
        w.finish()?;
        std::fs::rename(&part, p)?;
        Ok(())
    };
    if write().is_err() {
        let _ = std::fs::remove_file(&part);
    }
    Some(())
}

pub fn key(at: &Loc, modified: i64) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    (at, modified).hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnailers() {
        let (c, types) = read_thumbnailer(
            "[Other]\nExec=no\n[Thumbnailer Entry]\nTryExec=sh\nExec=sh -c \"cp x\" %i %o --size=%s %u\nMimeType=font/ttf;font/otf;\n",
        )
        .unwrap();
        assert_eq!(types, ["font/ttf", "font/otf"]);
        let args = thumbnailer_args(&c, Path::new("/a b.ttf"), Path::new("/o.png"), 256);
        assert_eq!(args, ["sh", "-c", "cp x", "/a b.ttf", "/o.png", "--size=256", "file:///a%20b.ttf"]);
        assert!(read_thumbnailer("[Thumbnailer Entry]\nExec=/no/such/thing %i %o\nMimeType=a/b;").is_none());
    }

    #[test]
    fn server_preview_staging_cleans_up() {
        let b = crate::ops::tests::Bench::new("server-preview");
        let cache = b.dir.join("cache");
        let source = b.dir.join("test.png");
        DynamicImage::new_rgba8(20,10).save(&source).unwrap();
        let mut vfs = crate::vfs::Vfs::for_job();
        assert_eq!(remote(&Loc::Local(source), &cache, &mut vfs).unwrap().width(),20);
        assert!(remote(&b.at("missing.png"), &cache, &mut vfs).is_none());
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(),0);
    }

    #[test]
    fn cache_goes_stale() {
        let dir = std::env::temp_dir().join(format!("sombra-{}-thumbs", std::process::id()));
        let (p, i) = (dir.join("large/x.png"), DynamicImage::new_rgba8(20, 10));
        save(&p, &i, "file:///x", 123).unwrap();
        assert_eq!(cached(&p, 123).unwrap().width(), 20);
        assert!(cached(&p, 124).is_none());
        assert_eq!(uri(Path::new("/a b/é(1)#.png")), "file:///a%20b/%C3%A9(1)%23.png");
        assert!(
            svg(br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="red"/></svg>"#, 64).is_some()
        );
    }
}
