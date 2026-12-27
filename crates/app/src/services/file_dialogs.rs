//! Synchronous native file, save, and folder pickers built on `rfd`.
//!
//! All pickers return `None` when the user cancels. They are intentionally
//! thin wrappers: project validation and Pokémon-specific paths belong to the
//! core integration layer.

use std::path::PathBuf;

/// A named extension filter accepted by the native dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFilter {
    pub name: String,
    pub extensions: Vec<String>,
}

impl FileFilter {
    pub fn new<I, S>(name: impl Into<String>, extensions: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: ToString,
    {
        Self {
            name: name.into(),
            extensions: extensions
                .into_iter()
                .map(|extension| extension.to_string())
                .collect(),
        }
    }

    pub fn json() -> Self {
        Self::new("JSON", ["json"])
    }

    pub fn images() -> Self {
        Self::new("Images", ["png", "jpg", "jpeg", "webp"])
    }

    pub fn all_files() -> Self {
        Self::new("All files", ["*"])
    }
}

/// Options shared by open, save, and folder dialogs.
#[derive(Clone, Debug, Default)]
pub struct FileDialogOptions {
    pub title: Option<String>,
    pub directory: Option<PathBuf>,
    pub file_name: Option<String>,
    pub filters: Vec<FileFilter>,
}

impl FileDialogOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn with_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.directory = Some(directory.into());
        self
    }

    pub fn with_file_name(mut self, file_name: impl Into<String>) -> Self {
        self.file_name = Some(file_name.into());
        self
    }

    pub fn with_filter(mut self, filter: FileFilter) -> Self {
        self.filters.push(filter);
        self
    }

    pub fn with_filters(mut self, filters: impl IntoIterator<Item = FileFilter>) -> Self {
        self.filters.extend(filters);
        self
    }
}

fn dialog(options: &FileDialogOptions) -> rfd::FileDialog {
    let mut dialog = rfd::FileDialog::new();
    if let Some(title) = &options.title {
        dialog = dialog.set_title(title.clone());
    }
    if let Some(directory) = &options.directory {
        dialog = dialog.set_directory(directory);
    }
    if let Some(file_name) = &options.file_name {
        dialog = dialog.set_file_name(file_name.clone());
    }
    for filter in &options.filters {
        dialog = dialog.add_filter(filter.name.clone(), &filter.extensions);
    }
    dialog
}

/// Stateless namespace for callers that want to inject a dialog service.
#[derive(Clone, Copy, Debug, Default)]
pub struct FileDialogs;

impl FileDialogs {
    pub fn open_file(&self, options: &FileDialogOptions) -> Option<PathBuf> {
        open_file(options)
    }

    pub fn open_files(&self, options: &FileDialogOptions) -> Option<Vec<PathBuf>> {
        open_files(options)
    }

    pub fn save_file(&self, options: &FileDialogOptions) -> Option<PathBuf> {
        save_file(options)
    }

    pub fn pick_folder(&self, options: &FileDialogOptions) -> Option<PathBuf> {
        pick_folder(options)
    }
}

/// Ask the user to open one file.
pub fn open_file(options: &FileDialogOptions) -> Option<PathBuf> {
    dialog(options).pick_file()
}

/// Ask the user to open one or more files.
pub fn open_files(options: &FileDialogOptions) -> Option<Vec<PathBuf>> {
    dialog(options).pick_files()
}

/// Ask the user where to save a file.
pub fn save_file(options: &FileDialogOptions) -> Option<PathBuf> {
    dialog(options).save_file()
}

/// Ask the user to choose a folder.
pub fn pick_folder(options: &FileDialogOptions) -> Option<PathBuf> {
    dialog(options).pick_folder()
}

/// Open one file with default options.
pub fn pick_file() -> Option<PathBuf> {
    open_file(&FileDialogOptions::default())
}

/// Open files with default options.
pub fn pick_files() -> Option<Vec<PathBuf>> {
    open_files(&FileDialogOptions::default())
}

/// Save with a suggested file name and no filters.
pub fn save_file_with_name(file_name: impl Into<String>) -> Option<PathBuf> {
    save_file(&FileDialogOptions::default().with_file_name(file_name))
}

/// Choose a folder with default options.
pub fn pick_folder_default() -> Option<PathBuf> {
    pick_folder(&FileDialogOptions::default())
}
