#!/bin/sh
# Install a tagged ClipNest release for the current Linux user.
set -eu

repository=https://github.com/imaneliasy549-oss/clipnest
mode=auto
tag=
check=0
dependencies=0

die() { printf 'ClipNest: %s\n' "$*" >&2; exit 1; }

while [ "$#" -gt 0 ]; do
    case "$1" in
        --version)
            [ "$#" -ge 2 ] || die 'usage: --version vX.Y.Z'
            tag="v${2#v}"
            shift
            ;;
        --source) mode=source ;;
        --deps) dependencies=1 ;;
        --check) check=1 ;;
        --help|-h)
            cat <<'HELP'
Usage: sh install.sh [--version vX.Y.Z] [--source] [--deps] [--check]
  --version  Install a specific release (default: latest).
  --source   Build the release using the local Rust toolchain.
  --deps     Ask the system package manager to install missing libraries.
  --check    Download and check the release without installing ClipNest.
HELP
            exit 0
            ;;
        *) die "unknown option: $1" ;;
    esac
    shift
done

[ "$(uname -s)" = Linux ] || die 'this installer runs on Linux'
[ "$check" -eq 1 ] || [ "$(id -u)" -ne 0 ] || die 'run this installer as the desktop user'
[ "$check$dependencies" != 11 ] || die '--check cannot install dependencies'
if [ "$check" -eq 0 ] && [ -x /usr/bin/clipnest ]; then
    die 'ClipNest is installed system-wide. Update it with its system package from GitHub Releases.'
fi

for needed in curl tar awk sha256sum mktemp; do
    command -v "$needed" >/dev/null 2>&1 || die "install $needed and try again"
done

fetch() {
    curl --fail --silent --show-error --location --retry 2 \
        --proto '=https' --proto-redir '=https' "$@"
}
if [ -z "$tag" ]; then
    resolved=$(fetch --output /dev/null --write-out '%{url_effective}' "$repository/releases/latest")
    tag=${resolved##*/}
fi
printf '%s\n' "$tag" | awk 'NR == 1 && /^v[0-9]+\.[0-9]+\.[0-9]+$/ { valid=1 } END { exit !(NR == 1 && valid) }' ||
    die 'expected a release tag in the form vX.Y.Z'
version=${tag#v}
release="$repository/releases/download/$tag"
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
trap 'exit 1' HUP INT TERM

fetch --output "$scratch/SHA256SUMS" "$release/SHA256SUMS"
asset_digest() {
    awk -v file="$1" '
        ($2 == file || $2 == "*" file) && length($1) == 64 && $1 ~ /^[[:xdigit:]]+$/ {
            digest=$1
            count++
        }
        END { if (count != 1) exit 1; print digest }' "$scratch/SHA256SUMS"
}
download() {
    file=$1
    digest=$(asset_digest "$file") ||
        die "the release checksum is missing or ambiguous for $file"
    fetch --output "$scratch/$file" "$release/$file"
    (cd "$scratch" && printf '%s  %s\n' "$digest" "$file" | sha256sum --check) ||
        die "checksum verification failed for $file"
}

install_dependencies() {
    target=$1
    if ! command -v sudo >/dev/null 2>&1; then
        die 'install the prerequisites as an administrator, then run this installer again'
    fi
    run_manager() { sudo "$@"; }

    if command -v apt-get >/dev/null 2>&1; then
        if [ "$target" = source ]; then
            run_manager apt-get install build-essential pkg-config libgtk-4-dev libadwaita-1-dev libsqlite3-dev
        else
            run_manager apt-get install libgtk-4-1 libadwaita-1-0 libsqlite3-0
        fi
    elif command -v dnf >/dev/null 2>&1; then
        if [ "$target" = source ]; then
            run_manager dnf install gcc make pkgconf-pkg-config gtk4-devel libadwaita-devel sqlite-devel
        else
            run_manager dnf install gtk4 libadwaita sqlite-libs
        fi
    elif command -v pacman >/dev/null 2>&1; then
        if [ "$target" = source ]; then
            run_manager pacman -S --needed gcc make pkgconf gtk4 libadwaita sqlite
        else
            run_manager pacman -S --needed gtk4 libadwaita sqlite
        fi
    elif command -v zypper >/dev/null 2>&1; then
        if [ "$target" = source ]; then
            run_manager zypper install gcc make pkgconf-pkg-config gtk4-devel libadwaita-devel sqlite3-devel
        else
            run_manager zypper install libgtk-4-1 libadwaita-1-0 libsqlite3-0
        fi
    elif command -v apk >/dev/null 2>&1 && [ "$target" = source ]; then
        run_manager apk add build-base pkgconf gtk4.0-dev libadwaita-dev sqlite-dev
    else
        die 'install GTK 4, libadwaita and SQLite using your system package manager'
    fi
}

arch=$(uname -m)
portable="clipnest-$version-$arch-linux-gnu"
case "$arch" in x86_64|aarch64) ;; *) mode=source ;; esac
if command -v apk >/dev/null 2>&1; then mode=source; fi

# Older bundles do not accept --check. Probe the executable directly so
# checks never invoke an install script, regardless of the bundle version.
check_binary() {
    if "$scratch/$portable/bin/clipnest" version; then return 0; fi
    printf '%s\n' 'ClipNest could not start. Check GTK 4, libadwaita, SQLite and libc.' >&2
    return 1
}

if [ "$mode" = auto ] && asset_digest "$portable.tar.gz" >/dev/null; then
    if [ "$dependencies" -eq 1 ]; then install_dependencies runtime; fi
    download "$portable.tar.gz"
    tar -xzf "$scratch/$portable.tar.gz" -C "$scratch"
    if check_binary; then
        if [ "$check" -eq 0 ]; then sh "$scratch/$portable/install.sh"; fi
        exit 0
    fi
    [ "$check" -eq 0 ] || exit 1
    printf '%s\n' 'ClipNest: trying a build for this system.'
fi

command -v cargo >/dev/null 2>&1 ||
    die 'a current stable Rust toolchain is required to build from source (https://rustup.rs/)'
if [ "$dependencies" -eq 1 ]; then install_dependencies source; fi
command -v make >/dev/null 2>&1 || die 'install make or run with --deps'
download "clipnest-$version.tar.gz"
tar -xzf "$scratch/clipnest-$version.tar.gz" -C "$scratch"
(
    cd "$scratch/clipnest-$version"
    make bootstrap
    CARGO_TARGET_DIR=target make dist-tarball
)
tar -xzf "$scratch/clipnest-$version/dist/tarball/$portable.tar.gz" -C "$scratch"
if [ "$check" -eq 1 ]; then
    check_binary
else
    sh "$scratch/$portable/install.sh"
fi
