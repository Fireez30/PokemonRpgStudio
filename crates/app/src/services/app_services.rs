//! Owned application services and portable game-data initialization.
//!
//! Production startup uses [`AppServices::initialize`]. Tests and portable
//! launchers can use [`AppServices::initialize_with`] or
//! [`AppServices::from_parts`] with explicit paths; neither variant reads or
//! mutates process-wide environment variables.

use std::error::Error;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use pokemon_rpg_studio_core::data::{
    DATA_FILE_NAMES, GameData, GameDataError, ImageResolver, MissingDataError,
};
use pokemon_rpg_studio_core::models::{
    AppSettings, ItemWikiBook, SettingsError, ShopBook, Whiteboard,
};
use pokemon_rpg_studio_core::rules::TypeChart;
use pokemon_rpg_studio_core::storage::{
    AppPaths, ItemWikiStore, ShopStore, StorageError, UserLibrary, WhiteboardStore,
};
use tempfile::NamedTempFile;

/// Stamp compared with the copy in the user's data folder.
pub const DATA_VERSION_FILE: &str = "data-version.txt";
/// Optional editable type-effectiveness chart.
pub const TYPE_CHART_FILE: &str = TypeChart::FILE_NAME;

/// Failures which prevent the application services from initializing.
#[derive(Debug)]
pub enum AppServicesError {
    Paths(io::Error),
    Library(StorageError),
    Data {
        data_dir: PathBuf,
        source: GameDataError,
    },
}

impl fmt::Display for AppServicesError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Paths(error) => write!(
                formatter,
                "Could not create the application folders: {error}"
            ),
            Self::Library(error) => write!(formatter, "Could not open the user library: {error}"),
            Self::Data { source, .. } => source.fmt(formatter),
        }
    }
}

impl Error for AppServicesError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Paths(error) => Some(error),
            Self::Library(error) => Some(error),
            Self::Data { source, .. } => Some(source),
        }
    }
}

impl From<StorageError> for AppServicesError {
    fn from(error: StorageError) -> Self {
        Self::Library(error)
    }
}

impl AppServicesError {
    fn data(data_dir: &Path, source: GameDataError) -> Self {
        Self::Data {
            data_dir: data_dir.to_path_buf(),
            source,
        }
    }

    fn data_io(data_dir: &Path, path: &Path, source: io::Error) -> Self {
        Self::data(
            data_dir,
            GameDataError::Io {
                path: path.to_string_lossy().into_owned(),
                source,
            },
        )
    }

    /// The structured missing-file error, when this is a missing-data failure.
    pub fn missing_data(&self) -> Option<&MissingDataError> {
        match self {
            Self::Data { source, .. } => source.missing_data(),
            _ => None,
        }
    }

    /// Data folder associated with the failure, when one was resolved.
    pub fn data_dir(&self) -> Option<&Path> {
        match self {
            Self::Data { data_dir, .. } => Some(data_dir),
            _ => None,
        }
    }
}

/// Files copied while preparing the user-visible data folder.
///
/// `seeded_*` includes both first-time copies and replacements. `updated_*`
/// contains the subset copied because the shipped data-version stamp changed.
/// Sprite names are retained in copy order; as in the reference, a name can
/// occur more than once when several default folders provide that sprite.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DataSeedReport {
    pub seeded_files: Vec<String>,
    pub updated_files: Vec<String>,
    pub seeded_sprites: Vec<String>,
    pub updated_sprites: Vec<String>,
    /// Optional type-chart, sprite, version-stamp, and discovery problems.
    /// These do not prevent an otherwise usable data snapshot from loading.
    pub warnings: Vec<String>,
}

impl DataSeedReport {
    pub fn seeded_images(&self) -> usize {
        self.seeded_sprites.len()
    }

    pub fn updated_images(&self) -> usize {
        self.updated_sprites.len()
    }

    /// True when a version update actually replaced at least one file/sprite.
    pub fn data_updated(&self) -> bool {
        !self.updated_files.is_empty() || !self.updated_sprites.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.seeded_files.is_empty() && self.seeded_sprites.is_empty()
    }
}

/// Result of validating and installing files chosen in the startup panel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DataInstallReport {
    pub installed: Vec<String>,
    pub errors: Vec<String>,
}

impl DataInstallReport {
    pub fn is_empty(&self) -> bool {
        self.installed.is_empty() && self.errors.is_empty()
    }

    /// Human-readable status suitable for the native startup panel.
    pub fn status_message(&self) -> String {
        let mut sections = Vec::new();
        if !self.installed.is_empty() {
            sections.push(format!("Installed:\n{}", self.installed.join("\n")));
        }
        if !self.errors.is_empty() {
            sections.push(format!("Could not install:\n{}", self.errors.join("\n")));
        }
        sections.join("\n\n")
    }
}

/// Sprite installation has the same per-file success/error shape as data
/// installation. The alias keeps the settings API descriptive without
/// introducing a second reporting format.
pub type SpriteInstallReport = DataInstallReport;

/// Application-wide owner for paths, reference data, settings, and stores.
///
/// Document models are loaded once at initialization. Page/persistence code
/// can access both each store and its loaded model through the explicit
/// accessors below; no global singleton is used.
#[derive(Debug)]
pub struct AppServices {
    paths: AppPaths,
    library: UserLibrary,
    settings: AppSettings,
    data: GameData,
    data_dir: PathBuf,
    images: Arc<ImageResolver>,
    shop_store: ShopStore,
    shop_book: ShopBook,
    /// Retained for the infallible compatibility constructor. Strict startup
    /// returns the original error instead of constructing a fallback snapshot.
    shop_load_error: Option<String>,
    item_wiki_store: ItemWikiStore,
    item_wiki_book: ItemWikiBook,
    item_wiki_load_error: Option<String>,
    whiteboard_store: WhiteboardStore,
    whiteboard: Whiteboard,
    /// Retained for the infallible compatibility constructor. Strict startup
    /// returns the original error instead of constructing a fallback snapshot.
    whiteboard_load_error: Option<String>,
    seed_report: DataSeedReport,
    /// Explicit default-data folders retained for the Settings restore action.
    /// `from_parts` leaves this empty; `initialize_with` records exactly the
    /// folders supplied by its caller, which keeps tempdir tests isolated.
    default_data_sources: Vec<PathBuf>,
}

impl AppServices {
    pub const DATA_VERSION_FILE: &'static str = DATA_VERSION_FILE;
    pub const DATA_FILE_NAMES: [&'static str; 3] = DATA_FILE_NAMES;

    /// Initialize from `POKEMON_RPG_STUDIO_HOME/DATA/IMAGES`, the platform user
    /// folder, and default data beside the executable/AppImage.
    pub fn initialize() -> Result<Self, AppServicesError> {
        let paths = AppPaths::from_env().map_err(AppServicesError::Paths)?;
        let defaults = Self::default_data_dirs();
        Self::initialize_with(paths, defaults)
    }

    /// Initialize with explicit paths and default-data folders.
    ///
    /// This function does not inspect `POKEMON_RPG_STUDIO_*` or `APPIMAGE`.
    /// It is therefore suitable for tempdir tests and portable launchers.
    pub fn initialize_with<I, P>(
        paths: AppPaths,
        default_data_dirs: I,
    ) -> Result<Self, AppServicesError>
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let defaults = existing_directories(default_data_dirs);
        let library = UserLibrary::new(&paths)?;
        let settings = AppSettings::load(paths.settings_file());
        let data_dir = paths.data_dir();
        let images_dir = paths.images_dir();
        let (data, seed_report) = load_with_defaults(&data_dir, &images_dir, &defaults)?;
        let images = ImageResolver::new(&images_dir);
        let mut services = Self::try_from_parts(paths, library, settings, data, images)
            .map_err(AppServicesError::Library)?;
        // GameData stores its folder as a display string; retain the exact
        // AppPaths PathBuf for path getters and subsequent reloads.
        services.data_dir = data_dir;
        services.seed_report = seed_report;
        services.default_data_sources = defaults;
        Ok(services)
    }

    /// Assemble services from explicitly constructed core owners. `images`
    /// accepts either an owned resolver or an existing `Arc<ImageResolver>`.
    ///
    /// This compatibility variant retains document-load errors and never runs
    /// image cleanup after a failed shop/wiki read. New code should prefer
    /// [`try_from_parts`](Self::try_from_parts), which returns those errors.
    /// Shop, wiki, and whiteboard documents are loaded from `paths` through
    /// their checked loads, so a corrupt document is retained as an error
    /// instead of becoming an authoritative empty snapshot; this variant
    /// performs no default-data seeding and reads no environment.
    pub fn from_parts<I>(
        paths: AppPaths,
        library: UserLibrary,
        settings: AppSettings,
        data: GameData,
        images: I,
    ) -> Self
    where
        I: Into<Arc<ImageResolver>>,
    {
        match Self::from_parts_impl(paths, library, settings, data, images, false) {
            Ok(services) => services,
            Err(error) => unreachable!("non-strict service construction returned {error}"),
        }
    }

    /// Assemble services while rejecting corrupt or unreadable shop/wiki/
    /// whiteboard documents instead of converting them into empty fallback
    /// snapshots.
    pub fn try_from_parts<I>(
        paths: AppPaths,
        library: UserLibrary,
        settings: AppSettings,
        data: GameData,
        images: I,
    ) -> Result<Self, StorageError>
    where
        I: Into<Arc<ImageResolver>>,
    {
        Self::from_parts_impl(paths, library, settings, data, images, true)
    }

    fn from_parts_impl<I>(
        paths: AppPaths,
        library: UserLibrary,
        settings: AppSettings,
        data: GameData,
        images: I,
        strict_documents: bool,
    ) -> Result<Self, StorageError>
    where
        I: Into<Arc<ImageResolver>>,
    {
        let data_dir = if data.data_dir_string().is_empty() {
            paths.data_dir()
        } else {
            data.data_dir_path().to_path_buf()
        };
        let shop_store = ShopStore::new(paths.shops());
        let (shop_book, shop_load_error) = match load_shop_book_checked(&shop_store) {
            Ok(book) => (book, None),
            Err(error) if strict_documents => return Err(error),
            Err(error) => (ShopBook::default().normalized(), Some(error.to_string())),
        };
        let item_wiki_store = ItemWikiStore::new(paths.item_wiki());
        let (item_wiki_book, item_wiki_load_error) =
            match load_item_wiki_book_checked(&item_wiki_store) {
                Ok(book) => (book, None),
                Err(error) if strict_documents => return Err(error),
                Err(error) => (
                    ItemWikiBook::default().normalized(),
                    Some(error.to_string()),
                ),
            };
        let whiteboard_store = WhiteboardStore::new(paths.whiteboard());
        let (whiteboard, whiteboard_load_error) = match load_whiteboard_checked(&whiteboard_store) {
            Ok(board) => (board, None),
            Err(error) if strict_documents => return Err(error),
            Err(error) => (Whiteboard::default().normalized(), Some(error.to_string())),
        };
        let services = Self {
            paths,
            library,
            settings,
            data,
            data_dir,
            images: images.into(),
            shop_store,
            shop_book,
            shop_load_error,
            item_wiki_store,
            item_wiki_book,
            item_wiki_load_error,
            whiteboard_store,
            whiteboard,
            whiteboard_load_error,
            seed_report: DataSeedReport::default(),
            default_data_sources: Vec::new(),
        };
        // Cleanup is permitted only after both document reads succeeded. In
        // particular, an empty compatibility fallback must never authorize
        // deletion of every referenced picture.
        if services.shop_load_error.is_none() && services.item_wiki_load_error.is_none() {
            let _ = services
                .item_wiki_store
                .delete_unused_images(&services.item_wiki_book);
        }
        Ok(services)
    }

    /// Existing default folders beside the executable and AppImage.
    pub fn default_data_dirs() -> Vec<PathBuf> {
        let executable_dir = std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf));
        let appimage = std::env::var_os("APPIMAGE")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        Self::default_data_dirs_from(executable_dir.as_deref(), appimage.as_deref())
    }

    /// Testable/default-discovery variant with no environment lookup.
    /// `appimage_file` is the path of the AppImage, not its parent folder.
    pub fn default_data_dirs_from(
        executable_dir: Option<&Path>,
        appimage_file: Option<&Path>,
    ) -> Vec<PathBuf> {
        let mut candidates = Vec::new();
        if let Some(directory) = executable_dir {
            candidates.push(directory.join("DefaultData"));
            candidates.push(directory.join("PokemonRpgStudio-data"));
        }
        if let Some(directory) = appimage_file.and_then(Path::parent) {
            // Inside an AppImage the executable folder is the read-only mount;
            // these are the writable/package-external locations beside it.
            candidates.push(directory.join("PokemonRpgStudio-data"));
            candidates.push(directory.join("DefaultData"));
        }
        existing_directories(candidates)
    }

    pub fn default_image_dirs() -> Vec<PathBuf> {
        default_image_dirs(&Self::default_data_dirs())
    }

    pub fn has_default_data() -> bool {
        Self::default_data_dirs().iter().any(|directory| {
            DATA_FILE_NAMES
                .iter()
                .all(|name| directory.join(name).is_file())
        })
    }

    /// Validate and install each selected JSON file independently. Core does
    /// the format validation in a temporary folder; only the owned atomic copy
    /// helper touches the real destination. Invalid files are reported and do
    /// not stop later files being installed.
    pub fn install_data_files<I, P>(data_dir: &Path, files: I) -> DataInstallReport
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let mut report = DataInstallReport::default();
        for file in files {
            let file = file.as_ref();
            match install_data_file_atomic(file, data_dir) {
                Ok(summary) => report.installed.push(summary),
                Err(error) => {
                    let name = file
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| file.to_string_lossy().into_owned());
                    report.errors.push(format!("{name}: {error}"));
                }
            }
        }
        report
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub fn library(&self) -> &UserLibrary {
        &self.library
    }

    pub fn settings(&self) -> &AppSettings {
        &self.settings
    }

    pub fn settings_mut(&mut self) -> &mut AppSettings {
        &mut self.settings
    }

    pub fn data(&self) -> &GameData {
        &self.data
    }

    pub fn data_mut(&mut self) -> &mut GameData {
        &mut self.data
    }

    pub fn images(&self) -> &ImageResolver {
        self.images.as_ref()
    }

    /// Share the resolver's identity and path cache with feature pages.
    /// The existing borrowed [`images`](Self::images) accessor remains available.
    pub fn shared_images(&self) -> Arc<ImageResolver> {
        Arc::clone(&self.images)
    }

    pub fn shop_store(&self) -> &ShopStore {
        &self.shop_store
    }

    pub fn shop_book(&self) -> &ShopBook {
        &self.shop_book
    }

    pub fn shop_book_mut(&mut self) -> &mut ShopBook {
        &mut self.shop_book
    }

    /// Read the native shops document without changing the last-good service
    /// snapshot. Only a genuinely missing file produces an empty book.
    pub fn read_shop_book(&self) -> Result<ShopBook, StorageError> {
        load_shop_book_checked(&self.shop_store)
    }

    /// The retained compatibility-constructor load error, if any.
    pub fn shop_load_error(&self) -> Option<&str> {
        self.shop_load_error.as_deref()
    }

    /// Reload shops transactionally. A corrupt/unreadable document returns an
    /// error and leaves both the previous snapshot and its pictures untouched.
    pub fn reload_shop_book(&mut self) -> Result<ShopBook, StorageError> {
        match self.read_shop_book() {
            Ok(loaded) => {
                self.shop_book = loaded.clone();
                self.shop_load_error = None;
                Ok(loaded)
            }
            Err(error) => {
                self.shop_load_error = Some(error.to_string());
                Err(error)
            }
        }
    }

    /// Atomically save the native `ShopBook`, check the read-back, and remove
    /// images no loaded item references. The service snapshot changes only
    /// after every step succeeds; a failed read never authorizes cleanup.
    /// Portable exchange deliberately uses ShopStore::export/import instead.
    pub fn save_shop_book(&mut self, book: &ShopBook) -> Result<ShopBook, StorageError> {
        // Do not replace an already-corrupt current document with a caller's
        // snapshot. This also makes the failure deterministic for callers
        // recovering from an external edit; the post-save read is still checked.
        if let Err(error) = self.read_shop_book() {
            self.shop_load_error = Some(error.to_string());
            return Err(error);
        }
        self.shop_store.save(book)?;
        let loaded = match self.read_shop_book() {
            Ok(loaded) => loaded,
            Err(error) => {
                self.shop_load_error = Some(error.to_string());
                return Err(error);
            }
        };
        self.shop_store.delete_unused_images(&loaded)?;
        self.shop_book = loaded;
        self.shop_load_error = None;
        Ok(self.shop_book.clone())
    }

    pub fn item_wiki_store(&self) -> &ItemWikiStore {
        &self.item_wiki_store
    }

    pub fn item_wiki_book(&self) -> &ItemWikiBook {
        &self.item_wiki_book
    }

    pub fn item_wiki_book_mut(&mut self) -> &mut ItemWikiBook {
        &mut self.item_wiki_book
    }

    /// Read the native Item Wiki document without changing the last-good
    /// service snapshot or touching either image directory.
    pub fn read_item_wiki_book(&self) -> Result<ItemWikiBook, StorageError> {
        load_item_wiki_book_checked(&self.item_wiki_store)
    }

    /// The retained compatibility-constructor load error, if any.
    pub fn item_wiki_load_error(&self) -> Option<&str> {
        self.item_wiki_load_error.as_deref()
    }

    /// Reload the wiki transactionally, preserving the last-good snapshot on
    /// any read/parse failure. This does not touch the shop document/images.
    pub fn reload_item_wiki_book(&mut self) -> Result<ItemWikiBook, StorageError> {
        match self.read_item_wiki_book() {
            Ok(loaded) => {
                self.item_wiki_book = loaded.clone();
                self.item_wiki_load_error = None;
                Ok(loaded)
            }
            Err(error) => {
                self.item_wiki_load_error = Some(error.to_string());
                Err(error)
            }
        }
    }

    /// Save and check the wiki read-back, then remove only unreferenced files
    /// below `wiki/images`. The previous service snapshot is retained on any
    /// error; shop pictures remain independent.
    pub fn save_item_wiki_book(
        &mut self,
        book: &ItemWikiBook,
    ) -> Result<ItemWikiBook, StorageError> {
        if let Err(error) = self.read_item_wiki_book() {
            self.item_wiki_load_error = Some(error.to_string());
            return Err(error);
        }
        self.item_wiki_store.save(book)?;
        let loaded = match self.read_item_wiki_book() {
            Ok(loaded) => loaded,
            Err(error) => {
                self.item_wiki_load_error = Some(error.to_string());
                return Err(error);
            }
        };
        self.item_wiki_store.delete_unused_images(&loaded)?;
        self.item_wiki_book = loaded;
        self.item_wiki_load_error = None;
        Ok(self.item_wiki_book.clone())
    }

    /// Best-effort startup/maintenance cleanup for the wiki's own images. A
    /// retained load error blocks cleanup even if the compatibility snapshot
    /// is empty, so a failed read can never delete all referenced pictures.
    pub fn cleanup_item_wiki_images(&self) -> Result<(), StorageError> {
        if let Some(error) = &self.item_wiki_load_error {
            return Err(StorageError::InvalidImport(format!(
                "Item Wiki image cleanup was skipped because the document could not be loaded: {error}"
            )));
        }
        self.item_wiki_store
            .delete_unused_images(&self.item_wiki_book)
    }

    pub fn whiteboard_store(&self) -> &WhiteboardStore {
        &self.whiteboard_store
    }

    pub fn whiteboard(&self) -> &Whiteboard {
        &self.whiteboard
    }

    pub fn whiteboard_mut(&mut self) -> &mut Whiteboard {
        &mut self.whiteboard
    }

    /// Read the native whiteboard document without changing the last-good
    /// service snapshot or touching the board's images. Only a genuinely
    /// missing file produces an empty board.
    pub fn read_whiteboard(&self) -> Result<Whiteboard, StorageError> {
        load_whiteboard_checked(&self.whiteboard_store)
    }

    /// The retained compatibility-constructor load error, if any.
    pub fn whiteboard_load_error(&self) -> Option<&str> {
        self.whiteboard_load_error.as_deref()
    }

    /// Reload the whiteboard transactionally. A corrupt/unreadable document
    /// returns an error and leaves the previous snapshot and its pictures
    /// untouched; this does not touch the shop or wiki documents.
    pub fn reload_whiteboard(&mut self) -> Result<Whiteboard, StorageError> {
        match self.read_whiteboard() {
            Ok(loaded) => {
                self.whiteboard = loaded.clone();
                self.whiteboard_load_error = None;
                Ok(loaded)
            }
            Err(error) => {
                self.whiteboard_load_error = Some(error.to_string());
                Err(error)
            }
        }
    }

    pub fn seed_report(&self) -> &DataSeedReport {
        &self.seed_report
    }

    pub fn seeded_files(&self) -> &[String] {
        &self.seed_report.seeded_files
    }

    pub fn updated_files(&self) -> &[String] {
        &self.seed_report.updated_files
    }

    pub fn seeded_images(&self) -> usize {
        self.seed_report.seeded_images()
    }

    pub fn updated_images(&self) -> usize {
        self.seed_report.updated_images()
    }

    pub fn data_updated(&self) -> bool {
        self.seed_report.data_updated()
    }

    pub fn warnings(&self) -> &[String] {
        &self.seed_report.warnings
    }

    pub fn user_dir(&self) -> &Path {
        self.paths.root()
    }

    pub fn root_dir(&self) -> &Path {
        self.user_dir()
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn images_dir(&self) -> &Path {
        self.images.images_dir()
    }

    pub fn settings_file(&self) -> PathBuf {
        self.paths.settings_file()
    }

    pub fn sheets_dir(&self) -> PathBuf {
        self.paths.sheets()
    }

    pub fn teams_dir(&self) -> PathBuf {
        self.paths.teams()
    }

    pub fn zones_dir(&self) -> PathBuf {
        self.paths.zones()
    }

    pub fn shops_dir(&self) -> PathBuf {
        self.paths.shops()
    }

    pub fn item_wiki_dir(&self) -> PathBuf {
        self.paths.item_wiki()
    }

    pub fn item_wiki_images_dir(&self) -> PathBuf {
        self.item_wiki_store.images_directory()
    }

    pub fn shop_images_dir(&self) -> PathBuf {
        self.shop_store.images_directory()
    }

    /// Default folders captured by `initialize_with`, used only by an
    /// explicit Restore Default Data action.
    pub fn default_data_sources(&self) -> &[PathBuf] {
        &self.default_data_sources
    }

    pub fn has_restorable_default_data(&self) -> bool {
        self.default_data_sources.iter().any(|directory| {
            DATA_FILE_NAMES
                .iter()
                .all(|name| directory.join(name).is_file())
        })
    }

    pub fn whiteboard_dir(&self) -> PathBuf {
        self.paths.whiteboard()
    }

    /// Persist the current settings to this service's explicit user folder.
    pub fn save_settings(&self) -> Result<(), SettingsError> {
        self.settings.save(self.paths.settings_file())
    }

    /// Add or replace sprites one file at a time. Core validates/stages each
    /// file in a temporary folder and the owned atomic helper performs the
    /// only real destination replacement. A bad file does not prevent later
    /// files from being installed; successful copies invalidate the resolver.
    pub fn install_sprites<I, P>(&self, files: I) -> SpriteInstallReport
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let mut report = SpriteInstallReport::default();
        for file in files {
            let file = file.as_ref();
            match install_sprite_atomic(file, self.images_dir()) {
                Ok(name) => report.installed.push(name),
                Err(error) => {
                    let name = file
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| file.to_string_lossy().into_owned());
                    report.errors.push(format!("{name}: {error}"));
                }
            }
        }
        if !report.installed.is_empty() {
            self.images.clear_cache();
        }
        report
    }

    /// Restore the required data files, optional type chart, version stamp,
    /// and shipped sprites from the explicit default folders. User-only files
    /// and sprites are retained. The in-memory data snapshot and resolver
    /// cache change only after the restored data loads successfully.
    pub fn restore_default_data(&mut self) -> Result<DataSeedReport, AppServicesError> {
        if !self.has_restorable_default_data() {
            return Err(AppServicesError::data(
                &self.data_dir,
                GameDataError::InvalidData(
                    "No default data was found next to the application.".to_owned(),
                ),
            ));
        }
        let (data, report) = restore_with_defaults(
            &self.data_dir,
            self.images_dir(),
            &self.default_data_sources,
        )?;
        self.data = data;
        self.images.clear_cache();
        self.seed_report = report.clone();
        Ok(report)
    }

    /// Reload data without discarding the last good snapshot or its resolver
    /// cache on failure. Successful reloads invalidate resolved sprite paths.
    pub fn reload_game_data(&mut self) -> Result<(), GameDataError> {
        let loaded = GameData::load(&self.data_dir)?;
        self.data = loaded;
        self.images.clear_cache();
        Ok(())
    }

    /// Forget resolved sprite hits and misses after files change on disk.
    pub fn refresh_sprites(&self) {
        self.images.clear_cache();
    }
}

/// Validate a data file with the core protocol in isolation, then replace the
/// real destination only through the owned sibling-temp atomic copy helper.
fn install_data_file_atomic(source: &Path, data_dir: &Path) -> Result<String, String> {
    let metadata = fs::metadata(source)
        .map_err(|error| format!("Could not read {}: {error}", source.display()))?;
    if !metadata.is_file() {
        return Err(format!("{} is not a regular file", source.display()));
    }
    let staging = tempfile::tempdir()
        .map_err(|error| format!("Could not create a data staging folder: {error}"))?;
    let summary =
        GameData::install_data_file(source, staging.path()).map_err(|error| error.to_string())?;
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_lowercase();
    let staged = staging.path().join(&name);
    let target = data_dir.join(&name);
    if !staged.is_file() {
        return Err(format!(
            "Core validation did not stage {}",
            source.display()
        ));
    }
    if !paths_equal(source, &target) {
        atomic_copy(&staged, &target)
            .map_err(|error| format!("Could not replace {}: {error}", target.display()))?;
    }
    Ok(summary)
}

/// Validate/stage a sprite with the core naming rules, then atomically install
/// the staged bytes. The core's direct-to-destination copy is never used here.
fn install_sprite_atomic(source: &Path, images_dir: &Path) -> Result<String, String> {
    let metadata = fs::metadata(source)
        .map_err(|error| format!("Could not read {}: {error}", source.display()))?;
    if !metadata.is_file() {
        return Err(format!("{} is not a regular file", source.display()));
    }
    let staging = tempfile::tempdir()
        .map_err(|error| format!("Could not create a sprite staging folder: {error}"))?;
    let name =
        ImageResolver::install_image(source, staging.path()).map_err(|error| error.to_string())?;
    let staged = staging.path().join(&name);
    let target = images_dir.join(&name);
    if !staged.is_file() {
        return Err(format!(
            "Core validation did not stage {}",
            source.display()
        ));
    }
    if !paths_equal(source, &target) {
        atomic_copy(&staged, &target)
            .map_err(|error| format!("Could not replace {}: {error}", target.display()))?;
    }
    Ok(name)
}

/// Checked shop loads distinguish a missing document from corruption and use
/// the core BOM-aware decoder. Only a successful load may authorize cleanup.
fn load_shop_book_checked(store: &ShopStore) -> Result<ShopBook, StorageError> {
    store.load_checked()
}

/// Checked wiki loads preserve the last-good snapshot on every read/parse
/// error; the compatibility `load()` fallback is deliberately not used here.
fn load_item_wiki_book_checked(store: &ItemWikiStore) -> Result<ItemWikiBook, StorageError> {
    store.load_checked()
}

/// Checked whiteboard loads distinguish a missing board from a corrupt or
/// unreadable one (including non-UTF-8 text such as UTF-16, which the
/// BOM-aware decoder reads like the reference application). The compatibility
/// `load()` fallback is deliberately not used here, so a failed read can never
/// authorize an empty replacement of the last-good snapshot.
fn load_whiteboard_checked(store: &WhiteboardStore) -> Result<Whiteboard, StorageError> {
    store.load_checked()
}

/// Force a default-data restore through the same validated staging and atomic
/// copy helpers used during initialization. Unlike startup seeding, this
/// always passes `overwrite = true`; it never removes user-only files.
fn restore_with_defaults(
    data_dir: &Path,
    images_dir: &Path,
    defaults: &[PathBuf],
) -> Result<(GameData, DataSeedReport), AppServicesError> {
    let mut report = DataSeedReport {
        seeded_files: stage_and_seed_required_data(data_dir, defaults, true)?,
        ..DataSeedReport::default()
    };

    match seed_type_chart(data_dir, defaults, true) {
        Ok(true) => report.seeded_files.push(TYPE_CHART_FILE.to_owned()),
        Ok(false) => {}
        Err(error) => report
            .warnings
            .push(format!("Could not restore {TYPE_CHART_FILE}: {error}")),
    }

    let (sprites, warnings) = seed_sprites(images_dir, defaults, true);
    report.warnings.extend(warnings);
    report.seeded_sprites = sprites;

    if let Some(stamp) = defaults
        .iter()
        .map(|directory| directory.join(DATA_VERSION_FILE))
        .find(|path| path.is_file())
    {
        let target = data_dir.join(DATA_VERSION_FILE);
        if !paths_equal(&stamp, &target) {
            atomic_copy(&stamp, &target)
                .map_err(|error| AppServicesError::data_io(data_dir, &target, error))?;
        }
    }

    let data = GameData::load(data_dir).map_err(|error| AppServicesError::data(data_dir, error))?;
    Ok((data, report))
}

fn existing_directories<I, P>(directories: I) -> Vec<PathBuf>
where
    I: IntoIterator<Item = P>,
    P: AsRef<Path>,
{
    let mut result: Vec<PathBuf> = Vec::new();
    for directory in directories {
        let directory = directory.as_ref();
        if !directory.is_dir() {
            continue;
        }
        if !result
            .iter()
            .any(|existing| paths_equal(existing, directory))
        {
            result.push(directory.to_path_buf());
        }
    }
    result
}

fn default_image_dirs(defaults: &[PathBuf]) -> Vec<PathBuf> {
    existing_directories(defaults.iter().map(|directory| directory.join("images")))
}

fn load_with_defaults(
    data_dir: &Path,
    images_dir: &Path,
    defaults: &[PathBuf],
) -> Result<(GameData, DataSeedReport), AppServicesError> {
    let mut report = DataSeedReport::default();
    let (shipped_version, update) = check_data_version(data_dir, defaults, &mut report.warnings);

    report.seeded_files = stage_and_seed_required_data(data_dir, defaults, update)?;
    if update {
        report.updated_files = report.seeded_files.clone();
    }

    match seed_type_chart(data_dir, defaults, update) {
        Ok(true) => {
            report.seeded_files.push(TYPE_CHART_FILE.to_owned());
            if update {
                report.updated_files.push(TYPE_CHART_FILE.to_owned());
            }
        }
        Ok(false) => {}
        Err(error) => report
            .warnings
            .push(format!("Could not seed {TYPE_CHART_FILE}: {error}")),
    }

    let (sprites, sprite_warnings) = seed_sprites(images_dir, defaults, update);
    report.warnings.extend(sprite_warnings);
    if update {
        report.updated_sprites = sprites.clone();
    }
    report.seeded_sprites = sprites;

    if let Some(shipped) = shipped_version
        && GameData::missing_files(data_dir).is_empty()
    {
        let stamp = data_dir.join(DATA_VERSION_FILE);
        if let Err(error) = atomic_write(&stamp, shipped.as_bytes()) {
            report
                .warnings
                .push(format!("Could not write {}: {error}", stamp.display()));
        }
    }

    let data = GameData::load(data_dir).map_err(|error| AppServicesError::data(data_dir, error))?;
    Ok((data, report))
}

/// Read and compare the shipped/local stamps before any files are changed.
fn check_data_version(
    data_dir: &Path,
    defaults: &[PathBuf],
    warnings: &mut Vec<String>,
) -> (Option<String>, bool) {
    let Some(stamp_file) = defaults
        .iter()
        .map(|directory| directory.join(DATA_VERSION_FILE))
        .find(|path| path.is_file())
    else {
        return (None, false);
    };
    let shipped = match fs::read_to_string(&stamp_file) {
        Ok(shipped) => shipped,
        Err(error) => {
            warnings.push(format!("Could not read {}: {error}", stamp_file.display()));
            return (None, false);
        }
    };
    let local_file = data_dir.join(DATA_VERSION_FILE);
    let local = if local_file.is_file() {
        match fs::read_to_string(&local_file) {
            Ok(local) => Some(local),
            Err(error) => {
                // Do not replace data when its current version cannot be read.
                warnings.push(format!("Could not read {}: {error}", local_file.display()));
                return (None, false);
            }
        }
    } else {
        None
    };
    let has_data = DATA_FILE_NAMES
        .iter()
        .any(|name| data_dir.join(name).is_file());
    let update = has_data && local.as_deref() != Some(shipped.as_str());
    (Some(shipped), update)
}

/// Stage the exact required-file result, validate it with `GameData`, then
/// atomically install only files supplied by the defaults. Existing user files
/// are never truncated by a failed copy or a malformed updated default.
fn stage_and_seed_required_data(
    data_dir: &Path,
    defaults: &[PathBuf],
    overwrite: bool,
) -> Result<Vec<String>, AppServicesError> {
    fs::create_dir_all(data_dir)
        .map_err(|error| AppServicesError::data_io(data_dir, data_dir, error))?;
    let staging = tempfile::tempdir()
        .map_err(|error| AppServicesError::data_io(data_dir, data_dir, error))?;

    // Preserve current files in the staged result when defaults do not replace
    // them. Only the staging copies are written here.
    for name in DATA_FILE_NAMES {
        let target = data_dir.join(name);
        if target.is_file() {
            fs::copy(&target, staging.path().join(name))
                .map_err(|error| AppServicesError::data_io(data_dir, &target, error))?;
        }
    }

    let copied = GameData::seed_data_folder(staging.path(), defaults, overwrite)
        .map_err(|error| relocate_data_error(error, staging.path(), data_dir))?;
    let copied: Vec<String> = copied
        .into_iter()
        .filter(|name| {
            let target = data_dir.join(name);
            let source = defaults
                .iter()
                .map(|directory| directory.join(name))
                .find(|path| path.is_file());
            !source.is_some_and(|source| paths_equal(&source, &target))
        })
        .collect();

    // Empty placeholders let the staging load validate every file that is
    // actually present. Keep the real missing list separate: GameData::load
    // checks missing files before parsing, and --check must preserve that
    // precedence even when another present file is malformed.
    let missing = GameData::missing_files(staging.path());
    for name in DATA_FILE_NAMES {
        let staged = staging.path().join(name);
        if !staged.is_file() {
            fs::write(&staged, "[]")
                .map_err(|error| AppServicesError::data_io(data_dir, &staged, error))?;
        }
    }
    if let Err(error) = GameData::load(staging.path()) {
        if !missing.is_empty() {
            return Err(AppServicesError::data(
                data_dir,
                MissingDataError::new(data_dir.to_string_lossy().into_owned(), missing).into(),
            ));
        }
        return Err(relocate_data_error(error, staging.path(), data_dir));
    }

    for name in &copied {
        let source = staging.path().join(name);
        let target = data_dir.join(name);
        atomic_copy(&source, &target)
            .map_err(|error| AppServicesError::data_io(data_dir, &target, error))?;
    }
    Ok(copied)
}

fn relocate_data_error(error: GameDataError, staging: &Path, data_dir: &Path) -> AppServicesError {
    fn relocate(path: String, staging: &Path, data_dir: &Path) -> String {
        let path_ref = Path::new(&path);
        path_ref
            .strip_prefix(staging)
            .map(|relative| data_dir.join(relative).to_string_lossy().into_owned())
            .unwrap_or(path)
    }

    let source = match error {
        GameDataError::MissingData(missing) => GameDataError::MissingData(MissingDataError::new(
            data_dir.to_string_lossy().into_owned(),
            missing.missing,
        )),
        GameDataError::FileNotFound(path) => {
            GameDataError::FileNotFound(relocate(path, staging, data_dir))
        }
        GameDataError::Json { path, source } => GameDataError::Json {
            path: relocate(path, staging, data_dir),
            source,
        },
        GameDataError::Io { path, source } => GameDataError::Io {
            path: relocate(path, staging, data_dir),
            source,
        },
        other => other,
    };
    AppServicesError::data(data_dir, source)
}

fn seed_type_chart(data_dir: &Path, defaults: &[PathBuf], overwrite: bool) -> Result<bool, String> {
    let target = data_dir.join(TYPE_CHART_FILE);
    if target.is_file() && !overwrite {
        return Ok(false);
    }
    let shipped = defaults
        .iter()
        .map(|directory| directory.join(TYPE_CHART_FILE))
        .find(|path| path.is_file());
    if let Some(shipped) = shipped {
        if paths_equal(&shipped, &target) {
            return Ok(false);
        }
        TypeChart::load(&shipped).map_err(|error| error.to_string())?;
        atomic_copy(&shipped, &target).map_err(|error| format!("{}: {error}", target.display()))?;
        return Ok(true);
    }

    // TypeChart::save uses the core's synced temporary-file replacement.
    TypeChart::default()
        .save(&target)
        .map_err(|error| format!("{}: {error}", target.display()))?;
    Ok(true)
}

/// Copy default sprites without touching user-only files. Every replacement is
/// atomic; failures are warnings and later sprites/folders are still tried.
fn seed_sprites(
    images_dir: &Path,
    defaults: &[PathBuf],
    overwrite: bool,
) -> (Vec<String>, Vec<String>) {
    let mut copied = Vec::new();
    let mut warnings = Vec::new();
    if let Err(error) = fs::create_dir_all(images_dir) {
        warnings.push(format!(
            "Could not create sprites folder {}: {error}",
            images_dir.display()
        ));
        return (copied, warnings);
    }

    for directory in default_image_dirs(defaults) {
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) => {
                warnings.push(format!("Could not read {}: {error}", directory.display()));
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    warnings.push(format!("Could not read {}: {error}", directory.display()));
                    continue;
                }
            };
            let source = entry.path();
            if !source.is_file() || !ImageResolver::is_image_file(&source) {
                continue;
            }
            let Some(name) = source.file_name() else {
                continue;
            };
            let target = images_dir.join(name);
            if target.is_file() && !overwrite || paths_equal(&source, &target) {
                continue;
            }
            match atomic_copy(&source, &target) {
                Ok(()) => copied.push(name.to_string_lossy().into_owned()),
                Err(error) => warnings.push(format!(
                    "Could not copy sprite {} to {}: {error}",
                    source.display(),
                    target.display()
                )),
            }
        }
    }
    (copied, warnings)
}

fn atomic_copy(source: &Path, target: &Path) -> io::Result<()> {
    let parent = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut temporary = NamedTempFile::new_in(parent)?;
    let mut reader = fs::File::open(source)?;
    io::copy(&mut reader, temporary.as_file_mut())?;
    temporary.as_file().sync_all()?;
    temporary.persist(target).map_err(|error| error.error)?;
    Ok(())
}

pub(crate) fn atomic_write(path: &Path, contents: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut temporary = NamedTempFile::new_in(parent)?;
    temporary.write_all(contents)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

pub(crate) fn paths_equal(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => absolute_lexical(left) == absolute_lexical(right),
    }
}

fn absolute_lexical(path: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use pokemon_rpg_studio_core::models::{AppSettings, Shop, ShopItem, WikiItem};
    use serde_json::{Value, json};
    use tempfile::TempDir;

    use super::*;

    struct Fixture {
        _temp: TempDir,
        root: PathBuf,
        data: PathBuf,
        images: PathBuf,
        defaults: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().expect("tempdir");
            let root = temp.path().join("user");
            let data = temp.path().join("data-override");
            let images = temp.path().join("images-override");
            let defaults = temp.path().join("DefaultData");
            fs::create_dir_all(defaults.join("images")).expect("default images");
            let fixture = Self {
                _temp: temp,
                root,
                data,
                images,
                defaults,
            };
            fixture.write_defaults("v1", "Pikachu", "Thunder Shock", "Static", "Normal");
            write_sprite(&fixture.defaults.join("images/pikachu.png"), 10);
            fixture
        }

        fn paths(&self) -> AppPaths {
            AppPaths::with_overrides(
                &self.root,
                Some(self.data.clone()),
                Some(self.images.clone()),
            )
            .expect("explicit test paths")
        }

        fn initialize(&self) -> Result<AppServices, AppServicesError> {
            AppServices::initialize_with(self.paths(), [&self.defaults])
        }

        fn write_defaults(
            &self,
            version: &str,
            pokemon: &str,
            move_name: &str,
            ability: &str,
            chart_type: &str,
        ) {
            fs::create_dir_all(&self.defaults).expect("defaults");
            write_json(
                &self.defaults.join("pokemon.json"),
                &json!([{"name": pokemon}]),
            );
            write_json(
                &self.defaults.join("moves.json"),
                &json!([{"name": move_name}]),
            );
            write_json(
                &self.defaults.join("abilities.json"),
                &json!([{"name": ability}]),
            );
            write_json(
                &self.defaults.join(TYPE_CHART_FILE),
                &json!({
                    "types": [chart_type],
                    "damage_taken": {chart_type: {chart_type: 1}}
                }),
            );
            fs::write(
                self.defaults.join(DATA_VERSION_FILE),
                format!("DefaultData/pokemon.json {version}\n"),
            )
            .expect("version stamp");
        }
    }

    fn write_json(path: &Path, value: &Value) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("JSON parent");
        }
        fs::write(path, serde_json::to_vec_pretty(value).expect("JSON")).expect("write JSON");
    }

    fn write_sprite(path: &Path, red: u8) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("sprite parent");
        }
        image::RgbaImage::from_pixel(1, 1, image::Rgba([red, 20, 30, 255]))
            .save(path)
            .expect("tiny PNG sprite");
    }

    #[cfg(unix)]
    fn make_read_only_if_enforced(path: &Path) -> bool {
        let original = fs::metadata(path).unwrap().permissions();
        let mut read_only = original.clone();
        read_only.set_readonly(true);
        fs::set_permissions(path, read_only).unwrap();
        let enforced = fs::OpenOptions::new().write(true).open(path).is_err();
        if !enforced {
            // Root/capability-based test runners do not get a meaningful
            // permission regression; restore the fixture and skip it.
            fs::set_permissions(path, original).unwrap();
        }
        enforced
    }

    fn pokemon_name(path: &Path) -> String {
        let value: Value = serde_json::from_slice(&fs::read(path).expect("pokemon JSON")).unwrap();
        value[0]["name"].as_str().unwrap().to_owned()
    }

    fn names(files: &[String]) -> BTreeSet<&str> {
        files.iter().map(String::as_str).collect()
    }

    #[test]
    fn initialize_loads_settings_documents_and_seeds_without_touching_user_files() {
        let fixture = Fixture::new();
        let paths = fixture.paths();
        fs::write(
            paths.settings_file(),
            r#"{"Theme":"Light","ShinyNumber":"7"}"#,
        )
        .unwrap();
        let sentinels = [
            (paths.sheets().join("keep.json"), "sheet-sentinel"),
            (paths.teams().join("keep.json"), "team-sentinel"),
            (paths.zones().join("keep.json"), "zone-sentinel"),
        ];
        for (path, contents) in &sentinels {
            fs::write(path, contents).unwrap();
        }
        write_json(
            &paths.shops().join("shops.json"),
            &json!({"Version": 2, "Shops": [{"Id": "market", "Name": "Market", "Items": []}]}),
        );
        write_json(
            &paths.item_wiki().join("items.json"),
            &json!({"Version": 1, "Sections": ["General"], "Items": []}),
        );
        write_json(
            &paths.whiteboard().join("board.json"),
            &json!({
                "Columns": 2,
                "Rows": 1,
                "CellSize": 50,
                "ShowGrid": true,
                "Cells": [{}, {}]
            }),
        );
        write_sprite(&fixture.images.join("user-only.png"), 90);

        let mut services =
            AppServices::initialize_with(paths.clone(), [&fixture.defaults]).unwrap();
        assert_eq!(services.data().pokemon().len(), 1);
        assert_eq!(services.data().moves().len(), 1);
        assert_eq!(services.data().abilities().len(), 1);
        assert_eq!(services.data().type_chart.types, ["Normal"]);
        assert_eq!(services.data_dir(), fixture.data.as_path());
        assert_eq!(services.images_dir(), fixture.images.as_path());
        assert_eq!(services.user_dir(), fixture.root.as_path());
        assert_eq!(services.settings().theme, "Light");
        assert_eq!(services.settings().shiny_number, 7);
        assert_eq!(services.shop_book().shops[0].name, "Market");
        assert_eq!(services.item_wiki_book().sections, ["General"]);
        assert_eq!(services.whiteboard().columns, 2);
        assert!(services.whiteboard().show_grid);
        assert_eq!(
            services.seeded_files(),
            [
                "pokemon.json",
                "moves.json",
                "abilities.json",
                TYPE_CHART_FILE
            ]
        );
        assert_eq!(services.seeded_images(), 1);
        assert!(!services.data_updated());
        assert!(services.warnings().is_empty(), "{:?}", services.warnings());
        assert_eq!(
            fs::read_to_string(fixture.data.join(DATA_VERSION_FILE)).unwrap(),
            fs::read_to_string(fixture.defaults.join(DATA_VERSION_FILE)).unwrap()
        );
        assert!(fixture.images.join("user-only.png").is_file());
        for (path, contents) in &sentinels {
            assert_eq!(fs::read_to_string(path).unwrap(), *contents);
        }
        assert_eq!(
            fs::read_to_string(paths.settings_file()).unwrap(),
            r#"{"Theme":"Light","ShinyNumber":"7"}"#
        );

        services.settings_mut().theme = "Dark".to_owned();
        services.settings_mut().shiny_number = 9;
        services.save_settings().unwrap();
        let saved = AppSettings::load(paths.settings_file());
        assert_eq!(saved.theme, "Dark");
        assert_eq!(saved.shiny_number, 9);
    }

    #[test]
    fn same_stamp_seeds_only_missing_files_and_preserves_existing_data() {
        let fixture = Fixture::new();
        fixture.initialize().unwrap();
        write_json(
            &fixture.data.join("pokemon.json"),
            &json!([{"name": "Custommon"}]),
        );
        write_json(
            &fixture.data.join(TYPE_CHART_FILE),
            &json!({"types": ["Custom"], "damage_taken": {"Custom": {"Custom": 1}}}),
        );
        write_sprite(&fixture.images.join("pikachu.png"), 77);
        let original_sprite = fs::read(fixture.images.join("pikachu.png")).unwrap();
        fs::remove_file(fixture.data.join("moves.json")).unwrap();

        let services = fixture.initialize().unwrap();
        assert_eq!(services.seeded_files(), ["moves.json"]);
        assert_eq!(services.seeded_images(), 0);
        assert!(!services.data_updated());
        assert_eq!(services.data().pokemon()[0].name, "Custommon");
        assert_eq!(services.data().moves()[0].name, "Thunder Shock");
        assert_eq!(services.data().type_chart.types, ["Custom"]);
        assert_eq!(
            fs::read(fixture.images.join("pikachu.png")).unwrap(),
            original_sprite
        );
    }

    #[test]
    fn changed_stamp_updates_defaults_and_preserves_user_only_files() {
        let fixture = Fixture::new();
        fixture.initialize().unwrap();
        let paths = fixture.paths();
        let sentinels = [
            (paths.sheets().join("keep.json"), "sheet-sentinel"),
            (paths.teams().join("keep.json"), "team-sentinel"),
            (paths.zones().join("keep.json"), "zone-sentinel"),
            (paths.settings_file(), "settings-sentinel"),
        ];
        for (path, contents) in &sentinels {
            fs::write(path, contents).unwrap();
        }
        write_sprite(&fixture.images.join("user-only.png"), 91);
        fs::write(fixture.data.join("custom.txt"), "keep me").unwrap();

        fixture.write_defaults("v2", "Raichu", "Thunderbolt", "Lightning Rod", "Electric");
        write_sprite(&fixture.defaults.join("images/pikachu.png"), 20);
        write_sprite(&fixture.defaults.join("images/raichu.png"), 21);
        let services = fixture.initialize().unwrap();

        assert!(services.data_updated());
        assert_eq!(services.updated_images(), 2);
        assert_eq!(
            names(services.updated_files()),
            names(&[
                "pokemon.json".to_owned(),
                "moves.json".to_owned(),
                "abilities.json".to_owned(),
                TYPE_CHART_FILE.to_owned(),
            ])
        );
        assert_eq!(
            names(&services.seed_report().seeded_sprites),
            BTreeSet::from(["pikachu.png", "raichu.png"])
        );
        assert_eq!(pokemon_name(&fixture.data.join("pokemon.json")), "Raichu");
        assert_eq!(services.data().moves()[0].name, "Thunderbolt");
        assert_eq!(services.data().abilities()[0].name, "Lightning Rod");
        assert_eq!(services.data().type_chart.types, ["Electric"]);
        assert_eq!(
            fs::read(fixture.images.join("pikachu.png")).unwrap(),
            fs::read(fixture.defaults.join("images/pikachu.png")).unwrap()
        );
        assert!(fixture.images.join("user-only.png").is_file());
        assert_eq!(
            fs::read_to_string(fixture.data.join("custom.txt")).unwrap(),
            "keep me"
        );
        for (path, contents) in &sentinels {
            assert_eq!(fs::read_to_string(path).unwrap(), *contents);
        }
        assert_eq!(
            fs::read_to_string(fixture.data.join(DATA_VERSION_FILE)).unwrap(),
            fs::read_to_string(fixture.defaults.join(DATA_VERSION_FILE)).unwrap()
        );

        let unchanged = fixture.initialize().unwrap();
        assert!(unchanged.seed_report().is_empty());
        assert!(!unchanged.data_updated());
    }

    #[test]
    fn malformed_update_preserves_last_good_data_and_can_be_retried() {
        let fixture = Fixture::new();
        fixture.initialize().unwrap();
        let original = fs::read(fixture.data.join("pokemon.json")).unwrap();
        let original_stamp = fs::read(fixture.data.join(DATA_VERSION_FILE)).unwrap();
        fixture.write_defaults("v2", "Raichu", "Thunderbolt", "Static", "Electric");
        fs::write(
            fixture.defaults.join("pokemon.json"),
            "{ definitely not JSON",
        )
        .unwrap();

        let error = fixture
            .initialize()
            .expect_err("malformed update must fail");
        assert_eq!(error.data_dir(), Some(fixture.data.as_path()));
        assert!(error.missing_data().is_none());
        assert!(error.to_string().contains("pokemon.json"));
        assert_eq!(
            fs::read(fixture.data.join("pokemon.json")).unwrap(),
            original
        );
        assert_eq!(
            fs::read(fixture.data.join(DATA_VERSION_FILE)).unwrap(),
            original_stamp
        );

        write_json(
            &fixture.defaults.join("pokemon.json"),
            &json!([{"name": "Raichu"}]),
        );
        let recovered = fixture.initialize().unwrap();
        assert_eq!(recovered.data().pokemon()[0].name, "Raichu");
        assert!(recovered.data_updated());
    }

    #[test]
    fn missing_data_is_structured_and_selected_files_can_recover_it() {
        let fixture = Fixture::new();
        let error = AppServices::initialize_with(fixture.paths(), Vec::<PathBuf>::new())
            .expect_err("empty explicit data folder");
        let missing = error.missing_data().expect("missing-data error");
        assert_eq!(missing.data_dir_path(), fixture.data);
        assert_eq!(missing.missing, DATA_FILE_NAMES);
        assert_eq!(error.data_dir(), Some(fixture.data.as_path()));

        let selected = DATA_FILE_NAMES.map(|name| fixture.defaults.join(name));
        let installed = AppServices::install_data_files(&fixture.data, selected);
        assert!(installed.errors.is_empty(), "{:?}", installed.errors);
        assert_eq!(installed.installed.len(), 3);
        let recovered =
            AppServices::initialize_with(fixture.paths(), Vec::<PathBuf>::new()).unwrap();
        assert_eq!(recovered.data().pokemon()[0].name, "Pikachu");

        let invalid_dir = fixture.root.join("invalid");
        fs::create_dir_all(&invalid_dir).unwrap();
        let invalid = invalid_dir.join("pokemon.json");
        fs::write(&invalid, "not JSON").unwrap();
        let before = fs::read(fixture.data.join("pokemon.json")).unwrap();
        let rejected = AppServices::install_data_files(&fixture.data, [&invalid]);
        assert_eq!(rejected.installed.len(), 0);
        assert_eq!(rejected.errors.len(), 1);
        assert_eq!(fs::read(fixture.data.join("pokemon.json")).unwrap(), before);
    }

    #[test]
    fn reload_and_sprite_refresh_keep_the_last_good_snapshot() {
        let fixture = Fixture::new();
        let mut services = fixture.initialize().unwrap();
        assert!(services.images().resolve_default("Pikachu").is_some());
        assert!(services.images().resolve_default("Missingno").is_none());
        write_sprite(&fixture.images.join("missingno.png"), 42);
        assert!(services.images().resolve_default("Missingno").is_none());
        services.refresh_sprites();
        assert!(services.images().resolve_default("Missingno").is_some());

        write_json(
            &fixture.data.join("pokemon.json"),
            &json!([{"name": "Pikachu"}, {"name": "Eevee"}]),
        );
        services.reload_game_data().unwrap();
        assert_eq!(services.data().pokemon().len(), 2);
        fs::write(fixture.data.join("pokemon.json"), "broken").unwrap();
        assert!(services.reload_game_data().is_err());
        assert_eq!(services.data().pokemon().len(), 2);

        write_json(
            &fixture.data.join("pokemon.json"),
            &json!([{"name": "Changed"}]),
        );
        services.reload_game_data().unwrap();
        assert_eq!(services.data().pokemon()[0].name, "Changed");
    }

    #[test]
    fn from_parts_and_default_discovery_use_only_explicit_locations() {
        let fixture = Fixture::new();
        fixture.initialize().unwrap();
        let paths = fixture.paths();
        let library = UserLibrary::new(&paths).unwrap();
        let settings = AppSettings::load(paths.settings_file());
        let data = GameData::load(&fixture.data).unwrap();
        let images = ImageResolver::new(&fixture.images);
        let services = AppServices::from_parts(paths.clone(), library, settings, data, images);
        assert!(services.seed_report().is_empty());
        assert_eq!(services.data().pokemon().len(), 1);
        assert_eq!(services.images_dir(), fixture.images.as_path());

        let shared = std::sync::Arc::new(ImageResolver::new(&fixture.images));
        let shared_services = AppServices::from_parts(
            paths,
            UserLibrary::new(fixture.paths()).unwrap(),
            AppSettings::default(),
            GameData::load(&fixture.data).unwrap(),
            shared.clone(),
        );
        assert!(std::sync::Arc::ptr_eq(
            &shared,
            &shared_services.shared_images()
        ));

        let temp = tempfile::tempdir().unwrap();
        let executable = temp.path().join("bin");
        let appimage = temp.path().join("appimage");
        for directory in [
            executable.join("DefaultData"),
            executable.join("PokemonRpgStudio-data"),
            appimage.join("PokemonRpgStudio-data"),
            appimage.join("DefaultData"),
        ] {
            fs::create_dir_all(&directory).unwrap();
        }
        let discovered = AppServices::default_data_dirs_from(
            Some(&executable),
            Some(&appimage.join("PokemonRpgStudio.AppImage")),
        );
        assert_eq!(
            discovered,
            [
                executable.join("DefaultData"),
                executable.join("PokemonRpgStudio-data"),
                appimage.join("PokemonRpgStudio-data"),
                appimage.join("DefaultData"),
            ]
        );
    }

    #[test]
    fn corrupt_wiki_startup_is_an_error_and_preserves_referenced_pictures() {
        let fixture = Fixture::new();
        fixture.initialize().unwrap();
        let paths = fixture.paths();
        let items = paths.item_wiki().join("items.json");
        let picture = paths.item_wiki().join("images/kept.png");
        write_sprite(&picture, 40);
        write_json(
            &items,
            &json!({
                "Version": 1,
                "Sections": ["General"],
                "Items": [{"Id": "kept", "Name": "Kept", "Section": "General", "Picture": "kept.png"}]
            }),
        );
        let valid = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        assert_eq!(
            valid.item_wiki_book().items[0].picture.as_deref(),
            Some("kept.png")
        );
        fs::write(&items, "{ definitely not JSON").unwrap();

        let result = AppServices::initialize_with(paths, Vec::<PathBuf>::new());

        assert!(result.is_err(), "corrupt items.json was accepted as empty");
        assert!(
            picture.is_file(),
            "startup cleanup deleted a referenced picture"
        );
    }

    #[test]
    fn corrupt_shop_startup_is_an_error_and_preserves_referenced_pictures() {
        let fixture = Fixture::new();
        fixture.initialize().unwrap();
        let paths = fixture.paths();
        let shops = paths.shops().join("shops.json");
        let picture = paths.shops().join("images/kept.png");
        write_sprite(&picture, 41);
        write_json(
            &shops,
            &json!({
                "Version": 2,
                "Shops": [{"Id": "kept", "Name": "Kept", "Items": [{"Name": "Potion", "Quantity": 1, "Price": 1, "Picture": "kept.png"}]}]
            }),
        );
        let valid = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        assert_eq!(
            valid.shop_book().shops[0].items[0].picture.as_deref(),
            Some("kept.png")
        );
        fs::write(&shops, "{ definitely not JSON").unwrap();

        let result = AppServices::initialize_with(paths, Vec::<PathBuf>::new());

        assert!(result.is_err(), "corrupt shops.json was accepted as empty");
        assert!(
            picture.is_file(),
            "startup replaced the last-good shop snapshot"
        );
    }

    #[test]
    fn corrupt_reloads_preserve_last_good_books_and_referenced_pictures() {
        let fixture = Fixture::new();
        let mut services = fixture.initialize().unwrap();
        let paths = fixture.paths();
        let shop_picture = paths.shops().join("images/shop-kept.png");
        let wiki_picture = paths.item_wiki().join("images/wiki-kept.png");
        write_sprite(&shop_picture, 50);
        write_sprite(&wiki_picture, 51);
        let shop_book = ShopBook {
            shops: vec![Shop {
                id: "shop-kept".to_owned(),
                name: "Kept shop".to_owned(),
                items: vec![ShopItem {
                    name: "Potion".to_owned(),
                    quantity: 1,
                    price: "12.50".parse().unwrap(),
                    picture: Some("shop-kept.png".to_owned()),
                    ..ShopItem::default()
                }],
            }],
            ..ShopBook::default()
        };
        let wiki_book = ItemWikiBook {
            sections: vec!["General".to_owned()],
            items: vec![WikiItem {
                id: "wiki-kept".to_owned(),
                name: "Kept item".to_owned(),
                section: "General".to_owned(),
                picture: Some("wiki-kept.png".to_owned()),
                ..WikiItem::default()
            }],
            ..ItemWikiBook::default()
        };
        services.save_shop_book(&shop_book).unwrap();
        services.save_item_wiki_book(&wiki_book).unwrap();
        let last_good_shop = services.shop_book().clone();
        let last_good_wiki = services.item_wiki_book().clone();
        fs::write(paths.shops().join("shops.json"), "{ broken shop").unwrap();
        fs::write(paths.item_wiki().join("items.json"), "{ broken wiki").unwrap();
        let corrupt_shop_bytes = fs::read(paths.shops().join("shops.json")).unwrap();
        let corrupt_wiki_bytes = fs::read(paths.item_wiki().join("items.json")).unwrap();
        let mut rejected_shop = last_good_shop.clone();
        rejected_shop.shops[0].name = "Must not replace corrupt input".to_owned();
        let mut rejected_wiki = last_good_wiki.clone();
        rejected_wiki.items[0].name = "Must not replace corrupt input".to_owned();

        assert!(services.save_shop_book(&rejected_shop).is_err());
        assert!(services.save_item_wiki_book(&rejected_wiki).is_err());
        assert_eq!(
            fs::read(paths.shops().join("shops.json")).unwrap(),
            corrupt_shop_bytes
        );
        assert_eq!(
            fs::read(paths.item_wiki().join("items.json")).unwrap(),
            corrupt_wiki_bytes
        );
        assert!(services.reload_shop_book().is_err());
        assert!(services.reload_item_wiki_book().is_err());

        assert_eq!(services.shop_book(), &last_good_shop);
        assert_eq!(services.item_wiki_book(), &last_good_wiki);
        assert!(services.shop_load_error().is_some());
        assert!(services.item_wiki_load_error().is_some());
        assert!(shop_picture.is_file());
        assert!(wiki_picture.is_file());
        assert!(services.cleanup_item_wiki_images().is_err());
        assert!(shop_picture.is_file());
        assert!(wiki_picture.is_file());
    }

    #[cfg(unix)]
    #[test]
    fn data_install_uses_atomic_replace_instead_of_direct_copy() {
        let fixture = Fixture::new();
        fixture.initialize().unwrap();
        let target = fixture.data.join("pokemon.json");
        if !make_read_only_if_enforced(&target) {
            return;
        }
        let source = fixture.root.join("updated/pokemon.json");
        write_json(&source, &json!([{"name": "Raichu"}]));

        let report = AppServices::install_data_files(&fixture.data, [&source]);

        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(pokemon_name(&target), "Raichu");
    }

    #[cfg(unix)]
    #[test]
    fn sprite_install_uses_atomic_replace_instead_of_direct_copy() {
        let fixture = Fixture::new();
        let services = fixture.initialize().unwrap();
        let target = fixture.images.join("pikachu.png");
        if !make_read_only_if_enforced(&target) {
            return;
        }
        let source = fixture.root.join("updated/pikachu.png");
        write_sprite(&source, 99);

        let report = services.install_sprites([&source]);

        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(fs::read(target).unwrap(), fs::read(source).unwrap());
    }

    #[test]
    fn failed_sprite_replacement_preserves_the_previous_file() {
        let fixture = Fixture::new();
        let services = fixture.initialize().unwrap();
        let target = fixture.images.join("pikachu.png");
        let original = fs::read(&target).unwrap();
        let source_directory = fixture.root.join("source/pikachu.png");
        fs::create_dir_all(&source_directory).unwrap();

        let report = services.install_sprites([&source_directory]);

        assert!(report.installed.is_empty(), "{:?}", report.installed);
        assert_eq!(fs::read(target).unwrap(), original);
    }

    fn utf16_le(text: &str) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    /// Compatibility (non-strict) construction over the fixture's current
    /// on-disk documents, mirroring `from_parts_and_default_discovery`.
    fn compat_services(fixture: &Fixture) -> AppServices {
        let paths = fixture.paths();
        AppServices::from_parts(
            paths.clone(),
            UserLibrary::new(&paths).unwrap(),
            AppSettings::load(paths.settings_file()),
            GameData::load(&fixture.data).unwrap(),
            ImageResolver::new(&fixture.images),
        )
    }

    #[test]
    fn unterminated_block_comment_wiki_startup_preserves_referenced_pictures() {
        let fixture = Fixture::new();
        fixture.initialize().unwrap();
        let paths = fixture.paths();
        let items = paths.item_wiki().join("items.json");
        let picture = paths.item_wiki().join("images/kept.png");
        write_sprite(&picture, 42);
        write_json(
            &items,
            &json!({
                "Version": 1,
                "Sections": ["General"],
                "Items": [{"Id": "kept", "Name": "Kept", "Section": "General", "Picture": "kept.png"}]
            }),
        );
        let valid = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        assert_eq!(
            valid.item_wiki_book().items[0].picture.as_deref(),
            Some("kept.png")
        );

        // A crash mid-write leaves an unterminated block comment. C# rejects
        // this document; it must never parse as a valid empty wiki whose
        // cleanup would delete every referenced picture.
        fs::write(&items, r#"{"Version":1,"Sections":[],"Items":[]} /*"#).unwrap();

        let result = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new());
        assert!(
            result.is_err(),
            "unterminated comment was accepted as an empty wiki"
        );
        assert!(
            picture.is_file(),
            "startup cleanup deleted a referenced picture"
        );

        // The compatibility constructor retains the load error and still
        // refuses image cleanup instead of authorizing an empty replacement.
        let services = compat_services(&fixture);
        assert!(services.item_wiki_load_error().is_some());
        assert!(services.item_wiki_book().items.is_empty());
        assert!(services.cleanup_item_wiki_images().is_err());
        assert!(picture.is_file());
        assert_eq!(
            fs::read_to_string(&items).unwrap(),
            r#"{"Version":1,"Sections":[],"Items":[]} /*"#
        );
    }

    #[test]
    fn unterminated_block_comment_shop_startup_preserves_referenced_pictures() {
        let fixture = Fixture::new();
        fixture.initialize().unwrap();
        let paths = fixture.paths();
        let shops = paths.shops().join("shops.json");
        let picture = paths.shops().join("images/kept.png");
        write_sprite(&picture, 43);
        write_json(
            &shops,
            &json!({
                "Version": 2,
                "Shops": [{"Id": "kept", "Name": "Kept", "Items": [{"Name": "Potion", "Quantity": 1, "Price": 1, "Picture": "kept.png"}]}]
            }),
        );
        let valid = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        assert_eq!(
            valid.shop_book().shops[0].items[0].picture.as_deref(),
            Some("kept.png")
        );

        fs::write(&shops, r#"{"Version":2,"Shops":[]} /*"#).unwrap();

        let result = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new());
        assert!(
            result.is_err(),
            "unterminated comment was accepted as an empty shop book"
        );
        assert!(
            picture.is_file(),
            "startup replaced the last-good shop snapshot"
        );

        let services = compat_services(&fixture);
        assert!(services.shop_load_error().is_some());
        assert!(services.shop_book().shops.is_empty());
        assert!(picture.is_file());
        assert_eq!(
            fs::read_to_string(&shops).unwrap(),
            r#"{"Version":2,"Shops":[]} /*"#
        );
    }

    #[test]
    fn corrupt_whiteboard_startup_is_an_error_and_compat_retains_the_load_error() {
        let fixture = Fixture::new();
        fixture.initialize().unwrap();
        let paths = fixture.paths();
        let board_file = paths.whiteboard().join("board.json");
        fs::create_dir_all(paths.whiteboard()).unwrap();
        fs::write(&board_file, "{ broken board").unwrap();

        let result = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new());
        let error = result.expect_err("corrupt board.json was accepted as empty");
        assert!(error.to_string().contains("board.json"), "{error}");
        assert_eq!(fs::read_to_string(&board_file).unwrap(), "{ broken board");

        // The compatibility constructor retains the error rather than
        // treating the fallback empty board as authoritative.
        let services = compat_services(&fixture);
        assert!(services.whiteboard_load_error().is_some());
        assert_eq!(services.whiteboard().all_items().count(), 0);
        assert_eq!(fs::read_to_string(&board_file).unwrap(), "{ broken board");
    }

    #[test]
    fn whiteboard_reload_is_checked_and_preserves_the_last_good_board() {
        let fixture = Fixture::new();
        let mut services = fixture.initialize().unwrap();
        let paths = fixture.paths();
        let board_file = paths.whiteboard().join("board.json");
        write_json(
            &board_file,
            &json!({
                "Columns": 2,
                "Rows": 1,
                "Cells": [
                    {"Items": [{"Kind": "Text", "Text": "note"}]},
                    {"Items": [{"Kind": "Image", "ImageFile": "kept.png", "Width": 10, "Height": 10}]}
                ]
            }),
        );

        let loaded = services.reload_whiteboard().unwrap();
        assert_eq!(loaded.all_items().count(), 2);
        assert!(services.whiteboard_load_error().is_none());
        let last_good = services.whiteboard().clone();

        fs::write(&board_file, "{ broken board").unwrap();
        assert!(services.reload_whiteboard().is_err());
        assert_eq!(services.whiteboard(), &last_good);
        assert!(services.whiteboard_load_error().is_some());
        assert_eq!(fs::read_to_string(&board_file).unwrap(), "{ broken board");

        // A repaired document reloads cleanly and clears the retained error.
        write_json(
            &board_file,
            &json!({
                "Columns": 1,
                "Rows": 1,
                "Cells": [{"Items": [{"Kind": "Text", "Text": "repaired"}]}]
            }),
        );
        let repaired = services.reload_whiteboard().unwrap();
        assert_eq!(repaired.all_items().count(), 1);
        assert!(services.whiteboard_load_error().is_none());
    }

    #[test]
    fn utf16_whiteboard_loads_at_startup_with_all_items() {
        let fixture = Fixture::new();
        fixture.initialize().unwrap();
        let paths = fixture.paths();
        let board_file = paths.whiteboard().join("board.json");
        fs::create_dir_all(paths.whiteboard()).unwrap();
        let json = serde_json::to_string(&json!({
            "Columns": 2,
            "Rows": 1,
            "ShowGrid": true,
            "Cells": [
                {"Items": [{"Kind": "Stroke", "Points": [{"X": 1, "Y": 2}, {"X": 3, "Y": 4}]}]},
                {"Items": [{"Kind": "Text", "Text": "Pokémon 🎉"}]}
            ]
        }))
        .unwrap();
        fs::write(&board_file, utf16_le(&json)).unwrap();

        let services = AppServices::initialize_with(paths.clone(), Vec::<PathBuf>::new()).unwrap();
        let board = services.whiteboard();
        assert_eq!(board.all_items().count(), 2);
        assert!(board.show_grid);
        assert_eq!(board.cells[1].items[0].text.as_deref(), Some("Pokémon 🎉"));
        assert!(services.whiteboard_load_error().is_none());

        // The checked read path sees the same document.
        assert_eq!(&services.read_whiteboard().unwrap(), board);
    }
}
