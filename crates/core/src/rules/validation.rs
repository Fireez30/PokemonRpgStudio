//! Sheet validation against game data.

use crate::data::GameData;
use crate::models::{LearnsetMove, PokemonSpecies, SheetState};
use crate::rules::sheet::{CARDS, GENDERS, MAX_LEVEL, RARITIES, SheetRules};
use std::collections::HashSet;

/// Problems of a sheet: what is missing (not finished) and what is wrong (not
/// correct).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SheetIssues {
    pub missing: Vec<String>,
    pub errors: Vec<String>,
}

impl SheetIssues {
    pub const NONE: Self = Self {
        missing: Vec::new(),
        errors: Vec::new(),
    };
    #[allow(non_upper_case_globals)]
    pub const None: Self = Self::NONE;

    pub fn new(missing: Vec<String>, errors: Vec<String>) -> Self {
        Self { missing, errors }
    }

    pub fn none() -> Self {
        Self::NONE
    }

    pub fn is_unfinished(&self) -> bool {
        !self.missing.is_empty()
    }

    pub fn is_incorrect(&self) -> bool {
        !self.errors.is_empty()
    }

    pub fn has_issues(&self) -> bool {
        self.is_unfinished() || self.is_incorrect()
    }

    /// Errors first, followed by missing requirements, as in the reference.
    pub fn all(&self) -> Vec<String> {
        self.errors
            .iter()
            .chain(self.missing.iter())
            .cloned()
            .collect()
    }

    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.is_incorrect() {
            parts.push(format!(
                "{} error{}",
                self.errors.len(),
                if self.errors.len() > 1 { "s" } else { "" }
            ));
        }
        if self.is_unfinished() {
            parts.push("not finished".to_owned());
        }
        parts.join(" · ")
    }
}

/// Checks a sheet against the rules and game data.  Timing is never an error:
/// tutors can teach moves and abilities before their usual unlock level.
pub struct SheetValidation;

impl SheetValidation {
    pub fn check(state: &SheetState, data: &GameData) -> SheetIssues {
        let missing = SheetRules::missing_requirements(state);
        let mut errors = Vec::new();
        let species = data.find_pokemon(&state.chosen_pokemon);

        if !state.chosen_pokemon.is_empty() && species.is_none() {
            errors.push(format!(
                "\"{}\" is not in the Pokédex",
                state.chosen_pokemon
            ));
        }
        if state.level > MAX_LEVEL as f64 {
            errors.push(format!(
                "Level {} is above the maximum ({MAX_LEVEL})",
                SheetRules::format_level(state.level)
            ));
        }
        check_value(&mut errors, "rarity", &state.rarity, RARITIES);
        check_value(&mut errors, "card", &state.card, CARDS);
        check_value(&mut errors, "gender", &state.gender, GENDERS);
        if state.points_by_stat.values().any(|value| *value < 0) {
            errors.push("Negative level-up points".to_owned());
        }

        if let Some(species) = species {
            if !state.gender.is_empty() && species.is_genderless() != (state.gender == "Genderless")
            {
                errors.push(if species.is_genderless() {
                    format!("{} is genderless", species.display_name())
                } else {
                    format!("{} can't be genderless", species.display_name())
                });
            }
            check_abilities(&mut errors, state, species);
            check_moves(&mut errors, state, species, data);
        }

        if missing.is_empty() && errors.is_empty() {
            SheetIssues::NONE
        } else {
            SheetIssues::new(missing, errors)
        }
    }

    /// The species and its earlier forms (`Snivy`, `Servine Minimum 17`,
    /// `Serperior Minimum 36`): a Pokémon keeps what it could learn before
    /// evolving.
    pub fn line<'a>(species: &'a PokemonSpecies, data: &'a GameData) -> Vec<&'a PokemonSpecies> {
        let mut line: Vec<&'a PokemonSpecies> = Vec::new();
        for entry in &species.evolutions {
            let name = entry.split(" Minimum").next().unwrap_or("").trim();
            if validation_key(name) == validation_key(&species.name) {
                break;
            }
            if let Some(form) = data.find_pokemon(name) {
                // PokemonSpecies uses reference equality in the C# List.Contains
                // call.  ptr::eq preserves that behavior for duplicate entries.
                if !line.iter().any(|existing| std::ptr::eq(*existing, form)) {
                    line.push(form);
                }
            }
        }
        line.push(species);
        line
    }
}

fn check_value(errors: &mut Vec<String>, what: &str, value: &str, allowed: &[&str]) {
    if !value.is_empty()
        && !allowed
            .iter()
            .any(|candidate| eq_ignore_case(candidate, value))
    {
        errors.push(format!("Unknown {what} \"{value}\""));
    }
}

fn check_abilities(errors: &mut Vec<String>, state: &SheetState, species: &PokemonSpecies) {
    check_tier(
        errors,
        "Base",
        &state.base_abilities,
        species
            .base_abilities
            .iter()
            .map(|ability| ability.name.as_str()),
        species,
    );
    check_tier(
        errors,
        "Advanced",
        &state.advanced_abilities,
        species
            .advanced_abilities
            .iter()
            .map(|ability| ability.name.as_str()),
        species,
    );
    check_tier(
        errors,
        "High",
        &state.high_abilities,
        species
            .high_abilities
            .iter()
            .map(|ability| ability.name.as_str()),
        species,
    );
    if let Some(custom) = &species.custom_abilities {
        check_tier(
            errors,
            "Custom",
            &state.custom_abilities,
            custom.values().map(|ability| ability.name.as_str()),
            species,
        );
    } else {
        check_tier(
            errors,
            "Custom",
            &state.custom_abilities,
            std::iter::empty(),
            species,
        );
    }
}

fn check_tier<'a>(
    errors: &mut Vec<String>,
    label: &str,
    chosen: &[String],
    allowed: impl IntoIterator<Item = &'a str>,
    species: &PokemonSpecies,
) {
    let names: Vec<&str> = chosen
        .iter()
        .map(String::as_str)
        .filter(|name| !name.trim().is_empty())
        .collect();
    if names.is_empty() {
        return;
    }
    let allowed: HashSet<String> = allowed.into_iter().map(validation_key).collect();
    let wrong: Vec<&str> = names
        .into_iter()
        .filter(|name| !allowed.contains(&validation_key(name)))
        .collect();
    if !wrong.is_empty() {
        errors.push(format!(
            "{label} abilit{} {} doesn't have: {}",
            if wrong.len() > 1 { "ies" } else { "y" },
            species.display_name(),
            wrong.join(", ")
        ));
    }
}

fn check_moves(
    errors: &mut Vec<String>,
    state: &SheetState,
    species: &PokemonSpecies,
    data: &GameData,
) {
    let line = SheetValidation::line(species, data);
    let level_up = collect_names(&line, |form| &form.moves);
    let egg: HashSet<String> = line
        .iter()
        .flat_map(|form| data.effective_egg_moves(form))
        .map(|entry| validation_key(&entry.name))
        .collect();
    let tm = collect_names(&line, |form| &form.tm_moves);
    let tutor = collect_names(&line, |form| &form.tutor_moves);
    let evo = line
        .iter()
        .flat_map(|form| form.evo_moves.iter().flat_map(|moves| moves.iter()))
        .map(|entry| validation_key(&entry.name))
        .collect::<HashSet<_>>();

    let sets = [&level_up, &egg, &tm, &tutor, &evo];
    let not_learnable: Vec<&str> = state
        .chosen_moves
        .iter()
        .map(String::as_str)
        .filter(|name| !sets.iter().any(|set| set.contains(&validation_key(name))))
        .collect();
    if !not_learnable.is_empty() {
        errors.push(format!(
            "Moves {} can't learn: {}",
            species.display_name(),
            not_learnable.join(", ")
        ));
    }

    check_move_list(
        errors,
        "Egg",
        &state.egg_moves,
        &state.locked_egg_moves,
        &egg,
        species,
    );
    check_move_list(
        errors,
        "TM",
        &state.tm_moves,
        &state.locked_tm_moves,
        &tm,
        species,
    );
    check_move_list(
        errors,
        "Tutor",
        &state.tutor_moves,
        &state.locked_tutor_moves,
        &tutor,
        species,
    );

    let mut seen = HashSet::new();
    let mut unknown = Vec::new();
    for name in state
        .chosen_moves
        .iter()
        .chain(state.egg_moves.iter())
        .chain(state.tm_moves.iter())
        .chain(state.tutor_moves.iter())
    {
        if name.trim().is_empty() || data.find_move(name).is_some() {
            continue;
        }
        // Distinct in the reference is case-insensitive but does not remove
        // colons or trim before comparing the original display strings.
        if seen.insert(name.to_lowercase()) {
            unknown.push(name.as_str());
        }
    }
    if !unknown.is_empty() {
        errors.push(format!(
            "Moves missing from moves.json: {}",
            unknown.join(", ")
        ));
    }
}

fn collect_names(
    line: &[&PokemonSpecies],
    pick: impl for<'a> Fn(&'a PokemonSpecies) -> &'a [LearnsetMove],
) -> HashSet<String> {
    line.iter()
        .flat_map(|form| pick(form).iter())
        .map(|entry| validation_key(&entry.name))
        .collect()
}

fn check_move_list(
    errors: &mut Vec<String>,
    label: &str,
    chosen: &[String],
    locked: &[String],
    allowed: &HashSet<String>,
    species: &PokemonSpecies,
) {
    let wrong: Vec<&str> = chosen
        .iter()
        .map(String::as_str)
        .filter(|name| !allowed.contains(&validation_key(name)))
        .collect();
    if !wrong.is_empty() {
        errors.push(format!(
            "{label} moves {} can't learn: {}",
            species.display_name(),
            wrong.join(", ")
        ));
    }
    let chosen_set: HashSet<String> = chosen.iter().map(|name| validation_key(name)).collect();
    let orphans: Vec<&str> = locked
        .iter()
        .map(String::as_str)
        .filter(|name| !chosen_set.contains(&validation_key(name)))
        .collect();
    if !orphans.is_empty() {
        errors.push(format!(
            "Locked {label} moves not in the {label} list: {}",
            orphans.join(", ")
        ));
    }
}

/// Learnset names may carry a `:` or extra spaces (`Tackle:`).
pub fn validation_key(name: &str) -> String {
    name.replace(':', "").trim().to_lowercase()
}

fn eq_ignore_case(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

pub fn check(state: &SheetState, data: &GameData) -> SheetIssues {
    SheetValidation::check(state, data)
}

pub fn line<'a>(species: &'a PokemonSpecies, data: &'a GameData) -> Vec<&'a PokemonSpecies> {
    SheetValidation::line(species, data)
}
