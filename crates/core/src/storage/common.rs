use super::StorageError;
use crate::models::new_guid_simple;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut value = OsString::from(path.as_os_str());
    value.push(suffix);
    PathBuf::from(value)
}

/// Write and flush a randomly named sibling temporary file, then atomically
/// persist it over `path`. `NamedTempFile::persist` uses `rename` on Unix and
/// `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING` on Windows, so an existing
/// destination is replaced without first truncating it or making it disappear.
/// Readers see either the complete old file or the complete new file. Failed
/// writes and persists drop the `NamedTempFile`, cleaning up the sibling.
/// The parent directory is not synced, so this is not a crash-durability guarantee.
pub(crate) fn atomic_write(path: &Path, contents: &str) -> Result<(), StorageError> {
    Ok(atomic_write_bytes(path, contents.as_bytes())?)
}

/// Byte-oriented variant of [`atomic_write`], sharing the same sibling
/// temporary file, `sync_all`, and atomic persist behavior.
pub(crate) fn atomic_write_bytes(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let mut temporary = tempfile::NamedTempFile::with_suffix_in(".tmp", parent)?;
    temporary.write_all(contents)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

/// Copy `source` over `target` through a randomly named sibling temporary
/// file: the source is streamed with `io::copy`, synced with `sync_all`, then
/// atomically persisted over the destination with the same replace semantics
/// as [`atomic_write`]. A failed source open, copy, sync, or persist leaves
/// any previous destination file untouched and drops the `NamedTempFile`,
/// cleaning up the sibling. The parent directory is not synced, so this is
/// not a crash-durability guarantee.
pub(crate) fn atomic_copy(source: &Path, target: &Path) -> std::io::Result<()> {
    let parent = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let mut temporary = tempfile::NamedTempFile::with_suffix_in(".tmp", parent)?;
    let mut reader = fs::File::open(source)?;
    std::io::copy(&mut reader, temporary.as_file_mut())?;
    temporary.as_file().sync_all()?;
    temporary.persist(target).map_err(|error| error.error)?;
    Ok(())
}

/// Annotate an I/O failure with the path that caused it, keeping the
/// original [`std::io::ErrorKind`] so callers can still match on it.
pub(crate) fn read_error(path: &Path, error: std::io::Error) -> StorageError {
    StorageError::Io(std::io::Error::new(
        error.kind(),
        format!("Could not read {}: {error}", path.display()),
    ))
}

/// Annotate a JSON failure with the path that caused it.
pub(crate) fn json_error(path: &Path, error: serde_json::Error) -> StorageError {
    StorageError::Json(serde::de::Error::custom(format!(
        "Could not parse {}: {error}",
        path.display()
    )))
}

/// Best-effort backup of a corrupt or unreadable document to
/// `<path>.broken`, atomically replacing any previous backup. Failures are
/// ignored: the backup must never mask the original load error.
pub(crate) fn backup_broken_copy(path: &Path) {
    let _ = atomic_copy(path, &with_suffix(path, ".broken"));
}

fn lowercase_extension(path: &Path) -> String {
    match path.extension() {
        Some(extension) if !extension.is_empty() => {
            format!(".{}", extension.to_string_lossy().to_lowercase())
        }
        _ => String::new(),
    }
}

pub(crate) fn import_image(
    images_directory: &Path,
    source_file: &Path,
) -> Result<String, StorageError> {
    fs::create_dir_all(images_directory)?;
    let name = format!("{}{}", new_guid_simple(), lowercase_extension(source_file));
    // The generated name should be fresh, but copy atomically anyway so a
    // collision can never truncate an existing picture.
    atomic_copy(source_file, &images_directory.join(&name))?;
    Ok(name)
}

pub(crate) fn save_image_bytes(
    images_directory: &Path,
    bytes: &[u8],
    extension: &str,
) -> Result<String, StorageError> {
    fs::create_dir_all(images_directory)?;
    let name = format!("{}{}", new_guid_simple(), extension);
    atomic_write_bytes(&images_directory.join(&name), bytes)?;
    Ok(name)
}

/// Return a path only for one portable, plain file name. Both slash directions
/// are rejected on every host so a save file cannot become unsafe when moved
/// between Unix and Windows.
pub(crate) fn image_path(images_directory: &Path, file_name: &str) -> Option<PathBuf> {
    if file_name.is_empty()
        || file_name.contains(['/', '\\', '\0'])
        || matches!(file_name, "." | "..")
    {
        return None;
    }
    let path = Path::new(file_name);
    let mut components = path.components();
    if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some() {
        return None;
    }
    Some(images_directory.join(path))
}

pub(crate) fn delete_unused_images<'a>(
    images_directory: &Path,
    used: impl IntoIterator<Item = Option<&'a str>>,
) -> Result<(), StorageError> {
    if !images_directory.is_dir() {
        return Ok(());
    }
    let used: HashSet<String> = used
        .into_iter()
        .flatten()
        .map(|name| name.to_lowercase())
        .collect();
    for entry in fs::read_dir(images_directory)? {
        let entry = entry?;
        if !entry.path().is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if !used.contains(&name) {
            // Cleanup is best effort; a locked file is retried next time.
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(())
}
