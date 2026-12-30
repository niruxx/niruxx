# Quill (flamenco-edit)

A small Wayland text and code editor for [Flamenco Shell](https://github.com/niruxx/Flamenco) and the Umbriel compositor. It draws its own interface with OpenGL ES. There is no GTK or Qt in it.

![Quill with a Markdown file open](docs/screenshots/quill.png)

## Features

- **Follows the shell.** Palette, accent, light or dark mode, fonts, roundness and motion come from Flamenco Settings, and change live with a cross-fade.
- **Every shell palette**, saved ones and *From wallpaper* included. High contrast is followed too.
- **Terminal here** opens Vesper, or the terminal chosen in Flamenco Settings, in a file's folder.
- **Settings card** (`Ctrl+,`) for everything in the config file. Changes apply right away.
- **Command palette** (`Ctrl+Shift+P`) for every action and setting, by name.
- **Find in files** (`Ctrl+Shift+F`) searches the open folder, unsaved text included. In a git repository, ignored files are left out.
- **Several carets.** Add them above, below, at the next copy of a word, or with `Alt` and a click.
- **Folding**, from the arrows beside the line numbers or the keyboard.
- **Git marks** beside lines that were added, changed or deleted.
- **Markdown preview** beside the text. It scrolls along, and its links work.
- **System files.** Saving one asks for the password through polkit. Quill itself never runs with more rights.
- **Accessible.** `F8` and `Tab` reach every control, and screen readers get the window through AT-SPI.
- **Speaks Spanish** where the shell does.
- **Animated throughout.** The window fades in and out, the caret and the active tab glide, and buttons glow and ripple. When nothing moves, nothing is drawn.
- **Editing.** Undo by word, auto-indent, paired brackets and quotes, bracket matching, comment toggling, and moving, duplicating and deleting lines.
- **Line wrapping** at words, lined up with the indent. `Alt+Z` turns it off.
- **Find and replace**, with case, whole-word and regular expression switches, `\1` groups in the replacement, and a switch to search only the selection.
- **Split view**, for two files or two places in one file. There's also an overview map, a right margin, visible spaces, and bookmarks.
- **Nothing gets lost.** Quill reopens the last files with the caret where it was. Unsaved text comes back too, even after a crash.
- **Spell checking**, underlined as you type. In code, only comments and strings are checked.
- **Printing**, with a preview, line numbers and colors, or to a PDF.
- **Snippets and your own commands.** Short words expand with `Tab`, and any shell command can work on the file or the selection.
- **Text tools.** Sort lines, change case, insert the date, and count words.
- **Input methods**, for Chinese, Japanese and Korean, through `text-input-v3`.
- **Syntax colors** for about 50 languages, from the shell's palette.
- **Careful with files.** Saves are atomic, go through symlinks and keep permissions. Files keep their encoding, line endings and indent, and the status bar changes any of them. `.editorconfig` files and modelines are read. Files changed by another program are reloaded, or you are asked first if you have edits.
- **One window.** Opening a file adds a tab to the window that's already open. `flamenco-edit -n` starts another.

The [roadmap](ROADMAP.md) compares Quill with gedit.

## Install

On Arch:

```sh
cd packaging/arch && makepkg -si
```

On Fedora, with podman or docker to build it in:

```sh
packaging/build-packages.sh fedora
sudo dnf install ./dist/flamenco-edit-*.rpm
```

Anywhere else you need Rust 1.88 or newer, and the development files for Wayland, EGL and libxkbcommon:

```sh
cargo build --release
install -Dm755 target/release/flamenco-edit ~/.local/bin/flamenco-edit
```

Some features use other programs, and hide when those aren't installed:

- Spell checking needs `hunspell` and a dictionary for your language, such as `hunspell-en_us`.
- Printing needs CUPS. Saving as a PDF works without it.
- Git marks need `git`.
- Colors from the wallpaper need `matugen`.
- Saving system files needs polkit (`pkexec`) and GLib's `gio`.
- Terminal here needs Vesper or another terminal.

## Fading

Umbriel fades windows itself, so there Quill leaves it to the compositor. Umbriel's default also grows the window a little. For a plain fade, on every window, add this to `~/.config/umbriel/config.toml`:

```toml
[animation.windows_in]
style = "fade"

[animation.windows_out]
style = "fade"
```

On other compositors Quill fades its own window. Set `fade` in the settings to change that.

## Settings

`~/.config/flamenco-edit/config.toml`. `Ctrl+,` changes it, or edit it yourself: see [the example](data/config.example.toml) for every key.

Most switches are in the menu beside the search button.

### Your own commands

Commands appear under *Tools* in the menu, and on `Ctrl+Alt+1` to `9`:

```toml
[[tools]]
name = "Run make"
command = "make"
input = "none"       # selection, file or none
output = "panel"     # panel, replace, insert, tab or none
save = true
```

### Snippets

Type a word such as `fn` or `def` and press `Tab`. `Tab` then goes to the next place to fill in. *Edit snippets* in the menu opens `~/.config/flamenco-edit/snippets.toml`, where yours go.

### Unsaved text

Quitting doesn't ask about unsaved text, because it comes back the next time. It's kept in `~/.local/state/flamenco-edit`, which only you can read. With `restore_session = false`, Quill starts empty and asks before quitting.

## Shortcuts

`F1` shows them all.

| Keys | Action | Keys | Action |
| --- | --- | --- | --- |
| `Ctrl+N` / `Ctrl+O` | New / open | `Ctrl+S` / `Ctrl+Shift+S` | Save / save as |
| `Ctrl+Shift+O` | Open recent | `Ctrl+P` | Print |
| `Ctrl+W` / `Ctrl+Shift+T` | Close / reopen tab | `Ctrl+Tab` | Next tab |
| `Ctrl+F` / `Ctrl+H` | Find / replace | `F3` / `Shift+F3` | Next / previous match |
| `Ctrl+L` | Go to line | `Ctrl+/` | Toggle comment |
| `Ctrl+F2` / `F2` | Set / next bookmark | `F5` | Insert date and time |
| `Ctrl+D` | Duplicate line | `Ctrl+Shift+K` | Delete line |
| `Alt+↑` / `Alt+↓` | Move line | `Tab` / `Shift+Tab` | Indent / unindent |
| `Ctrl+\` / `F6` | Split view / other side | `Alt+Z` | Wrap lines |
| `F7` | Check spelling | `F10` / `Shift+F10` | Main menu / text menu |
| `Ctrl+` `+` / `−` / `0` | Zoom | `F9` / `F11` | Sidebar / full screen |
| `Ctrl+Shift+P` / `Ctrl+Shift+F` | Commands / find in files | `Ctrl+,` | Settings |
| `Ctrl+Alt+↑` / `Ctrl+Alt+↓` | Add a caret above / below | `Alt` click | Add a caret there |
| `Ctrl+Shift+D` | Select the next copy | `Ctrl+Shift+[` / `Ctrl+Shift+]` | Fold / unfold all |
| `Ctrl+Shift+M` | Markdown preview | `F8` | Reach the controls |
| `Ctrl+Q` | Quit | | |

## Development

`flamenco-ui/` is the library Quill shares with Vesper, Flamenco's terminal: the window, drawing, fonts, motion, and reading the shell's look. Vesper builds from it by path, so keep both checkouts side by side and build both after changing it.

`cargo test` runs the unit tests. `FLAMENCO_EDIT_SCRIPT` drives a real window, and `shot` saves what it shows:

```sh
FLAMENCO_EDIT_SCRIPT="wait 500; key ctrl+f; type fold; wait 400; shot /tmp/a.ppm; quit" cargo run -- -n README.md
```
