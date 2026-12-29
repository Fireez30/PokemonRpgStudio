//! Trainer sheet library: shared workspace and the interactive viewer page.
//!
//! The two trainer pages deliberately share one [`TrainerWorkspace`], the same
//! way the shop pages share a [`ShopWorkspace`](super::shops::ShopWorkspace).
//! The workspace owns the loaded [`TrainerRecord`] snapshots and tracks
//! per-record dirty/deleted ids so the shell can persist each trainer as its
//! own JSON file through `JsonRecordStore<TrainerRecord>`.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;
use std::rc::Rc;

use eframe::egui;
use pokemon_rpg_studio_core::export::TrainerExporter;
use pokemon_rpg_studio_core::models::TrainerRecord;
use pokemon_rpg_studio_core::rules::TrainerRules;

use crate::theme::{SPACING_SM, context_palette};
use crate::widgets::card;

/// An error produced by a trainer mutation or a local JSON operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrainerError {
    message: String,
}

impl TrainerError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for TrainerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for TrainerError {}

impl From<std::io::Error> for TrainerError {
    fn from(error: std::io::Error) -> Self {
        Self::new(error.to_string())
    }
}

impl From<serde_json::Error> for TrainerError {
    fn from(error: serde_json::Error) -> Self {
        Self::new(error.to_string())
    }
}

pub type TrainerResult<T> = Result<T, TrainerError>;

/// The handle passed to both trainer pages by the application shell.
pub type SharedTrainerWorkspace = Rc<RefCell<TrainerWorkspace>>;

/// The export scopes offered by the trainer pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrainerExportScope {
    Selected,
    All,
}

/// Sort orders offered by the trainer library. Group order always uses the
/// trainer name as a secondary key so members of one group stay predictable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrainerSortKey {
    #[default]
    Group,
    Name,
    Level,
    Updated,
}

impl TrainerSortKey {
    pub const ALL: [Self; 4] = [Self::Group, Self::Name, Self::Level, Self::Updated];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Group => "Group",
            Self::Name => "Name",
            Self::Level => "Level",
            Self::Updated => "Recently updated",
        }
    }
}

/// The formats a trainer can be exported to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrainerExportFormat {
    Json,
    Markdown,
}

impl TrainerExportFormat {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Markdown => "md",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Json => "JSON",
            Self::Markdown => "Markdown",
        }
    }
}

/// The result of importing trainer JSON into the workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrainerImportReport {
    pub imported_ids: Vec<String>,
    pub warnings: Vec<String>,
}

impl TrainerImportReport {
    pub fn len(&self) -> usize {
        self.imported_ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.imported_ids.is_empty()
    }
}

/// All mutable trainer state shared by the viewer and the editor.
///
/// Selection is stored by trainer ID rather than by a vector index. Dirty and
/// deleted IDs are tracked per record because every trainer is persisted as its
/// own JSON file, unlike the single-document shop book.
#[derive(Clone, Debug, Default)]
pub struct TrainerWorkspace {
    records: Vec<TrainerRecord>,
    selection: Option<String>,
    dirty_ids: BTreeSet<String>,
    deleted_ids: BTreeSet<String>,
    edit_requested: bool,
}

impl TrainerWorkspace {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn new_shared() -> SharedTrainerWorkspace {
        Rc::new(RefCell::new(Self::new()))
    }

    /// Replace the record snapshot after a load. Clears dirty/deleted tracking
    /// and keeps the selection when the record still exists. The shell only
    /// calls this when the workspace is clean so unsaved work is never erased.
    pub fn set_records(&mut self, records: Vec<TrainerRecord>) {
        let previous_selection = self.selection.clone();
        self.records = records;
        self.dirty_ids.clear();
        self.deleted_ids.clear();
        self.selection = previous_selection;
        self.ensure_selection();
    }

    pub fn records(&self) -> &[TrainerRecord] {
        &self.records
    }

    /// Existing non-empty group names, sorted case-insensitively and deduplicated.
    pub fn groups(&self) -> Vec<String> {
        trainer_groups(&self.records)
    }

    /// Group-sorted snapshots for selectors outside the main library page.
    pub fn records_by_group(&self) -> Vec<TrainerRecord> {
        sorted_trainers_by_group(&self.records)
    }

    /// Assign a trainer to a new or existing group. An empty name removes the
    /// trainer from its group. The existing JSON `folder` field is the storage
    /// representation, so older trainer files need no migration.
    pub fn set_trainer_group(&mut self, id: &str, group: &str) -> TrainerResult<()> {
        let group = group.trim();
        if group.chars().count() > 64 {
            return Err(TrainerError::new(
                "Group names are limited to 64 characters.",
            ));
        }
        let record = self
            .record_mut(id)
            .ok_or_else(|| TrainerError::new("Select a trainer before assigning a group."))?;
        record.folder = group.to_owned();
        Ok(())
    }

    pub fn record(&self, id: &str) -> Option<&TrainerRecord> {
        self.records.iter().find(|record| record.id == id)
    }

    pub fn record_mut(&mut self, id: &str) -> Option<&mut TrainerRecord> {
        if self.records.iter().any(|record| record.id == id) {
            self.dirty_ids.insert(id.to_owned());
            self.deleted_ids.remove(id);
            self.records.iter_mut().find(|record| record.id == id)
        } else {
            None
        }
    }

    pub fn is_dirty(&self) -> bool {
        !self.dirty_ids.is_empty() || !self.deleted_ids.is_empty()
    }

    pub fn dirty_ids(&self) -> impl Iterator<Item = &String> {
        self.dirty_ids.iter()
    }

    pub fn deleted_ids(&self) -> impl Iterator<Item = &String> {
        self.deleted_ids.iter()
    }

    /// Mark one record clean after the shell saved it.
    pub fn mark_saved(&mut self, id: &str) {
        self.dirty_ids.remove(id);
    }

    /// Forget a deletion after the shell removed the file.
    pub fn mark_deletion_saved(&mut self, id: &str) {
        self.deleted_ids.remove(id);
    }

    /// Mark a record dirty without changing it (used after a failed save).
    pub fn mark_dirty(&mut self, id: &str) {
        if self.record(id).is_some() {
            self.dirty_ids.insert(id.to_owned());
        }
    }

    pub fn ensure_selection(&mut self) {
        let next = self
            .selection
            .as_deref()
            .and_then(|id| self.record(id))
            .or_else(|| self.records.first())
            .map(|record| record.id.clone());
        self.selection = next;
    }

    pub fn selected_record(&self) -> Option<&TrainerRecord> {
        self.selection
            .as_deref()
            .and_then(|id| self.record(id))
            .or_else(|| self.records.first())
    }

    pub fn selected_record_mut(&mut self) -> Option<&mut TrainerRecord> {
        let id = self.selected_id().map(str::to_owned)?;
        self.record_mut(&id)
    }

    pub fn selected_id(&self) -> Option<&str> {
        self.selected_record().map(|record| record.id.as_str())
    }

    pub fn select_record(&mut self, id: &str) -> bool {
        if self.record(id).is_some() {
            self.selection = Some(id.to_owned());
            true
        } else {
            false
        }
    }

    pub fn set_selected_id(&mut self, id: Option<String>) -> bool {
        match id {
            Some(id) => self.select_record(&id),
            None => {
                self.selection = None;
                true
            }
        }
    }

    /// Create a new blank trainer, select it, and mark it dirty.
    pub fn new_trainer(&mut self) -> String {
        let record = TrainerRecord::default().normalized();
        let id = record.id.clone();
        self.records.push(record);
        self.dirty_ids.insert(id.clone());
        self.selection = Some(id.clone());
        id
    }

    /// Duplicate an existing trainer under a fresh id.
    pub fn duplicate_trainer(&mut self, id: &str) -> TrainerResult<String> {
        let source = self
            .record(id)
            .cloned()
            .ok_or_else(|| TrainerError::new("Select a trainer before duplicating it."))?;
        let mut copy = source;
        copy.id = pokemon_rpg_studio_core::models::TrainerRecord::default().id;
        copy.name = format!("{} (copy)", copy.name);
        copy.created_at = chrono::Utc::now();
        copy.updated_at = chrono::Utc::now();
        let new_id = copy.id.clone();
        self.records.push(copy);
        self.dirty_ids.insert(new_id.clone());
        self.selection = Some(new_id.clone());
        Ok(new_id)
    }

    /// Stage a trainer for deletion; the shell removes the file on the next
    /// flush. Returns false when the id is unknown.
    pub fn delete_trainer(&mut self, id: &str) -> bool {
        let Some(index) = self.records.iter().position(|record| record.id == id) else {
            return false;
        };
        self.records.remove(index);
        self.dirty_ids.remove(id);
        // Only track a deletion when the record was already persisted; a brand
        // new unsaved trainer simply disappears from the snapshot.
        if !id.is_empty() {
            self.deleted_ids.insert(id.to_owned());
        }
        self.ensure_selection();
        true
    }

    pub fn request_edit(&mut self) {
        self.edit_requested = true;
    }

    pub fn take_edit_request(&mut self) -> bool {
        std::mem::take(&mut self.edit_requested)
    }

    /// Serialize one trainer (or the whole library) for export.
    pub fn export_json(&self, scope: TrainerExportScope) -> TrainerResult<String> {
        match scope {
            TrainerExportScope::Selected => {
                let record = self
                    .selected_record()
                    .ok_or_else(|| TrainerError::new("Select a trainer before exporting it."))?;
                Ok(record.to_json()?)
            }
            TrainerExportScope::All => {
                if self.records.is_empty() {
                    return Err(TrainerError::new("There are no trainers to export."));
                }
                Ok(pokemon_rpg_studio_core::json::to_string_pretty(
                    &self.records,
                )?)
            }
        }
    }

    /// Render one trainer as a Markdown document.
    pub fn export_markdown(&self) -> TrainerResult<String> {
        let record = self
            .selected_record()
            .ok_or_else(|| TrainerError::new("Select a trainer before exporting it."))?;
        Ok(TrainerExporter::to_markdown(record))
    }

    /// Import trainer JSON: a single trainer object, an array, or
    /// `{ "trainers": [...] }`. Imported records get fresh ids on collision and
    /// start dirty so the shell persists them on the next flush.
    pub fn import_json(&mut self, json: &str) -> TrainerResult<TrainerImportReport> {
        let root: serde_json::Value = pokemon_rpg_studio_core::json::from_str_lenient(json)?;
        let values = trainer_json_values(root)?;
        if values.is_empty() {
            return Err(TrainerError::new("The JSON contains no trainers."));
        }
        let mut records = Vec::with_capacity(values.len());
        for value in values {
            let record: TrainerRecord = serde_json::from_value(value)?;
            records.push(record.normalized());
        }
        Ok(self.import_records(records))
    }

    fn import_records(&mut self, records: Vec<TrainerRecord>) -> TrainerImportReport {
        let mut report = TrainerImportReport {
            imported_ids: Vec::new(),
            warnings: Vec::new(),
        };
        for mut record in records {
            if record.id.trim().is_empty() || self.record(&record.id).is_some() {
                let previous = record.id.clone();
                record.id = TrainerRecord::default().id;
                if !previous.is_empty() {
                    report.warnings.push(format!(
                        "ID {previous} already exists; imported the trainer as {}.",
                        record.id
                    ));
                }
            }
            let id = record.id.clone();
            self.records.push(record);
            self.deleted_ids.remove(&id);
            self.dirty_ids.insert(id.clone());
            report.imported_ids.push(id);
        }
        if let Some(first) = report.imported_ids.first().cloned() {
            self.selection = Some(first);
        }
        report
    }
}

/// Extract the candidate trainer values from a supported JSON root shape.
fn trainer_json_values(root: serde_json::Value) -> TrainerResult<Vec<serde_json::Value>> {
    use serde_json::Value;
    match root {
        Value::Array(values) => Ok(values),
        Value::Object(mut object) => {
            if let Some(Value::Array(values)) = object.remove("trainers") {
                Ok(values)
            } else if object.contains_key("name")
                || object.contains_key("skillsCurrent")
                || object.contains_key("customSkills")
            {
                Ok(vec![Value::Object(object)])
            } else {
                Err(TrainerError::new(
                    "A JSON entry does not contain trainer fields.",
                ))
            }
        }
        _ => Err(TrainerError::new("Expected a trainer object or array.")),
    }
}

fn normalized_group(group: &str) -> String {
    group.trim().to_lowercase()
}

fn trainer_group_label(record: &TrainerRecord) -> String {
    let group = record.folder.trim();
    if group.is_empty() {
        "Ungrouped".to_owned()
    } else {
        group.to_owned()
    }
}

fn trainer_groups(records: &[TrainerRecord]) -> Vec<String> {
    let mut groups: Vec<String> = records
        .iter()
        .map(|record| record.folder.trim())
        .filter(|group| !group.is_empty())
        .map(str::to_owned)
        .collect();
    groups.sort_by_key(|group| group.to_lowercase());
    groups.dedup_by(|left, right| left.to_lowercase() == right.to_lowercase());
    groups
}

fn compare_trainer_groups(left: &TrainerRecord, right: &TrainerRecord) -> Ordering {
    let left = normalized_group(&left.folder);
    let right = normalized_group(&right.folder);
    match (left.is_empty(), right.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => left.cmp(&right),
    }
}

fn compare_trainer_names(left: &TrainerRecord, right: &TrainerRecord) -> Ordering {
    left.display_name()
        .to_lowercase()
        .cmp(&right.display_name().to_lowercase())
        .then_with(|| left.id.cmp(&right.id))
}

fn sort_trainers(records: &mut [TrainerRecord], key: TrainerSortKey, descending: bool) {
    records.sort_by(|left, right| {
        let ordering = match key {
            TrainerSortKey::Group => {
                compare_trainer_groups(left, right).then_with(|| compare_trainer_names(left, right))
            }
            TrainerSortKey::Name => compare_trainer_names(left, right),
            TrainerSortKey::Level => left
                .level
                .total_cmp(&right.level)
                .then_with(|| compare_trainer_names(left, right)),
            TrainerSortKey::Updated => left
                .updated_at
                .cmp(&right.updated_at)
                .then_with(|| compare_trainer_names(left, right)),
        };
        if descending {
            ordering.reverse()
        } else {
            ordering
        }
    });
}

pub(crate) fn sorted_trainers_by_group(records: &[TrainerRecord]) -> Vec<TrainerRecord> {
    let mut sorted = records.to_vec();
    sort_trainers(&mut sorted, TrainerSortKey::Group, false);
    sorted
}

/// The interactive trainer library / viewer page (the "View" tab).
pub struct TrainersPage {
    workspace: SharedTrainerWorkspace,
    filter_text: String,
    group_filter: Option<String>,
    sort_key: TrainerSortKey,
    sort_descending: bool,
    new_group_name: String,
    hp_amount: i32,
    status: Option<String>,
    status_is_error: bool,
    delete_confirmation: Option<String>,
}

impl Default for TrainersPage {
    fn default() -> Self {
        Self::new()
    }
}

impl TrainersPage {
    pub fn new() -> Self {
        Self::with_workspace(TrainerWorkspace::new_shared())
    }

    pub fn with_workspace(workspace: SharedTrainerWorkspace) -> Self {
        Self {
            workspace,
            filter_text: String::new(),
            group_filter: None,
            sort_key: TrainerSortKey::Group,
            sort_descending: false,
            new_group_name: String::new(),
            hp_amount: 1,
            status: None,
            status_is_error: false,
            delete_confirmation: None,
        }
    }

    pub fn workspace(&self) -> SharedTrainerWorkspace {
        Rc::clone(&self.workspace)
    }

    pub fn is_dirty(&self) -> bool {
        self.workspace.borrow().is_dirty()
    }

    pub fn take_edit_request(&self) -> bool {
        self.workspace.borrow_mut().take_edit_request()
    }

    pub fn set_status(&mut self, message: impl Into<String>, is_error: bool) {
        self.status = Some(message.into());
        self.status_is_error = is_error;
    }

    fn visible_records(&self, records: &[TrainerRecord]) -> Vec<TrainerRecord> {
        let filter = self.filter_text.trim().to_lowercase();
        let group_filter = self.group_filter.as_deref().map(normalized_group);
        let mut visible: Vec<TrainerRecord> = records
            .iter()
            .filter(|record| {
                if !filter.is_empty() && !record.name.to_lowercase().contains(&filter) {
                    return false;
                }
                match group_filter.as_deref() {
                    None => true,
                    Some(group) => normalized_group(&record.folder) == group,
                }
            })
            .cloned()
            .collect();
        sort_trainers(&mut visible, self.sort_key, self.sort_descending);
        visible
    }

    fn show_status(&mut self, ui: &mut egui::Ui) {
        let Some(status) = self.status.clone() else {
            return;
        };
        let colors = context_palette(ui.ctx());
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let color = if self.status_is_error {
                    colors.error
                } else {
                    colors.success
                };
                ui.label(egui::RichText::new(status).color(color));
                if ui.small_button("Dismiss").clicked() {
                    self.status = None;
                }
            });
        });
        ui.add_space(SPACING_SM);
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        self.show_status(ui);

        let (records, selected_id, groups) = {
            let mut workspace = self.workspace.borrow_mut();
            workspace.ensure_selection();
            (
                workspace.records().to_vec(),
                workspace.selected_id().map(str::to_owned),
                workspace.groups(),
            )
        };

        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Trainer sheets").heading().strong());
            if ui.button("+ New trainer").clicked() {
                let id = self.workspace.borrow_mut().new_trainer();
                self.workspace.borrow_mut().request_edit();
                self.set_status(
                    format!("Created a new trainer ({id}); opening the editor."),
                    false,
                );
            }
            if ui.button("✏ Edit").clicked() {
                self.workspace.borrow_mut().request_edit();
            }
        });
        ui.add_space(SPACING_SM);

        if records.is_empty() {
            card(ui, |ui| {
                ui.label(egui::RichText::new("No trainers yet").strong());
                ui.add_space(SPACING_SM);
                ui.label("Create a trainer or import one from the Edit tab.");
                ui.add_space(SPACING_SM);
                if ui.button("✏ Open the trainer editor").clicked() {
                    self.workspace.borrow_mut().request_edit();
                }
            });
            return;
        }

        // Search, group filter, and sorting.
        ui.horizontal_wrapped(|ui| {
            ui.label("Search");
            ui.add(
                egui::TextEdit::singleline(&mut self.filter_text)
                    .hint_text("Filter by name…")
                    .desired_width(180.0),
            );
            ui.label("Group");
            let mut group_filter = self.group_filter.clone();
            let selected_group = match group_filter.as_deref() {
                None => "All groups".to_owned(),
                Some("") => "Ungrouped".to_owned(),
                Some(group) => group.to_owned(),
            };
            egui::ComboBox::from_id_salt("trainer_library_group_filter")
                .selected_text(selected_group)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut group_filter, None, "All groups");
                    ui.selectable_value(&mut group_filter, Some(String::new()), "Ungrouped");
                    for group in &groups {
                        ui.selectable_value(&mut group_filter, Some(group.clone()), group.as_str());
                    }
                });
            if group_filter != self.group_filter {
                self.group_filter = group_filter;
            }

            ui.label("Sort by");
            let mut sort_key = self.sort_key;
            egui::ComboBox::from_id_salt("trainer_library_sort")
                .selected_text(sort_key.label())
                .show_ui(ui, |ui| {
                    for candidate in TrainerSortKey::ALL {
                        ui.selectable_value(&mut sort_key, candidate, candidate.label());
                    }
                });
            if sort_key != self.sort_key {
                self.sort_key = sort_key;
            }
            if ui
                .small_button(if self.sort_descending { "↓" } else { "↑" })
                .on_hover_text(if self.sort_descending {
                    "Descending — click for ascending"
                } else {
                    "Ascending — click for descending"
                })
                .clicked()
            {
                self.sort_descending = !self.sort_descending;
            }
        });
        ui.add_space(SPACING_SM);

        let mut create_group = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("New group");
            ui.add(
                egui::TextEdit::singleline(&mut self.new_group_name)
                    .hint_text("Group name")
                    .desired_width(220.0),
            );
            let can_create = selected_id.is_some() && !self.new_group_name.trim().is_empty();
            create_group = ui
                .add_enabled(can_create, egui::Button::new("+ Create / assign selected"))
                .clicked();
        });
        if create_group {
            let group = self.new_group_name.trim().to_owned();
            if let Some(id) = selected_id.as_deref() {
                let result = self.workspace.borrow_mut().set_trainer_group(id, &group);
                match result {
                    Ok(()) => {
                        self.group_filter = Some(group.clone());
                        self.sort_key = TrainerSortKey::Group;
                        self.new_group_name.clear();
                        self.set_status(
                            format!("Assigned the trainer to group “{group}”; it is saved in the trainer JSON."),
                            false,
                        );
                    }
                    Err(error) => self.set_status(error.to_string(), true),
                }
            }
        }
        ui.add_space(SPACING_SM);

        let visible = self.visible_records(&records);
        if visible.is_empty() {
            ui.label("No trainers match the current search and group filter.");
            return;
        }
        let mut selection = None;
        ui.horizontal_wrapped(|ui| {
            for record in &visible {
                let active = selected_id.as_deref() == Some(record.id.as_str());
                let dirty = self
                    .workspace
                    .borrow()
                    .dirty_ids()
                    .any(|id| id == &record.id);
                let group = trainer_group_label(record);
                let label = if dirty {
                    format!("[{group}] {} ●", record.display_name())
                } else {
                    format!("[{group}] {}", record.display_name())
                };
                if ui.selectable_label(active, label).clicked() {
                    selection = Some(record.id.clone());
                }
            }
        });
        ui.label(
            egui::RichText::new(format!(
                "Showing {} of {} trainer(s) · {} group(s)",
                visible.len(),
                records.len(),
                groups.len()
            ))
            .small()
            .weak(),
        );
        if let Some(id) = selection {
            self.workspace.borrow_mut().select_record(&id);
        }
        ui.add_space(SPACING_SM);
        ui.separator();
        ui.add_space(SPACING_SM);

        let selected = self.workspace.borrow().selected_record().cloned();
        let Some(record) = selected else {
            ui.label("Select a trainer to view the sheet.");
            return;
        };

        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(record.display_name())
                    .heading()
                    .strong(),
            );
            if ui.button("✏ Edit this trainer").clicked() {
                self.workspace.borrow_mut().request_edit();
            }
            if ui.button("Delete").clicked() {
                self.delete_confirmation = Some(record.id.clone());
            }
        });
        let mut details = vec![format!("Level {}", record.level)];
        if !record.background.trim().is_empty() {
            details.push(record.background.clone());
        }
        details.push(format!("Group: {}", trainer_group_label(&record)));
        details.push(format!(
            "updated {}",
            record.updated_at.format("%Y-%m-%d %H:%M")
        ));
        ui.label(egui::RichText::new(details.join(" · ")).weak());
        ui.add_space(SPACING_SM);

        let mut working = record.clone();
        let hp_message = render_trainer_hp_section(ui, &mut working, &mut self.hp_amount);
        if working != record {
            let mut workspace = self.workspace.borrow_mut();
            if let Some(selected) = workspace.selected_record_mut() {
                *selected = working;
            }
        }
        if let Some(message) = hp_message {
            self.set_status(message, false);
        }
        let record = self
            .workspace
            .borrow()
            .selected_record()
            .cloned()
            .unwrap_or(record);
        render_trainer_sheet(ui, &record);

        self.show_delete_confirmation(ui);
    }

    fn show_delete_confirmation(&mut self, ui: &mut egui::Ui) {
        let Some(pending) = self.delete_confirmation.clone() else {
            return;
        };
        let name = self
            .workspace
            .borrow()
            .record(&pending)
            .map(|record| record.display_name())
            .unwrap_or_else(|| "this trainer".to_owned());
        let colors = context_palette(ui.ctx());
        card(ui, |ui| {
            ui.label(
                egui::RichText::new(format!("Delete “{name}”? This cannot be undone."))
                    .color(colors.error)
                    .strong(),
            );
            ui.add_space(SPACING_SM);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Delete permanently").clicked() {
                    let removed = self.workspace.borrow_mut().delete_trainer(&pending);
                    self.delete_confirmation = None;
                    self.set_status(
                        if removed {
                            "Trainer deleted; the file is removed on the next save."
                        } else {
                            "Trainer not found."
                        },
                        !removed,
                    );
                }
                if ui.button("Cancel").clicked() {
                    self.delete_confirmation = None;
                }
            });
        });
        ui.add_space(SPACING_SM);
    }
}

#[derive(Clone, Copy)]
enum TrainerHpAction {
    Damage,
    Heal,
    DamageTick,
    HealTick,
    Rest,
    AddInjury,
    RemoveInjury,
}

fn trainer_hp_transition_message(
    prefix: &str,
    transition: pokemon_rpg_studio_core::rules::TrainerHpTransition,
) -> String {
    let injury_change = transition
        .after
        .injuries
        .wrapping_sub(transition.before.injuries);
    let injury_text = match injury_change {
        0 => String::new(),
        value if value > 0 => format!(
            " · +{value} {}",
            if value == 1 { "injury" } else { "injuries" }
        ),
        value => format!(
            " · {} {} removed",
            value.saturating_neg(),
            if value == -1 { "injury" } else { "injuries" }
        ),
    };
    let total_label = if transition.after.injuries == 1 {
        "injury"
    } else {
        "injuries"
    };
    format!(
        "{prefix}: {}/{} HP · {} {total_label}{injury_text}",
        transition.after.current_hp, transition.after.max_hp, transition.after.injuries,
    )
}

/// Interactive trainer HP and injury controls shared by the View and Edit tabs.
/// The caller writes the mutated record back to its workspace and displays the
/// returned status message, if any.
pub fn render_trainer_hp_section(
    ui: &mut egui::Ui,
    record: &mut TrainerRecord,
    amount: &mut i32,
) -> Option<String> {
    ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
    let before = TrainerRules::hp_status(record);
    let tick = (before.base_max_hp / 10).max(1);
    let mut action = None;

    card(ui, |ui| {
        ui.label(
            egui::RichText::new("Hit Points & Injuries")
                .size(17.0)
                .strong(),
        );
        ui.add_space(SPACING_SM);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(format!("{}", before.current_hp))
                    .size(28.0)
                    .strong()
                    .monospace(),
            );
            ui.label(
                egui::RichText::new(format!("/ {} HP", before.max_hp))
                    .size(20.0)
                    .strong()
                    .monospace(),
            );
            if before.is_fainted() {
                ui.label(
                    egui::RichText::new("Fainted")
                        .color(context_palette(ui.ctx()).error)
                        .strong(),
                );
            }
        });
        let ratio = if before.max_hp <= 0 {
            0.0
        } else {
            (before.current_hp as f32 / before.max_hp as f32).clamp(0.0, 1.0)
        };
        ui.add(
            egui::ProgressBar::new(ratio)
                .desired_width(260.0)
                .text(format!("{} / {} HP", before.current_hp, before.max_hp)),
        );
        ui.label(
            egui::RichText::new(format!(
                "Base max {} · injury reduction {} · {} injuries",
                before.base_max_hp,
                before.injury_reduction(),
                before.injuries
            ))
            .small()
            .weak(),
        );
        if before.base_max_hp > 0 {
            ui.label(
                egui::RichText::new(format!(
                    "Next injury at {} HP or less",
                    before.next_injury_at()
                ))
                .small()
                .weak(),
            );
        }
        ui.add_space(SPACING_SM);

        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::DragValue::new(amount)
                    .range(0..=1_000_000)
                    .prefix("HP "),
            );
            if ui.button("− Damage").clicked() {
                action = Some(TrainerHpAction::Damage);
            }
            if ui.button("+ Heal").clicked() {
                action = Some(TrainerHpAction::Heal);
            }
            if ui.button(format!("− Tick ({tick})")).clicked() {
                action = Some(TrainerHpAction::DamageTick);
            }
            if ui.button(format!("+ Tick ({tick})")).clicked() {
                action = Some(TrainerHpAction::HealTick);
            }
            if ui
                .button("Rest")
                .on_hover_text(
                    "Restore HP to the injury-reduced maximum and AP to max; keep injuries, stat bonuses, current-stat overrides, and notes",
                )
                .clicked()
            {
                action = Some(TrainerHpAction::Rest);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(format!("Injuries: {}", before.injuries))
                    .size(20.0)
                    .strong()
                    .monospace(),
            );
            if ui.small_button("− injury").clicked() {
                action = Some(TrainerHpAction::RemoveInjury);
            }
            if ui
                .small_button("+ injury")
                .on_hover_text("Add an injury from another source")
                .clicked()
            {
                action = Some(TrainerHpAction::AddInjury);
            }
        });
        ui.add(
            egui::Label::new(
                egui::RichText::new(
                    "Damage can add injuries at HP markers and for massive hits. Each injury reduces max HP by 1/10; healing and rest do not remove injuries.",
                )
                .small()
                .weak(),
            )
            .wrap(),
        );
    });
    ui.add_space(SPACING_SM);

    let amount = (*amount).max(0);
    match action? {
        TrainerHpAction::Damage => Some(trainer_hp_transition_message(
            "Damage applied",
            TrainerRules::damage_trainer(record, amount),
        )),
        TrainerHpAction::Heal => Some(trainer_hp_transition_message(
            "Healing applied",
            TrainerRules::heal_trainer(record, amount),
        )),
        TrainerHpAction::DamageTick => Some(trainer_hp_transition_message(
            "Tick damage applied",
            TrainerRules::damage_trainer(record, tick),
        )),
        TrainerHpAction::HealTick => Some(trainer_hp_transition_message(
            "Tick healing applied",
            TrainerRules::heal_trainer(record, tick),
        )),
        TrainerHpAction::Rest => {
            let after = TrainerRules::rest_trainer(record);
            Some(format!(
                "Rested at {}/{} HP · {} injuries kept · AP restored",
                after.current_hp, after.max_hp, after.injuries
            ))
        }
        TrainerHpAction::AddInjury => Some(trainer_hp_transition_message(
            "Injury added",
            TrainerRules::add_trainer_injury(record),
        )),
        TrainerHpAction::RemoveInjury => {
            if before.injuries <= 0 {
                Some("No injuries to remove.".to_owned())
            } else {
                Some(trainer_hp_transition_message(
                    "Injury removed",
                    TrainerRules::remove_trainer_injury(record),
                ))
            }
        }
    }
    })
    .inner
}

/// Available width at which the read-only sheet switches from one column to two.
const TRAINER_SHEET_TWO_COLUMN_MIN_WIDTH: f32 = 900.0;

fn trainer_sheet_uses_two_columns(available_width: f32) -> bool {
    available_width >= TRAINER_SHEET_TWO_COLUMN_MIN_WIDTH
}

/// Render a read-only trainer sheet for the viewer.
///
/// Wide windows place identity and skills beside the remaining details so the
/// sheet does not become one long vertical stack. Narrow windows retain the
/// original single-column reading order.
pub fn render_trainer_sheet(ui: &mut egui::Ui, record: &TrainerRecord) {
    if trainer_sheet_uses_two_columns(ui.available_width()) {
        ui.columns(2, |columns| {
            render_trainer_skill_cards(&mut columns[0], record);
            render_trainer_detail_cards(&mut columns[1], record);
        });
    } else {
        ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
            render_trainer_skill_cards(ui, record);
            render_trainer_detail_cards(ui, record);
        });
    }
}

fn render_trainer_skill_cards(ui: &mut egui::Ui, record: &TrainerRecord) {
    use pokemon_rpg_studio_core::models::{BODY_SKILLS, MIND_SKILLS, SPIRIT_SKILLS};

    // Identity card.
    card(ui, |ui| {
        ui.label(egui::RichText::new("Identity").size(17.0).strong());
        ui.add_space(SPACING_SM);
        egui::Grid::new("trainer_view_identity")
            .num_columns(2)
            .spacing(egui::vec2(16.0, 4.0))
            .show(ui, |ui| {
                for (label, value) in [
                    ("Name", record.name.clone()),
                    ("Group", trainer_group_label(record)),
                    ("Gender", record.gender.clone()),
                    ("Age", record.age.to_string()),
                    (
                        "Height / Weight",
                        format!("{} , {}", record.height, record.weight),
                    ),
                    ("Background", record.background.clone()),
                    ("Background buffs", record.background_buffs.clone()),
                    ("PokeDolls", record.pokedolls.to_string()),
                    (
                        "Pokemon Shiny Roll",
                        format!("{}/100", record.pokemon_shiny_roll),
                    ),
                ] {
                    ui.label(egui::RichText::new(label).strong());
                    ui.label(value);
                    ui.end_row();
                }
            });
        if !record.description.trim().is_empty() {
            ui.add_space(SPACING_SM);
            ui.label(&record.description);
        }
    });
    ui.add_space(SPACING_SM);

    // Skills, one card per category.
    for (title, skills) in [
        ("Body", &BODY_SKILLS[..]),
        ("Mind", &MIND_SKILLS[..]),
        ("Spirit", &SPIRIT_SKILLS[..]),
    ] {
        card(ui, |ui| {
            ui.label(egui::RichText::new(title).size(17.0).strong());
            ui.add_space(SPACING_SM);
            egui::Grid::new(format!("trainer_view_skills_{title}"))
                .num_columns(3)
                .spacing(egui::vec2(10.0, 4.0))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Skill").strong());
                    ui.label(egui::RichText::new("Initial").strong());
                    ui.label(egui::RichText::new("Final roll").strong());
                    ui.end_row();
                    for skill in skills {
                        ui.label(*skill);
                        ui.label(
                            egui::RichText::new(record.initial_skill(skill).dice_text())
                                .small()
                                .weak()
                                .monospace(),
                        );
                        ui.label(
                            egui::RichText::new(record.skill(skill).dice_text())
                                .size(20.0)
                                .strong()
                                .monospace(),
                        );
                        ui.end_row();
                    }
                });
        });
        ui.add_space(SPACING_SM);
    }

    // Custom skills are omitted until at least one has a name.
    if record
        .custom_skills
        .iter()
        .any(|skill| !skill.name.trim().is_empty())
    {
        card(ui, |ui| {
            ui.label(egui::RichText::new("Custom Skills").size(17.0).strong());
            ui.add_space(SPACING_SM);
            egui::Grid::new("trainer_view_custom_skills")
                .num_columns(3)
                .spacing(egui::vec2(10.0, 4.0))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Skill").strong());
                    ui.label(egui::RichText::new("Initial").strong());
                    ui.label(egui::RichText::new("Final roll").strong());
                    ui.end_row();
                    for skill in record
                        .custom_skills
                        .iter()
                        .filter(|skill| !skill.name.trim().is_empty())
                    {
                        ui.label(&skill.name);
                        ui.label(
                            egui::RichText::new(skill.initial.dice_text())
                                .small()
                                .weak()
                                .monospace(),
                        );
                        ui.label(
                            egui::RichText::new(skill.current.dice_text())
                                .size(20.0)
                                .strong()
                                .monospace(),
                        );
                        ui.end_row();
                    }
                });
        });
        ui.add_space(SPACING_SM);
    }
}

fn render_view_capability(ui: &mut egui::Ui, label: &str, value: String, manual: bool) {
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new(label).strong());
        ui.label(egui::RichText::new(value).size(22.0).strong().monospace());
        ui.label(
            egui::RichText::new(if manual { "manual" } else { "auto" })
                .small()
                .weak(),
        );
    });
    ui.add_space(4.0);
}

fn render_trainer_detail_cards(ui: &mut egui::Ui, record: &TrainerRecord) {
    // Level / derived capabilities. HP and injuries live in the shared play card.
    card(ui, |ui| {
        ui.label(
            egui::RichText::new("Level & Capabilities")
                .size(17.0)
                .strong(),
        );
        ui.add_space(SPACING_SM);
        egui::Grid::new("trainer_view_level")
            .num_columns(2)
            .spacing(egui::vec2(16.0, 4.0))
            .show(ui, |ui| {
                for (label, value) in [
                    ("Level", format!("{}", record.level)),
                    (
                        "EXP",
                        format!("{} / {}", record.experience, record.experience_max),
                    ),
                    (
                        "Action Points",
                        format!(
                            "{}/{}",
                            record.ap_current.unwrap_or(record.ap_max),
                            record.ap_max
                        ),
                    ),
                ] {
                    ui.label(egui::RichText::new(label).strong());
                    ui.label(value);
                    ui.end_row();
                }
            });
        ui.add_space(SPACING_SM);
        render_view_capability(
            ui,
            "Physical Evasion",
            TrainerRules::effective_phy_evade(record).to_string(),
            record.phy_evade.is_some(),
        );
        render_view_capability(
            ui,
            "Special Evasion",
            TrainerRules::effective_spec_evade(record).to_string(),
            record.spec_evade.is_some(),
        );
        render_view_capability(
            ui,
            "Speed Evasion",
            TrainerRules::effective_spd_evade(record).to_string(),
            record.spd_evade.is_some(),
        );
        render_view_capability(
            ui,
            "Overland",
            format!("{:.2}", TrainerRules::effective_overland(record)),
            record.overland.is_some(),
        );
        render_view_capability(
            ui,
            "Swim",
            format!("{:.2}", TrainerRules::effective_swim(record)),
            record.swim.is_some(),
        );
        render_view_capability(
            ui,
            "Power",
            TrainerRules::effective_power(record).to_string(),
            record.power.is_some(),
        );
        render_view_capability(
            ui,
            "Throwing Range",
            TrainerRules::effective_throwing_range(record).to_string(),
            record.throwing_range.is_some(),
        );
        render_view_capability(
            ui,
            "Jump Long",
            format!("{:.2}", TrainerRules::effective_jump_long(record)),
            record.jump_long.is_some(),
        );
        render_view_capability(
            ui,
            "Jump High",
            format!("{:.2}", TrainerRules::effective_jump_high(record)),
            record.jump_high.is_some(),
        );
    });
    ui.add_space(SPACING_SM);

    // Combat stats with large effective-max and current values.
    card(ui, |ui| {
        ui.label(egui::RichText::new("Current Stats").size(17.0).strong());
        ui.add_space(SPACING_SM);
        egui::Grid::new("trainer_view_stats")
            .num_columns(4)
            .spacing(egui::vec2(10.0, 4.0))
            .show(ui, |ui| {
                ui.label(egui::RichText::new("Stat").strong());
                ui.label(egui::RichText::new("Final max").strong());
                ui.label(egui::RichText::new("Current").strong());
                ui.label(egui::RichText::new("Base / bonus / note").strong());
                ui.end_row();
                for stat in pokemon_rpg_studio_core::models::COMBAT_STATS {
                    let value = record.stat(stat);
                    let mut details = format!("base {}", value.max);
                    if value.bonus != 0 {
                        details.push_str(&format!(" · {:+} bonus", value.bonus));
                    }
                    if !value.note.trim().is_empty() {
                        details.push_str(&format!(" · {}", value.note.trim()));
                    }
                    ui.label(egui::RichText::new(stat).strong());
                    ui.label(
                        egui::RichText::new(format!("{}", value.effective_max()))
                            .size(20.0)
                            .strong()
                            .monospace(),
                    );
                    ui.label(
                        egui::RichText::new(format!("{}", value.current_or_max()))
                            .size(20.0)
                            .strong()
                            .monospace(),
                    );
                    ui.add(egui::Label::new(egui::RichText::new(details).small().weak()).wrap());
                    ui.end_row();
                }
            });
    });
    ui.add_space(SPACING_SM);

    // Equipment.
    card(ui, |ui| {
        ui.label(egui::RichText::new("Equipment").size(17.0).strong());
        ui.add_space(SPACING_SM);
        let equipment = &record.equipment;
        for (label, value) in [
            ("Head", &equipment.head),
            ("Body", &equipment.body),
            ("Main hand", &equipment.main_hand),
            ("Off hand", &equipment.off_hand),
            ("Feet", &equipment.feet),
            ("Accessory", &equipment.accessory),
        ] {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(label).strong());
                ui.label(if value.trim().is_empty() {
                    "—"
                } else {
                    value
                });
            });
        }
    });
    ui.add_space(SPACING_SM);

    // Named-buff lists.
    for (title, entries) in [
        ("Final Edges", &record.final_edges),
        ("Final Features", &record.final_features),
        ("Abilities", &record.abilities),
    ] {
        if entries.is_empty() {
            continue;
        }
        card(ui, |ui| {
            ui.label(egui::RichText::new(title).size(17.0).strong());
            ui.add_space(SPACING_SM);
            for entry in entries {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(&entry.name).strong());
                    if !entry.buff.trim().is_empty() {
                        ui.label(egui::RichText::new(&entry.buff).weak());
                    }
                });
            }
        });
        ui.add_space(SPACING_SM);
    }

    // Classes.
    for class in &record.classes {
        card(ui, |ui| {
            ui.label(
                egui::RichText::new(format!("Class: {}", class.display_name()))
                    .size(17.0)
                    .strong(),
            );
            ui.add_space(SPACING_SM);
            for feature in &class.features {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(&feature.name).strong());
                    if !feature.buff.trim().is_empty() {
                        ui.label(egui::RichText::new(&feature.buff).weak());
                    }
                });
            }
        });
        ui.add_space(SPACING_SM);
    }

    // Items.
    if !record.items.is_empty() {
        card(ui, |ui| {
            ui.label(egui::RichText::new("Items").size(17.0).strong());
            ui.add_space(SPACING_SM);
            egui::Grid::new("trainer_view_items")
                .num_columns(3)
                .spacing(egui::vec2(16.0, 4.0))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Item").strong());
                    ui.label(egui::RichText::new("Effect").strong());
                    ui.label(egui::RichText::new("Qty").strong());
                    ui.end_row();
                    for item in &record.items {
                        ui.label(&item.name);
                        ui.label(&item.effect);
                        ui.label(item.quantity.to_string());
                        ui.end_row();
                    }
                });
        });
        ui.add_space(SPACING_SM);
    }

    // Notes.
    if !record.notes.trim().is_empty() {
        card(ui, |ui| {
            ui.label(egui::RichText::new("Notes").size(17.0).strong());
            ui.add_space(SPACING_SM);
            ui.label(&record.notes);
        });
        ui.add_space(SPACING_SM);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pokemon_rpg_studio_core::models::{CustomSkill, SkillValue, TrainerStat};

    fn sample(name: &str) -> TrainerRecord {
        let mut record = TrainerRecord {
            name: name.to_owned(),
            level: 5.0,
            ..TrainerRecord::default()
        };
        record
            .skills_current
            .insert("Athletics".to_owned(), SkillValue::new(3, 0));
        record.custom_skills.push(CustomSkill {
            name: "Lockpicking".to_owned(),
            initial: SkillValue::new(2, 0),
            current: SkillValue::new(4, 1),
        });
        record.normalized()
    }

    #[test]
    fn viewer_and_editor_share_selection_and_dirty_tracking() {
        let workspace = TrainerWorkspace::new_shared();
        let viewer = TrainersPage::with_workspace(Rc::clone(&workspace));
        let editor =
            super::super::trainer_editor::TrainerEditorPage::with_workspace(Rc::clone(&workspace));
        assert!(Rc::ptr_eq(&viewer.workspace(), &editor.workspace()));

        let id = workspace.borrow_mut().new_trainer();
        assert_eq!(workspace.borrow().selected_id(), Some(id.as_str()));
        assert!(workspace.borrow().is_dirty());
        assert!(viewer.is_dirty());
        assert!(editor.is_dirty());

        workspace.borrow_mut().mark_saved(&id);
        assert!(!workspace.borrow().is_dirty());
    }

    #[test]
    fn new_duplicate_and_delete_track_dirty_and_deleted_ids() {
        let mut workspace = TrainerWorkspace::new();
        let first = workspace.new_trainer();
        let duplicate = workspace.duplicate_trainer(&first).expect("duplicate");
        assert_ne!(first, duplicate);
        assert_eq!(workspace.records().len(), 2);
        assert_eq!(workspace.selected_id(), Some(duplicate.as_str()));
        assert!(workspace.is_dirty());

        // Deleting a record stages its id for removal.
        assert!(workspace.delete_trainer(&first));
        assert!(workspace.deleted_ids().any(|id| id == &first));
        assert_eq!(workspace.records().len(), 1);
        // Deleting an unknown id is a no-op.
        assert!(!workspace.delete_trainer("missing"));
    }

    #[test]
    fn set_records_replaces_the_snapshot_and_clears_tracking() {
        let mut workspace = TrainerWorkspace::new();
        workspace.new_trainer();
        assert!(workspace.is_dirty());
        let records = vec![sample("Loaded")];
        workspace.set_records(records);
        assert!(!workspace.is_dirty());
        assert_eq!(workspace.records().len(), 1);
        assert_eq!(workspace.selected_record().unwrap().name, "Loaded");
    }

    #[test]
    fn trainer_groups_are_assigned_listed_and_validated() {
        let mut workspace = TrainerWorkspace::new();
        let first = workspace.new_trainer();
        let second = workspace.new_trainer();
        let third = workspace.new_trainer();

        workspace
            .set_trainer_group(&first, "  Elite Four  ")
            .expect("assign first group");
        workspace
            .set_trainer_group(&second, "elite four")
            .expect("assign second group");
        workspace
            .set_trainer_group(&third, "Champions")
            .expect("assign third group");

        assert_eq!(workspace.record(&first).unwrap().folder, "Elite Four");
        let groups = workspace.groups();
        let lowercase: Vec<String> = groups.iter().map(|group| group.to_lowercase()).collect();
        assert_eq!(lowercase, ["champions", "elite four"]);
        assert!(workspace.dirty_ids().any(|id| id == &first));

        workspace
            .set_trainer_group(&first, "")
            .expect("remove from group");
        assert_eq!(workspace.record(&first).unwrap().folder, "");
        assert!(workspace.set_trainer_group("missing", "Alpha").is_err());
        assert!(
            workspace
                .set_trainer_group(&first, &"x".repeat(65))
                .is_err()
        );
    }

    #[test]
    fn trainer_group_filter_and_sort_are_shared_with_the_editor_selector() {
        fn grouped(name: &str, group: &str, level: f64) -> TrainerRecord {
            let mut record = sample(name);
            record.folder = group.to_owned();
            record.level = level;
            record
        }

        let records = vec![
            grouped("Zed", "Beta", 5.0),
            grouped("Middle", "Alpha", 10.0),
            grouped("Alpha", "Alpha", 1.0),
            grouped("Solo", "", 7.0),
        ];
        let mut page = TrainersPage::new();
        page.workspace.borrow_mut().set_records(records.clone());
        page.sort_key = TrainerSortKey::Group;

        let visible = page.visible_records(&records);
        assert_eq!(
            visible
                .iter()
                .map(|record| record.name.as_str())
                .collect::<Vec<_>>(),
            ["Alpha", "Middle", "Zed", "Solo"]
        );
        let editor_order = page.workspace.borrow().records_by_group();
        assert_eq!(
            editor_order
                .iter()
                .map(|record| record.name.as_str())
                .collect::<Vec<_>>(),
            ["Alpha", "Middle", "Zed", "Solo"]
        );

        page.group_filter = Some("alpha".to_owned());
        assert_eq!(
            page.visible_records(&records)
                .iter()
                .map(|record| record.name.as_str())
                .collect::<Vec<_>>(),
            ["Alpha", "Middle"]
        );
        page.group_filter = Some(String::new());
        assert_eq!(
            page.visible_records(&records)
                .iter()
                .map(|record| record.name.as_str())
                .collect::<Vec<_>>(),
            ["Solo"]
        );

        page.group_filter = None;
        page.filter_text = "middle".to_owned();
        assert_eq!(page.visible_records(&records).len(), 1);
        page.filter_text.clear();
        page.sort_key = TrainerSortKey::Name;
        assert_eq!(
            page.visible_records(&records)
                .iter()
                .map(|record| record.name.as_str())
                .collect::<Vec<_>>(),
            ["Alpha", "Middle", "Solo", "Zed"]
        );

        page.sort_key = TrainerSortKey::Level;
        page.sort_descending = true;
        assert_eq!(
            page.visible_records(&records)
                .iter()
                .map(|record| record.name.as_str())
                .collect::<Vec<_>>(),
            ["Middle", "Solo", "Zed", "Alpha"]
        );
    }

    #[test]
    fn export_json_supports_selected_and_all_scopes() {
        let mut workspace = TrainerWorkspace::new();
        workspace.set_records(vec![sample("A"), sample("B")]);

        let selected = workspace
            .export_json(TrainerExportScope::Selected)
            .expect("selected export");
        let parsed: TrainerRecord =
            pokemon_rpg_studio_core::json::from_str_lenient(&selected).unwrap();
        assert_eq!(parsed.name, "A");

        let all = workspace
            .export_json(TrainerExportScope::All)
            .expect("all export");
        let parsed: Vec<TrainerRecord> =
            pokemon_rpg_studio_core::json::from_str_lenient(&all).unwrap();
        assert_eq!(parsed.len(), 2);
    }

    #[test]
    fn export_markdown_renders_the_selected_trainer() {
        let mut workspace = TrainerWorkspace::new();
        workspace.set_records(vec![sample("Markdown Trainer")]);
        let markdown = workspace.export_markdown().expect("markdown export");
        assert!(markdown.contains("# Fiche Markdown Trainer"));
        assert!(markdown.contains("**Body**"));
    }

    #[test]
    fn import_json_accepts_single_array_and_wrapped_shapes() {
        let mut workspace = TrainerWorkspace::new();

        // Single object.
        let single = sample("Single").to_json().unwrap();
        let report = workspace.import_json(&single).expect("single import");
        assert_eq!(report.len(), 1);

        // Array.
        let array = format!(
            "[{},{}]",
            sample("Array A").to_json().unwrap(),
            sample("Array B").to_json().unwrap()
        );
        let report = workspace.import_json(&array).expect("array import");
        assert_eq!(report.len(), 2);

        // Wrapped in a "trainers" key.
        let wrapped = format!(
            "{{\"trainers\":[{}]}}",
            sample("Wrapped").to_json().unwrap()
        );
        let report = workspace.import_json(&wrapped).expect("wrapped import");
        assert_eq!(report.len(), 1);

        assert_eq!(workspace.records().len(), 4);
        assert!(workspace.is_dirty(), "imported records start dirty");
    }

    #[test]
    fn import_json_assigns_fresh_ids_on_collision() {
        let mut workspace = TrainerWorkspace::new();
        let record = sample("Collision");
        let id = record.id.clone();
        workspace.set_records(vec![record.clone()]);

        let report = workspace
            .import_json(&record.to_json().unwrap())
            .expect("import");
        assert_eq!(report.len(), 1);
        assert_ne!(report.imported_ids[0], id, "collision gets a fresh id");
        assert!(!report.warnings.is_empty());
        assert_eq!(workspace.records().len(), 2);
    }

    #[test]
    fn import_json_rejects_non_trainer_json() {
        let mut workspace = TrainerWorkspace::new();
        assert!(workspace.import_json("{\"foo\":1}").is_err());
        assert!(workspace.import_json("[1,2,3]").is_err());
        assert!(workspace.import_json("\"just a string\"").is_err());
    }

    #[test]
    fn import_json_accepts_a_custom_skill_only_object() {
        let mut workspace = TrainerWorkspace::new();
        let report = workspace
            .import_json(
                r#"{"customSkills":[{"name":"Lockpicking","current":{"rank":4,"modifier":1}}]}"#,
            )
            .expect("custom skill import");
        assert_eq!(report.len(), 1);
        let record = workspace.selected_record().expect("imported trainer");
        assert_eq!(record.custom_skills.len(), 1);
        assert_eq!(record.custom_skills[0].name, "Lockpicking");
        assert_eq!(record.custom_skills[0].current.dice_text(), "4d6(+1)");
        assert_eq!(record.custom_skills[0].initial.dice_text(), "2d6");
    }

    fn measured_sheet_height(width: f32, two_columns: bool, record: &TrainerRecord) -> f32 {
        let context = egui::Context::default();
        let mut height = 0.0;
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 4_000.0),
                )),
                ..egui::RawInput::default()
            };
            let output = context.run_ui(input, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    if two_columns {
                        render_trainer_sheet(ui, record);
                    } else {
                        ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                            render_trainer_skill_cards(ui, record);
                            render_trainer_detail_cards(ui, record);
                        });
                    }
                    height = ui.min_rect().height();
                });
            });
            output.drop_without_applying_deltas();
        }
        height
    }

    #[test]
    fn two_column_layout_reduces_the_vertical_sheet_height() {
        let record = sample("Height Test");
        let single_column = measured_sheet_height(1_400.0, false, &record);
        let two_columns = measured_sheet_height(1_400.0, true, &record);
        assert!(
            two_columns < single_column,
            "two columns should be shorter: single={single_column}, double={two_columns}"
        );
    }

    #[test]
    fn long_stat_notes_stay_inside_the_narrow_viewer() {
        let mut record = sample("Long note");
        record.stats.get_mut("Atk").expect("Atk stat").note =
            "Legacy custom note with a detailed explanation that must wrap".repeat(5);
        let context = egui::Context::default();
        let width = 456.0;
        let mut content_size = egui::Vec2::ZERO;
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 4_000.0),
                )),
                ..egui::RawInput::default()
            };
            let output = context.run_ui(input, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    render_trainer_sheet(ui, &record);
                    content_size = ui.min_rect().size();
                });
            });
            output.drop_without_applying_deltas();
        }
        assert!(
            content_size.x <= width + 1.0,
            "long notes widened the narrow sheet to {} px (limit {width})",
            content_size.x
        );
    }

    #[test]
    fn trainer_sheet_switches_to_two_columns_only_on_wide_layouts() {
        assert!(!trainer_sheet_uses_two_columns(520.0));
        assert!(!trainer_sheet_uses_two_columns(
            TRAINER_SHEET_TWO_COLUMN_MIN_WIDTH - 1.0
        ));
        assert!(trainer_sheet_uses_two_columns(
            TRAINER_SHEET_TWO_COLUMN_MIN_WIDTH
        ));
        assert!(trainer_sheet_uses_two_columns(1_400.0));
    }

    type RenderedText = (String, egui::Pos2, egui::Vec2);

    fn collect_rendered_text(shapes: &[egui::epaint::ClippedShape]) -> Vec<RenderedText> {
        fn visit(shape: &egui::Shape, texts: &mut Vec<RenderedText>) {
            match shape {
                egui::Shape::Text(text) => {
                    texts.push((text.galley.text().to_owned(), text.pos, text.galley.size()))
                }
                egui::Shape::Vec(children) => {
                    for child in children {
                        visit(child, texts);
                    }
                }
                _ => {}
            }
        }

        let mut texts = Vec::new();
        for clipped in shapes {
            visit(&clipped.shape, &mut texts);
        }
        texts
    }

    fn rendered_text_center(texts: &[RenderedText], expected: &str) -> egui::Pos2 {
        texts
            .iter()
            .find(|(text, _, _)| text == expected)
            .map(|(_, position, size)| *position + *size * 0.5)
            .unwrap_or_else(|| panic!("missing rendered text {expected:?}"))
    }

    fn run_hp_frame(
        context: &egui::Context,
        record: &mut TrainerRecord,
        amount: &mut i32,
        frame: u64,
        events: Vec<egui::Event>,
    ) -> (Option<String>, Vec<RenderedText>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 700.0),
            )),
            time: Some(frame as f64 / 60.0),
            events,
            ..egui::RawInput::default()
        };
        let mut message = None;
        let output = context.run_ui(input, |ui| {
            message = render_trainer_hp_section(ui, record, amount);
        });
        let texts = collect_rendered_text(&output.shapes);
        output.drop_without_applying_deltas();
        (message, texts)
    }

    fn click_hp_control(
        context: &egui::Context,
        record: &mut TrainerRecord,
        amount: &mut i32,
        frame: &mut u64,
        position: egui::Pos2,
    ) -> (Option<String>, Vec<RenderedText>) {
        for pressed in [None, Some(true), Some(false)] {
            *frame += 1;
            let events = match pressed {
                None => vec![egui::Event::PointerMoved(position)],
                Some(pressed) => vec![egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::default(),
                }],
            };
            let (message, texts) = run_hp_frame(context, record, amount, *frame, events);
            if pressed == Some(false) {
                return (message, texts);
            }
        }
        unreachable!("the release frame always returns")
    }

    #[test]
    fn hp_buttons_apply_damage_healing_and_rest_through_the_shared_card() {
        let context = egui::Context::default();
        let mut record = TrainerRecord {
            name: "HP buttons".to_owned(),
            level: 1.0,
            ..TrainerRecord::default()
        };
        record.stats.insert(
            "HP".to_owned(),
            TrainerStat {
                max: 15,
                ..TrainerStat::default()
            },
        );
        let mut amount = 30;
        let mut frame = 0;
        let (_, texts) = run_hp_frame(&context, &mut record, &mut amount, frame, Vec::new());

        let damage = rendered_text_center(&texts, "− Damage");
        let (message, texts) =
            click_hp_control(&context, &mut record, &mut amount, &mut frame, damage);
        assert_eq!(record.current_trainer_hp, Some(27));
        assert_eq!(record.injuries, 3);
        assert_eq!(TrainerRules::hp_status(&record).max_hp, 39);
        assert!(
            message
                .expect("damage status")
                .starts_with("Damage applied: 27/39 HP")
        );

        amount = 5;
        let heal = rendered_text_center(&texts, "+ Heal");
        let (message, texts) =
            click_hp_control(&context, &mut record, &mut amount, &mut frame, heal);
        assert_eq!(record.current_trainer_hp, Some(32));
        assert_eq!(record.injuries, 3);
        assert!(
            message
                .expect("healing status")
                .starts_with("Healing applied: 32/39 HP")
        );

        record.ap_current = Some(2);
        let rest = rendered_text_center(&texts, "Rest");
        let (message, _) = click_hp_control(&context, &mut record, &mut amount, &mut frame, rest);
        // As on Pokémon sheets, an explicit value is retained while injuries
        // keep the current maximum below the base maximum.
        assert_eq!(record.current_trainer_hp, Some(39));
        assert_eq!(record.ap_current, None);
        assert_eq!(record.injuries, 3);
        assert_eq!(TrainerRules::hp_status(&record).current_hp, 39);
        assert!(
            message
                .expect("rest status")
                .starts_with("Rested at 39/39 HP")
        );
    }

    #[test]
    fn ui_smoke_test_covers_empty_and_populated_layouts() {
        let mut empty = TrainersPage::new();
        egui::__run_test_ui(|ui| empty.ui(ui));

        let workspace = TrainerWorkspace::new_shared();
        let mut smoke = sample("Smoke");
        smoke.folder = "Alpha".to_owned();
        smoke.pokedolls = pokemon_rpg_studio_core::models::MAX_POKEDOLLS;
        smoke.current_trainer_hp = Some(40);
        smoke.injuries = 2;
        smoke.injuries_include_damage = true;
        smoke.ap_current = Some(2);
        smoke.overland = Some(9.0);
        let atk = smoke.stats.get_mut("Atk").expect("sample Atk stat");
        atk.bonus = 3;
        atk.note = "+1 BU".to_owned();
        let mut test = sample("Test");
        test.folder = "Beta".to_owned();
        workspace.borrow_mut().set_records(vec![smoke, test]);
        let mut page = TrainersPage::with_workspace(workspace);
        for width in [520.0, 1_400.0] {
            let context = egui::Context::default();
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 800.0),
                    )),
                    ..egui::RawInput::default()
                };
                let output = context.run_ui(input, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| page.ui(ui));
                });
                output.drop_without_applying_deltas();
            }
        }
    }
}
