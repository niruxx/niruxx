# Vesper

A small Wayland terminal for [Flamenco Shell](https://github.com/niruxx/Flamenco) and the Umbriel compositor, in the shell's black and purple. It draws its own interface with OpenGL ES. There is no GTK or Qt in it.

## What it does

- Tabs and split panes, with dividers you can drag.
- Background tabs show a dot for output and a glowing mark for a bell.
- Search through the whole scrollback, in one pane or all of them: by case, whole word or regular expression, or showing only the lines that match.
- Ligatures, joined emoji and scripts such as Arabic and Hindi, and borders and blocks without gaps.
- Pictures from programs that use the kitty graphics protocol or sixel.
- A notification when a command that took ten seconds or more ends while you're looking elsewhere, and for programs that ask for one.
- Files you drop on it become quoted paths; dropped text is pasted.
- Clickable links, mouse support for full-screen programs, input methods, and copy and paste that can't run commands by surprise.
- Animations with the shell's own feel, which you can slow down, speed up or turn off.
- Colors that follow Flamenco Shell as they change. Everything else is Vesper's own setting, and it works without the shell too.
- A question before closing something that's still running.

## Install

On Arch Linux:

```sh
cd packaging/arch && makepkg -si
```

Anywhere else, with Rust and the development files for Wayland, EGL and libxkbcommon:

```sh
cargo build --release
```

The program is then `target/release/vesper`.

To make it Flamenco's terminal:

```sh
flamenco terminal set vesper
```

## Shortcuts

| Keys | |
| --- | --- |
| Ctrl+Plus, Ctrl+Minus, Ctrl+0 | Zoom in, out, or reset in this window |
| F11 | Toggle fullscreen |
| Ctrl+Shift+Page Up or Page Down | Move the tab left or right |
| Ctrl+Alt+Shift+T | Reopen a closed tab in its last known folder |
| Ctrl+Shift+Z | Expand the focused pane or restore the split |
| Ctrl+Alt+Shift+arrows | Move the nearest divider on that axis |
| Ctrl+Shift+T | New tab |
| Ctrl+Shift+W | Close the pane |
| Ctrl+Shift+D, Ctrl+Shift+E | Split right, split down |
| Ctrl+Shift+arrows | Move between panes |
| Ctrl+Tab, Alt+1 to 9 | Switch tabs |
| Ctrl+Shift+C, Ctrl+Shift+V | Copy, paste |
| Shift+Insert, middle click | Paste the selection |
| Ctrl+Shift+F | Search; Alt+C, W, R, A and F switch case, whole words, regular expressions, all panes and filtering |
| Ctrl+Shift+H, Ctrl+Alt+Shift+H | Label every link, file and commit on screen, then type a label to open or copy it |
| Ctrl+Shift+Space | Copy mode: move with vi keys, `v` or `V` selects, `y` copies, `q` leaves |
| Ctrl+Shift+S, Ctrl+Shift+O | Save the scrollback to your home folder, or open it in your editor |
| Ctrl+Shift+P | Back to the previous prompt (see [Shell integration](#shell-integration)) |
| Ctrl+Shift+Y | Select the last command's output (likewise) |
| Ctrl+, | Settings |
| Ctrl+click | Open a link, or a `file:line` in your editor |
| Right click, Menu key | Menu with copy, paste and more |
| Shift+Page Up, Shift+Page Down | Scroll |

These are the defaults. Press F2 in the settings to change them, or use `[keys.bindings]` in the settings file. Your editor is the one in `$VISUAL` or `$EDITOR`.

Drag a tab onto another tab to reorder it. Double-click a tab to type a name, then press Enter to save or Escape to cancel. Save an empty name to restore automatic naming. Double-click a divider to split the space evenly.

When a paste includes a line break and the program hasn't enabled bracketed paste, Vesper shows a preview and selects Cancel. Use an arrow key and Enter to confirm.

Hold Shift to select text or open the menu while a program is using the mouse. Hold Ctrl while dragging to select a block.

## Settings

Open them with the gear button or Ctrl+, (comma). They are kept in `~/.config/vesper/config.toml`, which you can also edit by hand; open windows pick up changes at once. [The example file](data/config.example.toml) lists everything.

The settings card includes line height, letter spacing, minimum text contrast and a switch to send Alt+1–9 to the running program. In `[font]`, set `fallback` to an ordered list of family names and use `bold_family` and `italic_family` for separate faces. Vesper draws single, double, curly, dotted and dashed underlines.

In `[window]`, set `status_bar = false` to hide the bottom bar or `hide_single_tab = true` to hide the title bar and its buttons when only one tab is open.

## Shell integration

A small script tells Vesper where each prompt and command begins. That lets it jump between prompts, select a command's output, put a red bar beside commands that failed, and open new tabs in the right folder. Add the line for your shell at the end of its settings file:

| Shell | File | Line |
| --- | --- | --- |
| bash | `~/.bashrc` | `source /usr/share/vesper/shell/vesper.bash` |
| zsh | `~/.zshrc` | `source /usr/share/vesper/shell/vesper.zsh` |
| fish | `~/.config/fish/config.fish` | `source /usr/share/vesper/shell/vesper.fish` |

## Over SSH

Most servers have never heard of a terminal called `vesper`. `vesper-ssh user@host` offers to teach them, once per server, and connects. The scripts above make plain `ssh` use a name that every server knows. Without them, use `TERM=xterm-256color ssh host` if programs there complain.

## Plans

See [ROADMAP.md](ROADMAP.md).
