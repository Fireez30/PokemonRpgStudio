//! Accent-insensitive free-text search over saved character sheets.

use crate::models::{
    PokemonSpecies, SheetRecord, filter_utf16_chars, invariant_lowercase, is_nonspacing_mark,
};
use crate::rules::SheetRules;
use unicode_normalization::UnicodeNormalization;

/// Free-text search over nickname, Pokémon, types, moves, abilities, nature,
/// rarity, card, gender, status, level, notes, and session notes.
#[derive(Clone, Copy, Debug, Default)]
pub struct SheetSearch;

impl SheetSearch {
    /// Build all searchable text for a sheet. Supplying the species adds its
    /// canonical name and types.
    pub fn build_index(record: &SheetRecord, species: Option<&PokemonSpecies>) -> String {
        let state = &record.state;
        let mut parts = vec![
            record.nickname.clone(),
            record.pokemon_name.clone(),
            state.chosen_pokemon.clone(),
            species
                .map(|species| species.name.clone())
                .unwrap_or_default(),
            record.status.clone(),
            state.rarity.clone(),
            state.card.clone(),
            state.gender.clone(),
            SheetRules::nature_name(&state.buffed_stat, &state.lowered_stat),
            if state.level > 0.0 {
                format!("lv{}", SheetRules::format_level(state.level))
            } else {
                String::new()
            },
            record.notes.clone(),
            state.held_object.clone(),
            record.folder.clone(),
        ];
        if let Some(species) = species {
            parts.extend(species.pokemon_types.iter().cloned());
        }

        // Match the reference index: chosen and available egg/TM/tutor lists.
        // Separate locked-* lists are not independently indexed.
        for names in [
            &state.chosen_moves,
            &state.egg_moves,
            &state.tm_moves,
            &state.tutor_moves,
        ] {
            parts.extend(names.iter().cloned());
        }
        for names in [
            &state.base_abilities,
            &state.advanced_abilities,
            &state.high_abilities,
            &state.custom_abilities,
            &state.extra_abilities,
        ] {
            parts.extend(names.iter().cloned());
        }
        if let Some(play) = &record.play {
            parts.extend(play.notes.values().cloned());
        }

        Self::normalize(
            &parts
                .into_iter()
                .filter(|part| !part.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    /// True when every whitespace-separated query term occurs in the normalized
    /// index. An empty query matches every sheet.
    pub fn matches(index: &str, query: &str) -> bool {
        Self::matches_terms(index, &Self::terms(query))
    }

    /// Variant for filtering many sheets after normalizing/splitting the query
    /// once. The index must already have been built by `build_index`.
    pub fn matches_terms(index: &str, terms: &[String]) -> bool {
        terms.is_empty() || terms.iter().all(|term| index.contains(term))
    }

    pub fn terms(query: &str) -> Vec<String> {
        Self::normalize(query)
            .split_whitespace()
            .map(str::to_owned)
            .collect()
    }

    /// Lowercase, decompose (NFD), remove BMP Unicode NonSpacingMark
    /// characters using the reference's UTF-16 iteration, then recompose (NFC).
    pub fn normalize(text: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        let decomposed = invariant_lowercase(text).nfd().collect::<String>();
        let stripped = filter_utf16_chars(&decomposed, |character| !is_nonspacing_mark(character));
        stripped.nfc().collect()
    }

    pub fn normalize_optional(text: Option<&str>) -> String {
        text.map(Self::normalize).unwrap_or_default()
    }
}

pub fn build_index(record: &SheetRecord, species: Option<&PokemonSpecies>) -> String {
    SheetSearch::build_index(record, species)
}

pub fn matches(index: &str, query: &str) -> bool {
    SheetSearch::matches(index, query)
}

pub fn matches_terms(index: &str, terms: &[String]) -> bool {
    SheetSearch::matches_terms(index, terms)
}

pub fn terms(query: &str) -> Vec<String> {
    SheetSearch::terms(query)
}

pub fn normalize(text: &str) -> String {
    SheetSearch::normalize(text)
}
