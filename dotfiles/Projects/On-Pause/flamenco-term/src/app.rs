//! The window: Wayland events in, frames out.

use crate::anim::{Anim, Curve, Motion};
use crate::clipboard::{self, Board, Clipboard};
use crate::config::{self, Config};
use crate::input::{self, Action};
use crate::layout::{Axis, Id, Layout, Node, Rect};
use crate::mouse::{self, Kind};
use crate::render::{Ink, Letters, Look as Shown, Renderer, EVERYWHERE};
use crate::settings::{self, Choices, Item};
use crate::terminal::{indexed, Look, Process, Terminal, URLS};
use crate::text::Fonts;
use crate::theme::{self, Theme};
use flamenco_ui::color::rgba;
use flamenco_ui::shell::{Source, Wallpaper};
use crate::ui::{AskView, Chrome, Entry, Hit, MenuView, Pick, SearchView, SettingsView, TabView, View, FONT, STATUS_BAR, TITLE_BAR};
use alacritty_terminal::event::{Event, WindowSize};
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::selection::SelectionType;
use alacritty_terminal::term::search::{Match, RegexSearch};
use alacritty_terminal::term::{ClipboardType, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::Rgb as AnsiRgb;
use rustix::fs::inotify;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData},
    delegate_dispatch2, delegate_registry,
    dispatch2::Dispatch2,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            channel,
            generic::Generic,
            timer::{TimeoutAction, Timer},
            EventLoop, Interest, LoopHandle, Mode, PostAction,
        },
        calloop_wayland_source::WaylandSource,
        client::{
            globals::registry_queue_init,
            protocol::{wl_keyboard::WlKeyboard, wl_output, wl_pointer::WlPointer, wl_seat::WlSeat, wl_surface::WlSurface},
            Connection, Proxy, QueueHandle,
        },
        csd_frame::WindowManagerCapabilities as Capabilities,
        protocols::wp::{
            cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
            fractional_scale::v1::client::{
                wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
                wp_fractional_scale_v1::{self, WpFractionalScaleV1},
            },
            text_input::zv3::client::{
                zwp_text_input_manager_v3::ZwpTextInputManagerV3,
                zwp_text_input_v3::{self, ContentHint, ContentPurpose, ZwpTextInputV3},
            },
            viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
        },
        protocols::xdg::shell::client::xdg_toplevel::ResizeEdge,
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
use std::collections::{HashMap, VecDeque};
use std::{mem::MaybeUninit, os::fd::OwnedFd, rc::Rc};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const APP_ID: &str = "vesper";
const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;
const MIDDLE: u32 = 0x112;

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

/// Text from an input method, for languages that need more than a keyboard.
impl Dispatch2<ZwpTextInputV3, App> for Extra {
    fn event(&self, app: &mut App, input: &ZwpTextInputV3, e: zwp_text_input_v3::Event, _: &Connection, _: &QueueHandle<App>) {
        use zwp_text_input_v3::Event as E;
        match e {
            E::Enter { .. } => {
                input.enable();
                input.set_content_type(ContentHint::None, ContentPurpose::Terminal);
                app.ime.on = true;
                app.ime.rect = None;
                app.dirty = true; // drawing sends where the cursor is
            }
            E::Leave { .. } => {
                input.disable();
                input.commit();
                app.ime = Ime { input: app.ime.input.take(), ..Ime::default() };
                app.dirty = true;
            }
            // these only count once Done arrives
            E::PreeditString { text, .. } => app.ime.next.0 = text.unwrap_or_default(),
            E::CommitString { text } => app.ime.next.1 = text.unwrap_or_default(),
            E::Done { .. } => {
                let (preedit, text) = std::mem::take(&mut app.ime.next);
                app.ime.preedit = preedit;
                app.dirty = true;
                if !text.is_empty() {
                    app.insert(&text);
                }
            }
            _ => {}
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
no_events!(ZwpTextInputManagerV3, WpFractionalScaleManagerV1, WpViewporter, WpViewport);

#[derive(Default)]
struct Ime {
    input: Option<ZwpTextInputV3>,
    on: bool,
    preedit: String,
    /// Preedit and committed text, until Done
    next: (String, String),
    /// Where we last said the cursor is
    rect: Option<(i32, i32, i32, i32)>,
}

struct Find {
    options: [bool; 5],
    on: bool,
    open: Anim,
    query: String,
    pane: Id,
}

/// The settings card
struct Panel {
    keys: bool,
    recording: bool,
    on: bool,
    open: Anim,
    row: Option<usize>,
    /// Looked up when it first opens
    choices: Choices,
    problem: Option<String>,
}

/// The right-click menu
struct Menu {
    on: bool,
    open: Anim,
    at: (f32, f32),
    entries: Vec<Entry>,
    row: Option<usize>,
    /// The link it was opened on
    link: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Closing {
    Window,
    Tab(Id),
    Pane(Id),
}

/// The question before closing something that's still running
struct Ask {
    on: bool,
    open: Anim,
    what: Closing,
    title: &'static str,
    text: String,
    yes: bool,
}

/// What a held mouse button is doing
#[derive(Clone, Copy, PartialEq)]
enum Held {
    Nothing,
    Selecting(Id),
    /// A program is following the mouse: its pane and the button
    Program(Id, u8),
    /// Where on the scrollbar's handle it was grabbed
    Scrollbar(Id, f32),
}

struct Tab {
    id: Id,
    root: Node,
    focus: Id,
    custom_name: Option<String>,
    last_dir: std::path::PathBuf,
    expanded: bool,
    activity: bool,
    bell: bool,
    label: String,
    open: Anim,
    closing: bool,
}

impl Tab {
    fn layout(&self, body: Rect, line: f32, now: Option<Instant>) -> Layout {
        if self.expanded {
            Node::Leaf(self.focus).layout(body, line, now)
        } else {
            self.root.layout(body, line, now)
        }
    }
}

pub struct App {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    cursor_shapes: Option<CursorShapeManager>,
    loop_handle: LoopHandle<'static, App>,
    conn: Connection,

    window: Window,
    /// Set when the compositor does fractional scaling
    viewport: Option<WpViewport>,
    _fractional: Option<WpFractionalScaleV1>,
    keyboard: Option<WlKeyboard>,
    pointer: Option<(WlPointer, Option<WpCursorShapeDeviceV1>)>,
    mods: Modifiers,
    focused: bool,
    wheel: f64,

    config: Config,
    motion: Motion,
    theme: Theme,
    /// On the way from one set of colors to another
    recolor: Option<(Theme, Theme, Anim)>,
    shell_look: Source,
    /// Where colors from a wallpaper arrive when they're ready
    wallpapers: channel::Sender<Wallpaper>,
    /// Tells us when the settings files change
    watch: Option<Rc<OwnedFd>>,
    reload_due: bool,
    fonts: Fonts,
    ui_fonts: Fonts,
    gpu: Option<Gpu>,
    explicit: bool,
    labels: Vec<(alacritty_terminal::index::Point, String)>,
    prefix: String,
    copy_hint: bool,
    repeating: bool,
    reported: HashMap<u32, Id>,
    notices: Vec<Instant>,
    options: tty::Options,
    events: channel::Sender<(Id, Event)>,

    chrome: Chrome,
    tabs: Vec<Tab>,
    fullscreen: bool,
    zoom: f32,
    pending_paste: Option<(Id, Vec<u8>)>,
    active: Id,
    /// The tab being left, which way it goes, and how far along it is
    switch: (Id, f32, Anim),
    panes: HashMap<Id, Terminal>,
    next_id: Id,
    /// The focused pane's, for the status bar
    process: Process,
    refresh_due: bool,

    seat: Option<WlSeat>,
    at: (f32, f32), // the pointer, in physical pixels
    /// Where the title bar was pressed, until it turns into a move
    grab: Option<(f32, f32, u32)>,
    rename: Option<String>,
    last_tab_click: Option<(Id, Instant)>,
    last_divider: Option<(Id, Instant)>,
    closed_dirs: VecDeque<std::path::PathBuf>,
    drag: Option<Id>,
    held: Held,
    /// When and where the last click was, and how many there have been in a row
    clicks: (Option<Instant>, (f32, f32), u8),
    last_cell: (usize, usize),
    autoscroll: bool,
    /// The link under the pointer while Ctrl is held
    link: Option<(Id, String, Match)>,
    urls: RegexSearch,
    find: Find,
    panel: Panel,
    ask: Ask,
    menu: Menu,
    pub clipboard: Clipboard,
    ime: Ime,
    text_inputs: Option<ZwpTextInputManagerV3>,
    /// Of the latest key press or click: the compositor wants it with a copy
    serial: u32,
    qh: QueueHandle<App>,
    last_bar_click: Option<Instant>,
    enter_serial: u32,
    shape: Option<Shape>,
    /// The desktop leaves windows' corners to them
    square: bool,
    window_state: (bool, bool), // maximized, and free to resize by the edges
    capabilities: Capabilities,

    size: (u32, u32), // logical pixels
    scale: f64,
    dirty: bool,
    frame_pending: bool,
    capture: Option<PathBuf>,
    exit: bool,
    error: Option<Error>,
}

pub fn run(config: Config, options: tty::Options, explicit: bool) -> Result<(), Error> {
    let conn = Connection::connect_to_env().map_err(|e| format!("can't connect to a Wayland compositor: {e}"))?;
    let (globals, queue) = registry_queue_init::<App>(&conn)?;
    let qh = queue.handle();
    let mut event_loop: EventLoop<App> = EventLoop::try_new()?;
    let handle = event_loop.handle();
    WaylandSource::new(conn.clone(), queue).insert(handle.clone())?;

    let (events, receiver) = channel::channel();
    handle.insert_source(receiver, move |e: channel::Event<(Id, Event)>, _, app| {
        if let channel::Event::Msg(e) = e {
            app.terminal_event(e.0, e.1);
        }
    })?;

    let (pastes, receiver) = channel::channel();
    handle.insert_source(receiver, |e: channel::Event<(Id, String)>, _, app| {
        if let channel::Event::Msg((id, text)) = e {
            app.pasted(id, &text);
        }
    })?;

    let (wallpapers, receiver) = channel::channel();
    handle.insert_source(receiver, |e: channel::Event<Wallpaper>, _, app| {
        if let channel::Event::Msg(new) = e {
            if app.shell_look.accept(new) {
                app.recolor();
                app.dirty = true;
            }
        }
    })?;
    let mut shell_look = Source::default();

    let watch = inotify::init(inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC).ok().map(Rc::new);
    if let Some(fd) = &watch {
        handle.insert_source(Generic::new(fd.clone(), Interest::READ, Mode::Level), |_, fd, app: &mut App| {
            let mut buffer = [MaybeUninit::uninit(); 4096];
            let mut events = inotify::Reader::new(&**fd, &mut buffer);
            while let Ok(e) = events.next() {
                if e.file_name().is_some_and(|n| [c"config.toml", c"settings.json"].contains(&n)) {
                    app.reload_soon();
                }
            }
            Ok(PostAction::Continue)
        })?;
        watch_folder(fd, &config::folder());
        watch_folder(fd, &theme::shell_config());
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
    let window = shell.create_window(surface, WindowDecorations::RequestClient, &qh);
    window.set_title("Vesper");
    window.set_app_id(APP_ID);
    window.set_min_size(Some((320, 180)));
    window.commit();

    let (mut fonts, mut ui_fonts) = Fonts::pair(&config.font.family, &config.font.ui_family)?;
    fonts.configure(&config.font);
    size_grid(&mut fonts, &config, 0.0, 1.0)?;
    ui_fonts.set_size(FONT)?;
    let pad = 2.0 * config.window.padding;
    let size = (
        (config.window.columns as f32 * fonts.metrics.width + pad).ceil() as u32,
        (config.window.rows as f32 * fonts.metrics.height
            + pad
            + if config.window.hide_single_tab { 0.0 } else { TITLE_BAR }
            + if config.window.status_bar { STATUS_BAR } else { 0.0 })
        .ceil() as u32,
    );

    if let Ok(script) = std::env::var("VESPER_SCRIPT") {
        // for development: see `App::step`
        let mut steps: VecDeque<String> = script.split(',').map(Into::into).collect();
        let qh = qh.clone();
        handle.insert_source(Timer::from_duration(Duration::from_millis(400)), move |_, _, app| {
            match steps.pop_front() {
                Some(step) => match step.strip_prefix("wait:").map(|ms| ms.parse().unwrap_or(0u64)) {
                    Some(ms) => {
                        // draw along the way: a window out of sight gets no frames of its own
                        app.draw(&qh);
                        if ms > 16 {
                            steps.push_front(format!("wait:{}", ms - 16));
                        }
                        TimeoutAction::ToDuration(Duration::from_millis(ms.min(16)))
                    }
                    None => {
                        app.step(&step, &qh);
                        TimeoutAction::ToDuration(Duration::from_millis(1))
                    }
                },
                None => TimeoutAction::Drop,
            }
        })?;
    }

    handle.insert_source(Timer::from_duration(Duration::from_millis(500)), |_, _, app| {
        let focus = app.focus();
        if app.focused && app.panes.get_mut(&focus).is_some_and(Terminal::blink) {
            app.dirty = true;
        }
        app.check_commands();
        TimeoutAction::ToDuration(Duration::from_millis(500))
    })?;
    let mut app = App {
        explicit,
        repeating: false,
        reported: HashMap::new(),
        labels: Vec::new(),
        prefix: String::new(),
        copy_hint: false,
        notices: Vec::new(),
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        cursor_shapes: CursorShapeManager::bind(&globals, &qh).ok(),
        loop_handle: handle,
        conn: conn.clone(),
        window,
        viewport,
        _fractional: fractional,
        keyboard: None,
        pointer: None,
        mods: Modifiers::default(),
        focused: false,
        wheel: 0.0,
        motion: Motion { style: config.motion.style, speed: config.motion.speed },
        theme: {
            let post = wallpapers.clone();
            theme::load(&mut shell_look, &config, move |w| drop(post.send(w)))
        },
        shell_look,
        wallpapers,
        config,
        recolor: None,
        watch,
        reload_due: false,
        fonts,
        ui_fonts,
        gpu: None,
        options,
        events,
        chrome: Chrome::new(),
        tabs: Vec::new(),
        fullscreen: false,
        zoom: 0.0,
        pending_paste: None,
        active: 0,
        switch: (0, 0.0, Anim::new(1.0)),
        panes: HashMap::new(),
        next_id: 1,
        process: Process::default(),
        refresh_due: false,
        seat: None,
        at: (-1.0, -1.0),
        grab: None,
        rename: None,
        last_tab_click: None,
        last_divider: None,
        closed_dirs: VecDeque::new(),
        drag: None,
        held: Held::Nothing,
        clicks: (None, (0.0, 0.0), 0),
        last_cell: (0, 0),
        autoscroll: false,
        link: None,
        urls: RegexSearch::new(URLS)?,
        find: Find { options: [false; 5], on: false, open: Anim::new(0.0), query: String::new(), pane: 0 },
        panel: Panel {
            keys: false,
            recording: false,
            on: false,
            open: Anim::new(0.0),
            row: None,
            choices: Choices { families: Vec::new(), palettes: Vec::new() },
            problem: None,
        },
        menu: Menu { on: false, open: Anim::new(0.0), at: (0.0, 0.0), entries: Vec::new(), row: None, link: None },
        ask: Ask { on: false, open: Anim::new(0.0), what: Closing::Window, title: "", text: String::new(), yes: true },
        clipboard: Clipboard::new(&globals, &qh, pastes),
        ime: Ime::default(),
        text_inputs: globals.bind(&qh, 1..=1, Extra).ok(),
        serial: 0,
        qh: qh.clone(),
        last_bar_click: None,
        enter_serial: 0,
        shape: None,
        square: !std::env::var("XDG_CURRENT_DESKTOP")
            .is_ok_and(|d| ["umbriel", "hyprland", "niri"].iter().any(|own| d.to_lowercase().contains(own))),
        window_state: (false, false),
        capabilities: Capabilities::all(),
        size,
        scale: 1.0,
        dirty: true,
        frame_pending: false,
        capture: None,
        exit: false,
        error: None,
    };
    while !app.exit {
        event_loop.dispatch(None, &mut app)?;
        if app.dirty && !app.frame_pending {
            app.draw(&qh);
        }
    }
    app.error.map_or(Ok(()), Err)
}

/// Both a folder that isn't there and one that's watched already are fine.
fn watch_folder(fd: &OwnedFd, dir: &Path) {
    use inotify::WatchFlags as W;
    let _ = inotify::add_watch(fd, dir, W::CLOSE_WRITE | W::MOVED_TO | W::ONLYDIR);
}

fn size_grid(fonts: &mut Fonts, config: &Config, zoom: f32, scale: f32) -> Result<(), String> {
    let f = &config.font;
    fonts.set_size((f.size + zoom).clamp(4.0, 96.0) * 4.0 / 3.0 * scale)?;
    let m = &mut fonts.metrics;
    let height = (m.height * f.line_height).round().max(1.0);
    m.ascent += ((height - m.height) / 2.0).round();
    m.height = height;
    m.width = (m.width + f.letter_spacing * scale).round().max(1.0);
    Ok(())
}

impl App {
    fn fail(&mut self, e: impl Into<Error>) {
        self.error.get_or_insert(e.into());
        self.exit = true;
    }

    fn physical(&self) -> (i32, i32) {
        let px = |v: u32| (v as f64 * self.scale).round().max(1.0) as i32;
        (px(self.size.0), px(self.size.1))
    }

    fn padding(&self) -> f32 {
        (self.config.window.padding * self.scale as f32).round()
    }

    /// The space between the bars
    fn body(&self) -> Rect {
        let (w, h) = self.physical();
        let px = |v: f32| (v * self.scale as f32).round();
        let top = if self.config.window.hide_single_tab && self.tabs.len() <= 1 { 0.0 } else { px(TITLE_BAR) };
        let bottom = if self.config.window.status_bar { px(STATUS_BAR) } else { 0.0 };
        Rect::new(0.0, top, w as f32, (h as f32 - top - bottom).max(1.0))
    }

    fn line(&self) -> f32 {
        (self.scale as f32).round().max(1.0)
    }

    fn grid(&self, r: Rect) -> WindowSize {
        let m = self.fonts.metrics;
        let fit = |v: f32, cell: f32, min: f32| ((v - 2.0 * self.padding()) / cell).floor().max(min) as u16;
        WindowSize {
            num_cols: fit(r.w, m.width, 2.0),
            num_lines: fit(r.h, m.height, 1.0),
            cell_width: m.width as u16,
            cell_height: m.height as u16,
        }
    }

    fn set_scale(&mut self, scale: f64) {
        if scale == self.scale || scale <= 0.0 {
            return;
        }
        self.scale = scale;
        self.size_fonts();
        self.relayout();
    }

    fn size_fonts(&mut self) {
        let sized = size_grid(&mut self.fonts, &self.config, self.zoom, self.scale as f32)
            .and_then(|_| self.ui_fonts.set_size(FONT * self.scale as f32));
        if let Err(e) = sized {
            return self.fail(e);
        }
        if let Some(g) = &mut self.gpu {
            g.renderer.clear_glyphs();
        }
    }

    /// The size or scale changed. Opens the first tab once there's a size to give it.
    fn relayout(&mut self) {
        self.dirty = true;
        let Some(gpu) = &self.gpu else { return };
        let (w, h) = self.physical();
        gpu.window.resize(w, h, 0, 0);
        match &self.viewport {
            Some(v) => v.set_destination(self.size.0 as i32, self.size.1 as i32),
            None => self.window.wl_surface().set_buffer_scale(self.scale as i32),
        }
        if self.tabs.is_empty() {
            self.new_tab();
        } else {
            self.fit();
        }
    }

    /// Tell every shell how much space it has, or will have when things stop moving.
    fn fit(&mut self) {
        self.dirty = true;
        let (body, line) = (self.body(), self.line());
        for (id, r) in self.tabs.iter().flat_map(|t| t.layout(body, line, None).panes).collect::<Vec<_>>() {
            let grid = self.grid(r);
            if let Some(p) = self.panes.get_mut(&id) {
                p.resize(grid);
            }
        }
    }

    // ── Tabs and panes ──

    fn id(&mut self) -> Id {
        self.next_id += 1;
        self.next_id
    }

    fn tab(&self) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == self.active)
    }

    fn focus(&self) -> Id {
        self.tab().map_or(0, |t| t.focus)
    }

    fn pane(&self) -> Option<&Terminal> {
        self.panes.get(&self.focus())
    }

    pub fn drop_target(&mut self, x: f64, y: f64) -> Option<Id> {
        if self.ask.on || self.panel.on || self.menu.on {
            return None;
        }
        let id = self.resting_layout()?.panes.into_iter().find(|(_, r)| r.contains((x * self.scale) as f32, (y * self.scale) as f32))?.0;
        self.focus_pane(id);
        Some(id)
    }
    fn run_tab(&mut self, program: String, args: Vec<String>) {
        let old = self.options.shell.replace(tty::Shell::new(program, args));
        let before = self.focus();
        self.new_tab_in(None);
        self.options.shell = old;
        let after = self.focus();
        if before != after {
            if let Some(p) = self.panes.get_mut(&after) {
                p.explicit = true;
            }
        }
    }
    fn edit(&mut self, path: PathBuf, line: Option<u32>) {
        let command = std::env::var("VISUAL").or_else(|_| std::env::var("EDITOR")).unwrap_or_else(|_| "vi".into());
        let Some(mut args) = shlex::split(&command).filter(|a| !a.is_empty()) else { return };
        let program = args.remove(0);
        if let Some(line) = line {
            args.push(format!("+{line}"));
        }
        args.push(path.to_string_lossy().into_owned());
        self.run_tab(program, args);
    }
    fn activate(&mut self, text: String) {
        if crate::terminal::can_open(&text) {
            open(&text);
        } else if let Some((path, line)) = crate::terminal::file_target(&self.process.cwd, &text) {
            self.edit(path, line);
        } else if crate::terminal::commit(&text) {
            self.run_tab("git".into(), vec!["show".into(), "--no-ext-diff".into(), "--no-textconv".into(), text, "--".into()]);
        }
    }
    fn hints(&mut self, copy: bool) {
        if self.find.on {
            self.close_search();
        }
        self.prefix.clear();
        self.copy_hint = copy;
        self.labels = self.pane().map(Terminal::hints).unwrap_or_default();
        self.dirty = true;
    }
    fn label(&self, i: usize) -> String {
        let letter = |n: usize| char::from(b'a' + n as u8);
        if self.labels.len() <= 26 {
            letter(i).to_string()
        } else {
            format!("{}{}", letter(i / 26), letter(i % 26))
        }
    }
    fn open_pane(&mut self, dir: Option<std::path::PathBuf>) -> Option<Id> {
        let id = self.id();
        let first = self.panes.is_empty();
        let mut options = self.options.clone();
        if let Some(p) = self.pane() {
            options.working_directory = Some(p.process().cwd).filter(|d| d.is_dir());
        }
        if dir.is_some() {
            options.working_directory = dir;
        }
        let grid = self.grid(self.body());
        match Terminal::spawn(id, &options, &self.config.terminal, grid, self.events.clone()) {
            Ok(mut t) => {
                t.explicit = first && self.explicit;
                t.extra.lock().unwrap().scheme(light(&self.theme));
                self.panes.insert(id, t);
                if first {
                    // -e is for the first pane; later ones get the usual shell
                    self.options.shell = self.config.terminal.shell.clone().map(|s| tty::Shell::new(s, Vec::new()));
                }
                Some(id)
            }
            Err(e) if first => {
                self.fail(e);
                None
            }
            Err(e) => {
                eprintln!("vesper: {e}");
                None
            }
        }
    }

    fn new_tab(&mut self) {
        if let Some((host, path)) = self.pane().and_then(Terminal::ssh_folder) {
            let dir = path.replace(char::from(39), r#"'"'"'"#);
            self.run_tab("ssh".into(), vec!["-t".into(), host, format!(r#"cd -- '{dir}' && exec "$SHELL" -l"#)]);
            return;
        }
        self.new_tab_in(None);
    }

    fn new_tab_in(&mut self, dir: Option<std::path::PathBuf>) {
        let Some(pane) = self.open_pane(dir) else { return };
        let id = self.id();
        let mut open = Anim::new(1.0);
        if !self.tabs.is_empty() {
            open = Anim::new(0.0);
            open.go(1.0, Instant::now(), self.motion.travel(320.0), self.motion.curve(Curve::Decel));
        }
        let tab = Tab {
            id,
            root: Node::Leaf(pane),
            focus: pane,
            custom_name: None,
            last_dir: Default::default(),
            expanded: false,
            activity: false,
            bell: false,
            label: String::new(),
            open,
            closing: false,
        };
        let after = self.tabs.iter().position(|t| t.id == self.active).map_or(0, |i| i + 1);
        self.tabs.insert(after, tab);
        self.show_tab(id);
        self.fit();
    }

    fn show_tab(&mut self, id: Id) {
        if id == self.active {
            return;
        }
        let place = |id| self.tabs.iter().position(|t| t.id == id);
        let forward = if place(id) >= place(self.active) { 1.0 } else { -1.0 };
        let before = self.focus();
        let mut t = Anim::new(if self.active == 0 { 1.0 } else { 0.0 });
        t.go(1.0, Instant::now(), self.motion.fade(240.0), self.motion.curve(Curve::Decel));
        self.switch = (self.active, forward, t);
        self.rename = None;
        self.active = id;
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
            tab.activity = false;
            tab.bell = false;
        }
        self.focus_changed(before);
    }

    fn step_tab(&mut self, by: isize) {
        let live: Vec<Id> = self.tabs.iter().filter(|t| !t.closing).map(|t| t.id).collect();
        if let Some(i) = live.iter().position(|id| *id == self.active) {
            self.show_tab(live[(i as isize + by).rem_euclid(live.len() as isize) as usize]);
        }
    }

    fn close_tab(&mut self, id: Id) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id && !t.closing) else { return };
        let live = |t: &&Tab| !t.closing && t.id != id;
        let next = self.tabs[i..].iter().find(live).or_else(|| self.tabs[..i].iter().rev().find(live)).map(|t| t.id);
        let Some(next) = next else {
            self.exit = true;
            return;
        };
        if id == self.active {
            self.show_tab(next);
        }
        let tab = &mut self.tabs[i];
        if let Some(p) = self.panes.get(&tab.focus) {
            let cwd = p.process().cwd;
            self.closed_dirs.push_front(if cwd.is_dir() { cwd } else { tab.last_dir.clone() });
            self.closed_dirs.truncate(20);
        }
        tab.closing = true;
        tab.open.go(0.0, Instant::now(), self.motion.travel(220.0), self.motion.curve(Curve::Standard));
        self.dirty = true;
    }

    fn split(&mut self, axis: Axis) {
        let target = self.focus();
        let Some(new) = self.open_pane(None) else { return };
        let split = self.id();
        let (now, motion) = (Instant::now(), self.motion);
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == self.active) {
            t.expanded = false;
            t.root.split(target, new, split, axis, now, &motion);
        }
        self.focus_pane(new);
        self.fit();
    }

    fn focus_pane(&mut self, id: Id) {
        let before = self.focus();
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == self.active) {
            t.focus = id;
        }
        self.focus_changed(before);
    }

    fn focus_changed(&mut self, before: Id) {
        if self.pending_paste.is_some() {
            self.dismiss();
        }
        self.labels.clear();
        let after = self.focus();
        if self.find.on && self.find.pane != after {
            self.close_search();
        }
        self.link = None;
        if before != after && self.focused {
            self.report_focus(before, false);
            self.report_focus(after, true);
        }
        self.refresh();
        self.dirty = true;
    }

    /// The shell ended, or the pane was closed.
    fn close_pane(&mut self, id: Id) {
        let (body, line, now, motion) = (self.body(), self.line(), Instant::now(), self.motion);
        let Some(t) = self.tabs.iter_mut().find(|t| !t.closing && t.root.leaves().contains(&id)) else { return };
        for gone in t.root.prune(None) {
            self.panes.remove(&gone);
        }
        use crate::layout::Direction::{Down, Left, Right, Up};
        t.expanded = false;
        let l = t.layout(body, line, None);
        let next = [Left, Up, Right, Down].into_iter().find_map(|d| l.neighbor(id, d));
        if !t.root.close(id, now, &motion) {
            let tab = t.id;
            return self.close_tab(tab);
        }
        if t.focus == id {
            let focus = next.unwrap_or_else(|| t.root.leaves()[0]);
            if t.id == self.active {
                self.focus_pane(focus);
            } else {
                t.focus = focus;
            }
        }
        self.fit();
    }

    fn act(&mut self, a: Action) {
        if a != Action::Settings {
            self.close_settings();
        }
        self.dismiss();
        self.close_menu();
        match a {
            Action::Reopen => {
                while let Some(dir) = self.closed_dirs.pop_front() {
                    if dir.is_dir() {
                        self.new_tab_in(Some(dir));
                        break;
                    }
                }
            }
            Action::Expand => {
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == self.active && t.root.leaves().len() > 1) {
                    t.expanded = !t.expanded;
                    self.fit();
                }
            }
            Action::Resize(d) => {
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == self.active && !t.expanded) {
                    t.root.resize(t.focus, d);
                    self.fit();
                }
            }
            Action::Fullscreen => {
                if self.fullscreen {
                    self.window.unset_fullscreen();
                } else {
                    self.window.set_fullscreen(None);
                }
            }
            Action::Zoom(by) => {
                let base = self.config.font.size;
                self.zoom = if by == 0 { 0.0 } else { (base + self.zoom + by as f32).clamp(4.0, 96.0) - base };
                self.size_fonts();
                self.fit();
                self.dirty = true;
            }
            Action::MoveTab(by) => {
                if let Some(from) = self.tabs.iter().position(|t| t.id == self.active) {
                    let mut to = from;
                    while let Some(i) = to.checked_add_signed(by).filter(|i| *i < self.tabs.len()) {
                        to = i;
                        if !self.tabs[i].closing {
                            self.tabs.swap(from, i);
                            self.dirty = true;
                            break;
                        }
                    }
                }
            }
            Action::Vi | Action::Prompt | Action::Output => {
                if self.find.on {
                    self.close_search();
                }
                if let Some(p) = self.panes.get_mut(&self.focus()) {
                    if a == Action::Vi {
                        p.toggle_vi();
                    } else {
                        p.command(a == Action::Output);
                    }
                }
                self.dirty = true;
            }
            Action::Save | Action::Edit => {
                if let Some(p) = self.pane() {
                    match p.export(a == Action::Edit) {
                        Ok(path) if a == Action::Edit => self.edit(path, None),
                        Ok(path) => self.notice(format!("Saved {}", path.display())),
                        Err(e) => self.notice(format!("Cannot save scrollback: {e}")),
                    }
                }
            }
            Action::Hints | Action::CopyHints => self.hints(a == Action::CopyHints),
            Action::NewTab => self.new_tab(),
            Action::SplitRight => self.split(Axis::Row),
            Action::SplitDown => self.split(Axis::Column),
            Action::ClosePane => self.ask_close(Closing::Pane(self.focus())),
            Action::Settings if self.panel.on => self.close_settings(),
            Action::Settings => self.open_settings(),
            Action::NextTab => self.step_tab(1),
            Action::PreviousTab => self.step_tab(-1),
            Action::Tab(n) => {
                let live: Vec<Id> = self.tabs.iter().filter(|t| !t.closing).map(|t| t.id).collect();
                if let Some(id) = live.get(n).or(live.last()) {
                    self.show_tab(*id);
                }
            }
            Action::Copy => {
                if let Some(text) = self.pane().and_then(Terminal::selected) {
                    self.clipboard.copy(Board::Clipboard, text, self.serial, &self.qh);
                }
            }
            Action::Paste => self.clipboard.paste(Board::Clipboard, self.focus()),
            Action::PastePrimary => self.clipboard.paste(Board::Primary, self.focus()),
            Action::Search if self.find.on => self.close_search(),
            Action::Search => {
                // whatever is selected is a good first guess
                let chosen = self.pane().and_then(Terminal::selected).filter(|s| !s.contains('\n') && s.len() < 200);
                self.find.pane = self.focus();
                self.find.on = true;
                self.find.open.go(1.0, Instant::now(), self.motion.fade(260.0), self.motion.curve(Curve::Decel));
                self.set_query(chosen.unwrap_or_else(|| self.find.query.clone()));
            }
            Action::Focus(d) => {
                let layout = self.tab().map(|t| t.layout(self.body(), self.line(), None));
                if let Some(id) = layout.and_then(|l| l.neighbor(self.focus(), d)) {
                    self.focus_pane(id);
                }
            }
        }
    }

    // ── Closing ──

    /// Close something, but ask first if that would end a running program.
    fn ask_close(&mut self, what: Closing) {
        if self.pending_paste.is_some() {
            self.dismiss();
        }
        let panes: Vec<Id> = match what {
            Closing::Window => self.tabs.iter().filter(|t| !t.closing).flat_map(|t| t.root.leaves()).collect(),
            Closing::Tab(id) => self.tabs.iter().filter(|t| t.id == id).flat_map(|t| t.root.leaves()).collect(),
            Closing::Pane(id) => vec![id],
        };
        let running = panes.iter().filter_map(|id| self.panes.get(id)).map(Terminal::closing_process).filter(|p| p.busy).map(|p| p.name);
        let running: Vec<String> = running.collect();
        if running.is_empty() || !self.config.terminal.confirm_close {
            return self.close(what);
        }
        self.close_settings();
        self.close_menu();
        let title = match what {
            Closing::Window => "Close this window?",
            Closing::Tab(_) => "Close this tab?",
            Closing::Pane(_) => "Close this pane?",
        };
        let mut open = self.ask.open;
        open.go(1.0, Instant::now(), self.motion.fade(220.0), self.motion.curve(Curve::Decel));
        self.ask = Ask { on: true, open, what, title, text: still_running(&running), yes: true };
        self.dirty = true;
    }

    fn close(&mut self, what: Closing) {
        match what {
            Closing::Window => self.exit = true,
            Closing::Tab(id) => self.close_tab(id),
            Closing::Pane(id) => self.close_pane(id),
        }
    }

    fn dismiss(&mut self) {
        self.pending_paste = None;
        self.ask.on = false;
        self.ask.open.go(0.0, Instant::now(), self.motion.fade(160.0), self.motion.curve(Curve::Standard));
        self.dirty = true;
    }

    fn answer(&mut self, yes: bool) {
        if !self.ask.on {
            return;
        }
        let paste = self.pending_paste.take();
        self.dismiss();
        if let Some((id, bytes)) = paste {
            if yes && id == self.focus() {
                if let Some(term) = self.panes.get_mut(&id) {
                    term.input(bytes);
                }
            }
        } else if yes {
            self.close(self.ask.what);
        }
    }

    fn ask_key(&mut self, e: &KeyEvent) {
        match e.keysym {
            Keysym::Escape => self.answer(false),
            Keysym::Return | Keysym::KP_Enter => self.answer(self.ask.yes),
            Keysym::Left | Keysym::Right | Keysym::Tab | Keysym::ISO_Left_Tab => self.ask.yes ^= true,
            _ => {}
        }
        self.dirty = true;
    }

    // ── Right-click menu ──

    /// Open the menu for the focused pane.
    fn open_menu(&mut self, at: (f32, f32), link: Option<String>) {
        let selected = self.pane().and_then(Terminal::selected).is_some();
        let entry = |pick, label, keys: String| Entry { pick, label, keys, enabled: true, group: false };
        let keys = |a| input::shown(a, &self.config.keys);
        let mut entries = Vec::new();
        if link.is_some() {
            entries.push(entry(Pick::OpenLink, "Open link", "Ctrl+click".into()));
            entries.push(entry(Pick::CopyLink, "Copy link", String::new()));
        }
        let group = !entries.is_empty();
        entries.push(Entry { enabled: selected, group, ..entry(Pick::Do(Action::Copy), "Copy", keys(Action::Copy)) });
        entries.push(entry(Pick::Do(Action::Paste), "Paste", keys(Action::Paste)));
        entries.push(Entry { group: true, ..entry(Pick::Do(Action::Search), "Search", keys(Action::Search)) });
        entries.push(entry(Pick::Do(Action::SplitRight), "Split right", keys(Action::SplitRight)));
        entries.push(entry(Pick::Do(Action::SplitDown), "Split down", keys(Action::SplitDown)));
        entries.push(entry(Pick::Do(Action::NewTab), "New tab", keys(Action::NewTab)));
        entries.push(Entry { group: true, ..entry(Pick::Do(Action::Settings), "Settings", keys(Action::Settings)) });
        entries.push(entry(Pick::Do(Action::ClosePane), "Close pane", keys(Action::ClosePane)));
        let mut open = Anim::new(0.0);
        open.go(1.0, Instant::now(), self.motion.fade(170.0), self.motion.curve(Curve::Decel));
        self.menu = Menu { on: true, open, at, entries, row: None, link };
        self.dirty = true;
    }

    fn close_menu(&mut self) {
        self.menu.on = false;
        self.menu.open.go(0.0, Instant::now(), self.motion.fade(130.0), self.motion.curve(Curve::Standard));
        self.dirty = true;
    }

    fn pick(&mut self, row: usize) {
        let Some(pick) = self.menu.entries.get(row).filter(|e| e.enabled && self.menu.on).map(|e| e.pick) else { return };
        self.close_menu();
        match (pick, self.menu.link.take()) {
            (Pick::Do(a), _) => self.act(a),
            (Pick::OpenLink, Some(uri)) => self.activate(uri),
            (Pick::CopyLink, Some(uri)) => self.clipboard.copy(Board::Clipboard, uri, self.serial, &self.qh),
            _ => {}
        }
    }

    /// True if the menu used the key. Typing puts the menu away and goes on to the program.
    fn menu_key(&mut self, e: &KeyEvent) -> bool {
        let n = self.menu.entries.len();
        let step = |from: usize, by: usize| (1..=n).map(|i| (from + i * by) % n).find(|i| self.menu.entries[*i].enabled);
        match (e.keysym, self.menu.row) {
            (Keysym::Down | Keysym::Tab, row) => self.menu.row = step(row.unwrap_or(n - 1), 1),
            (Keysym::Up | Keysym::ISO_Left_Tab, row) => self.menu.row = step(row.unwrap_or(0), n - 1),
            (Keysym::Return | Keysym::KP_Enter, Some(row)) => self.pick(row),
            (Keysym::Escape | Keysym::Menu, _) => self.close_menu(),
            (k, _) if k.is_modifier_key() => {}
            _ => {
                self.close_menu();
                return false;
            }
        }
        self.dirty = true;
        true
    }

    // ── Settings ──

    fn open_settings(&mut self) {
        if self.panel.choices.families.is_empty() {
            self.panel.choices.families = self.fonts.monospaced();
        }
        self.panel.choices.palettes = theme::palettes();
        self.panel.row = None;
        if self.find.on {
            self.close_search();
        }
        self.panel.keys = false;
        self.panel.recording = false;
        self.chrome.scroll = crate::ui::Scroll::new();
        self.panel.on = true;
        self.panel.open.go(1.0, Instant::now(), self.motion.fade(260.0), self.motion.curve(Curve::Decel));
        self.dirty = true;
    }

    fn close_settings(&mut self) {
        self.panel.on = false;
        self.panel.open.go(0.0, Instant::now(), self.motion.fade(180.0), self.motion.curve(Curve::Standard));
        self.dirty = true;
    }

    fn keys_page(&mut self) {
        self.panel.keys ^= true;
        self.panel.row = None;
        self.panel.recording = false;
        self.chrome.scroll = crate::ui::Scroll::new();
        self.dirty = true;
    }
    fn settings_key(&mut self, e: &KeyEvent) {
        if self.panel.keys && self.panel.recording {
            if e.keysym.is_modifier_key() {
                return;
            }
            self.panel.recording = false;
            self.dirty = true;
            if e.keysym == Keysym::Escape {
                return;
            }
            let Some((name, _, _)) = self.panel.row.and_then(|i| input::BINDINGS.get(i)) else { return };
            let chord = if e.keysym == Keysym::BackSpace { String::new() } else { input::chord(e.keysym, self.mods) };
            self.panel.problem = config::save("keys.bindings", name, &config::quoted(&chord)).err();
            if self.panel.problem.is_none() {
                self.config.keys.bindings.insert(name.to_string(), chord);
            }
            return;
        }
        if e.keysym == Keysym::F2 {
            return self.keys_page();
        }
        if self.panel.keys {
            let n = input::BINDINGS.len();
            let i = self.panel.row.unwrap_or(0);
            match e.keysym {
                Keysym::Escape => self.keys_page(),
                Keysym::Return | Keysym::space => {
                    self.panel.row = Some(i);
                    self.panel.recording = true;
                }
                Keysym::Up | Keysym::ISO_Left_Tab => self.panel.row = Some((i + n - 1) % n),
                Keysym::Down | Keysym::Tab => self.panel.row = Some(self.panel.row.map_or(0, |v| (v + 1) % n)),
                _ => {}
            }
            self.chrome.scroll.reveal = true;
            self.dirty = true;
            return;
        }
        let all: Vec<Item> = settings::items().collect();
        let n = all.len();
        let moved = |from: Option<usize>, by: usize| {
            // round and round, past what can't be changed now
            let start = from.unwrap_or(if by == 1 { n - 1 } else { 0 });
            (1..=n).map(|i| (start + i * by) % n).find(|i| all[*i].enabled(&self.config))
        };
        match (e.keysym, self.panel.row) {
            (Keysym::Escape, _) => self.close_settings(),
            (Keysym::Down | Keysym::Tab, row) => self.panel.row = moved(row, 1),
            (Keysym::Up | Keysym::ISO_Left_Tab, row) => self.panel.row = moved(row, n - 1),
            (Keysym::Left, Some(row)) => self.change(row, -1),
            (Keysym::Right | Keysym::Return | Keysym::KP_Enter | Keysym::space, Some(row)) => self.change(row, 1),
            _ => return,
        }
        self.chrome.scroll.reveal = true;
        self.dirty = true;
    }

    /// Change a setting by one step: here at once, and in the file for next time.
    fn change(&mut self, row: usize, by: i32) {
        let Some(item) = settings::items().nth(row).filter(|i| i.enabled(&self.config)) else { return };
        let mut config = self.config.clone();
        item.step(&mut config, by, &self.panel.choices);
        if config == self.config {
            return;
        }
        let (section, key, value) = item.saved(&config);
        self.apply(config);
        self.panel.problem = config::save(section, key, &value).err();
        if let Some(fd) = &self.watch {
            watch_folder(fd, &config::folder()); // saving may have just made it
        }
    }

    fn reload_soon(&mut self) {
        if !std::mem::replace(&mut self.reload_due, true) {
            // files are often written several times in a row
            let _ = self.loop_handle.insert_source(Timer::from_duration(Duration::from_millis(100)), |_, _, app| {
                app.reload_due = false;
                match Config::read() {
                    Ok(c) => {
                        app.panel.problem = None;
                        app.apply(c);
                    }
                    Err(e) => {
                        eprintln!("vesper: {e}\nvesper: keeping the settings from before");
                        app.panel.problem = Some("config.toml has a mistake in it, so it isn't used".into());
                    }
                }
                app.dirty = true;
                TimeoutAction::Drop
            });
        }
    }

    /// Use these settings from now on. Also looks at the shell's colors again.
    fn apply(&mut self, config: Config) {
        let old = std::mem::replace(&mut self.config, config);
        let new = &self.config;
        self.motion = Motion { style: new.motion.style, speed: new.motion.speed };
        if old.font.bold_family != new.font.bold_family
            || old.font.italic_family != new.font.italic_family
            || old.font.family != new.font.family
        {
            if let Err(e) = self.fonts.set_family(&new.font.family) {
                eprintln!("vesper: {e}");
            }
        }
        if old.font != new.font {
            self.fonts.configure(&new.font);
        }
        if old.font.ui_family != new.font.ui_family {
            if let Err(e) = self.ui_fonts.set_family(&new.font.ui_family) {
                eprintln!("vesper: {e}");
            }
        }
        if old.terminal != new.terminal {
            self.panes.values().for_each(|p| p.configure(&new.terminal));
        }
        if old.terminal.shell != new.terminal.shell && !self.panes.is_empty() {
            self.options.shell = new.terminal.shell.clone().map(|s| tty::Shell::new(s, Vec::new()));
        }
        let refit = old.window != new.window;
        if old.font != new.font {
            self.size_fonts();
        }
        if old.font != self.config.font || refit {
            self.fit();
        }
        self.recolor();
        self.dirty = true;
    }

    /// Fade to the colors that apply now, if they're new.
    fn recolor(&mut self) {
        let post = self.wallpapers.clone();
        let new = theme::load(&mut self.shell_look, &self.config, move |w| drop(post.send(w)));
        if light(&new) != light(self.recolor.as_ref().map_or(&self.theme, |r| &r.1)) {
            for p in self.panes.values() {
                let mut ext = p.extra.lock().unwrap();
                ext.scheme(light(&new));
                if !ext.replies.is_empty() {
                    p.write(std::mem::take(&mut ext.replies));
                }
            }
        }
        if new != *self.recolor.as_ref().map_or(&self.theme, |r| &r.1) {
            let mut t = Anim::new(0.0);
            t.go(1.0, Instant::now(), self.motion.fade(650.0), self.motion.curve(Curve::Standard));
            self.recolor = Some((self.theme.clone(), new, t));
        }
    }

    // ── Search, paste and input methods ──

    fn search_ids(&self) -> Vec<Id> {
        if self.find.options[3] {
            self.tab().map(|t| t.root.leaves()).unwrap_or_default()
        } else {
            vec![self.find.pane]
        }
    }
    fn search_count(&self) -> Option<(usize, usize)> {
        if self.find.query.is_empty() {
            return None;
        }
        let (mut current, mut total) = (0, 0);
        for id in self.search_ids() {
            if let Some((i, n)) = self.panes.get(&id).and_then(Terminal::found) {
                if id == self.find.pane && i > 0 {
                    current = total + i;
                }
                total += n;
            }
        }
        Some((current, total))
    }
    fn search_toggle(&mut self, i: usize) {
        self.find.options[i] ^= true;
        self.set_query(self.find.query.clone());
    }
    fn set_query(&mut self, query: String) {
        self.find.query = query;
        let ids = self.search_ids();
        for (&id, p) in &mut self.panes {
            if ids.contains(&id) {
                p.find(&self.find.query, self.find.options, Instant::now(), &self.motion);
            } else {
                p.clear_search();
            }
        }
        if matches!(self.search_count(), Some((0, 1..))) {
            self.search_step(-1);
        }
        self.dirty = true;
    }

    fn search_step(&mut self, by: isize) {
        let ids = self.search_ids();
        let Some(mut i) = ids.iter().position(|id| *id == self.find.pane) else { return };
        let (index, count) = self.panes.get(&ids[i]).and_then(Terminal::found).unwrap_or_default();
        let mut step = by;
        if (by < 0 && index <= 1) || (by > 0 && index == count) {
            for _ in 0..ids.len() {
                i = (i as isize + by).rem_euclid(ids.len() as isize) as usize;
                if let Some((j, n)) = self.panes.get(&ids[i]).and_then(Terminal::found).filter(|(_, n)| *n > 0) {
                    step = if by < 0 { n as isize - j as isize } else { 1 - j as isize };
                    self.find.pane = ids[i];
                    if self.focus() != ids[i] {
                        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == self.active) {
                            t.expanded = false;
                        }
                        self.focus_pane(ids[i]);
                        self.fit();
                    }
                    break;
                }
            }
        }
        if let Some(p) = self.panes.get_mut(&self.find.pane) {
            p.find_step(step, Instant::now(), &self.motion);
        }
        self.dirty = true;
    }

    fn close_search(&mut self) {
        self.find.on = false;
        for (&id, p) in &mut self.panes {
            if id != self.find.pane {
                p.clear_search();
            }
        }
        self.find.open.go(0.0, Instant::now(), self.motion.fade(180.0), self.motion.curve(Curve::Standard));
        if let Some(p) = self.panes.get_mut(&self.find.pane) {
            p.find_done();
        }
        self.dirty = true;
    }

    /// Keys while the search card is open.
    fn search_key(&mut self, e: &KeyEvent) {
        if self.mods.alt {
            if let Some(i) = [Keysym::c, Keysym::w, Keysym::r, Keysym::a, Keysym::f].iter().position(|k| *k == e.keysym) {
                return self.search_toggle(i);
            }
        }
        let mut query = self.find.query.clone();
        match e.keysym {
            Keysym::Escape => return self.close_search(),
            // up is back in time, like the shell's own search
            Keysym::Return | Keysym::KP_Enter => return self.search_step(if self.mods.shift { 1 } else { -1 }),
            Keysym::Up => return self.search_step(-1),
            Keysym::Down => return self.search_step(1),
            Keysym::BackSpace if self.mods.ctrl => query.clear(),
            Keysym::BackSpace => drop(query.pop()),
            _ if self.mods.ctrl || self.mods.alt || self.mods.logo => return,
            _ => query.extend(e.utf8.iter().flat_map(|t| t.chars()).filter(|c| !c.is_control())),
        }
        if query != self.find.query {
            self.set_query(query);
        }
    }

    /// Finished text from an input method.
    fn insert(&mut self, text: &str) {
        if let Some(name) = &mut self.rename {
            name.extend(text.chars().filter(|c| !c.is_control()).take(80usize.saturating_sub(name.chars().count())));
            self.dirty = true;
            return;
        }
        if self.panel.on || self.ask.on {
            return;
        }
        if self.find.on {
            self.set_query(format!("{}{text}", self.find.query));
        } else if let Some(p) = self.panes.get_mut(&self.focus()) {
            p.input(text.as_bytes().to_vec());
        }
    }

    fn pasted(&mut self, id: Id, text: &str) {
        if self.ask.on || self.rename.is_some() {
            return;
        }
        self.dirty = true;
        if self.find.on && self.find.pane == id {
            let line = text.lines().next().unwrap_or("");
            self.set_query(format!("{}{line}", self.find.query));
        } else if let Some(p) = self.panes.get_mut(&id) {
            let bracketed = p.mode().contains(TermMode::BRACKETED_PASTE);
            let bytes = clipboard::clean(text, bracketed);
            if !bracketed && bytes.contains(&13) {
                if self.focus() != id {
                    return;
                }
                let preview = String::from_utf8_lossy(&bytes).chars().take(120).collect::<String>().replace('\r', " ↵ ");
                self.pending_paste = Some((id, bytes));
                self.ask.on = true;
                self.ask.title = "Paste and run commands?";
                self.ask.text = preview;
                self.ask.yes = false;
                self.ask.open.go(1.0, Instant::now(), self.motion.fade(220.0), self.motion.curve(Curve::Decel));
            } else {
                p.input(bytes);
            }
        }
    }

    /// Tell the input method where the cursor is, so its window opens beside it.
    fn place_ime(&mut self) {
        let (Some(input), true) = (&self.ime.input, self.ime.on) else { return };
        let Some(r) = self.panes.get(&self.focus()).map(|p| p.cursor_rect) else { return };
        let px = |v: f32| (v as f64 / self.scale).round() as i32;
        let rect = (px(r.x), px(r.y), px(r.w).max(1), px(r.h).max(1));
        if self.ime.rect != Some(rect) {
            input.set_cursor_rectangle(rect.0, rect.1, rect.2, rect.3);
            input.commit();
            self.ime.rect = Some(rect);
        }
    }

    /// Look again at what's running, for the tab labels, status bar and window title.
    fn refresh(&mut self) {
        let focus = self.focus();
        for t in self.tabs.iter_mut().filter(|t| !t.closing) {
            let Some(p) = self.panes.get(&t.focus) else { continue };
            let process = p.process();
            if !process.cwd.as_os_str().is_empty() {
                t.last_dir = process.cwd.clone();
            }
            let folder = short(&process.cwd);
            let label = if process.busy { process.name.clone() } else { folder.rsplit('/').find(|s| !s.is_empty()).unwrap_or("/").into() };
            if t.label != label {
                t.label = label;
                self.dirty = true;
            }
            if t.focus == focus {
                self.window.set_title(p.title.as_deref().filter(|t| !t.is_empty()).unwrap_or(&t.label));
                if self.process != process {
                    self.process = process;
                    self.dirty = true;
                }
            }
        }
    }

    /// Output often means something started or ended; look shortly after, not every time.
    fn refresh_soon(&mut self) {
        if !std::mem::replace(&mut self.refresh_due, true) {
            let _ = self.loop_handle.insert_source(Timer::from_duration(Duration::from_millis(150)), |_, _, app| {
                app.refresh_due = false;
                app.refresh();
                if app.find.on {
                    for p in app.panes.values_mut() {
                        p.find_again();
                        app.dirty = true;
                    }
                }
                TimeoutAction::Drop
            });
        }
    }

    // ── Drawing ──

    /// Clear away what has finished closing.
    fn sweep(&mut self, now: Instant) {
        for t in &mut self.tabs {
            for gone in t.root.prune(Some(now)) {
                self.panes.remove(&gone);
            }
        }
        let count = self.tabs.len();
        let panes = &mut self.panes;
        self.tabs.retain(|t| {
            let gone = t.closing && !t.open.active(now);
            if gone {
                t.root.leaves().iter().for_each(|id| drop(panes.remove(id)));
            }
            !gone
        });
        if self.config.window.hide_single_tab && count > 1 && self.tabs.len() == 1 {
            self.fit();
        }
    }

    fn draw(&mut self, qh: &QueueHandle<Self>) {
        let now = Instant::now();
        self.sweep(now);
        let Some(mut gpu) = self.gpu.take() else { return };
        let (w, h) = self.physical();
        self.dirty = false;
        let corner = if self.square && self.window_state.1 { 12.0 * self.scale as f32 } else { 0.0 };
        let shown = Shown { scale: 1.0, opacity: 1.0, radius: corner };
        for _ in 0..2 {
            self.dirty |= self.paint(&mut gpu.renderer, now);
            if !gpu.renderer.finish(w, h, rgba(self.theme.bg, self.config.window.opacity), shown) {
                break;
            }
            gpu.renderer.clear_glyphs(); // the atlas was full: start over with what's on screen
        }
        if let Some(path) = self.capture.take() {
            let ppm = [format!("P6 {w} {h} 255\n").into_bytes(), gpu.renderer.read_pixels(w, h)].concat();
            if let Err(e) = std::fs::write(path, ppm) {
                self.fail(e);
            }
        }
        let surface = self.window.wl_surface();
        surface.frame(qh, FrameCallbackData(surface.clone()));
        self.frame_pending = true;
        if let Err(e) = gpu.egl.swap_buffers(gpu.display, gpu.surface) {
            self.fail(e);
        }
        self.gpu = Some(gpu);
        self.place_ime();
    }

    /// Queue the whole window. True while something is moving, so another frame is needed.
    fn paint(&mut self, r: &mut Renderer, now: Instant) -> bool {
        let (body, line, pad, motion) = (self.body(), self.line(), self.padding(), self.motion);
        let (left, forward, t) = self.switch;
        let k = t.get(now);
        let mut moving = t.active(now) || self.panel.open.active(now) || self.ask.open.active(now) || self.menu.open.active(now);
        if let Some((from, to, t)) = &self.recolor {
            self.theme = from.toward(to, t.get(now));
            if !t.active(now) {
                self.recolor = None;
            } else {
                moving = true;
            }
        }
        let slide = if motion.travel(1.0).is_zero() { 0.0 } else { 48.0 * self.scale as f32 };
        let focus = self.focus();

        for (id, dx, alpha) in [(left, -forward * slide * k, 1.0 - k), (self.active, forward * slide * (1.0 - k), k)] {
            let Some(tab) = self.tabs.iter().find(|t| t.id == id).filter(|_| alpha > 0.0) else { continue };
            moving |= tab.root.moving(now);
            let layout = tab.layout(body, line, Some(now));
            for (id, rect) in &layout.panes {
                let Some(p) = self.panes.get_mut(id) else { continue };
                r.alpha = alpha;
                r.clip = *rect;
                let on = *id == tab.focus;
                p.lit.go(on as u8 as f32, now, motion.fade(180.0), motion.curve(Curve::Decel));
                let start = (rect.x + pad + dx.round(), rect.y + pad);
                let bar_hover = self.chrome.hover == Some(Hit::Scrollbar(*id)) || matches!(self.held, Held::Scrollbar(h, _) if h == *id);
                let look = Look {
                    minimum_contrast: self.config.font.minimum_contrast,
                    theme: &self.theme,
                    now,
                    motion: &motion,
                    focused: self.focused && *id == focus && !self.find.on && !self.panel.on && !self.ask.on,
                    link: self.link.as_ref().filter(|l| l.0 == *id).map(|l| &l.2),
                    preedit: &self.ime.preedit,
                    bar_hover,
                };
                moving |= p.draw(r, &mut self.fonts, *rect, start, self.scale as f32, &look);
                r.rect(*rect, 0.0, self.theme.bg, 0.38 * (1.0 - p.lit.get(now)));
                moving |= p.lit.active(now);
                if *id == focus && !self.labels.is_empty() {
                    let offset = p.scrolled().0 as i32;
                    let m = self.fonts.metrics;
                    for (i, (at, _)) in self.labels.iter().enumerate() {
                        let label = self.label(i);
                        if !label.starts_with(&self.prefix) {
                            continue;
                        }
                        let x = start.0 + at.column.0 as f32 * m.width;
                        let y = start.1 + (at.line.0 + offset) as f32 * m.height;
                        r.rect(Rect::new(x, y, m.width * label.len() as f32, m.height), 2.0, self.theme.warning, 1.0);
                        for (n, c) in label.chars().enumerate() {
                            let ink = Ink { bold: true, italic: false, color: self.theme.bg, alpha: 1.0 };
                            r.letter(&mut self.fonts, c, x + n as f32 * m.width, y + m.ascent, ink);
                        }
                    }
                }
            }
            r.clip = EVERYWHERE;
            for d in &layout.dividers {
                let hot = matches!(self.chrome.hover, Some(Hit::Divider(id, _)) if id == d.split) || self.drag == Some(d.split);
                r.rect(d.line, 0.0, if hot { self.theme.accent } else { self.theme.border }, 1.0);
            }
            r.alpha = 1.0;
        }

        let tabs: Vec<TabView> = self
            .tabs
            .iter()
            .map(|t| TabView {
                progress: self.panes.get(&t.focus).and_then(|p| p.extra.lock().unwrap().progress),
                activity: t.activity,
                bell: t.bell,
                id: t.id,
                label: self
                    .rename
                    .as_ref()
                    .filter(|_| t.id == self.active)
                    .map(|s| format!("{s}▏"))
                    .or_else(|| t.custom_name.clone())
                    .unwrap_or_else(|| t.label.clone()),
                open: t.open.get(now),
            })
            .collect();
        moving |= self.tabs.iter().any(|t| t.closing || t.open.active(now));
        let (w, h) = self.physical();
        // a link's real address, before you open it
        let folder = self.link.as_ref().map_or_else(|| short(&self.process.cwd), |l| l.1.clone());
        let area = self.resting_layout().and_then(|l| l.pane(self.find.pane)).unwrap_or(body);
        moving |= self.find.open.active(now);
        let query = format!("{}{}", self.find.query, if self.find.on { self.ime.preedit.as_str() } else { "" });
        let search = SearchView {
            query: &query,
            options: self.find.options,
            found: self.search_count(),
            open: self.find.open.get(now),
            pane: area,
        };
        let view = View {
            show_tabs: body.y > 0.0,
            status_bar: self.config.window.status_bar,
            width: w as f32,
            height: h as f32,
            scale: self.scale as f32,
            tabs: &tabs,
            active: self.active,
            focused: self.focused,
            maximized: self.window_state.0,
            can_minimize: self.capabilities.contains(Capabilities::MINIMIZE),
            can_maximize: self.capabilities.contains(Capabilities::MAXIMIZE),
            process: &self.process.name,
            folder: &folder,
            busy: self.process.busy,
            search: Some(search),
            settings: Some(SettingsView {
                keys: self.panel.keys,
                recording: self.panel.recording,
                config: &self.config,
                choices: &self.panel.choices,
                open: self.panel.open.get(now),
                row: self.panel.row,
                problem: self.panel.problem.as_deref(),
            }),
            ask: Some(AskView {
                confirm: if self.pending_paste.is_some() { "Paste" } else { "Close" },
                title: self.ask.title,
                text: &self.ask.text,
                open: self.ask.open.get(now),
                yes: self.ask.yes,
            }),
            menu: Some(MenuView {
                entries: &self.menu.entries,
                at: self.menu.at,
                open: self.menu.open.get(now),
                on: self.menu.on,
                row: self.menu.row,
            }),
        };
        moving | self.chrome.draw(r, &mut self.ui_fonts, &self.theme, &view, now, &motion)
    }

    /// One step of a VESPER_SCRIPT, which drives the window for screenshots and tests:
    /// `wait:MS`, `move:X:Y`, `press:X:Y` and `release:X:Y` (logical pixels), `shot:FILE.ppm`,
    /// `type:TEXT`, `key:NAME`, `size:W:H`, `focus`, `quit`, or an action.
    fn step(&mut self, step: &str, qh: &QueueHandle<Self>) {
        let (name, arg) = step.split_once(':').unwrap_or((step, ""));
        let point = || arg.split_once(':').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))).unwrap_or((0.0, 0.0));
        match name {
            "move" => self.pointer_moved(point()),
            "press" => {
                self.pointer_moved(point());
                self.pressed(LEFT, 0);
            }
            "menu" => {
                self.pointer_moved(point());
                self.pressed(RIGHT, 0);
            }
            "release" => {
                self.pointer_moved(point());
                self.released(LEFT);
            }
            "focus" => self.set_focus(true),
            "shot" => {
                self.capture = Some(arg.into());
                self.draw(qh);
            }
            "ctrl" => self.mods.ctrl = arg == "on",
            "query" => self.set_query(arg.into()),
            "wheel" => {
                let focus = self.focus();
                if let Some(p) = self.panes.get_mut(&focus) {
                    p.scroll(Scroll::Delta(arg.parse().unwrap_or(0)), Instant::now(), &self.motion);
                }
            }
            "paste" => self.pasted(self.focus(), arg),
            "preedit" => self.ime.preedit = arg.into(),
            // what's selected and what's under the pointer, for tests to compare
            "say" => println!("selected {:?} link {:?}", self.pane().and_then(Terminal::selected), self.link.as_ref().map(|l| &l.1)),
            "toggle" => {
                if let Ok(i @ 0..=4) = arg.parse() {
                    self.search_toggle(i);
                }
            }
            "counts" => println!("matches {:?}", self.search_count()),
            "hints" => self.hints(false),
            "shortcuts" => self.keys_page(),
            "vi" => self.act(Action::Vi),
            "output" => self.act(Action::Output),
            "find" => self.act(Action::Search),
            "older" => self.search_step(-1),
            "type" => {
                let focus = self.focus();
                if let Some(p) = self.panes.get_mut(&focus) {
                    p.input([arg.as_bytes(), b"\r"].concat());
                }
            }
            "expand" => self.act(Action::Expand),
            "tab" => self.act(Action::NewTab),
            "right" => self.act(Action::SplitRight),
            "down" => self.act(Action::SplitDown),
            "close" => self.act(Action::ClosePane),
            "next" => self.act(Action::NextTab),
            "settings" => self.act(Action::Settings),
            "size" => {
                let (w, h) = point();
                self.size = (w as u32, h as u32);
                self.relayout();
            }
            "asktoclose" => self.ask_close(Closing::Window),
            "key" => {
                let keysym = match arg {
                    "+" => Keysym::plus,
                    "-" => Keysym::minus,
                    "0" => Keysym::_0,
                    "f11" => Keysym::F11,
                    "up" => Keysym::Up,
                    "down" => Keysym::Down,
                    "left" => Keysym::Left,
                    "right" => Keysym::Right,
                    "enter" => Keysym::Return,
                    _ => Keysym::Escape,
                };
                self.key(&KeyEvent { time: 0, raw_code: 0, keysym, utf8: None });
            }
            "quit" => self.exit = true,
            _ => eprintln!("vesper: unknown step {step}"),
        }
    }

    fn notice(&mut self, text: String) {
        // a few at once are fine, a flood isn't
        self.notices.retain(|t| t.elapsed() < Duration::from_secs(5));
        if self.notices.len() >= 4 {
            return;
        }
        self.notices.push(Instant::now());
        std::thread::spawn(move || {
            let _ = std::process::Command::new("notify-send")
                .args(["-a", "Vesper", "--", "Vesper", &text.replace('&', "&amp;").replace('<', "&lt;")])
                .status();
        });
    }
    fn check_commands(&mut self) {
        let focus = self.focus();
        let mut notices = Vec::new();
        for (&id, p) in &mut self.panes {
            let process = p.process();
            let finished = std::mem::take(&mut p.extra.lock().unwrap().finished);
            if process.busy && !finished {
                p.running.get_or_insert((Instant::now(), process.name));
            } else {
                let ran = p.running.take().filter(|(time, _)| time.elapsed().as_secs() >= 10);
                if (finished || ran.is_some()) && (!self.focused || focus != id) {
                    notices.push(format!("{} finished", ran.map_or("Command".to_string(), |(_, name)| name)));
                }
            }
        }
        for msg in notices {
            self.notice(msg);
        }
    }
    fn terminal_event(&mut self, id: Id, event: Event) {
        let Some(term) = self.panes.get_mut(&id) else { return };
        let messages = {
            let mut ext = term.extra.lock().unwrap();
            if !ext.replies.is_empty() {
                term.write(std::mem::take(&mut ext.replies));
            }
            std::mem::take(&mut ext.messages)
        };
        if matches!(event, Event::Wakeup | Event::Bell) {
            if let Some(tab) = self.tabs.iter_mut().find(|t| t.id != self.active && !t.closing && t.root.leaves().contains(&id)) {
                tab.activity = true;
                tab.bell |= matches!(event, Event::Bell);
            }
        }
        match event {
            Event::Wakeup | Event::CursorBlinkingChange => {
                self.dirty = true;
                self.refresh_soon();
            }
            Event::Title(t) => {
                term.title = Some(t);
                self.refresh_soon();
            }
            Event::ResetTitle => {
                term.title = None;
                self.refresh_soon();
            }
            Event::PtyWrite(s) => term.write(s.into_bytes()),
            Event::ColorRequest(i, reply) => {
                let [r, g, b] = indexed(&self.theme, i);
                term.write(reply(AnsiRgb { r, g, b }).into_bytes());
            }
            Event::TextAreaSizeRequest(reply) => term.write(reply(term.size).into_bytes()),
            Event::Exit | Event::ChildExit(_) => {
                if term.running.take().is_some_and(|(time, _)| time.elapsed().as_secs() >= 10) && (!self.focused || self.focus() != id) {
                    self.notice("Command finished".into());
                }
                self.close_pane(id);
            }
            Event::Bell => {
                term.ring(Instant::now(), &self.motion);
                self.dirty = true;
            }
            // programs may set the clipboard while you're using Vesper, but never read it
            Event::ClipboardStore(kind, text) if self.focused => {
                let board = if kind == ClipboardType::Selection { Board::Primary } else { Board::Clipboard };
                self.clipboard.copy(board, text, self.serial, &self.qh);
            }
            Event::ClipboardStore(..) | Event::ClipboardLoad(..) | Event::MouseCursorDirty => {}
        }
        for msg in messages {
            self.notice(msg);
        }
    }

    // ── Pointer ──

    fn hit(&self) -> Option<Hit> {
        let (x, y) = self.at;
        let (w, h) = self.physical();
        if x < 0.0 || y < 0.0 {
            return None;
        }
        if self.window_state.1 {
            let e = 5.0 * self.scale as f32;
            let (l, r, t, b) = (x < e, x >= w as f32 - e, y < e, y >= h as f32 - e);
            let edge = match (l, r, t, b) {
                (true, _, true, _) => ResizeEdge::TopLeft,
                (true, _, _, true) => ResizeEdge::BottomLeft,
                (_, true, true, _) => ResizeEdge::TopRight,
                (_, true, _, true) => ResizeEdge::BottomRight,
                (true, ..) => ResizeEdge::Left,
                (_, true, ..) => ResizeEdge::Right,
                (_, _, true, _) => ResizeEdge::Top,
                (_, _, _, true) => ResizeEdge::Bottom,
                _ => ResizeEdge::None,
            };
            if edge != ResizeEdge::None {
                return Some(Hit::Edge(edge));
            }
        }
        if let Some(hit) = self.chrome.hit(x, y) {
            return Some(hit);
        }
        let layout = self.resting_layout()?;
        let near = 3.0 * self.scale as f32;
        let divider = layout.dividers.iter().find(|d| d.line.grow(near).contains(x, y));
        divider.map(|d| Hit::Divider(d.split, d.axis)).or_else(|| {
            let (id, r) = layout.panes.iter().find(|(_, r)| r.contains(x, y))?;
            let bar = x > r.x + r.w - 12.0 * self.scale as f32 && self.panes.get(id).is_some_and(|p| p.scrolled().1 > 0);
            Some(if bar { Hit::Scrollbar(*id) } else { Hit::Pane(*id) })
        })
    }

    fn resting_layout(&self) -> Option<Layout> {
        self.tab().map(|t| t.layout(self.body(), self.line(), None))
    }

    /// The pointer, measured from a pane's first cell.
    fn inside(&self, id: Id) -> (f32, f32) {
        let r = self.pane_rect(id);
        (self.at.0 - r.x - self.padding(), self.at.1 - r.y - self.padding())
    }

    fn pane_rect(&self, id: Id) -> Rect {
        self.resting_layout().and_then(|l| l.pane(id)).unwrap_or(self.body())
    }

    fn extend_selection(&mut self, id: Id) {
        let (x, y) = self.inside(id);
        if let Some(p) = self.panes.get(&id) {
            p.select_to(p.cell_at(x, y, self.fonts.metrics));
            self.dirty = true;
        }
    }

    /// Keep scrolling while a selection is held past the top or bottom.
    fn autoscroll(&mut self) -> Option<Duration> {
        let Held::Selecting(id) = self.held else { return None };
        let r = self.pane_rect(id);
        let beyond = if self.at.1 < r.y { r.y - self.at.1 } else { (r.y + r.h - self.at.1).min(0.0) };
        if beyond == 0.0 {
            return None;
        }
        let lines = (beyond.abs() / self.fonts.metrics.height).ceil().min(5.0) as i32;
        let still = Motion { speed: 0.0, ..self.motion };
        self.panes.get_mut(&id)?.scroll(Scroll::Delta(if beyond > 0.0 { lines } else { -lines }), Instant::now(), &still);
        self.extend_selection(id);
        Some(Duration::from_millis(40))
    }

    /// Whether the program in a pane gets this mouse event; Shift keeps it for Vesper.
    fn program_wants(&self, id: Id, what: TermMode) -> bool {
        !self.mods.shift && self.panes.get(&id).is_some_and(|p| p.mode().intersects(what))
    }

    fn report(&mut self, id: Id, button: u8, kind: Kind) {
        let (x, y) = self.inside(id);
        let Some(p) = self.panes.get(&id) else { return };
        let cell = p.screen_cell(x, y, self.fonts.metrics);
        if kind == Kind::Motion && cell == self.last_cell {
            return;
        }
        self.last_cell = cell;
        if let Some(bytes) = mouse::encode(button, kind, cell, self.mods, p.mode()) {
            p.write(bytes);
        }
    }

    /// With Ctrl held, see if there's a link to open.
    fn find_link(&mut self) {
        let link = match self.chrome.hover {
            Some(Hit::Pane(id)) if self.mods.ctrl && self.held == Held::Nothing => {
                let (x, y) = self.inside(id);
                self.panes.get(&id).and_then(|p| {
                    let (at, _) = p.cell_at(x, y, self.fonts.metrics);
                    p.link_at(at, &mut self.urls).map(|(uri, m)| (id, uri, m))
                })
            }
            _ => None,
        };
        if link != self.link {
            self.link = link;
            self.dirty = true;
        }
    }

    fn pointer_moved(&mut self, (x, y): (f64, f64)) {
        self.at = ((x * self.scale) as f32, (y * self.scale) as f32);
        match self.held {
            Held::Nothing => {}
            Held::Selecting(id) => {
                self.extend_selection(id);
                if !self.autoscroll && self.autoscroll().is_some() {
                    self.autoscroll = true;
                    let _ = self.loop_handle.insert_source(Timer::immediate(), |_, _, app| match app.autoscroll() {
                        Some(wait) => TimeoutAction::ToDuration(wait),
                        None => {
                            app.autoscroll = false;
                            TimeoutAction::Drop
                        }
                    });
                }
                return;
            }
            Held::Program(id, button) => {
                if self.program_wants(id, TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
                    self.report(id, button, Kind::Motion);
                }
                return;
            }
            Held::Scrollbar(id, grab) => {
                let (pane, y) = (self.pane_rect(id), self.at.1 - grab);
                if let Some(p) = self.panes.get_mut(&id) {
                    p.drag_handle(y, pane, self.scale as f32);
                }
                self.dirty = true;
                return;
            }
        }
        if let Some(split) = self.drag {
            let layout = self.resting_layout();
            if let Some(d) = layout.as_ref().and_then(|l| l.dividers.iter().find(|d| d.split == split)) {
                let ratio = match d.axis {
                    Axis::Row => (self.at.0 - d.whole.x) / d.whole.w,
                    Axis::Column => (self.at.1 - d.whole.y) / d.whole.h,
                };
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == self.active) {
                    t.root.set_ratio(split, ratio);
                }
                self.fit();
            }
            return;
        }
        if let Some((x, y, serial)) = self.grab {
            if (self.at.0 - x).hypot(self.at.1 - y) > 4.0 * self.scale as f32 {
                self.grab = None;
                if let Some(seat) = &self.seat {
                    self.window.move_(seat, serial);
                }
            }
        }
        self.point();
    }

    /// Update what's hovered, and the pointer's shape to go with it.
    fn point(&mut self) {
        let hit = self.hit();
        if hit != self.chrome.hover {
            self.chrome.hover = hit;
            self.dirty = true;
        }
        self.find_link();
        if let Some(Hit::Pane(id)) = hit.filter(|_| self.held == Held::Nothing) {
            if self.program_wants(id, TermMode::MOUSE_MOTION) {
                self.report(id, mouse::RELEASED, Kind::Motion);
            }
        }
        let shape = match hit {
            Some(Hit::Pane(_)) if self.link.is_some() => Shape::Pointer,
            Some(Hit::Pane(id)) if self.program_wants(id, TermMode::MOUSE_MODE) => Shape::Default,
            Some(Hit::Pane(_)) => Shape::Text,
            Some(Hit::Divider(_, Axis::Row)) => Shape::ColResize,
            Some(Hit::Divider(_, Axis::Column)) => Shape::RowResize,
            Some(Hit::Edge(e)) => match e {
                ResizeEdge::Top | ResizeEdge::Bottom => Shape::NsResize,
                ResizeEdge::Left | ResizeEdge::Right => Shape::EwResize,
                ResizeEdge::TopLeft | ResizeEdge::BottomRight => Shape::NwseResize,
                _ => Shape::NeswResize,
            },
            _ => Shape::Default,
        };
        if self.shape != Some(shape) {
            if let Some((_, Some(device))) = &self.pointer {
                device.set_shape(self.enter_serial, shape);
                self.shape = Some(shape);
            }
        }
    }

    fn pressed(&mut self, button: u32, serial: u32) {
        if self.rename.take().is_some() {
            self.dirty = true;
        }
        let Some(hit) = self.hit() else { return };
        let now = Instant::now();
        self.dirty = true;
        self.serial = serial;
        if let Hit::Pane(id) = hit {
            return self.pane_pressed(id, button, now);
        }
        match (button, hit) {
            (LEFT, Hit::Scrollbar(id)) => {
                let pane = self.pane_rect(id);
                let scale = self.scale as f32;
                let Some(p) = self.panes.get_mut(&id) else { return };
                let Some(handle) = p.handle(pane, scale) else { return };
                let mut grab = self.at.1 - handle.y;
                if !(0.0..=handle.h).contains(&grab) {
                    grab = handle.h / 2.0; // beside the handle: bring it here
                    p.drag_handle(self.at.1 - grab, pane, scale);
                }
                self.held = Held::Scrollbar(id, grab);
            }
            (_, Hit::SearchCard | Hit::Card) => {}
            (_, Hit::Backdrop) if self.menu.on => {
                self.close_menu();
                // another right click moves the menu
                let under = self.resting_layout().and_then(|l| l.panes.iter().find(|p| p.1.contains(self.at.0, self.at.1)).map(|p| p.0));
                if let Some(id) = under.filter(|_| button == RIGHT) {
                    self.pane_pressed(id, button, now);
                }
            }
            (_, Hit::Backdrop) => {
                self.close_settings();
                self.dismiss();
            }
            (LEFT, Hit::Edge(edge)) => {
                if let Some(seat) = &self.seat {
                    self.window.resize(seat, serial, edge);
                }
            }
            (LEFT, Hit::Divider(id, _)) => {
                if self.last_divider.is_some_and(|(d, time)| d == id && now - time < Duration::from_millis(400)) {
                    self.last_divider = None;
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.id == self.active) {
                        t.root.set_ratio(id, 0.5);
                        self.fit();
                    }
                } else {
                    self.last_divider = Some((id, now));
                    self.drag = Some(id);
                }
            }
            (LEFT, Hit::Bar) => {
                let double = self.last_bar_click.is_some_and(|t| now - t < Duration::from_millis(400));
                self.last_bar_click = (!double).then_some(now);
                if double {
                    self.toggle_maximized();
                } else {
                    self.grab = Some((self.at.0, self.at.1, serial));
                }
            }
            (LEFT, Hit::Status) => {}
            (LEFT, hit) => {
                self.chrome.press(hit, self.at.0, self.at.1, now, &self.motion);
                if let Hit::Tab(id) = hit {
                    self.show_tab(id);
                    if self.last_tab_click.is_some_and(|(tab, time)| tab == id && now - time < Duration::from_millis(400)) {
                        self.last_tab_click = None;
                        self.rename = Some(String::new());
                        self.dirty = true;
                    } else {
                        self.last_tab_click = Some((id, now));
                    }
                }
            }
            (RIGHT, Hit::Split) => self.act(Action::SplitDown),
            (RIGHT, Hit::Bar) => {
                if let Some(seat) = self.seat.as_ref().filter(|_| self.capabilities.contains(Capabilities::WINDOW_MENU)) {
                    let at = |v: f32| (v as f64 / self.scale) as i32;
                    self.window.show_window_menu(seat, serial, (at(self.at.0), at(self.at.1)));
                }
            }
            (MIDDLE, Hit::Tab(id) | Hit::CloseTab(id)) => self.ask_close(Closing::Tab(id)),
            _ => {}
        }
    }

    fn pane_pressed(&mut self, id: Id, button: u32, now: Instant) {
        self.focus_pane(id);
        self.find_link();
        if let Some((_, uri, _)) = self.link.as_ref().filter(|_| button == LEFT) {
            return self.activate(uri.clone());
        }
        let number = match button {
            LEFT => 0,
            MIDDLE => 1,
            RIGHT => 2,
            _ => return,
        };
        if self.held == Held::Nothing && self.program_wants(id, TermMode::MOUSE_MODE) {
            self.held = Held::Program(id, number);
            return self.report(id, number, Kind::Press);
        }
        match button {
            LEFT => {
                let near = (self.at.0 - self.clicks.1 .0).hypot(self.at.1 - self.clicks.1 .1) < 5.0 * self.scale as f32;
                let again = near && self.clicks.0.is_some_and(|t| now - t < Duration::from_millis(400));
                self.clicks = (Some(now), self.at, if again { self.clicks.2 % 3 + 1 } else { 1 });
                let kind = match self.clicks.2 {
                    2 => SelectionType::Semantic,
                    3 => SelectionType::Lines,
                    _ if self.mods.ctrl => SelectionType::Block,
                    _ => SelectionType::Simple,
                };
                let (x, y) = self.inside(id);
                let Some(p) = self.panes.get(&id) else { return };
                let at = p.cell_at(x, y, self.fonts.metrics);
                if self.mods.shift && !again && p.selected().is_some() {
                    p.select_to(at);
                } else {
                    p.select(kind, at);
                }
                self.held = Held::Selecting(id);
            }
            MIDDLE => self.clipboard.paste(Board::Primary, id),
            RIGHT if self.held == Held::Nothing => {
                let (x, y) = self.inside(id);
                let link = self.panes.get(&id).and_then(|p| p.link_at(p.cell_at(x, y, self.fonts.metrics).0, &mut self.urls));
                self.open_menu(self.at, link.map(|l| l.0));
            }
            _ => {}
        }
    }

    fn released(&mut self, button: u32) {
        match self.held {
            Held::Program(id, n) if button == [LEFT, MIDDLE, RIGHT][n as usize] => {
                self.held = Held::Nothing;
                self.report(id, n, Kind::Release);
                return self.point();
            }
            Held::Selecting(id) if button == LEFT => {
                self.held = Held::Nothing;
                if let Some(text) = self.panes.get(&id).and_then(Terminal::selected) {
                    self.clipboard.copy(Board::Primary, text, self.serial, &self.qh);
                }
                return self.point();
            }
            Held::Scrollbar(..) if button == LEFT => {
                self.held = Held::Nothing;
                self.dirty = true;
                return self.point();
            }
            _ => {}
        }
        if button != LEFT {
            return;
        }
        self.grab = None;
        self.drag = None;
        self.dirty = true;
        if let (Some(Hit::Tab(source)), Some(Hit::Tab(target) | Hit::CloseTab(target))) = (self.chrome.pressed, self.hit()) {
            let index = |id| self.tabs.iter().position(|t| t.id == id && !t.closing);
            if let (Some(from), Some(to)) = (index(source), index(target)) {
                let tab = self.tabs.remove(from);
                self.tabs.insert(to, tab);
            }
        }
        // like any button: only if the pointer is still on it
        let hit = self.chrome.pressed.take().filter(|h| self.hit() == Some(*h));
        match hit {
            Some(Hit::CloseTab(id)) => self.ask_close(Closing::Tab(id)),
            Some(Hit::NewTab) => self.act(Action::NewTab),
            Some(Hit::Split) => self.act(Action::SplitRight),
            Some(Hit::Search | Hit::SearchClose) => self.act(Action::Search),
            Some(Hit::SearchOption(i)) => self.search_toggle(i),
            Some(Hit::SearchUp) => self.search_step(-1),
            Some(Hit::SearchDown) => self.search_step(1),
            Some(Hit::Minimize) => self.window.set_minimized(),
            Some(Hit::Maximize) => self.toggle_maximized(),
            Some(Hit::Close) => self.ask_close(Closing::Window),
            Some(Hit::KeysPage) => self.keys_page(),
            Some(Hit::Setting(i)) if self.panel.keys => {
                self.panel.row = Some(i);
                self.panel.recording = true;
                self.dirty = true;
            }
            Some(Hit::Settings | Hit::SettingsClose) => self.act(Action::Settings),
            Some(Hit::Less(row)) => self.change(row, -1),
            Some(Hit::More(row)) => self.change(row, 1),
            // a switch can be clicked anywhere in its row
            Some(Hit::Setting(row))
                if matches!(settings::items().nth(row), Some(Item::Follow | Item::ConfirmClose | Item::Blink | Item::AltNumbers)) =>
            {
                self.change(row, 1)
            }
            Some(Hit::Menu(row)) => self.pick(row),
            Some(Hit::Yes) => self.answer(true),
            Some(Hit::No) => self.answer(false),
            _ => {}
        }
        self.point();
    }

    fn toggle_maximized(&self) {
        if self.window_state.0 {
            self.window.unset_maximized();
        } else {
            self.window.set_maximized();
        }
    }

    fn key(&mut self, event: &KeyEvent) {
        if !self.labels.is_empty() {
            self.dirty = true;
            if event.keysym == Keysym::Escape {
                self.labels.clear();
                return;
            }
            if event.keysym == Keysym::BackSpace {
                self.prefix.pop();
                return;
            }
            if let Some(c) = event.keysym.key_char().filter(char::is_ascii_alphabetic) {
                self.prefix.push(c.to_ascii_lowercase());
                if let Some(i) = (0..self.labels.len()).find(|&i| self.label(i) == self.prefix) {
                    let text = self.labels[i].1.clone();
                    self.labels.clear();
                    if self.copy_hint {
                        self.clipboard.copy(Board::Clipboard, text, self.serial, &self.qh);
                    } else {
                        self.activate(text);
                    }
                } else if !(0..self.labels.len()).any(|i| self.label(i).starts_with(&self.prefix)) {
                    self.prefix.clear();
                }
            }
            return;
        }
        if self.rename.is_some() {
            self.dirty = true;
            match event.keysym {
                Keysym::Escape => self.rename = None,
                Keysym::BackSpace => {
                    if let Some(name) = &mut self.rename {
                        name.pop();
                    }
                }
                Keysym::Return | Keysym::KP_Enter => {
                    let name = self.rename.take().filter(|s| !s.trim().is_empty());
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == self.active) {
                        tab.custom_name = name;
                    }
                }
                _ => {
                    if let Some(text) = &event.utf8 {
                        self.insert(text);
                    }
                }
            }
            return;
        }
        if self.panel.on && self.panel.recording {
            return self.settings_key(event);
        }
        if let Some(a) = input::binding(event, self.mods, &self.config.keys) {
            return self.act(a);
        }
        if self.menu.on && self.menu_key(event) {
            return;
        }
        if self.ask.on {
            return self.ask_key(event);
        }
        if self.panel.on {
            return self.settings_key(event);
        }
        if self.find.on {
            return self.search_key(event);
        }
        if event.keysym == Keysym::Menu {
            // the keyboard's own menu key: open it at the cursor
            let at = self.pane().map_or(self.at, |p| (p.cursor_rect.x, p.cursor_rect.y + p.cursor_rect.h));
            return self.open_menu(at, None);
        }
        let focus = self.focus();
        let Some(term) = self.panes.get_mut(&focus) else { return };
        let mode = term.mode();
        if mode.contains(TermMode::VI) {
            if let Some(text) = term.vi_key(event.keysym) {
                self.clipboard.copy(Board::Clipboard, text, self.serial, &self.qh);
            }
            self.dirty = true;
            return;
        }
        if self.mods.shift && !mode.contains(TermMode::ALT_SCREEN) {
            let by = match event.keysym {
                Keysym::Page_Up => Some(Scroll::PageUp),
                Keysym::Page_Down => Some(Scroll::PageDown),
                Keysym::Home => Some(Scroll::Top),
                Keysym::End => Some(Scroll::Bottom),
                _ => None,
            };
            if let Some(by) = by {
                term.scroll(by, Instant::now(), &self.motion);
                self.dirty = true;
                return;
            }
        }
        if let Some(bytes) = input::kitty(event, self.mods, mode, if self.repeating { 2 } else { 1 }) {
            if mode.contains(TermMode::REPORT_EVENT_TYPES) {
                self.reported.insert(event.raw_code, focus);
            }
            term.input(bytes);
            self.dirty = true;
            return;
        }
        if let Some(bytes) = input::encode(event, self.mods, mode) {
            term.input(bytes);
            self.dirty = true;
        }
    }

    fn scroll(&mut self, v: &AxisScroll) {
        if matches!(self.chrome.hover, Some(Hit::Bar | Hit::Tab(_) | Hit::CloseTab(_) | Hit::NewTab)) {
            // a wheel notch on the tabs goes to the next one
            if v.value120 != 0 || v.discrete != 0 {
                self.step_tab(if v.absolute > 0.0 { 1 } else { -1 });
            }
            return;
        }
        if self.menu.on {
            return self.close_menu();
        }
        if self.panel.on || self.ask.on {
            let lines = if v.value120 != 0 { v.value120 as f32 / 40.0 } else { v.absolute as f32 / 18.0 };
            self.chrome.scroll.by(lines, Instant::now(), &self.motion);
            self.dirty = true;
            return;
        }
        // scrolls what's under the pointer, focused or not
        let id = if let Some(Hit::Pane(id) | Hit::Scrollbar(id)) = self.chrome.hover { id } else { self.focus() };
        let wanted = self.program_wants(id, TermMode::MOUSE_MODE);
        let Some(term) = self.panes.get_mut(&id) else { return };
        let cell = self.fonts.metrics.height as f64 / self.scale;
        if self.find.on && self.find.options[4] {
            if v.absolute != 0.0 {
                self.search_step(if v.absolute > 0.0 { 1 } else { -1 });
            }
            return;
        }
        if !wanted && v.value120 == 0 && v.discrete == 0 && !term.mode().contains(TermMode::ALT_SCREEN) {
            term.pixels((v.absolute / cell) as f32);
            self.dirty = true;
            return;
        }
        self.wheel += if v.value120 != 0 {
            v.value120 as f64 / 120.0 * 3.0
        } else if v.discrete != 0 {
            v.discrete as f64 * 3.0
        } else {
            v.absolute / cell
        };
        let lines = self.wheel.trunc();
        self.wheel -= lines;
        if v.stop {
            self.wheel = 0.0;
        }
        if lines == 0.0 {
            return;
        }
        let mode = term.mode();
        if wanted {
            let button = if lines > 0.0 { mouse::WHEEL_DOWN } else { mouse::WHEEL_UP };
            for _ in 0..lines.abs() as usize {
                self.report(id, button, Kind::Press);
            }
            return;
        }
        if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            // full-screen programs have no scrollback: send arrows, as other terminals do
            let arrow = match (lines > 0.0, mode.contains(TermMode::APP_CURSOR)) {
                (true, true) => "\x1bOB",
                (true, false) => "\x1b[B",
                (false, true) => "\x1bOA",
                (false, false) => "\x1b[A",
            };
            term.write(arrow.repeat(lines.abs() as usize).into_bytes());
        } else {
            term.scroll(Scroll::Delta(-lines as i32), Instant::now(), &self.motion);
        }
        self.dirty = true;
    }
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.ask_close(Closing::Window);
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window, c: WindowConfigure, _: u32) {
        self.size = (c.new_size.0.map_or(self.size.0, |v| v.get()), c.new_size.1.map_or(self.size.1, |v| v.get()));
        if self.gpu.is_none() {
            let (w, h) = self.physical();
            match Gpu::new(&self.conn, self.window.wl_surface(), w, h, Renderer::grid) {
                Ok(g) => self.gpu = Some(g),
                Err(e) => return self.fail(e),
            }
        }
        self.fullscreen = c.is_fullscreen();
        self.window_state = (c.is_maximized(), !c.is_maximized() && !c.is_fullscreen() && !c.is_tiled());
        self.capabilities = c.capabilities;
        self.relayout();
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
        self.clipboard.add_seat(qh, &seat);
        if self.ime.input.is_none() {
            self.ime.input = self.text_inputs.as_ref().map(|m| m.get_text_input(&seat, qh, Extra));
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            let repeat = Box::new(|app: &mut App, _: &WlKeyboard, e: KeyEvent| {
                app.repeating = true;
                app.key(&e);
                app.repeating = false;
            });
            match self.seats.get_keyboard_with_repeat(qh, &seat, None, self.loop_handle.clone(), repeat) {
                Ok(k) => self.keyboard = Some(k),
                Err(e) => eprintln!("vesper: no keyboard: {e}"),
            }
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.seat = Some(seat.clone());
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
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
}

impl KeyboardHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: &WlSurface, _: u32, _: &[u32], _: &[Keysym]) {
        self.set_focus(true);
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: &WlSurface, _: u32) {
        self.set_focus(false);
    }
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, serial: u32, e: KeyEvent) {
        self.serial = serial;
        self.key(&e);
    }
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, e: KeyEvent) {
        self.repeating = true;
        self.key(&e);
        self.repeating = false;
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, e: KeyEvent) {
        if let Some(term) = self.reported.remove(&e.raw_code).and_then(|id| self.panes.get(&id)) {
            if let Some(bytes) = input::kitty(&e, self.mods, term.mode(), 3) {
                term.write(bytes);
            }
        }
    }
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlKeyboard, _: u32, m: Modifiers, _: RawModifiers, _: u32) {
        self.mods = m;
        self.find_link();
        self.point();
    }
}

impl App {
    fn set_focus(&mut self, on: bool) {
        if !on {
            self.close_menu();
        }
        self.focused = on;
        self.dirty = true;
        self.report_focus(self.focus(), on);
    }

    fn report_focus(&self, pane: Id, on: bool) {
        if let Some(t) = self.panes.get(&pane).filter(|t| t.mode().contains(TermMode::FOCUS_IN_OUT)) {
            t.write(if on { b"\x1b[I".to_vec() } else { b"\x1b[O".to_vec() });
        }
    }
}

/// Hand a link to the desktop. `can_open` has already checked what kind it is.
fn light(t: &Theme) -> bool {
    let [r, g, b] = t.bg;
    299 * r as u32 + 587 * g as u32 + 114 * b as u32 > 127500
}
fn open(uri: &str) {
    use std::process::{Command, Stdio};
    match Command::new("xdg-open").arg(uri).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("vesper: can't open {uri}: {e}"),
    }
}

fn still_running(names: &[String]) -> String {
    match names {
        [one] => format!("{one} is still running, and closing will end it."),
        [one, two] => format!("{one} and {two} are still running, and closing will end them."),
        [one, rest @ ..] => format!("{one} and {} others are still running, and closing will end them.", rest.len()),
        [] => String::new(),
    }
}

/// A folder the way people write it: `~/Projects`.
fn short(dir: &Path) -> String {
    match dir.strip_prefix(config::home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => dir.display().to_string(),
    }
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlPointer, events: &[PointerEvent]) {
        for e in events {
            match &e.kind {
                PointerEventKind::Enter { serial } => {
                    self.enter_serial = *serial;
                    self.shape = None;
                    self.pointer_moved(e.position);
                }
                PointerEventKind::Motion { .. } => self.pointer_moved(e.position),
                PointerEventKind::Leave { .. } => {
                    self.at = (-1.0, -1.0);
                    self.grab = None;
                    self.drag = None;
                    self.held = Held::Nothing;
                    self.link = None;
                    self.chrome.hover = None;
                    self.chrome.pressed = None;
                    self.dirty = true;
                }
                PointerEventKind::Press { button, serial, .. } => self.pressed(*button, *serial),
                PointerEventKind::Release { button, .. } => self.released(*button),
                PointerEventKind::Axis { vertical, .. } => self.scroll(vertical),
            }
        }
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
