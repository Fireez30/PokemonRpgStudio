//! Team manager and the state shared with the free team-card page.
//!
//! The workspace is deliberately UI-independent. A persistence provider can
//! inject records with `set_teams`, `set_sheets`, and `set_data`, then save the
//! records returned by `dirty_records` and delete the IDs returned by
//! `deleted_ids`. The page itself never writes the library behind the
//! provider's back.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use chrono::Utc;
use egui::{RichText, TextEdit, TextureHandle, Ui};
use pokemon_rpg_studio_core::data::{GameData, ImageResolver};
use pokemon_rpg_studio_core::models::{Formatting, SheetRecord, TeamRecord, TeamSlot};
use pokemon_rpg_studio_core::rules::SheetRules;

use crate::pages::team_card::{TeamCardInput, TeamCardRenderer, build_team_card_input};
use crate::services::{
    DEFAULT_DECODE_WIDTH, FileDialogOptions, FileDialogs, FileFilter, ImageTextureCache,
};
use crate::theme::{CARD_CORNER_RADIUS, SPACING_SM, context_palette};
use crate::widgets::card;

/// The exact theme order used by the original team-card renderer.
pub const THEME_TYPES: [&str; 21] = [
    "Bug", "Dark", "Dragon", "Electric", "Fairy", "Fighting", "Fire", "Flying", "Ghost", "Grass",
    "Ground", "Ice", "Normal", "Poison", "Psychic", "Rock", "Steel", "Water", "Light", "Data",
    "Sound",
];
/// Rarity values accepted by the free card editor.
pub const RARITY_OPTIONS: [&str; 3] = ["normal", "shiny", "platine"];
/// Number of slots in every saved and ad-hoc team.
pub const TEAM_SIZE: usize = 6;

/// A recoverable workspace operation error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamWorkspaceError {
    message: String,
}

impl TeamWorkspaceError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for TeamWorkspaceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for TeamWorkspaceError {}

pub type TeamWorkspaceResult<T> = Result<T, TeamWorkspaceError>;

/// Whether the card is a live view of the selected saved team or an
/// independent, unsaved draft.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TeamCardMode {
    #[default]
    Selected,
    AdHoc,
}

/// Requests are drained by the shell, keeping navigation out of the pages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TeamNavigationRequest {
    OpenSheet(String),
    ShowCard,
    ShowAdHocCard,
    BackToTeams,
}

pub type TeamRequest = TeamNavigationRequest;
/// The handle passed to both team pages by the application shell.
pub type SharedTeamWorkspace = Rc<RefCell<TeamWorkspace>>;
pub type SharedTeamsWorkspace = SharedTeamWorkspace;
pub type TeamsWorkspace = TeamWorkspace;

/// All state shared by the manager and card pages.
///
/// Selection and card mode are stored by ID/value rather than by vector index.
/// Dirty and deleted IDs are separate so a provider can persist edits and
/// deletions independently. `mark_saved` is intentionally per ID; `mark_clean`
/// is the all-records commit boundary.
#[derive(Clone, Debug)]
pub struct TeamWorkspace {
    teams: Vec<TeamRecord>,
    sheets: Vec<SheetRecord>,
    data: GameData,
    selected_team_id: Option<String>,
    dirty_ids: BTreeSet<String>,
    deleted_ids: BTreeSet<String>,
    image_resolver: Option<Arc<ImageResolver>>,
    images_dir: Option<PathBuf>,
    card_mode: TeamCardMode,
    card_draft: TeamRecord,
    requests: Vec<TeamNavigationRequest>,
    revision: u64,
}

impl Default for TeamWorkspace {
    fn default() -> Self {
        Self {
            teams: Vec::new(),
            sheets: Vec::new(),
            data: GameData::default(),
            selected_team_id: None,
            dirty_ids: BTreeSet::new(),
            deleted_ids: BTreeSet::new(),
            image_resolver: None,
            images_dir: None,
            card_mode: TeamCardMode::Selected,
            card_draft: TeamRecord::default().normalized(),
            requests: Vec::new(),
            revision: 0,
        }
    }
}

impl TeamWorkspace {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn new_shared() -> SharedTeamWorkspace {
        Rc::new(RefCell::new(Self::new()))
    }

    pub fn with_records_shared(teams: Vec<TeamRecord>) -> SharedTeamWorkspace {
        Rc::new(RefCell::new(Self::with_records(teams)))
    }

    pub fn with_records(teams: Vec<TeamRecord>) -> Self {
        let mut workspace = Self::new();
        workspace.set_teams(teams);
        workspace
    }

    fn touch(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn sort_teams(&mut self) {
        self.teams.sort_by(|left, right| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| left.id.cmp(&right.id))
        });
    }

    fn sort_sheets(&mut self) {
        self.sheets.sort_by(|left, right| {
            left.nickname
                .to_lowercase()
                .cmp(&right.nickname.to_lowercase())
                .then_with(|| left.pokemon_name.cmp(&right.pokemon_name))
                .then_with(|| left.id.cmp(&right.id))
        });
    }

    fn reconcile_selection(&mut self) {
        self.selected_team_id = self
            .selected_team_id
            .as_deref()
            .and_then(|id| self.teams.iter().find(|team| team.id == id))
            .or_else(|| self.teams.first())
            .map(|team| team.id.clone());
    }

    /// Repair selection after structural edits made through `records_mut`.
    pub fn ensure_selection(&mut self) {
        self.reconcile_selection();
        self.touch();
    }

    /// Replace the saved-record snapshot. This is a load operation: all
    /// previous dirty/deleted markers are cleared and every record is
    /// normalized to six slots.
    pub fn set_teams(&mut self, teams: Vec<TeamRecord>) {
        self.teams = teams.into_iter().map(|team| team.normalized()).collect();
        self.sort_teams();
        self.dirty_ids.clear();
        self.deleted_ids.clear();
        self.reconcile_selection();
        self.touch();
    }

    pub fn set_team_records(&mut self, teams: Vec<TeamRecord>) {
        self.set_teams(teams);
    }

    /// Inject the saved sheets used by the manager's slot selectors. Sheet
    /// injection itself does not dirty teams; call `refresh_all_slots` when a
    /// provider wants linked level/rarity changes to become pending edits.
    pub fn set_sheets(&mut self, sheets: Vec<SheetRecord>) {
        self.sheets = sheets;
        self.sort_sheets();
        self.touch();
    }

    pub fn set_data(&mut self, data: GameData) {
        if self.images_dir.is_none() && !data.data_dir_string().trim().is_empty() {
            self.images_dir = Some(data.data_dir_path().join("images"));
        }
        self.data = data;
        self.touch();
    }

    pub fn set_data_ref(&mut self, data: &GameData) {
        self.set_data(data.clone());
    }

    pub fn records(&self) -> &[TeamRecord] {
        &self.teams
    }

    pub fn teams(&self) -> &[TeamRecord] {
        self.records()
    }

    pub fn sheets(&self) -> &[SheetRecord] {
        &self.sheets
    }

    pub fn data(&self) -> &GameData {
        &self.data
    }

    pub fn game_data(&self) -> &GameData {
        self.data()
    }

    /// Mutable records are an integration escape hatch. Every existing ID is
    /// conservatively marked dirty because individual field writes cannot be
    /// observed through a slice.
    pub fn records_mut(&mut self) -> &mut Vec<TeamRecord> {
        self.dirty_ids
            .extend(self.teams.iter().map(|team| team.id.clone()));
        self.touch();
        &mut self.teams
    }

    pub fn teams_mut(&mut self) -> &mut Vec<TeamRecord> {
        self.records_mut()
    }

    pub fn team(&self, id: &str) -> Option<&TeamRecord> {
        self.teams.iter().find(|team| team.id == id)
    }

    pub fn team_mut(&mut self, id: &str) -> Option<&mut TeamRecord> {
        if self.team(id).is_some() {
            self.dirty_ids.insert(id.to_owned());
            self.touch();
        }
        self.teams.iter_mut().find(|team| team.id == id)
    }

    pub fn sheet(&self, id: &str) -> Option<&SheetRecord> {
        self.sheets.iter().find(|sheet| sheet.id == id)
    }

    pub fn selected_team_id(&self) -> Option<&str> {
        self.selected_team_id.as_deref()
    }

    pub fn selected_team(&self) -> Option<&TeamRecord> {
        self.selected_team_id
            .as_deref()
            .and_then(|id| self.team(id))
            .or_else(|| self.teams.first())
    }

    pub fn selected_index(&self) -> Option<usize> {
        let id = self.selected_team_id()?;
        self.teams.iter().position(|team| team.id == id)
    }

    pub fn select_team(&mut self, id: &str) -> bool {
        if self.team(id).is_none() {
            return false;
        }
        if self.selected_team_id.as_deref() != Some(id) {
            self.selected_team_id = Some(id.to_owned());
            self.touch();
        }
        true
    }

    pub fn select_team_index(&mut self, index: usize) -> bool {
        let Some(id) = self.teams.get(index).map(|team| team.id.clone()) else {
            return false;
        };
        self.select_team(&id)
    }

    // ── Persistence change sets ────────────────────────────────────────────

    pub fn is_dirty(&self) -> bool {
        !self.dirty_ids.is_empty()
    }

    pub fn dirty(&self) -> bool {
        self.is_dirty()
    }

    pub fn is_dirty_id(&self, id: &str) -> bool {
        self.dirty_ids.contains(id)
    }

    pub fn is_dirty_team(&self, id: &str) -> bool {
        self.is_dirty_id(id)
    }

    pub fn dirty_ids(&self) -> &BTreeSet<String> {
        &self.dirty_ids
    }

    pub fn deleted_ids(&self) -> &BTreeSet<String> {
        &self.deleted_ids
    }

    pub fn is_deleted(&self, id: &str) -> bool {
        self.deleted_ids.contains(id)
    }

    pub fn has_deletions(&self) -> bool {
        !self.deleted_ids.is_empty()
    }

    pub fn mark_dirty(&mut self, id: &str) -> bool {
        if self.team(id).is_none() {
            return false;
        }
        self.dirty_ids.insert(id.to_owned());
        self.deleted_ids.remove(id);
        self.touch();
        true
    }

    /// Mark one record successfully written. A deleted marker for the same
    /// ID is also cleared, which is useful when a provider recreates a record.
    pub fn mark_saved(&mut self, id: &str) {
        self.dirty_ids.remove(id);
        self.deleted_ids.remove(id);
        self.touch();
    }

    pub fn mark_team_clean(&mut self, id: &str) {
        self.mark_saved(id);
    }

    /// Mark one deletion successfully written without clearing other edits.
    pub fn mark_deleted_saved(&mut self, id: &str) {
        self.deleted_ids.remove(id);
        self.dirty_ids.remove(id);
        self.touch();
    }

    pub fn mark_delete_saved(&mut self, id: &str) {
        self.mark_deleted_saved(id);
    }

    /// Mark the complete change set clean after a successful full flush.
    pub fn mark_clean(&mut self) {
        self.dirty_ids.clear();
        self.deleted_ids.clear();
        self.touch();
    }

    pub fn mark_all_saved(&mut self) {
        self.mark_clean();
    }

    pub fn take_dirty(&mut self) -> bool {
        let dirty = self.is_dirty();
        self.dirty_ids.clear();
        if dirty {
            self.touch();
        }
        dirty
    }

    pub fn take_dirty_ids(&mut self) -> BTreeSet<String> {
        let ids = std::mem::take(&mut self.dirty_ids);
        if !ids.is_empty() {
            self.touch();
        }
        ids
    }

    pub fn take_deleted_ids(&mut self) -> BTreeSet<String> {
        let ids = std::mem::take(&mut self.deleted_ids);
        if !ids.is_empty() {
            self.touch();
        }
        ids
    }

    pub fn dirty_records(&self) -> Vec<TeamRecord> {
        self.teams
            .iter()
            .filter(|team| self.dirty_ids.contains(&team.id))
            .cloned()
            .collect()
    }

    pub fn pending_deletions(&self) -> Vec<String> {
        self.deleted_ids.iter().cloned().collect()
    }

    // ── Team CRUD ──────────────────────────────────────────────────────────

    fn team_index(&self, id: &str) -> TeamWorkspaceResult<usize> {
        self.teams
            .iter()
            .position(|team| team.id == id)
            .ok_or_else(|| TeamWorkspaceError::new(format!("Team '{id}' no longer exists.")))
    }

    fn changed_team(&mut self, index: usize) {
        self.teams[index].updated_at = Utc::now();
        let id = self.teams[index].id.clone();
        self.dirty_ids.insert(id);
        self.touch();
    }

    /// Create and select a team. Blank names are allowed in the model so the
    /// UI can show the same "name required" state as the reference; the UI's
    /// New button supplies "New team".
    pub fn create_team(&mut self, name: impl Into<String>) -> String {
        let mut team = TeamRecord {
            name: name.into().trim().to_owned(),
            ..TeamRecord::default()
        };
        team.normalize();
        let id = team.id.clone();
        self.teams.push(team);
        self.dirty_ids.insert(id.clone());
        self.deleted_ids.remove(&id);
        self.selected_team_id = Some(id.clone());
        self.sort_teams();
        self.touch();
        id
    }

    pub fn new_team(&mut self) -> String {
        self.create_team("New team")
    }

    pub fn create(&mut self, name: impl Into<String>) -> String {
        self.create_team(name)
    }

    pub fn rename_team(&mut self, id: &str, name: &str) -> TeamWorkspaceResult<bool> {
        let name = name.trim();
        if name.is_empty() {
            return Err(TeamWorkspaceError::new("Give the team a name first."));
        }
        let index = self.team_index(id)?;
        if self.teams[index].name == name {
            return Ok(false);
        }
        self.teams[index].name = name.to_owned();
        self.changed_team(index);
        self.sort_teams();
        Ok(true)
    }

    pub fn set_team_name(&mut self, id: &str, name: &str) -> TeamWorkspaceResult<bool> {
        self.rename_team(id, name)
    }

    pub fn duplicate_team(&mut self, id: &str) -> Option<String> {
        let source = self.team(id)?.clone().normalized();
        let now = Utc::now();
        let base_name = if source.name.trim().is_empty() {
            "Team".to_owned()
        } else {
            source.name.trim().to_owned()
        };
        let mut name = format!("{base_name} (copy)");
        let mut suffix = 2;
        while self.teams.iter().any(|team| team.name == name) {
            name = format!("{base_name} (copy {suffix})");
            suffix += 1;
        }
        let mut duplicate = source;
        duplicate.id = uuid::Uuid::new_v4().hyphenated().to_string();
        duplicate.name = name;
        duplicate.created_at = now;
        duplicate.updated_at = now;
        duplicate.normalize();
        let new_id = duplicate.id.clone();
        self.teams.push(duplicate);
        self.dirty_ids.insert(new_id.clone());
        self.selected_team_id = Some(new_id.clone());
        self.sort_teams();
        self.touch();
        Some(new_id)
    }

    pub fn duplicate(&mut self, id: &str) -> Option<String> {
        self.duplicate_team(id)
    }

    pub fn delete_team(&mut self, id: &str) -> bool {
        let Some(index) = self.teams.iter().position(|team| team.id == id) else {
            return false;
        };
        self.teams.remove(index);
        self.dirty_ids.remove(id);
        self.deleted_ids.insert(id.to_owned());
        self.reconcile_selection();
        self.touch();
        true
    }

    pub fn delete_selected(&mut self) -> bool {
        let Some(id) = self.selected_team_id.as_deref().map(str::to_owned) else {
            return false;
        };
        self.delete_team(&id)
    }

    pub fn set_team_theme(&mut self, id: &str, theme: &str) -> TeamWorkspaceResult<bool> {
        let index = self.team_index(id)?;
        let theme = canonical_theme(theme).to_owned();
        if self.teams[index].selected_type == theme {
            return Ok(false);
        }
        self.teams[index].selected_type = theme;
        self.changed_team(index);
        Ok(true)
    }

    pub fn set_trainer_image(
        &mut self,
        id: &str,
        path: Option<String>,
    ) -> TeamWorkspaceResult<bool> {
        let index = self.team_index(id)?;
        let path = path.and_then(|path| {
            let trimmed = path.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        });
        if self.teams[index].trainer_image_path == path {
            return Ok(false);
        }
        self.teams[index].trainer_image_path = path;
        self.changed_team(index);
        Ok(true)
    }

    pub fn set_trainer_image_path(
        &mut self,
        id: &str,
        path: Option<PathBuf>,
    ) -> TeamWorkspaceResult<bool> {
        self.set_trainer_image(id, path.map(|path| path.to_string_lossy().into_owned()))
    }

    // ── Slots and sheet synchronization ───────────────────────────────────

    pub fn set_team_slot(
        &mut self,
        id: &str,
        slot_index: usize,
        slot: Option<TeamSlot>,
    ) -> TeamWorkspaceResult<bool> {
        let index = self.team_index(id)?;
        self.teams[index].normalize();
        if slot_index >= TEAM_SIZE {
            return Err(TeamWorkspaceError::new(format!(
                "Slot {} is outside the six-slot team.",
                slot_index + 1
            )));
        }
        if self.teams[index].slots[slot_index] == slot {
            return Ok(false);
        }
        self.teams[index].slots[slot_index] = slot;
        self.changed_team(index);
        Ok(true)
    }

    pub fn clear_slot(&mut self, id: &str, slot_index: usize) -> TeamWorkspaceResult<bool> {
        self.set_team_slot(id, slot_index, None)
    }

    pub fn fill_slot(
        &mut self,
        id: &str,
        slot_index: usize,
        sheet_id: &str,
    ) -> TeamWorkspaceResult<bool> {
        let sheet = self.sheet(sheet_id).cloned().ok_or_else(|| {
            TeamWorkspaceError::new(format!("Sheet '{sheet_id}' no longer exists."))
        })?;
        self.set_team_slot(id, slot_index, Some(slot_from_sheet(&sheet)))
    }

    pub fn fill_slot_from_sheet(
        &mut self,
        id: &str,
        slot_index: usize,
        sheet_id: &str,
    ) -> TeamWorkspaceResult<bool> {
        self.fill_slot(id, slot_index, sheet_id)
    }

    pub fn set_slot_sheet(
        &mut self,
        id: &str,
        slot_index: usize,
        sheet_id: Option<&str>,
    ) -> TeamWorkspaceResult<bool> {
        match sheet_id {
            Some(sheet_id) => self.fill_slot(id, slot_index, sheet_id),
            None => self.clear_slot(id, slot_index),
        }
    }

    pub fn set_slot_mega(
        &mut self,
        id: &str,
        slot_index: usize,
        is_mega: bool,
    ) -> TeamWorkspaceResult<bool> {
        let index = self.team_index(id)?;
        self.teams[index].normalize();
        if slot_index >= TEAM_SIZE {
            return Err(TeamWorkspaceError::new(format!(
                "Slot {} is outside the six-slot team.",
                slot_index + 1
            )));
        }
        let Some(slot) = self.teams[index].slots[slot_index].as_mut() else {
            return Ok(false);
        };
        if slot.is_mega == is_mega {
            return Ok(false);
        }
        slot.is_mega = is_mega;
        self.changed_team(index);
        Ok(true)
    }

    pub fn set_mega(
        &mut self,
        id: &str,
        slot_index: usize,
        is_mega: bool,
    ) -> TeamWorkspaceResult<bool> {
        self.set_slot_mega(id, slot_index, is_mega)
    }

    /// Refresh linked fields from the current sheet snapshot while retaining
    /// the link and the user's mega choice. Missing sheets remain visible as
    /// broken links instead of being silently deleted.
    pub fn refresh_team_slots(&mut self, id: &str) -> TeamWorkspaceResult<bool> {
        let index = self.team_index(id)?;
        let sheets = self.sheets.clone();
        self.teams[index].normalize();
        let mut changed = false;
        for slot in self.teams[index].slots.iter_mut().flatten() {
            let Some(card_id) = slot.card_id.as_deref() else {
                continue;
            };
            let Some(sheet) = sheets.iter().find(|sheet| sheet.id == card_id) else {
                continue;
            };
            let refreshed = TeamSlot {
                card_id: slot.card_id.clone(),
                pokemon_name: sheet.pokemon_name.clone(),
                nickname: sheet.nickname.clone(),
                level: sheet_level(sheet),
                rarity: normalize_rarity(&sheet.state.rarity),
                is_mega: slot.is_mega,
            };
            if *slot != refreshed {
                *slot = refreshed;
                changed = true;
            }
        }
        if changed {
            self.changed_team(index);
        }
        Ok(changed)
    }

    pub fn refresh_all_slots(&mut self) -> Vec<String> {
        let ids: Vec<String> = self.teams.iter().map(|team| team.id.clone()).collect();
        let mut changed = Vec::new();
        for id in ids {
            if self.refresh_team_slots(&id).unwrap_or(false) {
                changed.push(id);
            }
        }
        changed
    }

    pub fn is_missing_sheet(&self, id: &str, slot_index: usize) -> bool {
        self.team(id)
            .and_then(|team| team.slots.get(slot_index))
            .and_then(Option::as_ref)
            .and_then(|slot| slot.card_id.as_deref())
            .is_some_and(|sheet_id| self.sheet(sheet_id).is_none())
    }

    pub fn linked_sheet(&self, id: &str, slot_index: usize) -> Option<&SheetRecord> {
        let slot = self.team(id)?.slots.get(slot_index)?.as_ref()?;
        self.sheet(slot.card_id.as_deref()?)
    }

    // ── Artwork injection ─────────────────────────────────────────────────

    pub fn set_image_resolver(&mut self, resolver: ImageResolver) {
        self.set_shared_image_resolver(Arc::new(resolver));
    }

    pub fn set_shared_image_resolver(&mut self, resolver: Arc<ImageResolver>) {
        self.images_dir = Some(resolver.images_dir().to_path_buf());
        self.image_resolver = Some(resolver);
        self.touch();
    }

    pub fn set_image_resolver_ref(&mut self, resolver: &ImageResolver) {
        self.set_image_resolver(ImageResolver::new(resolver.images_dir()));
    }

    pub fn set_images_dir(&mut self, directory: impl AsRef<Path>) {
        self.set_image_resolver(ImageResolver::new(directory));
    }

    pub fn set_image_directory(&mut self, directory: impl AsRef<Path>) {
        self.set_images_dir(directory);
    }

    pub fn clear_image_resolver(&mut self) {
        self.image_resolver = None;
        self.touch();
    }

    pub fn image_resolver(&self) -> Option<&ImageResolver> {
        self.image_resolver.as_deref()
    }

    pub fn images_dir(&self) -> Option<&Path> {
        self.images_dir.as_deref()
    }

    pub fn resolve_sprite(&self, pokemon_name: &str, mega: bool) -> Option<PathBuf> {
        if pokemon_name.trim().is_empty() {
            return None;
        }
        if let Some(resolver) = self.image_resolver() {
            return resolver.resolve(pokemon_name, mega);
        }
        self.images_dir
            .as_ref()
            .and_then(|directory| ImageResolver::new(directory).resolve(pokemon_name, mega))
    }

    // ── Selected/ad-hoc card draft ────────────────────────────────────────

    pub fn card_mode(&self) -> TeamCardMode {
        self.card_mode
    }

    /// The live selected record, or the independent draft in ad-hoc mode.
    pub fn card_team(&self) -> &TeamRecord {
        match self.card_mode {
            TeamCardMode::Selected => self.selected_team().unwrap_or(&self.card_draft),
            TeamCardMode::AdHoc => &self.card_draft,
        }
    }

    pub fn card_record(&self) -> TeamRecord {
        self.card_team().clone().normalized()
    }

    /// Mutable card access detaches a selected card into an ad-hoc draft.
    /// Consequently even a read/modify/write cycle can never dirty a saved
    /// team through the card page.
    pub fn card_team_mut(&mut self) -> &mut TeamRecord {
        if self.card_mode == TeamCardMode::Selected {
            self.card_draft = self.card_record();
            self.card_mode = TeamCardMode::AdHoc;
        }
        self.card_draft.normalize();
        self.touch();
        &mut self.card_draft
    }

    pub fn set_card_team(&mut self, team: TeamRecord) {
        self.card_draft = team.normalized();
        self.card_mode = TeamCardMode::AdHoc;
        self.touch();
    }

    pub fn set_ad_hoc_team(&mut self, team: TeamRecord) {
        self.set_card_team(team);
    }

    /// Switch back to a live view of the current selection.
    pub fn load_selected_team(&mut self) -> bool {
        let Some(selected) = self.selected_team().cloned() else {
            return false;
        };
        self.card_draft = selected.normalized();
        self.card_mode = TeamCardMode::Selected;
        self.touch();
        true
    }

    pub fn use_selected_team(&mut self) -> bool {
        self.load_selected_team()
    }

    pub fn new_ad_hoc_card(&mut self) {
        self.card_draft = TeamRecord::default().normalized();
        self.card_mode = TeamCardMode::AdHoc;
        self.touch();
    }

    pub fn set_card_name(&mut self, name: &str) {
        let trimmed = name.trim_start().to_owned();
        if self.card_team().name == trimmed {
            return;
        }
        self.card_team_mut().name = trimmed;
    }

    pub fn set_card_theme(&mut self, theme: &str) {
        let theme = canonical_theme(theme).to_owned();
        if self.card_team().selected_type == theme {
            return;
        }
        self.card_team_mut().selected_type = theme;
    }

    pub fn set_card_trainer_image(&mut self, path: Option<String>) {
        let path = path.and_then(|path| {
            let trimmed = path.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        });
        if self.card_team().trainer_image_path == path {
            return;
        }
        self.card_team_mut().trainer_image_path = path;
    }

    pub fn set_card_trainer_image_path(&mut self, path: Option<PathBuf>) {
        self.set_card_trainer_image(path.map(|path| path.to_string_lossy().into_owned()));
    }

    pub fn set_card_slot(
        &mut self,
        slot_index: usize,
        slot: Option<TeamSlot>,
    ) -> TeamWorkspaceResult<bool> {
        if slot_index >= TEAM_SIZE {
            return Err(TeamWorkspaceError::new(format!(
                "Slot {} is outside the six-slot team.",
                slot_index + 1
            )));
        }
        let current = self.card_team().slots.get(slot_index).cloned().flatten();
        if current == slot {
            return Ok(false);
        }
        self.card_team_mut().slots[slot_index] = slot;
        Ok(true)
    }

    pub fn clear_card_slot(&mut self, slot_index: usize) -> TeamWorkspaceResult<bool> {
        self.set_card_slot(slot_index, None)
    }

    pub fn set_card_slot_pokemon(
        &mut self,
        slot_index: usize,
        pokemon_name: Option<&str>,
    ) -> TeamWorkspaceResult<bool> {
        if slot_index >= TEAM_SIZE {
            return Err(TeamWorkspaceError::new(format!(
                "Slot {} is outside the six-slot team.",
                slot_index + 1
            )));
        }
        let name = pokemon_name.unwrap_or("").trim();
        if name.is_empty() {
            return self.clear_card_slot(slot_index);
        }
        let canonical = self
            .data
            .find_pokemon(name)
            .map(|species| species.name.clone())
            .unwrap_or_else(|| name.to_owned());
        let previous = self.card_team().slots.get(slot_index).cloned().flatten();
        let mut slot = previous.unwrap_or_default();
        slot.card_id = None;
        slot.pokemon_name = canonical;
        if slot.rarity.trim().is_empty() {
            slot.rarity = "normal".to_owned();
        }
        self.set_card_slot(slot_index, Some(slot))
    }

    pub fn set_card_slot_level(
        &mut self,
        slot_index: usize,
        level: &str,
    ) -> TeamWorkspaceResult<bool> {
        if slot_index >= TEAM_SIZE {
            return Err(TeamWorkspaceError::new(format!(
                "Slot {} is outside the six-slot team.",
                slot_index + 1
            )));
        }
        let Some(mut slot) = self.card_team().slots.get(slot_index).cloned().flatten() else {
            return Ok(false);
        };
        slot.level = normalize_level_input(level);
        self.set_card_slot(slot_index, Some(slot))
    }

    pub fn set_card_slot_rarity(
        &mut self,
        slot_index: usize,
        rarity: &str,
    ) -> TeamWorkspaceResult<bool> {
        if slot_index >= TEAM_SIZE {
            return Err(TeamWorkspaceError::new(format!(
                "Slot {} is outside the six-slot team.",
                slot_index + 1
            )));
        }
        let Some(mut slot) = self.card_team().slots.get(slot_index).cloned().flatten() else {
            return Ok(false);
        };
        slot.rarity = normalize_rarity(rarity);
        self.set_card_slot(slot_index, Some(slot))
    }

    pub fn set_card_slot_mega(
        &mut self,
        slot_index: usize,
        is_mega: bool,
    ) -> TeamWorkspaceResult<bool> {
        if slot_index >= TEAM_SIZE {
            return Err(TeamWorkspaceError::new(format!(
                "Slot {} is outside the six-slot team.",
                slot_index + 1
            )));
        }
        let Some(mut slot) = self.card_team().slots.get(slot_index).cloned().flatten() else {
            return Ok(false);
        };
        slot.is_mega = is_mega;
        self.set_card_slot(slot_index, Some(slot))
    }

    // ── Navigation requests ───────────────────────────────────────────────

    fn push_request(&mut self, request: TeamNavigationRequest) {
        self.requests.push(request);
        self.touch();
    }

    pub fn request_open_sheet(&mut self, sheet_id: impl Into<String>) {
        self.push_request(TeamNavigationRequest::OpenSheet(sheet_id.into()));
    }

    pub fn open_sheet(&mut self, sheet_id: impl Into<String>) {
        self.request_open_sheet(sheet_id);
    }

    pub fn request_show_card(&mut self) {
        self.push_request(TeamNavigationRequest::ShowCard);
    }

    pub fn show_selected_card(&mut self) -> bool {
        let loaded = self.load_selected_team();
        self.request_show_card();
        loaded
    }

    pub fn request_ad_hoc_card(&mut self) {
        self.push_request(TeamNavigationRequest::ShowAdHocCard);
    }

    pub fn show_ad_hoc_card(&mut self) {
        self.new_ad_hoc_card();
        self.request_ad_hoc_card();
    }

    pub fn request_back(&mut self) {
        self.push_request(TeamNavigationRequest::BackToTeams);
    }

    pub fn back_to_teams(&mut self) {
        self.request_back();
    }

    pub fn navigation_requests(&self) -> &[TeamNavigationRequest] {
        &self.requests
    }

    pub fn take_navigation_requests(&mut self) -> Vec<TeamNavigationRequest> {
        std::mem::take(&mut self.requests)
    }

    pub fn take_open_sheet_request(&mut self) -> Option<String> {
        let index = self
            .requests
            .iter()
            .position(|request| matches!(request, TeamNavigationRequest::OpenSheet(_)))?;
        match self.requests.remove(index) {
            TeamNavigationRequest::OpenSheet(id) => Some(id),
            _ => None,
        }
    }

    pub fn take_show_card_request(&mut self) -> bool {
        let Some(index) = self.requests.iter().position(|request| {
            matches!(
                request,
                TeamNavigationRequest::ShowCard | TeamNavigationRequest::ShowAdHocCard
            )
        }) else {
            return false;
        };
        self.requests.remove(index);
        true
    }

    pub fn take_back_request(&mut self) -> bool {
        let Some(index) = self
            .requests
            .iter()
            .position(|request| matches!(request, TeamNavigationRequest::BackToTeams))
        else {
            return false;
        };
        self.requests.remove(index);
        true
    }

    pub fn open_sheet_requested(&self) -> bool {
        self.requests
            .iter()
            .any(|request| matches!(request, TeamNavigationRequest::OpenSheet(_)))
    }

    pub fn show_card_requested(&self) -> bool {
        self.requests.iter().any(|request| {
            matches!(
                request,
                TeamNavigationRequest::ShowCard | TeamNavigationRequest::ShowAdHocCard
            )
        })
    }

    pub fn back_requested(&self) -> bool {
        self.requests
            .iter()
            .any(|request| matches!(request, TeamNavigationRequest::BackToTeams))
    }

    // ── Card input construction ───────────────────────────────────────────

    pub fn input_for_team(&self, team: &TeamRecord) -> TeamCardInput {
        build_team_card_input(team, &self.data, |name, mega| {
            self.resolve_sprite(name, mega)
        })
    }

    pub fn selected_card_input(&self) -> Option<TeamCardInput> {
        self.selected_team().map(|team| self.input_for_team(team))
    }

    pub fn card_input(&self) -> TeamCardInput {
        let team = self.card_record();
        self.input_for_team(&team)
    }
}

/// Pad or truncate a slot vector without changing the order of occupied slots.
pub fn normalized_slots(mut slots: Vec<Option<TeamSlot>>) -> Vec<Option<TeamSlot>> {
    slots.resize_with(TEAM_SIZE, || None);
    slots.truncate(TEAM_SIZE);
    slots
}

pub fn canonical_theme(value: &str) -> &'static str {
    THEME_TYPES
        .iter()
        .copied()
        .find(|candidate| candidate.eq_ignore_ascii_case(value.trim()))
        .unwrap_or("Fire")
}

pub fn normalize_rarity(value: &str) -> String {
    let value = value.trim().to_lowercase();
    if value.is_empty() {
        "normal".to_owned()
    } else {
        value
    }
}

pub fn sheet_level(sheet: &SheetRecord) -> String {
    if sheet.state.level > 0.0 {
        SheetRules::format_level(sheet.state.level)
    } else {
        String::new()
    }
}

pub fn slot_from_sheet(sheet: &SheetRecord) -> TeamSlot {
    TeamSlot {
        card_id: Some(sheet.id.clone()),
        pokemon_name: sheet.pokemon_name.clone(),
        nickname: sheet.nickname.clone(),
        level: sheet_level(sheet),
        rarity: normalize_rarity(&sheet.state.rarity),
        is_mega: false,
    }
}

/// Normalize free-card level text like the reference: digits plus at most one
/// decimal separator, two fractional digits, and a range of 0–150.
pub fn normalize_level_input(value: &str) -> String {
    let text = value.replace(',', ".");
    let (whole_text, decimal_text) = text
        .split_once('.')
        .map_or((text.as_str(), None), |(whole, decimals)| {
            (whole, Some(decimals))
        });
    let whole: String = whole_text.chars().filter(char::is_ascii_digit).collect();
    if whole.is_empty() && decimal_text.is_none() {
        return String::new();
    }
    let whole_number = whole
        .chars()
        .take(4)
        .collect::<String>()
        .parse::<u16>()
        .unwrap_or(0)
        .min(150);
    match decimal_text {
        Some(decimals) if whole_number < 150 => {
            let decimals: String = decimals
                .chars()
                .filter(char::is_ascii_digit)
                .take(2)
                .collect();
            format!("{whole_number}.{decimals}")
        }
        _ => whole_number.to_string(),
    }
}

pub fn slot_display_name(slot: Option<&TeamSlot>) -> String {
    let Some(slot) = slot else {
        return "Empty slot".to_owned();
    };
    let pokemon = Formatting::title_case(&slot.pokemon_name);
    if !slot.nickname.trim().is_empty() && !slot.nickname.eq_ignore_ascii_case(&slot.pokemon_name) {
        format!("{} ({pokemon})", slot.nickname)
    } else {
        pokemon
    }
}

pub fn slot_meta(slot: Option<&TeamSlot>) -> String {
    let Some(slot) = slot else {
        return String::new();
    };
    let mut parts = Vec::new();
    if !slot.level.trim().is_empty() {
        parts.push(format!("Lv. {}", slot.level));
    }
    let rarity = normalize_rarity(&slot.rarity);
    if rarity != "normal" {
        parts.push(Formatting::capitalize(&rarity));
    }
    parts.join(" · ")
}

/// egui Team Manager bound to a shared [`TeamWorkspace`].
pub struct TeamsPage {
    workspace: SharedTeamWorkspace,
    image_cache: ImageTextureCache,
    preview: Option<TextureHandle>,
    preview_revision: Option<u64>,
    preview_status: String,
    render_errors: Vec<String>,
    name_draft: String,
    name_draft_id: Option<String>,
    pending_delete: Option<String>,
    error: Option<String>,
    notice: Option<String>,
}

impl Default for TeamsPage {
    fn default() -> Self {
        Self::new()
    }
}

impl TeamsPage {
    /// Independent workspace for tests and embedders that only need a manager.
    pub fn new() -> Self {
        Self::with_workspace(TeamWorkspace::new_shared())
    }

    pub fn with_workspace(workspace: SharedTeamWorkspace) -> Self {
        Self {
            workspace,
            image_cache: ImageTextureCache::new(),
            preview: None,
            preview_revision: None,
            preview_status: String::new(),
            render_errors: Vec::new(),
            name_draft: String::new(),
            name_draft_id: None,
            pending_delete: None,
            error: None,
            notice: None,
        }
    }

    pub fn with_shared_workspace(workspace: SharedTeamWorkspace) -> Self {
        Self::with_workspace(workspace)
    }

    pub fn workspace(&self) -> SharedTeamWorkspace {
        Rc::clone(&self.workspace)
    }

    pub fn team_workspace(&self) -> SharedTeamWorkspace {
        self.workspace()
    }

    pub fn set_teams(&mut self, teams: Vec<TeamRecord>) {
        self.workspace.borrow_mut().set_teams(teams);
        self.preview_revision = None;
    }

    pub fn set_sheets(&mut self, sheets: Vec<SheetRecord>) {
        self.workspace.borrow_mut().set_sheets(sheets);
        self.preview_revision = None;
    }

    pub fn set_data(&mut self, data: GameData) {
        self.workspace.borrow_mut().set_data(data);
        self.preview_revision = None;
    }

    pub fn set_data_ref(&mut self, data: &GameData) {
        self.workspace.borrow_mut().set_data_ref(data);
        self.preview_revision = None;
    }

    pub fn set_image_resolver(&mut self, resolver: ImageResolver) {
        self.workspace.borrow_mut().set_image_resolver(resolver);
        self.image_cache.clear();
        self.preview_revision = None;
    }

    pub fn set_image_resolver_ref(&mut self, resolver: &ImageResolver) {
        self.workspace.borrow_mut().set_image_resolver_ref(resolver);
        self.image_cache.clear();
        self.preview_revision = None;
    }

    pub fn set_shared_image_resolver(&mut self, resolver: Arc<ImageResolver>) {
        self.workspace
            .borrow_mut()
            .set_shared_image_resolver(resolver);
        self.image_cache.clear();
        self.preview_revision = None;
    }

    pub fn records(&self) -> Vec<TeamRecord> {
        self.workspace.borrow().records().to_vec()
    }

    pub fn teams(&self) -> Vec<TeamRecord> {
        self.records()
    }

    pub fn selected_team(&self) -> Option<TeamRecord> {
        self.workspace.borrow().selected_team().cloned()
    }

    pub fn selected_team_id(&self) -> Option<String> {
        self.workspace
            .borrow()
            .selected_team_id()
            .map(str::to_owned)
    }

    pub fn select_team(&mut self, id: &str) -> bool {
        let selected = self.workspace.borrow_mut().select_team(id);
        self.preview_revision = None;
        selected
    }

    pub fn create_team(&mut self, name: impl Into<String>) -> String {
        let id = self.workspace.borrow_mut().create_team(name);
        self.preview_revision = None;
        id
    }

    pub fn new_team(&mut self) -> String {
        self.create_team("New team")
    }

    pub fn rename_team(&mut self, id: &str, name: &str) -> TeamWorkspaceResult<bool> {
        let result = self.workspace.borrow_mut().rename_team(id, name);
        self.preview_revision = None;
        result
    }

    pub fn duplicate_team(&mut self, id: &str) -> Option<String> {
        let result = self.workspace.borrow_mut().duplicate_team(id);
        self.preview_revision = None;
        result
    }

    pub fn delete_team(&mut self, id: &str) -> bool {
        let result = self.workspace.borrow_mut().delete_team(id);
        self.preview_revision = None;
        result
    }

    pub fn set_team_theme(&mut self, id: &str, theme: &str) -> TeamWorkspaceResult<bool> {
        let result = self.workspace.borrow_mut().set_team_theme(id, theme);
        self.preview_revision = None;
        result
    }

    pub fn set_trainer_image(
        &mut self,
        id: &str,
        path: Option<String>,
    ) -> TeamWorkspaceResult<bool> {
        let result = self.workspace.borrow_mut().set_trainer_image(id, path);
        self.preview_revision = None;
        result
    }

    pub fn fill_slot(
        &mut self,
        id: &str,
        index: usize,
        sheet_id: &str,
    ) -> TeamWorkspaceResult<bool> {
        let result = self.workspace.borrow_mut().fill_slot(id, index, sheet_id);
        self.preview_revision = None;
        result
    }

    pub fn clear_slot(&mut self, id: &str, index: usize) -> TeamWorkspaceResult<bool> {
        let result = self.workspace.borrow_mut().clear_slot(id, index);
        self.preview_revision = None;
        result
    }

    pub fn set_slot_mega(
        &mut self,
        id: &str,
        index: usize,
        mega: bool,
    ) -> TeamWorkspaceResult<bool> {
        let result = self.workspace.borrow_mut().set_slot_mega(id, index, mega);
        self.preview_revision = None;
        result
    }

    pub fn is_dirty(&self) -> bool {
        self.workspace.borrow().is_dirty()
    }

    pub fn mark_clean(&self) {
        self.workspace.borrow_mut().mark_clean();
    }

    pub fn mark_saved(&self, id: &str) {
        self.workspace.borrow_mut().mark_saved(id);
    }

    pub fn take_open_sheet_request(&self) -> Option<String> {
        self.workspace.borrow_mut().take_open_sheet_request()
    }

    pub fn take_show_card_request(&self) -> bool {
        self.workspace.borrow_mut().take_show_card_request()
    }

    pub fn take_back_request(&self) -> bool {
        self.workspace.borrow_mut().take_back_request()
    }

    pub fn take_navigation_requests(&self) -> Vec<TeamNavigationRequest> {
        self.workspace.borrow_mut().take_navigation_requests()
    }

    pub fn request_show_card(&self) {
        self.workspace.borrow_mut().request_show_card();
    }

    pub fn request_open_sheet(&self, sheet_id: impl Into<String>) {
        self.workspace.borrow_mut().request_open_sheet(sheet_id);
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn render_errors(&self) -> &[String] {
        &self.render_errors
    }

    pub fn preview_status(&self) -> &str {
        &self.preview_status
    }

    /// Render the currently selected saved team at exactly 1708×960.
    pub fn render_png(&mut self) -> Result<image::RgbaImage, String> {
        let input = self
            .workspace
            .borrow()
            .selected_card_input()
            .ok_or_else(|| "Select a team before rendering its card.".to_owned())?;
        let report = TeamCardRenderer::render_detailed(&input)?;
        self.render_errors = report.errors;
        self.preview_status = format!(
            "{} Pokémon · 1708 × 960 PNG{}",
            input.slots.iter().flatten().count(),
            if input.trainer_image_path.is_some() {
                ""
            } else {
                " · no trainer image"
            }
        );
        Ok(report.image)
    }

    pub fn png_bytes(&mut self) -> Result<Vec<u8>, String> {
        let image = self.render_png()?;
        TeamCardRenderer::encode_png(&image)
    }

    pub fn export_png(&mut self, path: impl AsRef<Path>) -> Result<(), String> {
        let image = self.render_png()?;
        TeamCardRenderer::save_png(&image, path)
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let mut cache = std::mem::take(&mut self.image_cache);
        self.ui_with_image_cache(ui, &mut cache);
        self.image_cache = cache;
    }

    /// Integration variant allowing the shell to own the common texture cache.
    pub fn ui_with_image_cache(&mut self, ui: &mut Ui, cache: &mut ImageTextureCache) {
        // Pick up sheet edits made elsewhere before drawing linked values.
        self.workspace.borrow_mut().refresh_all_slots();
        let (teams, selected, sheets, revision) = {
            let workspace = self.workspace.borrow();
            (
                workspace.records().to_vec(),
                workspace.selected_team().cloned(),
                workspace.sheets().to_vec(),
                workspace.revision(),
            )
        };
        let selected_id = selected.as_ref().map(|team| team.id.clone());
        if self.name_draft_id != selected_id {
            self.name_draft_id = selected_id.clone();
            self.name_draft = selected
                .as_ref()
                .map(|team| team.name.clone())
                .unwrap_or_default();
        }
        if self
            .pending_delete
            .as_ref()
            .is_some_and(|id| !teams.iter().any(|team| team.id == *id))
        {
            self.pending_delete = None;
        }

        let mut actions = Vec::new();
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Team Manager").heading().strong());
            if ui.button("+ New team").clicked() {
                actions.push(ManagerAction::New);
            }
            if ui
                .add_enabled(selected.is_some(), egui::Button::new("Duplicate"))
                .clicked()
            {
                actions.push(ManagerAction::Duplicate);
            }
            if ui
                .add_enabled(selected.is_some(), egui::Button::new("Show selected card"))
                .clicked()
            {
                actions.push(ManagerAction::ShowSelectedCard);
            }
            if ui.button("Card for any team…").clicked() {
                actions.push(ManagerAction::ShowAdHocCard);
            }
        });
        ui.add_space(SPACING_SM);

        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_min_width(190.0);
                ui.label(RichText::new("Teams").strong());
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("team-manager-list")
                    .max_height(420.0)
                    .show(ui, |ui| {
                        for team in &teams {
                            let active = selected_id.as_deref() == Some(team.id.as_str());
                            let dirty = self.workspace.borrow().is_dirty_id(&team.id);
                            let label = format!(
                                "{}{}",
                                team.display_name(),
                                if dirty { " •" } else { "" }
                            );
                            if ui.selectable_label(active, label).clicked() {
                                actions.push(ManagerAction::Select(team.id.clone()));
                            }
                        }
                    });
            });
            ui.add_space(12.0);
            ui.vertical(|ui| {
                if let Some(team) = selected.as_ref() {
                    self.show_manager_editor(ui, cache, team, &sheets, revision, &mut actions);
                } else {
                    card(ui, |ui| {
                        ui.label(RichText::new("No team selected").strong());
                        ui.label(
                            "Create a team to group up to six saved sheets, or compose an unsaved card for a rival or NPC.",
                        );
                        if ui.button("+ Create a team").clicked() {
                            actions.push(ManagerAction::New);
                        }
                    });
                }
            });
        });

        for action in actions {
            self.apply_action(action);
        }
        self.show_messages(ui);
    }

    fn show_manager_editor(
        &mut self,
        ui: &mut Ui,
        cache: &mut ImageTextureCache,
        team: &TeamRecord,
        sheets: &[SheetRecord],
        revision: u64,
        actions: &mut Vec<ManagerAction>,
    ) {
        let team_id = team.id.clone();
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Team name");
                let response = ui.add(
                    TextEdit::singleline(&mut self.name_draft)
                        .hint_text("Required to save")
                        .desired_width(220.0),
                );
                if response.lost_focus()
                    && ui.input(|input| input.key_pressed(egui::Key::Enter))
                {
                    actions.push(ManagerAction::Rename(team_id.clone(), self.name_draft.clone()));
                }
                if ui.button("Rename").clicked() {
                    actions.push(ManagerAction::Rename(team_id.clone(), self.name_draft.clone()));
                }
                ui.label("Theme");
                let mut theme = team.selected_type.clone();
                egui::ComboBox::from_id_salt(("team-theme", &team_id))
                    .selected_text(&theme)
                    .show_ui(ui, |ui| {
                        for candidate in THEME_TYPES {
                            if ui.selectable_label(theme == candidate, candidate).clicked() {
                                theme = candidate.to_owned();
                                actions.push(ManagerAction::Theme(team_id.clone(), theme.clone()));
                            }
                        }
                    });
                if ui.button("Save").clicked() {
                    actions.push(ManagerAction::Rename(team_id.clone(), self.name_draft.clone()));
                    self.notice = Some(
                        "Team changes are ready for the persistence provider; call mark_saved after writing."
                            .to_owned(),
                    );
                }
                if ui.button("Delete").clicked() {
                    self.pending_delete = Some(team_id.clone());
                }
            });
            ui.label(
                RichText::new(if self.workspace.borrow().is_dirty_id(&team_id) {
                    "Unsaved changes…"
                } else {
                    "Saved snapshot"
                })
                .small()
                .weak(),
            );
            let occupied = team.slots.iter().flatten().count();
            ui.label(
                RichText::new(format!(
                    "{occupied} / {TEAM_SIZE} Pokémon — {} sheet(s) available.",
                    sheets.len()
                ))
                .small()
                .weak(),
            );
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.label("Trainer image");
                if ui.button("Choose…").clicked() {
                    actions.push(ManagerAction::ChooseTrainer(team_id.clone()));
                }
                if ui.button("Remove").clicked() {
                    actions.push(ManagerAction::Trainer(team_id.clone(), None));
                }
                ui.label(team.trainer_image_path.as_deref().unwrap_or("No image"));
            });
        });
        ui.add_space(SPACING_SM);

        if self.pending_delete.as_deref() == Some(team_id.as_str()) {
            card(ui, |ui| {
                ui.colored_label(
                    context_palette(ui.ctx()).error,
                    format!(
                        "Delete the team \"{}\"? The sheets themselves are kept.",
                        team.name
                    ),
                );
                ui.horizontal(|ui| {
                    if ui.button("Confirm delete").clicked() {
                        actions.push(ManagerAction::Delete(team_id.clone()));
                    }
                    if ui.button("Cancel").clicked() {
                        self.pending_delete = None;
                    }
                });
            });
            ui.add_space(SPACING_SM);
        }

        egui::Grid::new(("team-slots", &team_id))
            .num_columns(2)
            .spacing(egui::vec2(12.0, 12.0))
            .show(ui, |ui| {
                for index in 0..TEAM_SIZE {
                    let slot = team.slots.get(index).cloned().flatten();
                    self.show_manager_slot(
                        ui,
                        cache,
                        (&team_id, index),
                        slot.as_ref(),
                        sheets,
                        actions,
                    );
                    if index % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
        ui.add_space(SPACING_SM);
        self.show_preview(ui, revision, &team_id, actions);
    }

    fn show_manager_slot(
        &mut self,
        ui: &mut Ui,
        cache: &mut ImageTextureCache,
        slot_position: (&str, usize),
        slot: Option<&TeamSlot>,
        sheets: &[SheetRecord],
        actions: &mut Vec<ManagerAction>,
    ) {
        let (team_id, index) = slot_position;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("#{}", index + 1)).strong());
                let pokemon_name = slot.map(|slot| slot.pokemon_name.as_str()).unwrap_or("");
                let path = self
                    .workspace
                    .borrow()
                    .resolve_sprite(pokemon_name, slot.is_some_and(|slot| slot.is_mega));
                show_sprite_fallback(ui, cache, path.as_deref(), pokemon_name, 64.0);
                ui.vertical(|ui| {
                    let selected_id = slot.and_then(|slot| slot.card_id.clone());
                    let selected_text = selected_id
                        .as_deref()
                        .and_then(|id| sheets.iter().find(|sheet| sheet.id == id))
                        .map(SheetRecord::display_name)
                        .unwrap_or_else(|| "Choose a sheet…".to_owned());
                    let mut chosen = None;
                    egui::ComboBox::from_id_salt(("team-slot-sheet", team_id, index))
                        .selected_text(selected_text)
                        .show_ui(ui, |ui| {
                            for sheet in sheets {
                                if ui
                                    .selectable_label(
                                        selected_id.as_deref() == Some(sheet.id.as_str()),
                                        sheet.display_name(),
                                    )
                                    .clicked()
                                {
                                    chosen = Some(sheet.id.clone());
                                }
                            }
                        });
                    if let Some(sheet_id) = chosen {
                        actions.push(ManagerAction::FillSlot(team_id.to_owned(), index, sheet_id));
                    }
                    ui.label(RichText::new(slot_display_name(slot)).strong());
                    let meta = slot_meta(slot);
                    if !meta.is_empty() {
                        ui.label(RichText::new(meta).small().weak());
                    }
                    ui.horizontal_wrapped(|ui| {
                        let mut mega = slot.is_some_and(|slot| slot.is_mega);
                        if ui
                            .add_enabled(slot.is_some(), egui::Checkbox::new(&mut mega, "Mega"))
                            .changed()
                        {
                            actions.push(ManagerAction::Mega(team_id.to_owned(), index, mega));
                        }
                        if ui.button("Clear").clicked() {
                            actions.push(ManagerAction::ClearSlot(team_id.to_owned(), index));
                        }
                        let can_open = slot
                            .and_then(|slot| slot.card_id.as_deref())
                            .is_some_and(|id| sheets.iter().any(|sheet| sheet.id == id));
                        if ui
                            .add_enabled(can_open, egui::Button::new("Open sheet"))
                            .clicked()
                            && let Some(sheet_id) = slot.and_then(|slot| slot.card_id.clone())
                        {
                            actions.push(ManagerAction::OpenSheet(sheet_id));
                        }
                    });
                    if self.workspace.borrow().is_missing_sheet(team_id, index) {
                        ui.colored_label(
                            context_palette(ui.ctx()).error,
                            "The linked sheet no longer exists.",
                        );
                    }
                });
            });
        });
    }

    fn show_preview(
        &mut self,
        ui: &mut Ui,
        revision: u64,
        team_id: &str,
        actions: &mut Vec<ManagerAction>,
    ) {
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("PNG card").size(17.0).strong());
                if ui.button("Export PNG…").clicked() {
                    actions.push(ManagerAction::Export(team_id.to_owned()));
                }
            });
            if self.preview_revision != Some(revision) || self.preview.is_none() {
                match self.render_png() {
                    Ok(image) => {
                        self.preview = Some(texture_from_image(ui, "team-manager-preview", &image));
                        self.preview_revision = Some(revision);
                    }
                    Err(error) => {
                        self.error = Some(error);
                        self.preview = None;
                        self.preview_revision = Some(revision);
                    }
                }
            }
            ui.label(RichText::new(self.preview_status.clone()).small().weak());
            for error in self.render_errors.clone() {
                ui.colored_label(context_palette(ui.ctx()).error, error);
            }
            if let Some(texture) = &self.preview {
                let available_width = ui.available_width();
                let width = if available_width.is_nan() {
                    160.0
                } else {
                    available_width.clamp(160.0, 854.0)
                };
                let height = width * 960.0 / 1708.0;
                ui.add(
                    egui::Image::from_texture(texture)
                        .fit_to_exact_size(egui::vec2(width, height))
                        .alt_text("Team card PNG preview"),
                );
            }
        });
    }

    fn apply_action(&mut self, action: ManagerAction) {
        let result: Result<(), String> = (|| match action {
            ManagerAction::New => {
                self.workspace.borrow_mut().new_team();
                Ok(())
            }
            ManagerAction::Select(id) => {
                self.workspace.borrow_mut().select_team(&id);
                Ok(())
            }
            ManagerAction::Duplicate => {
                let id = self
                    .workspace
                    .borrow()
                    .selected_team_id()
                    .map(str::to_owned);
                if let Some(id) = id {
                    self.workspace.borrow_mut().duplicate_team(&id);
                }
                Ok(())
            }
            ManagerAction::Rename(id, name) => self
                .workspace
                .borrow_mut()
                .rename_team(&id, &name)
                .map(|_| ())
                .map_err(|error| error.to_string()),
            ManagerAction::Theme(id, theme) => self
                .workspace
                .borrow_mut()
                .set_team_theme(&id, &theme)
                .map(|_| ())
                .map_err(|error| error.to_string()),
            ManagerAction::Trainer(id, path) => self
                .workspace
                .borrow_mut()
                .set_trainer_image(&id, path)
                .map(|_| ())
                .map_err(|error| error.to_string()),
            ManagerAction::ChooseTrainer(id) => {
                let options = FileDialogOptions::new()
                    .with_title("Choose a trainer image")
                    .with_filter(FileFilter::images());
                if let Some(path) = FileDialogs.open_file(&options) {
                    self.workspace
                        .borrow_mut()
                        .set_trainer_image_path(&id, Some(path))
                        .map(|_| ())
                        .map_err(|error| error.to_string())?;
                }
                Ok(())
            }
            ManagerAction::FillSlot(id, index, sheet) => self
                .workspace
                .borrow_mut()
                .fill_slot(&id, index, &sheet)
                .map(|_| ())
                .map_err(|error| error.to_string()),
            ManagerAction::ClearSlot(id, index) => self
                .workspace
                .borrow_mut()
                .clear_slot(&id, index)
                .map(|_| ())
                .map_err(|error| error.to_string()),
            ManagerAction::Mega(id, index, mega) => self
                .workspace
                .borrow_mut()
                .set_slot_mega(&id, index, mega)
                .map(|_| ())
                .map_err(|error| error.to_string()),
            ManagerAction::OpenSheet(id) => {
                self.workspace.borrow_mut().request_open_sheet(id);
                Ok(())
            }
            ManagerAction::ShowSelectedCard => {
                self.workspace.borrow_mut().show_selected_card();
                Ok(())
            }
            ManagerAction::ShowAdHocCard => {
                self.workspace.borrow_mut().show_ad_hoc_card();
                Ok(())
            }
            ManagerAction::Delete(id) => {
                self.workspace.borrow_mut().delete_team(&id);
                self.pending_delete = None;
                Ok(())
            }
            ManagerAction::Export(id) => {
                let team_name = self
                    .workspace
                    .borrow()
                    .team(&id)
                    .map(|team| team.name.clone())
                    .unwrap_or_else(|| "My Team".to_owned());
                let options = FileDialogOptions::new()
                    .with_title("Export team card")
                    .with_file_name(format!("{}.png", export_base_name(&team_name)))
                    .with_filter(FileFilter::new("PNG", ["png"]));
                if let Some(path) = FileDialogs.save_file(&options) {
                    self.export_png(&path)?;
                    self.notice = Some(format!("Team card exported to {}.", path.display()));
                }
                Ok(())
            }
        })();
        let succeeded = result.is_ok();
        match result {
            Ok(()) => self.error = None,
            Err(error) => self.error = Some(error),
        }
        if succeeded {
            self.preview_revision = None;
        }
    }

    fn show_messages(&mut self, ui: &mut Ui) {
        if let Some(error) = self.error.clone() {
            ui.colored_label(context_palette(ui.ctx()).error, error);
        }
        if let Some(notice) = self.notice.clone() {
            ui.colored_label(context_palette(ui.ctx()).success, notice);
        }
    }
}

#[derive(Clone, Debug)]
enum ManagerAction {
    New,
    Select(String),
    Duplicate,
    Rename(String, String),
    Theme(String, String),
    Trainer(String, Option<String>),
    ChooseTrainer(String),
    FillSlot(String, usize, String),
    ClearSlot(String, usize),
    Mega(String, usize, bool),
    OpenSheet(String),
    ShowSelectedCard,
    ShowAdHocCard,
    Delete(String),
    Export(String),
}

fn export_base_name(name: &str) -> String {
    let normalized = ImageResolver::normalize_base_name(name);
    if normalized.is_empty() {
        "pokemon_team_card".to_owned()
    } else {
        normalized
    }
}

pub(crate) fn texture_from_image(ui: &Ui, name: &str, image: &image::RgbaImage) -> TextureHandle {
    let color = egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    );
    ui.ctx()
        .load_texture(name, color, egui::TextureOptions::LINEAR)
}

/// Draw a sprite or a labeled fallback and show an inline error, if any.
pub(crate) fn show_sprite_fallback(
    ui: &mut Ui,
    cache: &mut ImageTextureCache,
    path: Option<&Path>,
    pokemon_name: &str,
    size: f32,
) -> Option<String> {
    let colors = context_palette(ui.ctx());
    let mut error = None;
    egui::Frame::NONE
        .fill(colors.surface_alt)
        .stroke(egui::Stroke::new(1.0, colors.border))
        .corner_radius(egui::CornerRadius::same(CARD_CORNER_RADIUS))
        .inner_margin(egui::Margin::same(4))
        .show(ui, |ui| {
            ui.allocate_ui(egui::vec2(size, size), |ui| {
                ui.centered_and_justified(|ui| {
                    if let Some(path) = path {
                        match cache.get(ui.ctx(), path, DEFAULT_DECODE_WIDTH) {
                            Ok(texture) => {
                                let _ = ui.add(
                                    egui::Image::from_texture(&texture)
                                        .max_size(egui::vec2(size, size))
                                        .alt_text(format!("{pokemon_name} sprite")),
                                );
                            }
                            Err(decode_error) => {
                                error = Some(decode_error.to_string());
                                ui.label(RichText::new("No image").color(colors.error));
                            }
                        }
                    } else {
                        if !pokemon_name.trim().is_empty() {
                            error = Some(format!(
                                "No sprite artwork is available for {pokemon_name}."
                            ));
                        }
                        ui.label(RichText::new("◉").size(size * 0.35).weak());
                        ui.label(
                            RichText::new(if pokemon_name.trim().is_empty() {
                                "Empty"
                            } else {
                                "No image"
                            })
                            .small()
                            .weak(),
                        );
                    }
                });
            });
        });
    if let Some(message) = &error {
        ui.colored_label(colors.error, RichText::new(message).small());
    }
    error
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::team_card::TeamCardPage;
    use pokemon_rpg_studio_core::models::PokemonSpecies;

    fn team(id: &str, name: &str) -> TeamRecord {
        TeamRecord {
            id: id.to_owned(),
            name: name.to_owned(),
            ..TeamRecord::default()
        }
    }

    fn sheet(id: &str, pokemon: &str, nickname: &str, level: f64, rarity: &str) -> SheetRecord {
        let mut sheet = SheetRecord {
            id: id.to_owned(),
            pokemon_name: pokemon.to_owned(),
            nickname: nickname.to_owned(),
            ..SheetRecord::default()
        };
        sheet.state.level = level;
        sheet.state.rarity = rarity.to_owned();
        sheet
    }

    fn data() -> GameData {
        let mut data = GameData::default();
        data.pokemon = vec![
            PokemonSpecies {
                name: "Pikachu".to_owned(),
                pokemon_types: vec!["Electric".to_owned()],
                ..PokemonSpecies::default()
            },
            PokemonSpecies {
                name: "Bulbasaur".to_owned(),
                pokemon_types: vec!["Grass".to_owned(), "Poison".to_owned()],
                ..PokemonSpecies::default()
            },
        ];
        data.rebuild_indexes();
        data
    }

    #[test]
    fn shared_workspace_connects_pages_but_new_pages_are_independent() {
        let shared = TeamWorkspace::new_shared();
        let mut manager = TeamsPage::with_workspace(Rc::clone(&shared));
        let mut card = TeamCardPage::with_workspace(Rc::clone(&shared));
        manager.set_teams(vec![team("team-a", "Alpha")]);
        manager.set_sheets(vec![sheet("sheet-a", "Pikachu", "Sparks", 12.5, "Shiny")]);
        manager.set_data(data());

        assert_eq!(card.records().len(), 1);
        assert_eq!(card.selected_team().unwrap().id, "team-a");
        assert!(card.load_selected_team());
        card.set_card_name("Rival team");
        assert_eq!(card.card_mode(), TeamCardMode::AdHoc);
        assert_eq!(card.card_team().name, "Rival team");
        assert_eq!(manager.selected_team().unwrap().name, "Alpha");
        assert!(!manager.is_dirty(), "card edits must not dirty saved teams");

        let independent = TeamsPage::new();
        assert!(independent.records().is_empty());
        assert!(!Rc::ptr_eq(&shared, &independent.workspace()));
    }

    #[test]
    fn slots_normalize_fill_refresh_and_preserve_mega() {
        let mut original = team("team-a", "Alpha");
        original.slots = vec![None, None, None, None, None, None, None, None];
        let mut workspace = TeamWorkspace::with_records(vec![original]);
        assert_eq!(workspace.records()[0].slots.len(), TEAM_SIZE);
        assert_eq!(normalized_slots(vec![None]).len(), TEAM_SIZE);

        workspace.set_sheets(vec![sheet("sheet-a", "Pikachu", "Sparks", 12.5, "Shiny")]);
        assert!(workspace.fill_slot("team-a", 0, "sheet-a").unwrap());
        let slot = workspace.records()[0].slots[0].as_ref().unwrap();
        assert_eq!(slot.card_id.as_deref(), Some("sheet-a"));
        assert_eq!(slot.pokemon_name, "Pikachu");
        assert_eq!(slot.nickname, "Sparks");
        assert_eq!(slot.level, "12.5");
        assert_eq!(slot.rarity, "shiny");
        assert!(!slot.is_mega);

        assert!(workspace.set_slot_mega("team-a", 0, true).unwrap());
        workspace.set_sheets(vec![sheet("sheet-a", "Pikachu", "Sparks", 13.0, "Platine")]);
        assert!(workspace.refresh_team_slots("team-a").unwrap());
        let slot = workspace.records()[0].slots[0].as_ref().unwrap();
        assert_eq!(slot.level, "13");
        assert_eq!(slot.rarity, "platine");
        assert!(slot.is_mega);

        workspace.set_sheets(Vec::new());
        assert!(workspace.is_missing_sheet("team-a", 0));
        assert!(!workspace.refresh_team_slots("team-a").unwrap());
        assert!(workspace.records()[0].slots[0].is_some());

        assert!(workspace.clear_slot("team-a", 0).unwrap());
        assert!(!workspace.set_slot_mega("team-a", 0, true).unwrap());
        assert!(workspace.records()[0].slots[0].is_none());
    }

    #[test]
    fn create_rename_duplicate_theme_trainer_and_delete_are_workspace_operations() {
        let mut workspace = TeamWorkspace::new();
        let id = workspace.create_team("  Alpha  ");
        assert_eq!(workspace.team(&id).unwrap().name, "Alpha");
        assert_eq!(workspace.team(&id).unwrap().slots.len(), TEAM_SIZE);
        assert!(workspace.is_dirty_id(&id));
        assert!(workspace.rename_team(&id, "   ").is_err());
        assert!(workspace.rename_team(&id, "Renamed").unwrap());
        assert!(workspace.set_team_theme(&id, "Sound").unwrap());
        assert!(
            workspace
                .set_trainer_image(&id, Some(" trainer.png ".to_owned()))
                .unwrap()
        );
        let duplicate = workspace.duplicate_team(&id).expect("duplicate ID");
        assert_ne!(id, duplicate);
        assert_eq!(workspace.team(&duplicate).unwrap().name, "Renamed (copy)");
        assert_eq!(workspace.selected_team_id(), Some(duplicate.as_str()));
        assert_eq!(
            workspace.team(&duplicate).unwrap().slots,
            workspace.team(&id).unwrap().slots
        );
        assert!(workspace.delete_team(&id));
        assert!(workspace.is_deleted(&id));
    }

    #[test]
    fn dirty_and_deleted_ids_are_tracked_per_record() {
        let mut workspace =
            TeamWorkspace::with_records(vec![team("team-a", "Alpha"), team("team-b", "Beta")]);
        assert!(!workspace.is_dirty());
        workspace.rename_team("team-a", "Renamed").unwrap();
        workspace.set_team_theme("team-b", "Water").unwrap();
        assert!(workspace.is_dirty_id("team-a"));
        assert!(workspace.is_dirty_id("team-b"));
        assert_eq!(workspace.dirty_records().len(), 2);

        workspace.mark_saved("team-a");
        assert!(!workspace.is_dirty_id("team-a"));
        assert!(workspace.is_dirty_id("team-b"));
        assert!(workspace.delete_team("team-a"));
        assert!(workspace.is_deleted("team-a"));
        assert!(!workspace.is_dirty_id("team-a"));
        workspace.mark_deleted_saved("team-a");
        assert!(!workspace.is_deleted("team-a"));

        assert!(workspace.delete_team("team-b"));
        assert!(workspace.has_deletions());
        workspace.mark_clean();
        assert!(!workspace.is_dirty());
        assert!(!workspace.has_deletions());
    }

    #[test]
    fn navigation_requests_are_shared_and_drained() {
        let shared = TeamWorkspace::new_shared();
        let manager = TeamsPage::with_workspace(Rc::clone(&shared));
        let card = TeamCardPage::with_workspace(Rc::clone(&shared));
        manager.request_open_sheet("sheet-a");
        manager.request_show_card();
        card.request_back();

        assert_eq!(
            manager.take_open_sheet_request().as_deref(),
            Some("sheet-a")
        );
        assert!(card.take_show_card_request());
        assert!(manager.take_back_request());
        assert!(!card.take_show_card_request());
        assert!(!manager.take_back_request());
        assert!(shared.borrow().navigation_requests().is_empty());
    }

    #[test]
    fn free_level_input_is_clamped_and_normalized() {
        assert_eq!(normalize_level_input("12,5"), "12.5");
        assert_eq!(normalize_level_input("12.345"), "12.34");
        assert_eq!(normalize_level_input("999"), "150");
        assert_eq!(normalize_level_input("150.5"), "150");
        assert_eq!(normalize_level_input(".5"), "0.5");
        assert_eq!(normalize_level_input("abc"), "");
    }
}
