mod admin;
mod access;
mod app;
mod config;
mod document;
mod field;
mod files;
mod indent;
mod menu;
mod ops;
mod preview;
mod print;
mod project;
mod recent;
mod session;
mod settings;
mod snippets;
mod spell;
mod syntax;
mod system;
mod text;
mod theme;
mod tools;
mod ui;
mod view;

use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const HELP: &str = "\
Quill, a text editor for Flamenco Shell

Usage: flamenco-edit [OPTIONS] [FILE or FOLDER…]

  -n, --new-window   don't add tabs to a window that's already open
  -h, --help         show this
  -V, --version      show the version

Settings: ~/.config/flamenco-edit/config.toml";

fn main() {
    if let Err(e) = start() {
        eprintln!("flamenco-edit: {e}");
        std::process::exit(1);
    }
}

fn start() -> Result<(), Box<dyn std::error::Error>> {
    let (mut paths, mut new, mut only_paths, mut adopt) = (Vec::new(), false, false, None);
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            _ if only_paths => paths.push(path(&a)?),
            Some("--") => only_paths = true,
            Some("-n" | "--new-window") => new = true,
            // for ourselves: the page a new window starts with
            Some("--adopt") => adopt = args.next().map(PathBuf::from),
            Some("-h" | "--help") => {
                println!("{HELP}");
                return Ok(());
            }
            Some("-V" | "--version") => {
                println!("flamenco-edit {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some(o) if o.starts_with('-') => return Err(format!("unknown option {o} (see flamenco-edit --help)").into()),
            _ => paths.push(path(&a)?),
        }
    }
    let socket = socket();
    if !new && socket.as_deref().is_some_and(|s| hand_over(s, &paths)) {
        return Ok(());
    }
    // nobody answered there, so a leftover socket can go; a second window has none
    let listener = socket.filter(|_| !new).and_then(|s| {
        let _ = std::fs::remove_file(&s);
        UnixListener::bind(&s).ok()
    });
    app::run(config::Config::load(), paths, listener, adopt)
}

/// Plain paths, and the file:// addresses file managers send.
fn path(a: &std::ffi::OsStr) -> std::io::Result<PathBuf> {
    a.to_str().and_then(files::from_uri).map_or_else(|| std::path::absolute(a), Ok)
}

/// One window for each desktop session.
fn socket() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    let display = std::env::var("WAYLAND_DISPLAY").ok()?;
    Some(dir.join(format!("flamenco-edit-{}.sock", display.replace('/', "_"))))
}

/// Give the files to a window that's already open. False if there is none.
fn hand_over(socket: &Path, paths: &[PathBuf]) -> bool {
    let send = || -> std::io::Result<bool> {
        let mut s = UnixStream::connect(socket)?;
        s.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut message = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default().into_bytes();
        for p in paths {
            message.push(0);
            message.extend(p.as_os_str().as_bytes());
        }
        s.write_all(&message)?;
        s.shutdown(std::net::Shutdown::Write)?;
        let mut answer = Vec::new();
        s.read_to_end(&mut answer)?;
        Ok(answer == b"ok")
    };
    send().unwrap_or(false)
}
