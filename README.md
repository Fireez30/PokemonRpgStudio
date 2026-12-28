# Pokémon RPG Studio

Pokémon RPG Studio is a local-first desktop companion for the FaeresDev Pokémon tabletop RPG tools. This branch is a **pure-Rust rewrite** using `egui`/`eframe`; the former C#/Avalonia implementation has been removed.

- **Current version:** 1.2.7
- **Desktop targets:** Linux and Windows
- **UI:** Rust `egui`/`eframe`
- **Android:** deferred by project decision
- **Status:** all original feature areas have Rust implementations. Remaining behavioral and visual parity differences are listed in [Rust port status](docs/rust-port-status.md).

The images in `docs/screenshots/` show the previous C# UI and are retained as historical visual references, not as screenshots of the Rust renderer.

## Features

| Area | Rust implementation |
|------|---------------------|
| **Sheets** | Saved-sheet list and database, search/sort/folder filters, play tracking, HP and injuries, stats, moves, skills, roll log, duplication, import and export. |
| **Sheet Editor** | Species selection, levels, nature history, abilities, point allocation, move lists, tutor points, notes, validation, drafts, manual/automatic save, and `Ctrl+S`. |
| **Pokédex** | Species details, sprites, type multipliers, stats, evolutions, abilities and learnsets; local species editing and create-sheet handoff. |
| **Moves / Abilities** | Searchable and sortable catalogs, filters, details, learner/holder lists, and plain-text/TSV copy actions. |
| **Teams / Team Card** | Six-slot teams, saved-sheet links, ad-hoc cards, trainer images, and real **1708×960** PNG export. |
| **Encounters** | Zones, rarity sections, folders and filters, encounter rolls, outbreak table, and website JSON import/export. |
| **Shops** | Shop viewer/editor, stock and prices, pictures, native persistence, and portable JSON exchange with embedded pictures. |
| **Item Wiki** | Sections and items, drag/drop organization, pictures, automatic shop scanning, and independent persistence/image cleanup. |
| **Tools** | Dice expressions and RPG rolls, the 21-type chart, analyzer, and a grid whiteboard with drawing, images, tokens, undo/redo, zoom/pan, and PNG export. |
| **Settings** | Themes, export image URL, data/sprite folders, data installation and restoration, cache refresh, website import, export-all, and full persistence flush. |

The shell includes responsive navigation, dark/light/system themes, notifications, confirmation dialogs, native file pickers, missing-data recovery, and close-time **Save & Close / Discard & Close / Cancel** handling when unsaved work remains.

### Omarchy theme sync

When the app runs in an active Omarchy Hyprland session, **Settings → Appearance** also offers **Omarchy**. That mode reads the active palette from `~/.local/state/omarchy/current/theme/colors.toml` and checks it once per second, so switching Omarchy themes updates the app without a restart. The integration is read-only and supports both dark and light Omarchy themes.

Other desktops never read Omarchy files and show only Dark, Light, and System. If a settings file containing `Theme: "Omarchy"` is moved to another desktop, the app safely falls back to System. Dark, Light, and System retain their existing behavior on Omarchy too; sync is opt-in through the Omarchy mode.

## Local data

Default folders are:

| Platform | Folder |
|----------|--------|
| Linux | `~/.local/share/PokemonRpgStudio/` |
| Windows | `%LOCALAPPDATA%\PokemonRpgStudio\` |

```text
PokemonRpgStudio/
├── sheets/<id>.json
├── teams/<id>.json
├── zones/<id>.json
├── whiteboard/          board.json + images/
├── shops/               shops.json + images/
├── wiki/                items.json + images/
├── data/                pokemon.json, moves.json, abilities.json, type_chart.json
└── settings.json
```

Three environment variables support portable or isolated installations:

- `POKEMON_RPG_STUDIO_HOME` — user library and settings;
- `POKEMON_RPG_STUDIO_DATA` — game-data JSON folder;
- `POKEMON_RPG_STUDIO_IMAGES` — sprite folder.

Tests and packaging smoke checks should use temporary folders and these overrides, never a real user's library.

### Compatibility and safety

Ordinary sheet, team, zone, shop, wiki, settings, and whiteboard documents use the existing website/desktop formats. The core provides:

- case-insensitive property matching, comments, trailing commas, flexible legacy scalars, and unknown-field preservation;
- BOM-aware UTF-8, UTF-16, and UTF-32 input;
- website/Markdown importers and Markdown/HTML/CF_HTML sheet exporters;
- atomic replacement for records, data files, and sprites;
- checked reads that distinguish missing documents from corrupt/unreadable ones;
- dirty-revision tracking, external-edit/deletion conflict guards, and verified read-back before save acknowledgement.

Shop portable exchange uses `Format: "pokemon-rpg-studio/shops"`, version 2, with fresh IDs on import and confined picture paths. Native app documents and portable exchange files are intentionally different workflows.

Edge-case differences that remain are documented in [Rust port status](docs/rust-port-status.md), rather than hidden behind a claim of byte-for-byte identity.

### Main rules

| Rule | Formula |
|------|---------|
| Level-up points | `9 + level` |
| Automatic stat bonus | Card (None 0, Normal +1, Shiny +2, Platine +3) + rarity (Normal 0, Shiny +2, Platine +4) on every stat |
| Nature | Lowered stat −2; buffed stat +2, raised to 4 / 5 / 4 by Normal / Shiny / Platine card when non-neutral |
| Final stat | `base + automatic bonus + level-up points`, never below 0 |
| Hit points | `level + 3 × HP + 10` |
| Evades | Physical `DEF / 10`, special `SP.DEF / 10`, speed `SPD / 10`, rounded down |
| Tutor points | `floor(level / 5)` plus manual adjustments, never below 0 |
| Critical hit | Accuracy d20 = 20 doubles damage dice; flat bonuses and stats are added once |
| Type chart | 21 attacking and defending types, including Light, Data, and Sound; dual types multiply |

Automatic point allocation and combat-stage rounding use away-from-zero midpoint rounding where the reference does. Flexible integer parsing, level formatting, and dice final rounding retain their separately specified ties-to-even behavior.

## Game data and sprites

The application reads plain editable files rather than embedding the game database:

```text
data/
├── pokemon.json
├── moves.json
├── abilities.json
├── type_chart.json       optional; the built-in chart is used when absent
└── images/               PNG, JPEG, or WebP sprites (or the folder from POKEMON_RPG_STUDIO_IMAGES)
```

Settings can install updated JSON files, reload data, restore supplied defaults, add/replace sprites, open the relevant folders, and clear/reinject image caches. Pokédex edits are written to the local data copy.

Build-time defaults are optional. Scripts look in `pokemon_data/` and `pokemon_images/`, or in `POKEMON_DATA_DIR` and `POKEMON_IMAGES_DIR`. Available files are copied into `DefaultData/` with SHA-256 hashes in `data-version.txt`. Real game-data corpora are not required for compilation and are not included in this repository.

### Startup validation

`PokemonRpgStudio --check` loads the real configured data without opening a window:

| Exit code | Meaning |
|-----------|---------|
| `0` | Valid required data and at least one sprite |
| `2` | Valid required data but no sprites |
| `3` | Required data is missing |
| `1` | Another initialization, read, or validation failure |

Other commands are `--version` and `--help`.

## Building from source

Requirements: **Rust 1.95 or newer**, Cargo, and rustc. The setup scripts locate an existing toolchain; they do not silently install Rust or system packages.

```bash
cargo run -p pokemon-rpg-studio
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p pokemon-rpg-studio
```

### Linux scripts

```bash
./scripts/setup.sh [--no-appimage]
./scripts/build.sh [linux|appimage|all] [--skip-tests|--offline|--debug]
./scripts/install.sh
```

`build.sh linux` produces an executable folder and `.tar.gz` under `dist/`. `appimage` additionally requires `appimagetool`; `all` means Linux folder plus AppImage, not cross-platform compilation.

### Native Windows scripts

Run on Windows with a native Rust toolchain:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\setup.ps1
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

`build.ps1` produces a folder and ZIP, and invokes Inno Setup when available unless `-NoInstaller` is supplied. Windows/PowerShell/Inno Setup execution must be verified on Windows; Linux syntax inspection is not a substitute.

Installers preserve user data. See script comments and `--help` for update, keep-data, portable-folder, and uninstall options.

## Project structure

```text
PokemonRpgStudio/
├── Cargo.toml                 workspace, version 1.2.7, Rust 1.95 minimum
├── Cargo.lock
├── crates/
│   ├── core/                  models, rules, data, storage, import/export
│   └── app/                   egui/eframe shell, pages, services; binary PokemonRpgStudio
├── packaging/                 native Linux and Windows packaging inputs
├── scripts/                   Cargo-based setup/build/install scripts
├── docs/
│   ├── rust-port-status.md    verification and remaining parity differences
│   └── screenshots/           historical C# images
└── README.md
```

## Current verification

The final Rust checkpoint passes:

- `cargo fmt --all -- --check`;
- `cargo check --workspace --all-targets`;
- `cargo clippy --workspace --all-targets -- -D warnings`;
- **464 tests: 268 app and 196 core, 0 failed**;
- native Linux window smoke tests using synthetic temporary data, including real rendering, navigation, a dice roll, and clean close;
- native Omarchy dark/light rendering and live palette replacement, plus non-Omarchy fallback, verified with temporary theme state;
- `--check` exit codes `0`, `1`, `2`, and `3` using temporary fixtures;
- shell syntax and `git diff --check` validation.

See [Rust port status](docs/rust-port-status.md) for package-building scope, untested host-specific installers, and the remaining parity list.

## Unreleased notes

- Replaced the C#/Avalonia application with the Rust workspace and removed the old solution/projects/views.
- Ported all feature areas, local persistence, import/export, settings, native packaging scripts, and startup validation.
- Added checked storage and conflict-safe save/close behavior, including independent Shop and Item Wiki picture lifetimes.
- Android remains deferred; team-card rendering and a small number of edge-case behaviors are not pixel- or byte-identical to the former application.

---

Pokémon RPG Studio is a fan-made tool for a private tabletop campaign by Faeres. Pokémon and Pokémon names are trademarks of Nintendo, Creatures Inc. and GAME FREAK inc.
