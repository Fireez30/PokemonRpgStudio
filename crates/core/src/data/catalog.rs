//! Move and ability catalogs built from a borrowed [`GameData`] snapshot.

use crate::data::GameData;
use crate::models::{
    AbilityData, LearnsetMove, MoveData, PokemonSpecies, ordinal_ignore_case_cmp,
    ordinal_ignore_case_contains, ordinal_ignore_case_eq, ordinal_ignore_case_key,
};
pub use crate::models::{AbilitySortKey, MoveSortKey};
use crate::rules::PokedexHelpers;
use regex::Regex;
use std::borrow::{Borrow, Cow};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// Text accepted by the nullable C#-style catalog helpers.  It is public only
/// because it appears in their generic bounds; most callers simply pass &str,
/// String, or Option<&str>.
#[doc(hidden)]
pub trait CatalogText<'a> {
    fn catalog_text(self) -> Cow<'a, str>;
}

impl<'a> CatalogText<'a> for &'a str {
    fn catalog_text(self) -> Cow<'a, str> {
        Cow::Borrowed(self)
    }
}

impl<'a> CatalogText<'a> for &'a String {
    fn catalog_text(self) -> Cow<'a, str> {
        Cow::Borrowed(self.as_str())
    }
}

impl<'a> CatalogText<'a> for String {
    fn catalog_text(self) -> Cow<'a, str> {
        Cow::Owned(self)
    }
}

impl<'a> CatalogText<'a> for Option<&'a str> {
    fn catalog_text(self) -> Cow<'a, str> {
        Cow::Borrowed(self.unwrap_or(""))
    }
}

/// A Pokémon that can learn a move, and how (Level-up, Evolution, TM, Tutor,
/// Egg).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveLearner {
    pub pokemon: String,
    pub method: String,
    pub level: Option<i32>,
}

impl MoveLearner {
    pub fn new(pokemon: impl Into<String>, method: impl Into<String>, level: Option<i32>) -> Self {
        Self {
            pokemon: pokemon.into(),
            method: method.into(),
            level,
        }
    }

    pub fn label(&self) -> String {
        match (self.method.as_str(), self.level) {
            ("Level-up", Some(level)) => format!("Lv {level}"),
            _ => self.method.clone(),
        }
    }
}

/// A Pokémon that has an ability, and in which tier it appears.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AbilityHolder {
    pub pokemon: String,
    pub tier: String,
}

impl AbilityHolder {
    pub fn new(pokemon: impl Into<String>, tier: impl Into<String>) -> Self {
        Self {
            pokemon: pokemon.into(),
            tier: tier.into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MoveFilter {
    pub text: Option<String>,
    /// Also search the effect and range texts.
    pub search_effects: bool,
    pub r#type: Option<String>,
    pub move_class: Option<String>,
    /// Normalized frequency (see [`GameCatalog::normalize_frequency`]).
    pub frequency: Option<String>,
    /// Only moves this Pokémon can learn (level-up, TM, tutor, egg).
    pub learnable_by: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AbilityFilter {
    pub text: Option<String>,
    pub search_effects: bool,
    pub frequency: Option<String>,
    /// Only abilities this Pokémon can have.
    pub pokemon: Option<String>,
    /// Hide abilities no Pokémon has.
    pub only_used: bool,
}

/// Move and ability lists of the game data: who learns/has what, filtering,
/// and sorting.  The catalog borrows its data snapshot; rebuild it after the
/// data changes.
#[derive(Debug)]
pub struct GameCatalog<'a> {
    pub data: &'a GameData,
    learners: HashMap<String, Vec<MoveLearner>>,
    holders: HashMap<String, Vec<AbilityHolder>>,
    moves_by_species: HashMap<String, HashSet<String>>,
    abilities_by_species: HashMap<String, HashSet<String>>,
}

impl<'a> GameCatalog<'a> {
    pub fn new(data: &'a GameData) -> Self {
        let mut learners: HashMap<String, Vec<MoveLearner>> = HashMap::new();
        let mut holders: HashMap<String, Vec<AbilityHolder>> = HashMap::new();
        let mut moves_by_species: HashMap<String, HashSet<String>> = HashMap::new();
        let mut abilities_by_species: HashMap<String, HashSet<String>> = HashMap::new();

        for species in &data.pokemon {
            let mut moves = HashSet::new();
            let mut level_up: Vec<&LearnsetMove> = species.moves.iter().collect();
            // OrderBy is stable in the reference; Rust's sort_by_key is stable
            // as well, so equal-level entries retain their source order.
            level_up.sort_by_key(|entry| entry.level);
            Self::add_moves(
                data,
                species,
                level_up,
                |entry| {
                    if entry.level <= 0 {
                        ("Evolution", None)
                    } else {
                        ("Level-up", Some(entry.level))
                    }
                },
                &mut learners,
                &mut moves,
            );
            if let Some(entries) = &species.evo_moves {
                Self::add_moves(
                    data,
                    species,
                    entries,
                    |_| ("Evolution", None),
                    &mut learners,
                    &mut moves,
                );
            }
            Self::add_moves(
                data,
                species,
                &species.tm_moves,
                |_| ("TM", None),
                &mut learners,
                &mut moves,
            );
            Self::add_moves(
                data,
                species,
                &species.tutor_moves,
                |_| ("Tutor", None),
                &mut learners,
                &mut moves,
            );
            let egg_moves = data.effective_egg_move_refs(species);
            Self::add_moves(
                data,
                species,
                egg_moves,
                |_| ("Egg", None),
                &mut learners,
                &mut moves,
            );
            moves_by_species.insert(species_key(&species.name), moves);

            let mut abilities = HashSet::new();
            for ability in &species.base_abilities {
                Self::add_ability(
                    data,
                    species,
                    Some(&ability.name),
                    "Base",
                    &mut holders,
                    &mut abilities,
                );
            }
            for ability in &species.advanced_abilities {
                Self::add_ability(
                    data,
                    species,
                    Some(&ability.name),
                    "Advanced",
                    &mut holders,
                    &mut abilities,
                );
            }
            for ability in &species.high_abilities {
                Self::add_ability(
                    data,
                    species,
                    Some(&ability.name),
                    "High",
                    &mut holders,
                    &mut abilities,
                );
            }
            if let Some(custom) = &species.custom_abilities {
                for (section, ability) in custom {
                    Self::add_ability(
                        data,
                        species,
                        Some(&ability.name),
                        section,
                        &mut holders,
                        &mut abilities,
                    );
                }
            }
            if let Some(mega) = PokedexHelpers::parse_mega(species)
                && !mega.ability.is_empty()
            {
                Self::add_ability(
                    data,
                    species,
                    Some(&mega.ability),
                    "Mega",
                    &mut holders,
                    &mut abilities,
                );
            }
            abilities_by_species.insert(species_key(&species.name), abilities);
        }

        Self {
            data,
            learners,
            holders,
            moves_by_species,
            abilities_by_species,
        }
    }

    pub fn data(&self) -> &'a GameData {
        self.data
    }

    #[allow(clippy::too_many_arguments)]
    fn add_moves<F, I>(
        data: &GameData,
        species: &PokemonSpecies,
        entries: I,
        how: F,
        learners: &mut HashMap<String, Vec<MoveLearner>>,
        moves: &mut HashSet<String>,
    ) where
        F: Fn(&LearnsetMove) -> (&'static str, Option<i32>),
        I: IntoIterator,
        I::Item: Borrow<LearnsetMove>,
    {
        for entry in entries {
            let entry = entry.borrow();
            Self::add_one_move(data, species, entry, how(entry), learners, moves);
        }
    }

    fn add_one_move(
        data: &GameData,
        species: &PokemonSpecies,
        entry: &LearnsetMove,
        how: (&'static str, Option<i32>),
        learners: &mut HashMap<String, Vec<MoveLearner>>,
        moves: &mut HashSet<String>,
    ) {
        let key = move_key(data, &entry.name);
        if key.is_empty() {
            return;
        }
        let (method, level) = how;
        let bucket = learners.entry(normalized(&key)).or_default();
        // One line per Pokémon and method.  In particular, a move learned
        // twice by level-up keeps the first (lowest, after sorting) level.
        if !bucket
            .iter()
            .any(|learner| learner.pokemon == species.name && learner.method == method)
        {
            bucket.push(MoveLearner::new(&species.name, method, level));
        }
        moves.insert(normalized(&key));
    }

    fn add_ability(
        data: &GameData,
        species: &PokemonSpecies,
        name: Option<&str>,
        tier: &str,
        holders: &mut HashMap<String, Vec<AbilityHolder>>,
        abilities: &mut HashSet<String>,
    ) {
        let key = ability_key(data, name.unwrap_or(""));
        if key.is_empty() {
            return;
        }
        let bucket = holders.entry(normalized(&key)).or_default();
        if !bucket
            .iter()
            .any(|holder| holder.pokemon == species.name && holder.tier == tier)
        {
            bucket.push(AbilityHolder::new(&species.name, tier));
        }
        abilities.insert(normalized(&key));
    }

    pub fn learners_of(&self, move_name: &str) -> &[MoveLearner] {
        self.learners
            .get(&normalized(&move_key(self.data, move_name)))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn holders_of(&self, ability_name: &str) -> &[AbilityHolder] {
        self.holders
            .get(&normalized(&ability_key(self.data, ability_name)))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn learner_count(&self, move_name: &str) -> usize {
        distinct_pokemon(
            self.learners_of(move_name)
                .iter()
                .map(|entry| &entry.pokemon),
        )
    }

    pub fn holder_count(&self, ability_name: &str) -> usize {
        distinct_pokemon(
            self.holders_of(ability_name)
                .iter()
                .map(|entry| &entry.pokemon),
        )
    }

    /// Group frequency spellings using the exact prefix expression from the
    /// reference: `Daily x1` → `Daily`, `2x Daily` → `Daily x2`, and
    /// `At Will - Free Action` → `At-Will`.
    pub fn normalize_frequency<'text, T>(value: T) -> String
    where
        T: CatalogText<'text>,
    {
        let value = value.catalog_text();
        let Some(captures) = frequency_regex().captures(value.as_ref()) else {
            return "Other".to_owned();
        };
        let base = captures
            .name("base")
            .map(|value| value.as_str())
            .unwrap_or("")
            .to_lowercase()
            .replace([' ', '-'], "");
        let name = match base.as_str() {
            "atwill" => "At-Will",
            "eot" => "EOT",
            "scene" => "Scene",
            "daily" => "Daily",
            _ => "Static",
        };
        let number = captures
            .name("n1")
            .or_else(|| captures.name("n2"))
            .map(|value| value.as_str())
            .unwrap_or("1");
        if number == "1" || matches!(name, "At-Will" | "EOT" | "Static") {
            name.to_owned()
        } else {
            format!("{name} x{number}")
        }
    }

    pub fn normalize_frequency_opt(value: Option<&str>) -> String {
        Self::normalize_frequency(value)
    }

    /// Most usable first: Static, At-Will, EOT, Scene x3, Scene x2, Scene,
    /// Daily x3 … Daily, Other.
    pub fn frequency_rank(normalized_value: &str) -> i32 {
        let parts: Vec<&str> = normalized_value.split(" x").collect();
        let count = parts
            .get(1)
            .and_then(|value| value.trim().parse::<i32>().ok())
            .unwrap_or(1);
        let base_rank = match parts.first().copied().unwrap_or("") {
            "Static" => 0,
            "At-Will" => 1,
            "EOT" => 2,
            "Scene" => 3,
            "Daily" => 4,
            _ => 9,
        };
        base_rank * 10 + (9 - count.min(9))
    }

    /// The frequency written on the first line of an ability effect.
    pub fn ability_frequency(ability: &AbilityData) -> String {
        Self::normalize_frequency(
            ability
                .effect
                .as_deref()
                .unwrap_or("")
                .split('\n')
                .next()
                .unwrap_or(""),
        )
    }

    pub fn sort_frequencies<I, S>(normalized_values: I) -> Vec<String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut seen = HashSet::new();
        let mut values = Vec::new();
        for value in normalized_values {
            let value = value.as_ref().to_owned();
            if seen.insert(value.clone()) {
                values.push(value);
            }
        }
        values.sort_by(|left, right| {
            Self::frequency_rank(left)
                .cmp(&Self::frequency_rank(right))
                .then_with(|| left.cmp(right))
        });
        values
    }

    /// Parse a positive invariant integer AC; zero, negative, and non-numeric
    /// values are missing.
    pub fn parse_ac<'text, T>(ac: T) -> Option<i32>
    where
        T: CatalogText<'text>,
    {
        ac.catalog_text()
            .trim()
            .parse::<i32>()
            .ok()
            .filter(|value| *value > 0)
    }

    pub fn parse_ac_str(ac: &str) -> Option<i32> {
        Self::parse_ac(ac)
    }

    /// Filter moves, returning references into the borrowed data snapshot.
    pub fn filter_moves<F>(&self, filter: F) -> Vec<&'a MoveData>
    where
        F: Borrow<MoveFilter>,
    {
        let filter = filter.borrow();
        let data = self.data;
        let empty = HashSet::new();
        let learnable = if filter
            .learnable_by
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
        {
            let species = self
                .data
                .find_pokemon(filter.learnable_by.as_deref().unwrap_or(""));
            Some(match species {
                Some(species) => self
                    .moves_by_species
                    .get(&species_key(&species.name))
                    .unwrap_or(&empty),
                None => &empty,
            })
        } else {
            None
        };
        let text = filter.text.as_deref().map(str::trim).unwrap_or("");

        data.moves
            .iter()
            .filter(|move_data| {
                if move_data.name.trim().is_empty() {
                    return false;
                }
                if !text.is_empty()
                    && !contains_ignore_case(&move_data.name, text)
                    && !(filter.search_effects
                        && (contains_ignore_case(move_data.effect.as_deref().unwrap_or(""), text)
                            || contains_ignore_case(
                                move_data.range.as_deref().unwrap_or(""),
                                text,
                            )))
                {
                    return false;
                }
                if let Some(expected) = filter.r#type.as_deref()
                    && !expected.is_empty()
                    && !move_data
                        .types
                        .iter()
                        .any(|value| ordinal_ignore_case_eq(value.trim(), expected))
                {
                    return false;
                }
                if let Some(expected) = filter.move_class.as_deref()
                    && !expected.is_empty()
                    && !eq_ignore_case(
                        move_data.move_class.as_deref().unwrap_or("").trim(),
                        expected,
                    )
                {
                    return false;
                }
                if let Some(expected) = filter.frequency.as_deref()
                    && !expected.is_empty()
                    && Self::normalize_frequency(move_data.frequency.as_deref().unwrap_or(""))
                        != expected
                {
                    return false;
                }
                if let Some(allowed) = learnable
                    && !allowed.contains(&normalized(&move_data.name))
                {
                    return false;
                }
                true
            })
            .collect()
    }

    pub fn filter_moves_owned(&self, filter: &MoveFilter) -> Vec<MoveData> {
        self.filter_moves(filter).into_iter().cloned().collect()
    }

    /// Sort moves.  Entries without a value for the selected key always come
    /// last; ties are broken by name ascending, including for descending sorts.
    pub fn sort_moves<'b, I>(
        &self,
        moves: I,
        key: MoveSortKey,
        descending: bool,
    ) -> Vec<&'b MoveData>
    where
        I: IntoIterator<Item = &'b MoveData>,
    {
        let list: Vec<&MoveData> = moves.into_iter().collect();
        match key {
            MoveSortKey::Type => by_string(
                list,
                |move_data| nonblank(move_data.types_label()),
                |move_data| move_data.name.clone(),
                descending,
            ),
            MoveSortKey::Class => by_string(
                list,
                |move_data| nonblank(move_data.move_class.as_deref().unwrap_or("").trim()),
                |move_data| move_data.name.clone(),
                descending,
            ),
            MoveSortKey::Frequency => by_number(
                list,
                |move_data| {
                    Some(Self::frequency_rank(&Self::normalize_frequency(
                        move_data.frequency.as_deref().unwrap_or(""),
                    )))
                },
                |move_data| move_data.name.clone(),
                descending,
            ),
            MoveSortKey::AC => by_number(
                list,
                |move_data| Self::parse_ac(move_data.ac.as_deref()),
                |move_data| move_data.name.clone(),
                descending,
            ),
            MoveSortKey::DamageBase => by_number(
                list,
                |move_data| (move_data.damage_base > 0).then_some(move_data.damage_base),
                |move_data| move_data.name.clone(),
                descending,
            ),
            MoveSortKey::Range => by_string(
                list,
                |move_data| nonblank(move_data.range.as_deref().unwrap_or("").trim()),
                |move_data| move_data.name.clone(),
                descending,
            ),
            MoveSortKey::Learners => by_number(
                list,
                |move_data| Some(self.learner_count(&move_data.name) as i32),
                |move_data| move_data.name.clone(),
                descending,
            ),
            MoveSortKey::Name => by_name(list, |move_data| move_data.name.clone(), descending),
        }
    }

    pub fn sort_moves_owned<'b, I>(
        &self,
        moves: I,
        key: MoveSortKey,
        descending: bool,
    ) -> Vec<MoveData>
    where
        I: IntoIterator<Item = &'b MoveData>,
    {
        self.sort_moves(moves, key, descending)
            .into_iter()
            .cloned()
            .collect()
    }

    /// Filter abilities, returning references into the borrowed snapshot.
    pub fn filter_abilities<F>(&self, filter: F) -> Vec<&'a AbilityData>
    where
        F: Borrow<AbilityFilter>,
    {
        let filter = filter.borrow();
        let data = self.data;
        let empty = HashSet::new();
        let allowed = if filter
            .pokemon
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
        {
            let species = self
                .data
                .find_pokemon(filter.pokemon.as_deref().unwrap_or(""));
            Some(match species {
                Some(species) => self
                    .abilities_by_species
                    .get(&species_key(&species.name))
                    .unwrap_or(&empty),
                None => &empty,
            })
        } else {
            None
        };
        let text = filter.text.as_deref().map(str::trim).unwrap_or("");

        data.abilities
            .iter()
            .filter(|ability| {
                if ability.name.trim().is_empty() {
                    return false;
                }
                if !text.is_empty()
                    && !contains_ignore_case(&ability.name, text)
                    && !(filter.search_effects
                        && contains_ignore_case(ability.effect.as_deref().unwrap_or(""), text))
                {
                    return false;
                }
                if let Some(expected) = filter.frequency.as_deref()
                    && !expected.is_empty()
                    && Self::ability_frequency(ability) != expected
                {
                    return false;
                }
                if let Some(allowed) = allowed
                    && !allowed.contains(&normalized(&ability.name))
                {
                    return false;
                }
                !(filter.only_used && self.holders_of(&ability.name).is_empty())
            })
            .collect()
    }

    pub fn filter_abilities_owned(&self, filter: &AbilityFilter) -> Vec<AbilityData> {
        self.filter_abilities(filter).into_iter().cloned().collect()
    }

    pub fn sort_abilities<'b, I>(
        &self,
        abilities: I,
        key: AbilitySortKey,
        descending: bool,
    ) -> Vec<&'b AbilityData>
    where
        I: IntoIterator<Item = &'b AbilityData>,
    {
        let list: Vec<&AbilityData> = abilities.into_iter().collect();
        match key {
            AbilitySortKey::Frequency => by_number(
                list,
                |ability| Some(Self::frequency_rank(&Self::ability_frequency(ability))),
                |ability| ability.name.clone(),
                descending,
            ),
            AbilitySortKey::Holders => by_number(
                list,
                |ability| Some(self.holder_count(&ability.name) as i32),
                |ability| ability.name.clone(),
                descending,
            ),
            AbilitySortKey::Name => by_name(list, |ability| ability.name.clone(), descending),
        }
    }

    pub fn sort_abilities_owned<'b, I>(
        &self,
        abilities: I,
        key: AbilitySortKey,
        descending: bool,
    ) -> Vec<AbilityData>
    where
        I: IntoIterator<Item = &'b AbilityData>,
    {
        self.sort_abilities(abilities, key, descending)
            .into_iter()
            .cloned()
            .collect()
    }
}

fn move_key(data: &GameData, name: &str) -> String {
    data.find_move(name)
        .map(|move_data| move_data.name.trim().to_owned())
        .unwrap_or_else(|| name.replace(':', "").trim().to_owned())
}

fn ability_key(data: &GameData, name: &str) -> String {
    data.find_ability(name)
        .map(|ability| ability.name.trim().to_owned())
        .unwrap_or_else(|| name.trim().to_owned())
}

fn normalized(value: &str) -> String {
    ordinal_ignore_case_key(value.trim())
}

fn species_key(value: &str) -> String {
    ordinal_ignore_case_key(value)
}

fn eq_ignore_case(left: &str, right: &str) -> bool {
    ordinal_ignore_case_eq(left, right)
}

fn contains_ignore_case(value: &str, needle: &str) -> bool {
    ordinal_ignore_case_contains(value, needle)
}

fn compare_names(left: &str, right: &str) -> Ordering {
    ordinal_ignore_case_cmp(left, right)
}

fn distinct_pokemon<'a>(values: impl Iterator<Item = &'a String>) -> usize {
    // Enumerable.Distinct() uses the default, case- and whitespace-sensitive
    // string equality comparer; it is not the catalog's lookup comparer.
    values.map(String::as_str).collect::<HashSet<_>>().len()
}

fn nonblank(value: impl AsRef<str>) -> Option<String> {
    let value = value.as_ref();
    (!value.trim().is_empty()).then(|| value.to_owned())
}

fn frequency_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(
            r"(?i)^\W*(?:(?P<n1>\d)\s*x\s*)?(?P<base>at[\s-]*will|eot|scene|daily|static)(?:\s*x\s*(?P<n2>\d))?",
        )
        .expect("valid frequency regex")
    })
}

fn by_name<T, N>(mut list: Vec<&T>, mut name: N, descending: bool) -> Vec<&T>
where
    N: FnMut(&T) -> String,
{
    list.sort_by(|left, right| {
        let ordering = compare_names(&name(left), &name(right));
        if descending {
            ordering.reverse()
        } else {
            ordering
        }
    });
    list
}

fn by_string<T, K, N>(list: Vec<&T>, key: K, name: N, descending: bool) -> Vec<&T>
where
    K: Fn(&T) -> Option<String>,
    N: Fn(&T) -> String,
{
    let mut with_value = Vec::new();
    let mut missing = Vec::new();
    for item in list {
        match key(item) {
            Some(value) if !value.trim().is_empty() => with_value.push((item, value)),
            _ => missing.push(item),
        }
    }
    with_value.sort_by(|(left, left_key), (right, right_key)| {
        let ordering = compare_names(left_key, right_key);
        let ordering = if descending {
            ordering.reverse()
        } else {
            ordering
        };
        ordering.then_with(|| compare_names(&name(left), &name(right)))
    });
    missing.sort_by(|left, right| compare_names(&name(left), &name(right)));
    with_value
        .into_iter()
        .map(|(item, _)| item)
        .chain(missing)
        .collect()
}

fn by_number<T, K, N>(list: Vec<&T>, key: K, name: N, descending: bool) -> Vec<&T>
where
    K: Fn(&T) -> Option<i32>,
    N: Fn(&T) -> String,
{
    let mut with_value = Vec::new();
    let mut missing = Vec::new();
    for item in list {
        match key(item) {
            Some(value) => with_value.push((item, value)),
            None => missing.push(item),
        }
    }
    with_value.sort_by(|(left, left_key), (right, right_key)| {
        let ordering = left_key.cmp(right_key);
        let ordering = if descending {
            ordering.reverse()
        } else {
            ordering
        };
        ordering.then_with(|| compare_names(&name(left), &name(right)))
    });
    missing.sort_by(|left, right| compare_names(&name(left), &name(right)));
    with_value
        .into_iter()
        .map(|(item, _)| item)
        .chain(missing)
        .collect()
}
