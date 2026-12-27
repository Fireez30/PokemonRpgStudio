//! Sort orders for the sheet library.

use crate::models::{SheetRecord, SheetSortKey};
use std::cmp::Ordering;

pub const OPTIONS: &[(SheetSortKey, &str)] = &[
    (SheetSortKey::Nickname, "Nickname"),
    (SheetSortKey::Pokemon, "Pokémon"),
    (SheetSortKey::Level, "Level"),
    (SheetSortKey::Rarity, "Rarity"),
    (SheetSortKey::Updated, "Last updated"),
    (SheetSortKey::Created, "Created"),
];

/// Direction used when a sort column is picked: highest levels, rarest cards,
/// and newest sheets first.
pub fn default_descending(key: SheetSortKey) -> bool {
    matches!(
        key,
        SheetSortKey::Level | SheetSortKey::Rarity | SheetSortKey::Updated | SheetSortKey::Created
    )
}

/// Platine outranks Shiny, which outranks every other/missing rarity.
pub fn rarity_rank(rarity: &str) -> u8 {
    match rarity.trim().to_lowercase().as_str() {
        "platine" => 2,
        "shiny" => 1,
        _ => 0,
    }
}

fn compare_text(left: &str, right: &str) -> Ordering {
    left.to_lowercase().cmp(&right.to_lowercase())
}

// .NET's default Double comparer considers NaN smaller than every non-NaN.
fn compare_doubles(left: f64, right: f64) -> Ordering {
    match (left.is_nan(), right.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => left.partial_cmp(&right).unwrap_or(Ordering::Equal),
    }
}

fn compare_records(left: &SheetRecord, right: &SheetRecord, key: SheetSortKey) -> Ordering {
    match key {
        SheetSortKey::Nickname => compare_text(&left.nickname, &right.nickname),
        SheetSortKey::Pokemon => compare_text(&left.pokemon_name, &right.pokemon_name),
        SheetSortKey::Level => compare_doubles(left.state.level, right.state.level),
        SheetSortKey::Rarity => {
            rarity_rank(&left.state.rarity).cmp(&rarity_rank(&right.state.rarity))
        }
        SheetSortKey::Updated => left.updated_at.cmp(&right.updated_at),
        SheetSortKey::Created => left.created_at.cmp(&right.created_at),
    }
}

fn compare_with_ties(
    left: &SheetRecord,
    right: &SheetRecord,
    key: SheetSortKey,
    descending: bool,
) -> Ordering {
    let primary = compare_records(left, right, key);
    let primary = if descending {
        primary.reverse()
    } else {
        primary
    };
    primary
        .then_with(|| compare_text(&left.nickname, &right.nickname))
        .then_with(|| compare_text(&left.pokemon_name, &right.pokemon_name))
}

/// Sort cloned records. Primary direction never reverses the ascending
/// nickname + Pokémon tie breakers.
pub fn sort(sheets: &[SheetRecord], key: SheetSortKey, descending: bool) -> Vec<SheetRecord> {
    let mut result = sheets.to_vec();
    result.sort_by(|left, right| compare_with_ties(left, right, key, descending));
    result
}

/// Borrowing variant for callers that do not need to clone sheet state.
pub fn sort_refs(sheets: &[SheetRecord], key: SheetSortKey, descending: bool) -> Vec<&SheetRecord> {
    let mut result: Vec<_> = sheets.iter().collect();
    result.sort_by(|left, right| compare_with_ties(left, right, key, descending));
    result
}

pub struct SheetSorting;

impl SheetSorting {
    pub const OPTIONS: &'static [(SheetSortKey, &'static str)] = crate::storage::sorting::OPTIONS;

    pub fn options() -> &'static [(SheetSortKey, &'static str)] {
        OPTIONS
    }

    pub fn default_descending(key: SheetSortKey) -> bool {
        default_descending(key)
    }

    pub fn rarity_rank(rarity: &str) -> u8 {
        rarity_rank(rarity)
    }

    pub fn sort(sheets: &[SheetRecord], key: SheetSortKey, descending: bool) -> Vec<SheetRecord> {
        sort(sheets, key, descending)
    }

    pub fn sort_refs(
        sheets: &[SheetRecord],
        key: SheetSortKey,
        descending: bool,
    ) -> Vec<&SheetRecord> {
        sort_refs(sheets, key, descending)
    }
}
