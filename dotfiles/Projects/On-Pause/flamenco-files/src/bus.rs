//! D-Bus: one running Files for all launches, "Show in folder" for other apps, and
//! whether the desktop wants light or dark.

use crate::loc::Loc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;
use zbus::blocking::{connection::Builder, Connection, Proxy};
use zbus::fdo::{RequestNameFlags, RequestNameReply};

const NAME: &str = "org.flamenco.Files";
const PATH: &str = "/org/flamenco/Files";
const MANAGER: &str = "org.freedesktop.FileManager1";
const MANAGER_PATH: &str = "/org/freedesktop/FileManager1";

/// What another program wants of this window.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// each in a tab. None: just show yourself
    Open(Vec<Loc>),
    /// open the folders these are in, with them selected
    Show(Vec<Loc>),
    Properties(Vec<Loc>),
    /// the desktop prefers light windows, or doesn't
    Light(bool),
}

/// Hears what's asked, with the token that lets the window come to the front.
pub type On = Arc<dyn Fn(Ask, String) + Send + Sync>;

struct Service {
    on: On,
    leaving: Arc<AtomicBool>,
}

impl Service {
    fn ask(&self, uris: Vec<String>, token: &str, make: fn(Vec<Loc>) -> Ask) -> zbus::fdo::Result<()> {
        if self.leaving.load(Relaxed) {
            return Err(zbus::fdo::Error::Failed("this window is closing".into()));
        }
        let items: Vec<Loc> = uris.iter().filter(|u| u.contains(":/")).filter_map(|u| Loc::parse(u, None)).collect();
        if items.is_empty() && !uris.is_empty() {
            return Err(zbus::fdo::Error::InvalidArgs("none of these are addresses Files can open".into()));
        }
        (self.on)(make(items), token.to_owned());
        Ok(())
    }
}

struct Files(Service);

#[zbus::interface(name = "org.flamenco.Files")]
impl Files {
    fn open(&self, uris: Vec<String>, token: &str) -> zbus::fdo::Result<()> {
        self.0.ask(uris, token, Ask::Open)
    }
}

struct Manager(Service);

/// As in the File Manager DBus Interface specification
#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl Manager {
    fn show_folders(&self, uris: Vec<String>, startup_id: &str) -> zbus::fdo::Result<()> {
        self.0.ask(uris, startup_id, Ask::Open)
    }
    fn show_items(&self, uris: Vec<String>, startup_id: &str) -> zbus::fdo::Result<()> {
        self.0.ask(uris, startup_id, Ask::Show)
    }
    fn show_item_properties(&self, uris: Vec<String>, startup_id: &str) -> zbus::fdo::Result<()> {
        self.0.ask(uris, startup_id, Ask::Properties)
    }
}

/// Our place on the bus, for as long as it's kept.
pub struct Bus {
    conn: Connection,
    leaving: Arc<AtomicBool>,
}

pub enum Joined {
    /// this is a window of its own; without a bus nobody can reach it
    Here(Option<Bus>),
    /// a window that was already there took it from here
    Elsewhere,
}

fn serve(b: Builder<'_>, on: &On) -> zbus::Result<Bus> {
    let leaving = Arc::new(AtomicBool::new(false));
    let service = || Service { on: on.clone(), leaving: leaving.clone() };
    let conn = b.serve_at(PATH, Files(service()))?.serve_at(MANAGER_PATH, Manager(service()))?.build()?;
    Ok(Bus { conn, leaving })
}

/// `alone`: open a window here even if there is one already.
pub fn join(open: &[Loc], alone: bool, on: On) -> Joined {
    let bus = match Builder::session().map(|b| b.method_timeout(Duration::from_secs(4))).and_then(|b| serve(b, &on)) {
        Ok(b) => b,
        Err(e) => {
            if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() {
                eprintln!("flamenco-files: no D-Bus, so other apps can't reach this window: {e}");
            }
            return Joined::Here(None);
        }
    };
    // in the queue, the name comes to us when the window that has it closes
    let queue = RequestNameFlags::DoNotQueue & RequestNameFlags::AllowReplacement;
    if !alone {
        let taken = match bus.conn.request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into()) {
            Ok(r) => r == RequestNameReply::Exists,
            Err(zbus::Error::NameTaken) => true,
            Err(_) => false,
        };
        if taken {
            let uris: Vec<String> = open.iter().map(Loc::uri).collect();
            let token = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default();
            match bus.conn.call_method(Some(NAME), PATH, Some(NAME), "Open", &(uris, token)) {
                Ok(_) => return Joined::Elsewhere,
                Err(e) => eprintln!("flamenco-files: the open window doesn't answer, so here's another: {e}"),
            }
        }
    }
    for name in [NAME, MANAGER] {
        // not being allowed to have it only means others can't call
        let _ = bus.conn.request_name_with_flags(name, queue);
    }
    Joined::Here(Some(bus))
}

impl Bus {
    /// Tell about light and dark, now and when it changes.
    pub fn follow_desktop(&self, on: On) {
        let conn = self.conn.clone();
        std::thread::spawn(move || follow(&conn, &on));
    }

    /// From here on, new launches open a window of their own.
    pub fn leave(&self) {
        self.leaving.store(true, Relaxed);
        for name in [NAME, MANAGER] {
            let _ = self.conn.release_name(name);
        }
    }
}

const LOOK: (&str, &str) = ("org.freedesktop.appearance", "color-scheme");

fn follow(conn: &Connection, on: &On) -> zbus::Result<()> {
    use zbus::zvariant::{OwnedValue, Value};
    /// 0 is no preference, 1 dark, 2 light. Older portals wrap it once more.
    fn light(v: &Value) -> Option<bool> {
        match v {
            Value::U32(n) => Some(*n == 2),
            Value::Value(v) => light(v),
            _ => None,
        }
    }
    let p = Proxy::new(conn, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings")?;
    let changes = p.receive_signal("SettingChanged")?;
    let now: zbus::Result<OwnedValue> = p.call("ReadOne", &LOOK).or_else(|_| p.call("Read", &LOOK));
    if let Some(l) = now.ok().and_then(|v| light(&v)) {
        on(Ask::Light(l), String::new());
    }
    for m in changes {
        let body = m.body();
        let Ok((space, key, value)) = body.deserialize::<(&str, &str, Value)>() else { continue };
        if (space, key) == LOOK {
            if let Some(l) = light(&value) {
                on(Ask::Light(l), String::new());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// Two ends of a socket, without a bus between them.
    #[test]
    fn other_apps_ask() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _in = rt.enter();
        let (a, b) = tokio::net::UnixStream::pair().unwrap();
        let (tx, rx) = mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let on: On = Arc::new(move |a, t| drop(tx.lock().unwrap().send((a, t))));
        let server = std::thread::spawn(move || {
            let b = Builder::unix_stream(a).server(zbus::Guid::generate()).unwrap().p2p();
            serve(b, &on).unwrap()
        });
        let client = Builder::unix_stream(b).p2p().build().unwrap();
        let bus = server.join().unwrap();
        let call = |path: &str, of: &str, what: &str, uris: &[&str]| client.call_method(None::<&str>, path, Some(of), what, &(uris, "token")).map(drop);
        let l = |p: &str| Loc::Local(p.into());

        call(MANAGER_PATH, MANAGER, "ShowItems", &["file:///a%20b/c", "file:///d"]).unwrap();
        assert_eq!(rx.recv().unwrap(), (Ask::Show(vec![l("/a b/c"), l("/d")]), "token".into()));
        call(MANAGER_PATH, MANAGER, "ShowFolders", &["file:///d/"]).unwrap();
        assert_eq!(rx.recv().unwrap().0, Ask::Open(vec![l("/d")]));
        call(MANAGER_PATH, MANAGER, "ShowItemProperties", &["file:///d"]).unwrap();
        assert_eq!(rx.recv().unwrap().0, Ask::Properties(vec![l("/d")]));
        call(PATH, NAME, "Open", &[]).unwrap();
        assert_eq!(rx.recv().unwrap().0, Ask::Open(vec![]));
        assert!(call(PATH, NAME, "Open", &["https://x.y/"]).is_err());
        bus.leaving.store(true, Relaxed);
        assert!(call(PATH, NAME, "Open", &[]).is_err());
        assert!(rx.try_recv().is_err());
    }
}
