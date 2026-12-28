#!/usr/bin/env bash
# Builds native Linux packages for Pokémon RPG Studio into ./dist.
#
# Usage: ./scripts/build.sh [targets...] [options]
#   targets       linux     executable folder + .tar.gz (default)
#                 appimage  Linux AppImage (requires appimagetool)
#                 all       linux + appimage
#   options       --skip-tests  do not run workspace tests first
#                 --offline     pass --offline to Cargo
#                 --debug       use Cargo's debug profile instead of --release
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

usage() {
    sed -n '2,11p' "$0"
}

TARGETS=()
RUN_TESTS=1
OFFLINE=0
DEBUG=0
while [[ $# -gt 0 ]]; do
    case "$1" in
        linux|appimage) TARGETS+=("$1") ;;
        all) TARGETS+=(linux appimage) ;;
        --skip-tests) RUN_TESTS=0 ;;
        --offline) OFFLINE=1 ;;
        --debug) DEBUG=1 ;;
        -h|--help) usage; exit 0 ;;
        *) die "Unknown argument: $1 (see --help)" ;;
    esac
    shift
done
[[ ${#TARGETS[@]} -eq 0 ]] && TARGETS=(linux)

has_target() {
    local target
    for target in "${TARGETS[@]}"; do
        [[ "$target" == "$1" ]] && return 0
    done
    return 1
}

# Copies whatever optional defaults are available from the stable source folders
# (pokemon_data/ + pokemon_images/, see locate_game_data in common.sh); missing
# data never fails a compile.
package_game_data() {
    local package_dir="$1"
    local defaults="$package_dir/DefaultData"
    local copied=0
    local missing=()
    local f image
    locate_game_data

    if [[ -d "$GAME_DATA_DIR" ]]; then
        mkdir -p "$defaults"
        for f in pokemon.json moves.json abilities.json type_chart.json; do
            if [[ -f "$GAME_DATA_DIR/$f" ]]; then
                cp "$GAME_DATA_DIR/$f" "$defaults/$f"
                copied=1
            elif [[ "$f" != "type_chart.json" ]]; then
                missing+=("$f")
            fi
        done
    else
        missing+=("$GAME_DATA_DIR")
    fi

    if [[ -d "$GAME_IMAGES_DIR" ]]; then
        while IFS= read -r -d '' image; do
            mkdir -p "$defaults/images"
            cp "$image" "$defaults/images/$(basename "$image")"
            copied=1
        done < <(
            # -L: the stable source folder may be a symlink (e.g. pokemon_images
            # pointing at the website's image folder); plain find would not descend
            # into it and silently package zero sprites.
            find -L "$GAME_IMAGES_DIR" -maxdepth 1 -type f \
                \( -iname '*.png' -o -iname '*.jpg' -o -iname '*.jpeg' -o -iname '*.webp' \) -print0
        )
    else
        missing+=("$GAME_IMAGES_DIR")
    fi

    if [[ $copied -eq 0 ]]; then
        warn "No optional game data files found; packaging without DefaultData. Add your data to the stable source folders $GAME_DATA_DIR and $GAME_IMAGES_DIR (override with POKEMON_DATA_DIR or POKEMON_IMAGES_DIR); files inside dist/ are regenerated on every build."
        if [[ -e "$defaults" ]]; then clean_dist_path "$defaults"; fi
        return 0
    fi
    if [[ ${#missing[@]} -gt 0 ]]; then
        warn "Optional game data is incomplete (${missing[*]}); packaging the available files only."
    fi

    write_data_version "$package_dir"
    ok "DefaultData copied from the stable source ($GAME_DATA_DIR, $GAME_IMAGES_DIR) with SHA-256 hashes in data-version.txt"
}

require_rust
resolve_arch
ok "Cargo $CARGO_VERSION found: $CARGO"
mkdir -p "$DIST_DIR"
cd "$PROJECT_ROOT"

CARGO_OPTIONS=()
if [[ $OFFLINE -eq 1 ]]; then
    CARGO_OPTIONS=(--offline)
    info "Offline mode: Cargo will use locally cached dependencies"
fi

if [[ $RUN_TESTS -eq 1 ]]; then
    info "Running workspace tests"
    "$CARGO" "${CARGO_OPTIONS[@]}" test --workspace
    ok "Tests passed"
else
    info "Skipping workspace tests (--skip-tests)"
fi

PROFILE_DIR="release"
if [[ $DEBUG -eq 1 ]]; then
    PROFILE_DIR="debug"
    info "Building $APP_PACKAGE with Cargo's debug profile"
    "$CARGO" "${CARGO_OPTIONS[@]}" build -p "$APP_PACKAGE"
else
    info "Building $APP_PACKAGE with Cargo's release profile"
    "$CARGO" "${CARGO_OPTIONS[@]}" build --release -p "$APP_PACKAGE"
fi

TARGET_DIR="${CARGO_TARGET_DIR:-$PROJECT_ROOT/target}"
[[ "$TARGET_DIR" = /* ]] || TARGET_DIR="$PROJECT_ROOT/$TARGET_DIR"
BINARY="$TARGET_DIR/$PROFILE_DIR/$APP_NAME"
[[ -f "$BINARY" ]] || die "Expected binary was not produced: $BINARY"

LINUX_DIR="$DIST_DIR/$APP_NAME-$APP_VERSION-linux-$PACKAGE_ARCH"
if has_target linux || has_target appimage; then
    info "Assembling $(basename "$LINUX_DIR")"
    guard_packaged_data_edits "$LINUX_DIR"
    clean_dist_path "$LINUX_DIR"
    mkdir -p "$LINUX_DIR"
    cp "$BINARY" "$LINUX_DIR/$APP_NAME"
    chmod +x "$LINUX_DIR/$APP_NAME"
    cp "$PROJECT_ROOT/README.md" "$LINUX_DIR/README.md"
    cp "$PROJECT_ROOT/packaging/linux/$APP_ID.png" "$LINUX_DIR/$APP_ID.png"
    cp "$PROJECT_ROOT/packaging/linux/$APP_ID.desktop" "$LINUX_DIR/$APP_ID.desktop"
    cp "$SCRIPT_DIR/install.sh" "$LINUX_DIR/install.sh"
    chmod +x "$LINUX_DIR/install.sh"
    package_game_data "$LINUX_DIR"

    if has_target linux; then
        clean_dist_path "$LINUX_DIR.tar.gz"
        tar -C "$DIST_DIR" -czf "$LINUX_DIR.tar.gz" "$(basename "$LINUX_DIR")"
        ok "Linux build: dist/$(basename "$LINUX_DIR")/ and dist/$(basename "$LINUX_DIR").tar.gz"
    fi
fi

if has_target appimage; then
    tool="$TOOLS_DIR/appimagetool-$APPIMAGE_ARCH.AppImage"
    if [[ ! -x "$tool" ]] && command -v appimagetool >/dev/null 2>&1; then
        tool="$(command -v appimagetool)"
    fi
    [[ -x "$tool" ]] || die "appimagetool not found. Run ./scripts/setup.sh or install appimagetool."

    info "Building the AppImage"
    APPDIR="$DIST_DIR/AppDir"
    clean_dist_path "$APPDIR"
    mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" "$APPDIR/usr/share/icons/hicolor/256x256/apps"
    cp -a "$LINUX_DIR/." "$APPDIR/usr/bin/"
    for extra in install.sh "$APP_ID.desktop" "$APP_ID.png"; do
        clean_dist_path "$APPDIR/usr/bin/$extra"
    done
    install -m 755 "$PROJECT_ROOT/packaging/linux/AppRun" "$APPDIR/AppRun"
    cp "$PROJECT_ROOT/packaging/linux/$APP_ID.desktop" "$APPDIR/$APP_ID.desktop"
    cp "$PROJECT_ROOT/packaging/linux/$APP_ID.desktop" "$APPDIR/usr/share/applications/"
    cp "$PROJECT_ROOT/packaging/linux/$APP_ID.png" "$APPDIR/$APP_ID.png"
    cp "$PROJECT_ROOT/packaging/linux/$APP_ID.png" "$APPDIR/usr/share/icons/hicolor/256x256/apps/"
    ln -sf "$APP_ID.png" "$APPDIR/.DirIcon"

    APPIMAGE="$DIST_DIR/$APP_NAME-$APP_VERSION-$APPIMAGE_ARCH.AppImage"
    clean_dist_path "$APPIMAGE"
    # Allows appimagetool to run without FUSE in containers and CI.
    ARCH="$APPIMAGE_ARCH" APPIMAGE_EXTRACT_AND_RUN=1 "$tool" --no-appstream "$APPDIR" "$APPIMAGE"
    chmod +x "$APPIMAGE"
    clean_dist_path "$APPDIR"
    ok "AppImage: dist/$(basename "$APPIMAGE")"
fi

ok "Done. Packages are in $DIST_DIR"
