mod anim;
mod app;
mod clipboard;
mod config;
mod graphics;
mod input;
mod layout;
mod mouse;
mod protocol;
mod pty;
mod render;
mod settings;
mod symbols;
mod terminal;
mod text;
mod theme;
mod ui;

use alacritty_terminal::tty;
use std::path::PathBuf;

const HELP: &str = "\
Vesper, a terminal for Wayland

Usage: vesper [OPTIONS] [-e COMMAND [ARGS…]]

  -d, --working-directory DIR   start in DIR
  -e COMMAND [ARGS…]            run a command instead of your shell
  -h, --help                    show this
  -V, --version                 show the version

Shortcuts:
  Ctrl+Shift+T / W      new tab / close pane
  Ctrl+Shift+D / E      split right / split down
  Ctrl+Shift+arrows     move between panes
  Ctrl+Tab, Alt+1…9     switch tabs
  Ctrl+Shift+C / V      copy / paste (Shift+Insert pastes the selection)
  Ctrl+Shift+F          search
  Ctrl+Shift+H          label links, paths and commits; type a label to open it
  Ctrl+Shift+Space      copy mode: move with vi keys, v selects, y copies
  Ctrl+Shift+S / O      save the scrollback / open it in your editor
  Ctrl+Shift+P / Y      previous prompt / select the last output (needs the shell scripts)
  Ctrl+click            open a link or a file:line
  Right click           menu (hold Shift if a program uses the mouse)
  Shift+PageUp / Down   scroll
  Ctrl+,                settings

Settings: ~/.config/vesper/config.toml";

fn main() {
    if let Err(e) = start() {
        eprintln!("vesper: {e}");
        std::process::exit(1);
    }
}

fn start() -> Result<(), Box<dyn std::error::Error>> {
    let config = config::Config::load();
    let mut options = tty::Options {
        shell: config.terminal.shell.clone().map(|s| tty::Shell::new(s, Vec::new())),
        drain_on_exit: true,
        ..Default::default()
    };
    let mut explicit = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "-e" => {
                explicit = true;
                let command = args.next().ok_or("-e needs a command")?;
                options.shell = Some(tty::Shell::new(command, args.by_ref().collect()));
            }
            "-d" | "--working-directory" => {
                let dir = PathBuf::from(args.next().ok_or("--working-directory needs a folder")?);
                if !dir.is_dir() {
                    return Err(format!("{} is not a folder", dir.display()).into());
                }
                options.working_directory = Some(dir);
            }
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            "-V" | "--version" => {
                println!("vesper {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            _ => return Err(format!("unknown option {a} (see vesper --help)").into()),
        }
    }
    // Before any thread starts: it changes this process's environment.
    tty::setup_env();
    let roots = [
        std::env::var_os("TERMINFO").map(PathBuf::from),
        Some(config::home().join(".terminfo")),
        Some(PathBuf::from("/usr/share/terminfo")),
        Some(PathBuf::from("/usr/local/share/terminfo")),
    ];
    if roots.into_iter().flatten().any(|root| root.join("v/vesper").is_file() || root.join("76/vesper").is_file()) {
        options.env.insert("TERM".into(), "vesper".into());
    }
    options.env.insert("TERM_PROGRAM".into(), "vesper".into());
    options.env.insert("TERM_PROGRAM_VERSION".into(), env!("CARGO_PKG_VERSION").into());
    app::run(config, options, explicit)
}
