#!/bin/sh
# Reproducible headless benchmark entrypoint for Kani.
#
#   sh scripts/bench.sh [command] [--quick] [--json] [--runs N] [--output FILE]
#
# Builds release kani-bench + kani unless KANI_BENCH_BIN / KANI_BIN are set,
# then runs the harness. Temp files stay in TMPDIR and are cleaned up; no
# user session directories are touched.
set -eu
cd "$(dirname "$0")/.."

if ! command -v cargo >/dev/null 2>&1; then
    echo "SKIP: cargo not found" >&2
    exit 77
fi

target_dir=${CARGO_TARGET_DIR:-}
if [ -z "$target_dir" ]; then
    target_dir=$(cargo metadata --no-deps --format-version 1 |
        sed 's/.*"target_directory":"\([^"]*\)".*/\1/')
fi

bench=${KANI_BENCH_BIN:-}
bin=${KANI_BIN:-}
if [ -z "$bench" ] && [ -z "$bin" ]; then
    cargo build --release -p kani-bench -p kani
    bench="$target_dir/release/kani-bench"
    bin="$target_dir/release/Kani"
else
    if [ -z "$bench" ]; then
        cargo build --release -p kani-bench
        bench="$target_dir/release/kani-bench"
    fi
    if [ -z "$bin" ]; then
        cargo build --release -p kani
        bin="$target_dir/release/Kani"
    fi
fi

cmd=all
case "${1:-}" in
    all|parse|startup|async|render|memory|footprint)
        cmd=$1
        shift
        ;;
esac

exec "$bench" "$cmd" --binary "$bin" "$@"
