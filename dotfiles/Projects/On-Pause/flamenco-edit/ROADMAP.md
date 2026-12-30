# Roadmap

How Quill compares with gedit (and GNOME Text Editor), ordered roughly by how soon people would miss each thing. Everything here is done. Each item is sized to ship on its own. Tick it off when it lands, and add a line to the README's feature list.

Two rules hold for everything here: no GTK or Qt, and no cost when idle. Where a feature needs a big library, it calls an optional program instead, and hides itself when that isn't installed.

## Already there

- [x] Tabs, a file browser in the sidebar, and one window that later files open in
- [x] Find and replace, with case and whole words
- [x] Go to line, line numbers, current line highlight, bracket matching
- [x] Undo and redo, auto-indent, comment toggling, and moving, duplicating and deleting lines
- [x] Syntax colors for about 25 languages
- [x] UTF-8, UTF-16 and Latin-1, and both kinds of line endings
- [x] Notices when another program changes a file
- [x] Line wrapping (`Alt+Z`), at words and lined up with the indent

## 1. Everyday essentials

- [x] **Input methods.** Typing Chinese, Japanese and Korean, and the emoji picker, through `text-input-v3`. Underline the text being composed.
- [x] **Restore the last session.** Reopen the same files, with the caret and scroll position. Unsaved text comes back too, so quitting never has to ask.
- [x] **Recovery after a crash.** Unsaved changes are kept in `~/.local/state/flamenco-edit`, and come back on the next start.
- [x] **Recent files.** On the empty page and in a card of their own (`Ctrl+Shift+O`), read from and added to `~/.local/share/recently-used.xbel`, which GTK apps share.
- [x] **Regular expressions in find**, with `\1` groups in the replacement. Also find in the selection only.
- [x] **Drag and drop.** Drop files to open them, and drag selected text to move or copy it.
- [x] **Middle-click paste**, from the primary selection.
- [x] **Right-click menus** for the text, tabs and sidebar.
- [x] **Shortcuts card (`F1`)**, listing every key.

## 2. Tools gedit has

- [x] **Spell checking.** Underline mistakes and suggest words, through `hunspell`. In code, only comments and strings.
- [x] **Printing**, with a preview, line numbers and syntax colors. Through CUPS (`lp`).
- [x] **Document statistics.** Lines, words, characters and bytes, for the file and the selection.
- [x] **Sort lines**, with options for reverse, ignoring case and removing duplicates.
- [x] **Change case.** Upper, lower, title and inverted.
- [x] **Insert date and time**, in a format you choose.
- [x] **Snippets.** Short words that expand with `Tab`, with places to fill in, for each language.
- [x] **External tools.** Run your own commands on the file or selection, and put the output in the text or a panel.
- [x] **Autosave** every few minutes, and an optional backup copy (`file~`) before saving.
- [x] **Trim trailing spaces** and add a final line break when saving, as options.

## 3. Viewing and layout

- [x] **Language picker** in the status bar, for files detected wrong.
- [x] **Encoding and line ending pickers** in the status bar: reopen with another encoding, or save with one.
- [x] **Indent picker**: spaces or tabs, and how wide. Detect it from each file, and read `.editorconfig` and modelines.
- [x] **Split view**, with files or two places in one file side by side.
- [x] **Overview map** beside the text, in place of the scroll bar.
- [x] **Right margin** at a column you choose.
- [x] **Show spaces and tabs.**
- [x] **Highlight every copy** of the selected word.
- [x] **Bookmarks** on lines, and keys to jump between them.
- [x] **Rearrange tabs** by dragging, move one to a new window, and reopen the last closed one.
- [x] **Resizable sidebar**, and creating, renaming and deleting files in it.
- [x] **Better syntax colors.** More languages, and strings inside strings.

## 4. Fitting in with the shell

- [x] **All of the shell's palettes.** *From wallpaper* and palettes saved in `~/.config/flamenco/palettes`. Wallpaper colors use `matugen`.
- [x] **A settings card** (`Ctrl+,`) for everything in `config.toml`, your own commands included. Changes apply right away, and comments in the file stay.
- [x] **One library with Vesper.** The window, drawing, fonts, motion and the shell's look are in `flamenco-ui`. Each app keeps only what's its own.
- [x] **Terminal here.** Open Vesper, or the terminal chosen in Flamenco Settings, in the file's folder.
- [x] **Translations**, reusing the shell's. Quill adds the words the shell doesn't have. Spanish so far, like the shell.
- [x] **Accessibility.** Reach everything with the keyboard (`F8`), honor high contrast, and describe the window to screen readers through AT-SPI.

## 5. Beyond gedit

- [x] **Command palette** (`Ctrl+Shift+P`) for every action and setting, by name.
- [x] **Find in all files** of the open folder (`Ctrl+Shift+F`), with unsaved text included. In a git repository, ignored files are left out.
- [x] **Several carets** at once.
- [x] **Git marks** beside changed lines.
- [x] **Markdown preview** beside the text (`Ctrl+Shift+M`).
- [x] **Code folding.**
- [x] **Edit system files**, asking for the password through polkit when saving.
