#!/usr/bin/env bash
# Pure-Rust kani bundle: bin/Kani plus licenses, NOTICE and assets in one reproducible tarball.
# No Qt, no cxx-qt, no QRhi: kani now uses qml-runtime + kani-render + kani-wayland and links
# only the system libc/libwayland/glibc stack (Mesa, wayland, dbus and fonts stay the system's).
#
#   scripts/bundle.sh [OUT_DIR]
#     OUT_DIR  gets kani-<version>-x86_64/, its .tar.gz, .tar.gz.sha256 and SHA256SUMS
#              (build tree in OUT_DIR/.work). Defaults to dist.
#     Legacy `scripts/bundle.sh QT_DIR OUT_DIR` is accepted for old callers: QT_DIR is ignored
#     (no Qt is needed or copied) and OUT_DIR is used.
#
# Needs: cargo, git, tar, gzip, sha256sum. ldd is used for the final sanity check when available.
# Build on the oldest glibc/wayland people should run on (ubuntu-24.04).
#
# KANI_TARGET_CPU: CPU tuning for the Rust binary, as -C target-cpu=<value>.
# Default is x86-64-v3 (Steam Deck / modern machines); KANI_TARGET_CPU=generic omits the flag
# (portable build), and any other rustc target-cpu value passes through (e.g. native, x86-64-v2).
# The flag is appended to whichever rustflags source Cargo will actually use, without clobbering
# sysroot/config flags and never duplicated.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
if [ "$#" -ge 2 ]; then
    echo "kani bundle: ignoring legacy Qt dir $1 (pure-Rust build has no Qt)" >&2
    OUT_ARG=$2
elif [ "$#" -eq 1 ]; then
    OUT_ARG=$1
else
    OUT_ARG=dist
fi
OUT=$(realpath -m "$OUT_ARG")
WORK=$OUT/.work
VER=$(awk '
    /^\[workspace.package\]/ { in_pkg = 1; next }
    /^\[/ { in_pkg = 0 }
    in_pkg && /^version[[:space:]]*=/ {
        sub(/^[^=]*=[[:space:]]*"/, ""); sub(/".*/, ""); print; exit
    }
' "$ROOT/Cargo.toml")
if [ -z "$VER" ]; then
    echo "kani bundle: could not read workspace version from Cargo.toml" >&2
    exit 1
fi
NAME=kani-$VER-x86_64
DEST=$OUT/$NAME
mkdir -p "$WORK"

# Cargo takes rustflags from ONE source only, by priority: CARGO_ENCODED_RUSTFLAGS, then
# RUSTFLAGS, then .cargo/config.toml. The target-cpu flag goes into the active source:
# field-safe "-Ctarget-cpu=<v>" for the encoded var, plain "-C target-cpu=<v>" for RUSTFLAGS,
# and a merge of the config's flags with the cpu flag into CARGO_ENCODED_RUSTFLAGS when no env
# source is set. The config file is never edited.
KANI_TARGET_CPU="${KANI_TARGET_CPU:-x86-64-v3}"
if [ "$KANI_TARGET_CPU" != generic ]; then
    _us=$(printf '\037')
    if [ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]; then
        case "$CARGO_ENCODED_RUSTFLAGS" in
            *"target-cpu="*) : ;;
            *) CARGO_ENCODED_RUSTFLAGS="${CARGO_ENCODED_RUSTFLAGS}${_us}-Ctarget-cpu=${KANI_TARGET_CPU}"
               export CARGO_ENCODED_RUSTFLAGS ;;
        esac
    elif [ -n "${RUSTFLAGS:-}" ]; then
        case " $RUSTFLAGS " in
            *"target-cpu="*) : ;;
            *) RUSTFLAGS="${RUSTFLAGS} -C target-cpu=${KANI_TARGET_CPU}"
               export RUSTFLAGS ;;
        esac
    else
        _cfg=""
        for _f in "$ROOT/.cargo/config.toml" "$HOME/.cargo/config.toml"; do
            [ -f "$_f" ] || continue
            _cfg="$(sed -n 's/^[[:space:]]*rustflags[[:space:]]*=[[:space:]]*\[\(.*\)\].*/\1/p' "$_f" | head -n 1)"
            [ -n "$_cfg" ] && break
        done
        case "$_cfg" in
            *"target-cpu="*) : ;;
            *)
                _enc=""
                if [ -n "$_cfg" ]; then
                    _enc="$(printf '%s' "$_cfg" | sed -E 's/"([^"]*)"/\1/g' | tr ',' ' ' | tr -s ' ' '\n' | sed '/^$/d' | paste -sd "${_us}" -)"
                fi
                CARGO_ENCODED_RUSTFLAGS="${_enc:+${_enc}${_us}}-Ctarget-cpu=${KANI_TARGET_CPU}"
                export CARGO_ENCODED_RUSTFLAGS ;;
        esac
        unset _cfg
    fi
    unset _us
fi

CARGO_TARGET_DIR="$WORK/target" \
    cargo build --release --locked --manifest-path "$ROOT/Cargo.toml" -p kani

rm -rf "$DEST"
mkdir -p "$DEST/bin" "$DEST/share/licenses" "$DEST/share/kani"
cp "$WORK/target/release/Kani" "$DEST/bin/Kani"
chmod 755 "$DEST/bin/Kani"

# Licenses, NOTICE, assets and the crate README travel with the binary (no Qt SBOMs/plugins/qml).
cp "$ROOT"/LICENSE* "$DEST/share/licenses/"
[ -f "$ROOT/NOTICE" ] && cp "$ROOT/NOTICE" "$DEST/share/licenses/"
if [ -d "$ROOT/assets" ]; then
    mkdir -p "$DEST/share/kani/assets"
    cp -a "$ROOT/assets/." "$DEST/share/kani/assets/"
fi
[ -f "$ROOT/crates/kani/README.md" ] && cp "$ROOT/crates/kani/README.md" "$DEST/share/kani/README.md"
cat >"$DEST/SOURCES" <<EOF
kani $VER for x86_64 (pure Rust runtime, no Qt): unpack it anywhere and run bin/Kani.
glibc, Mesa, wayland, libva, pipewire, dbus and fonts come from the system; no Qt libraries,
QML plugins or QML modules are bundled.

What bin/Kani links dynamically is the host's system libraries. Licenses and provenance:
- kani $VER (AGPL-3.0): https://github.com/leriart/Kani/releases/tag/v$VER
- Third-party notices and original qs-rs/Quickshell/qmlrs provenance: share/licenses/NOTICE
- Rust dependencies are listed in Cargo.lock of the source tree at the link above.
EOF

# Binary sanity: no Qt/QRhi and no unresolved dynamic libraries (skip quietly if ldd is absent).
if command -v ldd >/dev/null 2>&1; then
    if ldd "$DEST/bin/Kani" 2>/dev/null | grep -q 'not found'; then
        echo "kani bundle: bin/Kani has unresolved dynamic libraries:" >&2
        ldd "$DEST/bin/Kani" | grep 'not found' >&2
        exit 1
    fi
    if ldd "$DEST/bin/Kani" 2>/dev/null | grep -Eq 'libQt6|libQRhi'; then
        echo "kani bundle: bin/Kani unexpectedly links Qt/QRhi" >&2
        exit 1
    fi
fi

# Same bytes for the same commit: names sorted, no build user, every time the commit's time.
EPOCH=${SOURCE_DATE_EPOCH:-$(git -C "$ROOT" log -1 --format=%ct 2>/dev/null || date +%s)}
rm -f "$OUT/SHA256SUMS"
pack() {
    # gzip: every distro unpacks it with nothing more installed
    tar -C "$OUT" --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$EPOCH" -cf - "$1" | gzip -9 -n >"$OUT/$1.tar.gz"
    (cd "$OUT" && sha256sum "$1.tar.gz" >"$1.tar.gz.sha256")
    (cd "$OUT" && sha256sum "$1.tar.gz" >>SHA256SUMS)
    echo "$OUT/$1.tar.gz ($(du -h "$OUT/$1.tar.gz" | cut -f1))"
}
pack "$NAME"

echo "checksums: $OUT/$NAME.tar.gz.sha256 and $OUT/SHA256SUMS"
