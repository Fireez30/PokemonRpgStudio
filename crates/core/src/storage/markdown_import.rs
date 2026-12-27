//! Import website and desktop Markdown character sheets.

use crate::data::{GameData, ImageResolver};
use crate::models::{MoveData, SheetRecord, Stat};
use crate::rules::SheetRules;
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::OnceLock;
use thiserror::Error;

/// A reconstructed sheet and all non-fatal recovery warnings.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkdownImportResult {
    pub sheet: SheetRecord,
    pub warnings: Vec<String>,
}

impl MarkdownImportResult {
    pub fn record(&self) -> &SheetRecord {
        &self.sheet
    }

    pub fn into_sheet(self) -> SheetRecord {
        self.sheet
    }
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum MarkdownImportError {
    #[error("Unknown Pokémon \"{0}\" — is this a sheet exported by the website?")]
    UnknownPokemon(String),
    #[error("Invalid number \"{0}\" in Pokémon sheet.")]
    InvalidNumber(String),
}

/// Rebuilds a sheet from the Markdown file exported by the website's Pokémon
/// Generator or by the desktop exporter.
#[derive(Clone, Copy, Debug, Default)]
pub struct MarkdownSheetImporter;

impl MarkdownSheetImporter {
    /// Quick check used to recognise website sheets among other Markdown files.
    pub fn looks_like_sheet(markdown: &str) -> bool {
        (contains_ignore_case(markdown, "## **Moves**")
            || contains_ignore_case(markdown, "## **Attack"))
            && stat_regex().is_match(markdown)
    }

    pub fn parse(
        markdown: &str,
        data: &GameData,
        file_name: Option<&str>,
    ) -> Result<MarkdownImportResult, MarkdownImportError> {
        let mut warnings = Vec::new();
        let text = markdown.replace("\r\n", "\n");
        let lines: Vec<&str> = text.split('\n').collect();

        // Pokémon & nickname. Regex and str offsets are bytes, and every slice
        // below is at an ASCII delimiter or regex match boundary.
        let mut title = title_regex()
            .captures(&text)
            .and_then(|captures| captures.name("name").map(|value| value.as_str()))
            .unwrap_or("")
            .trim()
            .to_owned();
        let mut nickname = String::new();
        if let Some(dash) = title.find(" — ").filter(|dash| *dash > 0) {
            nickname = title[dash + " — ".len()..].trim().to_owned();
            title = title[..dash].trim().to_owned();
        }

        let mut species = data.find_pokemon(&title);
        if species.is_none()
            && let Some(captures) = image_regex().captures(&text)
        {
            let file = percent_decode(captures.name("file").unwrap().as_str());
            species = data.pokemon.iter().find(|pokemon| {
                let website_name = ImageResolver::website_image_name(&pokemon.name);
                Path::new(&website_name)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| stem == file)
            });
        }
        if species.is_none()
            && let Some(file_name) = file_name
        {
            let stem = Path::new(file_name)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(file_name)
                .replace('_', " ");
            species = data.find_pokemon(&stem);
        }
        let Some(species) = species else {
            return Err(MarkdownImportError::UnknownPokemon(title));
        };

        let mut state = SheetRules::new_sheet(species);
        state.remaining_rolls = 0; // The nature is already decided.

        // Header fields. The first matching field name wins, then the first line.
        state.card = pick(
            &field(&lines, &["Card"]),
            SheetRules::CARDS,
            "None",
            "card",
            &mut warnings,
        );
        state.rarity = pick(
            &field(&lines, &["Rarity"]),
            SheetRules::RARITIES,
            "Normal",
            "rarity",
            &mut warnings,
        );
        let gender = field(&lines, &["Gender"]);
        if let Some(found) = SheetRules::GENDERS
            .iter()
            .find(|candidate| eq_ignore_case(candidate, &gender))
        {
            state.gender = (*found).to_owned();
        }
        if let Some(level) = first_number(&field(&lines, &["Level", "Niveau"])) {
            state.level = level.clamp(1.0, SheetRules::MAX_LEVEL as f64);
        } else {
            warnings.push("Level not found: set to 1.".to_owned());
        }
        if let Some(loyalty) = first_number(&field(&lines, &["Loyalty", "Loyauté"])) {
            // The C# Loyalty setter clamps to MinLoyalty..=MaxLoyalty (1…10);
            // route through set_loyalty so out-of-range values clamp as well
            // (Math.Round is ties-to-even on both sides).
            state.set_loyalty(loyalty.round_ties_even() as i32);
        }
        parse_nature(&field(&lines, &["Nature"]), &mut state, &mut warnings);

        // Level-up points: choose whichever interpretation (final value or
        // written terms) adds up closest to the points available at this level.
        let buffs = SheetRules::compute_stats_buff(
            &state.card,
            &state.rarity,
            &state.buffed_stat,
            &state.lowered_stat,
        );
        let mut from_final = BTreeMap::<String, i32>::new();
        let mut from_terms = BTreeMap::<String, i32>::new();
        let mut stat_lines = Vec::<String>::new();
        for captures in stat_regex().captures_iter(&text) {
            let Some(key) = SheetRules::normalize_stat_key(&captures["stat"]) else {
                continue;
            };
            let key = key.to_owned();
            if from_final.contains_key(&key) {
                continue; // First block wins (e.g. a sheet listing two forms).
            }
            let expression = captures.name("expr").unwrap().as_str();
            let terms = term_regex()
                .find_iter(expression)
                .map(|term| {
                    let normalized = term.as_str().replace(' ', "");
                    normalized
                        .trim()
                        .parse::<i32>()
                        .map_err(|_| MarkdownImportError::InvalidNumber(normalized))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let final_text = captures.name("final").unwrap().as_str();
            let final_value = final_text
                .parse::<i32>()
                .map_err(|_| MarkdownImportError::InvalidNumber(final_text.to_owned()))?;
            let stat = stat_for_key(&key).expect("normalized stat key");
            let base_stat = species.base_stat(stat);
            from_final.insert(
                key.clone(),
                final_value
                    .wrapping_sub(base_stat)
                    .wrapping_sub(buffs[&key])
                    .max(0),
            );

            let rest = terms.get(1..).unwrap_or(&[]);
            let mut candidates: Vec<i32> = rest.iter().copied().filter(|term| *term > 3).collect();
            if candidates.is_empty() {
                candidates.push(
                    rest.iter()
                        .rev()
                        .copied()
                        .find(|term| *term > 0)
                        .unwrap_or(0),
                );
            }
            from_terms.insert(key.clone(), candidates.into_iter().max().unwrap_or(0));
            stat_lines.push(format!(
                "{key} {}={final_value}",
                expression.replace(' ', "")
            ));
        }
        if !from_final.is_empty() {
            let expected = SheetRules::available_points(state.level, &BTreeMap::new());
            let gap = |points: &BTreeMap<String, i32>| {
                let sum = points.values().map(|value| i64::from(*value)).sum::<i64>();
                (i64::from(expected) - sum).abs()
            };
            let chosen = if gap(&from_final) <= gap(&from_terms) {
                from_final.clone()
            } else {
                from_terms.clone()
            };
            for (key, value) in &chosen {
                state.points_by_stat.insert(key.clone(), *value);
            }
            if gap(&chosen) != 0 {
                stat_lines.insert(
                    0,
                    "Stats on the imported sheet (level-up points to check):".to_owned(),
                );
            } else {
                stat_lines.clear();
            }
        }

        // Tables.
        let sections = split_sections(&lines);
        for row in table_rows(sections.get("abilities")) {
            let Some(name) = row.first() else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            let mut clean = name.trim().trim_end_matches('}').trim().to_owned();
            let head = clean.split('(').next().unwrap_or("").trim().to_owned();
            if data.find_ability(&clean).is_none() && is_ability_prose(&head) {
                continue;
            }
            if let Some(paren) = clean.find('(').filter(|paren| *paren > 0)
                && data.find_ability(&clean).is_none()
            {
                let bare = clean[..paren].trim().to_owned();
                warnings.push(format!("Ability \"{clean}\" imported as \"{bare}\"."));
                clean = bare;
            }

            if ability_list_contains(&species.base_abilities, &clean) {
                state.base_abilities.push(clean);
            } else if ability_list_contains(&species.advanced_abilities, &clean) {
                state.advanced_abilities.push(clean);
            } else if ability_list_contains(&species.high_abilities, &clean) {
                state.high_abilities.push(clean);
            } else if species.custom_abilities.as_ref().is_some_and(|abilities| {
                abilities
                    .values()
                    .any(|ability| eq_ignore_case(ability.name.trim(), clean.trim()))
            }) {
                state.custom_abilities.push(clean);
            } else {
                warnings.push(format!(
                    "Ability \"{clean}\" is not in {}'s list: kept as an extra ability.",
                    species.display_name()
                ));
                state.extra_abilities.push(clean);
            }
        }

        // Hand-written names: "Mud Slap" → Mud-Slap, "Safe guard" → Safeguard,
        // and "Protect (used)" → Protect.
        let mut moves_by_letters = HashMap::<String, String>::new();
        for move_data in &data.moves {
            moves_by_letters
                .entry(move_letters(&move_data.name))
                .or_insert_with(|| move_data.name.clone());
        }

        // Notes: locked move lists, held object, then free text.
        let mut notes_lines = sections.get("notes").cloned().unwrap_or_default();
        let held = notes_lines.iter().find_map(|line| {
            held_pattern()
                .captures(line.trim())
                .map(|captures| captures["v"].trim().to_owned())
        });
        if let Some(held) = held {
            state.held_object = held;
        }
        notes_lines.retain(|line| !held_pattern().is_match(line.trim()));

        let egg_names = name_list("egg", &notes_lines, data, &moves_by_letters, &mut warnings);
        let tm_names = name_list("TM", &notes_lines, data, &moves_by_letters, &mut warnings);
        let tutor_names = name_list(
            "tutor",
            &notes_lines,
            data,
            &moves_by_letters,
            &mut warnings,
        );
        state.egg_moves = egg_names
            .iter()
            .map(|name| canonical_move(name, data))
            .collect();
        state.tm_moves = tm_names
            .iter()
            .map(|name| canonical_move(name, data))
            .collect();
        state.tutor_moves = tutor_names
            .iter()
            .map(|name| canonical_move(name, data))
            .collect();

        let tutor_line = notes_lines
            .iter()
            .position(|line| starts_with_ignore_case(line.trim(), "tutor moves"));
        let free_notes = match tutor_line {
            Some(index) => notes_lines[index + 1..].to_vec(),
            None => notes_lines.clone(),
        };
        let mut notes = free_notes.join("\n").trim().to_owned();
        if tutor_line.is_none() {
            let mut move_text = Vec::new();
            for line in section_lines(&sections, "moves")
                .into_iter()
                .chain(section_lines(&sections, "attack"))
            {
                let clean = html_decode(line).replace("**", "");
                let clean = clean.trim();
                if clean.is_empty()
                    || clean.starts_with('|')
                    || starts_with_ignore_case(clean, "Tutor points")
                {
                    continue;
                }
                if starts_with_ignore_case(clean, "Tutor notes") {
                    break;
                }
                move_text.push(clean.to_owned());
            }
            if !move_text.is_empty() {
                notes = format!("{}\n\n{notes}", move_text.join("\n"))
                    .trim()
                    .to_owned();
            }
        }

        let move_section_lines: Vec<String> = section_lines(&sections, "moves")
            .into_iter()
            .chain(section_lines(&sections, "attack"))
            .map(|line| line.replace("**", "").trim().to_owned())
            .collect();
        for line in &move_section_lines {
            if let Some(captures) = tutor_points_regex().captures(line) {
                let value = captures["n"]
                    .parse::<i32>()
                    .map_err(|_| MarkdownImportError::InvalidNumber(captures["n"].to_owned()))?;
                state.tutor_points_adjustment = value - SheetRules::tutor_points(state.level);
                break;
            }
        }
        if let Some(start) = move_section_lines
            .iter()
            .position(|line| starts_with_ignore_case(line, "Tutor notes"))
        {
            state.tutor_notes = move_section_lines[start + 1..]
                .iter()
                .filter(|line| !line.starts_with('|'))
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_owned();
        }
        if !stat_lines.is_empty() {
            notes = format!("{notes}\n\n{}", stat_lines.join("\n"))
                .trim()
                .to_owned();
        }

        // Move table: | Move | Freq | AC | Type | Roll | Dmg | Range | Effect |.
        let move_rows = table_rows(sections.get("moves"))
            .into_iter()
            .chain(table_rows(sections.get("attack")));
        for row in move_rows {
            let Some(first) = row.first() else {
                continue;
            };
            let original_name = first.trim();
            if original_name.is_empty() {
                continue;
            }
            let name = match_move(original_name, data, &moves_by_letters, &mut warnings)
                .unwrap_or_else(|| original_name.to_owned());
            if row
                .iter()
                .skip(1)
                .all(|cell| cell.is_empty() || matches!(cell.as_str(), "/" | "-" | "--"))
                && data.find_move(&name).is_none()
            {
                continue;
            }
            let types = row
                .get(3)
                .map(|cell| {
                    cell.split('/')
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if name_list_contains(&egg_names, &name) {
                state.locked_egg_moves.push(name.clone());
            } else if name_list_contains(&tm_names, &name) {
                state.locked_tm_moves.push(name.clone());
            } else if name_list_contains(&tutor_names, &name) {
                state.locked_tutor_moves.push(name.clone());
            } else {
                state.chosen_moves.push(canonical_move(&name, data));
            }

            // DB buff = table roll above the roll expected with STAB.
            let table_roll = row.get(4).map(|value| value.trim()).unwrap_or("");
            let move_data = resolve_move(&name, &types, data);
            let expected = SheetRules::updated_roll(species, &BTreeMap::new(), &move_data);
            let table_db = db_of(table_roll);
            let expected_db = db_of(&expected);
            if SheetRules::can_have_db_buff(&move_data)
                && let (Some(table), Some(expected)) = (table_db, expected_db)
                && table > expected
            {
                state
                    .db_buff_by_move
                    .insert(move_data.name.clone(), table - expected);
            }
        }

        let unknown: Vec<String> = state
            .chosen_moves
            .iter()
            .filter(|name| data.find_move(name).is_none())
            .cloned()
            .collect();
        if !unknown.is_empty() {
            warnings.push(format!(
                "Moves not in the move database (kept as written): {}.",
                unknown.join(", ")
            ));
        }
        let available = SheetRules::available_points(state.level, &state.points_by_stat);
        if available != 0 {
            warnings.push(format!(
                "Level-up points don't add up ({available:+} for level {}): check them in the editor.",
                SheetRules::format_level(state.level)
            ));
        }

        let record = SheetRecord {
            nickname: if nickname.is_empty() {
                species.display_name()
            } else {
                nickname
            },
            pokemon_name: species.name.clone(),
            notes,
            state,
            ..SheetRecord::default()
        };
        Ok(MarkdownImportResult {
            sheet: record,
            warnings,
        })
    }

    pub fn parse_default(
        markdown: &str,
        data: &GameData,
    ) -> Result<MarkdownImportResult, MarkdownImportError> {
        Self::parse(markdown, data, None)
    }
}

pub fn looks_like_sheet(markdown: &str) -> bool {
    MarkdownSheetImporter::looks_like_sheet(markdown)
}

pub fn parse_markdown(
    markdown: &str,
    data: &GameData,
    file_name: Option<&str>,
) -> Result<MarkdownImportResult, MarkdownImportError> {
    MarkdownSheetImporter::parse(markdown, data, file_name)
}

pub fn parse_markdown_default(
    markdown: &str,
    data: &GameData,
) -> Result<MarkdownImportResult, MarkdownImportError> {
    MarkdownSheetImporter::parse_default(markdown, data)
}

fn parse_nature(field: &str, state: &mut crate::models::SheetState, warnings: &mut Vec<String>) {
    let compact = field
        .chars()
        .filter(|character| !character.is_whitespace() && *character != '.' && *character != '_')
        .flat_map(char::to_uppercase)
        .collect::<String>();
    let mut buffed = None;
    let mut lowered = None;
    if let Some(captures) = nature_regex().captures(&compact) {
        buffed = SheetRules::normalize_stat_key(&captures["buff"]);
        lowered = SheetRules::normalize_stat_key(&captures["low"]);
    } else if let Some(captures) = neutral_nature_regex().captures(&compact) {
        buffed = SheetRules::normalize_stat_key(&captures["stat"]);
        lowered = buffed;
    } else if let Some((buff, low)) =
        SheetRules::try_nature_stats(field.split('(').next().unwrap_or(""))
    {
        buffed = Some(buff);
        lowered = Some(low);
    } else if compact.starts_with("NEUTRAL") {
        buffed = Some("HP");
        lowered = Some("HP");
        warnings.push(
            "Neutral nature without a stat: HP chosen (a neutral nature doesn't change the stats)."
                .to_owned(),
        );
    }

    let (Some(buffed), Some(lowered)) = (buffed, lowered) else {
        warnings.push(if field.is_empty() {
            "Nature not found.".to_owned()
        } else {
            format!("Nature \"{field}\" not understood.")
        });
        return;
    };
    state.buffed_stat = buffed.to_owned();
    state.lowered_stat = lowered.to_owned();
}

fn pick(
    value: &str,
    options: &[&str],
    fallback: &str,
    label: &str,
    warnings: &mut Vec<String>,
) -> String {
    let found = options
        .iter()
        .find(|option| eq_ignore_case(option, value.trim()))
        .copied();
    if found.is_none() && !value.trim().is_empty() {
        warnings.push(format!("Unknown {label} \"{value}\": set to {fallback}."));
    }
    found.unwrap_or(fallback).to_owned()
}

fn field(lines: &[&str], names: &[&str]) -> String {
    for name in names {
        let pattern = format!(r"(?i)(?:^|\s){}\s*:(?P<v>.*)$", regex::escape(name));
        let regex = Regex::new(&pattern).expect("escaped header field regex");
        for raw in lines {
            let cleaned = raw.replace('*', "");
            let line = cleaned.trim();
            if line.starts_with('|') || line.starts_with("\\|") {
                continue;
            }
            if let Some(captures) = regex.captures(line) {
                return captures["v"].trim().to_owned();
            }
        }
    }
    String::new()
}

fn first_number(value: &str) -> Option<f64> {
    number_regex()
        .find(value)
        .and_then(|number| number.as_str().replace(',', ".").parse::<f64>().ok())
}

fn is_ability_prose(head: &str) -> bool {
    if head.is_empty()
        || ability_prose_regex().is_match(head)
        || head.contains(':')
        || head.split(' ').filter(|word| !word.is_empty()).count() > 5
        || head.ends_with('.')
    {
        return true;
    }
    head.chars()
        .next()
        .is_some_and(|first| !first.is_alphabetic() || first.is_lowercase())
}

fn ability_list_contains(list: &[crate::models::AbilityRef], name: &str) -> bool {
    list.iter()
        .any(|ability| eq_ignore_case(ability.name.trim(), name.trim()))
}

fn move_letters(value: &str) -> String {
    value
        .chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn match_move(
    name: &str,
    data: &GameData,
    moves_by_letters: &HashMap<String, String>,
    warnings: &mut Vec<String>,
) -> Option<String> {
    if let Some(found) = data.find_move(name) {
        return Some(found.name.clone());
    }
    if let Some(found) = moves_by_letters.get(&move_letters(name)) {
        return Some(found.clone());
    }
    if let Some(paren) = name.find('(').filter(|paren| *paren > 0) {
        let bare = name[..paren].trim();
        if let Some(found) = match_move(bare, data, moves_by_letters, warnings) {
            warnings.push(format!("Move \"{name}\" imported as \"{found}\"."));
            return Some(found);
        }
    }
    None
}

fn canonical_move(name: &str, data: &GameData) -> String {
    data.find_move(name)
        .map(|move_data| move_data.name.clone())
        .unwrap_or_else(|| name.to_owned())
}

fn name_list(
    kind: &str,
    lines: &[String],
    data: &GameData,
    moves_by_letters: &HashMap<String, String>,
    warnings: &mut Vec<String>,
) -> Vec<String> {
    let pattern = format!(r"(?i)^{}\s+moves?\b[^:]*:(?P<v>.*)$", regex::escape(kind));
    let regex = Regex::new(&pattern).expect("escaped move-list kind");
    for line in lines {
        let Some(captures) = regex.captures(line.trim()) else {
            continue;
        };
        return captures["v"]
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty() && !move_list_placeholder_regex().is_match(value))
            .map(|value| {
                match_move(value, data, moves_by_letters, warnings)
                    .unwrap_or_else(|| value.to_owned())
            })
            .collect();
    }
    Vec::new()
}

fn name_list_contains(list: &[String], name: &str) -> bool {
    list.iter().any(|candidate| eq_ignore_case(candidate, name))
}

fn resolve_move(name: &str, types: &[String], data: &GameData) -> MoveData {
    if let Some(found) = data.find_move(name) {
        return found.clone();
    }
    let mut placeholder = MoveData::placeholder(name);
    placeholder.types = types.to_vec();
    placeholder
}

fn db_of(roll: &str) -> Option<i32> {
    let roll = roll.trim();
    for (damage_base, candidate) in SheetRules::DAMAGE_BASE_ROLLS {
        if eq_ignore_case(candidate, roll) {
            return Some(*damage_base);
        }
    }
    SheetRules::ROLL_TO_DAMAGE_BASE
        .iter()
        .find_map(|(candidate, damage_base)| (*candidate == roll).then_some(*damage_base))
}

fn split_sections(lines: &[&str]) -> BTreeMap<String, Vec<String>> {
    let mut result = BTreeMap::<String, Vec<String>>::new();
    let mut current: Option<String> = None;
    for line in lines {
        let trimmed = line.trim();
        let mut key = None;
        if let Some(heading) = trimmed.strip_prefix("## ") {
            let cleaned = heading.replace(['*', ':'], "");
            key = Some(
                cleaned
                    .trim()
                    .split(' ')
                    .next()
                    .unwrap_or("")
                    .to_lowercase(),
            );
        } else if attack_heading_regex().is_match(trimmed) {
            key = Some("attack".to_owned());
        }
        if let Some(key) = key {
            result.entry(key.clone()).or_default();
            current = Some(key);
            continue;
        }
        if let Some(key) = &current {
            result.get_mut(key).unwrap().push((*line).to_owned());
        }
    }
    result
}

fn section_lines<'a>(sections: &'a BTreeMap<String, Vec<String>>, key: &str) -> Vec<&'a String> {
    sections
        .get(key)
        .map(|lines| lines.iter().collect())
        .unwrap_or_default()
}

fn table_rows(lines: Option<&Vec<String>>) -> Vec<Vec<String>> {
    let Some(lines) = lines else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for raw in lines {
        let mut line = raw.trim();
        if let Some(stripped) = line.strip_prefix("\\|") {
            line = stripped;
        }
        if !line.starts_with('|') || separator_row_regex().is_match(line) {
            continue;
        }
        if table_header_regex().is_match(line) {
            continue;
        }
        result.push(
            split_table_cells(line)
                .into_iter()
                .map(|cell| {
                    html_decode(
                        &cell
                            .replace("\\|", "|")
                            .replace("\\_", "_")
                            .replace("**", ""),
                    )
                    .trim()
                    .to_owned()
                })
                .collect(),
        );
    }
    result
}

fn split_table_cells(line: &str) -> Vec<String> {
    let line = line.trim_matches('|');
    let mut cells = Vec::new();
    let mut start = 0;
    let mut previous = None;
    for (index, character) in line.char_indices() {
        if character == '|' && previous != Some('\\') {
            cells.push(line[start..index].to_owned());
            start = index + 1;
        }
        previous = Some(character);
    }
    cells.push(line[start..].to_owned());
    cells
}

fn stat_for_key(key: &str) -> Option<Stat> {
    match key {
        "HP" => Some(Stat::HP),
        "ATK" => Some(Stat::ATK),
        "DEF" => Some(Stat::DEF),
        "SPATK" => Some(Stat::SPATK),
        "SPDEF" => Some(Stat::SPDEF),
        "SPD" => Some(Stat::SPD),
        _ => None,
    }
}

fn eq_ignore_case(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

fn contains_ignore_case(value: &str, needle: &str) -> bool {
    value.to_lowercase().contains(&needle.to_lowercase())
}

fn starts_with_ignore_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2]))
        {
            output.push(high * 16 + low);
            index += 3;
            continue;
        }
        output.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn html_decode(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(ampersand) = rest.find('&') {
        output.push_str(&rest[..ampersand]);
        let entity = &rest[ampersand..];
        let Some(semicolon) = entity.find(';') else {
            output.push_str(entity);
            return output;
        };
        let candidate = &entity[1..semicolon];
        let decoded = if let Some(hexadecimal) = candidate
            .strip_prefix("#x")
            .or_else(|| candidate.strip_prefix("#X"))
        {
            u32::from_str_radix(hexadecimal, 16)
                .ok()
                .and_then(char::from_u32)
                .map(|character| character.to_string())
        } else if let Some(decimal) = candidate.strip_prefix('#') {
            decimal
                .parse::<u32>()
                .ok()
                .and_then(char::from_u32)
                .map(|character| character.to_string())
        } else {
            named_entity(candidate).map(str::to_owned)
        };
        if let Some(decoded) = decoded {
            output.push_str(&decoded);
            rest = &entity[semicolon + 1..];
        } else {
            output.push('&');
            rest = &entity[1..];
        }
    }
    output.push_str(rest);
    output
}

// HTML 4 entities plus apos, matching WebUtility.HtmlDecode (253 entries).
static HTML_ENTITIES: &[(&str, &str)] = &[
    ("AElig", "Æ"),
    ("Aacute", "Á"),
    ("Acirc", "Â"),
    ("Agrave", "À"),
    ("Alpha", "Α"),
    ("Aring", "Å"),
    ("Atilde", "Ã"),
    ("Auml", "Ä"),
    ("Beta", "Β"),
    ("Ccedil", "Ç"),
    ("Chi", "Χ"),
    ("Dagger", "‡"),
    ("Delta", "Δ"),
    ("ETH", "Ð"),
    ("Eacute", "É"),
    ("Ecirc", "Ê"),
    ("Egrave", "È"),
    ("Epsilon", "Ε"),
    ("Eta", "Η"),
    ("Euml", "Ë"),
    ("Gamma", "Γ"),
    ("Iacute", "Í"),
    ("Icirc", "Î"),
    ("Igrave", "Ì"),
    ("Iota", "Ι"),
    ("Iuml", "Ï"),
    ("Kappa", "Κ"),
    ("Lambda", "Λ"),
    ("Mu", "Μ"),
    ("Ntilde", "Ñ"),
    ("Nu", "Ν"),
    ("OElig", "Œ"),
    ("Oacute", "Ó"),
    ("Ocirc", "Ô"),
    ("Ograve", "Ò"),
    ("Omega", "Ω"),
    ("Omicron", "Ο"),
    ("Oslash", "Ø"),
    ("Otilde", "Õ"),
    ("Ouml", "Ö"),
    ("Phi", "Φ"),
    ("Pi", "Π"),
    ("Prime", "″"),
    ("Psi", "Ψ"),
    ("Rho", "Ρ"),
    ("Scaron", "Š"),
    ("Sigma", "Σ"),
    ("THORN", "Þ"),
    ("Tau", "Τ"),
    ("Theta", "Θ"),
    ("Uacute", "Ú"),
    ("Ucirc", "Û"),
    ("Ugrave", "Ù"),
    ("Upsilon", "Υ"),
    ("Uuml", "Ü"),
    ("Xi", "Ξ"),
    ("Yacute", "Ý"),
    ("Yuml", "Ÿ"),
    ("Zeta", "Ζ"),
    ("aacute", "á"),
    ("acirc", "â"),
    ("acute", "´"),
    ("aelig", "æ"),
    ("agrave", "à"),
    ("alefsym", "ℵ"),
    ("alpha", "α"),
    ("amp", "&"),
    ("and", "∧"),
    ("ang", "∠"),
    ("apos", "'"),
    ("aring", "å"),
    ("asymp", "≈"),
    ("atilde", "ã"),
    ("auml", "ä"),
    ("bdquo", "„"),
    ("beta", "β"),
    ("brvbar", "¦"),
    ("bull", "•"),
    ("cap", "∩"),
    ("ccedil", "ç"),
    ("cedil", "¸"),
    ("cent", "¢"),
    ("chi", "χ"),
    ("circ", "ˆ"),
    ("clubs", "♣"),
    ("cong", "≅"),
    ("copy", "©"),
    ("crarr", "↵"),
    ("cup", "∪"),
    ("curren", "¤"),
    ("dArr", "⇓"),
    ("dagger", "†"),
    ("darr", "↓"),
    ("deg", "°"),
    ("delta", "δ"),
    ("diams", "♦"),
    ("divide", "÷"),
    ("eacute", "é"),
    ("ecirc", "ê"),
    ("egrave", "è"),
    ("empty", "∅"),
    ("emsp", " "),
    ("ensp", " "),
    ("epsilon", "ε"),
    ("equiv", "≡"),
    ("eta", "η"),
    ("eth", "ð"),
    ("euml", "ë"),
    ("euro", "€"),
    ("exist", "∃"),
    ("fnof", "ƒ"),
    ("forall", "∀"),
    ("frac12", "½"),
    ("frac14", "¼"),
    ("frac34", "¾"),
    ("frasl", "⁄"),
    ("gamma", "γ"),
    ("ge", "≥"),
    ("gt", ">"),
    ("hArr", "⇔"),
    ("harr", "↔"),
    ("hearts", "♥"),
    ("hellip", "…"),
    ("iacute", "í"),
    ("icirc", "î"),
    ("iexcl", "¡"),
    ("igrave", "ì"),
    ("image", "ℑ"),
    ("infin", "∞"),
    ("int", "∫"),
    ("iota", "ι"),
    ("iquest", "¿"),
    ("isin", "∈"),
    ("iuml", "ï"),
    ("kappa", "κ"),
    ("lArr", "⇐"),
    ("lambda", "λ"),
    ("lang", "〈"),
    ("laquo", "«"),
    ("larr", "←"),
    ("lceil", "⌈"),
    ("ldquo", "“"),
    ("le", "≤"),
    ("lfloor", "⌊"),
    ("lowast", "∗"),
    ("loz", "◊"),
    ("lrm", "‎"),
    ("lsaquo", "‹"),
    ("lsquo", "‘"),
    ("lt", "<"),
    ("macr", "¯"),
    ("mdash", "—"),
    ("micro", "µ"),
    ("middot", "·"),
    ("minus", "−"),
    ("mu", "μ"),
    ("nabla", "∇"),
    ("nbsp", " "),
    ("ndash", "–"),
    ("ne", "≠"),
    ("ni", "∋"),
    ("not", "¬"),
    ("notin", "∉"),
    ("nsub", "⊄"),
    ("ntilde", "ñ"),
    ("nu", "ν"),
    ("oacute", "ó"),
    ("ocirc", "ô"),
    ("oelig", "œ"),
    ("ograve", "ò"),
    ("oline", "‾"),
    ("omega", "ω"),
    ("omicron", "ο"),
    ("oplus", "⊕"),
    ("or", "∨"),
    ("ordf", "ª"),
    ("ordm", "º"),
    ("oslash", "ø"),
    ("otilde", "õ"),
    ("otimes", "⊗"),
    ("ouml", "ö"),
    ("para", "¶"),
    ("part", "∂"),
    ("permil", "‰"),
    ("perp", "⊥"),
    ("phi", "φ"),
    ("pi", "π"),
    ("piv", "ϖ"),
    ("plusmn", "±"),
    ("pound", "£"),
    ("prime", "′"),
    ("prod", "∏"),
    ("prop", "∝"),
    ("psi", "ψ"),
    ("quot", "\""),
    ("rArr", "⇒"),
    ("radic", "√"),
    ("rang", "〉"),
    ("raquo", "»"),
    ("rarr", "→"),
    ("rceil", "⌉"),
    ("rdquo", "”"),
    ("real", "ℜ"),
    ("reg", "®"),
    ("rfloor", "⌋"),
    ("rho", "ρ"),
    ("rlm", "‏"),
    ("rsaquo", "›"),
    ("rsquo", "’"),
    ("sbquo", "‚"),
    ("scaron", "š"),
    ("sdot", "⋅"),
    ("sect", "§"),
    ("shy", "\u{AD}"),
    ("sigma", "σ"),
    ("sigmaf", "ς"),
    ("sim", "∼"),
    ("spades", "♠"),
    ("sub", "⊂"),
    ("sube", "⊆"),
    ("sum", "∑"),
    ("sup", "⊃"),
    ("sup1", "¹"),
    ("sup2", "²"),
    ("sup3", "³"),
    ("supe", "⊇"),
    ("szlig", "ß"),
    ("tau", "τ"),
    ("there4", "∴"),
    ("theta", "θ"),
    ("thetasym", "ϑ"),
    ("thinsp", " "),
    ("thorn", "þ"),
    ("tilde", "˜"),
    ("times", "×"),
    ("trade", "™"),
    ("uArr", "⇑"),
    ("uacute", "ú"),
    ("uarr", "↑"),
    ("ucirc", "û"),
    ("ugrave", "ù"),
    ("uml", "¨"),
    ("upsih", "ϒ"),
    ("upsilon", "υ"),
    ("uuml", "ü"),
    ("weierp", "℘"),
    ("xi", "ξ"),
    ("yacute", "ý"),
    ("yen", "¥"),
    ("yuml", "ÿ"),
    ("zeta", "ζ"),
    ("zwj", "‍"),
    ("zwnj", "‌"),
];

fn named_entity(name: &str) -> Option<&'static str> {
    HTML_ENTITIES
        .iter()
        .find_map(|(candidate, value)| (*candidate == name).then_some(*value))
}
fn title_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"(?m)^#\s+(?P<name>.+?)\s*$").unwrap())
}

fn stat_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"(?i)\*\*Max\s+(?P<stat>[A-Za-z. ]+?)\s*:?\s*\*\*\s*:?\s*(?P<expr>-?\s*\d+(?:\s*[+-]\s*\d+)*)\s*=\s*(?:\*\*)?\s*(?P<final>-?\d+)").unwrap()
    })
}

fn term_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"[+-]?\s*\d+").unwrap())
}

fn nature_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"(?i)\(\+(?P<buff>[A-Z]+)/?-(?P<low>[A-Z]+)\)").unwrap())
}

fn neutral_nature_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"(?i)^NEUTRAL\((?P<stat>[A-Z]+)\)").unwrap())
}

fn number_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"\d+(?:[.,]\d+)?").unwrap())
}

fn ability_prose_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(
            r"(?i)^(Keywords?|Trigger|Effect|Bonus|Target|Connection|Condition|Frequency|Note)\b",
        )
        .unwrap()
    })
}

fn image_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"(?i)/images/(?P<file>[^)\s]+)\.png").unwrap())
}

fn held_pattern() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"(?i)^(object|item)\s+held\s*:(?P<v>.*)$").unwrap())
}

fn move_list_placeholder_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"(?i)^(none|todo|\?+|/|-+)$").unwrap())
}

fn tutor_points_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"(?i)^Tutor points\s*[=:]\s*(?P<n>-?\d+)").unwrap())
}

fn attack_heading_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"(?i)^\*\*\s*Attacks?\b").unwrap())
}

fn separator_row_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"^\|[\s\-:|]+\|?$").unwrap())
}

fn table_header_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(
            r"(?i)^\|\s*(\*\*)?\s*(Moves?|Abilit(y|ies)|Capabilit(y|ies)|Skills?)\s*(\*\*)?\s*\|",
        )
        .unwrap()
    })
}
