//! The window: Wayland events in, frames out.

use crate::access;
use crate::anim::Anim;
use crate::bus::{Ask, Bus};
use crate::lang::tr;
use crate::loc::Loc;
use crate::render::{Look, Renderer};
use crate::script::Script;
use crate::text::Fonts;
use crate::ui::{self, Cursor, Msg, Request, Ui};
use khronos_egl as egl;
use smithay_client_toolkit::{
    activation::{ActivationHandler, ActivationState, RequestData},
    compositor::{CompositorHandler, CompositorState, FrameCallbackData},
    data_device_manager::{
        data_device::{DataDevice, DataDeviceHandler},
        data_offer::{DataOfferHandler, DragOffer},
        data_source::{CopyPasteSource, DataSourceHandler, DragSource},
        DataDeviceManagerState, ReadPipe, WritePipe,
    },
    delegate_dispatch2, delegate_registry,
    dispatch2::Dispatch2,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{channel, EventLoop, LoopHandle},
        calloop_wayland_source::WaylandSource,
        client::{
            globals::registry_queue_init,
            protocol::{
                wl_data_device::WlDataDevice, wl_data_device_manager::DndAction, wl_data_source::WlDataSource,
                wl_keyboard::WlKeyboard, wl_output, wl_shm, wl_pointer::WlPointer, wl_seat::WlSeat, wl_surface::WlSurface,
            },
            Connection, Proxy, QueueHandle,
        },
        protocols::{
            wp::{
                cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
                fractional_scale::v1::client::{
                    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
                    wp_fractional_scale_v1::{self, WpFractionalScaleV1},
                },
                text_input::zv3::client::{
                    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
                    zwp_text_input_v3::{self, ChangeCause, ContentHint, ContentPurpose, ZwpTextInputV3},
                },
                viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
            },
            xdg::shell::client::xdg_toplevel::ResizeEdge,
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{cursor_shape::CursorShapeManager, AxisScroll, PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        xdg::{
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
            XdgShell,
        },
        WaylandSurface,
    },
    shm::{
        slot::{Buffer, SlotPool},
        Shm, ShmHandler,
    },
};
use std::{
    io::{Read, Write},
    path::PathBuf,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

/// Moving things aren't told about in every frame.
const READ_EVERY: Duration = Duration::from_millis(120);
const APP_ID: &str = "flamenco-files";
const TEXT_TYPES: [&str; 4] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING"];
const URIS: &str = "text/uri-list";
/// What GTK's and KDE's file managers say, besides the plain list: whether files were cut.
const GNOME: &str = "x-special/gnome-copied-files";
const KDE: &str = "application/x-kde-cutselection";
const FILE_TYPES: [&str; 7] = [URIS, GNOME, KDE, TEXT_TYPES[0], TEXT_TYPES[1], TEXT_TYPES[2], TEXT_TYPES[3]];

type Error = Box<dyn std::error::Error>;
type Gl = egl::Instance<egl::Static>;

struct Gpu {
    egl: Gl,
    display: egl::Display,
    surface: egl::Surface,
    window: wayland_egl::WlEglSurface,
    renderer: Renderer,
}

impl Gpu {
    fn new(conn: &Connection, surface: &WlSurface, width: i32, height: i32, fonts: Fonts) -> Result<Self, Error> {
        const PLATFORM_WAYLAND: egl::Enum = 0x31D8;
        let egl = Gl::new(egl::Static);
        let native = conn.backend().display_ptr() as egl::NativeDisplayType;
        // SAFETY: the connection, and so the wl_display, lives until the process exits
        let display = unsafe { egl.get_platform_display(PLATFORM_WAYLAND, native, &[egl::ATTRIB_NONE])? };
        egl.initialize(display)?;
        egl.bind_api(egl::OPENGL_ES_API)?;
        let config = egl
            .choose_first_config(
                display,
                &[
                    egl::SURFACE_TYPE, egl::WINDOW_BIT,
                    egl::RENDERABLE_TYPE, egl::OPENGL_ES3_BIT,
                    egl::RED_SIZE, 8, egl::GREEN_SIZE, 8, egl::BLUE_SIZE, 8, egl::ALPHA_SIZE, 8,
                    egl::NONE,
                ],
            )?
            .ok_or("the graphics driver has no usable OpenGL ES 3 setup")?;
        let context = egl.create_context(display, config, None, &[egl::CONTEXT_MAJOR_VERSION, 3, egl::NONE])?;
        let window = wayland_egl::WlEglSurface::new(surface.id(), width, height)?;
        // SAFETY: `window` is kept in Gpu, next to the EGL surface made from it
        let surface = unsafe { egl.create_window_surface(display, config, window.ptr() as egl::NativeWindowType, None)? };
        egl.make_current(display, Some(surface), Some(surface), Some(context))?;
        // frame callbacks pace us; a blocking swap would freeze a hidden window
        egl.swap_interval(display, 0)?;
        // SAFETY: the context made current above stays current; there is only this one
        let gl = unsafe {
            glow::Context::from_loader_function(|s| egl.get_proc_address(s).map_or(std::ptr::null(), |p| p as *const _))
        };
        Ok(Self { renderer: Renderer::new(gl, fonts)?, egl, display, surface, window })
    }
}

/// User data for the small protocols the toolkit has no state for.
struct Extra;

impl Dispatch2<WpFractionalScaleV1, App> for Extra {
    fn event(&self, app: &mut App, _: &WpFractionalScaleV1, e: wp_fractional_scale_v1::Event, _: &Connection, _: &QueueHandle<App>) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = e {
            app.set_scale(scale as f64 / 120.0);
        }
    }
}

macro_rules! no_events {
    ($($t:ty),*) => {$(
        impl Dispatch2<$t, App> for Extra {
            fn event(&self, _: &mut App, _: &$t, _: <$t as Proxy>::Event, _: &Connection, _: &QueueHandle<App>) {}
        }
    )*};
}
/// Text from an input method, for languages that need more than a keyboard.
impl Dispatch2<ZwpTextInputV3, App> for Extra {
    fn event(&self, app: &mut App, input: &ZwpTextInputV3, e: zwp_text_input_v3::Event, _: &Connection, _: &QueueHandle<App>) {
        use zwp_text_input_v3::Event as E;
        match e {
            E::Enter { .. } => app.ime.here = true,
            E::Leave { .. } => {
                if app.ime.state.is_some() {
                    input.disable();
                    input.commit();
                }
                app.ime = Ime { input: app.ime.input.take(), ..Ime::default() };
                app.ui.preedit.clear();
                app.ui.dirty = true;
            }
            // these only count once Done arrives
            E::PreeditString { text, .. } => app.ime.next.preedit = text.unwrap_or_default(),
            E::CommitString { text } => app.ime.next.text = text.unwrap_or_default(),
            E::DeleteSurroundingText { before_length, after_length } => app.ime.next.delete = (before_length as usize, after_length as usize),
            E::Done { .. } => {
                let next = std::mem::take(&mut app.ime.next);
                if app.ime.state.is_none() {
                    return; // for a field that's gone
                }
                if next.delete != (0, 0) {
                    app.ui.delete_text(next.delete.0, next.delete.1);
                }
                if !next.text.is_empty() {
                    app.ui.insert_text(&next.text);
                }
                app.ime.caused = !next.text.is_empty() || next.delete != (0, 0);
                app.ui.preedit = next.preedit;
                app.ui.blink = Instant::now();
                app.ui.dirty = true;
            }
            _ => {}
        }
    }
}

no_events!(ZwpTextInputManagerV3, WpFractionalScaleManagerV1, WpViewporter, WpViewport);

#[derive(Default)]
struct Ime {
    input: Option<ZwpTextInputV3>,
    /// the window has its attention
    here: bool,
    /// what it was told last. None: there's nowhere to type
    state: Option<Typing>,
    next: Pending,
    /// the last change came from it
    caused: bool,
}

#[derive(PartialEq)]
struct Typing {
    around: Option<(String, usize)>,
    rect: (i32, i32, i32, i32),
}

#[derive(Default)]
struct Pending {
    preedit: String,
    text: String,
    delete: (usize, usize),
}

/// Tells the window when a screen reader comes and goes, and what it does.
struct Reader(channel::Sender<Event>);

impl accesskit::ActivationHandler for Reader {
    fn request_initial_tree(&mut self) -> Option<accesskit::TreeUpdate> {
        let _ = self.0.send(Event::Reading(true));
        None // it's sent after the next frame
    }
}
impl accesskit::ActionHandler for Reader {
    fn do_action(&mut self, r: accesskit::ActionRequest) {
        let _ = self.0.send(Event::Ui(Msg::Access(r)));
    }
}
impl accesskit::DeactivationHandler for Reader {
    fn deactivate_accessibility(&mut self) {
        let _ = self.0.send(Event::Reading(false));
    }
}

struct Clipboard {
    manager: DataDeviceManagerState,
    device: Option<DataDevice>,
    /// what we copied, while it's still the clipboard's
    source: Option<CopyPasteSource>,
    data: Data,
}

/// What we offer other apps, on the clipboard or in a drag.
#[derive(Clone)]
enum Data {
    Text(String),
    Files { items: Vec<Loc>, cut: bool },
}

impl Data {
    fn bytes(&self, kind: &str) -> String {
        let Data::Files { items, cut } = self else {
            let Data::Text(t) = self else { unreachable!() };
            return t.clone();
        };
        let uris: Vec<String> = items.iter().map(Loc::uri).collect();
        match kind {
            URIS => uris.iter().map(|u| format!("{u}\r\n")).collect(),
            GNOME => format!("{}\n{}", if *cut { "cut" } else { "copy" }, uris.join("\n")),
            KDE => (*cut as u8).to_string(),
            _ => items.iter().map(Loc::text).collect::<Vec<_>>().join("\n"),
        }
    }
}

/// Files in another app's words.
fn parse_files(text: &str) -> Vec<Loc> {
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
    lines.filter(|l| l.contains("://")).filter_map(|l| Loc::parse(l, None)).collect()
}

fn read(pipe: std::io::Result<ReadPipe>) -> String {
    let mut bytes = Vec::new();
    if let Ok(mut p) = pipe {
        let _ = p.read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

enum Event {
    Ui(Msg),
    /// from another program, with what lets the window come to the front
    Ask(Ask, String),
    Reading(bool),
    /// files another app dragged here have arrived
    Dropped { offer: DragOffer, items: Vec<Loc>, to: crate::ui::Destination, mv: bool },
}

/// A drag that started here. The picture lives as long as it does.
struct Drag {
    source: DragSource,
    icon: Option<(WlSurface, Buffer)>,
    data: Data,
}

struct App {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    activation: Option<ActivationState>,
    ime: Ime,
    text_inputs: Option<ZwpTextInputManagerV3>,
    bus: Option<Bus>,
    reader: accesskit_unix::Adapter,
    /// the screen reader hasn't heard of the last frame, and when it last heard
    unread: bool,
    told: Instant,
    clipboard: Option<Clipboard>,
    events: channel::Sender<Event>,
    compositor: CompositorState,
    shm: Option<Shm>,
    pool: Option<SlotPool>,
    drag: Option<Drag>,
    /// the position in the running drag
    over: Option<(f32, f32)>,
    cursor_shapes: Option<CursorShapeManager>,
    loop_handle: LoopHandle<'static, App>,
    conn: Connection,
    qh: QueueHandle<App>,

    window: Window,
    /// Set when the compositor does fractional scaling
    viewport: Option<WpViewport>,
    _fractional: Option<WpFractionalScaleV1>,
    seat: Option<WlSeat>,
    keyboard: Option<WlKeyboard>,
    pointer: Option<(WlPointer, Option<WpCursorShapeDeviceV1>)>,
    pointer_serial: u32,
    /// of the last key or button press, which some requests must name
    serial: u32,
    shape: Option<Shape>,
    mods: Modifiers,
    at: (f64, f64),

    ui: Ui,
    title: String,
    gpu: Option<Gpu>,
    size: (u32, u32), // logical pixels
    normal: (u32, u32),
    scale: f64,
    fullscreen: bool,
    resizable: bool,
    /// opacity, when we fade the window and not the compositor
    shown: Anim,
    fades: bool,
    closing: bool,
    frame_pending: bool,
    captures: Vec<PathBuf>,
    /// closing was asked for while files were on their way, or when it began
    close_asked: Option<Instant>,
    exit: bool,
    error: Option<Error>,
}

pub fn run(start: Vec<Loc>, bus: Option<Bus>, first: Option<(Ask, String)>, asks: mpsc::Receiver<(Ask, String)>) -> Result<(), Error> {
    let conn = Connection::connect_to_env().map_err(|e| format!("can't connect to a Wayland compositor: {e}"))?;
    let (globals, queue) = registry_queue_init::<App>(&conn)?;
    let qh = queue.handle();
    let mut event_loop: EventLoop<App> = EventLoop::try_new()?;
    let handle = event_loop.handle();
    WaylandSource::new(conn.clone(), queue).insert(handle.clone())?;
    let (events, receiver) = channel::channel::<Event>();
    handle.insert_source(receiver, |e, _, app| match e {
        channel::Event::Msg(Event::Ui(m)) => app.ui.tell(m),
        channel::Event::Msg(Event::Dropped { offer, items, to, mv }) => {
            offer.finish();
            offer.destroy();
            app.ui.dropped(items, to, mv);
        }
        channel::Event::Msg(Event::Ask(ask, token)) => {
            if let (Some(a), false) = (&app.activation, token.is_empty()) {
                a.activate::<App>(app.window.wl_surface(), token);
            }
            app.ui.tell(Msg::Ask(ask));
        }
        channel::Event::Msg(Event::Reading(on)) => {
            app.ui.reading = on;
            app.ui.dirty = true;
        }
        channel::Event::Closed => {}
    })?;
    let tx = events.clone();
    std::thread::spawn(move || {
        first.into_iter().chain(asks).try_for_each(|(ask, token)| tx.send(Event::Ask(ask, token)).map_err(drop))
    });

    let compositor = CompositorState::bind(&globals, &qh)?;
    let shell = XdgShell::bind(&globals, &qh)?;
    let surface = compositor.create_surface(&qh);
    let viewporter: Option<WpViewporter> = globals.bind(&qh, 1..=1, Extra).ok();
    let scaler: Option<WpFractionalScaleManagerV1> = globals.bind(&qh, 1..=1, Extra).ok();
    let (viewport, fractional) = match (viewporter, scaler) {
        (Some(v), Some(s)) => (Some(v.get_viewport(&surface, &qh, Extra)), Some(s.get_fractional_scale(&surface, &qh, Extra))),
        _ => (None, None),
    };
    // the title bar is ours
    let window = shell.create_window(surface, WindowDecorations::RequestClient, &qh);
    window.set_app_id(APP_ID);
    window.set_min_size(Some((640, 400)));
    window.commit();
    let activation = ActivationState::bind(&globals, &qh).ok();
    if let (Some(a), Ok(token)) = (&activation, std::env::var("XDG_ACTIVATION_TOKEN")) {
        a.activate::<App>(window.wl_surface(), token);
    }

    let on_umbriel = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_lowercase().contains("umbriel"));
    let fades = !on_umbriel;
    let tx = events.clone();
    let mut ui = Ui::new(start, Arc::new(move |m| drop(tx.send(Event::Ui(m)))));
    ui.outline = !on_umbriel;
    let size = (ui.config.width, ui.config.height);
    let mut app = App {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        activation,
        ime: Ime::default(),
        text_inputs: globals.bind(&qh, 1..=1, Extra).ok(),
        bus,
        reader: accesskit_unix::Adapter::new(Reader(events.clone()), Reader(events.clone()), Reader(events.clone())),
        unread: false,
        told: Instant::now(),
        clipboard: DataDeviceManagerState::bind(&globals, &qh)
            .ok()
            .map(|manager| Clipboard { manager, device: None, source: None, data: Data::Text(String::new()) }),
        events,
        compositor,
        shm: Shm::bind(&globals, &qh).ok(),
        pool: None,
        drag: None,
        over: None,
        cursor_shapes: CursorShapeManager::bind(&globals, &qh).ok(),
        loop_handle: handle,
        conn: conn.clone(),
        qh: qh.clone(),
        window,
        viewport,
        _fractional: fractional,
        seat: None,
        keyboard: None,
        pointer: None,
        pointer_serial: 0,
        serial: 0,
        shape: None,
        mods: Modifiers::default(),
        at: (0.0, 0.0),
        ui,
        title: String::new(),
        gpu: None,
        size,
        normal: size,
        scale: 1.0,
        fullscreen: false,
        resizable: true,
        shown: Anim::new(if fades { 0.0 } else { 1.0 }),
        fades,
        closing: false,
        frame_pending: false,
        captures: Vec::new(),
        close_asked: None,
        exit: false,
        error: None,
    };
    let mut script = Script::from_env();
    while !app.exit {
        let now = Instant::now();
        let mut wait = app.ui.next_wake(now);
        if let Some(s) = &script {
            wait = wait.min(s.at.saturating_duration_since(now));
        }
        if app.unread {
            wait = wait.min(READ_EVERY);
        }
        event_loop.dispatch(Some(wait), &mut app)?;
        app.ui.tick(Instant::now());
        if let Some(s) = &mut script {
            if app.gpu.is_some() && app.captures.is_empty() {
                app.captures.extend(s.step(&mut app.ui));
            }
        }
        app.settle();
    }
    app.error.map_or(Ok(()), Err)
}

impl App {
    fn fail(&mut self, e: impl Into<Error>) {
        self.error.get_or_insert(e.into());
        self.exit = true;
    }

    /// After every batch of events: do what the interface asked for, and draw if needed.
    fn settle(&mut self) {
        for r in std::mem::take(&mut self.ui.requests) {
            self.request(r);
        }
        let title = self.ui.title();
        if title != self.title {
            self.window.set_title(title.clone());
            self.title = title;
        }
        self.point();
        let now = Instant::now();
        let late = self.close_asked.is_none_or(|t| now - t > Duration::from_secs(3));
        if self.closing && !self.shown.active(now) && (late || !self.ui.working()) {
            self.exit = true;
            return;
        }
        let moving = self.ui.moving() || self.shown.active(now);
        if (self.ui.dirty || moving || !self.captures.is_empty()) && !self.frame_pending {
            self.draw(now);
        }
        self.place_ime();
        if self.unread && self.told.elapsed() >= READ_EVERY {
            (self.unread, self.told) = (false, Instant::now());
            let (ui, size, scale) = (&mut self.ui, (self.size.0 as f32, self.size.1 as f32), self.scale);
            self.reader.update_if_active(|| access::tree(ui, size, scale));
        }
    }

    /// Tell the input method where text goes and what's there, or that there's nowhere to type.
    fn place_ime(&mut self) {
        let (Some(input), true) = (&self.ime.input, self.ime.here) else { return };
        let now = self.ui.caret.filter(|_| self.ui.typing() && self.ui.menu.is_none()).map(|c| Typing {
            // longer than the protocol lets through: none
            around: self.ui.around().filter(|a| a.0.len() < 4000),
            rect: (c.x as i32, c.y as i32, c.w.ceil() as i32, c.h as i32),
        });
        if now == self.ime.state {
            return;
        }
        let Some(t) = &now else {
            input.disable();
            input.commit();
            self.ui.preedit.clear();
            self.ime.state = None;
            return;
        };
        if self.ime.state.is_none() {
            input.enable();
        }
        let (hint, purpose) = if self.ui.secret() {
            (ContentHint::HiddenText | ContentHint::SensitiveData, ContentPurpose::Password)
        } else {
            (ContentHint::None, ContentPurpose::Normal)
        };
        input.set_content_type(hint, purpose);
        if let Some((text, at)) = &t.around {
            input.set_surrounding_text(text.clone(), *at as i32, *at as i32);
            input.set_text_change_cause(if self.ime.caused { ChangeCause::InputMethod } else { ChangeCause::Other });
        }
        input.set_cursor_rectangle(t.rect.0, t.rect.1, t.rect.2, t.rect.3);
        input.commit();
        self.ime.caused = false;
        self.ime.state = now;
    }

    fn request(&mut self, r: Request) {
        match r {
            Request::CopyFiles { items, cut } => self.offer(Data::Files { items, cut }),
            Request::CopyText(text) => self.offer(Data::Text(text)),
            Request::ClearClipboard => {
                if let Some(c) = self.clipboard.as_mut().filter(|c| c.source.is_some()) {
                    if let Some(d) = &c.device {
                        d.unset_selection(self.serial);
                    }
                    c.source = None;
                }
            }
            Request::PasteFiles => self.paste(true),
            Request::PasteText => self.paste(false),
            Request::Drag(items) => self.start_drag(items),
            Request::Close => {
                if self.ui.working() && self.close_asked.is_none_or(|t| t.elapsed() > Duration::from_secs(6)) {
                    self.close_asked = Some(Instant::now());
                    return self.ui.say(tr("Still working on your files. Close again to stop that.").into(), false);
                }
                self.close_asked = Some(Instant::now());
                self.closing = true;
                if let Some(b) = &self.bus {
                    b.leave();
                }
                self.ui.quit();
                if self.fades {
                    self.shown.to(0.0, Instant::now(), self.ui.theme.motion.exit);
                }
            }
            Request::Minimize => self.window.set_minimized(),
            Request::Maximize if self.ui.maximized => self.window.unset_maximized(),
            Request::Maximize => self.window.set_maximized(),
            Request::Fullscreen if self.fullscreen => self.window.unset_fullscreen(),
            Request::Fullscreen => self.window.set_fullscreen(None),
            Request::Move | Request::Menu => {
                let Some(seat) = &self.seat else { return };
                if r == Request::Move {
                    self.window.move_(seat, self.serial);
                } else {
                    self.window.show_window_menu(seat, self.serial, (self.at.0 as i32, self.at.1 as i32));
                }
                self.ui.press = None; // the compositor takes the pointer from here
            }
        }
    }

    fn offer(&mut self, data: Data) {
        let Some(c) = &mut self.clipboard else { return };
        if let Some(d) = &c.device {
            let kinds: &[&str] = if matches!(data, Data::Files { .. }) { &FILE_TYPES } else { &TEXT_TYPES };
            let s = c.manager.create_copy_paste_source(&self.qh, kinds.iter().copied());
            s.set_selection(d, self.serial);
            c.source = Some(s);
        }
        c.data = data;
    }

    fn paste(&mut self, files: bool) {
        let Some(c) = &self.clipboard else { return };
        if c.source.is_some() {
            // our own: asking the compositor for it would wait for ourselves
            let m = match (files, c.data.clone()) {
                (true, Data::Files { items, cut }) => Msg::Paste { items, cut },
                (true, Data::Text(_)) => Msg::Paste { items: Vec::new(), cut: false },
                (false, d) => Msg::PasteText(d.bytes(TEXT_TYPES[0])),
            };
            return self.ui.tell(m);
        }
        let offer = c.device.as_ref().and_then(|d| d.data().selection_offer());
        let get = |kind: &str| {
            let o = offer.as_ref()?;
            o.with_mime_types(|have| have.iter().any(|h| h == kind)).then(|| o.receive(kind.to_owned()).map_err(std::io::Error::other))
        };
        let events = self.events.clone();
        // the other program may be slow, so read somewhere else
        if files {
            let (gnome, uris, kde) = (get(GNOME), get(URIS), get(KDE));
            std::thread::spawn(move || {
                let gnome = gnome.map(read).unwrap_or_default();
                let uris = uris.map(read).unwrap_or_default();
                let cut = gnome.starts_with("cut") || kde.map(read).is_some_and(|k| k.starts_with('1'));
                let items = parse_files(if gnome.is_empty() { &uris } else { &gnome });
                let _ = events.send(Event::Ui(Msg::Paste { items, cut }));
            });
        } else if let Some(pipe) = TEXT_TYPES.into_iter().find_map(get) {
            std::thread::spawn(move || drop(events.send(Event::Ui(Msg::PasteText(read(pipe))))));
        }
    }

    fn start_drag(&mut self, items: Vec<Loc>) {
        let Some((c, d)) = self.clipboard.as_ref().and_then(|c| Some((c, c.device.as_ref()?))) else { return };
        let source = c.manager.create_drag_and_drop_source(&self.qh, FILE_TYPES, DndAction::Copy | DndAction::Move);
        let picture = self.gpu.as_mut().and_then(|g| self.ui.ghost(&mut g.renderer));
        let icon = picture.and_then(|(w, h, mut pixels)| {
            let shm = self.shm.as_ref()?;
            if self.pool.is_none() {
                self.pool = SlotPool::new(pixels.len(), shm).ok();
            }
            let (buffer, canvas) = self.pool.as_mut()?.create_buffer(w, h, w * 4, wl_shm::Format::Argb8888).ok()?;
            pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
            // the pool rounds sizes up to 64 bytes, so there can be a little more room than picture
            canvas[..pixels.len()].copy_from_slice(&pixels);
            let s = self.compositor.create_surface(&self.qh);
            Some((s, buffer))
        });
        source.start_drag(d, self.window.wl_surface(), icon.as_ref().map(|i| &i.0), self.serial);
        if let Some((s, b)) = &icon {
            // drawn at a whole scale, so nothing else is needed to show it at the right size
            s.set_buffer_scale(self.ghost_scale());
            if s.version() >= 5 {
                s.offset(10, 8);
            }
            let _ = b.attach_to(s);
            s.damage_buffer(0, 0, i32::MAX, i32::MAX);
            s.commit();
        }
        self.drag = Some(Drag { source, icon, data: Data::Files { items, cut: false } });
    }

    fn ghost_scale(&self) -> i32 {
        self.scale.ceil() as i32
    }

    fn drag_ended(&mut self) {
        if let Some((s, _)) = self.drag.take().and_then(|d| d.icon) {
            s.destroy();
        }
        self.ui.dragging.clear();
        self.ui.dirty = true;
    }

    /// A drag is over the window: say what would happen here.
    fn dragged(&mut self) {
        let Some(p) = self.over else { return };
        let Some(offer) = self.clipboard.as_ref().and_then(|c| c.device.as_ref()?.data().drag_offer()) else { return };
        let has = offer.with_mime_types(|t| t.iter().any(|t| t == URIS));
        let ok = self.ui.drag_over(Some(p)) && has;
        offer.accept_mime_type(offer.serial, ok.then(|| URIS.to_owned()));
        let want = match self.mods {
            Modifiers { ctrl: true, .. } => DndAction::Copy,
            Modifiers { shift: true, .. } => DndAction::Move,
            _ if self.ui.drop_moves() => DndAction::Move,
            _ => DndAction::Copy,
        };
        if ok && matches!(self.ui.over.as_ref().and_then(|o|o.target.as_ref()),Some((_,crate::ui::Destination::Bookmarks))) {
            offer.set_actions(DndAction::Copy,DndAction::Copy);
        } else if ok {
            offer.set_actions(DndAction::Copy | DndAction::Move, want);
        } else {
            offer.set_actions(DndAction::None, DndAction::None);
        }
    }

    fn physical(&self) -> (i32, i32) {
        let px = |v: u32| (v as f64 * self.scale).round().max(1.0) as i32;
        (px(self.size.0), px(self.size.1))
    }

    fn set_scale(&mut self, scale: f64) {
        if scale == self.scale || scale <= 0.0 {
            return;
        }
        self.scale = scale;
        self.resize();
    }

    fn resize(&mut self) {
        self.ui.dirty = true;
        let Some(gpu) = &self.gpu else { return };
        let (w, h) = self.physical();
        gpu.window.resize(w, h, 0, 0);
        match &self.viewport {
            Some(v) => v.set_destination(self.size.0 as i32, self.size.1 as i32),
            None => self.window.wl_surface().set_buffer_scale(self.scale as i32),
        }
    }

    fn draw(&mut self, now: Instant) {
        let (w, h) = self.physical();
        let Some(gpu) = &mut self.gpu else { return };
        self.ui.dirty = false;
        if self.fades && !self.closing {
            self.shown.to(1.0, now, self.ui.theme.motion.enter);
        }
        let shown = self.shown.get(now).clamp(0.0, 1.0);
        let t = &self.ui.theme;
        let look = Look {
            scale: if t.motion.spatial { 0.965 + 0.035 * shown } else { 1.0 },
            opacity: shown,
            radius: if self.ui.round { 12.0 * t.round * self.scale as f32 } else { 0.0 },
        };
        for _ in 0..2 {
            gpu.renderer.scale = self.scale as f32;
            self.ui.draw(&mut gpu.renderer, (self.size.0 as f32, self.size.1 as f32), now);
            match gpu.renderer.finish(w, h, look) {
                Ok(true) => {}
                Ok(false) => break,
                Err(e) => return self.fail(e),
            }
            gpu.renderer.clear_glyphs(); // the atlas was full: start over with what's on screen
        }
        for path in std::mem::take(&mut self.captures) {
            if let Err(e) = crate::script::save(&path, w, h, &gpu.renderer.read_pixels(w, h)) {
                return self.fail(e);
            }
        }
        let surface = self.window.wl_surface();
        surface.frame(&self.qh, FrameCallbackData(surface.clone()));
        self.frame_pending = true;
        self.unread |= self.ui.reading;
        if let Err(e) = gpu.egl.swap_buffers(gpu.display, gpu.surface) {
            self.fail(e);
        }
    }

    /// The window edge under the pointer, for resizing.
    fn edge(&self) -> Option<ResizeEdge> {
        if !self.resizable {
            return None;
        }
        let ((x, y), (w, h), m) = (self.at, self.size, 5.0);
        let (l, r, t, b) = (x < m, x >= w as f64 - m, y < m, y >= h as f64 - m);
        Some(match (l, r, t, b) {
            (true, _, true, _) => ResizeEdge::TopLeft,
            (true, _, _, true) => ResizeEdge::BottomLeft,
            (_, true, true, _) => ResizeEdge::TopRight,
            (_, true, _, true) => ResizeEdge::BottomRight,
            (true, ..) => ResizeEdge::Left,
            (_, true, ..) => ResizeEdge::Right,
            (_, _, true, _) => ResizeEdge::Top,
            (_, _, _, true) => ResizeEdge::Bottom,
            _ => return None,
        })
    }

    fn point(&mut self) {
        if self.ui.pointer.is_none() {
            return;
        }
        let shape = match self.edge().filter(|_| self.ui.press.is_none()) {
            Some(ResizeEdge::Left | ResizeEdge::Right) => Shape::EwResize,
            Some(ResizeEdge::Top | ResizeEdge::Bottom) => Shape::NsResize,
            Some(ResizeEdge::TopLeft | ResizeEdge::BottomRight) => Shape::NwseResize,
            Some(_) => Shape::NeswResize,
            None => match self.ui.cursor() {
                Cursor::Default => Shape::Default,
                Cursor::Text => Shape::Text,
                Cursor::Pointer => Shape::Pointer,
                Cursor::Resize => Shape::ColResize,
            },
        };
        if self.shape != Some(shape) {
            if let Some((_, Some(d))) = &self.pointer {
                d.set_shape(self.pointer_serial, shape);
            }
            self.shape = Some(shape);
        }
    }

    fn key(&mut self, e: &KeyEvent) {
        if !self.closing {
            self.ui.key(e.keysym, e.utf8.as_deref(), self.mods);
        }
    }

    fn pos(&self) -> (f32, f32) {
        (self.at.0 as f32, self.at.1 as f32)
    }

    fn scroll(&mut self, v: &AxisScroll) {
        let wheel = v.value120 != 0 || v.discrete != 0;
        let dy = if v.value120 != 0 {
            v.value120 as f32 / 120.0
        } else if v.discrete != 0 {
            v.discrete as f32
        } else {
            v.absolute as f32
        };
        if dy != 0.0 {
            self.ui.scroll(dy, wheel);
        }
    }
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.ui.requests.push(Request::Close);
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window, c: WindowConfigure, _: u32) {
        let free = !(c.is_maximized() || c.is_fullscreen() || c.is_tiled());
        self.size = (c.new_size.0.map_or(self.normal.0, |v| v.get()), c.new_size.1.map_or(self.normal.1, |v| v.get()));
        if free {
            self.normal = self.size;
            (self.ui.config.width, self.ui.config.height) = self.size;
        }
        self.ui.maximized = c.is_maximized();
        self.ui.round = free;
        self.resizable = free;
        self.fullscreen = c.is_fullscreen();
        if self.gpu.is_none() {
            let (w, h) = self.physical();
            let fonts = match Fonts::new(&self.ui.theme.ui_font, &self.ui.theme.mono_font) {
                Ok(f) => f,
                Err(e) => return self.fail(e),
            };
            match Gpu::new(&self.conn, self.window.wl_surface(), w, h, fonts) {
                Ok(g) => self.gpu = Some(g),
                Err(e) => return self.fail(e),
            }
        }
        self.resize();
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, factor: i32) {
        if self.viewport.is_none() {
            self.set_scale(factor as f64);
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {
        self.frame_pending = false;
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: WlSeat, capability: Capability) {
        if self.seat.is_none() {
            if let Some(c) = &mut self.clipboard {
                c.device = Some(c.manager.get_data_device(qh, &seat));
            }
            self.seat = Some(seat.clone());
        }
        if self.ime.input.is_none() {
            self.ime.input = self.text_inputs.as_ref().map(|m| m.get_text_input(&seat, qh, Extra));
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            let repeat = Box::new(|app: &mut App, _: &WlKeyboard, e: KeyEvent| app.key(&e));
            match self.seats.get_keyboard_with_repeat(qh, &seat, None, self.loop_handle.clone(), repeat) {
                Ok(k) => self.keyboard = Some(k),
                Err(e) => eprintln!("flamenco-files: no keyboard: {e}"),
            }
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            if let Ok(p) = self.seats.get_pointer(qh, &seat) {
                let shape = self.cursor_shapes.as_ref().map(|m| m.get_shape_device(&p, qh));
                self.pointer = Some((p, shape));
            }
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat, capability: Capability) {
        if capability == Capability::Keyboard {
            if let Some(k) = self.keyboard.take() {
                k.release();
            }
        }
        if capability == Capability::Pointer {
            if let Some((p, shape)) = self.pointer.take() {
                if let Some(s) = shape {
                    s.destroy();
                }
                p.release();
            }
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: WlSeat) {
        if self.seat.as_ref() == Some(&seat) {
            self.seat = None;
        }
    }
}

impl KeyboardHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: &WlSurface, _: u32, _: &[u32], _: &[Keysym]) {
        self.ui.focused = true;
        self.reader.update_window_focus_state(true);
        self.ui.blink = Instant::now();
        self.ui.dirty = true;
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: &WlSurface, _: u32) {
        self.ui.focused = false;
        self.reader.update_window_focus_state(false);
        self.ui.dirty = true;
    }
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, serial: u32, e: KeyEvent) {
        self.serial = serial;
        self.key(&e);
    }
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, e: KeyEvent) {
        self.key(&e);
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, _: KeyEvent) {}
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, m: Modifiers, _: RawModifiers, _: u32) {
        self.mods = m;
        self.ui.mods = m;
        self.dragged();
    }
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlPointer, events: &[PointerEvent]) {
        for e in events {
            self.at = e.position;
            match &e.kind {
                PointerEventKind::Enter { serial } => {
                    self.pointer_serial = *serial;
                    self.shape = None;
                    self.ui.motion(Some(self.pos()));
                }
                PointerEventKind::Leave { .. } => self.ui.motion(None),
                PointerEventKind::Motion { .. } => self.ui.motion(Some(self.pos())),
                PointerEventKind::Press { button, serial, .. } if !self.closing => {
                    self.serial = *serial;
                    match (self.edge(), &self.seat) {
                        (Some(edge), Some(seat)) if *button == ui::LEFT => self.window.resize(seat, *serial, edge),
                        _ => self.ui.press(self.pos(), *button),
                    }
                }
                PointerEventKind::Release { button: ui::LEFT, .. } => self.ui.release(),
                PointerEventKind::Axis { vertical, .. } => self.scroll(vertical),
                _ => {}
            }
        }
    }
}

impl DataDeviceHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, x: f64, y: f64, _: &WlSurface) {
        self.over = Some((x as f32, y as f32));
        self.dragged();
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        self.over = None;
        self.ui.drag_over(None);
    }
    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, x: f64, y: f64) {
        self.over = Some((x as f32, y as f32));
        self.dragged();
    }
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        self.over = None;
        let to = self.ui.over.take().and_then(|o| o.target).map(|t| t.1);
        let Some(offer) = self.clipboard.as_ref().and_then(|c| c.device.as_ref()?.data().drag_offer()) else { return };
        let mv = offer.selected_action == DndAction::Move;
        let (Some(to), true) = (to, mv || offer.selected_action == DndAction::Copy) else { return offer.destroy() };
        if let Some(Drag { data: Data::Files { items, .. }, .. }) = &self.drag {
            // ours: reading it back would wait for ourselves
            let _ = self.events.send(Event::Dropped { offer, items: items.clone(), to, mv });
            return;
        }
        let pipe = offer.receive(URIS.into());
        let events = self.events.clone();
        std::thread::spawn(move || {
            let items = parse_files(&read(pipe));
            let _ = events.send(Event::Dropped { offer, items, to, mv });
        });
    }
}

impl DataOfferHandler for App {
    fn source_actions(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
    fn selected_action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
}

impl DataSourceHandler for App {
    fn accept_mime(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: Option<String>) {}
    fn send_request(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource, kind: String, mut fd: WritePipe) {
        let data = match (&self.drag, &self.clipboard) {
            (Some(d), _) if d.source.inner() == source => &d.data,
            (_, Some(c)) => &c.data,
            _ => return,
        };
        let text = data.bytes(&kind);
        // whoever pastes may read slowly
        std::thread::spawn(move || {
            let _ = fd.write_all(text.as_bytes());
        });
    }
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if let Some(c) = self.clipboard.as_mut().filter(|c| c.source.as_ref().is_some_and(|s| s.inner() == source)) {
            c.source = None;
        }
        if self.drag.as_ref().is_some_and(|d| d.source.inner() == source) {
            self.drag_ended();
        }
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {
        self.drag_ended();
    }
    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

impl ActivationHandler for App {
    type RequestUdata = ();
    fn new_token(&mut self, _: String, _: &RequestData<()>) {}
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        self.shm.as_mut().expect("only called for a bound wl_shm")
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_registry!(App);
delegate_dispatch2!(App);
