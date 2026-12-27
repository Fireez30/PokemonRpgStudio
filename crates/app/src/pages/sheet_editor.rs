//! Character-sheet builder and live sheet preview.
//!
//! The page owns an in-memory [`SheetRecord`] draft, but deliberately owns no
//! library or store. Save, auto-save, and close operations are explicit
//! requests for the application shell. Taking a save request transfers that
//! snapshot to the shell; only [`SheetEditorPage::mark_saved`] records the
//! shell's persistence acknowledgement. This page never writes sheet files.

use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{RichText, Ui};
use pokemon_rpg_studio_core::data::{GameData, ImageResolver};
use pokemon_rpg_studio_core::models::{
    AbilityRef, LearnsetMove, MoveData, PokemonSpecies, RolledNature, SheetRecord, SheetState, Stat,
};
use pokemon_rpg_studio_core::rules::{SheetIssues, SheetRules, SheetValidation};
use rand::Rng;

use crate::services::{DEFAULT_DECODE_WIDTH, ImageTextureCache};
use crate::theme::{SPACING_SM, context_palette};
use crate::widgets::{class_badge, section as ui_section, type_badges};

/// Delay before an eligible edit becomes an auto-save request.
pub const AUTO_SAVE_DELAY: Duration = Duration::from_millis(1_500);

/// Ability groups edited on a sheet. Custom sections share `custom_abilities`
/// in the persisted model, while the UI still displays each section separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AbilityTier {
    Base,
    Advanced,
    High,
    Custom,
    Extra,
}

impl AbilityTier {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Base => "Base",
            Self::Advanced => "Advanced",
            Self::High => "High",
            Self::Custom => "Custom",
            Self::Extra => "Extra",
        }
    }
}

/// The four editable move lists. Only the last three can be locked onto the
/// final move table; level-up moves are always included in their chosen order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MoveKind {
    LevelUp,
    Egg,
    Tutor,
    Tm,
}

impl MoveKind {
    pub const ALL: [Self; 4] = [Self::LevelUp, Self::Egg, Self::Tutor, Self::Tm];

    pub const fn label(self) -> &'static str {
        match self {
            Self::LevelUp => "Level-up moves",
            Self::Egg => "Egg moves",
            Self::Tutor => "Tutor moves",
            Self::Tm => "TM moves",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::LevelUp => "level",
            Self::Egg => "egg",
            Self::Tutor => "tutor",
            Self::Tm => "tm",
        }
    }
}

/// Why a shell was asked to persist a sheet snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetSaveReason {
    Manual,
    Auto,
    Done,
}

/// An exact, revisioned snapshot handed to the persistence shell.
///
/// `original_id` is `None` for a new sheet until the shell acknowledges the
/// first save. `record.id` is already stable and can be used for the new file.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetSaveRequest {
    pub record: SheetRecord,
    pub original_id: Option<String>,
    pub is_new: bool,
    pub reason: SheetSaveReason,
    /// Editor revision. A late handoff cannot clear edits made after it was queued.
    pub revision: u64,
}

/// Navigation handoff for Done or Cancel.
///
/// When `pending_save_revision` is set, the shell should finish that save
/// before navigating. Cancel sets `discard_changes`; no request is executed by
/// this page itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetCloseRequest {
    pub record_id: Option<String>,
    pub original_id: Option<String>,
    pub discard_changes: bool,
    pub pending_save_revision: Option<u64>,
}

/// One selectable ability and its reference-data effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AbilityOption {
    pub name: String,
    pub effect: String,
    pub selected: bool,
}

/// One displayed ability tier. `section` is set for species-specific custom
/// sections and `None` for the standard tiers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AbilityTierView {
    pub tier: AbilityTier,
    pub section: Option<String>,
    pub label: String,
    pub note: String,
    pub options: Vec<AbilityOption>,
}

/// One learnset choice shown by the move pickers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveOption {
    pub name: String,
    pub label: String,
    pub types: Vec<String>,
    pub level: Option<i32>,
    pub early: bool,
}

/// Resolved details and live roll for one editable move row.
#[derive(Clone, Debug, PartialEq)]
pub struct MoveRowView {
    pub kind: MoveKind,
    pub move_data: MoveData,
    pub final_roll: String,
    pub db_buff: i32,
    pub locked: bool,
    pub can_lock: bool,
    pub can_have_db_buff: bool,
}

/// Physical, special, and speed evades derived from final stats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EvadePreview {
    pub physical: i32,
    pub special: i32,
    pub speed: i32,
}

/// All derived values refreshed from the current draft and data snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetEditorPreview {
    pub available_points: i32,
    pub stat_buffs: Option<BTreeMap<String, i32>>,
    /// Final stats appear when the build is ready, matching the reference:
    /// level and nature are set and no level-up points remain.
    pub final_stats: Option<BTreeMap<String, i32>>,
    pub hit_points: Option<i32>,
    pub evades: Option<EvadePreview>,
    pub tutor_points: i32,
    pub tutor_points_earned: i32,
    pub moves: Vec<MoveData>,
    pub issues: SheetIssues,
    pub is_complete: bool,
}

/// Conversion accepted by [`SheetEditorPage::set_image_resolver`].
pub trait IntoSheetEditorImageResolver {
    fn into_sheet_editor_image_resolver(self) -> Arc<ImageResolver>;
}

impl IntoSheetEditorImageResolver for ImageResolver {
    fn into_sheet_editor_image_resolver(self) -> Arc<ImageResolver> {
        Arc::new(self)
    }
}

impl IntoSheetEditorImageResolver for Arc<ImageResolver> {
    fn into_sheet_editor_image_resolver(self) -> Arc<ImageResolver> {
        self
    }
}

impl IntoSheetEditorImageResolver for &ImageResolver {
    fn into_sheet_editor_image_resolver(self) -> Arc<ImageResolver> {
        Arc::new(ImageResolver::new(self.images_dir()))
    }
}

#[derive(Clone, Debug)]
struct EditorDraft {
    record: SheetRecord,
    original: Option<SheetRecord>,
    original_id: Option<String>,
    dirty: bool,
    revision: u64,
}

#[derive(Debug)]
struct EditorUiState {
    auto_save: bool,
    save_status: String,
    error: Option<String>,
    notice: Option<String>,
    last_edit: Option<Instant>,
    species_search: String,
    species_picker_open: bool,
    ability_search: String,
    ability_picker_open: bool,
    ability_checked: BTreeSet<String>,
    selected_moves: BTreeMap<MoveKind, String>,
    show_early_moves: bool,
}

impl Default for EditorUiState {
    fn default() -> Self {
        Self {
            auto_save: true,
            save_status: "No sheet open.".to_owned(),
            error: None,
            notice: None,
            last_edit: None,
            species_search: String::new(),
            species_picker_open: false,
            ability_search: String::new(),
            ability_picker_open: false,
            ability_checked: BTreeSet::new(),
            selected_moves: BTreeMap::new(),
            show_early_moves: false,
        }
    }
}

#[derive(Clone, Debug)]
struct SaveHandoff {
    request: SheetSaveRequest,
    previous_dirty: bool,
}

/// Egui sheet editor with an owned data snapshot and explicit shell handoffs.
pub struct SheetEditorPage {
    data: GameData,
    draft: Option<EditorDraft>,
    image_resolver: Option<Arc<ImageResolver>>,
    image_cache: ImageTextureCache,
    ui_state: EditorUiState,
    save_requests: VecDeque<SheetSaveRequest>,
    auto_save_requests: VecDeque<SheetSaveRequest>,
    close_requests: VecDeque<SheetCloseRequest>,
    last_handoff: Option<SaveHandoff>,
}

impl Default for SheetEditorPage {
    fn default() -> Self {
        Self::new()
    }
}

impl SheetEditorPage {
    pub fn new() -> Self {
        Self {
            data: GameData::default(),
            draft: None,
            image_resolver: None,
            image_cache: ImageTextureCache::new(),
            ui_state: EditorUiState::default(),
            save_requests: VecDeque::new(),
            auto_save_requests: VecDeque::new(),
            close_requests: VecDeque::new(),
            last_handoff: None,
        }
    }

    /// Install reference data without reading or writing any files. An open
    /// draft is retained so a data refresh cannot silently discard edits.
    pub fn set_data(&mut self, data: GameData) {
        self.data = data;
        self.image_cache.clear();
        if let Some(resolver) = &self.image_resolver {
            resolver.clear_cache();
        }
        self.ui_state.selected_moves.clear();
        self.ui_state.ability_checked.clear();
    }

    pub fn set_data_ref(&mut self, data: &GameData) {
        self.set_data(data.clone());
    }

    pub fn data(&self) -> &GameData {
        &self.data
    }

    /// Mutate the owned reference snapshot. Call [`Self::refresh_data`] after
    /// changing names or list membership so lookup indexes are rebuilt.
    pub fn data_mut(&mut self) -> &mut GameData {
        &mut self.data
    }

    pub fn refresh_data(&mut self) {
        self.data.rebuild_indexes();
        self.image_cache.clear();
    }

    pub fn set_image_resolver<R>(&mut self, resolver: R)
    where
        R: IntoSheetEditorImageResolver,
    {
        self.image_resolver = Some(resolver.into_sheet_editor_image_resolver());
        self.clear_sprite_textures();
    }

    pub fn set_shared_image_resolver(&mut self, resolver: Arc<ImageResolver>) {
        self.set_image_resolver(resolver);
    }

    pub fn set_image_resolver_ref(&mut self, resolver: &ImageResolver) {
        self.set_image_resolver(resolver);
    }

    pub fn clear_image_resolver(&mut self) {
        self.image_resolver = None;
        self.clear_sprite_textures();
    }

    pub fn image_resolver(&self) -> Option<&ImageResolver> {
        self.image_resolver.as_deref()
    }

    pub fn image_cache(&self) -> &ImageTextureCache {
        &self.image_cache
    }

    pub fn image_cache_mut(&mut self) -> &mut ImageTextureCache {
        &mut self.image_cache
    }

    pub fn clear_sprite_textures(&mut self) {
        self.image_cache.clear();
        if let Some(resolver) = &self.image_resolver {
            resolver.clear_cache();
        }
    }

    pub fn resolve_sprite_path(&self, species: &PokemonSpecies) -> Option<PathBuf> {
        self.image_resolver
            .as_deref()
            .and_then(|resolver| resolver.resolve_default(&species.name))
    }

    /// Start a new draft. With a species, website defaults are applied and an
    /// empty nickname is initialized to the species display name. Without one,
    /// level is zero and rarity/card are deliberately unset.
    pub fn start_new(&mut self, species: Option<PokemonSpecies>, folder: impl Into<String>) {
        self.flush_auto_save();
        let folder = folder.into();
        let mut record = SheetRecord {
            folder,
            status: SheetRules::DEFAULT_STATUS.to_owned(),
            ..SheetRecord::default()
        };
        let mut nickname = String::new();
        if let Some(species) = species {
            record.pokemon_name = species.name.clone();
            record.state = SheetRules::new_sheet(&species);
            nickname = species.display_name();
        } else {
            record.state = SheetState {
                rarity: String::new(),
                card: String::new(),
                ..SheetState::default()
            };
        }
        record.nickname = nickname;
        self.install_draft(
            record,
            None,
            "New sheet — pick a Pokémon and a nickname to save it.",
        );
    }

    /// Open a deep clone of an existing record. Unknown extension fields,
    /// timestamps, folder, and the complete play state remain in the draft.
    pub fn open_record(&mut self, record: SheetRecord) {
        self.flush_auto_save();
        let mut record = record;
        if record.state.chosen_pokemon.trim().is_empty() && !record.pokemon_name.trim().is_empty() {
            record.state.chosen_pokemon = record.pokemon_name.clone();
        }
        let original_id = record.id.clone();
        self.install_draft(
            record.clone(),
            Some(record),
            "Editing a cloned record; changes are not saved until the shell acknowledges a request.",
        );
        if let Some(draft) = &mut self.draft {
            draft.original_id = Some(original_id);
        }
    }

    fn install_draft(
        &mut self,
        record: SheetRecord,
        original: Option<SheetRecord>,
        status: impl Into<String>,
    ) {
        let original_id = original.as_ref().map(|record| record.id.clone());
        self.draft = Some(EditorDraft {
            record,
            original,
            original_id,
            dirty: false,
            revision: 0,
        });
        self.last_handoff = None;
        self.reset_ui_for_draft(status.into());
    }

    fn reset_ui_for_draft(&mut self, status: String) {
        let auto_save = self.ui_state.auto_save;
        self.ui_state = EditorUiState {
            auto_save,
            save_status: status,
            ..EditorUiState::default()
        };
    }

    pub fn is_editing(&self) -> bool {
        self.draft.is_some()
    }

    pub fn draft(&self) -> Option<&SheetRecord> {
        self.draft.as_ref().map(|draft| &draft.record)
    }

    /// Mutable access is considered an edit conservatively, because callers
    /// can change any model field directly. All request snapshots still carry
    /// a revision so stale handoffs cannot clear a newer direct edit.
    pub fn draft_mut(&mut self) -> Option<&mut SheetRecord> {
        if self.draft.is_some() {
            self.touch();
        }
        self.draft.as_mut().map(|draft| &mut draft.record)
    }

    pub fn original_record(&self) -> Option<&SheetRecord> {
        self.draft
            .as_ref()
            .and_then(|draft| draft.original.as_ref())
    }

    /// ID of the opened/last acknowledged record, not merely the new draft ID.
    pub fn original_id(&self) -> Option<&str> {
        self.draft
            .as_ref()
            .and_then(|draft| draft.original_id.as_deref())
    }

    pub fn revision(&self) -> Option<u64> {
        self.draft.as_ref().map(|draft| draft.revision)
    }

    pub fn is_dirty(&self) -> bool {
        self.draft.as_ref().is_some_and(|draft| draft.dirty)
    }

    pub fn can_save(&self) -> bool {
        self.draft
            .as_ref()
            .is_some_and(|draft| can_save_record(&draft.record))
    }

    pub fn save_status(&self) -> &str {
        &self.ui_state.save_status
    }

    pub fn error_message(&self) -> Option<&str> {
        self.ui_state.error.as_deref()
    }

    pub fn notice(&self) -> Option<&str> {
        self.ui_state.notice.as_deref()
    }

    pub fn auto_save(&self) -> bool {
        self.ui_state.auto_save
    }

    pub fn set_auto_save(&mut self, enabled: bool) {
        self.ui_state.auto_save = enabled;
        if enabled && self.is_dirty() {
            self.ui_state.last_edit = Some(Instant::now());
        }
        self.update_dirty_status();
    }

    fn touch(&mut self) {
        if self.draft.is_none() {
            return;
        }
        if let Some(draft) = &mut self.draft {
            draft.dirty = true;
            draft.revision = draft.revision.wrapping_add(1);
        }
        self.ui_state.last_edit = Some(Instant::now());
        self.update_dirty_status();
    }

    fn update_dirty_status(&mut self) {
        if self.last_handoff.is_some() || !self.is_editing() {
            return;
        }
        self.ui_state.save_status = if !self.is_dirty() {
            "No unhanded edits. Files are managed by the shell.".to_owned()
        } else if self.can_save() {
            if self.auto_save() {
                "Unsaved changes — auto-save request pending.".to_owned()
            } else {
                "Unsaved changes.".to_owned()
            }
        } else {
            "Not saveable yet — enter a nickname and pick a Pokémon.".to_owned()
        };
    }

    pub fn selected_species(&self) -> Option<&PokemonSpecies> {
        let name = &self.draft.as_ref()?.record.state.chosen_pokemon;
        self.data.find_pokemon(name)
    }

    pub fn species_warning(&self) -> Option<String> {
        let name = &self.draft.as_ref()?.record.state.chosen_pokemon;
        if !name.trim().is_empty() && self.data.find_pokemon(name).is_none() {
            Some(format!(
                "\"{name}\" is not in the Pokédex. Pick a Pokémon to rebuild this sheet."
            ))
        } else {
            None
        }
    }

    pub fn species_search(&self) -> &str {
        &self.ui_state.species_search
    }

    pub fn set_species_search(&mut self, search: impl Into<String>) {
        self.ui_state.species_search = search.into();
        self.ui_state.species_picker_open = true;
    }

    pub fn filtered_species(&self) -> Vec<&PokemonSpecies> {
        filtered_species_for(&self.data, &self.ui_state.species_search)
    }

    /// Select a species and restart its build, retaining nickname, notes,
    /// record extension data, state extension data, folder, and play state.
    pub fn select_species<S>(&mut self, species: S) -> bool
    where
        S: Borrow<PokemonSpecies>,
    {
        let species = species.borrow();
        if self.selected_species().is_some_and(|current| {
            names_equal(&current.name, &species.name)
                && names_equal(
                    &current.name,
                    self.draft
                        .as_ref()
                        .map(|draft| draft.record.state.chosen_pokemon.as_str())
                        .unwrap_or(""),
                )
        }) {
            return true;
        }
        let Some(draft) = &mut self.draft else {
            return false;
        };
        let mut fresh = SheetRules::new_sheet(species);
        fresh.extra = draft.record.state.extra.clone();
        draft.record.state = fresh;
        draft.record.pokemon_name = species.name.clone();
        if draft.record.nickname.trim().is_empty() {
            draft.record.nickname = species.display_name();
        }
        self.ui_state.selected_moves.clear();
        self.ui_state.ability_checked.clear();
        self.touch();
        true
    }

    pub fn select_species_by_name(&mut self, name: &str) -> bool {
        let Some(species) = self.data.find_pokemon(name).cloned() else {
            self.ui_state.error = Some(format!("No Pokémon named \"{name}\" is loaded."));
            return false;
        };
        self.select_species(&species)
    }

    pub fn set_nickname(&mut self, value: impl Into<String>) {
        let value = value.into();
        let Some(draft) = &mut self.draft else {
            return;
        };
        if draft.record.nickname == value {
            return;
        }
        draft.record.nickname = value;
        self.touch();
    }

    pub fn set_notes(&mut self, value: impl Into<String>) {
        let value = value.into();
        let Some(draft) = &mut self.draft else {
            return;
        };
        if draft.record.notes == value {
            return;
        }
        draft.record.notes = value;
        self.touch();
    }

    pub fn set_status(&mut self, value: impl Into<String>) {
        let value = value.into();
        let Some(draft) = &mut self.draft else {
            return;
        };
        if draft.record.status == value {
            return;
        }
        draft.record.status = value;
        self.touch();
    }

    /// Set a finite fractional level, rounded to two decimals and clamped to
    /// 1...=150. XP and loyalty are independent values and are not recalculated.
    pub fn set_level(&mut self, value: f64) {
        if !value.is_finite() {
            return;
        }
        let value =
            (value.clamp(1.0, SheetRules::MAX_LEVEL as f64) * 100.0).round_ties_even() / 100.0;
        let value = value.clamp(1.0, SheetRules::MAX_LEVEL as f64);
        let Some(draft) = &mut self.draft else {
            return;
        };
        if draft.record.state.level == value {
            return;
        }
        // Advanced/high abilities are intentionally retained: tutors can teach early.
        draft.record.state.level = value;
        self.touch();
    }

    pub fn set_experience(&mut self, value: i32) {
        let value = value.clamp(0, SheetRules::MAX_EXPERIENCE);
        let Some(draft) = &mut self.draft else {
            return;
        };
        if draft.record.state.experience == value {
            return;
        }
        draft.record.state.set_experience(value);
        self.touch();
    }

    pub fn set_loyalty(&mut self, value: i32) {
        let value = value.clamp(SheetRules::MIN_LOYALTY, SheetRules::MAX_LOYALTY);
        let Some(draft) = &mut self.draft else {
            return;
        };
        if draft.record.state.loyalty == value {
            return;
        }
        draft.record.state.set_loyalty(value);
        self.touch();
    }

    pub fn set_rarity(&mut self, value: impl Into<String>) {
        self.set_state_string(StateString::Rarity, value.into());
    }

    pub fn set_card(&mut self, value: impl Into<String>) {
        self.set_state_string(StateString::Card, value.into());
    }

    pub fn set_gender(&mut self, value: impl Into<String>) {
        self.set_state_string(StateString::Gender, value.into());
    }

    fn set_state_string(&mut self, field: StateString, value: String) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        let state = &mut draft.record.state;
        let current = match field {
            StateString::Rarity => &mut state.rarity,
            StateString::Card => &mut state.card,
            StateString::Gender => &mut state.gender,
            StateString::HeldObject => &mut state.held_object,
            StateString::TutorNotes => &mut state.tutor_notes,
        };
        if *current == value {
            return;
        }
        *current = value;
        self.touch();
    }

    pub fn set_held_object(&mut self, value: impl Into<String>) {
        self.set_state_string(StateString::HeldObject, value.into());
    }

    pub fn set_tutor_notes(&mut self, value: impl Into<String>) {
        self.set_state_string(StateString::TutorNotes, value.into());
    }

    pub fn roll_gender(&mut self) -> Option<String> {
        self.roll_gender_with(&mut rand::thread_rng())
    }

    pub fn roll_gender_with<R>(&mut self, rng: &mut R) -> Option<String>
    where
        R: Rng + ?Sized,
    {
        let species = self.selected_species()?.clone();
        if !self.draft.as_ref()?.record.state.gender.trim().is_empty() {
            return None;
        }
        let gender = SheetRules::roll_gender(&species, rng).to_owned();
        self.set_gender(gender.clone());
        Some(gender)
    }

    pub fn set_nature(&mut self, buffed: &str, lowered: &str) -> bool {
        if !valid_stat_or_empty(buffed) || !valid_stat_or_empty(lowered) {
            return false;
        }
        let Some(draft) = &mut self.draft else {
            return false;
        };
        if draft.record.state.buffed_stat == buffed && draft.record.state.lowered_stat == lowered {
            return true;
        }
        draft.record.state.buffed_stat = buffed.to_owned();
        draft.record.state.lowered_stat = lowered.to_owned();
        self.touch();
        true
    }

    pub fn set_buffed_stat(&mut self, value: &str) -> bool {
        let lowered = self
            .draft
            .as_ref()
            .map(|draft| draft.record.state.lowered_stat.clone())
            .unwrap_or_default();
        self.set_nature(value, &lowered)
    }

    pub fn set_lowered_stat(&mut self, value: &str) -> bool {
        let buffed = self
            .draft
            .as_ref()
            .map(|draft| draft.record.state.buffed_stat.clone())
            .unwrap_or_default();
        self.set_nature(&buffed, value)
    }

    pub fn nature_rolls(&self) -> &[RolledNature] {
        self.draft
            .as_ref()
            .and_then(|draft| draft.record.state.rolled_natures.as_deref())
            .unwrap_or(&[])
    }

    pub fn roll_nature(&mut self) -> Option<RolledNature> {
        self.roll_nature_with(&mut rand::thread_rng())
    }

    pub fn roll_nature_with<R>(&mut self, rng: &mut R) -> Option<RolledNature>
    where
        R: Rng + ?Sized,
    {
        self.selected_species()?;
        let (buffed, lowered) = {
            let draft = self.draft.as_ref()?;
            if draft.record.state.remaining_rolls <= 0 {
                return None;
            }
            SheetRules::roll_nature(rng)
        };
        let rolled = RolledNature::new(buffed, lowered);
        if let Some(draft) = &mut self.draft {
            let state = &mut draft.record.state;
            state.remaining_rolls = (state.remaining_rolls - 1).max(0);
            state
                .rolled_natures
                .get_or_insert_with(Vec::new)
                .push(rolled.clone());
            state.buffed_stat = buffed.to_owned();
            state.lowered_stat = lowered.to_owned();
        }
        self.touch();
        Some(rolled)
    }

    /// Reuse a previous roll without consuming another of the three rolls.
    pub fn pick_rolled_nature(&mut self, index: usize) -> bool {
        let Some(rolled) = self.nature_rolls().get(index).cloned() else {
            return false;
        };
        self.set_nature(&rolled.buffed, &rolled.lowered)
    }

    pub fn available_points(&self) -> Option<i32> {
        let state = &self.draft.as_ref()?.record.state;
        Some(SheetRules::available_points(
            state.level,
            &state.points_by_stat,
        ))
    }

    /// Set nonnegative points without an upper bound; overspending is visible
    /// as a negative remaining budget, as in the reference editor.
    pub fn set_stat_points(&mut self, stat: Stat, value: i32) {
        let value = value.max(0);
        let Some(draft) = &mut self.draft else {
            return;
        };
        let points = draft
            .record
            .state
            .points_by_stat
            .entry(stat.as_str().to_owned())
            .or_insert(0);
        if *points == value {
            return;
        }
        *points = value;
        self.touch();
    }

    pub fn reset_points(&mut self) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        draft.record.state.points_by_stat = pokemon_rpg_studio_core::models::empty_stats();
        self.touch();
    }

    pub fn auto_points(&mut self) -> bool {
        self.auto_points_with(&mut rand::thread_rng())
    }

    /// Spend only the remaining budget, proportionally to base stats, and add
    /// the result to points already assigned by hand.
    pub fn auto_points_with<R>(&mut self, rng: &mut R) -> bool
    where
        R: Rng + ?Sized,
    {
        let Some(species) = self.selected_species().cloned() else {
            return false;
        };
        let Some(available) = self.available_points() else {
            return false;
        };
        if available <= 0 {
            return false;
        }
        let extra = SheetRules::compute_points_automatically(&species, available, rng);
        if let Some(draft) = &mut self.draft {
            let points = &mut draft.record.state.points_by_stat;
            for (stat, value) in extra {
                *points.entry(stat).or_insert(0) += value;
            }
        }
        self.touch();
        true
    }

    pub fn tutor_points(&self) -> Option<i32> {
        let state = &self.draft.as_ref()?.record.state;
        Some(SheetRules::tutor_points_with_adjustment(
            state.level,
            state.tutor_points_adjustment,
        ))
    }

    pub fn add_tutor_point(&mut self) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        let state = &mut draft.record.state;
        let earned = SheetRules::tutor_points(state.level);
        state.tutor_points_adjustment = state.tutor_points_adjustment.max(-earned) + 1;
        self.touch();
    }

    pub fn remove_tutor_point(&mut self) -> bool {
        if self.tutor_points().unwrap_or(0) <= 0 {
            return false;
        }
        if let Some(draft) = &mut self.draft {
            draft.record.state.tutor_points_adjustment -= 1;
        }
        self.touch();
        true
    }

    pub fn reset_tutor_points(&mut self) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        if draft.record.state.tutor_points_adjustment == 0 {
            return;
        }
        draft.record.state.tutor_points_adjustment = 0;
        self.touch();
    }

    pub fn set_tutor_points_adjustment(&mut self, value: i32) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        if draft.record.state.tutor_points_adjustment == value {
            return;
        }
        draft.record.state.tutor_points_adjustment = value;
        self.touch();
    }

    pub fn ability_tiers(&self) -> Vec<AbilityTierView> {
        self.draft
            .as_ref()
            .map(|draft| build_ability_tiers(&self.data, &draft.record))
            .unwrap_or_default()
    }

    pub fn extra_ability_options(&self) -> Vec<AbilityOption> {
        self.draft
            .as_ref()
            .map(|draft| {
                let species = self.data.find_pokemon(&draft.record.state.chosen_pokemon);
                draft
                    .record
                    .state
                    .extra_abilities
                    .iter()
                    .filter(|name| !name.trim().is_empty())
                    .map(|name| AbilityOption {
                        name: name.clone(),
                        effect: ability_effect(&self.data, species, name),
                        selected: true,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Known abilities not already offered or selected, filtered by the
    /// current picker search. `selected` here means checked in the picker.
    pub fn ability_candidates(&self) -> Vec<AbilityOption> {
        self.draft
            .as_ref()
            .map(|draft| {
                ability_candidates_for(
                    &self.data,
                    &draft.record,
                    &self.ui_state.ability_search,
                    &self.ui_state.ability_checked,
                )
            })
            .unwrap_or_default()
    }

    pub fn toggle_ability(&mut self, tier: AbilityTier, name: &str, selected: bool) -> bool {
        if tier == AbilityTier::Extra {
            return if selected {
                self.add_extra_ability(name)
            } else {
                self.remove_extra_ability(name)
            };
        }
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        let Some(species) = self.selected_species().cloned() else {
            return false;
        };
        let pool = ability_pool(&species, tier, None);
        let Some(draft) = &self.draft else {
            return false;
        };
        let current = selected_abilities(&draft.record.state, tier);
        let already = current.iter().any(|candidate| names_equal(candidate, name));
        if !already && !pool.iter().any(|candidate| names_equal(candidate, name)) {
            return false;
        }
        let canonical = pool
            .iter()
            .find(|candidate| names_equal(candidate, name))
            .cloned()
            .or_else(|| {
                self.data
                    .find_ability(name)
                    .map(|ability| ability.name.clone())
            })
            .unwrap_or_else(|| name.to_owned());
        let Some(draft) = &mut self.draft else {
            return false;
        };
        let list = selected_abilities_mut(&mut draft.record.state, tier);
        let old_len = list.len();
        list.retain(|candidate| {
            !names_equal(candidate, &canonical) && !names_equal(candidate, name)
        });
        if selected {
            list.push(canonical);
        }
        if old_len == list.len() && !selected && !already {
            return false;
        }
        self.touch();
        true
    }

    pub fn roll_ability(&mut self, tier: AbilityTier) -> Option<String> {
        self.roll_ability_with(tier, &mut rand::thread_rng())
    }

    pub fn roll_ability_with<R>(&mut self, tier: AbilityTier, rng: &mut R) -> Option<String>
    where
        R: Rng + ?Sized,
    {
        self.roll_ability_in_section(tier, None, rng)
    }

    fn roll_ability_in_section<R>(
        &mut self,
        tier: AbilityTier,
        section: Option<&str>,
        rng: &mut R,
    ) -> Option<String>
    where
        R: Rng + ?Sized,
    {
        if tier == AbilityTier::Extra {
            return None;
        }
        let species = self.selected_species()?.clone();
        let pool = ability_pool(&species, tier, section);
        if pool.is_empty()
            || !selected_abilities(&self.draft.as_ref()?.record.state, tier).is_empty()
        {
            return None;
        }
        let selected = pool[rng.gen_range(0..pool.len())].clone();
        if let Some(draft) = &mut self.draft {
            let list = selected_abilities_mut(&mut draft.record.state, tier);
            list.clear();
            list.push(selected.clone());
        }
        self.touch();
        Some(selected)
    }

    pub fn add_extra_ability(&mut self, name: &str) -> bool {
        self.add_extra_abilities([name]) == 1
    }

    /// Add known or homebrew abilities outside the species' normal tiers.
    /// Names already offered by the species or present in any tier are ignored.
    pub fn add_extra_abilities<I, S>(&mut self, names: I) -> usize
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        if self.draft.is_none() {
            return 0;
        }
        let mut taken = self
            .draft
            .as_ref()
            .map(|draft| sheet_ability_names(&self.data, &draft.record))
            .unwrap_or_default();
        let mut added = Vec::new();
        for name in names {
            let name = name.as_ref().trim();
            if name.is_empty() {
                continue;
            }
            if !taken.insert(normalized(name)) {
                continue;
            }
            let canonical = self
                .data
                .find_ability(name)
                .map(|ability| ability.name.trim().to_owned())
                .unwrap_or_else(|| name.to_owned());
            added.push(canonical);
        }
        let added_count = added.len();
        if added_count == 0 {
            return 0;
        }
        if let Some(draft) = &mut self.draft {
            draft.record.state.extra_abilities.extend(added);
        }
        self.ui_state.ability_search.clear();
        self.ui_state.ability_checked.clear();
        self.touch();
        added_count
    }

    pub fn remove_extra_ability(&mut self, name: &str) -> bool {
        let Some(draft) = &mut self.draft else {
            return false;
        };
        let list = &mut draft.record.state.extra_abilities;
        let old_len = list.len();
        list.retain(|candidate| !names_equal(candidate, name));
        if list.len() == old_len {
            return false;
        }
        self.touch();
        true
    }

    /// Current-level choices by default. Later level-up moves remain available
    /// through `include_early = true` (the tutor mechanic).
    pub fn move_options(&self, kind: MoveKind) -> Vec<MoveOption> {
        self.move_options_including_early(kind, false)
    }

    pub fn move_options_including_early(
        &self,
        kind: MoveKind,
        include_early: bool,
    ) -> Vec<MoveOption> {
        self.draft
            .as_ref()
            .map(|draft| move_options_for(&self.data, &draft.record, kind, include_early))
            .unwrap_or_default()
    }

    /// Add a learnset choice. Level-up moves above the current level are
    /// allowed as early tutor unlocks; duplicates within one list are rejected.
    pub fn add_move(&mut self, kind: MoveKind, name: &str) -> bool {
        let options = self.move_options_including_early(kind, true);
        let Some(option) = options
            .iter()
            .find(|option| move_names_equal(&option.name, name))
            .cloned()
        else {
            return false;
        };
        let Some(draft) = &mut self.draft else {
            return false;
        };
        let state = &mut draft.record.state;
        let list = move_list_mut(state, kind);
        if list
            .iter()
            .any(|candidate| move_names_equal(candidate, &option.name))
        {
            return false;
        }
        list.push(option.name);
        self.touch();
        true
    }

    pub fn remove_move(&mut self, kind: MoveKind, name: &str) -> bool {
        let Some(draft) = &mut self.draft else {
            return false;
        };
        let state = &mut draft.record.state;
        let list = move_list_mut(state, kind);
        let old_len = list.len();
        list.retain(|candidate| !move_names_equal(candidate, name));
        let removed = list.len() != old_len;
        if removed && let Some(locks) = move_locks_mut(state, kind) {
            locks.retain(|candidate| !move_names_equal(candidate, name));
        }
        if removed {
            self.touch();
        }
        removed
    }

    /// Toggle a lock on an existing egg/TM/tutor row. Returns the new lock
    /// state; level-up rows and orphan locks return `false`.
    pub fn toggle_move_lock(&mut self, kind: MoveKind, name: &str) -> bool {
        if kind == MoveKind::LevelUp {
            return false;
        }
        let Some(draft) = &mut self.draft else {
            return false;
        };
        let state = &mut draft.record.state;
        let Some(canonical) = move_list(state, kind)
            .iter()
            .find(|candidate| move_names_equal(candidate, name))
            .cloned()
        else {
            return false;
        };
        let locks = move_locks_mut(state, kind).expect("non-level move locks");
        let new_state = if locks
            .iter()
            .any(|candidate| move_names_equal(candidate, &canonical))
        {
            locks.retain(|candidate| !move_names_equal(candidate, &canonical));
            false
        } else {
            locks.push(canonical);
            true
        };
        self.touch();
        new_state
    }

    pub fn is_move_locked(&self, kind: MoveKind, name: &str) -> bool {
        self.draft
            .as_ref()
            .and_then(|draft| move_locks(&draft.record.state, kind))
            .is_some_and(|locks| {
                locks
                    .iter()
                    .any(|candidate| move_names_equal(candidate, name))
            })
    }

    pub fn unlock_all_moves(&mut self) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        let state = &mut draft.record.state;
        state.locked_egg_moves.clear();
        state.locked_tm_moves.clear();
        state.locked_tutor_moves.clear();
        self.touch();
    }

    /// Set a move's manual damage-base buff (0...=20). Status moves never store
    /// one. Zero removes the entry; other lists containing the same move share it.
    pub fn set_move_db_buff(&mut self, name: &str, value: i32) -> bool {
        let Some(species) = self.selected_species().cloned() else {
            return false;
        };
        let move_data =
            SheetRules::resolve_move(name, Some(&species), |name| self.data.find_move(name));
        let canonical = move_data.name.clone();
        let value = value.clamp(0, SheetRules::MAX_DB_BUFF);
        let Some(draft) = &mut self.draft else {
            return false;
        };
        let buffs = &mut draft.record.state.db_buff_by_move;
        let changed = if !SheetRules::can_have_db_buff(&move_data) || value == 0 {
            buffs.remove(&canonical).is_some()
        } else if buffs.get(&canonical) == Some(&value) {
            false
        } else {
            buffs.insert(canonical, value);
            true
        };
        if changed {
            self.touch();
        }
        changed
    }

    pub fn move_db_buff(&self, name: &str) -> i32 {
        self.draft
            .as_ref()
            .and_then(|draft| {
                draft
                    .record
                    .state
                    .db_buff_by_move
                    .iter()
                    .find(|(candidate, _)| move_names_equal(candidate, name))
                    .map(|(_, value)| *value)
            })
            .unwrap_or(0)
    }

    pub fn move_rows(&self, kind: MoveKind) -> Vec<MoveRowView> {
        self.draft
            .as_ref()
            .map(|draft| move_rows_for(&self.data, &draft.record, kind))
            .unwrap_or_default()
    }

    /// Chosen level-up moves followed by locked egg, TM, and tutor moves,
    /// deduplicated and with STAB/manual DB applied by the core rules.
    pub fn final_moves(&self) -> Vec<MoveData> {
        let Some(draft) = &self.draft else {
            return Vec::new();
        };
        let Some(species) = self.data.find_pokemon(&draft.record.state.chosen_pokemon) else {
            return Vec::new();
        };
        SheetRules::pick_moves(&draft.record.state, species, |name| {
            self.data.find_move(name)
        })
    }

    pub fn issues(&self) -> Option<SheetIssues> {
        self.draft
            .as_ref()
            .map(|draft| SheetValidation::check(&draft.record.state, &self.data))
    }

    pub fn is_complete(&self) -> bool {
        self.draft.as_ref().is_some_and(|draft| {
            self.data
                .find_pokemon(&draft.record.state.chosen_pokemon)
                .is_some()
                && SheetRules::is_complete(&draft.record.state)
        })
    }

    pub fn preview(&self) -> Option<SheetEditorPreview> {
        let draft = self.draft.as_ref()?;
        let state = &draft.record.state;
        let species = self.data.find_pokemon(&state.chosen_pokemon);
        let available_points = SheetRules::available_points(state.level, &state.points_by_stat);
        let nature_set = !state.buffed_stat.is_empty() && !state.lowered_stat.is_empty();
        let stat_buffs =
            (species.is_some() && nature_set && !state.card.is_empty() && !state.rarity.is_empty())
                .then(|| {
                    SheetRules::compute_stats_buff(
                        &state.card,
                        &state.rarity,
                        &state.buffed_stat,
                        &state.lowered_stat,
                    )
                });
        let ready = stat_buffs.is_some() && state.level > 0.0 && available_points <= 0;
        let final_stats = (ready && species.is_some()).then(|| {
            SheetRules::compute_final_stats(
                species.expect("checked species"),
                &state.card,
                &state.rarity,
                &state.buffed_stat,
                &state.lowered_stat,
                &state.points_by_stat,
            )
        });
        let hit_points = final_stats
            .as_ref()
            .map(|stats| SheetRules::hit_points(state.level, stats["HP"]));
        let evades = final_stats.as_ref().map(|stats| EvadePreview {
            physical: SheetRules::evade(stats["DEF"]),
            special: SheetRules::evade(stats["SPDEF"]),
            speed: SheetRules::evade(stats["SPD"]),
        });
        Some(SheetEditorPreview {
            available_points,
            stat_buffs,
            final_stats,
            hit_points,
            evades,
            tutor_points: SheetRules::tutor_points_with_adjustment(
                state.level,
                state.tutor_points_adjustment,
            ),
            tutor_points_earned: SheetRules::tutor_points(state.level),
            moves: self.final_moves(),
            issues: SheetValidation::check(state, &self.data),
            is_complete: species.is_some() && SheetRules::is_complete(state),
        })
    }

    /// Queue a manual save request. The draft remains dirty until the request
    /// is taken by the shell; taking it clears only the same revision.
    pub fn request_save(&mut self) -> Result<SheetSaveRequest, String> {
        self.queue_save(SheetSaveReason::Manual)
    }

    /// Queue an auto-save request for the current dirty, saveable revision.
    pub fn request_auto_save(&mut self) -> Result<SheetSaveRequest, String> {
        if !self.is_dirty() {
            return Err("There are no unhanded changes to auto-save.".to_owned());
        }
        self.queue_save(SheetSaveReason::Auto)
    }

    fn queue_save(&mut self, reason: SheetSaveReason) -> Result<SheetSaveRequest, String> {
        if self.has_pending_save() {
            return Err(
                "A save request is already queued or awaiting shell acknowledgement.".to_owned(),
            );
        }
        if !self.is_editing() {
            return Err("There is no sheet draft to save.".to_owned());
        }
        if !self.can_save() {
            return Err("Pick a Pokémon and enter a nickname before requesting a save.".to_owned());
        }
        let (mut record, original_id, revision) = {
            let draft = self.draft.as_ref().expect("checked draft");
            (
                draft.record.clone(),
                draft.original_id.clone(),
                draft.revision,
            )
        };
        record.state.chosen_pokemon = record.state.chosen_pokemon.trim().to_owned();
        record.pokemon_name = record.state.chosen_pokemon.clone();
        record.nickname = record.nickname.trim().to_owned();
        // Keep the live draft's denormalized species name in sync without
        // inventing another edit revision.
        if let Some(draft) = &mut self.draft {
            draft.record.pokemon_name = record.pokemon_name.clone();
        }
        let request = SheetSaveRequest {
            record,
            is_new: original_id.is_none(),
            original_id,
            reason,
            revision,
        };
        match reason {
            SheetSaveReason::Auto => self.auto_save_requests.push_back(request.clone()),
            SheetSaveReason::Manual | SheetSaveReason::Done => {
                self.save_requests.push_back(request.clone())
            }
        }
        self.ui_state.save_status = format!(
            "{:?} save request queued for the shell; no file was written by this page.",
            reason
        );
        Ok(request)
    }

    /// Flush an eligible dirty draft when auto-save is enabled. Returns true
    /// only when a new request was queued.
    pub fn flush_auto_save(&mut self) -> bool {
        if !self.auto_save() || !self.is_dirty() || !self.can_save() || self.has_pending_save() {
            return false;
        }
        self.request_auto_save().is_ok()
    }

    fn poll_auto_save(&mut self) {
        if !self.auto_save()
            || !self.is_dirty()
            || !self.can_save()
            || self.has_pending_save()
            || !self
                .ui_state
                .last_edit
                .is_some_and(|last| last.elapsed() >= AUTO_SAVE_DELAY)
        {
            return;
        }
        let _ = self.request_auto_save();
    }

    pub fn has_pending_save(&self) -> bool {
        !self.save_requests.is_empty()
            || !self.auto_save_requests.is_empty()
            || self.last_handoff.is_some()
    }

    pub fn pending_save_requests(&self) -> usize {
        self.save_requests.len() + self.auto_save_requests.len()
    }

    pub fn pending_close_requests(&self) -> usize {
        self.close_requests.len()
    }

    /// Take the oldest manual/Done request and transfer clean-state
    /// responsibility for that exact revision to the shell. This is not a disk
    /// save acknowledgement; use [`Self::mark_saved`] or [`Self::mark_save_failed`].
    pub fn take_save_request(&mut self) -> Option<SheetSaveRequest> {
        let request = self.save_requests.pop_front()?;
        self.accept_handoff(request.clone());
        Some(request)
    }

    pub fn take_auto_save_request(&mut self) -> Option<SheetSaveRequest> {
        let request = self.auto_save_requests.pop_front()?;
        self.accept_handoff(request.clone());
        Some(request)
    }

    fn accept_handoff(&mut self, request: SheetSaveRequest) {
        let previous_dirty = self
            .draft
            .as_ref()
            .map(|draft| draft.dirty)
            .unwrap_or(false);
        let same_revision = self
            .draft
            .as_ref()
            .is_some_and(|draft| draft.revision == request.revision);
        if same_revision && let Some(draft) = &mut self.draft {
            draft.dirty = false;
        }
        self.ui_state.save_status = if same_revision {
            "Save request handed to the shell; disk confirmation is still pending.".to_owned()
        } else {
            "An older save request was handed off; newer edits remain dirty.".to_owned()
        };
        self.last_handoff = Some(SaveHandoff {
            request,
            previous_dirty,
        });
    }

    /// Record the shell's successful persistence result. For a new sheet this
    /// establishes its original ID. If newer edits exist, they remain dirty and
    /// the live draft is not overwritten by the older saved snapshot.
    pub fn mark_saved(&mut self, saved_record: SheetRecord) -> bool {
        let Some(handoff) = self.last_handoff.take() else {
            return false;
        };
        let saved_id = saved_record.id.clone();
        let mut newer_edits = false;
        if let Some(draft) = &mut self.draft {
            newer_edits = draft.revision != handoff.request.revision;
            draft.original = Some(saved_record.clone());
            draft.original_id = Some(saved_id);
            if newer_edits {
                draft.dirty = true;
            } else {
                draft.record = saved_record;
                draft.dirty = false;
            }
        }
        self.ui_state.error = None;
        self.ui_state.save_status = if newer_edits {
            "Shell confirmed the older save; newer edits remain unsaved.".to_owned()
        } else {
            "Shell confirmed persistence for the handed-off snapshot.".to_owned()
        };
        true
    }

    /// Record a shell persistence failure and restore the dirty state that
    /// existed before handoff. Newer edits always remain dirty.
    pub fn mark_save_failed(&mut self, message: impl Into<String>) -> bool {
        let message = message.into();
        let Some(handoff) = self.last_handoff.take() else {
            return false;
        };
        if let Some(draft) = &mut self.draft {
            draft.dirty = if draft.revision == handoff.request.revision {
                handoff.previous_dirty
            } else {
                true
            };
        }
        self.ui_state.save_status =
            "Shell reported a save failure; no save was confirmed.".to_owned();
        self.ui_state.error = Some(message);
        true
    }

    /// Queue Done. A dirty, saveable draft first gets a `Done` save request;
    /// the close request references its revision so the shell can order them.
    pub fn request_done(&mut self) -> Result<SheetCloseRequest, String> {
        if !self.close_requests.is_empty() {
            return Err("A close request is already queued.".to_owned());
        }
        let Some(draft) = &self.draft else {
            return Err("There is no sheet draft to close.".to_owned());
        };
        if draft.dirty && !can_save_record(&draft.record) {
            return Err(
                "This draft needs a Pokémon and nickname before Done; use Cancel to discard it."
                    .to_owned(),
            );
        }
        let revision = draft.revision;
        let record_id = draft.record.id.clone();
        let original_id = draft.original_id.clone();
        let dirty = draft.dirty;

        let outstanding = self
            .last_handoff
            .as_ref()
            .map(|handoff| handoff.request.revision)
            .or_else(|| self.save_requests.back().map(|request| request.revision))
            .or_else(|| {
                self.auto_save_requests
                    .back()
                    .map(|request| request.revision)
            });
        let pending_save_revision = if let Some(outstanding) = outstanding {
            if dirty && outstanding != revision {
                return Err(
                    "Newer edits are not included in the pending save; acknowledge it before Done."
                        .to_owned(),
                );
            }
            Some(outstanding)
        } else if dirty {
            Some(self.queue_save(SheetSaveReason::Done)?.revision)
        } else {
            None
        };
        let request = SheetCloseRequest {
            record_id: Some(record_id),
            original_id,
            discard_changes: false,
            pending_save_revision,
        };
        self.close_requests.push_back(request.clone());
        Ok(request)
    }

    pub fn done(&mut self) -> Result<SheetCloseRequest, String> {
        self.request_done()
    }

    /// Queue Cancel and discard queued, not-yet-taken save requests. An
    /// already-handed-off request is identified for the shell, which must
    /// serialize its result with navigation.
    pub fn request_cancel(&mut self) -> Option<SheetCloseRequest> {
        if !self.close_requests.is_empty() {
            return None;
        }
        let draft = self.draft.as_ref()?;
        let request = SheetCloseRequest {
            record_id: Some(draft.record.id.clone()),
            original_id: draft.original_id.clone(),
            discard_changes: draft.dirty,
            pending_save_revision: self
                .last_handoff
                .as_ref()
                .map(|handoff| handoff.request.revision),
        };
        self.save_requests.clear();
        self.auto_save_requests.clear();
        self.close_requests.push_back(request.clone());
        Some(request)
    }

    pub fn cancel(&mut self) -> Option<SheetCloseRequest> {
        self.request_cancel()
    }

    /// Take the oldest close request and leave the editor's empty state. Save
    /// requests belonging to Done remain queued for the shell.
    pub fn take_close_request(&mut self) -> Option<SheetCloseRequest> {
        let request = self.close_requests.pop_front()?;
        let auto_save = self.ui_state.auto_save;
        self.draft = None;
        self.ui_state = EditorUiState {
            auto_save,
            save_status: "Editor closed; persistence and navigation belong to the shell."
                .to_owned(),
            ..EditorUiState::default()
        };
        if request.discard_changes {
            self.save_requests.clear();
            self.auto_save_requests.clear();
            self.last_handoff = None;
        }
        Some(request)
    }

    /// Draw the editor. Ctrl/Cmd+S queues the same explicit save request as the
    /// Save button; rendering itself never persists the record.
    pub fn ui(&mut self, ui: &mut Ui) {
        self.poll_auto_save();
        let save_shortcut = self.is_editing() && ui.ctx().input_mut(consume_save_shortcut);
        if save_shortcut {
            match self.request_save() {
                Ok(_) => {
                    self.ui_state.error = None;
                    self.ui_state.notice = Some(
                        "Save request queued for the shell; this page did not write a file."
                            .to_owned(),
                    );
                }
                Err(error) => self.ui_state.error = Some(error),
            }
        }

        let mut actions = Vec::new();
        if self.draft.is_none() {
            render_empty_editor(ui, &mut actions);
        } else {
            let snapshot = self.snapshot();
            render_editor(
                ui,
                &self.data,
                &snapshot,
                self.image_resolver.as_deref(),
                &mut self.image_cache,
                &mut self.ui_state,
                &mut actions,
            );
        }
        self.apply_actions(actions);
    }

    fn snapshot(&self) -> EditorSnapshot {
        let draft = self.draft.as_ref().expect("snapshot requires a draft");
        let mut move_options = BTreeMap::new();
        let mut move_rows = BTreeMap::new();
        for kind in MoveKind::ALL {
            move_options.insert(
                kind,
                self.move_options_including_early(kind, self.ui_state.show_early_moves),
            );
            move_rows.insert(kind, self.move_rows(kind));
        }
        EditorSnapshot {
            record: draft.record.clone(),
            original_id: draft.original_id.clone(),
            dirty: draft.dirty,
            revision: draft.revision,
            species: self.selected_species().cloned(),
            species_warning: self.species_warning(),
            preview: self.preview().expect("draft preview"),
            ability_tiers: self.ability_tiers(),
            extra_abilities: self.extra_ability_options(),
            move_options,
            move_rows,
        }
    }

    fn apply_actions(&mut self, actions: Vec<EditorAction>) {
        if actions.is_empty() {
            return;
        }
        self.ui_state.error = None;
        self.ui_state.notice = None;
        for action in actions {
            self.apply_action(action);
        }
    }

    fn apply_action(&mut self, action: EditorAction) {
        match action {
            EditorAction::StartNew => self.start_new(None, ""),
            EditorAction::SelectSpecies(name) => {
                if self.select_species_by_name(&name) {
                    self.ui_state.species_search.clear();
                    self.ui_state.species_picker_open = false;
                }
            }
            EditorAction::SetNickname(value) => self.set_nickname(value),
            EditorAction::SetNotes(value) => self.set_notes(value),
            EditorAction::SetStatus(value) => self.set_status(value),
            EditorAction::SetAutoSave(value) => self.set_auto_save(value),
            EditorAction::SetLevel(value) => self.set_level(value),
            EditorAction::SetExperience(value) => self.set_experience(value),
            EditorAction::SetLoyalty(value) => self.set_loyalty(value),
            EditorAction::SetRarity(value) => self.set_rarity(value),
            EditorAction::SetCard(value) => self.set_card(value),
            EditorAction::SetGender(value) => self.set_gender(value),
            EditorAction::RollGender => {
                if self.roll_gender().is_none() {
                    self.ui_state.error = Some(
                        "Gender can be rolled only for a selected species with no gender set."
                            .to_owned(),
                    );
                }
            }
            EditorAction::SetBuffed(value) => {
                if !self.set_buffed_stat(&value) {
                    self.ui_state.error = Some(format!("Unknown stat \"{value}\"."));
                }
            }
            EditorAction::SetLowered(value) => {
                if !self.set_lowered_stat(&value) {
                    self.ui_state.error = Some(format!("Unknown stat \"{value}\"."));
                }
            }
            EditorAction::RollNature => {
                if self.roll_nature().is_none() {
                    self.ui_state.error = Some(
                        "Nature rolls require a species and at least one remaining roll."
                            .to_owned(),
                    );
                }
            }
            EditorAction::PickNature(index) => {
                if !self.pick_rolled_nature(index) {
                    self.ui_state.error = Some("That nature roll no longer exists.".to_owned());
                }
            }
            EditorAction::SetPoints(stat, value) => self.set_stat_points(stat, value),
            EditorAction::AutoPoints => {
                if !self.auto_points() {
                    self.ui_state.error = Some(
                        "Auto needs a species and a positive remaining point budget.".to_owned(),
                    );
                }
            }
            EditorAction::ResetPoints => self.reset_points(),
            EditorAction::ToggleAbility {
                tier,
                name,
                selected,
            } => {
                if !self.toggle_ability(tier, &name, selected) {
                    self.ui_state.error = Some(format!(
                        "\"{name}\" is not available in the {} tier.",
                        tier.label()
                    ));
                }
            }
            EditorAction::RollAbility { tier, section } => {
                if self
                    .roll_ability_in_section(tier, section.as_deref(), &mut rand::thread_rng())
                    .is_none()
                {
                    self.ui_state.error = Some(
                        "Clear this tier's selection before rolling, or add ability data."
                            .to_owned(),
                    );
                }
            }
            EditorAction::AddExtraAbilities(names) => {
                if self.add_extra_abilities(&names) == 0 {
                    self.ui_state.error = Some(
                        "No new extra abilities were added; duplicates and species tiers are excluded."
                            .to_owned(),
                    );
                }
            }
            EditorAction::RemoveExtraAbility(name) => {
                self.remove_extra_ability(&name);
            }
            EditorAction::AddTutorPoint => self.add_tutor_point(),
            EditorAction::RemoveTutorPoint => {
                self.remove_tutor_point();
            }
            EditorAction::ResetTutorPoints => self.reset_tutor_points(),
            EditorAction::SetTutorNotes(value) => self.set_tutor_notes(value),
            EditorAction::SetHeldObject(value) => self.set_held_object(value),
            EditorAction::AddMove(kind, name) => {
                if self.add_move(kind, &name) {
                    self.ui_state.selected_moves.remove(&kind);
                } else {
                    self.ui_state.error = Some(
                        "That move is not in this learnset or is already in the list.".to_owned(),
                    );
                }
            }
            EditorAction::RemoveMove(kind, name) => {
                self.remove_move(kind, &name);
            }
            EditorAction::ToggleMoveLock(kind, name) => {
                self.toggle_move_lock(kind, &name);
            }
            EditorAction::SetMoveDbBuff(name, value) => {
                self.set_move_db_buff(&name, value);
            }
            EditorAction::UnlockAllMoves => self.unlock_all_moves(),
            EditorAction::Save => match self.request_save() {
                Ok(_) => {
                    self.ui_state.notice = Some(
                        "Save request queued for the shell; no file was written by this page."
                            .to_owned(),
                    );
                }
                Err(error) => self.ui_state.error = Some(error),
            },
            EditorAction::Done => match self.request_done() {
                Ok(_) => {
                    self.ui_state.notice = Some(
                        "Done requested. The shell must finish any referenced save before navigation."
                            .to_owned(),
                    );
                }
                Err(error) => self.ui_state.error = Some(error),
            },
            EditorAction::Cancel => {
                if self.request_cancel().is_some() {
                    self.ui_state.notice = Some(
                        "Cancel requested; the shell will close and discard the unhanded draft."
                            .to_owned(),
                    );
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
struct EditorSnapshot {
    record: SheetRecord,
    original_id: Option<String>,
    dirty: bool,
    revision: u64,
    species: Option<PokemonSpecies>,
    species_warning: Option<String>,
    preview: SheetEditorPreview,
    ability_tiers: Vec<AbilityTierView>,
    extra_abilities: Vec<AbilityOption>,
    move_options: BTreeMap<MoveKind, Vec<MoveOption>>,
    move_rows: BTreeMap<MoveKind, Vec<MoveRowView>>,
}

#[derive(Clone, Debug)]
enum EditorAction {
    StartNew,
    SelectSpecies(String),
    SetNickname(String),
    SetNotes(String),
    SetStatus(String),
    SetAutoSave(bool),
    SetLevel(f64),
    SetExperience(i32),
    SetLoyalty(i32),
    SetRarity(String),
    SetCard(String),
    SetGender(String),
    RollGender,
    SetBuffed(String),
    SetLowered(String),
    RollNature,
    PickNature(usize),
    SetPoints(Stat, i32),
    AutoPoints,
    ResetPoints,
    ToggleAbility {
        tier: AbilityTier,
        name: String,
        selected: bool,
    },
    RollAbility {
        tier: AbilityTier,
        section: Option<String>,
    },
    AddExtraAbilities(Vec<String>),
    RemoveExtraAbility(String),
    AddTutorPoint,
    RemoveTutorPoint,
    ResetTutorPoints,
    SetTutorNotes(String),
    SetHeldObject(String),
    AddMove(MoveKind, String),
    RemoveMove(MoveKind, String),
    ToggleMoveLock(MoveKind, String),
    SetMoveDbBuff(String, i32),
    UnlockAllMoves,
    Save,
    Done,
    Cancel,
}

#[derive(Clone, Copy)]
enum StateString {
    Rarity,
    Card,
    Gender,
    HeldObject,
    TutorNotes,
}

fn can_save_record(record: &SheetRecord) -> bool {
    !record.nickname.trim().is_empty() && !record.state.chosen_pokemon.trim().is_empty()
}

fn normalized(value: &str) -> String {
    value.trim().to_lowercase()
}

fn names_equal(left: &str, right: &str) -> bool {
    normalized(left) == normalized(right)
}

fn move_names_equal(left: &str, right: &str) -> bool {
    left.replace(':', "").trim().to_lowercase() == right.replace(':', "").trim().to_lowercase()
}

fn valid_stat_or_empty(value: &str) -> bool {
    value.is_empty() || SheetRules::STAT_NAMES.contains(&value)
}

fn filtered_species_for<'a>(data: &'a GameData, search: &str) -> Vec<&'a PokemonSpecies> {
    let query = normalized(search);
    data.pokemon
        .iter()
        .filter(|species| {
            query.is_empty()
                || normalized(&species.name).contains(&query)
                || species
                    .pokemon_types
                    .iter()
                    .any(|pokemon_type| normalized(pokemon_type).contains(&query))
        })
        .collect()
}

fn selected_abilities(state: &SheetState, tier: AbilityTier) -> &Vec<String> {
    match tier {
        AbilityTier::Base => &state.base_abilities,
        AbilityTier::Advanced => &state.advanced_abilities,
        AbilityTier::High => &state.high_abilities,
        AbilityTier::Custom => &state.custom_abilities,
        AbilityTier::Extra => &state.extra_abilities,
    }
}

fn selected_abilities_mut(state: &mut SheetState, tier: AbilityTier) -> &mut Vec<String> {
    match tier {
        AbilityTier::Base => &mut state.base_abilities,
        AbilityTier::Advanced => &mut state.advanced_abilities,
        AbilityTier::High => &mut state.high_abilities,
        AbilityTier::Custom => &mut state.custom_abilities,
        AbilityTier::Extra => &mut state.extra_abilities,
    }
}

fn ability_pool(
    species: &PokemonSpecies,
    tier: AbilityTier,
    custom_section: Option<&str>,
) -> Vec<String> {
    let refs: Vec<&AbilityRef> = match tier {
        AbilityTier::Base => species.base_abilities.iter().collect(),
        AbilityTier::Advanced => species.advanced_abilities.iter().collect(),
        AbilityTier::High => species.high_abilities.iter().collect(),
        AbilityTier::Custom => species
            .custom_abilities
            .as_ref()
            .map(|custom| {
                custom
                    .iter()
                    .filter(|(section, _)| {
                        custom_section.is_none_or(|expected| section.as_str() == expected)
                    })
                    .map(|(_, ability)| ability)
                    .collect()
            })
            .unwrap_or_default(),
        AbilityTier::Extra => Vec::new(),
    };
    deduplicate_names(refs.into_iter().map(|ability| ability.name.as_str()))
}

fn deduplicate_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for name in names {
        let name = name.trim();
        if !name.is_empty() && seen.insert(normalized(name)) {
            result.push(name.to_owned());
        }
    }
    result
}

fn ability_effect(data: &GameData, species: Option<&PokemonSpecies>, name: &str) -> String {
    if let Some(effect) = data
        .find_ability(name)
        .and_then(|ability| ability.effect.clone())
    {
        return effect;
    }
    species
        .map(|species| {
            species
                .base_abilities
                .iter()
                .chain(species.advanced_abilities.iter())
                .chain(species.high_abilities.iter())
                .chain(
                    species
                        .custom_abilities
                        .as_ref()
                        .into_iter()
                        .flat_map(|custom| custom.values()),
                )
                .find(|ability| names_equal(&ability.name, name))
                .and_then(|ability| ability.effect.clone())
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

fn build_ability_tiers(data: &GameData, record: &SheetRecord) -> Vec<AbilityTierView> {
    let state = &record.state;
    let Some(species) = data.find_pokemon(&state.chosen_pokemon) else {
        return Vec::new();
    };
    if state.level <= 0.0 {
        return Vec::new();
    }
    let mut tiers = Vec::new();
    for (tier, unlock) in [
        (AbilityTier::Base, 0.0),
        (AbilityTier::Advanced, SheetRules::ADVANCED_ABILITY_LEVEL),
        (AbilityTier::High, SheetRules::HIGH_ABILITY_LEVEL),
    ] {
        tiers.push(build_ability_tier(data, species, state, tier, None, unlock));
    }
    if let Some(custom) = &species.custom_abilities {
        for section in custom.keys() {
            tiers.push(build_ability_tier(
                data,
                species,
                state,
                AbilityTier::Custom,
                Some(section.as_str()),
                SheetRules::CUSTOM_ABILITY_LEVEL,
            ));
        }
    }
    if tiers.iter().all(|tier| tier.tier != AbilityTier::Custom) {
        tiers.push(build_ability_tier(
            data,
            species,
            state,
            AbilityTier::Custom,
            None,
            SheetRules::CUSTOM_ABILITY_LEVEL,
        ));
    } else {
        // Keep imported selections visible even if their old custom section is
        // no longer present. Add them once, to the first custom tier.
        let listed: HashSet<String> = species
            .custom_abilities
            .as_ref()
            .into_iter()
            .flat_map(|custom| custom.values())
            .map(|ability| normalized(&ability.name))
            .collect();
        let missing: Vec<String> = state
            .custom_abilities
            .iter()
            .filter(|name| !listed.contains(&normalized(name)))
            .cloned()
            .collect();
        if let Some(tier) = tiers
            .iter_mut()
            .find(|tier| tier.tier == AbilityTier::Custom)
        {
            for name in missing {
                tier.options.push(AbilityOption {
                    effect: ability_effect(data, Some(species), &name),
                    name,
                    selected: true,
                });
            }
        }
    }
    tiers
}

fn build_ability_tier(
    data: &GameData,
    species: &PokemonSpecies,
    state: &SheetState,
    tier: AbilityTier,
    section: Option<&str>,
    unlock: f64,
) -> AbilityTierView {
    let pool = ability_pool(species, tier, section);
    let selected = selected_abilities(state, tier);
    let mut names = pool.clone();
    // Custom imports are appended once by `build_ability_tiers`.
    if section.is_none() {
        for name in selected {
            if !names.iter().any(|candidate| names_equal(candidate, name)) {
                names.push(name.clone());
            }
        }
    }
    let options = names
        .into_iter()
        .map(|name| AbilityOption {
            effect: ability_effect(data, Some(species), &name),
            selected: selected.iter().any(|current| names_equal(current, &name)),
            name,
        })
        .collect();
    AbilityTierView {
        tier,
        section: section.map(str::to_owned),
        label: section.unwrap_or_else(|| tier.label()).to_owned(),
        note: if state.level < unlock && unlock > 0.0 {
            format!("usually Lv {} · tutor", SheetRules::format_level(unlock))
        } else {
            Default::default()
        },
        options,
    }
}

fn sheet_ability_names(data: &GameData, record: &SheetRecord) -> HashSet<String> {
    let state = &record.state;
    let mut names = HashSet::new();
    for name in state
        .base_abilities
        .iter()
        .chain(state.advanced_abilities.iter())
        .chain(state.high_abilities.iter())
        .chain(state.custom_abilities.iter())
        .chain(state.extra_abilities.iter())
    {
        names.insert(normalized(name));
    }
    if let Some(species) = data.find_pokemon(&state.chosen_pokemon) {
        for tier in [
            AbilityTier::Base,
            AbilityTier::Advanced,
            AbilityTier::High,
            AbilityTier::Custom,
        ] {
            for name in ability_pool(species, tier, None) {
                names.insert(normalized(&name));
            }
        }
    }
    names
}

fn ability_candidates_for(
    data: &GameData,
    record: &SheetRecord,
    search: &str,
    checked: &BTreeSet<String>,
) -> Vec<AbilityOption> {
    let taken = sheet_ability_names(data, record);
    let query = normalized(search);
    let mut seen = HashSet::new();
    let mut candidates: Vec<AbilityOption> = data
        .abilities
        .iter()
        .filter(|ability| !ability.name.trim().is_empty())
        .filter(|ability| seen.insert(normalized(&ability.name)))
        .filter(|ability| !taken.contains(&normalized(&ability.name)))
        .filter(|ability| {
            query.is_empty()
                || normalized(&ability.name).contains(&query)
                || normalized(ability.effect.as_deref().unwrap_or("")).contains(&query)
                || checked.contains(&normalized(&ability.name))
        })
        .map(|ability| AbilityOption {
            name: ability.name.trim().to_owned(),
            effect: ability.effect.clone().unwrap_or_default(),
            selected: checked.contains(&normalized(&ability.name)),
        })
        .collect();
    candidates.sort_by_key(|left| normalized(&left.name));
    candidates
}

fn move_list(state: &SheetState, kind: MoveKind) -> &Vec<String> {
    match kind {
        MoveKind::LevelUp => &state.chosen_moves,
        MoveKind::Egg => &state.egg_moves,
        MoveKind::Tutor => &state.tutor_moves,
        MoveKind::Tm => &state.tm_moves,
    }
}

fn move_list_mut(state: &mut SheetState, kind: MoveKind) -> &mut Vec<String> {
    match kind {
        MoveKind::LevelUp => &mut state.chosen_moves,
        MoveKind::Egg => &mut state.egg_moves,
        MoveKind::Tutor => &mut state.tutor_moves,
        MoveKind::Tm => &mut state.tm_moves,
    }
}

fn move_locks(state: &SheetState, kind: MoveKind) -> Option<&Vec<String>> {
    match kind {
        MoveKind::LevelUp => None,
        MoveKind::Egg => Some(&state.locked_egg_moves),
        MoveKind::Tutor => Some(&state.locked_tutor_moves),
        MoveKind::Tm => Some(&state.locked_tm_moves),
    }
}

fn move_locks_mut(state: &mut SheetState, kind: MoveKind) -> Option<&mut Vec<String>> {
    match kind {
        MoveKind::LevelUp => None,
        MoveKind::Egg => Some(&mut state.locked_egg_moves),
        MoveKind::Tutor => Some(&mut state.locked_tutor_moves),
        MoveKind::Tm => Some(&mut state.locked_tm_moves),
    }
}

fn move_options_for(
    data: &GameData,
    record: &SheetRecord,
    kind: MoveKind,
    include_early: bool,
) -> Vec<MoveOption> {
    let state = &record.state;
    let Some(species) = data.find_pokemon(&state.chosen_pokemon) else {
        return Vec::new();
    };
    let entries: Vec<LearnsetMove> = match kind {
        MoveKind::LevelUp => {
            let mut entries: Vec<LearnsetMove> = species
                .moves
                .iter()
                .filter(|entry| include_early || entry.level as f64 <= state.level)
                .cloned()
                .collect();
            entries.sort_by_key(|entry| entry.level);
            entries
        }
        MoveKind::Egg => data.effective_egg_moves(species),
        MoveKind::Tutor => species.tutor_moves.clone(),
        MoveKind::Tm => species.tm_moves.clone(),
    };
    let mut seen = HashSet::new();
    let mut options = Vec::new();
    for entry in entries {
        let learned = data.find_move(&entry.name);
        let name = learned
            .map(|move_data| move_data.name.clone())
            .unwrap_or_else(|| entry.name.replace(':', "").trim().to_owned());
        if name.is_empty() || !seen.insert(normalized(&name)) {
            continue;
        }
        let types = learned
            .map(|move_data| move_data.types.clone())
            .unwrap_or_else(|| {
                entry
                    .all_types()
                    .into_iter()
                    .map(|value| value.trim().to_owned())
                    .collect()
            });
        let early = kind == MoveKind::LevelUp && entry.level as f64 > state.level;
        let types_label = types
            .iter()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
            .join("/");
        let level_label = if kind == MoveKind::LevelUp {
            format!("Lv {} — ", entry.level)
        } else {
            String::new()
        };
        let early_label = if early { " · early (tutor)" } else { "" };
        options.push(MoveOption {
            label: format!("{level_label}{name} ({types_label}){early_label}"),
            name,
            types,
            level: (kind == MoveKind::LevelUp).then_some(entry.level),
            early,
        });
    }
    options
}

fn move_rows_for(data: &GameData, record: &SheetRecord, kind: MoveKind) -> Vec<MoveRowView> {
    let state = &record.state;
    let species = data.find_pokemon(&state.chosen_pokemon);
    move_list(state, kind)
        .iter()
        .map(|name| {
            let move_data = SheetRules::resolve_move(name, species, |name| data.find_move(name));
            let final_roll = species
                .map(|species| {
                    SheetRules::updated_roll(species, &state.db_buff_by_move, &move_data)
                })
                .unwrap_or_else(|| move_data.roll.clone().unwrap_or_default());
            let can_have_db_buff = SheetRules::can_have_db_buff(&move_data);
            MoveRowView {
                kind,
                final_roll,
                db_buff: if can_have_db_buff {
                    state
                        .db_buff_by_move
                        .get(&move_data.name)
                        .copied()
                        .unwrap_or(0)
                } else {
                    0
                },
                locked: move_locks(state, kind).is_some_and(|locks| {
                    locks
                        .iter()
                        .any(|candidate| move_names_equal(candidate, &move_data.name))
                }),
                can_lock: kind != MoveKind::LevelUp,
                can_have_db_buff,
                move_data,
            }
        })
        .collect()
}

/// Consume Ctrl/Cmd+S in either form produced by egui backends: modifiers on
/// the key event itself, or a separate `ModifiersChanged` event updating
/// `InputState::modifiers`. The latter is not visible to `consume_key`, which
/// examines each key event's own modifier field.
fn consume_save_shortcut(input: &mut egui::InputState) -> bool {
    let event_shortcut = input.consume_key(egui::Modifiers::CTRL, egui::Key::S)
        || input.consume_key(egui::Modifiers::COMMAND, egui::Key::S)
        || input.consume_key(egui::Modifiers::MAC_CMD, egui::Key::S);
    if event_shortcut {
        return true;
    }

    let state_shortcut = input.key_pressed(egui::Key::S)
        && (input.modifiers.ctrl || input.modifiers.command || input.modifiers.mac_cmd);
    if state_shortcut {
        input.events.retain(|event| {
            !matches!(
                event,
                egui::Event::Key {
                    key,
                    pressed: true,
                    ..
                } if *key == egui::Key::S
            )
        });
    }
    state_shortcut
}

fn render_empty_editor(ui: &mut Ui, actions: &mut Vec<EditorAction>) {
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new("Sheet Editor").heading().strong());
        ui.add_space(SPACING_SM);
        ui.label("Build a Pokémon RPG sheet: species, fractional level, nature, abilities, points, moves, and live final previews.");
        ui.label(RichText::new("Open an existing sheet from the Sheets page, or start a new draft here.").weak());
        ui.add_space(SPACING_SM);
        if ui.button("+ Create a new sheet").clicked() {
            actions.push(EditorAction::StartNew);
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn render_editor(
    ui: &mut Ui,
    data: &GameData,
    snapshot: &EditorSnapshot,
    resolver: Option<&ImageResolver>,
    cache: &mut ImageTextureCache,
    state: &mut EditorUiState,
    actions: &mut Vec<EditorAction>,
) {
    render_toolbar(ui, snapshot, state, actions);
    render_messages(ui, state);
    if let Some(warning) = &snapshot.species_warning {
        ui.colored_label(context_palette(ui.ctx()).error, warning);
        ui.add_space(SPACING_SM);
    }
    render_species_section(ui, data, snapshot, resolver, cache, state, actions);
    if snapshot.species.is_some() {
        render_basics_section(ui, snapshot, actions);
        render_nature_section(ui, snapshot, actions);
        render_abilities_section(ui, data, snapshot, state, actions);
        render_points_section(ui, snapshot, actions);
        render_preview_section(ui, snapshot, resolver, cache);
        render_tutor_section(ui, snapshot, actions);
        render_moves_section(ui, snapshot, state, actions);
        render_notes_sections(ui, snapshot, actions);
    }
}

fn render_toolbar(
    ui: &mut Ui,
    snapshot: &EditorSnapshot,
    state: &mut EditorUiState,
    actions: &mut Vec<EditorAction>,
) {
    let title = if snapshot.original_id.is_some() {
        format!("Editing \"{}\"", snapshot.record.nickname)
    } else {
        "New sheet".to_owned()
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(title).size(20.0).strong());
        if snapshot.dirty {
            ui.label(
                RichText::new("● unsaved")
                    .small()
                    .color(context_palette(ui.ctx()).warning),
            );
        }
        ui.label(
            RichText::new(format!(
                "revision {} · {}",
                snapshot.revision,
                snapshot.original_id.as_deref().unwrap_or("new record")
            ))
            .small()
            .weak(),
        );
    });
    ui.add_space(SPACING_SM);
    ui.horizontal_wrapped(|ui| {
        ui.label("Nickname");
        let mut nickname = snapshot.record.nickname.clone();
        if ui
            .add(
                egui::TextEdit::singleline(&mut nickname)
                    .hint_text("Required to save")
                    .desired_width(220.0),
            )
            .changed()
        {
            actions.push(EditorAction::SetNickname(nickname));
        }
        ui.label("Status");
        if let Some(status) = choice(
            ui,
            "sheet_editor_status",
            &snapshot.record.status,
            SheetRules::STATUSES,
            "Status…",
        ) {
            actions.push(EditorAction::SetStatus(status));
        }
        let mut auto_save = state.auto_save;
        if ui.checkbox(&mut auto_save, "Auto-save").changed() {
            actions.push(EditorAction::SetAutoSave(auto_save));
        }
        if ui.button("Save").on_hover_text("Ctrl/Cmd+S").clicked() {
            actions.push(EditorAction::Save);
        }
        if ui.button("Done ✓").clicked() {
            actions.push(EditorAction::Done);
        }
        if ui.button("Cancel").clicked() {
            actions.push(EditorAction::Cancel);
        }
    });
    ui.label(RichText::new(&state.save_status).small().weak());
    ui.add_space(SPACING_SM);
    ui.separator();
    ui.add_space(SPACING_SM);
}

fn render_messages(ui: &mut Ui, state: &EditorUiState) {
    let colors = context_palette(ui.ctx());
    if let Some(error) = &state.error {
        ui.colored_label(colors.error, format!("Error: {error}"));
    }
    if let Some(notice) = &state.notice {
        ui.colored_label(colors.info, notice);
    }
    if state.error.is_some() || state.notice.is_some() {
        ui.add_space(SPACING_SM);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_species_section(
    ui: &mut Ui,
    data: &GameData,
    snapshot: &EditorSnapshot,
    resolver: Option<&ImageResolver>,
    cache: &mut ImageTextureCache,
    state: &mut EditorUiState,
    actions: &mut Vec<EditorAction>,
) {
    ui_section(ui, "Pokémon", |ui| {
        ui.horizontal_wrapped(|ui| {
            let mut search = state.species_search.clone();
            if ui
                .add(
                    egui::TextEdit::singleline(&mut search)
                        .hint_text("Search name or type…")
                        .desired_width(280.0),
                )
                .changed()
            {
                state.species_search = search;
                state.species_picker_open = true;
            }
            let browse_label = if state.species_picker_open {
                "Hide results"
            } else {
                "Browse species"
            };
            if ui.button(browse_label).clicked() {
                state.species_picker_open = !state.species_picker_open;
            }
        });
        ui.label(
            RichText::new(
                "Changing species restarts the build; nickname, notes, extension fields, folder, and play state are retained.",
            )
            .small()
            .weak(),
        );

        if state.species_picker_open {
            let matches = filtered_species_for(data, &state.species_search);
            egui::ScrollArea::vertical()
                .id_salt("sheet_editor_species_results")
                .max_height(320.0)
                .show(ui, |ui| {
                    for species in matches.iter().take(200) {
                        ui.horizontal_wrapped(|ui| {
                            show_sprite(ui, cache, resolver, species, 40.0);
                            if ui.selectable_label(false, species.display_name()).clicked() {
                                actions.push(EditorAction::SelectSpecies(species.name.clone()));
                            }
                            type_badges(ui, &species.pokemon_types);
                        });
                        ui.add_space(2.0);
                    }
                    if matches.len() > 200 {
                        ui.label(
                            RichText::new(format!(
                                "Showing the first 200 of {} matches; refine the search.",
                                matches.len()
                            ))
                            .small()
                            .weak(),
                        );
                    }
                    if matches.is_empty() {
                        ui.label("No species match this search.");
                    }
                });
        }

        if let Some(species) = &snapshot.species {
            ui.add_space(SPACING_SM);
            ui.separator();
            ui.add_space(SPACING_SM);
            ui.horizontal_wrapped(|ui| {
                show_sprite(ui, cache, resolver, species, 96.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(species.display_name()).size(20.0).strong());
                    if species.display_name() != species.name {
                        ui.label(RichText::new(&species.name).small().weak());
                    }
                    type_badges(ui, &species.pokemon_types);
                    let ratio = if species.is_genderless() {
                        "Genderless".to_owned()
                    } else {
                        format!(
                            "Gender ratio: {}% male / {}% female",
                            species.gender_ratio_m.unwrap_or(50.0),
                            species.gender_ratio_f.unwrap_or(50.0)
                        )
                    };
                    ui.label(RichText::new(ratio).small().weak());
                });
            });
        }
    });
    ui.add_space(SPACING_SM);
}

fn render_basics_section(ui: &mut Ui, snapshot: &EditorSnapshot, actions: &mut Vec<EditorAction>) {
    let state = &snapshot.record.state;
    ui_section(ui, "Basics", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                ui.label("Level (fractional)");
                let mut level = state.level;
                if ui
                    .add(
                        egui::DragValue::new(&mut level)
                            .range(1.0..=SheetRules::MAX_LEVEL as f64)
                            .speed(0.25)
                            .fixed_decimals(2)
                            .min_size(egui::vec2(120.0, 32.0)),
                    )
                    .changed()
                {
                    actions.push(EditorAction::SetLevel(level));
                }
                ui.label(
                    RichText::new(format!(
                        "{} whole level(s) for points/HP",
                        SheetRules::whole_level(state.level)
                    ))
                    .small()
                    .weak(),
                );
            });
            ui.vertical(|ui| {
                ui.label("Experience / 100");
                let mut experience = state.experience;
                if ui
                    .add(
                        egui::DragValue::new(&mut experience)
                            .range(0..=SheetRules::MAX_EXPERIENCE)
                            .min_size(egui::vec2(110.0, 32.0)),
                    )
                    .changed()
                {
                    actions.push(EditorAction::SetExperience(experience));
                }
            });
            ui.vertical(|ui| {
                ui.label("Loyalty / 10");
                let mut loyalty = state.loyalty;
                if ui
                    .add(
                        egui::DragValue::new(&mut loyalty)
                            .range(SheetRules::MIN_LOYALTY..=SheetRules::MAX_LOYALTY)
                            .min_size(egui::vec2(110.0, 32.0)),
                    )
                    .changed()
                {
                    actions.push(EditorAction::SetLoyalty(loyalty));
                }
            });
        });
        ui.add_space(SPACING_SM);
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                ui.label("Rarity");
                if let Some(value) = choice(
                    ui,
                    "sheet_editor_rarity",
                    &state.rarity,
                    SheetRules::RARITIES,
                    "Pick…",
                ) {
                    actions.push(EditorAction::SetRarity(value));
                }
            });
            ui.vertical(|ui| {
                ui.label("Card");
                if let Some(value) = choice(
                    ui,
                    "sheet_editor_card",
                    &state.card,
                    SheetRules::CARDS,
                    "Pick…",
                ) {
                    actions.push(EditorAction::SetCard(value));
                }
            });
            ui.vertical(|ui| {
                ui.label("Gender");
                ui.horizontal(|ui| {
                    if let Some(value) = choice(
                        ui,
                        "sheet_editor_gender",
                        &state.gender,
                        SheetRules::GENDERS,
                        "Pick…",
                    ) {
                        actions.push(EditorAction::SetGender(value));
                    }
                    if ui
                        .add_enabled(state.gender.trim().is_empty(), egui::Button::new("Roll"))
                        .on_hover_text("Roll using the species gender ratio")
                        .clicked()
                    {
                        actions.push(EditorAction::RollGender);
                    }
                });
            });
        });
    });
    ui.add_space(SPACING_SM);
}

fn render_nature_section(ui: &mut Ui, snapshot: &EditorSnapshot, actions: &mut Vec<EditorAction>) {
    let state = &snapshot.record.state;
    ui_section(ui, "Nature", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                ui.label("Buff");
                if let Some(value) = choice(
                    ui,
                    "sheet_editor_nature_buff",
                    &state.buffed_stat,
                    SheetRules::STAT_NAMES,
                    "Stat…",
                ) {
                    actions.push(EditorAction::SetBuffed(value));
                }
            });
            ui.vertical(|ui| {
                ui.label("Lower");
                if let Some(value) = choice(
                    ui,
                    "sheet_editor_nature_lower",
                    &state.lowered_stat,
                    SheetRules::STAT_NAMES,
                    "Stat…",
                ) {
                    actions.push(EditorAction::SetLowered(value));
                }
            });
            let remaining = state.remaining_rolls;
            if ui
                .add_enabled(
                    remaining > 0,
                    egui::Button::new(format!("Roll ({remaining} left)")),
                )
                .clicked()
            {
                actions.push(EditorAction::RollNature);
            }
        });
        let nature = if state.buffed_stat.is_empty() || state.lowered_stat.is_empty() {
            "No nature yet".to_owned()
        } else {
            let name = SheetRules::nature_name(&state.buffed_stat, &state.lowered_stat);
            if name.is_empty() {
                format!("+{} / -{}", state.buffed_stat, state.lowered_stat)
            } else {
                name
            }
        };
        ui.label(RichText::new(nature).strong());
        if let Some(rolls) = &state.rolled_natures
            && !rolls.is_empty()
        {
            ui.label(
                RichText::new("Rolled natures — select one to reuse it")
                    .small()
                    .weak(),
            );
            ui.horizontal_wrapped(|ui| {
                for (index, rolled) in rolls.iter().enumerate() {
                    let current =
                        rolled.buffed == state.buffed_stat && rolled.lowered == state.lowered_stat;
                    let label = format!(
                        "Roll {}: {}",
                        index + 1,
                        SheetRules::nature_name(&rolled.buffed, &rolled.lowered)
                    );
                    if ui.selectable_label(current, label).clicked() {
                        actions.push(EditorAction::PickNature(index));
                    }
                }
            });
        }
    });
    ui.add_space(SPACING_SM);
}

fn choice(
    ui: &mut Ui,
    id: &str,
    current: &str,
    options: &[&str],
    placeholder: &str,
) -> Option<String> {
    let mut selected = None;
    let selected_text = if current.is_empty() {
        placeholder.to_owned()
    } else {
        current.to_owned()
    };
    egui::ComboBox::from_id_salt(id)
        .selected_text(selected_text)
        .show_ui(ui, |ui| {
            for option in options {
                if ui.selectable_label(current == *option, *option).clicked() {
                    selected = Some((*option).to_owned());
                }
            }
        });
    selected
}

fn show_sprite(
    ui: &mut Ui,
    cache: &mut ImageTextureCache,
    resolver: Option<&ImageResolver>,
    species: &PokemonSpecies,
    size: f32,
) {
    let path = resolver.and_then(|resolver| resolver.resolve_default(&species.name));
    ui.allocate_ui(egui::vec2(size, size), |ui| {
        ui.centered_and_justified(|ui| match path {
            Some(path) => match cache.get(ui.ctx(), path, DEFAULT_DECODE_WIDTH) {
                Ok(texture) => {
                    let _ = ui.add(
                        egui::Image::from_texture(&texture)
                            .max_size(egui::vec2(size, size))
                            .alt_text(format!("{} sprite", species.display_name())),
                    );
                }
                Err(error) => {
                    ui.label(RichText::new("!").strong())
                        .on_hover_text(format!("Sprite error: {error}"));
                }
            },
            None => {
                let response = ui.label(RichText::new("◉").size((size * 0.35).max(18.0)).weak());
                if resolver.is_some() {
                    response.on_hover_text("No sprite found");
                } else {
                    response.on_hover_text("Connect an image resolver to show sprites");
                }
            }
        });
    });
}

fn render_abilities_section(
    ui: &mut Ui,
    data: &GameData,
    snapshot: &EditorSnapshot,
    state: &mut EditorUiState,
    actions: &mut Vec<EditorAction>,
) {
    let sheet_state = &snapshot.record.state;
    ui_section(ui, "Abilities", |ui| {
        if sheet_state.level < SheetRules::HIGH_ABILITY_LEVEL {
            ui.label(
                RichText::new(format!(
                    "Advanced abilities usually unlock at level {}, high abilities at level {}. Early picks are allowed through the tutor mechanic.",
                    SheetRules::format_level(SheetRules::ADVANCED_ABILITY_LEVEL),
                    SheetRules::format_level(SheetRules::HIGH_ABILITY_LEVEL)
                ))
                .small()
                .weak(),
            );
        }
        for tier in &snapshot.ability_tiers {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(&tier.label).strong());
                    if !tier.note.is_empty() {
                        ui.label(RichText::new(&tier.note).small().weak())
                            .on_hover_text(
                                "Below the usual level: allowed as an early tutor unlock",
                            );
                    }
                });
                for option in &tier.options {
                    let response = ui
                        .selectable_label(option.selected, &option.name)
                        .on_hover_text(effect_hover(&option.name, &option.effect));
                    if response.clicked() {
                        actions.push(EditorAction::ToggleAbility {
                            tier: tier.tier,
                            name: option.name.clone(),
                            selected: !option.selected,
                        });
                    }
                }
                let can_roll =
                    !tier.options.is_empty() && tier.options.iter().all(|option| !option.selected);
                if ui
                    .add_enabled(can_roll, egui::Button::new("Roll"))
                    .on_hover_text("Replace an empty tier with one random ability")
                    .clicked()
                {
                    actions.push(EditorAction::RollAbility {
                        tier: tier.tier,
                        section: tier.section.clone(),
                    });
                }
            });
            for option in tier.options.iter().filter(|option| option.selected) {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "{}: {}",
                            option.name,
                            effect_hover(&option.name, &option.effect)
                        ))
                        .small()
                        .weak(),
                    )
                    .wrap(),
                );
            }
        }

        ui.add_space(SPACING_SM);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Extra").strong());
            for option in &snapshot.extra_abilities {
                if ui
                    .selectable_label(true, format!("{}  ✕", option.name))
                    .on_hover_text(effect_hover(&option.name, &option.effect))
                    .clicked()
                {
                    actions.push(EditorAction::RemoveExtraAbility(option.name.clone()));
                }
            }
            if snapshot.extra_abilities.is_empty() {
                ui.label(RichText::new("No extra ability.").small().weak());
            }
            if ui.button("Add…").clicked() {
                state.ability_picker_open = !state.ability_picker_open;
            }
        });

        if state.ability_picker_open {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let mut search = state.ability_search.clone();
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut search)
                            .hint_text("Search abilities or effects…")
                            .desired_width(320.0),
                    )
                    .changed()
                {
                    state.ability_search = search;
                }
            });
            let candidates = ability_candidates_for(
                data,
                &snapshot.record,
                &state.ability_search,
                &state.ability_checked,
            );
            egui::ScrollArea::vertical()
                .id_salt("sheet_editor_ability_candidates")
                .max_height(250.0)
                .show(ui, |ui| {
                    for option in &candidates {
                        let mut checked = option.selected;
                        let response = ui.checkbox(&mut checked, &option.name);
                        if response.changed() {
                            let key = normalized(&option.name);
                            if checked {
                                state.ability_checked.insert(key);
                            } else {
                                state.ability_checked.remove(&key);
                            }
                        }
                        let summary = option.effect.lines().next().unwrap_or("").trim();
                        if !summary.is_empty() {
                            ui.label(RichText::new(summary).small().weak())
                                .on_hover_text(&option.effect);
                        }
                    }
                    if candidates.is_empty() {
                        ui.label("No known abilities match and are available as extras.");
                    }
                });
            ui.horizontal_wrapped(|ui| {
                let checked_names: Vec<String> = candidates
                    .iter()
                    .filter(|option| option.selected)
                    .map(|option| option.name.clone())
                    .collect();
                if ui
                    .add_enabled(
                        !checked_names.is_empty(),
                        egui::Button::new(format!("Add selected ({})", checked_names.len())),
                    )
                    .clicked()
                {
                    actions.push(EditorAction::AddExtraAbilities(checked_names));
                }
                if ui.small_button("Clear selection").clicked() {
                    state.ability_checked.clear();
                }
                let typed = state.ability_search.trim().to_owned();
                let taken = sheet_ability_names(data, &snapshot.record);
                let can_add_typed = !typed.is_empty()
                    && data.find_ability(&typed).is_none()
                    && !taken.contains(&normalized(&typed));
                if can_add_typed
                    && ui
                        .small_button(format!("Add \"{typed}\" (homebrew)"))
                        .on_hover_text(
                            "This name is not in abilities.json; it will have no effect text",
                        )
                        .clicked()
                {
                    actions.push(EditorAction::AddExtraAbilities(vec![typed]));
                }
                if ui.small_button("Close").clicked() {
                    state.ability_picker_open = false;
                }
            });
        }
    });
    ui.add_space(SPACING_SM);
}

fn effect_hover(name: &str, effect: &str) -> String {
    if effect.trim().is_empty() {
        format!("No data for \"{name}\"")
    } else {
        effect.to_owned()
    }
}

fn render_points_section(ui: &mut Ui, snapshot: &EditorSnapshot, actions: &mut Vec<EditorAction>) {
    let state = &snapshot.record.state;
    let preview = &snapshot.preview;
    let species = snapshot.species.as_ref().expect("points require species");
    let colors = context_palette(ui.ctx());
    ui_section(ui, "Level-up points", |ui| {
        let available_color = if preview.available_points < 0 {
            colors.warning
        } else {
            colors.text
        };
        ui.colored_label(
            available_color,
            format!(
                "Available points: {}  (9 + {} whole level − spent)",
                preview.available_points,
                SheetRules::whole_level(state.level)
            ),
        );
        if preview.available_points < 0 {
            ui.label(
                RichText::new("⚠ Overstated: more points are spent than this level allows.")
                    .small()
                    .color(colors.warning),
            );
        }
        egui::Grid::new("sheet_editor_stat_points")
            .num_columns(5)
            .spacing(egui::vec2(12.0, 4.0))
            .show(ui, |ui| {
                for heading in ["Stat", "Base", "Points", "Buff", "Final"] {
                    ui.label(RichText::new(heading).strong());
                }
                ui.end_row();
                for stat in Stat::ALL {
                    let key = stat.as_str();
                    let buffed =
                        state.buffed_stat == key && state.buffed_stat != state.lowered_stat;
                    let lowered =
                        state.lowered_stat == key && state.buffed_stat != state.lowered_stat;
                    let stat_color = if buffed {
                        colors.success
                    } else if lowered {
                        colors.error
                    } else {
                        colors.text
                    };
                    ui.colored_label(stat_color, stat_label(stat));
                    ui.label(species.base_stat(stat).to_string());
                    let mut points = state.points(stat);
                    if ui
                        .add(
                            egui::DragValue::new(&mut points)
                                .range(0..=i32::MAX)
                                .min_size(egui::vec2(90.0, 30.0)),
                        )
                        .changed()
                    {
                        actions.push(EditorAction::SetPoints(stat, points));
                    }
                    let buff = preview
                        .stat_buffs
                        .as_ref()
                        .and_then(|buffs| buffs.get(key))
                        .map(|value| signed(*value))
                        .unwrap_or_else(|| "—".to_owned());
                    ui.colored_label(stat_color, buff);
                    let final_value = preview
                        .final_stats
                        .as_ref()
                        .and_then(|stats| stats.get(key))
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "—".to_owned());
                    ui.colored_label(stat_color, RichText::new(final_value).strong());
                    ui.end_row();
                }
            });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(preview.available_points > 0, egui::Button::new("Auto"))
                .on_hover_text("Spend remaining points proportionally to base stats")
                .clicked()
            {
                actions.push(EditorAction::AutoPoints);
            }
            if ui.button("Reset").clicked() {
                actions.push(EditorAction::ResetPoints);
            }
        });
        ui.label(
            RichText::new("Final stats, HP, and evades appear once nature is set and every point is spent. Overspending is allowed and remains visible.")
                .small()
                .weak(),
        );
    });
    ui.add_space(SPACING_SM);
}

fn render_preview_section(
    ui: &mut Ui,
    snapshot: &EditorSnapshot,
    resolver: Option<&ImageResolver>,
    cache: &mut ImageTextureCache,
) {
    let state = &snapshot.record.state;
    let preview = &snapshot.preview;
    let species = snapshot.species.as_ref().expect("preview requires species");
    ui_section(ui, "Live sheet preview", |ui| {
        ui.horizontal_wrapped(|ui| {
            show_sprite(ui, cache, resolver, species, 120.0);
            ui.vertical(|ui| {
                let nickname = if snapshot.record.nickname.trim().is_empty() {
                    "(no nickname)"
                } else {
                    &snapshot.record.nickname
                };
                ui.label(RichText::new(nickname).size(22.0).strong());
                ui.label(RichText::new(species.display_name()).weak());
                type_badges(ui, &species.pokemon_types);
                ui.horizontal_wrapped(|ui| {
                    for chip in [
                        format!("Lv. {}", SheetRules::format_level(state.level)),
                        format!("XP {} / 100", state.experience),
                        format!("Loyalty {} / 10", state.loyalty),
                        format!("Rarity: {}", display_or_dash(&state.rarity)),
                        format!("Card: {}", display_or_dash(&state.card)),
                        format!(
                            "Gender: {} {}",
                            SheetRules::gender_symbol(Some(&state.gender)),
                            display_or_dash(&state.gender)
                        ),
                    ] {
                        ui.label(chip);
                    }
                });
            });
        });
        ui.add_space(SPACING_SM);
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Hit points").strong());
                ui.label(
                    RichText::new(
                        preview
                            .hit_points
                            .map(|value| value.to_string())
                            .unwrap_or_else(|| "—".to_owned()),
                    )
                    .size(22.0)
                    .strong(),
                );
            });
            ui.vertical(|ui| {
                ui.label(RichText::new("Evades").strong());
                ui.label(
                    preview
                        .evades
                        .map(|evades| {
                            format!(
                                "Phys {} · Spec {} · Speed {}",
                                evades.physical, evades.special, evades.speed
                            )
                        })
                        .unwrap_or_else(|| "—".to_owned()),
                );
            });
            ui.vertical(|ui| {
                ui.label(RichText::new("Tutor points").strong());
                ui.label(
                    RichText::new(preview.tutor_points.to_string())
                        .size(22.0)
                        .strong(),
                );
            });
        });
        ui.label(
            RichText::new("HP = whole level + (HP × 3) + 10 · Evade = stat / 10 · Tutor point every 5 whole levels")
                .small()
                .weak(),
        );

        ui.add_space(SPACING_SM);
        ui.separator();
        ui.label(RichText::new("Moves on the final sheet").strong());
        ui.label(
            RichText::new(format!(
                "{} level-up move(s) · {} locked · {} on the sheet",
                state.chosen_moves.len(),
                SheetRules::total_locked_moves(state),
                preview.moves.len()
            ))
            .small()
            .weak(),
        );
        if preview.moves.is_empty() {
            ui.label(RichText::new("No moves on the final table yet.").weak());
        }
        for (index, move_data) in preview.moves.iter().enumerate() {
            if index == SheetRules::FIRST_TABLE_MOVES {
                ui.separator();
                ui.label(
                    RichText::new("Second move table (after the first six)")
                        .small()
                        .weak(),
                );
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new((index + 1).to_string()).weak());
                ui.label(RichText::new(&move_data.name).strong())
                    .on_hover_text(move_data.effect.as_deref().unwrap_or(""));
                ui.label(RichText::new(move_data.types_label()).small());
                ui.monospace(move_data.roll.as_deref().unwrap_or(""));
                class_badge(
                    ui,
                    SheetRules::format_class(move_data.move_class.as_deref()),
                );
                let ac = move_data.ac.as_deref().unwrap_or("");
                ui.label(if ac.eq_ignore_ascii_case("none") {
                    "/"
                } else {
                    ac
                });
            });
        }
    });
    ui.add_space(SPACING_SM);

    let colors = context_palette(ui.ctx());
    ui_section(ui, "Validation", |ui| {
        if preview.issues.errors.is_empty() && preview.issues.missing.is_empty() {
            ui.colored_label(colors.success, "The sheet is complete and valid.");
        } else {
            for error in &preview.issues.errors {
                ui.colored_label(colors.error, format!("Error: {error}"));
            }
            for missing in &preview.issues.missing {
                ui.colored_label(colors.warning, format!("To finish: {missing}"));
            }
        }
        if preview.is_complete && !preview.issues.errors.is_empty() {
            ui.label(
                RichText::new("Required fields are complete, but the validation errors above still need attention.")
                    .small()
                    .weak(),
            );
        }
        ui.label(
            RichText::new("Saving a draft and export/readiness validation are separate; the shell decides when to persist it.")
                .small()
                .weak(),
        );
    });
    ui.add_space(SPACING_SM);
}

fn stat_label(stat: Stat) -> &'static str {
    match stat {
        Stat::SPATK => "SP.ATK",
        Stat::SPDEF => "SP.DEF",
        _ => stat.as_str(),
    }
}

fn signed(value: i32) -> String {
    if value > 0 {
        format!("+{value}")
    } else {
        value.to_string()
    }
}

fn display_or_dash(value: &str) -> &str {
    if value.is_empty() { "—" } else { value }
}

fn render_tutor_section(ui: &mut Ui, snapshot: &EditorSnapshot, actions: &mut Vec<EditorAction>) {
    let state = &snapshot.record.state;
    let preview = &snapshot.preview;
    ui_section(ui, "Tutor points", |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(preview.tutor_points > 0, egui::Button::new("−"))
                .on_hover_text("Spend or remove one tutor point")
                .clicked()
            {
                actions.push(EditorAction::RemoveTutorPoint);
            }
            ui.label(
                RichText::new(preview.tutor_points.to_string())
                    .size(22.0)
                    .strong(),
            );
            if ui
                .button("+")
                .on_hover_text("Add one tutor point (reward, item, etc.)")
                .clicked()
            {
                actions.push(EditorAction::AddTutorPoint);
            }
            let detail = if state.tutor_points_adjustment == 0 {
                format!(
                    "{} from level (1 every 5 whole levels)",
                    preview.tutor_points_earned
                )
            } else {
                format!(
                    "{} from level {} by hand",
                    preview.tutor_points_earned,
                    signed(state.tutor_points_adjustment)
                )
            };
            ui.label(RichText::new(detail).small().weak());
            if ui.small_button("Reset").clicked() {
                actions.push(EditorAction::ResetTutorPoints);
            }
        });
        ui.label("Tutor notes");
        let mut notes = state.tutor_notes.clone();
        if ui
            .add(
                egui::TextEdit::multiline(&mut notes)
                    .hint_text("What tutor points were spent on; moves or abilities planned…")
                    .desired_rows(3)
                    .desired_width(ui.available_width().max(200.0)),
            )
            .changed()
        {
            actions.push(EditorAction::SetTutorNotes(notes));
        }
    });
    ui.add_space(SPACING_SM);
}

fn render_moves_section(
    ui: &mut Ui,
    snapshot: &EditorSnapshot,
    state: &mut EditorUiState,
    actions: &mut Vec<EditorAction>,
) {
    ui_section(ui, "Moves", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(
                    "Level-up moves stay in chosen order. Lock egg, tutor, or TM rows to force them onto the final table. Rolls include STAB (+2 DB) and manual DB buffs.",
                )
                .small()
                .weak(),
            );
            if ui.small_button("Unlock all").clicked() {
                actions.push(EditorAction::UnlockAllMoves);
            }
        });
        for kind in MoveKind::ALL {
            ui.add_space(SPACING_SM);
            ui.label(RichText::new(kind.label()).strong());
            if kind == MoveKind::LevelUp {
                ui.checkbox(
                    &mut state.show_early_moves,
                    "Show later moves as early tutor unlocks",
                );
            }
            let options = snapshot
                .move_options
                .get(&kind)
                .cloned()
                .unwrap_or_default();
            let selected = state.selected_moves.get(&kind).cloned().unwrap_or_default();
            let mut new_selection = selected.clone();
            let selected_label = options
                .iter()
                .find(|option| option.name == selected)
                .map(|option| option.label.clone())
                .unwrap_or_else(|| format!("Choose {}…", kind.label().to_lowercase()));
            egui::ComboBox::from_id_salt(format!("sheet_editor_move_picker_{}", kind.id()))
                .selected_text(selected_label)
                .width(360.0)
                .show_ui(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt(format!("sheet_editor_move_options_{}", kind.id()))
                        .max_height(360.0)
                        .show(ui, |ui| {
                            for option in &options {
                                if ui
                                    .selectable_label(selected == option.name, &option.label)
                                    .clicked()
                                {
                                    new_selection = option.name.clone();
                                }
                            }
                            if options.is_empty() {
                                ui.label("No moves in this list at the current level.");
                            }
                        });
                });
            if new_selection != selected {
                state.selected_moves.insert(kind, new_selection.clone());
            }
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        !new_selection.is_empty(),
                        egui::Button::new("Add"),
                    )
                    .clicked()
                {
                    actions.push(EditorAction::AddMove(kind, new_selection.clone()));
                }
                if kind == MoveKind::LevelUp && state.show_early_moves {
                    ui.label(
                        RichText::new("Later moves are allowed early through tutors; validation does not reject timing.")
                            .small()
                            .weak(),
                    );
                }
            });

            let rows = snapshot.move_rows.get(&kind).cloned().unwrap_or_default();
            if rows.is_empty() {
                ui.label(
                    RichText::new("No chosen moves in this list.")
                        .small()
                        .weak(),
                );
            }
            for (index, row) in rows.iter().enumerate() {
                if kind == MoveKind::LevelUp && index == SheetRules::FIRST_TABLE_MOVES {
                    ui.separator();
                    ui.label(
                        RichText::new("Moves below this line go to the second move table")
                            .small()
                            .weak(),
                    );
                }
                render_move_row(ui, row, actions);
            }
        }
    });
    ui.add_space(SPACING_SM);
}

fn render_move_row(ui: &mut Ui, row: &MoveRowView, actions: &mut Vec<EditorAction>) {
    let move_data = &row.move_data;
    let name = move_data.name.clone();
    let colors = context_palette(ui.ctx());
    let frame = egui::Frame::NONE
        .fill(if row.locked {
            colors.accent.linear_multiply(0.12)
        } else {
            colors.surface_alt
        })
        .stroke(egui::Stroke::new(1.0, colors.border))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::same(6));
    frame.show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&name).strong());
            ui.label(RichText::new(move_data.frequency.as_deref().unwrap_or("")).small());
            ui.label(format!("AC {}", move_data.ac.as_deref().unwrap_or("")))
                .on_hover_text("Accuracy check");
            ui.label(RichText::new(move_data.types_label()).small());
            ui.monospace(&row.final_roll);
            class_badge(
                ui,
                SheetRules::format_class(move_data.move_class.as_deref()),
            );
            ui.label(RichText::new(move_data.range.as_deref().unwrap_or("")).small());

            ui.label(if row.can_have_db_buff {
                "DB +"
            } else {
                "DB + (status: n/a)"
            });
            if ui
                .add_enabled(
                    row.can_have_db_buff && row.db_buff > 0,
                    egui::Button::new("−1"),
                )
                .clicked()
            {
                actions.push(EditorAction::SetMoveDbBuff(name.clone(), row.db_buff - 1));
            }
            let mut buff = row.db_buff;
            if ui
                .add_enabled(
                    row.can_have_db_buff,
                    egui::DragValue::new(&mut buff)
                        .range(0..=SheetRules::MAX_DB_BUFF)
                        .min_size(egui::vec2(64.0, 30.0)),
                )
                .on_hover_text(if row.can_have_db_buff {
                    "Extra damage base for this move, shared by duplicate lists"
                } else {
                    "Status moves cannot get a damage-base bonus"
                })
                .changed()
            {
                actions.push(EditorAction::SetMoveDbBuff(name.clone(), buff));
            }
            if ui
                .add_enabled(
                    row.can_have_db_buff && row.db_buff < SheetRules::MAX_DB_BUFF,
                    egui::Button::new("+1"),
                )
                .clicked()
            {
                actions.push(EditorAction::SetMoveDbBuff(name.clone(), row.db_buff + 1));
            }
            if row.can_lock
                && ui
                    .small_button(if row.locked { "Unlock" } else { "Lock" })
                    .on_hover_text("Locked moves are forced onto the final sheet")
                    .clicked()
            {
                actions.push(EditorAction::ToggleMoveLock(row.kind, name.clone()));
            }
            if ui.small_button("✕").on_hover_text("Remove move").clicked() {
                actions.push(EditorAction::RemoveMove(row.kind, name.clone()));
            }
        });
        let effect = move_data.effect.as_deref().unwrap_or("");
        if !effect.trim().is_empty() {
            ui.add(egui::Label::new(RichText::new(effect).small().weak()).wrap());
        }
    });
    ui.add_space(2.0);
}

fn render_notes_sections(ui: &mut Ui, snapshot: &EditorSnapshot, actions: &mut Vec<EditorAction>) {
    ui_section(ui, "Held object", |ui| {
        let mut held = snapshot.record.state.held_object.clone();
        if ui
            .add(
                egui::TextEdit::multiline(&mut held)
                    .hint_text("Object held by this Pokémon (name, effect…)")
                    .desired_rows(2)
                    .desired_width(ui.available_width().max(200.0)),
            )
            .changed()
        {
            actions.push(EditorAction::SetHeldObject(held));
        }
    });
    ui.add_space(SPACING_SM);
    ui_section(ui, "Notes", |ui| {
        let mut notes = snapshot.record.notes.clone();
        if ui
            .add(
                egui::TextEdit::multiline(&mut notes)
                    .hint_text(
                        "Free notes about this Pokémon (added at the end of the exported sheet)…",
                    )
                    .desired_rows(5)
                    .desired_width(ui.available_width().max(200.0)),
            )
            .changed()
        {
            actions.push(EditorAction::SetNotes(notes));
        }
    });
    ui.add_space(SPACING_SM);
}

#[cfg(test)]
mod tests {
    use super::*;
    use pokemon_rpg_studio_core::models::{AbilityData, SheetPlayState};
    use rand::rngs::mock::StepRng;
    use serde_json::json;

    fn learnset(name: &str, level: i32) -> LearnsetMove {
        LearnsetMove {
            name: name.to_owned(),
            level,
            ..LearnsetMove::default()
        }
    }

    fn move_data(name: &str, types: &[&str], class: &str, damage_base: i32) -> MoveData {
        MoveData {
            name: name.to_owned(),
            types: types.iter().map(|value| (*value).to_owned()).collect(),
            move_class: Some(class.to_owned()),
            damage_base,
            roll: Some(
                SheetRules::damage_base_to_roll(damage_base)
                    .unwrap_or("")
                    .to_owned(),
            ),
            frequency: Some("At Will".to_owned()),
            ac: Some("15".to_owned()),
            range: Some("Range 5".to_owned()),
            effect: Some(format!("{name} effect")),
            ..MoveData::default()
        }
    }

    fn fire_species() -> PokemonSpecies {
        PokemonSpecies {
            name: "Firemouse".to_owned(),
            stat_hp: 10,
            stat_atk: 20,
            stat_def: 30,
            stat_sp_atk: 40,
            stat_sp_def: 50,
            stat_spd: 60,
            pokemon_types: vec!["Fire".to_owned(), "Normal".to_owned()],
            gender_ratio_m: Some(100.0),
            gender_ratio_f: Some(0.0),
            base_abilities: vec![AbilityRef::new("Blaze"), AbilityRef::new("Flash Fire")],
            advanced_abilities: vec![AbilityRef::new("Fire Advanced")],
            high_abilities: vec![AbilityRef::new("High Power")],
            custom_abilities: Some(BTreeMap::from([(
                "Secret".to_owned(),
                AbilityRef::new("Custom Art"),
            )])),
            moves: vec![
                learnset("Ember:", 1),
                learnset("Tackle", 1),
                learnset("Flame Charge", 5),
                learnset("Future Move", 150),
            ],
            egg_moves: vec![learnset("Egg Move", 0)],
            tm_moves: vec![learnset("Status TM", 0)],
            tutor_moves: vec![learnset("Tutor Punch", 0)],
            ..PokemonSpecies::default()
        }
    }

    fn water_species() -> PokemonSpecies {
        PokemonSpecies {
            name: "Waterturtle".to_owned(),
            stat_hp: 20,
            stat_atk: 10,
            stat_def: 40,
            stat_sp_atk: 30,
            stat_sp_def: 50,
            stat_spd: 20,
            pokemon_types: vec!["Water".to_owned()],
            gender_ratio_m: Some(-1.0),
            gender_ratio_f: Some(-1.0),
            ..PokemonSpecies::default()
        }
    }

    fn test_data() -> GameData {
        let moves = vec![
            move_data("Ember", &["Fire"], "Special", 1),
            move_data("Tackle", &["Normal"], "Physical", 2),
            move_data("Flame Charge", &["Fire"], "Physical", 3),
            move_data("Future Move", &["Fire"], "Special", 4),
            move_data("Egg Move", &["Normal"], "Physical", 3),
            move_data("Status TM", &["Normal"], "Status", 0),
            move_data("Tutor Punch", &["Normal"], "Physical", 2),
        ];
        let abilities: Vec<AbilityData> = [
            "Blaze",
            "Flash Fire",
            "Fire Advanced",
            "High Power",
            "Custom Art",
            "Extra Known",
        ]
        .into_iter()
        .map(|name| AbilityData {
            name: name.to_owned(),
            effect: Some(format!("{name} effect\nSecond line")),
            id: -1,
        })
        .collect();
        GameData::from_lists(vec![fire_species(), water_species()], moves, abilities)
    }

    fn page_with_species() -> SheetEditorPage {
        let data = test_data();
        let species = data.find_pokemon("Firemouse").expect("species").clone();
        let mut page = SheetEditorPage::new();
        page.set_data(data);
        page.set_auto_save(false);
        page.start_new(Some(species), "test-folder");
        page
    }

    fn existing_record() -> SheetRecord {
        let mut record = SheetRecord {
            id: "sheet-1".to_owned(),
            nickname: "Old nickname".to_owned(),
            pokemon_name: "Firemouse".to_owned(),
            folder: "keep/folder".to_owned(),
            notes: "old notes".to_owned(),
            ..SheetRecord::default()
        };
        // Exercise the legacy denormalized-name fallback on open.
        record.state.chosen_pokemon.clear();
        record.state.level = 8.5;
        record.state.rarity = "Normal".to_owned();
        record.state.card = "None".to_owned();
        record.state.gender = "Male".to_owned();
        record
            .state
            .extra
            .insert("futureState".to_owned(), json!({ "x": 1 }));
        record
            .extra
            .insert("futureRecord".to_owned(), json!([1, 2, 3]));
        record.play = Some(SheetPlayState {
            current_hp: Some(7),
            injuries: 2,
            max_hp_modifier: 3,
            disabled_moves: vec!["Ember".to_owned()],
            ..SheetPlayState::default()
        });
        record
    }

    #[test]
    fn new_and_open_drafts_preserve_identity_extensions_and_play_state() {
        let mut page = SheetEditorPage::new();
        page.set_data(test_data());
        page.set_auto_save(false);
        page.start_new(None, "new-folder");
        assert!(page.is_editing());
        assert!(!page.is_dirty());
        assert_eq!(page.original_id(), None);
        assert_eq!(page.draft().expect("draft").folder, "new-folder");
        assert_eq!(page.draft().expect("draft").state.level, 0.0);
        assert_eq!(page.draft().expect("draft").state.rarity, "");
        assert_eq!(page.draft().expect("draft").state.card, "");
        assert!(!page.can_save());
        assert!(page.request_save().is_err());

        assert!(page.select_species_by_name("firemouse"));
        assert!(page.is_dirty());
        assert_eq!(page.draft().expect("draft").state.level, 1.0);
        assert_eq!(page.draft().expect("draft").nickname, "Firemouse");
        assert_eq!(page.draft().expect("draft").pokemon_name, "Firemouse");

        let record = existing_record();
        let original_play = record.play.clone();
        page.open_record(record.clone());
        assert!(!page.is_dirty());
        assert_eq!(page.original_id(), Some("sheet-1"));
        assert_eq!(
            page.draft().expect("draft").state.chosen_pokemon,
            "Firemouse"
        );
        assert_eq!(page.draft().expect("draft").play, original_play);
        assert_eq!(
            page.draft().expect("draft").state.extra.get("futureState"),
            Some(&json!({ "x": 1 }))
        );

        page.set_level(12.5);
        page.set_notes("new notes");
        let request = page.request_save().expect("save request");
        assert_eq!(request.original_id.as_deref(), Some("sheet-1"));
        assert!(!request.is_new);
        assert_eq!(request.record.state.level, 12.5);
        assert_eq!(request.record.folder, "keep/folder");
        assert_eq!(request.record.play, original_play);
        assert_eq!(
            request.record.extra.get("futureRecord"),
            Some(&json!([1, 2, 3]))
        );
        assert_eq!(
            request.record.state.extra.get("futureState"),
            Some(&json!({ "x": 1 }))
        );
        // Opening and editing the clone never mutates the caller's record.
        assert_eq!(record.notes, "old notes");
        assert_eq!(record.state.level, 8.5);
    }

    #[test]
    fn fractional_level_point_budget_auto_and_final_stats() {
        let mut page = page_with_species();
        assert_eq!(page.available_points(), Some(10));
        page.set_level(12.75);
        assert_eq!(page.draft().expect("draft").state.level, 12.75);
        assert_eq!(page.available_points(), Some(21));
        page.set_stat_points(Stat::HP, 2);
        assert_eq!(page.available_points(), Some(19));
        assert!(page.set_nature("ATK", "DEF"));
        assert!(page.auto_points_with(&mut StepRng::new(7, 11)));
        assert_eq!(page.available_points(), Some(0));
        let state = &page.draft().expect("draft").state;
        assert_eq!(state.points_by_stat.values().sum::<i32>(), 21);
        assert!(state.points(Stat::HP) >= 2);

        let preview = page.preview().expect("preview");
        let final_stats = preview.final_stats.expect("ready final stats");
        let expected = SheetRules::compute_final_stats(
            &fire_species(),
            "None",
            "Normal",
            "ATK",
            "DEF",
            &state.points_by_stat,
        );
        assert_eq!(final_stats, expected);
        assert_eq!(
            preview.hit_points,
            Some(SheetRules::hit_points(12.75, expected["HP"]))
        );
        assert_eq!(
            preview.evades,
            Some(EvadePreview {
                physical: SheetRules::evade(expected["DEF"]),
                special: SheetRules::evade(expected["SPDEF"]),
                speed: SheetRules::evade(expected["SPD"]),
            })
        );

        page.set_experience(140);
        page.set_loyalty(0);
        assert_eq!(page.draft().expect("draft").state.experience, 100);
        assert_eq!(page.draft().expect("draft").state.loyalty, 1);
        assert_eq!(page.draft().expect("draft").state.level, 12.75);
        page.set_level(12.346);
        assert_eq!(page.draft().expect("draft").state.level, 12.35);
        page.set_level(13.0);
        assert_eq!(page.available_points(), Some(1));
        assert!(page.preview().expect("preview").final_stats.is_none());
        assert!(page.auto_points_with(&mut StepRng::new(1, 1)));
        assert_eq!(page.available_points(), Some(0));

        page.set_stat_points(Stat::SPD, 999);
        assert!(page.available_points().expect("budget") < 0);
        assert!(!page.auto_points_with(&mut StepRng::new(1, 1)));
        page.set_stat_points(Stat::HP, -50);
        assert_eq!(page.draft().expect("draft").state.points(Stat::HP), 0);
    }

    #[test]
    fn nature_history_is_limited_and_reusable_and_gender_uses_ratio() {
        let mut page = page_with_species();
        let mut rng = StepRng::new(3, 5);
        for remaining in (0..3).rev() {
            let rolled = page.roll_nature_with(&mut rng).expect("nature roll");
            assert_eq!(
                page.draft().expect("draft").state.remaining_rolls,
                remaining
            );
            assert_eq!(page.nature_rolls().last(), Some(&rolled));
            assert_eq!(
                page.draft().expect("draft").state.buffed_stat,
                rolled.buffed
            );
            assert_eq!(
                page.draft().expect("draft").state.lowered_stat,
                rolled.lowered
            );
        }
        assert_eq!(page.nature_rolls().len(), 3);
        assert!(page.roll_nature_with(&mut rng).is_none());
        let first = page.nature_rolls()[0].clone();
        assert!(page.pick_rolled_nature(0));
        assert_eq!(page.draft().expect("draft").state.buffed_stat, first.buffed);
        assert_eq!(
            page.draft().expect("draft").state.lowered_stat,
            first.lowered
        );
        assert_eq!(page.draft().expect("draft").state.remaining_rolls, 0);
        assert!(!page.set_nature("NOT_A_STAT", "HP"));

        assert_eq!(page.draft().expect("draft").state.gender, "");
        assert_eq!(
            page.roll_gender_with(&mut StepRng::new(1, 1)),
            Some("Male".to_owned())
        );
        assert_eq!(page.roll_gender_with(&mut StepRng::new(1, 1)), None);

        let data = test_data();
        let water = data.find_pokemon("Waterturtle").expect("water").clone();
        let mut genderless = SheetEditorPage::new();
        genderless.set_data(data);
        genderless.set_auto_save(false);
        genderless.start_new(Some(water), "");
        assert_eq!(
            genderless.draft().expect("draft").state.gender,
            "Genderless"
        );
        genderless.set_gender("");
        assert_eq!(
            genderless.roll_gender_with(&mut StepRng::new(1, 1)),
            Some("Genderless".to_owned())
        );
    }

    #[test]
    fn ability_selection_tier_rolls_effects_and_extras() {
        let mut page = page_with_species();
        let tiers = page.ability_tiers();
        assert!(tiers.iter().any(|tier| tier.tier == AbilityTier::Base));
        assert!(tiers.iter().any(|tier| tier.tier == AbilityTier::Advanced));
        assert!(tiers.iter().any(|tier| tier.tier == AbilityTier::High));
        assert!(
            tiers
                .iter()
                .any(|tier| tier.section.as_deref() == Some("Secret"))
        );
        let base = tiers
            .iter()
            .find(|tier| tier.tier == AbilityTier::Base)
            .expect("base tier");
        let blaze = base
            .options
            .iter()
            .find(|option| option.name == "Blaze")
            .expect("Blaze option");
        assert_eq!(blaze.effect, "Blaze effect\nSecond line");
        let advanced = tiers
            .iter()
            .find(|tier| tier.tier == AbilityTier::Advanced)
            .expect("advanced tier");
        assert!(advanced.note.contains("tutor"));

        assert!(page.toggle_ability(AbilityTier::Base, "Blaze", true));
        assert_eq!(page.draft().expect("draft").state.base_abilities, ["Blaze"]);
        assert!(
            page.roll_ability_with(AbilityTier::Base, &mut StepRng::new(1, 1))
                .is_none()
        );
        assert!(page.toggle_ability(AbilityTier::Base, "Blaze", false));
        let rolled = page
            .roll_ability_with(AbilityTier::Base, &mut StepRng::new(1, 1))
            .expect("base roll");
        assert_eq!(page.draft().expect("draft").state.base_abilities, [rolled]);
        assert!(!page.toggle_ability(AbilityTier::Base, "Not offered", true));

        // Early advanced/custom picks are allowed and are not validation timing errors.
        assert_eq!(
            page.roll_ability_with(AbilityTier::Advanced, &mut StepRng::new(2, 1)),
            Some("Fire Advanced".to_owned())
        );
        assert_eq!(
            page.roll_ability_in_section(
                AbilityTier::Custom,
                Some("Secret"),
                &mut StepRng::new(1, 1),
            ),
            Some("Custom Art".to_owned())
        );
        assert!(
            !page
                .issues()
                .expect("issues")
                .errors
                .iter()
                .any(|error| error.contains("usually") || error.contains("level"))
        );

        assert!(page.add_extra_ability("Extra Known"));
        assert!(!page.add_extra_ability("Extra Known"));
        assert!(!page.add_extra_ability("Blaze"));
        assert!(page.add_extra_ability("Homebrew Ability"));
        assert_eq!(page.draft().expect("draft").state.extra_abilities.len(), 2);
        assert_eq!(
            page.extra_ability_options()[0].effect,
            "Extra Known effect\nSecond line"
        );
        assert!(page.remove_extra_ability("Homebrew Ability"));
        assert_eq!(
            page.draft().expect("draft").state.extra_abilities,
            ["Extra Known"]
        );
    }

    #[test]
    fn move_selection_locking_db_buffs_and_final_table() {
        let mut page = page_with_species();
        let current = page.move_options(MoveKind::LevelUp);
        assert!(current.iter().any(|option| option.name == "Ember"));
        assert!(current.iter().any(|option| option.name == "Tackle"));
        assert!(!current.iter().any(|option| option.name == "Flame Charge"));
        let with_early = page.move_options_including_early(MoveKind::LevelUp, true);
        assert!(
            with_early
                .iter()
                .any(|option| option.name == "Flame Charge" && option.early)
        );

        assert!(page.add_move(MoveKind::LevelUp, "Ember:"));
        assert!(!page.add_move(MoveKind::LevelUp, "Ember"));
        assert!(page.add_move(MoveKind::Egg, "Egg Move"));
        assert!(page.toggle_move_lock(MoveKind::Egg, "Egg Move"));
        assert!(page.is_move_locked(MoveKind::Egg, "Egg Move"));
        let names: Vec<String> = page
            .final_moves()
            .into_iter()
            .map(|move_data| move_data.name)
            .collect();
        assert!(names.iter().any(|name| name == "Ember"));
        assert!(names.iter().any(|name| name == "Egg Move"));
        assert!(!page.toggle_move_lock(MoveKind::Egg, "Egg Move"));
        assert!(
            !page
                .final_moves()
                .iter()
                .any(|move_data| move_data.name == "Egg Move")
        );
        assert!(!page.toggle_move_lock(MoveKind::LevelUp, "Ember"));

        assert!(page.add_move(MoveKind::Tm, "Status TM"));
        assert!(!page.set_move_db_buff("Status TM", 5));
        assert_eq!(page.move_db_buff("Status TM"), 0);
        assert!(page.set_move_db_buff("Ember", 1));
        let ember = page
            .final_moves()
            .into_iter()
            .find(|move_data| move_data.name == "Ember")
            .expect("Ember preview");
        // DB 1 + STAB 2 + manual 1 = DB 4 -> 1d8+6.
        assert_eq!(ember.roll.as_deref(), Some("1d8+6"));
        assert!(page.set_move_db_buff("Ember", 99));
        assert_eq!(page.move_db_buff("Ember"), SheetRules::MAX_DB_BUFF);
        assert!(page.set_move_db_buff("Ember", 0));
        assert_eq!(page.move_db_buff("Ember"), 0);

        assert!(page.toggle_move_lock(MoveKind::Egg, "Egg Move"));
        assert!(page.remove_move(MoveKind::Egg, "Egg Move"));
        assert!(!page.is_move_locked(MoveKind::Egg, "Egg Move"));
        assert!(
            page.draft()
                .expect("draft")
                .state
                .locked_egg_moves
                .is_empty()
        );
        assert!(page.add_move(MoveKind::LevelUp, "Flame Charge"));
        assert!(
            !page
                .issues()
                .expect("issues")
                .errors
                .iter()
                .any(|error| error.contains("early") || error.contains("level"))
        );
        page.unlock_all_moves();
        assert_eq!(
            SheetRules::total_locked_moves(&page.draft().expect("draft").state),
            0
        );
    }

    #[test]
    fn validation_tutor_points_notes_and_live_preview() {
        let mut blank = SheetEditorPage::new();
        blank.set_data(test_data());
        blank.set_auto_save(false);
        blank.start_new(None, "");
        let missing = blank.issues().expect("issues").missing.join(" | ");
        assert!(missing.contains("Pick a Pokémon"));
        assert!(missing.contains("Set a level"));

        let mut page = page_with_species();
        let initial = page.issues().expect("issues").missing.join(" | ");
        assert!(initial.contains("gender"));
        assert!(initial.contains("nature"));
        assert!(initial.contains("Spend 10"));
        page.set_gender("Male");
        page.set_nature("ATK", "DEF");
        assert!(page.auto_points_with(&mut StepRng::new(4, 1)));
        assert!(!page.issues().expect("issues").has_issues());
        assert!(page.is_complete());
        assert!(page.preview().expect("preview").final_stats.is_some());
        assert_eq!(page.tutor_points(), Some(0));
        page.add_tutor_point();
        assert_eq!(page.tutor_points(), Some(1));
        assert!(page.remove_tutor_point());
        assert_eq!(page.tutor_points(), Some(0));
        assert!(!page.remove_tutor_point());

        page.set_level(10.0);
        assert_eq!(page.tutor_points(), Some(2));
        assert!(page.preview().expect("preview").final_stats.is_none());
        assert!(
            page.issues()
                .expect("issues")
                .missing
                .join(" | ")
                .contains("Spend 9")
        );
        assert!(page.auto_points_with(&mut StepRng::new(2, 1)));
        assert!(page.preview().expect("preview").final_stats.is_some());
        assert!(page.add_move(MoveKind::Tutor, "Tutor Punch"));
        assert!(page.toggle_move_lock(MoveKind::Tutor, "Tutor Punch"));
        assert!(
            page.preview()
                .expect("preview")
                .moves
                .iter()
                .any(|move_data| move_data.name == "Tutor Punch")
        );
        page.set_tutor_notes("Spent on Tutor Punch");
        page.set_held_object("Leftovers");
        page.set_notes("Free notes");
        assert_eq!(
            page.draft().expect("draft").state.tutor_notes,
            "Spent on Tutor Punch"
        );
        assert_eq!(page.draft().expect("draft").state.held_object, "Leftovers");
        assert_eq!(page.draft().expect("draft").notes, "Free notes");

        page.set_gender("Genderless");
        page.set_rarity("Mystery");
        page.draft_mut()
            .expect("draft")
            .state
            .chosen_moves
            .push("Not Learned".to_owned());
        let issues = page.issues().expect("issues");
        let errors = issues.errors.join(" | ");
        assert!(errors.contains("can't be genderless"));
        assert!(errors.contains("Unknown rarity"));
        assert!(errors.contains("can't learn: Not Learned"));
        assert!(errors.contains("missing from moves.json: Not Learned"));
    }

    #[test]
    fn save_handoff_clears_only_matching_revision_and_acknowledges_new_id() {
        let mut page = SheetEditorPage::new();
        page.set_data(test_data());
        page.set_auto_save(false);
        page.open_record(existing_record());
        page.set_notes("changed");
        let request = page.request_save().expect("save request");
        assert!(page.is_dirty());
        assert_eq!(request.record.play, existing_record().play);
        let taken = page.take_save_request().expect("taken request");
        assert_eq!(taken, request);
        assert!(!page.is_dirty());
        assert!(page.save_status().contains("pending"));
        assert!(page.mark_save_failed("synthetic I/O error"));
        assert!(page.is_dirty());
        assert_eq!(page.error_message(), Some("synthetic I/O error"));

        let request = page.request_save().expect("second request");
        page.take_save_request().expect("second handoff");
        assert!(page.mark_saved(request.record.clone()));
        assert!(!page.is_dirty());
        assert_eq!(page.original_id(), Some("sheet-1"));
        assert!(page.save_status().contains("Shell confirmed"));

        let mut new_page = page_with_species();
        let new_request = new_page.request_save().expect("new save");
        assert!(new_request.is_new);
        let new_id = new_request.record.id.clone();
        new_page.take_save_request().expect("new handoff");
        assert!(!new_page.is_dirty());
        assert_eq!(new_page.original_id(), None);
        assert!(new_page.mark_saved(new_request.record));
        assert_eq!(new_page.original_id(), Some(new_id.as_str()));

        let mut stale = SheetEditorPage::new();
        stale.set_data(test_data());
        stale.set_auto_save(false);
        stale.open_record(existing_record());
        stale.set_notes("first");
        let old_request = stale.request_save().expect("old request");
        stale.set_notes("newer edits");
        stale.take_save_request().expect("old handoff");
        assert!(stale.is_dirty());
        assert!(stale.mark_saved(old_request.record));
        assert!(stale.is_dirty());
        assert_eq!(stale.draft().expect("draft").notes, "newer edits");

        let mut auto = page_with_species();
        auto.set_notes("auto");
        let auto_request = auto.request_auto_save().expect("auto request");
        assert_eq!(auto_request.reason, SheetSaveReason::Auto);
        auto.take_auto_save_request().expect("auto handoff");
        assert!(!auto.is_dirty());
    }

    #[test]
    fn done_and_cancel_are_ordered_close_handoffs() {
        let mut clean = SheetEditorPage::new();
        clean.set_data(test_data());
        clean.set_auto_save(false);
        clean.open_record(existing_record());
        let close = clean.request_done().expect("clean Done");
        assert_eq!(close.pending_save_revision, None);
        assert!(!close.discard_changes);
        clean.take_close_request().expect("close handoff");
        assert!(!clean.is_editing());

        let mut done = SheetEditorPage::new();
        done.set_data(test_data());
        done.set_auto_save(false);
        done.open_record(existing_record());
        done.set_notes("Done edits");
        let revision = done.revision().expect("revision");
        let close = done.request_done().expect("dirty Done");
        assert_eq!(close.pending_save_revision, Some(revision));
        let save = done.take_save_request().expect("Done save");
        assert_eq!(save.reason, SheetSaveReason::Done);
        assert_eq!(save.revision, revision);
        done.take_close_request().expect("Done close");
        assert!(!done.is_editing());

        let mut invalid = SheetEditorPage::new();
        invalid.set_data(test_data());
        invalid.set_auto_save(false);
        invalid.start_new(None, "");
        invalid.set_nickname("No species");
        assert!(invalid.request_done().is_err());
        let cancel = invalid.request_cancel().expect("Cancel");
        assert!(cancel.discard_changes);
        invalid.take_close_request().expect("Cancel close");
        assert!(!invalid.is_editing());
        assert_eq!(invalid.pending_save_requests(), 0);
    }

    fn s_key(modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key: egui::Key::S,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn assert_save_request_appeared(page: &SheetEditorPage) {
        assert_eq!(
            page.pending_save_requests(),
            1,
            "Ctrl+S was not delivered or was rejected: error={:?}, notice={:?}, status={:?}",
            page.error_message(),
            page.notice(),
            page.save_status()
        );
    }

    #[test]
    fn egui_smoke_and_ctrl_s_queue_a_shell_request() {
        let mut page = page_with_species();
        page.set_nature("ATK", "DEF");
        assert!(page.is_dirty());
        assert!(page.can_save());
        assert!(!page.has_pending_save());
        let context = egui::Context::default();
        context
            .run_ui(egui::RawInput::default(), |ui| page.ui(ui))
            .drop_without_applying_deltas();
        assert_eq!(page.pending_save_requests(), 0);

        let mut input = egui::RawInput::default();
        input.events.push(s_key(egui::Modifiers::CTRL));
        context
            .run_ui(input, |ui| page.ui(ui))
            .drop_without_applying_deltas();
        assert_save_request_appeared(&page);
        let request = page.take_save_request().expect("Ctrl+S request");
        assert_eq!(request.reason, SheetSaveReason::Manual);
        assert!(!page.is_dirty());
    }

    #[test]
    fn ctrl_s_accepts_separate_modifier_changed_delivery() {
        let mut page = page_with_species();
        page.set_nature("ATK", "DEF");
        assert!(page.is_dirty());
        assert!(page.can_save());
        assert!(!page.has_pending_save());
        let expected_revision = page.revision().expect("draft revision");
        let context = egui::Context::default();
        let mut input = egui::RawInput::default();
        // Some backends report current modifiers separately instead of
        // duplicating them on every Key event.
        input
            .events
            .push(egui::Event::ModifiersChanged(egui::Modifiers::CTRL));
        input.events.push(s_key(egui::Modifiers::default()));
        context
            .run_ui(input, |ui| page.ui(ui))
            .drop_without_applying_deltas();
        assert_save_request_appeared(&page);
        let request = page.take_save_request().expect("modifier-state Ctrl+S");
        assert_eq!(request.reason, SheetSaveReason::Manual);
        assert_eq!(request.revision, expected_revision);
        assert!(!page.is_dirty());
    }
}
