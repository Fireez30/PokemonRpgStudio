//! Character-sheet rules ported from the website's Pokémon generator.

use crate::models::{LearnsetMove, MoveData, PokemonSpecies, SheetState, Stat};
use rand::Rng;
use std::collections::BTreeMap;

pub const MAX_LEVEL: i32 = 150;
pub const MAX_EXPERIENCE: i32 = 100;
pub const MIN_LOYALTY: i32 = 1;
pub const MAX_LOYALTY: i32 = 10;
pub const FIRST_TABLE_MOVES: usize = 6;
pub const MIN_SHEET_ROWS: usize = 9;
pub const NATURE_ROLLS: i32 = 3;
pub const ADVANCED_ABILITY_LEVEL: f64 = 20.0;
pub const HIGH_ABILITY_LEVEL: f64 = 40.0;
pub const CUSTOM_ABILITY_LEVEL: f64 = 10.0;
pub const MAX_DB_BUFF: i32 = 20;
pub const MAX_COMBAT_STAGES: i32 = 6;
pub const CRITICAL_ACCURACY: i32 = 20;
pub const DEFAULT_STATUS: &str = "Unused";

pub const RARITIES: &[&str] = &["Normal", "Shiny", "Platine"];
pub const CARDS: &[&str] = &["None", "Normal", "Shiny", "Platine"];
pub const GENDERS: &[&str] = &["Genderless", "Male", "Female"];
pub const STATUSES: &[&str] = &[
    "Unavailable",
    "To delete",
    "Unused",
    "Reserve",
    "Secondary",
    "Main",
];
pub const STAT_NAMES: &[&str] = &["HP", "ATK", "DEF", "SPATK", "SPDEF", "SPD"];
pub const ALL_TYPES: &[&str] = &[
    "Normal", "Fire", "Water", "Electric", "Grass", "Ice", "Fighting", "Poison", "Ground",
    "Flying", "Psychic", "Bug", "Rock", "Ghost", "Dragon", "Dark", "Steel", "Fairy", "Sound",
    "Light",
];

pub const DAMAGE_BASE_ROLLS: &[(i32, &str)] = &[
    (1, "1d6+1"),
    (2, "1d6+3"),
    (3, "1d6+5"),
    (4, "1d8+6"),
    (5, "1d8+8"),
    (6, "2d6+8"),
    (7, "2d6+10"),
    (8, "2d8+10"),
    (9, "2d10+10"),
    (10, "3d8+10"),
    (11, "3d10+10"),
    (12, "3d12+10"),
    (13, "4d10+10"),
    (14, "4d10+15"),
    (15, "4d10+20"),
    (16, "5d10+20"),
    (17, "5d12+25"),
    (18, "6d12+25"),
    (19, "6d12+30"),
    (20, "6d12+35"),
    (21, "6d12+40"),
    (22, "6d12+45"),
    (23, "6d12+50"),
    (24, "6d12+55"),
    (25, "6d12+60"),
    (26, "7d12+65"),
    (27, "8d12+70"),
    (28, "8d12+80"),
];

pub const ROLL_TO_DAMAGE_BASE: &[(&str, i32)] = &[
    ("1d6+1", 1),
    ("1d6+3", 2),
    ("1d6+5", 3),
    ("1d8+6", 4),
    ("1d8+8", 5),
    ("2d6+8", 6),
    ("2d6+10", 7),
    ("2d8+10", 8),
    ("2d10+10", 9),
    ("3d8+10", 10),
    ("3d10+10", 11),
    ("3d12+10", 12),
    ("4d10+10", 13),
    ("4d10+15", 14),
    ("4d10+20", 15),
    ("5d10+20", 16),
    ("6d12+25", 18),
    ("6d12+35", 20),
    ("6d12+60", 25),
];

const NATURE_MATRIX: &[(&str, &[(&str, &str)])] = &[
    (
        "HP",
        &[
            ("ATK", "Cuddly"),
            ("DEF", "Distracted"),
            ("SPATK", "Proud"),
            ("SPDEF", "Decisive"),
            ("SPD", "Patient"),
            ("HP", "Neutral"),
        ],
    ),
    (
        "ATK",
        &[
            ("HP", "Desperate"),
            ("DEF", "Lonely"),
            ("SPATK", "Adamant"),
            ("SPDEF", "Naughty"),
            ("SPD", "Brave"),
            ("ATK", "Neutral"),
        ],
    ),
    (
        "DEF",
        &[
            ("HP", "Stark"),
            ("ATK", "Bold"),
            ("SPATK", "Impish"),
            ("SPDEF", "Lax"),
            ("SPD", "Relaxed"),
            ("DEF", "Neutral"),
        ],
    ),
    (
        "SPATK",
        &[
            ("HP", "Curious"),
            ("ATK", "Modest"),
            ("DEF", "Mild"),
            ("SPDEF", "Rash"),
            ("SPD", "Quiet"),
            ("SPATK", "Neutral"),
        ],
    ),
    (
        "SPDEF",
        &[
            ("HP", "Dreamy"),
            ("ATK", "Calm"),
            ("DEF", "Gentle"),
            ("SPATK", "Careful"),
            ("SPD", "Sassy"),
            ("SPDEF", "Neutral"),
        ],
    ),
    (
        "SPD",
        &[
            ("HP", "Skittish"),
            ("ATK", "Timid"),
            ("DEF", "Hasty"),
            ("SPATK", "Jolly"),
            ("SPDEF", "Naive"),
            ("SPD", "Neutral"),
        ],
    ),
];

fn eq_ignore_case(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn empty_stat_map() -> BTreeMap<String, i32> {
    STAT_NAMES
        .iter()
        .map(|name| ((*name).to_owned(), 0))
        .collect()
}

pub struct SheetRules;

impl SheetRules {
    pub const MAX_LEVEL: i32 = MAX_LEVEL;
    pub const MAX_EXPERIENCE: i32 = MAX_EXPERIENCE;
    pub const MIN_LOYALTY: i32 = MIN_LOYALTY;
    pub const MAX_LOYALTY: i32 = MAX_LOYALTY;
    pub const FIRST_TABLE_MOVES: usize = FIRST_TABLE_MOVES;
    pub const MIN_SHEET_ROWS: usize = MIN_SHEET_ROWS;
    pub const NATURE_ROLLS: i32 = NATURE_ROLLS;
    pub const ADVANCED_ABILITY_LEVEL: f64 = ADVANCED_ABILITY_LEVEL;
    pub const HIGH_ABILITY_LEVEL: f64 = HIGH_ABILITY_LEVEL;
    pub const CUSTOM_ABILITY_LEVEL: f64 = CUSTOM_ABILITY_LEVEL;
    pub const MAX_DB_BUFF: i32 = MAX_DB_BUFF;
    pub const MAX_COMBAT_STAGES: i32 = MAX_COMBAT_STAGES;
    pub const CRITICAL_ACCURACY: i32 = CRITICAL_ACCURACY;
    pub const DEFAULT_STATUS: &'static str = DEFAULT_STATUS;
    pub const RARITIES: &'static [&'static str] = RARITIES;
    pub const CARDS: &'static [&'static str] = CARDS;
    pub const GENDERS: &'static [&'static str] = GENDERS;
    pub const STATUSES: &'static [&'static str] = STATUSES;
    pub const STAT_NAMES: &'static [&'static str] = STAT_NAMES;
    pub const ALL_TYPES: &'static [&'static str] = ALL_TYPES;
    pub const ALL_STATS: [Stat; 6] = Stat::ALL;
    pub const DAMAGE_BASE_ROLLS: &'static [(i32, &'static str)] = DAMAGE_BASE_ROLLS;
    pub const ROLL_TO_DAMAGE_BASE: &'static [(&'static str, i32)] = ROLL_TO_DAMAGE_BASE;

    pub fn damage_base_to_roll(damage_base: i32) -> Option<&'static str> {
        DAMAGE_BASE_ROLLS
            .iter()
            .find_map(|(base, roll)| (*base == damage_base).then_some(*roll))
    }

    pub fn roll_to_damage_base(roll: &str) -> Option<i32> {
        ROLL_TO_DAMAGE_BASE
            .iter()
            .find_map(|(candidate, base)| (*candidate == roll).then_some(*base))
    }

    pub fn nature_name(buffed: &str, lowered: &str) -> String {
        let name = NATURE_MATRIX.iter().find_map(|(row_buffed, row)| {
            if *row_buffed != buffed {
                return None;
            }
            row.iter()
                .find_map(|(row_lowered, name)| (*row_lowered == lowered).then_some(*name))
        });
        match name {
            Some(name) => format!("{name} (+{buffed}/-{lowered})"),
            None => String::new(),
        }
    }

    /// Neutral natures are intentionally ambiguous and return None.
    pub fn try_nature_stats(name: &str) -> Option<(&'static str, &'static str)> {
        let name = name.trim();
        for (buffed, row) in NATURE_MATRIX {
            for (lowered, candidate) in *row {
                if buffed != lowered && eq_ignore_case(candidate, name) {
                    return Some((buffed, lowered));
                }
            }
        }
        None
    }

    pub fn normalize_stat_key(text: &str) -> Option<&'static str> {
        let key: String = text
            .chars()
            .filter(|character| character.is_alphabetic())
            .flat_map(char::to_uppercase)
            .collect();
        match key.as_str() {
            "HP" | "PV" => Some("HP"),
            "ATK" | "ATTACK" => Some("ATK"),
            "DEF" | "DEFENSE" | "DEFENCE" => Some("DEF"),
            "SPATK" | "SPA" | "SPATTACK" | "SPECIALATTACK" => Some("SPATK"),
            "SPDEF" | "SPDEFENSE" | "SPDEFENCE" | "SPECIALDEFENSE" => Some("SPDEF"),
            "SPD" | "SPE" | "SPEED" | "VIT" => Some("SPD"),
            _ => None,
        }
    }

    pub fn tier_symbol(value: Option<&str>) -> &'static str {
        match value {
            Some("Normal") => "●",
            Some("Shiny") => "✦",
            Some("Platine") => "◆",
            Some("None") => "–",
            _ => "",
        }
    }

    pub fn gender_symbol(value: Option<&str>) -> &'static str {
        match value {
            Some("Male") => "♂",
            Some("Female") => "♀",
            Some("Genderless") => "⚲",
            _ => "",
        }
    }

    pub fn whole_level(level: f64) -> i32 {
        (level.max(0.0) + 1e-9).floor() as i32
    }

    pub fn format_level(level: f64) -> String {
        if level.is_nan() {
            return "NaN".to_owned();
        }
        if level == f64::INFINITY {
            return "Infinity".to_owned();
        }
        if level == f64::NEG_INFINITY {
            return "-Infinity".to_owned();
        }
        let rounded = (level * 100.0).round_ties_even() / 100.0;
        let mut text = format!("{rounded:.2}");
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
        if text == "-0" {
            text = "0".to_owned();
        }
        text
    }

    pub fn available_points(level: f64, points_by_stat: &BTreeMap<String, i32>) -> i32 {
        let spent = points_by_stat
            .values()
            .fold(0_i32, |sum, value| sum.wrapping_add(*value));
        9_i32
            .wrapping_add(Self::whole_level(level))
            .wrapping_sub(spent)
    }

    pub fn hit_points(level: f64, final_hp: i32) -> i32 {
        Self::whole_level(level)
            .wrapping_add(3_i32.wrapping_mul(final_hp))
            .wrapping_add(10)
    }

    pub fn tutor_points(level: f64) -> i32 {
        Self::whole_level(level) / 5
    }

    pub fn tutor_points_with_adjustment(level: f64, adjustment: i32) -> i32 {
        Self::tutor_points(level).wrapping_add(adjustment).max(0)
    }

    pub fn evade(stat: i32) -> i32 {
        (stat as f64 / 10.0).floor() as i32
    }

    pub fn combat_stage_bonus(stat: i32, stages: i32) -> i32 {
        let stages = stages.clamp(-Self::MAX_COMBAT_STAGES, Self::MAX_COMBAT_STAGES);
        (stat.wrapping_mul(stages) as f64 / 5.0).round() as i32
    }

    fn card_bonus(card: &str) -> i32 {
        match card {
            "Normal" => 1,
            "Shiny" => 2,
            "Platine" => 3,
            _ => 0,
        }
    }

    fn rarity_bonus(rarity: &str) -> i32 {
        match rarity {
            "Shiny" => 2,
            "Platine" => 4,
            _ => 0,
        }
    }

    pub fn compute_stats_buff(
        card: &str,
        rarity: &str,
        buffed_stat: &str,
        lowered_stat: &str,
    ) -> BTreeMap<String, i32> {
        Self::compute_stats_buff_with_nature_bonus(card, rarity, buffed_stat, lowered_stat, 2)
    }

    pub fn compute_stats_buff_with_nature_bonus(
        card: &str,
        rarity: &str,
        buffed_stat: &str,
        lowered_stat: &str,
        mut nature_bonus: i32,
    ) -> BTreeMap<String, i32> {
        let to_add = Self::card_bonus(card).wrapping_add(Self::rarity_bonus(rarity));
        let mut buffs: BTreeMap<String, i32> = STAT_NAMES
            .iter()
            .map(|name| ((*name).to_owned(), to_add))
            .collect();
        if let Some(value) = buffs.get_mut(lowered_stat) {
            *value = value.wrapping_sub(nature_bonus);
        }
        if lowered_stat != buffed_stat {
            match card {
                "Normal" => nature_bonus = nature_bonus.wrapping_add(2),
                "Shiny" => nature_bonus = nature_bonus.wrapping_add(3),
                "Platine" => nature_bonus = 4,
                _ => {}
            }
        }
        if let Some(value) = buffs.get_mut(buffed_stat) {
            *value = value.wrapping_add(nature_bonus);
        }
        buffs
    }

    pub fn compute_final_stats(
        species: &PokemonSpecies,
        card: &str,
        rarity: &str,
        buffed_stat: &str,
        lowered_stat: &str,
        points_by_stat: &BTreeMap<String, i32>,
    ) -> BTreeMap<String, i32> {
        let buffs = Self::compute_stats_buff(card, rarity, buffed_stat, lowered_stat);
        Stat::ALL
            .iter()
            .map(|stat| {
                let name = stat.as_str();
                let value = species
                    .base_stat(*stat)
                    .wrapping_add(buffs.get(name).copied().unwrap_or(0))
                    .wrapping_add(points_by_stat.get(name).copied().unwrap_or(0));
                (name.to_owned(), value.max(0))
            })
            .collect()
    }

    /// Distribute points proportionally, then assign the remainder using the
    /// same weights and the website's cumulative 0..100 thresholds.
    pub fn compute_points_automatically<R: Rng + ?Sized>(
        species: &PokemonSpecies,
        available_points: i32,
        rng: &mut R,
    ) -> BTreeMap<String, i32> {
        let mut result = empty_stat_map();
        if available_points <= 0 {
            return result;
        }
        let base_stats = Stat::ALL.map(|stat| species.base_stat(stat));
        let sum = base_stats
            .iter()
            .fold(0_i32, |sum, value| sum.wrapping_add(*value));
        if sum <= 0 {
            for _ in 0..available_points {
                let index = rng.gen_range(0..STAT_NAMES.len());
                *result.get_mut(STAT_NAMES[index]).expect("stat key") += 1;
            }
            return result;
        }

        let sum = sum as f64;
        let weights = base_stats.map(|base| base as f64 / sum);
        let mut to_give = available_points;
        for index in 0..5 {
            let points = (available_points as f64 * weights[index]).round() as i32;
            let points = points.max(0).min(to_give).max(0);
            *result.get_mut(STAT_NAMES[index]).expect("stat key") = points;
            to_give = to_give.wrapping_sub(points);
        }
        let speed = ((available_points as f64 * weights[5]).round() as i32)
            .max(0)
            .min(to_give)
            .max(0);
        *result.get_mut(STAT_NAMES[5]).expect("stat key") = speed;
        to_give = to_give.wrapping_sub(speed);

        let mut thresholds = [0_i32; 6];
        let mut accumulator = 0_i32;
        for index in 0..6 {
            accumulator = accumulator.wrapping_add((weights[index] * 100.0).round() as i32);
            thresholds[index] = if index == 5 {
                accumulator.min(100)
            } else {
                accumulator
            };
        }

        let mut guard = 0;
        while to_give > 0 {
            let roll = rng.gen_range(0..100);
            let mut index = thresholds.iter().position(|threshold| roll < *threshold);
            if index.is_none() {
                guard += 1;
                if guard > 10_000 {
                    let maximum = weights.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    index = weights.iter().position(|weight| {
                        *weight == maximum || (weight.is_nan() && maximum.is_nan())
                    });
                } else {
                    continue;
                }
            }
            let index = index.unwrap_or(0);
            *result.get_mut(STAT_NAMES[index]).expect("stat key") += 1;
            to_give = to_give.wrapping_sub(1);
        }
        result
    }

    pub fn roll_nature<R: Rng + ?Sized>(rng: &mut R) -> (&'static str, &'static str) {
        (
            STAT_NAMES[rng.gen_range(0..6)],
            STAT_NAMES[rng.gen_range(0..6)],
        )
    }

    pub fn roll_gender<R: Rng + ?Sized>(species: &PokemonSpecies, rng: &mut R) -> &'static str {
        if species.is_genderless() {
            return "Genderless";
        }
        let male = species.gender_ratio_m.unwrap_or(50.0);
        if (rng.gen_range(0..100) as f64) < male {
            "Male"
        } else {
            "Female"
        }
    }

    pub fn has_stab(species: &PokemonSpecies, move_data: &MoveData) -> bool {
        move_data.types.iter().any(|move_type| {
            species
                .pokemon_types
                .iter()
                .any(|pokemon_type| eq_ignore_case(pokemon_type.trim(), move_type.trim()))
        })
    }

    pub fn is_status_move(move_data: &MoveData) -> bool {
        eq_ignore_case(
            move_data.move_class.as_deref().unwrap_or("").trim(),
            "status",
        )
    }

    pub fn can_have_db_buff(move_data: &MoveData) -> bool {
        !Self::is_status_move(move_data)
    }

    pub fn updated_roll(
        species: &PokemonSpecies,
        db_buff_by_move: &BTreeMap<String, i32>,
        move_data: &MoveData,
    ) -> String {
        let roll = move_data.roll.clone().unwrap_or_default();
        if move_data.damage_base <= 0 && roll.is_empty() {
            return roll;
        }
        let mut bonus = if Self::can_have_db_buff(move_data) {
            db_buff_by_move.get(&move_data.name).copied().unwrap_or(0)
        } else {
            0
        };
        let move_db = if move_data.damage_base > 0 {
            move_data.damage_base
        } else {
            let base_roll = roll.split('/').next().unwrap_or("").trim();
            let Some(base) = Self::roll_to_damage_base(base_roll) else {
                return roll;
            };
            base
        };
        if Self::has_stab(species, move_data) {
            bonus = bonus.wrapping_add(2);
        }
        let final_db = move_db.wrapping_add(bonus).clamp(1, 28);
        let final_roll = Self::damage_base_to_roll(final_db).unwrap_or("");
        final_roll.split('/').next().unwrap_or("").to_owned()
    }

    pub fn resolve_move<'a, F>(
        name: &str,
        species: Option<&PokemonSpecies>,
        mut find_move: F,
    ) -> MoveData
    where
        F: FnMut(&str) -> Option<&'a MoveData>,
    {
        if let Some(found) = find_move(name) {
            return found.clone();
        }
        let mut placeholder = MoveData::placeholder(name.trim());
        let learnset = species.and_then(|species| {
            species
                .moves
                .iter()
                .chain(species.tm_moves.iter())
                .chain(species.tutor_moves.iter())
                .chain(species.egg_moves.iter())
                .chain(species.evo_moves.iter().flat_map(|moves| moves.iter()))
                .find(|learnset| eq_ignore_case(learnset.name.trim(), name.trim()))
        });
        if let Some(learnset) = learnset {
            placeholder.types = learnset
                .all_types()
                .into_iter()
                .map(|value| value.trim().to_owned())
                .collect();
        }
        placeholder
    }

    pub fn pick_moves<'a, F>(
        state: &SheetState,
        species: &PokemonSpecies,
        mut find_move: F,
    ) -> Vec<MoveData>
    where
        F: FnMut(&str) -> Option<&'a MoveData>,
    {
        let mut names: Vec<String> = Vec::new();
        for name in state
            .chosen_moves
            .iter()
            .chain(state.locked_egg_moves.iter())
            .chain(state.locked_tm_moves.iter())
            .chain(state.locked_tutor_moves.iter())
        {
            if !names.iter().any(|existing| eq_ignore_case(existing, name)) {
                names.push(name.clone());
            }
        }
        let mut output: Vec<MoveData> = names
            .iter()
            .map(|name| Self::resolve_move(name, Some(species), &mut find_move))
            .collect();
        for move_data in &mut output {
            move_data.roll = Some(Self::updated_roll(
                species,
                &state.db_buff_by_move,
                move_data,
            ));
        }
        output
    }

    pub fn damage_stat(move_data: &MoveData) -> Option<&'static str> {
        match move_data.move_class.as_deref().unwrap_or("").trim() {
            value if eq_ignore_case(value, "physical") => Some("ATK"),
            value if eq_ignore_case(value, "special") => Some("SPATK"),
            _ => None,
        }
    }

    pub fn format_class(move_class: Option<&str>) -> &str {
        let value = move_class.unwrap_or("");
        let trimmed = value.trim();
        if eq_ignore_case(trimmed, "physical") {
            "Phys"
        } else if eq_ignore_case(trimmed, "special") {
            "Spec"
        } else if eq_ignore_case(trimmed, "status") {
            "Status"
        } else {
            value
        }
    }

    pub fn total_locked_moves(state: &SheetState) -> usize {
        state.locked_egg_moves.len() + state.locked_tm_moves.len() + state.locked_tutor_moves.len()
    }

    pub fn apply_level_constraints(state: &mut SheetState) {
        if state.level < HIGH_ABILITY_LEVEL {
            state.high_abilities.clear();
        }
        if state.level < ADVANCED_ABILITY_LEVEL {
            state.advanced_abilities.clear();
        }
    }

    pub fn available_level_up_moves(species: &PokemonSpecies, level: f64) -> Vec<LearnsetMove> {
        if level <= 0.0 {
            return Vec::new();
        }
        let mut moves: Vec<LearnsetMove> = species
            .moves
            .iter()
            .filter(|move_data| move_data.level as f64 <= level)
            .cloned()
            .collect();
        moves.sort_by_key(|move_data| move_data.level);
        moves
    }

    /// The original completeness check intentionally does not require a chosen
    /// Pokémon; `missing_requirements` reports that separately.
    pub fn is_complete(state: &SheetState) -> bool {
        state.level > 0.0
            && !state.rarity.is_empty()
            && !state.card.is_empty()
            && !state.gender.is_empty()
            && !state.buffed_stat.is_empty()
            && !state.lowered_stat.is_empty()
            && Self::available_points(state.level, &state.points_by_stat) <= 0
    }

    pub fn missing_requirements(state: &SheetState) -> Vec<String> {
        let mut missing = Vec::new();
        if state.chosen_pokemon.is_empty() {
            missing.push("Pick a Pokémon".to_owned());
        }
        if state.level <= 0.0 {
            missing.push("Set a level".to_owned());
        }
        if state.rarity.is_empty() {
            missing.push("Pick a rarity".to_owned());
        }
        if state.card.is_empty() {
            missing.push("Pick a card".to_owned());
        }
        if state.gender.is_empty() {
            missing.push("Pick or roll a gender".to_owned());
        }
        if state.buffed_stat.is_empty() || state.lowered_stat.is_empty() {
            missing.push("Pick or roll a nature".to_owned());
        }
        let available = Self::available_points(state.level, &state.points_by_stat);
        if available > 0 {
            missing.push(format!("Spend {available} level-up point(s)"));
        }
        missing
    }

    pub fn new_sheet(species: &PokemonSpecies) -> SheetState {
        SheetState {
            chosen_pokemon: species.name.clone(),
            level: 1.0,
            rarity: "Normal".to_owned(),
            card: "None".to_owned(),
            gender: if species.is_genderless() {
                "Genderless".to_owned()
            } else {
                String::new()
            },
            remaining_rolls: NATURE_ROLLS,
            ..SheetState::default()
        }
    }
}
