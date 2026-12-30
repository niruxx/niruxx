# 🗺️ Roadmap

These are the features Sombra Files still lacks compared with GNOME Files (Nautilus) and other mainstream file managers. They're ordered roughly by how often people will miss them, and each item is sized to be worked on and shipped on its own. Tick an item off when it lands, and add a line to the README's feature list.

## 1. Everyday essentials

- [x] **Inline rename.** Press F2 or slow-click a selected name to edit it in place in the grid and the list, instead of opening a dialog. The text before the extension is selected, Enter commits and Esc cancels.
- [x] **Redo.** Undo goes back many steps, but there's no Ctrl+Shift+Z yet.
- [x] **Show in folder from other apps (`org.freedesktop.FileManager1`).** Provide the D-Bus interface browsers and other apps call for "Show in folder" (`ShowItems`, `ShowFolders`, `ShowItemProperties`). This needs the single-instance work below.
- [x] **Single instance.** A second launch opens a new tab or window in the running app rather than starting another process (D-Bus `org.flamenco.Files`).
- [x] **Restore tabs.** Reopen the last session's tabs and folders when started without arguments.

## 2. Finding things

- [x] **Recent files.** A *Recent* place in the sidebar, read from `~/.local/share/recently-used.xbel` (the same list GTK apps write to), with *Remove from recent*.
- [x] **Starred files.** Star files and folders, and list them in a *Starred* place. Store the stars in Files' own file. GNOME uses Tracker; that can come later.
- [x] **Better search.** Filter chips for *when* (today, this week, a date range) and *what* (documents, images, folders…). Search file contents through `localsearch` (Tracker) or `ripgrep` when available. Matches should be highlighted in names.
- [x] **Search from type-ahead.** As an option, typing in a folder starts a search, as in Nautilus.

## 3. Viewing

- [x] **Quick preview (Space).** Preview the selected file without opening an app: images, text and code, PDFs (first pages), audio and video, and folder contents. Arrow keys move through the folder. Nautilus does this with Sushi.
- [x] **System thumbnailers.** Use the `.thumbnailer` entries in `/usr/share/thumbnailers` so any installed thumbnailer works (fonts, ebooks, office files, 3D models…), rather than only images, ffmpegthumbnailer and pdftoppm.
- [x] **Per-folder view settings.** Remember grid/list, zoom and sort order per folder, for example list view for Downloads sorted by date.
- [x] **List view columns.** Choose which columns show (permissions, owner, created, accessed…), resize them, and expand folders as a tree.
- [x] **Translations.** All text is in the source, in English.
- [x] **Accessibility.** Without a toolkit, screen readers see nothing: names and roles need to go through AccessKit.
- [x] **Input methods.** Typing Chinese, Japanese or Korean needs the text-input protocol.
- [x] **Light and dark without the shell**, from the desktop portal.

## 4. Files and folders

- [x] **Batch rename.** Rename many files at once with find and replace or a pattern such as `Photo [n]` or `[original] [date]`, with a live preview.
- [x] **New document from templates.** List the files in `~/Templates` under *New* (as Nautilus does) next to *Empty file*.
- [x] **Passwords for archives**, when compressing and extracting.
- [x] **More in Properties.** Change the group, and apply permissions to a folder's contents.
- [x] **Open as administrator.** Browse root-owned folders and edit files through `pkexec` or `admin://` (GVFS).
- [x] **Scripts and custom actions.** Run user scripts from `~/.local/share/flamenco-files/scripts` on the selection, like Nautilus scripts or Dolphin service menus.
- [x] **Trash on other drives.** Show `.Trash-$UID` folders on removable and secondary drives in the Trash view, and empty them too.

## 5. Places and devices

- [x] **More network protocols.** Browse SFTP, FTP, WebDAV, MTP phones and cameras through GVFS alongside native SMB.
- [x] **Thumbnails on servers.**
- [x] **Cloud accounts.** Google Drive and OneDrive, through GNOME Online Accounts and GVFS, or through rclone mounts.
- [x] **Encrypted drives.** Unlock LUKS volumes with a password dialog (`udisksctl unlock`), then mount them.
- [x] **Sidebar editing.** Drag folders into the sidebar to bookmark them, drag to reorder bookmarks, and rename them (the GTK bookmarks file supports labels).
- [x] **Other Locations page.** One page for every drive, partition and network share, with usage, as in Nautilus.

## 6. Desktop integration

- [x] **File chooser portal.** A separate `xdg-desktop-portal` backend opens Sombra Files for apps that use the FileChooser portal.
- [x] **Desktop notifications.** Notify through the shell when a long copy, move or extraction finishes while the window isn't focused.
- [x] **Shell plugin.** An optional patch connects Flamenco Shell’s launcher file search to Files.
