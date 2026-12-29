//! Platform paths and one-JSON-file-per-record local libraries.

use super::StorageError;
use super::common::{atomic_write, json_error, read_error};
use crate::models::{SheetRecord, StoredRecord, TeamRecord, TrainerRecord, ZoneRecord, new_guid};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};

// Crate-internal re-exports so `crate::data` can share the atomic file
// helpers without making the private `storage::common` module public.
pub(crate) use super::common::{atomic_copy, atomic_write_bytes};

/// Locations of the user's files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    pub root: PathBuf,
    data_override: Option<PathBuf>,
    images_override: Option<PathBuf>,
}

impl AppPaths {
    pub const HOME_ENV_VAR: &'static str = "POKEMON_RPG_STUDIO_HOME";
    pub const DATA_ENV_VAR: &'static str = "POKEMON_RPG_STUDIO_DATA";
    pub const IMAGES_ENV_VAR: &'static str = "POKEMON_RPG_STUDIO_IMAGES";

    /// Create the standard library directories below `root`. Data/image
    /// overrides affect `data_dir`/`images_dir`, not the compatibility
    /// `data`/`images` paths, just as in the C# application services.
    pub fn new(root: impl Into<PathBuf>) -> std::io::Result<Self> {
        Self::with_overrides(
            root,
            environment_path(Self::DATA_ENV_VAR),
            environment_path(Self::IMAGES_ENV_VAR),
        )
    }

    /// Construct paths with explicit overrides. This is useful for portable
    /// launchers and for tests that must not mutate process-wide environment
    /// variables.
    pub fn with_overrides(
        root: impl Into<PathBuf>,
        data_override: Option<PathBuf>,
        images_override: Option<PathBuf>,
    ) -> std::io::Result<Self> {
        let paths = Self {
            root: root.into(),
            data_override,
            images_override,
        };
        for directory in [
            paths.root.clone(),
            paths.sheets(),
            paths.teams(),
            paths.zones(),
            paths.trainers(),
            paths.data(),
        ] {
            fs::create_dir_all(directory)?;
        }
        Ok(paths)
    }

    /// Resolve paths using a supplied environment lookup. Blank home values
    /// are ignored; data and image overrides follow the reference's nonempty
    /// value rule. The original, untrimmed override text is retained.
    pub fn from_lookup(mut lookup: impl FnMut(&str) -> Option<String>) -> std::io::Result<Self> {
        let home = lookup(Self::HOME_ENV_VAR)
            .filter(|value| !value.trim().is_empty())
            .map(PathBuf::from);
        let root = match home {
            Some(root) => root,
            None => platform_data_root(),
        };
        let data = lookup(Self::DATA_ENV_VAR)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let images = lookup(Self::IMAGES_ENV_VAR)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        Self::with_overrides(root, data, images)
    }

    pub fn from_env() -> std::io::Result<Self> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Inherent equivalent of the C# `AppPaths.Default()` factory.
    // This fallible compatibility factory cannot implement `Default`, whose
    // output is `Self` rather than `io::Result<Self>`.
    #[allow(clippy::should_implement_trait)]
    pub fn default() -> std::io::Result<Self> {
        Self::from_env()
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn sheets(&self) -> PathBuf {
        self.root.join("sheets")
    }

    pub fn teams(&self) -> PathBuf {
        self.root.join("teams")
    }

    pub fn zones(&self) -> PathBuf {
        self.root.join("zones")
    }

    pub fn trainers(&self) -> PathBuf {
        self.root.join("trainers")
    }

    pub fn whiteboard(&self) -> PathBuf {
        self.root.join("whiteboard")
    }

    pub fn shops(&self) -> PathBuf {
        self.root.join("shops")
    }

    pub fn item_wiki(&self) -> PathBuf {
        self.root.join("wiki")
    }

    /// The conventional data path, without environment overrides.
    pub fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    /// The conventional sprite path, without environment overrides.
    pub fn images(&self) -> PathBuf {
        self.data().join("images")
    }

    /// `$POKEMON_RPG_STUDIO_DATA`, or `data` below the root.
    pub fn resolve_data_dir(&self) -> PathBuf {
        self.data_override.clone().unwrap_or_else(|| self.data())
    }

    /// `$POKEMON_RPG_STUDIO_IMAGES`, or `images` below the resolved data path.
    pub fn resolve_images_dir(&self) -> PathBuf {
        self.images_override
            .clone()
            .unwrap_or_else(|| self.resolve_data_dir().join("images"))
    }

    pub fn data_dir(&self) -> PathBuf {
        self.resolve_data_dir()
    }

    pub fn images_dir(&self) -> PathBuf {
        self.resolve_images_dir()
    }

    pub fn settings_file(&self) -> PathBuf {
        self.root.join("settings.json")
    }
}

impl From<&AppPaths> for AppPaths {
    fn from(paths: &AppPaths) -> Self {
        paths.clone()
    }
}

fn environment_path(name: &str) -> Option<PathBuf> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn platform_data_root() -> PathBuf {
    dirs::data_local_dir()
        .or_else(|| dirs::home_dir().map(|home| home.join(".local").join("share")))
        .unwrap_or_else(|| PathBuf::from(".local").join("share"))
        .join("PokemonRpgStudio")
}

pub fn is_valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

/// Stores records as `<id>.json` files in one directory.
pub struct JsonRecordStore<T> {
    directory: PathBuf,
    marker: PhantomData<fn() -> T>,
}

impl<T> Clone for JsonRecordStore<T> {
    fn clone(&self) -> Self {
        Self {
            directory: self.directory.clone(),
            marker: PhantomData,
        }
    }
}

impl<T> std::fmt::Debug for JsonRecordStore<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("JsonRecordStore")
            .field("directory", &self.directory)
            .finish_non_exhaustive()
    }
}

impl<T> JsonRecordStore<T> {
    pub fn new(directory: impl Into<PathBuf>) -> std::io::Result<Self> {
        let directory = directory.into();
        fs::create_dir_all(&directory)?;
        Ok(Self {
            directory,
            marker: PhantomData,
        })
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn is_valid_id(id: &str) -> bool {
        is_valid_id(id)
    }

    pub fn file_for(&self, id: &str) -> Result<PathBuf, StorageError> {
        if !is_valid_id(id) {
            return Err(StorageError::InvalidId(id.to_owned()));
        }
        Ok(self.directory.join(format!("{id}.json")))
    }
}

impl<T> JsonRecordStore<T>
where
    T: StoredRecord + Serialize + DeserializeOwned,
{
    /// Read one record, returning `None` for unreadable or malformed JSON.
    pub fn try_read(file: impl AsRef<Path>) -> Option<T> {
        let json = crate::json::read_text_file(file).ok()?;
        crate::json::from_str_lenient(&json).ok()
    }

    /// Checked variant of [`JsonRecordStore::try_read`]: a genuinely missing
    /// file returns `Ok(None)`, while an existing file that cannot be read or
    /// parsed returns `Err` annotated with the path. Reading goes through the
    /// same BOM-aware text decoder as the lenient variant. This never
    /// collapses a corrupt file into `Ok(None)`.
    pub fn try_read_checked(file: impl AsRef<Path>) -> Result<Option<T>, StorageError> {
        let file = file.as_ref();
        let json = match crate::json::read_text_file(file) {
            Ok(json) => json,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(read_error(file, error)),
        };
        let record =
            crate::json::from_str_lenient(&json).map_err(|error| json_error(file, error))?;
        Ok(Some(record))
    }

    /// List valid records in ascending `CreatedAt` order. Corrupt JSON files
    /// are ignored individually, as they are by the website server store.
    pub fn list(&self) -> Result<Vec<T>, StorageError> {
        let mut result = Vec::new();
        for entry in fs::read_dir(&self.directory)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension() != Some(OsStr::new("json")) || !path.is_file() {
                continue;
            }
            if let Some(record) = Self::try_read(path) {
                result.push(record);
            }
        }
        result.sort_by_key(|left| left.created_at());
        Ok(result)
    }

    /// Checked variant of [`JsonRecordStore::list`]. A missing directory lists
    /// as empty, but any `.json` entry that is not a regular file, or that is
    /// corrupt or unreadable, aborts with `Err` annotated with its path: the
    /// result is never a partial snapshot that silently omits records. Only
    /// entries without the `.json` extension are ignored.
    pub fn list_checked(&self) -> Result<Vec<T>, StorageError> {
        let entries = match fs::read_dir(&self.directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(read_error(&self.directory, error)),
        };
        let mut result = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| read_error(&self.directory, error))?;
            let path = entry.path();
            if path.extension() != Some(OsStr::new("json")) {
                continue;
            }
            if !path.is_file() {
                return Err(read_error(
                    &path,
                    std::io::Error::new(ErrorKind::InvalidData, "not a regular file"),
                ));
            }
            if let Some(record) = Self::try_read_checked(&path)? {
                result.push(record);
            }
        }
        result.sort_by_key(|left| left.created_at());
        Ok(result)
    }

    /// Invalid IDs are errors; missing and corrupt files return `Ok(None)`.
    pub fn get(&self, id: &str) -> Result<Option<T>, StorageError> {
        let file = self.file_for(id)?;
        if !file.is_file() {
            return Ok(None);
        }
        Ok(Self::try_read(file))
    }

    /// Checked variant of [`JsonRecordStore::get`]. Invalid IDs are errors and
    /// a genuinely missing file returns `Ok(None)`, but an existing file that
    /// is corrupt or unreadable returns `Err` annotated with its path — this
    /// never returns `Ok(None)` for an existing corrupt file.
    pub fn get_checked(&self, id: &str) -> Result<Option<T>, StorageError> {
        let file = self.file_for(id)?;
        Self::try_read_checked(file)
    }

    /// Save indented JSON through a sibling `.tmp` file and atomic rename.
    /// Invalid record IDs are replaced with a new hyphenated GUID. `touch`
    /// controls whether `UpdatedAt` is set to the current UTC time.
    pub fn save<'a>(&self, record: &'a mut T, touch: bool) -> Result<&'a mut T, StorageError> {
        if !is_valid_id(record.id()) {
            record.set_id(new_guid());
        }
        if touch {
            record.set_updated_at(chrono::Utc::now());
        }
        let file = self.file_for(record.id())?;
        let json = crate::json::to_string_pretty(record)?;
        atomic_write(&file, &json)?;
        Ok(record)
    }

    pub fn save_touched<'a>(&self, record: &'a mut T) -> Result<&'a mut T, StorageError> {
        self.save(record, true)
    }

    pub fn save_without_touch<'a>(&self, record: &'a mut T) -> Result<&'a mut T, StorageError> {
        self.save(record, false)
    }

    /// Invalid IDs are errors; deleting a missing record returns `false`.
    pub fn delete(&self, id: &str) -> Result<bool, StorageError> {
        let file = self.file_for(id)?;
        if !file.is_file() {
            return Ok(false);
        }
        fs::remove_file(file)?;
        Ok(true)
    }

    /// Unlike `get` and `delete`, invalid IDs simply do not exist.
    pub fn exists(&self, id: &str) -> bool {
        is_valid_id(id) && self.file_for(id).is_ok_and(|file| file.is_file())
    }
}

/// All per-record stores in a user's local library.
#[derive(Clone, Debug)]
pub struct UserLibrary {
    pub paths: AppPaths,
    pub sheets: JsonRecordStore<SheetRecord>,
    pub teams: JsonRecordStore<TeamRecord>,
    pub zones: JsonRecordStore<ZoneRecord>,
    pub trainers: JsonRecordStore<TrainerRecord>,
}

impl UserLibrary {
    pub fn new(paths: impl Into<AppPaths>) -> Result<Self, StorageError> {
        let paths = paths.into();
        Ok(Self {
            sheets: JsonRecordStore::new(paths.sheets())?,
            teams: JsonRecordStore::new(paths.teams())?,
            zones: JsonRecordStore::new(paths.zones())?,
            trainers: JsonRecordStore::new(paths.trainers())?,
            paths,
        })
    }
}

/// `"Export all"`: a pretty JSON array in each record's normal file shape.
/// Website/Markdown import is intentionally outside this module.
pub fn export_all<T>(store: &JsonRecordStore<T>) -> Result<String, StorageError>
where
    T: StoredRecord + Serialize + DeserializeOwned,
{
    Ok(crate::json::to_string_pretty(&store.list()?)?)
}

pub struct LibraryExporter;

impl LibraryExporter {
    pub fn export_all<T>(store: &JsonRecordStore<T>) -> Result<String, StorageError>
    where
        T: StoredRecord + Serialize + DeserializeOwned,
    {
        export_all(store)
    }
}
