//! Persistent whiteboard document and its images.

use super::StorageError;
use super::common::{
    atomic_write, delete_unused_images, image_path, import_image, json_error, read_error,
};
use crate::models::Whiteboard;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct WhiteboardStore {
    directory: PathBuf,
}

impl WhiteboardStore {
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

    pub fn board_file(&self) -> PathBuf {
        self.directory.join("board.json")
    }

    /// Load and normalize the board, distinguishing a missing file from a
    /// corrupt or unreadable one. A missing `board.json` returns the
    /// normalized default board. An existing file that cannot be read or
    /// parsed is returned as `Err` annotated with the path — never as a
    /// fallback empty success. Reading goes through the BOM-aware text
    /// decoder, so UTF-16/UTF-8-BOM boards load the way they do in the
    /// reference application, where a plain `fs::read_to_string` would fail.
    /// Unlike the shop and wiki stores, no `.broken` backup is written and no
    /// image cleanup is performed here; callers must only call
    /// [`WhiteboardStore::delete_unused_images`] after a successful checked
    /// load, so a corrupt file can never authorize deleting every picture.
    pub fn load_checked(&self) -> Result<Whiteboard, StorageError> {
        let file = self.board_file();
        let json = match crate::json::read_text_file(&file) {
            Ok(json) => json,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(Whiteboard::default().normalized());
            }
            Err(error) => return Err(read_error(&file, error)),
        };
        Whiteboard::from_json(&json).map_err(|error| json_error(&file, error))
    }

    /// Load and normalize the board, collapsing any read or parse failure into
    /// the normalized default board, as the reference application does. Unlike
    /// shops and the wiki, a corrupt board is not backed up; it is simply
    /// replaced at the next save. This compatibility wrapper must not be used
    /// to authorize image cleanup or to replace a last-good snapshot; use
    /// [`WhiteboardStore::load_checked`] for that.
    pub fn load(&self) -> Whiteboard {
        self.load_checked()
            .unwrap_or_else(|_| Whiteboard::default().normalized())
    }

    /// Save the model's compact JSON using a temporary file and rename.
    pub fn save(&self, board: &Whiteboard) -> Result<(), StorageError> {
        atomic_write(&self.board_file(), &board.to_json()?)
    }

    pub fn import_image(&self, source_file: impl AsRef<Path>) -> Result<String, StorageError> {
        import_image(&self.images_directory(), source_file.as_ref())
    }

    pub fn image_path(&self, file_name: &str) -> Option<PathBuf> {
        image_path(&self.images_directory(), file_name)
    }

    pub fn image_path_opt(&self, file_name: Option<&str>) -> Option<PathBuf> {
        file_name.and_then(|name| self.image_path(name))
    }

    pub fn delete_unused_images(&self, board: &Whiteboard) -> Result<(), StorageError> {
        delete_unused_images(
            &self.images_directory(),
            board.all_items().map(|item| item.image_file.as_deref()),
        )
    }
}
