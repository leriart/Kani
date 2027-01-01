#!/bin/sh
# Kani installer/uninstaller for the official x86_64 release bundle.
#
#   curl -fsSL https://raw.githubusercontent.com/leriart/Kani/main/scripts/install.sh | sh
#   sh scripts/install.sh --uninstall
#
# POSIX sh compatible; needs curl, tar, gzip and sha256sum or shasum. Never requires root.
set -eu

REPO="leriart/Kani"
FALLBACK_VERSION="${KANI_FALLBACK_VERSION:-0.2.0}"
API_URL="${KANI_API_URL:-https://api.github.com/repos/$REPO/releases/latest}"
LATEST_URL="${KANI_LATEST_URL:-https://github.com/$REPO/releases/latest}"
RELEASE_BASE="${KANI_RELEASE_BASE:-https://github.com/$REPO/releases/download}"

VERSION="${KANI_VERSION:-latest}"
PREFIX="${KANI_PREFIX:-}"
BIN_DIR="${KANI_BIN_DIR:-}"
UNINSTALL=0
DRY_RUN=0
YES=0
PURGE=0

say() { printf '%s\n' "$*"; }
warn() { printf 'warning: %s\n' "$*" >&2; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

usage() {
    cat <<'EOF'
Install or uninstall Kani (x86_64 Linux release bundle).

Usage:
  install.sh [OPTIONS]
  install.sh --uninstall [OPTIONS]

Options:
  --version <vX.Y.Z|latest>  Release tag to install (default: latest, env KANI_VERSION).
  --prefix <dir>             Install bundle root (default: ${XDG_DATA_HOME:-$HOME/.local/share}/kani,
                             env KANI_PREFIX).
  --bin-dir <dir>            Directory for the Kani launcher symlink (default: $HOME/.local/bin,
                             env KANI_BIN_DIR).
  --uninstall                Remove the install directory and launcher.
  --purge                    With --uninstall, also remove user config, cache and state.
  --dry-run                  Print what would be done without changing anything.
  -y, --yes                  Do not ask for confirmation (accepted for non-interactive scripts).
  -h, --help                 Show this help.

Layout:
  <prefix>/bin/Kani, <prefix>/share/licenses, <prefix>/share/kani/assets
  <bin-dir>/Kani -> <prefix>/bin/Kani
User config (~/.config/quickshell) is preserved by --uninstall unless --purge is given.
EOF
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --version)
            [ "$#" -ge 2 ] || die "--version requires a value"
            VERSION=$2
            shift 2
            ;;
        --version=*)
            VERSION=${1#*=}
            shift
            ;;
        --prefix)
            [ "$#" -ge 2 ] || die "--prefix requires a directory"
            PREFIX=$2
            shift 2
            ;;
        --prefix=*)
            PREFIX=${1#*=}
            shift
            ;;
        --bin-dir)
            [ "$#" -ge 2 ] || die "--bin-dir requires a directory"
            BIN_DIR=$2
            shift 2
            ;;
        --bin-dir=*)
            BIN_DIR=${1#*=}
            shift
            ;;
        --uninstall)
            UNINSTALL=1
            shift
            ;;
        --dry-run)
            DRY_RUN=1
            shift
            ;;
        --yes|-y)
            YES=1
            shift
            ;;
        --purge)
            PURGE=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        --)
            shift
            break
            ;;
        -*)
            die "unknown option: $1 (try --help)"
            ;;
        *)
            die "unexpected argument: $1 (try --help)"
            ;;
    esac
done
[ "$#" -eq 0 ] || die "unexpected argument: $1"

abs_path() {
    case "$1" in
        /*) printf '%s\n' "$1" ;;
        *) printf '%s\n' "$(pwd)/$1" ;;
    esac
}

strip_trailing_slashes() {
    _kani_s=$1
    while [ "$_kani_s" != "/" ] && [ "${_kani_s%/}" != "$_kani_s" ]; do
        _kani_s=${_kani_s%/}
    done
    printf '%s\n' "$_kani_s"
}

if [ -z "$PREFIX" ]; then
    if [ -z "${HOME:-}" ] && [ -z "${XDG_DATA_HOME:-}" ]; then
        die "HOME is not set; pass --prefix"
    fi
    PREFIX="${XDG_DATA_HOME:-${HOME:-}/.local/share}/kani"
fi
if [ -z "$BIN_DIR" ]; then
    if [ -z "${HOME:-}" ]; then
        die "HOME is not set; pass --bin-dir"
    fi
    BIN_DIR="$HOME/.local/bin"
fi
PREFIX=$(strip_trailing_slashes "$(abs_path "$PREFIX")")
BIN_DIR=$(strip_trailing_slashes "$(abs_path "$BIN_DIR")")
LAUNCHER="$BIN_DIR/Kani"

CONFIG_DIR=""
CACHE_DIR=""
STATE_DIR=""
if [ -n "${XDG_CONFIG_HOME:-}" ]; then
    CONFIG_DIR="$XDG_CONFIG_HOME/quickshell"
elif [ -n "${HOME:-}" ]; then
    CONFIG_DIR="$HOME/.config/quickshell"
fi
if [ -n "${XDG_CACHE_HOME:-}" ]; then
    CACHE_DIR="$XDG_CACHE_HOME/kani"
elif [ -n "${HOME:-}" ]; then
    CACHE_DIR="$HOME/.cache/kani"
fi
if [ -n "${XDG_STATE_HOME:-}" ]; then
    STATE_DIR="$XDG_STATE_HOME/kani"
elif [ -n "${HOME:-}" ]; then
    STATE_DIR="$HOME/.local/state/kani"
fi

resolve_latest_tag() {
    _kani_tag=""
    if command -v curl >/dev/null 2>&1; then
        _kani_json=$(curl -fsSL --connect-timeout 5 --max-time 15 "$API_URL" 2>/dev/null || true)
        if [ -n "$_kani_json" ]; then
            _kani_tag=$(printf '%s\n' "$_kani_json" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)
        fi
        if [ -z "$_kani_tag" ]; then
            _kani_effective=$(curl -fsSLI -o /dev/null -w '%{url_effective}' --connect-timeout 5 --max-time 15 "$LATEST_URL" 2>/dev/null || true)
            case "$_kani_effective" in
                */releases/tag/*) _kani_tag=${_kani_effective##*/} ;;
            esac
        fi
    fi
    if [ -z "$_kani_tag" ]; then
        _kani_tag="v$FALLBACK_VERSION"
    fi
    printf '%s\n' "$_kani_tag"
}

normalize_tag() {
    _kani_input=$1
    if [ -z "$_kani_input" ] || [ "$_kani_input" = "latest" ]; then
        _kani_input=$(resolve_latest_tag)
    fi
    case "$_kani_input" in
        v*) ;;
        *) _kani_input="v$_kani_input" ;;
    esac
    case "$_kani_input" in
        v?*) ;;
        *) die "invalid version: $_kani_input" ;;
    esac
    case "$_kani_input" in
        *[!A-Za-z0-9._-]*) die "invalid version: $_kani_input" ;;
    esac
    printf '%s\n' "$_kani_input"
}

is_bundle() {
    [ -d "$1" ] && [ ! -L "$1" ] && [ -f "$1/bin/Kani" ] && {
        [ -f "$1/SOURCES" ] || [ -d "$1/share/licenses" ] || [ -d "$1/share/kani" ]
    }
}

do_uninstall() {
    _removed=0

    if [ -L "$LAUNCHER" ]; then
        _target=$(readlink "$LAUNCHER" 2>/dev/null || true)
        case "$_target" in
            /*) _abs="$_target" ;;
            *) _abs="$(dirname "$LAUNCHER")/$_target" ;;
        esac
        _want="$PREFIX/bin/Kani"
        if [ -e "$_abs" ]; then
            _dir=$(CDPATH= cd "$(dirname "$_abs")" 2>/dev/null && pwd) || _dir=""
            [ -n "$_dir" ] && _abs="$_dir/$(basename "$_abs")"
        fi
        if [ -e "$_want" ]; then
            _dir=$(CDPATH= cd "$(dirname "$_want")" 2>/dev/null && pwd) || _dir=""
            [ -n "$_dir" ] && _want="$_dir/$(basename "$_want")"
        fi
        if [ "$_abs" = "$_want" ]; then
            if [ "$DRY_RUN" = 1 ]; then
                say "Would remove launcher $LAUNCHER"
            else
                rm -f "$LAUNCHER"
                say "Removed launcher $LAUNCHER"
            fi
            _removed=1
        else
            warn "leaving $LAUNCHER: it points to $_abs, not $_want"
        fi
    elif [ -e "$LAUNCHER" ]; then
        warn "leaving $LAUNCHER: it is not a symlink created by this installer"
    fi

    if [ -e "$PREFIX" ] || [ -L "$PREFIX" ]; then
        _real_prefix=$(CDPATH= cd "$PREFIX" 2>/dev/null && pwd) || _real_prefix="$PREFIX"
        _real_home=""
        if [ -n "${HOME:-}" ] && [ -d "$HOME" ]; then
            _real_home=$(CDPATH= cd "$HOME" 2>/dev/null && pwd) || _real_home="$HOME"
        fi
        if [ "$_real_prefix" = "/" ] || { [ -n "$_real_home" ] && [ "$_real_prefix" = "$_real_home" ]; }; then
            die "refusing to remove unsafe prefix $_real_prefix"
        fi
        if ! is_bundle "$PREFIX"; then
            die "refusing to remove $PREFIX: it is not a Kani bundle (missing bin/Kani or bundle markers)"
        fi
        if [ "$DRY_RUN" = 1 ]; then
            say "Would remove install directory $PREFIX"
        else
            rm -rf "$PREFIX"
            say "Removed install directory $PREFIX"
        fi
        _removed=1
    fi

    if [ "$PURGE" = 1 ]; then
        for _kani_dir in "$CONFIG_DIR" "$CACHE_DIR" "$STATE_DIR"; do
            [ -n "$_kani_dir" ] || continue
            if [ -e "$_kani_dir" ] || [ -L "$_kani_dir" ]; then
                if [ "$DRY_RUN" = 1 ]; then
                    say "Would remove user data $_kani_dir"
                else
                    rm -rf "$_kani_dir"
                    say "Removed user data $_kani_dir"
                fi
                _removed=1
            fi
        done
    elif [ -n "$CONFIG_DIR" ] && [ -e "$CONFIG_DIR" ]; then
        say "Preserved user config at $CONFIG_DIR (use --purge to remove)."
    fi

    if [ "$_removed" = 0 ]; then
        say "Kani is not installed at $PREFIX."
    fi
}

if [ "$UNINSTALL" = 1 ]; then
    do_uninstall
    exit 0
fi

TAG=$(normalize_tag "$VERSION")
ASSET_VERSION=${TAG#v}
ASSET="kani-${ASSET_VERSION}-x86_64.tar.gz"
URL="$RELEASE_BASE/$TAG/$ASSET"

if [ "$PREFIX" = "/" ] || { [ -n "${HOME:-}" ] && [ "$PREFIX" = "$HOME" ]; }; then
    die "refusing unsafe install prefix: $PREFIX"
fi

if [ "$DRY_RUN" = 1 ]; then
    say "Kani installer (dry run)"
    say "  version:  $TAG"
    say "  asset:    $URL"
    say "  prefix:   $PREFIX"
    say "  bin dir:  $BIN_DIR"
    say "  launcher: $LAUNCHER -> $PREFIX/bin/Kani"
    say "Would download and verify $ASSET, extract it into $PREFIX and create the launcher."
    exit 0
fi

ARCH=$(uname -m 2>/dev/null || true)
case "$ARCH" in
    x86_64|amd64) ;;
    *) die "prebuilt Kani bundles are x86_64 only (detected: ${ARCH:-unknown}); build from source instead" ;;
esac

command -v curl >/dev/null 2>&1 || die "curl is required"
command -v tar >/dev/null 2>&1 || die "tar is required"
command -v gzip >/dev/null 2>&1 || die "gzip is required"
if command -v sha256sum >/dev/null 2>&1; then
    SHA_TOOL=sha256sum
elif command -v shasum >/dev/null 2>&1; then
    SHA_TOOL=shasum
else
    die "sha256sum or shasum is required to verify the download"
fi

STAGE=""
cleanup() {
    if [ -n "$STAGE" ] && [ -d "$STAGE" ]; then
        rm -rf "$STAGE"
    fi
}
trap cleanup EXIT HUP INT TERM
STAGE=$(mktemp -d "${TMPDIR:-/tmp}/kani-install.XXXXXXXX") || die "could not create a temporary directory"
ARCHIVE="$STAGE/$ASSET"

say "Downloading Kani $TAG ($ASSET)..."
curl -fsSL --connect-timeout 15 --retry 2 -o "$ARCHIVE" "$URL" || die "could not download $URL"

CHECKSUM_FILE="$STAGE/SHA256"
EXPECTED=""
if curl -fsSL --connect-timeout 15 -o "$CHECKSUM_FILE" "$URL.sha256" 2>/dev/null; then
    EXPECTED=$(awk 'NF >= 1 { print $1; exit }' "$CHECKSUM_FILE")
elif curl -fsSL --connect-timeout 15 -o "$CHECKSUM_FILE" "$RELEASE_BASE/$TAG/SHA256SUMS" 2>/dev/null; then
    EXPECTED=$(awk -v file="$ASSET" '{ name=$2; sub(/^\*/, "", name); if (name == file) { print $1; exit } }' "$CHECKSUM_FILE")
fi
[ -n "$EXPECTED" ] || die "could not find a SHA-256 checksum for $ASSET ($ASSET.sha256 or SHA256SUMS)"
EXPECTED=$(printf '%s' "$EXPECTED" | tr 'A-F' 'a-f')
case "$EXPECTED" in
    *[!0-9a-f]*) die "invalid SHA-256 checksum for $ASSET" ;;
esac
[ "${#EXPECTED}" -eq 64 ] || die "invalid SHA-256 checksum for $ASSET"

if [ "$SHA_TOOL" = "sha256sum" ]; then
    ACTUAL=$(sha256sum "$ARCHIVE" | awk '{ print $1 }')
else
    ACTUAL=$(shasum -a 256 "$ARCHIVE" | awk '{ print $1 }')
fi
ACTUAL=$(printf '%s' "$ACTUAL" | tr 'A-F' 'a-f')
[ "$ACTUAL" = "$EXPECTED" ] || die "SHA-256 mismatch for $ASSET (expected $EXPECTED, got $ACTUAL)"
say "Verified SHA-256 checksum."

LIST="$STAGE/entries"
tar -tzf "$ARCHIVE" > "$LIST" || die "could not list $ASSET"
if grep -E '(^/|(^|/)\.\.(/|$))' "$LIST" >/dev/null 2>&1; then
    die "refusing to extract $ASSET: archive contains unsafe paths"
fi
tar -xzf "$ARCHIVE" -C "$STAGE" || die "could not extract $ASSET"
BUNDLE_DIR="$STAGE/kani-${ASSET_VERSION}-x86_64"
if [ ! -d "$BUNDLE_DIR" ] || [ ! -f "$BUNDLE_DIR/bin/Kani" ]; then
    die "unexpected archive layout: expected $BUNDLE_DIR/bin/Kani"
fi

if [ -e "$PREFIX" ] || [ -L "$PREFIX" ]; then
    if is_bundle "$PREFIX"; then
        say "Replacing existing installation at $PREFIX"
        rm -rf "$PREFIX"
    else
        die "refusing to overwrite $PREFIX: it is not a Kani bundle"
    fi
fi
mkdir -p "$PREFIX" || die "could not create $PREFIX"
cp -R "$BUNDLE_DIR/." "$PREFIX/" || die "could not copy bundle into $PREFIX"
chmod 755 "$PREFIX/bin/Kani"
mkdir -p "$PREFIX/share/kani"
cat > "$PREFIX/share/kani/install.conf" <<EOF
version=$TAG
prefix=$PREFIX
bin_dir=$BIN_DIR
launcher=$LAUNCHER
EOF

if [ -e "$LAUNCHER" ] && [ ! -L "$LAUNCHER" ] && [ -d "$LAUNCHER" ]; then
    die "cannot install launcher: $LAUNCHER is a directory"
fi
mkdir -p "$BIN_DIR" || die "could not create $BIN_DIR"
if [ -e "$LAUNCHER" ] || [ -L "$LAUNCHER" ]; then
    if [ -L "$LAUNCHER" ]; then
        _old=$(readlink "$LAUNCHER" 2>/dev/null || true)
        [ "$_old" = "$PREFIX/bin/Kani" ] || say "Replacing launcher $LAUNCHER (was -> $_old)"
    else
        say "Replacing existing file $LAUNCHER"
    fi
    rm -f "$LAUNCHER"
fi
ln -s "$PREFIX/bin/Kani" "$LAUNCHER" || die "could not create launcher symlink $LAUNCHER"

say ""
say "Installed Kani $TAG"
say "  bundle:   $PREFIX"
say "  launcher: $LAUNCHER -> $PREFIX/bin/Kani"
say ""
case ":${PATH:-}:" in
    *":$BIN_DIR:"*)
        say "Run: Kani --version"
        ;;
    *)
        say "$BIN_DIR is not on your PATH. Add it with:"
        say "  export PATH=\"$BIN_DIR:\$PATH\""
        say "Then run: Kani --version"
        ;;
esac
