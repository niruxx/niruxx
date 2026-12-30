# 🗺️ Roadmap

What Vesper still lacks, compared with kitty, foot, Ghostty, WezTerm and GNOME's terminal, and what could be better in what it already has. Sections are ordered roughly by how soon people will miss them, and so are the items in each. Every item is sized to be worked on and shipped on its own. Tick an item off when it lands, and add a line to the README if people should know about it.

**Good first picks:** choosing a license and putting it in git.

## 1. Check on real hardware

Tried with real keyboard, pointer and clipboard events in Umbriel, without a screen. What's still open needs a desktop that wasn't available.

- [x] **Clipboard, both ways,** with the clipboard and with middle click.
- [x] **Ctrl+click opens the browser**, including from inside a program that uses the mouse.
- [x] **The mouse in htop, vim and tmux:** clicks, drags and the wheel.
- [x] **An input method,** with its window beside the cursor. Tested with a stand-in; fcitx5 and ibus themselves are still to be tried.
- [x] **Moving between monitors** with different scales: text stays sharp on each.
- [x] **Sway, labwc and Weston.** Vesper rounds its own corners where the desktop leaves them square.
- [ ] **KWin, GNOME, Hyprland and niri.**
- [x] **The Arch package.** Built with `makepkg`, checked with `namcap`, and started from its desktop entry.

## 2. Everyday essentials

- [x] **Text zoom.** Ctrl+Plus, Ctrl+Minus and Ctrl+0 change the size in this window only, without touching the saved setting.
- [x] **Your own shortcuts.** A `[keys]` section, and a page for it in the settings card.
- [x] **Marks on background tabs.** A dot for new output and a glow for the bell.
- [x] **Tell me when it's done.** A desktop notification when a long command ends while you're looking elsewhere. Also support programs that ask for one themselves (OSC 9, OSC 777 and OSC 99).
- [x] **Right-click menu.** Copy, paste, search, split and open link, drawn like the other cards.
- [x] **Drop files in.** Dropping a file types its quoted path; dropping text pastes it.
- [x] **Warn before pasting several lines** into a program that would run them at once, with a preview.
- [x] **Move tabs** by dragging them and with Ctrl+Shift+Page Up / Page Down.
- [x] **Name a tab** by double-clicking it.
- [x] **Make a pane fill the tab and back** with one key.
- [x] **Resize panes from the keyboard**, and even them out by double-clicking a divider.
- [x] **Hide the bars.** Settings to hide the status bar, and the tab row when there's only one tab.
- [x] **Undo closing a tab.** Reopen it in the same folder.
- [x] **Fullscreen** with F11.
- [x] **A block or line cursor, and blinking.** Set both in the card; programs can still choose their own.

## 3. Text and drawing

- [x] **Proper text shaping.** Ligatures (`=>`, `!=`), Arabic, Hindi and joined emoji (families, flags, skin tones). Joined emoji still take as many cells as their parts.
- [x] **Draw box and block characters ourselves.** Borders, Powerline symbols, Braille and shades are shapes, exact at any scale.
- [x] **All the underline styles.**
- [x] **Images.** The kitty graphics protocol and sixel, for file previews and plots.
- [x] **Line height and letter spacing** settings.
- [x] **Choose fallback fonts**, such as a Nerd Font for symbols, and separate fonts for bold and italic.
- [x] **Minimum contrast.** Lift text that's nearly invisible against its background.
- [x] **Smooth scrolling by pixels** on a touchpad. It stops wherever your fingers do.
- [ ] **The rest of the image protocols:** animations, cropping, layers behind the text, Unicode placeholders, and erasing a sixel picture when text is written over it.

## 4. Working with programs

- [x] **Kitty's keyboard protocol**, so editors can tell Ctrl+I from Tab and Ctrl+Enter from Enter.
- [x] **Shell integration (OSC 133 and OSC 7).** Small scripts for bash, zsh and fish that mark each prompt. They allow: jump to the last command, select its output, mark failures in the margin, and open a new tab in the right folder even over SSH.
- [x] **Ask before closing what `-e` started.** `vesper -e vim notes.txt` asks now, and so do background jobs.
- [x] **Links across lines.** A link a program marks itself (OSC 8) is recognized across all its lines.
- [x] **Open `file:line`.** Ctrl+click on `src/main.rs:42` in compiler output opens your editor there.
- [x] **Keyboard hints.** Label every link, path and commit on screen, then type the label to open or copy it.
- [x] **Tell programs when light and dark switch** (mode 2031), so vim and others follow along with the shell.
- [x] **Its own terminfo.** The package has an entry, and `vesper-ssh` offers to copy it over on the first connection.
- [x] **Progress in the tab** for programs that report it (OSC 9;4).

## 5. Search and selection

- [x] **Search options:** match case, whole words and regular expressions, as small buttons in the card.
- [x] **Search every pane** in the tab at once.
- [x] **Marks on the scrollbar** where the matches are.
- [x] **Select with the keyboard,** a copy mode with vi keys.
- [x] **Save the scrollback to a file**, or open it in your editor.
- [x] **Filter the output.** Show only the lines that match.

## 6. Flamenco and Umbriel

Colors stay the only thing the shell decides; the rest here is Vesper being a good neighbour.

- [x] **Colors from the wallpaper.** With Flamenco's "From wallpaper" palette, Vesper works the colors out as the shell does, with `matugen`.
- [ ] **Blur behind a see-through window**, where the compositor offers it (`ext-background-effect-v1`), with a switch in the settings.
- [ ] **A drop-down terminal.** One key slides Vesper in from the top of the screen (`wlr-layer-shell`).
- [ ] **Actions for the launcher:** new window here, open a recent folder, start an SSH session.
- [ ] **Ask for attention properly.** When Vesper is told to close on another workspace, its question waits there unseen. It should ask the compositor for attention (`xdg-activation-v1`). The same goes for the bell.
- [ ] **A minimize button in Umbriel.** Vesper has one, but shows it only when the compositor says it can minimize.
- [ ] **Notice Flamenco being installed or its palettes updated** while Vesper is open. It looks only when the shell's settings change.

## 7. Windows and sessions

- [ ] **Several windows, one program.** Each window is a process of its own, with its own fonts and about 130 MB. Sharing one makes the second window open at once and cost far less.
- [ ] **Pull a tab out** into a new window, and drop it into another.
- [ ] **Restore the last session:** tabs, splits and folders.
- [ ] **Saved layouts.** `vesper --layout work` opens the panes and programs you described in a file.
- [ ] **Profiles.** Another shell, palette or font per profile, and a menu on the + button. A different color for SSH and root sessions would prevent accidents.
- [ ] **Type into every pane at once**, clearly marked while it's on.
- [ ] **Control it from scripts.** `vesper msg new-tab --cwd DIR`, over a socket only you can use.
- [ ] **Command palette.** Ctrl+Shift+P finds any action by name.

## 8. Speed and memory

- [ ] **Measure first.** Time to the first prompt, delay from key to screen, and speed with heavy output, in a script that can be run before and after a change.
- [ ] **Draw only what changed.** Every frame redraws the whole window. The core already reports changed lines; using that saves battery, mostly on large screens.
- [ ] **Use less memory.** About 130 MB with one tab, much of it probably the graphics driver and the font list. Find out before changing anything.
- [ ] **Faster missing characters.** The first time a character isn't in the font, every installed font may be opened to find it. Remember the answers, or ask fontconfig.
- [ ] **Smaller glyph store.** When it fills up, everything in it is thrown away and drawn again. Dropping only what's unused avoids the hitch.

## 9. For everyone

- [ ] **Screen readers.** The window says nothing to them now. AccessKit works without a toolkit and could offer the text, the tabs and the settings.
- [ ] **Reach the title bar from the keyboard.** The cards can be used without a mouse, but the tabs and buttons above only through shortcuts.
- [ ] **Touch.** Tap, scroll, press and hold to select. There's no touch support at all.
- [ ] **Follow the system's "reduce motion"** wish. Vesper only has its own setting for it.
- [ ] **A visual bell that can be turned off**, and a sound for those who want one.
- [ ] **Translations.** All text is in English, written in the code.
- [ ] **Right-to-left text,** which shaping (section 3) has to come before.

## 10. Settings card

- [ ] **The settings it doesn't show:** interface font, shell, and starting size. They're only in the file.
- [ ] **A list to choose from** for fonts and palettes, with a preview of each. Stepping through dozens of fonts is slow.
- [ ] **Type a value** by clicking a number.
- [ ] **Reset** one setting, or all of them.
- [ ] **Your own palettes** in `~/.config/vesper/palettes`, and imports from other terminals.
- [ ] **Say which line is wrong** when the file has a mistake. The card only says that there is one; the line goes to the error output.
- [ ] **Follow linked settings files.** Saving keeps a symbolic link, but editing the file it points to isn't noticed until Vesper restarts.

## 11. The project itself

- [ ] **Choose a license.** Nobody else may package or change Vesper until there is one. The code it builds on is mostly MIT and Apache-2.0.
- [ ] **Put it in git** and publish it.
- [ ] **Automatic checks** on each change: build, tests, `clippy`, `rustfmt`, and `cargo audit` for known problems in the crates it uses.
- [ ] **Picture tests.** The scripted scenes used in development (`VESPER_SCRIPT`) could run without a screen and compare the result with saved pictures.
- [ ] **Terminal conformance.** Run `vttest` and `esctest`, and write down what fails.
- [ ] **Fuzz the parts that read untrusted text:** pastes, links, palettes and mouse reports.
- [ ] **Split up `app.rs`.** The window, the pointer, the tabs and the cards share one file of about 2,000 lines.
- [ ] **Packages for Debian and Fedora**, as Sombra Files has, then the AUR and a Flatpak. A Flatpak has to start your shell outside its sandbox. Check that the name `vesper` is free in each.
- [ ] **A manual page and shell completions** for the options.
- [ ] **Screenshots** in the README.

## Left out on purpose

- **GTK or Qt.** Staying free of both is the point.
- **Shell settings beyond colors.** Vesper keeps its own.
- **Its own window open and close animation.** Umbriel animates windows already, and two at once clash.
- **Programs reading your clipboard.** Any program, even over SSH, could ask for it. They can set it, only while Vesper has the focus.
