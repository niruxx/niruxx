//! The window: Wayland events in, frames out.

use flamenco_ui::anim::Anim;
use crate::config::{Config, Fade};
use flamenco_ui::render::{Look, Renderer};
use crate::session::Keeper;
use crate::ui::{Cursor, Event, Post, Request, Ui};
use smithay_client_toolkit::{
    activation::{ActivationHandler, ActivationState, RequestData},
    compositor::{CompositorHandler, CompositorState, FrameCallbackData},
    data_device_manager::{
        data_device::{DataDevice, DataDeviceHandler},
        data_offer::{DataOfferHandler, DragOffer},
        data_source::{CopyPasteSource, DataSourceHandler, DragSource},
        DataDeviceManagerState, WritePipe,
    },
    delegate_dispatch2, delegate_registry,
    dispatch2::Dispatch2,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{channel, generic::Generic, EventLoop, Interest, LoopHandle, Mode, PostAction},
        calloop_wayland_source::WaylandSource,
        client::{
            globals::registry_queue_init,
            protocol::{
                wl_data_device::WlDataDevice, wl_data_device_manager::DndAction, wl_data_source::WlDataSource,
                wl_keyboard::WlKeyboard, wl_output, wl_pointer::WlPointer, wl_seat::WlSeat, wl_surface::WlSurface,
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
                primary_selection::zv1::client::{
                    zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
                    zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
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
    primary_selection::{
        device::{PrimarySelectionDevice, PrimarySelectionDeviceHandler},
        selection::{PrimarySelectionSource, PrimarySelectionSourceHandler},
        PrimarySelectionManagerState,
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
};
use std::{
    io::{Read, Write},
    os::unix::net::UnixListener,
    path::PathBuf,
    time::{Duration, Instant},
};

pub const APP_ID: &str = "flamenco-edit";
const FILES: &str = "text/uri-list";
const TEXT_TYPES: [&str; 4] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING"];

type Error = Box<dyn std::error::Error>;
type Gpu = flamenco_ui::Gpu<Renderer>;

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
no_events!(WpFractionalScaleManagerV1, WpViewporter, WpViewport, ZwpTextInputManagerV3);

/// What an input method sent, until it says that's all.
#[derive(Default)]
struct Composed {
    delete: (u32, u32),
    commit: Option<String>,
    preedit: (String, usize),
}

struct TextInput {
    proxy: ZwpTextInputV3,
    news: Composed,
    /// what it was told last: the caret's place, and the text around it
    told: Option<([i32; 4], (String, i32, i32))>,
    on: bool,
}

impl Dispatch2<ZwpTextInputV3, App> for Extra {
    fn event(&self, app: &mut App, _: &ZwpTextInputV3, e: zwp_text_input_v3::Event, _: &Connection, _: &QueueHandle<App>) {
        let Some(t) = &mut app.text_input else { return };
        match e {
            zwp_text_input_v3::Event::Enter { .. } => {
                t.proxy.enable();
                t.proxy.set_content_type(ContentHint::Multiline, ContentPurpose::Normal);
                (t.on, t.told) = (true, None);
                app.tell_input();
            }
            zwp_text_input_v3::Event::Leave { .. } => {
                t.proxy.disable();
                t.proxy.commit();
                t.on = false;
                app.ui.compose((0, 0), None, Default::default());
            }
            zwp_text_input_v3::Event::PreeditString { text, cursor_end, .. } => {
                let text = text.unwrap_or_default();
                let caret = usize::try_from(cursor_end).ok().and_then(|c| text.get(..c)).map_or(text.chars().count(), |s| s.chars().count());
                t.news.preedit = (text, caret);
            }
            zwp_text_input_v3::Event::CommitString { text } => t.news.commit = text,
            zwp_text_input_v3::Event::DeleteSurroundingText { before_length, after_length } => t.news.delete = (before_length, after_length),
            zwp_text_input_v3::Event::Done { .. } => {
                let n = std::mem::take(&mut t.news);
                app.ui.compose(n.delete, n.commit.as_deref(), n.preedit);
            }
            _ => {}
        }
    }
}

struct Clipboard {
    manager: DataDeviceManagerState,
    device: Option<DataDevice>,
    /// what we copied, while it's still the clipboard's
    source: Option<CopyPasteSource>,
    text: String,
    drag: Option<DragSource>,
    drag_text: String,
    /// what other programs were told they may do with dragged text
    action: DndAction,
}

struct Primary {
    manager: PrimarySelectionManagerState,
    device: Option<PrimarySelectionDevice>,
    source: Option<PrimarySelectionSource>,
    text: String,
}

struct App {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    activation: Option<ActivationState>,
    clipboard: Option<Clipboard>,
    primary: Option<Primary>,
    inputs: Option<ZwpTextInputManagerV3>,
    text_input: Option<TextInput>,
    post: Post,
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
    /// of the last button press
    press_serial: u32,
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
    capture: Option<PathBuf>,
    exit: bool,
    error: Option<Error>,
}

pub fn run(config: Config, paths: Vec<PathBuf>, listener: Option<UnixListener>, adopt: Option<PathBuf>) -> Result<(), Error> {
    let conn = Connection::connect_to_env().map_err(|e| format!("can't connect to a Wayland compositor: {e}"))?;
    let (globals, queue) = registry_queue_init::<App>(&conn)?;
    let qh = queue.handle();
    let mut event_loop: EventLoop<App> = EventLoop::try_new()?;
    let handle = event_loop.handle();
    WaylandSource::new(conn.clone(), queue).insert(handle.clone())?;
    let (post, receiver) = channel::channel::<Event>();
    handle.insert_source(receiver, |e, _, app| {
        if let channel::Event::Msg(e) = e {
            if matches!(e, Event::Drop(..)) {
                app.finish_drop();
            }
            app.ui.arrived(e);
        }
    })?;
    let main = listener.is_some();
    if let Some(l) = listener {
        l.set_nonblocking(true)?;
        handle.insert_source(Generic::new(l, Interest::READ, Mode::Level), |_, l, app| {
            while let Ok((stream, _)) = l.accept() {
                app.remote(stream);
            }
            Ok(PostAction::Continue)
        })?;
    }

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
    window.set_min_size(Some((480, 320)));
    window.commit();
    let activation = ActivationState::bind(&globals, &qh).ok();
    if let (Some(a), Ok(token)) = (&activation, std::env::var("XDG_ACTIVATION_TOKEN")) {
        a.activate::<App>(window.wl_surface(), token);
    }

    let on_umbriel = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_lowercase().contains("umbriel"));
    let fades = match config.window.fade {
        Fade::Auto => !on_umbriel,
        Fade::Always => true,
        Fade::Never => false,
    };
    let size = (config.window.width, config.window.height);
    let (keeper, sessions) = Keeper::start(main, config.editor.restore_session, adopt);
    let mut ui = Ui::new(config, post.clone(), keeper)?;
    ui.outline = !on_umbriel;
    ui.restore(&sessions);
    if let Some(dir) = paths.first().and_then(|p| if p.is_dir() { Some(p.as_path()) } else { p.parent() }) {
        ui.root = dir.to_owned();
    }
    for p in &paths {
        ui.open(p);
    }
    let mut app = App {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        activation,
        clipboard: DataDeviceManagerState::bind(&globals, &qh)
            .ok()
            .map(|manager| Clipboard { manager, device: None, source: None, text: String::new(), drag: None, drag_text: String::new(), action: DndAction::empty() }),
        primary: PrimarySelectionManagerState::bind(&globals, &qh)
            .ok()
            .map(|manager| Primary { manager, device: None, source: None, text: String::new() }),
        inputs: globals.bind(&qh, 1..=1, Extra).ok(),
        text_input: None,
        post,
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
        press_serial: 0,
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
        capture: None,
        exit: false,
        error: None,
    };
    let mut access = crate::access::adapter(app.post.clone());
    let mut focused = false;
    let mut script = Script::from_env();
    while !app.exit {
        let now = Instant::now();
        let mut wait = app.ui.next_wake(now);
        if let Some(s) = &script {
            wait = wait.min(s.at.saturating_duration_since(now));
        }
        event_loop.dispatch(Some(wait), &mut app)?;
        app.ui.tick(Instant::now());
        if let Some(s) = &mut script {
            s.step(&mut app);
        }
        let changed = app.ui.dirty;
        app.settle();
        if focused != app.ui.focused {
            focused = app.ui.focused;
            access.update_window_focus_state(focused);
        }
        if changed && !app.ui.tabs.is_empty() {
            access.update_if_active(|| app.ui.access_tree());
        }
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
        self.ui.settle_selection();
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
        if self.closing && !self.shown.active(now) {
            self.exit = true;
            return;
        }
        let moving = self.ui.moving(now) || self.shown.active(now);
        if (self.ui.dirty || moving || self.capture.is_some()) && !self.frame_pending {
            self.draw(now);
        }
        self.tell_input();
    }

    fn request(&mut self, r: Request) {
        match r {
            Request::Copy(text) => {
                if let Some(c) = &mut self.clipboard {
                    if let Some(d) = &c.device {
                        let s = c.manager.create_copy_paste_source(&self.qh, TEXT_TYPES);
                        s.set_selection(d, self.serial);
                        c.source = Some(s);
                    }
                    c.text = text;
                }
            }
            Request::Paste => self.paste(),
            Request::Select(text) => {
                if let Some(p) = &mut self.primary {
                    if let Some(d) = &p.device {
                        let s = p.manager.create_selection_source(&self.qh, TEXT_TYPES);
                        s.set_selection(d, self.serial);
                        p.source = Some(s);
                    }
                    p.text = text;
                }
            }
            Request::PastePrimary => {
                let Some(p) = &self.primary else { return };
                if p.source.is_some() {
                    let text = p.text.clone();
                    return self.ui.paste(&text);
                }
                let Some(offer) = p.device.as_ref().and_then(|d| d.data().selection_offer()) else { return };
                let kind = offer.with_mime_types(|have| TEXT_TYPES.into_iter().find(|t| have.iter().any(|h| h == t)));
                if let Some(Ok(pipe)) = kind.map(|k| offer.receive(k.to_owned())) {
                    self.read(pipe, Event::Paste);
                }
            }
            Request::Drag(text) => {
                let Some(c) = &mut self.clipboard else { return };
                let Some(d) = &c.device else { return };
                let s = c.manager.create_drag_and_drop_source(&self.qh, TEXT_TYPES, DndAction::Copy | DndAction::Move);
                s.start_drag(d, self.window.wl_surface(), None, self.press_serial);
                (c.drag, c.drag_text, c.action) = (Some(s), text, DndAction::empty());
            }
            Request::Close => {
                self.closing = true;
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
                self.ui.held = None; // the compositor takes the pointer from here
            }
        }
    }

    fn paste(&mut self) {
        let Some(c) = &self.clipboard else { return };
        if c.source.is_some() {
            // our own text: asking the compositor for it would wait for ourselves
            let text = c.text.clone();
            return self.ui.paste(&text);
        }
        let Some(offer) = c.device.as_ref().and_then(|d| d.data().selection_offer()) else { return };
        let kind = offer.with_mime_types(|have| TEXT_TYPES.into_iter().find(|t| have.iter().any(|h| h == t)));
        if let Some(Ok(pipe)) = kind.map(|k| offer.receive(k.to_owned())) {
            self.read(pipe, Event::Paste);
        }
    }

    /// The other program may be slow, so read somewhere else.
    fn read(&self, mut pipe: impl Read + Send + 'static, wrap: impl FnOnce(String) -> Event + Send + 'static) {
        let post = self.post.clone();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if pipe.read_to_end(&mut bytes).is_ok() {
                let _ = post.send(wrap(String::from_utf8_lossy(&bytes).into_owned()));
            }
        });
    }

    fn offer(&self) -> Option<DragOffer> {
        self.clipboard.as_ref()?.device.as_ref()?.data().drag_offer()
    }

    /// Say what we'd take of what's dragged over us.
    fn consider(&self) -> Option<&'static str> {
        let offer = self.offer()?;
        let kind = offer.with_mime_types(|have| [FILES].into_iter().chain(TEXT_TYPES).find(|t| have.iter().any(|h| h == t)));
        offer.accept_mime_type(offer.serial, kind.map(str::to_owned));
        // files are opened where they are; text moves only within Quill, unless Ctrl is held
        let own = self.clipboard.as_ref().is_some_and(|c| c.drag.is_some());
        if own && !self.mods.ctrl {
            offer.set_actions(DndAction::Copy | DndAction::Move, DndAction::Move);
        } else {
            offer.set_actions(DndAction::Copy, DndAction::Copy);
        }
        kind
    }

    fn finish_drop(&self) {
        if let Some(o) = self.offer().filter(|o| !o.selected_action.is_empty()) {
            o.finish();
        }
    }

    /// Keep the input method's window at the caret, and tell it what's around.
    fn tell_input(&mut self) {
        let Some(t) = self.text_input.as_mut().filter(|t| t.on) else { return };
        let (b, s) = (self.ui.caret_box, self.scale as f32);
        let place = [b.x / s, b.y / s, b.w / s, b.h / s].map(|v| v.round() as i32);
        let around = self.ui.around();
        let now = Some((place, around));
        if t.told == now {
            return;
        }
        let Some((_, (text, caret, anchor))) = &now else { return };
        t.proxy.set_surrounding_text(text.clone(), *caret, *anchor);
        t.proxy.set_text_change_cause(ChangeCause::Other);
        t.proxy.set_cursor_rectangle(place[0], place[1], place[2].max(1), place[3].max(1));
        t.proxy.commit();
        t.told = now;
    }

    /// Another `flamenco-edit` was started: open its files here.
    fn remote(&mut self, mut stream: std::os::unix::net::UnixStream) {
        let mut text = Vec::new();
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
        if self.closing || stream.read_to_end(&mut text).is_err() {
            return;
        }
        use std::os::unix::ffi::OsStringExt;
        let mut parts = text.split(|b| *b == 0).map(|p| std::ffi::OsString::from_vec(p.to_vec()));
        let token = parts.next().unwrap_or_default();
        let paths: Vec<PathBuf> = parts.filter(|p| !p.is_empty()).map(PathBuf::from).collect();
        if paths.is_empty() {
            self.ui.new_tab();
        }
        for p in paths {
            self.ui.open(&p);
        }
        if let (Some(a), Ok(token)) = (&self.activation, token.into_string()) {
            a.activate::<App>(self.window.wl_surface(), token);
        }
        // so the other one knows it can quit
        let _ = stream.write_all(b"ok");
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
        if let Err(e) = self.ui.set_scale(scale as f32) {
            return self.fail(e);
        }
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
            radius: if self.ui.round { 12.0 * t.round.min(1.6) * self.scale as f32 } else { 0.0 },
        };
        for _ in 0..2 {
            self.ui.draw(&mut gpu.renderer, (w as f32, h as f32), now);
            if !gpu.renderer.finish(w, h, [0.0; 4], look) {
                break;
            }
            gpu.renderer.clear_glyphs(); // the atlas was full: start over with what's on screen
        }
        if let Some(path) = self.capture.take() {
            let ppm = [format!("P6 {w} {h} 255\n").into_bytes(), gpu.renderer.read_pixels(w, h)].concat();
            if let Err(e) = std::fs::write(path, ppm) {
                return self.fail(e);
            }
        }
        let surface = self.window.wl_surface();
        surface.frame(&self.qh, FrameCallbackData(surface.clone()));
        self.frame_pending = true;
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
        let shape = match self.edge().filter(|_| self.ui.held.is_none()) {
            Some(ResizeEdge::Left | ResizeEdge::Right) => Shape::EwResize,
            Some(ResizeEdge::Top | ResizeEdge::Bottom) => Shape::NsResize,
            Some(ResizeEdge::TopLeft | ResizeEdge::BottomRight) => Shape::NwseResize,
            Some(_) => Shape::NeswResize,
            None => match self.ui.cursor() {
                Cursor::Default => Shape::Default,
                Cursor::Text => Shape::Text,
                Cursor::Pointer => Shape::Pointer,
                Cursor::Resize => Shape::EwResize,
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

    fn scaled(&self) -> (f32, f32) {
        ((self.at.0 * self.scale) as f32, (self.at.1 * self.scale) as f32)
    }

    fn scroll(&mut self, h: &AxisScroll, v: &AxisScroll) {
        let line = self.ui.fonts.metrics.height;
        let wheel = h.value120 != 0 || v.value120 != 0 || h.discrete != 0 || v.discrete != 0;
        let by = |a: &AxisScroll| {
            if a.value120 != 0 {
                a.value120 as f32 / 120.0 * 3.0 * line
            } else if a.discrete != 0 {
                a.discrete as f32 * 3.0 * line
            } else {
                (a.absolute * self.scale) as f32
            }
        };
        let (dx, dy) = (by(h), by(v));
        if (dx, dy) != (0.0, 0.0) {
            self.ui.scroll(if self.mods.shift && dx == 0.0 { (dy, 0.0) } else { (dx, dy) }, wheel);
        }
    }
}

/// For development: FLAMENCO_EDIT_SCRIPT="wait 500; key ctrl+f; type fold; click 90 20; shot /tmp/a.ppm; quit"
struct Script {
    steps: std::vec::IntoIter<String>,
    at: Instant,
}

impl Script {
    fn from_env() -> Option<Self> {
        let text = std::env::var("FLAMENCO_EDIT_SCRIPT").ok()?;
        let steps: Vec<String> = text.split(';').map(|s| s.trim().to_owned()).collect();
        Some(Self { steps: steps.into_iter(), at: Instant::now() })
    }

    fn step(&mut self, app: &mut App) {
        while Instant::now() >= self.at && app.gpu.is_some() && app.capture.is_none() {
            let Some(step) = self.steps.next() else {
                self.at = Instant::now() + Duration::from_secs(3600);
                return;
            };
            let (verb, rest) = step.split_once(' ').unwrap_or((&step, ""));
            let numbers: Vec<f64> = rest.split(' ').filter_map(|n| n.parse().ok()).collect();
            match verb {
                "wait" => self.at = Instant::now() + Duration::from_millis(numbers.first().map_or(0, |n| *n as u64)),
                "shot" => app.capture = Some(rest.into()),
                "type" => rest.chars().for_each(|c| app.ui.key(Keysym::from_char(c), Some(&c.to_string()), Modifiers::default())),
                "key" => {
                    let mut parts: Vec<&str> = rest.split('+').collect();
                    let name = parts.pop().unwrap_or_default();
                    let has = |m: &str| parts.contains(&m);
                    let mods = Modifiers { ctrl: has("ctrl"), shift: has("shift"), alt: has("alt"), ..Default::default() };
                    let key = match name {
                        "enter" => Keysym::Return,
                        "esc" => Keysym::Escape,
                        "tab" => Keysym::Tab,
                        "space" => Keysym::space,
                        "menu" => Keysym::Menu,
                        "back" => Keysym::BackSpace,
                        "del" => Keysym::Delete,
                        "left" => Keysym::Left,
                        "pgdn" => Keysym::Page_Down,
                        "pgup" => Keysym::Page_Up,
                        f if f.len() > 1 && f.starts_with('f') => Keysym::new(Keysym::F1.raw() - 1 + f[1..].parse::<u32>().unwrap_or(1)),
                        "up" => Keysym::Up,
                        "down" => Keysym::Down,
                        "right" => Keysym::Right,
                        "home" => Keysym::Home,
                        "end" => Keysym::End,
                        n => Keysym::from_char(n.chars().next().unwrap_or(' ')),
                    };
                    app.ui.key(key, None, mods);
                }
                "altclick" if numbers.len() == 2 => {
                    app.at = (numbers[0], numbers[1]);
                    let p = app.scaled();
                    app.ui.alt = true;
                    app.ui.press(p, 0x110, false);
                    app.ui.release();
                    app.ui.alt = false;
                }
                "move" | "click" if numbers.len() == 2 => {
                    app.at = (numbers[0], numbers[1]);
                    let p = app.scaled();
                    app.ui.motion(Some(p));
                    if verb == "click" {
                        app.ui.press(p, 0x110, false);
                        app.ui.release();
                    }
                }
                "right" | "middle" | "press" | "drag" if numbers.len() == 2 => {
                    app.at = (numbers[0], numbers[1]);
                    let p = app.scaled();
                    app.ui.motion(Some(p));
                    match verb {
                        "right" => app.ui.press(p, 0x111, false),
                        "middle" => app.ui.press(p, 0x112, false),
                        "press" => app.ui.press(p, 0x110, false),
                        _ => {}
                    }
                }
                "release" => app.ui.release(),
                "dump" => {
                    let text = app.ui.tabs.iter().map(|t| format!("== {} dirty={} caret={}\n{}", t.doc.name(), t.doc.dirty(), t.doc.caret, t.doc.text));
                    let _ = std::fs::write(rest, text.collect::<Vec<_>>().join("\n") + &format!("\n== toast: {}\n", app.ui.toast));
                }
                "scroll" => app.ui.scroll((0.0, numbers.first().map_or(0.0, |n| *n as f32)), true),
                "quit" => app.ui.quit(),
                _ => eprintln!("flamenco-edit: unknown script step {step}"),
            }
            app.ui.dirty = true;
        }
    }
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.ui.quit();
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window, c: WindowConfigure, _: u32) {
        let free = !(c.is_maximized() || c.is_fullscreen() || c.is_tiled());
        self.size = (c.new_size.0.map_or(self.normal.0, |v| v.get()), c.new_size.1.map_or(self.normal.1, |v| v.get()));
        if free {
            self.normal = self.size;
        }
        self.ui.maximized = c.is_maximized();
        self.ui.round = free;
        self.resizable = free;
        self.fullscreen = c.is_fullscreen();
        if self.gpu.is_none() {
            let (w, h) = self.physical();
            match Gpu::new(&self.conn, self.window.wl_surface(), w, h, Renderer::new) {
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
            if let Some(p) = &mut self.primary {
                p.device = Some(p.manager.get_selection_device(qh, &seat));
            }
            if let Some(i) = &self.inputs {
                let proxy = i.get_text_input(&seat, qh, Extra);
                self.text_input = Some(TextInput { proxy, news: Composed::default(), told: None, on: false });
            }
            self.seat = Some(seat.clone());
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            let repeat = Box::new(|app: &mut App, _: &WlKeyboard, e: KeyEvent| app.key(&e));
            match self.seats.get_keyboard_with_repeat(qh, &seat, None, self.loop_handle.clone(), repeat) {
                Ok(k) => self.keyboard = Some(k),
                Err(e) => eprintln!("flamenco-edit: no keyboard: {e}"),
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
        self.ui.wake();
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: &WlSurface, _: u32) {
        self.ui.focused = false;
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
        self.ui.alt = m.alt;
    }
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlPointer, events: &[PointerEvent]) {
        const LEFT: u32 = 0x110;
        for e in events {
            self.at = e.position;
            match &e.kind {
                PointerEventKind::Enter { serial } => {
                    self.pointer_serial = *serial;
                    self.shape = None;
                    self.ui.motion(Some(self.scaled()));
                }
                PointerEventKind::Leave { .. } => self.ui.motion(None),
                PointerEventKind::Motion { .. } => self.ui.motion(Some(self.scaled())),
                PointerEventKind::Press { button, serial, .. } if !self.closing => {
                    self.serial = *serial;
                    self.press_serial = *serial;
                    match (self.edge(), &self.seat) {
                        (Some(edge), Some(seat)) if *button == LEFT => self.window.resize(seat, *serial, edge),
                        _ => self.ui.press(self.scaled(), *button, self.mods.shift),
                    }
                }
                PointerEventKind::Release { button: LEFT, .. } => self.ui.release(),
                PointerEventKind::Axis { horizontal, vertical, .. } => self.scroll(horizontal, vertical),
                _ => {}
            }
        }
    }
}

impl DataDeviceHandler for App {
    fn enter(&mut self, c: &Connection, q: &QueueHandle<Self>, d: &WlDataDevice, x: f64, y: f64, _: &WlSurface) {
        self.motion(c, q, d, x, y);
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        // after a drop this comes too, before the text has arrived
        if self.offer().is_none_or(|o| !o.dropped) {
            self.ui.drag_over(None, false);
        }
    }
    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, x: f64, y: f64) {
        let kind = self.consider();
        self.at = (x, y);
        self.ui.drag_over(Some(self.scaled()), kind.is_some_and(|k| k != FILES));
    }
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        let Some(offer) = self.offer() else { return };
        if self.clipboard.as_ref().is_some_and(|c| c.drag.is_some()) {
            // our own text: reading it would only bring back what we have
            self.ui.drop_own(offer.selected_action == DndAction::Copy);
            self.finish_drop();
            return;
        }
        let kind = offer.with_mime_types(|have| [FILES].into_iter().chain(TEXT_TYPES).find(|t| have.iter().any(|h| h == t)));
        let Some(kind) = kind else { return };
        if let Ok(pipe) = offer.receive(kind.to_owned()) {
            self.read(pipe, move |s| Event::Drop(s, kind == FILES));
        }
    }
}

impl PrimarySelectionDeviceHandler for App {
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &ZwpPrimarySelectionDeviceV1) {}
}

impl PrimarySelectionSourceHandler for App {
    fn send_request(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &ZwpPrimarySelectionSourceV1, _: String, fd: WritePipe) {
        if let Some(p) = &self.primary {
            send(fd, p.text.clone());
        }
    }
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &ZwpPrimarySelectionSourceV1) {
        if let Some(p) = self.primary.as_mut().filter(|p| p.source.as_ref().is_some_and(|s| s.inner() == source)) {
            p.source = None;
        }
    }
}

/// Whoever pastes may read slowly.
fn send(mut fd: WritePipe, text: String) {
    std::thread::spawn(move || {
        let _ = fd.write_all(text.as_bytes());
    });
}

impl DataOfferHandler for App {
    fn source_actions(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
    fn selected_action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
}

impl DataSourceHandler for App {
    fn accept_mime(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: Option<String>) {}
    fn send_request(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource, _: String, fd: WritePipe) {
        let Some(c) = &self.clipboard else { return };
        let dragged = c.drag.as_ref().is_some_and(|d| d.inner() == source);
        send(fd, if dragged { c.drag_text.clone() } else { c.text.clone() });
    }
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        let Some(c) = &mut self.clipboard else { return };
        if c.drag.as_ref().is_some_and(|d| d.inner() == source) {
            c.drag = None;
            self.ui.drag_done(false);
        } else if c.source.as_ref().is_some_and(|s| s.inner() == source) {
            c.source = None;
        }
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {
        let Some(c) = &mut self.clipboard else { return };
        c.drag = None;
        // already handled if it was dropped on ourselves
        self.ui.drag_done(c.action == DndAction::Move);
    }
    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, action: DndAction) {
        if let Some(c) = &mut self.clipboard {
            c.action = action;
        }
    }
}

impl ActivationHandler for App {
    type RequestUdata = ();
    fn new_token(&mut self, _: String, _: &RequestData<()>) {}
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_registry!(App);
delegate_dispatch2!(App);
