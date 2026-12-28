#!/usr/bin/env bash
# Shared helpers for the Linux scripts. Sourced, not executed.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
DIST_DIR="$PROJECT_ROOT/dist"
TOOLS_DIR="$PROJECT_ROOT/tools"
APP_NAME="PokemonRpgStudio"
APP_ID="pokemon-rpg-studio"
APP_PACKAGE="pokemon-rpg-studio"
MIN_RUST_VERSION="1.95"

CARGO=""
RUSTC=""
CARGO_VERSION=""
RUSTC_VERSION=""
RUST_HOST=""
GAME_DATA_DIR=""
GAME_IMAGES_DIR=""
PACKAGE_ARCH=""
APPIMAGE_ARCH=""

info()  { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
ok()    { printf '\033[1;32m✔\033[0m %s\n' "$*"; }
warn()  { printf '\033[1;33m!\033[0m %s\n' "$*" >&2; }
die()   { printf '\033[1;31m✘ %s\033[0m\n' "$*" >&2; exit 1; }

APP_VERSION="$(
    awk '
        /^\[workspace\.package\][[:space:]]*$/ { in_package = 1; next }
        /^\[/ { in_package = 0 }
        in_package && /^[[:space:]]*version[[:space:]]*=/ {
            line = $0
            sub(/^[^"]*"/, "", line)
            sub(/".*$/, "", line)
            print line
            exit
        }
    ' "$PROJECT_ROOT/Cargo.toml"
)"
[[ -n "$APP_VERSION" ]] || die "Could not read workspace.package.version from $PROJECT_ROOT/Cargo.toml"

# Extracts a numeric major.minor[.patch] version from a tool's version output.
version_from_output() {
    local text="$1"
    [[ "$text" =~ ([0-9]+)\.([0-9]+)(\.([0-9]+))? ]] || return 1
    printf '%s.%s%s\n' "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}" "${BASH_REMATCH[3]}"
}

# Compares numeric versions without relying on external version-sort utilities.
version_at_least() {
    local actual="$1" required="$2"
    [[ "$actual" =~ ^([0-9]+)\.([0-9]+)(\.([0-9]+))? ]] || return 1
    local actual_major="${BASH_REMATCH[1]}" actual_minor="${BASH_REMATCH[2]}"
    local actual_patch="${BASH_REMATCH[4]:-0}"
    [[ "$required" =~ ^([0-9]+)\.([0-9]+)(\.([0-9]+))? ]] || return 1
    local required_major="${BASH_REMATCH[1]}" required_minor="${BASH_REMATCH[2]}"
    local required_patch="${BASH_REMATCH[4]:-0}"

    (( 10#$actual_major > 10#$required_major )) && return 0
    (( 10#$actual_major < 10#$required_major )) && return 1
    (( 10#$actual_minor > 10#$required_minor )) && return 0
    (( 10#$actual_minor < 10#$required_minor )) && return 1
    (( 10#$actual_patch >= 10#$required_patch ))
}

# Finds Cargo on PATH, in CARGO_HOME, or in the standard per-user rustup location.
find_cargo() {
    local candidates=()
    command -v cargo >/dev/null 2>&1 && candidates+=("$(command -v cargo)")
    [[ -n "${CARGO_HOME:-}" && -x "${CARGO_HOME}/bin/cargo" ]] && candidates+=("${CARGO_HOME}/bin/cargo")
    [[ -x "$HOME/.cargo/bin/cargo" ]] && candidates+=("$HOME/.cargo/bin/cargo")

    local candidate cargo_bin
    for candidate in "${candidates[@]}"; do
        [[ -x "$candidate" ]] || continue
        CARGO="$candidate"
        cargo_bin="$(cd "$(dirname "$candidate")" && pwd)"
        case ":$PATH:" in
            *":$cargo_bin:"*) ;;
            *) export PATH="$cargo_bin:$PATH" ;;
        esac
        if [[ -x "$cargo_bin/rustc" ]]; then
            RUSTC="$cargo_bin/rustc"
        elif command -v rustc >/dev/null 2>&1; then
            RUSTC="$(command -v rustc)"
        else
            RUSTC=""
        fi
        return 0
    done
    return 1
}

# Locates and validates the complete Rust toolchain; never installs system packages.
require_rust() {
    find_cargo || die "Cargo was not found. Install Rust $MIN_RUST_VERSION or newer with rustup from https://rustup.rs/, then restart your terminal."
    [[ -n "$RUSTC" ]] || die "rustc was not found beside Cargo or on PATH. Repair the toolchain with rustup (https://rustup.rs/) and restart your terminal."

    local cargo_output rustc_output
    cargo_output="$("$CARGO" --version 2>/dev/null)" || die "Could not run $CARGO --version"
    rustc_output="$("$RUSTC" --version 2>/dev/null)" || die "Could not run $RUSTC --version"
    CARGO_VERSION="$(version_from_output "$cargo_output")" || die "Could not parse Cargo version: $cargo_output"
    RUSTC_VERSION="$(version_from_output "$rustc_output")" || die "Could not parse rustc version: $rustc_output"

    if ! version_at_least "$CARGO_VERSION" "$MIN_RUST_VERSION" || ! version_at_least "$RUSTC_VERSION" "$MIN_RUST_VERSION"; then
        die "Rust $MIN_RUST_VERSION or newer is required (Cargo $CARGO_VERSION, rustc $RUSTC_VERSION). Update with rustup and restart your terminal: https://rustup.rs/"
    fi

    RUST_HOST="$("$RUSTC" -vV 2>/dev/null | sed -n 's/^host: //p' | head -n1)"
}

# Maps the native machine to the existing package and AppImage architecture names.
resolve_arch() {
    local arch="${1:-$(uname -m)}"
    case "$arch" in
        x86_64|amd64|x64)  PACKAGE_ARCH="x64";   APPIMAGE_ARCH="x86_64" ;;
        aarch64|arm64)     PACKAGE_ARCH="arm64"; APPIMAGE_ARCH="aarch64" ;;
        *) die "Unsupported native architecture: $arch (this script supports x86_64 and aarch64)" ;;
    esac
}

# Stable game-data source, deliberately outside dist/: builds copy these files
# into each versioned package's DefaultData/. Edit your data here, never inside
# dist/ — package folders are deleted and regenerated on every build.
locate_game_data() {
    GAME_DATA_DIR="${POKEMON_DATA_DIR:-$PROJECT_ROOT/pokemon_data}"
    GAME_IMAGES_DIR="${POKEMON_IMAGES_DIR:-$PROJECT_ROOT/pokemon_images}"
}

# Game data is optional for development and setup; report what packaging will omit.
warn_if_game_data_missing() {
    locate_game_data
    local missing=() f
    for f in pokemon.json moves.json abilities.json; do
        [[ -f "$GAME_DATA_DIR/$f" ]] || missing+=("$GAME_DATA_DIR/$f")
    done
    [[ -d "$GAME_IMAGES_DIR" ]] || missing+=("$GAME_IMAGES_DIR")
    if [[ ${#missing[@]} -gt 0 ]]; then
        warn "Optional game data is absent or incomplete (${missing[*]}). Setup will continue; packaging will include available files only. Add your data to these stable source folders (override with POKEMON_DATA_DIR and POKEMON_IMAGES_DIR); files inside dist/ are regenerated on every build."
    else
        ok "Game data found in the stable source folders $GAME_DATA_DIR and $GAME_IMAGES_DIR"
    fi
}

# Refuses to delete a packaged DefaultData holding edits that are not in the
# stable source folders: the package folder is about to be regenerated, so such
# edits would be lost. Move them to pokemon_data/ + pokemon_images/ first, or
# delete the packaged DefaultData manually to discard them.
guard_packaged_data_edits() {
    local package_dir="${1:?}" defaults="$1/DefaultData"
    [[ -d "$defaults" ]] || return 0
    locate_game_data
    local edited=() f image name
    for f in pokemon.json moves.json abilities.json type_chart.json; do
        [[ -f "$defaults/$f" ]] || continue
        if [[ ! -f "$GAME_DATA_DIR/$f" ]] || ! cmp -s "$defaults/$f" "$GAME_DATA_DIR/$f"; then
            edited+=("$f")
        fi
    done
    if [[ -d "$defaults/images" ]]; then
        while IFS= read -r -d '' image; do
            name="$(basename "$image")"
            if [[ ! -f "$GAME_IMAGES_DIR/$name" ]] || ! cmp -s "$image" "$GAME_IMAGES_DIR/$name"; then
                edited+=("images/$name")
            fi
        done < <(find "$defaults/images" -maxdepth 1 -type f -print0)
    fi
    [[ ${#edited[@]} -eq 0 ]] && return 0
    die "Packaged DefaultData in $(basename "$package_dir") contains files that differ from the stable source (${edited[*]}).
Move these edits to $GAME_DATA_DIR and $GAME_IMAGES_DIR to keep them (package folders are regenerated on every build), or delete $defaults manually to discard them, then rerun."
}

# Deletes a file or directory only when its resolved path is strictly inside dist/.
clean_dist_path() {
    local target="${1:?}" root resolved
    root="$(readlink -m "$DIST_DIR")"
    resolved="$(readlink -m "$target")"
    if [[ "$root" == "/" || "$resolved" != "$root"/* ]]; then
        die "Refusing to delete outside dist/: $target"
    fi
    if [[ -e "$target" || -L "$target" ]]; then
        rm -rf -- "$target"
    fi
}

# Writes the legacy-compatible stamp: DefaultData/relative/path <UPPERCASE-SHA-256>.
write_data_version() {
    local package_dir="${1:?}" defaults="$1/DefaultData"
    [[ -d "$defaults" ]] || return 0
    command -v sha256sum >/dev/null 2>&1 || die "sha256sum is required to stamp packaged game data"

    local stamp="$defaults/data-version.txt"
    local temporary="$package_dir/.data-version.txt.tmp"
    local relative hash
    : > "$temporary"
    while IFS= read -r -d '' relative; do
        [[ "$relative" == "data-version.txt" ]] && continue
        hash="$(sha256sum < "$defaults/$relative")"
        hash="${hash%% *}"
        printf 'DefaultData/%s %s\n' "$relative" "${hash^^}" >> "$temporary"
    done < <(cd "$defaults" && find . -type f -printf '%P\0' | LC_ALL=C sort -z)
    mv -f -- "$temporary" "$stamp"
}
