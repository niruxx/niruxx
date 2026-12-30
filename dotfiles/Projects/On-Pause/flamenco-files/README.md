<a id="top"></a>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/banner-light.svg">
  <img alt="Sombra Files: a toolkit-free file manager for Flamenco Shell" src="docs/assets/banner-dark.svg" width="100%">
</picture>

Sombra Files is the file manager for [Flamenco Shell](https://github.com/niruxx/flamenco-shell). It's written in Rust and uses no GUI toolkit: it talks to Wayland directly and draws everything itself with OpenGL ES. It takes its colors, fonts, roundness and motion from the shell's settings, and changes along with them. Without the shell it's black and purple.

![Grid view](docs/screenshots/grid.png)

| | |
| :---: | :---: |
| ![List view and tabs](docs/screenshots/list.png)<br>**List view and tabs** | ![Menu](docs/screenshots/menu.png)<br>**Menus of blurred glass** |
| ![Thumbnails](docs/screenshots/pictures.png)<br>**Thumbnails** | ![Properties](docs/screenshots/properties.png)<br>**Properties** |
| ![Shortcuts](docs/screenshots/shortcuts.png)<br>**Shortcuts** | ![Light mode](docs/screenshots/light.png)<br>**The shell's light mode** |

## Features

**Browsing**
- Grid and list views with zoom, sortable columns, rubber-band selection, type-ahead and full keyboard control
- Tabs, history, and a path bar you can click or type in (Tab completes)
- Search in the current folder or in every folder below it, by name, date and kind, or for text inside files. Typing can start a search too
- *Recent* files, the same list GTK apps keep, and *Starred* files and folders
- Preview with Space: pictures, text, PDFs, sound, video and folders. The arrow keys go on to the next file
- Each folder remembers its view. In the list, choose and resize columns, and open folders in place as a tree
- Thumbnails for pictures, plus videos (`ffmpegthumbnailer`), PDFs (`pdftoppm`) and whatever the system's thumbnailers know, shared with other apps

**Files**
- Rename in place with F2 or a slow second click. Select several local items and press F2 for a live preview. Find and replace works on the full name. Patterns preserve extensions and accept `[original]`, `[n]` and today’s `[date]`
- Choose **New document** in a folder to create an empty file or copy a file from `~/Templates`
- Set a password when creating ZIP files and use **Extract with password** for encrypted archives supported by `bsdtar`
- Change the group in Properties and apply a folder’s permissions to its contents. This skips symbolic links and keeps non-executable files non-executable
- **Open as administrator** browses folders and opens files through `admin:///`. Requires `gio`, the GVFS admin backend, its FUSE mount and a desktop authentication agent
- **Scripts** runs executables from `~/.local/share/flamenco-files/scripts` (under `XDG_DATA_HOME` when set), passing each selected local path as a separate argument
- View, restore and empty Trash across mounted drives listed in the sidebar
- Copy and move in the background, with progress and cancel
- When a name is taken: replace, keep both, skip or merge, for one or for all
- Trash with undo, restore and empty; undo and redo for moves, copies and renames too
- Extract archives, and compress to `.zip`, `.tar.zst`, `.tar.xz` or `.7z`
- Drag and drop between folders, tabs, the sidebar and other apps. Hold a drag over a folder to open it
- Copy and paste to and from GTK and KDE file managers
- "Open with", including changing the default app; permissions in Properties

**Places**
- **Samba servers**, without mounting them or installing Samba. Servers on your network show up by themselves; for others, press Ctrl+L and type `smb://server/share`
- **Other Locations** shows drives, partitions, nearby servers and shares on connected SMB servers, with free space where available
- Unlock LUKS volumes, mount, unmount and eject drives
- Connect to SFTP, FTP and WebDAV from Ctrl+L or **Connect to a server**. Try `sftp://host`, `ftp://host` or `davs://host/path`. Enter credentials in the separate fields
- Browse MTP phones, cameras and Google Drive or OneDrive accounts exposed by GVFS. Existing rclone mounts appear alongside them
- Server thumbnails. Native SMB previews download up to 24 MiB per file on background workers and reuse the thumbnail cache
- Drag a folder onto the **Bookmarks** heading to add it. Drop a bookmark onto another to move it before that entry, or onto the heading to move it last. Right-click to rename it. GTK apps share the changes

**Fitting in**
- An optional FileChooser portal for opening and saving files from other apps
- Desktop notifications for copies, moves and extractions that take at least five seconds and finish while Files is unfocused
- A Flamenco Shell launcher integration for finding files and showing them in their folders
- One window: launching it again opens a tab there. The last tabs come back on the next start
- "Show in folder" from browsers and other apps (`org.freedesktop.FileManager1`)
- Screen readers through AccessKit, and input methods for Chinese, Japanese, Korean and others
- English, German and Spanish
- Light or dark from the desktop when Flamenco Shell isn't there

## Install

You need Rust 1.91 or newer and the development files of Wayland, EGL and xkbcommon.

```sh
make
sudo make install            # into /usr/local; add PREFIX=/usr for /usr
```

| Distro | Build dependencies |
| --- | --- |
| Arch | `rust wayland libglvnd libxkbcommon` |
| Debian | `build-essential pkg-config libwayland-dev libegl-dev libxkbcommon-dev`, and Rust from [rustup](https://rustup.rs) |
| Fedora | `gcc make wayland-devel mesa-libEGL-devel libxkbcommon-devel`, and Rust from rustup if it's too old |

To run, it needs a Wayland compositor and OpenGL ES 3. These add features when they're installed:

| Program | For |
| --- | --- |
| `bsdtar` (libarchive) | archives |
| `lsblk`, `udisksctl` | listing, unlocking, mounting and ejecting drives |
| Python 3 with PyGObject and GIO | portal service and GVFS adapter |
| GVFS with FUSE and the relevant protocol backends | network locations, phones, cameras and online accounts |
| GNOME Online Accounts or existing `rclone mount` volumes | cloud storage |
| `notify-send` | desktop notifications |
| `secret-tool` (libsecret) | remembering passwords for servers |
| `ffmpegthumbnailer`, `pdftoppm` (poppler) | thumbnails of videos and PDFs, and previews of PDFs |
| `ffmpeg` | sound and video in the preview |
| `localsearch` or `rg` (ripgrep) | faster search inside files; without them Files reads the files itself |
| `matugen` | colors from the wallpaper |

To make it the default file manager:

```sh
xdg-mime default flamenco-files.desktop inode/directory
```

Other apps' "Show in folder" starts Files through a D-Bus service that `make install` puts in `PREFIX/share/dbus-1/services`. If another file manager is installed that offers the same, D-Bus picks one of them, unless Files is already running.

**Packages.** `packaging/build-packages.sh [arch|debian|fedora]` builds them into `dist/`. Arch needs `makepkg`; the others need podman or docker.

## Desktop integration

**File chooser.** Installation adds the `flamenco` backend. To select it, add this entry to the existing `[preferred]` section of your desktop’s `portals.conf` (usually under `~/.config/xdg-desktop-portal/`). Keep your current default for other interfaces.

```ini
[preferred]
org.freedesktop.impl.portal.FileChooser=flamenco
```

Sign out and back in. Apps that use the portal can open files or folders, select multiple items, choose filters and save files. **Options** lists the filters and choices requested by the app. Save opens a name prompt and asks before replacing an existing file. The chooser returns local file URIs, including FUSE paths. Native SMB locations must be mounted first. The chooser uses an independent window and does not restore or replace your normal tabs.

**Flamenco Shell.** The shell’s launcher has a built-in `/` mode. This version of the shell has no external launcher provider loader. The optional patch in `data/launcher/flamenco-files.patch` connects that mode to `flamenco-files --launcher-search TERM`. Apply it in a Flamenco Shell source checkout from the directory containing `Modules/Launcher/Launcher.qml`, then rebuild or reload the shell. With a default Files installation, use

```sh
patch -p1 < /usr/local/share/flamenco-files/launcher/flamenco-files.patch
```

Type `/report` in the launcher to find names containing “report”. The search skips hidden files, stops after 40 matches or about 700 ms, and opens the selected result in Files. Installing Files alone leaves the shell unchanged.

## Samba servers

- Files on servers are read and written over SMB 2 and 3 directly. SMB 1 isn't supported.
- Passwords stay in memory. Tick *Remember the password in the keyring* to keep one; `~/.config/flamenco/files.json` only ever has the server and user name.
- Opening a file downloads a copy. Changes you save are sent back while the Sombra Files window is open.
- Servers have no trash, so deleting there is for good, and it asks first. There are no thumbnails there either.

## Settings

| What | Where |
| --- | --- |
| Colors, light or dark, roundness, scale, fonts, icons, motion, terminal, clock | the shell's `~/.config/flamenco/settings.json` |
| View, columns, window size, servers, and the switches under Ctrl+, | `~/.config/flamenco/files.json` |
| Views of single folders, and stars | `~/.local/share/flamenco-files/` |
| The last tabs | `~/.local/state/flamenco-files/session.json` |

## Shortcuts

F1 shows them all.

| Keys | Action | Keys | Action |
| --- | --- | --- | --- |
| Ctrl+L | Type a path | Ctrl+F | Search |
| Ctrl+T, W | New tab, close tab | Ctrl+Tab | Next tab |
| Alt+←, →, ↑ | Back, forward, up | Ctrl+1, 2 | Grid, list |
| Ctrl+C, X, V | Copy, cut, paste | Ctrl+Z, Ctrl+Shift+Z | Undo, redo |
| F2 | Rename | Del, Shift+Del | Trash, delete |
| Ctrl+Shift+N | New folder | Ctrl+H | Hidden files |
| Alt+Enter | Properties | F4 | Terminal here |
| Ctrl+D | Bookmark | F9, F11 | Sidebar, full screen |
| Space | Preview | Ctrl+, | Settings |
| → and ← in the list | Open and close a folder | | |

## Development

Run `cargo test --locked` for unit tests. After `cargo build --locked`, run `dbus-run-session -- python3 tools/test-portal.py` for isolated chooser requests and `tools/test-devices.sh` for headless device, bookmark and launcher checks. The latter simulates an encrypted device and uses temporary home and config directories.

| File | What's in it |
| --- | --- |
| `app.rs` | the window: Wayland, input, clipboard, drag and drop |
| `ui.rs`, `draw.rs` | what the interface does, and how it looks |
| `render.rs`, `text.rs` | shapes, blur, glyphs and pictures on the GPU |
| `anim.rs`, `theme.rs` | animated values, and the shell's look |
| `loc.rs`, `vfs.rs`, `ops.rs` | addresses, local and SMB files, and jobs on them |
| `places.rs`, `apps.rs`, `thumbs.rs` | sidebar, other apps, thumbnails |
| `search.rs`, `preview.rs` | searching, and the preview |
| `bus.rs`, `access.rs`, `lang.rs` | D-Bus, screen readers, translations |
| `script.rs` | runs the interface from a script, also without a window |

- `cargo test` runs the tests. Set `FLAMENCO_FILES_SMB=user:password@host:port/share` to test against a server too; it only works in a folder of its own there.
- `tools/strings.py` collects the texts into `lang/files.pot` and lists what the translations lack. For a new language, copy that to `lang/xx.po`, fill it in and add it to `BUILT_IN` in `lang.rs`. A `flamenco-files/lang/xx.po` in `~/.local/share` works without building.
- `tools/subset-fonts.py` rebuilds the bundled fonts. Run it after using a new icon.
- `tools/screenshots.sh` draws the pictures above.

What's next is in [ROADMAP.md](ROADMAP.md).
