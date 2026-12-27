//! Slash-separated sheet and zone library folders.

use super::StorageError;
use super::local::JsonRecordStore;
use crate::models::FolderRecord;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::cmp::Ordering;

pub const SEPARATOR: char = '/';

fn folded(value: &str) -> String {
    value.to_lowercase()
}

fn eq_ignore_case(left: &str, right: &str) -> bool {
    folded(left) == folded(right)
}

/// `"  Campaign / /Fire team "` becomes `"Campaign/Fire team"`.
/// Backslashes are treated as separators on every platform.
pub fn normalize(path: &str) -> String {
    path.replace('\\', "/")
        .split('/')
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

pub fn normalize_optional(path: Option<&str>) -> String {
    normalize(path.unwrap_or(""))
}

pub fn name(path: &str) -> &str {
    path.rsplit_once('/').map(|(_, name)| name).unwrap_or(path)
}

/// Parent folder, or `""` for a top-level path.
pub fn parent(path: &str) -> &str {
    path.rsplit_once('/')
        .map(|(parent, _)| parent)
        .unwrap_or("")
}

/// Number of separators in a nonempty path. Thus a top-level folder has depth
/// zero and `A/B` has depth one, matching the reference implementation.
pub fn depth(path: &str) -> usize {
    if path.is_empty() {
        0
    } else {
        path.chars()
            .filter(|character| *character == SEPARATOR)
            .count()
    }
}

pub fn combine(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        normalize(name)
    } else {
        normalize(&format!("{parent}/{name}"))
    }
}

/// True when `path` is `folder` or one of its descendants. The empty folder
/// contains only other empty paths, not every path.
pub fn is_inside(path: &str, folder: &str) -> bool {
    if folder.is_empty() {
        return path.is_empty();
    }
    let path = folded(path);
    let folder = folded(folder);
    path == folder || path.starts_with(&format!("{folder}/"))
}

/// Path after renaming/moving `from` to `to`; descendants follow. If the path
/// is outside `from`, its original, unnormalized text is returned.
pub fn rename(path: &str, from: &str, to: &str) -> String {
    if from.is_empty() || !is_inside(path, from) {
        return path.to_owned();
    }

    // Usually the case-insensitive match has the same byte length and this
    // preserves the exact suffix, including its original casing.
    if path.len() >= from.len() && path.is_char_boundary(from.len()) {
        let suffix = &path[from.len()..];
        if suffix.is_empty() || suffix.starts_with('/') {
            return normalize(&format!("{to}{suffix}"));
        }
    }

    // Unicode case folding can change byte lengths. Fall back to complete
    // segments rather than slicing at an invalid or incorrect boundary.
    let segment_count = from.split('/').count();
    let suffix = path
        .split('/')
        .skip(segment_count)
        .collect::<Vec<_>>()
        .join("/");
    if suffix.is_empty() {
        normalize(to)
    } else {
        normalize(&format!("{to}/{suffix}"))
    }
}

fn push_distinct(folders: &mut Vec<String>, candidate: String) -> bool {
    if folders
        .iter()
        .any(|existing| eq_ignore_case(existing, &candidate))
    {
        false
    } else {
        folders.push(candidate);
        true
    }
}

fn compare_segments(left: &str, right: &str) -> Ordering {
    let mut left = left.split(SEPARATOR);
    let mut right = right.split(SEPARATOR);
    loop {
        match (left.next(), right.next()) {
            (Some(left), Some(right)) => {
                let ordering = folded(left).cmp(&folded(right));
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => return Ordering::Equal,
        }
    }
}

fn all_normalized(paths: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut folders = Vec::new();
    for raw in paths {
        let mut path = normalize(&raw);
        while !path.is_empty() && push_distinct(&mut folders, path.clone()) {
            path = parent(&path).to_owned();
        }
    }
    // Stable sorting retains the first spelling for case-only ties.
    folders.sort_by(|left, right| compare_segments(left, right));
    folders
}

/// Every record/saved folder and its parents, sorted segment by segment as a
/// tree. Matching and de-duplication ignore case.
pub fn all_paths<'a>(
    record_folders: impl IntoIterator<Item = &'a str>,
    saved_folders: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    all_normalized(
        record_folders
            .into_iter()
            .chain(saved_folders)
            .map(str::to_owned),
    )
}

/// Nullable-path variant corresponding to the C# `IEnumerable<string?>` API.
pub fn all_optional<'a>(
    record_folders: impl IntoIterator<Item = Option<&'a str>>,
    saved_folders: impl IntoIterator<Item = Option<&'a str>>,
) -> Vec<String> {
    all_normalized(
        record_folders
            .into_iter()
            .chain(saved_folders)
            .map(|path| path.unwrap_or("").to_owned()),
    )
}

pub fn all_records<T: FolderRecord>(records: &[T], saved_folders: &[String]) -> Vec<String> {
    all_paths(
        records.iter().map(|record| record.folder()),
        saved_folders.iter().map(String::as_str),
    )
}

/// Remember a new empty folder and return its normalized path. Empty names
/// produce `""`; case-only duplicates are not added.
pub fn create(saved: &mut Vec<String>, parent: &str, name: &str) -> String {
    let path = combine(&normalize(parent), name);
    if !path.is_empty() {
        push_distinct(saved, path.clone());
    }
    path
}

/// Move a folder, its descendants, and its records. Records are saved without
/// touching `UpdatedAt`; no record is deleted. Moving into an existing folder
/// merges both and keeps the destination in the saved-folder list.
pub fn move_folder<T>(
    store: &JsonRecordStore<T>,
    saved: &mut Vec<String>,
    from: &str,
    to: &str,
) -> Result<usize, StorageError>
where
    T: FolderRecord + Serialize + DeserializeOwned,
{
    let from = normalize(from);
    let to = normalize(to);
    if from.is_empty() || eq_ignore_case(&from, &to) {
        return Ok(0);
    }
    if is_inside(&to, &from) {
        return Err(StorageError::InvalidFolder(
            "A folder can't be moved inside itself.".to_owned(),
        ));
    }

    let mut changed = 0;
    for mut record in store.list()? {
        let path = normalize(record.folder());
        if !is_inside(&path, &from) {
            continue;
        }
        record.set_folder(rename(&path, &from, &to));
        store.save(&mut record, false)?;
        changed += 1;
    }

    let mut kept = Vec::new();
    for folder in saved.iter() {
        let path = normalize(folder);
        let mapped = if is_inside(&path, &from) {
            rename(&path, &from, &to)
        } else {
            path
        };
        if !mapped.is_empty() {
            push_distinct(&mut kept, mapped);
        }
    }
    if !to.is_empty() {
        push_distinct(&mut kept, to);
    }
    *saved = kept;
    Ok(changed)
}

/// Rename the last segment of a folder.
pub fn rename_folder<T>(
    store: &JsonRecordStore<T>,
    saved: &mut Vec<String>,
    folder: &str,
    new_name: &str,
) -> Result<String, StorageError>
where
    T: FolderRecord + Serialize + DeserializeOwned,
{
    let normalized = normalize(folder);
    let target = combine(parent(&normalized), new_name);
    if target.is_empty() {
        return Ok(folder.to_owned());
    }
    move_folder(store, saved, folder, &target)?;
    Ok(target)
}

/// Delete a folder by moving its records and descendants to its parent.
pub fn delete_folder<T>(
    store: &JsonRecordStore<T>,
    saved: &mut Vec<String>,
    folder: &str,
) -> Result<usize, StorageError>
where
    T: FolderRecord + Serialize + DeserializeOwned,
{
    let folder = normalize(folder);
    let parent = parent(&folder).to_owned();
    move_folder(store, saved, &folder, &parent)
}

/// Namespace-style facade for callers ported from `SheetFolders.cs`.
pub struct SheetFolders;

impl SheetFolders {
    pub const SEPARATOR: char = SEPARATOR;

    pub fn normalize(path: &str) -> String {
        normalize(path)
    }

    pub fn normalize_optional(path: Option<&str>) -> String {
        normalize_optional(path)
    }

    pub fn name(path: &str) -> &str {
        name(path)
    }

    pub fn parent(path: &str) -> &str {
        parent(path)
    }

    pub fn depth(path: &str) -> usize {
        depth(path)
    }

    pub fn combine(parent: &str, name: &str) -> String {
        combine(parent, name)
    }

    pub fn is_inside(path: &str, folder: &str) -> bool {
        is_inside(path, folder)
    }

    pub fn rename(path: &str, from: &str, to: &str) -> String {
        rename(path, from, to)
    }

    pub fn all<'a>(
        record_folders: impl IntoIterator<Item = &'a str>,
        saved_folders: impl IntoIterator<Item = &'a str>,
    ) -> Vec<String> {
        all_paths(record_folders, saved_folders)
    }

    pub fn all_optional<'a>(
        record_folders: impl IntoIterator<Item = Option<&'a str>>,
        saved_folders: impl IntoIterator<Item = Option<&'a str>>,
    ) -> Vec<String> {
        all_optional(record_folders, saved_folders)
    }

    pub fn all_records<T: FolderRecord>(records: &[T], saved_folders: &[String]) -> Vec<String> {
        all_records(records, saved_folders)
    }

    pub fn create(saved: &mut Vec<String>, parent: &str, name: &str) -> String {
        create(saved, parent, name)
    }

    pub fn move_folder<T>(
        store: &JsonRecordStore<T>,
        saved: &mut Vec<String>,
        from: &str,
        to: &str,
    ) -> Result<usize, StorageError>
    where
        T: FolderRecord + Serialize + DeserializeOwned,
    {
        move_folder(store, saved, from, to)
    }

    pub fn rename_folder<T>(
        store: &JsonRecordStore<T>,
        saved: &mut Vec<String>,
        folder: &str,
        new_name: &str,
    ) -> Result<String, StorageError>
    where
        T: FolderRecord + Serialize + DeserializeOwned,
    {
        rename_folder(store, saved, folder, new_name)
    }

    pub fn delete_folder<T>(
        store: &JsonRecordStore<T>,
        saved: &mut Vec<String>,
        folder: &str,
    ) -> Result<usize, StorageError>
    where
        T: FolderRecord + Serialize + DeserializeOwned,
    {
        delete_folder(store, saved, folder)
    }
}
