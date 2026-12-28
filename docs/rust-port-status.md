# Pokémon RPG Studio — Rust port status

## Current state

The C#/Avalonia solution, projects, views, and tests have been removed from this branch. The replacement is a pure-Rust Cargo workspace:

- `crates/core`: models, rules, game data, storage, search/sort, import and export.
- `crates/app`: the `egui`/`eframe` desktop shell, all feature pages, services, and the `PokemonRpgStudio` binary.
- `scripts/` and `packaging/`: native Linux and Windows build/install inputs.

Version is **1.2.7**, with Rust **1.95** as the minimum toolchain. Linux and Windows are the desktop targets. **Android is deferred by project decision.**

All original feature areas have Rust implementations. This is not a claim that every pixel, clipboard format, culture-specific comparison, or JSON byte sequence is identical to the former application; the remaining differences are listed below.

## Implemented

- Responsive navigation, dark/light/system themes plus opt-in live Omarchy palette sync on Omarchy Hyprland sessions, native pickers, notifications, confirmations, application icon, missing-data recovery, and default-data staging.
- Sheets list/database and Sheet Editor; Pokédex viewer/editor; Moves and Abilities catalogs; Teams and 1708×960 Team Card PNGs; Encounters; Shops; Item Wiki; Dice, Type Chart, Analyzer, and Whiteboard tools; full Settings data workflows.
- Local persistence for settings, sheets/editor play state, teams, zones, Pokédex edits, shops, Item Wiki, and whiteboard, with shell flush and close-time Save/Discard/Cancel handling.
- Website and Markdown import, Markdown/HTML/CF_HTML export, library export-all, and portable shop exchange (`pokemon-rpg-studio/shops`, version 2).
- Case-insensitive/legacy JSON handling, unknown-field preservation, BOM-aware UTF-8/UTF-16/UTF-32 input, strict-versus-flexible numeric compatibility, and the complete 21×21 type chart.
- Atomic record/data/sprite replacement; checked missing-versus-corrupt reads; dirty-revision and external-edit/deletion guards; checked read-back before acknowledgement; independent Shop and Item Wiki image cleanup.
- Flush-first Settings import/export, same-ID draft conflict checks, and atomic per-file installation. Multi-record imports and multi-file installations are atomic per record/file, not transaction-wide.

## Verification

The final source checkpoint passes:

| Check | Result |
|-------|--------|
| `cargo fmt --all -- --check` | Passed |
| `cargo check --workspace --all-targets` | Passed with no warnings |
| `cargo clippy --workspace --all-targets -- -D warnings` | Passed with zero diagnostics |
| `cargo test --workspace` | **464 passed, 0 failed**: 268 app and 196 core |
| `PokemonRpgStudio --check` with synthetic fixtures | Exit `0` valid data+sprites, `2` no sprites, `3` missing data, and `1` malformed JSON all verified |
| Native Linux GUI smoke | Sheets, Pokédex, Settings, Item Wiki, and Tools rendered with real synthetic data/sprites; a live dice expression returned a detailed result; clean native close exited `0` |
| Omarchy theme smoke | Real Catppuccin colors rendered correctly; a temporary atomic dark-to-light palette replacement updated the running app; disabled Omarchy markers fell back to the built-in System palette without reading the fake palette |
| Final packaged screenshot recapture | Passed using the release binary: corrected Sheets/Dice text and single-line Pokédex type badges verified; clean close exited `0` |
| Script checks | `bash -n`, `sh -n`, and `git diff --check` passed |
| Linux release package | Folder and tarball built successfully offline; archive listing and packaged `--version` verified |
| Packaged default data | Four SHA-256 hashes verified; packaged `--check` discovered and staged the defaults, then exited `0` with one species, two moves, one ability, and one sprite |

All filesystem tests used synthetic fixtures and temporary directories. The real `~/.local/share/PokemonRpgStudio` library was not used. No real full game-data corpus was available, so the tests do not claim a full-catalog content validation.

Native dirty-close logic is covered by headless tests, including an egui close-request/cancel-close test; the native smoke tests exercised clean closes. Native `rfd` dialogs and actual OS file-manager launching were not interactively exercised; their explicit-path logic is tested.

Windows/PowerShell/Inno Setup execution remains untested on this Linux host. `shellcheck` and `pwsh` are unavailable. **AppImage was not built** in the final verification pass.

## Remaining parity differences

### UI and workflow

- Team cards are structurally equivalent but not pixel-identical to Avalonia; fallback artwork is simplified.
- Rich HTML clipboard copying is not reproduced. Plain-text/TSV copy and the available file exporters remain.
- Dedicated folder create/rename/delete management is not exposed on the Sheets/Encounters pages. Folder filtering and per-record folder assignment exist, and the core contains folder operations.
- Sheets use a shared selection rather than the original multi-tab strip and every original tab shortcut.
- Session notes mark the workspace dirty immediately instead of using the original 0.8-second debounce. Roll logs and critical-ready state are intentionally session state, not save files.
- The core/Settings website importer covers server folders and root arrays, but not every recursive legacy bundle case is exposed through every Sheets-page import path.
- Pokédex Mega JSON, evolution moves, and extension fields are preserved, but not every one is editable in the form. There is no prompt before discarding unapplied Pokédex form edits.
- Moves/Abilities filter and sort changes recompute catalog-derived row snapshots rather than reproducing the old control virtualization exactly.

### Data and platform edge cases

- Timestamps retain the correct instant but are normalized to UTC and emitted with `+00:00`; the original numeric offset spelling/local time is not retained.
- Raw JSON object/array whitespace and some number spelling (for example exponent notation) can normalize on save. Undefined numeric sort-enum values fall back to that field's default instead of round-tripping the unknown number.
- Sheet text sorting uses ordinal lowercase comparison, not .NET `CurrentCultureIgnoreCase` collation.
- Custom ability sections use `BTreeMap` lexicographic order rather than the reference runtime's JSON insertion order.
- Android packaging is intentionally absent. Windows installers and AppImage require their respective native tools/hosts for final verification.

## Package verification

The final Linux package was produced with:

```bash
POKEMON_DATA_DIR=/tmp/pokemon-rpg-studio-rust-smoke/default-data \
POKEMON_IMAGES_DIR=/tmp/pokemon-rpg-studio-rust-smoke/default-images \
  ./scripts/build.sh linux --skip-tests --offline
```

Outputs:

- `dist/PokemonRpgStudio-1.2.7-linux-x64/`
- `dist/PokemonRpgStudio-1.2.7-linux-x64.tar.gz`

The tarball listing completed successfully. The packaged binary reported `PokemonRpgStudio 1.2.7`. Its four `DefaultData/data-version.txt` hashes were independently recomputed and matched. Running that binary with only `POKEMON_RPG_STUDIO_HOME` pointed at a new temporary directory discovered `DefaultData` beside the executable, staged the three required JSON files, generated the type chart, copied one sprite, and returned `--check` exit code `0`.

The same packaged release binary was used for the final native screenshot recapture and clean-close test. Windows packages/installers and AppImage were not produced in this pass.
