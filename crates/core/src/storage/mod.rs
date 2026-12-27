//! Persistent user libraries and import/export stores.

mod common;
pub mod folders;
pub mod local;
pub mod markdown_import;
pub mod search;
pub mod shop_store;
pub mod sorting;
pub mod website_import;
pub mod whiteboard_store;
pub mod wiki_store;

pub use crate::models::{AbilitySortKey, AppSettings, MoveSortKey, SettingsError, SheetSortKey};
pub use folders::SheetFolders;
pub use local::{AppPaths, JsonRecordStore, LibraryExporter, UserLibrary, export_all, is_valid_id};
pub use markdown_import::{
    MarkdownImportError, MarkdownImportResult, MarkdownSheetImporter, looks_like_sheet,
    parse_markdown, parse_markdown_default,
};
pub use search::SheetSearch;
pub use shop_store::ShopStore;
pub use sorting::SheetSorting;
pub use website_import::{
    ImportReport, WebsiteImporter, import_path as import_website_path,
    import_path_without_data as import_website_path_without_data,
};
pub use whiteboard_store::WhiteboardStore;
pub use wiki_store::ItemWikiStore;

use thiserror::Error;

/// Failures produced by explicit storage operations.
///
/// Compatibility `load` methods deliberately collapse missing or corrupt
/// documents into normalized empty values, as in the reference application.
/// Safety-sensitive callers must use `load_checked`, `get_checked`, or
/// `list_checked`: those distinguish missing documents from corrupt/unreadable
/// ones and never return a partial snapshot as authoritative.
#[derive(Debug, Error)]
pub enum StorageError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("Invalid id '{0}'.")]
    InvalidId(String),
    #[error("{0}")]
    InvalidFolder(String),
    #[error("{0}")]
    InvalidImport(String),
    #[error(transparent)]
    Base64(#[from] base64::DecodeError),
}
