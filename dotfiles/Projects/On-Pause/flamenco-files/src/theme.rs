//! Everything Files takes from Flamenco Shell: palette, light or dark mode, accent and
//! text overrides, fonts, icon style, roundness and motion. Without the shell, its
//! default look: black and purple.

use crate::anim::Curve;
use crate::loc;
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub type Rgb = [u8; 3];

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub bg: Rgb,
    pub surface: Rgb,
    pub high: Rgb,
    pub highest: Rgb,
    pub border: Rgb,
    pub fg: Rgb,
    pub dim: Rgb,
    pub accent: Rgb,
    pub on_accent: Rgb,
    /// lavender in the default palette: the caret, headings, focus
    pub accent2: Rgb,
    pub accent3: Rgb,
    pub red: Rgb,
    pub green: Rgb,
    pub yellow: Rgb,
    pub ui_font: String,
    pub mono_font: String,
    /// 1.0 is the shell's default roundness
    pub round: f32,
    pub filled_icons: bool,
    pub icon_weight: u16,
    pub hover_zoom: bool,
    pub shadows: bool,
    /// the whole interface's size
    pub zoom: f32,
    pub h24: bool,
    pub terminal: String,
    pub motion: Motion,
}

/// (milliseconds, curve) pairs, as in the shell's Theme.qml
#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
    pub color: (f32, Curve),
    pub fade: (f32, Curve),
    pub enter: (f32, Curve),
    pub exit: (f32, Curve),
    pub shift: (f32, Curve),
    pub spring: (f32, Curve),
    pub caret: (f32, Curve),
    pub palette: (f32, Curve),
    pub ripple: bool,
    /// things move and scale, not only fade
    pub spatial: bool,
}

fn motion(a: &Value) -> Motion {
    let style = a["motionStyle"].as_str().unwrap_or("expressive");
    let speed = a["animSpeed"].as_f64().unwrap_or(1.0) as f32;
    let factor = match style {
        "snappy" => 0.7,
        "minimal" => 0.85,
        _ => 1.0,
    };
    let ms = |role: &str, default: f32| {
        let v = a["motionDurations"][role].as_f64().map_or(default, |v| (v as f32).clamp(0.0, 3000.0));
        if speed > 0.0 { v * factor / speed } else { 0.0 }
    };
    let k = a["springStrength"].as_f64().unwrap_or(0.65).clamp(0.0, 1.0) as f32;
    let decel = if style == "snappy" { [0.12, 0.45, 0.18, 1.0] } else { [0.24, 0.08, 0.24, 1.0] };
    let accel = if style == "snappy" { [0.3, 0.0, 0.8, 0.15] } else { [0.36, 0.0, 0.62, 1.0] };
    let standard = if style == "snappy" { [0.2, 0.0, 0.0, 1.0] } else { [0.3, 0.0, 0.2, 1.0] };
    let spring = match style {
        "snappy" => [0.1, 0.6, 0.2, 1.0],
        "smooth" | "minimal" => decel,
        _ => [0.24, 0.2, 0.2, 1.0 + 0.28 * k],
    };
    let spatial = style != "minimal" && speed > 0.0;
    Motion {
        color: (ms("color", 180.0), standard),
        fade: (ms("fade", 150.0), standard),
        enter: (ms("enter", 320.0), decel),
        exit: (ms("exit", 180.0), accel),
        shift: (ms("move", 240.0), decel),
        spring: (ms("move", 240.0), spring),
        caret: (ms("feedback", 120.0) * 0.75, decel),
        palette: (ms("palette", 650.0), standard),
        ripple: spatial && a["ripple"] != false,
        spatial,
    }
}

impl Theme {
    /// The colors part of the way to another theme, for cross-fades.
    pub fn blend(&self, to: &Theme, t: f32) -> Theme {
        let m = |a: Rgb, b: Rgb| mix(a, b, t);
        Theme {
            bg: m(self.bg, to.bg),
            surface: m(self.surface, to.surface),
            high: m(self.high, to.high),
            highest: m(self.highest, to.highest),
            border: m(self.border, to.border),
            fg: m(self.fg, to.fg),
            dim: m(self.dim, to.dim),
            accent: m(self.accent, to.accent),
            on_accent: m(self.on_accent, to.on_accent),
            accent2: m(self.accent2, to.accent2),
            red: m(self.red, to.red),
            green: m(self.green, to.green),
            yellow: m(self.yellow, to.yellow),
            accent3: m(self.accent3, to.accent3),
            ..to.clone()
        }
    }
}

/// Flamenco's own look, so the editor is right without the shell too.
const NOIR: &str = r##"{
  "dark": {"bg":"#08080d","surface":"#0f0e16","surfaceHigh":"#181621","surfaceHighest":"#242132",
    "text":"#f0effa","textDim":"#aaa5bd","accent":"#897bff","border":"#302b42","onAccent":"#130f2f","accent2":"#c0b5ff","accent3":"#a18cff",
    "error":"#ff6b6b","warning":"#e5b567","success":"#8fd19e"},
  "light": {"bg":"#f5f3ff","surface":"#fbfaff","surfaceHigh":"#eeecf8","surfaceHighest":"#e4e1f1",
    "text":"#191625","textDim":"#625d74","accent":"#6252d8","border":"#d0cce2","onAccent":"#ffffff","accent2":"#8070df","accent3":"#6556b5",
    "error":"#c62828","warning":"#a66f00","success":"#2e7d4f"}
}"##;

/// The desktop asks apps to be light. Flamenco Shell's own settings come first.
static LIGHT: AtomicBool = AtomicBool::new(false);

/// True if that changes how things look.
pub fn prefer_light(on: bool) -> bool {
    LIGHT.swap(on, Relaxed) != on && shell_settings().is_none()
}

pub fn load() -> Theme {
    let shell = shell_settings();
    let look = shell.as_ref().map(|s| &s["appearance"]).filter(|a| a.is_object());
    let mut schemes = shell_schemes().unwrap_or_else(|| Value::Object(Map::new()));
    if let Some(name) = look.and_then(|l| l["palette"].as_str()) {
        let own = match name {
            "wallpaper" => shell.as_ref().and_then(|s| s["wallpaper"]["current"].as_str()).and_then(from_wallpaper),
            n => n.strip_prefix("x-").and_then(saved_palette),
        };
        if let Some(p) = own {
            schemes[name] = p;
        }
    }
    let light = shell.is_none() && LIGHT.load(Relaxed);
    let mut t = resolve(Some(&schemes), look, light);
    if let Some(g) = shell.as_ref().map(|s| &s["general"]) {
        t.h24 = g["use24h"].as_bool().unwrap_or(true);
        t.terminal = g["terminal"].as_str().unwrap_or("").to_owned();
    }
    t
}

fn resolve(schemes: Option<&Value>, shell: Option<&Value>, light: bool) -> Theme {
    let get = |key: &str| shell.and_then(|s| s[key].as_str()).unwrap_or("");
    let name = Some(get("palette")).filter(|p| !p.is_empty()).unwrap_or("noir");
    let dark = get("mode") != "light" && !light;
    let mode = if dark { "dark" } else { "light" };
    let noir: Value = serde_json::from_str(NOIR).expect("built-in palette");
    let roles = schemes.map(|s| &s[name][mode]).filter(|r| r.is_object()).unwrap_or(&noir[mode]);
    let role = |r: &str| {
        roles[r].as_str().and_then(hex).or_else(|| noir[mode][r].as_str().and_then(hex)).unwrap_or([255, 0, 255])
    };

    let bg = role("bg");
    let accent = hex(get("accentOverride")).unwrap_or_else(|| role("accent"));
    let (mut fg, mut dim, mut border) = (role("text"), role("textDim"), role("border"));
    // the shell lets you keep its text color out of apps
    if shell.is_some_and(|s| s["textColorApps"].as_bool().unwrap_or(true)) {
        let own = if get("textColor") == "accent" { Some(accent) } else { hex(get("textColor")) };
        if let Some(c) = own {
            fg = c;
            dim = mix(c, bg, 0.38);
        }
    }
    if shell.is_some_and(|s| s["highContrast"] == true) {
        fg = if dark { [255; 3] } else { [0; 3] };
        dim = mix(fg, bg, 0.18);
        border = mix(fg, bg, 0.45);
    }
    let look = shell.cloned().unwrap_or(Value::Null);
    let font = |key: &str, default: &str| {
        look[key].as_str().filter(|s| !s.is_empty()).unwrap_or(default).to_owned()
    };
    let number = |key: &str, default: f32| look[key].as_f64().map_or(default, |v| v as f32);
    // an accent the user picked has no matching "on" color: take whichever reads better
    let on_accent = if get("accentOverride").is_empty() || accent == role("accent") {
        role("onAccent")
    } else if luma(accent) > 0.45 {
        mix(accent, [0; 3], 0.85)
    } else {
        [255; 3]
    };
    Theme {
        dark,
        bg,
        surface: role("surface"),
        high: role("surfaceHigh"),
        highest: role("surfaceHighest"),
        border,
        fg,
        dim,
        accent,
        on_accent,
        accent2: role("accent2"),
        accent3: role("accent3"),
        red: role("error"),
        green: role("success"),
        yellow: role("warning"),
        ui_font: font("fontFamily", "Google Sans Flex"),
        mono_font: font("monoFamily", "Google Sans Code"),
        round: number("roundness", 1.0).clamp(0.0, 3.0),
        filled_icons: get("iconStyle") != "outlined",
        icon_weight: number("iconWeight", 500.0).clamp(100.0, 700.0) as u16,
        hover_zoom: look["hoverZoom"] != false,
        shadows: look["shadows"] != false,
        zoom: Some(number("uiScale", 1.0)).filter(|z| *z > 0.0).unwrap_or(1.0).clamp(0.5, 3.0),
        h24: true,
        terminal: String::new(),
        motion: motion(&look),
    }
}

fn luma(c: Rgb) -> f32 {
    (0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * c[2] as f32) / 255.0
}

fn settings_file() -> PathBuf {
    loc::config_home().join("flamenco/settings.json")
}

/// Changes whenever the shell's settings do.
pub fn stamp() -> Option<std::time::SystemTime> {
    std::fs::metadata(settings_file()).ok()?.modified().ok()
}

fn shell_settings() -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(settings_file()).ok()?).ok()
}

/// The installed shell's palettes, so new ones work without a new version of Files.
fn shell_schemes() -> Option<Value> {
    [
        std::env::var_os("FLAMENCO_SHELL_DIR").map(PathBuf::from),
        Some(loc::home().join(".local/share/flamenco-shell/shell")),
        Some("/usr/share/flamenco-shell/shell".into()),
    ]
    .into_iter()
    .flatten()
    .find_map(|d| std::fs::read_to_string(d.join("Commons/Palettes.qml")).ok())
    .and_then(|t| parse_schemes(&t))
}

/// One saved in the shell with Get themes → Palettes: { name, dark, light }
fn saved_palette(id: &str) -> Option<Value> {
    if id.contains('/') {
        return None;
    }
    let file = loc::config_home().join("flamenco/palettes").join(format!("{id}.json"));
    serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()
}

/// Colors from the wallpaper, made by matugen as the shell does. Takes a moment.
fn from_wallpaper(image: &str) -> Option<Value> {
    let run = |extra: &[&str]| {
        let out = Command::new("matugen")
            .args(["image", image, "--json", "hex", "--dry-run"])
            .args(extra)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        serde_json::from_slice::<Value>(&out.stdout).ok()
    };
    // matugen 3 has to be told which source color to take; 2 doesn't know the option
    let made = run(&["--source-color-index", "0"]).or_else(|| run(&[]))?;
    from_matugen(&made["colors"])
}

/// Version 2 has colors.dark.primary, later ones colors.primary.dark, as text or { color }.
fn from_matugen(colors: &Value) -> Option<Value> {
    let mut out = Map::new();
    for mode in ["dark", "light"] {
        let pick = |v: &Value| v.as_str().or_else(|| v["color"].as_str()).map(str::to_owned);
        let mut roles = Map::new();
        for (ours, theirs) in [
            ("bg", "surface"), ("surface", "surface_container"), ("surfaceHigh", "surface_container_high"),
            ("surfaceHighest", "surface_container_highest"), ("border", "outline_variant"), ("text", "on_surface"),
            ("textDim", "on_surface_variant"), ("accent", "primary"), ("onAccent", "on_primary"),
            ("accent2", "secondary"), ("accent3", "tertiary"), ("error", "error"), ("warning", "tertiary"),
        ] {
            let c = &colors[theirs];
            if let Some(v) = pick(&colors[mode][theirs]).or_else(|| pick(&c[mode])).or_else(|| pick(&c["default"])) {
                roles.insert(ours.into(), Value::String(v));
            }
        }
        roles.get("accent")?;
        out.insert(mode.into(), Value::Object(roles));
    }
    Some(Value::Object(out))
}

/// The object literal in `property var schemes: ({ … })`: nested objects of strings,
/// with bare or quoted keys and `//` comments. Anything else gives None.
fn parse_schemes(qml: &str) -> Option<Value> {
    let (_, rest) = qml.split_once("property var schemes:")?;
    let s = &rest[rest.find('{')?..];
    parse_object(s.as_bytes(), &mut 0, 0)
}

fn skip(s: &[u8], i: &mut usize) {
    while let Some(c) = s.get(*i) {
        if s[*i..].starts_with(b"//") {
            while s.get(*i).is_some_and(|c| *c != b'\n') {
                *i += 1;
            }
        } else if c.is_ascii_whitespace() || *c == b',' {
            *i += 1;
        } else {
            break;
        }
    }
}

fn parse_word(s: &[u8], i: &mut usize) -> Option<String> {
    let quoted = s.get(*i) == Some(&b'"');
    *i += quoted as usize;
    let start = *i;
    while s.get(*i).is_some_and(|c| if quoted { *c != b'"' } else { c.is_ascii_alphanumeric() || *c == b'_' }) {
        *i += 1;
    }
    let word = std::str::from_utf8(&s[start..*i]).ok()?.to_owned();
    *i += quoted as usize;
    (quoted || !word.is_empty()).then_some(word)
}

fn parse_object(s: &[u8], i: &mut usize, depth: u8) -> Option<Value> {
    if depth > 4 || s.get(*i) != Some(&b'{') {
        return None;
    }
    *i += 1;
    let mut out = Map::new();
    loop {
        skip(s, i);
        if *s.get(*i)? == b'}' {
            *i += 1;
            return Some(Value::Object(out));
        }
        let key = parse_word(s, i)?;
        skip(s, i);
        if *s.get(*i)? != b':' {
            return None;
        }
        *i += 1;
        skip(s, i);
        let value = if *s.get(*i)? == b'{' { parse_object(s, i, depth + 1)? } else { Value::String(parse_word(s, i)?) };
        out.insert(key, value);
    }
}

fn hex(s: &str) -> Option<Rgb> {
    let h = s.strip_prefix('#').filter(|h| h.len() == 6 && h.is_ascii())?;
    let n = u32::from_str_radix(h, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| (a[i] as f32 * (1.0 - t) + b[i] as f32 * t).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const QML: &str = r##"readonly property var schemes: ({
        // a comment with { braces }
        rose: { dark: { bg: "#010203", accent: "#ff0000", }, light: { bg: "#ffffff" } },
        "two": { dark: { bg: "#040506" } }
    })"##;

    #[test]
    fn reads_palettes_from_qml() {
        let s = parse_schemes(QML).unwrap();
        assert_eq!(s["rose"]["dark"]["accent"], "#ff0000");
        assert_eq!(s["two"]["dark"]["bg"], "#040506");
        assert!(parse_schemes("property var schemes: ({ a: { b: ").is_none());
    }

    #[test]
    fn shell_colors_win_only_when_followed() {
        let s = parse_schemes(QML).unwrap();
        let shell = json!({"palette": "rose", "mode": "dark", "accentOverride": "#00ff00"});
        let t = resolve(Some(&s), Some(&shell), false);
        assert_eq!((t.bg, t.accent), ([1, 2, 3], [0, 255, 0]));
        assert_eq!(resolve(Some(&s), None, false).bg, [8, 8, 13]);
    }

    #[test]
    fn unknown_palette_falls_back_to_noir() {
        let t = resolve(None, Some(&json!({"palette": "wallpaper"})), false);
        assert_eq!((t.bg, t.accent), ([8, 8, 13], [137, 123, 255]));
    }

    #[test]
    fn motion_follows_the_shell() {
        let m = motion(&json!({"motionStyle": "snappy", "animSpeed": 2}));
        assert_eq!(m.enter.0, 112.0);
        assert!(!motion(&json!({"motionStyle": "minimal"})).spatial);
        assert_eq!(motion(&json!({"animSpeed": 0})).enter.0, 0.0);
    }

    #[test]
    fn both_kinds_of_matugen() {
        let v2 = json!({"dark": {"primary": "#010101"}, "light": {"primary": "#020202"}});
        let v3 = json!({"primary": {"dark": {"color": "#010101"}, "light": {"color": "#020202"}}});
        for v in [v2, v3] {
            let p = from_matugen(&v).unwrap();
            assert_eq!((&p["dark"]["accent"], &p["light"]["accent"]), (&json!("#010101"), &json!("#020202")));
        }
        assert!(from_matugen(&json!({})).is_none());
    }
}
