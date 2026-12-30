//! Everything Quill takes from Flamenco Shell: palette, light or dark mode, accent and
//! text overrides, fonts, roundness and motion. Without the shell, its default look.

use crate::config::Config;
use flamenco_ui::anim::{Curve, Style};
use flamenco_ui::shell::{self, Own, Palette, Wallpaper};
use serde_json::Value;

pub use flamenco_ui::color::{mix, Rgb};

/// The shell's colors, with what only Quill needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub colors: Palette,
    pub blue: Rgb,
    pub cyan: Rgb,
    /// the accent, light enough to read as text
    pub keyword: Rgb,
    pub ui_font: String,
    pub mono_font: String,
    /// 1.0 is the shell's default roundness
    pub round: f32,
    pub motion: Motion,
}

impl std::ops::Deref for Theme {
    type Target = Palette;
    fn deref(&self) -> &Palette {
        &self.colors
    }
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
    let style = Style::named(a["motionStyle"].as_str().unwrap_or(""));
    let speed = a["animSpeed"].as_f64().unwrap_or(1.0) as f32;
    let ms = |role: &str, default: f32| {
        let v = a["motionDurations"][role].as_f64().map_or(default, |v| (v as f32).clamp(0.0, 3000.0));
        if speed > 0.0 { v * style.pace() / speed } else { 0.0 }
    };
    let k = a["springStrength"].as_f64().unwrap_or(0.65).clamp(0.0, 1.0) as f32;
    let (standard, decel, accel, spring) = (style.standard(), style.decel(), style.accel(), style.spring(k));
    let spatial = style != Style::Minimal && speed > 0.0;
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
        Theme {
            colors: self.colors.toward(&to.colors, t),
            blue: mix(self.blue, to.blue, t),
            cyan: mix(self.cyan, to.cyan, t),
            keyword: mix(self.keyword, to.keyword, t),
            ..to.clone()
        }
    }
}

/// The shell's look, language and terminal.
#[derive(Default)]
pub struct Source {
    shell: shell::Source,
    catalog: Value,
    language: String,
    /// the shell's default terminal, as a command
    terminal: String,
}

impl Source {
    pub fn tr<'a>(&'a self, key: &'a str) -> &'a str {
        self.catalog[key].as_str().filter(|s| !s.is_empty()).unwrap_or(key)
    }

    /// Fill in the {} of a translated text.
    pub fn fill(&self, key: &str, parts: &[&str]) -> String {
        let mut out = String::new();
        let mut parts = parts.iter();
        for (i, piece) in self.tr(key).split("{}").enumerate() {
            if i > 0 {
                out += parts.next().unwrap_or(&"");
            }
            out += piece;
        }
        out
    }

    /// The terminal chosen in the shell's settings, or Vesper.
    pub fn terminal(&self) -> Option<std::process::Command> {
        [self.terminal.as_str(), "vesper"].into_iter().find_map(|t| {
            let mut words = t.split_whitespace();
            let program = words.next().filter(|p| crate::system::has(p))?;
            let mut c = std::process::Command::new(program);
            c.args(words);
            Some(c)
        })
    }

    /// Every palette there is, by the name it has in the settings.
    pub fn palettes(&self) -> Vec<String> {
        shell::palettes().into_iter().map(|p| p.0).collect()
    }

    pub fn changed(&self) -> bool {
        self.shell.changed()
    }

    pub fn load(&mut self, config: &Config, post: &crate::ui::Post) -> Theme {
        let own = Own { follow: config.theme.follow_shell, palette: &config.theme.palette, mode: &config.theme.mode };
        let post = post.clone();
        let colors = self.shell.load(own, move |w| drop(post.send(crate::ui::Event::Wallpaper(w))));
        let general = &self.shell.settings()["general"];
        self.terminal = general["terminal"].as_str().unwrap_or("").to_owned();
        let lang = std::env::var("LANG").unwrap_or_default();
        let code = general["language"].as_str().filter(|s| !s.is_empty()).unwrap_or(&lang);
        let code = code.split(['.', '_', '@', '-']).next().unwrap_or("").to_ascii_lowercase();
        self.speak(code);
        dress(colors, self.shell.appearance().filter(|_| own.follow))
    }

    fn speak(&mut self, code: String) {
        if code == self.language {
            return;
        }
        self.catalog = if code != "en" && !code.is_empty() && code.bytes().all(|b| b.is_ascii_lowercase()) {
            shell::dirs().find_map(|d| shell::read_json(&d.join(format!("assets/i18n/{code}.json")))).unwrap_or_default()
        } else {
            Value::Null
        };
        if code == "es" {
            let mut extra: Value = serde_json::from_str(include_str!("../data/i18n/es.json")).expect("Spanish translations");
            // the same word can mean something else here, so ours go first
            if let Some(shell) = self.catalog.as_object() {
                for (key, value) in shell {
                    if extra.get(key).is_none() {
                        extra[key] = value.clone();
                    }
                }
            }
            self.catalog = extra;
        }
        self.language = code;
    }

    pub fn accept(&mut self, new: Wallpaper) -> bool {
        self.shell.accept(new)
    }
}

/// `shell` is the "appearance" part of the shell's settings, if it's followed.
fn dress(mut colors: Palette, shell: Option<&Value>) -> Theme {
    let (mut blue, mut cyan) = (colors.ansi[4], colors.ansi[6]);
    if shell.is_some_and(|s| s["highContrast"] == true) {
        // syntax colors are text too, so they get the same treatment
        let ink = if colors.dark { [255; 3] } else { [0; 3] };
        for c in [&mut colors.accent, &mut colors.accent2, &mut colors.error, &mut colors.success, &mut colors.warning, &mut blue, &mut cyan] {
            *c = mix(*c, ink, 0.55);
        }
        colors.on_accent = colors.bg;
    }
    let look = shell.unwrap_or(&Value::Null);
    let font = |key: &str, default: &str| look[key].as_str().filter(|s| !s.is_empty()).unwrap_or(default).to_owned();
    Theme {
        blue,
        cyan,
        keyword: if colors.dark { mix(colors.accent, [255; 3], 0.25) } else { colors.accent },
        ui_font: font("fontFamily", "Google Sans Flex"),
        mono_font: font("monoFamily", "Google Sans Code"),
        round: (look["roundness"].as_f64().unwrap_or(1.0) as f32).clamp(0.0, 2.0),
        motion: motion(look),
        colors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn high_contrast_separates_text_and_background() {
        for mode in ["dark","light"] {
            let shell = json!({"highContrast": true, "mode": mode});
            let own = Own { follow: true, palette: "noir", mode: "dark" };
            let theme = dress(Palette::resolve(own, None, Some(&shell)), Some(&shell));
            assert_eq!(theme.fg, [if mode == "dark" { 255 } else { 0 }; 3]);
            assert!(theme.bg[0].abs_diff(theme.border[0]) > 110);
            assert!(theme.bg[0].abs_diff(theme.accent[0]) > 128);
        }
    }

    #[test]
    fn catalog_falls_back_to_english() {
        let source = Source { catalog: json!({"Open": "Abrir", "Print": ""}), ..Default::default() };
        assert_eq!(source.tr("Open"), "Abrir");
        assert_eq!(source.tr("Print"), "Print");
        assert_eq!(source.tr("Settings"), "Settings");
    }

    #[test]
    fn fills_in_names() {
        let source = Source { catalog: json!({"{} of {}": "{} de {}"}), ..Default::default() };
        assert_eq!(source.fill("{} of {}", &["1", "a{}b"]), "1 de a{}b");
    }

    /// Every text the program says has to be in the Spanish catalog, also when it's new.
    #[test]
    fn spanish_is_complete() {
        let es: Value = serde_json::from_str(include_str!("../data/i18n/es.json")).unwrap();
        let mut missing: Vec<String> = Vec::new();
        let mut want = |s: &str| {
            let text = s.replace("\\\"", "\"");
            if text.chars().any(char::is_alphabetic) && es[text.as_str()].as_str().is_none_or(str::is_empty) && !missing.contains(&text) {
                missing.push(text);
            }
        };
        let calls = regex::Regex::new(r#"(?:say|say_with|tr|fill|translated|item|check|head|text_button|Some)\((?:r, [^;]*?, )?"((?:[^"\\]|\\.)*)""#).unwrap();
        let sources = [include_str!("ui.rs"), include_str!("view.rs"), include_str!("menu.rs"), include_str!("settings.rs"), include_str!("preview.rs"), include_str!("access.rs")];
        for s in sources {
            let own = s.split("\n#[cfg(test)]").next().unwrap();
            for m in calls.captures_iter(own).filter(|m| !m[0].starts_with("Some")) {
                want(&m[1]);
            }
        }
        for (group, keys) in crate::menu::KEYS {
            want(group);
            keys.iter().for_each(|k| want(k.0));
        }
        crate::settings::labels().for_each(|l| want(l.1));
        crate::settings::texts().iter().for_each(|t| want(t));
        crate::ui::SWITCHES.iter().for_each(|t| want(t));
        // what's drawn is found by its looks: a capital first
        let drawn = regex::Regex::new(r#""([A-Z][^"\\]*)""#).unwrap();
        for s in [include_str!("view.rs"), include_str!("access.rs")] {
            let own = s.split("\n#[cfg(test)]").next().unwrap();
            for m in drawn.captures_iter(own).filter(|m| !["Quill", "LF", "CRLF", "A4"].contains(&&m[1]) && !m[1].starts_with("Ctrl ") && !m[1][1..].bytes().all(|b| b.is_ascii_digit())) {
                want(&m[1]);
            }
        }
        assert!(missing.is_empty(), "{missing:#?}");
    }

    #[test]
    fn motion_follows_the_shell() {
        let m = motion(&json!({"motionStyle": "snappy", "animSpeed": 2}));
        assert_eq!(m.enter.0, 112.0);
        assert!(!motion(&json!({"motionStyle": "minimal"})).spatial);
        assert_eq!(motion(&json!({"animSpeed": 0})).enter.0, 0.0);
    }

}
