#!/bin/sh
# Verify the pure-Rust cutover: workspace manifests/Cargo.lock have no cxx/cxx-qt legacy
# crates, and (when a binary and ldd are available) the binary links no libQt6/libQRhi.
#
#   scripts/check-no-qt.sh [BINARY]
#
# BINARY defaults to the release build if present, then the debug build. Exit 0 pass, 1 violation,
# 77 skip when ldd (or the binary) is not available.
set -eu
cd "$(dirname "$0")/.."

fail=0
check_grep() {
    label=$1
    pattern=$2
    shift 2
    if hits=$(grep -nE "$pattern" "$@" 2>/dev/null | grep -vE ':[[:space:]]*#'); then
        echo "check-no-qt: $label:" >&2
        printf '%s\n' "$hits" >&2
        fail=1
    fi
}

# Only the active workspace (crates/*, root Cargo.toml, Cargo.lock) is checked; legacy/qt is
# intentionally excluded from the workspace and kept only for reference/history.
manifests="Cargo.toml"
for f in crates/*/Cargo.toml; do
    [ -f "$f" ] && manifests="$manifests $f"
done
# shellcheck disable=SC2086
check_grep "manifests still reference cxx/cxx-qt or the old Qt crates" \
    '(^|[^a-z-])(cxx|cxx-qt|cxx-qt-lib|cxx-qt-build)([^a-z-]|$)|quickshell|qs-dbus|qs-wayland' $manifests
check_grep "Cargo.lock still carries cxx/cxx-qt or old Qt crates" \
    'name = "(cxx|cxx-qt|cxx-qt-lib|cxx-qt-build|quickshell|qs-dbus|qs-wayland|cxx-qt-build)"' Cargo.lock

bin=${1:-${KANI_BIN:-}}
if [ -z "$bin" ]; then
    for candidate in target/release/Kani target/debug/Kani; do
        if [ -x "$candidate" ]; then bin=$candidate; break; fi
    done
fi
if [ -n "$bin" ] && [ -x "$bin" ]; then
    if ! command -v ldd >/dev/null 2>&1; then
        echo "check-no-qt: ldd unavailable; skipping binary inspection" >&2
        if [ "$fail" -ne 0 ]; then exit 1; fi
        exit 77
    fi
    deps=$(ldd "$bin" 2>/dev/null || true)
    if printf '%s\n' "$deps" | grep -Eq 'libQt6|libQRhi'; then
        echo "check-no-qt: $bin links Qt/QRhi:" >&2
        printf '%s\n' "$deps" | grep -E 'libQt6|libQRhi' >&2
        fail=1
    fi
    if printf '%s\n' "$deps" | grep -q 'not found'; then
        echo "check-no-qt: $bin has unresolved libraries:" >&2
        printf '%s\n' "$deps" | grep 'not found' >&2
        fail=1
    fi
else
    echo "check-no-qt: no binary found; skipped ldd inspection" >&2
    if [ "$fail" -eq 0 ]; then exit 77; fi
fi
exit "$fail"
