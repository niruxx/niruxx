// SPDX-License-Identifier: GPL-3.0-or-later
import Adw from 'gi://Adw';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Gtk from 'gi://Gtk';

import * as W from './prefsWidgets.js';
import {isAnimatedWallpaper} from './wallpaperModel.js';

const MEDIA_EXTENSIONS = new Set([
    '264', '265', '3g2', '3gp', 'apng', 'asf', 'avi', 'avif', 'bmp', 'divx',
    'f4v', 'flv', 'gif', 'heic', 'hevc', 'jpeg', 'jpg', 'm2t', 'm2ts', 'm2v',
    'm4v', 'mkv', 'mov', 'mp4', 'mpe', 'mpeg', 'mpg', 'mts', 'mxf', 'nut',
    'ogv', 'png', 'rm', 'rmvb', 'roq', 'tif', 'tiff', 'ts', 'webm', 'webp',
    'wmv', 'y4m',
]);

function wallpaperDirectory() {
    return Gio.File.new_for_path(GLib.build_filenamev([
        GLib.get_home_dir(), 'Pictures', 'Wallpapers',
    ]));
}

function listWallpapers(directory) {
    const files = [];
    const enumerator = directory.enumerate_children(
        'standard::name,standard::display-name,standard::type',
        Gio.FileQueryInfoFlags.NONE, null);
    try {
        let info;
        while ((info = enumerator.next_file(null)) !== null) {
            if (info.get_file_type() !== Gio.FileType.REGULAR)
                continue;
            const path = directory.get_child(info.get_name()).get_path();
            const extension = path?.split('.').pop()?.toLowerCase();
            if (path && MEDIA_EXTENSIONS.has(extension))
                files.push({path, name: info.get_display_name()});
        }
    } finally {
        enumerator.close(null);
    }
    return files.sort((a, b) => a.name.localeCompare(b.name));
}

function mediaFilter() {
    const filter = new Gtk.FileFilter({name: 'Wallpapers and animations'});
    filter.add_mime_type('image/*');
    filter.add_mime_type('video/*');
    return filter;
}

export function wallpaperPage(window, settings) {
    const page = new Adw.PreferencesPage({title: 'Wallpaper', icon_name: 'user-desktop-symbolic'});
    const directory = wallpaperDirectory();
    const selected = new Adw.ActionRow({
        title: 'Selected wallpaper',
        subtitle: 'Choose a still image, animated GIF, or video',
    });
    const choose = new Gtk.Button({label: 'Choose File', valign: Gtk.Align.CENTER});
    const clear = new Gtk.Button({label: 'Clear', valign: Gtk.Align.CENTER});
    selected.add_suffix(choose);
    selected.add_suffix(clear);

    const updateSelected = () => {
        const path = settings.get_string('wallpaper-media');
        selected.subtitle = path ? GLib.path_get_basename(path) :
            'Choose a still image, animated GIF, or video';
        clear.sensitive = Boolean(path);
    };
    updateSelected();
    const settingsSignal = settings.connect('changed::wallpaper-media', updateSelected);
    selected.connect('destroy', () => settings.disconnect(settingsSignal));

    choose.connect('clicked', () => {
        const filter = mediaFilter();
        const filters = new Gio.ListStore({item_type: Gtk.FileFilter.$gtype});
        filters.append(filter);
        const dialog = new Gtk.FileDialog({
            title: 'Choose a wallpaper',
            filters,
            default_filter: filter,
            initial_folder: directory.query_exists(null) ? directory : null,
        });
        dialog.open(window, null, (d, result) => {
            try {
                const file = d.open_finish(result);
                if (!file.get_path())
                    throw new Error('Choose a local wallpaper file');
                settings.set_string('wallpaper-media', file.get_path());
            } catch (error) {
                if (!error.matches?.(Gtk.DialogError, Gtk.DialogError.DISMISSED))
                    W.toast(window, error.message);
            }
        });
    });
    clear.connect('clicked', () => settings.set_string('wallpaper-media', ''));

    const controls = W.group('Choose a wallpaper', [selected]);
    const list = W.group('Pictures / Wallpapers',
        [], `Local image, GIF, and video files in ${directory.get_parse_name()}`);
    let wallpaperRows = [];
    const updateRows = () => {
        for (const {use, path} of wallpaperRows) {
            const isSelected = settings.get_string('wallpaper-media') === path;
            use.label = isSelected ? 'Selected' : 'Use';
            use.sensitive = !isSelected;
        }
    };
    const rowsSignal = settings.connect('changed::wallpaper-media', updateRows);
    list.connect('destroy', () => settings.disconnect(rowsSignal));
    const actions = new Adw.ActionRow({
        title: 'Wallpaper folder',
        subtitle: 'Open ~/Pictures/Wallpapers to add or remove files',
    });
    const openFolder = new Gtk.Button({label: 'Open Folder', valign: Gtk.Align.CENTER});
    openFolder.connect('clicked', () => {
        try {
            directory.make_directory_with_parents(null);
        } catch (error) {
            if (!error.matches(Gio.IOErrorEnum, Gio.IOErrorEnum.EXISTS)) {
                W.toast(window, error.message);
                return;
            }
        }
        Gio.AppInfo.launch_default_for_uri_async(directory.get_uri(), null, null, (_app, result) => {
            try {
                Gio.AppInfo.launch_default_for_uri_finish(result);
            } catch (error) {
                W.toast(window, error.message);
            }
        });
    });
    const refresh = new Gtk.Button({label: 'Refresh', valign: Gtk.Align.CENTER});
    actions.add_suffix(openFolder);
    actions.add_suffix(refresh);
    controls.add(actions);
    page.add(controls);

    const refreshWallpapers = () => {
        for (const {row} of wallpaperRows)
            list.remove(row);
        wallpaperRows = [];
        try {
            const files = listWallpapers(directory);
            list.description = files.length ?
                `Choose a file from ${directory.get_parse_name()}` :
                `No supported files found in ${directory.get_parse_name()}. Choose a file or open the folder to add one.`;
            for (const file of files) {
                const row = new Adw.ActionRow({
                    title: file.name,
                    subtitle: isAnimatedWallpaper(file.path) ? 'Animated wallpaper' : 'Still image',
                });
                const use = new Gtk.Button({
                    label: settings.get_string('wallpaper-media') === file.path ? 'Selected' : 'Use',
                    sensitive: settings.get_string('wallpaper-media') !== file.path,
                    valign: Gtk.Align.CENTER,
                });
                use.connect('clicked', () => settings.set_string('wallpaper-media', file.path));
                row.add_suffix(use);
                list.add(row);
                wallpaperRows.push({row, use, path: file.path});
            }
            updateRows();
        } catch (error) {
            list.description = `Could not read ${directory.get_parse_name()}: ${error.message}`;
        }
    };
    refresh.connect('clicked', refreshWallpapers);
    page.add(list);
    refreshWallpapers();
    return page;
}
