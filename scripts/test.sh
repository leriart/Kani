#!/bin/sh
# Pure-Rust test entrypoint: no Qt, no display, no session bus, no Wayland compositor.
#
# Runs `cargo test --workspace` (all active pure crates), the no-Qt manifest/lock/ldd check and
# parses/runs the pure QML smoke fixture headlessly in an isolated temporary HOME/XDG tree.
# Exit 77 means the environment lacks an optional tool (e.g. cargo or ldd): callers may skip.
set -eu
cd "$(dirname "$0")/.."

if ! command -v cargo >/dev/null 2>&1; then
    echo "SKIP: cargo not found"
    exit 77
fi

cargo test --workspace

# A binary already built can be passed by CI (the bundle's bin/Kani); otherwise build debug here.
if [ -n "${KANI_BIN:-}" ]; then BIN=$KANI_BIN; else
    cargo build -q -p kani
    BIN=$(cargo metadata -q --format-version 1 | sed 's/.*"target_directory":"\([^"]*\)".*/\1/')/debug/Kani
fi

rc=0
sh scripts/check-no-qt.sh "$BIN" || rc=$?
if [ "$rc" -eq 77 ]; then
    echo "SKIP check-no-qt: optional tool (ldd) or binary unavailable"
elif [ "$rc" -ne 0 ]; then
    echo "FAIL check-no-qt"
    exit 1
else
    echo "PASS check-no-qt"
fi

# Headless smoke of the pure QML fixtures; nothing outside this private temp dir is touched.
iso=$(mktemp -d "${TMPDIR:-/tmp}/kani-test.XXXXXXXX")
cleanup() { rm -rf -- "$iso"; }
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
mkdir -p "$iso/home" "$iso/config" "$iso/data" "$iso/cache" "$iso/state" "$iso/run"
chmod 700 "$iso/run"
fail=0
for f in tests/pure/*.qml; do
    [ -f "$f" ] || continue
    out=$(timeout "${KANI_TIMEOUT:-20}" env -i \
        PATH="$PATH" LANG="${LANG:-C.UTF-8}" \
        HOME="$iso/home" XDG_CONFIG_HOME="$iso/config" XDG_DATA_HOME="$iso/data" \
        XDG_CACHE_HOME="$iso/cache" XDG_STATE_HOME="$iso/state" XDG_RUNTIME_DIR="$iso/run" \
        KANI_HEADLESS=1 KANI_TICKS=2 NO_COLOR=1 \
        "$BIN" -p "$f" 2>&1) || {
        echo "FAIL $f"
        echo "$out" | tail -20 | sed 's/^/    /'
        fail=1
        continue
    }
    out=$(timeout "${KANI_TIMEOUT:-20}" env -i \
        PATH="$PATH" LANG="${LANG:-C.UTF-8}" \
        HOME="$iso/home" XDG_CONFIG_HOME="$iso/config" XDG_DATA_HOME="$iso/data" \
        XDG_CACHE_HOME="$iso/cache" XDG_STATE_HOME="$iso/state" XDG_RUNTIME_DIR="$iso/run" \
        KANI_HEADLESS=1 NO_COLOR=1 \
        "$BIN" -p "$f" check 2>&1) || {
        echo "FAIL check $f"
        echo "$out" | tail -20 | sed 's/^/    /'
        fail=1
        continue
    }
    echo "PASS $f"
done
exit "$fail"
