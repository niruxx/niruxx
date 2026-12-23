// SPDX-License-Identifier: GPL-3.0-or-later
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {isAnimatedWallpaper} from './wallpaperModel.js';

export class Wallpaper {
    constructor(settings) {
        this._settings = settings;
        this._generation = 0;
        this._group = Main.layoutManager._backgroundGroup;
        this._settingsSignal = settings.connect('changed::wallpaper-media', () => this._sync());
        this._monitorSignal = Main.layoutManager.connect('monitors-changed', () => this._resize());
        this._sync();
    }

    _sync() {
        const path = this._settings.get_string('wallpaper-media');
        if (!path) {
            this._stopPlayback();
            this._removeActor();
            return;
        }

        const file = Gio.File.new_for_path(path);
        if (!isAnimatedWallpaper(path)) {
            this._stopPlayback();
            this._removeActor();
            this._setStillWallpaper(file.get_uri());
            return;
        }

        this._startPlayback(file);
    }

    _setStillWallpaper(uri) {
        try {
            const background = new Gio.Settings({schema_id: 'org.gnome.desktop.background'});
            background.set_string('picture-uri', uri);
            if (background.settings_schema.has_key('picture-uri-dark'))
                background.set_string('picture-uri-dark', uri);
        } catch (error) {
            this._report(error);
        }
    }

    _ensureActor(Cogl) {
        if (this._actor)
            return;
        this._image = Clutter.Image.new();
        this._actor = new St.Widget({
            name: 'orbit-animated-wallpaper',
            reactive: false,
            x: 0,
            y: 0,
            width: global.stage.width,
            height: global.stage.height,
            content: this._image,
            content_gravity: Clutter.ContentGravity.RESIZE_ASPECT,
        });
        this._pixelFormat = Cogl.PixelFormat.RGBA_8888;
        this._group.add_child(this._actor);
        this._group.set_child_above_sibling(this._actor, null);
        this._actor.hide();
    }

    async _startPlayback(file) {
        if (this._pipeline && this._playingFile?.equal(file))
            return;

        this._stopPlayback();
        const generation = this._generation;
        try {
            const [{default: Gst}, {default: Cogl}] = await Promise.all([
                import('gi://Gst?version=1.0'),
                import('gi://Cogl'),
            ]);
            if (this._destroyed || generation !== this._generation)
                return;

            this._lastError = null;
            Gst.init(null);
            this._ensureActor(Cogl);
            const pipeline = Gst.ElementFactory.make('playbin', 'orbit-wallpaper-player');
            const sink = Gst.ElementFactory.make('appsink', 'orbit-wallpaper-frames');
            if (!pipeline || !sink)
                throw new Error('GStreamer playbin or appsink is unavailable');

            sink.set_property('caps', Gst.Caps.from_string(
                'video/x-raw,format=RGBA,pixel-aspect-ratio=1/1'));
            sink.set_property('max-buffers', 1);
            sink.set_property('drop', true);
            pipeline.set_property('uri', file.get_uri());
            pipeline.set_property('video-sink', sink);
            pipeline.set_property('volume', 0);

            const bus = pipeline.get_bus();
            bus.add_signal_watch();
            const busSignal = bus.connect('message', (_bus, message) => {
                if (pipeline !== this._pipeline)
                    return;
                if (message.type === Gst.MessageType.ERROR) {
                    const [error] = message.parse_error();
                    this._report(error);
                    this._stopPlayback();
                } else if (message.type === Gst.MessageType.EOS) {
                    this._loopPlayback(pipeline, Gst);
                }
            });

            this._pipeline = pipeline;
            this._Gst = Gst;
            this._bus = bus;
            this._busSignal = busSignal;
            this._playingFile = file;
            if (pipeline.set_state(Gst.State.PLAYING) === Gst.StateChangeReturn.FAILURE)
                throw new Error(`Could not play ${file.get_basename()}`);
            this._frameTimer = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 33,
                () => this._pollFrame(sink, pipeline));
        } catch (error) {
            if (generation === this._generation) {
                this._stopPlayback();
                this._report(error);
            }
        }
    }

    _pollFrame(sink, pipeline) {
        if (pipeline !== this._pipeline) {
            this._frameTimer = 0;
            return GLib.SOURCE_REMOVE;
        }
        try {
            const sample = sink.emit('try-pull-sample', 0);
            if (!sample)
                return GLib.SOURCE_CONTINUE;
            const structure = sample.get_caps().get_structure(0);
            const width = structure.get_value('width');
            const height = structure.get_value('height');
            const buffer = sample.get_buffer();
            if (!this._image.set_data(buffer.extract_dup(0, buffer.get_size()),
                this._pixelFormat, width, height, width * 4))
                throw new Error('Could not render a decoded wallpaper frame');
            this._actor.show();
        } catch (error) {
            this._frameTimer = 0;
            this._report(error);
            this._stopPlayback();
            return GLib.SOURCE_REMOVE;
        }
        return GLib.SOURCE_CONTINUE;
    }

    _loopPlayback(pipeline, Gst) {
        if (pipeline.seek_simple(Gst.Format.TIME,
            Gst.SeekFlags.FLUSH | Gst.SeekFlags.KEY_UNIT, 0))
            return;
        pipeline.set_state(Gst.State.READY);
        GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
            if (pipeline === this._pipeline)
                pipeline.set_state(Gst.State.PLAYING);
            return GLib.SOURCE_REMOVE;
        });
    }

    _resize() {
        if (this._actor) {
            this._actor.set_position(0, 0);
            this._actor.set_size(global.stage.width, global.stage.height);
        }
    }

    _stopPlayback() {
        this._generation = (this._generation ?? 0) + 1;
        this._actor?.hide();
        if (this._frameTimer) {
            GLib.source_remove(this._frameTimer);
            this._frameTimer = 0;
        }
        if (this._busSignal) {
            this._bus.disconnect(this._busSignal);
            this._bus.remove_signal_watch();
        }
        this._bus = null;
        this._busSignal = 0;
        if (this._pipeline && this._Gst) {
            this._pipeline.set_state(this._Gst.State.NULL);
            this._pipeline = null;
        }
        this._playingFile = null;
        this._Gst = null;
    }

    _removeActor() {
        this._actor?.destroy();
        this._actor = null;
        this._image = null;
        this._pixelFormat = null;
    }

    _report(error) {
        if (!this._destroyed && error.message !== this._lastError) {
            this._lastError = error.message;
            Main.notifyError('Orbit Wallpaper', error.message);
        }
    }

    destroy() {
        this._destroyed = true;
        this._settings.disconnect(this._settingsSignal);
        Main.layoutManager.disconnect(this._monitorSignal);
        this._stopPlayback();
        this._removeActor();
        this._settings = null;
    }
}
