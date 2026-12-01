/**
 * The decisions the extension makes, with no GNOME in them.
 *
 * Everything here is a plain function over plain values: no `St`, no `GLib`,
 * no shell objects. That is on purpose - these are the parts where a mistake
 * costs a lost clipboard entry or a busy loop, and outside `extension.js` they
 * can be tested directly (see `extension/tests/units.js`, run by `make
 * test-extension`).
 *
 * The one thing the caller has to supply is the hash: gnome-shell gets
 * `GLib.compute_checksum_for_data`, the tests pass something small.
 */

/** How much of a large image is hashed to notice a repeat cheaply. */
export const FINGERPRINT_BYTES = 64 * 1024;

/** The lowest poll interval the extension will use, whatever the file says. */
export const MIN_POLL_INTERVAL_MS = 100;

// Also advertised by the GTK daemon when ClipNest owns the clipboard.
export const CLIPNEST_MIMETYPE = 'application/x-clipnest-selection';

/**
 * Up to this size an image is hashed as a whole, which cannot collide: two
 * different payloads of the same length can share their first and last 64 KiB,
 * and treating those as one entry would silently drop a copy.
 *
 * Above it the fingerprint keeps three slices (head, middle, tail) instead of
 * two. A transfer only happens at most once per poll, so the cost of hashing
 * 192 KiB per poll is dwarfed by the transfer itself; the ceiling exists to
 * keep the shell's per-poll work bounded, not because hashing is slow.
 */
export const FULL_HASH_LIMIT = 1024 * 1024;

/** The key for a text payload: the length plus a hash of the whole thing. */
export function textKey(text, checksum) {
    return `text:${text.length}:${checksum(text)}`;
}

/**
 * The key for an image: identical payloads must produce the same key (so a
 * repeat is not sent twice), and different payloads must not (so a copy is
 * never lost).
 */
export function imageKey(data, checksum, limits = {}) {
    const fullHashLimit = limits.fullHashLimit ?? FULL_HASH_LIMIT;
    const sliceBytes = limits.fingerprintBytes ?? FINGERPRINT_BYTES;
    if (data.length <= fullHashLimit) {
        return `image:full:${data.length}:${checksum(data)}`;
    }
    const last = data.length - sliceBytes;
    const middle = (last >> 1) - (sliceBytes >> 1);
    const head = data.subarray(0, sliceBytes);
    const middleSlice = data.subarray(middle, middle + sliceBytes);
    const tail = data.subarray(last);
    return `image:fast:${data.length}` +
        `:${checksum(head)}:${checksum(middleSlice)}:${checksum(tail)}`;
}

/**
 * Which image type to ask the clipboard for, most portable first.
 *
 * The order matters: the daemon stores whatever it is handed and pastes it back
 * byte for byte, so asking for PNG when the owner has one keeps a screenshot
 * lossless.
 */
export function pickImageMimetype(mimetypes, preferred) {
    for (const type of preferred) {
        if (mimetypes.includes(type))
            return type;
    }
    return mimetypes.find(type => type.startsWith('image/')) ?? null;
}

/**
 * The settings the daemon reports, applied over the ones in force.
 *
 * A missing or unusable value keeps what was there: the daemon started lazily,
 * so the first answers may well be incomplete, and a half-read answer must not
 * quietly disable clipboard capture. A poll interval below the floor is refused
 * for the same reason the daemon enforces one - this timer runs inside
 * gnome-shell.
 */
export function applyConfig(current, values, floor = MIN_POLL_INTERVAL_MS) {
    const next = {...current};
    if (Number.isFinite(values.max_text_bytes))
        next.maxTextBytes = values.max_text_bytes;
    if (Number.isFinite(values.max_image_bytes))
        next.maxImageBytes = values.max_image_bytes;
    if (Number.isFinite(values.max_items))
        next.maxItems = values.max_items;
    const interval = values.poll_interval_ms;
    if (Number.isFinite(interval) && interval >= floor)
        next.pollIntervalMs = interval;
    next.loaded = true;
    return next;
}

/**
 * Tracks which transfer may finish. A timed-out callback can still arrive
 * after its replacement has started.
 */
export class ClipboardRead {
    _active = null;

    pending(nowMicros, timeoutMs) {
        if (this._active && nowMicros - this._active.startedAt >= timeoutMs * 1000)
            this._active = null;
        return this._active !== null;
    }

    begin(startedAt) {
        this._active = { startedAt };
        return this._active;
    }

    finish(request) {
        if (this._active !== request)
            return false;
        this._active = null;
        return true;
    }
}

/**
 * `St.Clipboard.get_content` hands back a `GLib.Bytes` in some shell versions
 * and an already unwrapped `Uint8Array` in others.
 */
export function toByteArray(value) {
    if (!value)
        return null;
    if (value instanceof Uint8Array)
        return value;
    if (typeof value.get_data === 'function')
        return value.get_data();
    if (typeof value.toArray === 'function')
        return value.toArray();
    return null;
}

/** Whether a payload of this size is worth sending at all. */
export function withinLimit(length, limit) {
    return limit > 0 && length > 0 && length <= limit;
}

/**
 * The UTF-8 size of a string, in bytes.
 *
 * `String.prototype.length` counts UTF-16 code units, and the limits the daemon
 * publishes are bytes. Comparing the two directly is how a Persian or emoji
 * text passes this side's check at twice or three times the real size: the
 * daemon then refuses it, and the copy is lost with nothing said. On the BMP the
 * factors are 1, 2 and 3; a character outside it is a surrogate pair, four
 * bytes over two units.
 */
export function utf8Length(text) {
    let bytes = 0;
    for (const character of text) {
        const point = character.codePointAt(0);
        bytes += point < 0x80 ? 1 : point < 0x800 ? 2 : point < 0x10000 ? 3 : 4;
    }
    return bytes;
}

/**
 * Whether a text is small enough to hand to the daemon.
 *
 * The counting loop is skipped whenever it cannot change the answer: one UTF-16
 * code unit is never more than three bytes of UTF-8, so a text that passes at
 * three bytes per unit passes for real. That keeps the every-poll path (a short
 * copy, the common case) free of any allocation, and still measures exactly - not
 * approximately - the handful of large copies that reach the loop.
 */
export function textWithinLimit(text, limitBytes, byteLength = utf8Length) {
    if (limitBytes <= 0 || text.length === 0)
        return false;
    if (text.length * 3 <= limitBytes)
        return true;
    return byteLength(text) <= limitBytes;
}

/**
 * The D-Bus method that sends one kind of payload.
 *
 * The daemon grew `PushTextFrom`/`PushImageFrom` to receive the name of the
 * application a copy came from, which is what the user's skip list is matched
 * against. They are separate methods rather than an extra argument so that a
 * daemon from an older build still answers `PushText` - the extension asks for
 * the newer name, and falls back to this one when it does not exist (see
 * `isUnknownMethodError`).
 */
export function pushMethod(kind, withApp) {
    const base = kind === 'image' ? 'PushImage' : 'PushText';
    return withApp ? `${base}From` : base;
}

/**
 * The signature of that call: `(s)` for text and `(say)` for an image, each
 * with an extra string for the application name when it is being sent.
 */
export function pushSignature(kind, withApp) {
    const base = kind === 'image' ? 'say' : 's';
    return withApp ? `(${base}s)` : `(${base})`;
}

/**
 * Whether a D-Bus error means "that method does not exist", which is the one
 * error worth retrying differently: it is not a failure, it is a daemon that is
 * older than this extension. Anything else (the daemon restarting, a permission
 * problem) must keep its real answer.
 */
export function isUnknownMethodError(message) {
    if (typeof message !== 'string')
        return false;
    // `UnknownMethod` covers both spellings dbus-daemon produces - a missing
    // method and a missing interface - while `ServiceUnknown` (the daemon is not
    // running, which is the normal state at login) must not be mistaken for
    // either: retrying an older call would not help, and it would make this
    // extension stop trying the newer one for the rest of the session.
    return /unknownmethod|no such method|no such interface/i.test(message);
}

/**
 * The application name to send with a copy: the window class of the focused
 * window, trimmed and capped. An empty string means "we could not tell", and
 * the daemon then records the copy exactly as it would have before this existed.
 */
export function applicationOf(wmClass, limit = 128) {
    if (typeof wmClass !== 'string')
        return '';
    const trimmed = wmClass.trim();
    return trimmed.length > limit ? trimmed.slice(0, limit) : trimmed;
}

/**
 * Reads the daemon's answer to a push.
 *
 * Returns `null` when the payload was kept, and the reason as a string when it
 * was not. A daemon from an older build answers nothing at all, and an answer of
 * an unexpected shape must be treated as "kept": assuming a refusal here would
 * replace a working daemon's silence with a warning that is not true.
 */
export function refusalOf(reply) {
    if (!reply || typeof reply.deepUnpack !== 'function')
        return null;
    let accepted, reason;
    try {
        [accepted, reason] = reply.deepUnpack();
    } catch (e) {
        return null;
    }
    if (accepted !== false)
        return null;
    return typeof reason === 'string' && reason.length > 0 ? reason : 'refused';
}
