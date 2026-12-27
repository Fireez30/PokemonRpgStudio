//! Common application services and owned core-backed application state.

pub mod app_services;
pub mod clipboard;
pub mod file_dialogs;
pub mod image_cache;

pub use app_services::{
    AppServices, AppServicesError, DATA_VERSION_FILE, DataInstallReport, DataSeedReport,
    TYPE_CHART_FILE,
};
pub use clipboard::{ClipboardService, copy_text};
pub use file_dialogs::{FileDialogOptions, FileDialogs, FileFilter};
pub use image_cache::{
    DEFAULT_DECODE_WIDTH, ImageCacheError, ImageCacheKey, ImageTextureCache, canonical_key,
    decode_image,
};
