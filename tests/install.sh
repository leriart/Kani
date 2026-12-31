#!/bin/sh
# Headless test for scripts/install.sh using a local fixture release and file:// URLs.
# Everything is written under a private temporary directory; no network is used.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
if ! command -v curl >/dev/null 2>&1 || ! command -v tar >/dev/null 2>&1 || ! command -v gzip >/dev/null 2>&1; then
    echo "SKIP: curl, tar and gzip are required"
    exit 77
fi
if ! command -v sha256sum >/dev/null 2>&1 && ! command -v shasum >/dev/null 2>&1; then
    echo "SKIP: sha256sum or shasum is required"
    exit 77
fi

WORK=$(mktemp -d "${TMPDIR:-/tmp}/kani-install-test.XXXXXXXX")
trap 'rm -rf "$WORK"' EXIT HUP INT TERM
VER=0.1.1
mkdir -p "$WORK/release/v$VER" "$WORK/bad/v$VER" "$WORK/home" "$WORK/tmp" "$WORK/config" "$WORK/data" "$WORK/cache" "$WORK/state" "$WORK/run"
chmod 700 "$WORK/run"
ASSET="kani-$VER-x86_64.tar.gz"
BUNDLE="$WORK/fixture/kani-$VER-x86_64"
mkdir -p "$BUNDLE/bin" "$BUNDLE/share/licenses" "$BUNDLE/share/kani/assets"
cat > "$BUNDLE/bin/Kani" <<'EOF'
#!/bin/sh
echo "Kani fixture"
EOF
chmod 755 "$BUNDLE/bin/Kani"
printf 'fixture license\n' > "$BUNDLE/share/licenses/LICENSE"
printf 'fixture asset\n' > "$BUNDLE/share/kani/assets/logo.txt"
printf 'fixture sources\n' > "$BUNDLE/SOURCES"
tar -C "$WORK/fixture" -czf "$WORK/release/v$VER/$ASSET" "kani-$VER-x86_64"

sha_file() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{ print $1 }'
    else
        shasum -a 256 "$1" | awk '{ print $1 }'
    fi
}
HASH=$(sha_file "$WORK/release/v$VER/$ASSET")
printf '%s  %s\n' "$HASH" "$ASSET" > "$WORK/release/v$VER/$ASSET.sha256"
cp "$WORK/release/v$VER/$ASSET.sha256" "$WORK/release/v$VER/SHA256SUMS"
printf '{"tag_name":"v%s"}\n' "$VER" > "$WORK/release/latest.json"
printf 'not a release\n' > "$WORK/release/latest"

cp "$WORK/release/v$VER/$ASSET" "$WORK/bad/v$VER/$ASSET"
printf '%064d  %s\n' 0 "$ASSET" > "$WORK/bad/v$VER/$ASSET.sha256"

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

run_installer() {
    env HOME="$WORK/home" \
        XDG_CONFIG_HOME="$WORK/config" \
        XDG_DATA_HOME="$WORK/data" \
        XDG_CACHE_HOME="$WORK/cache" \
        XDG_STATE_HOME="$WORK/state" \
        XDG_RUNTIME_DIR="$WORK/run" \
        TMPDIR="$WORK/tmp" \
        PATH="$PATH" \
        KANI_API_URL="file://$WORK/release/latest.json" \
        KANI_LATEST_URL="file://$WORK/release/latest" \
        KANI_RELEASE_BASE="${TEST_RELEASE_BASE:-file://$WORK/release}" \
        sh "$ROOT/scripts/install.sh" "$@"
}

# --help works and documents the main options.
help_out=$(run_installer --help)
case "$help_out" in
    *"--version"*"--prefix"*"--uninstall"*"--dry-run"*"--purge"*) ;;
    *) fail "--help output missing options" ;;
esac
echo "PASS help"

PREFIX="$WORK/prefix"
BINDIR="$WORK/bin"
LAUNCHER="$BINDIR/Kani"

# --dry-run does not touch the filesystem.
dry_out=$(run_installer --version "v$VER" --prefix "$PREFIX" --bin-dir "$BINDIR" --dry-run)
case "$dry_out" in
    *"dry run"*"Would download"*) ;;
    *) fail "unexpected dry-run output: $dry_out" ;;
esac
[ ! -e "$PREFIX" ] || fail "dry-run created prefix"
[ ! -e "$LAUNCHER" ] || fail "dry-run created launcher"
echo "PASS dry-run"

# Latest tag resolution + checksum verification + safe extraction + launcher symlink.
install_out=$(run_installer --version latest --prefix "$PREFIX" --bin-dir "$BINDIR" --yes)
[ -x "$PREFIX/bin/Kani" ] || fail "installed binary is not executable"
[ -f "$PREFIX/share/licenses/LICENSE" ] || fail "license not preserved"
[ -f "$PREFIX/share/kani/assets/logo.txt" ] || fail "assets not preserved"
[ -f "$PREFIX/SOURCES" ] || fail "SOURCES not preserved"
[ -L "$LAUNCHER" ] || fail "launcher is not a symlink"
[ "$(readlink "$LAUNCHER")" = "$PREFIX/bin/Kani" ] || fail "launcher points to wrong target"
grep -q "^version=v$VER$" "$PREFIX/share/kani/install.conf" || fail "install metadata missing version"
[ "$("$LAUNCHER")" = "Kani fixture" ] || fail "launcher does not run the bundle binary"
case "$install_out" in
    *"PATH"*) ;;
    *) fail "install output missing PATH hint" ;;
esac
echo "PASS install"

# User config and cache are preserved by a normal uninstall.
mkdir -p "$WORK/config/quickshell/demo" "$WORK/cache/kani/qml-cache" "$WORK/state/kani"
printf 'import QtQuick\n' > "$WORK/config/quickshell/demo/shell.qml"
printf 'cached\n' > "$WORK/cache/kani/qml-cache/entry"

uninstall_dry=$(run_installer --uninstall --prefix "$PREFIX" --bin-dir "$BINDIR" --dry-run)
case "$uninstall_dry" in
    *"Would remove"*) ;;
    *) fail "unexpected uninstall dry-run output: $uninstall_dry" ;;
esac
[ -d "$PREFIX" ] && [ -L "$LAUNCHER" ] || fail "uninstall dry-run removed files"
echo "PASS uninstall dry-run"

uninstall_out=$(run_installer --uninstall --prefix "$PREFIX" --bin-dir "$BINDIR" --yes)
[ ! -e "$PREFIX" ] || fail "uninstall left install directory"
[ ! -L "$LAUNCHER" ] || fail "uninstall left launcher"
[ -f "$WORK/config/quickshell/demo/shell.qml" ] || fail "uninstall removed user config"
[ -f "$WORK/cache/kani/qml-cache/entry" ] || fail "uninstall removed cache"
case "$uninstall_out" in
    *"Preserved user config"*) ;;
    *) fail "uninstall output missing preserved-config notice" ;;
esac
echo "PASS uninstall"

# Reinstall (version without leading v) and purge user config/cache/state.
run_installer --version "$VER" --prefix "$PREFIX" --bin-dir "$BINDIR" --yes >/dev/null
run_installer --uninstall --prefix "$PREFIX" --bin-dir "$BINDIR" --yes --purge >/dev/null
[ ! -e "$PREFIX" ] || fail "purge uninstall left install directory"
[ ! -L "$LAUNCHER" ] || fail "purge uninstall left launcher"
[ ! -e "$WORK/config/quickshell" ] || fail "purge left user config"
[ ! -e "$WORK/cache/kani" ] || fail "purge left user cache"
[ ! -e "$WORK/state/kani" ] || fail "purge left user state"
echo "PASS uninstall --purge"

# Checksum mismatch aborts before installing anything.
TEST_RELEASE_BASE="file://$WORK/bad"
export TEST_RELEASE_BASE
if run_installer --version "v$VER" --prefix "$WORK/bad-prefix" --bin-dir "$WORK/bad-bin" >"$WORK/bad.out" 2>&1; then
    fail "installer accepted a bad checksum"
fi
unset TEST_RELEASE_BASE
grep -q "SHA-256 mismatch" "$WORK/bad.out" || fail "installer did not report checksum mismatch"
[ ! -e "$WORK/bad-prefix" ] || fail "failed install left a prefix"
echo "PASS checksum mismatch"

echo "OK"
