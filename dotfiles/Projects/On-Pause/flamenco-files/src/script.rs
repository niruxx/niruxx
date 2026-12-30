//! For tests and screenshots: runs the interface from a script, with or without a window.
//!
//!     FLAMENCO_FILES_SCRIPT="wait 500; click 90 20; key ctrl+f; type fold; shot /tmp/a.png; quit"
//!     FLAMENCO_FILES_HEADLESS=1240x720@1   no window: draws into memory

use crate::access;
use crate::bus::Ask;
use crate::loc::Loc;
use crate::render::{Look, Renderer};
use crate::text::Fonts;
use crate::ui::{Msg, Request, Ui, LEFT};
use khronos_egl as egl;
use smithay_client_toolkit::seat::keyboard::{Keysym, Modifiers};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

type Error = Box<dyn std::error::Error>;

pub struct Script {
    steps: std::vec::IntoIter<String>,
    pub at: Instant,
}

impl Script {
    pub fn from_env() -> Option<Self> {
        let text = std::env::var("FLAMENCO_FILES_SCRIPT").ok()?;
        let steps: Vec<String> = text.split(';').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect();
        Some(Self { steps: steps.into_iter(), at: Instant::now() })
    }

    /// Runs what's due. Returns where to save a picture, if that's what's next.
    pub fn step(&mut self, ui: &mut Ui) -> Option<PathBuf> {
        while Instant::now() >= self.at {
            let Some(step) = self.steps.next() else {
                self.at = Instant::now() + Duration::from_secs(3600);
                return None;
            };
            let (verb, rest) = step.split_once(' ').unwrap_or((&step, ""));
            let n: Vec<f32> = rest.split(' ').filter_map(|n| n.parse().ok()).collect();
            ui.dirty = true;
            match (verb, &n[..]) {
                ("wait", [ms, ..]) => self.at = Instant::now() + Duration::from_millis(*ms as u64),
                ("shot", _) => return Some(rest.into()),
                ("type", _) => rest.chars().for_each(|c| ui.key(Keysym::from_char(c), Some(&c.to_string()), Modifiers::default())),
                ("key", _) => {
                    let (key, mods) = key(rest);
                    ui.mods = mods;
                    let text = (key == Keysym::space).then_some(" ");
                    ui.key(key, text, mods);
                    ui.mods = Modifiers::default();
                }
                ("mods", _) => ui.mods = key(&format!("{rest}+x")).1,
                ("move", [x, y]) => ui.motion(Some((*x, *y))),
                ("down" | "click" | "right" | "middle", [x, y]) => {
                    ui.motion(Some((*x, *y)));
                    ui.press((*x, *y), LEFT + ["right", "middle"].iter().position(|v| *v == verb).map_or(0, |i| i as u32 + 1));
                    if verb != "down" {
                        ui.release();
                    }
                }
                ("up", _) => ui.release(),
                ("scroll", [by]) => ui.scroll(*by, true),
                ("over", [x, y]) => drop(ui.drag_over(Some((*x, *y)))),
                ("drop", _) => {
                    let (items, mv) = (ui.dragging.clone(), ui.drop_moves());
                    if let Some((_, to)) = ui.over.take().and_then(|o| o.target) {
                        ui.dropped(items, to, mv);
                    }
                }
                ("go", _) => drop(Loc::parse(rest, None).map(|l| ui.go(l))),
                // as other programs would
                ("ask", _) => {
                    let (what, at) = rest.split_once(' ').unwrap_or((rest, ""));
                    let items: Vec<Loc> = at.split(' ').filter_map(|l| Loc::parse(l, None)).collect();
                    ui.tell(Msg::Ask(match what {
                        "show" => Ask::Show(items),
                        "properties" => Ask::Properties(items),
                        "light" => Ask::Light(true),
                        "dark" => Ask::Light(false),
                        _ => Ask::Open(items),
                    }));
                }
                ("preedit", _) => ui.preedit = rest.into(),
                ("insert", _) => {
                    ui.preedit.clear();
                    ui.insert_text(rest);
                }
                // what a screen reader would find; the frame after `reading` has it
                ("reading", _) => ui.reading = true,
                ("access", _) => {
                    let t = access::tree(ui, (1e4, 1e4), 1.0);
                    for (id, n) in &t.nodes {
                        println!("{}{:?} {:?} {:?}", if *id == t.focus { "* " } else { "  " }, n.role(), n.label().unwrap_or(""), n.value().unwrap_or(""));
                    }
                }
                ("quit", _) => ui.requests.push(Request::Close),
                _ => eprintln!("flamenco-files: unknown script step {step}"),
            }
        }
        None
    }
}

fn key(text: &str) -> (Keysym, Modifiers) {
    let mut parts: Vec<&str> = text.split('+').collect();
    let name = parts.pop().unwrap_or_default();
    let has = |m: &str| parts.contains(&m);
    let mods = Modifiers { ctrl: has("ctrl"), shift: has("shift"), alt: has("alt"), ..Default::default() };
    let key = match name {
        "enter" => Keysym::Return,
        "esc" => Keysym::Escape,
        "tab" => Keysym::Tab,
        "del" => Keysym::Delete,
        "backspace" => Keysym::BackSpace,
        "up" => Keysym::Up,
        "down" => Keysym::Down,
        "left" => Keysym::Left,
        "right" => Keysym::Right,
        "home" => Keysym::Home,
        "end" => Keysym::End,
        "space" => Keysym::space,
        "pageup" => Keysym::Page_Up,
        "pagedown" => Keysym::Page_Down,
        "f1" => Keysym::F1,
        "f2" => Keysym::F2,
        "f5" => Keysym::F5,
        "f9" => Keysym::F9,
        n => Keysym::from_char(n.chars().next().unwrap_or(' ')),
    };
    (key, mods)
}

/// Premultiplied RGBA to a PNG file.
pub fn save(path: &Path, w: i32, h: i32, pixels: &[u8]) -> Result<(), Error> {
    let mut p = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path)?), w as u32, h as u32);
    p.set_color(png::ColorType::Rgba);
    p.set_depth(png::BitDepth::Eight);
    let plain: Vec<u8> = pixels
        .as_chunks::<4>().0.iter()
        .flat_map(|c| {
            let of = |v: u8| (v as u32 * 255 / (c[3] as u32).max(1)).min(255) as u8;
            [of(c[0]), of(c[1]), of(c[2]), c[3]]
        })
        .collect();
    p.write_header()?.write_image_data(&plain)?;
    Ok(())
}

/// Runs without a window. `size` is like 1240x720@2.
pub fn headless(start: Vec<Loc>, size: &str) -> Result<(), Error> {
    let parse = || {
        let (size, scale) = size.split_once('@').unwrap_or((size, "1"));
        let (w, h) = size.split_once('x')?;
        Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?, scale.parse::<f32>().ok()?))
    };
    let (w, h, scale) = parse().ok_or("FLAMENCO_FILES_HEADLESS looks like 1240x720@1")?;
    let (pw, ph) = ((w * scale) as i32, (h * scale) as i32);
    const SURFACELESS: egl::Enum = 0x31DD;
    let egl = egl::Instance::new(egl::Static);
    // SAFETY: this platform takes no native display
    let display = unsafe { egl.get_platform_display(SURFACELESS, egl::DEFAULT_DISPLAY, &[egl::ATTRIB_NONE])? };
    egl.initialize(display)?;
    egl.bind_api(egl::OPENGL_ES_API)?;
    let want = [
        egl::SURFACE_TYPE, egl::PBUFFER_BIT, egl::RENDERABLE_TYPE, egl::OPENGL_ES3_BIT,
        egl::RED_SIZE, 8, egl::GREEN_SIZE, 8, egl::BLUE_SIZE, 8, egl::ALPHA_SIZE, 8, egl::NONE,
    ];
    let config = egl.choose_first_config(display, &want)?.ok_or("no usable OpenGL ES 3 setup")?;
    let context = egl.create_context(display, config, None, &[egl::CONTEXT_MAJOR_VERSION, 3, egl::NONE])?;
    let surface = egl.create_pbuffer_surface(display, config, &[egl::WIDTH, pw, egl::HEIGHT, ph, egl::NONE])?;
    egl.make_current(display, Some(surface), Some(surface), Some(context))?;
    // SAFETY: the context made current above stays current; there is only this one
    let gl = unsafe { glow::Context::from_loader_function(|s| egl.get_proc_address(s).map_or(std::ptr::null(), |p| p as *const _)) };

    let (tx, rx) = mpsc::channel::<Msg>();
    let tx = std::sync::Mutex::new(tx);
    let mut ui = Ui::new(start, Arc::new(move |m| drop(tx.lock().unwrap().send(m))));
    let mut r = Renderer::new(gl, Fonts::new(&ui.theme.ui_font, &ui.theme.mono_font)?)?;
    let mut script = Script::from_env().ok_or("FLAMENCO_FILES_SCRIPT says what to do")?;
    let mut files = (Vec::new(), false);
    let mut text = String::new();
    let (mut frames, mut spent) = (0u32, Duration::ZERO);
    let mut last = Instant::now();
    loop {
        if let Ok(m) = rx.recv_timeout(Duration::from_millis(8)) {
            ui.tell(m);
            rx.try_iter().for_each(|m| ui.tell(m));
        }
        ui.tick(Instant::now());
        let shot = script.step(&mut ui);
        for q in std::mem::take(&mut ui.requests) {
            match q {
                Request::CopyFiles { items, cut } => files = (items, cut),
                Request::PasteFiles => ui.tell(Msg::Paste { items: files.0.clone(), cut: files.1 }),
                Request::ClearClipboard => files = (Vec::new(), false),
                Request::CopyText(t) => text = t,
                Request::PasteText => ui.tell(Msg::PasteText(text.clone())),
                Request::Drag(_) => {
                    if let (Some((w, h, p)), Ok(to)) = (ui.ghost(&mut r), std::env::var("FLAMENCO_FILES_GHOST")) {
                        save(Path::new(&to), w, h, &p)?;
                    }
                }
                Request::Close => {
                    ui.quit();
                    eprintln!("{frames} frames, {:.2} ms each", spent.as_secs_f64() * 1000.0 / frames.max(1) as f64);
                    return Ok(());
                }
                q => eprintln!("asked for {q:?}"),
            }
        }
        let due = (ui.dirty || ui.moving()) && last.elapsed() > Duration::from_millis(12);
        if due || shot.is_some() {
            let start = Instant::now();
            last = start;
            ui.dirty = false;
            for _ in 0..2 {
                r.scale = scale;
                ui.draw(&mut r, (w, h), start);
                if !r.finish(pw, ph, Look { scale: 1.0, opacity: 1.0, radius: 12.0 * ui.theme.round * scale })? {
                    break;
                }
                r.clear_glyphs();
            }
            frames += 1;
            spent += start.elapsed();
            if let Some(p) = shot {
                save(&p, pw, ph, &r.read_pixels(pw, ph))?;
            }
        }
    }
}
