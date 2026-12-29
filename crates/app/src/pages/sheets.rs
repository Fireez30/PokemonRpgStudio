//! Saved-sheet library and in-play sheet surface.
//!
//! [`SheetsPage`] and [`crate::pages::sheet_database::SheetDatabasePage`] share
//! one [`SheetLibraryWorkspace`] when constructed with `with_workspace`.  The
//! workspace owns core records, not a second UI-only model.  It deliberately
//! does not write files: dirty and deleted IDs are a handoff to the persistence
//! layer, which must call `mark_saved`, `mark_deleted_saved`, or `mark_clean`
//! only after the corresponding store operation succeeds.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::error::Error;
use std::fmt;
use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use chrono::Utc;
use eframe::egui::{self, Ui};
use pokemon_rpg_studio_core::data::{GameData, ImageResolver};
use pokemon_rpg_studio_core::export::{DEFAULT_IMAGE_BASE_URL, SheetExporter, SheetSnapshot};
use pokemon_rpg_studio_core::models::{
    MoveData, PokemonSpecies, SheetPlayState, SheetRecord, SheetSortKey, SheetState, SkillEntry,
    Stat, TeamRecord, TeamSlot,
};
use pokemon_rpg_studio_core::rules::{
    AttackRollResult, DamageRollResult, Dice, DiceError, DiceExpressionResult, HpStatus,
    InjuryRules, SheetIssues, SheetRules, SheetValidation, StatBonus, TypeChart,
};
use pokemon_rpg_studio_core::storage::{
    MarkdownImportError, MarkdownSheetImporter, SheetFolders, SheetSearch, SheetSorting,
};
use rand::Rng;

use crate::services::{DEFAULT_DECODE_WIDTH, ImageTextureCache, copy_text};
use crate::theme::{CARD_CORNER_RADIUS, SPACING_SM, context_palette, inner_scroll_max_height};
use crate::widgets::{card, class_badge, type_badges};

const MAX_ROLL_LOG_ENTRIES: usize = 60;
/// Vertical space occupied by the shell heading, tabs, page status, and margins.
const SHEETS_PAGE_HEIGHT_RESERVE: f32 = 220.0;
const SHEETS_PAGE_MIN_BODY_HEIGHT: f32 = 360.0;
const SHEETS_LIBRARY_MIN_HEIGHT: f32 = 240.0;
const SHEETS_DETAIL_MIN_HEIGHT: f32 = 320.0;
const SHEETS_LIST_MIN_HEIGHT: f32 = 120.0;
const SHEETS_LIST_FOOTER_RESERVE: f32 = 28.0;
const SHEETS_LIST_ROW_HEIGHT: f32 = 56.0;
const SECTION_NOTES: &[(&str, &str)] = &[
    ("hp", "Notes on hit points, status, and injuries"),
    ("stats", "Notes on stats, combat stages, buffs, and debuffs"),
    ("moves", "Notes on disabled moves, PP, and frequency used"),
    ("abilities", "Notes on abilities used this scene"),
    ("skills", "Notes on skill bonuses, items, and terrain"),
    ("capabilities", "Notes on capabilities"),
];

/// An app-local operation or import/export error suitable for inline display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetLibraryError {
    message: String,
}

impl SheetLibraryError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for SheetLibraryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for SheetLibraryError {}

impl From<serde_json::Error> for SheetLibraryError {
    fn from(error: serde_json::Error) -> Self {
        Self::new(error.to_string())
    }
}

impl From<MarkdownImportError> for SheetLibraryError {
    fn from(error: MarkdownImportError) -> Self {
        Self::new(error.to_string())
    }
}

impl From<DiceError> for SheetLibraryError {
    fn from(error: DiceError) -> Self {
        Self::new(error.to_string())
    }
}

impl From<std::io::Error> for SheetLibraryError {
    fn from(error: std::io::Error) -> Self {
        Self::new(error.to_string())
    }
}

pub type SheetLibraryResult<T> = Result<T, SheetLibraryError>;

/// The handle passed to the list and database pages by the application shell.
pub type SharedSheetLibraryWorkspace = Rc<RefCell<SheetLibraryWorkspace>>;
/// Backwards-friendly short alias for integration code.
pub type SharedSheetsWorkspace = SharedSheetLibraryWorkspace;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSheetRequest {
    pub folder: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EditSheetRequest {
    pub sheet_id: String,
    /// Snapshot for an editor which does not itself use the shared workspace.
    pub record: SheetRecord,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetOpenSource {
    List,
    Database,
    External,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenSheetRequest {
    pub sheet_id: String,
    pub source: SheetOpenSource,
    /// The shell should select the Sheets/List tab before showing this sheet.
    pub activate_list_tab: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AddToTeamRequest {
    pub sheet_id: String,
    pub team_id: String,
    pub slot_index: usize,
    pub slot: TeamSlot,
}

/// Requests are queues, not direct navigation.  The shell decides how to route
/// them and can drain them from either page because both share the workspace.
#[derive(Clone, Debug, PartialEq)]
pub enum SheetLibraryRequest {
    NewSheet(NewSheetRequest),
    EditSheet(Box<EditSheetRequest>),
    OpenSheet(OpenSheetRequest),
    OpenDatabase,
    AddToTeam(Box<AddToTeamRequest>),
}

pub type SheetNavigationRequest = SheetLibraryRequest;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RollLogEntry {
    pub time: String,
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetExportFormat {
    Markdown,
    Html,
    Json,
}

impl SheetExportFormat {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Html => "html",
            Self::Json => "json",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown",
            Self::Html => "HTML",
            Self::Json => "JSON",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetExportAsset {
    pub sheet_id: String,
    pub format: SheetExportFormat,
    pub file_name: String,
    pub contents: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SheetImportReport {
    pub imported_ids: Vec<String>,
    pub warnings: Vec<String>,
}

impl SheetImportReport {
    pub fn len(&self) -> usize {
        self.imported_ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.imported_ids.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HpTransition {
    pub before: HpStatus,
    pub after: HpStatus,
    pub massive_damage: bool,
}

/// Input for the custom attack/damage/accuracy buttons.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomRollRequest {
    pub name: String,
    pub damage: String,
    pub use_ac: bool,
    pub ac: i32,
    pub force_critical: bool,
    /// Stat keys such as ATK and SPD.  Current (temporary) values are used.
    pub stats: Vec<String>,
}

impl Default for CustomRollRequest {
    fn default() -> Self {
        Self {
            name: String::new(),
            damage: "2d8+10".to_owned(),
            use_ac: true,
            ac: 2,
            force_critical: false,
            stats: Vec::new(),
        }
    }
}

impl CustomRollRequest {
    pub fn title(&self) -> &str {
        let name = self.name.trim();
        if name.is_empty() { "Custom roll" } else { name }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CustomAttackResult {
    /// The natural d20 accuracy result.  `critical` here remains the natural
    /// accuracy critical, while the outer flag also includes a forced critical.
    pub attack: AttackRollResult,
    pub damage: Option<DamageRollResult>,
    pub critical: bool,
}

/// All mutable saved-sheet state shared by the list and database pages.
#[derive(Clone, Debug)]
pub struct SheetLibraryWorkspace {
    records: Vec<SheetRecord>,
    data: GameData,
    teams: Vec<TeamRecord>,
    selected_id: Option<String>,
    dirty_ids: BTreeSet<String>,
    deleted_ids: BTreeSet<String>,
    requests: VecDeque<SheetLibraryRequest>,
    roll_logs: BTreeMap<String, VecDeque<RollLogEntry>>,
    critical_ready: BTreeMap<String, BTreeSet<String>>,
    image_base_url: String,
}

impl Default for SheetLibraryWorkspace {
    fn default() -> Self {
        Self {
            records: Vec::new(),
            data: GameData::default(),
            teams: Vec::new(),
            selected_id: None,
            dirty_ids: BTreeSet::new(),
            deleted_ids: BTreeSet::new(),
            requests: VecDeque::new(),
            roll_logs: BTreeMap::new(),
            critical_ready: BTreeMap::new(),
            image_base_url: DEFAULT_IMAGE_BASE_URL.to_owned(),
        }
    }
}

impl SheetLibraryWorkspace {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn new_shared() -> SharedSheetLibraryWorkspace {
        Rc::new(RefCell::new(Self::new()))
    }

    pub fn with_records_shared(records: Vec<SheetRecord>) -> SharedSheetLibraryWorkspace {
        Rc::new(RefCell::new(Self::with_records(records)))
    }

    pub fn with_records(records: Vec<SheetRecord>) -> Self {
        let mut workspace = Self::new();
        workspace.set_records(records);
        workspace
    }

    /// Replace the loaded snapshot.  This is intended for an initial load or a
    /// successful persistence reload, so it starts with clean tracking state.
    pub fn set_records(&mut self, records: Vec<SheetRecord>) {
        self.records = records;
        self.dirty_ids.clear();
        self.deleted_ids.clear();
        if self
            .selected_id
            .as_deref()
            .is_some_and(|id| self.record(id).is_none())
        {
            self.selected_id = None;
        }
        let ids: BTreeSet<String> = self
            .records
            .iter()
            .map(|record| record.id.clone())
            .collect();
        self.roll_logs.retain(|id, _| ids.contains(id));
        self.critical_ready.retain(|id, _| ids.contains(id));
    }

    pub fn records(&self) -> &[SheetRecord] {
        &self.records
    }

    /// Mutate the vector with precise change tracking when the guard drops.
    /// Changed/new IDs become dirty and removed IDs become deleted.  Merely
    /// reordering records or taking the guard without changes stays clean.
    pub fn records_mut(&mut self) -> SheetRecordsMut<'_> {
        let before = self
            .records
            .iter()
            .map(|record| (record.id.clone(), record.clone()))
            .collect();
        SheetRecordsMut {
            workspace: self,
            before,
        }
    }

    pub fn set_data(&mut self, data: GameData) {
        self.data = data;
    }

    pub fn data(&self) -> &GameData {
        &self.data
    }

    pub fn set_teams(&mut self, teams: Vec<TeamRecord>) {
        self.teams = teams;
    }

    pub fn teams(&self) -> &[TeamRecord] {
        &self.teams
    }

    pub fn set_image_base_url(&mut self, url: impl Into<String>) {
        let url = url.into();
        self.image_base_url = if url.trim().is_empty() {
            DEFAULT_IMAGE_BASE_URL.to_owned()
        } else {
            url
        };
    }

    pub fn image_base_url(&self) -> &str {
        &self.image_base_url
    }

    pub fn record(&self, id: &str) -> Option<&SheetRecord> {
        self.records.iter().find(|record| record.id == id)
    }

    /// Raw single-record escape hatch.  It marks the ID dirty up front; prefer
    /// `update_record` when a no-op should remain clean.
    pub fn record_mut(&mut self, id: &str) -> Option<&mut SheetRecord> {
        let index = self.records.iter().position(|record| record.id == id)?;
        self.dirty_ids.insert(id.to_owned());
        self.deleted_ids.remove(id);
        self.records.get_mut(index)
    }

    pub fn update_record<R>(
        &mut self,
        id: &str,
        update: impl FnOnce(&mut SheetRecord) -> R,
    ) -> Option<R> {
        let index = self.records.iter().position(|record| record.id == id)?;
        let mut candidate = self.records[index].clone();
        let result = update(&mut candidate);
        if candidate != self.records[index] {
            self.records[index] = candidate;
            self.dirty_ids.insert(id.to_owned());
            self.deleted_ids.remove(id);
        }
        Some(result)
    }

    /// Add a record to the in-memory library and select it.  Colliding or empty
    /// IDs are replaced rather than silently overwriting an existing sheet.
    pub fn add_record(&mut self, record: SheetRecord) -> String {
        self.insert_record(record, true)
    }

    fn insert_record(&mut self, mut record: SheetRecord, select: bool) -> String {
        if record.id.trim().is_empty() || self.record(&record.id).is_some() {
            record.id = new_sheet_id();
        }
        let id = record.id.clone();
        self.records.push(record);
        self.deleted_ids.remove(&id);
        self.dirty_ids.insert(id.clone());
        if select {
            self.selected_id = Some(id.clone());
        }
        id
    }

    pub fn duplicate_record(&mut self, id: &str) -> SheetLibraryResult<SheetRecord> {
        let source = self
            .record(id)
            .cloned()
            .ok_or_else(|| sheet_not_found(id))?;
        let mut copy = source.clone();
        copy.id = new_sheet_id();
        copy.nickname = format!("{} (copy)", source.nickname);
        copy.play = None;
        copy.created_at = Utc::now();
        copy.updated_at = copy.created_at;
        self.records.push(copy.clone());
        self.dirty_ids.insert(copy.id.clone());
        self.deleted_ids.remove(&copy.id);
        self.selected_id = Some(copy.id.clone());
        Ok(copy)
    }

    /// Remove a record from the visible library and retain its ID as a pending
    /// deletion for the persistence provider.
    pub fn delete_record(&mut self, id: &str) -> Option<SheetRecord> {
        let index = self.records.iter().position(|record| record.id == id)?;
        let removed = self.records.remove(index);
        self.dirty_ids.remove(id);
        self.deleted_ids.insert(id.to_owned());
        if self.selected_id.as_deref() == Some(id) {
            self.selected_id = None;
        }
        self.critical_ready.remove(id);
        self.roll_logs.remove(id);
        Some(removed)
    }

    pub fn selected_id(&self) -> Option<&str> {
        self.selected_id.as_deref()
    }

    pub fn selected_sheet_id(&self) -> Option<&str> {
        self.selected_id()
    }

    pub fn selected_record(&self) -> Option<&SheetRecord> {
        self.selected_id.as_deref().and_then(|id| self.record(id))
    }

    /// Set the shared selection.  `None` clears it; an unknown ID returns false
    /// and leaves the previous selection untouched.
    pub fn set_selected_id(&mut self, id: Option<String>) -> bool {
        match id {
            None => {
                self.selected_id = None;
                true
            }
            Some(id) if self.record(&id).is_some() => {
                self.selected_id = Some(id);
                true
            }
            Some(_) => false,
        }
    }

    pub fn set_selection(&mut self, id: Option<&str>) -> bool {
        self.set_selected_id(id.map(str::to_owned))
    }

    pub fn select_record(&mut self, id: &str) -> bool {
        self.set_selection(Some(id))
    }

    pub fn clear_selection(&mut self) {
        self.selected_id = None;
    }

    pub fn dirty_ids(&self) -> &BTreeSet<String> {
        &self.dirty_ids
    }

    pub fn deleted_ids(&self) -> &BTreeSet<String> {
        &self.deleted_ids
    }

    pub fn is_dirty_id(&self, id: &str) -> bool {
        self.dirty_ids.contains(id)
    }

    pub fn is_record_dirty(&self, id: &str) -> bool {
        self.is_dirty_id(id)
    }

    pub fn is_deleted(&self, id: &str) -> bool {
        self.deleted_ids.contains(id)
    }

    pub fn is_dirty(&self) -> bool {
        !self.dirty_ids.is_empty() || !self.deleted_ids.is_empty()
    }

    pub fn has_unsaved_changes(&self) -> bool {
        self.is_dirty()
    }

    pub fn mark_dirty(&mut self, id: &str) -> bool {
        if self.record(id).is_none() {
            return false;
        }
        self.dirty_ids.insert(id.to_owned());
        self.deleted_ids.remove(id);
        true
    }

    /// Clear one dirty marker after that record was successfully saved.
    /// Pending deletion markers are separate and require `mark_deleted_saved`.
    pub fn mark_saved(&mut self, id: &str) {
        self.dirty_ids.remove(id);
    }

    /// Clear one deletion marker after the store successfully deleted the ID.
    pub fn mark_deleted_saved(&mut self, id: &str) {
        self.deleted_ids.remove(id);
    }

    pub fn mark_deleted_clean(&mut self, id: &str) {
        self.mark_deleted_saved(id);
    }

    /// Clear all markers only after the complete persistence handoff succeeds.
    pub fn mark_clean(&mut self) {
        self.dirty_ids.clear();
        self.deleted_ids.clear();
    }

    pub fn mark_all_clean(&mut self) {
        self.mark_clean();
    }

    pub fn request_new_sheet(&mut self, folder: impl Into<String>) {
        self.requests
            .push_back(SheetLibraryRequest::NewSheet(NewSheetRequest {
                folder: SheetFolders::normalize(&folder.into()),
            }));
    }

    pub fn request_edit(&mut self, id: &str) -> bool {
        let Some(record) = self.record(id).cloned() else {
            return false;
        };
        self.requests
            .push_back(SheetLibraryRequest::EditSheet(Box::new(EditSheetRequest {
                sheet_id: id.to_owned(),
                record,
            })));
        true
    }

    pub fn request_open_sheet(&mut self, id: &str, source: SheetOpenSource) -> bool {
        if !self.select_record(id) {
            return false;
        }
        self.requests
            .push_back(SheetLibraryRequest::OpenSheet(OpenSheetRequest {
                sheet_id: id.to_owned(),
                source,
                activate_list_tab: true,
            }));
        true
    }

    pub fn request_open_database(&mut self) {
        self.requests.push_back(SheetLibraryRequest::OpenDatabase);
    }

    pub fn request_add_to_team(
        &mut self,
        sheet_id: &str,
        team_id: &str,
        slot_index: usize,
    ) -> SheetLibraryResult<AddToTeamRequest> {
        if slot_index >= TeamRecord::SIZE {
            return Err(SheetLibraryError::new(format!(
                "Team slot {} is outside 1..{}.",
                slot_index + 1,
                TeamRecord::SIZE
            )));
        }
        let record = self
            .record(sheet_id)
            .ok_or_else(|| sheet_not_found(sheet_id))?;
        let request = AddToTeamRequest {
            sheet_id: sheet_id.to_owned(),
            team_id: team_id.to_owned(),
            slot_index,
            slot: team_slot_for_record(record),
        };
        self.requests
            .push_back(SheetLibraryRequest::AddToTeam(Box::new(request.clone())));
        Ok(request)
    }

    pub fn queue_request(&mut self, request: SheetLibraryRequest) {
        self.requests.push_back(request);
    }

    /// Return a deferred request to the front of the queue so it keeps its
    /// original FIFO position ahead of the unprocessed suffix.
    pub fn requeue_front(&mut self, request: SheetLibraryRequest) {
        self.requests.push_front(request);
    }

    pub fn pending_request_count(&self) -> usize {
        self.requests.len()
    }

    pub fn take_request(&mut self) -> Option<SheetLibraryRequest> {
        self.requests.pop_front()
    }

    pub fn take_navigation_request(&mut self) -> Option<SheetNavigationRequest> {
        self.take_request()
    }

    pub fn take_requests(&mut self) -> Vec<SheetLibraryRequest> {
        self.requests.drain(..).collect()
    }

    fn take_matching<T>(
        &mut self,
        mut matcher: impl FnMut(SheetLibraryRequest) -> Result<T, SheetLibraryRequest>,
    ) -> Option<T> {
        let mut index = 0;
        while index < self.requests.len() {
            let request = self.requests.remove(index).expect("request index");
            match matcher(request) {
                Ok(value) => return Some(value),
                Err(request) => {
                    self.requests.insert(index, request);
                    index += 1;
                }
            }
        }
        None
    }

    pub fn take_new_sheet_request(&mut self) -> Option<NewSheetRequest> {
        self.take_matching(|request| match request {
            SheetLibraryRequest::NewSheet(request) => Ok(request),
            other => Err(other),
        })
    }

    pub fn take_edit_request(&mut self) -> Option<EditSheetRequest> {
        self.take_matching(|request| match request {
            SheetLibraryRequest::EditSheet(request) => Ok(*request),
            other => Err(other),
        })
    }

    pub fn take_open_sheet_request(&mut self) -> Option<OpenSheetRequest> {
        self.take_matching(|request| match request {
            SheetLibraryRequest::OpenSheet(request) => Ok(request),
            other => Err(other),
        })
    }

    pub fn take_open_database_request(&mut self) -> bool {
        self.take_matching(|request| match request {
            SheetLibraryRequest::OpenDatabase => Ok(()),
            other => Err(other),
        })
        .is_some()
    }

    pub fn take_add_to_team_request(&mut self) -> Option<AddToTeamRequest> {
        self.take_matching(|request| match request {
            SheetLibraryRequest::AddToTeam(request) => Ok(*request),
            other => Err(other),
        })
    }

    /// Import a single sheet JSON object, an array, or `{ "sheets": [...] }`.
    /// Nothing is written to disk; every imported record starts dirty.
    pub fn import_json(&mut self, json: &str) -> SheetLibraryResult<SheetImportReport> {
        self.import_json_in_folder(json, None)
    }

    pub fn import_json_in_folder(
        &mut self,
        json: &str,
        folder: Option<&str>,
    ) -> SheetLibraryResult<SheetImportReport> {
        let root: serde_json::Value = pokemon_rpg_studio_core::json::from_str_lenient(json)?;
        let values = sheet_json_values(root)?;
        if values.is_empty() {
            return Err(SheetLibraryError::new("The JSON array contains no sheets."));
        }
        let mut records = Vec::with_capacity(values.len());
        for value in values {
            if !looks_like_sheet_json(&value) {
                return Err(SheetLibraryError::new(
                    "A JSON entry does not contain sheet fields.",
                ));
            }
            records.push(serde_json::from_value::<SheetRecord>(value)?);
        }
        self.import_records(records, folder, Vec::new())
    }

    pub fn import_markdown(&mut self, markdown: &str) -> SheetLibraryResult<SheetImportReport> {
        self.import_markdown_in_folder(markdown, None, None)
    }

    pub fn import_markdown_in_folder(
        &mut self,
        markdown: &str,
        file_name: Option<&str>,
        folder: Option<&str>,
    ) -> SheetLibraryResult<SheetImportReport> {
        let result = MarkdownSheetImporter::parse(markdown, &self.data, file_name)?;
        self.import_records(vec![result.sheet], folder, result.warnings)
    }

    /// Import an explicitly chosen JSON or Markdown file into memory.  This
    /// reads the source file but never saves the imported sheet automatically.
    pub fn import_path(
        &mut self,
        path: impl AsRef<Path>,
        folder: Option<&str>,
    ) -> SheetLibraryResult<SheetImportReport> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path)?;
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_lowercase();
        let file_name = path
            .file_name()
            .and_then(|value| value.to_str())
            .map(str::to_owned);
        if matches!(extension.as_str(), "md" | "markdown") {
            self.import_markdown_in_folder(&text, file_name.as_deref(), folder)
        } else {
            self.import_json_in_folder(&text, folder)
        }
    }

    fn import_records(
        &mut self,
        records: Vec<SheetRecord>,
        folder: Option<&str>,
        mut warnings: Vec<String>,
    ) -> SheetLibraryResult<SheetImportReport> {
        let mut report = SheetImportReport {
            imported_ids: Vec::new(),
            warnings: std::mem::take(&mut warnings),
        };
        for mut record in records {
            if record.id.trim().is_empty() {
                record.id = new_sheet_id();
            } else if self.record(&record.id).is_some() {
                let previous = record.id.clone();
                record.id = new_sheet_id();
                report.warnings.push(format!(
                    "ID {previous} already exists; imported the sheet as {}.",
                    record.id
                ));
            }
            if record.folder.trim().is_empty()
                && let Some(folder) = folder
            {
                record.folder = SheetFolders::normalize(folder);
            }
            let id = record.id.clone();
            self.records.push(record);
            self.deleted_ids.remove(&id);
            self.dirty_ids.insert(id.clone());
            report.imported_ids.push(id);
        }
        if let Some(first) = report.imported_ids.first().cloned() {
            self.selected_id = Some(first);
        }
        Ok(report)
    }

    pub fn export_snapshot(&self, id: &str) -> SheetLibraryResult<SheetSnapshot> {
        let record = self.record(id).ok_or_else(|| sheet_not_found(id))?;
        let state = normalized_state(record);
        let species_name = species_name(record);
        let species = self.data.find_pokemon(&species_name).ok_or_else(|| {
            SheetLibraryError::new(format!(
                "\"{species_name}\" is not in the Pokédex; edit the sheet before exporting it."
            ))
        })?;
        Ok(SheetSnapshot::create(
            &state,
            species,
            &self.data,
            record.notes.clone(),
            record.nickname.clone(),
        ))
    }

    pub fn snapshot(&self, id: &str) -> SheetLibraryResult<SheetSnapshot> {
        self.export_snapshot(id)
    }

    fn ensure_complete_export(&self, id: &str) -> SheetLibraryResult<SheetSnapshot> {
        let record = self.record(id).ok_or_else(|| sheet_not_found(id))?;
        let missing = SheetRules::missing_requirements(&normalized_state(record));
        if !missing.is_empty() {
            return Err(SheetLibraryError::new(format!(
                "This sheet is not finished: {}.",
                missing.join(" · ")
            )));
        }
        self.export_snapshot(id)
    }

    pub fn export_markdown(&self, id: &str) -> SheetLibraryResult<String> {
        let snapshot = self.ensure_complete_export(id)?;
        Ok(SheetExporter::to_markdown(&snapshot, &self.image_base_url))
    }

    pub fn export_html(&self, id: &str) -> SheetLibraryResult<String> {
        let snapshot = self.ensure_complete_export(id)?;
        Ok(SheetExporter::to_html_document(
            &snapshot,
            &self.image_base_url,
        ))
    }

    pub fn export_html_fragment(&self, id: &str) -> SheetLibraryResult<String> {
        let snapshot = self.ensure_complete_export(id)?;
        Ok(SheetExporter::to_html_fragment(
            &snapshot,
            &self.image_base_url,
        ))
    }

    pub fn export_json(&self, id: &str) -> SheetLibraryResult<String> {
        let record = self.record(id).ok_or_else(|| sheet_not_found(id))?;
        Ok(pokemon_rpg_studio_core::json::to_string_pretty(record)?)
    }

    pub fn export_asset(
        &self,
        id: &str,
        format: SheetExportFormat,
    ) -> SheetLibraryResult<SheetExportAsset> {
        let record = self.record(id).ok_or_else(|| sheet_not_found(id))?;
        let contents = match format {
            SheetExportFormat::Markdown => self.export_markdown(id)?,
            SheetExportFormat::Html => self.export_html(id)?,
            SheetExportFormat::Json => self.export_json(id)?,
        };
        Ok(SheetExportAsset {
            sheet_id: id.to_owned(),
            format,
            file_name: format!("{}.{}", export_file_stem(record), format.extension()),
            contents,
        })
    }

    pub fn export(
        &self,
        id: &str,
        format: SheetExportFormat,
    ) -> SheetLibraryResult<SheetExportAsset> {
        self.export_asset(id, format)
    }

    pub fn final_stats(&self, id: &str) -> Option<BTreeMap<String, i32>> {
        let record = self.record(id)?;
        let state = normalized_state(record);
        let species = self.data.find_pokemon(&species_name(record))?;
        Some(SheetRules::compute_final_stats(
            species,
            &state.card,
            &state.rarity,
            &state.buffed_stat,
            &state.lowered_stat,
            &state.points_by_stat,
        ))
    }

    pub fn sheet_max_hp(&self, id: &str) -> Option<i32> {
        let record = self.record(id)?;
        let final_stats = self.final_stats(id)?;
        Some(SheetRules::hit_points(
            record.state.level,
            final_stats.get("HP").copied().unwrap_or(0),
        ))
    }

    pub fn play_state_ref(&self, id: &str) -> Option<&SheetPlayState> {
        self.record(id)?.play.as_ref()
    }

    /// Return the stored play state or a default temporary state for an
    /// existing record which has not been used in play yet.
    pub fn play_state(&self, id: &str) -> Option<SheetPlayState> {
        Some(self.record(id)?.play.clone().unwrap_or_default())
    }

    pub fn update_play<R>(
        &mut self,
        id: &str,
        update: impl FnOnce(&mut SheetPlayState) -> R,
    ) -> Option<R> {
        self.update_record(id, |record| {
            update(record.play.get_or_insert_with(SheetPlayState::default))
        })
    }

    pub fn hp_status(&self, id: &str) -> Option<HpStatus> {
        let play = self.play_state(id)?;
        Some(play.hp_status(self.sheet_max_hp(id)?))
    }

    pub fn current_stats(&self, id: &str) -> Option<BTreeMap<String, i32>> {
        let final_stats = self.final_stats(id)?;
        let play = self.play_state(id)?;
        Some(
            Stat::ALL
                .iter()
                .map(|stat| {
                    let key = stat.as_str();
                    let maximum = final_stats.get(key).copied().unwrap_or(0);
                    let current = (maximum.wrapping_add(play.modifier(key)).wrapping_add(
                        SheetRules::combat_stage_bonus(maximum, play.combat_stage(key)),
                    ))
                    .max(0);
                    (key.to_owned(), current)
                })
                .collect(),
        )
    }

    pub fn current_stat(&self, id: &str, stat: &str) -> Option<i32> {
        let key = SheetRules::normalize_stat_key(stat)?;
        self.current_stats(id)?.get(key).copied()
    }

    pub fn current_stat_value(&self, id: &str, stat: Stat) -> Option<i32> {
        self.current_stat(id, stat.as_str())
    }

    pub fn sheet_moves(&self, id: &str) -> Option<Vec<MoveData>> {
        let record = self.record(id)?;
        let state = normalized_state(record);
        let species = self.data.find_pokemon(&species_name(record))?;
        Some(SheetRules::pick_moves(&state, species, |name| {
            self.data.find_move(name)
        }))
    }

    pub fn skill_entries(&self, id: &str) -> Option<Vec<SkillEntry>> {
        let record = self.record(id)?;
        let species = self.data.find_pokemon(&species_name(record))?;
        Some(species.skills.clone())
    }

    pub fn section_note(&self, id: &str, section: &str) -> Option<String> {
        Some(self.play_state(id)?.note(section).to_owned())
    }

    fn require_hp_status(&self, id: &str) -> SheetLibraryResult<HpStatus> {
        self.hp_status(id).ok_or_else(|| {
            if self.record(id).is_some() {
                SheetLibraryError::new("HP rules need a sheet whose Pokémon is in the Pokédex.")
            } else {
                sheet_not_found(id)
            }
        })
    }

    fn apply_hp(
        &mut self,
        id: &str,
        after: HpStatus,
        title: &str,
        detail: String,
        massive_damage: bool,
    ) -> SheetLibraryResult<HpTransition> {
        let before = self.require_hp_status(id)?;
        let sheet_max = self.sheet_max_hp(id).ok_or_else(|| {
            SheetLibraryError::new("HP rules need a sheet whose Pokémon is in the Pokédex.")
        })?;
        self.update_play(id, |play| {
            play.current_hp = (after.current_hp < after.base_max_hp).then_some(after.current_hp);
            play.injuries = after.injuries;
            play.injuries_include_damage = true;
            play.max_hp_modifier = after.base_max_hp.wrapping_sub(sheet_max);
        });
        let injury_change = after.injuries.wrapping_sub(before.injuries);
        let injury_text = match injury_change {
            0 => String::new(),
            value if value > 0 => format!(
                " · +{value} {} (max HP {})",
                if value == 1 { "injury" } else { "injuries" },
                after.max_hp
            ),
            value => format!(
                " · {} {} removed (max HP {})",
                value.saturating_neg(),
                if value == -1 { "injury" } else { "injuries" },
                after.max_hp
            ),
        };
        self.add_roll_log(
            id,
            title,
            format!(
                "{detail} → {}/{} HP{injury_text}",
                after.current_hp, after.max_hp
            ),
        );
        Ok(HpTransition {
            before,
            after,
            massive_damage,
        })
    }

    pub fn damage(&mut self, id: &str, amount: i32) -> SheetLibraryResult<HpTransition> {
        let before = self.require_hp_status(id)?;
        let amount = amount.max(0);
        let massive = InjuryRules::is_massive_damage(before.base_max_hp, amount);
        let after = InjuryRules::damage(before, amount);
        self.apply_hp(
            id,
            after,
            if massive {
                "Damage — MASSIVE"
            } else {
                "Damage"
            },
            format!(
                "−{amount} HP{}",
                if massive {
                    " (more than 50% of max HP: +1 injury)"
                } else {
                    ""
                }
            ),
            massive,
        )
    }

    pub fn heal(&mut self, id: &str, amount: i32) -> SheetLibraryResult<HpTransition> {
        let before = self.require_hp_status(id)?;
        let amount = amount.max(0);
        let after = InjuryRules::heal(before, amount);
        self.apply_hp(id, after, "Heal", format!("+{amount} HP"), false)
    }

    pub fn tick_amount(&self, id: &str) -> Option<i32> {
        Some((self.hp_status(id)?.base_max_hp / 10).max(1))
    }

    pub fn half_heal_amount(&self, id: &str) -> Option<i32> {
        Some((self.hp_status(id)?.base_max_hp / 2).max(1))
    }

    pub fn take_tick(&mut self, id: &str) -> SheetLibraryResult<HpTransition> {
        let before = self.require_hp_status(id)?;
        let amount = (before.base_max_hp / 10).max(1);
        if before.base_max_hp <= 0 {
            return Err(SheetLibraryError::new("This sheet has no usable max HP."));
        }
        let after = InjuryRules::damage(before, amount);
        let massive = InjuryRules::is_massive_damage(before.base_max_hp, amount);
        self.apply_hp(id, after, "Tick", format!("−{amount} HP (1 tick)"), massive)
    }

    pub fn heal_tick(&mut self, id: &str) -> SheetLibraryResult<HpTransition> {
        let before = self.require_hp_status(id)?;
        let amount = (before.base_max_hp / 10).max(1);
        let after = InjuryRules::heal(before, amount);
        self.apply_hp(id, after, "Heal", format!("+{amount} HP (1 tick)"), false)
    }

    pub fn heal_half(&mut self, id: &str) -> SheetLibraryResult<HpTransition> {
        let before = self.require_hp_status(id)?;
        let amount = (before.base_max_hp / 2).max(1);
        let after = InjuryRules::heal(before, amount);
        self.apply_hp(
            id,
            after,
            "Heal",
            format!("+{amount} HP (50% of max HP)"),
            false,
        )
    }

    pub fn add_injury(&mut self, id: &str) -> SheetLibraryResult<HpTransition> {
        let before = self.require_hp_status(id)?;
        let after = InjuryRules::with_injuries(before, before.injuries.saturating_add(1));
        self.apply_hp(id, after, "Injury", "Injury added".to_owned(), false)
    }

    pub fn remove_injury(&mut self, id: &str) -> SheetLibraryResult<HpTransition> {
        let before = self.require_hp_status(id)?;
        if before.injuries <= 0 {
            return Ok(HpTransition {
                before,
                after: before,
                massive_damage: false,
            });
        }
        let after = InjuryRules::with_injuries(before, before.injuries - 1);
        self.apply_hp(id, after, "Injury", "Injury removed".to_owned(), false)
    }

    pub fn change_temp_max_hp(&mut self, id: &str, delta: i32) -> SheetLibraryResult<HpTransition> {
        let before = self.require_hp_status(id)?;
        if delta == 0 {
            return Ok(HpTransition {
                before,
                after: before,
                massive_damage: false,
            });
        }
        let sheet_max = self
            .sheet_max_hp(id)
            .ok_or_else(|| SheetLibraryError::new("Max HP rules need a known Pokémon species."))?;
        let old_modifier = before.base_max_hp.wrapping_sub(sheet_max);
        let new_base = sheet_max
            .saturating_add(old_modifier)
            .saturating_add(delta)
            .max(1);
        let actual_delta = new_base.wrapping_sub(before.base_max_hp);
        let current = before.current_hp.saturating_add(actual_delta.max(0));
        let after = InjuryRules::create_with_real(new_base, current, before.injuries, sheet_max);
        self.apply_hp(
            id,
            after,
            "Max HP",
            format!("{} max HP (temporary)", signed(actual_delta)),
            false,
        )
    }

    pub fn reset_temp_max_hp(&mut self, id: &str) -> SheetLibraryResult<HpTransition> {
        let modifier = self
            .play_state(id)
            .ok_or_else(|| sheet_not_found(id))?
            .max_hp_modifier;
        self.change_temp_max_hp(id, modifier.saturating_neg())
    }

    pub fn set_stat_modifier(
        &mut self,
        id: &str,
        stat: &str,
        modifier: i32,
    ) -> SheetLibraryResult<i32> {
        let key = SheetRules::normalize_stat_key(stat)
            .ok_or_else(|| SheetLibraryError::new(format!("Unknown stat '{stat}'.")))?;
        self.update_play(id, |play| {
            if modifier == 0 {
                play.stat_modifiers.remove(key);
            } else {
                play.stat_modifiers.insert(key.to_owned(), modifier);
            }
        })
        .ok_or_else(|| sheet_not_found(id))?;
        self.current_stat(id, key)
            .ok_or_else(|| SheetLibraryError::new("Current stats need a known Pokémon species."))
    }

    pub fn adjust_stat_modifier(
        &mut self,
        id: &str,
        stat: &str,
        delta: i32,
    ) -> SheetLibraryResult<i32> {
        let key = SheetRules::normalize_stat_key(stat)
            .ok_or_else(|| SheetLibraryError::new(format!("Unknown stat '{stat}'.")))?;
        let play = self.play_state(id).ok_or_else(|| sheet_not_found(id))?;
        if delta < 0 && self.current_stat(id, key).unwrap_or(0) <= 0 {
            return self
                .current_stat(id, key)
                .ok_or_else(|| SheetLibraryError::new("Unknown current stat."));
        }
        let modifier = play.modifier(key).wrapping_add(delta);
        self.set_stat_modifier(id, key, modifier)
    }

    pub fn set_combat_stages(
        &mut self,
        id: &str,
        stat: &str,
        stages: i32,
    ) -> SheetLibraryResult<i32> {
        let key = SheetRules::normalize_stat_key(stat)
            .ok_or_else(|| SheetLibraryError::new(format!("Unknown stat '{stat}'.")))?;
        let stages = stages.clamp(
            -SheetRules::MAX_COMBAT_STAGES,
            SheetRules::MAX_COMBAT_STAGES,
        );
        self.update_play(id, |play| {
            if stages == 0 {
                play.combat_stages.remove(key);
            } else {
                play.combat_stages.insert(key.to_owned(), stages);
            }
        })
        .ok_or_else(|| sheet_not_found(id))?;
        self.current_stat(id, key)
            .ok_or_else(|| SheetLibraryError::new("Current stats need a known Pokémon species."))
    }

    pub fn adjust_combat_stages(
        &mut self,
        id: &str,
        stat: &str,
        delta: i32,
    ) -> SheetLibraryResult<i32> {
        let key = SheetRules::normalize_stat_key(stat)
            .ok_or_else(|| SheetLibraryError::new(format!("Unknown stat '{stat}'.")))?;
        let stages = self
            .play_state(id)
            .ok_or_else(|| sheet_not_found(id))?
            .combat_stage(key);
        self.set_combat_stages(id, key, stages.saturating_add(delta))
    }

    pub fn reset_stat_modifiers(&mut self, id: &str) -> SheetLibraryResult<()> {
        self.update_play(id, |play| {
            play.stat_modifiers.clear();
            play.combat_stages.clear();
        })
        .ok_or_else(|| sheet_not_found(id))?;
        Ok(())
    }

    pub fn set_skill_modifier(
        &mut self,
        id: &str,
        skill: &str,
        modifier: i32,
    ) -> SheetLibraryResult<()> {
        self.update_play(id, |play| {
            if modifier == 0 {
                play.skill_modifiers.remove(skill);
            } else {
                play.skill_modifiers.insert(skill.to_owned(), modifier);
            }
        })
        .ok_or_else(|| sheet_not_found(id))?;
        Ok(())
    }

    pub fn adjust_skill_modifier(
        &mut self,
        id: &str,
        skill: &str,
        delta: i32,
    ) -> SheetLibraryResult<()> {
        let modifier = self
            .play_state(id)
            .ok_or_else(|| sheet_not_found(id))?
            .skill_modifier(skill)
            .wrapping_add(delta);
        self.set_skill_modifier(id, skill, modifier)
    }

    pub fn reset_skill_modifiers(&mut self, id: &str) -> SheetLibraryResult<()> {
        self.update_play(id, |play| play.skill_modifiers.clear())
            .ok_or_else(|| sheet_not_found(id))?;
        Ok(())
    }

    /// Remove temporary stat/skill/max-HP changes without healing and while
    /// retaining injuries, disabled moves, and notes.
    pub fn reset_temp_stats(&mut self, id: &str) -> SheetLibraryResult<()> {
        let modifier = self
            .play_state(id)
            .ok_or_else(|| sheet_not_found(id))?
            .max_hp_modifier;
        if modifier != 0 {
            self.change_temp_max_hp(id, modifier.saturating_neg())?;
        }
        self.update_play(id, |play| {
            play.stat_modifiers.clear();
            play.combat_stages.clear();
            play.skill_modifiers.clear();
        })
        .ok_or_else(|| sheet_not_found(id))?;
        self.add_roll_log(
            id,
            "Temp stats reset",
            "Stat bonuses, combat stages, skill bonuses, and max HP change removed.",
        );
        Ok(())
    }

    pub fn set_move_disabled(
        &mut self,
        id: &str,
        move_name: &str,
        disabled: bool,
    ) -> SheetLibraryResult<()> {
        self.update_play(id, |play| {
            play.disabled_moves
                .retain(|name| !name.eq_ignore_ascii_case(move_name));
            if disabled {
                play.disabled_moves.push(move_name.to_owned());
            }
        })
        .ok_or_else(|| sheet_not_found(id))?;
        self.add_roll_log(
            id,
            move_name,
            if disabled {
                "Move disabled"
            } else {
                "Move enabled again"
            },
        );
        Ok(())
    }

    pub fn enable_all_moves(&mut self, id: &str) -> SheetLibraryResult<()> {
        self.update_play(id, |play| play.disabled_moves.clear())
            .ok_or_else(|| sheet_not_found(id))?;
        Ok(())
    }

    pub fn set_section_note(
        &mut self,
        id: &str,
        section: &str,
        text: &str,
    ) -> SheetLibraryResult<()> {
        self.update_play(id, |play| {
            if text.trim().is_empty() {
                play.notes.remove(section);
            } else {
                play.notes.insert(section.to_owned(), text.to_owned());
            }
        })
        .ok_or_else(|| sheet_not_found(id))?;
        Ok(())
    }

    /// End-of-fight rest: restore HP to the injury-reduced maximum and clear
    /// temporary effects.  Injuries and all section notes are retained.
    pub fn rest(&mut self, id: &str) -> SheetLibraryResult<HpStatus> {
        let before = self.require_hp_status(id)?;
        self.update_play(id, |play| {
            let injuries = before.injuries;
            play.reset();
            play.injuries = injuries;
            play.injuries_include_damage = true;
            play.current_hp = None;
        })
        .ok_or_else(|| sheet_not_found(id))?;
        let after = self.require_hp_status(id)?;
        self.add_roll_log(
            id,
            "Rest",
            format!(
                "HP, stats, skills, and moves restored to {}/{} HP (injuries and notes kept).",
                after.current_hp, after.max_hp
            ),
        );
        Ok(after)
    }

    pub fn roll_log(&self, id: &str) -> Vec<RollLogEntry> {
        self.roll_logs
            .get(id)
            .map(|entries| entries.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear_roll_log(&mut self, id: &str) {
        self.roll_logs.remove(id);
    }

    pub fn add_roll_log(
        &mut self,
        id: &str,
        title: impl Into<String>,
        detail: impl Into<String>,
    ) -> bool {
        if self.record(id).is_none() {
            return false;
        }
        let entries = self.roll_logs.entry(id.to_owned()).or_default();
        entries.push_front(RollLogEntry {
            time: Utc::now().format("%H:%M:%S").to_string(),
            title: title.into(),
            detail: detail.into(),
        });
        while entries.len() > MAX_ROLL_LOG_ENTRIES {
            entries.pop_back();
        }
        true
    }

    pub fn roll_expression(
        &mut self,
        id: &str,
        title: impl Into<String>,
        formula: &str,
    ) -> SheetLibraryResult<DiceExpressionResult> {
        self.roll_expression_with(id, title, formula, &mut rand::thread_rng())
    }

    pub fn roll_expression_with<R: Rng + ?Sized>(
        &mut self,
        id: &str,
        title: impl Into<String>,
        formula: &str,
        rng: &mut R,
    ) -> SheetLibraryResult<DiceExpressionResult> {
        if self.record(id).is_none() {
            return Err(sheet_not_found(id));
        }
        let title = title.into();
        if formula.trim().is_empty() || formula.trim() == "--" {
            self.add_roll_log(id, &title, "No roll for this.");
            return Err(SheetLibraryError::new("No roll for this."));
        }
        match Dice::roll_expression(formula, rng) {
            Ok(result) => {
                self.add_roll_log(id, &title, describe_expression(&result));
                Ok(result)
            }
            Err(error) => {
                self.add_roll_log(id, &title, format!("Can't roll \"{formula}\": {error}"));
                Err(error.into())
            }
        }
    }

    pub fn critical_ready(&self, id: &str, move_name: &str) -> bool {
        self.critical_ready.get(id).is_some_and(|moves| {
            moves
                .iter()
                .any(|name| name.eq_ignore_ascii_case(move_name))
        })
    }

    pub fn set_move_critical(
        &mut self,
        id: &str,
        move_index: usize,
        ready: bool,
    ) -> SheetLibraryResult<()> {
        let move_data = self
            .sheet_moves(id)
            .ok_or_else(|| SheetLibraryError::new("Moves need a known Pokémon species."))?
            .get(move_index)
            .cloned()
            .ok_or_else(|| SheetLibraryError::new("Move index is out of range."))?;
        if ready && !has_damage_roll(&move_data) {
            return Err(SheetLibraryError::new("This move has no damage roll."));
        }
        let moves = self.critical_ready.entry(id.to_owned()).or_default();
        moves.retain(|name| !name.eq_ignore_ascii_case(&move_data.name));
        if ready {
            moves.insert(move_data.name);
        }
        Ok(())
    }

    pub fn roll_move_accuracy(
        &mut self,
        id: &str,
        move_index: usize,
    ) -> SheetLibraryResult<AttackRollResult> {
        self.roll_move_accuracy_with(id, move_index, &mut rand::thread_rng())
    }

    pub fn roll_move_accuracy_with<R: Rng + ?Sized>(
        &mut self,
        id: &str,
        move_index: usize,
        rng: &mut R,
    ) -> SheetLibraryResult<AttackRollResult> {
        let move_data = self.move_for_roll(id, move_index)?;
        let result = Dice::roll_attack(None, Dice::parse_ac(move_data.ac.as_deref()), &[], rng)?;
        self.set_move_critical(
            id,
            move_index,
            result.critical && has_damage_roll(&move_data),
        )?;
        self.add_roll_log(
            id,
            format!(
                "{} accuracy{}",
                move_data.name,
                if result.critical { " — CRIT!" } else { "" }
            ),
            result.accuracy_text(),
        );
        Ok(result)
    }

    pub fn roll_move_damage(
        &mut self,
        id: &str,
        move_index: usize,
    ) -> SheetLibraryResult<DamageRollResult> {
        self.roll_move_damage_with(id, move_index, &mut rand::thread_rng())
    }

    pub fn roll_move_damage_with<R: Rng + ?Sized>(
        &mut self,
        id: &str,
        move_index: usize,
        rng: &mut R,
    ) -> SheetLibraryResult<DamageRollResult> {
        let move_data = self.move_for_roll(id, move_index)?;
        let critical = self.take_move_critical(id, &move_data.name);
        let stat = SheetRules::damage_stat(&move_data);
        let stats = stat
            .and_then(|key| self.current_stat(id, key).map(|value| (key, value)))
            .map(|(key, value)| vec![StatBonus::new(key, value)])
            .unwrap_or_default();
        let formula = move_data.roll.clone().unwrap_or_default();
        let title = format!(
            "{} damage{}",
            move_data.name,
            if critical { " (critical)" } else { "" }
        );
        match Dice::roll_damage(&formula, &stats, critical, rng) {
            Ok(result) => {
                self.add_roll_log(
                    id,
                    title,
                    format!("{} — {}", format_float(result.total), result.describe()),
                );
                Ok(result)
            }
            Err(error) => {
                self.add_roll_log(id, title, format!("Can't roll \"{formula}\": {error}"));
                Err(error.into())
            }
        }
    }

    fn move_for_roll(&self, id: &str, move_index: usize) -> SheetLibraryResult<MoveData> {
        let move_data = self
            .sheet_moves(id)
            .ok_or_else(|| SheetLibraryError::new("Moves need a known Pokémon species."))?
            .get(move_index)
            .cloned()
            .ok_or_else(|| SheetLibraryError::new("Move index is out of range."))?;
        if self
            .play_state(id)
            .ok_or_else(|| sheet_not_found(id))?
            .is_move_disabled(&move_data.name)
        {
            return Err(SheetLibraryError::new(format!(
                "{} is disabled.",
                move_data.name
            )));
        }
        Ok(move_data)
    }

    fn take_move_critical(&mut self, id: &str, move_name: &str) -> bool {
        let Some(moves) = self.critical_ready.get_mut(id) else {
            return false;
        };
        let existed = moves
            .iter()
            .any(|name| name.eq_ignore_ascii_case(move_name));
        moves.retain(|name| !name.eq_ignore_ascii_case(move_name));
        existed
    }

    pub fn roll_skill(
        &mut self,
        id: &str,
        skill_index: usize,
    ) -> SheetLibraryResult<DiceExpressionResult> {
        self.roll_skill_with(id, skill_index, &mut rand::thread_rng())
    }

    pub fn roll_skill_with<R: Rng + ?Sized>(
        &mut self,
        id: &str,
        skill_index: usize,
        rng: &mut R,
    ) -> SheetLibraryResult<DiceExpressionResult> {
        let skill = self
            .skill_entries(id)
            .ok_or_else(|| SheetLibraryError::new("Skills need a known Pokémon species."))?
            .get(skill_index)
            .cloned()
            .ok_or_else(|| SheetLibraryError::new("Skill index is out of range."))?;
        let modifier = self
            .play_state(id)
            .ok_or_else(|| sheet_not_found(id))?
            .skill_modifier(&skill.name);
        let roll = skill.roll.clone().unwrap_or_default();
        let formula = Dice::with_modifier(&roll, modifier);
        let title = format!(
            "{} check{}",
            skill.name,
            if modifier == 0 {
                String::new()
            } else {
                format!(" ({})", signed(modifier))
            }
        );
        self.roll_expression_with(id, title, &formula, rng)
    }

    fn custom_stat_bonuses(
        &self,
        id: &str,
        request: &CustomRollRequest,
    ) -> SheetLibraryResult<Vec<StatBonus>> {
        request
            .stats
            .iter()
            .map(|stat| {
                let key = SheetRules::normalize_stat_key(stat).ok_or_else(|| {
                    SheetLibraryError::new(format!("Unknown custom-roll stat '{stat}'."))
                })?;
                let value = self.current_stat(id, key).ok_or_else(|| {
                    SheetLibraryError::new("Custom rolls need a known Pokémon species.")
                })?;
                Ok(StatBonus::new(key, value))
            })
            .collect()
    }

    pub fn roll_custom_accuracy(
        &mut self,
        id: &str,
        request: &CustomRollRequest,
    ) -> SheetLibraryResult<AttackRollResult> {
        self.roll_custom_accuracy_with(id, request, &mut rand::thread_rng())
    }

    pub fn roll_custom_accuracy_with<R: Rng + ?Sized>(
        &mut self,
        id: &str,
        request: &CustomRollRequest,
        rng: &mut R,
    ) -> SheetLibraryResult<AttackRollResult> {
        if self.record(id).is_none() {
            return Err(sheet_not_found(id));
        }
        let result = Dice::roll_attack(None, request.use_ac.then_some(request.ac), &[], rng)?;
        self.add_roll_log(
            id,
            format!(
                "{} accuracy{}",
                request.title(),
                if result.critical { " — CRIT!" } else { "" }
            ),
            result.accuracy_text(),
        );
        Ok(result)
    }

    pub fn roll_custom_damage(
        &mut self,
        id: &str,
        request: &CustomRollRequest,
    ) -> SheetLibraryResult<DamageRollResult> {
        self.roll_custom_damage_with(id, request, &mut rand::thread_rng())
    }

    pub fn roll_custom_damage_with<R: Rng + ?Sized>(
        &mut self,
        id: &str,
        request: &CustomRollRequest,
        rng: &mut R,
    ) -> SheetLibraryResult<DamageRollResult> {
        if self.record(id).is_none() {
            return Err(sheet_not_found(id));
        }
        let stats = self.custom_stat_bonuses(id, request)?;
        let title = format!(
            "{} damage{}",
            request.title(),
            if request.force_critical {
                " — CRIT"
            } else {
                ""
            }
        );
        match Dice::roll_damage(&request.damage, &stats, request.force_critical, rng) {
            Ok(result) => {
                self.add_roll_log(
                    id,
                    title,
                    format!("{} — {}", format_float(result.total), result.describe()),
                );
                Ok(result)
            }
            Err(error) => {
                self.add_roll_log(
                    id,
                    request.title(),
                    format!("Invalid damage expression: {error}"),
                );
                Err(error.into())
            }
        }
    }

    pub fn roll_custom_attack(
        &mut self,
        id: &str,
        request: &CustomRollRequest,
    ) -> SheetLibraryResult<CustomAttackResult> {
        self.roll_custom_attack_with(id, request, &mut rand::thread_rng())
    }

    pub fn roll_custom_attack_with<R: Rng + ?Sized>(
        &mut self,
        id: &str,
        request: &CustomRollRequest,
        rng: &mut R,
    ) -> SheetLibraryResult<CustomAttackResult> {
        if self.record(id).is_none() {
            return Err(sheet_not_found(id));
        }
        let stats = self.custom_stat_bonuses(id, request)?;
        let result: SheetLibraryResult<CustomAttackResult> = (|| {
            let attack = Dice::roll_attack(
                Some(&request.damage),
                request.use_ac.then_some(request.ac),
                &stats,
                rng,
            )?;
            let natural_critical = attack.critical;
            let critical = natural_critical || request.force_critical;
            let damage = if request.force_critical
                && !natural_critical
                && has_damage_formula(&request.damage)
            {
                Some(Dice::roll_damage(&request.damage, &stats, true, rng)?)
            } else {
                attack.damage.clone()
            };
            Ok(CustomAttackResult {
                attack,
                damage,
                critical,
            })
        })();
        match result {
            Ok(outcome) => {
                let mut detail = outcome.attack.accuracy_text();
                if let Some(damage) = &outcome.damage {
                    detail.push_str(&format!(
                        "\nDamage {} — {}",
                        format_float(damage.total),
                        damage.describe()
                    ));
                }
                self.add_roll_log(
                    id,
                    format!(
                        "{}{}",
                        request.title(),
                        if outcome.critical { " — CRIT!" } else { "" }
                    ),
                    detail,
                );
                Ok(outcome)
            }
            Err(error) => {
                self.add_roll_log(
                    id,
                    request.title(),
                    format!("Invalid damage expression: {error}"),
                );
                Err(error)
            }
        }
    }
}

/// precise vector-mutation guard returned by [`SheetLibraryWorkspace::records_mut`].
pub struct SheetRecordsMut<'a> {
    workspace: &'a mut SheetLibraryWorkspace,
    before: BTreeMap<String, SheetRecord>,
}

impl Deref for SheetRecordsMut<'_> {
    type Target = Vec<SheetRecord>;

    fn deref(&self) -> &Self::Target {
        &self.workspace.records
    }
}

impl DerefMut for SheetRecordsMut<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.workspace.records
    }
}

impl Drop for SheetRecordsMut<'_> {
    fn drop(&mut self) {
        let mut changed = Vec::new();
        let mut added = Vec::new();
        let mut removed = Vec::new();
        {
            let current = &self.workspace.records;
            for (id, before) in &self.before {
                match current.iter().find(|record| &record.id == id) {
                    Some(after) if after != before => changed.push(id.clone()),
                    Some(_) => {}
                    None => removed.push(id.clone()),
                }
            }
            for record in current {
                if !self.before.contains_key(&record.id) {
                    added.push(record.id.clone());
                }
            }
        }
        for id in changed.into_iter().chain(added) {
            self.workspace.dirty_ids.insert(id.clone());
            self.workspace.deleted_ids.remove(&id);
        }
        for id in removed {
            self.workspace.dirty_ids.remove(&id);
            self.workspace.deleted_ids.insert(id.clone());
            if self.workspace.selected_id.as_deref() == Some(id.as_str()) {
                self.workspace.selected_id = None;
            }
            self.workspace.critical_ready.remove(&id);
            self.workspace.roll_logs.remove(&id);
        }
    }
}

fn new_sheet_id() -> String {
    uuid::Uuid::new_v4().hyphenated().to_string()
}

fn sheet_not_found(id: &str) -> SheetLibraryError {
    SheetLibraryError::new(format!("Sheet '{id}' no longer exists."))
}

pub fn species_name(record: &SheetRecord) -> String {
    let chosen = record.state.chosen_pokemon.trim();
    if chosen.is_empty() {
        record.pokemon_name.clone()
    } else {
        chosen.to_owned()
    }
}

pub fn normalized_state(record: &SheetRecord) -> SheetState {
    let mut state = record.state.clone();
    if state.chosen_pokemon.trim().is_empty() {
        state.chosen_pokemon = record.pokemon_name.clone();
    }
    state
}

fn team_slot_for_record(record: &SheetRecord) -> TeamSlot {
    let state = normalized_state(record);
    let pokemon_name = species_name(record);
    TeamSlot {
        card_id: Some(record.id.clone()),
        pokemon_name: pokemon_name.clone(),
        nickname: if record.nickname.trim().is_empty() {
            pokemon_name
        } else {
            record.nickname.clone()
        },
        level: if state.level > 0.0 {
            SheetRules::format_level(state.level)
        } else {
            String::new()
        },
        rarity: if state.rarity.is_empty() {
            "normal".to_owned()
        } else {
            state.rarity.to_lowercase()
        },
        is_mega: false,
    }
}

fn export_file_stem(record: &SheetRecord) -> String {
    let source = if record.nickname.trim().is_empty() {
        species_name(record)
    } else {
        record.nickname.clone()
    };
    let cleaned: String = source
        .chars()
        .map(|character| {
            if character.is_control() || "<>:\"/\\|?*".contains(character) {
                '_'
            } else {
                character
            }
        })
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        "sheet".to_owned()
    } else {
        cleaned.to_owned()
    }
}

fn sheet_json_values(root: serde_json::Value) -> SheetLibraryResult<Vec<serde_json::Value>> {
    match root {
        serde_json::Value::Array(values) => Ok(values),
        serde_json::Value::Object(object) => {
            if let Some((_, value)) = object
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case("sheets"))
            {
                return value.as_array().cloned().ok_or_else(|| {
                    SheetLibraryError::new("The 'sheets' property must be an array.")
                });
            }
            Ok(vec![serde_json::Value::Object(object)])
        }
        _ => Err(SheetLibraryError::new(
            "Expected a sheet object, an array of sheets, or a sheets envelope.",
        )),
    }
}

fn looks_like_sheet_json(value: &serde_json::Value) -> bool {
    let serde_json::Value::Object(object) = value else {
        return false;
    };
    [
        "id",
        "nickname",
        "pokemonname",
        "state",
        "notes",
        "status",
        "folder",
        "play",
        "createdat",
        "updatedat",
    ]
    .iter()
    .any(|wanted| {
        object
            .keys()
            .any(|key| key.to_lowercase().as_str() == *wanted)
    })
}

fn has_damage_formula(formula: &str) -> bool {
    let formula = formula.trim();
    !formula.is_empty() && formula != "--"
}

fn has_damage_roll(move_data: &MoveData) -> bool {
    move_data.roll.as_deref().is_some_and(has_damage_formula)
}

fn describe_expression(result: &DiceExpressionResult) -> String {
    let dice = result
        .rolls
        .iter()
        .map(|roll| {
            format!(
                "{} ({})",
                roll.dice,
                roll.results
                    .iter()
                    .map(i32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
        .collect::<Vec<_>>()
        .join(" + ");
    if dice.is_empty() {
        format!(
            "{} — {}",
            format_float(result.final_value),
            result.expression
        )
    } else {
        format!(
            "{} — {}: {dice}",
            format_float(result.final_value),
            result.expression
        )
    }
}

fn format_float(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_owned()
    } else if value == f64::INFINITY {
        "Infinity".to_owned()
    } else if value == f64::NEG_INFINITY {
        "-Infinity".to_owned()
    } else {
        value.to_string()
    }
}

fn signed(value: i32) -> String {
    if value > 0 {
        format!("+{value}")
    } else {
        value.to_string()
    }
}

fn stat_label(stat: Stat) -> &'static str {
    match stat {
        Stat::SPATK => "SP.ATK",
        Stat::SPDEF => "SP.DEF",
        Stat::SPD => "SPEED",
        _ => stat.as_str(),
    }
}

fn names_or_none(names: &[String]) -> String {
    if names.is_empty() {
        "None".to_owned()
    } else {
        names.join(", ")
    }
}

fn folder_options(records: &[SheetRecord]) -> Vec<Option<String>> {
    let mut options = vec![None, Some(String::new())];
    options.extend(
        SheetFolders::all_records(records, &[])
            .into_iter()
            .map(Some),
    );
    options
}

fn folder_label(folder: &Option<String>) -> String {
    match folder {
        None => "All folders".to_owned(),
        Some(folder) if folder.is_empty() => "No folder".to_owned(),
        Some(folder) => folder.clone(),
    }
}

#[derive(Clone, Debug)]
pub struct SheetListItem {
    pub record: SheetRecord,
    pub search_index: String,
    pub issues: SheetIssues,
    pub species_name: String,
    pub types: Vec<String>,
}

impl SheetListItem {
    pub fn new(record: SheetRecord, data: &GameData) -> Self {
        let state = normalized_state(&record);
        let species = data.find_pokemon(&species_name(&record));
        let search_index = SheetSearch::build_index(&record, species);
        let issues = SheetValidation::check(&state, data);
        let species_name = species
            .map(PokemonSpecies::display_name)
            .unwrap_or_else(|| species_name(&record));
        let types = species
            .map(|species| species.pokemon_types.clone())
            .unwrap_or_default();
        Self {
            record,
            search_index,
            issues,
            species_name,
            types,
        }
    }

    pub fn id(&self) -> &str {
        &self.record.id
    }

    pub fn nickname(&self) -> &str {
        if self.record.nickname.trim().is_empty() {
            "(no nickname)"
        } else {
            &self.record.nickname
        }
    }

    pub fn subtitle(&self) -> String {
        format!(
            "{} · Lv. {} · {}",
            self.species_name,
            if self.record.state.level > 0.0 {
                SheetRules::format_level(self.record.state.level)
            } else {
                "—".to_owned()
            },
            if self.types.is_empty() {
                "Unknown types".to_owned()
            } else {
                self.types.join(" / ")
            }
        )
    }

    pub fn has_issues(&self) -> bool {
        self.issues.has_issues()
    }
}

#[derive(Clone, Debug)]
struct SheetDetail {
    record: SheetRecord,
    state: SheetState,
    species: Option<PokemonSpecies>,
    snapshot: Option<SheetSnapshot>,
    play: SheetPlayState,
    final_stats: BTreeMap<String, i32>,
    buffs: BTreeMap<String, i32>,
    current_stats: BTreeMap<String, i32>,
    moves: Vec<MoveData>,
    hp: Option<HpStatus>,
    sheet_max_hp: i32,
    damage_taken: Vec<(String, f64)>,
    issues: SheetIssues,
    missing: Vec<String>,
    critical_ready: BTreeSet<String>,
}

impl SheetDetail {
    fn load(workspace: &SheetLibraryWorkspace, id: &str) -> Option<Self> {
        let record = workspace.record(id)?.clone();
        let state = normalized_state(&record);
        let species = workspace.data.find_pokemon(&species_name(&record)).cloned();
        let snapshot = species.as_ref().map(|species| {
            SheetSnapshot::create(
                &state,
                species,
                &workspace.data,
                record.notes.clone(),
                record.nickname.clone(),
            )
        });
        let final_stats = snapshot
            .as_ref()
            .map(|snapshot| snapshot.final_stats.clone())
            .unwrap_or_default();
        let buffs = snapshot
            .as_ref()
            .map(|snapshot| snapshot.buffs.clone())
            .unwrap_or_default();
        let play = record.play.clone().unwrap_or_default();
        let sheet_max_hp = snapshot.as_ref().map_or(0, SheetSnapshot::hit_points);
        let hp = snapshot.as_ref().map(|_| play.hp_status(sheet_max_hp));
        let current_stats = workspace.current_stats(id).unwrap_or_default();
        let moves = workspace.sheet_moves(id).unwrap_or_default();
        let damage_taken = species
            .as_ref()
            .map(|species| {
                workspace
                    .data
                    .type_chart
                    .damage_taken(&species.pokemon_types)
                    .into_iter()
                    .filter(|(_, multiplier)| (*multiplier - 1.0).abs() > f64::EPSILON)
                    .collect()
            })
            .unwrap_or_default();
        let issues = SheetValidation::check(&state, &workspace.data);
        let missing = SheetRules::missing_requirements(&state);
        let critical_ready = workspace
            .critical_ready
            .get(id)
            .cloned()
            .unwrap_or_default();
        Some(Self {
            record,
            state,
            species,
            snapshot,
            play,
            final_stats,
            buffs,
            current_stats,
            moves,
            hp,
            sheet_max_hp,
            damage_taken,
            issues,
            missing,
            critical_ready,
        })
    }

    fn nature(&self) -> String {
        let nature = SheetRules::nature_name(&self.state.buffed_stat, &self.state.lowered_stat);
        if nature.is_empty() {
            "No nature".to_owned()
        } else {
            nature
        }
    }
}

fn workspace_persistence_status(workspace: &SheetLibraryWorkspace) -> String {
    if workspace.is_dirty() {
        format!(
            "Workspace changes waiting for shell flush: {} dirty, {} deleted",
            workspace.dirty_ids().len(),
            workspace.deleted_ids().len()
        )
    } else {
        "No dirty workspace records; list/play edits are flushed automatically by the shell"
            .to_owned()
    }
}

/// Saved-sheet list and in-play page.  `new()` owns an independent workspace;
/// the application shell should use `with_workspace` for both sheet pages.
pub struct SheetsPage {
    workspace: SharedSheetLibraryWorkspace,
    image_resolver: Option<Arc<ImageResolver>>,
    image_cache: ImageTextureCache,
    filter_text: String,
    folder_filter: Option<String>,
    only_issues: bool,
    sort_key: SheetSortKey,
    sort_descending: bool,
    hp_amount: i32,
    custom: CustomRollRequest,
    selected_team_id: Option<String>,
    selected_team_slot: usize,
    status: Option<String>,
    status_is_error: bool,
    delete_confirmation: Option<String>,
}

impl Default for SheetsPage {
    fn default() -> Self {
        Self::new()
    }
}

impl SheetsPage {
    pub fn new() -> Self {
        Self::with_workspace(SheetLibraryWorkspace::new_shared())
    }

    pub fn with_workspace(workspace: SharedSheetLibraryWorkspace) -> Self {
        Self {
            workspace,
            image_resolver: None,
            image_cache: ImageTextureCache::new(),
            filter_text: String::new(),
            folder_filter: None,
            only_issues: false,
            sort_key: SheetSortKey::default(),
            sort_descending: false,
            hp_amount: 10,
            custom: CustomRollRequest::default(),
            selected_team_id: None,
            selected_team_slot: 0,
            status: None,
            status_is_error: false,
            delete_confirmation: None,
        }
    }

    pub fn with_shared_workspace(workspace: SharedSheetLibraryWorkspace) -> Self {
        Self::with_workspace(workspace)
    }

    pub fn workspace(&self) -> SharedSheetLibraryWorkspace {
        Rc::clone(&self.workspace)
    }

    pub fn sheet_library_workspace(&self) -> SharedSheetLibraryWorkspace {
        self.workspace()
    }

    pub fn read_workspace<R>(&self, read: impl FnOnce(&SheetLibraryWorkspace) -> R) -> R {
        read(&self.workspace.borrow())
    }

    pub fn write_workspace<R>(&self, write: impl FnOnce(&mut SheetLibraryWorkspace) -> R) -> R {
        write(&mut self.workspace.borrow_mut())
    }

    pub fn set_records(&mut self, records: Vec<SheetRecord>) {
        self.workspace.borrow_mut().set_records(records);
    }

    pub fn records(&self) -> Vec<SheetRecord> {
        self.workspace.borrow().records().to_vec()
    }

    pub fn update_records<R>(&self, update: impl FnOnce(&mut Vec<SheetRecord>) -> R) -> R {
        let mut workspace = self.workspace.borrow_mut();
        let mut records = workspace.records_mut();
        update(&mut records)
    }

    pub fn set_data(&mut self, data: GameData) {
        self.workspace.borrow_mut().set_data(data);
        self.image_cache.clear();
    }

    pub fn set_image_base_url(&mut self, url: impl Into<String>) {
        self.workspace.borrow_mut().set_image_base_url(url);
    }

    pub fn set_teams(&mut self, teams: Vec<TeamRecord>) {
        self.workspace.borrow_mut().set_teams(teams);
    }

    pub fn set_selected_id(&mut self, id: Option<String>) -> bool {
        self.workspace.borrow_mut().set_selected_id(id)
    }

    pub fn set_selection(&mut self, id: Option<&str>) -> bool {
        self.workspace.borrow_mut().set_selection(id)
    }

    pub fn selected_id(&self) -> Option<String> {
        self.workspace.borrow().selected_id().map(str::to_owned)
    }

    pub fn selected_record(&self) -> Option<SheetRecord> {
        self.workspace.borrow().selected_record().cloned()
    }

    pub fn set_image_resolver(&mut self, resolver: ImageResolver) {
        self.set_shared_image_resolver(Arc::new(resolver));
    }

    /// Share the application's resolver identity and path cache with the list.
    pub fn set_shared_image_resolver(&mut self, resolver: Arc<ImageResolver>) {
        self.image_resolver = Some(resolver);
        self.image_cache.clear();
    }

    pub fn set_image_resolver_ref(&mut self, resolver: &ImageResolver) {
        self.set_image_resolver(ImageResolver::new(resolver.images_dir()));
    }

    pub fn shared_image_resolver(&self) -> Option<Arc<ImageResolver>> {
        self.image_resolver.as_ref().map(Arc::clone)
    }

    pub fn clear_image_resolver(&mut self) {
        self.image_resolver = None;
        self.image_cache.clear();
    }

    pub fn image_cache(&self) -> &ImageTextureCache {
        &self.image_cache
    }

    pub fn image_cache_mut(&mut self) -> &mut ImageTextureCache {
        &mut self.image_cache
    }

    pub fn clear_sprite_textures(&mut self) {
        self.image_cache.clear();
    }

    pub fn set_filter_text(&mut self, filter: impl Into<String>) {
        self.filter_text = filter.into();
    }

    pub fn set_folder_filter(&mut self, folder: Option<String>) {
        self.folder_filter = folder.map(|folder| SheetFolders::normalize(&folder));
    }

    pub fn folder_filter(&self) -> Option<&str> {
        self.folder_filter.as_deref()
    }

    pub fn filter_text(&self) -> &str {
        &self.filter_text
    }

    pub fn set_only_issues(&mut self, only_issues: bool) {
        self.only_issues = only_issues;
    }

    pub fn set_sorting(&mut self, key: SheetSortKey, descending: bool) {
        self.sort_key = key;
        self.sort_descending = descending;
    }

    pub fn sort_key(&self) -> SheetSortKey {
        self.sort_key
    }

    pub fn sort_descending(&self) -> bool {
        self.sort_descending
    }

    pub fn sort_by(&mut self, key: SheetSortKey) {
        if self.sort_key == key {
            self.sort_descending = !self.sort_descending;
        } else {
            self.sort_key = key;
            self.sort_descending = SheetSorting::default_descending(key);
        }
    }

    pub fn clear_filters(&mut self) {
        self.filter_text.clear();
        self.folder_filter = None;
        self.only_issues = false;
    }

    pub fn filtered_sheets(&self) -> Vec<SheetListItem> {
        let workspace = self.workspace.borrow();
        let terms = SheetSearch::terms(&self.filter_text);
        let records: Vec<SheetRecord> = workspace
            .records()
            .iter()
            .filter(|record| {
                if self.only_issues
                    && !SheetValidation::check(&normalized_state(record), &workspace.data)
                        .has_issues()
                {
                    return false;
                }
                if let Some(folder) = &self.folder_filter
                    && !SheetFolders::is_inside(&SheetFolders::normalize(&record.folder), folder)
                {
                    return false;
                }
                let species = workspace.data.find_pokemon(&species_name(record));
                let index = SheetSearch::build_index(record, species);
                SheetSearch::matches_terms(&index, &terms)
            })
            .cloned()
            .collect();
        SheetSorting::sort(&records, self.sort_key, self.sort_descending)
            .into_iter()
            .map(|record| SheetListItem::new(record, &workspace.data))
            .collect()
    }

    pub fn issue_count(&self) -> usize {
        let workspace = self.workspace.borrow();
        workspace
            .records()
            .iter()
            .filter(|record| {
                SheetValidation::check(&normalized_state(record), &workspace.data).has_issues()
            })
            .count()
    }

    pub fn import_json(&mut self, json: &str) -> SheetLibraryResult<SheetImportReport> {
        let folder = self.folder_filter.clone();
        let result = self
            .workspace
            .borrow_mut()
            .import_json_in_folder(json, folder.as_deref());
        self.report_import(result)
    }

    pub fn import_markdown(&mut self, markdown: &str) -> SheetLibraryResult<SheetImportReport> {
        let folder = self.folder_filter.clone();
        let result = self.workspace.borrow_mut().import_markdown_in_folder(
            markdown,
            None,
            folder.as_deref(),
        );
        self.report_import(result)
    }

    fn report_import(
        &mut self,
        result: SheetLibraryResult<SheetImportReport>,
    ) -> SheetLibraryResult<SheetImportReport> {
        match &result {
            Ok(report) => self.set_status(
                format!(
                    "Imported {} sheet(s) into the workspace; the shell handles persistence automatically.{}",
                    report.len(),
                    if report.warnings.is_empty() {
                        String::new()
                    } else {
                        format!(" Warnings: {}", report.warnings.join(" | "))
                    }
                ),
                false,
            ),
            Err(error) => self.set_status(format!("Import failed: {error}"), true),
        }
        result
    }

    pub fn export_selected(
        &self,
        format: SheetExportFormat,
    ) -> SheetLibraryResult<SheetExportAsset> {
        let id = self
            .selected_id()
            .ok_or_else(|| SheetLibraryError::new("Select a sheet before exporting."))?;
        self.workspace.borrow().export_asset(&id, format)
    }

    pub fn duplicate_selected(&mut self) -> SheetLibraryResult<SheetRecord> {
        let id = self
            .selected_id()
            .ok_or_else(|| SheetLibraryError::new("Select a sheet before duplicating it."))?;
        let result = self.workspace.borrow_mut().duplicate_record(&id);
        if let Ok(copy) = &result {
            self.set_status(
                format!(
                    "\"{}\" was duplicated in the workspace; the shell handles persistence automatically.",
                    copy.nickname
                ),
                false,
            );
        }
        result
    }

    pub fn delete_selected(&mut self) -> SheetLibraryResult<SheetRecord> {
        let id = self
            .selected_id()
            .ok_or_else(|| SheetLibraryError::new("Select a sheet before deleting it."))?;
        let result = self
            .workspace
            .borrow_mut()
            .delete_record(&id)
            .ok_or_else(|| sheet_not_found(&id));
        if result.is_ok() {
            self.set_status(
                "Sheet removed from the workspace; the shell handles deletion automatically.",
                false,
            );
        }
        result
    }

    pub fn request_new_sheet(&self) {
        let folder = self.folder_filter.clone().unwrap_or_default();
        self.workspace.borrow_mut().request_new_sheet(folder);
    }

    pub fn request_edit_selected(&self) -> bool {
        let Some(id) = self.selected_id() else {
            return false;
        };
        self.workspace.borrow_mut().request_edit(&id)
    }

    pub fn request_add_to_team(
        &self,
        team_id: &str,
        slot_index: usize,
    ) -> SheetLibraryResult<AddToTeamRequest> {
        let id = self
            .selected_id()
            .ok_or_else(|| SheetLibraryError::new("Select a sheet before adding it to a team."))?;
        self.workspace
            .borrow_mut()
            .request_add_to_team(&id, team_id, slot_index)
    }

    pub fn take_request(&self) -> Option<SheetLibraryRequest> {
        self.workspace.borrow_mut().take_request()
    }

    pub fn take_navigation_request(&self) -> Option<SheetNavigationRequest> {
        self.workspace.borrow_mut().take_navigation_request()
    }

    pub fn take_new_sheet_request(&self) -> Option<NewSheetRequest> {
        self.workspace.borrow_mut().take_new_sheet_request()
    }

    pub fn take_edit_request(&self) -> Option<EditSheetRequest> {
        self.workspace.borrow_mut().take_edit_request()
    }

    pub fn take_open_sheet_request(&self) -> Option<OpenSheetRequest> {
        self.workspace.borrow_mut().take_open_sheet_request()
    }

    pub fn take_open_sheet_id(&self) -> Option<String> {
        self.take_open_sheet_request()
            .map(|request| request.sheet_id)
    }

    pub fn take_open_database_request(&self) -> bool {
        self.workspace.borrow_mut().take_open_database_request()
    }

    pub fn take_add_to_team_request(&self) -> Option<AddToTeamRequest> {
        self.workspace.borrow_mut().take_add_to_team_request()
    }

    pub fn is_dirty(&self) -> bool {
        self.workspace.borrow().is_dirty()
    }

    pub fn dirty_ids(&self) -> BTreeSet<String> {
        self.workspace.borrow().dirty_ids().clone()
    }

    pub fn deleted_ids(&self) -> BTreeSet<String> {
        self.workspace.borrow().deleted_ids().clone()
    }

    /// Acknowledge one successful store save without clearing any other ID.
    pub fn mark_saved(&self, id: &str) {
        self.workspace.borrow_mut().mark_saved(id);
    }

    /// Acknowledge one successful store deletion without clearing other IDs.
    pub fn mark_deleted_saved(&self, id: &str) {
        self.workspace.borrow_mut().mark_deleted_saved(id);
    }

    /// Clear all tracking only after a complete successful persistence flush.
    pub fn mark_clean(&self) {
        self.workspace.borrow_mut().mark_clean();
    }

    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    fn set_status(&mut self, message: impl Into<String>, is_error: bool) {
        self.status = Some(message.into());
        self.status_is_error = is_error;
    }

    fn report<T>(
        &mut self,
        result: SheetLibraryResult<T>,
        success: impl FnOnce(&T) -> String,
    ) -> Option<T> {
        match result {
            Ok(value) => {
                self.set_status(success(&value), false);
                Some(value)
            }
            Err(error) => {
                self.set_status(error.to_string(), true);
                None
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let mut cache = std::mem::take(&mut self.image_cache);
        self.ui_with_image_cache(ui, &mut cache);
        self.image_cache = cache;
    }

    /// Integration point for the shell-owned `StudioApp::image_cache`.
    pub fn ui_with_image_cache(&mut self, ui: &mut Ui, cache: &mut ImageTextureCache) {
        self.show_page_status(ui);
        let body_top = ui.cursor().min.y;
        let body_height =
            inner_scroll_max_height(ui, SHEETS_PAGE_HEIGHT_RESERVE, SHEETS_PAGE_MIN_BODY_HEIGHT);
        if ui.available_width() < 780.0 {
            // Keep both the list and the selected sheet visible on narrow
            // windows, then give the detail pane whatever height remains.
            let library_height = (body_height * 0.42).max(SHEETS_LIBRARY_MIN_HEIGHT);
            self.show_library(ui, cache, library_height);
            ui.separator();
            let used_height = ui.cursor().min.y - body_top;
            let detail_height = (body_height - used_height).max(SHEETS_DETAIL_MIN_HEIGHT);
            self.show_selected(ui, cache, detail_height);
        } else {
            ui.horizontal(|ui| {
                let left_size = egui::vec2(290.0, body_height);
                ui.allocate_ui_with_layout(
                    left_size,
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| self.show_library(ui, cache, body_height),
                );
                ui.separator();
                let right_size = egui::vec2(ui.available_width(), body_height);
                ui.allocate_ui_with_layout(
                    right_size,
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| self.show_selected(ui, cache, body_height),
                );
            });
        }
        self.show_delete_confirmation(ui);
    }

    fn show_page_status(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Sheets").heading().strong());
            if ui
                .small_button("🗂 Database")
                .on_hover_text("Request the shared sheet database tab")
                .clicked()
            {
                self.workspace.borrow_mut().request_open_database();
            }
            let workspace = self.workspace.borrow();
            let tracking = workspace_persistence_status(&workspace);
            ui.label(egui::RichText::new(tracking).small().weak());
        });
        if let Some(status) = self.status.clone() {
            let colors = context_palette(ui.ctx());
            ui.label(
                egui::RichText::new(status)
                    .small()
                    .color(if self.status_is_error {
                        colors.error
                    } else {
                        colors.muted
                    }),
            );
        }
        ui.add_space(SPACING_SM);
    }

    fn show_library(&mut self, ui: &mut Ui, cache: &mut ImageTextureCache, height: f32) {
        let panel_top = ui.cursor().min.y;
        let items = self.filtered_sheets();
        let records = self.records();
        let selected_id = self.selected_id();
        let issue_count = self.issue_count();
        ui.horizontal_wrapped(|ui| {
            if ui.button("+ New sheet").clicked() {
                self.request_new_sheet();
                self.set_status(
                    "New-sheet request queued for the editor; no file was created.",
                    false,
                );
            }
            if ui
                .button("Import…")
                .on_hover_text("Import JSON or Markdown into the unsaved workspace")
                .clicked()
            {
                self.import_files_dialog();
            }
        });
        ui.add(
            egui::TextEdit::singleline(&mut self.filter_text)
                .hint_text("Search name, type, move, ability, notes…")
                .desired_width(f32::INFINITY),
        );
        ui.horizontal_wrapped(|ui| {
            let mut folder = self.folder_filter.clone();
            egui::ComboBox::from_id_salt("sheet_list_folder_filter")
                .selected_text(folder_label(&folder))
                .show_ui(ui, |ui| {
                    for option in folder_options(&records) {
                        ui.selectable_value(&mut folder, option.clone(), folder_label(&option));
                    }
                });
            if folder != self.folder_filter {
                self.folder_filter = folder;
            }
            let mut only_issues = self.only_issues;
            if ui
                .checkbox(
                    &mut only_issues,
                    format!("⚠ Needs attention ({issue_count})"),
                )
                .changed()
            {
                self.only_issues = only_issues;
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Sort by");
            let mut key = self.sort_key;
            let label = SheetSorting::options()
                .iter()
                .find(|(candidate, _)| *candidate == key)
                .map(|(_, label)| *label)
                .unwrap_or("Nickname");
            egui::ComboBox::from_id_salt("sheet_list_sort")
                .selected_text(label)
                .show_ui(ui, |ui| {
                    for (candidate, label) in SheetSorting::options() {
                        ui.selectable_value(&mut key, *candidate, *label);
                    }
                });
            if key != self.sort_key {
                self.sort_key = key;
                self.sort_descending = SheetSorting::default_descending(key);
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
            if ui.small_button("Clear filters").clicked() {
                self.clear_filters();
            }
        });
        ui.add_space(4.0);
        let toolbar_height = ui.cursor().min.y - panel_top;
        let list_height =
            (height - toolbar_height - SHEETS_LIST_FOOTER_RESERVE).max(SHEETS_LIST_MIN_HEIGHT);
        let mut selection = None;
        egui::ScrollArea::vertical()
            .id_salt("saved_sheet_library_scroll")
            .max_height(list_height)
            // Keep the scroll region itself at the allocated height even when
            // only a few rows are present, so the panel uses the window.
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if items.is_empty() {
                    ui.label(
                        egui::RichText::new(if records.is_empty() {
                            "No saved sheets in this workspace."
                        } else {
                            "No sheet matches the filters."
                        })
                        .weak(),
                    );
                }
                for item in &items {
                    let active = selected_id.as_deref() == Some(item.id());
                    let response =
                        sheet_list_row(ui, cache, self.image_resolver.as_deref(), item, active);
                    if response.clicked() {
                        selection = Some(item.id().to_owned());
                    }
                }
            });
        if let Some(id) = selection {
            self.workspace.borrow_mut().select_record(&id);
        }
        ui.label(
            egui::RichText::new(format!(
                "{} of {} saved sheet(s)",
                items.len(),
                records.len()
            ))
            .small()
            .weak(),
        );
    }
}

impl SheetsPage {
    fn show_selected(&mut self, ui: &mut Ui, cache: &mut ImageTextureCache, height: f32) {
        let selected_id = self.selected_id();
        let detail = selected_id
            .as_deref()
            .and_then(|id| self.read_workspace(|workspace| SheetDetail::load(workspace, id)));
        let Some(detail) = detail else {
            egui::ScrollArea::vertical()
                .id_salt("selected_sheet_empty_scroll")
                .max_height(height)
                // As in the populated detail branch, retain the allocated
                // height even though this small card needs much less. A plain
                // allocate_ui_with_layout would propagate only the card height
                // and leave the rest of the window unused.
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    card(ui, |ui| {
                        ui.label(egui::RichText::new("Pokémon sheets").heading().strong());
                        ui.add_space(SPACING_SM);
                        ui.add(egui::Label::new(
                            "Pick a saved sheet to track HP, injuries, stats, moves, skills, and rolls. Create and change sheet identity in the Sheet Editor. List/play changes are handed to the shell's automatic persistence flush.",
                        ).wrap());
                        ui.add_space(SPACING_SM);
                        if ui.button("+ Create a new sheet").clicked() {
                            self.request_new_sheet();
                            self.set_status(
                                "New-sheet request queued for the editor; no file was created.",
                                false,
                            );
                        }
                    });
                });
            return;
        };
        let id = detail.record.id.clone();
        egui::ScrollArea::vertical()
            .id_salt("selected_sheet_play_scroll")
            .max_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut export = None;
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(if detail.record.nickname.trim().is_empty() {
                            detail.species.as_ref().map(PokemonSpecies::display_name).unwrap_or_else(|| species_name(&detail.record))
                        } else {
                            detail.record.nickname.clone()
                        })
                        .size(20.0)
                        .strong(),
                    );
                    ui.label(egui::RichText::new(species_name(&detail.record)).weak());
                    if ui.button("✏ Edit").clicked()
                        && self.workspace.borrow_mut().request_edit(&id) {
                            self.set_status("Edit request queued with a sheet snapshot; the editor has not saved anything.", false);
                        }
                    if ui.button("Duplicate").clicked() {
                        let result = self.workspace.borrow_mut().duplicate_record(&id);
                        self.report(result, |copy| format!("\"{}\" duplicated in the workspace; the shell handles persistence automatically.", copy.nickname));
                    }
                    if ui.button("Delete…").clicked() {
                        self.delete_confirmation = Some(id.clone());
                    }
                    ui.menu_button("Export ▾", |ui| {
                        if ui.button("Copy Markdown").clicked() {
                            let result = self.workspace.borrow().export_markdown(&id);
                            match result {
                                Ok(markdown) => {
                                    copy_text(ui.ctx(), markdown);
                                    self.set_status("Markdown copied to the clipboard; no file was written.", false);
                                }
                                Err(error) => self.set_status(error.to_string(), true),
                            }
                        }
                        for (label, format) in [
                            ("Export Markdown…", SheetExportFormat::Markdown),
                            ("Export HTML…", SheetExportFormat::Html),
                            ("Export sheet JSON…", SheetExportFormat::Json),
                        ] {
                            if ui.button(label).clicked() {
                                export = Some(format);
                            }
                        }
                    });
                });
                if let Some(format) = export {
                    self.export_file_dialog(format);
                }

                if detail.species.is_none() {
                    card(ui, |ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "\"{}\" is not in the Pokédex. Edit the sheet to pick a known Pokémon; play stats and formatted exports are unavailable.",
                                species_name(&detail.record)
                            ))
                            .color(context_palette(ui.ctx()).error),
                        );
                    });
                }
                if !detail.missing.is_empty() {
                    card(ui, |ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "This sheet is not finished: {}. Edit it to complete required values; JSON export remains available.",
                                detail.missing.join(" · ")
                            ))
                            .color(context_palette(ui.ctx()).warning)
                            .small(),
                        );
                    });
                }
                if !detail.issues.errors.is_empty() {
                    card(ui, |ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "⚠ Sheet validation:\n• {}",
                                detail.issues.errors.join("\n• ")
                            ))
                            .color(context_palette(ui.ctx()).error)
                            .small(),
                        );
                    });
                }

                self.show_identity(ui, cache, &detail);
                self.show_hp(ui, &detail);
                self.show_stats(ui, &detail);
                self.show_moves(ui, &detail);
                self.show_custom_roll(ui, &detail);
                self.show_abilities_skills_capabilities(ui, &detail);
                self.show_other_notes(ui, &detail);
                self.show_roll_log_and_team(ui, &detail);
            });
    }

    fn show_identity(&mut self, ui: &mut Ui, cache: &mut ImageTextureCache, detail: &SheetDetail) {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                show_sheet_sprite(
                    ui,
                    cache,
                    self.image_resolver.as_deref(),
                    &species_name(&detail.record),
                    112.0,
                );
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    if let Some(species) = &detail.species {
                        type_badges(ui, &species.pokemon_types);
                    } else {
                        ui.label(egui::RichText::new("Unknown species").weak());
                    }
                    ui.horizontal_wrapped(|ui| {
                        for text in [
                            format!(
                                "Lv. {}",
                                if detail.state.level > 0.0 {
                                    SheetRules::format_level(detail.state.level)
                                } else {
                                    "—".to_owned()
                                }
                            ),
                            format!(
                                "XP {} / {}",
                                detail.state.experience,
                                SheetRules::MAX_EXPERIENCE
                            ),
                            format!(
                                "Loyalty {} / {}",
                                detail.state.loyalty,
                                SheetRules::MAX_LOYALTY
                            ),
                            format!(
                                "Rarity {} {}",
                                SheetRules::tier_symbol(Some(&detail.state.rarity)),
                                detail.state.rarity
                            ),
                            format!(
                                "Card {} {}",
                                SheetRules::tier_symbol(Some(&detail.state.card)),
                                detail.state.card
                            ),
                            format!(
                                "{} {}",
                                SheetRules::gender_symbol(Some(&detail.state.gender)),
                                detail.state.gender
                            ),
                            detail.nature(),
                        ] {
                            ui.label(egui::RichText::new(text).small().strong());
                        }
                    });
                    if let Some(species) = &detail.species {
                        ui.label(
                            egui::RichText::new(format!(
                                "Size: {} · {}",
                                species.height.as_deref().unwrap_or("—"),
                                species.weight.as_deref().unwrap_or("—")
                            ))
                            .small()
                            .weak(),
                        );
                    }
                });
            });
            if !detail.damage_taken.is_empty() {
                ui.add_space(SPACING_SM);
                ui.label(egui::RichText::new("Damage taken").strong())
                    .on_hover_text("Attacking-type multipliers against this Pokémon's types; neutral ×1 types are omitted");
                let mut groups: Vec<(f64, Vec<String>)> = Vec::new();
                for (name, multiplier) in &detail.damage_taken {
                    if let Some((_, names)) = groups
                        .iter_mut()
                        .find(|(value, _)| (*value - *multiplier).abs() < f64::EPSILON)
                    {
                        names.push(name.clone());
                    } else {
                        groups.push((*multiplier, vec![name.clone()]));
                    }
                }
                for (multiplier, names) in groups {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(format!("×{} · ", TypeChart::format(multiplier)))
                                .strong(),
                        );
                        type_badges(ui, &names);
                        ui.label(
                            egui::RichText::new(TypeChart::describe(multiplier))
                                .small()
                                .weak(),
                        );
                    });
                }
            }
        });
        ui.add_space(SPACING_SM);
    }

    fn show_hp(&mut self, ui: &mut Ui, detail: &SheetDetail) {
        #[derive(Clone, Copy)]
        enum HpAction {
            Damage,
            Heal,
            Tick,
            HealTick,
            HealHalf,
            RaiseMax,
            LowerMax,
            ResetMax,
            ResetTemp,
            Rest,
            AddInjury,
            RemoveInjury,
        }

        card(ui, |ui| {
            ui.label(egui::RichText::new("Hit points").size(17.0).strong());
            if let Some(hp) = detail.hp {
                let ratio = if hp.max_hp <= 0 {
                    0.0
                } else {
                    (hp.current_hp as f32 / hp.max_hp as f32).clamp(0.0, 1.0)
                };
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::ProgressBar::new(ratio)
                            .desired_width(180.0)
                            .text(format!("{} / {} HP", hp.current_hp, hp.max_hp)),
                    );
                    if hp.is_fainted() {
                        ui.label(
                            egui::RichText::new("Fainted")
                                .color(context_palette(ui.ctx()).error)
                                .strong(),
                        );
                    }
                });
                let max_info = format!(
                    "Max HP {}{}{}",
                    detail.sheet_max_hp,
                    if detail.play.max_hp_modifier != 0 {
                        format!(" {} temp", signed(detail.play.max_hp_modifier))
                    } else {
                        String::new()
                    },
                    if hp.injury_reduction() > 0 {
                        format!(" − {} ({} injuries)", hp.injury_reduction(), hp.injuries)
                    } else {
                        String::new()
                    }
                );
                ui.label(
                    egui::RichText::new(format!("{max_info} = {} after injuries", hp.max_hp))
                        .small()
                        .weak(),
                );
                ui.label(
                    egui::RichText::new(if hp.base_max_hp > 0 {
                        format!("Next injury at {} HP or less", hp.next_injury_at())
                    } else {
                        "No injury threshold available".to_owned()
                    })
                    .small()
                    .weak(),
                );
            } else {
                ui.label("HP rules require a known Pokémon species.");
            }

            let amount = self.hp_amount;
            let mut action = None;
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::DragValue::new(&mut self.hp_amount)
                        .range(0..=999)
                        .prefix("HP "),
                );
                if ui.button("− Damage").clicked() {
                    action = Some(HpAction::Damage);
                }
                if ui
                    .button(format!(
                        "− Tick ({})",
                        detail.hp.map_or(1, |hp| (hp.base_max_hp / 10).max(1))
                    ))
                    .clicked()
                {
                    action = Some(HpAction::Tick);
                }
                if ui.button("+ Heal").clicked() {
                    action = Some(HpAction::Heal);
                }
                if ui
                    .button(format!(
                        "+ Tick ({})",
                        detail.hp.map_or(1, |hp| (hp.base_max_hp / 10).max(1))
                    ))
                    .clicked()
                {
                    action = Some(HpAction::HealTick);
                }
                if ui
                    .button(format!(
                        "+ 50% ({})",
                        detail.hp.map_or(1, |hp| (hp.base_max_hp / 2).max(1))
                    ))
                    .clicked()
                {
                    action = Some(HpAction::HealHalf);
                }
                if ui
                    .button("+ Max HP")
                    .on_hover_text("Temporary max HP bonus; the same HP are gained")
                    .clicked()
                {
                    action = Some(HpAction::RaiseMax);
                }
                if ui
                    .button("− Max HP")
                    .on_hover_text("Temporary max HP malus; current HP is capped")
                    .clicked()
                {
                    action = Some(HpAction::LowerMax);
                }
                if detail.play.max_hp_modifier != 0 && ui.small_button("✕ temp max").clicked() {
                    action = Some(HpAction::ResetMax);
                }
                let has_temp = detail.play.max_hp_modifier != 0
                    || !detail.play.stat_modifiers.is_empty()
                    || !detail.play.combat_stages.is_empty()
                    || !detail.play.skill_modifiers.is_empty();
                if has_temp && ui.button("Reset temp stats").clicked() {
                    action = Some(HpAction::ResetTemp);
                }
                if ui
                    .button("Rest")
                    .on_hover_text(
                        "Restore HP and clear temporary effects; keep injuries and notes",
                    )
                    .clicked()
                {
                    action = Some(HpAction::Rest);
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(format!("Injuries: {}", detail.play.injuries)).strong());
                if ui.small_button("− injury").clicked() { action = Some(HpAction::RemoveInjury); }
                if ui.small_button("+ injury").on_hover_text("Add an injury from another source").clicked() { action = Some(HpAction::AddInjury); }
                ui.label(
                    egui::RichText::new("Damage: 1 injury per 25% marker passed; a hit over 50% adds 1; each injury reduces max HP by 1/10; healing does not remove injuries")
                        .small()
                        .weak(),
                );
            });

            let id = detail.record.id.as_str();
            let result = match action {
                Some(HpAction::Damage) => Some(self.workspace.borrow_mut().damage(id, amount).map(
                    |transition| {
                        format!(
                            "Damage applied: {}/{} HP",
                            transition.after.current_hp, transition.after.max_hp
                        )
                    },
                )),
                Some(HpAction::Heal) => Some(self.workspace.borrow_mut().heal(id, amount).map(
                    |transition| {
                        format!(
                            "Healing applied: {}/{} HP",
                            transition.after.current_hp, transition.after.max_hp
                        )
                    },
                )),
                Some(HpAction::Tick) => {
                    Some(self.workspace.borrow_mut().take_tick(id).map(|transition| {
                        format!(
                            "Tick applied: {}/{} HP",
                            transition.after.current_hp, transition.after.max_hp
                        )
                    }))
                }
                Some(HpAction::HealTick) => {
                    Some(self.workspace.borrow_mut().heal_tick(id).map(|transition| {
                        format!(
                            "Tick healing applied: {}/{} HP",
                            transition.after.current_hp, transition.after.max_hp
                        )
                    }))
                }
                Some(HpAction::HealHalf) => {
                    Some(self.workspace.borrow_mut().heal_half(id).map(|transition| {
                        format!(
                            "Half healing applied: {}/{} HP",
                            transition.after.current_hp, transition.after.max_hp
                        )
                    }))
                }
                Some(HpAction::RaiseMax) => Some(
                    self.workspace
                        .borrow_mut()
                        .change_temp_max_hp(id, amount.max(0))
                        .map(|transition| {
                            format!("Temporary max HP is now {}", transition.after.base_max_hp)
                        }),
                ),
                Some(HpAction::LowerMax) => Some(
                    self.workspace
                        .borrow_mut()
                        .change_temp_max_hp(id, -amount.max(0))
                        .map(|transition| {
                            format!("Temporary max HP is now {}", transition.after.base_max_hp)
                        }),
                ),
                Some(HpAction::ResetMax) => Some(
                    self.workspace
                        .borrow_mut()
                        .reset_temp_max_hp(id)
                        .map(|transition| {
                            format!("Temporary max HP reset to {}", transition.after.base_max_hp)
                        }),
                ),
                Some(HpAction::ResetTemp) => Some(
                    self.workspace
                        .borrow_mut()
                        .reset_temp_stats(id)
                        .map(|()| "Temporary stat, skill, and max-HP changes removed".to_owned()),
                ),
                Some(HpAction::Rest) => Some(self.workspace.borrow_mut().rest(id).map(|hp| {
                    format!(
                        "Rested at {}/{} HP; injuries and notes kept",
                        hp.current_hp, hp.max_hp
                    )
                })),
                Some(HpAction::AddInjury) => Some(
                    self.workspace
                        .borrow_mut()
                        .add_injury(id)
                        .map(|transition| format!("Injuries: {}", transition.after.injuries)),
                ),
                Some(HpAction::RemoveInjury) => Some(
                    self.workspace
                        .borrow_mut()
                        .remove_injury(id)
                        .map(|transition| format!("Injuries: {}", transition.after.injuries)),
                ),
                None => None,
            };
            if let Some(result) = result {
                self.report(result, |message| {
                    format!("{message}. The shell handles workspace persistence automatically.")
                });
            }
            let current = detail.current_stats.get("DEF").copied().unwrap_or(0);
            let special = detail.current_stats.get("SPDEF").copied().unwrap_or(0);
            let speed = detail.current_stats.get("SPD").copied().unwrap_or(0);
            ui.label(format!(
                "Evades: Phys {} · Spec {} · Speed {} · Tutor points: {}",
                SheetRules::evade(current),
                SheetRules::evade(special),
                SheetRules::evade(speed),
                detail
                    .snapshot
                    .as_ref()
                    .map_or(0, SheetSnapshot::tutor_points)
            ));
            show_section_note(
                ui,
                &self.workspace,
                &detail.record.id,
                "hp",
                SECTION_NOTES[0].1,
            );
        });
        ui.add_space(SPACING_SM);
    }

    fn show_stats(&mut self, ui: &mut Ui, detail: &SheetDetail) {
        #[derive(Clone, Copy)]
        enum StatAction {
            Modifier(Stat, i32),
            Stage(Stat, i32),
            Reset,
        }

        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Stats").size(17.0).strong());
                let mut action = None;
                if (!detail.play.stat_modifiers.is_empty() || !detail.play.combat_stages.is_empty())
                    && ui.small_button("Clear temp bonuses").clicked()
                {
                    action = Some(StatAction::Reset);
                }
                if let Some(StatAction::Reset) = action {
                    let result = self
                        .workspace
                        .borrow_mut()
                        .reset_stat_modifiers(&detail.record.id);
                    self.report(result, |()| {
                        "Temporary stat bonuses and combat stages cleared; the shell handles workspace persistence automatically"
                            .to_owned()
                    });
                }
            });
            ui.label(
                egui::RichText::new("Current = sheet value + temporary modifier + combat-stage bonus (20% of sheet value per stage, −6 to +6). Current values feed damage, evades, skills, and custom rolls.")
                    .small()
                    .weak(),
            );
            let mut action = None;
            egui::Grid::new("sheet_play_stats")
                .num_columns(6)
                .striped(true)
                .show(ui, |ui| {
                    for header in [
                        "Stat",
                        "Base + buff + points",
                        "Sheet",
                        "Current",
                        "Temp",
                        "Combat stages",
                    ] {
                        ui.label(egui::RichText::new(header).strong().small());
                    }
                    ui.end_row();
                    for stat in Stat::ALL {
                        let key = stat.as_str();
                        let maximum = detail.final_stats.get(key).copied().unwrap_or(0);
                        let current = detail.current_stats.get(key).copied().unwrap_or(0);
                        let modifier = detail.play.modifier(key);
                        let stages = detail.play.combat_stage(key);
                        let stage_bonus = SheetRules::combat_stage_bonus(maximum, stages);
                        let nature_active = detail.state.buffed_stat != detail.state.lowered_stat;
                        let colors = context_palette(ui.ctx());
                        let color = if nature_active && detail.state.buffed_stat == key {
                            colors.success
                        } else if nature_active && detail.state.lowered_stat == key {
                            colors.error
                        } else {
                            colors.text
                        };
                        ui.label(egui::RichText::new(stat_label(stat)).color(color).strong());
                        if let Some(species) = &detail.species {
                            ui.label(
                                format!(
                                    "{} + {} + {}",
                                    species.base_stat(stat),
                                    detail.buffs.get(key).copied().unwrap_or(0),
                                    detail.state.points(stat)
                                )
                                .replace("+ -", "− "),
                            );
                        } else {
                            ui.label("—");
                        }
                        ui.label(maximum.to_string());
                        ui.label(egui::RichText::new(current.to_string()).strong());
                        ui.horizontal(|ui| {
                            if ui.small_button("−").clicked() {
                                action = Some(StatAction::Modifier(stat, -1));
                            }
                            ui.label(signed(modifier));
                            if ui.small_button("+").clicked() {
                                action = Some(StatAction::Modifier(stat, 1));
                            }
                        });
                        ui.horizontal(|ui| {
                            if ui.small_button("−1 CS").clicked() {
                                action = Some(StatAction::Stage(stat, -1));
                            }
                            if ui.small_button("+1 CS").clicked() {
                                action = Some(StatAction::Stage(stat, 1));
                            }
                            ui.label(if stages == 0 {
                                String::new()
                            } else {
                                format!("{} CS ({})", signed(stages), signed(stage_bonus))
                            });
                        });
                        ui.end_row();
                    }
                });
            let result = match action {
                Some(StatAction::Modifier(stat, delta)) => Some(
                    self.workspace
                        .borrow_mut()
                        .adjust_stat_modifier(&detail.record.id, stat.as_str(), delta)
                        .map(|value| format!("{} current stat is {value}", stat_label(stat))),
                ),
                Some(StatAction::Stage(stat, delta)) => Some(
                    self.workspace
                        .borrow_mut()
                        .adjust_combat_stages(&detail.record.id, stat.as_str(), delta)
                        .map(|value| format!("{} current stat is {value}", stat_label(stat))),
                ),
                Some(StatAction::Reset) | None => None,
            };
            if let Some(result) = result {
                self.report(result, |message| {
                    format!("{message}; the shell handles workspace persistence automatically")
                });
            }
            show_section_note(
                ui,
                &self.workspace,
                &detail.record.id,
                "stats",
                SECTION_NOTES[1].1,
            );
        });
        ui.add_space(SPACING_SM);
    }

    fn show_moves(&mut self, ui: &mut Ui, detail: &SheetDetail) {
        #[derive(Clone, Copy)]
        enum MoveAction {
            Accuracy(usize),
            Damage(usize),
            Toggle(usize, bool),
            Critical(usize, bool),
            EnableAll,
        }

        card(ui, |ui| {
            let mut action = None;
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Moves").size(17.0).strong());
                if detail.play.disabled_moves.is_empty() {
                    // Nothing to reset.
                } else if ui.small_button("Enable all").clicked() {
                    action = Some(MoveAction::EnableAll);
                }
            });
            if detail.moves.is_empty() {
                ui.label(egui::RichText::new("No moves yet: edit the sheet to add some.").weak());
            }
            for (index, move_data) in detail.moves.iter().enumerate() {
                if index == SheetRules::FIRST_TABLE_MOVES {
                    ui.separator();
                }
                let disabled = detail.play.is_move_disabled(&move_data.name);
                let critical = detail
                    .critical_ready
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&move_data.name));
                ui.group(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new((index + 1).to_string()).weak());
                        ui.label(egui::RichText::new(&move_data.name).strong());
                        if disabled {
                            ui.label(
                                egui::RichText::new("DISABLED")
                                    .small()
                                    .color(context_palette(ui.ctx()).error),
                            );
                        }
                        type_badges(ui, &move_data.types);
                        ui.label(
                            egui::RichText::new(move_data.roll.as_deref().unwrap_or(""))
                                .monospace(),
                        );
                        class_badge(
                            ui,
                            SheetRules::format_class(move_data.move_class.as_deref()),
                        );
                        if ui
                            .add_enabled(!disabled, egui::Button::new("🎯 Accuracy"))
                            .on_hover_text(
                                "d20 against AC; natural 20 readies a critical damage roll",
                            )
                            .clicked()
                        {
                            action = Some(MoveAction::Accuracy(index));
                        }
                        if has_damage_roll(move_data)
                            && ui
                                .add_enabled(
                                    !disabled,
                                    egui::Button::new(if critical {
                                        "🎲 Damage ×2"
                                    } else {
                                        "🎲 Damage"
                                    }),
                                )
                                .clicked()
                        {
                            action = Some(MoveAction::Damage(index));
                        }
                        if has_damage_roll(move_data)
                            && ui
                                .small_button(if critical {
                                    "Cancel crit"
                                } else {
                                    "Force crit"
                                })
                                .on_hover_text(
                                    "Choose whether the next damage roll doubles its dice",
                                )
                                .clicked()
                        {
                            action = Some(MoveAction::Critical(index, !critical));
                        }
                        if ui
                            .small_button(if disabled { "Enable" } else { "Disable" })
                            .on_hover_text("Temporarily disable this move without deleting it")
                            .clicked()
                        {
                            action = Some(MoveAction::Toggle(index, !disabled));
                        }
                    });
                    let ac = move_data.ac.as_deref().unwrap_or("");
                    let ac = if ac.eq_ignore_ascii_case("none") {
                        "/"
                    } else {
                        ac
                    };
                    let mut details = vec![
                        move_data.frequency.clone().unwrap_or_default(),
                        if ac.trim().is_empty() || ac == "/" {
                            String::new()
                        } else {
                            format!("AC {ac}")
                        },
                        move_data.range.clone().unwrap_or_default(),
                    ];
                    if has_damage_roll(move_data)
                        && let Some(stat) = SheetRules::damage_stat(move_data)
                    {
                        details.push(format!("damage + {}", DamageRollResult::stat_label(stat)));
                    }
                    let details = details
                        .into_iter()
                        .filter(|value| !value.trim().is_empty())
                        .collect::<Vec<_>>()
                        .join(" · ");
                    if !details.is_empty() {
                        ui.label(egui::RichText::new(details).small());
                    }
                    let effect = move_data.effect.as_deref().unwrap_or("");
                    if !effect.is_empty() && effect != "--" {
                        ui.add(egui::Label::new(egui::RichText::new(effect).small().weak()).wrap());
                    }
                });
            }
            let id = detail.record.id.as_str();
            let result = match action {
                Some(MoveAction::Accuracy(index)) => Some(
                    self.workspace
                        .borrow_mut()
                        .roll_move_accuracy(id, index)
                        .map(|result| result.accuracy_text()),
                ),
                Some(MoveAction::Damage(index)) => Some(
                    self.workspace
                        .borrow_mut()
                        .roll_move_damage(id, index)
                        .map(|result| {
                            format!("{} — {}", format_float(result.total), result.describe())
                        }),
                ),
                Some(MoveAction::Toggle(index, disabled)) => {
                    let name = detail.moves[index].name.clone();
                    Some(
                        self.workspace
                            .borrow_mut()
                            .set_move_disabled(id, &name, disabled)
                            .map(|()| {
                                format!("{name} {}", if disabled { "disabled" } else { "enabled" })
                            }),
                    )
                }
                Some(MoveAction::Critical(index, ready)) => Some(
                    self.workspace
                        .borrow_mut()
                        .set_move_critical(id, index, ready)
                        .map(|()| format!("Critical ready: {ready}")),
                ),
                Some(MoveAction::EnableAll) => Some(
                    self.workspace
                        .borrow_mut()
                        .enable_all_moves(id)
                        .map(|()| "All moves enabled".to_owned()),
                ),
                None => None,
            };
            if let Some(result) = result {
                self.report(result, |message| {
                    format!("{message}. See the roll log; the shell handles workspace persistence automatically")
                });
            }
            show_section_note(
                ui,
                &self.workspace,
                &detail.record.id,
                "moves",
                SECTION_NOTES[2].1,
            );
        });
        ui.add_space(SPACING_SM);
    }

    fn show_custom_roll(&mut self, ui: &mut Ui, detail: &SheetDetail) {
        #[derive(Clone, Copy)]
        enum CustomAction {
            Attack,
            Accuracy,
            Damage,
        }

        card(ui, |ui| {
            ui.label(egui::RichText::new("Custom roll").size(17.0).strong());
            ui.label(
                egui::RichText::new("Roll an accuracy check and any damage expression, adding any of this Pokémon's current stats. Natural 20 or Force critical doubles damage dice.")
                    .small()
                    .weak(),
            );
            ui.horizontal_wrapped(|ui| {
                ui.vertical(|ui| {
                    ui.label("Name (optional)");
                    ui.add(egui::TextEdit::singleline(&mut self.custom.name).desired_width(170.0));
                });
                ui.vertical(|ui| {
                    ui.checkbox(&mut self.custom.use_ac, "AC check");
                    ui.add_enabled(
                        self.custom.use_ac,
                        egui::DragValue::new(&mut self.custom.ac).range(0..=30),
                    );
                });
                ui.vertical(|ui| {
                    ui.label("Damage expression");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.custom.damage)
                            .desired_width(160.0)
                            .font(egui::TextStyle::Monospace),
                    );
                });
            });
            ui.label("+ Stats (current values)");
            let mut selected: BTreeSet<String> = self.custom.stats.iter().cloned().collect();
            ui.horizontal_wrapped(|ui| {
                for stat in Stat::ALL {
                    let key = stat.as_str().to_owned();
                    let mut active = selected.contains(&key);
                    if ui.toggle_value(&mut active, stat_label(stat)).changed() {
                        if active {
                            selected.insert(key);
                        } else {
                            selected.remove(&key);
                        }
                    }
                }
            });
            self.custom.stats = Stat::ALL
                .iter()
                .map(|stat| stat.as_str().to_owned())
                .filter(|key| selected.contains(key))
                .collect();
            let summary = if self.custom.stats.is_empty() {
                "No stat added".to_owned()
            } else {
                self.custom
                    .stats
                    .iter()
                    .map(|key| {
                        format!(
                            "+ {} {}",
                            DamageRollResult::stat_label(key),
                            detail.current_stats.get(key).copied().unwrap_or(0)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            ui.label(egui::RichText::new(summary).small().weak());
            let mut action = None;
            ui.horizontal_wrapped(|ui| {
                if ui.button("🎲 Roll attack").clicked() {
                    action = Some(CustomAction::Attack);
                }
                if ui.button("Accuracy only").clicked() {
                    action = Some(CustomAction::Accuracy);
                }
                if ui.button("Damage only").clicked() {
                    action = Some(CustomAction::Damage);
                }
                ui.checkbox(
                    &mut self.custom.force_critical,
                    "Critical hit (twice as many dice)",
                );
            });
            let request = self.custom.clone();
            let id = detail.record.id.as_str();
            let result = match action {
                Some(CustomAction::Attack) => Some(
                    self.workspace
                        .borrow_mut()
                        .roll_custom_attack(id, &request)
                        .map(|result| {
                            format!("Custom attack logged (critical: {})", result.critical)
                        }),
                ),
                Some(CustomAction::Accuracy) => Some(
                    self.workspace
                        .borrow_mut()
                        .roll_custom_accuracy(id, &request)
                        .map(|result| result.accuracy_text()),
                ),
                Some(CustomAction::Damage) => Some(
                    self.workspace
                        .borrow_mut()
                        .roll_custom_damage(id, &request)
                        .map(|result| format!("Custom damage: {}", format_float(result.total))),
                ),
                None => None,
            };
            if let Some(result) = result {
                self.report(result, |message| format!("{message}; see roll log"));
            }
        });
        ui.add_space(SPACING_SM);
    }

    fn show_abilities_skills_capabilities(&mut self, ui: &mut Ui, detail: &SheetDetail) {
        #[derive(Clone, Copy)]
        enum SkillAction {
            Modifier(usize, i32),
            Roll(usize),
            Reset,
        }

        card(ui, |ui| {
            ui.label(egui::RichText::new("Abilities").size(17.0).strong());
            let abilities = detail
                .snapshot
                .as_ref()
                .map(|snapshot| snapshot.abilities.clone())
                .unwrap_or_default();
            if abilities.is_empty() {
                ui.label(egui::RichText::new("No ability chosen.").weak());
            }
            for ability in abilities {
                ui.label(egui::RichText::new(&ability.name).strong());
                ui.add(egui::Label::new(ability.effect.unwrap_or_default()).wrap());
            }
            show_section_note(
                ui,
                &self.workspace,
                &detail.record.id,
                "abilities",
                SECTION_NOTES[3].1,
            );
        });
        ui.add_space(SPACING_SM);

        card(ui, |ui| {
            let mut action = None;
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Skills").size(17.0).strong());
                if !detail.play.skill_modifiers.is_empty()
                    && ui.small_button("Clear bonuses").clicked()
                {
                    action = Some(SkillAction::Reset);
                }
            });
            let skills = detail
                .species
                .as_ref()
                .map(|species| species.skills.clone())
                .unwrap_or_default();
            for (index, skill) in skills.iter().enumerate() {
                if skill.name.trim().is_empty() {
                    continue;
                }
                let modifier = detail.play.skill_modifier(&skill.name);
                let roll = skill.roll.clone().unwrap_or_default();
                ui.horizontal_wrapped(|ui| {
                    ui.label(&skill.name);
                    ui.label(egui::RichText::new(Dice::with_modifier(&roll, modifier)).monospace());
                    if ui.small_button("−").clicked() {
                        action = Some(SkillAction::Modifier(index, -1));
                    }
                    if ui.small_button("+").clicked() {
                        action = Some(SkillAction::Modifier(index, 1));
                    }
                    if ui
                        .add_enabled(has_damage_formula(&roll), egui::Button::new("🎲"))
                        .on_hover_text("Roll this skill with its temporary bonus")
                        .clicked()
                    {
                        action = Some(SkillAction::Roll(index));
                    }
                });
            }
            let id = detail.record.id.as_str();
            let result = match action {
                Some(SkillAction::Modifier(index, delta)) => {
                    let name = skills[index].name.clone();
                    Some(
                        self.workspace
                            .borrow_mut()
                            .adjust_skill_modifier(id, &name, delta)
                            .map(|()| format!("{name} modifier updated")),
                    )
                }
                Some(SkillAction::Roll(index)) => Some(
                    self.workspace
                        .borrow_mut()
                        .roll_skill(id, index)
                        .map(|result| format_float(result.final_value)),
                ),
                Some(SkillAction::Reset) => Some(
                    self.workspace
                        .borrow_mut()
                        .reset_skill_modifiers(id)
                        .map(|()| "Skill bonuses cleared".to_owned()),
                ),
                None => None,
            };
            if let Some(result) = result {
                self.report(result, |message| {
                    format!("{message}; the shell handles modifier persistence automatically")
                });
            }
            show_section_note(
                ui,
                &self.workspace,
                &detail.record.id,
                "skills",
                SECTION_NOTES[4].1,
            );
        });
        ui.add_space(SPACING_SM);

        card(ui, |ui| {
            ui.label(egui::RichText::new("Capabilities").size(17.0).strong());
            if let Some(species) = &detail.species {
                for capability in &species.capabilities {
                    if capability.name.is_empty() {
                        continue;
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label(&capability.name);
                        ui.label(
                            egui::RichText::new(capability.value.as_deref().unwrap_or("")).strong(),
                        );
                    });
                }
            }
            show_section_note(
                ui,
                &self.workspace,
                &detail.record.id,
                "capabilities",
                SECTION_NOTES[5].1,
            );
        });
        ui.add_space(SPACING_SM);
    }

    fn show_other_notes(&mut self, ui: &mut Ui, detail: &SheetDetail) {
        card(ui, |ui| {
            egui::Grid::new("sheet_other_notes")
                .num_columns(2)
                .spacing(egui::vec2(12.0, 6.0))
                .show(ui, |ui| {
                    for (label, value) in [
                        ("Egg moves", names_or_none(&detail.state.egg_moves)),
                        ("TM moves", names_or_none(&detail.state.tm_moves)),
                        ("Tutor moves", names_or_none(&detail.state.tutor_moves)),
                        ("Tutor notes", detail.state.tutor_notes.clone()),
                        ("Notes", detail.record.notes.clone()),
                        ("Object held", detail.state.held_object.clone()),
                    ] {
                        if value.trim().is_empty()
                            && label != "Egg moves"
                            && label != "TM moves"
                            && label != "Tutor moves"
                        {
                            continue;
                        }
                        ui.label(egui::RichText::new(label).strong().small());
                        ui.add(egui::Label::new(value).wrap());
                        ui.end_row();
                    }
                });
        });
        ui.add_space(SPACING_SM);
    }

    fn show_roll_log_and_team(&mut self, ui: &mut Ui, detail: &SheetDetail) {
        let entries = self.workspace.borrow().roll_log(&detail.record.id);
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Rolls").size(17.0).strong());
                if !entries.is_empty() && ui.small_button("Clear").clicked() {
                    self.workspace
                        .borrow_mut()
                        .clear_roll_log(&detail.record.id);
                }
            });
            if entries.is_empty() {
                ui.add(egui::Label::new(egui::RichText::new("Use Accuracy, Damage, skill, and custom roll buttons. Results appear here; the log is session state, not a save file.").weak()).wrap());
            }
            for entry in entries {
                ui.group(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new(&entry.title).strong());
                        ui.label(egui::RichText::new(&entry.time).small().weak());
                    });
                    ui.add(
                        egui::Label::new(egui::RichText::new(&entry.detail).small())
                            .wrap()
                            .selectable(true),
                    );
                });
            }
        });
        ui.add_space(SPACING_SM);

        let teams = self.workspace.borrow().teams().to_vec();
        card(ui, |ui| {
            ui.label(egui::RichText::new("Add to a team").size(17.0).strong());
            ui.label(
                egui::RichText::new("This queues an AddToTeamRequest for the shell/team persistence layer; it does not modify a team file here.")
                    .small()
                    .weak(),
            );
            if teams.is_empty() {
                ui.label("No teams injected. Create teams in Team Manager or call set_teams.");
                return;
            }
            if self
                .selected_team_id
                .as_deref()
                .is_none_or(|id| !teams.iter().any(|team| team.id == id))
            {
                self.selected_team_id = teams.first().map(|team| team.id.clone());
            }
            let mut team_id = self.selected_team_id.clone();
            let selected_team = team_id
                .as_deref()
                .and_then(|id| teams.iter().find(|team| team.id == id));
            egui::ComboBox::from_id_salt("sheet_add_team")
                .selected_text(
                    selected_team
                        .map(|team| team.display_name())
                        .unwrap_or_else(|| "Team…".to_owned()),
                )
                .show_ui(ui, |ui| {
                    for team in &teams {
                        ui.selectable_value(
                            &mut team_id,
                            Some(team.id.clone()),
                            team.display_name(),
                        );
                    }
                });
            if team_id != self.selected_team_id {
                self.selected_team_id = team_id;
                self.selected_team_slot = 0;
            }
            let team = self
                .selected_team_id
                .as_deref()
                .and_then(|id| teams.iter().find(|team| team.id == id));
            if let Some(team) = team {
                self.selected_team_slot = self.selected_team_slot.min(TeamRecord::SIZE - 1);
                let mut slot = self.selected_team_slot;
                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_id_salt("sheet_add_team_slot")
                        .selected_text(format!("Slot {}", slot + 1))
                        .show_ui(ui, |ui| {
                            for index in 0..TeamRecord::SIZE {
                                let occupied = team.slots.get(index).and_then(Option::as_ref);
                                let label = match occupied {
                                    Some(slot) if !slot.nickname.trim().is_empty() => format!("Slot {} — {}", index + 1, slot.nickname),
                                    Some(slot) => format!("Slot {} — {}", index + 1, slot.pokemon_name),
                                    None => format!("Slot {} (empty)", index + 1),
                                };
                                ui.selectable_value(&mut slot, index, label);
                            }
                        });
                    if ui.button("Queue add").clicked() {
                        let result = self.request_add_to_team(&team.id, slot);
                        self.report(result, |request| format!(
                            "Add-to-team request queued for team {} slot {}; no team file was changed",
                            request.team_id,
                            request.slot_index + 1
                        ));
                    }
                });
                if slot != self.selected_team_slot {
                    self.selected_team_slot = slot;
                }
            }
        });
    }

    fn import_files_dialog(&mut self) {
        let paths = rfd::FileDialog::new()
            .set_title("Import sheets (.json or Markdown)")
            .add_filter("Sheet files", &["json", "md", "markdown"])
            .pick_files();
        let Some(paths) = paths else {
            return;
        };
        let folder = self.folder_filter.clone();
        let mut imported = 0;
        let mut warnings = Vec::new();
        let mut errors = Vec::new();
        for path in paths {
            match self
                .workspace
                .borrow_mut()
                .import_path(&path, folder.as_deref())
            {
                Ok(report) => {
                    imported += report.len();
                    warnings.extend(report.warnings);
                }
                Err(error) => errors.push(format!("{}: {error}", path.display())),
            }
        }
        if errors.is_empty() {
            self.set_status(
                format!(
                    "Imported {imported} sheet(s) into the workspace; the shell handles persistence automatically.{}",
                    if warnings.is_empty() {
                        String::new()
                    } else {
                        format!(" Warnings: {}", warnings.join(" | "))
                    }
                ),
                false,
            );
        } else {
            self.set_status(
                format!(
                    "Imported {imported} sheet(s); {} file(s) failed: {}{}",
                    errors.len(),
                    errors.join(" | "),
                    if warnings.is_empty() {
                        String::new()
                    } else {
                        format!(" Warnings: {}", warnings.join(" | "))
                    }
                ),
                true,
            );
        }
    }

    fn export_file_dialog(&mut self, format: SheetExportFormat) {
        let asset = match self.export_selected(format) {
            Ok(asset) => asset,
            Err(error) => {
                self.set_status(error.to_string(), true);
                return;
            }
        };
        let path = rfd::FileDialog::new()
            .set_title(format!("Export sheet as {}", format.label()))
            .add_filter(format.label(), &[format.extension()])
            .set_file_name(&asset.file_name)
            .save_file();
        let Some(path) = path else {
            return;
        };
        match std::fs::write(&path, asset.contents.as_bytes()) {
            Ok(()) => self.set_status(
                format!(
                    "Explicitly wrote {} export to {}",
                    format.label(),
                    path.display()
                ),
                false,
            ),
            Err(error) => {
                self.set_status(format!("Could not write {}: {error}", path.display()), true)
            }
        }
    }

    fn show_delete_confirmation(&mut self, ui: &mut Ui) {
        let Some(id) = self.delete_confirmation.clone() else {
            return;
        };
        let nickname = self
            .workspace
            .borrow()
            .record(&id)
            .map(|record| record.nickname.clone())
            .unwrap_or_else(|| id.clone());
        let mut open = true;
        let mut cancelled = false;
        let mut confirmed = false;
        egui::Window::new("Delete sheet")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .open(&mut open)
            .show(ui.ctx(), |ui| {
                ui.label(format!("Delete \"{nickname}\" from the workspace?"));
                ui.label(
                    egui::RichText::new("The ID will be marked deleted for the persistence provider. No file is deleted by this page.")
                        .small()
                        .weak(),
                );
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Cancel").clicked() {
                        cancelled = true;
                    }
                    if ui.button("Mark deleted").clicked() {
                        confirmed = true;
                    }
                });
            });
        if confirmed {
            let result = self
                .workspace
                .borrow_mut()
                .delete_record(&id)
                .ok_or_else(|| sheet_not_found(&id));
            self.report(result, |_| {
                "Sheet marked deleted in the workspace; the shell handles deletion automatically"
                    .to_owned()
            });
        }
        if !open || cancelled || confirmed {
            self.delete_confirmation = None;
        }
    }
}

fn show_section_note(
    ui: &mut Ui,
    workspace: &SharedSheetLibraryWorkspace,
    sheet_id: &str,
    section: &str,
    placeholder: &str,
) {
    ui.add_space(6.0);
    ui.label(egui::RichText::new("Session notes").small().strong());
    let mut text = workspace
        .borrow()
        .section_note(sheet_id, section)
        .unwrap_or_default();
    let response = ui.add(
        egui::TextEdit::multiline(&mut text)
            .hint_text(placeholder)
            .desired_rows(2)
            .desired_width(f32::INFINITY),
    );
    if response.changed() {
        // Notes are live workspace mutations, not an auto-save claim.  The
        // persistence provider decides when and how to flush dirty records.
        let _ = workspace
            .borrow_mut()
            .set_section_note(sheet_id, section, &text);
    }
}

/// One saved-sheet row with a click target covering the entire entry.
///
/// The row rectangle is reserved up front and clipped to a uniform height, so
/// the sprite, two-line label, warning icon, and blank background all share the
/// same click target without overlapping adjacent rows.
fn sheet_list_row(
    ui: &mut Ui,
    cache: &mut ImageTextureCache,
    resolver: Option<&ImageResolver>,
    item: &SheetListItem,
    active: bool,
) -> egui::Response {
    let row_rect = egui::Rect::from_min_size(
        ui.next_widget_position(),
        egui::vec2(ui.available_width(), SHEETS_LIST_ROW_HEIGHT),
    );
    ui.advance_cursor_after_rect(row_rect);

    let mut row_ui = ui.new_child(
        egui::UiBuilder::new()
            .scope_id(egui::Id::unique(("saved_sheet_list_row", item.id())))
            .max_rect(row_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    row_ui.shrink_clip_rect(row_rect);

    let colors = context_palette(row_ui.ctx());
    if active || row_ui.rect_contains_pointer(row_rect) {
        let fill = if active {
            colors.selection
        } else {
            colors.surface_alt
        };
        row_ui
            .painter()
            .rect_filled(row_rect, egui::CornerRadius::same(4), fill);
    }

    row_ui.horizontal(|ui| {
        show_sheet_sprite(ui, cache, resolver, &species_name(&item.record), 40.0);
        ui.vertical(|ui| {
            // `Label::truncate()` limits the whole widget to one text row, so
            // a single "nickname\nsubtitle" label would lose the subtitle.
            // Elide each line independently within the space left by the
            // sprite and the trailing status icons.
            ui.add(
                egui::Label::new(egui::RichText::new(item.nickname()).strong())
                    .selectable(false)
                    .truncate(),
            );
            ui.add(
                egui::Label::new(egui::RichText::new(item.subtitle()).small().weak())
                    .selectable(false)
                    .truncate(),
            );
        });
        if active {
            ui.label(egui::RichText::new("●").small());
        }
        if item.has_issues() {
            let colors = context_palette(ui.ctx());
            ui.label(
                egui::RichText::new("⚠").color(if item.issues.is_incorrect() {
                    colors.error
                } else {
                    colors.warning
                }),
            );
        }
    });

    // Paint the separator inside the reserved row rather than adding a widget
    // whose style-dependent height would make rows overlap or drift.
    let stroke = row_ui.visuals().widgets.noninteractive.bg_stroke;
    row_ui
        .painter()
        .hline(row_rect.x_range(), row_rect.bottom() - stroke.width, stroke);

    // Register the row after its contents so it is the topmost click target.
    // Otherwise an image or label can intercept the press and leave the blank
    // row clickable while its visible sprite and text are not.
    let row_response = row_ui
        .interact(
            row_rect,
            row_ui.scope_id().with("open"),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if item.has_issues() {
        row_response.on_hover_text(item.issues.all().join("\n"))
    } else {
        row_response
    }
}

fn show_sheet_sprite(
    ui: &mut Ui,
    cache: &mut ImageTextureCache,
    resolver: Option<&ImageResolver>,
    pokemon_name: &str,
    size: f32,
) {
    let path = resolver.and_then(|resolver| resolver.resolve_default(pokemon_name));
    let colors = context_palette(ui.ctx());
    egui::Frame::NONE
        .fill(colors.surface_alt)
        .stroke(egui::Stroke::new(1.0, colors.border))
        .corner_radius(egui::CornerRadius::same(CARD_CORNER_RADIUS))
        .inner_margin(egui::Margin::same(4))
        .show(ui, |ui| {
            ui.allocate_ui(egui::vec2(size, size), |ui| {
                ui.centered_and_justified(|ui| match path {
                    Some(path) => match cache.get(ui.ctx(), path, DEFAULT_DECODE_WIDTH) {
                        Ok(texture) => {
                            ui.add(
                                egui::Image::from_texture(&texture)
                                    .max_size(egui::vec2(size, size))
                                    .alt_text(format!("{pokemon_name} sprite")),
                            );
                        }
                        Err(error) => {
                            ui.label(egui::RichText::new("⚠").color(colors.error).strong())
                                .on_hover_text(format!("Sprite error: {error}"));
                        }
                    },
                    None => {
                        ui.label(
                            egui::RichText::new("◉")
                                .size((size * 0.35).max(18.0))
                                .weak(),
                        );
                        if size >= 80.0 {
                            ui.label(
                                egui::RichText::new(if resolver.is_some() {
                                    "No sprite found"
                                } else {
                                    "No sprite resolver"
                                })
                                .small()
                                .weak(),
                            );
                        }
                    }
                });
            });
        });
}

#[cfg(test)]
pub(crate) mod test_fixtures {
    use chrono::{Duration, Utc};
    use pokemon_rpg_studio_core::data::GameData;
    use pokemon_rpg_studio_core::models::{
        AbilityData, AbilityRef, LearnsetMove, MoveData, NameValue, PokemonSpecies, SheetRecord,
        SheetState, SkillEntry, empty_stats,
    };
    use pokemon_rpg_studio_core::rules::SheetRules;

    pub(crate) fn data() -> GameData {
        let pikachu = PokemonSpecies {
            name: "pikachu".to_owned(),
            stat_hp: 35,
            stat_atk: 55,
            stat_def: 40,
            stat_sp_atk: 50,
            stat_sp_def: 50,
            stat_spd: 90,
            pokemon_types: vec!["Electric".to_owned()],
            base_abilities: vec![AbilityRef::new("Static")],
            height: Some("0.4 m".to_owned()),
            weight: Some("6 kg".to_owned()),
            gender_ratio_m: Some(50.0),
            gender_ratio_f: Some(50.0),
            capabilities: vec![NameValue {
                name: "Swim".to_owned(),
                value: Some("1".to_owned()),
            }],
            skills: vec![SkillEntry {
                name: "Alert".to_owned(),
                roll: Some("1d6+2".to_owned()),
            }],
            moves: vec![LearnsetMove {
                name: "Thunder Shock".to_owned(),
                level: 1,
                types: Some(vec!["Electric".to_owned()]),
                r#type: None,
            }],
            ..PokemonSpecies::default()
        };
        let eevee = PokemonSpecies {
            name: "eevee".to_owned(),
            stat_hp: 55,
            stat_atk: 45,
            stat_def: 50,
            stat_sp_atk: 45,
            stat_sp_def: 65,
            stat_spd: 55,
            pokemon_types: vec!["Normal".to_owned()],
            base_abilities: vec![AbilityRef::new("Run Away")],
            height: Some("0.3 m".to_owned()),
            weight: Some("6.5 kg".to_owned()),
            gender_ratio_m: Some(87.5),
            gender_ratio_f: Some(12.5),
            moves: vec![LearnsetMove {
                name: "Tackle".to_owned(),
                level: 1,
                types: Some(vec!["Normal".to_owned()]),
                r#type: None,
            }],
            ..PokemonSpecies::default()
        };
        let thunder = MoveData {
            name: "Thunder Shock".to_owned(),
            types: vec!["Electric".to_owned()],
            frequency: Some("At-Will".to_owned()),
            ac: Some("2".to_owned()),
            damage_base: 2,
            roll: Some("1d6+3".to_owned()),
            move_class: Some("Special".to_owned()),
            range: Some("1 Target".to_owned()),
            effect: Some("Synthetic test move".to_owned()),
            ..MoveData::default()
        };
        let tackle = MoveData {
            name: "Tackle".to_owned(),
            types: vec!["Normal".to_owned()],
            frequency: Some("At-Will".to_owned()),
            ac: Some("2".to_owned()),
            damage_base: 1,
            roll: Some("1d6+1".to_owned()),
            move_class: Some("Physical".to_owned()),
            range: Some("1 Target".to_owned()),
            effect: Some(String::new()),
            ..MoveData::default()
        };
        GameData::from_lists(
            vec![pikachu, eevee],
            vec![thunder, tackle],
            vec![
                AbilityData {
                    name: "Static".to_owned(),
                    effect: Some("Synthetic static ability".to_owned()),
                    id: 1,
                },
                AbilityData {
                    name: "Run Away".to_owned(),
                    effect: Some("Synthetic escape ability".to_owned()),
                    id: 2,
                },
            ],
        )
    }

    pub(crate) fn record(id: &str, nickname: &str, species: &str, level: f64) -> SheetRecord {
        let mut points = empty_stats();
        points.insert("HP".to_owned(), 9 + SheetRules::whole_level(level));
        let (move_name, ability) = if species.eq_ignore_ascii_case("pikachu") {
            ("Thunder Shock", "Static")
        } else {
            ("Tackle", "Run Away")
        };
        let state = SheetState {
            chosen_pokemon: species.to_owned(),
            level,
            rarity: "Normal".to_owned(),
            card: "Normal".to_owned(),
            gender: "Male".to_owned(),
            buffed_stat: "ATK".to_owned(),
            lowered_stat: "DEF".to_owned(),
            points_by_stat: points,
            chosen_moves: vec![move_name.to_owned()],
            base_abilities: vec![ability.to_owned()],
            tutor_notes: "Synthetic tutor notes".to_owned(),
            held_object: "Synthetic held object".to_owned(),
            ..SheetState::default()
        };
        let created_at = Utc::now();
        SheetRecord {
            id: id.to_owned(),
            nickname: nickname.to_owned(),
            pokemon_name: species.to_owned(),
            state,
            notes: format!("Notes for {nickname}"),
            status: if id == "b" { "Reserve" } else { "Main" }.to_owned(),
            folder: match id {
                "b" => "Other".to_owned(),
                "c" => "Campaign/Inner".to_owned(),
                _ => "Campaign/Fire".to_owned(),
            },
            created_at,
            updated_at: created_at + Duration::seconds(level as i64),
            ..SheetRecord::default()
        }
    }

    pub(crate) fn incomplete() -> SheetRecord {
        let mut record = record("c", "Alpha", "pikachu", 5.0);
        record.state.gender.clear();
        record
    }

    pub(crate) fn unknown() -> SheetRecord {
        let mut record = record("unknown", "Missing", "missingno", 3.0);
        record.state.chosen_pokemon = "missingno".to_owned();
        record.pokemon_name = "missingno".to_owned();
        record.state.chosen_moves.clear();
        record.state.base_abilities.clear();
        record
    }
}

#[cfg(test)]
mod tests {
    use rand::{SeedableRng, rngs::StdRng};

    use super::test_fixtures::{data, incomplete, record, unknown};
    use super::*;
    use crate::pages::sheet_database::SheetDatabasePage;

    fn workspace_with(records: Vec<SheetRecord>) -> SheetLibraryWorkspace {
        let mut workspace = SheetLibraryWorkspace::with_records(records);
        workspace.set_data(data());
        workspace
    }

    #[test]
    fn workspace_sharing_is_live_and_new_pages_are_independent() {
        let shared = SheetLibraryWorkspace::new_shared();
        let mut list = SheetsPage::with_workspace(Rc::clone(&shared));
        let mut database = SheetDatabasePage::with_workspace(Rc::clone(&shared));
        assert!(Rc::ptr_eq(&list.workspace(), &database.workspace()));

        list.set_data(data());
        list.set_records(vec![
            record("a", "Éclair", "pikachu", 10.0),
            record("b", "Beta", "eevee", 20.0),
        ]);
        assert!(database.set_selection(Some("b")));
        assert_eq!(list.selected_id().as_deref(), Some("b"));
        assert_eq!(database.rows().len(), 2);

        list.write_workspace(|workspace| {
            workspace.damage("a", 1).expect("damage shared record");
        });
        let row = database
            .all_rows()
            .into_iter()
            .find(|row| row.id() == "a")
            .expect("shared row");
        assert!(row.is_hurt());

        let independent = SheetsPage::new();
        let independent_database = SheetDatabasePage::new();
        assert!(independent.records().is_empty());
        assert!(independent_database.records().is_empty());
        assert!(!Rc::ptr_eq(&independent.workspace(), &list.workspace()));
    }

    #[test]
    fn workspace_status_describes_shell_flush_and_dirty_counts() {
        let mut workspace = workspace_with(vec![
            record("a", "A", "pikachu", 10.0),
            record("b", "B", "eevee", 10.0),
        ]);
        let clean = workspace_persistence_status(&workspace);
        assert!(clean.contains("flushed automatically by the shell"));
        assert!(!clean.contains("does not auto-save"));

        workspace.mark_dirty("a");
        workspace.delete_record("b").expect("delete b");
        assert_eq!(
            workspace_persistence_status(&workspace),
            "Workspace changes waiting for shell flush: 1 dirty, 1 deleted"
        );
    }

    #[test]
    fn records_mut_tracks_exact_changes_additions_and_deletions() {
        let mut workspace = SheetLibraryWorkspace::with_records(vec![
            record("a", "A", "pikachu", 10.0),
            record("b", "B", "eevee", 10.0),
        ]);
        workspace.select_record("b");
        {
            let mut records = workspace.records_mut();
            records[0].nickname = "Changed".to_owned();
            records.retain(|record| record.id != "b");
            records.push(record("c", "C", "pikachu", 5.0));
        }
        assert!(workspace.is_dirty_id("a"));
        assert!(workspace.is_dirty_id("c"));
        assert!(!workspace.is_dirty_id("b"));
        assert!(workspace.is_deleted("b"));
        assert_eq!(workspace.selected_id(), None);

        let dirty = workspace.dirty_ids().clone();
        let deleted = workspace.deleted_ids().clone();
        {
            let _records = workspace.records_mut();
        }
        assert_eq!(workspace.dirty_ids(), &dirty);
        assert_eq!(workspace.deleted_ids(), &deleted);

        workspace.mark_saved("a");
        assert!(!workspace.is_dirty_id("a"));
        assert!(workspace.is_dirty_id("c"));
        workspace.mark_deleted_saved("b");
        assert!(!workspace.is_deleted("b"));
        workspace.mark_clean();
        assert!(!workspace.is_dirty());

        workspace.delete_record("c").expect("delete c");
        assert!(workspace.is_deleted("c"));
        assert!(workspace.record("c").is_none());
        workspace.mark_deleted_clean("c");
        assert!(!workspace.is_dirty());
    }

    #[test]
    fn list_search_sort_folder_and_issue_filters_use_core_rules() {
        let mut page = SheetsPage::new();
        page.set_data(data());
        page.set_records(vec![
            record("a", "Éclair", "pikachu", 10.0),
            record("b", "Beta", "eevee", 20.0),
            incomplete(),
        ]);
        page.set_sorting(SheetSortKey::Level, true);
        assert_eq!(
            page.filtered_sheets()
                .iter()
                .map(SheetListItem::id)
                .collect::<Vec<_>>(),
            ["b", "a", "c"]
        );

        page.set_filter_text("eclair thunder");
        assert_eq!(
            page.filtered_sheets()
                .iter()
                .map(SheetListItem::id)
                .collect::<Vec<_>>(),
            ["a"]
        );
        page.clear_filters();
        page.set_folder_filter(Some("Campaign".to_owned()));
        assert_eq!(page.filtered_sheets().len(), 2);
        page.set_only_issues(true);
        assert_eq!(
            page.filtered_sheets()
                .iter()
                .map(SheetListItem::id)
                .collect::<Vec<_>>(),
            ["c"]
        );
        assert_eq!(page.issue_count(), 1);
    }

    #[test]
    fn hp_injury_temp_play_state_and_rest_follow_core_rules() {
        let mut workspace = workspace_with(vec![
            record("a", "A", "pikachu", 10.0),
            record("b", "B", "eevee", 10.0),
            record("c", "C", "pikachu", 10.0),
        ]);
        let max = workspace.sheet_max_hp("a").expect("sheet max HP");
        assert!(max > 20);
        let initial = workspace.hp_status("a").expect("initial HP");
        assert_eq!(initial.current_hp, max);

        let amount = (max + 3) / 4;
        let damaged = workspace.damage("a", amount).expect("damage");
        assert!(!damaged.massive_damage);
        assert_eq!(damaged.after.current_hp, max - amount);
        assert!(damaged.after.injuries >= 1);
        assert!(
            workspace
                .play_state("a")
                .expect("play")
                .injuries_include_damage
        );
        let healed = workspace.heal("a", 5).expect("heal");
        assert_eq!(healed.after.current_hp, damaged.after.current_hp + 5);
        assert_eq!(healed.after.injuries, damaged.after.injuries);

        let massive_max = workspace.sheet_max_hp("c").expect("massive max");
        let massive = workspace.damage("c", massive_max).expect("massive");
        assert!(massive.massive_damage);
        assert!(massive.after.injuries >= 2);

        let old_base = workspace.hp_status("b").expect("B HP").base_max_hp;
        let raised = workspace.change_temp_max_hp("b", 10).expect("raise max");
        assert_eq!(raised.after.base_max_hp, old_base + 10);
        assert_eq!(raised.after.current_hp, old_base + 10);
        let lowered = workspace.change_temp_max_hp("b", -5).expect("lower max");
        assert_eq!(lowered.after.base_max_hp, old_base + 5);
        assert!(lowered.after.current_hp <= lowered.after.max_hp);
        workspace.reset_temp_max_hp("b").expect("reset max");
        assert_eq!(
            workspace.play_state("b").expect("B play").max_hp_modifier,
            0
        );

        let final_atk = workspace.final_stats("a").expect("final stats")["ATK"];
        workspace
            .set_stat_modifier("a", "ATK", 3)
            .expect("stat mod");
        let current = workspace
            .set_combat_stages("a", "ATK", 2)
            .expect("combat stages");
        assert_eq!(
            current,
            (final_atk + 3 + SheetRules::combat_stage_bonus(final_atk, 2)).max(0)
        );
        workspace
            .set_combat_stages("a", "ATK", 99)
            .expect("clamp stages");
        assert_eq!(
            workspace.play_state("a").expect("play").combat_stage("ATK"),
            SheetRules::MAX_COMBAT_STAGES
        );
        workspace
            .set_skill_modifier("a", "Alert", 2)
            .expect("skill modifier");
        workspace
            .set_move_disabled("a", "Thunder Shock", true)
            .expect("disable move");
        workspace
            .set_section_note("a", "hp", "Temporary HP note")
            .expect("section note");
        workspace.change_temp_max_hp("a", 7).expect("temp HP");
        let injuries = workspace.hp_status("a").expect("HP").injuries;
        workspace.reset_temp_stats("a").expect("reset temp");
        let play = workspace.play_state("a").expect("play");
        assert!(play.stat_modifiers.is_empty());
        assert!(play.combat_stages.is_empty());
        assert!(play.skill_modifiers.is_empty());
        assert_eq!(play.max_hp_modifier, 0);
        assert!(play.is_move_disabled("Thunder Shock"));
        assert_eq!(play.note("hp"), "Temporary HP note");
        assert_eq!(workspace.hp_status("a").expect("HP").injuries, injuries);

        let rested = workspace.rest("a").expect("rest");
        assert_eq!(rested.current_hp, rested.max_hp);
        assert_eq!(rested.injuries, injuries);
        let play = workspace.play_state("a").expect("play");
        assert_eq!(play.current_hp, None);
        assert!(play.disabled_moves.is_empty());
        assert_eq!(play.note("hp"), "Temporary HP note");
        assert!(workspace.is_dirty_id("a"));
    }

    fn seeded_sequence(
        workspace: &mut SheetLibraryWorkspace,
        seed: u64,
    ) -> (AttackRollResult, DamageRollResult, CustomAttackResult) {
        let mut rng = StdRng::seed_from_u64(seed);
        let accuracy = workspace
            .roll_move_accuracy_with("a", 0, &mut rng)
            .expect("seeded accuracy");
        workspace
            .set_move_critical("a", 0, true)
            .expect("force crit");
        let damage = workspace
            .roll_move_damage_with("a", 0, &mut rng)
            .expect("seeded damage");
        let request = CustomRollRequest {
            name: "Synthetic custom".to_owned(),
            damage: "2d8+10".to_owned(),
            use_ac: true,
            ac: 2,
            force_critical: true,
            stats: vec!["ATK".to_owned(), "SPD".to_owned()],
        };
        let custom = workspace
            .roll_custom_attack_with("a", &request, &mut rng)
            .expect("seeded custom attack");
        (accuracy, damage, custom)
    }

    #[test]
    fn seeded_rolls_criticals_and_logs_are_repeatable() {
        let mut first = workspace_with(vec![record("a", "A", "pikachu", 10.0)]);
        let mut second = workspace_with(vec![record("a", "A", "pikachu", 10.0)]);
        let first_result = seeded_sequence(&mut first, 0x5eed);
        let second_result = seeded_sequence(&mut second, 0x5eed);
        assert_eq!(first_result, second_result);
        assert!(first_result.1.critical);
        assert!(first_result.2.critical);

        let first_log = first.roll_log("a");
        let second_log = second.roll_log("a");
        assert_eq!(first_log.len(), 3);
        assert_eq!(first_log.len(), second_log.len());
        for (left, right) in first_log.iter().zip(&second_log) {
            assert_eq!(left.title, right.title);
            assert_eq!(left.detail, right.detail);
        }

        let mut normal = workspace_with(vec![record("a", "A", "pikachu", 10.0)]);
        let mut critical = workspace_with(vec![record("a", "A", "pikachu", 10.0)]);
        critical
            .set_move_critical("a", 0, true)
            .expect("crit ready");
        let normal_roll = normal
            .roll_move_damage_with("a", 0, &mut StdRng::seed_from_u64(42))
            .expect("normal roll");
        let critical_roll = critical
            .roll_move_damage_with("a", 0, &mut StdRng::seed_from_u64(42))
            .expect("critical roll");
        assert!(!normal_roll.critical);
        assert!(critical_roll.critical);
        assert_eq!(normal_roll.roll.rolls.len(), critical_roll.roll.rolls.len());
        for (normal_group, critical_group) in
            normal_roll.roll.rolls.iter().zip(&critical_roll.roll.rolls)
        {
            assert_eq!(critical_group.results.len(), normal_group.results.len() * 2);
        }

        for index in 0..65 {
            normal.add_roll_log("a", format!("entry{index}"), "detail");
        }
        assert_eq!(normal.roll_log("a").len(), MAX_ROLL_LOG_ENTRIES);
        assert_eq!(normal.roll_log("a")[0].title, "entry64");
    }

    #[test]
    fn navigation_and_team_requests_are_queued_and_takeable() {
        let shared = SheetLibraryWorkspace::new_shared();
        let mut list = SheetsPage::with_workspace(Rc::clone(&shared));
        let mut database = SheetDatabasePage::with_workspace(Rc::clone(&shared));
        list.set_data(data());
        list.set_records(vec![
            record("a", "A", "pikachu", 10.0),
            record("b", "B", "eevee", 20.0),
        ]);
        list.set_folder_filter(Some("Campaign".to_owned()));
        list.set_selection(Some("a"));
        list.request_new_sheet();
        assert!(list.request_edit_selected());
        assert!(database.set_selection(Some("b")));
        assert!(database.open_selected());
        assert_eq!(list.selected_id().as_deref(), Some("b"));
        list.set_selection(Some("a"));
        let team = list.request_add_to_team("team-1", 2).expect("team request");
        assert_eq!(team.slot.card_id.as_deref(), Some("a"));
        assert_eq!(team.slot_index, 2);

        // Specific takers remove only their matching request and preserve the
        // order and contents of all other queued requests.
        assert_eq!(list.take_edit_request().expect("edit").sheet_id, "a");
        assert_eq!(
            list.take_new_sheet_request().expect("new").folder,
            "Campaign"
        );
        let open = database.take_open_sheet_request().expect("open");
        assert_eq!(open.sheet_id, "b");
        assert_eq!(open.source, SheetOpenSource::Database);
        assert!(open.activate_list_tab);
        assert_eq!(
            list.take_add_to_team_request().expect("team").team_id,
            "team-1"
        );
        assert_eq!(list.take_request(), None);

        list.write_workspace(|workspace| workspace.request_open_database());
        assert!(database.take_open_database_request());
        list.write_workspace(|workspace| workspace.request_open_database());
        assert_eq!(
            database.take_navigation_request(),
            Some(SheetLibraryRequest::OpenDatabase)
        );
    }

    #[test]
    fn export_snapshots_and_json_markdown_import_are_synthetic_round_trips() {
        let mut workspace = workspace_with(vec![record("a", "Éclair \"Ace\"", "pikachu", 10.0)]);
        let snapshot = workspace.export_snapshot("a").expect("snapshot");
        assert_eq!(snapshot.nickname, "Éclair \"Ace\"");
        assert_eq!(snapshot.species.name, "pikachu");
        assert_eq!(
            snapshot.final_stats,
            workspace.final_stats("a").expect("final stats")
        );
        let markdown = workspace.export_markdown("a").expect("markdown");
        assert!(markdown.contains("Éclair \"Ace\""));
        assert!(markdown.contains("Thunder Shock"));
        let html = workspace.export_html("a").expect("html");
        assert!(html.starts_with("<!DOCTYPE html>"));
        let json = workspace.export_json("a").expect("json");
        assert!(json.contains("\"id\": \"a\""));
        let asset = workspace
            .export_asset("a", SheetExportFormat::Json)
            .expect("asset");
        assert!(asset.file_name.ends_with(".json"));
        assert!(!asset.file_name.contains('/'));
        assert!(!asset.file_name.contains('"'));

        let mut imported = SheetLibraryWorkspace::new();
        imported.set_data(data());
        let report = imported.import_json(&json).expect("JSON import");
        assert_eq!(report.imported_ids, ["a"]);
        assert!(imported.is_dirty_id("a"));
        assert_eq!(imported.record("a").expect("imported").state.level, 10.0);
        let collision = imported.import_json(&json).expect("collision import");
        assert_eq!(collision.len(), 1);
        assert_ne!(collision.imported_ids[0], "a");
        assert!(!collision.warnings.is_empty());
        let count = imported.records().len();
        assert!(imported.import_json("{}").is_err());
        assert_eq!(imported.records().len(), count);

        let mut markdown_import = SheetLibraryWorkspace::new();
        markdown_import.set_data(data());
        let report = markdown_import
            .import_markdown(&markdown)
            .expect("Markdown import");
        assert_eq!(report.len(), 1);
        assert!(markdown_import.is_dirty_id(&report.imported_ids[0]));

        workspace.update_record("a", |record| record.state.gender.clear());
        assert!(workspace.export_markdown("a").is_err());
        assert!(workspace.export_json("a").is_ok());
    }

    #[test]
    fn sheet_row_opens_on_a_single_click_anywhere() {
        fn run_frame(
            context: &egui::Context,
            cache: &mut ImageTextureCache,
            item: &SheetListItem,
            frame: u64,
            events: Vec<egui::Event>,
        ) -> (egui::Rect, egui::Response) {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 200.0),
                )),
                ..egui::RawInput::default()
            };
            input.time = Some(frame as f64 / 60.0);
            input.events = events;
            let mut result = None;
            let output = context.run_ui(input, |ui| {
                let bounds = egui::Rect::from_min_size(
                    ui.next_widget_position(),
                    egui::vec2(ui.available_width(), SHEETS_LIST_ROW_HEIGHT),
                );
                let response = sheet_list_row(ui, cache, None, item, false);
                result = Some((bounds, response));
            });
            output.drop_without_applying_deltas();
            result.expect("sheet row response")
        }

        let context = egui::Context::default();
        let mut cache = ImageTextureCache::new();
        let game_data = data();
        let item = SheetListItem::new(record("a", "A", "pikachu", 10.0), &game_data);
        let (bounds, response) = run_frame(&context, &mut cache, &item, 1, Vec::new());
        assert_eq!(response.rect, bounds, "the click target is the full row");

        // The old label is on the left. This point is deliberately in the
        // blank right side of the entry, including its background.
        let click = egui::pos2(bounds.right() - 12.0, bounds.center().y);
        let pointer_button = |pressed| egui::Event::PointerButton {
            pos: click,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        let (_, response) = run_frame(
            &context,
            &mut cache,
            &item,
            2,
            vec![egui::Event::PointerMoved(click)],
        );
        assert!(!response.clicked());
        let (_, response) = run_frame(&context, &mut cache, &item, 3, vec![pointer_button(true)]);
        assert!(!response.clicked(), "a press alone is not a click");
        let (_, response) = run_frame(&context, &mut cache, &item, 4, vec![pointer_button(false)]);
        assert!(
            response.clicked(),
            "one primary click anywhere in the row should open the sheet"
        );
        assert!(!response.double_clicked());

        // Exercise the actual children as well as the blank background. Each
        // region gets a fresh context so no press/click state leaks into the
        // next assertion.
        for (region, offset) in [
            ("sprite", egui::vec2(25.0, 28.0)),
            ("nickname", egui::vec2(82.0, 18.0)),
            ("subtitle", egui::vec2(82.0, 36.0)),
        ] {
            let context = egui::Context::default();
            let mut cache = ImageTextureCache::new();
            let click = bounds.min + offset;
            let pointer_button = |pressed| egui::Event::PointerButton {
                pos: click,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            };
            run_frame(&context, &mut cache, &item, 1, Vec::new());
            run_frame(
                &context,
                &mut cache,
                &item,
                2,
                vec![egui::Event::PointerMoved(click)],
            );
            run_frame(&context, &mut cache, &item, 3, vec![pointer_button(true)]);
            let (_, response) =
                run_frame(&context, &mut cache, &item, 4, vec![pointer_button(false)]);
            assert!(
                response.clicked(),
                "one primary click on the {region} should open the sheet"
            );
            assert!(!response.double_clicked(), "{region} click is single");
        }
    }

    fn measured_page_height(width: f32, height: f32, selected: bool) -> f32 {
        let shared = SheetLibraryWorkspace::new_shared();
        let mut list = SheetsPage::with_workspace(shared);
        list.set_data(data());
        list.set_records(vec![
            record("a", "A", "pikachu", 10.0),
            record("b", "B", "eevee", 20.0),
        ]);
        if selected {
            list.set_selection(Some("a"));
        }
        let context = egui::Context::default();
        let mut measured = 0.0;
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, height),
                )),
                ..egui::RawInput::default()
            };
            let output = context.run_ui(input, |ui| {
                let scroll = egui::ScrollArea::vertical().show(ui, |ui| list.ui(ui));
                measured = scroll.content_size.y;
            });
            output.drop_without_applying_deltas();
        }
        measured
    }

    #[test]
    fn sheets_page_uses_additional_window_height() {
        for selected in [false, true] {
            for width in [520.0, 1_400.0] {
                let short = measured_page_height(width, 800.0, selected);
                let tall = measured_page_height(width, 1_200.0, selected);
                let gained = tall - short;
                assert!(
                    (gained - 400.0).abs() < 2.0,
                    "the page should consume the full 400 pt height increase at width {width}, selected={selected}: short={short}, tall={tall}, gained={gained}"
                );
            }
        }
    }

    #[test]
    fn egui_smoke_covers_empty_selected_narrow_wide_and_database() {
        let mut empty_list = SheetsPage::new();
        let mut empty_database = SheetDatabasePage::new();
        egui::__run_test_ui(|ui| {
            empty_list.ui(ui);
            empty_database.ui(ui);
        });

        let shared = SheetLibraryWorkspace::new_shared();
        let mut list = SheetsPage::with_workspace(Rc::clone(&shared));
        let database = SheetDatabasePage::with_workspace(Rc::clone(&shared));
        list.set_data(data());
        list.set_records(vec![
            record("a", "Éclair", "pikachu", 10.0),
            record("b", "Beta", "eevee", 20.0),
        ]);
        let mut team = TeamRecord::default().normalized();
        team.id = "team-1".to_owned();
        team.name = "Synthetic team".to_owned();
        list.set_teams(vec![team]);
        list.set_selection(Some("a"));
        let mut database = database;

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
                context
                    .run_ui(input, |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| list.ui(ui));
                    })
                    .drop_without_applying_deltas();
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 800.0),
                    )),
                    ..egui::RawInput::default()
                };
                context
                    .run_ui(input, |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| database.ui(ui));
                    })
                    .drop_without_applying_deltas();
            }
        }
    }

    #[test]
    fn unknown_species_has_no_play_stats_but_json_remains_available() {
        let mut workspace = workspace_with(vec![unknown()]);
        assert!(workspace.final_stats("unknown").is_none());
        assert!(workspace.hp_status("unknown").is_none());
        assert!(workspace.export_snapshot("unknown").is_err());
        assert!(workspace.export_json("unknown").is_ok());
        let error = workspace
            .damage("unknown", 1)
            .expect_err("unknown species HP error");
        assert!(error.to_string().contains("Pokédex"));
        assert!(!error.to_string().contains("no longer exists"));
    }
}
