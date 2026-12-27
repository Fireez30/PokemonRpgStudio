//! Persistent user-maintained item wiki.

use super::StorageError;
use super::common::{
    atomic_write, backup_broken_copy, delete_unused_images, image_path, import_image, json_error,
    read_error,
};
use crate::models::ItemWikiBook;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct ItemWikiStore {
    directory: PathBuf,
}

impl ItemWikiStore {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn images_directory(&self) -> PathBuf {
        self.directory.join("images")
    }

    pub fn items_file(&self) -> PathBuf {
        self.directory.join("items.json")
    }

    /// Load and normalize the wiki, distinguishing a missing file from a
    /// corrupt or unreadable one. A missing `items.json` returns the
    /// normalized default book. An existing file that cannot be read or
    /// parsed is copied to `items.json.broken` on a best-effort basis and
    /// returned as `Err` annotated with the path — never as a fallback empty
    /// success. Reading goes through the BOM-aware text decoder. No image
    /// cleanup is performed here; callers must only call
    /// [`ItemWikiStore::delete_unused_images`] after a successful checked
    /// load, so a corrupt file can never authorize deleting every picture.
    pub fn load_checked(&self) -> Result<ItemWikiBook, StorageError> {
        let file = self.items_file();
        let json = match crate::json::read_text_file(&file) {
            Ok(json) => json,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(ItemWikiBook::default().normalized());
            }
            Err(error) => {
                backup_broken_copy(&file);
                return Err(read_error(&file, error));
            }
        };
        ItemWikiBook::from_json(&json).map_err(|error| {
            backup_broken_copy(&file);
            json_error(&file, error)
        })
    }

    /// Load and normalize the wiki, collapsing any read or parse failure into
    /// the normalized default book, as the reference application does. The
    /// checked load has already copied a corrupt file to `items.json.broken`
    /// on a best-effort basis. This compatibility wrapper must not be used to
    /// authorize image cleanup; use [`ItemWikiStore::load_checked`] for that.
    pub fn load(&self) -> ItemWikiBook {
        self.load_checked()
            .unwrap_or_else(|_| ItemWikiBook::default().normalized())
    }

    /// Save indented JSON using a temporary file and rename.
    pub fn save(&self, book: &ItemWikiBook) -> Result<(), StorageError> {
        atomic_write(&self.items_file(), &book.to_json()?)
    }

    /// Copy a picture into the wiki and return its generated flat file name.
    pub fn import_image(&self, source_file: impl AsRef<Path>) -> Result<String, StorageError> {
        import_image(&self.images_directory(), source_file.as_ref())
    }

    pub fn image_path(&self, file_name: &str) -> Option<PathBuf> {
        image_path(&self.images_directory(), file_name)
    }

    pub fn image_path_opt(&self, file_name: Option<&str>) -> Option<PathBuf> {
        file_name.and_then(|name| self.image_path(name))
    }

    /// Delete top-level image files no wiki item references, ignoring case.
    pub fn delete_unused_images(&self, book: &ItemWikiBook) -> Result<(), StorageError> {
        delete_unused_images(
            &self.images_directory(),
            book.items.iter().map(|item| item.picture.as_deref()),
        )
    }
}
