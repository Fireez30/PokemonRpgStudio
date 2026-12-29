//! Owned application state and the responsive Studio shell.

pub mod settings;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui;
use egui::{Align2, Context, Frame, Id, Margin, RichText, ScrollArea, Ui, Window};
use pokemon_rpg_studio_core::data::{DATA_FILE_NAMES, GameData, MissingDataError};
use pokemon_rpg_studio_core::models::{
    AppSettings, PokemonSpecies, SheetRecord, TeamRecord, TrainerRecord, ZoneRecord,
};
use pokemon_rpg_studio_core::storage::{JsonRecordStore, folders};

use crate::navigation::{
    LayoutMode, MEDIUM_WIDTH, NARROW_WIDTH, NavigationState, PageId, RAIL_WIDTH, SIDEBAR_WIDTH,
    TOP_BAR_HEIGHT, TabId,
};
use crate::omarchy::{OmarchyMonitor, POLL_INTERVAL};
use crate::pages::item_wiki::ShopScanReport;
use crate::pages::pokedex::SpeciesEditRequest;
use crate::pages::sheet_editor::{SheetCloseRequest, SheetSaveRequest};
use crate::pages::sheets::{
    AddToTeamRequest, SharedSheetLibraryWorkspace, SheetLibraryRequest, SheetLibraryWorkspace,
};
use crate::pages::shops::{SharedShopWorkspace, ShopWorkspace};
use crate::pages::teams::{
    SharedTeamWorkspace, TeamCardMode, TeamNavigationRequest, TeamWorkspace,
};
use crate::pages::trainers::{SharedTrainerWorkspace, TrainerWorkspace};
use crate::pages::{
    AbilitiesPage, AnalyzerPage, DicePage, EncountersPage, ItemWikiPage, MovesPage, PokedexPage,
    SheetDatabasePage, SheetEditorPage, SheetsPage, ShopEditorPage, ShopsPage, TeamCardPage,
    TeamsPage, TrainerEditorPage, TrainersPage, TypeChartPage, WhiteboardPage,
};
use crate::services::{
    AppServices, AppServicesError, FileDialogOptions, FileDialogs, FileFilter, ImageTextureCache,
    TYPE_CHART_FILE,
};
use crate::theme::{
    CustomTheme, ResolvedTheme, ThemeMode, apply_resolved, context_palette, resolve_theme,
};
use crate::widgets::{
    ConfirmationDialog, ConfirmationResult, NotificationCenter, NotificationKind,
    confirmation_overlay, notification_overlay, page_heading,
};

/// Native window title shown by the application.
pub const APP_TITLE: &str = "Pokémon RPG Studio";
/// Stable application/window identifier used by the binary and native options.
pub const APP_ID: &str = "PokemonRpgStudio";
pub const DEFAULT_WINDOW_WIDTH: f32 = 1280.0;
pub const DEFAULT_WINDOW_HEIGHT: f32 = 800.0;
pub const MIN_WINDOW_WIDTH: f32 = 900.0;
pub const MIN_WINDOW_HEIGHT: f32 = 600.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupErrorKind {
    MissingData,
    InitializationFailed,
    NotInitialized,
}

/// Cloneable startup failure state displayed by the native recovery panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupError {
    kind: StartupErrorKind,
    message: String,
    data_dir: Option<PathBuf>,
    missing_files: Vec<String>,
}

impl StartupError {
    fn missing(data_dir: &Path, missing_files: Vec<String>) -> Self {
        let error = MissingDataError::new(
            data_dir.to_string_lossy().into_owned(),
            missing_files.clone(),
        );
        Self {
            kind: StartupErrorKind::MissingData,
            message: error.to_string(),
            data_dir: Some(data_dir.to_path_buf()),
            missing_files,
        }
    }

    fn not_initialized() -> Self {
        Self {
            kind: StartupErrorKind::NotInitialized,
            message: "Application services have not been initialized.".to_owned(),
            data_dir: None,
            missing_files: Vec::new(),
        }
    }

    pub fn kind(&self) -> StartupErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn data_dir(&self) -> Option<&Path> {
        self.data_dir.as_deref()
    }

    pub fn missing_files(&self) -> &[String] {
        &self.missing_files
    }
}

impl From<AppServicesError> for StartupError {
    fn from(error: AppServicesError) -> Self {
        let missing_files = error
            .missing_data()
            .map(|missing| missing.missing.clone())
            .unwrap_or_default();
        let data_dir = error
            .data_dir()
            .map(Path::to_path_buf)
            .or_else(|| error.missing_data().map(|missing| missing.data_dir_path()));
        let kind = if error.missing_data().is_some() {
            StartupErrorKind::MissingData
        } else {
            StartupErrorKind::InitializationFailed
        };
        Self {
            kind,
            message: error.to_string(),
            data_dir,
            missing_files,
        }
    }
}

/// Map the persisted C#-compatible theme string without panicking on old or
/// hand-edited values. Unknown values retain the reference's Dark default.
pub fn theme_mode_from_settings(value: &str) -> ThemeMode {
    if value.trim().eq_ignore_ascii_case("light") {
        ThemeMode::Light
    } else if value.trim().eq_ignore_ascii_case("system") {
        ThemeMode::System
    } else if value.trim().eq_ignore_ascii_case("omarchy") {
        ThemeMode::Omarchy
    } else {
        ThemeMode::Dark
    }
}

/// The complete owner of shell state and common services.
///
/// Feature pages should receive `&mut StudioApp` (or the specific service they
/// need) rather than looking for global singletons. Feature state, including
/// the Dice page, is owned by this value.
pub struct StudioApp {
    pub navigation: NavigationState,
    pub theme_mode: ThemeMode,
    pub notifications: NotificationCenter,
    pub confirmation: Option<ConfirmationDialog>,
    pub image_cache: ImageTextureCache,
    pub dice_page: DicePage,
    pub sheets_page: SheetsPage,
    pub sheet_database_page: SheetDatabasePage,
    pub sheet_editor_page: SheetEditorPage,
    pub trainers_page: TrainersPage,
    pub trainer_editor_page: TrainerEditorPage,
    pub pokedex_page: PokedexPage,
    pub moves_page: MovesPage,
    pub abilities_page: AbilitiesPage,
    pub teams_page: TeamsPage,
    pub team_card_page: TeamCardPage,
    pub encounters_page: EncountersPage,
    pub shops_page: ShopsPage,
    pub shop_editor_page: ShopEditorPage,
    pub item_wiki_page: ItemWikiPage,
    pub type_chart_page: TypeChartPage,
    pub analyzer_page: AnalyzerPage,
    pub whiteboard_page: WhiteboardPage,
    /// Species selected by the Pokédex "create sheet" action. The shell keeps
    /// this handoff until `start_pending_sheet` actually installs the draft;
    /// portable hosts may instead consume it through the public take method.
    pub pending_create_sheet_species: Option<PokemonSpecies>,
    services: Option<AppServices>,
    settings_snapshot: Option<AppSettings>,
    section_view_snapshot: BTreeMap<String, String>,
    zone_snapshot: BTreeMap<String, ZoneRecord>,
    /// Last clean on-disk content per sheet ID, used for optimistic
    /// concurrency so a dirty write cannot overwrite an external edit.
    sheet_baseline: BTreeMap<String, SheetRecord>,
    /// Last clean on-disk content per team ID, used for optimistic
    /// concurrency so a dirty write cannot overwrite an external edit.
    team_baseline: BTreeMap<String, TeamRecord>,
    /// Last clean on-disk content per trainer ID, used for optimistic
    /// concurrency so a dirty write cannot overwrite an external edit.
    trainer_baseline: BTreeMap<String, TrainerRecord>,
    pending_species_edits: VecDeque<SpeciesEditRequest>,
    species_edit_save_blocked: bool,
    pending_add_to_team: VecDeque<AddToTeamRequest>,
    pending_sheet_deletions: BTreeSet<String>,
    editor_close_blocked: bool,
    /// A window close was intercepted and the unsaved-changes dialog is open.
    exit_dialog_open: bool,
    /// The user confirmed Save/Discard; allow the next close request through.
    exit_allow_close: bool,
    /// The user explicitly chose Discard; `on_exit` must not save anything.
    exit_discard: bool,
    startup_error: Option<StartupError>,
    startup_status: String,
    confirmation_result: Option<ConfirmationResult>,
    omarchy: Option<OmarchyMonitor>,
    applied_theme: Option<ResolvedTheme>,
    last_layout: Option<LayoutMode>,
    /// Edge detector for the Item Wiki's activate-to-scan behavior.
    item_wiki_active: bool,
    /// Distinguishes the Settings restore confirmation from page confirmations.
    settings_restore_pending: bool,
}

impl Default for StudioApp {
    fn default() -> Self {
        let shop_workspace = ShopWorkspace::new_shared();
        let sheet_workspace = SheetLibraryWorkspace::new_shared();
        let team_workspace = TeamWorkspace::new_shared();
        let trainer_workspace = TrainerWorkspace::new_shared();
        Self {
            navigation: NavigationState::new(),
            theme_mode: ThemeMode::default(),
            notifications: NotificationCenter::new(),
            confirmation: None,
            image_cache: ImageTextureCache::new(),
            dice_page: DicePage::new(),
            sheets_page: SheetsPage::with_workspace(sheet_workspace.clone()),
            sheet_database_page: SheetDatabasePage::with_workspace(sheet_workspace),
            sheet_editor_page: SheetEditorPage::new(),
            trainers_page: TrainersPage::with_workspace(trainer_workspace.clone()),
            trainer_editor_page: TrainerEditorPage::with_workspace(trainer_workspace),
            pokedex_page: PokedexPage::new(),
            moves_page: MovesPage::new(),
            abilities_page: AbilitiesPage::new(),
            teams_page: TeamsPage::with_workspace(team_workspace.clone()),
            team_card_page: TeamCardPage::with_workspace(team_workspace),
            encounters_page: EncountersPage::new(),
            shops_page: ShopsPage::with_workspace(shop_workspace.clone()),
            shop_editor_page: ShopEditorPage::with_workspace(shop_workspace),
            item_wiki_page: ItemWikiPage::new(),
            type_chart_page: TypeChartPage::new(),
            analyzer_page: AnalyzerPage::new(),
            whiteboard_page: WhiteboardPage::new(),
            pending_create_sheet_species: None,
            services: None,
            settings_snapshot: None,
            section_view_snapshot: BTreeMap::new(),
            zone_snapshot: BTreeMap::new(),
            sheet_baseline: BTreeMap::new(),
            team_baseline: BTreeMap::new(),
            trainer_baseline: BTreeMap::new(),
            pending_species_edits: VecDeque::new(),
            species_edit_save_blocked: false,
            pending_add_to_team: VecDeque::new(),
            pending_sheet_deletions: BTreeSet::new(),
            editor_close_blocked: false,
            exit_dialog_open: false,
            exit_allow_close: false,
            exit_discard: false,
            startup_error: None,
            startup_status: String::new(),
            confirmation_result: None,
            omarchy: None,
            applied_theme: None,
            last_layout: None,
            item_wiki_active: false,
            settings_restore_pending: false,
        }
    }
}

impl StudioApp {
    /// Initialize the real application services and apply the loaded theme.
    /// Failures are held as startup state for the native recovery panel.
    pub fn new(ctx: &Context) -> Self {
        // Detection is deliberately limited to production startup. Tests and
        // portable hosts inject an explicit monitor rooted in a temp folder.
        let mut app = Self {
            omarchy: OmarchyMonitor::detect(),
            ..Self::default()
        };
        app.apply_initialization(ctx, AppServices::initialize());
        app
    }

    /// Injectable initialization variant for tempdir tests and portable hosts.
    pub fn with_initialization(
        ctx: &Context,
        result: Result<AppServices, AppServicesError>,
    ) -> Self {
        let mut app = Self::default();
        app.apply_initialization(ctx, result);
        app
    }

    pub fn from_services(ctx: &Context, services: AppServices) -> Self {
        Self::with_initialization(ctx, Ok(services))
    }

    /// Replace startup state with an initialization result. Failures remove
    /// services and select the recovery panel instead of the normal shell.
    pub fn apply_initialization(
        &mut self,
        ctx: &Context,
        result: Result<AppServices, AppServicesError>,
    ) {
        match result {
            Ok(services) => {
                // Never replace a live service snapshot while its pages still
                // hold unsaved documents. Initial construction has no services,
                // so this is a no-op for normal startup and tempdir tests.
                if self.services.is_some()
                    && let Err(error) = self.flush_persistence()
                {
                    self.notifications.error(format!(
                            "Initialization was not replaced because pending data could not be flushed: {error}"
                        ));
                    return;
                }
                let loaded_theme = theme_mode_from_settings(&services.settings().theme);
                self.theme_mode = if loaded_theme == ThemeMode::Omarchy && !self.omarchy_available()
                {
                    // A settings file can move between desktops. Never leave a
                    // non-Omarchy user with an unavailable selected mode.
                    ThemeMode::System
                } else {
                    loaded_theme
                };
                let notice = data_seed_notice(&services);
                let warnings = services.warnings().join("\n");
                self.services = Some(services);
                self.startup_error = None;
                self.startup_status.clear();
                self.image_cache.clear();
                if let Err(error) = self.inject_services() {
                    self.notifications.error(format!(
                        "Services initialized, but page state could not be restored: {error}"
                    ));
                }
                self.apply_theme(ctx);
                if let Some(notice) = notice {
                    self.notifications.info(notice);
                }
                if !warnings.is_empty() {
                    self.notifications.warning(warnings);
                }
            }
            Err(error) => {
                if self.services.is_some()
                    && let Err(flush_error) = self.flush_persistence()
                {
                    self.notifications.error(format!(
                        "Pending data could not be flushed before recovery: {flush_error}"
                    ));
                }
                self.services = None;
                self.settings_snapshot = None;
                self.section_view_snapshot.clear();
                self.zone_snapshot.clear();
                self.startup_error = Some(StartupError::from(error));
                self.apply_theme(ctx);
            }
        }
    }

    pub fn is_ready(&self) -> bool {
        self.services.is_some()
    }

    pub fn services(&self) -> Option<&AppServices> {
        self.services.as_ref()
    }

    pub fn services_mut(&mut self) -> Option<&mut AppServices> {
        self.services.as_mut()
    }

    /// Install one consistent service snapshot into every owned feature page.
    /// Callers flush and drain requests first: several page `set_data` APIs
    /// intentionally clear requests which refer to the previous snapshot.
    fn inject_services(&mut self) -> Result<(), String> {
        if self.services.is_none() {
            return Ok(());
        }

        let data = self.services.as_ref().unwrap().data().clone();
        let settings = self.services.as_ref().unwrap().settings().clone();
        let resolver = self.services.as_ref().unwrap().shared_images();
        // Load each library through the core's checked list API so a
        // partial/corrupt read aborts the injection before any page snapshot
        // is replaced, preserving the last-good state instead of mistaking an
        // unreadable record for a confirmed absence.
        let zones = self
            .services
            .as_ref()
            .unwrap()
            .library()
            .zones
            .list_checked()
            .map_err(|error| {
                format!("Could not load zones: {error}; the last good snapshot was kept")
            })?;
        let sheets = self
            .services
            .as_ref()
            .unwrap()
            .library()
            .sheets
            .list_checked()
            .map_err(|error| {
                format!("Could not load sheets: {error}; the last good snapshot was kept")
            })?;
        let teams = self
            .services
            .as_ref()
            .unwrap()
            .library()
            .teams
            .list_checked()
            .map_err(|error| {
                format!("Could not load teams: {error}; the last good snapshot was kept")
            })?;
        let trainers = self
            .services
            .as_ref()
            .unwrap()
            .library()
            .trainers
            .list_checked()
            .map_err(|error| {
                format!("Could not load trainers: {error}; the last good snapshot was kept")
            })?;
        let board = self
            .services
            .as_ref()
            .unwrap()
            .read_whiteboard()
            .map_err(|error| {
                format!("Could not load whiteboard: {error}; the last good snapshot was kept")
            })?;
        let shop_store = self.services.as_ref().unwrap().shop_store().clone();
        let shop_book = self.services.as_ref().unwrap().shop_book().clone();
        let item_wiki_store = self.services.as_ref().unwrap().item_wiki_store().clone();
        let item_wiki_book = self.services.as_ref().unwrap().item_wiki_book().clone();
        let pokedex_selection = self.pokedex_page.selected_name().map(str::to_owned);
        let zone_selection = self.encounters_page.selected_zone_id().map(str::to_owned);

        if let Some(services) = self.services.as_mut() {
            *services.whiteboard_mut() = board.clone();
        }

        self.pokedex_page.set_data(data.clone());
        self.pokedex_page
            .set_shared_image_resolver(resolver.clone());
        if let Some(selection) = pokedex_selection
            && self.pokedex_page.data().find_pokemon(&selection).is_some()
        {
            self.pokedex_page.set_selected_name(selection);
        }

        self.moves_page.set_data(data.clone());
        self.moves_page
            .set_sort_state(settings.move_sort, settings.move_sort_descending);
        self.abilities_page.set_data(data.clone());
        self.abilities_page
            .set_sort_state(settings.ability_sort, settings.ability_sort_descending);
        self.type_chart_page.set_data(data.clone());
        self.analyzer_page.set_data(data.clone());

        // Sheets and Teams use the same loaded library snapshot as the core
        // stores. Clean snapshots are replaced only when their content actually
        // changed; dirty work, editor drafts, selection and ad-hoc cards remain
        // owned by their pages across a successful data reload.
        {
            let shared = self.team_workspace();
            let mut workspace = shared.borrow_mut();
            workspace.set_data(data.clone());
            workspace.set_shared_image_resolver(resolver.clone());
            if !sheet_records_equal(workspace.sheets(), &sheets) {
                workspace.set_sheets(sheets.clone());
            }
            if !workspace.is_dirty()
                && !workspace.has_deletions()
                && !team_records_equal(workspace.records(), &teams)
            {
                workspace.set_teams(teams.clone());
            }
        }
        let injected_teams = self.team_workspace().borrow().records().to_vec();
        {
            let shared = self.sheet_workspace();
            let mut workspace = shared.borrow_mut();
            workspace.set_data(data.clone());
            workspace.set_image_base_url(settings.image_base_url.clone());
            workspace.set_teams(injected_teams);
            if !workspace.is_dirty() && !sheet_records_equal(workspace.records(), &sheets) {
                workspace.set_records(sheets.clone());
            }
        }
        self.sync_sheet_baseline(&sheets);
        self.sync_team_baseline(&teams);
        // Trainer sheets use the same clean-snapshot replacement rule: a dirty
        // workspace keeps its unsaved records across a data reload.
        {
            let shared = self.trainer_workspace();
            let mut workspace = shared.borrow_mut();
            if !workspace.is_dirty() && !trainer_records_equal(workspace.records(), &trainers) {
                workspace.set_records(trainers.clone());
            }
        }
        self.sync_trainer_baseline(&trainers);
        self.sheets_page.set_shared_image_resolver(resolver.clone());
        self.sheets_page
            .set_sorting(settings.sheet_sort, settings.sheet_sort_descending);
        self.sheets_page
            .set_folder_filter(settings.sheet_folder_filter.clone());
        self.sheet_editor_page.set_data(data.clone());
        self.sheet_editor_page
            .set_shared_image_resolver(resolver.clone());
        self.teams_page.set_shared_image_resolver(resolver.clone());
        self.team_card_page
            .set_shared_image_resolver(resolver.clone());

        self.dice_page.set_card_settings(settings.cards.clone());
        self.dice_page.set_shiny_number(settings.shiny_number);
        self.dice_page.set_shiny_dexnav(settings.shiny_dexnav);

        let zones_dirty = self.encounters_page.is_dirty()
            || zone_collection_dirty(self.encounters_page.zones(), &self.zone_snapshot);
        if !zones_dirty {
            self.restore_zone_page(
                zones.clone(),
                &settings.zone_folders,
                settings.zone_folder_filter.clone(),
                zone_selection,
            );
            self.zone_snapshot = zone_map(&zones);
        }

        // Replacing a clean page with an identical board would needlessly
        // destroy its undo history. A dirty board is never replaced by a
        // background reinjection; its owner remains the page until flushed.
        if !self.whiteboard_page.is_dirty() {
            if self.whiteboard_page.board() != &board {
                self.whiteboard_page.set_board(board);
            }
            self.whiteboard_page.mark_clean();
        }
        self.whiteboard_page.set_pokemon_names(
            data.pokemon()
                .iter()
                .map(|species| species.name.clone())
                .collect::<Vec<_>>(),
        );
        let sprite_resolver = resolver.clone();
        self.whiteboard_page
            .set_pokemon_sprite_resolver(move |name| sprite_resolver.resolve_default(name));
        let whiteboard_store = self.services.as_ref().unwrap().whiteboard_store().clone();
        let image_store = whiteboard_store.clone();
        self.whiteboard_page
            .set_image_resolver(move |file| image_store.image_path(file));
        self.whiteboard_page
            .set_image_directory(whiteboard_store.images_directory());

        // Keep the existing Rc used by the viewer/editor and exposed for Item
        // Wiki integration. Only a clean workspace is replaced; a reinjection
        // must not erase an editor's unsaved shop changes.
        {
            let shared = self.shop_workspace();
            let mut workspace = shared.borrow_mut();
            workspace.set_shop_store(shop_store.clone());
            if !workspace.is_dirty() {
                workspace.restore_book(shop_book);
            }
        }
        self.shops_page.clear_image_cache();
        self.shop_editor_page.clear_image_cache();

        // Item Wiki has its own document and image lifetime. Install the
        // service snapshot as clean only when the page has no unsaved edits;
        // activation scans and later reloads therefore cannot discard drafts.
        if !self.item_wiki_page.is_dirty() {
            if self.item_wiki_page.book() != &item_wiki_book {
                self.item_wiki_page
                    .set_book_clean_preserving_view(item_wiki_book);
            } else {
                self.item_wiki_page.mark_clean();
            }
        }
        self.item_wiki_page.set_item_wiki_store(item_wiki_store);
        self.item_wiki_page
            .set_shop_picture_root(shop_store.images_directory());
        self.item_wiki_page
            .set_shared_core_image_resolver(resolver.clone());
        let shop_images = shop_store.clone();
        self.item_wiki_page
            .set_shop_image_resolver(move |name: &str| -> Option<PathBuf> {
                shop_images.image_path(name).filter(|path| path.is_file())
            });
        self.item_wiki_page
            .set_shop_workspace(self.shop_workspace());

        self.restore_section_views(&settings);
        self.section_view_snapshot = self.current_section_views();
        self.settings_snapshot = Some(settings);
        Ok(())
    }

    fn current_section_views(&self) -> BTreeMap<String, String> {
        let mut views = BTreeMap::new();
        for page in [
            PageId::Sheets,
            PageId::Teams,
            PageId::Shops,
            PageId::Trainers,
            PageId::Tools,
        ] {
            let Some(section) = section_key(page) else {
                continue;
            };
            let Some(tab) = self.navigation.selected_tab(page) else {
                continue;
            };
            views.insert(section.to_owned(), section_view_for_tab(tab).to_owned());
        }
        views
    }

    fn restore_zone_page(
        &mut self,
        zones: Vec<ZoneRecord>,
        known_folders: &[String],
        folder_filter: Option<String>,
        selected_id: Option<String>,
    ) {
        self.encounters_page.set_zones(zones);
        self.encounters_page.set_known_folders(known_folders.iter());
        self.encounters_page
            .restore_folder_filter(folder_filter.as_deref());
        if let Some(selected_id) = selected_id {
            self.encounters_page
                .set_selected_zone_id(Some(&selected_id));
        }
    }

    fn restore_section_views(&mut self, settings: &AppSettings) {
        for page in [
            PageId::Sheets,
            PageId::Teams,
            PageId::Shops,
            PageId::Trainers,
            PageId::Tools,
        ] {
            let Some(section) = section_key(page) else {
                continue;
            };
            let Some(view) = settings.section_views.get(section) else {
                continue;
            };
            if let Some(tab) = tab_for_section_view(page, view) {
                self.navigation.select_tab(page, tab);
            }
        }
    }

    /// Copy page-owned preferences into services. Saving is a separate
    /// snapshot comparison, so unchanged frames never write settings.json.
    fn sync_settings_from_pages(&mut self) {
        let Some(services) = self.services.as_ref() else {
            return;
        };
        let mut desired = services.settings().clone();
        desired.theme = self.theme_mode.title().to_owned();
        desired.cards = self.dice_page.card_settings().clone();
        desired.shiny_number = self.dice_page.shiny_number();
        desired.shiny_dexnav = self.dice_page.shiny_dexnav();
        desired.move_sort = self.moves_page.sort_key();
        desired.move_sort_descending = self.moves_page.sort_descending();
        desired.ability_sort = self.abilities_page.sort_key();
        desired.ability_sort_descending = self.abilities_page.sort_descending();
        desired.sheet_sort = self.sheets_page.sort_key();
        desired.sheet_sort_descending = self.sheets_page.sort_descending();
        desired.sheet_folder_filter = self.sheets_page.folder_filter().map(str::to_owned);
        desired.zone_folder_filter = self
            .encounters_page
            .folder_filter_setting()
            .map(str::to_owned);
        let current_views = self.current_section_views();
        for (section, view) in current_views {
            if self.section_view_snapshot.get(&section) != Some(&view) {
                desired.section_views.insert(section.clone(), view.clone());
                self.section_view_snapshot.insert(section, view);
            }
        }
        if self.services.as_ref().unwrap().settings() != &desired {
            *self.services.as_mut().unwrap().settings_mut() = desired;
        }
    }

    fn save_settings_if_changed(&mut self) -> Result<bool, String> {
        if self.services.is_none() {
            return Ok(false);
        }
        let current = self.services.as_ref().unwrap().settings().clone();
        if self.settings_snapshot.as_ref() == Some(&current) {
            return Ok(false);
        }
        self.services
            .as_ref()
            .unwrap()
            .save_settings()
            .map_err(|error| format!("Could not save settings: {error}"))?;
        self.settings_snapshot = Some(current);
        Ok(true)
    }

    /// Drain page requests, persist species edits, and flush changed page
    /// state. This is called from eframe logic/UI passes and is also public for
    /// portable hosts and tempdir integration tests.
    pub fn process_page_requests(&mut self) -> Result<(), String> {
        self.sync_item_wiki_activation();
        let mut errors = self.drain_page_requests();
        if self.navigation.selected_page() != PageId::SheetEditor {
            self.sheet_editor_page.flush_auto_save();
        }
        match self.process_species_queue() {
            Ok(0) => {}
            Ok(count) => {
                let message = if count == 1 {
                    let name = self
                        .pokedex_page
                        .selected_name()
                        .unwrap_or("Pokémon")
                        .to_owned();
                    format!("Saved Pokédex species “{name}” to pokemon.json.")
                } else {
                    format!("Saved {count} Pokédex species edits to pokemon.json.")
                };
                self.pokedex_page.report_status(message.clone());
                self.notifications.success(message);
            }
            Err(error) => {
                self.pokedex_page.report_error(error.clone());
                errors.push(error);
            }
        }
        errors.extend(self.flush_page_state());
        for error in &errors {
            self.notifications.error(error.clone());
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n"))
        }
    }

    /// Retry a retained species save after an I/O/validation failure.
    pub fn retry_species_edits(&mut self) -> Result<(), String> {
        self.species_edit_save_blocked = false;
        self.process_page_requests()
    }

    pub fn pending_species_edit_count(&self) -> usize {
        self.pending_species_edits.len()
    }

    pub fn species_edit_save_blocked(&self) -> bool {
        self.species_edit_save_blocked
    }

    pub fn take_pending_create_sheet_species(&mut self) -> Option<PokemonSpecies> {
        self.pending_create_sheet_species.take()
    }

    fn drain_page_requests(&mut self) -> Vec<String> {
        let mut errors = Vec::new();
        while let Some(name) = self.moves_page.take_open_pokemon_request() {
            self.open_pokemon(&name);
        }
        while let Some(name) = self.abilities_page.take_open_pokemon_request() {
            self.open_pokemon(&name);
        }
        while let Some(request) = self.pokedex_page.take_open_species_request() {
            self.open_pokemon(&request.name);
        }
        if self.pending_create_sheet_species.is_none()
            && let Some(request) = self.pokedex_page.take_create_sheet_request()
        {
            self.pending_create_sheet_species = Some(request.species);
            self.navigation.select_page(PageId::SheetEditor);
        }
        while let Some(request) = self.pokedex_page.take_edit_request() {
            // The app-owned queue survives any subsequent page data replacement.
            self.pending_species_edits.push_back(request);
        }

        // Both sheet pages share this one queue. Process it in FIFO order one
        // request at a time so a deferred request keeps its place ahead of the
        // unprocessed suffix instead of being appended behind it (which would
        // reverse the order). A typed take on one page still cannot strand
        // another request variant because every variant is handled here.
        loop {
            let request = self.sheet_workspace().borrow_mut().take_request();
            let Some(request) = request else {
                break;
            };
            match self.handle_sheet_request(request) {
                Ok(SheetRequestOutcome::Handled) => {}
                Ok(SheetRequestOutcome::Deferred(request)) => {
                    // Preserve the current request and the entire unprocessed
                    // suffix in order, and stop this drain pass. The suffix was
                    // never popped, so requeueing the current request at the
                    // front restores the exact original order.
                    self.sheet_workspace().borrow_mut().requeue_front(request);
                    break;
                }
                Err(error) => errors.push(error),
            }
        }
        let team_requests = self
            .team_workspace()
            .borrow_mut()
            .take_navigation_requests();
        for request in team_requests {
            if let Err(error) = self.handle_team_request(request) {
                errors.push(error);
            }
        }
        errors
    }

    fn handle_sheet_request(
        &mut self,
        request: SheetLibraryRequest,
    ) -> Result<SheetRequestOutcome, String> {
        match request {
            SheetLibraryRequest::NewSheet(request) => {
                // A Pokédex creation already waiting in the public handoff slot
                // is older than this list request. Start it first and defer the
                // list request so it keeps its FIFO position for the next pass
                // rather than stealing its species or reversing the queue.
                if self.pending_create_sheet_species.is_some() {
                    self.start_pending_sheet()?;
                    return Ok(SheetRequestOutcome::Deferred(
                        SheetLibraryRequest::NewSheet(request),
                    ));
                }
                self.start_new_sheet(None, request.folder)?;
                Ok(SheetRequestOutcome::Handled)
            }
            SheetLibraryRequest::EditSheet(request) => {
                let request = *request;
                // A sheet deleted after this request was queued must surface a
                // visible error, never reopen the stale queued snapshot.
                let record = self
                    .sheet_workspace()
                    .borrow()
                    .record(&request.sheet_id)
                    .cloned()
                    .ok_or_else(|| format!("Sheet '{}' no longer exists.", request.sheet_id))?;
                self.prepare_editor_replacement()?;
                self.sheet_editor_page.open_record(record);
                self.sheet_workspace()
                    .borrow_mut()
                    .set_selected_id(Some(request.sheet_id));
                self.navigation.select_page(PageId::SheetEditor);
                Ok(SheetRequestOutcome::Handled)
            }
            SheetLibraryRequest::OpenSheet(request) => {
                self.open_sheet_in_list(&request.sheet_id)?;
                Ok(SheetRequestOutcome::Handled)
            }
            SheetLibraryRequest::OpenDatabase => {
                self.navigation.select_page(PageId::Sheets);
                self.navigation.select_tab(PageId::Sheets, TabId::Database);
                Ok(SheetRequestOutcome::Handled)
            }
            SheetLibraryRequest::AddToTeam(request) => {
                self.pending_add_to_team.push_back(*request);
                Ok(SheetRequestOutcome::Handled)
            }
        }
    }

    fn handle_team_request(&mut self, request: TeamNavigationRequest) -> Result<(), String> {
        match request {
            TeamNavigationRequest::OpenSheet(sheet_id) => self.open_sheet_in_list(&sheet_id),
            TeamNavigationRequest::ShowCard => {
                self.team_workspace().borrow_mut().load_selected_team();
                self.navigation.select_page(PageId::Teams);
                self.navigation.select_tab(PageId::Teams, TabId::Card);
                Ok(())
            }
            TeamNavigationRequest::ShowAdHocCard => {
                let shared = self.team_workspace();
                let mut workspace = shared.borrow_mut();
                if workspace.card_mode() != TeamCardMode::AdHoc {
                    workspace.new_ad_hoc_card();
                }
                drop(workspace);
                self.navigation.select_page(PageId::Teams);
                self.navigation.select_tab(PageId::Teams, TabId::Card);
                Ok(())
            }
            TeamNavigationRequest::BackToTeams => {
                // Going back is navigation only. In particular, do not clear an
                // ad-hoc card which the user may return to later.
                self.navigation.select_page(PageId::Teams);
                self.navigation.select_tab(PageId::Teams, TabId::Manager);
                Ok(())
            }
        }
    }

    fn open_sheet_in_list(&mut self, sheet_id: &str) -> Result<(), String> {
        let selected = self
            .sheet_workspace()
            .borrow_mut()
            .set_selected_id(Some(sheet_id.to_owned()));
        if !selected {
            return Err(format!("Sheet '{sheet_id}' no longer exists."));
        }
        self.navigation.select_page(PageId::Sheets);
        self.navigation.select_tab(PageId::Sheets, TabId::List);
        Ok(())
    }

    /// Consume the oldest Pokédex creation handoff only when its draft is
    /// actually installed. Portable hosts can call this directly; the egui
    /// shell calls it before drawing an empty editor.
    pub fn start_pending_sheet(&mut self) -> Result<bool, String> {
        if self.pending_create_sheet_species.is_none() {
            return Ok(false);
        }
        self.prepare_editor_replacement()?;
        let species = self.take_pending_create_sheet_species();
        self.sheet_editor_page.start_new(species, "");
        self.navigation.select_page(PageId::SheetEditor);
        Ok(true)
    }

    fn start_new_sheet(
        &mut self,
        species: Option<PokemonSpecies>,
        folder: String,
    ) -> Result<(), String> {
        self.prepare_editor_replacement()?;
        self.sheet_editor_page.start_new(species, folder);
        self.navigation.select_page(PageId::SheetEditor);
        Ok(())
    }

    fn prepare_editor_replacement(&mut self) -> Result<(), String> {
        self.sheet_editor_page.flush_auto_save();
        let errors = self.process_editor_requests();
        if !errors.is_empty() {
            return Err(errors.join("\n"));
        }
        if self.sheet_editor_page.has_pending_save() {
            return Err("The current sheet save is still awaiting acknowledgement.".to_owned());
        }
        if self.sheet_editor_page.is_dirty() {
            return Err(
                "Save or cancel the current editor draft before opening another sheet.".to_owned(),
            );
        }
        Ok(())
    }

    fn open_pokemon(&mut self, name: &str) {
        if !self.pokedex_page.set_selected_name(name) {
            let message = self
                .pokedex_page
                .error_message()
                .unwrap_or("The requested Pokémon is not loaded.")
                .to_owned();
            self.notifications.warning(message);
        }
        self.navigation.select_page(PageId::Pokedex);
    }

    fn process_species_queue(&mut self) -> Result<usize, String> {
        if self.species_edit_save_blocked || self.pending_species_edits.is_empty() {
            return Ok(0);
        }
        let count = match self.persist_species_edits() {
            Ok(count) => count,
            Err(error) => {
                // Keep the failed request and any later requests in the queue,
                // but do not retry continuously on every repaint.
                self.species_edit_save_blocked = true;
                return Err(error);
            }
        };
        if count > 0
            && let Err(error) = self.reload_game_data()
        {
            return Err(format!(
                "Saved {count} Pokédex species edit(s), but reload/reinjection failed: {error}"
            ));
        }
        self.species_edit_save_blocked = false;
        Ok(count)
    }

    /// Save queued edits without reloading. Every failed core write restores
    /// the exact pre-call GameData snapshot because save_species updates memory
    /// before its atomic file replacement.
    fn persist_species_edits(&mut self) -> Result<usize, String> {
        let mut saved = 0;
        while let Some(request) = self.pending_species_edits.front().cloned() {
            if self.services.is_none() {
                return Err("Cannot save a Pokédex edit without initialized services.".to_owned());
            }
            let validation = {
                let data = self.services.as_ref().unwrap().data();
                if request.original_name.trim().is_empty() {
                    Some("The original Pokédex species name is empty.".to_owned())
                } else if request.species.name.trim().is_empty() {
                    Some("The updated Pokédex species name is empty.".to_owned())
                } else if data.pokemon().iter().any(|existing| {
                    species_names_equal(&existing.name, &request.species.name)
                        && !species_names_equal(&existing.name, &request.original_name)
                }) {
                    Some(format!(
                        "Another species named “{}” already exists.",
                        request.species.name
                    ))
                } else {
                    None
                }
            };
            if let Some(error) = validation {
                return Err(error);
            }

            let result = {
                let services = self.services.as_mut().unwrap();
                let snapshot = services.data().clone();
                match services
                    .data_mut()
                    .save_species(&request.original_name, &request.species)
                {
                    Ok(species) => Ok(species),
                    Err(error) => {
                        *services.data_mut() = snapshot;
                        Err(format!(
                            "Could not save Pokédex species “{}”: {error}",
                            request.name
                        ))
                    }
                }
            };
            match result {
                Ok(_) => {
                    self.pending_species_edits.pop_front();
                    saved += 1;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(saved)
    }

    /// Flush pending page state, reload game data transactionally, clear all
    /// sprite/texture caches, and reinject the successful snapshot.
    pub fn reload_game_data(&mut self) -> Result<(), String> {
        if self.services.is_none() {
            return Ok(());
        }
        // Flush without the species reinjection; this method performs the
        // single reload/reinjection itself below.
        self.flush_persistence_impl(false)?;
        self.reload_game_data_from_disk()
    }

    /// Reload game data from disk and reinject the snapshot into every page,
    /// without flushing first. Callers must already have flushed; this never
    /// recurses into `flush_persistence`.
    fn reload_game_data_from_disk(&mut self) -> Result<(), String> {
        if self.services.is_none() {
            return Ok(());
        }
        let previous = self.services.as_ref().unwrap().data().clone();
        if let Err(error) = self.services.as_mut().unwrap().reload_game_data() {
            *self.services.as_mut().unwrap().data_mut() = previous;
            return Err(format!("Could not reload game data: {error}"));
        }

        self.image_cache.clear();
        self.pokedex_page.clear_sprite_textures();
        self.sheets_page.clear_sprite_textures();
        self.sheet_editor_page.clear_sprite_textures();
        self.whiteboard_page.clear_image_cache();
        self.inject_services()
    }

    /// Persist every document owned by the shell: settings/Dice, zones,
    /// Pokédex edits, Sheets and the editor, Teams, Shops, Item Wiki, the
    /// whiteboard, and their section views. Errors are aggregated so one failed
    /// document never prevents the others from being flushed.
    pub fn flush_persistence(&mut self) -> Result<(), String> {
        self.flush_persistence_impl(true)
    }

    fn flush_persistence_impl(&mut self, reinject_species: bool) -> Result<(), String> {
        self.sync_item_wiki_activation();
        let mut errors = self.drain_page_requests();
        self.sheet_editor_page.flush_auto_save();
        let mut species_saved = 0usize;
        if !self.pending_species_edits.is_empty() {
            match self.persist_species_edits() {
                Ok(count) => {
                    self.species_edit_save_blocked = false;
                    species_saved = count;
                }
                Err(error) => {
                    self.species_edit_save_blocked = true;
                    errors.push(error);
                }
            }
        }
        errors.extend(self.flush_page_state());
        if reinject_species && species_saved > 0 {
            // A generic flush persisted Pokédex edits directly. Reload and
            // reinject once so the catalog and every page snapshot reflect
            // them, matching the normal request path (process_species_queue).
            // This uses the non-flushing reload to avoid recursion.
            if let Err(error) = self.reload_game_data_from_disk() {
                errors.push(format!(
                    "Saved {species_saved} Pokédex species edit(s), but reload/reinjection failed: {error}"
                ));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n"))
        }
    }

    fn flush_page_state(&mut self) -> Vec<String> {
        let mut errors = Vec::new();
        self.sync_settings_from_pages();
        if let Err(error) = self.save_zones() {
            errors.push(error);
        }
        if let Err(error) = self.save_shops() {
            errors.push(error);
        }
        if let Err(error) = self.save_item_wiki() {
            errors.push(error);
        }
        if let Err(error) = self.save_whiteboard() {
            errors.push(error);
        }
        errors.extend(self.process_editor_requests());
        if let Err(error) = self.save_sheets() {
            errors.push(error);
        }
        if let Err(error) = self.save_trainers() {
            errors.push(error);
        }
        if let Err(error) = self.save_teams() {
            errors.push(error);
        }
        errors.extend(self.process_pending_team_assignments());
        // Zone/sheet reconciliation can add saved folder paths or normalize a
        // restored filter, so capture page state once more before the single
        // snapshot-checked settings write.
        self.sync_settings_from_pages();
        if let Err(error) = self.save_settings_if_changed() {
            errors.push(error);
        }
        errors
    }

    /// Persist editor handoffs in FIFO order and acknowledge only the exact
    /// revision which reached disk. Close requests stay queued behind a failed
    /// save so Done can never navigate away and silently lose the draft.
    fn process_editor_requests(&mut self) -> Vec<String> {
        let mut errors = Vec::new();
        loop {
            let request = match self.sheet_editor_page.take_save_request() {
                Some(request) => Some(request),
                None => self.sheet_editor_page.take_auto_save_request(),
            };
            let Some(request) = request else {
                break;
            };
            match self.persist_editor_save(&request) {
                Ok(saved) => {
                    self.sheet_editor_page.mark_saved(saved);
                    self.editor_close_blocked = false;
                    self.refresh_teams_after_sheet_change();
                }
                Err(error) => {
                    let message = format!(
                        "Could not save sheet “{}”: {error}",
                        request.record.nickname
                    );
                    self.sheet_editor_page.mark_save_failed(message.clone());
                    if self.sheet_editor_page.pending_close_requests() > 0 {
                        self.editor_close_blocked = true;
                    }
                    errors.push(message);
                    // The page permits one outstanding handoff. Stop anyway so
                    // a hand-built queue can never acknowledge a later revision
                    // while an earlier required save is still failing.
                    break;
                }
            }
        }

        if !self.editor_close_blocked && !self.sheet_editor_page.has_pending_save() {
            while let Some(request) = self.sheet_editor_page.take_close_request() {
                self.finish_editor_close(request);
            }
        }
        errors
    }

    fn finish_editor_close(&mut self, request: SheetCloseRequest) {
        let selected = request.record_id.or(request.original_id);
        self.editor_close_blocked = false;
        self.navigation.select_page(PageId::Sheets);
        self.navigation.select_tab(PageId::Sheets, TabId::List);
        if let Some(id) = selected {
            self.sheet_workspace()
                .borrow_mut()
                .set_selected_id(Some(id));
        }
    }

    fn persist_editor_save(&mut self, request: &SheetSaveRequest) -> Result<SheetRecord, String> {
        if self.services.is_none() {
            return Err("Cannot save a sheet without initialized services.".to_owned());
        }
        if request.record.nickname.trim().is_empty()
            || request.record.state.chosen_pokemon.trim().is_empty()
                && request.record.pokemon_name.trim().is_empty()
        {
            return Err("Pick a Pokémon and enter a nickname before saving.".to_owned());
        }

        // Validate every id before any disk access or write. Core `save`
        // silently substitutes a fresh GUID for an invalid id, which would
        // scatter every retry across a new file and acknowledge the wrong
        // record; reject invalid ids up front without touching disk.
        if !JsonRecordStore::<SheetRecord>::is_valid_id(&request.record.id) {
            return Err(format!(
                "Sheet “{}” has invalid id “{}”; no file was written. Fix the id and save again.",
                request.record.nickname, request.record.id
            ));
        }
        if let Some(original) = request.original_id.as_deref()
            && !JsonRecordStore::<SheetRecord>::is_valid_id(original)
        {
            return Err(format!(
                "Sheet “{}” has invalid original id “{original}”; no file was written. Fix the id and save again.",
                request.record.nickname
            ));
        }

        let library = self.services.as_ref().unwrap().library().clone();
        let original_id = request.original_id.clone();
        if original_id.as_deref() != Some(request.record.id.as_str())
            && JsonRecordStore::<SheetRecord>::is_valid_id(&request.record.id)
            && library.sheets.exists(&request.record.id)
        {
            return Err(format!(
                "A different sheet already uses id “{}”.",
                request.record.id
            ));
        }

        let mut record = request.record.clone();
        let lookup_id = if request.is_new {
            None
        } else {
            original_id
                .as_deref()
                .or(Some(record.id.as_str()))
                .map(str::to_owned)
        };

        // Stale-revision guard: a newer list/play revision may exist only in
        // the shared workspace (dirty, not yet on disk). Flush it before the
        // editor write so the disk merge below reads the current state and the
        // editor's older snapshot cannot overwrite unsaved work. If the newer
        // revision cannot be written, abort and retain the editor request
        // rather than overwrite it.
        if let Some(lookup_id) = lookup_id.as_deref() {
            self.flush_workspace_sheet_before_editor_save(lookup_id)?;
        }

        // External-state guard on the write target, evaluated after the
        // preflush (whose own guarded write is already reflected on disk and
        // in the baseline) and before the disk merge. A baseline record that
        // was deleted or changed outside the app must never be recreated or
        // overwritten by the editor draft; a genuinely new record (no
        // baseline) remains saveable.
        let on_disk_target = library.sheets.get_checked(&record.id).map_err(|error| {
            format!(
                "Could not read sheet “{}” before saving: {error}; the editor draft was kept.",
                record.nickname
            )
        })?;
        let mut adopt_disk: Option<SheetRecord> = None;
        if let Some(base) = self.sheet_baseline.get(&record.id).cloned() {
            match evaluate_sheet_write_guard(Some(&base), &on_disk_target, &record) {
                SheetWriteGuard::Reconcile(_) | SheetWriteGuard::Proceed => {}
                SheetWriteGuard::AdoptExternal(disk) => {
                    // The disk changed externally and the draft carries no
                    // local changes to protect: acknowledge the external
                    // snapshot without writing so it is never overwritten.
                    adopt_disk = Some(disk);
                }
                SheetWriteGuard::AdoptDeletion | SheetWriteGuard::ConflictDeleted => {
                    return Err(format!(
                        "Sheet “{}” was deleted outside the app after it was loaded; refusing to recreate it over the editor draft. Reload the library or discard the draft.",
                        record.nickname
                    ));
                }
                SheetWriteGuard::ConflictChanged => {
                    return Err(format!(
                        "Sheet “{}” was changed outside the app after it was loaded; refusing to overwrite the external edit with the editor draft. Reload the library or discard the draft.",
                        record.nickname
                    ));
                }
            }
        } else if on_disk_target.is_none()
            && !request.is_new
            && original_id.as_deref() == Some(record.id.as_str())
        {
            // An existing record (original id == current id) with no baseline
            // and no disk file is treated as an external deletion and never
            // silently recreated. Genuinely new records (`is_new`) and rename
            // targets (original id != current id) remain saveable.
            return Err(format!(
                "Sheet “{}” was deleted outside the app after it was loaded; refusing to recreate it over the editor draft. Reload the library or discard the draft.",
                record.nickname
            ));
        }

        // Capture the workspace revision this save will be acknowledged
        // against so a newer in-memory edit is never cleared below.
        let base_workspace_record = {
            let shared = self.sheet_workspace();
            shared.borrow().record(&record.id).cloned()
        };

        let written = adopt_disk.is_none();
        let saved = match adopt_disk {
            Some(disk) => disk,
            None => {
                if let Some(lookup_id) = lookup_id {
                    // The list owns live play state and folders while the
                    // editor is open. Merge the latest disk values instead of
                    // replacing them with the editor's older clone. Extension
                    // fields are merged too; explicit draft values win, and
                    // new disk keys are retained. The merge only runs after
                    // the external-state guard above has passed.
                    let latest = library
                        .sheets
                        .get_checked(&lookup_id)
                        .map_err(|error| format!("Could not read the original sheet: {error}"))?;
                    if let Some(latest) = latest {
                        record.play = latest.play.clone().or_else(|| record.play.clone());
                        record.folder = latest.folder.clone();
                        record.created_at = latest.created_at;
                        let mut extra = latest.extra.clone();
                        extra.extend(record.extra.clone());
                        record.extra = extra;
                    }
                }

                library
                    .sheets
                    .save(&mut record, true)
                    .map_err(|error| error.to_string())?;
                // JSON timestamps use the core's tick precision. Acknowledge
                // the exact serialized snapshot only when it can be read back.
                // A failed or unexpectedly-absent readback must not
                // acknowledge success or clear dirty state: the write may have
                // succeeded, and a later retry can reconcile against disk.
                match library.sheets.get_checked(&record.id) {
                    Ok(Some(saved)) => saved,
                    Ok(None) => {
                        return Err(format!(
                            "Sheet “{}” was written but is unexpectedly absent when read back; it will be reconciled on retry.",
                            record.nickname
                        ));
                    }
                    Err(error) => {
                        return Err(format!(
                            "Sheet “{}” was written but its snapshot could not be read back: {error}; it will be reconciled on retry.",
                            record.nickname
                        ));
                    }
                }
            }
        };
        let saved_id = saved.id.clone();
        // An adopted external snapshot involved no write, so no original-ID
        // replacement deletion may be queued from it.
        let replaced_original = if written {
            original_id
                .as_deref()
                .filter(|original| *original != saved_id)
                .map(str::to_owned)
        } else {
            None
        };

        {
            let shared = self.sheet_workspace();
            let mut workspace = shared.borrow_mut();
            let current = workspace.record(&saved_id).cloned();
            match current {
                Some(current) if Some(&current) == base_workspace_record.as_ref() => {
                    // The workspace still holds the exact revision this save
                    // was based on, so acknowledging it cannot discard newer
                    // work. The editor write already reached disk; do not let
                    // the shared list writer save this record a second time.
                    if let Some(record_mut) = workspace.record_mut(&saved_id) {
                        *record_mut = saved.clone();
                    }
                    workspace.mark_saved(&saved_id);
                }
                Some(_) => {
                    // A newer in-memory revision arrived after this save was
                    // based on its snapshot. Keep it dirty for the next list
                    // flush instead of clearing it with the older save.
                    workspace.mark_dirty(&saved_id);
                }
                None => {
                    workspace.add_record(saved.clone());
                    workspace.mark_saved(&saved_id);
                }
            }
            if let Some(original) = &replaced_original
                && workspace.record(original).is_some()
            {
                workspace.delete_record(original);
            }
        }
        // Track the disk-confirmed snapshot as the new concurrency baseline.
        self.sheet_baseline.insert(saved_id.clone(), saved.clone());
        if let Some(original) = replaced_original {
            // save_sheets performs the deletion after the new ID is safely on
            // disk. The app-owned marker also covers a stale workspace which
            // did not contain the original record.
            self.sheet_baseline.remove(&original);
            self.pending_sheet_deletions.insert(original);
        }
        Ok(saved)
    }

    /// Persist a newer unsaved list/play revision of `id` before an editor
    /// save targets the same record. Returns an error (which retains the
    /// editor request) when the newer revision cannot be written, because
    /// proceeding would overwrite work that exists only in memory.
    ///
    /// This runs the same checked, baseline-aware guard as `save_sheets`
    /// (via `evaluate_sheet_write_guard`) before any write: an external edit,
    /// external deletion, or corrupt on-disk record aborts the editor save
    /// instead of being overwritten or recreated. The baseline only advances
    /// after a guarded write plus a checked readback. Because an editor save
    /// is always in flight here, external state is never silently adopted:
    /// adopting it would advance the baseline past changes the editor draft
    /// has not incorporated, so adoption outcomes surface as conflicts.
    fn flush_workspace_sheet_before_editor_save(&mut self, id: &str) -> Result<(), String> {
        let record = {
            let shared = self.sheet_workspace();
            let workspace = shared.borrow();
            if !workspace.is_dirty_id(id) {
                return Ok(());
            }
            workspace.record(id).cloned()
        };
        let Some(record) = record else {
            return Ok(());
        };
        let Some(services) = self.services.as_ref() else {
            return Ok(());
        };
        let library = services.library().clone();
        let nickname = record.nickname.clone();
        // Validate the id before any disk access or write: core `save`
        // silently substitutes a fresh GUID for an invalid id, which would
        // scatter every retry across a new file.
        if !JsonRecordStore::<SheetRecord>::is_valid_id(id) {
            return Err(format!(
                "Could not save the newer list/play revision of sheet “{nickname}” before the editor save: the id “{id}” is invalid; no file was written."
            ));
        }
        // Checked read: a corrupt/unreadable existing record is a visible
        // error, never a confirmed absence.
        let on_disk = library.sheets.get_checked(id).map_err(|error| {
            format!(
                "Could not save the newer list/play revision of sheet “{nickname}” before the editor save: the existing record on disk could not be read ({error}); local changes were kept."
            )
        })?;
        let guard = evaluate_sheet_write_guard(self.sheet_baseline.get(id), &on_disk, &record);
        match guard {
            SheetWriteGuard::Reconcile(disk) => {
                // Disk already holds this exact revision; acknowledge it
                // without rewriting.
                let reconciled = {
                    let shared = self.sheet_workspace();
                    let mut workspace = shared.borrow_mut();
                    if workspace
                        .record(id)
                        .is_some_and(|current| current == &record)
                    {
                        if let Some(current) = workspace.record_mut(id) {
                            *current = disk.clone();
                        }
                        workspace.mark_saved(id);
                        true
                    } else {
                        false
                    }
                };
                if reconciled {
                    self.sheet_baseline.insert(id.to_owned(), disk);
                }
                return Ok(());
            }
            SheetWriteGuard::AdoptDeletion => {
                return Err(format!(
                    "Could not save the newer list/play revision of sheet “{nickname}” before the editor save: the sheet was deleted outside the app after it was loaded; refusing to recreate it. Reload the library or discard the local changes."
                ));
            }
            SheetWriteGuard::AdoptExternal(_) => {
                return Err(format!(
                    "Could not save the newer list/play revision of sheet “{nickname}” before the editor save: the sheet was changed outside the app after it was loaded; refusing to overwrite the external edit. Reload the library or discard the local changes."
                ));
            }
            SheetWriteGuard::ConflictDeleted => {
                return Err(format!(
                    "Could not save the newer list/play revision of sheet “{nickname}” before the editor save: the sheet was deleted outside the app after it was loaded; refusing to recreate it over local changes. Reload the library or discard the local changes."
                ));
            }
            SheetWriteGuard::ConflictChanged => {
                return Err(format!(
                    "Could not save the newer list/play revision of sheet “{nickname}” before the editor save: the sheet was changed outside the app after it was loaded; refusing to overwrite the external edit. Reload the library or discard the local changes."
                ));
            }
            SheetWriteGuard::Proceed => {}
        }
        // Guarded write. List/play writes deliberately avoid touching UpdatedAt.
        let mut candidate = record.clone();
        library.sheets.save_without_touch(&mut candidate).map_err(|error| {
            format!(
                "Could not save the newer list/play revision of sheet “{nickname}” before the editor save: {error}"
            )
        })?;
        // Acknowledge only the exact revision that reached disk; a record
        // changed again in the meantime stays dirty for the next pass. A failed
        // or unexpectedly-absent readback must not clear dirty state or update
        // the baseline: the write may have succeeded and a later retry can
        // reconcile against disk.
        let saved = match library.sheets.get_checked(id) {
            Ok(Some(saved)) => saved,
            Ok(None) => {
                return Err(format!(
                    "Sheet “{nickname}” was written but is unexpectedly absent when read back; it will be reconciled on retry."
                ));
            }
            Err(error) => {
                return Err(format!(
                    "Sheet “{nickname}” was written but its snapshot could not be read back: {error}; it will be reconciled on retry."
                ));
            }
        };
        // The disk now holds `saved`; track it as the concurrency baseline.
        self.sheet_baseline.insert(id.to_owned(), saved.clone());
        let shared = self.sheet_workspace();
        let mut workspace = shared.borrow_mut();
        if workspace
            .record(id)
            .is_some_and(|current| current == &record)
        {
            if let Some(current) = workspace.record_mut(id) {
                *current = saved;
            }
            workspace.mark_saved(id);
        } else if workspace.record(id).is_some() {
            workspace.mark_dirty(id);
        }
        Ok(())
    }

    /// Re-derive linked team slots after a sheet change using only per-ID
    /// disk-confirmed sheet snapshots merged into the team workspace's
    /// previous last-good snapshot.
    ///
    /// Two earlier approaches were unsafe: copying the entire dirty sheet
    /// workspace let a failed/still-dirty sheet be derived into a team and
    /// persisted by `save_teams`, and a whole-list `list_checked` read aborted
    /// the refresh entirely when any single record was unreadable, so a
    /// confirmed save of an unrelated sheet was not reflected either. This
    /// merges each candidate ID's `get_checked` result instead: a successful
    /// read updates that record; a corrupt/unreadable read retains the previous
    /// clean value (never the dirty in-memory one); a confirmed absence removes
    /// clean records while dirty/failed records retain last-good
    /// conservatively. Independent team edits are unaffected.
    fn refresh_teams_after_sheet_change(&mut self) {
        let library = {
            let Some(services) = self.services.as_ref() else {
                return;
            };
            services.library().clone()
        };

        // Gather candidate IDs, the last-good snapshot, and dirty state, then
        // release every RefCell borrow before any disk I/O.
        let (candidate_ids, last_good, dirty_ids) = {
            let mut ids: BTreeSet<String> = BTreeSet::new();
            let mut last_good: BTreeMap<String, SheetRecord> = BTreeMap::new();
            {
                let shared = self.team_workspace();
                let workspace = shared.borrow();
                for record in workspace.sheets() {
                    last_good.insert(record.id.clone(), record.clone());
                    ids.insert(record.id.clone());
                }
                // Sheets linked from team slots are confirmed too, even when
                // absent from both current snapshots.
                for team in workspace.records() {
                    for slot in team.slots.iter().flatten() {
                        if let Some(card_id) = &slot.card_id {
                            ids.insert(card_id.clone());
                        }
                    }
                }
            }
            let dirty_ids = {
                let shared = self.sheet_workspace();
                let workspace = shared.borrow();
                ids.extend(workspace.records().iter().map(|record| record.id.clone()));
                workspace.dirty_ids().clone()
            };
            (ids, last_good, dirty_ids)
        };

        // Per-ID disk-confirmed merge; no RefCell borrow is held across reads.
        let mut merged: BTreeMap<String, SheetRecord> = BTreeMap::new();
        let mut read_errors: Vec<String> = Vec::new();
        for id in &candidate_ids {
            match library.sheets.get_checked(id) {
                Ok(Some(record)) => {
                    // Disk-confirmed content wins for this ID.
                    merged.insert(id.clone(), record);
                }
                Ok(None) => {
                    // Confirmed absence on disk. A clean record may be removed
                    // (a completed deletion); a dirty/failed record retains its
                    // last-good value conservatively and is never replaced by
                    // unsaved in-memory content.
                    if dirty_ids.contains(id)
                        && let Some(previous) = last_good.get(id)
                    {
                        merged.insert(id.clone(), previous.clone());
                    }
                }
                Err(error) => {
                    // Corrupt/unreadable: retain the previous clean value, never
                    // the dirty in-memory value; report after borrows drop.
                    read_errors.push(format!("Could not refresh sheet “{id}” from disk: {error}"));
                    if let Some(previous) = last_good.get(id) {
                        merged.insert(id.clone(), previous.clone());
                    }
                }
            }
        }

        {
            let shared = self.team_workspace();
            let mut workspace = shared.borrow_mut();
            workspace.set_sheets(merged.into_values().collect());
            workspace.refresh_all_slots();
        }

        for error in read_errors {
            self.notifications.warning(error);
        }
    }

    fn sync_sheet_team_snapshot(&mut self) {
        let teams = self.team_workspace().borrow().records().to_vec();
        self.sheet_workspace().borrow_mut().set_teams(teams);
    }

    /// IDs with an unsaved editor draft must keep their old disk baseline even
    /// when the shared list is clean or a reload adopts newer disk content.
    /// Re-baselining these IDs would hide an external edit from the editor's
    /// own optimistic-concurrency guard.
    fn dirty_editor_sheet_ids(&self) -> BTreeSet<String> {
        let mut ids = BTreeSet::new();
        if self.sheet_editor_page.is_dirty() {
            if let Some(id) = self.sheet_editor_page.original_id() {
                ids.insert(id.to_owned());
            }
            if let Some(draft) = self.sheet_editor_page.draft() {
                ids.insert(draft.id.clone());
            }
        }
        ids
    }

    /// Refresh the sheet optimistic-concurrency baseline from a freshly loaded
    /// disk snapshot. Only clean records are re-baselined; a dirty workspace or
    /// editor record keeps its last-clean baseline so an external edit is still
    /// caught on the next save instead of being silently accepted.
    ///
    /// Public so the settings/import flows can re-sync the baseline after
    /// replacing library files on disk.
    pub fn sync_sheet_baseline(&mut self, disk_sheets: &[SheetRecord]) {
        let mut dirty_ids = self.sheet_workspace().borrow().dirty_ids().clone();
        dirty_ids.extend(self.dirty_editor_sheet_ids());
        let disk_ids: BTreeSet<String> =
            disk_sheets.iter().map(|record| record.id.clone()).collect();
        self.sheet_baseline
            .retain(|id, _| disk_ids.contains(id) || dirty_ids.contains(id));
        for record in disk_sheets {
            if !dirty_ids.contains(&record.id) {
                self.sheet_baseline
                    .insert(record.id.clone(), record.clone());
            }
        }
    }

    /// Refresh the team optimistic-concurrency baseline from a freshly loaded
    /// disk snapshot. Only clean records are re-baselined; a dirty record
    /// keeps its last-clean baseline so an external edit is still caught on
    /// the next save instead of being silently accepted.
    ///
    /// Public so the settings/import flows can re-sync the baseline after
    /// replacing library files on disk (mirroring `sync_sheet_baseline`).
    pub fn sync_team_baseline(&mut self, disk_teams: &[TeamRecord]) {
        let dirty_ids = self.team_workspace().borrow().dirty_ids().clone();
        let disk_ids: BTreeSet<String> =
            disk_teams.iter().map(|record| record.id.clone()).collect();
        self.team_baseline
            .retain(|id, _| disk_ids.contains(id) || dirty_ids.contains(id));
        for record in disk_teams {
            if !dirty_ids.contains(&record.id) {
                self.team_baseline.insert(record.id.clone(), record.clone());
            }
        }
    }

    /// Refresh the trainer optimistic-concurrency baseline from a freshly
    /// loaded disk snapshot, mirroring `sync_team_baseline`.
    pub fn sync_trainer_baseline(&mut self, disk_trainers: &[TrainerRecord]) {
        let dirty_ids: BTreeSet<String> = self
            .trainer_workspace()
            .borrow()
            .dirty_ids()
            .cloned()
            .collect();
        let disk_ids: BTreeSet<String> = disk_trainers
            .iter()
            .map(|record| record.id.clone())
            .collect();
        self.trainer_baseline
            .retain(|id, _| disk_ids.contains(id) || dirty_ids.contains(id));
        for record in disk_trainers {
            if !dirty_ids.contains(&record.id) {
                self.trainer_baseline
                    .insert(record.id.clone(), record.clone());
            }
        }
    }

    /// Save dirty trainer edits and staged deletions, one JSON file per
    /// trainer. Every write goes through a checked disk read and the
    /// optimistic-concurrency baseline so an external edit is never
    /// overwritten, and each record is read back before it is marked clean.
    pub fn save_trainers(&mut self) -> Result<(), String> {
        if self.services.is_none() {
            return Ok(());
        }
        let (dirty, deleted, records) = {
            let shared = self.trainer_workspace();
            let workspace = shared.borrow();
            (
                workspace.dirty_ids().cloned().collect::<BTreeSet<_>>(),
                workspace.deleted_ids().cloned().collect::<BTreeSet<_>>(),
                workspace.records().to_vec(),
            )
        };
        if dirty.is_empty() && deleted.is_empty() {
            return Ok(());
        }

        let library = self.services.as_ref().unwrap().library().clone();
        let mut errors = Vec::new();
        let mut save_failed = false;

        for id in dirty.iter() {
            let Some(record) = records.iter().find(|record| &record.id == id).cloned() else {
                self.trainer_workspace().borrow_mut().mark_saved(id);
                continue;
            };
            if !JsonRecordStore::<TrainerRecord>::is_valid_id(id) {
                errors.push(format!(
                    "Trainer “{}” has invalid id “{id}”.",
                    record.display_name()
                ));
                save_failed = true;
                continue;
            }
            let on_disk = match library.trainers.get_checked(id) {
                Ok(record) => record,
                Err(error) => {
                    errors.push(format!(
                        "Could not save trainer “{}”: the existing record on disk could not be read ({error}); local changes were kept.",
                        record.display_name()
                    ));
                    save_failed = true;
                    continue;
                }
            };

            // Reconcile when disk already holds the local content.
            if let Some(disk) = &on_disk
                && trainer_content_equal(disk, &record)
            {
                self.trainer_baseline.insert(id.clone(), disk.clone());
                self.trainer_workspace().borrow_mut().mark_saved(id);
                continue;
            }

            // Optimistic-concurrency guard against external edits/deletions.
            let baseline = self.trainer_baseline.get(id).cloned();
            if let Some(base) = baseline.as_ref() {
                let local_changed = !trainer_content_equal(base, &record);
                match &on_disk {
                    None if local_changed => {
                        errors.push(format!(
                            "Trainer “{}” was deleted outside the app after it was loaded; refusing to recreate it over local changes. Reload the library or discard the local changes.",
                            record.display_name()
                        ));
                        save_failed = true;
                        continue;
                    }
                    None => {
                        let shared = self.trainer_workspace();
                        let mut workspace = shared.borrow_mut();
                        workspace.delete_trainer(id);
                        workspace.mark_deletion_saved(id);
                        drop(workspace);
                        self.trainer_baseline.remove(id);
                        continue;
                    }
                    Some(disk) if !trainer_content_equal(base, disk) && local_changed => {
                        errors.push(format!(
                            "Trainer “{}” was changed outside the app after it was loaded; refusing to overwrite the external edit. Reload the library or discard the local changes.",
                            record.display_name()
                        ));
                        save_failed = true;
                        continue;
                    }
                    Some(disk) if !trainer_content_equal(base, disk) => {
                        let shared = self.trainer_workspace();
                        let mut workspace = shared.borrow_mut();
                        if let Some(current) = workspace.record_mut(id) {
                            *current = disk.clone();
                        }
                        workspace.mark_saved(id);
                        drop(workspace);
                        self.trainer_baseline.insert(id.clone(), disk.clone());
                        continue;
                    }
                    _ => {}
                }
            }

            let mut candidate = record.clone();
            match library.trainers.save_touched(&mut candidate) {
                Ok(_) => match library.trainers.get_checked(id) {
                    Ok(Some(saved)) => {
                        self.trainer_baseline.insert(id.clone(), saved.clone());
                        let shared = self.trainer_workspace();
                        let mut workspace = shared.borrow_mut();
                        if workspace
                            .record(id)
                            .is_some_and(|current| current == &record)
                        {
                            if let Some(current) = workspace.record_mut(id) {
                                *current = saved;
                            }
                            workspace.mark_saved(id);
                        } else if workspace.record(id).is_some() {
                            // A newer in-memory edit stays dirty for the next pass.
                            workspace.mark_dirty(id);
                        }
                    }
                    Ok(None) => {
                        errors.push(format!(
                            "Trainer “{}” was written but is unexpectedly absent when read back; it will be reconciled on retry.",
                            record.display_name()
                        ));
                        save_failed = true;
                    }
                    Err(error) => {
                        errors.push(format!(
                            "Trainer “{}” was written but its snapshot could not be read back: {error}; it will be reconciled on retry.",
                            record.display_name()
                        ));
                        save_failed = true;
                    }
                },
                Err(error) => {
                    errors.push(format!(
                        "Could not save trainer “{}”: {error}",
                        record.display_name()
                    ));
                    save_failed = true;
                }
            }
        }

        // A failed write must never be followed by deletion of its record.
        if !save_failed {
            for id in deleted {
                if records.iter().any(|record| record.id == id) {
                    errors.push(format!(
                        "Trainer id “{id}” is both saved and deleted; the deletion was retained."
                    ));
                    continue;
                }
                match library.trainers.delete(&id) {
                    Ok(_) => {
                        self.trainer_workspace()
                            .borrow_mut()
                            .mark_deletion_saved(&id);
                        self.trainer_baseline.remove(&id);
                    }
                    Err(error) => {
                        errors.push(format!("Could not delete trainer “{id}”: {error}"));
                    }
                }
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n"))
        }
    }

    /// Save only sheet IDs dirtied by the list/play workspace. These mutations
    /// deliberately use `save_without_touch`; explicit editor saves are the
    /// touched-write path. Every acknowledgement is per ID, so one failure
    /// cannot clear unrelated pending work.
    pub fn save_sheets(&mut self) -> Result<(), String> {
        if self.services.is_none() {
            return Ok(());
        }
        let (dirty, workspace_deleted, records) = {
            let shared = self.sheet_workspace();
            let workspace = shared.borrow();
            (
                workspace.dirty_ids().clone(),
                workspace.deleted_ids().clone(),
                workspace.records().to_vec(),
            )
        };
        // Workspace deletions remain cancellable by the page. Only editor ID
        // replacements use the app-owned set, which survives a stale workspace.
        let deleted = workspace_deleted
            .union(&self.pending_sheet_deletions)
            .cloned()
            .collect::<BTreeSet<_>>();
        if dirty.is_empty() && deleted.is_empty() {
            return Ok(());
        }

        let library = self.services.as_ref().unwrap().library().clone();
        let editor_dirty_ids = self.dirty_editor_sheet_ids();
        let mut errors = Vec::new();
        let mut save_failed = false;
        let mut changed = false;
        for id in dirty.iter().cloned() {
            let Some(record) = records.iter().find(|record| record.id == id).cloned() else {
                self.sheet_workspace().borrow_mut().mark_saved(&id);
                continue;
            };
            if !JsonRecordStore::<SheetRecord>::is_valid_id(&id) {
                errors.push(format!(
                    "Sheet “{}” has invalid id “{id}”.",
                    record.nickname
                ));
                save_failed = true;
                continue;
            }
            if records
                .iter()
                .filter(|candidate| candidate.id == id)
                .count()
                > 1
            {
                errors.push(format!("Duplicate sheet id “{id}” remains unsaved."));
                save_failed = true;
                continue;
            }
            let on_disk = match library.sheets.get_checked(&id) {
                Ok(record) => record,
                Err(error) => {
                    // A corrupt/unreadable existing record is a visible error,
                    // never a confirmed absence; retain the dirty record.
                    errors.push(format!(
                        "Could not save sheet “{}”: the existing record on disk could not be read ({error}); local changes were kept.",
                        record.nickname
                    ));
                    save_failed = true;
                    continue;
                }
            };
            // Shared optimistic-concurrency guard (external-edit/deletion
            // protection). Never let a dirty local write overwrite a record
            // that changed on disk since the app's last clean baseline; when
            // only the disk changed there is no local work to protect, so the
            // external state is adopted instead.
            let guard = evaluate_sheet_write_guard(self.sheet_baseline.get(&id), &on_disk, &record);
            let guard = match (self.sheet_baseline.get(&id), &on_disk) {
                (Some(_), None) if editor_dirty_ids.contains(&id) => {
                    SheetWriteGuard::ConflictDeleted
                }
                (Some(base), Some(disk))
                    if editor_dirty_ids.contains(&id) && !sheet_content_equal(base, disk) =>
                {
                    SheetWriteGuard::ConflictChanged
                }
                _ => guard,
            };
            match guard {
                SheetWriteGuard::Reconcile(disk) => {
                    // A raw mutable borrow can conservatively mark an unchanged
                    // record dirty. Reconcile against disk and do not rewrite it.
                    let reconciled = {
                        let shared = self.sheet_workspace();
                        let mut workspace = shared.borrow_mut();
                        if workspace
                            .record(&id)
                            .is_some_and(|current| current == &record)
                        {
                            if let Some(current) = workspace.record_mut(&id) {
                                *current = disk.clone();
                            }
                            workspace.mark_saved(&id);
                            true
                        } else {
                            false
                        }
                    };
                    if reconciled {
                        self.sheet_baseline.insert(id.clone(), disk);
                    }
                    continue;
                }
                SheetWriteGuard::AdoptDeletion => {
                    // Confirmed external deletion with no local changes to
                    // protect: adopt the deletion instead of recreating the
                    // record.
                    let adopted = {
                        let shared = self.sheet_workspace();
                        let mut workspace = shared.borrow_mut();
                        if workspace
                            .record(&id)
                            .is_some_and(|current| current == &record)
                        {
                            workspace.delete_record(&id);
                            workspace.mark_deleted_saved(&id);
                            true
                        } else {
                            false
                        }
                    };
                    if adopted {
                        self.sheet_baseline.remove(&id);
                    }
                    continue;
                }
                SheetWriteGuard::AdoptExternal(disk) => {
                    let adopted = {
                        let shared = self.sheet_workspace();
                        let mut workspace = shared.borrow_mut();
                        if workspace
                            .record(&id)
                            .is_some_and(|current| current == &record)
                        {
                            if let Some(current) = workspace.record_mut(&id) {
                                *current = disk.clone();
                            }
                            workspace.mark_saved(&id);
                            true
                        } else {
                            false
                        }
                    };
                    if adopted {
                        self.sheet_baseline.insert(id.clone(), disk);
                    }
                    continue;
                }
                SheetWriteGuard::ConflictDeleted => {
                    errors.push(format!(
                        "Sheet “{}” was deleted outside the app after it was loaded; refusing to recreate it over local changes. Reload the library or discard the local changes.",
                        record.nickname
                    ));
                    save_failed = true;
                    continue;
                }
                SheetWriteGuard::ConflictChanged => {
                    errors.push(format!(
                        "Sheet “{}” was changed outside the app after it was loaded; refusing to overwrite the external edit. Reload the library or discard the local changes.",
                        record.nickname
                    ));
                    save_failed = true;
                    continue;
                }
                SheetWriteGuard::Proceed => {}
            }

            let mut candidate = record.clone();
            match library.sheets.save_without_touch(&mut candidate) {
                Ok(_) => {
                    // Read back the exact serialized snapshot. A failed or
                    // unexpectedly-absent readback must not acknowledge success
                    // or clear dirty state: the write may have succeeded and a
                    // later retry reconciles against disk.
                    match library.sheets.get_checked(&id) {
                        Ok(Some(saved)) => {
                            candidate = saved;
                            // The disk now holds `candidate`; track it as the
                            // new optimistic-concurrency baseline.
                            self.sheet_baseline.insert(id.clone(), candidate.clone());
                            let shared = self.sheet_workspace();
                            let mut workspace = shared.borrow_mut();
                            if workspace
                                .record(&id)
                                .is_some_and(|current| current == &record)
                            {
                                if let Some(current) = workspace.record_mut(&id) {
                                    *current = candidate;
                                }
                                workspace.mark_saved(&id);
                            } else if workspace.record(&id).is_some() {
                                // A newer in-memory edit stays dirty for the next pass.
                                workspace.mark_dirty(&id);
                            }
                            changed = true;
                        }
                        Ok(None) => {
                            errors.push(format!(
                                "Sheet “{}” was written but is unexpectedly absent when read back; it will be reconciled on retry.",
                                record.nickname
                            ));
                            save_failed = true;
                        }
                        Err(error) => {
                            errors.push(format!(
                                "Sheet “{}” was written but its snapshot could not be read back: {error}; it will be reconciled on retry.",
                                record.nickname
                            ));
                            save_failed = true;
                        }
                    }
                }
                Err(error) => {
                    errors.push(format!(
                        "Could not save sheet “{}”: {error}",
                        record.nickname
                    ));
                    save_failed = true;
                }
            }
        }

        // A failed new-ID write must never be followed by deletion of its old
        // ID. Unrelated deletions are retried on the next flush as well.
        if !save_failed {
            for id in deleted {
                if records.iter().any(|record| record.id == id) {
                    errors.push(format!(
                        "Sheet id “{id}” is both saved and deleted; the deletion was retained."
                    ));
                    continue;
                }
                match library.sheets.delete(&id) {
                    Ok(_) => {
                        self.sheet_workspace().borrow_mut().mark_deleted_saved(&id);
                        self.pending_sheet_deletions.remove(&id);
                        self.sheet_baseline.remove(&id);
                        changed = true;
                    }
                    Err(error) => {
                        errors.push(format!("Could not delete sheet “{id}”: {error}"));
                    }
                }
            }
        }
        if changed {
            self.refresh_teams_after_sheet_change();
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n"))
        }
    }

    /// Save dirty manager/team edits with touched timestamps. Ad-hoc card
    /// drafts are intentionally absent from the workspace change set and are
    /// never persisted by this method.
    pub fn save_teams(&mut self) -> Result<(), String> {
        if self.services.is_none() {
            return Ok(());
        }
        let (dirty, deleted, records) = {
            let shared = self.team_workspace();
            let workspace = shared.borrow();
            (
                workspace.dirty_ids().clone(),
                workspace.deleted_ids().clone(),
                workspace.records().to_vec(),
            )
        };
        if dirty.is_empty() && deleted.is_empty() {
            return Ok(());
        }

        let library = self.services.as_ref().unwrap().library().clone();
        let mut errors = Vec::new();
        let mut save_failed = false;
        let mut changed = false;
        for id in dirty.iter().cloned() {
            let Some(record) = records.iter().find(|record| record.id == id).cloned() else {
                self.team_workspace().borrow_mut().mark_saved(&id);
                continue;
            };
            if record.name.trim().is_empty() {
                errors.push(format!("Team “{id}” cannot be saved without a name."));
                save_failed = true;
                continue;
            }
            if !JsonRecordStore::<TeamRecord>::is_valid_id(&id) {
                errors.push(format!("Team “{}” has invalid id “{id}”.", record.name));
                save_failed = true;
                continue;
            }
            if records
                .iter()
                .filter(|candidate| candidate.id == id)
                .count()
                > 1
            {
                errors.push(format!("Duplicate team id “{id}” remains unsaved."));
                save_failed = true;
                continue;
            }

            let candidate = record.clone().normalized();
            let on_disk = match library.teams.get_checked(&id) {
                Ok(record) => record,
                Err(error) => {
                    // A corrupt/unreadable existing record is a visible error,
                    // never a confirmed absence; retain the dirty record.
                    errors.push(format!(
                        "Could not save team “{}”: the existing record on disk could not be read ({error}); local changes were kept.",
                        record.name
                    ));
                    save_failed = true;
                    continue;
                }
            };
            if let Some(disk) = &on_disk
                && team_content_equal(disk, &candidate)
            {
                let reconciled = {
                    let shared = self.team_workspace();
                    let mut workspace = shared.borrow_mut();
                    if workspace
                        .team(&id)
                        .is_some_and(|current| current == &record)
                    {
                        if let Some(current) = workspace.team_mut(&id) {
                            *current = disk.clone().normalized();
                        }
                        workspace.mark_saved(&id);
                        true
                    } else {
                        false
                    }
                };
                if reconciled {
                    self.team_baseline.insert(id.clone(), disk.clone());
                }
                continue;
            }

            // Optimistic concurrency (external-edit guard), mirroring
            // `save_sheets`: never let a dirty local write overwrite a record
            // that changed on disk since the app's last clean baseline. When
            // only the disk changed there is no local work to protect, so the
            // external state is adopted; a baseline record absent on disk is
            // an external deletion, never a silent recreation.
            if let Some(base) = self.team_baseline.get(&id).cloned() {
                let local_changed = !team_content_equal(&base, &candidate);
                if on_disk.is_none() {
                    if local_changed {
                        errors.push(format!(
                            "Team “{}” was deleted outside the app after it was loaded; refusing to recreate it over local changes. Reload the library or discard the local changes.",
                            record.name
                        ));
                        save_failed = true;
                    } else {
                        let adopted = {
                            let shared = self.team_workspace();
                            let mut workspace = shared.borrow_mut();
                            if workspace
                                .team(&id)
                                .is_some_and(|current| current == &record)
                            {
                                workspace.records_mut().retain(|team| team.id != id);
                                workspace.mark_deleted_saved(&id);
                                true
                            } else {
                                false
                            }
                        };
                        if adopted {
                            self.team_baseline.remove(&id);
                        }
                    }
                    continue;
                }
                let disk_changed = on_disk
                    .as_ref()
                    .is_some_and(|disk| !team_content_equal(&base, disk));
                if disk_changed && local_changed {
                    errors.push(format!(
                        "Team “{}” was changed outside the app after it was loaded; refusing to overwrite the external edit. Reload the library or discard the local changes.",
                        record.name
                    ));
                    save_failed = true;
                    continue;
                }
                if disk_changed && !local_changed {
                    let adopted = {
                        let shared = self.team_workspace();
                        let mut workspace = shared.borrow_mut();
                        if workspace
                            .team(&id)
                            .is_some_and(|current| current == &record)
                        {
                            if let Some(current) = workspace.team_mut(&id) {
                                *current = on_disk.clone().unwrap_or(record.clone()).normalized();
                            }
                            workspace.mark_saved(&id);
                            true
                        } else {
                            false
                        }
                    };
                    if adopted && let Some(disk) = on_disk.clone() {
                        self.team_baseline.insert(id.clone(), disk);
                    }
                    continue;
                }
            }

            let mut candidate = candidate;
            match library.teams.save(&mut candidate, true) {
                Ok(_) => {
                    // Read back the exact serialized snapshot. A failed or
                    // unexpectedly-absent readback must not acknowledge success
                    // or clear dirty state: the write may have succeeded and a
                    // later retry reconciles against disk.
                    match library.teams.get_checked(&id) {
                        Ok(Some(saved)) => {
                            candidate = saved;
                            // The disk now holds `candidate`; track it as the
                            // new optimistic-concurrency baseline.
                            self.team_baseline.insert(id.clone(), candidate.clone());
                            let shared = self.team_workspace();
                            let mut workspace = shared.borrow_mut();
                            if workspace
                                .team(&id)
                                .is_some_and(|current| current == &record)
                            {
                                if let Some(current) = workspace.team_mut(&id) {
                                    *current = candidate.clone().normalized();
                                }
                                workspace.mark_saved(&id);
                            } else if workspace.team(&id).is_some() {
                                // A newer in-memory edit stays dirty for the next pass.
                                workspace.mark_dirty(&id);
                            }
                            changed = true;
                        }
                        Ok(None) => {
                            errors.push(format!(
                                "Team “{}” was written but is unexpectedly absent when read back; it will be reconciled on retry.",
                                record.name
                            ));
                            save_failed = true;
                        }
                        Err(error) => {
                            errors.push(format!(
                                "Team “{}” was written but its snapshot could not be read back: {error}; it will be reconciled on retry.",
                                record.name
                            ));
                            save_failed = true;
                        }
                    }
                }
                Err(error) => {
                    errors.push(format!("Could not save team “{}”: {error}", record.name));
                    save_failed = true;
                }
            }
        }

        if !save_failed {
            for id in deleted {
                if records.iter().any(|record| record.id == id) {
                    errors.push(format!(
                        "Team id “{id}” is both saved and deleted; the deletion was retained."
                    ));
                    continue;
                }
                match library.teams.delete(&id) {
                    Ok(_) => {
                        self.team_workspace().borrow_mut().mark_deleted_saved(&id);
                        self.team_baseline.remove(&id);
                        changed = true;
                    }
                    Err(error) => {
                        errors.push(format!("Could not delete team “{id}”: {error}"));
                    }
                }
            }
        }
        if changed {
            self.sync_sheet_team_snapshot();
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n"))
        }
    }

    pub fn pending_team_assignment_count(&self) -> usize {
        self.pending_add_to_team.len()
    }

    fn process_pending_team_assignments(&mut self) -> Vec<String> {
        let count = self.pending_add_to_team.len();
        let mut errors = Vec::new();
        for _ in 0..count {
            let Some(request) = self.pending_add_to_team.pop_front() else {
                break;
            };
            if self.services.is_none() {
                self.pending_add_to_team.push_back(request);
                errors
                    .push("Cannot add a sheet to a team without initialized services.".to_owned());
                continue;
            }
            let has_pending_work = {
                let sheets = self.sheet_workspace();
                let sheets = sheets.borrow();
                let teams = self.team_workspace();
                let teams = teams.borrow();
                sheets.is_dirty()
                    || teams.is_dirty()
                    || teams.has_deletions()
                    || !self.pending_sheet_deletions.is_empty()
            };
            if has_pending_work {
                // The preceding flush already returned the detailed validation
                // or I/O error. Keep this request FIFO until that work is clean.
                self.pending_add_to_team.push_back(request);
                continue;
            }
            match self.assign_sheet_to_team(&request) {
                Ok(message) => {
                    self.notifications.success(message);
                }
                Err(error) => {
                    // Keep a failed target dirty when it is still present so a
                    // blank name/invalid record cannot be acknowledged clean.
                    self.team_workspace()
                        .borrow_mut()
                        .mark_dirty(&request.team_id);
                    self.pending_add_to_team.push_back(request.clone());
                    errors.push(format!(
                        "Could not add sheet “{}” to team “{}”: {error}",
                        request.sheet_id, request.team_id
                    ));
                }
            }
        }
        errors
    }

    fn assign_sheet_to_team(&mut self, request: &AddToTeamRequest) -> Result<String, String> {
        if request.slot_index >= TeamRecord::SIZE {
            return Err(format!(
                "Slot {} is outside 1..{}.",
                request.slot_index + 1,
                TeamRecord::SIZE
            ));
        }
        let library = self.services.as_ref().unwrap().library().clone();
        library
            .sheets
            .get_checked(&request.sheet_id)
            .map_err(|error| format!("Could not load the sheet: {error}"))?
            .ok_or_else(|| format!("Sheet '{}' no longer exists.", request.sheet_id))?;
        let team_on_disk = library
            .teams
            .get_checked(&request.team_id)
            .map_err(|error| format!("Could not load the target team: {error}"))?;
        let mut team = match team_on_disk {
            Some(team) => team.normalized(),
            None => {
                // A baseline record that is now absent on disk was deleted
                // outside the app: conflict and retain the request rather than
                // recreate it. A team with no baseline never existed here.
                if self.team_baseline.contains_key(&request.team_id) {
                    return Err(format!(
                        "Team “{}” was deleted outside the app after it was loaded; refusing to recreate it with the assignment. Reload the library or discard the request.",
                        request.team_id
                    ));
                }
                return Err(format!("Team '{}' no longer exists.", request.team_id));
            }
        };
        // Optimistic concurrency on the assignment write: a target team that
        // changed outside the app since the last clean baseline must conflict
        // and retain the request rather than be overwritten by the assignment.
        if let Some(base) = self.team_baseline.get(&request.team_id).cloned()
            && !team_content_equal(&base, &team)
        {
            return Err(format!(
                "Team “{}” was changed outside the app after it was loaded; refusing to overwrite the external edit with the assignment. Reload the library or discard the request.",
                team.name
            ));
        }
        if team.name.trim().is_empty() {
            return Err("The target team cannot be saved without a name.".to_owned());
        }
        if !JsonRecordStore::<TeamRecord>::is_valid_id(&team.id) {
            return Err(format!("The target team has invalid id “{}”.", team.id));
        }

        if team.slots[request.slot_index].as_ref() != Some(&request.slot) {
            team.slots[request.slot_index] = Some(request.slot.clone());
            library
                .teams
                .save(&mut team, true)
                .map_err(|error| error.to_string())?;
        }
        // Read back the exact serialized snapshot. A failed or unexpectedly-
        // absent readback must not acknowledge success: the write may have
        // succeeded, and a retained retry reconciles against disk.
        team = match library.teams.get_checked(&team.id) {
            Ok(Some(saved)) => saved.normalized(),
            Ok(None) => {
                return Err(format!(
                    "Team “{}” was written but is unexpectedly absent when read back; the assignment will be retried.",
                    team.id
                ));
            }
            Err(error) => {
                return Err(format!(
                    "Team “{}” was written but its snapshot could not be read back: {error}; the assignment will be retried.",
                    team.id
                ));
            }
        };
        // The disk now holds this snapshot; track it as the concurrency
        // baseline so a later save does not mistake it for an external edit.
        self.team_baseline.insert(team.id.clone(), team.clone());
        let team_name = team.name.clone();
        // Publish the committed target before any further fallible refresh. If
        // a later directory read fails, a retry compares against this new
        // snapshot and cannot write the stale pre-assignment team back to disk.
        {
            let shared = self.team_workspace();
            let mut workspace = shared.borrow_mut();
            if !workspace.is_dirty() && !workspace.has_deletions() {
                let mut records = workspace.records().to_vec();
                if let Some(index) = records.iter().position(|record| record.id == team.id) {
                    records[index] = team.clone();
                } else {
                    records.push(team.clone());
                }
                if !team_records_equal(workspace.records(), &records) {
                    workspace.set_teams(records);
                }
            }
        }
        self.sync_sheet_team_snapshot();

        // Re-read both stores after the touched write. Clean snapshots can be
        // replaced safely; set_teams preserves selection and the independent
        // ad-hoc card draft. Linked slots are then refreshed and saved only if
        // their content actually changed. The checked list API refuses partial
        // reads, so a corrupt record aborts rather than silently dropping it.
        let sheets = library.sheets.list_checked().map_err(|error| {
            format!("Could not load sheets: {error}; the last good snapshot was kept")
        })?;
        let teams = library.teams.list_checked().map_err(|error| {
            format!("Could not load teams: {error}; the last good snapshot was kept")
        })?;
        {
            let shared = self.team_workspace();
            let mut workspace = shared.borrow_mut();
            if !sheet_records_equal(workspace.sheets(), &sheets) {
                workspace.set_sheets(sheets.clone());
            }
            if !workspace.is_dirty()
                && !workspace.has_deletions()
                && !team_records_equal(workspace.records(), &teams)
            {
                workspace.set_teams(teams);
            }
            workspace.refresh_all_slots();
        }
        {
            let shared = self.sheet_workspace();
            let mut workspace = shared.borrow_mut();
            if !workspace.is_dirty() && !sheet_records_equal(workspace.records(), &sheets) {
                workspace.set_records(sheets);
            }
        }
        self.sync_sheet_team_snapshot();
        if self.team_workspace().borrow().is_dirty() {
            self.save_teams()?;
        }
        let final_teams = library.teams.list_checked().map_err(|error| {
            format!("Could not load teams: {error}; the last good snapshot was kept")
        })?;
        {
            let shared = self.team_workspace();
            let mut workspace = shared.borrow_mut();
            if !workspace.is_dirty()
                && !workspace.has_deletions()
                && !team_records_equal(workspace.records(), &final_teams)
            {
                workspace.set_teams(final_teams);
            }
        }
        self.sync_sheet_team_snapshot();
        Ok(format!(
            "Added sheet “{}” to “{team_name}” (slot {}).",
            request.sheet_id,
            request.slot_index + 1
        ))
    }

    /// Reconcile page records with the user library by ID. New and edited
    /// records are touched; unchanged records are never written.
    pub fn save_zones(&mut self) -> Result<(), String> {
        if self.services.is_none() {
            return Ok(());
        }
        let current = self.encounters_page.zones().to_vec();
        let mut baseline = self.zone_snapshot.clone();
        if !self.encounters_page.is_dirty() && !zone_collection_dirty(&current, &baseline) {
            return Ok(());
        }

        let current_ids = current
            .iter()
            .map(|zone| zone.id.clone())
            .collect::<BTreeSet<_>>();
        let mut operations = Vec::new();
        for zone in &current {
            match baseline.get(&zone.id) {
                None => operations.push(ZoneOperation::Save(zone.clone())),
                Some(original) if !zone_content_equal(original, zone) => {
                    operations.push(ZoneOperation::Save(zone.clone()));
                }
                Some(_) => {}
            }
        }
        for id in baseline.keys() {
            if !current_ids.contains(id) {
                operations.push(ZoneOperation::Delete(id.clone()));
            }
        }

        if operations.is_empty() {
            if self.encounters_page.is_dirty() {
                return self.reload_saved_zones(None);
            }
            self.encounters_page.mark_clean();
            return Ok(());
        }

        let mut validation_errors = Vec::new();
        let mut seen_ids = BTreeSet::new();
        for zone in &current {
            if !seen_ids.insert(zone.id.clone()) {
                validation_errors.push(format!("Duplicate zone id “{}”.", zone.id));
            }
        }
        for operation in &operations {
            if let ZoneOperation::Save(zone) = operation {
                if !JsonRecordStore::<ZoneRecord>::is_valid_id(&zone.id) {
                    validation_errors.push(format!(
                        "Zone “{}” has invalid id “{}”; its ID was not changed.",
                        zone.name, zone.id
                    ));
                }
                if zone.name.trim().is_empty() {
                    validation_errors.push(format!(
                        "Zone “{}” cannot be saved without a name.",
                        zone.id
                    ));
                }
            }
        }
        // Preflight every save with a checked disk read. New-ID saves keep the
        // collision preflight (never silently overwrite a different record
        // already on disk). Existing-ID saves are compared against the
        // zone_snapshot baseline: an external edit, external deletion, or
        // corrupt record conflicts and retains the dirty page state instead of
        // being overwritten or recreated.
        {
            let library = self.services.as_ref().unwrap().library().clone();
            for operation in &operations {
                let ZoneOperation::Save(zone) = operation else {
                    continue;
                };
                if !JsonRecordStore::<ZoneRecord>::is_valid_id(&zone.id) {
                    continue;
                }
                let base = baseline.get(&zone.id).cloned();
                match library.zones.get_checked(&zone.id) {
                    Err(error) => {
                        // An unreadable record at the target id is never a
                        // confirmed absence: refuse the save and keep the page
                        // dirty rather than overwriting it blindly.
                        validation_errors.push(format!(
                            "Could not save zone “{}”: the record at id “{}” could not be read ({error}); local changes were kept.",
                            zone.name, zone.id
                        ));
                    }
                    Ok(disk) => {
                        if let Some(base) = base {
                            // Existing-ID save: the operation only exists
                            // because the page content differs from the
                            // baseline, so any disk deviation is external.
                            match disk {
                                None => {
                                    validation_errors.push(format!(
                                        "Zone “{}” was deleted outside the app after it was loaded; refusing to recreate it over local changes. Reload the library or discard the local changes.",
                                        zone.name
                                    ));
                                }
                                Some(disk) if !zone_content_equal(&base, &disk) => {
                                    validation_errors.push(format!(
                                        "Zone “{}” was changed outside the app after it was loaded; refusing to overwrite the external edit. Reload the library or discard the local changes.",
                                        zone.name
                                    ));
                                }
                                Some(_) => {}
                            }
                        } else if let Some(existing) = disk
                            && !zone_content_equal(&existing, zone)
                        {
                            validation_errors.push(format!(
                                "A different zone already uses id “{}”; its ID was not changed.",
                                zone.id
                            ));
                        }
                    }
                }
            }
        }
        if !validation_errors.is_empty() {
            let error = validation_errors.join("\n");
            self.encounters_page.mark_dirty();
            self.encounters_page.report_error(error.clone());
            return Err(error);
        }

        let mut write_errors = Vec::new();
        let mut save_failed = false;
        {
            let library = &self.services.as_ref().unwrap().library();
            // Phase 1: writes. A failed save is tracked so the dependent
            // deletions below can be deferred instead of destroying the old
            // record before its replacement exists.
            for operation in &operations {
                let ZoneOperation::Save(zone) = operation else {
                    continue;
                };
                let id = zone.id.clone();
                let mut record = zone.clone();
                match library.zones.save(&mut record, true) {
                    Ok(_) => {
                        baseline.insert(id, record.clone());
                    }
                    Err(error) => {
                        save_failed = true;
                        write_errors
                            .push(format!("Could not save zone “{}”: {error}", record.name));
                    }
                }
            }
            // Phase 2: deletions run only when every save succeeded, so
            // replacing a zone's ID can never delete the old record while the
            // new one is missing. Skipped deletions stay in the baseline and
            // are retried on the next flush.
            if !save_failed {
                for operation in &operations {
                    let ZoneOperation::Delete(id) = operation else {
                        continue;
                    };
                    match library.zones.delete(id) {
                        Ok(_) => {
                            baseline.remove(id);
                        }
                        Err(error) => {
                            write_errors.push(format!("Could not delete zone “{id}”: {error}"));
                        }
                    }
                }
            }
        }

        if !write_errors.is_empty() {
            let dirty = zone_collection_dirty(self.encounters_page.zones(), &baseline);
            self.zone_snapshot = baseline;
            if dirty {
                self.encounters_page.mark_dirty();
            } else {
                self.encounters_page.mark_clean();
            }
            let error = write_errors.join("\n");
            self.encounters_page.report_error(error.clone());
            return Err(error);
        }

        // Keep successful IDs clean even if the subsequent directory reload
        // fails; a retry must not touch those records again.
        self.zone_snapshot = baseline;
        self.reload_saved_zones(Some("Zone library saved.".to_owned()))
    }

    fn reload_saved_zones(&mut self, status: Option<String>) -> Result<(), String> {
        let loaded = match self
            .services
            .as_ref()
            .unwrap()
            .library()
            .zones
            .list_checked()
            .map_err(|error| {
                format!("Could not load zones: {error}; the last good snapshot was kept")
            }) {
            Ok(loaded) => loaded,
            Err(error) => {
                let error = format!("Could not reload zones after saving: {error}");
                if zone_collection_dirty(self.encounters_page.zones(), &self.zone_snapshot) {
                    self.encounters_page.mark_dirty();
                } else {
                    self.encounters_page.mark_clean();
                }
                self.encounters_page.report_error(error.clone());
                return Err(error);
            }
        };
        let saved_folders = self
            .services
            .as_ref()
            .unwrap()
            .settings()
            .zone_folders
            .clone();
        let all_folders = folders::all_paths(
            loaded.iter().map(|zone| zone.folder.as_str()),
            saved_folders.iter().map(String::as_str),
        );
        if self.services.as_ref().unwrap().settings().zone_folders != all_folders {
            self.services.as_mut().unwrap().settings_mut().zone_folders = all_folders.clone();
        }
        let selected = self.encounters_page.selected_zone_id().map(str::to_owned);
        let filter = self
            .encounters_page
            .folder_filter_setting()
            .map(str::to_owned);
        self.restore_zone_page(loaded.clone(), &all_folders, filter, selected);
        self.zone_snapshot = zone_map(&loaded);
        self.encounters_page.mark_clean();
        if let Some(status) = status {
            self.encounters_page.report_status(status);
        }
        Ok(())
    }

    /// Save a dirty board, update AppServices' loaded document, and only then
    /// clear the page dirty flag. The page itself is not replaced, preserving
    /// undo/redo history. The loaded service board is the last-clean baseline:
    /// external edits, deletion, or corruption must never be overwritten by a
    /// stale dirty page, and an unverified read-back is not acknowledged.
    pub fn save_whiteboard(&mut self) -> Result<(), String> {
        if self.services.is_none() || !self.whiteboard_page.is_dirty() {
            return Ok(());
        }
        let board = self.whiteboard_page.board().clone();
        let saved = {
            let services = self.services.as_ref().unwrap();
            let current = services.read_whiteboard().map_err(|error| {
                format!(
                    "Could not save whiteboard: the current document could not be read: {error}"
                )
            })?;
            if current != *services.whiteboard() {
                return Err(
                    "Could not save whiteboard: the board changed outside the app after it was loaded; refusing to overwrite the external edit. Reload the board or discard the local changes.".to_owned(),
                );
            }
            services
                .whiteboard_store()
                .save(&board)
                .map_err(|error| format!("Could not save whiteboard: {error}"))?;
            services.read_whiteboard().map_err(|error| {
                format!("Whiteboard was saved, but its snapshot could not be read back: {error}")
            })?
        };
        *self.services.as_mut().unwrap().whiteboard_mut() = saved;
        self.whiteboard_page.mark_saved();
        Ok(())
    }

    /// Save a dirty shop snapshot through AppServices' native ShopStore path.
    /// Only a successful save/reload/cleanup replaces the loaded book and clears
    /// dirty state. Selection is retained by ID and editor drafts are untouched.
    pub fn save_shops(&mut self) -> Result<(), String> {
        if self.services.is_none() {
            return Ok(());
        }
        let shared = self.shop_workspace();
        let book = {
            let workspace = shared.borrow();
            if !workspace.is_dirty() {
                return Ok(());
            }
            workspace.book().clone()
        };
        let saved = self
            .services
            .as_mut()
            .unwrap()
            .save_shop_book(&book)
            .map_err(|error| format!("Could not save shops: {error}"))?;

        let mut workspace = shared.borrow_mut();
        if workspace.book() != &book {
            // Defend against a re-entrant/edit-between-snapshot caller: never
            // revert newer work or clear its dirty flag. The next flush saves it.
            workspace.mark_dirty();
            return Ok(());
        }
        if workspace.book() != &saved {
            workspace.replace_book(saved);
        }
        workspace.mark_clean();
        Ok(())
    }

    /// Save a dirty Item Wiki through its own ItemWikiStore. AppServices is
    /// updated only after save/reload/wiki-image cleanup succeeds, and the page
    /// is marked clean only after that same successful operation.
    pub fn save_item_wiki(&mut self) -> Result<(), String> {
        if self.services.is_none() || !self.item_wiki_page.is_dirty() {
            return Ok(());
        }
        let book = self.item_wiki_page.book().clone();
        let saved = match self.services.as_mut().unwrap().save_item_wiki_book(&book) {
            Ok(saved) => saved,
            Err(error) => {
                let message = format!("Could not save the item wiki: {error}");
                self.item_wiki_page.report_error(message.clone());
                return Err(message);
            }
        };

        if self.item_wiki_page.book() != &book {
            // A newer edit arrived while persistence was in progress. Keep it
            // dirty for the next pass rather than reverting it to the snapshot.
            self.item_wiki_page.mark_dirty();
            return Ok(());
        }
        if self.item_wiki_page.book() != &saved {
            self.item_wiki_page.set_book_clean_preserving_view(saved);
        } else {
            self.item_wiki_page.mark_clean();
        }
        self.item_wiki_page
            .report_status("Item wiki saved; unused wiki pictures cleaned.");
        Ok(())
    }

    pub fn startup_error(&self) -> Option<&StartupError> {
        self.startup_error.as_ref()
    }

    pub fn startup_status(&self) -> &str {
        &self.startup_status
    }

    fn omarchy_custom_theme(&self) -> Option<CustomTheme> {
        self.omarchy.as_ref()?.current().map(|theme| theme.custom())
    }

    fn omarchy_available(&self) -> bool {
        self.omarchy
            .as_ref()
            .is_some_and(OmarchyMonitor::is_available)
    }

    fn omarchy_theme_name(&self) -> Option<&str> {
        self.omarchy.as_ref()?.theme_name()
    }

    fn omarchy_error(&self) -> Option<&str> {
        self.omarchy.as_ref()?.last_error()
    }

    fn resolved_theme(&self, ctx: &Context) -> ResolvedTheme {
        resolve_theme(self.theme_mode, ctx, self.omarchy_custom_theme())
    }

    /// Apply the current theme preference immediately.
    pub fn apply_theme(&mut self, ctx: &Context) {
        let resolved = self.resolved_theme(ctx);
        apply_resolved(ctx, resolved);
        self.applied_theme = Some(resolved);
    }

    /// Change the theme preference and update both concrete egui styles.
    pub fn set_theme_mode(&mut self, ctx: &Context, mode: ThemeMode) {
        if mode == ThemeMode::Omarchy
            && let Some(monitor) = self.omarchy.as_mut()
        {
            monitor.reload();
        }
        self.theme_mode = if mode == ThemeMode::Omarchy && !self.omarchy_available() {
            ThemeMode::System
        } else {
            mode
        };
        self.apply_theme(ctx);
    }

    /// Poll Omarchy without blocking and reapply whenever the exact resolved
    /// palette changes. Other desktops have no monitor and do no file I/O.
    fn sync_omarchy_theme(&mut self, ctx: &Context, now: Instant) {
        if let Some(monitor) = self.omarchy.as_mut() {
            monitor.poll(now);
        }
        if self.theme_mode == ThemeMode::Omarchy && self.omarchy.is_some() {
            // egui is otherwise repaint-on-demand; keep the live sync alive.
            ctx.request_repaint_after(POLL_INTERVAL);
        }

        let resolved = self.resolved_theme(ctx);
        if self.applied_theme != Some(resolved) {
            apply_resolved(ctx, resolved);
            self.applied_theme = Some(resolved);
        }
    }

    /// Add a notification to this app instance.
    pub fn notify(&mut self, kind: NotificationKind, message: impl Into<String>) -> u64 {
        self.notifications.push(kind, message)
    }

    /// Set the pending confirmation displayed by the shell.
    pub fn ask_confirmation(&mut self, dialog: ConfirmationDialog) {
        self.confirmation = Some(dialog);
        self.confirmation_result = None;
    }

    /// Take the result of the most recently completed app-owned confirmation.
    ///
    /// Pages should call this after asking for confirmation and once per frame
    /// while their workflow is waiting for a decision.
    pub fn take_confirmation_result(&mut self) -> Option<ConfirmationResult> {
        self.confirmation_result.take()
    }

    /// The current responsive layout, useful to feature pages with adaptive content.
    pub fn layout_for_width(width: f32) -> LayoutMode {
        LayoutMode::for_width(width)
    }

    /// Shared sheet list/database state for persistence and portable hosts.
    pub fn sheet_workspace(&self) -> SharedSheetLibraryWorkspace {
        self.sheets_page.workspace()
    }

    /// Shared team manager/card state for persistence and portable hosts.
    pub fn team_workspace(&self) -> SharedTeamWorkspace {
        self.teams_page.workspace()
    }

    /// Shared shop state for persistence and Item Wiki integration.
    pub fn shop_workspace(&self) -> SharedShopWorkspace {
        self.shops_page.workspace()
    }

    /// Shared trainer sheet state for persistence.
    pub fn trainer_workspace(&self) -> SharedTrainerWorkspace {
        self.trainers_page.workspace()
    }

    /// Scan shops when the Item Wiki is activated, preserving the current wiki
    /// book and all of its unsaved edits. The manual page button remains
    /// available and uses the same underlying scan operation.
    pub fn activate_item_wiki(&mut self) -> ShopScanReport {
        self.item_wiki_active = true;
        let report = self.item_wiki_page.on_activated();
        if report.added_count() > 0 {
            self.notifications.info(format!(
                "{} item(s) added from shops in Unsorted.",
                report.added_count()
            ));
        }
        if !report.picture_warnings.is_empty() {
            self.notifications
                .warning(report.picture_warnings.join("\n"));
        }
        report
    }

    fn sync_item_wiki_activation(&mut self) {
        // A service-free preview must not consume its one activation edge;
        // initialization will inject the real shop workspace afterwards.
        if self.services.is_none() {
            self.item_wiki_active = false;
            return;
        }
        if self.navigation.selected_page() == PageId::ItemWiki {
            if !self.item_wiki_active {
                self.activate_item_wiki();
            }
        } else {
            self.item_wiki_active = false;
        }
    }

    fn show_startup_panel(&mut self, ui: &mut Ui) {
        let error = self
            .startup_error
            .clone()
            .unwrap_or_else(StartupError::not_initialized);
        let title = match error.kind() {
            StartupErrorKind::MissingData => "Game data needed",
            StartupErrorKind::InitializationFailed => "The application could not start",
            StartupErrorKind::NotInitialized => "Application initialization required",
        };
        let introduction = match error.kind() {
            StartupErrorKind::MissingData => {
                "Pokémon RPG Studio reads pokemon.json, moves.json and abilities.json from a user-visible data folder. Choose the folder containing them or select the files individually. You can also set POKEMON_RPG_STUDIO_DATA or place PokemonRpgStudio-data beside the application."
            }
            _ => {
                "The application could not initialize its data or user folders. No project pages have been opened. Fix the problem and retry, or choose replacement data files when a data folder is shown."
            }
        };
        let data_dir = error.data_dir().map(Path::to_path_buf);
        let missing_files = error.missing_files().to_vec();
        let message = error.message().to_owned();
        let status = self.startup_status.clone();
        let can_choose_data = data_dir.is_some();
        let colors = context_palette(ui.ctx());
        let mut action = StartupAction::None;

        egui::CentralPanel::default()
            .frame(
                Frame::NONE
                    .fill(colors.background)
                    .inner_margin(Margin::same(24)),
            )
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("studio_startup_error_scroll")
                    .show(ui, |ui| {
                        ui.add_space(16.0);
                        ui.label(RichText::new(title).heading().strong());
                        ui.add_space(8.0);
                        ui.add(egui::Label::new(introduction).wrap());
                        ui.add_space(12.0);
                        if let Some(data_dir) = &data_dir {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("Data folder: {}", data_dir.display()))
                                        .small(),
                                )
                                .selectable(true)
                                .wrap(),
                            );
                        } else {
                            ui.label(
                                RichText::new(
                                    "No data folder was resolved. Check the application folder permissions and POKEMON_RPG_STUDIO_HOME/DATA/IMAGES, then retry.",
                                )
                                .weak(),
                            );
                        }
                        if !missing_files.is_empty() {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(format!("Missing: {}", missing_files.join(", ")))
                                    .strong(),
                            );
                        }
                        ui.add_space(8.0);
                        ui.add(
                            egui::Label::new(RichText::new(message.as_str()).color(colors.error))
                                .selectable(true)
                                .wrap(),
                        );
                        if !status.is_empty() {
                            ui.add_space(12.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(status.as_str()).color(colors.warning),
                                )
                                .selectable(true)
                                .wrap(),
                            );
                        }
                        ui.add_space(20.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Retry initialization").clicked() {
                                action = StartupAction::Retry;
                            }
                            if ui
                                .add_enabled(
                                    can_choose_data,
                                    egui::Button::new("Choose a data folder…"),
                                )
                                .clicked()
                            {
                                action = StartupAction::ChooseFolder;
                            }
                            if ui
                                .add_enabled(
                                    can_choose_data,
                                    egui::Button::new("Choose the data files…"),
                                )
                                .clicked()
                            {
                                action = StartupAction::ChooseFiles;
                            }
                            if ui.button("Quit").clicked() {
                                action = StartupAction::Quit;
                            }
                        });
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(
                                "The normal project shell stays hidden until initialization succeeds.",
                            )
                            .weak(),
                        );
                    });
            });

        let ctx = ui.ctx().clone();
        match action {
            StartupAction::None => {}
            StartupAction::Retry => self.retry_startup(&ctx),
            StartupAction::ChooseFolder => self.choose_startup_folder(&ctx),
            StartupAction::ChooseFiles => self.choose_startup_files(&ctx),
            StartupAction::Quit => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn retry_startup(&mut self, ctx: &Context) {
        self.startup_status.clear();
        self.apply_initialization(ctx, AppServices::initialize());
    }

    fn choose_startup_folder(&mut self, ctx: &Context) {
        let mut options = FileDialogOptions::new().with_title("Folder containing the data files");
        if let Some(directory) = self.startup_error.as_ref().and_then(StartupError::data_dir) {
            options = options.with_directory(directory);
        }
        let Some(folder) = FileDialogs.pick_folder(&options) else {
            return;
        };
        let mut files: Vec<PathBuf> = DATA_FILE_NAMES
            .iter()
            .map(|name| folder.join(name))
            .filter(|path| path.is_file())
            .collect();
        if files.is_empty() {
            self.startup_status = format!(
                "{} does not contain pokemon.json, moves.json or abilities.json.",
                folder.display()
            );
            return;
        }
        let type_chart = folder.join(TYPE_CHART_FILE);
        if type_chart.is_file() {
            files.push(type_chart);
        }
        self.install_startup_files(ctx, files);
    }

    fn choose_startup_files(&mut self, ctx: &Context) {
        let mut options = FileDialogOptions::new()
            .with_title("Pick pokemon.json, moves.json and abilities.json")
            .with_filter(FileFilter::json());
        if let Some(directory) = self.startup_error.as_ref().and_then(StartupError::data_dir) {
            options = options.with_directory(directory);
        }
        if let Some(files) = FileDialogs.open_files(&options) {
            self.install_startup_files(ctx, files);
        }
    }

    fn install_startup_files(&mut self, ctx: &Context, files: Vec<PathBuf>) {
        let Some(data_dir) = self
            .startup_error
            .as_ref()
            .and_then(StartupError::data_dir)
            .map(Path::to_path_buf)
        else {
            self.startup_status =
                "No destination data folder is available; retry initialization first.".to_owned();
            return;
        };
        let report = AppServices::install_data_files(&data_dir, &files);
        self.startup_status = report.status_message();
        let missing = GameData::missing_files(&data_dir);
        if !missing.is_empty() {
            self.startup_error = Some(StartupError::missing(&data_dir, missing));
            return;
        }

        // As in the reference setup window, initialize as soon as all required
        // files exist. Preserve installation errors if the retry also fails.
        let status = self.startup_status.clone();
        self.apply_initialization(ctx, AppServices::initialize());
        if self.startup_error.is_some() {
            self.startup_status = status;
        }
    }

    fn show_shell(&mut self, ui: &mut Ui, mode: LayoutMode) {
        match mode {
            LayoutMode::Compact => self.show_compact_top_bar(ui),
            LayoutMode::Rail => self.show_icon_rail(ui),
            LayoutMode::Sidebar => self.show_sidebar(ui),
        }
        self.show_central_panel(ui);
    }

    fn show_compact_top_bar(&mut self, ui: &mut Ui) {
        let colors = context_palette(ui.ctx());
        let _ = egui::Panel::top("studio_compact_top_bar")
            .exact_size(TOP_BAR_HEIGHT)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::NONE
                    .fill(colors.surface)
                    .inner_margin(Margin::symmetric(12, 8)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    if ui.button("☰").on_hover_text("Open navigation").clicked() {
                        self.navigation.toggle_compact_menu();
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new(APP_TITLE).strong());
                });
            });
    }

    fn show_icon_rail(&mut self, ui: &mut Ui) {
        let colors = context_palette(ui.ctx());
        let _ = egui::Panel::left("studio_icon_rail")
            .exact_size(RAIL_WIDTH)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::NONE
                    .fill(colors.surface)
                    .inner_margin(Margin::symmetric(8, 8)),
            )
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    if ui
                        .button("☰")
                        .on_hover_text("Show navigation labels")
                        .clicked()
                    {
                        self.navigation.toggle_rail_labels();
                    }
                    ui.add_space(8.0);
                });
                ScrollArea::vertical()
                    .id_salt("studio_rail_scroll")
                    .show(ui, |ui| {
                        self.navigation_list(ui, NavigationDisplay::Rail);
                    });
            });
    }

    fn show_sidebar(&mut self, ui: &mut Ui) {
        let colors = context_palette(ui.ctx());
        let _ = egui::Panel::left("studio_sidebar")
            .exact_size(SIDEBAR_WIDTH)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::NONE
                    .fill(colors.surface)
                    .inner_margin(Margin::same(12)),
            )
            .show(ui, |ui| {
                self.show_brand(ui);
                ui.add_space(16.0);
                ScrollArea::vertical()
                    .id_salt("studio_sidebar_scroll")
                    .show(ui, |ui| {
                        self.navigation_list(ui, NavigationDisplay::Full);
                    });
            });
    }

    fn show_brand(&self, ui: &mut Ui) {
        ui.label(RichText::new("Pokémon").heading().strong());
        ui.label(RichText::new("RPG Studio").size(18.0).strong());
        ui.label(
            RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                .small()
                .weak(),
        );
        ui.add_space(8.0);
        ui.separator();
    }

    fn show_central_panel(&mut self, ui: &mut Ui) {
        let colors = context_palette(ui.ctx());
        let _ = egui::CentralPanel::default()
            .frame(
                Frame::NONE
                    .fill(colors.background)
                    .inner_margin(Margin::same(16)),
            )
            .show(ui, |ui| {
                let page = self.navigation.selected_page();
                ScrollArea::vertical()
                    .id_salt("studio_page_scroll")
                    .show(ui, |ui| {
                        page_heading(ui, page.title(), Some(page.definition().description));
                        self.show_tabs(ui, page);
                        let selected_tab = self.navigation.selected_tab(page);
                        ui.add_space(8.0);
                        self.show_page_body(ui, page, selected_tab);
                    });
            });
    }

    fn show_tabs(&mut self, ui: &mut Ui, page: PageId) {
        if page.tabs().is_empty() {
            return;
        }
        let mut selected = None;
        ui.horizontal_wrapped(|ui| {
            for tab in page.tabs() {
                let active = self.navigation.selected_tab(page) == Some(tab.id);
                if ui.selectable_label(active, tab.title).clicked() {
                    selected = Some(tab.id);
                }
            }
        });
        if let Some(tab) = selected {
            self.navigation.select_tab(page, tab);
        }
    }

    /// Dispatch to the owned feature page for the selected destination.
    pub fn show_page_body(&mut self, ui: &mut Ui, page: PageId, selected_tab: Option<TabId>) {
        // Use the rendered destination as well as navigation state so
        // portable/headless hosts get the same activation hook.
        if page == PageId::ItemWiki {
            if self.services.is_some() && !self.item_wiki_active {
                self.activate_item_wiki();
            }
        } else {
            self.item_wiki_active = false;
        }
        match page {
            PageId::Sheets => match selected_tab {
                Some(TabId::Database) => self.sheet_database_page.ui(ui),
                _ => self.sheets_page.ui(ui),
            },
            PageId::SheetEditor => {
                if let Err(error) = self.start_pending_sheet() {
                    self.notifications.error(error);
                }
                self.sheet_editor_page.ui(ui);
            }
            PageId::Trainers => match selected_tab {
                Some(TabId::Edit) => self.trainer_editor_page.ui(ui),
                _ => {
                    self.trainers_page.ui(ui);
                    if self.trainers_page.take_edit_request() {
                        self.navigation.select_tab(page, TabId::Edit);
                    }
                }
            },
            PageId::Pokedex => {
                self.pokedex_page
                    .ui_with_image_cache(ui, &mut self.image_cache);
            }
            PageId::Moves => self.moves_page.ui(ui),
            PageId::Abilities => self.abilities_page.ui(ui),
            PageId::Teams => match selected_tab {
                Some(TabId::Card) => self.team_card_page.ui(ui),
                _ => self.teams_page.ui(ui),
            },
            PageId::Encounters => self.encounters_page.ui(ui),
            PageId::Shops => match selected_tab {
                Some(TabId::Edit) => self.shop_editor_page.ui(ui),
                _ => {
                    self.shops_page.ui(ui);
                    if self.shops_page.take_edit_request() {
                        self.navigation.select_tab(page, TabId::Edit);
                    }
                }
            },
            PageId::ItemWiki => self.item_wiki_page.ui(ui),
            PageId::Tools => match selected_tab {
                Some(TabId::TypeChart) => self.type_chart_page.ui(ui),
                Some(TabId::Analyzer) => self.analyzer_page.ui(ui),
                Some(TabId::Whiteboard) => self.whiteboard_page.ui(ui),
                _ => self.dice_page.ui(ui),
            },
            PageId::Settings => self.show_settings_body(ui),
        }
    }

    fn navigation_list(&mut self, ui: &mut Ui, display: NavigationDisplay) -> bool {
        let mut selection_made = false;
        for page in PageId::ALL {
            let active = self.navigation.selected_page() == page;
            let response = match display {
                NavigationDisplay::Full => {
                    let width = ui.available_width().max(40.0);
                    ui.add(
                        egui::Button::new(format!("{}  {}", page.icon(), page.title()))
                            .selected(active)
                            .min_size(egui::vec2(width, 36.0)),
                    )
                }
                NavigationDisplay::Rail => ui.add(
                    egui::Button::new(page.icon())
                        .selected(active)
                        .min_size(egui::vec2(40.0, 36.0)),
                ),
            };
            let tooltip = match display {
                NavigationDisplay::Full => page.definition().description.to_owned(),
                NavigationDisplay::Rail => {
                    format!("{} — {}", page.title(), page.definition().description)
                }
            };
            if response.on_hover_text(tooltip).clicked() {
                self.navigation.select_page(page);
                selection_made = true;
            }
            ui.add_space(4.0);
        }
        selection_made
    }

    fn show_navigation_overlay(&mut self, ctx: &Context, mode: LayoutMode) {
        match mode {
            LayoutMode::Compact if self.navigation.compact_menu_open => {
                let mut open = self.navigation.compact_menu_open;
                let mut selection_made = false;
                let _ = Window::new("Navigate")
                    .id(Id::unique("studio_compact_navigation"))
                    .open(&mut open)
                    .anchor(Align2::LEFT_TOP, egui::vec2(8.0, TOP_BAR_HEIGHT + 8.0))
                    .collapsible(false)
                    .resizable(false)
                    .default_size([280.0, 480.0])
                    .show(ctx, |ui| {
                        ui.label(RichText::new(APP_TITLE).strong());
                        ui.separator();
                        ScrollArea::vertical().show(ui, |ui| {
                            selection_made = self.navigation_list(ui, NavigationDisplay::Full);
                        });
                    });
                if selection_made {
                    open = false;
                }
                self.navigation.compact_menu_open = open;
            }
            LayoutMode::Rail if self.navigation.rail_labels_open => {
                let mut open = self.navigation.rail_labels_open;
                let mut selection_made = false;
                let _ = Window::new("Navigation labels")
                    .id(Id::unique("studio_rail_navigation_labels"))
                    .open(&mut open)
                    .anchor(Align2::LEFT_TOP, egui::vec2(RAIL_WIDTH + 8.0, 8.0))
                    .collapsible(false)
                    .resizable(false)
                    .default_size([264.0, 480.0])
                    .show(ctx, |ui| {
                        ui.label("Choose a destination; labels overlay the page.");
                        ui.separator();
                        ScrollArea::vertical().show(ui, |ui| {
                            selection_made = self.navigation_list(ui, NavigationDisplay::Full);
                        });
                    });
                if selection_made {
                    open = false;
                }
                self.navigation.rail_labels_open = open;
            }
            _ => {}
        }
    }

    fn show_common_overlays(&mut self, ctx: &Context) {
        notification_overlay(ctx, &mut self.notifications);
        let result = confirmation_overlay(ctx, &mut self.confirmation);
        if result != ConfirmationResult::Pending {
            self.confirmation_result = Some(result);
            self.complete_settings_restore_confirmation(result);
        }
        self.show_exit_dialog(ctx);
    }

    /// Whether closing would lose work that automatic persistence does not
    /// write: ANY remaining dirty editor draft (manual-mode drafts, but also
    /// auto-save-enabled drafts that are invalid or failing and therefore
    /// could not be flushed), an editor save/close handoff still in flight, or
    /// Pokédex edits that could not be persisted.
    fn has_unsaved_manual_draft(&self) -> bool {
        // Any dirty draft counts, regardless of the auto-save setting: an
        // auto-save-enabled draft that is invalid (or failing) is not written
        // by `flush_auto_save`, so it must still block a silent close.
        if self.sheet_editor_page.is_dirty() {
            return true;
        }
        if self.sheet_editor_page.has_pending_save()
            || self.sheet_editor_page.pending_close_requests() > 0
        {
            return true;
        }
        if !self.pending_species_edits.is_empty() {
            return true;
        }
        false
    }

    /// Intercept a native close request so unsaved work is never lost
    /// silently. Clean state closes immediately; otherwise the close is
    /// cancelled and the explicit Save/Discard/Cancel dialog is shown.
    fn handle_close_request(&mut self, ctx: &Context) {
        let close_requested = ctx.input(|input| input.viewport().close_requested());
        if !close_requested {
            return;
        }
        if self.exit_allow_close {
            // The user already confirmed Save or Discard; let this close
            // through and reset the one-shot allowance.
            self.exit_allow_close = false;
            return;
        }
        let flush_result = self.flush_persistence();
        if flush_result.is_ok() && !self.has_unsaved_manual_draft() {
            // Everything is persisted; allow the close. on_exit performs a
            // final best-effort flush as a fallback.
            return;
        }
        // Keep the window open and ask the user how to proceed.
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        self.exit_dialog_open = true;
        match flush_result {
            Err(error) => {
                self.notifications.error(format!(
                    "Could not save all changes before closing: {error}"
                ));
            }
            Ok(()) => {
                // The flush succeeded but unsaved work remains: the editor
                // draft is dirty yet could not be written (invalid or
                // failing). Surface a visible validation/save error so the
                // close is never silent.
                if self.sheet_editor_page.is_dirty() {
                    if self.sheet_editor_page.can_save() {
                        self.notifications.error(
                            "The sheet editor still has unsaved changes that could not be written. Retry, fix the problem, or choose Discard & Close.",
                        );
                    } else {
                        self.notifications.error(
                            "The sheet editor draft is incomplete (pick a Pokémon and enter a nickname) and cannot be saved. Fix the highlighted fields, or choose Discard & Close to abandon it.",
                        );
                    }
                }
            }
        }
    }

    /// "Save & Close": persist a dirty editor draft and flush everything.
    /// Returns Ok only when no unsaved work remains; an invalid or failing
    /// draft keeps the dialog open with a visible error.
    fn exit_confirm_save(&mut self) -> Result<(), String> {
        if self.sheet_editor_page.is_dirty() && self.sheet_editor_page.can_save() {
            // Queue an explicit save for the draft, then flush it.
            let _ = self.sheet_editor_page.request_save();
        }
        self.flush_persistence()?;
        if self.has_unsaved_manual_draft() {
            return Err(
                "Some changes could not be saved. Fix the highlighted fields or choose Discard."
                    .to_owned(),
            );
        }
        Ok(())
    }

    /// "Retry": re-run the flush without queueing a new editor save (useful
    /// when an I/O failure was fixed externally). Returns Ok only when no
    /// unsaved work remains, in which case the close may proceed.
    fn exit_retry(&mut self) -> Result<(), String> {
        self.flush_persistence()?;
        if self.has_unsaved_manual_draft() {
            return Err(
                "Some changes still could not be saved. Fix the highlighted fields, retry again, or choose Discard."
                    .to_owned(),
            );
        }
        Ok(())
    }

    /// "Discard & Close": abandon unsaved work and allow the close. `on_exit`
    /// checks `exit_discard` and performs no further saving.
    fn exit_confirm_discard(&mut self) {
        self.exit_discard = true;
        self.exit_dialog_open = false;
        self.exit_allow_close = true;
    }

    /// "Cancel": keep the window open and dismiss the dialog.
    fn exit_cancel(&mut self) {
        self.exit_dialog_open = false;
    }

    fn show_exit_dialog(&mut self, ctx: &Context) {
        if !self.exit_dialog_open {
            return;
        }
        let mut action = ExitAction::None;
        let colors = context_palette(ctx);
        let _ = Window::new(RichText::new("Unsaved changes").strong())
            .id(Id::unique("studio_exit_dialog"))
            .anchor(Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .movable(false)
            .show(ctx, |ui| {
                ui.label("There are unsaved changes, or a save is currently failing.");
                ui.label("Choose how to proceed before this window closes.");
                ui.add_space(16.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Cancel").clicked() {
                        action = ExitAction::Cancel;
                    }
                    if ui
                        .button(RichText::new("Discard & Close").color(colors.error))
                        .clicked()
                    {
                        action = ExitAction::Discard;
                    }
                    if ui.button("Retry").clicked() {
                        action = ExitAction::Retry;
                    }
                    if ui.button("Save & Close").clicked() {
                        action = ExitAction::Save;
                    }
                });
            });
        match action {
            ExitAction::None => {}
            ExitAction::Cancel => self.exit_cancel(),
            ExitAction::Discard => {
                self.exit_confirm_discard();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ExitAction::Retry => match self.exit_retry() {
                Ok(()) => {
                    self.exit_dialog_open = false;
                    self.exit_allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Err(error) => {
                    // Keep the dialog open so the user can retry again, save,
                    // cancel, or discard.
                    self.notifications
                        .error(format!("Could not save before closing: {error}"));
                }
            },
            ExitAction::Save => match self.exit_confirm_save() {
                Ok(()) => {
                    self.exit_dialog_open = false;
                    self.exit_allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Err(error) => {
                    // Keep the dialog open so the user can retry or discard.
                    self.notifications
                        .error(format!("Could not save before closing: {error}"));
                }
            },
        }
    }
}

/// The user's choice in the unsaved-changes exit dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExitAction {
    None,
    Save,
    Retry,
    Discard,
    Cancel,
}

/// Result of handling one queued sheet-library request.
enum SheetRequestOutcome {
    /// The request was fully handled this pass.
    Handled,
    /// The request must be retried on a later pass; it is returned so the
    /// caller can restore it to the front of the queue in FIFO order.
    Deferred(SheetLibraryRequest),
}

enum ZoneOperation {
    Save(ZoneRecord),
    Delete(String),
}

fn sheet_content_equal(left: &SheetRecord, right: &SheetRecord) -> bool {
    let mut left = left.clone();
    let right = right.clone();
    left.updated_at = right.updated_at;
    left == right
}

/// Outcome of the optimistic-concurrency guard shared by the list flush
/// (`save_sheets`), the editor preflush
/// (`flush_workspace_sheet_before_editor_save`), and the editor write
/// (`persist_editor_save`). Every writer must evaluate this guard against a
/// checked disk read before writing, so no path can overwrite an external
/// edit, recreate an external deletion, or clobber corrupt bytes.
enum SheetWriteGuard {
    /// Disk already holds the local content; reconcile without writing.
    Reconcile(SheetRecord),
    /// A baseline record was deleted externally and the local record is
    /// unchanged; the deletion can be adopted.
    AdoptDeletion,
    /// Disk changed externally and the local record is unchanged; the
    /// external snapshot can be adopted.
    AdoptExternal(SheetRecord),
    /// The baseline record was deleted externally while local changes exist.
    ConflictDeleted,
    /// The disk record changed externally while local changes exist.
    ConflictChanged,
    /// No conflict detected; the local record may be written.
    Proceed,
}

/// Evaluate the shared optimistic-concurrency guard. `on_disk` must come from
/// `get_checked` (callers handle its `Err` as a visible corruption error
/// before calling this). The order mirrors the original list-flush semantics:
/// an exact disk match reconciles first, then a present baseline detects
/// external deletions/edits, and a missing baseline means a genuinely new
/// record that remains saveable.
fn evaluate_sheet_write_guard(
    baseline: Option<&SheetRecord>,
    on_disk: &Option<SheetRecord>,
    local: &SheetRecord,
) -> SheetWriteGuard {
    if let Some(disk) = on_disk
        && sheet_content_equal(disk, local)
    {
        return SheetWriteGuard::Reconcile(disk.clone());
    }
    let Some(base) = baseline else {
        return SheetWriteGuard::Proceed;
    };
    let local_changed = !sheet_content_equal(base, local);
    let Some(disk) = on_disk else {
        return if local_changed {
            SheetWriteGuard::ConflictDeleted
        } else {
            SheetWriteGuard::AdoptDeletion
        };
    };
    if !sheet_content_equal(base, disk) {
        return if local_changed {
            SheetWriteGuard::ConflictChanged
        } else {
            SheetWriteGuard::AdoptExternal(disk.clone())
        };
    }
    SheetWriteGuard::Proceed
}

fn team_content_equal(left: &TeamRecord, right: &TeamRecord) -> bool {
    let mut left = left.clone().normalized();
    let right = right.clone().normalized();
    left.updated_at = right.updated_at;
    left == right
}

fn trainer_content_equal(left: &TrainerRecord, right: &TrainerRecord) -> bool {
    let mut left = left.clone().normalized();
    let right = right.clone().normalized();
    left.updated_at = right.updated_at;
    left == right
}

fn trainer_records_equal(left: &[TrainerRecord], right: &[TrainerRecord]) -> bool {
    left.len() == right.len()
        && left.iter().all(|record| {
            right
                .iter()
                .find(|candidate| candidate.id == record.id)
                .is_some_and(|candidate| trainer_content_equal(candidate, record))
        })
}

fn sheet_records_equal(left: &[SheetRecord], right: &[SheetRecord]) -> bool {
    left.len() == right.len()
        && left.iter().all(|record| {
            right
                .iter()
                .find(|candidate| candidate.id == record.id)
                .is_some_and(|candidate| candidate == record)
        })
}

fn team_records_equal(left: &[TeamRecord], right: &[TeamRecord]) -> bool {
    left.len() == right.len()
        && left.iter().all(|record| {
            right
                .iter()
                .find(|candidate| candidate.id == record.id)
                .is_some_and(|candidate| {
                    candidate.clone().normalized() == record.clone().normalized()
                })
        })
}

fn zone_map(zones: &[ZoneRecord]) -> BTreeMap<String, ZoneRecord> {
    zones
        .iter()
        .map(|zone| (zone.id.clone(), zone.clone()))
        .collect()
}

fn zone_collection_dirty(current: &[ZoneRecord], baseline: &BTreeMap<String, ZoneRecord>) -> bool {
    current.len() != baseline.len()
        || current.iter().any(|zone| {
            baseline
                .get(&zone.id)
                .is_none_or(|original| !zone_content_equal(original, zone))
        })
}

/// Content comparison deliberately excludes UpdatedAt. Page editors advance
/// that field when they mutate a record; a mutable borrow which changes no
/// content must not cause an otherwise untouched file to be rewritten.
fn zone_content_equal(left: &ZoneRecord, right: &ZoneRecord) -> bool {
    left.id == right.id
        && left.name == right.name
        && left.zone_name == right.zone_name
        && left.sections == right.sections
        && left.folder == right.folder
        && left.created_at == right.created_at
}

fn species_names_equal(left: &str, right: &str) -> bool {
    left.trim().to_lowercase() == right.trim().to_lowercase()
}

fn section_key(page: PageId) -> Option<&'static str> {
    match page {
        PageId::Sheets => Some("sheets"),
        PageId::Teams => Some("teams"),
        PageId::Shops => Some("shops"),
        PageId::Trainers => Some("trainers"),
        PageId::Tools => Some("tools"),
        _ => None,
    }
}

fn tab_for_section_view(page: PageId, view: &str) -> Option<TabId> {
    match (page, view) {
        (PageId::Sheets, "list") => Some(TabId::List),
        (PageId::Sheets, "database") => Some(TabId::Database),
        (PageId::Teams, "manager") => Some(TabId::Manager),
        (PageId::Teams, "card") => Some(TabId::Card),
        (PageId::Shops, "view") => Some(TabId::View),
        (PageId::Shops, "edit") => Some(TabId::Edit),
        (PageId::Trainers, "view") => Some(TabId::View),
        (PageId::Trainers, "edit") => Some(TabId::Edit),
        (PageId::Tools, "dice") => Some(TabId::Dice),
        (PageId::Tools, "types") => Some(TabId::TypeChart),
        (PageId::Tools, "analyzer") => Some(TabId::Analyzer),
        (PageId::Tools, "whiteboard") => Some(TabId::Whiteboard),
        _ => None,
    }
}

fn section_view_for_tab(tab: TabId) -> &'static str {
    match tab {
        TabId::List => "list",
        TabId::Database => "database",
        TabId::Dice => "dice",
        TabId::TypeChart => "types",
        TabId::Analyzer => "analyzer",
        TabId::Whiteboard => "whiteboard",
        TabId::Manager => "manager",
        TabId::Card => "card",
        TabId::View => "view",
        TabId::Edit => "edit",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StartupAction {
    None,
    Retry,
    ChooseFolder,
    ChooseFiles,
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NavigationDisplay {
    Full,
    Rail,
}

fn data_seed_notice(services: &AppServices) -> Option<String> {
    if services.seed_report().is_empty() {
        return None;
    }
    let mut what = services.seeded_files().to_vec();
    if services.seeded_images() > 0 {
        what.push(format!(
            "{} sprite{}",
            services.seeded_images(),
            if services.seeded_images() == 1 {
                ""
            } else {
                "s"
            }
        ));
    }
    let verb = if services.data_updated() {
        "updated to the version shipped with the application"
    } else {
        "set up"
    };
    Some(format!(
        "Game data {verb} in {} ({}).",
        services.data_dir().display(),
        what.join(", ")
    ))
}

impl eframe::App for StudioApp {
    fn logic(&mut self, _ctx: &Context, _frame: &mut eframe::Frame) {
        let _ = self.process_page_requests();
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.sync_omarchy_theme(ui.ctx(), Instant::now());

        // Intercept a native close before anything else so unsaved work is
        // never lost silently; a clean state closes without interruption.
        self.handle_close_request(ui.ctx());

        // `default()` remains service-free and useful for shell unit tests.
        // Real startup goes through `new`/`apply_initialization`, so every
        // failure has explicit error state and can never fall through here.
        if self.startup_error.is_some() {
            self.show_startup_panel(ui);
            return;
        }

        let width = ui.available_width();
        let mode = LayoutMode::for_width(width);
        if self.last_layout != Some(mode) {
            self.navigation.close_overlays();
            self.last_layout = Some(mode);
        }

        self.show_shell(ui, mode);
        // Catch edits made by this frame before drawing notifications. Dirty
        // flags/snapshots make the repeated logic pass inexpensive and avoid
        // unchanged settings writes.
        let _ = self.process_page_requests();
        self.show_navigation_overlay(ui.ctx(), mode);
        self.show_common_overlays(ui.ctx());
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Best-effort fallback flush. After an explicit "Discard & Close" the
        // user chose to abandon unsaved work, so nothing may be saved here.
        if self.exit_discard {
            return;
        }
        if let Err(error) = self.flush_persistence() {
            eprintln!("FAILED: could not flush all persistent state on exit: {error}");
        }
    }
}

/// Return the shell breakpoints as a compact description for diagnostics.
pub const fn responsive_thresholds() -> (f32, f32, f32) {
    (NARROW_WIDTH, MEDIUM_WIDTH, SIDEBAR_WIDTH)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, SystemTime};

    use chrono::DateTime;
    use pokemon_rpg_studio_core::models::{
        AbilitySortKey, BoardItem, BoardItemKind, MoveSortKey, SheetPlayState, SheetSortKey,
        SheetState, Shop, ShopBook, ShopItem, TeamSlot, Whiteboard, WikiItem, ZoneSections,
    };
    use pokemon_rpg_studio_core::rules::CardRollSettings;
    use pokemon_rpg_studio_core::storage::{
        AppPaths, ItemWikiStore, ShopStore, UserLibrary, WhiteboardStore,
    };

    use super::*;

    fn explicit_paths(temp: &tempfile::TempDir) -> (AppPaths, PathBuf, PathBuf) {
        let root = temp.path().join("user");
        let data = temp.path().join("data");
        let images = temp.path().join("images");
        let paths = AppPaths::with_overrides(&root, Some(data.clone()), Some(images.clone()))
            .expect("explicit paths");
        (paths, data, images)
    }

    fn write_data(data: &Path, pokemon: &str) {
        fs::create_dir_all(data).unwrap();
        fs::write(data.join("pokemon.json"), pokemon).unwrap();
        fs::write(data.join("moves.json"), r#"[{"name":"Tackle"}]"#).unwrap();
        fs::write(data.join("abilities.json"), r#"[{"name":"Run Away"}]"#).unwrap();
    }

    fn initialized_app(
        temp: &tempfile::TempDir,
        pokemon: &str,
    ) -> (StudioApp, AppPaths, PathBuf, PathBuf) {
        let (paths, data, images) = explicit_paths(temp);
        write_data(&data, pokemon);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let app = StudioApp::from_services(&Context::default(), services);
        (app, paths, data, images)
    }

    fn initialized_app_with_defaults(
        temp: &tempfile::TempDir,
        pokemon: &str,
        defaults: &Path,
    ) -> (StudioApp, AppPaths, PathBuf, PathBuf) {
        let (paths, data, images) = explicit_paths(temp);
        write_data(&data, pokemon);
        let services = AppServices::initialize_with(paths.clone(), [defaults]).unwrap();
        let app = StudioApp::from_services(&Context::default(), services);
        (app, paths, data, images)
    }

    fn write_test_png(path: &Path, red: u8) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        image::RgbaImage::from_pixel(2, 2, image::Rgba([red, 20, 30, 255]))
            .save(path)
            .unwrap();
    }

    fn reloaded_app(paths: &AppPaths) -> StudioApp {
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        StudioApp::from_services(&Context::default(), services)
    }

    fn test_zone(id: &str, name: &str, folder: &str) -> ZoneRecord {
        let timestamp = DateTime::from_timestamp(1_600_000_000, 0).unwrap();
        ZoneRecord {
            id: id.to_owned(),
            name: name.to_owned(),
            zone_name: None,
            sections: ZoneSections::default(),
            folder: folder.to_owned(),
            created_at: timestamp,
            updated_at: timestamp,
        }
    }

    fn test_sheet(id: &str, nickname: &str) -> SheetRecord {
        let timestamp = DateTime::from_timestamp(1_600_000_000, 0).unwrap();
        SheetRecord {
            id: id.to_owned(),
            nickname: nickname.to_owned(),
            pokemon_name: "Pikachu".to_owned(),
            state: SheetState {
                chosen_pokemon: "Pikachu".to_owned(),
                ..SheetState::default()
            },
            folder: "Folder".to_owned(),
            created_at: timestamp,
            updated_at: timestamp,
            ..SheetRecord::default()
        }
    }

    fn test_team(id: &str, name: &str) -> TeamRecord {
        let timestamp = DateTime::from_timestamp(1_600_000_000, 0).unwrap();
        TeamRecord {
            id: id.to_owned(),
            name: name.to_owned(),
            created_at: timestamp,
            updated_at: timestamp,
            ..TeamRecord::default()
        }
    }

    fn insert_sheet(paths: &AppPaths, sheet: &mut SheetRecord) {
        UserLibrary::new(paths)
            .unwrap()
            .sheets
            .save_without_touch(sheet)
            .unwrap();
    }

    fn insert_team(paths: &AppPaths, team: &mut TeamRecord) {
        UserLibrary::new(paths)
            .unwrap()
            .teams
            .save_without_touch(team)
            .unwrap();
    }

    fn sheet_file(paths: &AppPaths, id: &str) -> PathBuf {
        paths.sheets().join(format!("{id}.json"))
    }

    fn team_file(paths: &AppPaths, id: &str) -> PathBuf {
        paths.teams().join(format!("{id}.json"))
    }

    fn test_shop_item(name: &str) -> ShopItem {
        ShopItem {
            name: name.to_owned(),
            quantity: 3,
            price: "12.50".parse().unwrap(),
            effect: "Test effect".to_owned(),
            ..ShopItem::default()
        }
    }

    fn insert_zone(paths: &AppPaths, zone: &mut ZoneRecord) {
        UserLibrary::new(paths)
            .unwrap()
            .zones
            .save_without_touch(zone)
            .unwrap();
    }

    fn zone_file(paths: &AppPaths, id: &str) -> PathBuf {
        paths.zones().join(format!("{id}.json"))
    }

    fn modified(path: &Path) -> SystemTime {
        fs::metadata(path).unwrap().modified().unwrap()
    }

    #[test]
    fn app_owns_independent_navigation_and_services() {
        let first = StudioApp::default();
        let second = StudioApp::default();
        assert_eq!(
            first.navigation.selected_page(),
            second.navigation.selected_page()
        );
        assert!(first.image_cache.is_empty());
        assert!(second.image_cache.is_empty());
        assert!(!first.is_ready());
        assert!(first.services().is_none());
        assert!(first.startup_error().is_none());
        assert!(first.startup_status().is_empty());
        assert!(std::rc::Rc::ptr_eq(
            &first.shop_workspace(),
            &first.shop_editor_page.workspace()
        ));
        assert!(!std::rc::Rc::ptr_eq(
            &first.shop_workspace(),
            &second.shop_workspace()
        ));
        assert_eq!(responsive_thresholds(), (600.0, 900.0, 220.0));
    }

    #[test]
    fn successful_initialization_owns_services_and_applies_the_loaded_theme() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        fs::write(paths.settings_file(), r#"{"Theme":"Light"}"#).unwrap();
        let services = AppServices::initialize_with(paths, Vec::<PathBuf>::new()).unwrap();
        let ctx = Context::default();

        let app = StudioApp::with_initialization(&ctx, Ok(services));
        assert!(app.is_ready());
        assert!(app.startup_error().is_none());
        assert_eq!(app.theme_mode, ThemeMode::Light);
        assert_eq!(
            app.applied_theme.map(|theme| theme.mode),
            Some(ThemeMode::Light)
        );
        assert_eq!(app.services().unwrap().data().pokemon().len(), 1);
        assert_eq!(app.services().unwrap().settings().theme, "Light");
    }

    #[test]
    fn initial_injection_restores_every_owned_page_without_rewriting_settings() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, images) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"},{"name":"Eevee"}]"#);

        let mut settings = AppSettings {
            theme: "Light".to_owned(),
            cards: CardRollSettings {
                normal1: 7,
                dexnav: 12,
                ..CardRollSettings::default()
            },
            shiny_number: 9,
            shiny_dexnav: 14,
            move_sort: MoveSortKey::DamageBase,
            move_sort_descending: true,
            ability_sort: AbilitySortKey::Holders,
            ability_sort_descending: true,
            zone_folders: vec!["Region/Empty".to_owned()],
            zone_folder_filter: Some("Region/Forest".to_owned()),
            ..AppSettings::default()
        };
        settings
            .section_views
            .insert("sheets".to_owned(), "database".to_owned());
        settings
            .section_views
            .insert("shops".to_owned(), "edit".to_owned());
        settings
            .section_views
            .insert("tools".to_owned(), "whiteboard".to_owned());
        settings.save(paths.settings_file()).unwrap();

        let shop_book = ShopBook {
            shops: vec![Shop {
                id: "market".to_owned(),
                name: "Market".to_owned(),
                items: vec![test_shop_item("Potion")],
            }],
            ..ShopBook::default()
        };
        ShopStore::new(paths.shops()).save(&shop_book).unwrap();

        let zone_id = uuid::Uuid::new_v4().hyphenated().to_string();
        let mut zone = test_zone(&zone_id, "Forest", "Region/Forest");
        insert_zone(&paths, &mut zone);
        let mut board = Whiteboard::default().normalized();
        board.grid_size = 17.0;
        WhiteboardStore::new(paths.whiteboard())
            .save(&board)
            .unwrap();
        fs::create_dir_all(&images).unwrap();
        image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255]))
            .save(images.join("pikachu.png"))
            .unwrap();

        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);
        assert_eq!(app.pokedex_page.data().pokemon().len(), 2);
        assert_eq!(app.moves_page.data().pokemon().len(), 2);
        assert_eq!(app.abilities_page.data().pokemon().len(), 2);
        assert_eq!(app.type_chart_page.data().pokemon().len(), 2);
        assert_eq!(app.analyzer_page.data().pokemon().len(), 2);
        assert_eq!(app.moves_page.sort_key(), MoveSortKey::DamageBase);
        assert!(app.moves_page.sort_descending());
        assert_eq!(app.abilities_page.sort_key(), AbilitySortKey::Holders);
        assert!(app.abilities_page.sort_descending());
        assert_eq!(app.dice_page.card_settings().normal1, 7);
        assert_eq!(app.dice_page.card_settings().dexnav, 12);
        assert_eq!(app.dice_page.shiny_number(), 9);
        assert_eq!(app.dice_page.shiny_dexnav(), 14);
        assert_eq!(app.encounters_page.zones(), &[zone]);
        assert_eq!(
            app.encounters_page.folder_filter_setting(),
            Some("Region/Forest")
        );
        assert!(
            app.encounters_page
                .folder_options()
                .contains(&"Region/Empty".to_owned())
        );
        assert_eq!(app.whiteboard_page.board().grid_size, 17.0);
        assert!(!app.whiteboard_page.is_dirty());
        assert_eq!(app.shop_workspace().borrow().book(), &shop_book);
        assert!(!app.shop_workspace().borrow().is_dirty());
        assert_eq!(
            app.shop_workspace().borrow().selected_shop_id(),
            Some("market")
        );
        assert_eq!(
            app.shop_workspace().borrow().picture_root(),
            Some(paths.shops().join("images").as_path())
        );
        assert!(std::rc::Rc::ptr_eq(
            &app.shop_workspace(),
            &app.shop_editor_page.workspace()
        ));
        assert_eq!(
            app.navigation.selected_tab(PageId::Shops),
            Some(TabId::Edit)
        );
        assert_eq!(
            app.whiteboard_page.pokemon_names(),
            &["Eevee".to_owned(), "Pikachu".to_owned()]
        );
        assert_eq!(
            app.navigation.selected_tab(PageId::Sheets),
            Some(TabId::Database)
        );
        assert_eq!(
            app.navigation.selected_tab(PageId::Tools),
            Some(TabId::Whiteboard)
        );
        assert!(
            app.pokedex_page
                .resolve_species_sprite("Pikachu", false)
                .is_some()
        );
        assert!(
            app.whiteboard_page
                .resolve_pokemon_sprite("Pikachu")
                .is_some()
        );
        assert_eq!(
            app.whiteboard_page.image_directory(),
            Some(paths.whiteboard().join("images").as_path())
        );
        assert!(std::sync::Arc::ptr_eq(
            &app.services().unwrap().shared_images(),
            &app.pokedex_page.shared_image_resolver().unwrap()
        ));

        let settings_modified = modified(&paths.settings_file());
        let settings_bytes = fs::read(paths.settings_file()).unwrap();
        let shops_file = paths.shops().join("shops.json");
        let shops_modified = modified(&shops_file);
        let shops_bytes = fs::read(&shops_file).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        app.process_page_requests().unwrap();
        app.process_page_requests().unwrap();
        assert_eq!(modified(&paths.settings_file()), settings_modified);
        assert_eq!(fs::read(paths.settings_file()).unwrap(), settings_bytes);
        assert_eq!(modified(&shops_file), shops_modified);
        assert_eq!(fs::read(shops_file).unwrap(), shops_bytes);
    }

    #[test]
    fn settings_round_trip_saves_only_actual_changes_and_restores_pages() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        app.dice_page.set_card_settings(CardRollSettings {
            normal1: 5,
            normal2: 35,
            shiny1: 25,
            platine1: 95,
            dexnav: 18,
            ..CardRollSettings::default()
        });
        app.dice_page.set_shiny_number(11);
        app.dice_page.set_shiny_dexnav(21);
        app.moves_page.set_sort_state(MoveSortKey::Learners, true);
        app.abilities_page
            .set_sort_state(AbilitySortKey::Frequency, true);
        app.encounters_page
            .restore_folder_filter(Some("Region/Empty"));
        app.navigation.select_tab(PageId::Sheets, TabId::Database);
        app.navigation.select_tab(PageId::Shops, TabId::Edit);
        app.navigation.select_tab(PageId::Tools, TabId::Analyzer);
        app.set_theme_mode(&Context::default(), ThemeMode::Light);

        app.process_page_requests().unwrap();
        let saved = AppSettings::load(paths.settings_file());
        assert_eq!(saved.theme, "Light");
        assert_eq!(saved.cards.normal1, 5);
        assert_eq!(saved.cards.normal2, 35);
        assert_eq!(saved.cards.shiny1, 25);
        assert_eq!(saved.cards.platine1, 95);
        assert_eq!(saved.cards.dexnav, 18);
        assert_eq!(saved.shiny_number, 11);
        assert_eq!(saved.shiny_dexnav, 21);
        assert_eq!(saved.move_sort, MoveSortKey::Learners);
        assert!(saved.move_sort_descending);
        assert_eq!(saved.ability_sort, AbilitySortKey::Frequency);
        assert!(saved.ability_sort_descending);
        assert_eq!(saved.zone_folder_filter.as_deref(), Some("Region/Empty"));
        assert_eq!(
            saved.section_views.get("sheets").map(String::as_str),
            Some("database")
        );
        assert_eq!(
            saved.section_views.get("shops").map(String::as_str),
            Some("edit")
        );
        assert_eq!(
            saved.section_views.get("tools").map(String::as_str),
            Some("analyzer")
        );

        let settings_modified = modified(&paths.settings_file());
        std::thread::sleep(Duration::from_millis(30));
        app.process_page_requests().unwrap();
        assert_eq!(modified(&paths.settings_file()), settings_modified);

        let restored = reloaded_app(&paths);
        assert_eq!(restored.theme_mode, ThemeMode::Light);
        assert_eq!(restored.dice_page.card_settings(), &saved.cards);
        assert_eq!(restored.dice_page.shiny_number(), 11);
        assert_eq!(restored.dice_page.shiny_dexnav(), 21);
        assert_eq!(
            restored.moves_page.sort_state(),
            (MoveSortKey::Learners, true)
        );
        assert_eq!(
            restored.abilities_page.sort_state(),
            (AbilitySortKey::Frequency, true)
        );
        assert_eq!(
            restored.encounters_page.folder_filter_setting(),
            Some("Region/Empty")
        );
        assert_eq!(
            restored.navigation.selected_tab(PageId::Sheets),
            Some(TabId::Database)
        );
        assert_eq!(
            restored.navigation.selected_tab(PageId::Shops),
            Some(TabId::Edit)
        );
        assert_eq!(
            restored.navigation.selected_tab(PageId::Tools),
            Some(TabId::Analyzer)
        );
    }

    #[test]
    fn shop_edit_save_reload_updates_services_and_preserves_selection() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        let (_first_id, second_id) = {
            let shared = app.shop_workspace();
            let mut workspace = shared.borrow_mut();
            let first = workspace.create_shop("First");
            let first_id = workspace.shops()[first].id.clone();
            let second = workspace.create_shop("Second");
            let second_id = workspace.shops()[second].id.clone();
            workspace
                .add_item(&second_id, test_shop_item("Potion"))
                .unwrap();
            (first_id, second_id)
        };
        assert_eq!(
            app.shop_workspace().borrow().selected_shop_id(),
            Some(second_id.as_str())
        );
        assert!(app.shop_workspace().borrow().is_dirty());

        app.flush_persistence().unwrap();
        let expected = {
            let shared = app.shop_workspace();
            let workspace = shared.borrow();
            assert!(!workspace.is_dirty());
            workspace.book().clone()
        };
        assert_eq!(app.services().unwrap().shop_book(), &expected);
        let native: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(paths.shops().join("shops.json")).unwrap())
                .unwrap();
        assert_eq!(native["Version"], 2);
        assert!(native.get("Format").is_none());
        assert!(native["Shops"].is_array());

        {
            let shared = app.shop_workspace();
            shared
                .borrow_mut()
                .rename_shop(&second_id, "Updated second")
                .unwrap();
        }
        app.flush_persistence().unwrap();
        let expected = app.shop_workspace().borrow().book().clone();
        app.reload_game_data().unwrap();
        assert_eq!(app.shop_workspace().borrow().book(), &expected);
        assert_eq!(
            app.shop_workspace().borrow().selected_shop_id(),
            Some(second_id.as_str())
        );
        assert!(!app.shop_workspace().borrow().is_dirty());

        let restored = reloaded_app(&paths);
        assert_eq!(restored.shop_workspace().borrow().book(), &expected);
        assert!(!restored.shop_workspace().borrow().is_dirty());
    }

    #[test]
    fn picked_picture_save_cleanup_accounts_for_duplicate_references() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        let source = temp.path().join("picked.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 3, 5, 255]))
            .save(&source)
            .unwrap();
        let expected_bytes = fs::read(&source).unwrap();
        let (original_id, duplicate_id, picture, stored) = {
            let shared = app.shop_workspace();
            let mut workspace = shared.borrow_mut();
            let index = workspace.create_shop("Mart");
            let original_id = workspace.shops()[index].id.clone();
            workspace
                .add_item(&original_id, test_shop_item("Ball"))
                .unwrap();
            let picture = workspace
                .set_item_picture_from_file(&original_id, 0, &source)
                .unwrap();
            let duplicate = workspace.duplicate_selected_shop().unwrap();
            let duplicate_id = workspace.shops()[duplicate].id.clone();
            assert_eq!(
                workspace.shops()[0].items[0].picture,
                workspace.shops()[1].items[0].picture
            );
            let stored = workspace.resolve_picture_path(Some(&picture)).unwrap();
            (original_id, duplicate_id, picture, stored)
        };
        assert_eq!(fs::read(&stored).unwrap(), expected_bytes);
        let unused = paths.shops().join("images/unused.png");
        fs::write(&unused, [9]).unwrap();

        app.flush_persistence().unwrap();
        assert!(!unused.exists());
        assert!(stored.is_file());
        assert_eq!(
            app.services()
                .unwrap()
                .shop_book()
                .all_items()
                .filter(|item| item.picture.as_deref() == Some(picture.as_str()))
                .count(),
            2
        );

        {
            let shared = app.shop_workspace();
            shared.borrow_mut().delete_shop(&original_id).unwrap();
        }
        app.flush_persistence().unwrap();
        assert!(stored.is_file(), "the duplicate still references the image");
        {
            let shared = app.shop_workspace();
            shared.borrow_mut().delete_shop(&duplicate_id).unwrap();
        }
        app.flush_persistence().unwrap();
        assert!(!stored.exists(), "the final reference was removed");
    }

    #[test]
    fn failed_shop_save_retains_dirty_book_and_service_snapshot_then_retries() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        let previous_service_book = app.services().unwrap().shop_book().clone();
        let (shop_id, expected) = {
            let shared = app.shop_workspace();
            let mut workspace = shared.borrow_mut();
            let index = workspace.create_shop("Unsaved");
            let shop_id = workspace.shops()[index].id.clone();
            workspace
                .add_item(&shop_id, test_shop_item("Potion"))
                .unwrap();
            (shop_id, workspace.book().clone())
        };
        let shops_file = paths.shops().join("shops.json");
        fs::create_dir_all(paths.shops()).unwrap();
        fs::create_dir(&shops_file).unwrap();
        app.set_theme_mode(&Context::default(), ThemeMode::Light);

        let error = app.flush_persistence().unwrap_err();
        assert!(error.contains("Could not save shops"), "{error}");
        assert!(app.shop_workspace().borrow().is_dirty());
        assert_eq!(app.shop_workspace().borrow().book(), &expected);
        assert_eq!(
            app.shop_workspace().borrow().selected_shop_id(),
            Some(shop_id.as_str())
        );
        assert_eq!(app.services().unwrap().shop_book(), &previous_service_book);
        assert_eq!(
            AppSettings::load(paths.settings_file()).theme,
            "Light",
            "a shop error does not short-circuit the aggregated settings flush"
        );

        fs::remove_dir(&shops_file).unwrap();
        app.flush_persistence().unwrap();
        assert!(!app.shop_workspace().borrow().is_dirty());
        assert_eq!(app.services().unwrap().shop_book(), &expected);
        assert_eq!(ShopStore::new(paths.shops()).load(), expected);
    }

    #[test]
    fn exit_flushes_dirty_shops_and_the_shops_section_view() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        {
            let shared = app.shop_workspace();
            let mut workspace = shared.borrow_mut();
            let index = workspace.create_shop("Exit mart");
            let shop_id = workspace.shops()[index].id.clone();
            workspace
                .add_item(&shop_id, test_shop_item("Potion"))
                .unwrap();
        }
        app.navigation.select_tab(PageId::Shops, TabId::Edit);

        <StudioApp as eframe::App>::on_exit(&mut app, None);

        assert!(!app.shop_workspace().borrow().is_dirty());
        assert_eq!(
            ShopStore::new(paths.shops()).load().shops[0].name,
            "Exit mart"
        );
        assert_eq!(
            AppSettings::load(paths.settings_file())
                .section_views
                .get("shops")
                .map(String::as_str),
            Some("edit")
        );
    }

    #[test]
    fn zone_create_edit_delete_and_reload_preserve_ids_and_untouched_files() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let first_id = uuid::Uuid::new_v4().hyphenated().to_string();
        let second_id = uuid::Uuid::new_v4().hyphenated().to_string();
        let mut first = test_zone(&first_id, "Forest", "Region/Forest");
        let mut second = test_zone(&second_id, "Cave", "Region/Cave");
        insert_zone(&paths, &mut first);
        insert_zone(&paths, &mut second);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);
        let first_file = zone_file(&paths, &first_id);
        let second_file = zone_file(&paths, &second_id);
        let first_original_bytes = fs::read(&first_file).unwrap();
        let second_original_bytes = fs::read(&second_file).unwrap();

        let created_id = app
            .encounters_page
            .create_zone("River", "Region/River")
            .unwrap();
        app.flush_persistence().unwrap();
        let created_file = zone_file(&paths, &created_id);
        assert!(created_file.is_file());
        assert_eq!(fs::read(&first_file).unwrap(), first_original_bytes);
        assert_eq!(fs::read(&second_file).unwrap(), second_original_bytes);
        let created_bytes = fs::read(&created_file).unwrap();
        assert!(!app.encounters_page.is_dirty());
        assert!(
            AppSettings::load(paths.settings_file())
                .zone_folders
                .contains(&"Region/River".to_owned())
        );

        app.encounters_page.select_zone(&first_id);
        app.encounters_page
            .rename_selected_zone("Deep Forest")
            .unwrap();
        app.flush_persistence().unwrap();
        let first_saved = UserLibrary::new(&paths)
            .unwrap()
            .zones
            .get(&first_id)
            .unwrap()
            .unwrap();
        assert_eq!(first_saved.id, first_id);
        assert_eq!(first_saved.name, "Deep Forest");
        assert!(first_saved.updated_at > first.updated_at);
        assert_eq!(fs::read(&second_file).unwrap(), second_original_bytes);
        assert_eq!(fs::read(&created_file).unwrap(), created_bytes);
        let first_edited_bytes = fs::read(&first_file).unwrap();

        app.encounters_page.select_zone(&second_id);
        app.encounters_page.delete_selected_zone().unwrap();
        app.flush_persistence().unwrap();
        assert!(!second_file.exists());
        assert_eq!(fs::read(&first_file).unwrap(), first_edited_bytes);
        assert_eq!(fs::read(&created_file).unwrap(), created_bytes);

        app.reload_game_data().unwrap();
        let remaining = app
            .encounters_page
            .zones()
            .iter()
            .map(|zone| zone.id.as_str())
            .collect::<BTreeSet<_>>();
        assert_eq!(
            remaining,
            BTreeSet::from([first_id.as_str(), created_id.as_str()])
        );
        assert!(!app.encounters_page.is_dirty());
        assert_eq!(fs::read(&first_file).unwrap(), first_edited_bytes);
        assert_eq!(fs::read(&created_file).unwrap(), created_bytes);
    }

    #[test]
    fn whiteboard_round_trip_updates_services_and_preserves_undo_history() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        app.whiteboard_page.add_item(
            0,
            BoardItem {
                kind: BoardItemKind::Text,
                text: Some("Persistent note".to_owned()),
                ..BoardItem::default()
            },
        );
        let source = temp.path().join("source.png");
        image::RgbaImage::from_pixel(2, 3, image::Rgba([4, 5, 6, 255]))
            .save(&source)
            .unwrap();
        app.whiteboard_page.import_image_path(&source).unwrap();
        let stored_name = app
            .whiteboard_page
            .board()
            .all_items()
            .find_map(|item| item.image_file.clone())
            .unwrap();
        let stored_image = paths.whiteboard().join("images").join(&stored_name);
        assert!(stored_image.is_file());
        assert!(app.whiteboard_page.is_dirty());
        assert!(app.whiteboard_page.can_undo());

        app.flush_persistence().unwrap();
        assert!(!app.whiteboard_page.is_dirty());
        assert!(app.whiteboard_page.can_undo());
        let expected = app.whiteboard_page.board().clone();
        assert_eq!(WhiteboardStore::new(paths.whiteboard()).load(), expected);
        assert_eq!(app.services().unwrap().whiteboard(), &expected);

        app.reload_game_data().unwrap();
        assert!(!app.whiteboard_page.is_dirty());
        assert!(app.whiteboard_page.can_undo());
        assert_eq!(app.whiteboard_page.board(), &expected);

        let restored = reloaded_app(&paths);
        assert_eq!(restored.whiteboard_page.board(), &expected);
        assert!(!restored.whiteboard_page.is_dirty());
        assert!(stored_image.is_file());
    }

    #[test]
    fn whiteboard_external_edit_conflict_preserves_disk_and_dirty_page() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        app.whiteboard_page.add_item(
            0,
            BoardItem {
                kind: BoardItemKind::Text,
                text: Some("Original".to_owned()),
                ..BoardItem::default()
            },
        );
        app.flush_persistence().unwrap();
        let baseline = app.services().unwrap().whiteboard().clone();

        let store = WhiteboardStore::new(paths.whiteboard());
        let mut external = baseline.clone();
        external.cells[0].items[0].text = Some("External".to_owned());
        store.save(&external).unwrap();
        let board_file = paths.whiteboard().join("board.json");
        let external_bytes = fs::read(&board_file).unwrap();

        app.whiteboard_page.add_item(
            1,
            BoardItem {
                kind: BoardItemKind::Text,
                text: Some("Local".to_owned()),
                ..BoardItem::default()
            },
        );
        let error = app.save_whiteboard().unwrap_err();
        assert!(error.contains("changed outside the app"), "{error}");
        assert_eq!(fs::read(&board_file).unwrap(), external_bytes);
        assert!(app.whiteboard_page.is_dirty());
        assert_eq!(app.services().unwrap().whiteboard(), &baseline);
        assert_ne!(app.services().unwrap().whiteboard(), &external);
    }

    #[test]
    fn pokedex_edit_saves_reloads_reinjects_and_preserves_selection_and_references() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, _, data, _) = initialized_app(
            &temp,
            r#"[
                {"name":"Pikachu","stat_hp":35},
                {"name":"Eevee","evolutions":["Pikachu"]}
            ]"#,
        );
        assert!(app.pokedex_page.set_selected_name("Pikachu"));
        assert!(app.pokedex_page.begin_edit());
        app.pokedex_page.edit_form_mut().unwrap().values.name = "Raichu".to_owned();
        let request = app.pokedex_page.apply_edit().unwrap();
        assert_eq!(request.original_name, "Pikachu");
        assert_eq!(request.name, "Raichu");
        assert_eq!(app.pokedex_page.pending_edit_requests(), 1);

        app.process_page_requests().unwrap();
        assert_eq!(app.pending_species_edit_count(), 0);
        assert_eq!(app.pokedex_page.pending_edit_requests(), 0);
        assert_eq!(app.pokedex_page.selected_name(), Some("Raichu"));
        assert!(
            app.services()
                .unwrap()
                .data()
                .find_pokemon("Raichu")
                .is_some()
        );
        assert!(app.moves_page.data().find_pokemon("Raichu").is_some());
        assert!(app.abilities_page.data().find_pokemon("Raichu").is_some());
        assert!(app.type_chart_page.data().find_pokemon("Raichu").is_some());
        assert!(app.analyzer_page.data().find_pokemon("Raichu").is_some());
        assert!(app.notifications.iter().any(|notification| {
            notification.kind == NotificationKind::Success
                && notification.message.contains("Raichu")
        }));

        let saved = GameData::load(&data).unwrap();
        assert!(saved.find_pokemon("Pikachu").is_none());
        assert_eq!(saved.find_pokemon("Raichu").unwrap().stat_hp, 35);
        assert_eq!(
            saved.find_pokemon("Eevee").unwrap().evolutions,
            &["Pikachu".to_owned()]
        );

        // A failed reload leaves both the service and all page snapshots at
        // the last good successfully saved species data.
        fs::write(data.join("pokemon.json"), "not JSON").unwrap();
        let last_good = app.services().unwrap().data().clone();
        assert!(app.reload_game_data().is_err());
        assert_eq!(
            app.services().unwrap().data().pokemon(),
            last_good.pokemon()
        );
        assert_eq!(app.pokedex_page.data().pokemon(), last_good.pokemon());
        assert_eq!(app.pokedex_page.selected_name(), Some("Raichu"));
    }

    #[test]
    fn generic_flush_reloads_and_reinjects_after_persisting_species_edits() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, _, data, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        app.pokedex_page.set_selected_name("Pikachu");
        app.pokedex_page.begin_edit();
        app.pokedex_page.edit_form_mut().unwrap().values.name = "Raichu".to_owned();
        app.pokedex_page.apply_edit().unwrap();
        assert_eq!(app.pokedex_page.pending_edit_requests(), 1);

        // Use the generic flush directly rather than the request-processing
        // path; it must still reload and reinject the persisted species.
        app.flush_persistence().unwrap();
        assert_eq!(app.pending_species_edit_count(), 0);
        assert!(
            app.pokedex_page.data().find_pokemon("Raichu").is_some(),
            "the Pokédex page snapshot must refresh after a generic flush"
        );
        assert!(
            app.pokedex_page.data().find_pokemon("Pikachu").is_none(),
            "the renamed species must not linger in the page snapshot"
        );
        assert!(app.moves_page.data().find_pokemon("Raichu").is_some());
        assert!(app.abilities_page.data().find_pokemon("Raichu").is_some());
        assert!(
            app.services()
                .unwrap()
                .data()
                .find_pokemon("Raichu")
                .is_some()
        );
        let saved = GameData::load(&data).unwrap();
        assert!(saved.find_pokemon("Raichu").is_some());
        assert!(saved.find_pokemon("Pikachu").is_none());
    }

    #[test]
    fn corrupt_library_file_never_replaces_last_good_snapshot_with_partial_read() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "KeepMe");
        insert_sheet(&paths, &mut sheet);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);
        assert_eq!(app.sheets_page.records().len(), 1);

        // Corrupt the record on disk behind the app's back, then reload.
        fs::write(sheet_file(&paths, "sheet-1"), "not JSON").unwrap();
        let error = app.reload_game_data().unwrap_err();
        assert!(
            error.contains("sheet-1") || error.contains("record file"),
            "unexpected error: {error}"
        );

        // The last-good clean snapshot must be retained, not replaced by the
        // partial read that silently skipped the corrupt file.
        assert_eq!(
            app.sheets_page.records().len(),
            1,
            "a corrupt record must not vanish from the clean snapshot"
        );
        assert_eq!(app.sheets_page.records()[0].nickname, "KeepMe");

        // Once the file is readable again, a reload succeeds and refreshes.
        let mut repaired = test_sheet("sheet-1", "KeepMe");
        insert_sheet(&paths, &mut repaired);
        app.reload_game_data().unwrap();
        assert_eq!(app.sheets_page.records().len(), 1);
    }

    #[test]
    fn navigation_requests_select_pokedex_and_hand_off_create_sheet_species() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, _, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"},{"name":"Eevee"}]"#);

        app.moves_page.request_open_pokemon("Pikachu");
        app.process_page_requests().unwrap();
        assert_eq!(app.navigation.selected_page(), PageId::Pokedex);
        assert_eq!(app.pokedex_page.selected_name(), Some("Pikachu"));
        assert_eq!(app.moves_page.take_open_pokemon_request(), None);

        app.abilities_page.request_open_pokemon("Eevee");
        app.process_page_requests().unwrap();
        assert_eq!(app.navigation.selected_page(), PageId::Pokedex);
        assert_eq!(app.pokedex_page.selected_name(), Some("Eevee"));
        assert_eq!(app.abilities_page.take_open_pokemon_request(), None);

        app.pokedex_page.request_open_species("Pikachu");
        app.process_page_requests().unwrap();
        assert_eq!(app.pokedex_page.selected_name(), Some("Pikachu"));
        assert_eq!(app.pokedex_page.pending_open_requests(), 0);

        assert!(app.pokedex_page.request_create_sheet());
        app.process_page_requests().unwrap();
        assert_eq!(app.navigation.selected_page(), PageId::SheetEditor);
        assert_eq!(
            app.pending_create_sheet_species
                .as_ref()
                .map(|species| species.name.as_str()),
            Some("Pikachu")
        );
        let handed_off = app.take_pending_create_sheet_species().unwrap();
        assert_eq!(handed_off.name, "Pikachu");
        assert!(app.pending_create_sheet_species.is_none());

        // The single public handoff slot does not discard later FIFO requests.
        app.pokedex_page.set_selected_name("Pikachu");
        app.pokedex_page.request_create_sheet();
        app.pokedex_page.set_selected_name("Eevee");
        app.pokedex_page.request_create_sheet();
        app.process_page_requests().unwrap();
        assert_eq!(
            app.pending_create_sheet_species
                .as_ref()
                .map(|species| species.name.as_str()),
            Some("Pikachu")
        );
        assert_eq!(app.pokedex_page.pending_create_requests(), 1);
        let _ = app.take_pending_create_sheet_species();
        app.process_page_requests().unwrap();
        assert_eq!(
            app.take_pending_create_sheet_species()
                .map(|species| species.name),
            Some("Eevee".to_owned())
        );
    }

    #[test]
    fn failed_species_save_is_retained_blocked_and_reported_once() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, _, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        app.pokedex_page.set_selected_name("Pikachu");
        app.pokedex_page.begin_edit();
        app.pokedex_page.edit_form_mut().unwrap().values.name = "Raichu".to_owned();
        app.pokedex_page.apply_edit().unwrap();

        // Remove the original key behind the page's back to force the core
        // save lookup to fail without relying on platform file permissions.
        let mut replacement = app
            .services()
            .unwrap()
            .data()
            .find_pokemon("Pikachu")
            .unwrap()
            .clone();
        replacement.name = "Replacement".to_owned();
        app.services_mut()
            .unwrap()
            .data_mut()
            .save_species("Pikachu", &replacement)
            .unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(error.contains("Could not save Pokédex species"));
        assert_eq!(app.pending_species_edit_count(), 1);
        assert!(app.species_edit_save_blocked());
        assert!(app.pokedex_page.error_message().is_some());
        assert!(app.notifications.iter().any(|notification| {
            notification.kind == NotificationKind::Error
                && notification.message.contains("Could not save")
        }));
        let notification_count = app.notifications.len();
        app.process_page_requests().unwrap();
        assert_eq!(app.notifications.len(), notification_count);
        assert_eq!(app.pending_species_edit_count(), 1);
    }

    #[test]
    fn service_free_default_flush_reload_and_request_pass_are_noops() {
        let mut app = StudioApp::default();
        app.flush_persistence().unwrap();
        app.reload_game_data().unwrap();
        app.process_page_requests().unwrap();
        assert!(!app.is_ready());
        assert!(app.pending_create_sheet_species.is_none());
    }

    #[test]
    fn invalid_zone_id_is_not_rewritten_and_is_reported_inline_and_in_notifications() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        app.encounters_page
            .zones_mut()
            .push(test_zone("bad/id", "Invalid", "Region"));

        let error = app.process_page_requests().unwrap_err();
        assert!(error.contains("invalid id"));
        assert!(app.encounters_page.is_dirty());
        assert!(app.encounters_page.error_message().is_some());
        assert!(app.notifications.iter().any(|notification| {
            notification.kind == NotificationKind::Error
                && notification.message.contains("invalid id")
        }));
        assert_eq!(fs::read_dir(paths.zones()).unwrap().count(), 0);
        assert_eq!(app.encounters_page.zones()[0].id, "bad/id");
    }

    #[test]
    fn zone_id_replacement_never_deletes_old_record_when_new_save_fails() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut zone = test_zone("zone-old", "Forest", "Region/Forest");
        insert_zone(&paths, &mut zone);
        let old_bytes = fs::read(zone_file(&paths, "zone-old")).unwrap();
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        // Replace the zone's ID through the raw page access, so the diff sees
        // Save(zone-new) plus Delete(zone-old).
        app.encounters_page.zones_mut()[0].id = "zone-new".to_owned();
        app.encounters_page.mark_dirty();

        // Force only the new-path write to fail: a directory at the target
        // file makes the atomic rename fail while the old file stays deletable.
        fs::create_dir(zone_file(&paths, "zone-new")).unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("Could not save zone"),
            "unexpected error: {error}"
        );
        assert!(
            zone_file(&paths, "zone-old").is_file(),
            "the old record must not be deleted while its replacement failed"
        );
        assert_eq!(
            fs::read(zone_file(&paths, "zone-old")).unwrap(),
            old_bytes,
            "the old record content must be untouched"
        );
        assert!(
            app.encounters_page.is_dirty(),
            "the failed replacement stays dirty for a retry"
        );

        // Once the new path is writable, the retry saves the new ID and only
        // then removes the old record.
        fs::remove_dir(zone_file(&paths, "zone-new")).unwrap();
        app.process_page_requests().unwrap();
        assert!(zone_file(&paths, "zone-new").is_file());
        assert!(
            !zone_file(&paths, "zone-old").exists(),
            "the old record is removed only after the new one is safely saved"
        );
        assert!(!app.encounters_page.is_dirty());
    }

    #[test]
    fn zone_id_collision_with_existing_record_is_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut first = test_zone("zone-a", "Forest", "Region/Forest");
        insert_zone(&paths, &mut first);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        // A different record appears on disk after startup, so it is absent
        // from both the page and the app's baseline snapshot.
        let mut external = test_zone("zone-b", "Cave", "Region/Cave");
        insert_zone(&paths, &mut external);
        let external_bytes = fs::read(zone_file(&paths, "zone-b")).unwrap();

        // A page zone is given that on-disk id; the save must not overwrite it.
        app.encounters_page
            .zones_mut()
            .push(test_zone("zone-b", "Impostor", "Region/Impostor"));
        app.encounters_page.mark_dirty();

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("already uses id"),
            "unexpected error: {error}"
        );
        assert_eq!(
            fs::read(zone_file(&paths, "zone-b")).unwrap(),
            external_bytes,
            "the colliding on-disk record must not be overwritten"
        );
        assert!(zone_file(&paths, "zone-a").is_file());
        assert!(app.encounters_page.is_dirty());
    }

    #[test]
    fn failed_whiteboard_save_stays_dirty_and_does_not_replace_service_document() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        // A directory at the destination makes atomic replacement fail on all
        // supported desktop platforms without changing permission bits.
        fs::create_dir_all(paths.whiteboard()).unwrap();
        fs::create_dir(paths.whiteboard().join("board.json")).unwrap();
        app.whiteboard_page.add_item(
            0,
            BoardItem {
                kind: BoardItemKind::Text,
                text: Some("Unsaved".to_owned()),
                ..BoardItem::default()
            },
        );
        let expected = app.whiteboard_page.board().clone();

        let error = app.flush_persistence().unwrap_err();
        assert!(error.contains("Could not save whiteboard"));
        assert!(app.whiteboard_page.is_dirty());
        assert_ne!(app.services().unwrap().whiteboard(), &expected);
        assert!(app.whiteboard_page.can_undo());
    }

    #[test]
    fn successful_reload_clears_egui_and_shared_resolver_caches() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, _, _, images) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        fs::create_dir_all(&images).unwrap();
        let sprite = images.join("pikachu.png");
        image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255]))
            .save(&sprite)
            .unwrap();
        let _texture = app
            .image_cache
            .get_default(&Context::default(), &sprite)
            .unwrap();
        assert_eq!(app.image_cache.len(), 1);
        assert_eq!(
            app.services()
                .unwrap()
                .images()
                .resolve_default("Missingno"),
            None
        );
        image::RgbaImage::from_pixel(1, 1, image::Rgba([4, 5, 6, 255]))
            .save(images.join("missingno.png"))
            .unwrap();

        // Injection initially configured the resolver before the sprite was
        // written, so prime its miss cache explicitly.
        assert_eq!(
            app.services()
                .unwrap()
                .images()
                .resolve_default("Missingno"),
            None
        );
        app.reload_game_data().unwrap();
        assert!(app.image_cache.is_empty());
        assert!(
            app.services()
                .unwrap()
                .images()
                .resolve_default("Missingno")
                .is_some()
        );
    }

    #[test]
    fn missing_data_owns_recovery_state_and_can_transition_to_ready() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        let ctx = Context::default();
        let missing = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new())
            .expect_err("missing test data");
        let mut app = StudioApp::with_initialization(&ctx, Err(missing));

        assert!(!app.is_ready());
        assert!(app.services().is_none());
        let error = app.startup_error().expect("startup error");
        assert_eq!(error.kind(), StartupErrorKind::MissingData);
        assert_eq!(error.data_dir(), Some(data.as_path()));
        assert_eq!(error.missing_files(), DATA_FILE_NAMES);

        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        fs::write(paths.settings_file(), r#"{"Theme":"System"}"#).unwrap();
        let recovered = AppServices::initialize_with(paths, Vec::<PathBuf>::new()).unwrap();
        app.apply_initialization(&ctx, Ok(recovered));
        assert!(app.is_ready());
        assert!(app.startup_error().is_none());
        assert_eq!(app.theme_mode, ThemeMode::System);
    }

    #[test]
    fn invalid_data_is_a_non_missing_startup_error_with_a_path() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, "not JSON");
        let invalid = AppServices::initialize_with(paths, Vec::<PathBuf>::new())
            .expect_err("invalid test data");
        let app = StudioApp::with_initialization(&Context::default(), Err(invalid));

        assert!(!app.is_ready());
        let error = app.startup_error().expect("startup error");
        assert_eq!(error.kind(), StartupErrorKind::InitializationFailed);
        assert_eq!(error.data_dir(), Some(data.as_path()));
        assert!(error.missing_files().is_empty());
        assert!(error.message().contains("pokemon.json"));
    }

    #[test]
    fn startup_recovery_panel_renders_without_initialized_services() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, _, _) = explicit_paths(&temp);
        let missing = AppServices::initialize_with(paths, Vec::<PathBuf>::new())
            .expect_err("missing test data");
        let mut app = StudioApp::with_initialization(&Context::default(), Err(missing));

        egui::__run_test_ui(|ui| {
            ui.set_max_width(800.0);
            app.show_startup_panel(ui);
        });
        assert!(!app.is_ready());
        assert!(app.services().is_none());
    }

    #[test]
    fn persisted_theme_names_are_case_insensitive_and_recoverable() {
        assert_eq!(theme_mode_from_settings(" Light "), ThemeMode::Light);
        assert_eq!(theme_mode_from_settings("SYSTEM"), ThemeMode::System);
        assert_eq!(theme_mode_from_settings("OMARCHY"), ThemeMode::Omarchy);
        assert_eq!(theme_mode_from_settings("Dark"), ThemeMode::Dark);
        assert_eq!(theme_mode_from_settings("unknown"), ThemeMode::Dark);
    }

    #[test]
    fn omarchy_preference_falls_back_to_system_without_an_omarchy_monitor() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        fs::write(paths.settings_file(), r#"{"Theme":"Omarchy"}"#).unwrap();
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let context = Context::default();
        let mut app = StudioApp::with_initialization(&context, Ok(services));

        assert_eq!(app.theme_mode, ThemeMode::System);
        assert_eq!(
            app.applied_theme.map(|theme| theme.mode),
            Some(ThemeMode::System)
        );
        app.set_settings_theme(&context, ThemeMode::Omarchy)
            .unwrap();
        assert_eq!(app.theme_mode, ThemeMode::System);
        assert_eq!(AppSettings::load(paths.settings_file()).theme, "System");
    }

    #[test]
    fn omarchy_mode_applies_and_live_reloads_a_replaced_palette() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        fs::write(paths.settings_file(), r#"{"Theme":"Omarchy"}"#).unwrap();
        let current = temp.path().join("omarchy-current");
        fs::create_dir_all(current.join("theme")).unwrap();
        fs::write(
            current.join("theme/colors.toml"),
            r##"
                mode = "dark"
                accent = "#89b4fa"
                background = "#1e1e2e"
                foreground = "#cdd6f4"
            "##,
        )
        .unwrap();
        fs::write(current.join("theme.name"), "catppuccin\n").unwrap();
        let services = AppServices::initialize_with(paths, Vec::<PathBuf>::new()).unwrap();
        let context = Context::default();
        let mut app = StudioApp {
            omarchy: Some(OmarchyMonitor::from_current_dir(current.clone())),
            ..StudioApp::default()
        };
        app.apply_initialization(&context, Ok(services));

        assert_eq!(app.theme_mode, ThemeMode::Omarchy);
        assert_eq!(app.omarchy_theme_name(), Some("catppuccin"));
        assert_eq!(
            app.applied_theme.unwrap().palette.background,
            egui::Color32::from_rgb(0x1e, 0x1e, 0x2e)
        );
        let start = Instant::now();
        app.sync_omarchy_theme(&context, start);

        fs::write(
            current.join("theme/colors.toml"),
            r##"
                mode = "light"
                accent = "#1e66f5"
                background = "#eff1f5"
                foreground = "#4c4f69"
            "##,
        )
        .unwrap();
        fs::write(current.join("theme.name"), "catppuccin-latte\n").unwrap();
        app.sync_omarchy_theme(&context, start + POLL_INTERVAL);

        assert_eq!(app.omarchy_theme_name(), Some("catppuccin-latte"));
        assert_eq!(app.applied_theme.unwrap().theme, egui::Theme::Light);
        assert_eq!(
            context_palette(&context).background,
            egui::Color32::from_rgb(0xef, 0xf1, 0xf5)
        );
        assert_eq!(
            context.style_of(egui::Theme::Light).visuals.panel_fill,
            egui::Color32::from_rgb(0xef, 0xf1, 0xf5)
        );
    }

    #[test]
    fn sheet_team_workspaces_are_shared_injected_and_settings_round_trip_without_rewrites() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let library = UserLibrary::new(&paths).unwrap();
        let mut sheet = test_sheet("sheet-1", "Sparky");
        sheet
            .extra
            .insert("FutureField".to_owned(), serde_json::json!(42));
        library.sheets.save_without_touch(&mut sheet).unwrap();
        let mut team = test_team("team-1", "Alpha");
        library.teams.save_without_touch(&mut team).unwrap();
        let mut settings = AppSettings {
            image_base_url: "https://images.example".to_owned(),
            sheet_sort: SheetSortKey::Updated,
            sheet_sort_descending: true,
            sheet_folder_filter: Some("Folder".to_owned()),
            ..AppSettings::default()
        };
        settings
            .section_views
            .insert("sheets".to_owned(), "database".to_owned());
        settings
            .section_views
            .insert("teams".to_owned(), "card".to_owned());
        settings.save(paths.settings_file()).unwrap();

        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let resolver = services.shared_images();
        let mut app = StudioApp::from_services(&Context::default(), services);
        assert!(std::rc::Rc::ptr_eq(
            &app.sheets_page.workspace(),
            &app.sheet_database_page.workspace()
        ));
        assert!(std::rc::Rc::ptr_eq(
            &app.teams_page.workspace(),
            &app.team_card_page.workspace()
        ));
        assert!(std::sync::Arc::ptr_eq(
            &resolver,
            &app.sheets_page.shared_image_resolver().unwrap()
        ));
        assert_eq!(app.sheets_page.records(), vec![sheet.clone()]);
        assert_eq!(app.sheet_database_page.records(), vec![sheet.clone()]);
        assert_eq!(app.teams_page.records(), vec![team.clone().normalized()]);
        assert_eq!(app.team_workspace().borrow().sheets(), &[sheet.clone()]);
        assert_eq!(app.sheets_page.sort_key(), SheetSortKey::Updated);
        assert!(app.sheets_page.sort_descending());
        assert_eq!(app.sheets_page.folder_filter(), Some("Folder"));
        assert_eq!(
            app.navigation.selected_tab(PageId::Sheets),
            Some(TabId::Database)
        );
        assert_eq!(
            app.navigation.selected_tab(PageId::Teams),
            Some(TabId::Card)
        );
        assert_eq!(
            app.sheet_workspace().borrow().image_base_url(),
            "https://images.example"
        );
        assert!(
            app.sheet_editor_page
                .data()
                .find_pokemon("Pikachu")
                .is_some()
        );

        let settings_bytes = fs::read(paths.settings_file()).unwrap();
        let settings_modified = modified(&paths.settings_file());
        std::thread::sleep(Duration::from_millis(30));
        app.flush_persistence().unwrap();
        assert_eq!(fs::read(paths.settings_file()).unwrap(), settings_bytes);
        assert_eq!(modified(&paths.settings_file()), settings_modified);

        app.sheets_page.set_sorting(SheetSortKey::Pokemon, false);
        app.sheets_page.set_folder_filter(None);
        app.navigation.select_tab(PageId::Sheets, TabId::List);
        app.navigation.select_tab(PageId::Teams, TabId::Manager);
        app.process_page_requests().unwrap();
        let saved = AppSettings::load(paths.settings_file());
        assert_eq!(saved.sheet_sort, SheetSortKey::Pokemon);
        assert!(!saved.sheet_sort_descending);
        assert_eq!(saved.sheet_folder_filter, None);
        assert_eq!(
            saved.section_views.get("sheets").map(String::as_str),
            Some("list")
        );
        assert_eq!(
            saved.section_views.get("teams").map(String::as_str),
            Some("manager")
        );

        let settings_bytes = fs::read(paths.settings_file()).unwrap();
        let settings_modified = modified(&paths.settings_file());
        std::thread::sleep(Duration::from_millis(30));
        app.process_page_requests().unwrap();
        assert_eq!(fs::read(paths.settings_file()).unwrap(), settings_bytes);
        assert_eq!(modified(&paths.settings_file()), settings_modified);

        let restored = reloaded_app(&paths);
        assert_eq!(restored.sheets_page.sort_key(), SheetSortKey::Pokemon);
        assert_eq!(restored.sheets_page.folder_filter(), None);
        assert_eq!(
            restored.navigation.selected_tab(PageId::Teams),
            Some(TabId::Manager)
        );
        assert_eq!(restored.sheets_page.records(), vec![sheet]);
        assert_eq!(restored.teams_page.records(), vec![team.normalized()]);
    }

    #[test]
    fn new_editor_save_list_play_team_assignment_and_reload_preserve_work() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        app.sheets_page
            .set_folder_filter(Some("Team Folder".to_owned()));
        app.sheets_page.request_new_sheet();
        app.process_page_requests().unwrap();
        assert!(app.sheet_editor_page.is_editing());
        assert_eq!(app.navigation.selected_page(), PageId::SheetEditor);
        app.sheet_editor_page.set_auto_save(false);
        assert!(app.sheet_editor_page.select_species_by_name("Pikachu"));
        app.sheet_editor_page.set_nickname("Sparky");
        app.sheet_editor_page.set_notes("New sheet notes");
        {
            let draft = app.sheet_editor_page.draft_mut().unwrap();
            draft
                .extra
                .insert("FutureField".to_owned(), serde_json::json!(7));
            draft.play = Some(SheetPlayState {
                current_hp: Some(33),
                ..SheetPlayState::default()
            });
        }
        let id = app.sheet_editor_page.draft().unwrap().id.clone();
        app.sheet_editor_page.request_save().unwrap();
        app.process_page_requests().unwrap();

        assert!(!app.sheet_editor_page.is_dirty());
        assert_eq!(app.sheet_editor_page.original_id(), Some(id.as_str()));
        assert!(sheet_file(&paths, &id).is_file());
        let saved = app
            .services()
            .unwrap()
            .library()
            .sheets
            .get(&id)
            .unwrap()
            .unwrap();
        assert_eq!(saved.nickname, "Sparky");
        assert_eq!(saved.folder, "Team Folder");
        assert_eq!(saved.extra.get("FutureField"), Some(&serde_json::json!(7)));
        assert_eq!(saved.play.as_ref().unwrap().current_hp, Some(33));
        assert_eq!(app.sheets_page.records(), vec![saved.clone()]);
        assert!(!app.sheets_page.is_dirty());

        app.sheet_editor_page.request_done().unwrap();
        app.process_page_requests().unwrap();
        assert!(!app.sheet_editor_page.is_editing());
        assert_eq!(app.navigation.selected_page(), PageId::Sheets);
        assert_eq!(
            app.navigation.selected_tab(PageId::Sheets),
            Some(TabId::List)
        );
        assert_eq!(app.sheets_page.selected_id(), Some(id.clone()));

        let editor_timestamp = saved.updated_at;
        app.sheet_workspace()
            .borrow_mut()
            .update_play(&id, |play| play.current_hp = Some(12));
        app.process_page_requests().unwrap();
        let played = app
            .services()
            .unwrap()
            .library()
            .sheets
            .get(&id)
            .unwrap()
            .unwrap();
        assert_eq!(played.play.as_ref().unwrap().current_hp, Some(12));
        assert_eq!(
            played.updated_at, editor_timestamp,
            "list/play save touched UpdatedAt"
        );
        assert_eq!(played.extra.get("FutureField"), Some(&serde_json::json!(7)));

        let team_id = app.teams_page.create_team("Alpha");
        app.process_page_requests().unwrap();
        assert!(team_file(&paths, &team_id).is_file());
        app.sheets_page.set_selection(Some(&id));
        app.sheets_page.request_add_to_team(&team_id, 0).unwrap();
        app.process_page_requests().unwrap();
        assert_eq!(app.pending_team_assignment_count(), 0);
        let team = app
            .services()
            .unwrap()
            .library()
            .teams
            .get(&team_id)
            .unwrap()
            .unwrap();
        let slot = team.slots[0].as_ref().unwrap();
        assert_eq!(slot.card_id.as_deref(), Some(id.as_str()));
        assert_eq!(slot.nickname, "Sparky");
        assert_eq!(app.team_workspace().borrow().team(&team_id), Some(&team));
        assert_eq!(
            app.sheet_workspace().borrow().teams(),
            std::slice::from_ref(&team)
        );

        let ad_hoc = {
            let shared = app.team_workspace();
            let mut workspace = shared.borrow_mut();
            workspace.new_ad_hoc_card();
            workspace.set_card_name("Unsaved rival card");
            workspace.set_card_slot_pokemon(0, Some("Pikachu")).unwrap();
            workspace.card_record()
        };
        app.reload_game_data().unwrap();
        assert_eq!(app.sheets_page.selected_id(), Some(id.clone()));
        assert_eq!(app.teams_page.selected_team_id(), Some(team_id.clone()));
        assert_eq!(
            app.team_workspace().borrow().card_mode(),
            TeamCardMode::AdHoc
        );
        assert_eq!(app.team_workspace().borrow().card_record(), ad_hoc);
        assert_eq!(
            app.services()
                .unwrap()
                .library()
                .sheets
                .get(&id)
                .unwrap()
                .unwrap()
                .play
                .as_ref()
                .unwrap()
                .current_hp,
            Some(12)
        );

        let restored = reloaded_app(&paths);
        assert_eq!(restored.sheets_page.records().len(), 1);
        assert_eq!(
            restored.sheets_page.records()[0]
                .play
                .as_ref()
                .unwrap()
                .current_hp,
            Some(12)
        );
        assert_eq!(
            restored.teams_page.records()[0].slots[0]
                .as_ref()
                .unwrap()
                .card_id
                .as_deref(),
            Some(id.as_str())
        );
    }

    #[test]
    fn existing_edit_merges_live_fields_refreshes_teams_and_deletions_reload() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Before");
        sheet
            .extra
            .insert("OriginalExtra".to_owned(), serde_json::json!(1));
        insert_sheet(&paths, &mut sheet);
        let original_sheet_timestamp = sheet.updated_at;
        let mut team = test_team("team-1", "Alpha");
        team.slots[0] = Some(TeamSlot {
            card_id: Some(sheet.id.clone()),
            pokemon_name: "Pikachu".to_owned(),
            nickname: "Stale slot".to_owned(),
            level: "99".to_owned(),
            rarity: "normal".to_owned(),
            is_mega: true,
        });
        insert_team(&paths, &mut team);
        let original_team_timestamp = team.updated_at;
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        assert!(app.sheet_workspace().borrow_mut().request_edit(&sheet.id));
        app.process_page_requests().unwrap();
        app.sheet_editor_page.set_auto_save(false);
        app.sheet_editor_page.set_nickname("After");
        app.sheet_editor_page.set_notes("Edited notes");
        app.sheet_editor_page
            .draft_mut()
            .unwrap()
            .extra
            .insert("DraftExtra".to_owned(), serde_json::json!(2));

        // Simulate list/play work reaching disk after the editor was opened.
        // This goes through the app's own workspace flush (not a raw disk
        // write) so the concurrency baseline advances exactly as it does for
        // real in-app list/play saves; a raw disk write would be indistinguishable
        // from an external edit, which the editor-save guard must refuse.
        {
            let shared = app.sheet_workspace();
            let mut workspace = shared.borrow_mut();
            workspace.update_play(&sheet.id, |play| play.current_hp = Some(7));
            workspace.update_record(&sheet.id, |record| {
                record.folder = "Latest Folder".to_owned();
                record
                    .extra
                    .insert("DiskExtra".to_owned(), serde_json::json!(3));
            });
        }
        app.process_page_requests().unwrap();

        app.sheet_editor_page.request_save().unwrap();
        app.process_page_requests().unwrap();
        let library = UserLibrary::new(&paths).unwrap();
        let saved = library.sheets.get(&sheet.id).unwrap().unwrap();
        assert_eq!(saved.nickname, "After");
        assert_eq!(saved.notes, "Edited notes");
        assert_eq!(saved.folder, "Latest Folder");
        assert_eq!(saved.play.as_ref().unwrap().current_hp, Some(7));
        assert_eq!(
            saved.extra.get("OriginalExtra"),
            Some(&serde_json::json!(1))
        );
        assert_eq!(saved.extra.get("DraftExtra"), Some(&serde_json::json!(2)));
        assert_eq!(saved.extra.get("DiskExtra"), Some(&serde_json::json!(3)));
        assert!(saved.updated_at > original_sheet_timestamp);
        assert_eq!(app.sheet_editor_page.draft(), Some(&saved));

        let refreshed_team = library.teams.get(&team.id).unwrap().unwrap();
        let refreshed_slot = refreshed_team.slots[0].as_ref().unwrap();
        assert_eq!(refreshed_slot.nickname, "After");
        assert!(
            refreshed_slot.is_mega,
            "refresh must retain the user's mega choice"
        );
        assert!(refreshed_team.updated_at > original_team_timestamp);
        assert_eq!(
            app.team_workspace().borrow().team(&team.id),
            Some(&refreshed_team)
        );

        let draft = app.sheet_editor_page.draft().unwrap().clone();
        let revision = app.sheet_editor_page.revision();
        app.reload_game_data().unwrap();
        assert_eq!(app.sheet_editor_page.draft(), Some(&draft));
        assert_eq!(app.sheet_editor_page.revision(), revision);
        assert_eq!(app.sheets_page.selected_id(), Some(sheet.id.clone()));

        app.sheet_editor_page.request_done().unwrap();
        app.process_page_requests().unwrap();
        app.sheets_page.set_selection(Some(&sheet.id));
        app.sheets_page.delete_selected().unwrap();
        app.process_page_requests().unwrap();
        assert!(!sheet_file(&paths, &sheet.id).exists());
        assert!(!app.sheets_page.is_dirty());
        assert!(app.team_workspace().borrow().is_missing_sheet(&team.id, 0));
        assert_eq!(
            app.team_workspace().borrow().team(&team.id).unwrap().slots[0]
                .as_ref()
                .unwrap()
                .card_id
                .as_deref(),
            Some(sheet.id.as_str()),
            "missing links remain visible instead of being silently erased"
        );

        assert!(app.teams_page.delete_team(&team.id));
        app.process_page_requests().unwrap();
        assert!(!team_file(&paths, &team.id).exists());
        assert!(app.sheet_workspace().borrow().teams().is_empty());
        let restored = reloaded_app(&paths);
        assert!(restored.sheets_page.records().is_empty());
        assert!(restored.teams_page.records().is_empty());
    }

    #[test]
    fn close_with_pending_save_retains_failure_then_closes_after_exact_retry() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        app.sheet_editor_page.start_new(None, "Folder");
        app.sheet_editor_page.set_auto_save(false);
        assert!(app.sheet_editor_page.select_species_by_name("Pikachu"));
        app.sheet_editor_page.set_nickname("Close Retry");
        app.navigation.select_page(PageId::SheetEditor);
        let revision = app.sheet_editor_page.revision().unwrap();
        let close = app.sheet_editor_page.request_done().unwrap();
        assert_eq!(close.pending_save_revision, Some(revision));
        let id = close.record_id.unwrap();

        fs::remove_dir_all(paths.sheets()).unwrap();
        fs::write(paths.sheets(), "blocking file").unwrap();
        let error = app.process_page_requests().unwrap_err();
        assert!(error.contains("Could not save sheet"));
        assert_eq!(app.navigation.selected_page(), PageId::SheetEditor);
        assert!(app.sheet_editor_page.is_editing());
        assert!(app.sheet_editor_page.is_dirty());
        assert_eq!(app.sheet_editor_page.revision(), Some(revision));
        assert_eq!(app.sheet_editor_page.pending_close_requests(), 1);
        assert!(app.sheet_editor_page.error_message().is_some());
        assert!(!sheet_file(&paths, &id).exists());

        fs::remove_file(paths.sheets()).unwrap();
        fs::create_dir_all(paths.sheets()).unwrap();
        let retry = app.sheet_editor_page.request_save().unwrap();
        assert_eq!(retry.revision, revision);
        app.process_page_requests().unwrap();
        assert!(!app.sheet_editor_page.is_editing());
        assert!(!app.sheet_editor_page.is_dirty());
        assert_eq!(app.sheet_editor_page.pending_close_requests(), 0);
        assert_eq!(app.navigation.selected_page(), PageId::Sheets);
        assert_eq!(
            app.navigation.selected_tab(PageId::Sheets),
            Some(TabId::List)
        );
        assert_eq!(app.sheets_page.selected_id(), Some(id.clone()));
        assert_eq!(
            app.services()
                .unwrap()
                .library()
                .sheets
                .get(&id)
                .unwrap()
                .unwrap()
                .nickname,
            "Close Retry"
        );
    }

    #[test]
    fn editor_save_never_overwrites_a_newer_queued_list_play_revision() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Before");
        insert_sheet(&paths, &mut sheet);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        // Open the sheet in the editor and queue a manual nickname save.
        assert!(app.sheet_workspace().borrow_mut().request_edit("sheet-1"));
        app.process_page_requests().unwrap();
        app.sheet_editor_page.set_auto_save(false);
        app.sheet_editor_page.set_nickname("Edited");
        app.sheet_editor_page.request_save().unwrap();

        // A newer list/play revision is queued in the shared workspace after
        // the editor save but before the shell processes it.
        app.sheet_workspace()
            .borrow_mut()
            .update_play("sheet-1", |play| play.current_hp = Some(9));
        assert!(app.sheet_workspace().borrow().is_dirty_id("sheet-1"));

        app.process_page_requests().unwrap();

        // HP 9 must survive on disk, in the shared workspace, and in the editor.
        let saved = app
            .services()
            .unwrap()
            .library()
            .sheets
            .get("sheet-1")
            .unwrap()
            .unwrap();
        assert_eq!(saved.nickname, "Edited", "the editor save must persist");
        assert_eq!(
            saved.play.as_ref().unwrap().current_hp,
            Some(9),
            "the newer list/play revision must reach disk, not be overwritten"
        );
        assert_eq!(
            app.sheet_workspace()
                .borrow()
                .record("sheet-1")
                .unwrap()
                .play
                .as_ref()
                .unwrap()
                .current_hp,
            Some(9),
            "the shared workspace must keep the newer HP"
        );
        assert!(
            !app.sheet_workspace().borrow().is_dirty_id("sheet-1"),
            "the flushed revision is clean once it reaches disk"
        );
        assert_eq!(
            app.sheet_editor_page
                .draft()
                .unwrap()
                .play
                .as_ref()
                .unwrap()
                .current_hp,
            Some(9)
        );
    }

    #[test]
    fn editor_save_retains_request_when_newer_revision_cannot_be_flushed() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Before");
        insert_sheet(&paths, &mut sheet);
        let original_bytes = fs::read(sheet_file(&paths, "sheet-1")).unwrap();
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        assert!(app.sheet_workspace().borrow_mut().request_edit("sheet-1"));
        app.process_page_requests().unwrap();
        app.sheet_editor_page.set_auto_save(false);
        app.sheet_editor_page.set_nickname("Edited");
        app.sheet_editor_page.request_save().unwrap();
        app.sheet_workspace()
            .borrow_mut()
            .update_play("sheet-1", |play| play.current_hp = Some(9));

        // Force the pre-flush of the newer workspace revision to fail by making
        // the sheets directory unwritable, so the editor save must be retained
        // rather than overwrite the unsaved HP 9 revision.
        fs::remove_dir_all(paths.sheets()).unwrap();
        fs::write(paths.sheets(), "blocking file").unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("Could not save"),
            "unexpected error: {error}"
        );
        assert!(
            app.sheet_editor_page.is_dirty(),
            "the editor draft must be retained on failure"
        );
        assert_eq!(app.sheet_editor_page.draft().unwrap().nickname, "Edited");
        assert!(
            app.sheet_workspace().borrow().is_dirty_id("sheet-1"),
            "the newer workspace revision must stay dirty, never cleared"
        );
        assert_eq!(
            app.sheet_workspace()
                .borrow()
                .record("sheet-1")
                .unwrap()
                .play
                .as_ref()
                .unwrap()
                .current_hp,
            Some(9),
            "the unsaved HP 9 revision must survive in memory"
        );

        // Once the I/O failure clears, an explicit retry persists both
        // revisions: the retained editor draft and the newer HP 9 play state.
        // The original record is restored with the directory: a retry after a
        // genuine I/O recovery must not depend on recreating a record that is
        // absent on disk (that absence is an external deletion, which the
        // concurrency guard refuses to recreate).
        fs::remove_file(paths.sheets()).unwrap();
        fs::create_dir_all(paths.sheets()).unwrap();
        fs::write(sheet_file(&paths, "sheet-1"), &original_bytes).unwrap();
        app.sheet_editor_page.request_save().unwrap();
        app.process_page_requests().unwrap();
        let saved = app
            .services()
            .unwrap()
            .library()
            .sheets
            .get("sheet-1")
            .unwrap()
            .unwrap();
        assert_eq!(saved.nickname, "Edited");
        assert_eq!(saved.play.as_ref().unwrap().current_hp, Some(9));
        assert!(!app.sheet_editor_page.is_dirty());
        assert!(!app.sheet_workspace().borrow().is_dirty_id("sheet-1"));
    }

    #[test]
    fn failed_sheet_save_never_persists_its_unsaved_values_into_teams() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet_a = test_sheet("sheet-a", "SheetA");
        let mut sheet_b = test_sheet("sheet-b", "SheetB");
        insert_sheet(&paths, &mut sheet_a);
        insert_sheet(&paths, &mut sheet_b);
        let mut team = test_team("team-1", "Alpha");
        team.slots[0] = Some(TeamSlot {
            card_id: Some("sheet-a".to_owned()),
            pokemon_name: "Pikachu".to_owned(),
            nickname: "SheetA".to_owned(),
            level: "5".to_owned(),
            rarity: "normal".to_owned(),
            is_mega: false,
        });
        team.slots[1] = Some(TeamSlot {
            card_id: Some("sheet-b".to_owned()),
            pokemon_name: "Pikachu".to_owned(),
            nickname: "SheetB".to_owned(),
            level: "5".to_owned(),
            rarity: "normal".to_owned(),
            is_mega: false,
        });
        insert_team(&paths, &mut team);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        // Dirty both sheets in the shared list workspace with new nicknames.
        {
            let shared = app.sheet_workspace();
            let mut workspace = shared.borrow_mut();
            workspace.update_record("sheet-a", |record| {
                record.nickname = "SheetA-EDITED".to_owned()
            });
            workspace.update_record("sheet-b", |record| {
                record.nickname = "SheetB-EDITED".to_owned()
            });
        }
        // Force only sheet B's write to fail: a directory at its target file
        // makes the atomic rename fail while sheet A saves normally.
        fs::remove_file(sheet_file(&paths, "sheet-b")).unwrap();
        fs::create_dir(sheet_file(&paths, "sheet-b")).unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("Could not save sheet"),
            "unexpected error: {error}"
        );

        // Sheet A reached disk; sheet B did not.
        let saved_a = app
            .services()
            .unwrap()
            .library()
            .sheets
            .get("sheet-a")
            .unwrap()
            .unwrap();
        assert_eq!(saved_a.nickname, "SheetA-EDITED");

        // The persisted team may reflect A's confirmed save but must never
        // contain B's unsaved nickname.
        let persisted_team = UserLibrary::new(&paths)
            .unwrap()
            .teams
            .get("team-1")
            .unwrap()
            .unwrap();
        assert_eq!(
            persisted_team.slots[0].as_ref().unwrap().nickname,
            "SheetA-EDITED",
            "the confirmed sheet A save should refresh its linked slot"
        );
        assert_eq!(
            persisted_team.slots[1].as_ref().unwrap().nickname,
            "SheetB",
            "sheet B's unsaved nickname must not be derived into the team"
        );
        let team_json = fs::read_to_string(team_file(&paths, "team-1")).unwrap();
        assert!(
            !team_json.contains("SheetB-EDITED"),
            "unsaved sheet B values leaked into the persisted team"
        );
        assert!(
            app.sheet_workspace().borrow().is_dirty_id("sheet-b"),
            "the failed sheet stays dirty for a retry"
        );
    }

    #[test]
    fn external_edit_conflict_retains_local_draft_and_preserves_disk() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Original");
        sheet.play = Some(SheetPlayState {
            current_hp: Some(10),
            ..SheetPlayState::default()
        });
        insert_sheet(&paths, &mut sheet);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        // An external tool edits the record on disk after the app loaded it.
        {
            let library = UserLibrary::new(&paths).unwrap();
            let mut external = library.sheets.get("sheet-1").unwrap().unwrap();
            external.nickname = "External".to_owned();
            external.play = Some(SheetPlayState {
                current_hp: Some(50),
                ..SheetPlayState::default()
            });
            library.sheets.save_without_touch(&mut external).unwrap();
        }

        // The user independently changes HP in the app (local dirty revision).
        app.sheet_workspace()
            .borrow_mut()
            .update_play("sheet-1", |play| play.current_hp = Some(9));

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("changed outside the app"),
            "unexpected error: {error}"
        );

        // The external edit on disk must survive untouched.
        let on_disk = UserLibrary::new(&paths)
            .unwrap()
            .sheets
            .get("sheet-1")
            .unwrap()
            .unwrap();
        assert_eq!(on_disk.nickname, "External");
        assert_eq!(on_disk.play.as_ref().unwrap().current_hp, Some(50));

        // The local draft is retained dirty, never silently cleared.
        assert!(
            app.sheet_workspace().borrow().is_dirty_id("sheet-1"),
            "the conflicting local edit must stay dirty"
        );
        assert_eq!(
            app.sheet_workspace()
                .borrow()
                .record("sheet-1")
                .unwrap()
                .play
                .as_ref()
                .unwrap()
                .current_hp,
            Some(9)
        );
    }

    #[test]
    fn external_edit_with_no_local_change_is_adopted_not_overwritten() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Original");
        insert_sheet(&paths, &mut sheet);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        // External edit on disk, then a conservative dirty mark with no real
        // local content change (a raw mutable borrow).
        {
            let library = UserLibrary::new(&paths).unwrap();
            let mut external = library.sheets.get("sheet-1").unwrap().unwrap();
            external.nickname = "External".to_owned();
            library.sheets.save_without_touch(&mut external).unwrap();
        }
        app.sheet_workspace().borrow_mut().mark_dirty("sheet-1");

        // No local work exists, so the external edit is adopted rather than
        // overwritten by the stale clean snapshot.
        app.process_page_requests().unwrap();
        assert_eq!(
            app.sheet_workspace()
                .borrow()
                .record("sheet-1")
                .unwrap()
                .nickname,
            "External",
            "the external edit should be adopted when there is no local change"
        );
        assert!(
            !app.sheet_workspace().borrow().is_dirty_id("sheet-1"),
            "adopting the external edit leaves the record clean"
        );
        let on_disk = UserLibrary::new(&paths)
            .unwrap()
            .sheets
            .get("sheet-1")
            .unwrap()
            .unwrap();
        assert_eq!(on_disk.nickname, "External");
    }

    #[test]
    fn list_and_team_flush_never_rewrites_untouched_records() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut first_sheet = test_sheet("sheet-1", "First");
        let mut second_sheet = test_sheet("sheet-2", "Second");
        let mut third_sheet = test_sheet("sheet-3", "Third");
        insert_sheet(&paths, &mut first_sheet);
        insert_sheet(&paths, &mut second_sheet);
        insert_sheet(&paths, &mut third_sheet);
        let first_sheet_timestamp = first_sheet.updated_at;
        let mut first_team = test_team("team-1", "First");
        let mut second_team = test_team("team-2", "Second");
        let mut third_team = test_team("team-3", "Third");
        insert_team(&paths, &mut first_team);
        insert_team(&paths, &mut second_team);
        insert_team(&paths, &mut third_team);
        let first_team_timestamp = first_team.updated_at;
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        let second_sheet_bytes = fs::read(sheet_file(&paths, "sheet-2")).unwrap();
        let third_sheet_bytes = fs::read(sheet_file(&paths, "sheet-3")).unwrap();
        let second_team_bytes = fs::read(team_file(&paths, "team-2")).unwrap();
        let third_team_bytes = fs::read(team_file(&paths, "team-3")).unwrap();
        let second_sheet_modified = modified(&sheet_file(&paths, "sheet-2"));
        let third_sheet_modified = modified(&sheet_file(&paths, "sheet-3"));
        let second_team_modified = modified(&team_file(&paths, "team-2"));
        let third_team_modified = modified(&team_file(&paths, "team-3"));

        app.sheet_workspace()
            .borrow_mut()
            .update_play("sheet-1", |play| play.current_hp = Some(4));
        app.sheet_workspace().borrow_mut().mark_dirty("sheet-2");
        app.teams_page.rename_team("team-1", "Renamed").unwrap();
        app.team_workspace().borrow_mut().mark_dirty("team-2");
        std::thread::sleep(Duration::from_millis(30));
        app.process_page_requests().unwrap();

        let first_saved = app
            .services()
            .unwrap()
            .library()
            .sheets
            .get("sheet-1")
            .unwrap()
            .unwrap();
        assert_eq!(first_saved.play.as_ref().unwrap().current_hp, Some(4));
        assert_eq!(first_saved.updated_at, first_sheet_timestamp);
        assert!(
            app.services()
                .unwrap()
                .library()
                .teams
                .get("team-1")
                .unwrap()
                .unwrap()
                .updated_at
                > first_team_timestamp
        );
        assert_eq!(
            fs::read(sheet_file(&paths, "sheet-2")).unwrap(),
            second_sheet_bytes
        );
        assert_eq!(
            fs::read(sheet_file(&paths, "sheet-3")).unwrap(),
            third_sheet_bytes
        );
        assert_eq!(
            fs::read(team_file(&paths, "team-2")).unwrap(),
            second_team_bytes
        );
        assert_eq!(
            fs::read(team_file(&paths, "team-3")).unwrap(),
            third_team_bytes
        );
        assert_eq!(
            modified(&sheet_file(&paths, "sheet-2")),
            second_sheet_modified
        );
        assert_eq!(
            modified(&sheet_file(&paths, "sheet-3")),
            third_sheet_modified
        );
        assert_eq!(modified(&team_file(&paths, "team-2")), second_team_modified);
        assert_eq!(modified(&team_file(&paths, "team-3")), third_team_modified);
        assert!(!app.sheet_workspace().borrow().is_dirty());
        assert!(!app.team_workspace().borrow().is_dirty());
    }

    #[test]
    fn sheet_io_failure_and_confirmed_absence_are_acknowledged_per_id() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        let sheet = test_sheet("sheet-io", "IO Retry");
        let original_timestamp = sheet.updated_at;
        app.sheet_workspace().borrow_mut().add_record(sheet.clone());
        fs::remove_dir_all(paths.sheets()).unwrap();
        fs::write(paths.sheets(), "blocking file").unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(error.contains("Could not save sheet"));
        assert!(app.sheet_workspace().borrow().is_dirty_id("sheet-io"));
        fs::remove_file(paths.sheets()).unwrap();
        fs::create_dir_all(paths.sheets()).unwrap();
        app.process_page_requests().unwrap();
        assert!(!app.sheet_workspace().borrow().is_dirty_id("sheet-io"));
        assert_eq!(
            app.services()
                .unwrap()
                .library()
                .sheets
                .get("sheet-io")
                .unwrap()
                .unwrap()
                .updated_at,
            original_timestamp
        );

        // Deleting a new, never-written ID is confirmed absence, not a failure.
        app.sheet_workspace()
            .borrow_mut()
            .add_record(test_sheet("transient", "Transient"));
        app.sheet_workspace()
            .borrow_mut()
            .delete_record("transient");
        app.process_page_requests().unwrap();
        assert!(!app.sheet_workspace().borrow().is_deleted("transient"));
        assert!(!sheet_file(&paths, "transient").exists());
    }

    #[test]
    fn invalid_team_and_failed_deletion_remain_dirty_and_reported() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        let blank_id = app.teams_page.create_team("   ");
        let error = app.process_page_requests().unwrap_err();
        assert!(error.contains("without a name"));
        assert!(app.team_workspace().borrow().is_dirty_id(&blank_id));
        assert!(!team_file(&paths, &blank_id).exists());
        app.teams_page.rename_team(&blank_id, "Named").unwrap();
        app.process_page_requests().unwrap();
        assert!(team_file(&paths, &blank_id).is_file());

        let transient = app.teams_page.create_team("Transient");
        assert!(app.teams_page.delete_team(&transient));
        app.process_page_requests().unwrap();
        assert!(!app.team_workspace().borrow().is_deleted(&transient));
        assert!(!team_file(&paths, &transient).exists());

        {
            let shared = app.team_workspace();
            let mut workspace = shared.borrow_mut();
            workspace.records_mut().push(test_team("bad/id", "Invalid"));
            workspace.mark_dirty("bad/id");
        }
        let error = app.process_page_requests().unwrap_err();
        assert!(error.contains("invalid id"));
        assert!(app.team_workspace().borrow().is_dirty_id("bad/id"));
        assert!(app.teams_page.delete_team("bad/id"));
        let error = app.process_page_requests().unwrap_err();
        assert!(error.contains("Could not delete team"));
        assert!(app.team_workspace().borrow().is_deleted("bad/id"));
    }

    #[test]
    fn editor_original_id_collision_retains_draft_then_rename_deletes_only_original() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut original = test_sheet("sheet-a", "Original");
        let mut other = test_sheet("sheet-b", "Other");
        insert_sheet(&paths, &mut original);
        insert_sheet(&paths, &mut other);
        let other_bytes = fs::read(sheet_file(&paths, "sheet-b")).unwrap();
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);
        assert!(app.sheet_workspace().borrow_mut().request_edit("sheet-a"));
        app.process_page_requests().unwrap();
        app.sheet_editor_page.set_auto_save(false);
        app.sheet_editor_page.draft_mut().unwrap().id = "sheet-b".to_owned();
        app.sheet_editor_page.request_save().unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(error.contains("already uses id"));
        assert!(app.sheet_editor_page.is_dirty());
        assert_eq!(app.sheet_editor_page.original_id(), Some("sheet-a"));
        assert!(sheet_file(&paths, "sheet-a").is_file());
        assert_eq!(
            fs::read(sheet_file(&paths, "sheet-b")).unwrap(),
            other_bytes
        );

        app.sheet_editor_page.draft_mut().unwrap().id = "sheet-c".to_owned();
        app.sheet_editor_page.request_save().unwrap();
        app.process_page_requests().unwrap();
        assert_eq!(app.sheet_editor_page.original_id(), Some("sheet-c"));
        assert!(!sheet_file(&paths, "sheet-a").exists());
        assert!(sheet_file(&paths, "sheet-c").is_file());
        assert_eq!(
            fs::read(sheet_file(&paths, "sheet-b")).unwrap(),
            other_bytes
        );
        assert!(app.sheet_workspace().borrow().record("sheet-a").is_none());
        assert!(app.sheet_workspace().borrow().record("sheet-b").is_some());
        assert!(app.sheet_workspace().borrow().record("sheet-c").is_some());
        assert!(!app.sheets_page.is_dirty());
    }

    #[test]
    fn navigation_queues_route_all_variants_without_stranding_records_or_ad_hoc_work() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut first = test_sheet("sheet-1", "First");
        let mut second = test_sheet("sheet-2", "Second");
        let mut team = test_team("team-1", "Alpha");
        insert_sheet(&paths, &mut first);
        insert_sheet(&paths, &mut second);
        insert_team(&paths, &mut team);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        {
            let shared = app.sheet_workspace();
            let mut workspace = shared.borrow_mut();
            workspace.request_open_database();
            workspace
                .request_open_sheet("sheet-1", crate::pages::sheets::SheetOpenSource::Database);
        }
        app.process_page_requests().unwrap();
        assert_eq!(app.sheet_workspace().borrow().pending_request_count(), 0);
        assert_eq!(app.sheet_workspace().borrow().records().len(), 2);
        assert_eq!(app.navigation.selected_page(), PageId::Sheets);
        assert_eq!(
            app.navigation.selected_tab(PageId::Sheets),
            Some(TabId::List)
        );
        assert_eq!(app.sheets_page.selected_id(), Some("sheet-1".to_owned()));

        {
            let shared = app.sheet_workspace();
            let mut workspace = shared.borrow_mut();
            assert!(workspace.request_edit("sheet-2"));
            workspace.request_open_database();
        }
        app.process_page_requests().unwrap();
        assert_eq!(app.sheet_workspace().borrow().pending_request_count(), 0);
        assert_eq!(
            app.navigation.selected_tab(PageId::Sheets),
            Some(TabId::Database)
        );
        assert_eq!(app.sheet_editor_page.draft().unwrap().id, "sheet-2");
        assert_eq!(app.sheet_workspace().borrow().records().len(), 2);

        let ad_hoc = {
            let shared = app.team_workspace();
            let mut workspace = shared.borrow_mut();
            workspace.show_ad_hoc_card();
            workspace.set_card_name("Keep this draft");
            workspace.request_back();
            workspace.request_ad_hoc_card();
            workspace.card_record()
        };
        app.process_page_requests().unwrap();
        assert!(
            app.team_workspace()
                .borrow()
                .navigation_requests()
                .is_empty()
        );
        assert_eq!(app.navigation.selected_page(), PageId::Teams);
        assert_eq!(
            app.navigation.selected_tab(PageId::Teams),
            Some(TabId::Card)
        );
        assert_eq!(
            app.team_workspace().borrow().card_mode(),
            TeamCardMode::AdHoc
        );
        assert_eq!(app.team_workspace().borrow().card_record(), ad_hoc);

        {
            let shared = app.team_workspace();
            let mut workspace = shared.borrow_mut();
            workspace.request_back();
            workspace.request_open_sheet("sheet-1");
        }
        app.process_page_requests().unwrap();
        assert_eq!(app.navigation.selected_page(), PageId::Sheets);
        assert_eq!(
            app.navigation.selected_tab(PageId::Sheets),
            Some(TabId::List)
        );
        assert_eq!(app.sheets_page.selected_id(), Some("sheet-1".to_owned()));
        assert_eq!(app.team_workspace().borrow().card_record(), ad_hoc);
        assert_eq!(app.sheet_editor_page.draft().unwrap().id, "sheet-2");

        app.team_workspace().borrow_mut().request_show_card();
        app.process_page_requests().unwrap();
        assert_eq!(
            app.navigation.selected_tab(PageId::Teams),
            Some(TabId::Card)
        );
        assert_eq!(
            app.team_workspace().borrow().card_mode(),
            TeamCardMode::Selected
        );
        assert_eq!(app.team_card_page.card_team().id, "team-1");
    }

    #[test]
    fn pending_create_species_is_consumed_by_start_new_in_fifo_order() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, _, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"},{"name":"Eevee"}]"#);
        app.pokedex_page.set_selected_name("Pikachu");
        assert!(app.pokedex_page.request_create_sheet());
        app.process_page_requests().unwrap();
        assert_eq!(
            app.pending_create_sheet_species
                .as_ref()
                .map(|species| species.name.as_str()),
            Some("Pikachu")
        );
        assert!(!app.sheet_editor_page.is_editing());

        app.sheets_page.request_new_sheet();
        app.process_page_requests().unwrap();
        assert!(app.pending_create_sheet_species.is_none());
        assert_eq!(
            app.sheet_editor_page.draft().unwrap().state.chosen_pokemon,
            "Pikachu"
        );
        assert_eq!(app.sheet_workspace().borrow().pending_request_count(), 1);

        // The later list NewSheet request was requeued, not drained recursively
        // or allowed to steal the older Pokédex species.
        app.process_page_requests().unwrap();
        assert_eq!(app.sheet_workspace().borrow().pending_request_count(), 0);
        assert!(
            app.sheet_editor_page
                .draft()
                .unwrap()
                .state
                .chosen_pokemon
                .is_empty()
        );
    }

    #[test]
    fn deferred_new_sheet_preserves_fifo_order_ahead_of_edit_sheet() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut existing = test_sheet("sheet-1", "Existing");
        insert_sheet(&paths, &mut existing);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        // An older Pokédex creation is waiting in the handoff slot.
        app.pokedex_page.set_selected_name("Pikachu");
        assert!(app.pokedex_page.request_create_sheet());
        app.process_page_requests().unwrap();
        assert!(app.pending_create_sheet_species.is_some());

        // Queue [NewSheet, EditSheet] behind the pending Pokédex creation.
        {
            let shared = app.sheet_workspace();
            let mut workspace = shared.borrow_mut();
            workspace.request_new_sheet("FolderA");
            assert!(workspace.request_edit("sheet-1"));
        }
        app.process_page_requests().unwrap();

        // The NewSheet request deferred to keep the older Pokédex draft first;
        // the EditSheet suffix must NOT have been processed ahead of it.
        assert_eq!(
            app.sheet_editor_page.draft().unwrap().state.chosen_pokemon,
            "Pikachu",
            "the deferred NewSheet must not let EditSheet jump ahead of it"
        );
        assert_eq!(app.sheet_workspace().borrow().pending_request_count(), 2);

        // Next pass drains them in the original FIFO order: NewSheet, then Edit.
        app.process_page_requests().unwrap();
        assert_eq!(app.sheet_workspace().borrow().pending_request_count(), 0);
        assert_eq!(
            app.sheet_editor_page.draft().unwrap().id,
            "sheet-1",
            "EditSheet runs after the deferred NewSheet, preserving order"
        );
    }

    #[test]
    fn edit_request_for_deleted_sheet_reports_error_instead_of_stale_fallback() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut existing = test_sheet("sheet-1", "Existing");
        insert_sheet(&paths, &mut existing);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        // Queue an edit, then remove the record before the queue is drained.
        assert!(app.sheet_workspace().borrow_mut().request_edit("sheet-1"));
        app.sheet_workspace().borrow_mut().delete_record("sheet-1");

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("no longer exists"),
            "unexpected error: {error}"
        );
        assert!(
            !app.sheet_editor_page.is_editing(),
            "a deleted sheet must not reopen from the stale queued snapshot"
        );
        assert!(app.notifications.iter().any(|notification| {
            notification.kind == NotificationKind::Error
                && notification.message.contains("no longer exists")
        }));
    }

    #[test]
    fn add_to_team_failure_is_retained_and_retries_after_target_exists() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        app.sheet_workspace()
            .borrow_mut()
            .add_record(test_sheet("sheet-1", "Sparky"));
        app.process_page_requests().unwrap();
        app.sheets_page.set_selection(Some("sheet-1"));
        app.sheets_page.request_add_to_team("missing", 2).unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(error.contains("Team 'missing' no longer exists"));
        assert_eq!(app.pending_team_assignment_count(), 1);
        assert!(!team_file(&paths, "missing").exists());
        assert!(app.sheet_workspace().borrow().record("sheet-1").is_some());

        {
            let shared = app.team_workspace();
            let mut workspace = shared.borrow_mut();
            workspace
                .records_mut()
                .push(test_team("missing", "Recovered"));
            workspace.mark_dirty("missing");
            workspace.new_ad_hoc_card();
            workspace.set_card_name("Still unsaved");
        }
        app.process_page_requests().unwrap();
        assert_eq!(app.pending_team_assignment_count(), 0);
        let team = app
            .services()
            .unwrap()
            .library()
            .teams
            .get("missing")
            .unwrap()
            .unwrap();
        assert_eq!(
            team.slots[2].as_ref().unwrap().card_id.as_deref(),
            Some("sheet-1")
        );
        assert_eq!(
            app.team_workspace().borrow().card_mode(),
            TeamCardMode::AdHoc
        );
        assert_eq!(
            app.team_workspace().borrow().card_team().name,
            "Still unsaved"
        );
    }

    #[test]
    fn exit_flushes_editor_list_teams_and_settings_but_not_ad_hoc_cards() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut existing = test_sheet("existing", "Existing");
        insert_sheet(&paths, &mut existing);
        let existing_timestamp = existing.updated_at;
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);
        app.sheet_workspace()
            .borrow_mut()
            .update_play("existing", |play| play.current_hp = Some(9));
        app.sheet_editor_page.start_new(None, "Exit Folder");
        assert!(app.sheet_editor_page.select_species_by_name("Pikachu"));
        app.sheet_editor_page.set_nickname("Exit New");
        let new_id = app.sheet_editor_page.draft().unwrap().id.clone();
        let team_id = app.teams_page.create_team("Saved Team");
        {
            let shared = app.team_workspace();
            let mut workspace = shared.borrow_mut();
            workspace.new_ad_hoc_card();
            workspace.set_card_name("Do Not Save");
        }
        app.sheets_page.set_sorting(SheetSortKey::Pokemon, true);
        app.navigation.select_tab(PageId::Teams, TabId::Card);

        <StudioApp as eframe::App>::on_exit(&mut app, None);
        assert!(!app.sheet_editor_page.is_dirty());
        assert!(sheet_file(&paths, &new_id).is_file());
        assert!(team_file(&paths, &team_id).is_file());
        let library = UserLibrary::new(&paths).unwrap();
        assert_eq!(library.sheets.list().unwrap().len(), 2);
        assert_eq!(library.teams.list().unwrap().len(), 1);
        let existing = library.sheets.get("existing").unwrap().unwrap();
        assert_eq!(existing.play.as_ref().unwrap().current_hp, Some(9));
        assert_eq!(existing.updated_at, existing_timestamp);
        let settings = AppSettings::load(paths.settings_file());
        assert_eq!(settings.sheet_sort, SheetSortKey::Pokemon);
        assert!(settings.sheet_sort_descending);
        assert_eq!(
            settings.section_views.get("teams").map(String::as_str),
            Some("card")
        );
    }

    #[test]
    fn exit_save_persists_a_manual_mode_editor_draft() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        // A manual-mode dirty editor draft (auto-save off) is not written by
        // automatic persistence, so it must block a silent close.
        app.sheet_editor_page.start_new(None, "Folder");
        app.sheet_editor_page.set_auto_save(false);
        assert!(app.sheet_editor_page.select_species_by_name("Pikachu"));
        app.sheet_editor_page.set_nickname("Manual Draft");
        let id = app.sheet_editor_page.draft().unwrap().id.clone();
        assert!(app.sheet_editor_page.is_dirty());
        assert!(
            app.has_unsaved_manual_draft(),
            "a manual-mode draft must be detected as unsaved work"
        );

        // "Save & Close" persists the draft and clears the unsaved state.
        app.exit_confirm_save().unwrap();
        assert!(!app.has_unsaved_manual_draft());
        assert!(!app.sheet_editor_page.is_dirty());
        assert!(sheet_file(&paths, &id).is_file());
        let saved = UserLibrary::new(&paths)
            .unwrap()
            .sheets
            .get(&id)
            .unwrap()
            .unwrap();
        assert_eq!(saved.nickname, "Manual Draft");
    }

    #[test]
    fn exit_save_failure_retains_the_draft_then_retries() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        app.sheet_editor_page.start_new(None, "Folder");
        app.sheet_editor_page.set_auto_save(false);
        assert!(app.sheet_editor_page.select_species_by_name("Pikachu"));
        app.sheet_editor_page.set_nickname("Retry Draft");
        let id = app.sheet_editor_page.draft().unwrap().id.clone();

        // Force the save to fail; the close must not proceed and the draft is
        // retained rather than lost.
        fs::remove_dir_all(paths.sheets()).unwrap();
        fs::write(paths.sheets(), "blocking file").unwrap();
        assert!(
            app.exit_confirm_save().is_err(),
            "a failing save must not confirm the close"
        );
        assert!(app.has_unsaved_manual_draft());
        assert!(app.sheet_editor_page.is_dirty());
        assert_eq!(
            app.sheet_editor_page.draft().unwrap().nickname,
            "Retry Draft"
        );

        // Once the I/O failure clears, the retry persists the draft.
        fs::remove_file(paths.sheets()).unwrap();
        fs::create_dir_all(paths.sheets()).unwrap();
        app.exit_confirm_save().unwrap();
        assert!(!app.has_unsaved_manual_draft());
        assert!(sheet_file(&paths, &id).is_file());
    }

    #[test]
    fn exit_discard_abandons_unsaved_work_and_on_exit_never_saves() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Original");
        sheet.play = Some(SheetPlayState {
            current_hp: Some(10),
            ..SheetPlayState::default()
        });
        insert_sheet(&paths, &mut sheet);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        app.sheet_workspace()
            .borrow_mut()
            .update_play("sheet-1", |play| play.current_hp = Some(9));
        assert!(app.sheet_workspace().borrow().is_dirty_id("sheet-1"));

        // "Discard & Close" marks the exit as explicit-discard.
        app.exit_confirm_discard();
        assert!(app.exit_discard);
        assert!(app.exit_allow_close);
        assert!(!app.exit_dialog_open);

        // on_exit is only a best-effort fallback and must not save after an
        // explicit discard.
        <StudioApp as eframe::App>::on_exit(&mut app, None);
        let on_disk = UserLibrary::new(&paths)
            .unwrap()
            .sheets
            .get("sheet-1")
            .unwrap()
            .unwrap();
        assert_eq!(
            on_disk.play.as_ref().unwrap().current_hp,
            Some(10),
            "an explicit discard must not persist the abandoned edit"
        );
    }

    #[test]
    fn flush_aggregates_editor_sheet_team_and_settings_errors_after_saving_other_pages() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        let mut taken = test_sheet("taken", "Taken");
        insert_sheet(&paths, &mut taken);
        app.sheet_editor_page.start_new(None, "");
        assert!(app.sheet_editor_page.select_species_by_name("Pikachu"));
        app.sheet_editor_page.set_nickname("Collision");
        app.sheet_editor_page.draft_mut().unwrap().id = "taken".to_owned();
        app.sheet_editor_page.request_save().unwrap();
        app.sheet_workspace()
            .borrow_mut()
            .add_record(test_sheet("bad/id", "Invalid"));
        let blank_team = app.teams_page.create_team("");
        app.encounters_page
            .zones_mut()
            .push(test_zone("zone-valid", "Valid Zone", "Region"));
        app.sheets_page.set_sorting(SheetSortKey::Updated, true);
        fs::create_dir_all(paths.settings_file()).unwrap();

        let error = app.flush_persistence().unwrap_err();
        assert!(error.contains("Could not save sheet"), "{error}");
        assert!(error.contains("invalid id"), "{error}");
        assert!(error.contains("without a name"), "{error}");
        assert!(error.contains("Could not save settings"), "{error}");
        assert!(app.sheet_editor_page.is_dirty());
        assert!(app.sheet_workspace().borrow().is_dirty_id("bad/id"));
        assert!(app.team_workspace().borrow().is_dirty_id(&blank_team));
        assert!(paths.zones().join("zone-valid.json").is_file());
    }

    #[test]
    fn item_wiki_activation_scans_shared_shops_without_losing_dirty_edits() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        {
            let shared = app.shop_workspace();
            let mut workspace = shared.borrow_mut();
            let index = workspace.create_shop("Market");
            let shop_id = workspace.shops()[index].id.clone();
            workspace
                .add_item(&shop_id, test_shop_item("Potion"))
                .unwrap();
        }
        app.flush_persistence().unwrap();

        let draft_id = app.item_wiki_page.add_item(WikiItem {
            name: "Draft item".to_owned(),
            effect: "unsaved effect".to_owned(),
            ..WikiItem::default()
        });
        app.navigation.select_page(PageId::ItemWiki);
        app.process_page_requests().unwrap();

        assert!(!app.item_wiki_page.is_dirty());
        assert_eq!(
            app.item_wiki_page
                .book()
                .items
                .iter()
                .find(|item| item.id == draft_id)
                .unwrap()
                .effect,
            "unsaved effect"
        );
        assert!(
            app.item_wiki_page
                .book()
                .find_item(Some("Potion"))
                .is_some()
        );
        assert_eq!(
            app.item_wiki_page.picture_root(),
            Some(paths.item_wiki().join("images").as_path())
        );
        assert_eq!(
            app.item_wiki_page.shop_picture_root(),
            Some(paths.shops().join("images").as_path())
        );
        assert!(app.item_wiki_page.store().is_some());
        let saved = ItemWikiStore::new(paths.item_wiki()).load();
        assert!(saved.find_item(Some("Draft item")).is_some());
        assert!(saved.find_item(Some("Potion")).is_some());

        // Leaving and returning activates a fresh scan, while an unchanged
        // shop remains a no-op and does not create another dirty document.
        app.navigation.select_page(PageId::Sheets);
        app.process_page_requests().unwrap();
        egui::__run_test_ui(|ui| app.show_page_body(ui, PageId::ItemWiki, None));
        app.flush_persistence().unwrap();
        assert!(!app.item_wiki_page.is_dirty());
        assert_eq!(app.item_wiki_page.book().items.len(), 2);
    }

    #[test]
    fn item_wiki_save_reload_and_exit_use_the_native_store() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        app.item_wiki_page.create_section("General").unwrap();
        let id = app.item_wiki_page.add_item(WikiItem {
            name: "Persistent item".to_owned(),
            section: "General".to_owned(),
            description: "saved through the shell".to_owned(),
            ..WikiItem::default()
        });
        app.flush_persistence().unwrap();
        let expected = app.item_wiki_page.book().clone();
        assert!(!app.item_wiki_page.is_dirty());
        assert_eq!(app.services().unwrap().item_wiki_book(), &expected);
        assert_eq!(ItemWikiStore::new(paths.item_wiki()).load(), expected);

        app.reload_game_data().unwrap();
        assert_eq!(app.item_wiki_page.book(), &expected);
        assert!(!app.item_wiki_page.is_dirty());
        let restored = reloaded_app(&paths);
        assert_eq!(restored.item_wiki_page.book(), &expected);
        assert!(!restored.item_wiki_page.is_dirty());

        assert!(app.item_wiki_page.set_item_effect(&id, "exit edit"));
        <StudioApp as eframe::App>::on_exit(&mut app, None);
        assert!(!app.item_wiki_page.is_dirty());
        assert_eq!(
            ItemWikiStore::new(paths.item_wiki())
                .load()
                .items
                .iter()
                .find(|item| item.id == id)
                .unwrap()
                .effect,
            "exit edit"
        );
    }

    #[test]
    fn failed_item_wiki_save_retains_dirty_book_service_snapshot_and_error() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        let previous_service = app.services().unwrap().item_wiki_book().clone();
        app.item_wiki_page.add_item(WikiItem {
            name: "Must remain dirty".to_owned(),
            ..WikiItem::default()
        });
        let expected = app.item_wiki_page.book().clone();
        let items_file = paths.item_wiki().join("items.json");
        fs::create_dir_all(paths.item_wiki()).unwrap();
        fs::create_dir(&items_file).unwrap();
        app.set_theme_mode(&Context::default(), ThemeMode::Light);

        let error = app.flush_persistence().unwrap_err();
        assert!(error.contains("Could not save the item wiki"), "{error}");
        assert!(app.item_wiki_page.is_dirty());
        assert_eq!(app.item_wiki_page.book(), &expected);
        assert_eq!(app.services().unwrap().item_wiki_book(), &previous_service);
        assert!(app.item_wiki_page.error_message().is_some());
        assert_eq!(
            AppSettings::load(paths.settings_file()).theme,
            "Light",
            "wiki failure does not short-circuit the aggregated settings flush"
        );

        fs::remove_dir(&items_file).unwrap();
        app.flush_persistence().unwrap();
        assert!(!app.item_wiki_page.is_dirty());
        assert_eq!(app.services().unwrap().item_wiki_book(), &expected);
        assert_eq!(ItemWikiStore::new(paths.item_wiki()).load(), expected);
    }

    #[test]
    fn item_wiki_image_cleanup_does_not_touch_the_shop_image_lifetime() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        let source = temp.path().join("item.png");
        write_test_png(&source, 40);
        let wiki_id = app.item_wiki_page.add_item(WikiItem {
            name: "Wiki picture".to_owned(),
            ..WikiItem::default()
        });
        let wiki_picture = app
            .item_wiki_page
            .set_item_picture_from_file(&wiki_id, &source)
            .unwrap();
        let shop_picture = {
            let shared = app.shop_workspace();
            let mut workspace = shared.borrow_mut();
            let index = workspace.create_shop("Picture mart");
            let shop_id = workspace.shops()[index].id.clone();
            workspace
                .add_item(&shop_id, test_shop_item("Shop picture"))
                .unwrap();
            workspace
                .set_item_picture_from_file(&shop_id, 0, &source)
                .unwrap()
        };
        app.flush_persistence().unwrap();
        let wiki_image = paths.item_wiki().join("images").join(&wiki_picture);
        let shop_image = paths.shops().join("images").join(&shop_picture);
        assert!(wiki_image.is_file());
        assert!(shop_image.is_file());
        let wiki_unused = paths.item_wiki().join("images/wiki-unused.png");
        let shop_unused = paths.shops().join("images/shop-unused.png");
        fs::write(&wiki_unused, [1]).unwrap();
        fs::write(&shop_unused, [2]).unwrap();

        assert!(app.item_wiki_page.delete_item(&wiki_id));
        app.flush_persistence().unwrap();
        assert!(!wiki_image.exists());
        assert!(!wiki_unused.exists());
        assert!(shop_image.exists(), "wiki cleanup removed a shop picture");
        assert!(
            shop_unused.exists(),
            "wiki cleanup ran the shop store's cleanup"
        );

        let startup_wiki_unused = paths.item_wiki().join("images/startup-unused.png");
        let startup_shop_unused = paths.shops().join("images/startup-unused.png");
        fs::write(&startup_wiki_unused, [3]).unwrap();
        fs::write(&startup_shop_unused, [4]).unwrap();
        let _ = reloaded_app(&paths);
        assert!(!startup_wiki_unused.exists());
        assert!(startup_shop_unused.exists());
    }

    #[test]
    fn settings_theme_and_image_base_url_persist_and_reinject() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        app.set_settings_theme(&Context::default(), ThemeMode::Light)
            .unwrap();
        app.set_image_base_url("  https://images.example/  ")
            .unwrap();
        let saved = AppSettings::load(paths.settings_file());
        assert_eq!(saved.theme, "Light");
        assert_eq!(saved.image_base_url, "https://images.example/");
        assert_eq!(
            app.sheet_workspace().borrow().image_base_url(),
            "https://images.example/"
        );

        app.set_image_base_url("   ").unwrap();
        assert_eq!(
            AppSettings::load(paths.settings_file()).image_base_url,
            pokemon_rpg_studio_core::export::DEFAULT_IMAGE_BASE_URL
        );
        let restored = reloaded_app(&paths);
        assert_eq!(restored.theme_mode, ThemeMode::Light);
        assert_eq!(
            restored.sheet_workspace().borrow().image_base_url(),
            pokemon_rpg_studio_core::export::DEFAULT_IMAGE_BASE_URL
        );
        assert!(settings::FLUSH_DESCRIPTION.contains("Item Wiki"));
    }

    #[test]
    fn website_import_flushes_current_pages_and_refreshes_clean_snapshots() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        let draft_id = app.teams_page.create_team("Unsaved draft");
        let sheet = test_sheet("import-sheet", "Imported sheet");
        let team = test_team("import-team", "Imported team");
        let zone = test_zone("import-zone", "Imported zone", "Imported/Folder");
        let payload = serde_json::Value::Array(vec![
            serde_json::to_value(&sheet).unwrap(),
            serde_json::to_value(&team).unwrap(),
            serde_json::to_value(&zone).unwrap(),
        ]);
        let import_file = temp.path().join("website-import.json");
        fs::write(
            &import_file,
            serde_json::to_string_pretty(&payload).unwrap(),
        )
        .unwrap();

        let report = app.import_website_path(&import_file).unwrap();
        assert_eq!((report.sheets, report.teams, report.zones), (1, 1, 1));
        assert!(
            app.sheets_page
                .records()
                .iter()
                .any(|record| record.id == sheet.id)
        );
        assert!(
            app.encounters_page
                .zones()
                .iter()
                .any(|record| record.id == zone.id)
        );
        assert!(app.team_workspace().borrow().team(&draft_id).is_some());
        assert!(!app.team_workspace().borrow().is_dirty());
        assert!(app.team_workspace().borrow().team(&team.id).is_some());
        assert!(
            app.services()
                .unwrap()
                .library()
                .teams
                .get(&draft_id)
                .unwrap()
                .is_some(),
            "flush-before-import must save the existing automatic team draft"
        );
        assert!(
            app.services()
                .unwrap()
                .library()
                .teams
                .get(&team.id)
                .unwrap()
                .is_some()
        );

        app.flush_persistence().unwrap();
        app.reload_game_data().unwrap();
        assert!(app.team_workspace().borrow().team(&team.id).is_some());
        assert!(app.team_workspace().borrow().team(&draft_id).is_some());
        assert_eq!(
            AppSettings::load(paths.settings_file())
                .last_website_import_folder
                .as_deref(),
            Some(temp.path().to_string_lossy().as_ref())
        );
    }

    #[test]
    fn settings_export_all_uses_library_and_shop_protocols() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("export-sheet", "Exported sheet");
        let mut team = test_team("export-team", "Exported team");
        let mut zone = test_zone("export-zone", "Exported zone", "Exported");
        insert_sheet(&paths, &mut sheet);
        insert_team(&paths, &mut team);
        insert_zone(&paths, &mut zone);
        {
            let shared = app.shop_workspace();
            let mut workspace = shared.borrow_mut();
            let index = workspace.create_shop("Export mart");
            let shop_id = workspace.shops()[index].id.clone();
            workspace
                .add_item(&shop_id, test_shop_item("Potion"))
                .unwrap();
        }
        app.flush_persistence().unwrap();

        let sheets_file = temp.path().join("all-sheets.json");
        let teams_file = temp.path().join("all-teams.json");
        let zones_file = temp.path().join("all-zones.json");
        let shops_file = temp.path().join("all-shops.json");
        assert_eq!(app.export_all_sheets_to(&sheets_file).unwrap(), 1);
        assert_eq!(app.export_all_teams_to(&teams_file).unwrap(), 1);
        assert_eq!(app.export_all_zones_to(&zones_file).unwrap(), 1);
        assert_eq!(app.export_all_shops_to(&shops_file).unwrap(), 1);
        for file in [&sheets_file, &teams_file, &zones_file] {
            let value: serde_json::Value =
                serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
            assert!(value.is_array(), "{file:?} was not a library array");
            assert_eq!(value.as_array().unwrap().len(), 1);
        }
        let shops: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&shops_file).unwrap()).unwrap();
        assert_eq!(shops["Format"], "pokemon-rpg-studio/shops");
        assert_eq!(shops["Version"], 2);
        assert_eq!(shops["Shops"].as_array().unwrap().len(), 1);

        let report = app.import_website_path(&sheets_file).unwrap();
        assert_eq!(report.sheets, 1);
    }

    #[test]
    fn settings_restore_and_sprite_cache_refresh_preserve_user_files_and_drafts() {
        let temp = tempfile::tempdir().unwrap();
        let defaults = temp.path().join("DefaultData");
        write_data(&defaults, r#"[{"name":"Pikachu"}]"#);
        write_test_png(&defaults.join("images/pikachu.png"), 10);
        let (mut app, _, data, images) =
            initialized_app_with_defaults(&temp, r#"[{"name":"Custommon"}]"#, &defaults);

        assert!(
            app.services()
                .unwrap()
                .images()
                .resolve_default("Missingno")
                .is_none()
        );
        let sprite = temp.path().join("missingno.png");
        write_test_png(&sprite, 50);
        let draft_id = app.item_wiki_page.add_item(WikiItem {
            name: "Cache draft".to_owned(),
            ..WikiItem::default()
        });
        let report = app.install_sprites([&sprite]).unwrap();
        assert_eq!(report.installed, ["missingno.png"]);
        assert!(
            app.services()
                .unwrap()
                .images()
                .resolve_default("Missingno")
                .is_some()
        );
        assert!(app.item_wiki_page.is_dirty());
        assert!(
            app.item_wiki_page
                .book()
                .items
                .iter()
                .any(|item| item.id == draft_id)
        );

        write_data(&data, r#"[{"name":"Changedmon"}]"#);
        write_test_png(&images.join("pikachu.png"), 99);
        write_test_png(&images.join("user-only.png"), 77);
        let restored = app.restore_default_data().unwrap();
        assert!(
            restored
                .seeded_files
                .iter()
                .any(|name| name == "pokemon.json")
        );
        assert_eq!(app.services().unwrap().data().pokemon()[0].name, "Pikachu");
        assert_eq!(
            fs::read(images.join("pikachu.png")).unwrap(),
            fs::read(defaults.join("images/pikachu.png")).unwrap()
        );
        assert!(images.join("user-only.png").is_file());
        assert!(images.join("missingno.png").is_file());
    }

    #[test]
    fn settings_install_data_files_reloads_and_keeps_last_good_data_on_error() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, _, data, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        let updated = temp.path().join("updated");
        write_data(&updated, r#"[{"name":"Eevee"}]"#);
        let report = app
            .install_data_files([updated.join("pokemon.json")])
            .unwrap();
        assert_eq!(report.installed.len(), 1);
        assert!(report.errors.is_empty());
        assert_eq!(app.services().unwrap().data().pokemon()[0].name, "Eevee");
        assert_eq!(app.pokedex_page.data().pokemon()[0].name, "Eevee");

        // The core installer recognizes files by their actual file name.
        let invalid_named = temp.path().join("pokemon.json");
        fs::write(&invalid_named, "not JSON").unwrap();
        let report = app.install_data_files([&invalid_named]).unwrap();
        assert_eq!(report.installed.len(), 0);
        assert_eq!(report.errors.len(), 1);
        assert_eq!(app.services().unwrap().data().pokemon()[0].name, "Eevee");
        assert_eq!(
            GameData::load(&data).unwrap().pokemon()[0].name,
            "Eevee",
            "a rejected install must not replace the last good file"
        );
    }

    #[test]
    fn settings_page_renders_headlessly_with_complete_flush_text() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, _, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        egui::__run_test_ui(|ui| {
            ui.set_max_width(1000.0);
            app.show_page_body(ui, PageId::Settings, None);
        });
        assert!(settings::FLUSH_DESCRIPTION.contains("Sheets"));
        assert!(settings::FLUSH_DESCRIPTION.contains("Teams"));
        assert!(settings::FLUSH_DESCRIPTION.contains("Shops"));
        assert!(settings::FLUSH_DESCRIPTION.contains("Item Wiki"));
        assert!(settings::FLUSH_DESCRIPTION.contains("whiteboard"));
    }

    #[test]
    fn window_constants_match_the_native_contract() {
        assert_eq!(
            (DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT),
            (1280.0, 800.0)
        );
        assert_eq!((MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT), (900.0, 600.0));
        assert_eq!(APP_ID, "PokemonRpgStudio");
        assert!(APP_TITLE.contains("RPG Studio"));
    }

    #[test]
    fn corrupt_existing_sheet_read_blocks_save_and_is_never_overwritten() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Original");
        insert_sheet(&paths, &mut sheet);
        let original_bytes = fs::read(sheet_file(&paths, "sheet-1")).unwrap();
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        // A local edit is queued while the on-disk record is corrupt. The
        // corrupt record is unreadable, never a confirmed absence, so the save
        // must fail visibly and leave both the file and the dirty draft intact.
        app.sheet_workspace()
            .borrow_mut()
            .update_record("sheet-1", |record| record.nickname = "Edited".to_owned());
        fs::write(sheet_file(&paths, "sheet-1"), "not JSON").unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("Could not save sheet"),
            "unexpected error: {error}"
        );
        assert_eq!(
            fs::read_to_string(sheet_file(&paths, "sheet-1")).unwrap(),
            "not JSON",
            "the corrupt record must never be overwritten by the dirty draft"
        );
        assert!(app.sheet_workspace().borrow().is_dirty_id("sheet-1"));
        assert_eq!(
            app.sheet_baseline.get("sheet-1").unwrap().nickname,
            "Original",
            "the last-good baseline must be retained"
        );

        // Once the record is readable again the retained edit saves cleanly.
        fs::write(sheet_file(&paths, "sheet-1"), &original_bytes).unwrap();
        app.process_page_requests().unwrap();
        let saved = app
            .services()
            .unwrap()
            .library()
            .sheets
            .get("sheet-1")
            .unwrap()
            .unwrap();
        assert_eq!(saved.nickname, "Edited");
        assert!(!app.sheet_workspace().borrow().is_dirty_id("sheet-1"));
    }

    #[test]
    fn corrupt_existing_team_read_blocks_save_and_is_never_overwritten() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut team = test_team("team-1", "Alpha");
        insert_team(&paths, &mut team);
        let original_bytes = fs::read(team_file(&paths, "team-1")).unwrap();
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        app.teams_page.rename_team("team-1", "Renamed").unwrap();
        fs::write(team_file(&paths, "team-1"), "not JSON").unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("Could not save team"),
            "unexpected error: {error}"
        );
        assert_eq!(
            fs::read_to_string(team_file(&paths, "team-1")).unwrap(),
            "not JSON",
            "the corrupt record must never be overwritten by the dirty draft"
        );
        assert!(app.team_workspace().borrow().is_dirty_id("team-1"));

        fs::write(team_file(&paths, "team-1"), &original_bytes).unwrap();
        app.process_page_requests().unwrap();
        let saved = app
            .services()
            .unwrap()
            .library()
            .teams
            .get("team-1")
            .unwrap()
            .unwrap();
        assert_eq!(saved.name, "Renamed");
        assert!(!app.team_workspace().borrow().is_dirty_id("team-1"));
    }

    #[test]
    fn corrupt_zone_at_a_new_id_blocks_the_save_and_is_never_overwritten() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        // An unreadable record already occupies the id the page wants to save.
        // The collision preflight must refuse the save instead of treating the
        // corrupt file as absent and overwriting it.
        fs::write(zone_file(&paths, "zone-new"), "not JSON").unwrap();
        app.encounters_page
            .zones_mut()
            .push(test_zone("zone-new", "Forest", "Region"));
        app.encounters_page.mark_dirty();

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("Could not save zone"),
            "unexpected error: {error}"
        );
        assert_eq!(
            fs::read_to_string(zone_file(&paths, "zone-new")).unwrap(),
            "not JSON",
            "the corrupt record must never be overwritten"
        );
        assert!(
            app.encounters_page.is_dirty(),
            "the blocked zone stays dirty for a retry"
        );

        // Once the blocking record is gone the save proceeds.
        fs::remove_file(zone_file(&paths, "zone-new")).unwrap();
        app.process_page_requests().unwrap();
        assert!(zone_file(&paths, "zone-new").is_file());
        assert!(!app.encounters_page.is_dirty());
    }

    #[test]
    fn corrupt_team_read_retains_the_assignment_request_until_retry() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Sparky");
        insert_sheet(&paths, &mut sheet);
        let mut team = test_team("team-1", "Alpha");
        insert_team(&paths, &mut team);
        let original_team_bytes = fs::read(team_file(&paths, "team-1")).unwrap();
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);
        app.sheets_page.set_selection(Some("sheet-1"));

        fs::write(team_file(&paths, "team-1"), "not JSON").unwrap();
        app.sheets_page.request_add_to_team("team-1", 0).unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("Could not load the target team"),
            "unexpected error: {error}"
        );
        assert_eq!(app.pending_team_assignment_count(), 1);
        assert_eq!(
            fs::read_to_string(team_file(&paths, "team-1")).unwrap(),
            "not JSON",
            "the corrupt team must never be overwritten by the assignment"
        );

        // Once the team reads cleanly again the retained request completes.
        fs::write(team_file(&paths, "team-1"), &original_team_bytes).unwrap();
        app.process_page_requests().unwrap();
        assert_eq!(app.pending_team_assignment_count(), 0);
        let saved = app
            .services()
            .unwrap()
            .library()
            .teams
            .get("team-1")
            .unwrap()
            .unwrap();
        assert_eq!(
            saved.slots[0].as_ref().unwrap().card_id.as_deref(),
            Some("sheet-1")
        );
    }

    #[test]
    fn corrupt_sheet_read_retains_the_assignment_request_until_retry() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Sparky");
        insert_sheet(&paths, &mut sheet);
        let mut team = test_team("team-1", "Alpha");
        insert_team(&paths, &mut team);
        let original_sheet_bytes = fs::read(sheet_file(&paths, "sheet-1")).unwrap();
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);
        app.sheets_page.set_selection(Some("sheet-1"));
        let team_bytes_before = fs::read(team_file(&paths, "team-1")).unwrap();

        fs::write(sheet_file(&paths, "sheet-1"), "not JSON").unwrap();
        app.sheets_page.request_add_to_team("team-1", 0).unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("Could not load the sheet"),
            "unexpected error: {error}"
        );
        assert_eq!(app.pending_team_assignment_count(), 1);
        assert_eq!(
            fs::read_to_string(sheet_file(&paths, "sheet-1")).unwrap(),
            "not JSON",
            "the corrupt sheet must never be overwritten by the assignment"
        );
        assert_eq!(
            fs::read(team_file(&paths, "team-1")).unwrap(),
            team_bytes_before,
            "the target team must not be modified while the sheet is unreadable"
        );

        fs::write(sheet_file(&paths, "sheet-1"), &original_sheet_bytes).unwrap();
        app.process_page_requests().unwrap();
        assert_eq!(app.pending_team_assignment_count(), 0);
        let saved = app
            .services()
            .unwrap()
            .library()
            .teams
            .get("team-1")
            .unwrap()
            .unwrap();
        assert_eq!(
            saved.slots[0].as_ref().unwrap().card_id.as_deref(),
            Some("sheet-1")
        );
    }

    #[test]
    fn editor_save_with_a_corrupt_original_retains_the_draft_and_never_overwrites() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Before");
        insert_sheet(&paths, &mut sheet);
        let original_bytes = fs::read(sheet_file(&paths, "sheet-1")).unwrap();
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        assert!(app.sheet_workspace().borrow_mut().request_edit("sheet-1"));
        app.process_page_requests().unwrap();
        app.sheet_editor_page.set_auto_save(false);
        app.sheet_editor_page.set_nickname("Edited");
        app.sheet_editor_page.request_save().unwrap();

        // The original record becomes unreadable before the save is processed.
        // It must surface an error and retain the editor draft, never treat the
        // corrupt file as absent and overwrite it with the editor snapshot.
        fs::write(sheet_file(&paths, "sheet-1"), "not JSON").unwrap();
        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("Could not read sheet"),
            "unexpected error: {error}"
        );
        assert_eq!(
            fs::read_to_string(sheet_file(&paths, "sheet-1")).unwrap(),
            "not JSON",
            "the corrupt original must never be overwritten"
        );
        assert!(
            app.sheet_editor_page.is_dirty(),
            "the editor draft must be retained on failure"
        );
        assert_eq!(app.sheet_editor_page.draft().unwrap().nickname, "Edited");

        // Once the original reads cleanly again an explicit retry persists.
        fs::write(sheet_file(&paths, "sheet-1"), &original_bytes).unwrap();
        app.sheet_editor_page.request_save().unwrap();
        app.process_page_requests().unwrap();
        let saved = app
            .services()
            .unwrap()
            .library()
            .sheets
            .get("sheet-1")
            .unwrap()
            .unwrap();
        assert_eq!(saved.nickname, "Edited");
        assert!(!app.sheet_editor_page.is_dirty());
        assert!(!app.sheet_workspace().borrow().is_dirty_id("sheet-1"));
    }

    #[test]
    fn external_deletion_with_local_edits_conflicts_and_never_recreates_the_record() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Original");
        insert_sheet(&paths, &mut sheet);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        // The record is deleted outside the app after it was loaded while a
        // local edit is pending: a conflict, never a silent recreation.
        fs::remove_file(sheet_file(&paths, "sheet-1")).unwrap();
        app.sheet_workspace()
            .borrow_mut()
            .update_play("sheet-1", |play| play.current_hp = Some(9));

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("deleted outside the app"),
            "unexpected error: {error}"
        );
        assert!(
            !sheet_file(&paths, "sheet-1").exists(),
            "the conflicted record must never be recreated over the external deletion"
        );
        assert!(app.sheet_workspace().borrow().is_dirty_id("sheet-1"));
        assert_eq!(
            app.sheet_workspace()
                .borrow()
                .record("sheet-1")
                .unwrap()
                .play
                .as_ref()
                .unwrap()
                .current_hp,
            Some(9),
            "the local draft must be retained for the user to resolve"
        );
        assert!(
            app.sheet_baseline.contains_key("sheet-1"),
            "the baseline is retained so a retry still detects the conflict"
        );

        // A genuinely new record with no baseline remains saveable in the same
        // pass; the conflict stays isolated to the externally deleted record.
        app.sheet_workspace()
            .borrow_mut()
            .add_record(test_sheet("sheet-new", "Brand New"));
        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("deleted outside the app"),
            "unexpected error: {error}"
        );
        assert!(sheet_file(&paths, "sheet-new").is_file());
        assert!(!app.sheet_workspace().borrow().is_dirty_id("sheet-new"));
        assert!(app.sheet_workspace().borrow().is_dirty_id("sheet-1"));
        assert!(!sheet_file(&paths, "sheet-1").exists());
    }

    #[test]
    fn external_deletion_of_an_unchanged_record_is_adopted() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Original");
        insert_sheet(&paths, &mut sheet);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        // A raw borrow marked the record dirty without changing its content,
        // so there is no local work to protect: the external deletion is
        // adopted instead of recreated or reported as a conflict.
        fs::remove_file(sheet_file(&paths, "sheet-1")).unwrap();
        assert!(app.sheet_workspace().borrow_mut().mark_dirty("sheet-1"));

        app.process_page_requests().unwrap();
        assert!(app.sheet_workspace().borrow().record("sheet-1").is_none());
        assert!(!app.sheet_workspace().borrow().is_deleted("sheet-1"));
        assert!(!app.sheet_baseline.contains_key("sheet-1"));
        assert!(!sheet_file(&paths, "sheet-1").exists());
    }

    #[test]
    fn preflush_invalid_id_is_rejected_without_touching_disk_on_every_attempt() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        // R3 regression: an invalid workspace id must be rejected before any
        // write. Core `save` used to silently substitute a fresh GUID, so each
        // retry scattered another file across the library; the id is now
        // validated up front and no file is ever written.
        app.sheet_workspace()
            .borrow_mut()
            .add_record(test_sheet("bad/id", "Bad"));

        for attempt in 1..=2 {
            let error = app
                .flush_workspace_sheet_before_editor_save("bad/id")
                .unwrap_err();
            assert!(
                error.contains("invalid"),
                "attempt {attempt}: unexpected error: {error}"
            );
            // Nothing is acknowledged and nothing is written: the revision
            // stays dirty, the workspace record is untouched, the baseline is
            // not advanced, and repeated attempts create zero new files.
            assert!(app.sheet_workspace().borrow().is_dirty_id("bad/id"));
            assert_eq!(
                app.sheet_workspace()
                    .borrow()
                    .record("bad/id")
                    .unwrap()
                    .nickname,
                "Bad"
            );
            assert!(!app.sheet_baseline.contains_key("bad/id"));
            assert_eq!(
                fs::read_dir(paths.sheets()).unwrap().count(),
                0,
                "attempt {attempt} must not write any file"
            );
        }
    }

    #[test]
    fn preflush_never_overwrites_an_external_edit_before_editor_save() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Before");
        insert_sheet(&paths, &mut sheet);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        assert!(app.sheet_workspace().borrow_mut().request_edit("sheet-1"));
        app.process_page_requests().unwrap();
        app.sheet_editor_page.set_auto_save(false);
        app.sheet_editor_page.set_nickname("Edited");
        app.sheet_editor_page.request_save().unwrap();
        app.sheet_workspace()
            .borrow_mut()
            .update_play("sheet-1", |play| play.current_hp = Some(9));

        // An external tool edits the record after the app loaded it.
        {
            let library = UserLibrary::new(&paths).unwrap();
            let mut external = library.sheets.get("sheet-1").unwrap().unwrap();
            external.nickname = "External".to_owned();
            external.play = Some(SheetPlayState {
                current_hp: Some(50),
                ..SheetPlayState::default()
            });
            library.sheets.save_without_touch(&mut external).unwrap();
        }

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("changed outside the app"),
            "unexpected error: {error}"
        );
        // The external edit survives on disk, the newer workspace revision
        // stays dirty, and the editor draft is retained.
        let on_disk = UserLibrary::new(&paths)
            .unwrap()
            .sheets
            .get("sheet-1")
            .unwrap()
            .unwrap();
        assert_eq!(on_disk.nickname, "External");
        assert_eq!(on_disk.play.as_ref().unwrap().current_hp, Some(50));
        assert!(app.sheet_workspace().borrow().is_dirty_id("sheet-1"));
        assert_eq!(
            app.sheet_workspace()
                .borrow()
                .record("sheet-1")
                .unwrap()
                .play
                .as_ref()
                .unwrap()
                .current_hp,
            Some(9)
        );
        assert!(app.sheet_editor_page.is_dirty());
        assert_eq!(app.sheet_editor_page.draft().unwrap().nickname, "Edited");
    }

    #[test]
    fn preflush_never_recreates_an_external_deletion_before_editor_save() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Before");
        insert_sheet(&paths, &mut sheet);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        assert!(app.sheet_workspace().borrow_mut().request_edit("sheet-1"));
        app.process_page_requests().unwrap();
        app.sheet_editor_page.set_auto_save(false);
        app.sheet_editor_page.set_nickname("Edited");
        app.sheet_editor_page.request_save().unwrap();
        app.sheet_workspace()
            .borrow_mut()
            .update_play("sheet-1", |play| play.current_hp = Some(9));

        // The record is deleted outside the app while local work is pending.
        fs::remove_file(sheet_file(&paths, "sheet-1")).unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("deleted outside the app"),
            "unexpected error: {error}"
        );
        assert!(
            !sheet_file(&paths, "sheet-1").exists(),
            "the preflush must never recreate an external deletion"
        );
        assert!(app.sheet_workspace().borrow().is_dirty_id("sheet-1"));
        assert!(app.sheet_editor_page.is_dirty());
    }

    #[test]
    fn preflush_never_overwrites_corrupt_bytes_before_editor_save() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Before");
        insert_sheet(&paths, &mut sheet);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        assert!(app.sheet_workspace().borrow_mut().request_edit("sheet-1"));
        app.process_page_requests().unwrap();
        app.sheet_editor_page.set_auto_save(false);
        app.sheet_editor_page.set_nickname("Edited");
        app.sheet_editor_page.request_save().unwrap();
        app.sheet_workspace()
            .borrow_mut()
            .update_play("sheet-1", |play| play.current_hp = Some(9));

        fs::write(sheet_file(&paths, "sheet-1"), "not JSON").unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("could not be read"),
            "unexpected error: {error}"
        );
        assert_eq!(
            fs::read_to_string(sheet_file(&paths, "sheet-1")).unwrap(),
            "not JSON",
            "the preflush must never overwrite corrupt bytes"
        );
        assert!(app.sheet_workspace().borrow().is_dirty_id("sheet-1"));
        assert!(app.sheet_editor_page.is_dirty());
    }

    #[test]
    fn editor_save_conflicts_with_an_external_edit_and_retains_the_draft() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Before");
        insert_sheet(&paths, &mut sheet);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        // Clean workspace: only the editor draft holds local changes.
        assert!(app.sheet_workspace().borrow_mut().request_edit("sheet-1"));
        app.process_page_requests().unwrap();
        app.sheet_editor_page.set_auto_save(false);
        app.sheet_editor_page.set_nickname("Edited");
        app.sheet_editor_page.request_save().unwrap();

        {
            let library = UserLibrary::new(&paths).unwrap();
            let mut external = library.sheets.get("sheet-1").unwrap().unwrap();
            external.nickname = "External".to_owned();
            library.sheets.save_without_touch(&mut external).unwrap();
        }

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("changed outside the app"),
            "unexpected error: {error}"
        );
        let on_disk = UserLibrary::new(&paths)
            .unwrap()
            .sheets
            .get("sheet-1")
            .unwrap()
            .unwrap();
        assert_eq!(
            on_disk.nickname, "External",
            "the external edit must never be overwritten by the editor save"
        );
        assert!(app.sheet_editor_page.is_dirty());
        assert_eq!(app.sheet_editor_page.draft().unwrap().nickname, "Edited");
    }

    #[test]
    fn dirty_editor_baseline_survives_reload_and_still_detects_external_edits() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Before");
        insert_sheet(&paths, &mut sheet);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        assert!(app.sheet_workspace().borrow_mut().request_edit("sheet-1"));
        app.process_page_requests().unwrap();
        app.sheet_editor_page.set_auto_save(false);
        app.sheet_editor_page.set_nickname("Edited");

        let external_bytes = {
            let library = UserLibrary::new(&paths).unwrap();
            let mut external = library.sheets.get("sheet-1").unwrap().unwrap();
            external.nickname = "External".to_owned();
            library.sheets.save_without_touch(&mut external).unwrap();
            fs::read(sheet_file(&paths, "sheet-1")).unwrap()
        };

        // A reload may refresh the clean list, but it must not advance the
        // baseline belonging to the independent dirty editor draft.
        app.inject_services().unwrap();
        assert!(app.sheet_editor_page.is_dirty());
        assert_eq!(app.sheet_editor_page.draft().unwrap().nickname, "Edited");
        app.sheet_editor_page.request_save().unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(error.contains("changed outside the app"), "{error}");
        assert_eq!(
            fs::read(sheet_file(&paths, "sheet-1")).unwrap(),
            external_bytes
        );
        assert!(app.sheet_editor_page.is_dirty());
        assert_eq!(app.sheet_editor_page.draft().unwrap().nickname, "Edited");
    }

    #[test]
    fn editor_save_conflicts_with_an_external_deletion_and_retains_the_draft() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Before");
        insert_sheet(&paths, &mut sheet);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        assert!(app.sheet_workspace().borrow_mut().request_edit("sheet-1"));
        app.process_page_requests().unwrap();
        app.sheet_editor_page.set_auto_save(false);
        app.sheet_editor_page.set_nickname("Edited");
        app.sheet_editor_page.request_save().unwrap();

        fs::remove_file(sheet_file(&paths, "sheet-1")).unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("deleted outside the app"),
            "unexpected error: {error}"
        );
        assert!(
            !sheet_file(&paths, "sheet-1").exists(),
            "the editor save must never recreate an external deletion"
        );
        assert!(app.sheet_editor_page.is_dirty());
        assert_eq!(app.sheet_editor_page.draft().unwrap().nickname, "Edited");
    }

    #[test]
    fn editor_save_with_an_unchanged_draft_adopts_the_external_edit() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Before");
        insert_sheet(&paths, &mut sheet);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        // The draft carries no local changes, so an external edit is adopted
        // rather than overwritten or refused.
        assert!(app.sheet_workspace().borrow_mut().request_edit("sheet-1"));
        app.process_page_requests().unwrap();
        app.sheet_editor_page.set_auto_save(false);
        app.sheet_editor_page.request_save().unwrap();

        {
            let library = UserLibrary::new(&paths).unwrap();
            let mut external = library.sheets.get("sheet-1").unwrap().unwrap();
            external.nickname = "External".to_owned();
            library.sheets.save_without_touch(&mut external).unwrap();
        }

        app.process_page_requests().unwrap();
        assert!(
            !app.sheet_editor_page.is_dirty(),
            "the adopted snapshot is acknowledged clean"
        );
        assert_eq!(
            app.sheet_editor_page.draft().unwrap().nickname,
            "External",
            "the editor shows the adopted external content"
        );
        let on_disk = UserLibrary::new(&paths)
            .unwrap()
            .sheets
            .get("sheet-1")
            .unwrap()
            .unwrap();
        assert_eq!(on_disk.nickname, "External");
        assert_eq!(
            app.sheet_workspace()
                .borrow()
                .record("sheet-1")
                .unwrap()
                .nickname,
            "External"
        );
    }

    #[test]
    fn editor_save_with_an_invalid_new_id_is_rejected_without_writing_on_every_attempt() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        app.sheet_editor_page.start_new(None, "Folder");
        app.sheet_editor_page.set_auto_save(false);
        assert!(app.sheet_editor_page.select_species_by_name("Pikachu"));
        app.sheet_editor_page.set_nickname("Bad Id");
        app.sheet_editor_page.draft_mut().unwrap().id = "bad/id".to_owned();

        for attempt in 1..=2 {
            app.sheet_editor_page.request_save().unwrap();
            let error = app.process_page_requests().unwrap_err();
            assert!(
                error.contains("invalid"),
                "attempt {attempt}: unexpected error: {error}"
            );
            assert_eq!(
                fs::read_dir(paths.sheets()).unwrap().count(),
                0,
                "attempt {attempt} must not write any file (no GUID substitution)"
            );
            assert!(app.sheet_editor_page.is_dirty());
            assert_eq!(app.sheet_editor_page.draft().unwrap().id, "bad/id");
        }
    }

    #[test]
    fn editor_save_with_an_invalid_original_id_is_rejected_without_writing() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        let request = SheetSaveRequest {
            record: test_sheet("sheet-9", "Valid Id"),
            original_id: Some("bad/original".to_owned()),
            is_new: false,
            reason: crate::pages::sheet_editor::SheetSaveReason::Manual,
            revision: 0,
        };

        let error = app.persist_editor_save(&request).unwrap_err();
        assert!(
            error.contains("invalid original id"),
            "unexpected error: {error}"
        );
        assert_eq!(
            fs::read_dir(paths.sheets()).unwrap().count(),
            0,
            "an invalid original id must not write any file"
        );
    }

    #[test]
    fn exit_close_with_an_invalid_auto_save_draft_keeps_the_window_open_until_discard() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        // Auto-save is enabled by default, but the draft is invalid (nickname
        // without a species), so automatic persistence cannot write it.
        app.sheet_editor_page.start_new(None, "Folder");
        assert!(app.sheet_editor_page.auto_save());
        app.sheet_editor_page.set_nickname("No Species");
        assert!(app.sheet_editor_page.is_dirty());
        assert!(!app.sheet_editor_page.can_save());

        app.flush_persistence().unwrap();
        assert!(app.sheet_editor_page.is_dirty());
        assert!(
            app.has_unsaved_manual_draft(),
            "any remaining dirty draft must block a silent close, auto-save or not"
        );
        assert!(
            app.exit_confirm_save().is_err(),
            "Save must not close while the draft is invalid"
        );
        assert!(app.exit_retry().is_err());
        assert!(app.sheet_editor_page.is_dirty());
        assert_eq!(
            app.sheet_editor_page.draft().unwrap().nickname,
            "No Species"
        );
        assert_eq!(fs::read_dir(paths.sheets()).unwrap().count(), 0);

        // Explicit Discard may close, and on_exit must not save afterwards.
        app.exit_confirm_discard();
        assert!(app.exit_discard);
        assert!(app.exit_allow_close);
        assert!(!app.exit_dialog_open);
        <StudioApp as eframe::App>::on_exit(&mut app, None);
        assert_eq!(
            fs::read_dir(paths.sheets()).unwrap().count(),
            0,
            "an explicit discard must never persist the abandoned draft"
        );
    }

    #[test]
    fn close_request_with_an_invalid_auto_save_draft_cancels_the_close_and_shows_the_dialog() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, paths, _, _) = initialized_app(&temp, r#"[{"name":"Pikachu"}]"#);
        app.sheet_editor_page.start_new(None, "Folder");
        app.sheet_editor_page.set_nickname("No Species");
        assert!(!app.sheet_editor_page.can_save());

        let ctx = Context::default();
        ctx.input_mut(|input| {
            let id = input.raw.viewport_id;
            input
                .raw
                .viewports
                .get_mut(&id)
                .unwrap()
                .events
                .push(egui::ViewportEvent::Close);
        });
        app.handle_close_request(&ctx);

        assert!(app.exit_dialog_open, "the close must be intercepted");
        let commands = ctx.viewport(|viewport| viewport.commands.clone());
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::CancelClose)),
            "the native close must be cancelled, got: {commands:?}"
        );
        assert!(
            app.sheet_editor_page.is_dirty(),
            "the invalid draft must be retained"
        );
        assert!(
            app.notifications.iter().any(|notification| {
                notification.kind == NotificationKind::Error
                    && notification.message.contains("incomplete")
            }),
            "a visible validation error must be shown"
        );
        assert_eq!(fs::read_dir(paths.sheets()).unwrap().count(), 0);

        // Fixing the draft lets the Save choice persist and close.
        assert!(app.sheet_editor_page.select_species_by_name("Pikachu"));
        app.exit_confirm_save().unwrap();
        assert!(!app.sheet_editor_page.is_dirty());
        assert_eq!(fs::read_dir(paths.sheets()).unwrap().count(), 1);
    }

    #[test]
    fn team_save_conflicts_with_an_external_edit_and_retains_the_dirty_record() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut team = test_team("team-1", "Alpha");
        insert_team(&paths, &mut team);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        app.teams_page.rename_team("team-1", "Renamed").unwrap();
        {
            let library = UserLibrary::new(&paths).unwrap();
            let mut external = library.teams.get("team-1").unwrap().unwrap();
            external.name = "External".to_owned();
            library.teams.save_without_touch(&mut external).unwrap();
        }

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("changed outside the app"),
            "unexpected error: {error}"
        );
        let on_disk = UserLibrary::new(&paths)
            .unwrap()
            .teams
            .get("team-1")
            .unwrap()
            .unwrap();
        assert_eq!(
            on_disk.name, "External",
            "the external edit must never be overwritten by the team save"
        );
        assert!(app.team_workspace().borrow().is_dirty_id("team-1"));
        assert_eq!(
            app.team_workspace().borrow().team("team-1").unwrap().name,
            "Renamed"
        );
    }

    #[test]
    fn team_save_conflicts_with_an_external_deletion_and_retains_the_dirty_record() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut team = test_team("team-1", "Alpha");
        insert_team(&paths, &mut team);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        app.teams_page.rename_team("team-1", "Renamed").unwrap();
        fs::remove_file(team_file(&paths, "team-1")).unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("deleted outside the app"),
            "unexpected error: {error}"
        );
        assert!(
            !team_file(&paths, "team-1").exists(),
            "the team save must never recreate an external deletion"
        );
        assert!(app.team_workspace().borrow().is_dirty_id("team-1"));
    }

    #[test]
    fn team_save_with_only_an_external_edit_adopts_it() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut team = test_team("team-1", "Alpha");
        insert_team(&paths, &mut team);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        // A raw borrow marked the team dirty without changing content, so
        // there is no local work to protect: the external edit is adopted.
        assert!(app.team_workspace().borrow_mut().mark_dirty("team-1"));
        {
            let library = UserLibrary::new(&paths).unwrap();
            let mut external = library.teams.get("team-1").unwrap().unwrap();
            external.name = "External".to_owned();
            library.teams.save_without_touch(&mut external).unwrap();
        }

        app.process_page_requests().unwrap();
        assert!(!app.team_workspace().borrow().is_dirty_id("team-1"));
        assert_eq!(
            app.team_workspace().borrow().team("team-1").unwrap().name,
            "External"
        );
        assert_eq!(
            app.team_baseline.get("team-1").unwrap().name,
            "External",
            "the adopted snapshot becomes the new baseline"
        );
        let on_disk = UserLibrary::new(&paths)
            .unwrap()
            .teams
            .get("team-1")
            .unwrap()
            .unwrap();
        assert_eq!(on_disk.name, "External");
    }

    #[test]
    fn zone_save_conflicts_with_an_external_edit_and_retains_the_dirty_page() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut zone = test_zone("zone-1", "Forest", "Region");
        insert_zone(&paths, &mut zone);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        app.encounters_page.zones_mut()[0].name = "Edited".to_owned();
        app.encounters_page.mark_dirty();
        {
            let library = UserLibrary::new(&paths).unwrap();
            let mut external = library.zones.get("zone-1").unwrap().unwrap();
            external.name = "External".to_owned();
            library.zones.save_without_touch(&mut external).unwrap();
        }

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("changed outside the app"),
            "unexpected error: {error}"
        );
        let on_disk = UserLibrary::new(&paths)
            .unwrap()
            .zones
            .get("zone-1")
            .unwrap()
            .unwrap();
        assert_eq!(
            on_disk.name, "External",
            "the external edit must never be overwritten by the zone save"
        );
        assert!(
            app.encounters_page.is_dirty(),
            "the conflicted zone stays dirty for a retry"
        );
    }

    #[test]
    fn zone_save_conflicts_with_an_external_deletion_and_retains_the_dirty_page() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut zone = test_zone("zone-1", "Forest", "Region");
        insert_zone(&paths, &mut zone);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        app.encounters_page.zones_mut()[0].name = "Edited".to_owned();
        app.encounters_page.mark_dirty();
        fs::remove_file(zone_file(&paths, "zone-1")).unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("deleted outside the app"),
            "unexpected error: {error}"
        );
        assert!(
            !zone_file(&paths, "zone-1").exists(),
            "the zone save must never recreate an external deletion"
        );
        assert!(app.encounters_page.is_dirty());
    }

    #[test]
    fn zone_save_with_a_corrupt_existing_record_errors_and_retains_the_dirty_page() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut zone = test_zone("zone-1", "Forest", "Region");
        insert_zone(&paths, &mut zone);
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);

        app.encounters_page.zones_mut()[0].name = "Edited".to_owned();
        app.encounters_page.mark_dirty();
        fs::write(zone_file(&paths, "zone-1"), "not JSON").unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("could not be read"),
            "unexpected error: {error}"
        );
        assert_eq!(
            fs::read_to_string(zone_file(&paths, "zone-1")).unwrap(),
            "not JSON",
            "the zone save must never overwrite corrupt bytes"
        );
        assert!(app.encounters_page.is_dirty());
    }

    #[test]
    fn assignment_conflicts_with_an_external_team_edit_and_retains_the_request() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, _) = explicit_paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let mut sheet = test_sheet("sheet-1", "Sparky");
        insert_sheet(&paths, &mut sheet);
        let mut team = test_team("team-1", "Alpha");
        insert_team(&paths, &mut team);
        let original_team_bytes = fs::read(team_file(&paths, "team-1")).unwrap();
        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let mut app = StudioApp::from_services(&Context::default(), services);
        app.sheets_page.set_selection(Some("sheet-1"));

        {
            let library = UserLibrary::new(&paths).unwrap();
            let mut external = library.teams.get("team-1").unwrap().unwrap();
            external.name = "External".to_owned();
            library.teams.save_without_touch(&mut external).unwrap();
        }
        app.sheets_page.request_add_to_team("team-1", 0).unwrap();

        let error = app.process_page_requests().unwrap_err();
        assert!(
            error.contains("changed outside the app"),
            "unexpected error: {error}"
        );
        assert_eq!(app.pending_team_assignment_count(), 1);
        let on_disk = UserLibrary::new(&paths)
            .unwrap()
            .teams
            .get("team-1")
            .unwrap()
            .unwrap();
        assert_eq!(on_disk.name, "External");
        assert!(
            on_disk.slots[0].is_none(),
            "the assignment must not be written over the external edit"
        );

        // Once the team matches the baseline again the retained request
        // completes.
        fs::write(team_file(&paths, "team-1"), &original_team_bytes).unwrap();
        app.process_page_requests().unwrap();
        assert_eq!(app.pending_team_assignment_count(), 0);
        let saved = UserLibrary::new(&paths)
            .unwrap()
            .teams
            .get("team-1")
            .unwrap()
            .unwrap();
        assert_eq!(
            saved.slots[0].as_ref().unwrap().card_id.as_deref(),
            Some("sheet-1")
        );
    }
}
