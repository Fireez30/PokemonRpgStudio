//! Persisted application preferences and sort keys.

use crate::json::json_model;
use crate::rules::CardRollSettings;
use serde_repr::{Deserialize_repr, Serialize_repr};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use thiserror::Error;

/// Sheet library sort columns. These are numbers in settings.json.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize_repr, Deserialize_repr)]
#[repr(u8)]
pub enum SheetSortKey {
    #[default]
    Nickname = 0,
    Pokemon = 1,
    Level = 2,
    Rarity = 3,
    Updated = 4,
    Created = 5,
}

/// Move table sort columns. These are numbers in settings.json.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize_repr, Deserialize_repr)]
#[repr(u8)]
pub enum MoveSortKey {
    #[default]
    Name = 0,
    Type = 1,
    Class = 2,
    Frequency = 3,
    AC = 4,
    DamageBase = 5,
    Range = 6,
    Learners = 7,
}

/// Ability table sort columns. These are numbers in settings.json.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize_repr, Deserialize_repr)]
#[repr(u8)]
pub enum AbilitySortKey {
    #[default]
    Name = 0,
    Frequency = 1,
    Holders = 2,
}

pub const DEFAULT_IMAGE_BASE_URL: &str = "https://faeresdev.site";
pub const LEGACY_HTTP_IMAGE_BASE_URL: &str = "http://faeresdev.site";

mod settings_i32 {
    use serde::{Deserializer, Serializer};
    use serde_json::Value;

    pub fn serialize<S>(value: &i32, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_i32(*value)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<i32, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = <Option<Value> as serde::Deserialize>::deserialize(deserializer)?;
        match value {
            Some(Value::Number(number)) => number
                .as_i64()
                .and_then(|value| i32::try_from(value).ok())
                .ok_or_else(|| serde::de::Error::custom("expected a 32-bit integer")),
            Some(Value::String(text)) => {
                text.trim().parse::<i32>().map_err(serde::de::Error::custom)
            }
            _ => Err(serde::de::Error::custom("expected a 32-bit integer")),
        }
    }
}

fn numeric_enum<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let value = <Option<serde_json::Value> as serde::Deserialize>::deserialize(deserializer)?;
    let integer: i64 = match value {
        // A non-nullable C# enum rejects null and non-numeric shapes outright.
        None | Some(serde_json::Value::Null) => {
            return Err(serde::de::Error::custom("expected a numeric sort key"));
        }
        Some(serde_json::Value::Number(number)) => number
            .as_i64()
            .or_else(|| number.as_u64().and_then(|value| i64::try_from(value).ok()))
            .ok_or_else(|| serde::de::Error::custom("expected an integer sort key"))?,
        Some(serde_json::Value::String(text)) => text
            .trim()
            .parse::<i64>()
            .map_err(|_| serde::de::Error::custom("expected a numeric sort key"))?,
        Some(other) => {
            return Err(serde::de::Error::custom(format!(
                "expected a numeric sort key, got {other}"
            )));
        }
    };
    // System.Text.Json permits undefined underlying enum values (it simply
    // casts the integer), so an unrecognized integer must not fail the whole
    // settings load and reset unrelated preferences such as Theme/ImageBaseUrl.
    // Map it to the field's default instead. The exact undefined value is not
    // round-tripped (a closed Rust enum cannot represent it) — a documented
    // difference from the reference, which would write the number back.
    Ok(serde_json::from_value(serde_json::Value::Number(integer.into())).unwrap_or_default())
}

fn sheet_sort_key<'de, D>(deserializer: D) -> Result<SheetSortKey, D::Error>
where
    D: serde::Deserializer<'de>,
{
    numeric_enum(deserializer)
}

fn move_sort_key<'de, D>(deserializer: D) -> Result<MoveSortKey, D::Error>
where
    D: serde::Deserializer<'de>,
{
    numeric_enum(deserializer)
}

fn ability_sort_key<'de, D>(deserializer: D) -> Result<AbilitySortKey, D::Error>
where
    D: serde::Deserializer<'de>,
{
    numeric_enum(deserializer)
}

json_model! {
    /// User preferences saved as indented, PascalCase `settings.json`.
    pub struct AppSettings {
        #[serde(rename = "Theme", deserialize_with = "crate::json::null_default")]
        pub theme: String => "Theme" = "Dark".to_owned(),
        #[serde(rename = "ImageBaseUrl", deserialize_with = "crate::json::null_default")]
        pub image_base_url: String => "ImageBaseUrl" = DEFAULT_IMAGE_BASE_URL.to_owned(),
        #[serde(rename = "ShinyNumber", with = "settings_i32")]
        pub shiny_number: i32 => "ShinyNumber" = 1,
        #[serde(rename = "ShinyDexnav", with = "settings_i32")]
        pub shiny_dexnav: i32 => "ShinyDexnav" = 0,
        #[serde(rename = "Cards", deserialize_with = "crate::json::null_default")]
        pub cards: CardRollSettings => "Cards" = CardRollSettings::default(),
        #[serde(rename = "LastWebsiteImportFolder", deserialize_with = "crate::json::null_default")]
        pub last_website_import_folder: Option<String> => "LastWebsiteImportFolder" = None,
        #[serde(rename = "SheetSort", deserialize_with = "sheet_sort_key")]
        pub sheet_sort: SheetSortKey => "SheetSort" = SheetSortKey::default(),
        #[serde(rename = "SheetSortDescending")]
        pub sheet_sort_descending: bool => "SheetSortDescending" = false,
        #[serde(rename = "MoveSort", deserialize_with = "move_sort_key")]
        pub move_sort: MoveSortKey => "MoveSort" = MoveSortKey::default(),
        #[serde(rename = "MoveSortDescending")]
        pub move_sort_descending: bool => "MoveSortDescending" = false,
        #[serde(rename = "AbilitySort", deserialize_with = "ability_sort_key")]
        pub ability_sort: AbilitySortKey => "AbilitySort" = AbilitySortKey::default(),
        #[serde(rename = "AbilitySortDescending")]
        pub ability_sort_descending: bool => "AbilitySortDescending" = false,
        #[serde(rename = "SheetFolders", with = "crate::json::vec_ignore_null")]
        pub sheet_folders: Vec<String> => "SheetFolders" = Vec::new(),
        #[serde(rename = "SheetFolderFilter", deserialize_with = "crate::json::null_default")]
        pub sheet_folder_filter: Option<String> => "SheetFolderFilter" = None,
        #[serde(rename = "ZoneFolders", with = "crate::json::vec_ignore_null")]
        pub zone_folders: Vec<String> => "ZoneFolders" = Vec::new(),
        #[serde(rename = "ZoneFolderFilter", deserialize_with = "crate::json::null_default")]
        pub zone_folder_filter: Option<String> => "ZoneFolderFilter" = None,
        #[serde(rename = "SectionViews", deserialize_with = "crate::json::null_default")]
        pub section_views: BTreeMap<String, String> => "SectionViews" = BTreeMap::new()
    }
}

/// Errors writing settings. Loading intentionally has no error return: missing
/// and corrupt files both produce `AppSettings::default()` like the desktop app.
#[derive(Debug, Error)]
pub enum SettingsError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

impl AppSettings {
    pub const DEFAULT_IMAGE_BASE_URL: &'static str =
        crate::models::settings::DEFAULT_IMAGE_BASE_URL;

    /// Read settings with case-insensitive keys, comments, trailing commas and
    /// numeric strings. The untouched old plain-HTTP default is migrated.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        let parsed: Option<Self> = crate::json::from_str_lenient(json)?;
        let mut settings = parsed.unwrap_or_default();
        if settings.image_base_url.trim_end_matches('/') == LEGACY_HTTP_IMAGE_BASE_URL {
            settings.image_base_url = DEFAULT_IMAGE_BASE_URL.to_owned();
        }
        Ok(settings)
    }

    /// Load a settings file, falling back to defaults when it is absent,
    /// unreadable, malformed, or contains invalid values.
    pub fn load(file: impl AsRef<Path>) -> Self {
        crate::json::read_text_file(file)
            .ok()
            .and_then(|json| Self::from_json(&json).ok())
            .unwrap_or_default()
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        crate::json::to_string_pretty(self)
    }

    /// Save indented JSON. The caller's `AppPaths` has already created the
    /// parent directory, matching the reference implementation.
    pub fn save(&self, file: impl AsRef<Path>) -> Result<(), SettingsError> {
        fs::write(file, self.to_json()?)?;
        Ok(())
    }
}
