//! Trainer (human character) sheets for the Pokémon tabletop RPG.
//!
//! The layout follows the group's trainer sheet (`to_develop/trainer_sheet.md`)
//! and the Pokémon Tabletop United core rulebook: identity, the seventeen
//! built-in Body/Mind/Spirit skills plus user-defined custom skills, combat
//! stats, derived capabilities, equipment, edges, features, abilities, classes,
//! items, and a level progression log.
//!
//! Unlike the Pokémon [`SheetRecord`](super::SheetRecord), this model has no
//! legacy website format to stay compatible with, so field names use plain
//! camelCase and the lenient JSON helpers are only applied where a hand-edited
//! file could plausibly carry `null` or numeric strings.

use super::{ExtraFields, FolderRecord, StoredRecord, new_guid};
use crate::json::json_model;
use chrono::{DateTime, Utc};
use std::collections::BTreeMap;
use std::fmt;

/// The three skill categories of the rulebook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkillCategory {
    Body,
    Mind,
    Spirit,
}

impl SkillCategory {
    pub const ALL: [Self; 3] = [Self::Body, Self::Mind, Self::Spirit];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Body => "Body",
            Self::Mind => "Mind",
            Self::Spirit => "Spirit",
        }
    }

    /// Skills belonging to this category, in sheet order.
    pub const fn skills(self) -> &'static [&'static str] {
        match self {
            Self::Body => &BODY_SKILLS,
            Self::Mind => &MIND_SKILLS,
            Self::Spirit => &SPIRIT_SKILLS,
        }
    }
}

/// Body skills, in sheet order.
pub const BODY_SKILLS: [&str; 6] = [
    "Acrobatics",
    "Athletics",
    "Combat",
    "Intimidate",
    "Stealth",
    "Survival",
];

/// Mind skills, in sheet order.
pub const MIND_SKILLS: [&str; 7] = [
    "General Edu",
    "Medicine Edu",
    "Occult Edu",
    "Pokémon Edu",
    "Technology Edu",
    "Guile",
    "Perception",
];

/// Spirit skills, in sheet order.
pub const SPIRIT_SKILLS: [&str; 4] = ["Charm", "Command", "Focus", "Intuition"];

/// Every skill in sheet order (Body, then Mind, then Spirit).
pub const ALL_SKILLS: [&str; 17] = [
    "Acrobatics",
    "Athletics",
    "Combat",
    "Intimidate",
    "Stealth",
    "Survival",
    "General Edu",
    "Medicine Edu",
    "Occult Edu",
    "Pokémon Edu",
    "Technology Edu",
    "Guile",
    "Perception",
    "Charm",
    "Command",
    "Focus",
    "Intuition",
];

/// Skill ranks as `(rank number, name, dice)`, per the rulebook. Ranks above
/// Master (Virtuoso and beyond) keep rolling one more die per rank.
pub const SKILL_RANKS: [(i32, &str, &str); 6] = [
    (1, "Pathetic", "1d6"),
    (2, "Untrained", "2d6"),
    (3, "Novice", "3d6"),
    (4, "Adept", "4d6"),
    (5, "Expert", "5d6"),
    (6, "Master", "6d6"),
];

/// Default rank for a skill that has not been raised or lowered.
pub const DEFAULT_SKILL_RANK: i32 = 2;

/// The six combat stats, in sheet order.
pub const COMBAT_STATS: [&str; 6] = ["HP", "Atk", "Def", "SpAtk", "SpDef", "Speed"];

/// Default value of a combat stat before points are assigned.
pub const DEFAULT_STAT_VALUE: i32 = 5;

/// Largest PokeDolls count accepted by the trainer editor.
pub const MAX_POKEDOLLS: i32 = 1_000_000_000;

/// Return the display name of a skill rank, clamped to the known range.
pub fn skill_rank_name(rank: i32) -> String {
    if rank > SKILL_RANKS.len() as i32 {
        return format!("Virtuoso +{}", rank - SKILL_RANKS.len() as i32);
    }
    SKILL_RANKS
        .iter()
        .find(|(number, _, _)| *number == rank)
        .map(|(_, name, _)| (*name).to_owned())
        .unwrap_or_else(|| "Untrained".to_owned())
}

/// Return the dice expression for a skill rank, e.g. `4d6`. Ranks above Master
/// roll one additional die per rank; ranks below 1 are clamped to a single die.
pub fn skill_rank_dice(rank: i32) -> String {
    let dice = rank.clamp(1, 64);
    format!("{dice}d6")
}

/// Return the category a skill belongs to, if it is a known skill.
pub fn skill_category(skill: &str) -> Option<SkillCategory> {
    SkillCategory::ALL
        .into_iter()
        .find(|category| category.skills().contains(&skill))
}

json_model! {
    /// A skill's rank and flat modifier, displayed as e.g. `4d6(+1)`.
    pub struct SkillValue {
        #[serde(rename = "rank", with = "crate::json::flexible::i32")]
        pub rank: i32 => "rank" = DEFAULT_SKILL_RANK,
        #[serde(rename = "modifier", with = "crate::json::flexible::i32")]
        pub modifier: i32 => "modifier" = 0
    }
}

impl SkillValue {
    pub fn new(rank: i32, modifier: i32) -> Self {
        Self { rank, modifier }
    }

    /// The rank's display name, e.g. `Adept`.
    pub fn rank_name(&self) -> String {
        skill_rank_name(self.rank)
    }

    /// The dice expression including the modifier, e.g. `4d6(+1)` or `2d6`.
    pub fn dice_text(&self) -> String {
        let dice = skill_rank_dice(self.rank);
        match self.modifier {
            modifier if modifier > 0 => format!("{dice}(+{modifier})"),
            modifier if modifier < 0 => format!("{dice}({modifier})"),
            _ => dice,
        }
    }
}

json_model! {
    /// A user-defined skill with the same initial and current rolls as the
    /// built-in skills. Keeping custom skills in their own list lets users
    /// rename them without rewriting keys in the built-in skill maps.
    pub struct CustomSkill {
        #[serde(rename = "name", deserialize_with = "crate::json::null_default")]
        pub name: String => "name" = String::new(),
        #[serde(rename = "initial")]
        pub initial: SkillValue => "initial" = SkillValue::default(),
        #[serde(rename = "current")]
        pub current: SkillValue => "current" = SkillValue::default()
    }
}

impl CustomSkill {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }
}

/// A fresh skill map holding every skill at the default rank.
pub fn default_skill_map() -> BTreeMap<String, SkillValue> {
    ALL_SKILLS
        .iter()
        .map(|skill| ((*skill).to_owned(), SkillValue::default()))
        .collect()
}

fn is_zero(value: &i32) -> bool {
    *value == 0
}

json_model! {
    /// One combat stat's current state: its base maximum, additive bonus,
    /// optional current override, and legacy free-form note. `None` for the
    /// current value means "at the effective maximum".
    pub struct TrainerStat {
        #[serde(rename = "max", with = "crate::json::flexible::i32")]
        pub max: i32 => "max" = DEFAULT_STAT_VALUE,
        #[serde(rename = "current", with = "crate::json::flexible::option_i32", skip_serializing_if = "Option::is_none")]
        pub current: Option<i32> => "current" = None,
        #[serde(rename = "bonus", with = "crate::json::flexible::i32", skip_serializing_if = "is_zero")]
        pub bonus: i32 => "bonus" = 0,
        #[serde(rename = "note", deserialize_with = "crate::json::null_default")]
        pub note: String => "note" = String::new()
    }
}

impl TrainerStat {
    /// Base maximum plus the editable bonus, clamped to a usable stat value.
    pub fn effective_max(&self) -> i32 {
        self.max.saturating_add(self.bonus).max(0)
    }

    /// The current value, defaulting to the effective maximum when not in play.
    pub fn current_or_max(&self) -> i32 {
        self.current.unwrap_or_else(|| self.effective_max())
    }
}

/// A fresh combat-stat map holding every stat at the default value.
pub fn default_stat_map() -> BTreeMap<String, TrainerStat> {
    COMBAT_STATS
        .iter()
        .map(|stat| ((*stat).to_owned(), TrainerStat::default()))
        .collect()
}

json_model! {
    /// One combat stat's character-creation value and its initial buff.
    pub struct InitialStat {
        #[serde(rename = "value", with = "crate::json::flexible::i32")]
        pub value: i32 => "value" = DEFAULT_STAT_VALUE,
        #[serde(rename = "buff", with = "crate::json::flexible::i32")]
        pub buff: i32 => "buff" = 0
    }
}

/// A fresh initial-stat map holding every stat at the default value.
pub fn default_initial_stat_map() -> BTreeMap<String, InitialStat> {
    COMBAT_STATS
        .iter()
        .map(|stat| ((*stat).to_owned(), InitialStat::default()))
        .collect()
}

json_model! {
    /// A named entry with a free-form buff or effect description. Used for
    /// edges, features, abilities, and class features.
    pub struct NamedBuff {
        #[serde(rename = "name", deserialize_with = "crate::json::null_default")]
        pub name: String => "name" = String::new(),
        #[serde(rename = "buff", deserialize_with = "crate::json::null_default")]
        pub buff: String => "buff" = String::new()
    }
}

impl NamedBuff {
    pub fn new(name: impl Into<String>, buff: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            buff: buff.into(),
        }
    }
}

json_model! {
    /// The six equipment slots of a trainer.
    pub struct TrainerEquipment {
        #[serde(rename = "head", deserialize_with = "crate::json::null_default")]
        pub head: String => "head" = String::new(),
        #[serde(rename = "body", deserialize_with = "crate::json::null_default")]
        pub body: String => "body" = String::new(),
        #[serde(rename = "mainHand", deserialize_with = "crate::json::null_default")]
        pub main_hand: String => "mainHand" = String::new(),
        #[serde(rename = "offHand", deserialize_with = "crate::json::null_default")]
        pub off_hand: String => "offHand" = String::new(),
        #[serde(rename = "feet", deserialize_with = "crate::json::null_default")]
        pub feet: String => "feet" = String::new(),
        #[serde(rename = "accessory", deserialize_with = "crate::json::null_default")]
        pub accessory: String => "accessory" = String::new()
    }
}

json_model! {
    /// One entry of the item list: a name, an effect description, and a count.
    pub struct TrainerItem {
        #[serde(rename = "name", deserialize_with = "crate::json::null_default")]
        pub name: String => "name" = String::new(),
        #[serde(rename = "effect", deserialize_with = "crate::json::null_default")]
        pub effect: String => "effect" = String::new(),
        #[serde(rename = "quantity", with = "crate::json::flexible::i32")]
        pub quantity: i32 => "quantity" = 1
    }
}

json_model! {
    /// A trainer class, its optional specialization, and the class features
    /// taken within it.
    pub struct TrainerClass {
        #[serde(rename = "name", deserialize_with = "crate::json::null_default")]
        pub name: String => "name" = String::new(),
        #[serde(rename = "specialization", deserialize_with = "crate::json::null_default", skip_serializing_if = "String::is_empty")]
        pub specialization: String => "specialization" = String::new(),
        #[serde(rename = "features", with = "crate::json::vec_ignore_null")]
        pub features: Vec<NamedBuff> => "features" = Vec::new()
    }
}

impl TrainerClass {
    /// Class name with its optional specialization, used by the viewer and
    /// Markdown export. Empty specializations leave legacy output unchanged.
    pub fn display_name(&self) -> String {
        match (self.name.is_empty(), self.specialization.is_empty()) {
            (true, true) => String::new(),
            (false, true) => self.name.clone(),
            (true, false) => self.specialization.clone(),
            (false, false) => format!("{} ({})", self.name, self.specialization),
        }
    }
}

json_model! {
    /// One row of the level progression log.
    pub struct ProgressionEntry {
        #[serde(rename = "level", with = "crate::json::flexible::i32")]
        pub level: i32 => "level" = 0,
        #[serde(rename = "edgeFeature", deserialize_with = "crate::json::null_default")]
        pub edge_feature: String => "edgeFeature" = String::new(),
        #[serde(rename = "statPoints", deserialize_with = "crate::json::null_default")]
        pub stat_points: String => "statPoints" = String::new()
    }
}

json_model! {
    /// A saved trainer (human character) sheet, stored as one JSON file.
    pub struct TrainerRecord {
        #[serde(rename = "id", deserialize_with = "crate::json::null_default")]
        pub id: String => "id" = new_guid(),
        #[serde(rename = "name", deserialize_with = "crate::json::null_default")]
        pub name: String => "name" = String::new(),
        #[serde(rename = "gender", deserialize_with = "crate::json::null_default")]
        pub gender: String => "gender" = String::new(),
        #[serde(rename = "age", with = "crate::json::flexible::i32")]
        pub age: i32 => "age" = 0,
        #[serde(rename = "height", deserialize_with = "crate::json::null_default")]
        pub height: String => "height" = String::new(),
        #[serde(rename = "weight", deserialize_with = "crate::json::null_default")]
        pub weight: String => "weight" = String::new(),
        #[serde(rename = "description", deserialize_with = "crate::json::null_default")]
        pub description: String => "description" = String::new(),
        #[serde(rename = "background", deserialize_with = "crate::json::null_default")]
        pub background: String => "background" = String::new(),
        #[serde(rename = "backgroundBuffs", deserialize_with = "crate::json::null_default")]
        pub background_buffs: String => "backgroundBuffs" = String::new(),
        #[serde(rename = "pokedolls", with = "crate::json::flexible::i32")]
        pub pokedolls: i32 => "pokedolls" = 0,
        #[serde(rename = "pokemonShinyRoll", with = "crate::json::flexible::i32")]
        pub pokemon_shiny_roll: i32 => "pokemonShinyRoll" = 0,
        #[serde(rename = "cardRolls", with = "crate::json::vec_ignore_null")]
        pub card_rolls: Vec<i32> => "cardRolls" = Vec::new(),
        #[serde(rename = "cardShinyRolls", with = "crate::json::vec_ignore_null")]
        pub card_shiny_rolls: Vec<i32> => "cardShinyRolls" = Vec::new(),
        #[serde(rename = "skillsInitial", deserialize_with = "crate::json::null_default")]
        pub skills_initial: BTreeMap<String, SkillValue> => "skillsInitial" = default_skill_map(),
        #[serde(rename = "skillsCurrent", deserialize_with = "crate::json::null_default")]
        pub skills_current: BTreeMap<String, SkillValue> => "skillsCurrent" = default_skill_map(),
        #[serde(rename = "customSkills", with = "crate::json::vec_ignore_null")]
        pub custom_skills: Vec<CustomSkill> => "customSkills" = Vec::new(),
        #[serde(rename = "level", with = "crate::json::flexible::f64")]
        pub level: f64 => "level" = 1.0,
        #[serde(rename = "experience", with = "crate::json::flexible::i32")]
        pub experience: i32 => "experience" = 0,
        #[serde(rename = "experienceMax", with = "crate::json::flexible::i32")]
        pub experience_max: i32 => "experienceMax" = 0,
        #[serde(rename = "injuries", with = "crate::json::flexible::i32")]
        pub injuries: i32 => "injuries" = 0,
        #[serde(rename = "currentTrainerHp", with = "crate::json::flexible::option_i32", skip_serializing_if = "Option::is_none")]
        pub current_trainer_hp: Option<i32> => "current_trainer_hp" = None,
        #[serde(rename = "injuriesIncludeDamage")]
        pub injuries_include_damage: bool => "injuries_include_damage" = false,
        #[serde(rename = "apMax", with = "crate::json::flexible::i32")]
        pub ap_max: i32 => "apMax" = 5,
        #[serde(rename = "apCurrent", with = "crate::json::flexible::option_i32", skip_serializing_if = "Option::is_none")]
        pub ap_current: Option<i32> => "apCurrent" = None,
        #[serde(rename = "stats", deserialize_with = "crate::json::null_default")]
        pub stats: BTreeMap<String, TrainerStat> => "stats" = default_stat_map(),
        #[serde(rename = "initialStats", deserialize_with = "crate::json::null_default")]
        pub initial_stats: BTreeMap<String, InitialStat> => "initialStats" = default_initial_stat_map(),
        #[serde(rename = "phyEvade", with = "crate::json::flexible::option_i32", skip_serializing_if = "Option::is_none")]
        pub phy_evade: Option<i32> => "phyEvade" = None,
        #[serde(rename = "specEvade", with = "crate::json::flexible::option_i32", skip_serializing_if = "Option::is_none")]
        pub spec_evade: Option<i32> => "specEvade" = None,
        #[serde(rename = "spdEvade", with = "crate::json::flexible::option_i32", skip_serializing_if = "Option::is_none")]
        pub spd_evade: Option<i32> => "spdEvade" = None,
        #[serde(rename = "overland", with = "crate::json::flexible::option_f64", skip_serializing_if = "Option::is_none")]
        pub overland: Option<f64> => "overland" = None,
        #[serde(rename = "swim", with = "crate::json::flexible::option_f64", skip_serializing_if = "Option::is_none")]
        pub swim: Option<f64> => "swim" = None,
        #[serde(rename = "power", with = "crate::json::flexible::option_i32", skip_serializing_if = "Option::is_none")]
        pub power: Option<i32> => "power" = None,
        #[serde(rename = "throwingRange", with = "crate::json::flexible::option_i32", skip_serializing_if = "Option::is_none")]
        pub throwing_range: Option<i32> => "throwingRange" = None,
        #[serde(rename = "jumpLong", with = "crate::json::flexible::option_f64", skip_serializing_if = "Option::is_none")]
        pub jump_long: Option<f64> => "jumpLong" = None,
        #[serde(rename = "jumpHigh", with = "crate::json::flexible::option_f64", skip_serializing_if = "Option::is_none")]
        pub jump_high: Option<f64> => "jumpHigh" = None,
        #[serde(rename = "equipment")]
        pub equipment: TrainerEquipment => "equipment" = TrainerEquipment::default(),
        #[serde(rename = "initialEdges", with = "crate::json::vec_ignore_null")]
        pub initial_edges: Vec<String> => "initialEdges" = Vec::new(),
        #[serde(rename = "initialFeatures", with = "crate::json::vec_ignore_null")]
        pub initial_features: Vec<String> => "initialFeatures" = Vec::new(),
        #[serde(rename = "finalEdges", with = "crate::json::vec_ignore_null")]
        pub final_edges: Vec<NamedBuff> => "finalEdges" = Vec::new(),
        #[serde(rename = "finalFeatures", with = "crate::json::vec_ignore_null")]
        pub final_features: Vec<NamedBuff> => "finalFeatures" = Vec::new(),
        #[serde(rename = "abilities", with = "crate::json::vec_ignore_null")]
        pub abilities: Vec<NamedBuff> => "abilities" = Vec::new(),
        #[serde(rename = "classes", with = "crate::json::vec_ignore_null")]
        pub classes: Vec<TrainerClass> => "classes" = Vec::new(),
        #[serde(rename = "items", with = "crate::json::vec_ignore_null")]
        pub items: Vec<TrainerItem> => "items" = Vec::new(),
        #[serde(rename = "progression", with = "crate::json::vec_ignore_null")]
        pub progression: Vec<ProgressionEntry> => "progression" = Vec::new(),
        #[serde(rename = "notes", deserialize_with = "crate::json::null_default")]
        pub notes: String => "notes" = String::new(),
        #[serde(rename = "folder", deserialize_with = "crate::json::null_default")]
        pub folder: String => "folder" = String::new(),
        #[serde(rename = "createdAt", with = "crate::json::datetime_offset")]
        pub created_at: DateTime<Utc> => "createdAt" = Utc::now(),
        #[serde(rename = "updatedAt", with = "crate::json::datetime_offset")]
        pub updated_at: DateTime<Utc> => "updatedAt" = Utc::now(),
        #[serde(flatten)]
        pub extra: ExtraFields => "" = BTreeMap::new()
    }
}

impl TrainerRecord {
    pub fn display_name(&self) -> String {
        let name = self.name.trim();
        if name.is_empty() {
            "Unnamed trainer".to_owned()
        } else {
            name.to_owned()
        }
    }

    /// Look up a skill's current value, defaulting to Untrained when missing.
    pub fn skill(&self, skill: &str) -> SkillValue {
        self.skills_current.get(skill).cloned().unwrap_or_default()
    }

    /// Look up a skill's initial (character-creation) value.
    pub fn initial_skill(&self, skill: &str) -> SkillValue {
        self.skills_initial.get(skill).cloned().unwrap_or_default()
    }

    /// Look up a combat stat's current state, defaulting when missing.
    pub fn stat(&self, stat: &str) -> TrainerStat {
        self.stats.get(stat).cloned().unwrap_or_default()
    }

    /// The current rank of a skill (used by the derived-stat rules).
    pub fn skill_rank(&self, skill: &str) -> i32 {
        self.skill(skill).rank
    }

    /// The effective maximum of a combat stat, including its editable bonus.
    pub fn stat_max(&self, stat: &str) -> i32 {
        self.stat(stat).effective_max()
    }

    /// Repair values that a hand-edited file could break: ensure every known
    /// skill and combat stat is present, clamp ranks and counts, and guarantee
    /// a usable id. Missing skills/stats are filled with their defaults so the
    /// editor and exporters can rely on the full set being present.
    pub fn normalize(&mut self) -> &mut Self {
        if self.id.trim().is_empty() {
            self.id = new_guid();
        }
        for skill in ALL_SKILLS {
            self.skills_initial.entry(skill.to_owned()).or_default();
            self.skills_current.entry(skill.to_owned()).or_default();
        }
        for values in [
            self.skills_initial.values_mut(),
            self.skills_current.values_mut(),
        ] {
            for value in values {
                value.rank = value.rank.clamp(1, 64);
            }
        }
        for skill in &mut self.custom_skills {
            skill.initial.rank = skill.initial.rank.clamp(1, 64);
            skill.current.rank = skill.current.rank.clamp(1, 64);
        }
        for stat in COMBAT_STATS {
            self.stats.entry(stat.to_owned()).or_default();
            self.initial_stats.entry(stat.to_owned()).or_default();
        }
        self.pokedolls = self.pokedolls.clamp(0, MAX_POKEDOLLS);
        self.injuries = self.injuries.max(0);
        self.ap_max = self.ap_max.max(0);
        self.level = if self.level.is_finite() {
            self.level.max(0.0)
        } else {
            1.0
        };
        for item in &mut self.items {
            item.quantity = item.quantity.max(0);
        }
        self.card_rolls.truncate(3);
        self.card_shiny_rolls.truncate(2);
        self
    }

    pub fn normalized(mut self) -> Self {
        self.normalize();
        self
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        crate::json::to_string_pretty(self)
    }

    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        let parsed: Option<Self> = crate::json::from_str_lenient(json)?;
        Ok(parsed.unwrap_or_default().normalized())
    }
}

impl fmt::Display for TrainerRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.display_name())
    }
}

impl StoredRecord for TrainerRecord {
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

impl FolderRecord for TrainerRecord {
    fn folder(&self) -> &str {
        &self.folder
    }

    fn set_folder(&mut self, folder: String) {
        self.folder = folder;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_ranks_map_to_names_and_dice() {
        assert_eq!(skill_rank_name(1), "Pathetic");
        assert_eq!(skill_rank_name(4), "Adept");
        assert_eq!(skill_rank_name(6), "Master");
        assert_eq!(skill_rank_dice(1), "1d6");
        assert_eq!(skill_rank_dice(4), "4d6");
        assert_eq!(skill_rank_dice(7), "7d6");
        assert_eq!(skill_rank_dice(0), "1d6");
    }

    #[test]
    fn skill_value_formats_dice_with_modifier() {
        assert_eq!(SkillValue::new(4, 0).dice_text(), "4d6");
        assert_eq!(SkillValue::new(4, 1).dice_text(), "4d6(+1)");
        assert_eq!(SkillValue::new(2, -1).dice_text(), "2d6(-1)");
        assert_eq!(SkillValue::new(3, 0).rank_name(), "Novice");
    }

    #[test]
    fn every_skill_has_a_category() {
        assert_eq!(ALL_SKILLS.len(), 17);
        for skill in ALL_SKILLS {
            assert!(skill_category(skill).is_some(), "no category for {skill}");
        }
        assert_eq!(skill_category("Acrobatics"), Some(SkillCategory::Body));
        assert_eq!(skill_category("Guile"), Some(SkillCategory::Mind));
        assert_eq!(skill_category("Focus"), Some(SkillCategory::Spirit));
        assert_eq!(skill_category("Not a skill"), None);
    }

    #[test]
    fn default_maps_cover_every_skill_and_stat() {
        let skills = default_skill_map();
        assert_eq!(skills.len(), 17);
        assert_eq!(skills["Athletics"].rank, DEFAULT_SKILL_RANK);
        let stats = default_stat_map();
        assert_eq!(stats.len(), 6);
        assert_eq!(stats["HP"].max, DEFAULT_STAT_VALUE);
        assert_eq!(default_initial_stat_map().len(), 6);
    }

    #[test]
    fn normalize_fills_missing_skills_and_stats() {
        let mut record = TrainerRecord {
            id: String::new(),
            skills_current: BTreeMap::new(),
            stats: BTreeMap::new(),
            ..TrainerRecord::default()
        };
        record.normalize();
        assert!(!record.id.is_empty());
        assert_eq!(record.skills_current.len(), 17);
        assert_eq!(record.skills_initial.len(), 17);
        assert_eq!(record.stats.len(), 6);
        assert_eq!(record.initial_stats.len(), 6);
    }

    #[test]
    fn json_round_trip_preserves_fields() {
        let mut record = TrainerRecord {
            name: "Liam Forgeacier".to_owned(),
            level: 14.2,
            ..TrainerRecord::default()
        };
        record
            .skills_current
            .insert("Athletics".to_owned(), SkillValue::new(3, 1));
        record.normalize();
        let json = record.to_json().expect("serialize");
        let parsed = TrainerRecord::from_json(&json).expect("parse");
        assert_eq!(parsed.name, "Liam Forgeacier");
        assert!((parsed.level - 14.2).abs() < f64::EPSILON);
        assert_eq!(parsed.skill("Athletics").dice_text(), "3d6(+1)");
        assert_eq!(parsed.skills_current.len(), 17);
    }

    #[test]
    fn from_json_tolerates_null_and_partial_maps() {
        let json = r#"{"name":"A","skillsCurrent":null,"stats":{"HP":{"max":11}}}"#;
        let record = TrainerRecord::from_json(json).expect("parse");
        assert_eq!(record.name, "A");
        assert_eq!(record.skills_current.len(), 17, "null map is normalized");
        assert_eq!(record.stat("HP").max, 11);
        assert_eq!(record.stat("Atk").max, DEFAULT_STAT_VALUE);
    }

    #[test]
    fn custom_skills_round_trip_and_have_clamped_ranks() {
        let mut record = TrainerRecord {
            custom_skills: vec![CustomSkill {
                name: "Lockpicking".to_owned(),
                initial: SkillValue::new(0, 0),
                current: SkillValue::new(99, 2),
            }],
            ..TrainerRecord::default()
        };
        record.normalize();
        assert_eq!(record.custom_skills[0].initial.rank, 1);
        assert_eq!(record.custom_skills[0].current.rank, 64);

        let parsed = TrainerRecord::from_json(&record.to_json().expect("serialize"))
            .expect("parse custom skills");
        assert_eq!(parsed.custom_skills.len(), 1);
        assert_eq!(parsed.custom_skills[0].name, "Lockpicking");
        assert_eq!(parsed.custom_skills[0].current.dice_text(), "64d6(+2)");
    }

    #[test]
    fn missing_custom_skills_default_to_an_empty_list() {
        let record = TrainerRecord::from_json(r#"{"name":"A","customSkills":null}"#)
            .expect("parse without custom skills");
        assert!(record.custom_skills.is_empty());
    }
}
