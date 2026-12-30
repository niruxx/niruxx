#![allow(clippy::too_many_arguments, clippy::large_enum_variant)]

mod access;
mod actions;
mod anim;
mod app;
mod apps;
mod bus;
mod chooser;
mod config;
mod draw;
mod field;
mod lang;
mod loc;
mod ops;
mod places;
mod preview;
mod render;
mod script;
mod search;
mod text;
mod theme;
mod thumbs;
mod ui;
mod util;
mod vfs;

use bus::{Ask, Joined};
use loc::Loc;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

const HELP: &str = "\
Sombra Files, a file manager for Flamenco Shell

Usage: flamenco-files [OPTIONS] [FOLDER, FILE or ADDRESS…]

A folder opens in a tab; a file is selected in the folder it's in. If Files is
running, that happens in the window that's there. Without a folder, the tabs
from last time open.
Addresses include smb://server/share, sftp://host, ftp://host and davs://host.

      --new-window   open a window of its own
      --launcher-search TERM   print matching files as JSON
      --dbus         wait for another app to ask for a folder (used by D-Bus)
  -h, --help         show this
  -V, --version      show the version

Settings: ~/.config/flamenco/files.json";

fn main() {
    if let Err(e) = start() {
        eprintln!("flamenco-files: {e}");
        std::process::exit(1);
    }
}

fn start() -> Result<(), Box<dyn std::error::Error>> {
    lang::init();
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--launcher-search")) {
        let term = std::env::args().nth(2).unwrap_or_default();
        return launcher(&term);
    }
    let mut start = Vec::new();
    let (mut alone, mut called) = (false, false);
    let mut options = true;
    for a in std::env::args_os().skip(1) {
        match a.to_str() {
            Some("--") if options => options = false,
            Some("-h" | "--help") if options => {
                println!("{HELP}");
                return Ok(());
            }
            Some("-V" | "--version") if options => {
                println!("flamenco-files {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("--chooser") if options => {
                alone = true;
                let request = serde_json::from_reader(std::io::stdin())?;
                chooser::REQUEST.set(request).map_err(|_| "duplicate chooser request")?;
            }
            Some("--new-window") if options => alone = true,
            Some("--dbus") if options => called = true,
            Some(o) if options && o.starts_with('-') => return Err(format!("unknown option {o} (see flamenco-files --help)").into()),
            Some(s) if options && places::remote_uri(s).is_some() => {
                let uri = places::remote_uri(s).unwrap();
                start.push(Loc::Local(places::connect_remote(&uri, "", "", false)?));
            }
            Some(s) if s.starts_with("smb:") || s.starts_with("file:") => {
                start.push(Loc::parse(s, None).ok_or_else(|| format!("can't read the address {s}"))?);
            }
            _ => start.push(Loc::Local(std::path::absolute(&a)?)),
        }
    }
    if alone && start.is_empty() {
        // the tabs from last time are in the other window
        start.push(Loc::Local(loc::home()));
    }
    if let Ok(size) = std::env::var("FLAMENCO_FILES_HEADLESS") {
        return script::headless(start, &size);
    }
    let (tx, asks) = mpsc::channel();
    let tx = Mutex::new(tx);
    let on: bus::On = Arc::new(move |a, token| drop(tx.lock().unwrap().send((a, token))));
    let bus = if chooser::REQUEST.get().is_some() {
        None
    } else {
        match bus::join(&start, alone || called, on.clone()) {
            Joined::Elsewhere => return Ok(()),
            Joined::Here(b) => b,
        }
    };
    let mut first = None;
    if called {
        // started for another app, which says in a moment what it wants
        let Ok((ask, token)) = asks.recv_timeout(Duration::from_secs(10)) else { return Ok(()) };
        start = match &ask {
            Ask::Open(l) => l.clone(),
            Ask::Show(l) | Ask::Properties(l) => l.iter().take(1).filter_map(Loc::parent).collect(),
            Ask::Light(_) => Vec::new(),
        };
        first = Some((ask, token));
    }
    if let Some(b) = &bus {
        b.follow_desktop(on);
    }
    app::run(start, bus, first, asks)
}

/// JSON rows consumed by the Flamenco Shell launcher's file mode.
fn launcher(term: &str) -> Result<(), Box<dyn std::error::Error>> {
    use std::sync::atomic::{AtomicBool, Ordering};
    let stop = Arc::new(AtomicBool::new(false));
    let timer = stop.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        timer.store(true, Ordering::Relaxed);
    });
    let query = search::Search { at: Loc::Local(loc::home()), query: term.trim().into(), filter: Default::default(), hidden: false };
    let mut rows = Vec::new();
    if !query.query.is_empty() {
        search::run(&query, &stop, &mut |batch| {
            for e in batch {
                if rows.len() >= 40 {
                    stop.store(true, Ordering::Relaxed);
                    break;
                }
                rows.push(serde_json::json!({"path":e.loc.uri(),"name":e.name,"dir":e.loc.parent().map(|p|p.text()),"folder":e.dir}));
            }
        });
    }
    serde_json::to_writer(std::io::stdout(), &rows)?;
    Ok(())
}
