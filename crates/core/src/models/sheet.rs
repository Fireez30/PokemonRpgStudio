//! Saved character sheets and their in-play state.

use super::game::Stat;
use super::{ExtraFields, FolderRecord, StoredRecord, new_guid};
use crate::json::json_model;
use crate::rules::injury::{HpStatus, InjuryRules};
use chrono::{DateTime, Utc};
use std::collections::BTreeMap;
use std::fmt;

pub fn empty_stats() -> BTreeMap<String, i32> {
    Stat::ALL
        .iter()
        .map(|stat| (stat.as_str().to_owned(), 0))
        .collect()
}

/// Namespace-compatible access to the default stat map.
pub struct SheetRulesDefaults;

impl SheetRulesDefaults {
    pub fn empty_stats() -> BTreeMap<String, i32> {
        empty_stats()
    }
}

json_model! {
    /// State of a Pokémon sheet. Field names match the website's Redux slice.
    pub struct SheetState {
        #[serde(rename = "chosen_pokemon", deserialize_with = "crate::json::null_default")]
        pub chosen_pokemon: String => "chosen_pokemon" = String::new(),
        #[serde(rename = "pokemon_level", with = "crate::json::flexible::f64")]
        pub level: f64 => "pokemon_level" = 0.0,
        #[serde(rename = "pokemon_experience", with = "crate::json::experience")]
        pub experience: i32 => "pokemon_experience" = 0,
        #[serde(rename = "pokemon_loyalty", with = "crate::json::loyalty")]
        pub loyalty: i32 => "pokemon_loyalty" = crate::rules::sheet::MIN_LOYALTY,
        #[serde(rename = "pokemon_rarity", deserialize_with = "crate::json::null_default")]
        pub rarity: String => "pokemon_rarity" = "Normal".to_owned(),
        #[serde(rename = "pokemon_card", deserialize_with = "crate::json::null_default")]
        pub card: String => "pokemon_card" = "None".to_owned(),
        #[serde(rename = "pokemon_gender", deserialize_with = "crate::json::null_default")]
        pub gender: String => "pokemon_gender" = String::new(),
        #[serde(rename = "pokemon_final_buffed_stat", deserialize_with = "crate::json::null_default")]
        pub buffed_stat: String => "pokemon_final_buffed_stat" = String::new(),
        #[serde(rename = "pokemon_final_lowered_stat", deserialize_with = "crate::json::null_default")]
        pub lowered_stat: String => "pokemon_final_lowered_stat" = String::new(),
        #[serde(rename = "pokemon_base_ability", with = "crate::json::flexible::string_or_list")]
        pub base_abilities: Vec<String> => "pokemon_base_ability" = Vec::new(),
        #[serde(rename = "pokemon_advanced_ability", with = "crate::json::flexible::string_or_list")]
        pub advanced_abilities: Vec<String> => "pokemon_advanced_ability" = Vec::new(),
        #[serde(rename = "pokemon_high_ability", with = "crate::json::flexible::string_or_list")]
        pub high_abilities: Vec<String> => "pokemon_high_ability" = Vec::new(),
        #[serde(rename = "pokemon_custom_ability", with = "crate::json::flexible::string_or_list")]
        pub custom_abilities: Vec<String> => "pokemon_custom_ability" = Vec::new(),
        #[serde(rename = "pokemon_extra_ability", with = "crate::json::flexible::string_or_list")]
        pub extra_abilities: Vec<String> => "pokemon_extra_ability" = Vec::new(),
        #[serde(rename = "pokemon_points_by_stats", with = "crate::json::strict::i32_map")]
        pub points_by_stat: BTreeMap<String, i32> => "pokemon_points_by_stats" = empty_stats(),
        #[serde(rename = "pokemon_chosen_moves", with = "crate::json::flexible::move_name_list")]
        pub chosen_moves: Vec<String> => "pokemon_chosen_moves" = Vec::new(),
        #[serde(rename = "pokemon_chosen_egg_moves", with = "crate::json::flexible::move_name_list")]
        pub egg_moves: Vec<String> => "pokemon_chosen_egg_moves" = Vec::new(),
        #[serde(rename = "pokemon_chosen_tmhm_moves", with = "crate::json::flexible::move_name_list")]
        pub tm_moves: Vec<String> => "pokemon_chosen_tmhm_moves" = Vec::new(),
        #[serde(rename = "pokemon_chosen_tutor_moves", with = "crate::json::flexible::move_name_list")]
        pub tutor_moves: Vec<String> => "pokemon_chosen_tutor_moves" = Vec::new(),
        #[serde(rename = "pokemon_locked_egg_moves", with = "crate::json::vec_ignore_null")]
        pub locked_egg_moves: Vec<String> => "pokemon_locked_egg_moves" = Vec::new(),
        #[serde(rename = "pokemon_locked_tmhm_moves", with = "crate::json::vec_ignore_null")]
        pub locked_tm_moves: Vec<String> => "pokemon_locked_tmhm_moves" = Vec::new(),
        #[serde(rename = "pokemon_locked_tutor_moves", with = "crate::json::vec_ignore_null")]
        pub locked_tutor_moves: Vec<String> => "pokemon_locked_tutor_moves" = Vec::new(),
        #[serde(rename = "pokemon_db_buff_by_move_name", with = "crate::json::strict::i32_map")]
        pub db_buff_by_move: BTreeMap<String, i32> => "pokemon_db_buff_by_move_name" = BTreeMap::new(),
        #[serde(rename = "remaining_rolls", with = "crate::json::flexible::i32")]
        pub remaining_rolls: i32 => "remaining_rolls" = crate::rules::sheet::NATURE_ROLLS,
        #[serde(rename = "tutor_points_adjustment", with = "crate::json::flexible::i32")]
        pub tutor_points_adjustment: i32 => "tutor_points_adjustment" = 0,
        #[serde(rename = "tutor_notes", deserialize_with = "crate::json::null_default")]
        pub tutor_notes: String => "tutor_notes" = String::new(),
        #[serde(rename = "pokemon_held_object", deserialize_with = "crate::json::null_default")]
        pub held_object: String => "pokemon_held_object" = String::new(),
        #[serde(rename = "rolled_natures", deserialize_with = "crate::json::null_default", skip_serializing_if = "Option::is_none")]
        pub rolled_natures: Option<Vec<RolledNature>> => "rolled_natures" = None,
        #[serde(flatten)]
        pub extra: ExtraFields => "" = BTreeMap::new()
    }
}

impl SheetState {
    pub fn points(&self, stat: Stat) -> i32 {
        self.points_by_stat.get(stat.as_str()).copied().unwrap_or(0)
    }

    pub fn set_experience(&mut self, value: i32) {
        self.experience = value.clamp(0, crate::rules::sheet::MAX_EXPERIENCE);
    }

    pub fn set_loyalty(&mut self, value: i32) {
        self.loyalty = value.clamp(
            crate::rules::sheet::MIN_LOYALTY,
            crate::rules::sheet::MAX_LOYALTY,
        );
    }
}

json_model! {
    /// One nature roll: the buffed and lowered stat.
    pub struct RolledNature {
        #[serde(rename = "buffed", deserialize_with = "crate::json::null_default")]
        pub buffed: String => "buffed" = String::new(),
        #[serde(rename = "lowered", deserialize_with = "crate::json::null_default")]
        pub lowered: String => "lowered" = String::new()
    }
}

impl RolledNature {
    pub fn new(buffed: impl Into<String>, lowered: impl Into<String>) -> Self {
        Self {
            buffed: buffed.into(),
            lowered: lowered.into(),
        }
    }
}

json_model! {
    /// A saved Pokémon sheet, identical in shape to website card files.
    pub struct SheetRecord {
        #[serde(rename = "id", deserialize_with = "crate::json::null_default")]
        pub id: String => "id" = new_guid(),
        #[serde(rename = "nickname", deserialize_with = "crate::json::null_default")]
        pub nickname: String => "nickname" = String::new(),
        #[serde(rename = "pokemonName", deserialize_with = "crate::json::null_default")]
        pub pokemon_name: String => "pokemonName" = String::new(),
        #[serde(rename = "state")]
        pub state: SheetState => "state" = SheetState::default(),
        #[serde(rename = "notes", deserialize_with = "crate::json::null_default")]
        pub notes: String => "notes" = String::new(),
        #[serde(rename = "status", deserialize_with = "crate::json::null_default")]
        pub status: String => "status" = crate::rules::sheet::DEFAULT_STATUS.to_owned(),
        #[serde(rename = "folder", deserialize_with = "crate::json::null_default")]
        pub folder: String => "folder" = String::new(),
        #[serde(rename = "play", deserialize_with = "crate::json::null_default", skip_serializing_if = "Option::is_none")]
        pub play: Option<SheetPlayState> => "play" = None,
        #[serde(rename = "createdAt", with = "crate::json::datetime_offset")]
        pub created_at: DateTime<Utc> => "createdAt" = Utc::now(),
        #[serde(rename = "updatedAt", with = "crate::json::datetime_offset")]
        pub updated_at: DateTime<Utc> => "updatedAt" = Utc::now(),
        #[serde(flatten)]
        pub extra: ExtraFields => "" = BTreeMap::new()
    }
}

impl SheetRecord {
    pub fn display_name(&self) -> String {
        format!("{} ({})", self.nickname, self.pokemon_name)
    }
}

impl fmt::Display for SheetRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.display_name())
    }
}

impl StoredRecord for SheetRecord {
    fn id(&self) -> &str {
        &self.id
    }

    fn set_id(&mut self, id: String) {
        self.id = id;
    }

    fn display_name(&self) -> String {
        self.display_name()
    }

    fn created_at(&self) -> DateTime<Utc> {
        self.created_at
    }

    fn set_created_at(&mut self, value: DateTime<Utc>) {
        self.created_at = value;
    }

    fn updated_at(&self) -> DateTime<Utc> {
        self.updated_at
    }

    fn set_updated_at(&mut self, value: DateTime<Utc>) {
        self.updated_at = value;
    }
}

impl FolderRecord for SheetRecord {
    fn folder(&self) -> &str {
        &self.folder
    }

    fn set_folder(&mut self, folder: String) {
        self.folder = folder;
    }
}

json_model! {
    /// Temporary state of a Pokémon during play.
    pub struct SheetPlayState {
        #[serde(rename = "currentHp", with = "crate::json::strict::option_i32")]
        pub current_hp: Option<i32> => "currentHp" = None,
        #[serde(rename = "injuries", with = "crate::json::strict::i32")]
        pub injuries: i32 => "injuries" = 0,
        #[serde(rename = "injuriesIncludeDamage")]
        pub injuries_include_damage: bool => "injuriesIncludeDamage" = false,
        #[serde(rename = "statModifiers", with = "crate::json::strict::i32_map")]
        pub stat_modifiers: BTreeMap<String, i32> => "statModifiers" = BTreeMap::new(),
        #[serde(rename = "combatStages", with = "crate::json::strict::i32_map")]
        pub combat_stages: BTreeMap<String, i32> => "combatStages" = BTreeMap::new(),
        #[serde(rename = "maxHpModifier", with = "crate::json::strict::i32")]
        pub max_hp_modifier: i32 => "maxHpModifier" = 0,
        #[serde(rename = "disabledMoves", with = "crate::json::vec_ignore_null")]
        pub disabled_moves: Vec<String> => "disabledMoves" = Vec::new(),
        #[serde(rename = "skillModifiers", with = "crate::json::strict::i32_map")]
        pub skill_modifiers: BTreeMap<String, i32> => "skillModifiers" = BTreeMap::new(),
        #[serde(rename = "notes", deserialize_with = "crate::json::null_default")]
        pub notes: BTreeMap<String, String> => "notes" = BTreeMap::new()
    }
}

impl SheetPlayState {
    pub fn modifier(&self, stat: &str) -> i32 {
        self.stat_modifiers.get(stat).copied().unwrap_or(0)
    }

    pub fn combat_stage(&self, stat: &str) -> i32 {
        self.combat_stages.get(stat).copied().unwrap_or(0)
    }

    pub fn skill_modifier(&self, skill: &str) -> i32 {
        self.skill_modifiers.get(skill).copied().unwrap_or(0)
    }

    pub fn is_move_disabled(&self, move_name: &str) -> bool {
        self.disabled_moves
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(move_name))
    }

    pub fn note(&self, section: &str) -> &str {
        self.notes.get(section).map(String::as_str).unwrap_or("")
    }

    pub fn effective_max_hp(&self, sheet_max_hp: i32) -> i32 {
        sheet_max_hp.wrapping_add(self.max_hp_modifier).max(1)
    }

    pub fn hp_status(&self, sheet_max_hp: i32) -> HpStatus {
        let base_max = self.effective_max_hp(sheet_max_hp);
        let current = self.current_hp.unwrap_or(base_max);
        let mut injuries = self.injuries;
        if !self.injuries_include_damage {
            injuries =
                injuries.wrapping_add(InjuryRules::markers_passed(base_max, sheet_max_hp, current));
        }
        InjuryRules::create_with_real(base_max, current, injuries, sheet_max_hp)
    }

    /// Clear temporary effects while retaining injuries and notes.
    pub fn reset(&mut self) {
        self.current_hp = None;
        self.stat_modifiers.clear();
        self.combat_stages.clear();
        self.max_hp_modifier = 0;
        self.disabled_moves.clear();
        self.skill_modifiers.clear();
    }
}
