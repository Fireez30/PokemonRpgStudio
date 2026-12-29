//! UI-independent persisted and reference-data models.

pub mod game;
pub mod settings;
pub mod sheet;
pub mod shop;
pub mod team;
pub mod trainer;
pub mod whiteboard;
pub mod wiki;
pub mod zone;

pub use game::*;
pub use settings::*;
pub use sheet::*;
pub use shop::*;
pub use team::*;
pub use trainer::*;
pub use whiteboard::*;
pub use wiki::*;
pub use zone::*;

use chrono::{DateTime, Utc};
use serde_json::Value;
use std::collections::BTreeMap;

/// Unknown JSON properties retained by models with extension data.
pub type ExtraFields = BTreeMap<String, Value>;

/// .NET's default `Guid.NewGuid().ToString()` ("D") representation.
pub(crate) fn new_guid() -> String {
    uuid::Uuid::new_v4().hyphenated().to_string()
}

/// .NET's `Guid.NewGuid().ToString("N")` representation.
pub(crate) fn new_guid_simple() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Common behavior of records persisted as one JSON file.
pub trait StoredRecord {
    fn id(&self) -> &str;
    fn set_id(&mut self, id: String);
    fn display_name(&self) -> String;
    fn created_at(&self) -> DateTime<Utc>;
    fn set_created_at(&mut self, value: DateTime<Utc>);
    fn updated_at(&self) -> DateTime<Utc>;
    fn set_updated_at(&mut self, value: DateTime<Utc>);
}

/// A stored record that can be placed in a slash-separated library folder.
pub trait FolderRecord: StoredRecord {
    fn folder(&self) -> &str;
    fn set_folder(&mut self, folder: String);
}
