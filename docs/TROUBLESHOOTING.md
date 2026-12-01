# Troubleshooting

Start here:

```bash
clipnest doctor
```

Every line is ✅ / ⚠️ / ❌ and next to each issue is the command to fix it.

## Nothing is captured

```bash
clipnest status
systemctl --user restart clipnest
```

If the daemon isn't running, `list` / `get` / `stats` still read the database read-only.

## New images/text don't appear, old ones do

The extension in `gnome-shell` memory is the old version. GNOME Shell only reads extension code at session start.

**Log out and back in.**

## The shortcut doesn't work

```bash
clipnest setup-shortcut
```

`clipnest doctor` flags conflicts with GNOME's own shortcuts with ⚠️. For example `<Super>v` is taken by GNOME's `toggle-message-tray`; if you want it, unbind GNOME's first.

## Panel opens but doesn't take focus

The shortcut must be triggered by GNOME itself (not by running `clipnest toggle` in a terminal), otherwise the activation token (`XDG_ACTIVATION_TOKEN`) isn't passed and the panel can't grab the keyboard.

## `make install` succeeded but nothing changed

```bash
systemctl --user daemon-reload
systemctl --user restart clipnest
```

## After installing the `.deb`, nothing is captured

Did you run `clipnest setup`? Then, **log out and back in** once so GNOME Shell loads the new extension.

## `clipnest doctor` says the user manager doesn't know the unit

```bash
systemctl --user daemon-reload
```

`clipnest setup` does this automatically.

## `doctor` warns a user install shadows the package

```bash
make uninstall
```

**Never** `rm -rf` under `/usr` — that's the package itself.

## Settings don't take effect

```bash
clipnest config               # see effective values and the file path
clipnest reload               # put them in force without restarting
```

The daemon reads the settings file at startup and when it is asked to. `clipnest settings` asks for you; a hand-edited file needs `clipnest reload` (or a restart).

`clipnest config` and `clipnest doctor` both compare the fingerprint of the settings the daemon is *using* with the one on disk, and say so when they differ (`the daemon is still using the settings it started with`). Before 0.9 nothing said it, so an edited file looked applied while the old limits kept applying.

The extension re-reads limits from the daemon about every ten seconds.

## A copy was not recorded

```bash
clipnest stats                # refused 3 (3x image-too-big)
```

A line that begins with `refused` means the clipboard offered something the daemon would not keep. The reason is counted per kind:

- `text-too-big` / `image-too-big` — over `max_text_mb` / `max_image_mb`. Raise the limit (`clipnest settings`, then Apply) and `clipnest reload`.
- `image-undecodable` — GTK could not decode the payload, so its size was unknown.
- `capture-off` — `max_text_mb` or `max_image_mb` is `0`, which means "record none of this kind".
- `empty` — a cancelled copy, or a payload that arrived with nothing in it.
- `storage-error` — SQLite could not record the item. Check the related message in `journalctl --user -u clipnest`.

The count is per daemon run, and the journal has one line the first time each kind happens:

```bash
journalctl --user -u clipnest | grep "not recording"
```

Nothing is ever *silently* dropped: since 0.9 the extension is told `(accepted, reason)` for every push, and it logs the reason once so the same refusal does not repeat every 400 ms.

## Click copies but doesn't paste

```bash
clipnest paste-access
```

If the message says the screen is locked, unlock first. GNOME refuses RemoteDesktop sessions while the lock screen is up, and the portal just returns code 2 without explanation. ClipNest detects this with `org.gnome.ScreenSaver.GetActive` and tells you. Nothing is lost — the entry is on the clipboard and the next attempt creates a fresh session.

## `doctor` says `auto-paste: needs permission`

```bash
clipnest paste-access
```

Or set `paste_key = none` in `config.ini` to disable auto-paste and keep copy-only.

## `paste_key` changed but does nothing

```bash
systemctl --user restart clipnest
```

## Database is large

```bash
clipnest stats
clipnest vacuum
```

Also lower `image_budget_mb` in `config.ini`.

## `clipnest status` says the daemon version is old

```bash
systemctl --user restart clipnest
```

## Want to remove everything

```bash
# user install
make uninstall

# system package
clipnest remove-shortcut
gnome-extensions disable clipnest@clipnest.dev
sudo dpkg -r clipnest

# history (kept across installs on purpose)
rm -rf ~/.local/share/clipnest
```

## CI is red on a commit that was green locally

Usually the toolchain, not the code. The workflow installs the **latest stable**
Rust; a distribution's `rustc` is normally older, and a release in between can add
a lint that the local one has never heard of. That is how a green local `make check`
turned CI red: `clippy::question_mark` learned to see a `match` whose `Some` arm has
several statements, which is a shape `src/search.rs` had.

```bash
make check-stable           # the same clippy and rustfmt CI runs, if a newer toolchain is installed
rustc --version             # and compare it with what CI used in the failing run
```

With `rustup` the answer is `rustup toolchain install stable`, and `make check-stable`
finds it on its own. Without `rustup`, unpack a toolchain and point at it:

```bash
make check-stable STABLE_BIN=/path/to/rust-1.98.0/bin
```

When the two disagree, the newer toolchain decides: a check that only passes on the
older one is not a check. If you run the newer toolchain for just one file, keep its
build artifacts out of the way of your normal ones so the next `cargo build` is not a
full rebuild:

```bash
CARGO_TARGET_DIR=target/stable-check make check-stable STABLE_BIN=/path/to/rust-1.98.0/bin
```

## Notes

- While the daemon is running, **the clipboard is owned by it**; restarting the daemon clears the clipboard contents (the clipboard, not the history).
- The selected entry goes to both `CLIPBOARD` and `PRIMARY`, so regular paste and middle-click paste give the same entry.
- Before installing a freshly built `.deb`, run `make uninstall` first so a user install doesn't shadow it.
