/**
 * Unit tests for the clipboard logic the extension runs on every poll.
 *
 * These are the decisions that cost a lost copy when they are wrong, and they
 * used to be impossible to test: they lived inside a class that imports
 * gnome-shell. `make test-extension` runs this file with `gjs -m` (what the
 * extension actually runs on) or with node, whichever is installed.
 *
 *   gjs -m extension/tests/units.js
 */

import {
    ClipboardRead,
    FINGERPRINT_BYTES,
    FULL_HASH_LIMIT,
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
    utf8Length,
    withinLimit,
} from '../lib/clipboard.js';

// `print` is a gjs global and node has no such thing, so the same file can be
// run by either one without a build step in between.
const log = typeof print === 'function' ? print : console.log;

let failures = 0;
let checks = 0;

function ok(condition, what) {
    checks += 1;
    if (!condition) {
        failures += 1;
        log(`  FAIL ${what}`);
    }
}

function eq(actual, expected, what) {
    ok(actual === expected, `${what}: expected ${expected}, got ${actual}`);
}

function ne(actual, unexpected, what) {
    ok(actual !== unexpected, `${what}: both were ${unexpected}`);
}

/** A deterministic hash, small enough to write by hand. */
function checksum(value) {
    const bytes = typeof value === 'string' ? [...value].map(c => c.codePointAt(0) % 251) : value;
    let hash = 2166136261;
    for (const byte of bytes) {
        hash ^= byte;
        hash = Math.imul(hash, 16777619) >>> 0;
    }
    return hash.toString(16).padStart(8, '0');
}

function bytes(length, fill = 0) {
    return new Uint8Array(length).fill(fill);
}

function section(name) {
    log(`# ${name}`);
}

// ---------------------------------------------------------------------------
section('the same payload is not sent twice');

const shot = bytes(4096, 7);
eq(imageKey(shot, checksum), imageKey(shot.slice(), checksum), 'a repeated image has one key');
eq(textKey('hello', checksum), textKey('hello', checksum), 'a repeated text has one key');
ne(textKey('hello', checksum), textKey('hello ', checksum), 'a longer text is a new entry');
// Otherwise unicode would be fingerprinted from its UTF-16 length while the
// daemon counts bytes, and two different strings could share a key.
ne(textKey('👋', checksum), textKey('a', checksum), 'emoji and ascii are told apart');

// ---------------------------------------------------------------------------
section('two different images are never treated as one');

// The bug this pins down: a small image used to be fingerprinted from its length
// plus its first and last 64 KiB, so two screenshots that differ only in the
// middle - a cursor moved, a line of a terminal changed - collided, and the
// second copy was dropped in silence.
const smallA = bytes(4096, 1);
const smallB = bytes(4096, 1);
smallB[2048] = 9;
eq(smallA.length, smallB.length, 'the two payloads are the same size');
eq(smallA[0], smallB[0], 'and share their first byte');
ne(imageKey(smallA, checksum), imageKey(smallB, checksum), 'the middle is compared too');

// Large images keep a cheaper fingerprint - that is the point of the ceiling -
// but the middle slice means the same trick no longer works at any size.
const bigA = bytes(FULL_HASH_LIMIT + 1024, 3);
const bigB = bytes(FULL_HASH_LIMIT + 1024, 3);
// The middle of the payload, which the old length + head + tail fingerprint
// never looked at.
bigB[Math.floor(bigB.length / 2) - FINGERPRINT_BYTES / 2] = 42;
ne(imageKey(bigA, checksum), imageKey(bigB, checksum), 'a large image is compared past its ends');
ok(imageKey(bigA, checksum).startsWith('image:fast:'), 'a large image uses the cheap fingerprint');
ok(imageKey(smallA, checksum).startsWith('image:full:'), 'a small image is hashed whole');

// The three slices are probed, so a change between them is still missed. Saying
// so out loud is the difference between a documented limit and a surprise; the
// daemon hashes every byte it is handed, so nothing is lost once sent.
const edgeA = bytes(FULL_HASH_LIMIT + 1024, 5);
const edgeB = bytes(FULL_HASH_LIMIT + 1024, 5);
const unwatched = FINGERPRINT_BYTES + 512;
edgeB[unwatched] = 77;
eq(
    imageKey(edgeA, checksum),
    imageKey(edgeB, checksum),
    'the fingerprint only promises three slices of a large payload'
);

// ---------------------------------------------------------------------------
section('which type to ask for');

eq(
    pickImageMimetype(['text/plain', 'image/png'], ['image/png', 'image/jpeg']),
    'image/png',
    'png wins when the owner has it (it is lossless)'
);
eq(
    pickImageMimetype(['image/jpeg', 'image/png'], ['image/png', 'image/jpeg']),
    'image/png',
    'the preferred order decides, not the owner answer order'
);
eq(
    pickImageMimetype(['image/x-something'], ['image/png']),
    'image/x-something',
    'an unknown image type is still better than nothing'
);
eq(pickImageMimetype(['text/plain'], ['image/png']), null, 'no image, nothing to read');

// ---------------------------------------------------------------------------
section('the settings the daemon reports');

const base = {
    maxTextBytes: 1024,
    maxImageBytes: 2048,
    maxItems: 0,
    pollIntervalMs: 400,
    loaded: false,
};

const partial = applyConfig(base, {max_text_bytes: 512});
eq(partial.maxTextBytes, 512, 'a reported size is applied');
eq(partial.maxImageBytes, 2048, 'a missing size keeps its fallback');
eq(partial.loaded, true, 'the first answer marks the settings as loaded');

const nonsense = applyConfig(base, {
    max_text_bytes: Number.NaN,
    max_image_bytes: undefined,
    poll_interval_ms: 10,
});
eq(nonsense.maxTextBytes, 1024, 'a value that is not a number changes nothing');
eq(nonsense.pollIntervalMs, 400, 'an interval below the floor is refused');

eq(
    applyConfig(base, {poll_interval_ms: 250}).pollIntervalMs,
    250,
    'a sane interval is taken'
);

// ---------------------------------------------------------------------------
section('a transfer that never answers');

const read = new ClipboardRead();
eq(read.pending(0, 3000), false, 'nothing in flight');
const expired = read.begin(0);
eq(read.pending(1_000_000, 3000), true, 'still inside the timeout');
eq(read.pending(3_000_000, 3000), false, 'at the timeout the poller resumes');
const current = read.begin(3_000_000);
eq(read.finish(expired), false, 'a late callback is ignored');
eq(read.pending(4_000_000, 3000), true, 'the replacement read is still in flight');
const reenabled = new ClipboardRead();
const newSession = reenabled.begin(3_000_000);
eq(reenabled.finish(current), false, 'a previous session cannot complete a new read');
eq(reenabled.finish(newSession), true, 'the current callback is accepted');
eq(read.finish(current), true, 'the replacement callback is accepted');
eq(read.pending(4_000_000, 3000), false, 'the successful read released the poller');

// ---------------------------------------------------------------------------
section('unwrapping what the clipboard hands back');

const raw = bytes(8, 1);
eq(toByteArray(raw), raw, 'a Uint8Array is passed through');
eq(toByteArray({get_data: () => raw}), raw, 'GLib.Bytes is unwrapped');
eq(toByteArray({toArray: () => raw}), raw, 'other wrappers are unwrapped');
eq(toByteArray(null), null, 'nothing stays nothing');

// ---------------------------------------------------------------------------
section('sizes that are not worth sending');

ok(withinLimit(10, 100), 'a normal payload is sent');
ok(!withinLimit(10, 0), 'a limit of zero means the kind is off');
ok(!withinLimit(0, 100), 'an empty payload is not an entry');
ok(!withinLimit(101, 100), 'one byte over is over');

// ---------------------------------------------------------------------------
section('how many bytes a text really is');

// `text.length` counts UTF-16 code units; the daemon's limit is bytes. The two
// agree for ascii and disagree for everything else, which is how a copy used to
// pass this side's check, arrive at the daemon, get refused there, and vanish.
eq(utf8Length('hello'), 5, 'ascii is one byte per character');
eq(utf8Length('سلام'), 8, 'Persian is two bytes per character, not four units');
eq(utf8Length('😀'), 4, 'an emoji outside the BMP is four bytes over two units');
eq(utf8Length('aک😀'), 7, 'mixed text adds up');
eq(utf8Length(''), 0, 'nothing is no bytes');

ok(!textWithinLimit('x', 0), 'a limit of zero turns the kind off');
ok(!textWithinLimit('', 1024), 'an empty text is not an entry');
ok(textWithinLimit('hello', 1024), 'a small ascii text fits');
ok(!textWithinLimit('hello', 4), 'a small text over a small limit does not');
ok(textWithinLimit('hello', 5), 'exactly at the limit still fits');

// The case that was wrong: 400 Persian characters are 400 UTF-16 units - under a
// 1024 byte limit by the old count - but 800 bytes, which is not.
//   400 units -> 800 bytes, so a 500 byte limit is one the old check passed
//   (400 <= 500) and the real size does not (800 > 500).
eq('سلام'.repeat(100).length, 400, 'the UTF-16 length is what the old check used');
ok(!textWithinLimit('سلام'.repeat(100), 500), 'the real byte size decides');
ok(textWithinLimit('سلام'.repeat(100), 1024), 'the same text fits a limit it really fits');

// The counting loop must not run when it cannot change the answer: this is the
// every-poll path, and hashing megabytes of text on every tick is the kind of
// cost that only shows up on someone else's machine.
let counted = 0;
const counting = text => {
    counted += 1;
    return utf8Length(text);
};
ok(textWithinLimit('short', 1024 * 1024, counting), 'a short text is accepted');
eq(counted, 0, 'and it is accepted without counting any bytes');
ok(textWithinLimit('x'.repeat(400 * 1024), 1024 * 1024, counting), 'a long text is accepted');
eq(counted, 1, 'a long text is counted before it is accepted');

// ---------------------------------------------------------------------------
section('what the daemon says about a push');

// The daemon answers `(accepted, reason)`. Reading it wrong matters in both
// directions: a missed refusal is a copy lost in silence, and an invented one is
// a warning about something that worked.
eq(refusalOf(null), null, 'a daemon that answers nothing is assumed to have kept it');
eq(refusalOf({}), null, 'so is a reply of an unexpected shape');
eq(refusalOf({deepUnpack: () => { throw new Error('no such method'); }}), null,
    'an older daemon that cannot answer this method is not a refusal');
eq(refusalOf({deepUnpack: () => [true, '']}), null, 'accepted means accepted');
eq(refusalOf({deepUnpack: () => [false, 'image-too-big']}), 'image-too-big',
    'the reason travels back');
eq(refusalOf({deepUnpack: () => [false, '']}), 'refused',
    'a refusal without a reason is still a refusal');

// ---------------------------------------------------------------------------
section('the calls that carry an application name');

// The daemon grew `PushTextFrom`/`PushImageFrom` so the user's skip list can be
// matched against the application a copy came from. Sending the wrong signature
// is a copy the daemon never sees, so both spellings are checked here rather
// than discovered on a user's machine.
eq(pushMethod('text', true), 'PushTextFrom', 'text with an application name');
eq(pushMethod('text', false), 'PushText', 'text without one, for an older daemon');
eq(pushMethod('image', true), 'PushImageFrom', 'an image with an application name');
eq(pushMethod('image', false), 'PushImage', 'an image without one');
eq(pushSignature('text', true), '(ss)', 'text and a name');
eq(pushSignature('text', false), '(s)', 'text alone');
eq(pushSignature('image', true), '(says)', 'mimetype, bytes and a name');
eq(pushSignature('image', false), '(say)', 'mimetype and bytes');

// Only "there is no such method" is worth retrying another way: everything else
// is the daemon being unavailable, which must keep its own answer.
ok(isUnknownMethodError('GDBus.Error:org.freedesktop.DBus.Error.UnknownMethod: No such method PushTextFrom'),
    'an unknown method is recognized');
ok(isUnknownMethodError('org.freedesktop.DBus.Error.UnknownMethod: No such interface "dev.clipnest.Daemon" on object at path /dev/clipnest/Daemon'),
    'so is a missing interface, which is what an old daemon answers');
ok(!isUnknownMethodError('org.freedesktop.DBus.Error.ServiceUnknown: not provided by any .service file'),
    'a missing daemon is not an unknown method');
ok(!isUnknownMethodError('GDBus.Error:org.freedesktop.DBus.Error.NoReply'),
    'neither is a timeout');
ok(!isUnknownMethodError(undefined), 'and nothing at all is not one either');

// The application name is only ever a hint, so a missing one is an empty string
// rather than a refusal to send.
eq(applicationOf('org.gnome.Nautilus'), 'org.gnome.Nautilus', 'the window class is sent as it is');
eq(applicationOf('  keepassxc  '), 'keepassxc', 'surrounding space is not part of a name');
eq(applicationOf(null), '', 'no window means no name');
eq(applicationOf(undefined), '', 'and neither does an empty shell');
eq(applicationOf('x'.repeat(400)).length, 128, 'a silly-long name is capped');

log('');
if (failures === 0) {
    log(`All ${checks} extension checks passed.`);
} else {
    log(`${failures} of ${checks} extension checks failed.`);
    // `import.meta` is not available in a plain gjs script, so the exit code is
    // set the portable way: an uncaught throw.
    throw new Error(`${failures} extension checks failed`);
}
