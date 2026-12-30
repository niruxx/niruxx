//! What the settings card offers, and what changing each thing does.

use crate::anim::Style;
use crate::config::{quoted, Config};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    Family,
    Size,
    LineHeight,
    LetterSpacing,
    Contrast,
    Cursor,
    Blink,
    AltNumbers,
    Padding,
    Opacity,
    Scrollback,
    ConfirmClose,
    Follow,
    Palette,
    Mode,
    Style,
    Speed,
}

/// In the card's order. A line separates the groups.
pub const GROUPS: [&[Item]; 4] = [
    &[Item::Family, Item::Size, Item::LineHeight, Item::LetterSpacing, Item::Contrast, Item::Padding, Item::Opacity],
    &[Item::Follow, Item::Palette, Item::Mode],
    &[Item::Style, Item::Speed],
    &[Item::Cursor, Item::Blink, Item::Scrollback, Item::ConfirmClose, Item::AltNumbers],
];

pub fn items() -> impl Iterator<Item = Item> {
    GROUPS.into_iter().flatten().copied()
}

/// What this computer has to choose from
pub struct Choices {
    pub families: Vec<String>,
    /// Ids and names
    pub palettes: Vec<(String, String)>,
}

pub enum Value {
    Switch(bool),
    Text(String),
}

const STYLES: [(Style, &str); 4] =
    [(Style::Expressive, "expressive"), (Style::Smooth, "smooth"), (Style::Snappy, "snappy"), (Style::Minimal, "minimal")];
const SPEEDS: [f32; 7] = [0.0, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
const LINES: [usize; 8] = [0, 1_000, 2_000, 5_000, 10_000, 20_000, 50_000, 100_000];

impl Item {
    pub fn label(self) -> &'static str {
        match self {
            Item::Family => "Font",
            Item::Size => "Text size",
            Item::LineHeight => "Line height",
            Item::LetterSpacing => "Letter spacing",
            Item::Contrast => "Minimum contrast",
            Item::Cursor => "Cursor",
            Item::Blink => "Blink cursor",
            Item::AltNumbers => "Alt+1–9 switches tabs",
            Item::Padding => "Space around text",
            Item::Opacity => "Opacity",
            Item::Scrollback => "Scrollback",
            Item::ConfirmClose => "Ask before closing running programs",
            Item::Follow => "Use Flamenco Shell's colors",
            Item::Palette => "Palette",
            Item::Mode => "Mode",
            Item::Style => "Animations",
            Item::Speed => "Animation speed",
        }
    }

    /// The palette and mode are the shell's while its colors are used.
    pub fn enabled(self, c: &Config) -> bool {
        !(c.theme.follow_shell && matches!(self, Item::Palette | Item::Mode))
    }

    pub fn value(self, c: &Config, choices: &Choices) -> Value {
        Value::Text(match self {
            _ if !self.enabled(c) => "From the shell".into(),
            Item::ConfirmClose => return Value::Switch(c.terminal.confirm_close),
            Item::Follow => return Value::Switch(c.theme.follow_shell),
            Item::Family => c.font.family.clone(),
            Item::Size => format!("{} pt", c.font.size),
            Item::LineHeight => format!("{}×", c.font.line_height),
            Item::LetterSpacing => format!("{} px", c.font.letter_spacing),
            Item::Contrast => format!("{}:1", c.font.minimum_contrast),
            Item::Cursor => match c.terminal.cursor.as_str() {
                "beam" | "line" => "Line".into(),
                "underline" => "Underline".into(),
                _ => "Block".into(),
            },
            Item::Blink => return Value::Switch(c.terminal.blink),
            Item::AltNumbers => return Value::Switch(c.keys.alt_numbers),
            Item::Padding => format!("{} px", c.window.padding),
            Item::Opacity => format!("{:.0}%", c.window.opacity * 100.0),
            Item::Scrollback if c.terminal.scrollback == 0 => "Off".into(),
            Item::Scrollback => format!("{} lines", thousands(c.terminal.scrollback)),
            Item::Palette => {
                let id = &c.theme.palette;
                choices.palettes.iter().find(|p| p.0 == *id).map_or(id, |p| &p.1).clone()
            }
            Item::Mode if c.theme.mode == "light" => "Light".into(),
            Item::Mode => "Dark".into(),
            Item::Style => match c.motion.style {
                Style::Expressive => "Expressive",
                Style::Smooth => "Smooth",
                Style::Snappy => "Snappy",
                Style::Minimal => "Fades only",
            }
            .into(),
            Item::Speed if c.motion.speed == 0.0 => "Off".into(),
            Item::Speed => format!("{}×", c.motion.speed),
        })
    }

    /// One step on (1) or back (-1). A switch flips either way.
    pub fn step(self, c: &mut Config, by: i32, choices: &Choices) {
        match self {
            Item::Family => c.font.family = turn(&choices.families, |f| f == &c.font.family, by).unwrap_or(c.font.family.clone()),
            Item::Size => c.font.size = ((c.font.size * 2.0).round() / 2.0 + 0.5 * by as f32).clamp(4.0, 96.0),
            Item::LineHeight => c.font.line_height = ((c.font.line_height * 20.0).round() + by as f32).clamp(15.0, 60.0) / 20.0,
            Item::LetterSpacing => c.font.letter_spacing = (c.font.letter_spacing + by as f32).clamp(-3.0, 20.0),
            Item::Contrast => c.font.minimum_contrast = (c.font.minimum_contrast + 0.5 * by as f32).clamp(1.0, 21.0),
            Item::Cursor => {
                c.terminal.cursor = turn(&["block", "beam", "underline"], |s| *s == c.terminal.cursor, by).unwrap_or("block").into()
            }
            Item::Blink => c.terminal.blink ^= true,
            Item::AltNumbers => c.keys.alt_numbers ^= true,
            Item::Padding => c.window.padding = (c.window.padding.round() + 2.0 * by as f32).clamp(0.0, 200.0),
            Item::Opacity => c.window.opacity = ((c.window.opacity * 20.0).round() * 5.0 + 5.0 * by as f32).clamp(30.0, 100.0) / 100.0,
            Item::Scrollback => c.terminal.scrollback = next(&LINES, c.terminal.scrollback, by),
            Item::ConfirmClose => c.terminal.confirm_close ^= true,
            Item::Follow => c.theme.follow_shell ^= true,
            Item::Palette => {
                if let Some(p) = turn(&choices.palettes, |p| p.0 == c.theme.palette, by) {
                    c.theme.palette = p.0;
                }
            }
            Item::Mode => c.theme.mode = if c.theme.mode == "light" { "dark" } else { "light" }.into(),
            Item::Style => c.motion.style = turn(&STYLES, |s| s.0 == c.motion.style, by).map_or(Style::Expressive, |s| s.0),
            Item::Speed => c.motion.speed = next(&SPEEDS, c.motion.speed, by),
        }
    }

    /// Section, key and value for the settings file
    pub fn saved(self, c: &Config) -> (&'static str, &'static str, String) {
        match self {
            Item::Family => ("font", "family", quoted(&c.font.family)),
            Item::Size => ("font", "size", format!("{:?}", c.font.size)),
            Item::LineHeight => ("font", "line_height", c.font.line_height.to_string()),
            Item::LetterSpacing => ("font", "letter_spacing", c.font.letter_spacing.to_string()),
            Item::Contrast => ("font", "minimum_contrast", c.font.minimum_contrast.to_string()),
            Item::Cursor => ("terminal", "cursor", quoted(&c.terminal.cursor)),
            Item::Blink => ("terminal", "blink", c.terminal.blink.to_string()),
            Item::AltNumbers => ("keys", "alt_numbers", c.keys.alt_numbers.to_string()),
            Item::Padding => ("window", "padding", c.window.padding.to_string()),
            Item::Opacity => ("window", "opacity", format!("{:?}", c.window.opacity)),
            Item::Scrollback => ("terminal", "scrollback", c.terminal.scrollback.to_string()),
            Item::ConfirmClose => ("terminal", "confirm_close", c.terminal.confirm_close.to_string()),
            Item::Follow => ("theme", "follow_shell", c.theme.follow_shell.to_string()),
            Item::Palette => ("theme", "palette", quoted(&c.theme.palette)),
            Item::Mode => ("theme", "mode", quoted(&c.theme.mode)),
            Item::Style => {
                let name = STYLES.iter().find(|s| s.0 == c.motion.style).map_or("expressive", |s| s.1);
                ("motion", "style", quoted(name))
            }
            Item::Speed => ("motion", "speed", format!("{:?}", c.motion.speed)),
        }
    }
}

/// The next in a list that goes round. Something not in it goes to the first.
fn turn<T: Clone>(all: &[T], current: impl Fn(&T) -> bool, by: i32) -> Option<T> {
    let i = all.iter().position(current).map_or(0, |i| (i as i32 + by).rem_euclid(all.len() as i32) as usize);
    all.get(i).cloned()
}

/// The next higher or lower in a sorted list, also from a value that's not in it.
fn next<T: Copy + PartialOrd>(all: &[T], now: T, by: i32) -> T {
    let found = if by > 0 { all.iter().find(|v| **v > now) } else { all.iter().rev().find(|v| **v < now) };
    found.copied().unwrap_or(now)
}

fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choices() -> Choices {
        Choices {
            families: vec!["A".into(), "B".into()],
            palettes: vec![("noir".into(), "Flamenco".into()), ("nord".into(), "Nord".into())],
        }
    }

    #[test]
    fn every_step_can_be_saved_and_read_back() {
        for item in items() {
            for by in [1, 1, 1, -1, -1, -1, -1] {
                let mut c = Config::default();
                item.step(&mut c, by, &choices());
                let (section, key, value) = item.saved(&c);
                assert_eq!(Config::parse(&format!("[{section}]\n{key} = {value}")).unwrap(), c, "{item:?}");
            }
        }
    }

    #[test]
    fn steps_stop_at_the_ends_or_go_round() {
        let (mut c, all) = (Config::default(), choices());
        (0..30).for_each(|_| Item::Opacity.step(&mut c, -1, &all));
        assert_eq!(c.window.opacity, 0.3);
        Item::Opacity.step(&mut c, 1, &all);
        assert_eq!(c.window.opacity, 0.35);
        c.motion.speed = 3.0; // set by hand
        Item::Speed.step(&mut c, 1, &all);
        assert_eq!(c.motion.speed, 3.0);
        Item::Speed.step(&mut c, -1, &all);
        assert_eq!(c.motion.speed, 2.0);
        Item::Palette.step(&mut c, -1, &all);
        assert_eq!(c.theme.palette, "nord");
        Item::Family.step(&mut c, 1, &all); // the default isn't installed here
        assert_eq!(c.font.family, "A");
    }

    #[test]
    fn numbers_are_easy_to_read() {
        assert_eq!([0, 999, 1000, 1234567].map(thousands), ["0", "999", "1,000", "1,234,567"]);
    }
}
