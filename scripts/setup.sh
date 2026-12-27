#!/usr/bin/env bash
# Prepares a Linux machine to build Pokémon RPG Studio.
#   * locates Cargo and rustc and requires Rust 1.95 or newer
#   * fetches workspace dependencies with Cargo
#   * reports optional game data without requiring it for development
#   * downloads appimagetool into ./tools unless --no-appimage is supplied
#
# Usage: ./scripts/setup.sh [--no-appimage]
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

usage() {
    sed -n '2,8p' "$0"
}

WITH_APPIMAGE=1
while [[ $# -gt 0 ]]; do
    case "$1" in
        --no-appimage) WITH_APPIMAGE=0 ;;
        -h|--help) usage; exit 0 ;;
        *) die "Unknown option: $1 (see --help)" ;;
    esac
    shift
done

download() { # url dest
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL "$1" -o "$2"
    elif command -v wget >/dev/null 2>&1; then
        wget -q "$1" -O "$2"
    else
        die "curl or wget is required to download appimagetool"
    fi
}

require_rust
ok "Cargo $CARGO_VERSION found: $CARGO"
ok "rustc $RUSTC_VERSION found: $RUSTC"

info "Fetching workspace dependencies"
cd "$PROJECT_ROOT"
"$CARGO" fetch
ok "Workspace dependencies fetched"

warn_if_game_data_missing

if [[ $WITH_APPIMAGE -eq 1 ]]; then
    resolve_arch
    mkdir -p "$TOOLS_DIR"
    tool="$TOOLS_DIR/appimagetool-$APPIMAGE_ARCH.AppImage"
    if [[ -x "$tool" ]]; then
        ok "appimagetool already present: $tool"
    else
        info "Downloading appimagetool ($APPIMAGE_ARCH)"
        temporary="$tool.tmp.$$"
        rm -f -- "$temporary"
        download "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-$APPIMAGE_ARCH.AppImage" "$temporary"
        chmod +x "$temporary"
        mv -f -- "$temporary" "$tool"
        ok "appimagetool downloaded to $tool"
    fi
else
    info "Skipping appimagetool download (--no-appimage)"
fi

ok "Setup complete. Next: ./scripts/build.sh"
