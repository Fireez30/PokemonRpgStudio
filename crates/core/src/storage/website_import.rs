//! Import website server folders, encounter exports, and library bundles.

use super::markdown_import::MarkdownSheetImporter;
use super::{StorageError, UserLibrary};
use crate::data::GameData;
use crate::models::{SheetRecord, TeamRecord, ZoneRecord, new_guid};
use serde_json::Value;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Counts produced by a website import. JSON array entries are counted
/// individually, so `skipped` can exceed the number of physical files.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub sheets: usize,
    pub teams: usize,
    pub zones: usize,
    pub skipped: usize,
    pub warnings: Vec<String>,
}

impl ImportReport {
    pub fn total(&self) -> usize {
        self.sheets + self.teams + self.zones
    }

    pub fn all_warnings(&self) -> &[String] {
        &self.warnings
    }
}

impl fmt::Display for ImportReport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "Imported {} sheet(s), {} team(s), {} zone(s)",
            self.sheets, self.teams, self.zones
        )?;
        if self.skipped > 0 {
            write!(formatter, "; skipped {} file(s).", self.skipped)
        } else {
            formatter.write_str(".")
        }
    }
}

/// Imports JSON files written by the website and Markdown sheets from the
/// Pokémon Generator. Valid IDs are retained so team slots still point to the
/// right sheets.
#[derive(Clone, Copy, Debug, Default)]
pub struct WebsiteImporter;

impl WebsiteImporter {
    pub fn import_path(
        path: impl AsRef<Path>,
        library: &UserLibrary,
        data: Option<&GameData>,
    ) -> Result<ImportReport, StorageError> {
        let path = path.as_ref();
        let files = discovery_files(path, data.is_some())?;
        let mut report = ImportReport::default();

        for file in files {
            if is_markdown_file(&file) {
                let name = file
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("")
                    .to_owned();
                // As in the reference importer, failure to read a discovered
                // Markdown file is an I/O error rather than a bad-record skip.
                let markdown = crate::json::read_text_file(&file)?;
                let Some(data) = data else {
                    report.skipped += 1;
                    report
                        .warnings
                        .push(format!("{name}: not a Pokémon sheet."));
                    continue;
                };
                if !MarkdownSheetImporter::looks_like_sheet(&markdown) {
                    report.skipped += 1;
                    report
                        .warnings
                        .push(format!("{name}: not a Pokémon sheet."));
                    continue;
                }
                match MarkdownSheetImporter::parse(&markdown, data, Some(&name)) {
                    Ok(result) => {
                        let mut sheet = result.sheet;
                        let warnings = result.warnings;
                        match library.sheets.save(&mut sheet, true) {
                            Ok(_) => {
                                report.sheets += 1;
                                report.warnings.extend(
                                    warnings
                                        .into_iter()
                                        .map(|warning| format!("{name}: {warning}")),
                                );
                            }
                            Err(error) => {
                                report.skipped += 1;
                                report.warnings.push(format!("{name}: {error}"));
                            }
                        }
                    }
                    Err(error) => {
                        report.skipped += 1;
                        report.warnings.push(format!("{name}: {error}"));
                    }
                }
                continue;
            }

            // JSON parse/read failures skip this file. Failures for one array
            // item are handled by import_record and skip only that item.
            let root = crate::json::read_text_file(&file)
                .ok()
                .and_then(|json| serde_json::from_str::<Value>(&json).ok());
            let Some(root) = root else {
                report.skipped += 1;
                continue;
            };
            if let Value::Array(items) = &root {
                for item in items {
                    report.count(import_record(item, &file, library));
                }
            } else {
                report.count(import_record(&root, &file, library));
            }
        }
        Ok(report)
    }

    pub fn import_path_without_data(
        path: impl AsRef<Path>,
        library: &UserLibrary,
    ) -> Result<ImportReport, StorageError> {
        Self::import_path(path, library, None)
    }
}

impl ImportReport {
    fn count(&mut self, kind: RecordKind) {
        match kind {
            RecordKind::Sheet => self.sheets += 1,
            RecordKind::Team => self.teams += 1,
            RecordKind::Zone => self.zones += 1,
            RecordKind::None => self.skipped += 1,
        }
    }
}

pub fn import_path(
    path: impl AsRef<Path>,
    library: &UserLibrary,
    data: Option<&GameData>,
) -> Result<ImportReport, StorageError> {
    WebsiteImporter::import_path(path, library, data)
}

pub fn import_path_without_data(
    path: impl AsRef<Path>,
    library: &UserLibrary,
) -> Result<ImportReport, StorageError> {
    WebsiteImporter::import_path_without_data(path, library)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RecordKind {
    None,
    Sheet,
    Team,
    Zone,
}

fn import_record(node: &Value, file: &Path, library: &UserLibrary) -> RecordKind {
    let Value::Object(object) = node else {
        return RecordKind::None;
    };

    // Detection is deliberately case-sensitive even though model
    // deserialization accepts case-insensitive property names.
    if object.contains_key("state") || object.contains_key("pokemonName") {
        let Ok(mut record) = serde_json::from_value::<SheetRecord>(node.clone()) else {
            return RecordKind::None;
        };
        if record.nickname.trim().is_empty() {
            record.nickname = record.pokemon_name.clone();
        }
        if record.state.chosen_pokemon.trim().is_empty() {
            record.state.chosen_pokemon = record.pokemon_name.clone();
        }
        return if library.sheets.save(&mut record, false).is_ok() {
            RecordKind::Sheet
        } else {
            RecordKind::None
        };
    }

    if object.contains_key("slots") {
        let Ok(mut record) = serde_json::from_value::<TeamRecord>(node.clone()) else {
            return RecordKind::None;
        };
        record.normalize();
        return if library.teams.save(&mut record, false).is_ok() {
            RecordKind::Team
        } else {
            RecordKind::None
        };
    }

    if object.contains_key("sections") {
        let Ok(mut record) = serde_json::from_value::<ZoneRecord>(node.clone()) else {
            return RecordKind::None;
        };
        if record.name.trim().is_empty() {
            record.name = record.zone_name.clone().unwrap_or_else(|| {
                file.file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("")
                    .to_owned()
            });
        }
        record.zone_name = None;
        if !object.contains_key("id") {
            record.id = new_guid();
        }
        return if library.zones.save(&mut record, false).is_ok() {
            RecordKind::Zone
        } else {
            RecordKind::None
        };
    }

    RecordKind::None
}

fn discovery_files(path: &Path, include_markdown: bool) -> io::Result<Vec<PathBuf>> {
    if path.is_file() {
        return Ok(vec![path.to_path_buf()]);
    }
    if !path.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "Path not found."));
    }

    let mut files = Vec::new();
    for subdirectory in ["pokemon_cards", "teams", "zones"] {
        let directory = path.join(subdirectory);
        if directory.is_dir() {
            files.extend(files_with_extension(&directory, "json")?);
        }
    }
    if files.is_empty() {
        files.extend(files_with_extension(path, "json")?);
    }
    // Root-only Markdown discovery; `.markdown` works as a direct file but is
    // intentionally not enumerated here.
    if include_markdown {
        files.extend(files_with_extension(path, "md")?);
    }
    Ok(files)
}

fn files_with_extension(directory: &Path, extension: &str) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|value| value.to_str()) == Some(extension) {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

fn is_markdown_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("markdown")
        })
}
