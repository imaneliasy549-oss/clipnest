#!/bin/sh
# ClipNest, installed for the current user: no root, no package manager, no
# distribution in particular. Everything goes where the XDG specification says
# it should, and the last step is `clipnest setup`, which does the parts only the
# user can do (enabling the shell extension, registering the shortcut).
#
# The same files as a package would place, just inside $HOME. Do not run this on
# top of the distribution package: a copy under ~/.local shadows the packaged one
# (it comes first in $PATH, and gnome-shell reads ~/.local/share first), which is
# exactly the confusion `clipnest doctor` warns about.

set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
uuid=clipnest@clipnest.dev

if ! "$here/bin/clipnest" version; then
    printf '%s\n' 'ClipNest could not start. Check GTK 4, libadwaita, SQLite and libc, or build from source.' >&2
    exit 1
fi
case "${1:-}" in
    --check) exit 0 ;;
    '') ;;
    *) printf '%s\n' 'usage: ./install.sh [--check]' >&2; exit 2 ;;
esac
if [ "$(id -u)" -eq 0 ]; then
    printf '%s\n' 'Run the installer as the desktop user.' >&2
    exit 1
fi
if [ -x /usr/bin/clipnest ]; then
    printf '%s\n' 'ClipNest is installed system-wide. Update that package through your package manager.' >&2
    exit 1
fi

xdg() {
    # $1: variable name, $2: the ~/.local default for it.
    eval "value=\${$1:-}"
    case $value in
        /*) printf '%s\n' "$value" ;;
        *) printf '%s\n' "$HOME/$2" ;;
    esac
}

data=$(xdg XDG_DATA_HOME .local/share)
config=$(xdg XDG_CONFIG_HOME .config)
bin="$HOME/.local/bin/clipnest"

# `systemctl` and `gnome-extensions` are deliberately not required: setup
# reports what to do by hand when either is missing, and a machine without them
# can still have the files in place.
require() {
    command -v "$1" >/dev/null 2>&1 || {
        echo "clipnest: '$1' is missing" >&2
        exit 1
    }
}
require install
require sed

install -d "$(dirname "$bin")" \
    "$data/dbus-1/services" \
    "$config/systemd/user" \
    "$data/gnome-shell/extensions/$uuid"

staged=$(mktemp "$bin.XXXXXX")
trap 'rm -f -- "$staged"' EXIT
trap 'exit 1' HUP INT TERM
install -m755 "$here/bin/clipnest" "$staged"
mv -f "$staged" "$bin"
install -m644 "$here/data/clipnest.service" "$config/systemd/user/clipnest.service"
# The D-Bus activation file names the binary that starts the daemon, so its path
# is filled in here instead of being guessed at build time.
escaped_bin=$(printf '%s' "$bin" | sed 's/[\\"]/\\&/g; s/[\\&|]/\\&/g')
sed "s|@BIN@|\"$escaped_bin\"|" "$here/data/dev.clipnest.Daemon.service" \
    > "$data/dbus-1/services/dev.clipnest.Daemon.service"
install -m644 "$here/data/gnome-shell/$uuid/metadata.json" \
    "$here/data/gnome-shell/$uuid/extension.js" \
    "$data/gnome-shell/extensions/$uuid/"
install -Dm644 "$here/data/gnome-shell/$uuid/lib/clipboard.js" \
    "$data/gnome-shell/extensions/$uuid/lib/clipboard.js"

# A desktop file and an icon give the panel a name and a picture in the shell's
# window list; without them it is an anonymous window. Its Exec line is filled in
# for the same reason as the D-Bus service above: there is no /usr/bin/clipnest
# in an installation that lives in $HOME.
install -d "$data/applications"
sed "s|/usr/bin/clipnest|\"$escaped_bin\"|" "$here/data/clipnest.desktop" \
    > "$data/applications/clipnest.desktop"
install -d "$data/icons/hicolor/scalable/apps"
install -m644 "$here/data/dev.clipnest.Panel.svg" \
    "$data/icons/hicolor/scalable/apps/dev.clipnest.Panel.svg"

echo "installed $bin"
echo

# systemd caches unit files it has already read.
if command -v systemctl >/dev/null 2>&1; then
    systemctl --user daemon-reload || true
fi

# Set up the current GNOME account. Paste access is requested on demand.
if ! "$bin" setup --no-paste-prompt; then
    printf 'Files were installed. In a GNOME desktop session run:\n  "%s" setup --no-paste-prompt\n' "$bin" >&2
    exit 1
fi

echo
echo "ClipNest is installed. Log out and back in once so gnome-shell loads the"
echo "extension. Open ClipNest from the app menu or use Super+Shift+V."
echo "Check the installation with: \"$bin\" doctor"
