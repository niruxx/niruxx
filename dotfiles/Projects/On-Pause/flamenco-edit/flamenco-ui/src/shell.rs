//! What Flamenco Shell looks like now: its settings, palettes, and colors from the wallpaper.

use crate::color::{from_hls, hex, mix, readable_on, to_hls, Rgb};
use crate::paths::{config_home, has, home, xdg};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub bg: Rgb,
    pub fg: Rgb,
    pub dim: Rgb,
    pub accent: Rgb,
    pub on_accent: Rgb,
    /// lavender in the default palette
    pub accent2: Rgb,
    pub surface: Rgb,
    pub surface_high: Rgb,
    pub surface_highest: Rgb,
    pub border: Rgb,
    pub success: Rgb,
    pub warning: Rgb,
    pub error: Rgb,
    /// The 16 colors `flamenco` gives terminals (ansi_palette in bin/flamenco)
    pub ansi: [Rgb; 16],
}

/// Flamenco's own look, so the apps are right without the shell too.
const NOIR: &str = r##"{
  "dark": {"bg":"#08080d","surface":"#0f0e16","surfaceHigh":"#181621","surfaceHighest":"#242132","border":"#302b42",
    "text":"#f0effa","textDim":"#aaa5bd","accent":"#897bff","onAccent":"#130f2f","accent2":"#c0b5ff",
    "error":"#ff6b6b","warning":"#e5b567","success":"#8fd19e"},
  "light": {"bg":"#f5f3ff","surface":"#fbfaff","surfaceHigh":"#eeecf8","surfaceHighest":"#e4e1f1","border":"#d0cce2",
    "text":"#191625","textDim":"#625d74","accent":"#6252d8","onAccent":"#ffffff","accent2":"#8070df",
    "error":"#c62828","warning":"#a66f00","success":"#2e7d4f"}
}"##;

/// The colors an app's own settings ask for.
#[derive(Clone, Copy)]
pub struct Own<'a> {
    /// use the shell's instead, when it's there
    pub follow: bool,
    pub palette: &'a str,
    pub mode: &'a str,
}

impl Palette {
    /// `shell` is the "appearance" part of the shell's settings, if it's followed.
    pub fn resolve(own: Own, schemes: Option<&Value>, shell: Option<&Value>) -> Self {
        let get = |key: &str| shell.and_then(|s| s[key].as_str()).unwrap_or("");
        let (name, dark) = match shell {
            Some(s) => (s["palette"].as_str().unwrap_or("noir"), get("mode") != "light"),
            None => (own.palette, own.mode != "light"),
        };
        let mode = if dark { "dark" } else { "light" };
        let noir: Value = serde_json::from_str(NOIR).expect("built-in palette");
        // the shell shows its first palette while it doesn't have the chosen one
        let names = [name, if shell.is_some() { "flamenco" } else { "" }];
        let roles = schemes.and_then(|s| names.into_iter().map(|n| &s[n][mode]).find(|r| r.is_object())).unwrap_or(&noir[mode]);
        let role =
            |r: &str| roles[r].as_str().and_then(hex).or_else(|| noir[mode][r].as_str().and_then(hex)).unwrap_or([255, 0, 255]);

        let bg = role("bg");
        // an accent the user picked has no matching "on" color
        let own_accent = hex(get("accentOverride")).filter(|c| *c != role("accent"));
        let accent = own_accent.unwrap_or_else(|| role("accent"));
        let on_accent = own_accent.map_or_else(|| role("onAccent"), readable_on);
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

        let (ah, _, asat) = to_hls(accent);
        let (sat, light) = (asat.clamp(0.45, 0.8), if dark { 0.68 } else { 0.40 });
        let hue = |deg: f32| {
            let d = (ah * 360.0 - deg + 540.0).rem_euclid(360.0) - 180.0;
            from_hls((deg + d * 0.15).rem_euclid(360.0) / 360.0, light, sat)
        };
        let (error, success, warning) = (role("error"), role("success"), role("warning"));
        let mut ansi = [[0; 3]; 16];
        ansi[0] = if dark { role("surfaceHigh") } else { fg };
        ansi[1..7].copy_from_slice(&[error, success, warning, hue(215.0), hue(300.0), hue(185.0)]);
        ansi[7] = if dark { mix(fg, bg, 0.2) } else { role("surfaceHighest") };
        ansi[8] = dim;
        for i in 1..7 {
            ansi[8 + i] = mix(ansi[i], if dark { [255; 3] } else { [0; 3] }, 0.18);
        }
        ansi[15] = if dark { fg } else { role("surface") };
        Self {
            dark,
            bg,
            fg,
            dim,
            accent,
            on_accent,
            accent2: role("accent2"),
            surface: role("surface"),
            surface_high: role("surfaceHigh"),
            surface_highest: role("surfaceHighest"),
            border,
            success,
            warning,
            error,
            ansi,
        }
    }

    /// Part of the way from these colors to others, for cross-fades.
    pub fn toward(&self, to: &Self, k: f32) -> Self {
        let m = |f: fn(&Self) -> Rgb| mix(f(self), f(to), k);
        Self {
            dark: to.dark,
            bg: m(|t| t.bg),
            fg: m(|t| t.fg),
            dim: m(|t| t.dim),
            accent: m(|t| t.accent),
            on_accent: m(|t| t.on_accent),
            accent2: m(|t| t.accent2),
            surface: m(|t| t.surface),
            surface_high: m(|t| t.surface_high),
            surface_highest: m(|t| t.surface_highest),
            border: m(|t| t.border),
            success: m(|t| t.success),
            warning: m(|t| t.warning),
            error: m(|t| t.error),
            ansi: std::array::from_fn(|i| mix(self.ansi[i], to.ansi[i], k)),
        }
    }
}

/// Colors worked out from a wallpaper.
pub struct Wallpaper {
    path: PathBuf,
    time: SystemTime,
    colors: Value,
}

/// The shell's settings, and the one palette file or wallpaper they ask for.
#[derive(Default)]
pub struct Source {
    settings: Value,
    read: Option<SystemTime>,
    file: Option<PathBuf>,
    modified: Option<SystemTime>,
    wallpaper: bool,
    colors: Option<Value>,
}

impl Source {
    /// All the shell's settings, as last loaded.
    pub fn settings(&self) -> &Value {
        &self.settings
    }

    /// The "appearance" part, if there is one.
    pub fn appearance(&self) -> Option<&Value> {
        self.settings.get("appearance").filter(|a| a.is_object())
    }

    /// Whether any of the files changed since.
    pub fn changed(&self) -> bool {
        self.read != modified(&folder().join("settings.json")) || self.modified != self.file.as_deref().and_then(modified)
    }

    /// Read it all again. Colors from a new wallpaper take a while: `ready` gets them, on
    /// another thread, to pass to `accept` before loading once more.
    pub fn load(&mut self, own: Own, ready: impl FnOnce(Wallpaper) + Send + 'static) -> Palette {
        let settings = folder().join("settings.json");
        self.read = modified(&settings);
        self.settings = read_json(&settings).unwrap_or_default();
        let shell = self.appearance().filter(|_| own.follow).cloned();
        let name = shell.as_ref().map_or(own.palette, |a| a["palette"].as_str().unwrap_or("noir")).to_owned();
        let wallpaper = name == "wallpaper";
        let file = if wallpaper {
            self.settings["wallpaper"]["current"].as_str().filter(|p| !p.is_empty()).and_then(wallpaper_path)
        } else {
            name.strip_prefix("x-").filter(|id| !id.contains('/')).map(|id| folder().join("palettes").join(format!("{id}.json")))
        };
        let stamp = file.as_deref().and_then(modified);
        if self.file != file || self.modified != stamp || self.wallpaper != wallpaper {
            (self.file, self.modified, self.wallpaper, self.colors) = (file, stamp, wallpaper, None);
            if let (Some(path), Some(time)) = (self.file.clone(), stamp) {
                if wallpaper {
                    self.colors = kept(&path, time);
                    if self.colors.is_none() && has("matugen") {
                        std::thread::spawn(move || {
                            if let Some(colors) = generate(&path) {
                                keep(&path, time, &colors);
                                ready(Wallpaper { path, time, colors });
                            }
                        });
                    }
                } else {
                    self.colors = read_json(&path);
                }
            }
        }
        let mut schemes = schemes().unwrap_or_else(|| Value::Object(Map::new()));
        if let Some(colors) = &self.colors {
            schemes[name.as_str()] = colors.clone();
        }
        Palette::resolve(own, Some(&schemes), shell.as_ref())
    }

    /// Take these colors, unless there's another wallpaper by now.
    pub fn accept(&mut self, new: Wallpaper) -> bool {
        if !self.wallpaper || self.file.as_ref() != Some(&new.path) || self.modified != Some(new.time) {
            return false;
        }
        self.colors = Some(new.colors);
        true
    }
}

/// Where Flamenco Shell keeps its settings
pub fn folder() -> PathBuf {
    config_home().join("flamenco")
}

/// Where the shell itself may be installed
pub fn dirs() -> impl Iterator<Item = PathBuf> {
    let own = std::env::var_os("FLAMENCO_SHELL_DIR").map(PathBuf::from);
    own.into_iter().chain([home().join(".local/share/flamenco-shell/shell"), "/usr/share/flamenco-shell/shell".into()])
}

/// The installed shell's palettes, so new ones work without a new version of the apps.
fn schemes() -> Option<Value> {
    dirs().find_map(|d| std::fs::read_to_string(d.join("Commons/Palettes.qml")).ok()).and_then(|t| parse_schemes(&t))
}

/// Every palette there is to choose from: its id and what people call it.
pub fn palettes() -> Vec<(String, String)> {
    let mut all = schemes().unwrap_or_else(|| Value::Object(Map::new()));
    for file in std::fs::read_dir(folder().join("palettes")).into_iter().flatten().flatten() {
        let path = file.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        if let (Some(id), Some(scheme)) = (path.file_stem().and_then(|s| s.to_str()), read_json(&path).filter(Value::is_object)) {
            all[format!("x-{id}")] = scheme;
        }
    }
    if has("matugen") {
        all["wallpaper"] = json!({});
    }
    names(&all)
}

fn names(schemes: &Value) -> Vec<(String, String)> {
    let label = |id: &str, scheme: &Value| match id {
        // the names Flamenco's own settings use
        "flamenco" => "Material Design".into(),
        "glass" => "Liquid Glass".into(),
        "y2k" => "Y2K".into(),
        "aero" => "Frutiger Aero".into(),
        "rosepine" => "Rosé Pine".into(),
        "tokyonight" => "Tokyo Night".into(),
        "onedark" => "One Dark".into(),
        "wallpaper" => "From wallpaper".into(),
        _ => scheme["name"].as_str().map_or_else(
            || {
                let mut c = id.chars();
                c.next().map_or_else(String::new, |first| first.to_uppercase().chain(c).collect())
            },
            Into::into,
        ),
    };
    let mut all: Vec<_> = schemes
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, _)| !id.is_empty() && *id != "noir")
        .map(|(id, scheme)| (id.clone(), label(id, scheme)))
        .collect();
    all.sort_by_key(|(_, label)| label.to_lowercase());
    all.insert(0, ("noir".into(), "Flamenco".into()));
    all
}

fn modified(path: &Path) -> Option<SystemTime> {
    path.metadata().ok().filter(|m| m.is_file())?.modified().ok()
}

pub fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

// ── Colors from the wallpaper ──

fn wallpaper_path(name: &str) -> Option<PathBuf> {
    use std::io::Write;
    let path = name.strip_prefix("~/").map_or_else(|| PathBuf::from(name), |p| home().join(p));
    // Flamenco names live wallpaper posters by the MD5 of the expanded filename.
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    if matches!(ext.as_str(), "mp4" | "webm" | "mkv" | "mov" | "m4v" | "avi") {
        let mut child = Command::new("md5sum").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().ok()?;
        child.stdin.take()?.write_all(path.as_os_str().as_encoded_bytes()).ok()?;
        let out = child.wait_with_output().ok()?;
        let hash = std::str::from_utf8(&out.stdout).ok()?.get(..32)?;
        return Some(xdg("XDG_CACHE_HOME", ".cache").join(format!("flamenco/live/{hash}.jpg")));
    }
    Some(path)
}

/// The last wallpaper's colors, for the apps to share.
fn cache() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache").join("flamenco-ui/wallpaper.json")
}

fn cache_key(path: &Path, time: SystemTime) -> Value {
    json!([path.to_string_lossy(), time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)])
}

fn kept(path: &Path, time: SystemTime) -> Option<Value> {
    let mut kept = read_json(&cache())?;
    (kept["for"] == cache_key(path, time)).then(|| kept["colors"].take()).filter(Value::is_object)
}

fn keep(path: &Path, time: SystemTime, colors: &Value) {
    // another app may be reading it: put it there in one go
    let (file, new) = (cache(), cache().with_extension(format!("{}.new", std::process::id())));
    let _ = std::fs::create_dir_all(file.parent().unwrap_or(Path::new("/")));
    if std::fs::write(&new, json!({"for": cache_key(path, time), "colors": colors}).to_string()).is_ok() {
        let _ = std::fs::rename(new, file);
    }
}

fn generate(image: &Path) -> Option<Value> {
    for extra in [&["--source-color-index", "0"][..], &[]] {
        let mut c = Command::new("matugen");
        c.arg("image").arg(image).args(["--json", "hex", "--dry-run"]).args(extra);
        let out = c.stdin(Stdio::null()).output().ok()?;
        if out.status.success() {
            let json: Value = serde_json::from_slice(&out.stdout).ok()?;
            return wallpaper_colors(&json["colors"]);
        }
    }
    None
}

// Match ColorGen.qml, including both matugen 2 and 3 response layouts.
fn wallpaper_colors(colors: &Value) -> Option<Value> {
    const ROLES: [(&str, &str); 13] = [
        ("bg", "surface"),
        ("surface", "surface_container"),
        ("surfaceHigh", "surface_container_high"),
        ("surfaceHighest", "surface_container_highest"),
        ("border", "outline_variant"),
        ("text", "on_surface"),
        ("textDim", "on_surface_variant"),
        ("accent", "primary"),
        ("onAccent", "on_primary"),
        ("accent2", "secondary"),
        ("accent3", "tertiary"),
        ("error", "error"),
        ("warning", "tertiary"),
    ];
    let mut scheme = Value::Null;
    for mode in ["dark", "light"] {
        for (key, role) in ROLES {
            let v = [&colors[mode][role], &colors[role][mode], &colors[role]["default"]].into_iter().find(|v| !v.is_null());
            if let Some(s) = v.and_then(|v| v.as_str().or_else(|| v["color"].as_str())).filter(|s| hex(s).is_some()) {
                scheme[mode][key] = Value::String(s.to_owned());
            }
        }
        scheme[mode]["accent"].as_str()?;
    }
    Some(scheme)
}

// ── Palettes.qml ──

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
    while s.get(*i).is_some_and(|c| {
        if quoted {
            *c != b'"'
        } else {
            c.is_ascii_alphanumeric() || *c == b'_'
        }
    }) {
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
        let value = if *s.get(*i)? == b'{' {
            parse_object(s, i, depth + 1)?
        } else {
            Value::String(parse_word(s, i)?)
        };
        out.insert(key, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: Own = Own { follow: true, palette: "noir", mode: "dark" };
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
        let t = Palette::resolve(OWN, Some(&s), Some(&shell));
        assert_eq!((t.bg, t.accent, t.on_accent), ([1, 2, 3], [0, 255, 0], [0; 3]));
        assert_eq!(Palette::resolve(OWN, Some(&s), None).bg, [8, 8, 13]);
    }

    #[test]
    fn unknown_palettes_fall_back_as_in_the_shell() {
        let shell = json!({"palette": "gone"});
        let t = Palette::resolve(OWN, None, Some(&shell));
        assert_eq!((t.bg, t.accent), ([8, 8, 13], [137, 123, 255]));
        let s = json!({"flamenco": {"dark": {"bg": "#111111"}}});
        assert_eq!(Palette::resolve(OWN, Some(&s), Some(&shell)).bg, [17; 3]);
    }

    #[test]
    fn high_contrast_separates_text_and_background() {
        for (mode, ink) in [("dark", 255), ("light", 0)] {
            let t = Palette::resolve(OWN, None, Some(&json!({"highContrast": true, "mode": mode})));
            assert_eq!(t.fg, [ink; 3]);
            assert!(t.bg[0].abs_diff(t.border[0]) > 110);
        }
    }

    #[test]
    fn palettes_have_names() {
        let mut s = parse_schemes(QML).unwrap();
        s["x-sea"] = json!({"name": "Deep Sea", "dark": {}});
        s["x-été"] = json!({});
        let labels: Vec<_> = names(&s).into_iter().map(|(_, l)| l).collect();
        assert_eq!(labels, ["Flamenco", "Deep Sea", "Rose", "Two", "X-été"]);
        assert_eq!(names(&Value::Null), [("noir".to_string(), "Flamenco".to_string())]);
    }

    #[test]
    fn saved_palettes_use_the_shells_id_and_mode() {
        let schemes = json!({"x-sunset": {"light": {"accent": "#aa3322"}, "dark": {"accent": "#ff5544"}}});
        let shell = json!({"palette": "x-sunset", "mode": "light"});
        assert_eq!(Palette::resolve(OWN, Some(&schemes), Some(&shell)).accent, [170, 51, 34]);
    }

    #[test]
    fn fades_end_exactly() {
        let a = Palette::resolve(OWN, None, None);
        let b = Palette::resolve(Own { mode: "light", ..OWN }, None, None);
        assert_eq!(a.toward(&b, 1.0), b);
        assert_eq!(Palette { dark: true, ..a.toward(&b, 0.0) }, a);
    }

    #[test]
    fn wallpaper_formats_and_fallbacks() {
        let modern = json!({"dark":{"primary":"#123456","surface":"#abcdef"},"light":{"primary":"#111111"}});
        let legacy = json!({"primary":{"dark":{"color":"#123456"},"light":"#111111"},"surface":{"dark":"#abcdef"}});
        let scheme = wallpaper_colors(&modern).unwrap();
        assert_eq!(Some(&scheme), wallpaper_colors(&legacy).as_ref());
        assert_eq!(scheme["dark"]["bg"], "#abcdef");
        assert_eq!(scheme["light"]["accent"], "#111111");
        assert!(wallpaper_colors(&json!({"primary":{"default":"#zzzzzz"}})).is_none());
    }

    #[test]
    fn ignores_late_wallpaper_results() {
        let now = SystemTime::now();
        let new = |path: &str, time| Wallpaper { path: path.into(), time, colors: json!({}) };
        let mut source = Source { wallpaper: true, file: Some("current".into()), modified: Some(now), ..Default::default() };
        assert!(!source.accept(new("old", now)));
        assert!(!source.accept(new("current", UNIX_EPOCH)));
        assert!(source.accept(new("current", now)));
    }
}
