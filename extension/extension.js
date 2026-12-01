import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

// The decisions themselves live in `./lib/clipboard.js`, without a single GNOME
// import, so they can be tested outside the shell. What is left here is the part
// that genuinely needs gnome-shell: the clipboard object, the timer and D-Bus.
import {
    CLIPNEST_MIMETYPE,
    ClipboardRead,
    applicationOf,
    applyConfig,
    imageKey,
    isUnknownMethodError,
    pickImageMimetype,
    pushMethod,
    pushSignature,
    refusalOf,
    textKey,
    textWithinLimit,
    toByteArray,
    withinLimit,
} from './lib/clipboard.js';

const BUS_NAME = 'dev.clipnest.Daemon';
const OBJECT_PATH = '/dev/clipnest/Daemon';
const INTERFACE = 'dev.clipnest.Daemon';
const POLL_INTERVAL_MS = 400;
/** A transfer that never answers must not stall the poller forever. */
const READ_TIMEOUT_MS = 3000;
const MAX_TEXT_BYTES = 1024 * 1024;
const MAX_IMAGE_BYTES = 8 * 1024 * 1024;
/**
 * The two sizes above are fallbacks: they are the daemon's own defaults, and
 * they are only used until the daemon answers. The real numbers come from the
 * settings file, through the `Config` call below - a setting that could not
 * change what this extension sends would be a lie, because an image the
 * extension drops never reaches the daemon that would have accepted it.
 */
/** How often to ask for the settings until the daemon answers. */
const CONFIG_RETRY_TICKS = 5;
/** How often to ask again afterwards, so an edit takes effect within seconds. */
const CONFIG_REFRESH_TICKS = 25;

/** Mimetypes St.Clipboard.get_text() can hand back. */
const TEXT_MIMETYPES = ['text/plain;charset=utf-8', 'UTF8_STRING', 'text/plain', 'STRING'];
/** Images we would rather store, most portable first. */
const IMAGE_MIMETYPES = ['image/png', 'image/jpeg', 'image/webp', 'image/tiff', 'image/bmp'];

/**
 * On Wayland the clipboard is owned by the compositor, and Mutter implements no
 * data-control protocol, so a background process cannot read it. This extension
 * lives inside gnome-shell, which does own the selection, and forwards every
 * change to the ClipNest daemon over D-Bus.
 *
 * Two things are easy to get wrong here:
 *
 * 1. `St.Clipboard` has no `changed` signal, so we poll. Its read methods are
 *    plain callback APIs — `get_text(type, callback)` and
 *    `get_content(type, mimetype, callback)` — and **there is no
 *    `get_text_finish`/`get_content_finish`** in GJS (only the C
 *    `StClipboardCallbackFunc` is exported). Calling a `_finish` method throws,
 *    so the callback arguments have to be used directly.
 * 2. A callback read may never answer (a hung owner, a paste that was cancelled).
 *    Each read has a deadline and a handle so a late callback cannot complete
 *    a newer read.
 * 3. How big a payload may be, and how often to look, are the daemon's settings
 *    rather than this file's constants. `_loadConfig` asks for them over D-Bus
 *    and keeps asking until the daemon answers, because it is started lazily.
 */
export default class ClipNestExtension extends Extension {
    enable() {
        this._clipboard = St.Clipboard.get_default();
        this._bus = Gio.DBus.session;
        this._lastDelivery = null;
        this._read = new ClipboardRead();
        this._calls = new Gio.Cancellable();
        this._configPending = false;
        this._warnedDaemon = false;
        this._configTicks = 0;
        // The last payload the daemon refused, so the same complaint is logged
        // once instead of on every poll.
        this._refusedKey = null;
        this._refusedReason = null;
        this._enabled = true;
        // Whether the daemon knows the calls that carry an application name.
        // Cleared for good if it answers "unknown method", so the fallback costs
        // one round trip once rather than on every copy.
        this._appAware = true;
        // The fallbacks are the daemon's own defaults; the real numbers arrive
        // through `_loadConfig`. They live in one object now so the pure
        // `applyConfig` can update them as a whole.
        this._settings = {
            maxTextBytes: MAX_TEXT_BYTES,
            maxImageBytes: MAX_IMAGE_BYTES,
            maxItems: 0,
            pollIntervalMs: POLL_INTERVAL_MS,
            loaded: false,
        };
        this._armTimer();
        this._loadConfig();
    }

    _armTimer() {
        if (this._timerId)
            GLib.source_remove(this._timerId);
        this._timerId = GLib.timeout_add(
            GLib.PRIORITY_DEFAULT,
            this._settings.pollIntervalMs,
            () => {
                this._poll();
                return GLib.SOURCE_CONTINUE;
            });
    }

    disable() {
        this._enabled = false;
        const calls = this._calls;
        this._calls = null;
        calls.cancel();
        if (this._timerId) {
            GLib.source_remove(this._timerId);
            this._timerId = 0;
        }
        this._clipboard = null;
        this._bus = null;
        this._lastDelivery = null;
        this._read = null;
        this._refusedKey = null;
        this._refusedReason = null;
        this._settings.loaded = false;
    }

    /**
     * Asks the daemon for the settings that decide what gets sent, and for how
     * often to look. Sizes arrive in bytes and the interval in milliseconds;
     * whatever is missing keeps its fallback.
     */
    _loadConfig() {
        if (!this._bus || this._configPending)
            return;
        const calls = this._calls;
        this._configPending = true;
        try {
            this._bus.call(
                BUS_NAME, OBJECT_PATH, INTERFACE, 'Config', null, null,
                Gio.DBusCallFlags.NONE, 2000, calls,
                (connection, result) => {
                    if (this._calls !== calls)
                        return;
                    this._configPending = false;
                    let pairs;
                    try {
                        // One out-argument: an array of [key, value] pairs.
                        [pairs] = connection.call_finish(result).deepUnpack();
                    } catch (e) {
                        // The daemon is not up yet; another attempt is scheduled.
                        return;
                    }
                    const values = {};
                    for (const [key, value] of pairs)
                        values[key] = Number.parseInt(value, 10);
                    this._applyConfig(values);
                });
        } catch (e) {
            this._configPending = false;
            logError(e, 'ClipNest: cannot ask the daemon for its settings');
        }
    }

    _applyConfig(values) {
        const before = this._settings;
        this._settings = applyConfig(before, values);
        if (this._settings.pollIntervalMs !== before.pollIntervalMs)
            this._armTimer();
    }

    _poll() {
        if (!this._enabled || !this._clipboard || !this._bus)
            return;

        this._configTicks += 1;
        const due = this._settings.loaded ? CONFIG_REFRESH_TICKS : CONFIG_RETRY_TICKS;
        if (this._configTicks >= due) {
            this._configTicks = 0;
            this._loadConfig();
        }

        if (this._read.pending(GLib.get_monotonic_time(), READ_TIMEOUT_MS))
            return;

        let mimetypes = [];
        try {
            mimetypes = this._clipboard.get_mimetypes(St.ClipboardType.CLIPBOARD) ?? [];
        } catch (e) {
            return;
        }
        if (mimetypes.length === 0 || mimetypes.includes(CLIPNEST_MIMETYPE)) {
            this._lastDelivery = null;
            return;
        }

        // Text wins when the owner offers both: copying a cell out of a
        // spreadsheet or a link out of a browser should land as text, not as a
        // rendered image of it.
        if (this._settings.maxTextBytes > 0 &&
            mimetypes.some(type => TEXT_MIMETYPES.includes(type))) {
            this._readText();
            return;
        }

        // A size of zero means "do not record this kind", so there is no point
        // in transferring the payload at all.
        if (this._settings.maxImageBytes > 0) {
            const image = pickImageMimetype(mimetypes, IMAGE_MIMETYPES);
            if (image) {
                this._readImage(image);
                return;
            }
        }
        this._lastDelivery = null;
    }

    _readText() {
        const app = this._focusedApp();
        const read = this._read.begin(GLib.get_monotonic_time());
        try {
            this._clipboard.get_text(St.ClipboardType.CLIPBOARD, (_clipboard, text) => {
                if (!this._read?.finish(read))
                    return;
                // Bytes, not UTF-16 units: the limit arrives over D-Bus as a byte
                // count, and a mismatch is a copy the daemon refuses while this
                // side believes it sent something acceptable.
                if (!text || !textWithinLimit(text, this._settings.maxTextBytes)) {
                    if (text)
                        this._reportRefusal(textKey(text, this._checksum.bind(this)),
                            `text over the ${this._settings.maxTextBytes} byte limit`);
                    return;
                }

                const key = textKey(text, this._checksum.bind(this));
                this._offer('text', { text }, key, app);
            });
        } catch (e) {
            this._read?.finish(read);
            logError(e, 'ClipNest: reading the clipboard text failed');
        }
    }

    _readImage(mimetype) {
        const app = this._focusedApp();
        const read = this._read.begin(GLib.get_monotonic_time());
        try {
            this._clipboard.get_content(St.ClipboardType.CLIPBOARD, mimetype,
                (_clipboard, bytes) => {
                    if (!this._read?.finish(read))
                        return;
                    const data = toByteArray(bytes);
                    if (!data)
                        return;

                    const key = `${mimetype}:${imageKey(data, this._checksum.bind(this))}`;
                    if (!withinLimit(data.length, this._settings.maxImageBytes)) {
                        this._reportRefusal(key, `image over the ${this._settings.maxImageBytes} byte limit`);
                        return;
                    }
                    this._offer('image', { mimetype, data }, key, app);
                });
        } catch (e) {
            this._read?.finish(read);
            logError(e, 'ClipNest: reading the clipboard image failed');
        }
    }

    /**
     * The hash everything else is built from. GNOME's own implementation when it
     * is there, a length-based fallback when it is not - see `lib/clipboard.js`
     * for how the result is used, and why small images are hashed whole.
     */
    _checksum(value) {
        try {
            if (typeof value === 'string')
                return GLib.compute_checksum_for_string(GLib.ChecksumType.SHA256, value, -1);
            return GLib.compute_checksum_for_data(GLib.ChecksumType.SHA256, value);
        } catch (e) {
            // Cheap fallback: still good enough to detect a repeated change.
            return `len-${value.length}`;
        }
    }

    /**
     * The window class of whatever has the keyboard, which is the application
     * the copy almost certainly came from.
     *
     * It is a best guess and it says so: a copy from a menu that had just taken
     * focus, or from a window on another workspace, reports the wrong name - and
     * an empty answer simply means "no name", which records the copy the way the
     * daemon did before this existed. Nothing here blocks on the answer.
     */
    _focusedApp() {
        try {
            const win = global.display.focus_window;
            if (!win)
                return '';
            return applicationOf(win.get_wm_class() ?? '');
        } catch (e) {
            // A shell without a focus window (the overview, a lock screen).
            return '';
        }
    }

    _offer(kind, values, key, app) {
        if (key === this._lastDelivery?.key)
            return;
        const delivery = { key };
        this._lastDelivery = delivery;
        this._send(kind, values, delivery, app);
    }

    /**
     * Sends one payload, and reads what the daemon says about it.
     *
     * A push answers `(accepted, reason)`. A refusal must **not** clear
     * the fingerprint: that guard is what stops the same clipboard content from being
     * read and sent again on the next poll, which for an oversized screenshot
     * would mean transferring megabytes every 400 ms forever. The refusal is
     * reported once instead, and stays reported until the clipboard changes.
     *
     * The application name is sent when the daemon knows how to receive it; a
     * daemon that does not is asked the older way on the spot, so the two
     * versions can be installed in either order.
     */
    _send(kind, values, delivery, app) {
        const calls = this._calls;
        const withApp = this._appAware && app.length > 0;
        const method = pushMethod(kind, withApp);
        const signature = pushSignature(kind, withApp);
        const args = kind === 'image' ? [values.mimetype, values.data] : [values.text];
        if (withApp)
            args.push(app);

        try {
            this._bus.call(
                BUS_NAME, OBJECT_PATH, INTERFACE, method,
                new GLib.Variant(signature, args), null,
                Gio.DBusCallFlags.NONE, 2000, calls,
                (connection, result) => {
                    if (this._calls !== calls)
                        return;
                    let reply;
                    try {
                        reply = connection.call_finish(result);
                    } catch (e) {
                        // A daemon from an older build has no such method: it is
                        // not a failure, and the copy is worth sending again the
                        // way that daemon understands.
                        if (withApp && isUnknownMethodError(e.message)) {
                            this._appAware = false;
                            this._send(kind, values, delivery, '');
                            return;
                        }
                        // The daemon may simply not be up yet: forget the
                        // fingerprint so the next poll sends this payload again.
                        if (this._lastDelivery === delivery)
                            this._lastDelivery = null;
                        if (!this._warnedDaemon) {
                            this._warnedDaemon = true;
                            log(`ClipNest: cannot reach the daemon (${e.message}); ` +
                                'is clipnest.service running?');
                        }
                        return;
                    }
                    this._warnedDaemon = false;
                    const reason = refusalOf(reply);
                    if (reason && reason !== 'capture-paused')
                        this._reportRefusal(delivery.key, reason);
                });
        } catch (e) {
            if (this._lastDelivery === delivery)
                this._lastDelivery = null;
            logError(e, 'ClipNest: cannot talk to the daemon');
        }
    }

    /**
     * Says, once per payload, that the daemon did not keep it.
     *
     * The daemon counts these too (`clipnest stats`), but the journal line is
     * what a user finds while it is still happening - and if the refusal came
     * from this side, before anything was sent, the daemon never saw it at all.
     */
    _reportRefusal(key, reason) {
        if (this._refusedKey === key && this._refusedReason === reason)
            return;
        this._refusedKey = key;
        this._refusedReason = reason;
        log(`ClipNest: this copy was not recorded (${reason}). ` +
            "Run 'clipnest stats' to count these and 'clipnest config' for the limits.");
    }
}
