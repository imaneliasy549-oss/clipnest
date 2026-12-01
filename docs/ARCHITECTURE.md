# Architecture

## Why an extension?

On Wayland, the clipboard belongs to the compositor. **Mutter does not implement either data-control protocol** (`wlr-data-control-unstable-v1` or `ext-data-control-v1`), so `wl-clipboard` and any background process that wants to read the clipboard directly does not work on GNOME. That's why the work is split:

```
┌──────────────────────────────┐         D-Bus          ┌────────────────────────┐
│ GNOME Shell extension (JS)   │  PushText / PushImage  │  clipnest daemon (Rust)│
│ the only piece allowed to    │ ─────────────────────► │  history in SQLite     │
│ read the clipboard in the    │                        │  GTK4/Adw panel        │
│ background                   │                        │                        │
└──────────────────────────────┘                        └────────────────────────┘
                                                                 ▲
                                              Super+Shift+V → clipnest toggle
```

- **Extension** — reads `St.Clipboard` every 400 ms (`St.Clipboard` has no change signal, so polling is required) and sends only when the value actually changed.
- **Daemon** — keeps history in `~/.local/share/clipnest/history.db`, shows the panel. Writing to the clipboard happens from the panel itself (while it has focus); because the daemon stays alive, the selection survives.
- **Shortcut** — a regular GNOME Custom Shortcut (default `Super+Shift+V`, changeable via `clipnest setup-shortcut --binding`). The activation token (`XDG_ACTIVATION_TOKEN`) is passed to the daemon so the panel actually takes keyboard focus.

## Why the daemon isn't started at login

The daemon is **D-Bus-activated, not started on login**: the unit is `Type=dbus` with `BusName=dev.clipnest.Daemon`, so the first call (a copy from the extension, or `clipnest toggle`) brings it up. `make install` writes a D-Bus activation file to `~/.local/share/dbus-1/services/dev.clipnest.Daemon.service` — the same thing `xdg-desktop-portal` does.

This is intentional. If the daemon started under `graphical-session.target`, GTK4 would initialize before the session was ready and touch `org.freedesktop.portal.Settings`; the GTK backend of that service dies with `cannot open display`, and from that moment every application that asks the portal for anything hangs behind the 25-second D-Bus timeout — to the point where opening Chrome or a terminal takes minutes. Deferring to the first copy makes that ordering impossible, because the daemon's only data source (the shell extension) doesn't exist until the shell is up.

The panel is also lazily constructed: no window exists until `Super+Shift+V`. `clipnest list` / `status` / `pick` never create a window, so they work in a headless environment too.

## Optional portal guard

Independent of ClipNest, you can harden the portal services themselves:

```bash
make install-portal-guard     # Restart=on-failure + TimeoutStartSec=30 for portal services
make uninstall-portal-guard   # revert
```

## Why nothing was captured in v0.2

`St.Clipboard` in GJS **has no `_finish` method**; `get_text` and `get_content` are callback-based:

```js
clipboard.get_text(St.ClipboardType.CLIPBOARD, (clipboard, text) => { ... });
clipboard.get_content(St.ClipboardType.CLIPBOARD, 'image/png', (clipboard, bytes) => { ... });
```

The earlier version called `get_text_finish` inside the callback, which doesn't exist; the exception was caught by a `try/catch` and silently swallowed, so **no text was captured at all**. Worse: image reads used the wrong signature `get_content(type, callback)`, which made the exception bubble out and the `_reading` flag stay `true` forever — meaning the first image copy put all capture to sleep until restart. Both paths are now called correctly and reads have a 3-second guard so a stuck transfer doesn't lock the poll loop.

Images are no longer stored as raw RGBA pixels: the encoding the application supplied (PNG/JPEG/…) is kept and GDK decodes it for display. A 1024×1024 image used to be ~4 MB; now it's typically a few hundred KB. Colors are correct too (R/B channel order no longer swapped).

## Auto-paste internals

With the default `panel_paste` setting, selecting a history entry by click or keyboard copies it and sends the paste shortcut after focus leaves the panel.

```
panel hides  ──►  focus returns  ──►  Portal RemoteDesktop  ──►  Ctrl+V
```

1. The panel hides, and the daemon checks focus every 30 ms. It allows up to 750 ms for the panel to release focus and gives the compositor another 120 ms to focus the next window. Reopening the panel or reaching the focus timeout cancels automatic paste.
2. The daemon requests a portal session with `CreateSession`, `SelectDevices(types=keyboard)` and `Start`. A paste request expires after two seconds in the portal worker, including time spent waiting for permission.
3. Keys go via `NotifyKeyboardKeysym`: `Control` down, `v`, `v` up, `Control` up — with 4 ms between them, because a modifier that arrives at the same time as its key is not always applied first.

The portal grant is keyboard-only (`types=keyboard`): no screen capture, no mouse. The panel always writes to both `CLIPBOARD` and `PRIMARY`, so middle-click paste works too.

## The push contract

`PushText` and `PushImage` answer `(accepted, reason)`. That is the only place where a copy can fail without the user noticing, so the answer travels back instead of staying on the daemon's stderr:

| reason | what happened |
| --- | --- |
| `text-too-big` / `image-too-big` | over `max_text_mb` / `max_image_mb` |
| `image-undecodable` | GTK could not decode it, so the panel would have nothing to draw |
| `capture-off` | that kind of capture is switched off (`max_*_mb = 0`) |
| `empty` | a cancelled copy |
| `skipped-app` | the copy came from an application in `skip_apps` - not a failure, the point of the list |
| `storage-error` | SQLite could not record the clipboard item |
| `capture-paused` | A timed pause prevented this copy from being written to history |

`PushTextFrom` / `PushImageFrom` are the same two calls with the window class of the focused window appended, which is what the skip list is matched against (`Config::skips_app`, case-insensitive substring either way, so `keepass` answers for `org.keepassxc.KeePassXC`). They are separate methods rather than an extra argument precisely so that neither side has to be updated first: an old daemon has no such method, the extension recognizes that one error (`isUnknownMethodError`, which deliberately does *not* match `ServiceUnknown` - the daemon simply not being up yet) and sends the older call; an old extension never asks for the new name at all. The name is a hint: it comes from `global.display.focus_window`, it is empty when the shell cannot tell, and an empty name records the copy exactly as before.

Both sides have to be able to be older than the other. An extension from before 0.9 ignores the extra out-arguments and behaves exactly as it did; a 0.9 extension reading a reply from an older daemon treats "no answer" as "kept", because inventing a refusal would be worse than missing one. The refusal is **not** retried: the fingerprint guard (`_lastKey`) is what stops the same clipboard content from being read and sent again every 400 ms, and clearing it on a refusal would mean transferring an oversized screenshot forever.

Counters live in the daemon (`Refusals`, additive method) and reach the user through `clipnest stats`, `doctor` and the settings window. The journal gets one line per kind.

## What an entry is

Classification is a pure function of the text, in `src/kind.rs`: a credential prefix, a
private-key header, a Luhn-valid card number, one long opaque token, an address, a link, or
plain text. Two properties make it usable rather than decorative:

- **it is derived from the same preview everything else uses**, so the icon, the tab badge
  and the filter cannot disagree with each other - there is one answer, computed the same
  way in the panel, in `clipnest list --tab`, and in the tally behind the badges;
- **it errs towards privacy.** Calling a password "text" shows it on a screen in a café;
  calling something a password only hides it behind one click. So a 24-character mixed-case
  token gets masked, and a base64 blob may be masked too - the README says so instead of
  claiming the guess is a guarantee.

The panel is a list of `Slice`s, not a list of entries: a heading, a saved snippet, or a
history entry at an index. Every operation (arrows, `Alt+1`..`Alt+9`, the context menu)
resolves through that, so a heading can never be selected into an action and a snippet is
never mistaken for the entry at the same position. Row positions are read from the row
itself when a menu is opened, because the list can be rebuilt while the menu is up.

## Storage and migrations

`~/.local/share/clipnest/history.db` is one SQLite file in WAL mode, at schema v3 (`SCHEMA_VERSION`; v3 adds `items.uses` and the `snippets` table). A migration is a set of writes wrapped in a single `BEGIN IMMEDIATE`, and before it starts it puts a copy of the old file next to the database (`history.pre-v3-migration.db`, written with `VACUUM INTO` so the write-ahead log is included - a plain file copy would miss what the daemon had written but not yet checkpointed). Every step is written so that running it twice changes nothing, because the way a migration gets *interrupted* is a crash, and the next run has to be able to finish what the first one started.

Reads and writes open the file differently, and the difference is load-bearing. The daemon and the writing CLI commands go through `open_at`, which migrates. The reading commands prefer `open_read_only_at`, because a read-only handle works while the daemon holds the database and cannot damage it. Such a handle cannot migrate, though - the migration is a set of writes - so a file this build has not upgraded is opened through the *write* path instead (`open_reader_at`). Without that, `clipnest list` on a 0.9.0 history whose daemon had not started since the upgrade opened the file happily and then answered `no such column: uses`, naming a column the user had never heard of. It is the same fallback the CLI already had for a file that does not exist yet, with the schema check standing in for the missing file.

## Search

Folding happens in Rust, in `src/search.rs`, not in SQL. There is no normalized column and no migration, because the alternative would be a schema change and a backfill for a feature whose cost is a few milliseconds: a `LIKE` over the whole table is still what finds an exact word, and the folded pass runs over a bounded window (2000 newest rows plus every pinned one, either pass ranked the same way).

The scoring has one property worth keeping: a literal match always beats a scattered one. The two live in disjoint bands (`LITERAL_FLOOR` = 500, scattered matches reach at most 400), so no penalty for a long entry can push a real match below a guess. Inside a band the order is: earlier match first, shorter entry first, word boundary before mid-word, and ties broken by `last_used_at`.

Highlighting is computed on the text that is actually drawn, and the ranges are mapped back through the fold (the folded copy has no harakat and no non-joiners in it, so the two index spaces differ). The text is escaped before Pango markup is added: a copied `<b>` stays a copied `<b>`.

## The panel's appearance

The palette is two Rust constants (`LIGHT`, `DARK`), not two stylesheets: each one is spliced into `@define-color` names by `css(dark)`, and the provider is reloaded on `AdwStyleManager::notify::dark`. Writing the colours down means they can be *measured* - `every_part_of_the_panel_is_readable_in_both_themes` computes the WCAG contrast ratio of every foreground/background pair in both themes, and `the_stylesheet_only_uses_colours_that_are_defined` fails on a `@name` that no theme defines (GTK otherwise falls back to `currentColor`, which is a readably wrong colour in one theme and an invisible one in the other, with no warning anywhere).

Opening and closing are a fade of the window plus a slide of the card inside it. A Wayland client cannot place its own toplevel, so animating the window's position is not on offer; animating the card's `margin-top` inside a transparent window is, and it reads the same at 130 ms. The easing curve is a pure function (`frame`) with a test that says the opacity never decreases and the offset never increases - an animation that overshoots is a visible glitch, and it is the kind of glitch that comes back when nobody is measuring.

## Settings and live reload

`~/.config/clipnest/config.ini` is the single source of truth; the settings window writes it through `Config::save_preserving`, which replaces values in place and leaves comments, blank lines, unknown lines and key order alone (atomic write: temporary file, then rename).

The daemon keeps its `Config` in a `RefCell` inside the `Store`, which is shared as an `Rc` by the panel and the D-Bus handlers - so there is no `&mut` to swap settings through, and a short borrow is all any caller needs. `Reload` re-reads the file, installs the new limits, trims what they no longer allow (a lowered limit takes effect now, not at the next copy) and answers with the settings and any unreadable lines.

`Status` also reports a fingerprint of the settings *in force*. That is what lets the CLI tell "the file says 30" from "the daemon is doing 30" and say so, which is the difference between a setting that looks applied and a setting that is.

## Right-to-left

The language is resolved once at startup (settings first, then `LC_ALL`/`LC_MESSAGES`/`LANG`) and stored in a process-wide atomic so `t()` needs no argument. `fa` sets `gtk::TextDirection::Rtl` on the default direction before any widget exists - once for the whole application, because a half-mirrored panel is worse than either direction on its own. The translation table is keyed by the English sentence, so a string nobody has translated yet reads as correct English instead of showing a key name.
