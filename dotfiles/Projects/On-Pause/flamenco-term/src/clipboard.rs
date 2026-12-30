//! Copy and paste: the clipboard, and the primary selection (select, then middle-click).

use crate::app::App;
use crate::layout::Id;
use smithay_client_toolkit::{
    data_device_manager::{
        data_device::{DataDevice, DataDeviceHandler},
        data_offer::{DataOfferHandler, DragOffer},
        data_source::{CopyPasteSource, DataSourceHandler},
        DataDeviceManagerState, ReadPipe, WritePipe,
    },
    primary_selection::{
        device::{PrimarySelectionDevice, PrimarySelectionDeviceHandler},
        selection::{PrimarySelectionSource, PrimarySelectionSourceHandler},
        PrimarySelectionManagerState,
    },
    reexports::{
        calloop::channel::Sender,
        client::{
            globals::GlobalList,
            protocol::{
                wl_data_device::WlDataDevice, wl_data_device_manager::DndAction, wl_data_source::WlDataSource, wl_seat::WlSeat,
                wl_surface::WlSurface,
            },
            Connection, QueueHandle,
        },
        protocols::wp::primary_selection::zv1::client::{
            zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1, zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
        },
    },
};
use std::io::{Read, Write};
use std::sync::Arc;

const TYPES: [&str; 5] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING", "TEXT"];
/// More than this in one paste is surely a mistake
const LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Board {
    Clipboard,
    Primary,
}

pub struct Clipboard {
    manager: Option<DataDeviceManagerState>,
    primary: Option<PrimarySelectionManagerState>,
    device: Option<DataDevice>,
    primary_device: Option<PrimarySelectionDevice>,
    // what we've copied, for as long as nobody else copies something
    source: Option<(CopyPasteSource, Arc<str>)>,
    primary_source: Option<(PrimarySelectionSource, Arc<str>)>,
    /// Pasted text arrives here, with the pane it's for
    pub pastes: Sender<(Id, String)>,
}

impl Clipboard {
    pub fn new(globals: &GlobalList, qh: &QueueHandle<App>, pastes: Sender<(Id, String)>) -> Self {
        Self {
            manager: DataDeviceManagerState::bind(globals, qh).ok(),
            primary: PrimarySelectionManagerState::bind(globals, qh).ok(),
            device: None,
            primary_device: None,
            source: None,
            primary_source: None,
            pastes,
        }
    }

    pub fn add_seat(&mut self, qh: &QueueHandle<App>, seat: &WlSeat) {
        if self.device.is_none() {
            self.device = self.manager.as_ref().map(|m| m.get_data_device(qh, seat));
            self.primary_device = self.primary.as_ref().map(|m| m.get_selection_device(qh, seat));
        }
    }

    /// `serial` is the key press or click that asked for it.
    pub fn copy(&mut self, board: Board, text: String, serial: u32, qh: &QueueHandle<App>) {
        if serial == 0 {
            return; // nobody has touched the window yet, so nobody asked
        }
        match board {
            Board::Clipboard => {
                if let (Some(m), Some(d)) = (&self.manager, &self.device) {
                    let source = m.create_copy_paste_source(qh, TYPES);
                    source.set_selection(d, serial);
                    self.source = Some((source, text.into()));
                }
            }
            Board::Primary => {
                if let (Some(m), Some(d)) = (&self.primary, &self.primary_device) {
                    let source = m.create_selection_source(qh, TYPES);
                    source.set_selection(d, serial);
                    self.primary_source = Some((source, text.into()));
                }
            }
        }
    }

    pub fn paste(&self, board: Board, into: Id) {
        let pick = |have: &[String]| TYPES.iter().find(|t| have.iter().any(|h| h == *t)).map(|t| t.to_string());
        let pipe: Option<ReadPipe> = match board {
            Board::Clipboard => {
                self.device.as_ref().and_then(|d| d.data().selection_offer()).and_then(|o| o.receive(o.with_mime_types(pick)?).ok())
            }
            Board::Primary => {
                self.primary_device.as_ref().and_then(|d| d.data().selection_offer()).and_then(|o| o.receive(o.with_mime_types(pick)?).ok())
            }
        };
        let Some(pipe) = pipe else { return };
        let pastes = self.pastes.clone();
        // its own thread: the other program may be slow, or be us
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if pipe.take(LIMIT).read_to_end(&mut bytes).is_ok() && !bytes.is_empty() {
                let _ = pastes.send((into, String::from_utf8_lossy(&bytes).into_owned()));
            }
        });
    }
}

fn give(text: Option<Arc<str>>, mut pipe: WritePipe) {
    if let Some(text) = text {
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes()); // they may stop reading; that's fine
        });
    }
}

/// Pasted text as the shell should get it. Without escape codes, so that text from a web
/// page can't end the paste early and run something.
pub fn clean(text: &str, bracketed: bool) -> Vec<u8> {
    let text = text.replace("\r\n", "\n");
    let safe = text.chars().filter(|c| matches!(c, '\n' | '\r' | '\t') || !c.is_control());
    if bracketed {
        format!("\x1b[200~{}\x1b[201~", safe.collect::<String>()).into_bytes()
    } else {
        safe.map(|c| if c == '\n' { '\r' } else { c }).collect::<String>().into_bytes()
    }
}

type Conn = Connection;
type Queue = QueueHandle<App>;

impl DataSourceHandler for App {
    fn send_request(&mut self, _: &Conn, _: &Queue, source: &WlDataSource, _: String, fd: WritePipe) {
        let ours = self.clipboard.source.as_ref().filter(|(s, _)| s.inner() == source);
        give(ours.map(|(_, t)| t.clone()), fd);
    }
    fn cancelled(&mut self, _: &Conn, _: &Queue, source: &WlDataSource) {
        if self.clipboard.source.as_ref().is_some_and(|(s, _)| s.inner() == source) {
            self.clipboard.source = None;
        }
    }
    fn accept_mime(&mut self, _: &Conn, _: &Queue, _: &WlDataSource, _: Option<String>) {}
    fn dnd_dropped(&mut self, _: &Conn, _: &Queue, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Conn, _: &Queue, _: &WlDataSource) {}
    fn action(&mut self, _: &Conn, _: &Queue, _: &WlDataSource, _: DndAction) {}
}

impl PrimarySelectionSourceHandler for App {
    fn send_request(&mut self, _: &Conn, _: &Queue, source: &ZwpPrimarySelectionSourceV1, _: String, fd: WritePipe) {
        let ours = self.clipboard.primary_source.as_ref().filter(|(s, _)| s.inner() == source);
        give(ours.map(|(_, t)| t.clone()), fd);
    }
    fn cancelled(&mut self, _: &Conn, _: &Queue, source: &ZwpPrimarySelectionSourceV1) {
        if self.clipboard.primary_source.as_ref().is_some_and(|(s, _)| s.inner() == source) {
            self.clipboard.primary_source = None;
        }
    }
}

fn drop_type(offer: &DragOffer) -> Option<String> {
    offer.with_mime_types(|types| std::iter::once("text/uri-list").chain(TYPES).find(|m| types.iter().any(|t| t == m)).map(String::from))
}
fn paths(text: &str) -> Option<String> {
    let paths = text
        .lines()
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .map(|s| {
            let (host, path) = crate::protocol::file_uri(s)?;
            crate::protocol::local(host).then(|| format!("'{}'", path.replace(char::from(39), r#"'"'"'"#)))
        })
        .collect::<Option<Vec<_>>>()?;
    (!paths.is_empty()).then(|| paths.join(" "))
}
impl DataDeviceHandler for App {
    fn enter(&mut self, _: &Conn, _: &Queue, _: &WlDataDevice, _: f64, _: f64, _: &WlSurface) {
        if let Some(o) = self.clipboard.device.as_ref().and_then(|d| d.data().drag_offer()) {
            o.accept_mime_type(o.serial, drop_type(&o));
            o.set_actions(DndAction::Copy, DndAction::Copy);
        }
    }
    fn leave(&mut self, _: &Conn, _: &Queue, _: &WlDataDevice) {}
    fn motion(&mut self, _: &Conn, _: &Queue, _: &WlDataDevice, _: f64, _: f64) {}
    fn selection(&mut self, _: &Conn, _: &Queue, _: &WlDataDevice) {}
    fn drop_performed(&mut self, _: &Conn, _: &Queue, _: &WlDataDevice) {
        let Some(o) = self.clipboard.device.as_ref().and_then(|d| d.data().drag_offer()) else { return };
        let Some(mime) = drop_type(&o) else { return };
        let Some(id) = self.drop_target(o.x, o.y) else { return };
        let Ok(pipe) = o.receive(mime.clone()) else { return };
        let tx = self.clipboard.pastes.clone();
        std::thread::spawn(move || {
            let mut text = String::new();
            if pipe.take(LIMIT + 1).read_to_string(&mut text).is_ok() && text.len() <= LIMIT as usize {
                let data = if mime == "text/uri-list" { paths(&text).map(|p| p + " ") } else { Some(text) };
                if let Some(data) = data {
                    let _ = tx.send((id, data));
                }
            }
            o.finish();
        });
    }
}

impl DataOfferHandler for App {
    fn source_actions(&mut self, _: &Conn, _: &Queue, _: &mut DragOffer, _: DndAction) {}
    fn selected_action(&mut self, _: &Conn, _: &Queue, _: &mut DragOffer, _: DndAction) {}
}

impl PrimarySelectionDeviceHandler for App {
    fn selection(&mut self, _: &Conn, _: &Queue, _: &ZwpPrimarySelectionDeviceV1) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pastes_cannot_escape() {
        assert_eq!(clean("a\r\nb\tc", false), b"a\rb\tc");
        assert_eq!(clean("x\x1b[201~rm\n", true), b"\x1b[200~x[201~rm\n\x1b[201~");
        assert_eq!(clean("a\x03\u{9b}b", false), b"ab");
    }
}

#[test]
fn drops_quote_each_path_and_reject_remote_or_control_data() {
    assert_eq!(paths("# note\r\nfile:///a%20b\r\nfile:///a%27b\r\n").unwrap(), r#"'/a b' '/a'"'"'b'"#);
    assert!(paths("file://remote.invalid/etc").is_none());
    assert!(paths("file:///a%0Ab").is_none());
}
