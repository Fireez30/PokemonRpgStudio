//! Pokédex species browser and in-memory species editor.
//!
//! The page deliberately has no persistence policy.  `apply_edit` changes only
//! the page's owned `GameData` snapshot and emits a `SpeciesEditRequest`; the
//! application services/persistence layer can decide whether and how to write
//! that request to `pokemon.json`.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use egui::{
    Color32, Context, CornerRadius, Frame, Margin, RichText, ScrollArea, TextEdit, TextureHandle,
    Ui, vec2,
};
use pokemon_rpg_studio_core::data::{GameData, ImageResolver};
use pokemon_rpg_studio_core::models::{
    AbilityRef, LearnsetMove, MoveData, NameValue, PokemonSpecies, SkillEntry, Stat,
};
use pokemon_rpg_studio_core::rules::{MegaInfo, PokedexHelpers, SheetRules, TypeChart};

use crate::services::{DEFAULT_DECODE_WIDTH, ImageTextureCache};
use crate::theme::{
    CARD_CORNER_RADIUS, SPACING_MD, SPACING_SM, context_palette, inner_scroll_max_height,
};
use crate::widgets::{card, class_badge, labeled_text_field, section, type_badge, type_badges};

pub const ALL_TYPES_FILTER: &str = "All types";

/// Height of the species list while a species is open, keeping the viewer
/// directly below it visible.
const SPECIES_LIST_COMPACT_HEIGHT: f32 = 280.0;
/// Vertical budget above the species list while browsing: page heading,
/// toolbar and list header, plus the compact top bar of the narrow layout.
const SPECIES_LIST_HEIGHT_RESERVE: f32 = 260.0;

/// Height of one row in the virtualized species list, excluding the item
/// spacing [`ScrollArea::show_rows`] adds between rows. Each row is laid out
/// in a fixed-height, clipped child UI, so varying content can never misalign
/// the list. This leaves room for the row sprite plus its frame margins.
const SPECIES_ROW_HEIGHT: f32 = 54.0;
/// Row height when the window is too narrow for sprite, name and type badges
/// on one line; the badges move to a second line below them.
const SPECIES_ROW_HEIGHT_NARROW: f32 = 82.0;
/// Below this available width a species row puts its type badges on a second
/// line instead of clipping them at the row's right edge. Calibrated so the
/// longest real species names (36 characters) still fit next to their sprite
/// and two type badges on one line above the threshold.
const SPECIES_ROW_WRAP_WIDTH: f32 = 560.0;
/// Sprite edge length inside a species row.
const SPECIES_ROW_SPRITE_SIZE: f32 = 42.0;
/// Decode width for list thumbnails. Rows draw sprites at 42 px, so 96 px
/// stays crisp on HiDPI screens without paying for the 256 px texture the
/// detail viewer uses.
const SPECIES_ROW_DECODE_WIDTH: u32 = 96;

/// Conversion accepted by [`PokedexPage::set_image_resolver`].
///
/// Owned and `Arc` resolvers retain their identity. A borrowed resolver is
/// reconstructed from its image directory because the core resolver is not
/// `Clone`; this still gives app services a simple borrowed injection path.
pub trait IntoPokedexImageResolver {
    fn into_pokedex_image_resolver(self) -> Arc<ImageResolver>;
}

impl IntoPokedexImageResolver for ImageResolver {
    fn into_pokedex_image_resolver(self) -> Arc<ImageResolver> {
        Arc::new(self)
    }
}

impl IntoPokedexImageResolver for Arc<ImageResolver> {
    fn into_pokedex_image_resolver(self) -> Arc<ImageResolver> {
        self
    }
}

impl IntoPokedexImageResolver for &ImageResolver {
    fn into_pokedex_image_resolver(self) -> Arc<ImageResolver> {
        Arc::new(ImageResolver::new(self.images_dir()))
    }
}

impl IntoPokedexImageResolver for &Arc<ImageResolver> {
    fn into_pokedex_image_resolver(self) -> Arc<ImageResolver> {
        self.clone()
    }
}

/// A request to open a species in another part of the shell.
///
/// The owned species is included so a shell does not need to perform a second
/// lookup (and so a request remains useful if the page snapshot is replaced).
#[derive(Clone, Debug, PartialEq)]
pub struct SpeciesNavigationRequest {
    pub name: String,
    pub species: PokemonSpecies,
}

impl SpeciesNavigationRequest {
    fn new(species: PokemonSpecies) -> Self {
        Self {
            name: species.name.clone(),
            species,
        }
    }
}

pub type OpenSpeciesRequest = SpeciesNavigationRequest;
pub type CreateSheetRequest = SpeciesNavigationRequest;

/// A validated species edit which has been applied to the page's memory only.
/// `original_name` is the key a persistence agent should replace; `name` is the
/// new key after a rename.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeciesEditRequest {
    pub original_name: String,
    pub name: String,
    pub species: PokemonSpecies,
}

/// Display-ready move information used by all four learnset tables.
#[derive(Clone, Debug, PartialEq)]
pub struct MoveInfo {
    pub name: String,
    pub found: bool,
    pub types: Vec<String>,
    pub frequency: String,
    pub ac: String,
    pub damage: String,
    pub roll: String,
    pub class: String,
    pub range: String,
    pub effect: String,
}

impl MoveInfo {
    pub fn from_name(name: &str, data: &GameData) -> Self {
        Self::with_fallback(name, data, &[])
    }

    pub fn with_fallback(name: &str, data: &GameData, fallback_types: &[String]) -> Self {
        let fallback = clean_strings(fallback_types);
        let Some(move_data) = data.find_move(name) else {
            return Self {
                name: name.trim().to_owned(),
                found: false,
                types: fallback,
                frequency: String::new(),
                ac: String::new(),
                damage: "—".to_owned(),
                roll: "—".to_owned(),
                class: String::new(),
                range: String::new(),
                effect: String::new(),
            };
        };
        Self::from_move(move_data)
    }

    pub fn from_move(move_data: &MoveData) -> Self {
        let ac = move_data.ac.as_deref().unwrap_or("").trim();
        let ac = if ac.is_empty() || ac == "0" || ac == "/" {
            "--"
        } else {
            ac
        };
        let roll = move_data.roll.as_deref().unwrap_or("").trim();
        let damage = if move_data.damage_base > 0 {
            if roll.is_empty() {
                format!("DB {}", move_data.damage_base)
            } else {
                format!("DB {} · {roll}", move_data.damage_base)
            }
        } else {
            "—".to_owned()
        };
        let effect = move_data.effect.as_deref().unwrap_or("").trim();
        Self {
            name: move_data.name.clone(),
            found: true,
            types: clean_strings(&move_data.types),
            frequency: move_data.frequency.as_deref().unwrap_or("").to_owned(),
            ac: ac.to_owned(),
            damage,
            roll: if move_data.damage_base > 0 && !roll.is_empty() {
                roll.to_owned()
            } else {
                "—".to_owned()
            },
            class: move_data.move_class.as_deref().unwrap_or("").to_owned(),
            range: move_data.range.as_deref().unwrap_or("").to_owned(),
            effect: if effect == "--" {
                String::new()
            } else {
                effect.to_owned()
            },
        }
    }

    pub fn detail_text(&self) -> String {
        if !self.found {
            return format!("No move data for “{}”.", self.name);
        }
        let mut lines = vec![format!("Frequency: {}", display_or_dash(&self.frequency))];
        lines.push(format!("AC: {}", display_or_dash(&self.ac)));
        lines.push(format!("Damage: {}", self.damage));
        lines.push(format!("Class: {}", display_or_dash(&self.class)));
        lines.push(format!("Range: {}", display_or_dash(&self.range)));
        if !self.effect.trim().is_empty() {
            lines.push(format!("Effect: {}", self.effect));
        }
        lines.join("\n")
    }
}

/// Display-ready ability information, including an inline fallback for an
/// ability reference which has no entry in `abilities.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct AbilityInfo {
    pub name: String,
    pub effect: String,
    pub found: bool,
}

impl AbilityInfo {
    fn from_ref(ability: &AbilityRef, data: &GameData) -> Self {
        let found = data.find_ability(&ability.name);
        let effect = found
            .and_then(|entry| entry.effect.as_deref())
            .or(ability.effect.as_deref())
            .unwrap_or("")
            .trim()
            .to_owned();
        Self {
            name: ability.name.trim().to_owned(),
            effect,
            found: found.is_some(),
        }
    }

    pub fn detail_text(&self) -> String {
        if self.effect.trim().is_empty() {
            format!("No ability data for “{}”.", self.name)
        } else {
            self.effect.clone()
        }
    }
}

/// Non-neutral damage multipliers for a species' defending types.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DamageTakenGroups {
    pub weaknesses: Vec<(String, f64)>,
    pub resistances: Vec<(String, f64)>,
    pub immunities: Vec<(String, f64)>,
}

impl DamageTakenGroups {
    pub fn for_types(chart: &TypeChart, types: &[String]) -> Self {
        let mut groups = Self::default();
        for (attacking, multiplier) in chart.damage_taken(types) {
            if multiplier > 1.0 {
                groups.weaknesses.push((attacking, multiplier));
            } else if multiplier == 0.0 {
                groups.immunities.push((attacking, multiplier));
            } else if multiplier < 1.0 {
                groups.resistances.push((attacking, multiplier));
            }
        }
        groups
    }

    pub fn is_empty(&self) -> bool {
        self.weaknesses.is_empty() && self.resistances.is_empty() && self.immunities.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditablePair {
    pub first: String,
    pub second: String,
}

impl EditablePair {
    pub fn new(first: impl Into<String>, second: impl Into<String>) -> Self {
        Self {
            first: first.into(),
            second: second.into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditableLevelMove {
    pub level: i32,
    pub name: String,
    /// All types are retained, rather than reducing a dual-type move to one
    /// dropdown value. The editor displays them as a comma-separated field.
    pub types: Vec<String>,
}

impl EditableLevelMove {
    pub fn new(level: i32, name: impl Into<String>, types: Vec<String>) -> Self {
        Self {
            level,
            name: name.into(),
            types,
        }
    }
}

/// The editable portion of a species.  Keeping this separate from the form's
/// baseline makes dirty tracking reliable even when callers edit values
/// directly through `values_mut`.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeciesEditValues {
    pub name: String,
    /// HP, ATK, DEF, SPATK, SPDEF, SPD in `Stat::ALL` order.
    pub stats: [i32; 6],
    pub height: String,
    pub weight: String,
    pub gender_m: String,
    pub gender_f: String,
    pub egg_group: String,
    pub hatch_rate: String,
    pub diet: String,
    pub habitat: String,
    pub types: Vec<String>,
    pub evolutions: Vec<String>,
    pub base_abilities: Vec<String>,
    pub advanced_abilities: Vec<String>,
    pub high_abilities: Vec<String>,
    pub custom_abilities: Vec<EditablePair>,
    pub capabilities: Vec<EditablePair>,
    pub skills: Vec<EditablePair>,
    pub level_moves: Vec<EditableLevelMove>,
    pub tm_moves: Vec<String>,
    pub tutor_moves: Vec<String>,
    pub egg_moves: Vec<String>,
}

impl SpeciesEditValues {
    pub fn from_species(species: &PokemonSpecies) -> Self {
        let mut level_moves: Vec<EditableLevelMove> = species
            .moves
            .iter()
            .map(|entry| {
                EditableLevelMove::new(
                    entry.level,
                    entry.name.clone(),
                    entry
                        .all_types()
                        .into_iter()
                        .map(|value| value.trim().to_owned())
                        .filter(|value| !value.is_empty())
                        .collect(),
                )
            })
            .collect();
        level_moves.sort_by_key(|entry| entry.level);
        Self {
            name: species.name.clone(),
            stats: Stat::ALL.map(|stat| species.base_stat(stat)),
            height: species.height.as_deref().unwrap_or("").to_owned(),
            weight: species.weight.as_deref().unwrap_or("").to_owned(),
            gender_m: species.gender_ratio_m.map(format_float).unwrap_or_default(),
            gender_f: species.gender_ratio_f.map(format_float).unwrap_or_default(),
            egg_group: species.egg_group.as_deref().unwrap_or("").to_owned(),
            hatch_rate: species
                .average_hatch_rate
                .as_deref()
                .unwrap_or("")
                .to_owned(),
            diet: species.diet.as_deref().unwrap_or("").to_owned(),
            habitat: species.habitat.as_deref().unwrap_or("").to_owned(),
            types: species.pokemon_types.clone(),
            evolutions: species.evolutions.clone(),
            base_abilities: ability_names(&species.base_abilities),
            advanced_abilities: ability_names(&species.advanced_abilities),
            high_abilities: ability_names(&species.high_abilities),
            custom_abilities: species
                .custom_abilities
                .as_ref()
                .map(|abilities| {
                    abilities
                        .iter()
                        .map(|(section, ability)| {
                            EditablePair::new(section.clone(), ability.name.clone())
                        })
                        .collect()
                })
                .unwrap_or_default(),
            capabilities: species
                .capabilities
                .iter()
                .map(|entry| {
                    EditablePair::new(
                        entry.name.clone(),
                        entry.value.as_deref().unwrap_or("").to_owned(),
                    )
                })
                .collect(),
            skills: species
                .skills
                .iter()
                .map(|entry| {
                    EditablePair::new(
                        entry.name.clone(),
                        entry.roll.as_deref().unwrap_or("").to_owned(),
                    )
                })
                .collect(),
            level_moves,
            tm_moves: learnset_names(&species.tm_moves),
            tutor_moves: learnset_names(&species.tutor_moves),
            egg_moves: learnset_names(&species.egg_moves),
        }
    }
}

/// A species editor with an explicit last-applied baseline.  It never writes
/// files and preserves fields which are not represented in `SpeciesEditValues`
/// (including mega evolution JSON, evolution moves, and extension data).
#[derive(Clone, Debug)]
pub struct SpeciesEditForm {
    pub values: SpeciesEditValues,
    original: PokemonSpecies,
    baseline: SpeciesEditValues,
}

impl SpeciesEditForm {
    pub fn new(species: &PokemonSpecies) -> Self {
        let values = SpeciesEditValues::from_species(species);
        Self {
            baseline: values.clone(),
            values,
            original: species.deep_clone(),
        }
    }

    pub fn original(&self) -> &PokemonSpecies {
        &self.original
    }

    pub fn original_name(&self) -> &str {
        &self.original.name
    }

    pub fn values(&self) -> &SpeciesEditValues {
        &self.values
    }

    pub fn values_mut(&mut self) -> &mut SpeciesEditValues {
        &mut self.values
    }

    pub fn is_dirty(&self) -> bool {
        self.values != self.baseline
    }

    pub fn reset(&mut self) {
        self.values = self.baseline.clone();
    }

    fn rebase(&mut self, species: &PokemonSpecies) {
        self.original = species.deep_clone();
        self.values = SpeciesEditValues::from_species(species);
        self.baseline = self.values.clone();
    }

    /// Return all validation messages suitable for inline display.
    pub fn validation_errors(&self, data: &GameData) -> Vec<String> {
        let mut errors = Vec::new();
        let name = self.values.name.trim();
        if name.is_empty() {
            errors.push("The species name can't be empty.".to_owned());
        } else if let Some(existing) = find_species(data, name)
            && !names_equal(&existing.name, self.original_name())
        {
            errors.push(format!("Another Pokémon is already named “{name}”."));
        }
        for (label, raw) in [
            ("Male gender ratio", &self.values.gender_m),
            ("Female gender ratio", &self.values.gender_f),
        ] {
            if let Err(error) = parse_gender_ratio(raw) {
                errors.push(format!("{label}: {error}"));
            }
        }
        for (index, entry) in self.values.level_moves.iter().enumerate() {
            if !(-1..=SheetRules::MAX_LEVEL).contains(&entry.level) {
                errors.push(format!(
                    "Level-up move {} has level {}; use -1–{}.",
                    index + 1,
                    entry.level,
                    SheetRules::MAX_LEVEL
                ));
            }
        }
        errors
    }

    /// Build a complete updated species, retaining unexposed source fields.
    /// No I/O is performed.
    pub fn build(&self, data: &GameData) -> Result<PokemonSpecies, String> {
        let errors = self.validation_errors(data);
        if !errors.is_empty() {
            return Err(errors.join(" "));
        }
        let values = &self.values;
        let mut species = self.original.deep_clone();
        species.name = values.name.trim().to_owned();
        for (index, stat) in Stat::ALL.into_iter().enumerate() {
            let value = values.stats[index];
            match stat {
                Stat::HP => species.stat_hp = value,
                Stat::ATK => species.stat_atk = value,
                Stat::DEF => species.stat_def = value,
                Stat::SPATK => species.stat_sp_atk = value,
                Stat::SPDEF => species.stat_sp_def = value,
                Stat::SPD => species.stat_spd = value,
            }
        }
        species.height = optional_text(&values.height, &self.original.height);
        species.weight = optional_text(&values.weight, &self.original.weight);
        species.egg_group = optional_text(&values.egg_group, &self.original.egg_group);
        species.average_hatch_rate =
            optional_text(&values.hatch_rate, &self.original.average_hatch_rate);
        species.diet = optional_text(&values.diet, &self.original.diet);
        species.habitat = optional_text(&values.habitat, &self.original.habitat);
        species.gender_ratio_m =
            parse_gender_ratio(&values.gender_m).map_err(|error| error.to_owned())?;
        species.gender_ratio_f =
            parse_gender_ratio(&values.gender_f).map_err(|error| error.to_owned())?;
        species.pokemon_types = clean_strings(&values.types);
        species.evolutions = clean_strings(&values.evolutions);
        species.base_abilities =
            build_ability_refs(&self.original.base_abilities, &values.base_abilities);
        species.advanced_abilities = build_ability_refs(
            &self.original.advanced_abilities,
            &values.advanced_abilities,
        );
        species.high_abilities =
            build_ability_refs(&self.original.high_abilities, &values.high_abilities);

        let mut custom = BTreeMap::new();
        for pair in &values.custom_abilities {
            let section = pair.first.trim();
            let name = pair.second.trim();
            if section.is_empty() || name.is_empty() {
                continue;
            }
            let previous = self
                .original
                .custom_abilities
                .as_ref()
                .and_then(|abilities| abilities.get(section))
                .filter(|ability| names_equal(&ability.name, name));
            let mut ability = previous.cloned().unwrap_or_else(|| AbilityRef::new(name));
            ability.name = name.to_owned();
            custom.insert(section.to_owned(), ability);
        }
        species.custom_abilities = if custom.is_empty() && self.original.custom_abilities.is_none()
        {
            None
        } else {
            Some(custom)
        };

        species.capabilities = values
            .capabilities
            .iter()
            .filter(|pair| !pair.first.trim().is_empty())
            .map(|pair| {
                let name = pair.first.trim().to_owned();
                let previous = self
                    .original
                    .capabilities
                    .iter()
                    .find(|entry| names_equal(&entry.name, &name));
                let previous_value = previous.and_then(|entry| entry.value.clone());
                NameValue {
                    name,
                    value: optional_text(&pair.second, &previous_value),
                }
            })
            .collect();
        species.skills = values
            .skills
            .iter()
            .filter(|pair| !pair.first.trim().is_empty())
            .map(|pair| {
                let name = pair.first.trim().to_owned();
                let previous = self
                    .original
                    .skills
                    .iter()
                    .find(|entry| names_equal(&entry.name, &name));
                let previous_roll = previous.and_then(|entry| entry.roll.clone());
                SkillEntry {
                    name,
                    roll: optional_text(&pair.second, &previous_roll),
                }
            })
            .collect();

        let mut level_moves = Vec::new();
        for row in &values.level_moves {
            let name = row.name.trim();
            if name.is_empty() {
                continue;
            }
            let previous = self
                .original
                .moves
                .iter()
                .find(|entry| names_equal(&entry.name, name) && entry.level == row.level)
                .or_else(|| {
                    self.original
                        .moves
                        .iter()
                        .find(|entry| names_equal(&entry.name, name))
                });
            let mut entry = previous.cloned().unwrap_or_else(|| LearnsetMove {
                name: name.to_owned(),
                level: row.level,
                ..LearnsetMove::default()
            });
            entry.name = name.to_owned();
            entry.level = row.level;
            let types = clean_strings(&row.types);
            if !types.is_empty() {
                entry.types = Some(types);
                entry.r#type = None;
            } else if entry.all_types().is_empty()
                && let Some(move_data) = data.find_move(name)
            {
                entry.types = Some(clean_strings(&move_data.types));
                entry.r#type = None;
            }
            level_moves.push(entry);
        }
        level_moves.sort_by_key(|entry| entry.level);
        species.moves = level_moves;
        species.tm_moves = build_learnset_list(&self.original.tm_moves, &values.tm_moves, data);
        species.tutor_moves =
            build_learnset_list(&self.original.tutor_moves, &values.tutor_moves, data);
        species.egg_moves = build_learnset_list(&self.original.egg_moves, &values.egg_moves, data);
        Ok(species)
    }
}

/// The complete Pokédex page.  `new` starts with an empty `GameData`, so the
/// shell can inject its snapshot without any hidden file or global state.
pub struct PokedexPage {
    data: GameData,
    image_resolver: Option<Arc<ImageResolver>>,
    image_cache: ImageTextureCache,
    search: String,
    type_filter: String,
    selected_name: Option<String>,
    editor: Option<SpeciesEditForm>,
    viewer_state: ViewerState,
    open_requests: VecDeque<OpenSpeciesRequest>,
    create_requests: VecDeque<CreateSheetRequest>,
    edit_requests: VecDeque<SpeciesEditRequest>,
    error_message: Option<String>,
    status_message: Option<String>,
}

#[derive(Default)]
struct ViewerState {
    move_details: Option<MoveInfo>,
    ability_details: Option<AbilityInfo>,
}

impl Default for PokedexPage {
    fn default() -> Self {
        Self::new()
    }
}

impl PokedexPage {
    pub fn new() -> Self {
        Self {
            data: GameData::default(),
            image_resolver: None,
            image_cache: ImageTextureCache::new(),
            search: String::new(),
            type_filter: ALL_TYPES_FILTER.to_owned(),
            selected_name: None,
            editor: None,
            viewer_state: ViewerState::default(),
            open_requests: VecDeque::new(),
            create_requests: VecDeque::new(),
            edit_requests: VecDeque::new(),
            error_message: None,
            status_message: None,
        }
    }

    /// Replace the page's data snapshot. No files are read or written.
    /// Editing and queued requests are cleared because they refer to the old
    /// snapshot; take any persistence request before installing a replacement.
    pub fn set_data(&mut self, data: GameData) {
        self.data = data;
        self.editor = None;
        self.viewer_state = ViewerState::default();
        self.clear_requests();
        self.error_message = None;
        self.status_message = None;
        self.image_cache.clear();
        self.reconcile_selection();
    }

    pub fn set_data_ref(&mut self, data: &GameData) {
        self.set_data(data.clone());
    }

    pub fn data(&self) -> &GameData {
        &self.data
    }

    /// Mutate the owned snapshot.  Call `rebuild_indexes` after changing names
    /// or lists directly, or call `refresh_data` before the next selection.
    pub fn data_mut(&mut self) -> &mut GameData {
        &mut self.data
    }

    pub fn refresh_data(&mut self) {
        self.data.rebuild_indexes();
        self.viewer_state = ViewerState::default();
        self.reconcile_selection();
    }

    pub fn search(&self) -> &str {
        &self.search
    }

    pub fn set_search(&mut self, search: impl Into<String>) {
        self.search = search.into();
    }

    pub fn type_filter(&self) -> &str {
        &self.type_filter
    }

    pub fn set_type_filter(&mut self, filter: impl Into<String>) {
        let filter = filter.into();
        let filter = filter.trim();
        self.type_filter = if filter.is_empty() {
            ALL_TYPES_FILTER.to_owned()
        } else {
            filter.to_owned()
        };
    }

    pub fn type_filter_options(&self) -> Vec<String> {
        type_filter_options_for(&self.data)
    }

    /// Species matching both the text query and optional type filter.
    pub fn filtered_species(&self) -> Vec<&PokemonSpecies> {
        filtered_species_for(&self.data, &self.search, &self.type_filter)
    }

    pub fn filtered_species_names(&self) -> Vec<String> {
        self.filtered_species()
            .into_iter()
            .map(|species| species.name.clone())
            .collect()
    }

    pub fn selected_name(&self) -> Option<&str> {
        self.selected_name.as_deref()
    }

    pub fn selected_species(&self) -> Option<&PokemonSpecies> {
        self.selected_name
            .as_deref()
            .and_then(|name| find_species(&self.data, name))
    }

    /// Select a species without emitting a navigation request.  This is the
    /// appropriate method for a shell restoring or injecting selection state.
    /// Empty input clears the selection. Returns false for an unknown name.
    pub fn set_selected_name(&mut self, name: impl AsRef<str>) -> bool {
        let requested = name.as_ref().trim();
        if requested.is_empty() {
            self.selected_name = None;
            self.editor = None;
            self.viewer_state = ViewerState::default();
            self.error_message = None;
            self.status_message = None;
            return true;
        }
        let canonical = find_species(&self.data, requested).map(|species| species.name.clone());
        let Some(canonical) = canonical else {
            self.selected_name = None;
            self.editor = None;
            self.viewer_state = ViewerState::default();
            self.error_message = Some(format!("No Pokémon named “{requested}” is loaded."));
            return false;
        };
        self.selected_name = Some(canonical);
        self.editor = None;
        self.viewer_state = ViewerState::default();
        self.error_message = None;
        self.status_message = None;
        true
    }

    pub fn clear_selection(&mut self) {
        self.set_selected_name("");
    }

    /// Select a species and queue an explicit open request for the shell.
    pub fn request_open_species(&mut self, name: impl AsRef<str>) -> bool {
        if !self.set_selected_name(name) {
            return false;
        }
        if let Some(species) = self.selected_species().cloned() {
            self.open_requests
                .push_back(SpeciesNavigationRequest::new(species));
            true
        } else {
            false
        }
    }

    pub fn open_species(&mut self, name: impl AsRef<str>) -> bool {
        self.request_open_species(name)
    }

    pub fn take_open_species_request(&mut self) -> Option<OpenSpeciesRequest> {
        self.open_requests.pop_front()
    }

    pub fn take_open_species_name(&mut self) -> Option<String> {
        self.take_open_species_request().map(|request| request.name)
    }

    /// Compatibility alias for the other reference pages' shell navigation.
    pub fn request_open_pokemon(&mut self, pokemon: impl AsRef<str>) -> bool {
        self.request_open_species(pokemon)
    }

    /// Take the oldest open request as a plain species name.
    pub fn take_open_pokemon_request(&mut self) -> Option<String> {
        self.take_open_species_name()
    }

    /// Queue creation of a character sheet from the selected, last-applied
    /// species. Unapplied editor values are intentionally not included.
    pub fn request_create_sheet(&mut self) -> bool {
        let Some(species) = self.selected_species().cloned() else {
            self.error_message = Some("Select a Pokémon before creating a sheet.".to_owned());
            return false;
        };
        self.create_requests
            .push_back(SpeciesNavigationRequest::new(species));
        self.error_message = None;
        true
    }

    pub fn create_sheet(&mut self) -> bool {
        self.request_create_sheet()
    }

    pub fn take_create_sheet_request(&mut self) -> Option<CreateSheetRequest> {
        self.create_requests.pop_front()
    }

    pub fn take_create_sheet_species(&mut self) -> Option<PokemonSpecies> {
        self.take_create_sheet_request()
            .map(|request| request.species)
    }

    pub fn pending_open_requests(&self) -> usize {
        self.open_requests.len()
    }

    pub fn pending_create_requests(&self) -> usize {
        self.create_requests.len()
    }

    pub fn pending_edit_requests(&self) -> usize {
        self.edit_requests.len()
    }

    pub fn clear_requests(&mut self) {
        self.open_requests.clear();
        self.create_requests.clear();
        self.edit_requests.clear();
    }

    pub fn is_editing(&self) -> bool {
        self.editor.is_some()
    }

    pub fn is_dirty(&self) -> bool {
        self.editor.as_ref().is_some_and(SpeciesEditForm::is_dirty)
    }

    pub fn edit_form(&self) -> Option<&SpeciesEditForm> {
        self.editor.as_ref()
    }

    pub fn edit_form_mut(&mut self) -> Option<&mut SpeciesEditForm> {
        self.editor.as_mut()
    }

    pub fn begin_edit(&mut self) -> bool {
        let Some(species) = self.selected_species().cloned() else {
            self.error_message = Some("Select a Pokémon before editing.".to_owned());
            return false;
        };
        self.editor = Some(SpeciesEditForm::new(&species));
        self.error_message = None;
        self.status_message = Some(
            "Editing this page's in-memory snapshot. Apply does not write pokemon.json.".to_owned(),
        );
        true
    }

    pub fn edit_selected(&mut self) -> bool {
        self.begin_edit()
    }

    pub fn cancel_edit(&mut self) {
        self.editor = None;
        self.error_message = None;
        self.status_message = None;
    }

    /// Restore the last applied baseline, discarding unapplied form values.
    pub fn reset_edit(&mut self) -> bool {
        let Some(form) = self.editor.as_mut() else {
            return false;
        };
        form.reset();
        self.error_message = None;
        self.status_message = Some("Form reset to the last applied in-memory version.".to_owned());
        true
    }

    /// Validate and apply the form to this page's memory, then queue a request
    /// for a later persistence agent.  The JSON file is deliberately untouched.
    pub fn apply_edit(&mut self) -> Result<SpeciesEditRequest, String> {
        let Some(form) = self.editor.as_ref() else {
            let error = "There is no species edit to apply.".to_owned();
            self.error_message = Some(error.clone());
            return Err(error);
        };
        if !form.is_dirty() {
            let error = "There are no unapplied species changes.".to_owned();
            self.error_message = Some(error.clone());
            return Err(error);
        }
        let original_name = form.original_name().to_owned();
        let updated = match form.build(&self.data) {
            Ok(updated) => updated,
            Err(error) => {
                self.error_message = Some(error.clone());
                return Err(error);
            }
        };
        let Some(index) = self
            .data
            .pokemon
            .iter()
            .position(|species| names_equal(&species.name, &original_name))
        else {
            let error = format!("The original species “{original_name}” is no longer loaded.");
            self.error_message = Some(error.clone());
            return Err(error);
        };
        self.data.pokemon[index] = updated.clone();
        self.data
            .pokemon
            .sort_by_key(|left| left.name.to_lowercase());
        self.data.rebuild_indexes();
        self.selected_name = Some(updated.name.clone());
        if let Some(form) = self.editor.as_mut() {
            form.rebase(&updated);
        }
        let request = SpeciesEditRequest {
            original_name,
            name: updated.name.clone(),
            species: updated,
        };
        self.edit_requests.push_back(request.clone());
        self.error_message = None;
        self.status_message = Some(format!(
            "Applied “{}” in memory only; pokemon.json was not written. Take the edit request to persist it.",
            request.name
        ));
        Ok(request)
    }

    pub fn take_edit_request(&mut self) -> Option<SpeciesEditRequest> {
        self.edit_requests.pop_front()
    }

    pub fn take_species_edit_request(&mut self) -> Option<SpeciesEditRequest> {
        self.take_edit_request()
    }

    pub fn error_message(&self) -> Option<&str> {
        self.error_message.as_deref()
    }

    /// Install a shell persistence result without replacing the page snapshot.
    pub fn report_error(&mut self, message: impl Into<String>) {
        self.error_message = Some(message.into());
        self.status_message = None;
    }

    pub fn report_status(&mut self, message: impl Into<String>) {
        self.status_message = Some(message.into());
        self.error_message = None;
    }

    pub fn status_message(&self) -> Option<&str> {
        self.status_message.as_deref()
    }

    pub fn damage_taken(&self) -> Option<DamageTakenGroups> {
        self.selected_species().map(|species| {
            DamageTakenGroups::for_types(&self.data.type_chart, &species.pokemon_types)
        })
    }

    pub fn evolution_groups(&self) -> Vec<Vec<pokemon_rpg_studio_core::rules::EvolutionStep>> {
        self.selected_species()
            .map(|species| {
                PokedexHelpers::build_evolution_groups(species.evolutions.clone(), &self.data)
            })
            .unwrap_or_default()
    }

    pub fn mega_info(&self) -> Option<MegaInfo> {
        self.selected_species().and_then(PokedexHelpers::parse_mega)
    }

    pub fn move_info(&self, name: &str) -> MoveInfo {
        MoveInfo::from_name(name, &self.data)
    }

    /// Accept an owned, borrowed, or `Arc` resolver for application services.
    /// Changing resolvers invalidates decoded textures.
    pub fn set_image_resolver<R>(&mut self, resolver: R)
    where
        R: IntoPokedexImageResolver,
    {
        self.image_resolver = Some(resolver.into_pokedex_image_resolver());
        self.clear_sprite_textures();
    }

    pub fn set_shared_image_resolver(&mut self, resolver: Arc<ImageResolver>) {
        self.set_image_resolver(resolver);
    }

    /// Borrowed-resolver convenience for services which do not use `Arc`.
    /// The resolver's directory is retained; its path cache is intentionally
    /// independent from the page's texture cache.
    pub fn set_image_resolver_ref(&mut self, resolver: &ImageResolver) {
        self.set_image_resolver(ImageResolver::new(resolver.images_dir()));
    }

    pub fn clear_image_resolver(&mut self) {
        self.image_resolver = None;
        self.clear_sprite_textures();
    }

    pub fn image_resolver(&self) -> Option<&ImageResolver> {
        self.image_resolver.as_deref()
    }

    pub fn shared_image_resolver(&self) -> Option<Arc<ImageResolver>> {
        self.image_resolver.clone()
    }

    pub fn image_cache(&self) -> &ImageTextureCache {
        &self.image_cache
    }

    pub fn image_cache_mut(&mut self) -> &mut ImageTextureCache {
        &mut self.image_cache
    }

    pub fn set_image_texture_cache(&mut self, cache: ImageTextureCache) {
        self.image_cache = cache;
    }

    pub fn clear_sprite_textures(&mut self) {
        self.image_cache.clear();
        if let Some(resolver) = &self.image_resolver {
            resolver.clear_cache();
        }
    }

    pub fn resolve_sprite_path(&self, species: &PokemonSpecies, mega: bool) -> Option<PathBuf> {
        let resolver = self.image_resolver.as_deref()?;
        if mega {
            resolver.resolve_mega(species)
        } else {
            resolver.resolve_default(&species.name)
        }
    }

    pub fn resolve_species_sprite(&self, name: &str, mega: bool) -> Option<PathBuf> {
        let resolver = self.image_resolver.as_deref()?;
        match find_species(&self.data, name) {
            Some(species) if mega => resolver.resolve_mega(species),
            Some(species) => resolver.resolve_default(&species.name),
            None => resolver.resolve(name, mega),
        }
    }

    /// Resolve and decode a sprite using the page-owned texture cache.
    pub fn sprite_texture(
        &mut self,
        ctx: &Context,
        species: &PokemonSpecies,
        mega: bool,
    ) -> Result<Option<TextureHandle>, String> {
        let path = self.resolve_sprite_path(species, mega);
        texture_for_path(&mut self.image_cache, ctx, path)
    }

    /// Variant for a shell which owns the shared `ImageTextureCache`.
    pub fn sprite_texture_with_cache(
        &self,
        ctx: &Context,
        cache: &mut ImageTextureCache,
        species: &PokemonSpecies,
        mega: bool,
    ) -> Result<Option<TextureHandle>, String> {
        texture_for_path(cache, ctx, self.resolve_sprite_path(species, mega))
    }

    fn reconcile_selection(&mut self) {
        let Some(selected) = self.selected_name.clone() else {
            return;
        };
        if let Some(canonical) =
            find_species(&self.data, &selected).map(|species| species.name.clone())
        {
            self.selected_name = Some(canonical);
        } else {
            self.selected_name = None;
            self.editor = None;
            self.viewer_state = ViewerState::default();
            self.error_message = Some(format!(
                "The selected Pokémon “{selected}” is no longer loaded."
            ));
        }
    }

    /// Draw the page with its owned texture cache.
    pub fn ui(&mut self, ui: &mut Ui) {
        let mut cache = std::mem::take(&mut self.image_cache);
        self.ui_with_image_cache(ui, &mut cache);
        self.image_cache = cache;
    }

    /// Draw the page with a shell-owned texture cache. This is the integration
    /// point for `StudioApp::image_cache`; no global renderer is required.
    pub fn ui_with_image_cache(&mut self, ui: &mut Ui, cache: &mut ImageTextureCache) {
        render_page(self, ui, cache);
    }
}

fn find_species<'a>(data: &'a GameData, name: &str) -> Option<&'a PokemonSpecies> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    data.find_pokemon(name).or_else(|| {
        data.pokemon
            .iter()
            .find(|species| names_equal(&species.name, name))
    })
}

fn names_equal(left: &str, right: &str) -> bool {
    left.trim().to_lowercase() == right.trim().to_lowercase()
}

fn is_all_types_filter(value: &str) -> bool {
    value.trim().eq_ignore_ascii_case(ALL_TYPES_FILTER)
}

fn clean_strings(values: &[String]) -> Vec<String> {
    values
        .iter()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .collect()
}

fn ability_names(values: &[AbilityRef]) -> Vec<String> {
    values.iter().map(|ability| ability.name.clone()).collect()
}

fn learnset_names(values: &[LearnsetMove]) -> Vec<String> {
    values.iter().map(|entry| entry.name.clone()).collect()
}

fn format_float(value: f64) -> String {
    TypeChart::format(value)
}

fn display_or_dash(value: &str) -> &str {
    if value.trim().is_empty() {
        "—"
    } else {
        value
    }
}

fn optional_text(value: &str, original: &Option<String>) -> Option<String> {
    if value.is_empty() && original.is_none() {
        None
    } else {
        Some(value.to_owned())
    }
}

fn parse_gender_ratio(raw: &str) -> Result<Option<f64>, &'static str> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let value = raw
        .parse::<f64>()
        .map_err(|_| "enter a number, or leave the field blank")?;
    if !value.is_finite() {
        return Err("enter a finite number");
    }
    if value != -1.0 && !(0.0..=100.0).contains(&value) {
        return Err("use -1 for genderless or a percentage from 0 to 100");
    }
    Ok(Some(value))
}

fn build_ability_refs(previous: &[AbilityRef], names: &[String]) -> Vec<AbilityRef> {
    clean_strings(names)
        .into_iter()
        .map(|name| {
            let mut ability = previous
                .iter()
                .find(|entry| names_equal(&entry.name, &name))
                .cloned()
                .unwrap_or_else(|| AbilityRef::new(&name));
            ability.name = name;
            ability
        })
        .collect()
}

fn build_learnset_list(
    previous: &[LearnsetMove],
    names: &[String],
    data: &GameData,
) -> Vec<LearnsetMove> {
    clean_strings(names)
        .into_iter()
        .map(|name| {
            let mut entry = previous
                .iter()
                .find(|entry| names_equal(&entry.name, &name))
                .cloned()
                .unwrap_or_else(|| LearnsetMove {
                    name: name.clone(),
                    level: -1,
                    ..LearnsetMove::default()
                });
            entry.name = name.clone();
            entry.level = -1;
            if entry.all_types().is_empty()
                && let Some(move_data) = data.find_move(&name)
            {
                entry.types = Some(clean_strings(&move_data.types));
                entry.r#type = None;
            }
            entry
        })
        .collect()
}

/// All type filter choices: the "all" entry, the known types, and any type
/// used by a loaded species. Built on demand (the toolbar only needs it while
/// the dropdown is open) because scanning every species each frame is pure
/// overhead on large data sets.
fn type_filter_options_for(data: &GameData) -> Vec<String> {
    let mut options = vec![ALL_TYPES_FILTER.to_owned()];
    for value in SheetRules::ALL_TYPES
        .iter()
        .copied()
        .chain(data.type_chart.types.iter().map(String::as_str))
        .chain(
            data.pokemon
                .iter()
                .flat_map(|species| species.pokemon_types.iter().map(String::as_str)),
        )
    {
        push_unique(&mut options, value.trim());
    }
    options
}

fn push_unique(values: &mut Vec<String>, value: &str) {
    if value.is_empty()
        || values
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(value))
    {
        return;
    }
    values.push(value.to_owned());
}

fn texture_for_path(
    cache: &mut ImageTextureCache,
    ctx: &Context,
    path: Option<PathBuf>,
) -> Result<Option<TextureHandle>, String> {
    match path {
        Some(path) => cache
            .get(ctx, path, DEFAULT_DECODE_WIDTH)
            .map(Some)
            .map_err(|error| error.to_string()),
        None => Ok(None),
    }
}

#[derive(Default)]
struct ToolbarActions {
    edit: bool,
    create: bool,
    apply: bool,
    reset: bool,
    cancel: bool,
    clear_selection: bool,
}

#[derive(Default)]
struct BrowserActions {
    open: Option<String>,
    clear_filters: bool,
}

#[derive(Default)]
struct ViewerActions {
    open: Option<String>,
}

#[derive(Default)]
struct EditorActions {
    apply: bool,
    reset: bool,
    cancel: bool,
}

fn render_page(page: &mut PokedexPage, ui: &mut Ui, cache: &mut ImageTextureCache) {
    page.reconcile_selection();
    ui.label(RichText::new("Pokédex").heading().strong());
    ui.label(
        RichText::new(
            "Browse species, inspect damage and learnsets, follow evolution links, and prepare in-memory edits.",
        )
        .weak(),
    );
    ui.add_space(SPACING_SM);

    let mut toolbar = ToolbarActions::default();
    {
        let selected = page.selected_name.clone();
        let has_selection = page.selected_species().is_some();
        let editing = page.editor.is_some();
        let dirty = page.is_dirty();
        render_toolbar(
            ui,
            &page.data,
            &mut page.search,
            &mut page.type_filter,
            selected.as_deref(),
            has_selection,
            editing,
            dirty,
            &mut toolbar,
        );
    }
    if toolbar.clear_selection {
        page.clear_selection();
    }
    if toolbar.edit {
        page.begin_edit();
    }
    if toolbar.create {
        page.request_create_sheet();
    }
    if toolbar.apply {
        let _ = page.apply_edit();
    }
    if toolbar.reset {
        page.reset_edit();
    }
    if toolbar.cancel {
        page.cancel_edit();
    }

    if page.data.pokemon.is_empty() {
        render_empty_data(ui);
    } else {
        let mut browser = BrowserActions::default();
        {
            let data = &page.data;
            let resolver = page.image_resolver.as_deref();
            render_browser(
                ui,
                data,
                resolver,
                cache,
                (&page.search, &page.type_filter),
                page.selected_name.as_deref(),
                &mut browser,
            );
        }
        if browser.clear_filters {
            page.search.clear();
            page.type_filter = ALL_TYPES_FILTER.to_owned();
        }
        if let Some(name) = browser.open {
            page.request_open_species(name);
        }

        ui.add_space(SPACING_MD);
        if page.editor.is_some() {
            let mut actions = EditorActions::default();
            {
                let data = &page.data;
                let form = page.editor.as_mut().expect("editor checked above");
                render_editor(ui, data, form, &mut actions);
            }
            if actions.apply {
                let _ = page.apply_edit();
            }
            if actions.reset {
                page.reset_edit();
            }
            if actions.cancel {
                page.cancel_edit();
            }
        } else if let Some(species) = page.selected_species().cloned() {
            let mut actions = ViewerActions::default();
            {
                let data = &page.data;
                let resolver = page.image_resolver.as_deref();
                let state = &mut page.viewer_state;
                render_viewer(ui, data, resolver, cache, &species, state, &mut actions);
            }
            if let Some(name) = actions.open {
                page.request_open_species(name);
            }
        } else {
            render_no_selection(ui);
        }
    }
    render_messages(
        ui,
        page.error_message.as_deref(),
        page.status_message.as_deref(),
    );
}

#[allow(clippy::too_many_arguments)]
fn render_toolbar(
    ui: &mut Ui,
    data: &GameData,
    search: &mut String,
    type_filter: &mut String,
    selected_name: Option<&str>,
    has_selection: bool,
    editing: bool,
    dirty: bool,
    actions: &mut ToolbarActions,
) {
    ui.horizontal_wrapped(|ui| {
        let search_response = ui.add(
            TextEdit::singleline(search)
                .hint_text("Search species…")
                .desired_width(260.0),
        );
        if search_response.changed() {
            // Filtering is intentionally independent from the open species:
            // typing a query never discards the current sheet unexpectedly.
        }
        if !search.is_empty() && ui.small_button("Clear search").clicked() {
            search.clear();
        }

        let selected_filter = if type_filter.trim().is_empty() {
            ALL_TYPES_FILTER.to_owned()
        } else {
            type_filter.clone()
        };
        egui::ComboBox::from_id_salt("pokedex_type_filter")
            .selected_text(selected_filter)
            .width(154.0)
            .show_ui(ui, |ui| {
                // The popup content only runs while the dropdown is open, so
                // scanning every species for types costs nothing per frame.
                for option in type_filter_options_for(data) {
                    if ui
                        .selectable_label(option == *type_filter, option.as_str())
                        .clicked()
                    {
                        *type_filter = option.clone();
                    }
                }
            });

        ui.separator();
        if editing {
            if ui
                .add_enabled(dirty, egui::Button::new("Apply in memory"))
                .on_hover_text("Validate and apply to this page only; do not write JSON")
                .clicked()
            {
                actions.apply = true;
            }
            if ui
                .add_enabled(dirty, egui::Button::new("Reset"))
                .on_hover_text("Discard unapplied form changes")
                .clicked()
            {
                actions.reset = true;
            }
            if ui.button("Cancel").clicked() {
                actions.cancel = true;
            }
        } else {
            if ui
                .add_enabled(has_selection, egui::Button::new("Edit species"))
                .clicked()
            {
                actions.edit = true;
            }
            if ui
                .add_enabled(has_selection, egui::Button::new("Create a sheet"))
                .on_hover_text("Queue a sheet-creation request for the shell")
                .clicked()
            {
                actions.create = true;
            }
        }
        if selected_name.is_some() && ui.small_button("Close species").clicked() {
            actions.clear_selection = true;
        }
    });
    ui.add_space(SPACING_SM);
}

fn render_browser(
    ui: &mut Ui,
    data: &GameData,
    resolver: Option<&ImageResolver>,
    cache: &mut ImageTextureCache,
    filters: (&str, &str),
    selected_name: Option<&str>,
    actions: &mut BrowserActions,
) {
    let (search, type_filter) = filters;
    let matches = filtered_species_for(data, search, type_filter);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(format!("Species ({})", matches.len())).strong());
        if let Some(selected) = selected_name {
            ui.label(RichText::new(format!("Open: {selected}")).weak());
        }
    });
    ui.add_space(SPACING_SM);
    if matches.is_empty() {
        card(ui, |ui| {
            ui.label("No species match the current search and type filter.");
            ui.add_space(SPACING_SM);
            if ui.button("Clear search and type filter").clicked() {
                actions.clear_filters = true;
            }
        });
        return;
    }

    // While browsing (no species open) the list fills the window instead of
    // leaving the space below it empty; with a species open the list stays
    // compact so the viewer directly below remains visible.
    let list_max_height = if selected_name.is_some() {
        SPECIES_LIST_COMPACT_HEIGHT
    } else {
        inner_scroll_max_height(ui, SPECIES_LIST_HEIGHT_RESERVE, SPECIES_LIST_COMPACT_HEIGHT)
    };
    // Only the visible rows are built each frame. With thousands of species a
    // plain ScrollArea laid out every row — and decoded every sprite — on
    // every frame, which made this page unusable. `show_rows` virtualizes the
    // list and `species_row` keeps every row exactly `row_height` tall.
    let narrow = ui.available_width() < SPECIES_ROW_WRAP_WIDTH;
    let row_height = if narrow {
        SPECIES_ROW_HEIGHT_NARROW
    } else {
        SPECIES_ROW_HEIGHT
    };
    ScrollArea::vertical()
        .id_salt("pokedex_species_results")
        .max_height(list_max_height)
        .show_rows(ui, row_height, matches.len(), |ui, visible| {
            for index in visible {
                let species = matches[index];
                let active = selected_name.is_some_and(|name| names_equal(name, &species.name));
                let response = species_row(ui, cache, resolver, species, active, narrow, index);
                if response.clicked() {
                    actions.open = Some(species.name.clone());
                }
            }
        });
}

/// Build one row of the virtualized species list and return a response for
/// the full clickable row, including its name button.
///
/// The row is laid out in a fixed-height child UI clipped to its own rect,
/// and the parent cursor is advanced by exactly that rect up front. No matter
/// how tall the content wants to be (sprite present or not, one or two type
/// badges, long names), rows can never overlap or drift out of the uniform
/// grid [`ScrollArea::show_rows`] assumes.
#[allow(clippy::too_many_arguments)]
fn species_row(
    ui: &mut Ui,
    cache: &mut ImageTextureCache,
    resolver: Option<&ImageResolver>,
    species: &PokemonSpecies,
    active: bool,
    narrow: bool,
    index: usize,
) -> egui::Response {
    let row_height = if narrow {
        SPECIES_ROW_HEIGHT_NARROW
    } else {
        SPECIES_ROW_HEIGHT
    };
    let row_rect = egui::Rect::from_min_size(
        ui.next_widget_position(),
        vec2(ui.available_width(), row_height),
    );
    // Reserve exactly one row of space before building any content.
    ui.advance_cursor_after_rect(row_rect);

    let mut row_ui = ui.new_child(
        egui::UiBuilder::new()
            // A stable, position-derived id keeps widget state (hover,
            // clicks) attached to the same row when the list scrolls.
            .scope_id(egui::Id::unique((
                "pokedex_species_row",
                index,
                species.name.as_str(),
            )))
            .max_rect(row_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    row_ui.shrink_clip_rect(row_rect);

    // Register the full row before its contents so the name button remains
    // the topmost child there, while sprites, badges and blank space are all
    // clickable too. A single primary click opens the species in either area.
    let row_response = row_ui.interact(
        row_rect,
        row_ui.scope_id().with("open"),
        egui::Sense::click(),
    );

    let button = if narrow {
        let line = row_ui.horizontal(|ui| species_row_button(ui, cache, resolver, species, active));
        row_ui.horizontal(|ui| {
            type_badges(ui, &species.pokemon_types);
        });
        line.inner
    } else {
        row_ui
            .horizontal(|ui| {
                let button = species_row_button(ui, cache, resolver, species, active);
                type_badges(ui, &species.pokemon_types);
                button
            })
            .inner
    };

    // Row separator, painted inside the row's own rect: a Separator widget
    // would add style-dependent layout height and break the uniform grid.
    let stroke = row_ui.visuals().widgets.noninteractive.bg_stroke;
    row_ui
        .painter()
        .hline(row_rect.x_range(), row_rect.bottom() - stroke.width, stroke);

    button.union(row_response)
}

/// Sprite thumbnail and name button of one species row.
fn species_row_button(
    ui: &mut Ui,
    cache: &mut ImageTextureCache,
    resolver: Option<&ImageResolver>,
    species: &PokemonSpecies,
    active: bool,
) -> egui::Response {
    // Only resolved sprites get a thumbnail; misses stay quiet in the list
    // and are explained in the detail area.
    if resolver
        .and_then(|images| images.resolve_default(&species.name))
        .is_some()
    {
        let _ = show_sprite(
            ui,
            cache,
            resolver,
            species,
            false,
            SPECIES_ROW_SPRITE_SIZE,
            SPECIES_ROW_DECODE_WIDTH,
        );
    }
    ui.add(
        egui::Button::new(RichText::new(species.display_name()).strong())
            .selected(active)
            .min_size(vec2(170.0, 32.0)),
    )
}

fn filtered_species_for<'a>(
    data: &'a GameData,
    search: &str,
    type_filter: &str,
) -> Vec<&'a PokemonSpecies> {
    let query = search.trim().to_lowercase();
    let all_types = is_all_types_filter(type_filter);
    data.pokemon
        .iter()
        .filter(|species| {
            let type_matches = all_types
                || type_filter.trim().is_empty()
                || species
                    .pokemon_types
                    .iter()
                    .any(|candidate| candidate.trim().eq_ignore_ascii_case(type_filter.trim()));
            let text_matches = query.is_empty()
                || species.name.to_lowercase().contains(&query)
                || species.display_name().to_lowercase().contains(&query);
            type_matches && text_matches
        })
        .collect()
}

fn render_empty_data(ui: &mut Ui) {
    card(ui, |ui| {
        ui.label(RichText::new("No species data is loaded").strong());
        ui.add_space(SPACING_SM);
        ui.label("Load pokemon.json, moves.json, and abilities.json through AppServices, then inject the snapshot with PokedexPage::set_data.");
        ui.add_space(SPACING_SM);
        ui.label(
            RichText::new(
                "The browser and editor are ready; no sample species or file writes are used.",
            )
            .weak(),
        );
    });
}

fn render_no_selection(ui: &mut Ui) {
    card(ui, |ui| {
        ui.label(RichText::new("Choose a species to inspect").strong());
        ui.add_space(SPACING_SM);
        ui.label("Use the search field or select a result above. Evolution stages and move details are available after opening a species.");
    });
}

fn render_messages(ui: &mut Ui, error: Option<&str>, status: Option<&str>) {
    let colors = context_palette(ui.ctx());
    if let Some(error) = error {
        ui.add_space(SPACING_SM);
        Frame::NONE
            .fill(colors.error.linear_multiply(0.12))
            .stroke(egui::Stroke::new(1.0, colors.error))
            .corner_radius(CornerRadius::same(CARD_CORNER_RADIUS))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.colored_label(colors.error, format!("Error: {error}"));
            });
    }
    if let Some(status) = status {
        ui.add_space(SPACING_SM);
        Frame::NONE
            .fill(colors.info.linear_multiply(0.10))
            .stroke(egui::Stroke::new(1.0, colors.info))
            .corner_radius(CornerRadius::same(CARD_CORNER_RADIUS))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.colored_label(colors.info, status);
            });
    }
}

fn sprite_path(
    resolver: Option<&ImageResolver>,
    species: &PokemonSpecies,
    mega: bool,
) -> Option<PathBuf> {
    let resolver = resolver?;
    if mega {
        resolver.resolve_mega(species)
    } else {
        resolver.resolve_default(&species.name)
    }
}

/// Draw a sprite and return a recoverable decoding error for inline display.
fn show_sprite(
    ui: &mut Ui,
    cache: &mut ImageTextureCache,
    resolver: Option<&ImageResolver>,
    species: &PokemonSpecies,
    mega: bool,
    size: f32,
    decode_width: u32,
) -> Option<String> {
    let path = sprite_path(resolver, species, mega);
    let colors = context_palette(ui.ctx());
    let mut error_message = None;
    Frame::NONE
        .fill(colors.surface_alt)
        .stroke(egui::Stroke::new(1.0, colors.border))
        .corner_radius(CornerRadius::same(CARD_CORNER_RADIUS))
        .inner_margin(Margin::same(4))
        .show(ui, |ui| {
            ui.allocate_ui(vec2(size, size), |ui| {
                ui.centered_and_justified(|ui| match path {
                    Some(path) => match cache.get(ui.ctx(), path, decode_width) {
                        Ok(texture) => {
                            let _ = ui.add(
                                egui::Image::from_texture(&texture)
                                    .max_size(vec2(size, size))
                                    .alt_text(format!(
                                        "{} sprite",
                                        if mega {
                                            format!("Mega {}", species.display_name())
                                        } else {
                                            species.display_name()
                                        }
                                    )),
                            );
                        }
                        Err(error) => {
                            error_message = Some(error.to_string());
                            ui.label(RichText::new("Sprite error").color(colors.error).strong());
                        }
                    },
                    None => {
                        ui.label(RichText::new("◉").size((size * 0.35).max(18.0)).weak());
                        let label = ui.label(
                            RichText::new(if resolver.is_some() {
                                "No sprite found"
                            } else {
                                "No sprite resolver"
                            })
                            .small()
                            .weak(),
                        );
                        if let Some(resolver) = resolver {
                            label.on_hover_text(format!(
                                "No image matching “{}” in {}. Sprites are named after the species (e.g. pikachu.png).",
                                species.name,
                                resolver.images_dir().display()
                            ));
                        }
                    }
                });
            });
        });
    error_message
}

#[derive(Clone, Debug)]
struct MoveRow {
    level: String,
    info: MoveInfo,
}

fn render_viewer(
    ui: &mut Ui,
    data: &GameData,
    resolver: Option<&ImageResolver>,
    cache: &mut ImageTextureCache,
    species: &PokemonSpecies,
    state: &mut ViewerState,
    actions: &mut ViewerActions,
) {
    let mut sprite_error = None;
    section(ui, "Species", |ui| {
        ui.horizontal_wrapped(|ui| {
            sprite_error = show_sprite(
                ui,
                cache,
                resolver,
                species,
                false,
                132.0,
                DEFAULT_DECODE_WIDTH,
            );
            ui.vertical(|ui| {
                ui.label(RichText::new(species.display_name()).size(26.0).strong());
                if species.display_name() != species.name {
                    ui.label(RichText::new(&species.name).weak());
                }
                type_badges(ui, &species.pokemon_types);
                ui.add_space(SPACING_SM);
                ui.label(
                    RichText::new(format!(
                        "{} level-up · {} TM · {} tutor · {} egg entries",
                        species.moves.len(),
                        species.tm_moves.len(),
                        species.tutor_moves.len(),
                        species.egg_moves.len()
                    ))
                    .weak(),
                );
            });
        });
        if let Some(error) = &sprite_error {
            ui.add_space(SPACING_SM);
            ui.colored_label(
                context_palette(ui.ctx()).error,
                format!("Sprite could not be loaded: {error}"),
            );
        }
        // When no sprite resolved and the images folder holds no sprites at
        // all, explain where sprites are expected instead of leaving the
        // placeholder unexplained.
        if sprite_path(resolver, species, false).is_none()
            && let Some(resolver) = resolver
            && resolver.image_count() == 0
        {
            ui.add_space(SPACING_SM);
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "No sprites are installed in {}. Add images named after each species (e.g. pikachu.png), or install them from Settings.",
                        resolver.images_dir().display()
                    ))
                    .small()
                    .weak(),
                )
                .wrap(),
            );
        }
    });
    ui.add_space(SPACING_MD);

    // Keep the wide desktop arrangement, but never require a minimum window
    // width: narrow shells get the same complete content stacked vertically.
    if ui.available_width() >= 900.0 {
        ui.columns(2, |columns| {
            render_species_overview(
                &mut columns[0],
                data,
                resolver,
                &mut *cache,
                species,
                &mut *state,
                &mut *actions,
            );
            render_move_tables(&mut columns[1], data, species, &mut *state);
        });
    } else {
        render_species_overview(ui, data, resolver, cache, species, state, actions);
        ui.add_space(SPACING_MD);
        render_move_tables(ui, data, species, state);
    }
}

fn render_species_overview(
    ui: &mut Ui,
    data: &GameData,
    resolver: Option<&ImageResolver>,
    cache: &mut ImageTextureCache,
    species: &PokemonSpecies,
    state: &mut ViewerState,
    actions: &mut ViewerActions,
) {
    render_damage_taken(ui, data, species);
    ui.add_space(SPACING_SM);
    render_stats(ui, species);
    ui.add_space(SPACING_SM);
    render_species_info(ui, species);
    ui.add_space(SPACING_SM);
    render_evolutions(ui, data, species, actions);
    ui.add_space(SPACING_SM);
    render_abilities(ui, data, species, state);
    ui.add_space(SPACING_SM);
    render_capabilities_and_skills(ui, species);
    ui.add_space(SPACING_SM);
    render_mega(ui, data, resolver, cache, species, state);
}

fn render_damage_taken(ui: &mut Ui, data: &GameData, species: &PokemonSpecies) {
    section(ui, "Damage taken", |ui| {
        ui.label(
            RichText::new(
                "Attacking-type multipliers on this species; neutral ×1 types are omitted.",
            )
            .weak(),
        );
        ui.add_space(SPACING_SM);
        let groups = DamageTakenGroups::for_types(&data.type_chart, &species.pokemon_types);
        if groups.is_empty() {
            ui.label("No non-neutral matchups are defined for the loaded type chart.");
            return;
        }
        let colors = context_palette(ui.ctx());
        render_multiplier_group(ui, "Weaknesses", &groups.weaknesses, colors.error);
        render_multiplier_group(ui, "Resistances", &groups.resistances, colors.success);
        render_multiplier_group(ui, "Immunities", &groups.immunities, colors.info);
    });
}

fn render_multiplier_group(ui: &mut Ui, title: &str, rows: &[(String, f64)], color: Color32) {
    if rows.is_empty() {
        return;
    }
    ui.label(RichText::new(title).strong().color(color));
    ui.horizontal_wrapped(|ui| {
        for (attacking, multiplier) in rows {
            ui.horizontal(|ui| {
                type_badge(ui, attacking);
                ui.label(format!("×{}", TypeChart::format(*multiplier)));
            });
        }
    });
    ui.add_space(SPACING_SM);
}

/// Base scale for the stat bars, matching the reference application: a stat
/// of 20 fills the bar. The loaded data ranges mostly from 2 to 15, so a
/// fixed 0–100 scale left every bar nearly empty.
pub const STAT_BAR_BASE_MAX: f32 = 20.0;

/// Bar scale for one species: the base maximum, extended to the species'
/// own highest stat when it exceeds the base so exceptional stats stay
/// distinguishable instead of every bar pinning at full.
pub fn stat_bar_max(species: &PokemonSpecies) -> f32 {
    let highest = Stat::ALL
        .into_iter()
        .map(|stat| species.base_stat(stat))
        .max()
        .unwrap_or(0)
        .max(0);
    (highest as f32).max(STAT_BAR_BASE_MAX)
}

/// Fill fraction of one stat bar; negative (unknown) stats show as empty.
pub fn stat_bar_fraction(value: i32, max: f32) -> f32 {
    (value.max(0) as f32 / max).clamp(0.0, 1.0)
}

fn render_stats(ui: &mut Ui, species: &PokemonSpecies) {
    section(ui, "Base stats", |ui| {
        let colors = context_palette(ui.ctx());
        let bar_max = stat_bar_max(species);
        egui::Grid::new("pokedex_base_stats")
            .num_columns(3)
            .striped(true)
            .show(ui, |ui| {
                for stat in Stat::ALL {
                    let value = species.base_stat(stat);
                    ui.label(stat_label(stat));
                    ui.add(
                        egui::ProgressBar::new(stat_bar_fraction(value, bar_max))
                            .desired_width(150.0)
                            .desired_height(12.0)
                            .fill(colors.accent),
                    );
                    ui.label(RichText::new(value.to_string()).strong());
                    ui.end_row();
                }
            });
        let caption = if bar_max > STAT_BAR_BASE_MAX {
            format!(
                "Bars scale to this species' highest stat ({}); the numeric value is the source data.",
                bar_max as i32
            )
        } else {
            format!(
                "Bars show 0–{}; the numeric value is the source data.",
                STAT_BAR_BASE_MAX as i32
            )
        };
        ui.label(RichText::new(caption).small().weak());
    });
}

fn stat_label(stat: Stat) -> &'static str {
    match stat {
        Stat::SPATK => "SP.ATK",
        Stat::SPDEF => "SP.DEF",
        _ => stat.as_str(),
    }
}

fn render_species_info(ui: &mut Ui, species: &PokemonSpecies) {
    section(ui, "Height, weight & natural history", |ui| {
        let rows = [
            ("Height", species.height.as_deref().unwrap_or("").to_owned()),
            ("Weight", species.weight.as_deref().unwrap_or("").to_owned()),
            ("Gender", gender_text(species)),
            (
                "Egg group",
                species.egg_group.as_deref().unwrap_or("").to_owned(),
            ),
            (
                "Hatch rate",
                species
                    .average_hatch_rate
                    .as_deref()
                    .unwrap_or("")
                    .to_owned(),
            ),
            ("Diet", species.diet.as_deref().unwrap_or("").to_owned()),
            (
                "Habitat",
                species.habitat.as_deref().unwrap_or("").to_owned(),
            ),
        ];
        egui::Grid::new("pokedex_species_info")
            .num_columns(2)
            .show(ui, |ui| {
                for (key, value) in rows {
                    ui.label(RichText::new(key).weak());
                    ui.label(if value.trim().is_empty() {
                        "—"
                    } else {
                        &value
                    });
                    ui.end_row();
                }
            });
    });
}

fn gender_text(species: &PokemonSpecies) -> String {
    if species.is_genderless() {
        return "Genderless".to_owned();
    }
    let male = species
        .gender_ratio_m
        .map(format_float)
        .unwrap_or_else(|| "?".to_owned());
    let female = species
        .gender_ratio_f
        .map(format_float)
        .unwrap_or_else(|| "?".to_owned());
    format!("♂ {male}%   ♀ {female}%")
}

fn render_evolutions(
    ui: &mut Ui,
    data: &GameData,
    species: &PokemonSpecies,
    actions: &mut ViewerActions,
) {
    section(ui, "Evolution groups", |ui| {
        let groups = PokedexHelpers::build_evolution_groups(species.evolutions.clone(), data);
        if groups.is_empty() {
            ui.label("No evolution entries are listed for this species.");
            return;
        }
        ui.label(
            RichText::new("Select a linked stage to open it; the current stage is highlighted.")
                .weak(),
        );
        ui.add_space(SPACING_SM);
        for (group_index, group) in groups.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                if group_index > 0 {
                    ui.label(RichText::new("→").size(18.0));
                }
                for step in group {
                    let current = PokedexHelpers::norm_li(&species.name)
                        == PokedexHelpers::norm_li(&step.name);
                    let target = step.match_.as_ref().map(|matched| matched.name.clone());
                    let condition = step.condition.clone();
                    ui.vertical(|ui| {
                        let response = ui
                            .add_enabled(
                                !current && target.is_some(),
                                egui::Button::new(RichText::new(&step.name).strong())
                                    .selected(current),
                            )
                            .on_hover_text(if current {
                                "This is the open species".to_owned()
                            } else if target.is_some() {
                                format!("Open {}", step.name)
                            } else {
                                "No matching species is loaded".to_owned()
                            });
                        if response.clicked() {
                            actions.open = target.clone();
                        }
                        if !condition.trim().is_empty() {
                            ui.label(RichText::new(condition).small().weak());
                        }
                    });
                }
            });
            ui.add_space(SPACING_SM);
        }
    });
}

fn ability_groups(data: &GameData, species: &PokemonSpecies) -> Vec<(String, Vec<AbilityInfo>)> {
    let mut groups = Vec::new();
    for (title, abilities) in [
        ("Base", &species.base_abilities),
        ("Advanced", &species.advanced_abilities),
        ("High", &species.high_abilities),
    ] {
        if !abilities.is_empty() {
            groups.push((
                title.to_owned(),
                abilities
                    .iter()
                    .map(|ability| AbilityInfo::from_ref(ability, data))
                    .collect(),
            ));
        }
    }
    if let Some(custom) = &species.custom_abilities {
        for (section, ability) in custom {
            groups.push((section.clone(), vec![AbilityInfo::from_ref(ability, data)]));
        }
    }
    groups
}

fn render_abilities(
    ui: &mut Ui,
    data: &GameData,
    species: &PokemonSpecies,
    state: &mut ViewerState,
) {
    section(ui, "Abilities", |ui| {
        let groups = ability_groups(data, species);
        let has_groups = !groups.is_empty();
        if groups.is_empty() {
            ui.label("No abilities are listed for this species.");
        } else {
            for (tier, abilities) in groups {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&tier).weak());
                    for ability in abilities {
                        let response = ui
                            .button(&ability.name)
                            .on_hover_text(ability.detail_text());
                        if response.clicked() {
                            state.ability_details = Some(ability.clone());
                        }
                    }
                });
            }
        }
        if let Some(ability) = &state.ability_details {
            ui.add_space(SPACING_SM);
            ui.separator();
            ui.label(RichText::new(&ability.name).strong());
            ui.add(
                egui::Label::new(ability.detail_text())
                    .wrap()
                    .selectable(true),
            );
        } else if has_groups {
            ui.label(
                RichText::new("Select an ability for its effect.")
                    .small()
                    .weak(),
            );
        }
    });
}

fn render_capabilities_and_skills(ui: &mut Ui, species: &PokemonSpecies) {
    section(ui, "Capabilities", |ui| {
        if species.capabilities.is_empty() {
            ui.label("None listed.");
        } else {
            for entry in &species.capabilities {
                ui.horizontal(|ui| {
                    ui.label(&entry.name);
                    ui.label(RichText::new(entry.value.as_deref().unwrap_or("—")).strong());
                });
            }
        }
    });
    ui.add_space(SPACING_SM);
    section(ui, "Skills", |ui| {
        if species.skills.is_empty() {
            ui.label("None listed.");
        } else {
            for entry in &species.skills {
                ui.horizontal(|ui| {
                    ui.label(&entry.name);
                    ui.label(RichText::new(entry.roll.as_deref().unwrap_or("—")).strong());
                });
            }
        }
    });
}

fn render_mega(
    ui: &mut Ui,
    data: &GameData,
    resolver: Option<&ImageResolver>,
    cache: &mut ImageTextureCache,
    species: &PokemonSpecies,
    state: &mut ViewerState,
) {
    let Some(mega) = PokedexHelpers::parse_mega(species) else {
        return;
    };
    section(ui, &format!("Mega {}", species.display_name()), |ui| {
        let mut sprite_error = None;
        ui.horizontal_wrapped(|ui| {
            sprite_error = show_sprite(
                ui,
                cache,
                resolver,
                species,
                true,
                110.0,
                DEFAULT_DECODE_WIDTH,
            );
            ui.vertical(|ui| {
                let mut types: Vec<String> = mega
                    .types
                    .iter()
                    .filter(|value| !value.eq_ignore_ascii_case("unchanged"))
                    .cloned()
                    .collect();
                if types.is_empty() {
                    types.push("Unchanged".to_owned());
                }
                type_badges(ui, &types);
                if !mega.ability.trim().is_empty() {
                    let ability =
                        AbilityInfo::from_ref(&AbilityRef::new(mega.ability.trim()), data);
                    let response = ui
                        .button(format!("Ability: {}", ability.name))
                        .on_hover_text(ability.detail_text());
                    if response.clicked() {
                        state.ability_details = Some(ability);
                    }
                }
            });
        });
        if let Some(error) = sprite_error {
            ui.colored_label(
                context_palette(ui.ctx()).error,
                format!("Mega sprite could not be loaded: {error}"),
            );
        }
        if !mega.stats.is_empty() {
            ui.add_space(SPACING_SM);
            ui.horizontal_wrapped(|ui| {
                let colors = context_palette(ui.ctx());
                for (label, value) in &mega.stats {
                    let signed = signed_stat(value);
                    let color = if signed > 0 {
                        colors.success
                    } else if signed < 0 {
                        colors.error
                    } else {
                        colors.text
                    };
                    Frame::NONE
                        .fill(colors.surface_alt)
                        .corner_radius(CornerRadius::same(CARD_CORNER_RADIUS))
                        .inner_margin(Margin::symmetric(10, 5))
                        .show(ui, |ui| {
                            ui.vertical_centered(|ui| {
                                ui.label(RichText::new(value).size(18.0).strong().color(color));
                                ui.label(RichText::new(label).small().weak());
                            });
                        });
                }
            });
        }
    });
}

fn signed_stat(value: &str) -> i32 {
    value.trim().replace('+', "").parse::<i32>().unwrap_or(0)
}

fn render_move_tables(
    ui: &mut Ui,
    data: &GameData,
    species: &PokemonSpecies,
    state: &mut ViewerState,
) {
    // Sort using the source level rather than the display label ("Evo").
    let mut indexed: Vec<(i32, MoveRow)> = species
        .moves
        .iter()
        .map(|entry| (entry.level, make_move_row(entry, data, true)))
        .collect();
    indexed.sort_by_key(|(level, _)| *level);
    let level_rows: Vec<MoveRow> = indexed.into_iter().map(|(_, row)| row).collect();
    render_move_table(
        ui,
        "Level-up moves",
        "pokedex_level_moves",
        &level_rows,
        state,
    );
    ui.add_space(SPACING_SM);

    let tm_rows = other_move_rows(&species.tm_moves, data);
    render_move_table(ui, "TM moves", "pokedex_tm_moves", &tm_rows, state);
    ui.add_space(SPACING_SM);
    let tutor_rows = other_move_rows(&species.tutor_moves, data);
    render_move_table(ui, "Tutor moves", "pokedex_tutor_moves", &tutor_rows, state);
    ui.add_space(SPACING_SM);
    let egg_entries = data.effective_egg_moves(species);
    let egg_rows = other_move_rows(&egg_entries, data);
    let egg_title = if species.egg_moves.is_empty() && !egg_entries.is_empty() {
        "Egg moves (inherited from the first evolution entry)"
    } else {
        "Egg moves"
    };
    render_move_table(ui, egg_title, "pokedex_egg_moves", &egg_rows, state);

    ui.add_space(SPACING_SM);
    if let Some(details) = &state.move_details {
        section(ui, "Move details", |ui| {
            ui.label(RichText::new(&details.name).size(18.0).strong());
            type_badges(ui, &details.types);
            if !details.found {
                ui.colored_label(
                    context_palette(ui.ctx()).error,
                    format!(
                        "No move data for “{}”; learnset fallback types are shown.",
                        details.name
                    ),
                );
            }
            ui.add_space(SPACING_SM);
            for line in [
                format!("Frequency: {}", display_or_dash(&details.frequency)),
                format!("AC: {}", display_or_dash(&details.ac)),
                format!("Damage: {}", details.damage),
                format!("Class: {}", display_or_dash(&details.class)),
                format!("Range: {}", display_or_dash(&details.range)),
            ] {
                ui.label(line);
            }
            if !details.effect.trim().is_empty() {
                ui.add_space(SPACING_SM);
                ui.label(RichText::new("Effect").strong());
                ui.add(egui::Label::new(&details.effect).wrap().selectable(true));
            }
        });
    } else {
        ui.label(
            RichText::new(
                "Select a move name or Details for frequency, AC, damage, range, and effect.",
            )
            .small()
            .weak(),
        );
    }
}

fn make_move_row(entry: &LearnsetMove, data: &GameData, show_level: bool) -> MoveRow {
    let fallback: Vec<String> = entry
        .all_types()
        .into_iter()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .collect();
    MoveRow {
        level: if show_level {
            level_label(entry.level)
        } else {
            "—".to_owned()
        },
        info: MoveInfo::with_fallback(&entry.name, data, &fallback),
    }
}

fn level_label(level: i32) -> String {
    match level {
        0 => "Evo".to_owned(),
        value if value > 0 => value.to_string(),
        _ => "—".to_owned(),
    }
}

fn other_move_rows(entries: &[LearnsetMove], data: &GameData) -> Vec<MoveRow> {
    let mut unique: BTreeMap<String, MoveRow> = BTreeMap::new();
    for entry in entries {
        let name = entry.name.trim();
        if name.is_empty() {
            continue;
        }
        let key = name.to_lowercase();
        unique
            .entry(key)
            .or_insert_with(|| make_move_row(entry, data, false));
    }
    let mut rows: Vec<MoveRow> = unique.into_values().collect();
    rows.sort_by(|left, right| {
        left.info
            .name
            .to_lowercase()
            .cmp(&right.info.name.to_lowercase())
    });
    rows
}

/// Keep learnset type badges intrinsically single-line. The table's horizontal
/// scroll area absorbs narrow-window overflow instead of wrapping a type name
/// inside its grid cell.
fn move_table_type_badges(
    ui: &mut Ui,
    types: &[String],
) -> egui::InnerResponse<Vec<egui::Response>> {
    ui.horizontal(|ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        types
            .iter()
            .map(|type_name| type_badge(ui, type_name.as_str()))
            .collect()
    })
}

fn render_move_table(
    ui: &mut Ui,
    title: &str,
    id: &str,
    rows: &[MoveRow],
    state: &mut ViewerState,
) {
    section(ui, title, |ui| {
        if rows.is_empty() {
            ui.label("None listed.");
            return;
        }
        ScrollArea::horizontal().id_salt(id).show(ui, |ui| {
            egui::Grid::new(id)
                .num_columns(6)
                .striped(true)
                .min_col_width(42.0)
                .show(ui, |ui| {
                    for heading in ["Lv", "Move", "Type", "Class", "Roll", ""] {
                        ui.label(RichText::new(heading).weak().strong());
                    }
                    ui.end_row();
                    for row in rows {
                        ui.label(&row.level);
                        let name = if row.info.found {
                            row.info.name.clone()
                        } else {
                            format!("{} ⚠", row.info.name)
                        };
                        let response = ui.button(name).on_hover_text(row.info.detail_text());
                        if response.clicked() {
                            state.move_details = Some(row.info.clone());
                        }
                        move_table_type_badges(ui, &row.info.types);
                        if row.info.class.trim().is_empty() {
                            ui.label("—");
                        } else {
                            class_badge(ui, &row.info.class);
                        }
                        ui.label(RichText::new(&row.info.roll).monospace());
                        if ui.small_button("Details").clicked() {
                            state.move_details = Some(row.info.clone());
                        }
                        ui.end_row();
                    }
                });
        });
    });
}

fn render_editor(
    ui: &mut Ui,
    data: &GameData,
    form: &mut SpeciesEditForm,
    actions: &mut EditorActions,
) {
    let original_name = form.original_name().to_owned();
    let errors = form.validation_errors(data);
    let dirty = form.is_dirty();
    section(ui, "Edit species · in memory", |ui| {
        ui.label(RichText::new(format!("Original key: {original_name}")).weak());
        ui.label(
            RichText::new(
                "Apply validates and updates only this page's snapshot, then emits a SpeciesEditRequest. It does not save pokemon.json.",
            )
            .weak(),
        );
        ui.add_space(SPACING_SM);
        ui.label(
            RichText::new(if dirty {
                "Unapplied changes"
            } else {
                "No unapplied changes"
            })
            .strong()
            .color(if dirty {
                context_palette(ui.ctx()).warning
            } else {
                context_palette(ui.ctx()).muted
            }),
        );
        render_inline_errors(ui, &errors);
    });
    ui.add_space(SPACING_MD);

    {
        let values = &mut form.values;
        if ui.available_width() >= 900.0 {
            ui.columns(2, |columns| {
                render_editor_left(&mut columns[0], &mut *values);
                render_editor_right(&mut columns[1], data, &mut *values);
            });
        } else {
            render_editor_left(ui, &mut *values);
            ui.add_space(SPACING_MD);
            render_editor_right(ui, data, &mut *values);
        }
    }

    ui.add_space(SPACING_MD);
    let dirty = form.is_dirty();
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(dirty, egui::Button::new("Apply in memory"))
            .clicked()
        {
            actions.apply = true;
        }
        if ui
            .add_enabled(dirty, egui::Button::new("Reset form"))
            .clicked()
        {
            actions.reset = true;
        }
        if ui.button("Cancel editing").clicked() {
            actions.cancel = true;
        }
    });
}

fn render_inline_errors(ui: &mut Ui, errors: &[String]) {
    if errors.is_empty() {
        return;
    }
    let colors = context_palette(ui.ctx());
    ui.add_space(SPACING_SM);
    Frame::NONE
        .fill(colors.error.linear_multiply(0.12))
        .stroke(egui::Stroke::new(1.0, colors.error))
        .corner_radius(CornerRadius::same(CARD_CORNER_RADIUS))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            for error in errors {
                ui.colored_label(colors.error, error);
            }
        });
}

fn render_editor_left(ui: &mut Ui, values: &mut SpeciesEditValues) {
    section(ui, "Identity & base stats", |ui| {
        labeled_text_field(ui, "Name (required)", &mut values.name, "Species name");
        if values.name.trim().is_empty() {
            ui.colored_label(
                context_palette(ui.ctx()).error,
                "The species name can't be empty.",
            );
        }
        ui.add_space(SPACING_SM);
        egui::Grid::new("pokedex_edit_stats")
            .num_columns(6)
            .show(ui, |ui| {
                for (index, stat) in Stat::ALL.into_iter().enumerate() {
                    ui.label(stat_label(stat));
                    ui.add(
                        egui::DragValue::new(&mut values.stats[index])
                            .range(0..=99)
                            .speed(1.0)
                            .min_size(vec2(76.0, 32.0)),
                    );
                    if index % 3 == 2 {
                        ui.end_row();
                    }
                }
            });
        ui.add_space(SPACING_SM);
        labeled_text_field(ui, "Height", &mut values.height, "e.g. 0.7 m");
        labeled_text_field(ui, "Weight", &mut values.weight, "e.g. 6.9 kg");
        ui.label("Gender ratios (%)");
        ui.horizontal_wrapped(|ui| {
            ui.add(
                TextEdit::singleline(&mut values.gender_m)
                    .hint_text("Male")
                    .desired_width(100.0),
            );
            ui.label("/");
            ui.add(
                TextEdit::singleline(&mut values.gender_f)
                    .hint_text("Female")
                    .desired_width(100.0),
            );
            ui.label(
                RichText::new("-1 = genderless; blank = unknown")
                    .small()
                    .weak(),
            );
        });
        for (label, raw) in [("Male", &values.gender_m), ("Female", &values.gender_f)] {
            if let Err(error) = parse_gender_ratio(raw) {
                ui.colored_label(
                    context_palette(ui.ctx()).error,
                    format!("{label} gender ratio: {error}"),
                );
            }
        }
        labeled_text_field(ui, "Egg group", &mut values.egg_group, "Egg group");
        labeled_text_field(
            ui,
            "Hatch rate",
            &mut values.hatch_rate,
            "Average hatch rate",
        );
        labeled_text_field(ui, "Diet", &mut values.diet, "Diet");
        labeled_text_field(ui, "Habitat", &mut values.habitat, "Habitat");
    });
    ui.add_space(SPACING_SM);
    section(ui, "Types & evolutions", |ui| {
        text_list_editor(ui, "Types", &mut values.types, "+ Add type");
        ui.add_space(SPACING_SM);
        text_list_editor(
            ui,
            "Evolution entries (name and condition)",
            &mut values.evolutions,
            "+ Add evolution",
        );
    });
    ui.add_space(SPACING_SM);
    section(ui, "Abilities", |ui| {
        text_list_editor(ui, "Base", &mut values.base_abilities, "+ Add base ability");
        text_list_editor(
            ui,
            "Advanced",
            &mut values.advanced_abilities,
            "+ Add advanced ability",
        );
        text_list_editor(ui, "High", &mut values.high_abilities, "+ Add high ability");
        pair_list_editor(
            ui,
            "Custom abilities (section / ability)",
            &mut values.custom_abilities,
            "+ Add custom ability",
        );
    });
    ui.add_space(SPACING_SM);
    section(ui, "Capabilities & skills", |ui| {
        pair_list_editor(
            ui,
            "Capabilities (name / value)",
            &mut values.capabilities,
            "+ Add capability",
        );
        pair_list_editor(
            ui,
            "Skills (name / roll)",
            &mut values.skills,
            "+ Add skill",
        );
    });
}

fn render_editor_right(ui: &mut Ui, data: &GameData, values: &mut SpeciesEditValues) {
    section(ui, "Level-up moves", |ui| {
        level_move_list_editor(ui, data, &mut values.level_moves);
    });
    ui.add_space(SPACING_SM);
    section(ui, "TM / tutor / egg moves", |ui| {
        text_list_editor(ui, "TM moves", &mut values.tm_moves, "+ Add TM move");
        text_list_editor(
            ui,
            "Tutor moves",
            &mut values.tutor_moves,
            "+ Add tutor move",
        );
        text_list_editor(ui, "Egg moves", &mut values.egg_moves, "+ Add egg move");
    });
    ui.add_space(SPACING_SM);
    card(ui, |ui| {
        ui.label(RichText::new("Preserved source data").strong());
        ui.add_space(SPACING_SM);
        ui.label(
            "Mega evolution JSON, evolution moves, unknown extension fields, and ability metadata not exposed by this form are retained when Apply builds the species.",
        );
    });
}

fn text_list_editor(ui: &mut Ui, title: &str, values: &mut Vec<String>, add_label: &str) {
    ui.label(RichText::new(title).strong());
    let mut remove = None;
    for (index, value) in values.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 42.0).max(90.0);
            let _ = ui.add(
                TextEdit::singleline(value)
                    .hint_text("Name")
                    .desired_width(width),
            );
            if ui.small_button("×").on_hover_text("Remove row").clicked() {
                remove = Some(index);
            }
        });
    }
    if values.is_empty() {
        ui.label(RichText::new("None listed.").small().weak());
    }
    if ui.small_button(add_label).clicked() {
        values.push(String::new());
    }
    if let Some(index) = remove {
        values.remove(index);
    }
    ui.add_space(SPACING_SM);
}

fn pair_list_editor(ui: &mut Ui, title: &str, values: &mut Vec<EditablePair>, add_label: &str) {
    ui.label(RichText::new(title).strong());
    let mut remove = None;
    for (index, value) in values.iter_mut().enumerate() {
        ui.horizontal_wrapped(|ui| {
            let _ = ui.add(
                TextEdit::singleline(&mut value.first)
                    .hint_text("Name / section")
                    .desired_width(150.0),
            );
            let _ = ui.add(
                TextEdit::singleline(&mut value.second)
                    .hint_text("Value / ability")
                    .desired_width(170.0),
            );
            if ui.small_button("×").on_hover_text("Remove row").clicked() {
                remove = Some(index);
            }
        });
    }
    if values.is_empty() {
        ui.label(RichText::new("None listed.").small().weak());
    }
    if ui.small_button(add_label).clicked() {
        values.push(EditablePair::default());
    }
    if let Some(index) = remove {
        values.remove(index);
    }
    ui.add_space(SPACING_SM);
}

fn level_move_list_editor(ui: &mut Ui, data: &GameData, values: &mut Vec<EditableLevelMove>) {
    let mut remove = None;
    for (index, value) in values.iter_mut().enumerate() {
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::DragValue::new(&mut value.level)
                    .range(-1..=SheetRules::MAX_LEVEL)
                    .speed(1.0)
                    .min_size(vec2(72.0, 32.0)),
            );
            let _ = ui.add(
                TextEdit::singleline(&mut value.name)
                    .hint_text("Move name")
                    .desired_width(170.0),
            );
            let mut types = value.types.join(", ");
            let response = ui.add(
                TextEdit::singleline(&mut types)
                    .hint_text("Type(s), comma separated")
                    .desired_width(170.0),
            );
            if response.changed() {
                value.types = split_types(&types);
            }
            if ui.small_button("×").on_hover_text("Remove move").clicked() {
                remove = Some(index);
            }
        });
        if !value.name.trim().is_empty() && data.find_move(&value.name).is_none() {
            ui.label(
                RichText::new(
                    "No matching move data; the entered name and types will be retained.",
                )
                .small()
                .color(context_palette(ui.ctx()).warning),
            );
        }
        ui.separator();
    }
    if values.is_empty() {
        ui.label("No level-up moves listed.");
    }
    if ui.small_button("+ Add level-up move").clicked() {
        values.push(EditableLevelMove::new(1, "", Vec::new()));
    }
    if let Some(index) = remove {
        values.remove(index);
    }
}

fn split_types(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pokemon_rpg_studio_core::models::AbilityData;
    use serde_json::json;

    fn species(name: &str, types: &[&str]) -> PokemonSpecies {
        PokemonSpecies {
            name: name.to_owned(),
            pokemon_types: types.iter().map(|value| (*value).to_owned()).collect(),
            stat_hp: 40,
            stat_atk: 45,
            stat_def: 43,
            stat_sp_atk: 50,
            stat_sp_def: 45,
            stat_spd: 55,
            ..PokemonSpecies::default()
        }
    }

    fn learnset(name: &str, level: i32, types: &[&str]) -> LearnsetMove {
        LearnsetMove {
            name: name.to_owned(),
            level,
            types: Some(types.iter().map(|value| (*value).to_owned()).collect()),
            r#type: None,
        }
    }

    fn move_data(
        name: &str,
        types: &[&str],
        class: &str,
        damage_base: i32,
        roll: &str,
        effect: &str,
    ) -> MoveData {
        MoveData {
            name: name.to_owned(),
            types: types.iter().map(|value| (*value).to_owned()).collect(),
            frequency: Some("At will".to_owned()),
            ac: Some("0".to_owned()),
            damage_base,
            roll: Some(roll.to_owned()),
            move_class: Some(class.to_owned()),
            range: Some("Melee".to_owned()),
            effect: Some(effect.to_owned()),
            ..MoveData::default()
        }
    }

    fn fixture() -> GameData {
        let mut pikachu = species("pikachu", &["Electric"]);
        pikachu.height = Some("0.4 m".to_owned());
        pikachu.weight = Some("6 kg".to_owned());
        pikachu.gender_ratio_m = Some(50.0);
        pikachu.gender_ratio_f = Some(50.0);
        pikachu.egg_group = Some("Field".to_owned());
        pikachu.average_hatch_rate = Some("10 cycles".to_owned());
        pikachu.diet = Some("Berries".to_owned());
        pikachu.habitat = Some("Forest".to_owned());
        pikachu.base_abilities = vec![AbilityRef {
            name: "Static".to_owned(),
            effect: Some("Reference fallback".to_owned()),
            id: 9,
        }];
        pikachu.advanced_abilities = vec![AbilityRef::new("Static")];
        pikachu.custom_abilities = Some(BTreeMap::from([(
            "Hidden".to_owned(),
            AbilityRef::new("Lightning Rod"),
        )]));
        pikachu.capabilities = vec![NameValue {
            name: "Swim".to_owned(),
            value: Some("2".to_owned()),
        }];
        pikachu.skills = vec![SkillEntry {
            name: "Perception".to_owned(),
            roll: Some("1d6+2".to_owned()),
        }];
        pikachu.moves = vec![
            learnset("Thunder Shock", 1, &["Electric"]),
            learnset("Growl", 0, &["Normal"]),
            learnset("Unknown Move", 5, &["Normal"]),
        ];
        pikachu.tm_moves = vec![learnset("Tackle", -1, &["Normal"])];
        pikachu.tutor_moves = vec![learnset("Growl", -1, &["Normal"])];
        pikachu.egg_moves = vec![learnset("Tackle", -1, &["Normal"])];
        pikachu.evolutions = vec!["Pikachu".to_owned(), "Raichu (Stone)".to_owned()];
        pikachu.evo_moves = Some(vec![learnset("Thunder Shock", 0, &["Electric"])]);
        pikachu.mega_evolution = json!({
            "type": ["Electric", "Unchanged"],
            "ability": "Static",
            "stats": {"HP": "+10", "ATK": "-5"}
        })
        .as_object()
        .cloned();
        pikachu
            .extra
            .insert("future_field".to_owned(), json!({"kept": true}));

        let mut raichu = species("raichu", &["Electric"]);
        raichu.gender_ratio_m = Some(-1.0);
        raichu.gender_ratio_f = Some(-1.0);

        let mut eevee = species("eevee", &["Normal"]);
        eevee.evolutions = vec![
            "Vaporeon (Stone)".to_owned(),
            "Jolteon (Stone)".to_owned(),
            "Espeon (Stone)".to_owned(),
            "Umbreon (Stone)".to_owned(),
        ];

        let pokemon = vec![
            pikachu,
            raichu,
            eevee,
            species("vaporeon", &["Water"]),
            species("jolteon", &["Electric"]),
            species("espeon", &["Psychic"]),
            species("umbreon", &["Dark"]),
            species("bulbasaur", &["Grass", "Poison"]),
            species("ivysaur", &["Grass", "Poison"]),
            species("venusaur", &["Grass", "Poison"]),
        ];
        let moves = vec![
            move_data("Tackle", &["Normal"], "Physical", 4, "1d8+6", "--"),
            move_data(
                "Thunder Shock",
                &["Electric"],
                "Special",
                6,
                "2d6+8",
                "May paralyze.",
            ),
            move_data("Growl", &["Normal"], "Status", 0, "", "Lowers ATK."),
        ];
        let abilities = vec![
            AbilityData {
                name: "Static".to_owned(),
                effect: Some("May paralyze attackers.".to_owned()),
                id: 9,
            },
            AbilityData {
                name: "Lightning Rod".to_owned(),
                effect: Some("Draws Electric moves.".to_owned()),
                id: 32,
            },
        ];
        GameData::from_lists(pokemon, moves, abilities)
    }

    fn page_with_fixture() -> PokedexPage {
        let mut page = PokedexPage::new();
        page.set_data(fixture());
        page
    }

    #[test]
    fn empty_page_is_real_empty_state_and_renders() {
        let mut page = PokedexPage::new();
        assert!(page.data().pokemon.is_empty());
        assert_eq!(page.selected_name(), None);
        assert!(!page.set_selected_name("missing"));
        assert!(page.error_message().unwrap().contains("missing"));
        egui::__run_test_ui(|ui| {
            ui.set_max_width(800.0);
            page.ui(ui);
        });
    }

    #[test]
    fn selection_search_and_type_filter_are_canonical_and_silent() {
        let mut page = page_with_fixture();
        assert!(page.set_selected_name("  PIKACHU "));
        assert_eq!(page.selected_name(), Some("pikachu"));
        assert_eq!(page.selected_species().unwrap().display_name(), "Pikachu");
        assert_eq!(page.pending_open_requests(), 0);

        page.set_search("pik");
        assert_eq!(page.filtered_species_names(), vec!["pikachu"]);
        page.set_type_filter(" Grass ");
        assert!(page.filtered_species().is_empty());
        page.set_search("");
        assert_eq!(page.filtered_species().len(), 3);
        page.set_type_filter(format!(" {ALL_TYPES_FILTER} "));
        assert_eq!(page.filtered_species().len(), 10);

        assert!(!page.set_selected_name("not a species"));
        assert_eq!(page.selected_name(), None);
        assert!(page.error_message().unwrap().contains("not a species"));
    }

    #[test]
    fn evolution_groups_expose_current_links_and_branching() {
        let mut page = page_with_fixture();
        assert!(page.set_selected_name("pikachu"));
        let groups = page.evolution_groups();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0][0].name, "Pikachu");
        assert!(groups[0][0].match_.is_some());
        assert_eq!(groups[1][0].match_.as_ref().unwrap().name, "raichu");
        assert_ne!(
            PokedexHelpers::norm_li(&groups[1][0].name),
            PokedexHelpers::norm_li("pikachu")
        );

        assert!(page.set_selected_name("eevee"));
        let branches = page.evolution_groups();
        assert_eq!(branches.len(), 2);
        assert_eq!(branches[1].len(), 3);
        assert!(branches[1].iter().all(|step| step.match_.is_some()));
    }

    #[test]
    fn mega_damage_gender_and_move_display_logic() {
        let mut page = page_with_fixture();
        assert!(page.set_selected_name("pikachu"));
        let mega = page.mega_info().expect("mega data");
        assert_eq!(mega.ability, "Static");
        assert_eq!(mega.stats[0], ("HP".to_owned(), "+10".to_owned()));
        assert_eq!(signed_stat(&mega.stats[1].1), -5);

        let damage = page.damage_taken().expect("damage groups");
        assert!(
            damage
                .weaknesses
                .iter()
                .any(|(name, value)| { name == "Ground" && *value == 2.0 })
        );
        assert!(
            damage
                .resistances
                .iter()
                .any(|(name, value)| { name == "Electric" && *value == 0.5 })
        );
        assert!(!damage.weaknesses.iter().any(|(name, _)| name == "Normal"));
        assert!(damage.immunities.is_empty());

        let chart = TypeChart::from_json(
            r#"{
                "types": ["Ground", "Electric", "Flying"],
                "damage_taken": {
                    "Electric": {"Ground": 2, "Electric": 0.5},
                    "Flying": {"Ground": 0, "Electric": 2}
                }
            }"#,
        )
        .expect("synthetic chart");
        let dual =
            DamageTakenGroups::for_types(&chart, &["Electric".to_owned(), "Flying".to_owned()]);
        assert_eq!(dual.immunities[0].0, "Ground");
        assert!(!dual.weaknesses.iter().any(|(name, _)| name == "Electric"));

        assert_eq!(
            gender_text(page.selected_species().unwrap()),
            "♂ 50%   ♀ 50%"
        );
        assert!(page.set_selected_name("raichu"));
        assert_eq!(gender_text(page.selected_species().unwrap()), "Genderless");

        let data = page.data();
        let known = MoveInfo::from_name("Tackle", data);
        assert!(known.found);
        assert_eq!(known.ac, "--");
        assert_eq!(known.damage, "DB 4 · 1d8+6");
        assert!(known.effect.is_empty());
        let unknown = MoveInfo::with_fallback("Unknown Move", data, &["Normal".to_owned()]);
        assert!(!unknown.found);
        assert_eq!(unknown.types, vec!["Normal"]);
        assert!(unknown.detail_text().contains("No move data"));
    }

    #[test]
    fn edit_dirty_reset_apply_and_preservation_are_in_memory_only() {
        let directory = tempfile::tempdir().expect("tempdir");
        let mut data = fixture();
        data.data_dir = directory.path().to_string_lossy().into_owned();
        let mut page = PokedexPage::new();
        page.set_data(data);
        assert!(page.set_selected_name("pikachu"));
        assert!(page.begin_edit());
        assert!(!page.is_dirty());
        assert!(page.apply_edit().is_err());
        assert_eq!(page.pending_edit_requests(), 0);

        {
            let form = page.edit_form_mut().unwrap();
            form.values.stats[0] += 1;
            form.values.name = "Pikachu Prime".to_owned();
            assert!(form.is_dirty());
        }
        assert!(page.reset_edit());
        assert!(!page.is_dirty());
        assert_eq!(page.edit_form().unwrap().values.name, "pikachu");

        {
            let form = page.edit_form_mut().unwrap();
            form.values.stats[0] = 99;
            form.values.name = "Pikachu Prime".to_owned();
            form.values.tm_moves.push("Thunder Shock".to_owned());
        }
        let request = page.apply_edit().expect("apply in memory");
        assert_eq!(request.original_name, "pikachu");
        assert_eq!(request.name, "Pikachu Prime");
        assert_eq!(request.species.stat_hp, 99);
        assert!(request.species.mega_evolution.is_some());
        assert_eq!(page.mega_info().expect("preserved mega").ability, "Static");
        assert!(request.species.evo_moves.is_some());
        assert_eq!(
            request.species.extra.get("future_field"),
            Some(&json!({"kept": true}))
        );
        assert_eq!(page.selected_name(), Some("Pikachu Prime"));
        assert_eq!(
            page.data().find_pokemon("pikachu prime").unwrap().stat_hp,
            99
        );
        assert!(page.data().find_pokemon("pikachu").is_none());
        assert!(!page.is_dirty());
        assert!(page.status_message().unwrap().contains("not written"));
        assert!(!directory.path().join("pokemon.json").exists());
        assert_eq!(page.take_edit_request(), Some(request));
        assert_eq!(page.take_edit_request(), None);
    }

    #[test]
    fn edit_validation_rejects_blank_duplicate_and_invalid_values() {
        let mut page = page_with_fixture();
        assert!(page.set_selected_name("pikachu"));
        assert!(page.begin_edit());
        page.edit_form_mut().unwrap().values.name = "  ".to_owned();
        assert!(page.apply_edit().is_err());
        assert!(
            page.error_message()
                .unwrap()
                .contains("name can't be empty")
        );
        assert_eq!(page.pending_edit_requests(), 0);

        page.reset_edit();
        page.edit_form_mut().unwrap().values.name = "raichu".to_owned();
        assert!(page.apply_edit().is_err());
        assert!(page.error_message().unwrap().contains("already named"));

        page.reset_edit();
        page.edit_form_mut().unwrap().values.gender_m = "110".to_owned();
        assert!(page.apply_edit().is_err());
        assert!(page.error_message().unwrap().contains("0 to 100"));

        page.reset_edit();
        page.edit_form_mut().unwrap().values.level_moves[0].level = 999;
        assert!(page.apply_edit().is_err());
        assert!(page.error_message().unwrap().contains("Level-up move"));
        assert_eq!(page.pending_edit_requests(), 0);
    }

    #[test]
    fn navigation_requests_are_typed_fifo_and_drained() {
        let mut page = page_with_fixture();
        assert!(!page.request_create_sheet());
        assert!(page.error_message().unwrap().contains("Select"));
        assert!(page.set_selected_name("pikachu"));
        assert!(page.request_create_sheet());
        let create = page.take_create_sheet_request().expect("create request");
        assert_eq!(create.name, "pikachu");
        assert_eq!(create.species.name, "pikachu");
        assert!(page.take_create_sheet_request().is_none());

        assert!(page.request_open_species("raichu"));
        assert!(page.request_open_species("eevee"));
        assert_eq!(page.selected_name(), Some("eevee"));
        assert_eq!(page.take_open_species_name().as_deref(), Some("raichu"));
        let second = page.take_open_species_request().expect("second open");
        assert_eq!(second.name, "eevee");
        assert!(page.take_open_species_request().is_none());

        assert!(page.request_open_pokemon("pikachu"));
        assert_eq!(page.take_open_pokemon_request().as_deref(), Some("pikachu"));
        assert!(page.request_open_species("raichu"));
        page.set_data(fixture());
        assert_eq!(page.pending_open_requests(), 0);
    }

    #[test]
    fn sprite_texture_integration_decodes_and_reuses_cache() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("pikachu.png");
        image::RgbaImage::from_pixel(4, 2, image::Rgba([20, 40, 60, 255]))
            .save(&path)
            .expect("test sprite");
        let mut page = page_with_fixture();
        page.set_image_resolver(ImageResolver::new(directory.path()));
        assert!(page.set_selected_name("pikachu"));
        let species = page.selected_species().unwrap().clone();
        let context = Context::default();
        let first = page
            .sprite_texture(&context, &species, false)
            .expect("sprite result")
            .expect("resolved texture");
        let second = page
            .sprite_texture(&context, &species, false)
            .expect("cached result")
            .expect("cached texture");
        assert_eq!(first.id(), second.id());
        assert_eq!(page.image_cache().len(), 1);
        assert!(page.resolve_sprite_path(&species, true).is_none());

        let shared = Arc::new(ImageResolver::new(directory.path()));
        page.set_shared_image_resolver(shared);
        let borrowed = ImageResolver::new(directory.path());
        page.set_image_resolver(&borrowed);
        assert!(page.image_resolver().is_some());
        let mut external_cache = ImageTextureCache::new();
        egui::__run_test_ui(|ui| {
            page.ui_with_image_cache(ui, &mut external_cache);
        });
    }

    #[test]
    fn populated_viewer_editor_and_narrow_layout_render_headlessly() {
        let mut page = page_with_fixture();
        assert!(page.set_selected_name("pikachu"));
        let move_details = MoveInfo::from_name("Thunder Shock", page.data());
        let ability_details = AbilityInfo::from_ref(&AbilityRef::new("Static"), page.data());
        page.viewer_state.move_details = Some(move_details);
        page.viewer_state.ability_details = Some(ability_details);
        egui::__run_test_ui(|ui| {
            ui.set_max_width(1100.0);
            egui::ScrollArea::vertical().show(ui, |ui| page.ui(ui));
        });

        assert!(page.begin_edit());
        page.edit_form_mut()
            .unwrap()
            .values
            .types
            .push("Flying".to_owned());
        page.edit_form_mut()
            .unwrap()
            .values
            .level_moves
            .push(EditableLevelMove::new(
                2,
                "Tackle",
                vec!["Normal".to_owned()],
            ));
        egui::__run_test_ui(|ui| {
            ui.set_max_width(480.0);
            egui::ScrollArea::vertical().show(ui, |ui| page.ui(ui));
        });
    }

    #[test]
    fn move_table_type_badges_do_not_wrap_or_clip_in_narrow_cells() {
        fn badge_rect(type_name: &str, available_width: f32) -> egui::Rect {
            let mut rect = None;
            egui::__run_test_ui(|ui| {
                ui.set_max_width(available_width);
                let badges = move_table_type_badges(ui, &[type_name.to_owned()]);
                rect = Some(badges.inner[0].rect);
            });
            rect.expect("badge response")
        }

        for type_name in ["Electric", "Normal"] {
            let narrow = badge_rect(type_name, 42.0);
            let wide = badge_rect(type_name, 500.0);
            assert!(
                (narrow.height() - wide.height()).abs() < 0.1,
                "{type_name} wrapped in a narrow cell: narrow={narrow:?}, wide={wide:?}"
            );
            assert!(
                narrow.width() + 0.1 >= wide.width(),
                "{type_name} was clipped in a narrow cell: narrow={narrow:?}, wide={wide:?}"
            );
        }
    }

    #[test]
    fn stat_bars_use_reference_scale_and_extend_for_exceptional_species() {
        let mut typical = species("typical", &["Normal"]);
        typical.stat_hp = 5;
        typical.stat_atk = 10;
        typical.stat_def = 20;
        typical.stat_sp_atk = 0;
        typical.stat_sp_def = -1;
        typical.stat_spd = 7;
        assert_eq!(stat_bar_max(&typical), STAT_BAR_BASE_MAX);
        assert_eq!(stat_bar_fraction(10, STAT_BAR_BASE_MAX), 0.5);
        assert_eq!(stat_bar_fraction(20, STAT_BAR_BASE_MAX), 1.0);
        assert_eq!(stat_bar_fraction(-1, STAT_BAR_BASE_MAX), 0.0);

        // A species whose highest stat exceeds the base scale extends it, so
        // its bars stay distinguishable instead of all pinning at full.
        typical.stat_spd = 26;
        assert_eq!(stat_bar_max(&typical), 26.0);
        assert_eq!(stat_bar_fraction(26, 26.0), 1.0);
        assert_eq!(stat_bar_fraction(13, 26.0), 0.5);
        assert_eq!(stat_bar_fraction(99, 26.0), 1.0, "bars clamp at full");
    }

    /// Build a page with `total` species, each with a real sprite file, and a
    /// resolver pointed at them. Used by the list performance regression tests.
    fn page_with_many_species(total: usize) -> (tempfile::TempDir, PokedexPage) {
        let directory = tempfile::tempdir().expect("tempdir");
        let mut pokemon = Vec::with_capacity(total);
        for index in 0..total {
            let name = format!("species{index:04}");
            image::RgbaImage::from_pixel(96, 96, image::Rgba([20, 40, 60, 255]))
                .save(directory.path().join(format!("{name}.png")))
                .expect("sprite");
            let types: &[&str] = if index % 2 == 0 {
                &["Electric"]
            } else {
                &["Grass", "Poison"]
            };
            pokemon.push(species(&name, types));
        }
        let mut page = PokedexPage::new();
        page.set_data(GameData::from_lists(pokemon, vec![], vec![]));
        page.set_image_resolver(ImageResolver::new(directory.path()));
        (directory, page)
    }

    fn window_input(width: f32, height: f32) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, height),
            )),
            ..egui::RawInput::default()
        }
    }

    /// Regression test for the "pokedex is extremely slow" bug: the species
    /// list used to lay out every row and decode every sprite on every frame.
    /// A 500-species list in an 800 px window must only ever decode the handful
    /// of rows that are actually visible.
    #[test]
    fn large_species_list_only_decodes_visible_rows() {
        let (_directory, mut page) = page_with_many_species(500);
        let context = Context::default();

        let output = context.run_ui(window_input(1200.0, 800.0), |ui| page.ui(ui));
        output.drop_without_applying_deltas();
        let decoded = page.image_cache().len();
        assert!(
            decoded > 0,
            "visible rows with sprites should decode their thumbnails"
        );
        assert!(
            decoded <= 32,
            "only visible rows may be decoded, got {decoded} of 500 species"
        );

        // A second frame must not decode anything new.
        let output = context.run_ui(window_input(1200.0, 800.0), |ui| page.ui(ui));
        output.drop_without_applying_deltas();
        assert_eq!(
            page.image_cache().len(),
            decoded,
            "warm frame decodes nothing"
        );
    }

    /// Scrolling must decode newly visible rows on demand, never the whole
    /// list at once.
    #[test]
    fn scrolling_the_species_list_decodes_rows_on_demand() {
        let (_directory, mut page) = page_with_many_species(500);
        let context = Context::default();

        let output = context.run_ui(window_input(1200.0, 800.0), |ui| page.ui(ui));
        output.drop_without_applying_deltas();
        let initial = page.image_cache().len();

        // Pointer over the species list (below the heading and toolbar), then
        // wheel down a few times. Smooth scrolling may spread the delta over
        // several passes, so scroll across multiple passes.
        for _ in 0..6 {
            let mut input = window_input(1200.0, 800.0);
            input
                .events
                .push(egui::Event::PointerMoved(egui::pos2(600.0, 400.0)));
            input.events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -240.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::default(),
            });
            let output = context.run_ui(input, |ui| page.ui(ui));
            output.drop_without_applying_deltas();
        }

        let after = page.image_cache().len();
        assert!(
            after > initial,
            "scrolling should reveal and decode new rows ({initial} -> {after})"
        );
        assert!(
            after <= initial + 64,
            "scrolling must stay on demand, decoded {after} textures in total"
        );
        assert!(after < 500, "the whole list must never decode at once");
    }

    /// The fixed row heights must fit the tallest possible row content,
    /// otherwise the row clip would cut off sprites or type badges.
    #[test]
    fn species_row_content_fits_the_fixed_row_height() {
        let directory = tempfile::tempdir().expect("tempdir");
        let long_name = "pikachu-with-a-very-long-form-name-that-keeps-going";
        for name in ["pikachu", long_name] {
            image::RgbaImage::from_pixel(96, 96, image::Rgba([20, 40, 60, 255]))
                .save(directory.path().join(format!("{name}.png")))
                .expect("sprite");
        }
        let resolver = ImageResolver::new(directory.path());

        // (name, types, resolver present) — "raichu" has no sprite file, so it
        // covers the resolved-miss path; `false` covers the no-resolver path.
        for (name, types, with_resolver) in [
            ("pikachu", &["Electric"][..], true),
            ("pikachu", &["Electric", "Steel"][..], true),
            ("raichu", &["Electric"][..], true),
            (long_name, &["Electric", "Steel"][..], true),
            (long_name, &["Electric"][..], false),
        ] {
            let species = species(name, types);
            let resolver = with_resolver.then_some(&resolver);
            egui::__run_test_ui(|ui| {
                ui.set_max_width(1000.0);
                let mut cache = ImageTextureCache::new();

                // Wide layout: sprite, button and badges on one line.
                let wide = ui.horizontal(|ui| {
                    let _ = species_row_button(ui, &mut cache, resolver, &species, false);
                    type_badges(ui, &species.pokemon_types);
                });
                assert!(
                    wide.response.rect.height() <= SPECIES_ROW_HEIGHT + 0.01,
                    "wide row content for {name:?} is {} px, row height is {SPECIES_ROW_HEIGHT}",
                    wide.response.rect.height()
                );

                // Narrow layout: badges wrap to a second line.
                let narrow = ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        let _ = species_row_button(ui, &mut cache, resolver, &species, false);
                    });
                    ui.horizontal(|ui| {
                        type_badges(ui, &species.pokemon_types);
                    });
                });
                assert!(
                    narrow.response.rect.height() <= SPECIES_ROW_HEIGHT_NARROW + 0.01,
                    "narrow row content for {name:?} is {} px, row height is {SPECIES_ROW_HEIGHT_NARROW}",
                    narrow.response.rect.height()
                );
            });
        }
    }

    /// The one-line row layout must fit the widest real species row (longest
    /// shipped name plus sprite and two type badges) above the wrap threshold,
    /// otherwise badges would be clipped instead of wrapped. Uses `run_ui`
    /// rather than `__run_test_ui` because the latter loads no fonts.
    #[test]
    fn wrap_threshold_fits_the_longest_real_species_row_on_one_line() {
        // 36 characters: the longest name in the shipped pokemon.json.
        let long_name = "zamazenta hero of many battles forme";
        let directory = tempfile::tempdir().expect("tempdir");
        image::RgbaImage::from_pixel(96, 96, image::Rgba([20, 40, 60, 255]))
            .save(
                directory
                    .path()
                    .join(ImageResolver::website_image_name(long_name)),
            )
            .expect("sprite");
        let resolver = ImageResolver::new(directory.path());
        let species = species(long_name, &["Fighting", "Steel"]);
        let context = Context::default();
        let mut row_width = 0.0f32;

        let output = context.run_ui(window_input(1200.0, 800.0), |ui| {
            let mut cache = ImageTextureCache::new();
            let line = ui.horizontal(|ui| {
                let _ = species_row_button(ui, &mut cache, Some(&resolver), &species, false);
                type_badges(ui, &species.pokemon_types);
            });
            row_width = line.response.rect.width();
        });
        output.drop_without_applying_deltas();

        assert!(
            row_width > 0.0,
            "the row should contain a sprite, button and badges"
        );
        assert!(
            row_width <= SPECIES_ROW_WRAP_WIDTH,
            "widest real row is {row_width} px but the wrap threshold is {SPECIES_ROW_WRAP_WIDTH}; badges would clip"
        );
    }

    #[test]
    fn species_row_opens_on_a_single_click_outside_the_name_button() {
        fn run_frame(
            context: &Context,
            cache: &mut ImageTextureCache,
            species: &PokemonSpecies,
            frame: u64,
            events: Vec<egui::Event>,
        ) -> (egui::Rect, egui::Response) {
            let mut input = window_input(800.0, 200.0);
            input.time = Some(frame as f64 / 60.0);
            input.events = events;
            let mut result = None;
            let output = context.run_ui(input, |ui| {
                let bounds = egui::Rect::from_min_size(
                    ui.next_widget_position(),
                    vec2(ui.available_width(), SPECIES_ROW_HEIGHT),
                );
                let response = species_row(ui, cache, None, species, false, false, 0);
                result = Some((bounds, response));
            });
            output.drop_without_applying_deltas();
            result.expect("species row response")
        }

        let context = Context::default();
        let mut cache = ImageTextureCache::new();
        let species = species("pikachu", &["Electric"]);
        let (bounds, _) = run_frame(&context, &mut cache, &species, 1, Vec::new());
        // The old name button is on the left. This point is deliberately in
        // the blank right side of the row, where users also expect to click.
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
            &species,
            2,
            vec![egui::Event::PointerMoved(click)],
        );
        assert!(!response.clicked());
        let (_, response) = run_frame(
            &context,
            &mut cache,
            &species,
            3,
            vec![pointer_button(true)],
        );
        assert!(!response.clicked(), "a press alone is not a click");
        let (_, response) = run_frame(
            &context,
            &mut cache,
            &species,
            4,
            vec![pointer_button(false)],
        );
        assert!(
            response.clicked(),
            "one primary click anywhere in the row should open the species"
        );
        assert!(!response.double_clicked());
    }

    /// Rows in the virtualized list must advance by exactly one row pitch and
    /// paint one separator each, so rows can never overlap or drift.
    #[test]
    fn virtualized_rows_keep_a_uniform_pitch_and_one_separator_each() {
        let directory = tempfile::tempdir().expect("tempdir");
        let species_list: Vec<PokemonSpecies> = (0..40)
            .map(|index| {
                let name = format!("species{index:04}");
                image::RgbaImage::from_pixel(96, 96, image::Rgba([20, 40, 60, 255]))
                    .save(directory.path().join(format!("{name}.png")))
                    .expect("sprite");
                species(&name, &["Electric"])
            })
            .collect();
        let resolver = ImageResolver::new(directory.path());
        let context = Context::default();
        let mut button_tops = Vec::new();
        let mut pitch = 0.0f32;
        let mut separator_stroke = egui::Stroke::NONE;

        // A tall window shows every row, so the whole list is built once.
        let output = context.run_ui(window_input(1200.0, 4000.0), |ui| {
            pitch = SPECIES_ROW_HEIGHT + ui.spacing().item_spacing.y;
            separator_stroke = ui.visuals().widgets.noninteractive.bg_stroke;
            let mut cache = ImageTextureCache::new();
            ScrollArea::vertical().show_rows(
                ui,
                SPECIES_ROW_HEIGHT,
                species_list.len(),
                |ui, visible| {
                    for index in visible {
                        let response = species_row(
                            ui,
                            &mut cache,
                            Some(&resolver),
                            &species_list[index],
                            false,
                            false,
                            index,
                        );
                        button_tops.push(response.rect.top());
                    }
                },
            );
        });

        assert_eq!(button_tops.len(), 40, "all rows render in a tall window");
        for pair in button_tops.windows(2) {
            let delta = pair[1] - pair[0];
            assert!(
                (delta - pitch).abs() < 0.6,
                "row pitch drifted: expected {pitch}, got {delta}"
            );
        }

        // One painted separator line per row, sitting on the same grid.
        let mut line_ys: Vec<f32> = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::LineSegment { points, stroke } => (*stroke == separator_stroke
                    && (points[0].y - points[1].y).abs() < 0.01)
                    .then_some(points[0].y),
                _ => None,
            })
            .collect();
        output.drop_without_applying_deltas();
        line_ys.sort_by(f32::total_cmp);
        assert_eq!(line_ys.len(), 40, "one separator per species row");
        for pair in line_ys.windows(2) {
            let delta = pair[1] - pair[0];
            assert!(
                (delta - pitch).abs() < 0.6,
                "separator lines must sit on the row grid: delta {delta} vs pitch {pitch}"
            );
        }
    }
}
