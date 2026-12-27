//! Pokédex evolution, mega-evolution, and analyzer helpers.

use crate::data::GameData;
use crate::models::{LearnsetMove, PokemonSpecies};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq)]
pub struct EvolutionStep {
    pub name: String,
    pub condition: String,
    /// The matching species, when the name can be found in the Pokédex.
    /// `match_` is used because `match` is a Rust keyword.
    pub match_: Option<PokemonSpecies>,
}

impl EvolutionStep {
    pub fn match_species(&self) -> Option<&PokemonSpecies> {
        self.match_.as_ref()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MegaInfo {
    pub types: Vec<String>,
    pub ability: String,
    /// `(label, value)` pairs, retaining the source order.
    pub stats: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeCount {
    pub r#type: String,
    pub count: i32,
}

impl TypeCount {
    pub fn type_name(&self) -> &str {
        &self.r#type
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveTypeAnalysis {
    pub counts: Vec<TypeCount>,
    pub total_moves: i32,
    pub used_fallback_egg_moves: bool,
}

/// Evolution parsing, mega-evolution parsing and analyzer logic from the
/// Pokémon Sheet / Analyzer pages.
pub struct PokedexHelpers;

impl PokedexHelpers {
    /// PDF extraction often swaps uppercase I ↔ lowercase l — normalize both
    /// before comparing.
    pub fn norm_li(value: &str) -> String {
        value.to_lowercase().replace('l', "i")
    }

    /// Split an evolution entry into its name and condition.  Regex match
    /// offsets are UTF-8 byte offsets; all slices below are made at character
    /// boundaries, including when walking backwards over whitespace.
    pub fn parse_evol_entry(value: &str) -> (String, String) {
        let trimmed = value.trim();
        let Some(marker) = evol_marker_regex().find(trimmed) else {
            return (trimmed.to_owned(), String::new());
        };
        let mut cut = marker.start();
        debug_assert!(trimmed.is_char_boundary(cut));
        while cut > 0 {
            let previous = trimmed[..cut]
                .chars()
                .next_back()
                .expect("a nonempty prefix has a previous character");
            if !previous.is_whitespace() {
                break;
            }
            cut -= previous.len_utf8();
        }
        if cut > 0 && trimmed[..cut].ends_with('(') {
            // The opening parenthesis is ASCII, so this is a char boundary.
            cut -= 1;
        }
        debug_assert!(trimmed.is_char_boundary(cut));
        let name = trimmed[..cut].trim().to_owned();
        let condition = leading_condition_separator_regex()
            .replace(trimmed[cut..].trim(), "")
            .into_owned();
        (name, condition)
    }

    pub fn parse_evol_entry_opt(value: Option<&str>) -> (String, String) {
        Self::parse_evol_entry(value.unwrap_or(""))
    }

    pub fn find_evol_match<'a>(name: &str, data: &'a GameData) -> Option<&'a PokemonSpecies> {
        if name.trim().is_empty() {
            return None;
        }
        data.find_pokemon(name).or_else(|| {
            let normalized = Self::norm_li(name);
            data.pokemon
                .iter()
                .find(|species| Self::norm_li(&species.name) == normalized)
        })
    }

    fn extract_level(condition: &str) -> Option<String> {
        level_regex()
            .find(condition)
            .map(|value| value.as_str().to_owned())
    }

    pub fn are_siblings(previous_condition: &str, condition: &str) -> bool {
        if previous_condition.is_empty() || condition.is_empty() {
            return false;
        }
        let previous_level = Self::extract_level(previous_condition);
        let level = Self::extract_level(condition);
        if previous_level.is_some() && level.is_some() && previous_level == level {
            return true;
        }
        if gender_regex().is_match(previous_condition) && gender_regex().is_match(condition) {
            return true;
        }
        if previous_level.is_none() && level.is_none() {
            // StringSplitOptions.RemoveEmptyEntries with a literal space in
            // the reference (rather than splitting on every whitespace).
            let first = |value: &str| {
                value
                    .trim()
                    .split(' ')
                    .find(|part| !part.is_empty())
                    .unwrap_or("")
                    .to_lowercase()
            };
            if first(previous_condition) == first(condition) {
                return true;
            }
        }
        false
    }

    /// Group evolution entries into stages; entries in one group are
    /// alternative branches.  Stray fragments of wrapped entries are merged
    /// back into the previous entry.
    pub fn build_evolution_groups<I, S>(raw: I, data: &GameData) -> Vec<Vec<EvolutionStep>>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let list: Vec<String> = raw
            .into_iter()
            .map(|value| value.as_ref().trim().to_owned())
            .filter(|value| !value.is_empty())
            .collect();
        if list.is_empty() {
            return Vec::new();
        }

        let mut merged = vec![list[0].clone()];
        for value in list.iter().skip(1) {
            let (name, condition) = Self::parse_evol_entry(value);
            let is_fragment = name.is_empty()
                || (condition.is_empty() && Self::find_evol_match(&name, data).is_none());
            if is_fragment {
                if let Some(previous) = merged.last_mut() {
                    previous.push(' ');
                    previous.push_str(value);
                }
            } else {
                merged.push(value.clone());
            }
        }

        let parsed: Vec<EvolutionStep> = merged
            .iter()
            .map(|value| {
                let (name, condition) = Self::parse_evol_entry(value);
                let match_ = Self::find_evol_match(&name, data).cloned();
                EvolutionStep {
                    name,
                    condition,
                    match_,
                }
            })
            .collect();
        let mut iterator = parsed.into_iter();
        let Some(first) = iterator.next() else {
            return Vec::new();
        };
        let mut groups = vec![vec![first]];
        for step in iterator {
            let sibling = {
                let previous = groups.last().expect("at least one evolution group");
                groups.len() != 1 && Self::are_siblings(&previous[0].condition, &step.condition)
            };
            if sibling {
                groups
                    .last_mut()
                    .expect("at least one evolution group")
                    .push(step);
            } else {
                groups.push(vec![step]);
            }
        }
        groups
    }

    /// Read the mega-evolution block in either of its two formats (stats as an
    /// object or as text).
    pub fn parse_mega(species: &PokemonSpecies) -> Option<MegaInfo> {
        let mega = species.mega_evolution.as_ref()?;
        let mut types = Vec::new();
        match mega.get("type") {
            Some(Value::Array(values)) => {
                for value in values {
                    if let Some(value) = json_node_string(value) {
                        let value = value.trim();
                        if !value.is_empty() {
                            types.push(value.to_owned());
                        }
                    }
                }
            }
            Some(Value::Object(_)) | Some(Value::Null) | None => {}
            Some(value) => {
                if let Some(value) = json_node_string(value) {
                    let value = value.trim();
                    if !value.is_empty() {
                        types.push(value.to_owned());
                    }
                }
            }
        }

        let ability = mega
            .get("ability")
            .and_then(json_node_string)
            .unwrap_or_default()
            .trim()
            .to_owned();
        let mut stats = Vec::new();
        if let Some(stats_node) = mega.get("stats") {
            match stats_node {
                Value::Object(object) => {
                    let inner = object
                        .get("stats")
                        .and_then(Value::as_object)
                        .unwrap_or(object);
                    for (label, value) in inner {
                        stats.push((
                            label.clone(),
                            json_node_string(value)
                                .unwrap_or_default()
                                .trim()
                                .to_owned(),
                        ));
                    }
                }
                Value::Null => {}
                value => {
                    let text = json_node_string(value).unwrap_or_default();
                    stats.extend(parse_mega_text_stats(&text));
                }
            }
        }
        Some(MegaInfo {
            types,
            ability,
            stats,
        })
    }

    /// Number of moves per type over level-up, egg, TM and tutor moves
    /// (Pokémon Analyzer).  Every resolving learnset entry is counted,
    /// including duplicates, like the website.
    pub fn analyze_move_types(species: &PokemonSpecies, data: &GameData) -> MoveTypeAnalysis {
        let egg_moves = data.effective_egg_moves(species);
        let lists: [&[LearnsetMove]; 4] = [
            &species.moves,
            &egg_moves,
            &species.tm_moves,
            &species.tutor_moves,
        ];
        let mut counts: HashMap<String, (String, i32)> = HashMap::new();
        let mut total = 0_i32;
        for list in lists {
            for entry in list {
                let Some(move_data) = data.find_move(&entry.name) else {
                    continue;
                };
                total = total.wrapping_add(1);
                for move_type in &move_data.types {
                    let move_type = move_type.trim();
                    if move_type.is_empty() {
                        continue;
                    }
                    let key = move_type.to_lowercase();
                    match counts.get_mut(&key) {
                        Some((_, count)) => *count = count.wrapping_add(1),
                        None => {
                            counts.insert(key, (move_type.to_owned(), 1));
                        }
                    }
                }
            }
        }
        let mut rows: Vec<TypeCount> = counts
            .into_iter()
            .filter(|(_, (_, count))| *count > 0)
            .map(|(_, (name, count))| TypeCount {
                r#type: name,
                count,
            })
            .collect();
        rows.sort_by(|left, right| {
            right
                .count
                .cmp(&left.count)
                .then_with(|| left.r#type.to_lowercase().cmp(&right.r#type.to_lowercase()))
        });
        MoveTypeAnalysis {
            counts: rows,
            total_moves: total,
            used_fallback_egg_moves: species.egg_moves.is_empty() && !egg_moves.is_empty(),
        }
    }
}

fn json_node_string(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(value) => Some(value.clone()),
        Value::Bool(value) => Some(if *value { "True" } else { "False" }.to_owned()),
        other => Some(other.to_string()),
    }
}

/// Reproduce `([+-]\d+)\s*([A-Za-z][A-Za-z. ]*?)(?=,|$|\s*[+-]\d)`
/// without lookaround, which the Rust regex crate deliberately does not
/// support.  The returned end is the end of the label; the lookahead is
/// zero-width, so the next search starts there just like Regex.Matches.
fn parse_mega_text_stats(text: &str) -> Vec<(String, String)> {
    let mut stats = Vec::new();
    let mut search = 0;
    while search < text.len() {
        let Some(relative) = text[search..].find(['+', '-']) else {
            break;
        };
        let start = search + relative;
        if let Some((end, label_start, value)) = match_mega_stat_at(text, start) {
            stats.push((text[label_start..end].trim().to_owned(), value.to_owned()));
            search = end;
        } else {
            // The sign is ASCII, so advancing one byte is UTF-8 safe.
            search = start + 1;
        }
    }
    stats
}

fn match_mega_stat_at(text: &str, start: usize) -> Option<(usize, usize, &str)> {
    let captures = mega_stat_prefix_regex().captures(&text[start..])?;
    let prefix = captures.get(0)?;
    let value = captures.name("value")?.as_str();
    let label_start = start + prefix.end();
    let first = text[label_start..].chars().next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }

    // Try every possible label end from shortest to longest.  This is the
    // non-greedy `*?` behavior; all label characters are ASCII, but len_utf8
    // keeps the slicing discipline explicit and safe.
    for (offset, character) in text[label_start..].char_indices() {
        if offset > 0 && !(character.is_ascii_alphabetic() || matches!(character, '.' | ' ')) {
            break;
        }
        let end = label_start + offset + character.len_utf8();
        if valid_mega_stat_lookahead(text, end) {
            return Some((end, label_start, value));
        }
    }
    None
}

fn valid_mega_stat_lookahead(text: &str, position: usize) -> bool {
    debug_assert!(text.is_char_boundary(position));
    let suffix = &text[position..];
    suffix.is_empty() || suffix.starts_with(',') || mega_stat_next_regex().is_match(suffix)
}

fn evol_marker_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(
            r"(?i)\b(?:\d+|Minimum|Lv\.?|Level|Evolves?|Trade|Stone|Friendship|Happiness|Loyalty|Holding|Learning|Learn|Knowing|If|When|With|Male|Female|Shed|See|Beauty|Affection)\b",
        )
        .expect("valid evolution marker regex")
    })
}

fn gender_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"(?i)\b(?:male|female)\b").expect("valid gender regex"))
}

fn level_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"\d+").expect("valid level regex"))
}

fn leading_condition_separator_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"^[,;]\s*").expect("valid condition separator regex"))
}

fn mega_stat_prefix_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^(?P<value>[+-]\d+)\s*").expect("valid mega stat prefix regex")
    })
}

fn mega_stat_next_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"^\s*[+-]\d").expect("valid mega stat lookahead regex"))
}

/// Free-function conveniences for callers that prefer module-level helpers.
pub fn norm_li(value: &str) -> String {
    PokedexHelpers::norm_li(value)
}

pub fn parse_evol_entry(value: &str) -> (String, String) {
    PokedexHelpers::parse_evol_entry(value)
}

pub fn parse_mega(species: &PokemonSpecies) -> Option<MegaInfo> {
    PokedexHelpers::parse_mega(species)
}

pub fn analyze_move_types(species: &PokemonSpecies, data: &GameData) -> MoveTypeAnalysis {
    PokedexHelpers::analyze_move_types(species, data)
}
