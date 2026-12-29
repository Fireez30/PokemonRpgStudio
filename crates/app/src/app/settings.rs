//! Data-management Settings page and its testable application actions.
//!
//! The native pickers live at the edge of this module. The actions themselves
//! accept explicit paths so portable hosts and tempdir tests never need to
//! open a dialog or touch a real user's library.

use super::*;
use crate::services::app_services::{
    DataInstallReport, DataSeedReport, SpriteInstallReport, atomic_write, paths_equal,
};
use crate::widgets::section;
use pokemon_rpg_studio_core::data::ImageResolver;
use pokemon_rpg_studio_core::export::DEFAULT_IMAGE_BASE_URL;
use pokemon_rpg_studio_core::models::{SheetRecord, StoredRecord, TeamRecord, ZoneRecord};
use pokemon_rpg_studio_core::storage::{AppPaths, ImportReport, UserLibrary, WebsiteImporter};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::process::Command;

/// User-facing description kept next to the flush action. Every persistent
/// document is named, including the Item Wiki and its independent pictures.
pub const FLUSH_DESCRIPTION: &str = "Flush covers settings/Dice and section views, zones, Pokédex edits, Sheets and the Sheet Editor, Teams, Shops, Item Wiki, and the whiteboard. Shop and Item Wiki picture cleanup is included; picture imports are written when chosen.";
pub const FLUSH_SUCCESS: &str = "Settings/Dice, section views, zones, Pokédex edits, Sheets/Editor, Teams, Shops, Item Wiki, and whiteboard flushed.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LibraryExportKind {
    Sheets,
    Teams,
    Zones,
    Shops,
}

impl LibraryExportKind {
    fn title(self) -> &'static str {
        match self {
            Self::Sheets => "sheets",
            Self::Teams => "teams",
            Self::Zones => "zones",
            Self::Shops => "shops",
        }
    }

    fn one(self) -> &'static str {
        match self {
            Self::Sheets => "sheet",
            Self::Teams => "team",
            Self::Zones => "zone",
            Self::Shops => "shop",
        }
    }
}

#[derive(Clone, Debug)]
enum SettingsAction {
    Theme(ThemeMode),
    ImageBaseUrl(String),
    InstallData(Vec<PathBuf>),
    ReloadData,
    RestoreData,
    InstallSprites(Vec<PathBuf>),
    ClearCaches,
    OpenFolder(PathBuf),
    Export(LibraryExportKind, PathBuf),
    ImportFolder(PathBuf),
    ImportFiles(Vec<PathBuf>),
    Flush,
    RetrySpecies,
}

/// Normalize the preference exactly at the settings boundary: blank values
/// restore the website default and nonblank values are trimmed.
pub fn normalized_image_base_url(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        DEFAULT_IMAGE_BASE_URL.to_owned()
    } else {
        value.to_owned()
    }
}

/// Open an existing folder with the host's normal file manager. This low-level
/// helper deliberately never creates a caller-supplied path. Settings actions
/// use `open_known_folder` for the small set of app-owned folders that may be
/// created on demand. Windows uses Explorer, macOS uses `open`, and Linux/other
/// Unix desktops use `xdg-open`; the child is deliberately not waited on.
pub fn open_folder(path: &Path) -> io::Result<()> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a folder", path.display()),
        ));
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer").arg(path).spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(path).spawn()?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open").arg(path).spawn()?;
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "opening folders is not supported on this platform",
        ));
    }
    Ok(())
}

fn picker_directory(path: &Path) -> Option<PathBuf> {
    path.is_dir().then(|| path.to_path_buf())
}

fn pick_files(title: &str, directory: Option<&Path>, images: bool) -> Option<Vec<PathBuf>> {
    let mut options = FileDialogOptions::new().with_title(title);
    if let Some(directory) = directory.and_then(picker_directory) {
        options = options.with_directory(directory);
    }
    if images {
        options = options.with_filter(FileFilter::images());
    } else {
        options = options
            .with_filter(FileFilter::json())
            .with_filter(FileFilter::new("Markdown", ["md", "markdown"]));
    }
    FileDialogs.open_files(&options)
}

fn pick_json_files(title: &str, directory: Option<&Path>) -> Option<Vec<PathBuf>> {
    let mut options = FileDialogOptions::new()
        .with_title(title)
        .with_filter(FileFilter::json());
    if let Some(directory) = directory.and_then(picker_directory) {
        options = options.with_directory(directory);
    }
    FileDialogs.open_files(&options)
}

fn pick_folder(title: &str, directory: Option<&Path>) -> Option<PathBuf> {
    let mut options = FileDialogOptions::new().with_title(title);
    if let Some(directory) = directory.and_then(picker_directory) {
        options = options.with_directory(directory);
    }
    FileDialogs.pick_folder(&options)
}

fn pick_save_json(title: &str, file_name: &str, directory: Option<&Path>) -> Option<PathBuf> {
    let mut options = FileDialogOptions::new()
        .with_title(title)
        .with_file_name(file_name)
        .with_filter(FileFilter::json());
    if let Some(directory) = directory.and_then(picker_directory) {
        options = options.with_directory(directory);
    }
    FileDialogs.save_file(&options)
}

/// Read every JSON record through the checked core API. Export and import
/// refresh must not mistake an unreadable record for an absent one or accept
/// a partial snapshot; BOM-aware decoding is provided by the core store.
fn read_store_records<T>(store: &JsonRecordStore<T>, what: &str) -> Result<Vec<T>, String>
where
    T: StoredRecord + Serialize + DeserializeOwned,
{
    store
        .list_checked()
        .map_err(|error| format!("Could not read {what} library: {error}"))
}

fn export_store_json<T>(store: &JsonRecordStore<T>, what: &str) -> Result<(usize, String), String>
where
    T: StoredRecord + Serialize + DeserializeOwned,
{
    let records = read_store_records(store, what)?;
    if records.is_empty() {
        return Err(format!("There is no {what} to export."));
    }
    let count = records.len();
    let json = pokemon_rpg_studio_core::json::to_string_pretty(&records)
        .map_err(|error| format!("Could not export {what}s: {error}"))?;
    Ok((count, json))
}

fn write_export(path: &Path, json: &str, what: &str) -> Result<(), String> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        && !parent.is_dir()
    {
        return Err(format!(
            "Could not write {what} export: folder {} does not exist",
            parent.display()
        ));
    }
    atomic_write(path, json.as_bytes())
        .map_err(|error| format!("Could not write {what} export: {error}"))
}

#[derive(Default)]
struct StagedLibraryImport {
    report: ImportReport,
    sheets: Vec<SheetRecord>,
    teams: Vec<TeamRecord>,
    zones: Vec<ZoneRecord>,
}

/// Run the core importer against an isolated library. Besides providing a
/// preflight for manual-draft ID collisions, committing these exact staged
/// records avoids a second import generating different IDs for new records.
fn stage_website_import(path: &Path, data: &GameData) -> Result<StagedLibraryImport, String> {
    let staging = tempfile::tempdir()
        .map_err(|error| format!("Could not create an import staging folder: {error}"))?;
    let paths = AppPaths::with_overrides(staging.path(), None, None)
        .map_err(|error| format!("Could not create an import staging library: {error}"))?;
    let library = UserLibrary::new(&paths)
        .map_err(|error| format!("Could not create an import staging library: {error}"))?;
    let report = WebsiteImporter::import_path(path, &library, Some(data))
        .map_err(|error| format!("Import failed: {error}"))?;
    let sheets = read_store_records(&library.sheets, "sheet")?;
    let teams = read_store_records(&library.teams, "team")?;
    let zones = read_store_records(&library.zones, "zone")?;
    Ok(StagedLibraryImport {
        report,
        sheets,
        teams,
        zones,
    })
}

fn commit_store_records<T>(
    store: &JsonRecordStore<T>,
    records: &[T],
    what: &str,
) -> Result<(), String>
where
    T: StoredRecord + Serialize + DeserializeOwned + Clone,
{
    for mut record in records.iter().cloned() {
        let id = record.id().to_owned();
        store
            .save_without_touch(&mut record)
            .map_err(|error| format!("Could not import {what} “{id}”: {error}"))?;
    }
    Ok(())
}

fn commit_staged_import(library: &UserLibrary, staged: &StagedLibraryImport) -> Result<(), String> {
    commit_store_records(&library.sheets, &staged.sheets, "sheet")?;
    commit_store_records(&library.teams, &staged.teams, "team")?;
    commit_store_records(&library.zones, &staged.zones, "zone")?;
    Ok(())
}

fn data_file_info(path: &Path, optional: bool) -> String {
    match fs::metadata(path) {
        Ok(metadata) => {
            let size = if metadata.len() < 1024 * 1024 {
                format!("{:.1} KB", metadata.len() as f64 / 1024.0)
            } else {
                format!("{:.1} MB", metadata.len() as f64 / (1024.0 * 1024.0))
            };
            match metadata.modified() {
                Ok(modified) => {
                    let modified: chrono::DateTime<chrono::Local> = modified.into();
                    format!("{size} · {}", modified.format("%Y-%m-%d %H:%M"))
                }
                Err(_) => size,
            }
        }
        Err(_) if optional => "missing: built-in chart used".to_owned(),
        Err(_) => "missing".to_owned(),
    }
}

impl StudioApp {
    /// Update and immediately persist the image base URL used by sheet
    /// exports. The shared sheet workspace is updated even if the settings
    /// write fails, so the user's edit is not silently lost.
    pub fn set_image_base_url(&mut self, value: impl Into<String>) -> Result<(), String> {
        let value = normalized_image_base_url(&value.into());
        let Some(services) = self.services.as_mut() else {
            return Ok(());
        };
        services.settings_mut().image_base_url = value.clone();
        self.sheet_workspace()
            .borrow_mut()
            .set_image_base_url(value);
        self.sync_settings_from_pages();
        self.save_settings_if_changed()?;
        Ok(())
    }

    /// Theme setter used by Settings; unlike the low-level shell setter this
    /// also persists the preference immediately.
    pub fn set_settings_theme(&mut self, ctx: &Context, mode: ThemeMode) -> Result<(), String> {
        self.set_theme_mode(ctx, mode);
        let Some(services) = self.services.as_mut() else {
            return Ok(());
        };
        services.settings_mut().theme = self.theme_mode.title().to_owned();
        self.sync_settings_from_pages();
        self.save_settings_if_changed()?;
        Ok(())
    }

    /// Open only an exact app-owned folder. The low-level `open_folder`
    /// function cannot create arbitrary paths; this helper may create just the
    /// known folders after checking them against the initialized services.
    fn open_known_folder(&self, path: &Path, description: &str) -> Result<PathBuf, String> {
        let services = self
            .services
            .as_ref()
            .ok_or_else(|| "Application services are not initialized.".to_owned())?;
        let known = [
            services.user_dir().to_path_buf(),
            services.data_dir().to_path_buf(),
            services.images_dir().to_path_buf(),
            services.sheets_dir(),
            services.teams_dir(),
            services.zones_dir(),
            services.shops_dir(),
            services.item_wiki_dir(),
            services.whiteboard_dir(),
        ];
        if !known.iter().any(|candidate| paths_equal(candidate, path)) {
            return Err(format!(
                "Refusing to create or open unrecognized folder {}",
                path.display()
            ));
        }
        fs::create_dir_all(path)
            .map_err(|error| format!("Could not create {description}: {error}"))?;
        open_folder(path).map_err(|error| format!("Could not open {description}: {error}"))?;
        Ok(path.to_path_buf())
    }

    pub fn open_user_folder(&self) -> Result<PathBuf, String> {
        let path = self
            .services
            .as_ref()
            .ok_or_else(|| "Application services are not initialized.".to_owned())?
            .user_dir()
            .to_path_buf();
        self.open_known_folder(&path, "user folder")
    }

    pub fn open_data_folder(&self) -> Result<PathBuf, String> {
        let path = self
            .services
            .as_ref()
            .ok_or_else(|| "Application services are not initialized.".to_owned())?
            .data_dir()
            .to_path_buf();
        self.open_known_folder(&path, "data folder")
    }

    pub fn open_sprites_folder(&self) -> Result<PathBuf, String> {
        let path = self
            .services
            .as_ref()
            .ok_or_else(|| "Application services are not initialized.".to_owned())?
            .images_dir()
            .to_path_buf();
        self.open_known_folder(&path, "sprites folder")
    }

    /// Install selected data files independently, then reload only when at
    /// least one file was installed. Pending documents are flushed first so a
    /// species edit cannot overwrite the newly installed snapshot.
    pub fn install_data_files<I, P>(&mut self, files: I) -> Result<DataInstallReport, String>
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let files: Vec<PathBuf> = files
            .into_iter()
            .map(|path| path.as_ref().to_path_buf())
            .collect();
        if files.is_empty() {
            return Ok(DataInstallReport::default());
        }
        self.flush_persistence()?;
        let data_dir = self
            .services
            .as_ref()
            .ok_or_else(|| "Application services are not initialized.".to_owned())?
            .data_dir()
            .to_path_buf();
        let report = AppServices::install_data_files(&data_dir, &files);
        if !report.installed.is_empty() {
            self.reload_game_data().map_err(|error| {
                format!(
                    "Installed {} but could not reload game data: {error}",
                    report.installed.join(", ")
                )
            })?;
        }
        Ok(report)
    }

    /// Restore shipped data and sprites after the ordinary persistence flush.
    /// The explicit default folders captured at initialization make this
    /// operation deterministic in tests and portable hosts.
    pub fn restore_default_data(&mut self) -> Result<DataSeedReport, String> {
        self.flush_persistence()?;
        let report = self
            .services
            .as_mut()
            .ok_or_else(|| "Application services are not initialized.".to_owned())?
            .restore_default_data()
            .map_err(|error| format!("Could not restore the data: {error}"))?;
        self.clear_image_caches_and_reinject()?;
        self.inject_services()?;
        Ok(report)
    }

    pub fn request_restore_default_data(&mut self) {
        let available = self
            .services
            .as_ref()
            .is_some_and(AppServices::has_restorable_default_data);
        if !available {
            self.notifications
                .error("No default data was found next to the application.");
            return;
        }
        self.settings_restore_pending = true;
        self.ask_confirmation(
            ConfirmationDialog::new(
                "Restore default data",
                "Replace pokemon.json, moves.json, abilities.json, type_chart.json and the shipped sprites in your data folder? Installed updates, replaced sprites and Pokédex edits will be lost; sprites you added are kept.",
            )
            .with_confirm_label("Restore")
            .destructive(true),
        );
    }

    pub(crate) fn complete_settings_restore_confirmation(&mut self, result: ConfirmationResult) {
        if !self.settings_restore_pending {
            return;
        }
        self.settings_restore_pending = false;
        if result != ConfirmationResult::Confirmed {
            return;
        }
        match self.restore_default_data() {
            Ok(report) => {
                let mut copied = report.seeded_files.clone();
                if !report.seeded_sprites.is_empty() {
                    copied.push(format!("{} sprites", report.seeded_sprites.len()));
                }
                self.notifications.success(if copied.is_empty() {
                    "Default data restored.".to_owned()
                } else {
                    format!("Restored {}.", copied.join(", "))
                });
                if !report.warnings.is_empty() {
                    self.notifications.warning(report.warnings.join("\n"));
                }
            }
            Err(error) => {
                self.notifications.error(error);
            }
        }
    }

    /// Add/replace sprites and refresh every sprite/texture consumer without
    /// replacing any document snapshot or dirty editor draft.
    pub fn install_sprites<I, P>(&mut self, files: I) -> Result<SpriteInstallReport, String>
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let report = self
            .services
            .as_ref()
            .ok_or_else(|| "Application services are not initialized.".to_owned())?
            .install_sprites(files);
        if !report.installed.is_empty() {
            self.clear_image_caches_and_reinject()?;
        }
        Ok(report)
    }

    /// Clear resolved sprite paths and all app-owned texture caches, then
    /// reinject the same shared Arc<ImageResolver> into each consumer. This is
    /// intentionally not a document reload, so unrelated dirty drafts survive.
    pub fn clear_image_caches_and_reinject(&mut self) -> Result<(), String> {
        self.image_cache.clear();
        self.pokedex_page.clear_sprite_textures();
        self.sheets_page.clear_sprite_textures();
        self.sheet_editor_page.clear_sprite_textures();
        self.whiteboard_page.clear_image_cache();
        self.shops_page.clear_image_cache();
        self.shop_editor_page.clear_image_cache();
        self.item_wiki_page.clear_image_caches();

        let Some(services) = self.services.as_ref() else {
            return Ok(());
        };
        services.refresh_sprites();
        let resolver = services.shared_images();
        self.pokedex_page
            .set_shared_image_resolver(resolver.clone());
        self.sheets_page.set_shared_image_resolver(resolver.clone());
        self.sheet_editor_page
            .set_shared_image_resolver(resolver.clone());
        self.teams_page.set_shared_image_resolver(resolver.clone());
        self.team_card_page
            .set_shared_image_resolver(resolver.clone());
        self.team_workspace()
            .borrow_mut()
            .set_shared_image_resolver(resolver.clone());
        let sprite_resolver = resolver.clone();
        self.whiteboard_page
            .set_pokemon_sprite_resolver(move |name| sprite_resolver.resolve_default(name));
        self.item_wiki_page.set_shared_core_image_resolver(resolver);
        Ok(())
    }

    /// Short alias for the Settings cache button and portable hosts.
    pub fn clear_image_caches(&mut self) -> Result<(), String> {
        self.clear_image_caches_and_reinject()
    }

    /// Flush automatic persistence and verify that no failed/re-entrant change
    /// set remains. Manual drafts are handled separately because flushing them
    /// may require an explicit user decision.
    fn flush_for_settings_action(&mut self, action: &str) -> Result<(), String> {
        self.flush_persistence().map_err(|error| {
            format!("{action} aborted because current data could not be flushed: {error}")
        })?;
        let pending = self.remaining_automatic_changes();
        if !pending.is_empty() {
            return Err(format!(
                "{action} aborted because unsaved changes remain: {}",
                pending.join("; ")
            ));
        }
        Ok(())
    }

    fn remaining_automatic_changes(&self) -> Vec<String> {
        let mut pending = Vec::new();
        let sheet_shared = self.sheet_workspace();
        let sheets = sheet_shared.borrow();
        if sheets.is_dirty() {
            pending.push(format!(
                "sheets: {}",
                sheets
                    .dirty_ids()
                    .iter()
                    .chain(sheets.deleted_ids().iter())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        drop(sheets);
        let team_shared = self.team_workspace();
        let teams = team_shared.borrow();
        if teams.is_dirty() || teams.has_deletions() {
            pending.push(format!(
                "teams: {}",
                teams
                    .dirty_ids()
                    .iter()
                    .chain(teams.deleted_ids().iter())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        drop(teams);
        let trainer_shared = self.trainer_workspace();
        let trainers = trainer_shared.borrow();
        if trainers.is_dirty() {
            pending.push(format!(
                "trainers: {}",
                trainers
                    .dirty_ids()
                    .chain(trainers.deleted_ids())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        drop(trainers);
        if self.encounters_page.is_dirty()
            || super::zone_collection_dirty(self.encounters_page.zones(), &self.zone_snapshot)
        {
            pending.push("zones".to_owned());
        }
        if self.shop_workspace().borrow().is_dirty() {
            pending.push("shops".to_owned());
        }
        if self.item_wiki_page.is_dirty() {
            pending.push("Item Wiki".to_owned());
        }
        if self.whiteboard_page.is_dirty() {
            pending.push("whiteboard".to_owned());
        }
        if self.pending_species_edit_count() > 0 {
            pending.push("Pokédex edits".to_owned());
        }
        if self.pending_team_assignment_count() > 0 {
            pending.push("team assignments".to_owned());
        }
        if self.sheet_editor_page.has_pending_save()
            || self.sheet_editor_page.pending_close_requests() > 0
        {
            pending.push("Sheet Editor save/close requests".to_owned());
        }
        pending
    }

    fn ad_hoc_team_draft(&self) -> Option<TeamRecord> {
        let shared = self.team_workspace();
        let workspace = shared.borrow();
        (workspace.card_mode() == TeamCardMode::AdHoc).then(|| workspace.card_record())
    }

    /// Return a clear error before a staged import can overwrite a manual
    /// draft with the same record ID. Both the current and original sheet IDs
    /// matter because saving a renamed draft can delete its original record.
    fn import_conflict_error(&self, staged: &StagedLibraryImport) -> Option<String> {
        if self.sheet_editor_page.is_dirty() {
            let draft_id = self
                .sheet_editor_page
                .draft()
                .map(|draft| draft.id.as_str());
            let original_id = self.sheet_editor_page.original_id();
            if let Some(imported) = staged.sheets.iter().find(|record| {
                Some(record.id.as_str()) == draft_id || Some(record.id.as_str()) == original_id
            }) {
                return Some(format!(
                    "Import aborted: the manual Sheet Editor draft and imported sheet use the same ID “{}”. Save or cancel the draft before importing; no imported records were written.",
                    imported.id
                ));
            }
        }
        if let Some(draft) = self.ad_hoc_team_draft()
            && let Some(imported) = staged.teams.iter().find(|record| record.id == draft.id)
        {
            return Some(format!(
                "Import aborted: the ad-hoc team card draft and imported team use the same ID “{}”. Save the card as a team or return to the selected team before importing; no imported records were written.",
                imported.id
            ));
        }
        None
    }

    fn prepare_export(&mut self, kind: LibraryExportKind) -> Result<(), String> {
        self.flush_for_settings_action("Export")?;
        if kind == LibraryExportKind::Sheets && self.sheet_editor_page.is_dirty() {
            return Err(
                "Export aborted: the Sheet Editor has a manual draft that was not saved. Save or cancel it before exporting sheets; no export was written."
                    .to_owned(),
            );
        }
        if kind == LibraryExportKind::Teams && self.ad_hoc_team_draft().is_some() {
            return Err(
                "Export aborted: an ad-hoc team card draft is not a saved team and would be omitted. Save it as a team or return to the selected team before exporting; no export was written."
                    .to_owned(),
            );
        }
        Ok(())
    }

    /// Collect source documents which an export must never replace. The
    /// in-memory IDs are included as well so a pre-flush destination check is
    /// effective for a newly created record.
    fn export_source_paths(&self) -> Result<Vec<PathBuf>, String> {
        let services = self
            .services
            .as_ref()
            .ok_or_else(|| "Application services are not initialized.".to_owned())?;
        let mut sources = vec![
            services.settings_file(),
            services.shop_store().shops_file(),
            services.item_wiki_store().items_file(),
            services.whiteboard_store().board_file(),
        ];
        sources.extend(
            DATA_FILE_NAMES
                .iter()
                .map(|name| services.data_dir().join(name))
                .chain(std::iter::once(services.data_dir().join(TYPE_CHART_FILE))),
        );
        for directory in [
            services.sheets_dir(),
            services.teams_dir(),
            services.zones_dir(),
        ] {
            let entries = match fs::read_dir(&directory) {
                Ok(entries) => entries,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(format!(
                        "Could not check export source folder {}: {error}",
                        directory.display()
                    ));
                }
            };
            for entry in entries {
                let entry = entry.map_err(|error| {
                    format!(
                        "Could not check export source folder {}: {error}",
                        directory.display()
                    )
                })?;
                let path = entry.path();
                if path.extension() == Some(OsStr::new("json")) && path.is_file() {
                    sources.push(path);
                }
            }
        }
        for record in self.sheet_workspace().borrow().records() {
            if let Ok(path) = services.library().sheets.file_for(&record.id) {
                sources.push(path);
            }
        }
        for record in self.team_workspace().borrow().records() {
            if let Ok(path) = services.library().teams.file_for(&record.id) {
                sources.push(path);
            }
        }
        for record in self.encounters_page.zones() {
            if let Ok(path) = services.library().zones.file_for(&record.id) {
                sources.push(path);
            }
        }
        Ok(sources)
    }

    fn ensure_export_destination(&self, path: &Path) -> Result<(), String> {
        if self
            .export_source_paths()?
            .iter()
            .any(|source| paths_equal(source, path))
        {
            return Err(format!(
                "Export refused: {} is a source record or application document. Choose a separate export file; the source was not changed.",
                path.display()
            ));
        }
        Ok(())
    }

    /// Import one website/server folder or one JSON/Markdown file through the
    /// core protocol. Current automatic state is flushed first; the import is
    /// staged and checked for manual-draft ID collisions before any real
    /// record is replaced, then clean page snapshots are refreshed.
    pub fn import_website_path(&mut self, path: impl AsRef<Path>) -> Result<ImportReport, String> {
        let path = path.as_ref().to_path_buf();
        self.flush_for_settings_action("Import")?;
        let (library, data) = {
            let services = self
                .services
                .as_ref()
                .ok_or_else(|| "Application services are not initialized.".to_owned())?;
            (services.library().clone(), services.data().clone())
        };
        let staged = stage_website_import(&path, &data)?;
        if let Some(error) = self.import_conflict_error(&staged) {
            return Err(error);
        }
        commit_staged_import(&library, &staged)?;
        let report = staged.report.clone();

        let import_folder = if path.is_dir() {
            Some(path.clone())
        } else {
            path.parent().map(Path::to_path_buf)
        };
        if let Some(folder) = import_folder {
            // Capture page-owned preferences before writing the import
            // location, so this scoped action cannot save a stale theme/sort
            // snapshot over newer unsaved page preferences.
            self.sync_settings_from_pages();
            let mut settings = self.services.as_ref().unwrap().settings().clone();
            settings.last_website_import_folder = Some(folder.to_string_lossy().into_owned());
            *self.services.as_mut().unwrap().settings_mut() = settings;
            // A preference failure is reported but does not misreport the
            // already-completed import as though no records were written.
            if let Err(error) = self.save_settings_if_changed() {
                self.notifications.warning(error);
            }
        }

        self.refresh_library_pages_after_import()
            .map_err(|error| format!("{report}; could not refresh library pages: {error}"))?;
        Ok(report)
    }

    /// Refresh clean Sheets/Teams/Zones snapshots after the staged import is
    /// committed. Automatic workspaces were flushed before import; an
    /// unrelated manual editor/card draft remains owned by its page.
    fn refresh_library_pages_after_import(&mut self) -> Result<(), String> {
        let (sheets, teams, zones) = {
            let services = self
                .services
                .as_ref()
                .ok_or_else(|| "Application services are not initialized.".to_owned())?;
            let sheets = read_store_records(&services.library().sheets, "sheet")?;
            let teams = read_store_records(&services.library().teams, "team")?;
            let zones = read_store_records(&services.library().zones, "zone")?;
            (sheets, teams, zones)
        };

        let sheet_shared = self.sheet_workspace();
        {
            let mut workspace = sheet_shared.borrow_mut();
            if !workspace.is_dirty() && !super::sheet_records_equal(workspace.records(), &sheets) {
                workspace.set_records(sheets.clone());
            }
        }
        // Imported records are the new on-disk baseline. Without this, the
        // next local edit could be misreported as an external-edit conflict.
        self.sync_sheet_baseline(&sheets);
        let team_shared = self.team_workspace();
        {
            let mut workspace = team_shared.borrow_mut();
            if !workspace.is_dirty()
                && !workspace.has_deletions()
                && !super::team_records_equal(workspace.records(), &teams)
            {
                workspace.set_teams(teams.clone());
            }
            // Sheet references are pickers, not team edits; refreshing them
            // does not clear or overwrite a dirty team/card draft.
            if !super::sheet_records_equal(workspace.sheets(), &sheets) {
                workspace.set_sheets(sheets.clone());
            }
        }
        self.sync_team_baseline(&teams);
        let injected_teams = team_shared.borrow().records().to_vec();
        sheet_shared.borrow_mut().set_teams(injected_teams);
        // Invalidate card previews without calling set_teams/set_sheets on the
        // page (those load APIs could clear a dirty manager change set).
        let resolver = self.services.as_ref().unwrap().shared_images();
        self.teams_page.set_shared_image_resolver(resolver.clone());
        self.team_card_page.set_shared_image_resolver(resolver);

        let zones_dirty = self.encounters_page.is_dirty()
            || super::zone_collection_dirty(self.encounters_page.zones(), &self.zone_snapshot);
        if !zones_dirty {
            let selected = self.encounters_page.selected_zone_id().map(str::to_owned);
            let filter = self
                .encounters_page
                .folder_filter_setting()
                .map(str::to_owned);
            let saved_folders = self
                .services
                .as_ref()
                .unwrap()
                .settings()
                .zone_folders
                .clone();
            let all_folders = folders::all_paths(
                zones.iter().map(|zone| zone.folder.as_str()),
                saved_folders.iter().map(String::as_str),
            );
            self.restore_zone_page(zones.clone(), &all_folders, filter, selected);
            self.zone_snapshot = super::zone_map(&zones);
            if self.services.as_ref().unwrap().settings().zone_folders != all_folders {
                self.services.as_mut().unwrap().settings_mut().zone_folders = all_folders;
            }
        }
        Ok(())
    }

    pub fn export_all_sheets_json(&mut self) -> Result<(usize, String), String> {
        self.prepare_export(LibraryExportKind::Sheets)?;
        let library = self
            .services
            .as_ref()
            .ok_or_else(|| "Application services are not initialized.".to_owned())?
            .library()
            .clone();
        export_store_json(&library.sheets, "sheet")
    }

    pub fn export_all_teams_json(&mut self) -> Result<(usize, String), String> {
        self.prepare_export(LibraryExportKind::Teams)?;
        let library = self
            .services
            .as_ref()
            .ok_or_else(|| "Application services are not initialized.".to_owned())?
            .library()
            .clone();
        export_store_json(&library.teams, "team")
    }

    pub fn export_all_zones_json(&mut self) -> Result<(usize, String), String> {
        self.prepare_export(LibraryExportKind::Zones)?;
        let library = self
            .services
            .as_ref()
            .ok_or_else(|| "Application services are not initialized.".to_owned())?
            .library()
            .clone();
        export_store_json(&library.zones, "zone")
    }

    pub fn export_all_shops_json(&mut self) -> Result<(usize, String), String> {
        self.prepare_export(LibraryExportKind::Shops)?;
        let services = self
            .services
            .as_ref()
            .ok_or_else(|| "Application services are not initialized.".to_owned())?;
        // Use a temporary workspace backed by the checked disk snapshot, not
        // the live workspace: every export kind now has the same source policy.
        let book = services
            .read_shop_book()
            .map_err(|error| format!("Could not read shop library: {error}"))?;
        let workspace = ShopWorkspace::with_shop_store(book, services.shop_store().clone());
        let count = workspace.book().shops.len();
        if count == 0 {
            return Err("There is no shop to export.".to_owned());
        }
        let json = workspace
            .export_all_json()
            .map_err(|error| error.to_string())?;
        Ok((count, json))
    }

    pub fn export_all_sheets_to(&mut self, path: impl AsRef<Path>) -> Result<usize, String> {
        let path = path.as_ref().to_path_buf();
        self.ensure_export_destination(&path)?;
        let (count, json) = self.export_all_sheets_json()?;
        self.ensure_export_destination(&path)?;
        write_export(&path, &json, "sheet")?;
        Ok(count)
    }

    pub fn export_all_teams_to(&mut self, path: impl AsRef<Path>) -> Result<usize, String> {
        let path = path.as_ref().to_path_buf();
        self.ensure_export_destination(&path)?;
        let (count, json) = self.export_all_teams_json()?;
        self.ensure_export_destination(&path)?;
        write_export(&path, &json, "team")?;
        Ok(count)
    }

    pub fn export_all_zones_to(&mut self, path: impl AsRef<Path>) -> Result<usize, String> {
        let path = path.as_ref().to_path_buf();
        self.ensure_export_destination(&path)?;
        let (count, json) = self.export_all_zones_json()?;
        self.ensure_export_destination(&path)?;
        write_export(&path, &json, "zone")?;
        Ok(count)
    }

    pub fn export_all_shops_to(&mut self, path: impl AsRef<Path>) -> Result<usize, String> {
        let path = path.as_ref().to_path_buf();
        self.ensure_export_destination(&path)?;
        let (count, json) = self.export_all_shops_json()?;
        self.ensure_export_destination(&path)?;
        write_export(&path, &json, "shop")?;
        Ok(count)
    }

    fn export_to(&mut self, kind: LibraryExportKind, path: &Path) -> Result<usize, String> {
        match kind {
            LibraryExportKind::Sheets => self.export_all_sheets_to(path),
            LibraryExportKind::Teams => self.export_all_teams_to(path),
            LibraryExportKind::Zones => self.export_all_zones_to(path),
            LibraryExportKind::Shops => self.export_all_shops_to(path),
        }
    }

    fn report_import(&mut self, result: Result<ImportReport, String>) {
        match result {
            Ok(report) => {
                self.notifications.success(report.to_string());
                if !report.warnings.is_empty() {
                    let mut message = report
                        .warnings
                        .iter()
                        .take(6)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("\n");
                    if report.warnings.len() > 6 {
                        message.push_str(&format!("\n… and {} more", report.warnings.len() - 6));
                    }
                    self.notifications.warning(message);
                }
            }
            Err(error) => {
                self.notifications.error(error);
            }
        }
    }

    fn report_install(&mut self, report: DataInstallReport, noun: &str) {
        if !report.installed.is_empty() {
            let shown = report
                .installed
                .iter()
                .take(5)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            let more = if report.installed.len() > 5 {
                "…"
            } else {
                ""
            };
            self.notifications.success(format!(
                "Installed {} {noun}(s): {shown}{more}",
                report.installed.len()
            ));
        }
        if !report.errors.is_empty() {
            self.notifications.error(report.errors.join("\n"));
        }
    }

    /// Render the original data-management Settings functionality using the
    /// existing egui shell, rfd pickers, notifications, and confirmation overlay.
    pub(super) fn show_settings_body(&mut self, ui: &mut Ui) {
        if self.services.is_none() {
            ui.label("Application services are not initialized.");
            return;
        }

        let (
            data_status,
            data_rows,
            user_folder,
            data_folder,
            sprites_folder,
            sprites_info,
            has_defaults,
            image_base_url,
            last_import_folder,
        ) = {
            let services = self.services.as_ref().unwrap();
            let data = services.data();
            let status = format!(
                "{} Pokémon, {} moves, {} abilities loaded from your data folder.",
                data.pokemon().len(),
                data.moves().len(),
                data.abilities().len()
            );
            let rows = DATA_FILE_NAMES
                .iter()
                .copied()
                .chain(std::iter::once(TYPE_CHART_FILE))
                .map(|name| {
                    let path = services.data_dir().join(name);
                    (
                        name.to_owned(),
                        data_file_info(&path, name == TYPE_CHART_FILE),
                        path.to_string_lossy().into_owned(),
                    )
                })
                .collect::<Vec<_>>();
            let sprites = match ImageResolver::try_count_images(services.images_dir()) {
                Ok(0) => "No sprites: Pokémon are shown without images.".to_owned(),
                Ok(count) => format!("{count} sprites"),
                Err(error) => format!("Could not count sprites: {error}"),
            };
            (
                status,
                rows,
                services.user_dir().to_path_buf(),
                services.data_dir().to_path_buf(),
                services.images_dir().to_path_buf(),
                sprites,
                services.has_restorable_default_data(),
                services.settings().image_base_url.clone(),
                services.settings().last_website_import_folder.clone(),
            )
        };

        let omarchy_theme_name = self.omarchy_theme_name().map(str::to_owned);
        let omarchy_error = self.omarchy_error().map(str::to_owned);
        let omarchy_available = omarchy_theme_name.is_some();
        let mut actions = Vec::new();
        section(ui, "Appearance", |ui| {
            ui.label("Choose how Pokémon RPG Studio looks:");
            ui.horizontal_wrapped(|ui| {
                for mode in ThemeMode::ALL {
                    if mode == ThemeMode::Omarchy && !omarchy_available {
                        continue;
                    }
                    if ui
                        .selectable_label(self.theme_mode == mode, mode.title())
                        .clicked()
                    {
                        actions.push(SettingsAction::Theme(mode));
                    }
                }
            });
            ui.label(
                RichText::new("System follows the operating system theme reported to egui.").weak(),
            );
            if let Some(name) = omarchy_theme_name {
                ui.label(
                    RichText::new(format!(
                        "Omarchy follows the active “{name}” palette and updates when you switch themes."
                    ))
                    .weak(),
                );
            } else if let Some(error) = omarchy_error {
                ui.label(RichText::new(format!("Omarchy sync is unavailable: {error}")).weak());
            }
        });
        ui.add_space(12.0);

        section(ui, "Exports", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Image base URL");
                let mut value = image_base_url.clone();
                let response = ui.add(
                    egui::TextEdit::singleline(&mut value)
                        .desired_width(360.0)
                        .hint_text(DEFAULT_IMAGE_BASE_URL),
                );
                if response.changed() {
                    actions.push(SettingsAction::ImageBaseUrl(value));
                }
            });
            ui.label(RichText::new("Markdown / Google Doc exports reference <base URL>/images/<pokemon>.png (the website by default). Blank restores the default; changes are saved automatically.").weak());
        });
        ui.add_space(12.0);

        section(ui, "Game data", |ui| {
            ui.label(data_status);
            for (name, info, path) in &data_rows {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(name).strong());
                    ui.label(RichText::new(info).small().weak());
                    ui.add(
                        egui::Label::new(RichText::new(path).small())
                            .selectable(true)
                            .wrap(),
                    );
                });
            }
            ui.label(RichText::new("These JSON files and the sprites below are normal user files. Replace or edit them, then choose Reload data, or install newer files here.").weak());
            ui.horizontal_wrapped(|ui| {
                if ui.button("Install updated data files…").clicked()
                    && let Some(files) = pick_json_files("Pick updated pokemon.json, moves.json, abilities.json and/or type_chart.json", Some(&data_folder)) {
                        actions.push(SettingsAction::InstallData(files));
                    }
                if ui.button("Reload data").clicked() {
                    actions.push(SettingsAction::ReloadData);
                }
                if ui.button("Open data folder").clicked() {
                    actions.push(SettingsAction::OpenFolder(data_folder.clone()));
                }
                if ui.add_enabled(has_defaults, egui::Button::new("Restore default data")).clicked() {
                    actions.push(SettingsAction::RestoreData);
                }
            });
            ui.label(format!("Your data folder: {}", data_folder.display()));
            ui.add_space(8.0);
            ui.label(RichText::new("Sprites").strong());
            ui.label(format!("Sprites folder: {}", sprites_folder.display()));
            ui.label(sprites_info);
            ui.label(RichText::new("PNG, JPEG and WebP files are named like the website: charizard.png, charizard_mega.png, nidoran_(f).png. Add or replace files, then reload or clear/reinject caches.").weak());
            ui.horizontal_wrapped(|ui| {
                if ui.button("Add / replace sprites…").clicked()
                    && let Some(files) = pick_files(
                        "Add or replace sprites (file name = Pokémon)",
                        Some(&sprites_folder),
                        true,
                    )
                {
                    actions.push(SettingsAction::InstallSprites(files));
                }
                if ui.button("Open sprites folder").clicked() {
                    actions.push(SettingsAction::OpenFolder(sprites_folder.clone()));
                }
                if ui.button("Clear / reinject caches").clicked() {
                    actions.push(SettingsAction::ClearCaches);
                }
            });
        });
        ui.add_space(12.0);

        section(ui, "Your files", |ui| {
            ui.add(
                egui::Label::new(format!("User folder: {}", user_folder.display()))
                    .selectable(true)
                    .wrap(),
            );
            ui.label(RichText::new("Sheets, teams and zones are stored as one JSON file each (sheets/, teams/, zones/). Shops, Item Wiki and the whiteboard have their own document and image folders. Set POKEMON_RPG_STUDIO_HOME to use another folder.").weak());
            if ui.button("Open my files folder").clicked() {
                actions.push(SettingsAction::OpenFolder(user_folder.clone()));
            }
        });
        ui.add_space(12.0);

        section(ui, "Export all", |ui| {
            ui.label(RichText::new("Save every record of a section in one JSON file (a backup or a move to another device). Automatic changes are flushed first and every kind reads the same checked on-disk snapshot; manual drafts and unreadable records abort rather than being omitted. Sheets, teams and zones use the website-compatible array format; shops use the ShopStore format with embedded pictures.").weak());
            ui.horizontal_wrapped(|ui| {
                for (kind, label) in [
                    (LibraryExportKind::Sheets, "Export all sheets…"),
                    (LibraryExportKind::Teams, "Export all teams…"),
                    (LibraryExportKind::Zones, "Export all encounter zones…"),
                    (LibraryExportKind::Shops, "Export all shops…"),
                ] {
                    if ui.button(label).clicked() {
                        let title = format!("Export all {}", kind.title());
                        let file_name = format!("all-{}.json", kind.title());
                        if let Some(path) = pick_save_json(&title, &file_name, Some(&user_folder)) {
                            actions.push(SettingsAction::Export(kind, path));
                        }
                    }
                }
            });
        });
        ui.add_space(12.0);

        section(ui, "Import from the website", |ui| {
            ui.label(RichText::new("Pick the website server/ folder to import pokemon_cards/, teams/ and zones/. Individual JSON sheets/teams/zones and Markdown sheets are also supported. IDs are kept so imported teams still point to their sheets. Automatic changes flush first; a same-ID manual draft aborts before any imported record is written.").weak());
            ui.horizontal_wrapped(|ui| {
                let initial = last_import_folder.as_deref().map(Path::new);
                if ui.button("Import a folder…").clicked()
                    && let Some(folder) = pick_folder(
                        "Select the website 'server' folder (or a folder of JSON files)",
                        initial,
                    )
                {
                    actions.push(SettingsAction::ImportFolder(folder));
                }
                if ui.button("Import files…").clicked()
                    && let Some(files) = pick_files(
                        "Import sheets / teams / zones (.json) or website sheets (.md)",
                        initial,
                        false,
                    )
                {
                    actions.push(SettingsAction::ImportFiles(files));
                }
            });
        });
        ui.add_space(12.0);

        section(ui, "Persistence", |ui| {
            ui.label(RichText::new(FLUSH_DESCRIPTION).weak());
            ui.horizontal_wrapped(|ui| {
                if ui.button("Flush settings and every document").clicked() {
                    actions.push(SettingsAction::Flush);
                }
                if self.pending_species_edit_count() > 0
                    && ui.button("Retry pending Pokédex save").clicked()
                {
                    actions.push(SettingsAction::RetrySpecies);
                }
            });
        });
        ui.add_space(12.0);
        ui.label(
            RichText::new(format!(
                "Pokémon RPG Studio {} — by Faeres",
                env!("CARGO_PKG_VERSION")
            ))
            .weak(),
        );

        let ctx = ui.ctx().clone();
        for action in actions {
            match action {
                SettingsAction::Theme(mode) => {
                    if let Err(error) = self.set_settings_theme(&ctx, mode) {
                        self.notifications.error(error);
                    }
                }
                SettingsAction::ImageBaseUrl(value) => {
                    if let Err(error) = self.set_image_base_url(value) {
                        self.notifications.error(error);
                    }
                }
                SettingsAction::InstallData(files) => match self.install_data_files(files) {
                    Ok(report) => self.report_install(report, "data file"),
                    Err(error) => {
                        self.notifications.error(error);
                    }
                },
                SettingsAction::ReloadData => match self.reload_game_data() {
                    Ok(()) => {
                        let message = self.services.as_ref().map_or_else(
                            || "Game data reloaded.".to_owned(),
                            |services| {
                                format!(
                                    "{} Pokémon, {} moves, {} abilities reloaded.",
                                    services.data().pokemon().len(),
                                    services.data().moves().len(),
                                    services.data().abilities().len()
                                )
                            },
                        );
                        self.notifications.success(message);
                    }
                    Err(error) => {
                        self.notifications.error(error);
                    }
                },
                SettingsAction::RestoreData => self.request_restore_default_data(),
                SettingsAction::InstallSprites(files) => match self.install_sprites(files) {
                    Ok(report) => self.report_install(report, "sprite"),
                    Err(error) => {
                        self.notifications.error(error);
                    }
                },
                SettingsAction::ClearCaches => match self.clear_image_caches_and_reinject() {
                    Ok(()) => {
                        self.notifications
                            .success("Sprite and image caches cleared and reinjected.");
                    }
                    Err(error) => {
                        self.notifications.error(error);
                    }
                },
                SettingsAction::OpenFolder(path) => match self.open_known_folder(&path, "folder") {
                    Ok(opened) => {
                        self.notifications
                            .info(format!("Opened {}", opened.display()));
                    }
                    Err(error) => {
                        self.notifications.error(error);
                    }
                },
                SettingsAction::Export(kind, path) => match self.export_to(kind, &path) {
                    Ok(count) => {
                        self.notifications
                            .success(format!("Exported {count} {}(s).", kind.one()));
                    }
                    Err(error) => {
                        self.notifications.error(error);
                    }
                },
                SettingsAction::ImportFolder(path) => {
                    let result = self.import_website_path(path);
                    self.report_import(result);
                }
                SettingsAction::ImportFiles(files) => {
                    for path in files {
                        let result = self.import_website_path(path);
                        self.report_import(result);
                    }
                }
                SettingsAction::Flush => match self.flush_persistence() {
                    Ok(()) => {
                        self.notifications.success(FLUSH_SUCCESS);
                    }
                    Err(error) => {
                        self.notifications.error(error);
                    }
                },
                SettingsAction::RetrySpecies => {
                    let _ = self.retry_species_edits();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pokemon_rpg_studio_core::models::{SheetState, TeamRecord, ZoneRecord};
    use pokemon_rpg_studio_core::storage::AppPaths;
    use tempfile::TempDir;

    use super::*;

    struct Fixture {
        _temp: TempDir,
        paths: AppPaths,
    }

    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("user");
            let data = temp.path().join("data");
            let images = temp.path().join("images");
            fs::create_dir_all(&data).unwrap();
            fs::write(data.join("pokemon.json"), r#"[{"name":"Pikachu"}]"#).unwrap();
            fs::write(data.join("moves.json"), r#"[{"name":"Tackle"}]"#).unwrap();
            fs::write(data.join("abilities.json"), r#"[{"name":"Static"}]"#).unwrap();
            let paths =
                AppPaths::with_overrides(root, Some(data.clone()), Some(images.clone())).unwrap();
            Self { _temp: temp, paths }
        }

        fn app(&self) -> StudioApp {
            let services =
                AppServices::initialize_with(self.paths.clone(), Vec::<PathBuf>::new()).unwrap();
            StudioApp::from_services(&Context::default(), services)
        }

        fn import_file(&self, records: Vec<serde_json::Value>) -> PathBuf {
            let path = self.paths.root().join("import.json");
            fs::write(
                &path,
                serde_json::to_string_pretty(&serde_json::Value::Array(records)).unwrap(),
            )
            .unwrap();
            path
        }
    }

    fn sheet(id: &str, nickname: &str) -> SheetRecord {
        SheetRecord {
            id: id.to_owned(),
            nickname: nickname.to_owned(),
            pokemon_name: "Pikachu".to_owned(),
            state: SheetState {
                chosen_pokemon: "Pikachu".to_owned(),
                ..SheetState::default()
            },
            ..SheetRecord::default()
        }
    }

    fn team(id: &str, name: &str) -> TeamRecord {
        TeamRecord {
            id: id.to_owned(),
            name: name.to_owned(),
            ..TeamRecord::default()
        }
    }

    fn zone(id: &str, name: &str) -> ZoneRecord {
        ZoneRecord {
            id: id.to_owned(),
            name: name.to_owned(),
            folder: "Folder".to_owned(),
            ..ZoneRecord::default()
        }
    }

    #[test]
    fn import_flushes_same_id_sheet_team_and_zone_workspaces_before_writing() {
        let fixture = Fixture::new();
        let mut app = fixture.app();
        app.sheet_workspace()
            .borrow_mut()
            .add_record(sheet("shared-sheet", "Local sheet"));
        {
            let shared = app.team_workspace();
            let mut workspace = shared.borrow_mut();
            workspace
                .records_mut()
                .push(team("shared-team", "Local team"));
            workspace.mark_dirty("shared-team");
        }
        app.encounters_page
            .zones_mut()
            .push(zone("shared-zone", "Local zone"));
        app.encounters_page.mark_dirty();
        let import = fixture.import_file(vec![
            serde_json::to_value(sheet("shared-sheet", "Imported sheet")).unwrap(),
            serde_json::to_value(team("shared-team", "Imported team")).unwrap(),
            serde_json::to_value(zone("shared-zone", "Imported zone")).unwrap(),
        ]);

        let report = app.import_website_path(&import).unwrap();
        assert_eq!(report.total(), 3);
        app.flush_persistence().unwrap();

        let library = app.services().unwrap().library();
        assert_eq!(
            library
                .sheets
                .get("shared-sheet")
                .unwrap()
                .unwrap()
                .nickname,
            "Imported sheet"
        );
        assert_eq!(
            library.teams.get("shared-team").unwrap().unwrap().name,
            "Imported team"
        );
        assert_eq!(
            library.zones.get("shared-zone").unwrap().unwrap().name,
            "Imported zone"
        );
    }

    #[test]
    fn import_aborts_before_writing_when_the_preflush_fails() {
        let fixture = Fixture::new();
        let mut app = fixture.app();
        {
            let shared = app.team_workspace();
            let mut workspace = shared.borrow_mut();
            workspace.records_mut().push(team("invalid-team", ""));
            workspace.mark_dirty("invalid-team");
        }
        let import = fixture.import_file(vec![
            serde_json::to_value(sheet("must-not-import", "Imported")).unwrap(),
        ]);

        assert!(app.import_website_path(&import).is_err());
        assert!(
            app.services()
                .unwrap()
                .library()
                .sheets
                .get("must-not-import")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn import_aborts_on_a_same_id_manual_editor_draft() {
        let fixture = Fixture::new();
        let mut app = fixture.app();
        app.sheet_workspace()
            .borrow_mut()
            .add_record(sheet("manual-shared", "Original"));
        app.flush_persistence().unwrap();
        app.sheet_editor_page
            .open_record(sheet("manual-shared", "Original"));
        app.sheet_editor_page.set_auto_save(false);
        app.sheet_editor_page.set_nickname("Manual draft");
        let import = fixture.import_file(vec![
            serde_json::to_value(sheet("manual-shared", "Imported")).unwrap(),
        ]);

        let result = app.import_website_path(&import);

        assert!(result.is_err(), "same-ID manual draft was overwritten");
        assert_eq!(
            app.services()
                .unwrap()
                .library()
                .sheets
                .get("manual-shared")
                .unwrap()
                .unwrap()
                .nickname,
            "Original"
        );
    }

    #[test]
    fn export_flushes_dirty_records_and_rejects_corrupt_disk_records() {
        let fixture = Fixture::new();
        let mut app = fixture.app();
        app.sheet_workspace()
            .borrow_mut()
            .add_record(sheet("dirty-sheet", "Dirty but exportable"));
        let export = fixture.paths.root().join("all-sheets.json");

        assert_eq!(app.export_all_sheets_to(&export).unwrap(), 1);
        let value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&export).unwrap()).unwrap();
        assert_eq!(value[0]["nickname"], "Dirty but exportable");

        fs::write(fixture.paths.sheets().join("broken.json"), "{ broken").unwrap();
        assert!(app.export_all_sheets_json().is_err());
    }

    #[test]
    fn export_refuses_to_overwrite_a_source_record() {
        let fixture = Fixture::new();
        let mut app = fixture.app();
        let mut record = sheet("source-sheet", "Source");
        app.services()
            .unwrap()
            .library()
            .sheets
            .save_without_touch(&mut record)
            .unwrap();
        let source = fixture.paths.sheets().join("source-sheet.json");
        let before = fs::read(&source).unwrap();

        assert!(app.export_all_sheets_to(&source).is_err());
        assert_eq!(fs::read(source).unwrap(), before);
    }

    #[test]
    fn export_aborts_on_failed_dirty_records_without_replacing_the_output() {
        let fixture = Fixture::new();
        let mut app = fixture.app();
        let mut valid = team("valid-team", "Valid team");
        app.services()
            .unwrap()
            .library()
            .teams
            .save_without_touch(&mut valid)
            .unwrap();
        {
            let shared = app.team_workspace();
            let mut workspace = shared.borrow_mut();
            workspace.records_mut().push(team("invalid-team", ""));
            workspace.mark_dirty("invalid-team");
        }
        let output = fixture.paths.root().join("all-teams.json");
        fs::write(&output, "previous export").unwrap();

        assert!(app.export_all_teams_to(&output).is_err());
        assert_eq!(fs::read_to_string(output).unwrap(), "previous export");
    }

    #[test]
    fn export_aborts_for_a_manual_sheet_draft() {
        let fixture = Fixture::new();
        let mut app = fixture.app();
        app.sheet_workspace()
            .borrow_mut()
            .add_record(sheet("manual-export", "Original"));
        app.flush_persistence().unwrap();
        app.sheet_editor_page
            .open_record(sheet("manual-export", "Original"));
        app.sheet_editor_page.set_auto_save(false);
        app.sheet_editor_page.set_nickname("Unsaved manual edit");
        let output = fixture.paths.root().join("manual-export.json");
        fs::write(&output, "previous export").unwrap();

        assert!(app.export_all_sheets_to(&output).is_err());
        assert_eq!(fs::read_to_string(output).unwrap(), "previous export");
    }

    #[test]
    fn shop_export_uses_the_same_checked_disk_snapshot_as_other_kinds() {
        let fixture = Fixture::new();
        let mut app = fixture.app();
        app.shop_workspace().borrow_mut().create_shop("Live name");
        app.flush_persistence().unwrap();
        let mut disk_book = app.services().unwrap().shop_book().clone();
        disk_book.shops[0].name = "Disk name".to_owned();
        app.services()
            .unwrap()
            .shop_store()
            .save(&disk_book)
            .unwrap();
        let output = fixture.paths.root().join("all-shops.json");

        assert_eq!(app.export_all_shops_to(&output).unwrap(), 1);
        let value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(output).unwrap()).unwrap();
        assert_eq!(value["Shops"][0]["Name"], "Disk name");
    }

    #[test]
    fn low_level_folder_open_never_creates_an_arbitrary_path() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("arbitrary/nested/folder");

        assert!(open_folder(&path).is_err());
        assert!(!path.exists());
    }
}
