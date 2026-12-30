//! Colors. The only thing Vesper takes from Flamenco Shell: its palette, light or
//! dark mode, and accent / text overrides. Everything else is in `config.rs`.

use crate::config::Config;
use flamenco_ui::shell::{Own, Source, Wallpaper};

pub use flamenco_ui::color::{mix, readable_on, Rgb};
pub use flamenco_ui::shell::{folder as shell_config, palettes, Palette as Theme};

fn own(config: &Config) -> Own<'_> {
    Own { follow: config.theme.follow_shell, palette: &config.theme.palette, mode: &config.theme.mode }
}

/// The colors that apply now. Those from a new wallpaper come later, through `ready`.
pub fn load(source: &mut Source, config: &Config, ready: impl FnOnce(Wallpaper) + Send + 'static) -> Theme {
    source.load(own(config), ready)
}
