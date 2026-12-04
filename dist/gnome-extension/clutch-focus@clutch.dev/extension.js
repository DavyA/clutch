// Reports the focused window's WM class to clutchd (per-app button profiles).
// Wayland gives clients no way to see the focused window, so the shell must tell us.
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

export default class ClutchFocus extends Extension {
    enable() {
        this._sock = GLib.build_filenamev([GLib.get_user_runtime_dir(), 'clutch.sock']);
        this._id = global.display.connect('notify::focus-window', () => this._send());
        this._send();
    }

    disable() {
        global.display.disconnect(this._id);
        this._id = 0;
    }

    _send() {
        const w = global.display.focus_window;
        const app = (w?.get_wm_class() ?? '').toLowerCase();
        const msg = JSON.stringify({id: 0, method: 'set_active_app', params: {app}}) + '\n';
        const client = new Gio.SocketClient();
        client.connect_async(new Gio.UnixSocketAddress({path: this._sock}), null, (c, res) => {
            try {
                const conn = c.connect_finish(res);
                conn.get_output_stream().write_all(new TextEncoder().encode(msg), null);
                conn.close(null);
            } catch (_) {
                // clutchd not running: nothing to do.
            }
        });
    }
}
