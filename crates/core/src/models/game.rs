//! Species, move, ability, and learnset models from `pokemon.json` and
//! `moves.json`.

use super::ExtraFields;
use crate::json::json_model;
use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::OnceLock;

json_model! {
    /// Reference to an ability inside a species entry.
    pub struct AbilityRef {
        #[serde(rename = "name", deserialize_with = "crate::json::null_default")]
        pub name: String => "name" = String::new(),
        #[serde(rename = "effect", deserialize_with = "crate::json::null_default")]
        pub effect: Option<String> => "effect" = Some(String::new()),
        #[serde(rename = "id", with = "crate::json::flexible::i32")]
        pub id: i32 => "id" = -1
    }
}

impl AbilityRef {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }
}

impl fmt::Display for AbilityRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.name)
    }
}

impl From<&str> for AbilityRef {
    fn from(name: &str) -> Self {
        Self::new(name)
    }
}

json_model! {
    /// A move entry inside a species learnset.
    pub struct LearnsetMove {
        #[serde(rename = "name", deserialize_with = "crate::json::null_default")]
        pub name: String => "name" = String::new(),
        #[serde(rename = "level", with = "crate::json::flexible::i32")]
        pub level: i32 => "level" = -1,
        #[serde(rename = "types", with = "crate::json::flexible::option_string_or_list", skip_serializing_if = "Option::is_none")]
        pub types: Option<Vec<String>> => "types" = None,
        #[serde(rename = "type", deserialize_with = "crate::json::null_default", skip_serializing_if = "Option::is_none")]
        pub r#type: Option<String> => "type" = None
    }
}

impl LearnsetMove {
    /// Types from the plural field when non-empty, otherwise the legacy
    /// singular `type` field.
    pub fn all_types(&self) -> Vec<&str> {
        if let Some(types) = &self.types
            && !types.is_empty()
        {
            return types.iter().map(String::as_str).collect();
        }
        match &self.r#type {
            Some(value) if !value.trim().is_empty() => vec![value],
            _ => Vec::new(),
        }
    }
}

impl fmt::Display for LearnsetMove {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.name)
    }
}

json_model! {
    pub struct NameValue {
        #[serde(rename = "name", deserialize_with = "crate::json::null_default")]
        pub name: String => "name" = String::new(),
        #[serde(rename = "value", with = "crate::json::flexible::any_to_string")]
        pub value: Option<String> => "value" = Some(String::new())
    }
}

json_model! {
    pub struct SkillEntry {
        #[serde(rename = "name", deserialize_with = "crate::json::null_default")]
        pub name: String => "name" = String::new(),
        #[serde(rename = "roll", with = "crate::json::flexible::any_to_string")]
        pub roll: Option<String> => "roll" = Some(String::new())
    }
}

json_model! {
    /// A Pokémon species as described in `pokemon.json`.
    pub struct PokemonSpecies {
        #[serde(rename = "name", deserialize_with = "crate::json::null_default")]
        pub name: String => "name" = String::new(),
        #[serde(rename = "stat_hp", with = "crate::json::flexible::i32")]
        pub stat_hp: i32 => "stat_hp" = 0,
        #[serde(rename = "stat_atk", with = "crate::json::flexible::i32")]
        pub stat_atk: i32 => "stat_atk" = 0,
        #[serde(rename = "stat_def", with = "crate::json::flexible::i32")]
        pub stat_def: i32 => "stat_def" = 0,
        #[serde(rename = "stat_sp_atk", with = "crate::json::flexible::i32")]
        pub stat_sp_atk: i32 => "stat_sp_atk" = 0,
        #[serde(rename = "stat_sp_def", with = "crate::json::flexible::i32")]
        pub stat_sp_def: i32 => "stat_sp_def" = 0,
        #[serde(rename = "stat_spd", with = "crate::json::flexible::i32")]
        pub stat_spd: i32 => "stat_spd" = 0,
        #[serde(rename = "pokemon_types", with = "crate::json::flexible::string_or_list")]
        pub pokemon_types: Vec<String> => "pokemon_types" = Vec::new(),
        #[serde(rename = "base_abilities", with = "crate::json::vec_ignore_null")]
        pub base_abilities: Vec<AbilityRef> => "base_abilities" = Vec::new(),
        #[serde(rename = "advanced_abilities", with = "crate::json::vec_ignore_null")]
        pub advanced_abilities: Vec<AbilityRef> => "advanced_abilities" = Vec::new(),
        #[serde(rename = "high_abilities", with = "crate::json::vec_ignore_null")]
        pub high_abilities: Vec<AbilityRef> => "high_abilities" = Vec::new(),
        #[serde(rename = "custom_abilities", deserialize_with = "crate::json::null_default")]
        pub custom_abilities: Option<BTreeMap<String, AbilityRef>> => "custom_abilities" = None,
        #[serde(rename = "evolutions", with = "crate::json::flexible::string_or_list")]
        pub evolutions: Vec<String> => "evolutions" = Vec::new(),
        #[serde(rename = "height", deserialize_with = "crate::json::null_default")]
        pub height: Option<String> => "height" = Some(String::new()),
        #[serde(rename = "weight", deserialize_with = "crate::json::null_default")]
        pub weight: Option<String> => "weight" = Some(String::new()),
        #[serde(rename = "gender_ratio_m", with = "crate::json::flexible::option_f64")]
        pub gender_ratio_m: Option<f64> => "gender_ratio_m" = None,
        #[serde(rename = "gender_ratio_f", with = "crate::json::flexible::option_f64")]
        pub gender_ratio_f: Option<f64> => "gender_ratio_f" = None,
        #[serde(rename = "egg_group", deserialize_with = "crate::json::null_default")]
        pub egg_group: Option<String> => "egg_group" = Some(String::new()),
        #[serde(rename = "average_hatch_rate", with = "crate::json::flexible::any_to_string")]
        pub average_hatch_rate: Option<String> => "average_hatch_rate" = Some(String::new()),
        #[serde(rename = "diet", deserialize_with = "crate::json::null_default")]
        pub diet: Option<String> => "diet" = Some(String::new()),
        #[serde(rename = "habitat", deserialize_with = "crate::json::null_default")]
        pub habitat: Option<String> => "habitat" = Some(String::new()),
        #[serde(rename = "capabilities", with = "crate::json::vec_ignore_null")]
        pub capabilities: Vec<NameValue> => "capabilities" = Vec::new(),
        #[serde(rename = "skills", with = "crate::json::vec_ignore_null")]
        pub skills: Vec<SkillEntry> => "skills" = Vec::new(),
        #[serde(rename = "evo_moves", deserialize_with = "crate::json::null_default")]
        pub evo_moves: Option<Vec<LearnsetMove>> => "evo_moves" = None,
        #[serde(rename = "moves", with = "crate::json::vec_ignore_null")]
        pub moves: Vec<LearnsetMove> => "moves" = Vec::new(),
        #[serde(rename = "tm_moves", with = "crate::json::vec_ignore_null")]
        pub tm_moves: Vec<LearnsetMove> => "tm_moves" = Vec::new(),
        #[serde(rename = "tutor_moves", with = "crate::json::vec_ignore_null")]
        pub tutor_moves: Vec<LearnsetMove> => "tutor_moves" = Vec::new(),
        #[serde(rename = "egg_moves", with = "crate::json::vec_ignore_null")]
        pub egg_moves: Vec<LearnsetMove> => "egg_moves" = Vec::new(),
        #[serde(rename = "mega_evolution", deserialize_with = "crate::json::null_default")]
        pub mega_evolution: Option<serde_json::Map<String, Value>> => "mega_evolution" = None,
        #[serde(flatten)]
        pub extra: ExtraFields => "" = BTreeMap::new()
    }
}

impl PokemonSpecies {
    pub fn is_genderless(&self) -> bool {
        self.gender_ratio_m
            .is_some_and(|ratio| (ratio - -1.0).abs() < 0.0001)
    }

    pub fn display_name(&self) -> String {
        Formatting::title_case(&self.name)
    }

    pub fn base_stat(&self, stat: Stat) -> i32 {
        match stat {
            Stat::HP => self.stat_hp,
            Stat::ATK => self.stat_atk,
            Stat::DEF => self.stat_def,
            Stat::SPATK => self.stat_sp_atk,
            Stat::SPDEF => self.stat_sp_def,
            Stat::SPD => self.stat_spd,
        }
    }

    /// Owned deep clone; all extension data is retained.
    pub fn deep_clone(&self) -> Self {
        self.clone()
    }
}

impl fmt::Display for PokemonSpecies {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.name)
    }
}

json_model! {
    /// Move details from `moves.json` and legacy saved sheets.
    pub struct MoveData {
        #[serde(rename = "name", deserialize_with = "crate::json::null_default")]
        pub name: String => "name" = String::new(),
        #[serde(rename = "types", with = "crate::json::flexible::string_or_list")]
        pub types: Vec<String> => "types" = Vec::new(),
        #[serde(rename = "frequency", with = "crate::json::flexible::any_to_string")]
        pub frequency: Option<String> => "frequency" = Some(String::new()),
        #[serde(rename = "AC", with = "crate::json::flexible::any_to_string")]
        pub ac: Option<String> => "AC" = Some(String::new()),
        #[serde(rename = "damage_base", with = "crate::json::flexible::i32")]
        pub damage_base: i32 => "damage_base" = -1,
        #[serde(rename = "roll", with = "crate::json::flexible::any_to_string")]
        pub roll: Option<String> => "roll" = Some(String::new()),
        #[serde(rename = "m_class", with = "crate::json::flexible::any_to_string")]
        pub move_class: Option<String> => "m_class" = Some(String::new()),
        #[serde(rename = "range", with = "crate::json::flexible::any_to_string")]
        pub range: Option<String> => "range" = Some(String::new()),
        #[serde(rename = "effect", with = "crate::json::flexible::any_to_string")]
        pub effect: Option<String> => "effect" = Some(String::new()),
        #[serde(flatten)]
        pub extra: ExtraFields => "" = BTreeMap::new()
    }
}

impl MoveData {
    pub fn types_label(&self) -> String {
        self.types
            .iter()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
            .join(" / ")
    }

    pub fn placeholder(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            damage_base: 0,
            roll: Some(String::new()),
            ac: Some(String::new()),
            frequency: Some(String::new()),
            move_class: Some(String::new()),
            range: Some(String::new()),
            effect: Some(String::new()),
            ..Self::default()
        }
    }
}

impl fmt::Display for MoveData {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.name)
    }
}

json_model! {
    pub struct AbilityData {
        #[serde(rename = "name", deserialize_with = "crate::json::null_default")]
        pub name: String => "name" = String::new(),
        #[serde(rename = "effect", with = "crate::json::flexible::any_to_string")]
        pub effect: Option<String> => "effect" = Some(String::new()),
        #[serde(rename = "id", with = "crate::json::flexible::i32")]
        pub id: i32 => "id" = -1
    }
}

impl fmt::Display for AbilityData {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.name)
    }
}

/// The six stats, with the exact keys used by sheet files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stat {
    HP = 0,
    ATK = 1,
    DEF = 2,
    SPATK = 3,
    SPDEF = 4,
    SPD = 5,
}

impl Stat {
    pub const ALL: [Stat; 6] = [
        Stat::HP,
        Stat::ATK,
        Stat::DEF,
        Stat::SPATK,
        Stat::SPDEF,
        Stat::SPD,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Stat::HP => "HP",
            Stat::ATK => "ATK",
            Stat::DEF => "DEF",
            Stat::SPATK => "SPATK",
            Stat::SPDEF => "SPDEF",
            Stat::SPD => "SPD",
        }
    }

    fn from_i64(value: i64) -> Option<Self> {
        match value {
            0 => Some(Self::HP),
            1 => Some(Self::ATK),
            2 => Some(Self::DEF),
            3 => Some(Self::SPATK),
            4 => Some(Self::SPDEF),
            5 => Some(Self::SPD),
            _ => None,
        }
    }
}

impl fmt::Display for Stat {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// System.Text.Json writes this enum numerically unless a string-enum
/// converter is explicitly supplied.
impl Serialize for Stat {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_i32(*self as i32)
    }
}

impl<'de> Deserialize<'de> for Stat {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        let numeric = match &value {
            Value::Number(number) => number.as_i64(),
            Value::String(text) => text.parse::<i64>().ok(),
            _ => None,
        };
        numeric
            .and_then(Stat::from_i64)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown Stat value: {value}")))
    }
}

// Rust's case conversion implements full Unicode mappings, while the
// reference uses simple mappings exposed by .NET's casing APIs. In particular,
// a full mapping must not turn one UTF-16 char into several chars (for example,
// U+FB03 must not become "FFI").
//
// .NET leaves a small set of code points unchanged where Rust's full or
// newer Unicode tables map them. This includes the Windows-compatible
// dotless-i rule and mappings newer than the reference runtime's tables;
// the remaining single-scalar mappings agree with the reference runtime.
const DOTNET_INVARIANT_UNMAPPED_UPPERCASE: &[char] = &[
    '\u{0131}',
    '\u{0277}',
    '\u{027c}',
    '\u{ab4b}',
    '\u{ab4c}',
    '\u{1df41}',
    '\u{1df49}',
    '\u{1df4b}',
    '\u{1df4e}',
    '\u{1df52}',
    '\u{1df69}',
    '\u{1df6b}',
    '\u{1df6d}',
    '\u{1df6f}',
    '\u{1df73}',
    '\u{1df75}',
    '\u{1df77}',
    '\u{1df79}',
    '\u{1df7b}',
    '\u{1df7d}',
    '\u{1df7f}',
];

const DOTNET_INVARIANT_UNMAPPED_LOWERCASE: &[char] = &[
    '\u{a7dd}',
    '\u{a7e2}',
    '\u{ab6c}',
    '\u{ab6d}',
    '\u{1df40}',
    '\u{1df48}',
    '\u{1df4a}',
    '\u{1df4d}',
    '\u{1df51}',
    '\u{1df68}',
    '\u{1df6a}',
    '\u{1df6c}',
    '\u{1df6e}',
    '\u{1df72}',
    '\u{1df74}',
    '\u{1df76}',
    '\u{1df78}',
    '\u{1df7a}',
    '\u{1df7c}',
    '\u{1df7e}',
];

/// The simple invariant uppercase mapping used by `char.ToUpperInvariant`.
fn simple_invariant_uppercase(character: char) -> char {
    if DOTNET_INVARIANT_UNMAPPED_UPPERCASE.contains(&character) {
        return character;
    }

    // These Greek letters have a one-code-point simple uppercase mapping even
    // though Rust quite correctly exposes a multi-scalar full mapping.
    match character {
        '\u{1f80}'..='\u{1f87}' | '\u{1f90}'..='\u{1f97}' | '\u{1fa0}'..='\u{1fa7}' => {
            return char::from_u32(character as u32 + 8)
                .expect("Greek simple uppercase is a valid scalar");
        }
        '\u{1fb3}' => return '\u{1fbc}',
        '\u{1fc3}' => return '\u{1fcc}',
        '\u{1ff3}' => return '\u{1ffc}',
        _ => {}
    }

    let mut mapping = character.to_uppercase();
    let first = mapping.next().unwrap_or(character);
    if mapping.next().is_none() {
        first
    } else {
        // Full mappings such as ß -> SS and ﬃ -> FFI have no single-char
        // uppercase mapping in the reference and therefore remain unchanged.
        character
    }
}

fn simple_lowercase(character: char) -> char {
    if DOTNET_INVARIANT_UNMAPPED_LOWERCASE.contains(&character) {
        return character;
    }
    let mut mapping = character.to_lowercase();
    let first = mapping.next().unwrap_or(character);
    if mapping.next().is_none() {
        first
    } else {
        // U+0130 is the important full-lowercase expansion: invariant .NET
        // leaves it unchanged rather than producing "i" + U+0307.
        character
    }
}

/// Invariant lowercase without full Unicode expansions.
pub(crate) fn invariant_lowercase(value: &str) -> String {
    value.chars().map(simple_lowercase).collect()
}

/// Ordinal casing is related to, but not identical with, invariant casing.
/// The reference's ordinal table leaves long-s and the newer Beria Erfe
/// lowercase mappings unchanged even when invariant uppercase folds them.
fn simple_ordinal_uppercase(character: char) -> char {
    if character == '\u{017f}' || ('\u{16ebb}'..='\u{16ed3}').contains(&character) {
        character
    } else {
        simple_invariant_uppercase(character)
    }
}

/// A lookup key with the same simple-case, culture-independent semantics as
/// `StringComparer.OrdinalIgnoreCase`. This deliberately does not trim,
/// normalize, or otherwise alter whitespace and canonical representation.
pub(crate) fn ordinal_ignore_case_key(value: &str) -> String {
    value.chars().map(simple_ordinal_uppercase).collect()
}

pub(crate) fn ordinal_ignore_case_eq(left: &str, right: &str) -> bool {
    ordinal_ignore_case_key(left) == ordinal_ignore_case_key(right)
}

pub(crate) fn ordinal_ignore_case_cmp(left: &str, right: &str) -> std::cmp::Ordering {
    ordinal_ignore_case_key(left).cmp(&ordinal_ignore_case_key(right))
}

pub(crate) fn ordinal_ignore_case_contains(value: &str, needle: &str) -> bool {
    ordinal_ignore_case_key(value).contains(&ordinal_ignore_case_key(needle))
}

fn non_spacing_mark_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"^\p{Mn}$").expect("valid Unicode mark category regex"))
}

pub(crate) fn is_nonspacing_mark(character: char) -> bool {
    let mut buffer = [0; 4];
    non_spacing_mark_regex().is_match(character.encode_utf8(&mut buffer))
}

/// Apply a BMP-character predicate with the same UTF-16 iteration semantics as
/// a C# `foreach (var c in text)`. Surrogate units are retained without being
/// interpreted as Unicode scalar values, so supplementary-plane marks are not
/// accidentally removed by a Unicode-scalar predicate.
pub(crate) fn filter_utf16_chars(value: &str, mut retain: impl FnMut(char) -> bool) -> String {
    let mut units = Vec::with_capacity(value.len());
    for unit in value.encode_utf16() {
        if (0xd800..=0xdfff).contains(&unit) {
            units.push(unit);
            continue;
        }
        let character = char::from_u32(unit as u32).expect("non-surrogate UTF-16 unit");
        if retain(character) {
            units.push(unit);
        }
    }
    String::from_utf16(&units).expect("filtering valid UTF-16 preserves surrogate pairs")
}

/// String-formatting helpers retained from the C# models.
pub struct Formatting;

impl Formatting {
    pub fn title_case(value: &str) -> String {
        if value.is_empty() {
            return String::new();
        }
        value
            .split(' ')
            .map(Self::capitalize)
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn capitalize(value: &str) -> String {
        let mut units = value.encode_utf16();
        let Some(first_unit) = units.next() else {
            return String::new();
        };

        // C# indexes the first UTF-16 code unit, not the first Unicode
        // scalar. char.ToUpperInvariant leaves a surrogate unchanged, so a
        // supplementary first scalar is retained exactly as written.
        if (0xd800..=0xdfff).contains(&first_unit) {
            return value.to_owned();
        }
        let first = char::from_u32(first_unit as u32).expect("non-surrogate UTF-16 unit");
        let mapped = simple_invariant_uppercase(first);
        if mapped as u32 > 0xffff {
            // A .NET char cannot represent a supplementary replacement.
            return value.to_owned();
        }

        let mut result = String::with_capacity(value.len());
        result.push(mapped);
        result.push_str(&value[first.len_utf8()..]);
        result
    }

    pub fn signed_number(value: i32) -> String {
        if value > 0 {
            format!("+{value}")
        } else {
            value.to_string()
        }
    }

    pub fn collapse_whitespace(value: &str) -> String {
        value.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}
