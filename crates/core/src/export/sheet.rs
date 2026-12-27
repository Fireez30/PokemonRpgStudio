//! Character-sheet snapshots and Markdown/HTML export formats.

use crate::data::{GameData, ImageResolver};
use crate::models::{AbilityData, Formatting, MoveData, PokemonSpecies, SheetState, Stat};
use crate::rules::SheetRules;
use std::borrow::Borrow;
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

pub const DEFAULT_IMAGE_BASE_URL: &str = "https://faeresdev.site";

const STAT_ROWS: [(&str, Stat, &str); 6] = [
    ("HP", Stat::HP, "HP"),
    ("ATK", Stat::ATK, "ATK"),
    ("DEF", Stat::DEF, "DEF"),
    ("SPATK", Stat::SPATK, "SPATK"),
    ("SPDEF", Stat::SPDEF, "SPDEF"),
    ("SPEED", Stat::SPD, "SPD"),
];

const MOVE_MARKDOWN_HEADER: &str = "| **Move**    | **Freq**         | **AC**    | **Type**    | **Roll**    | **Dmg. Type**      | **Range**    | **Special Effect** |\n";
const MOVE_HTML_HEADER: &str = "<tr><th>Move</th><th>Freq</th><th>AC</th><th>Type</th><th>Roll</th><th>Dmg Type</th><th>Range</th><th>Special Effect</th></tr>";
const HTML_TABLE: &str = "<table border=\"1\" style=\"border-collapse:collapse\">";

/// Everything needed to print a sheet, computed once.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetSnapshot {
    pub species: PokemonSpecies,
    pub state: SheetState,
    pub notes: String,
    pub nickname: String,
    pub buffs: BTreeMap<String, i32>,
    pub final_stats: BTreeMap<String, i32>,
    pub sheet_moves: Vec<MoveData>,
    pub abilities: Vec<AbilityData>,
    pub nature: String,
}

impl SheetSnapshot {
    /// Compute a printable snapshot. Owned and borrowed states/species are both
    /// accepted; the snapshot owns its clones so later editor changes do not
    /// alter an in-progress export.
    pub fn create(
        state: impl Borrow<SheetState>,
        species: impl Borrow<PokemonSpecies>,
        data: impl Borrow<GameData>,
        notes: impl Into<String>,
        nickname: impl Into<String>,
    ) -> Self {
        let state = state.borrow();
        let species = species.borrow();
        let data = data.borrow();

        let mut seen_abilities = HashSet::new();
        let mut abilities = Vec::new();
        for name in state
            .base_abilities
            .iter()
            .chain(state.advanced_abilities.iter())
            .chain(state.high_abilities.iter())
            .chain(state.custom_abilities.iter())
            .chain(state.extra_abilities.iter())
        {
            if !seen_abilities.insert(name.to_lowercase()) || name.trim().is_empty() {
                continue;
            }
            abilities.push(
                data.find_ability(name)
                    .cloned()
                    .unwrap_or_else(|| AbilityData {
                        name: name.clone(),
                        effect: Some(String::new()),
                        ..AbilityData::default()
                    }),
            );
        }

        Self {
            buffs: SheetRules::compute_stats_buff(
                &state.card,
                &state.rarity,
                &state.buffed_stat,
                &state.lowered_stat,
            ),
            final_stats: SheetRules::compute_final_stats(
                species,
                &state.card,
                &state.rarity,
                &state.buffed_stat,
                &state.lowered_stat,
                &state.points_by_stat,
            ),
            sheet_moves: SheetRules::pick_moves(state, species, |name| data.find_move(name)),
            nature: SheetRules::nature_name(&state.buffed_stat, &state.lowered_stat),
            species: species.clone(),
            state: state.clone(),
            notes: notes.into(),
            nickname: nickname.into(),
            abilities,
        }
    }

    /// Equivalent of the reference method's omitted `notes` and `nickname`
    /// optional arguments.
    pub fn create_default(
        state: impl Borrow<SheetState>,
        species: impl Borrow<PokemonSpecies>,
        data: impl Borrow<GameData>,
    ) -> Self {
        Self::create(state, species, data, "", "")
    }

    pub fn hit_points(&self) -> i32 {
        SheetRules::hit_points(self.state.level, self.final_stats["HP"])
    }

    pub fn phys_evade(&self) -> i32 {
        SheetRules::evade(self.final_stats["DEF"])
    }

    pub fn spec_evade(&self) -> i32 {
        SheetRules::evade(self.final_stats["SPDEF"])
    }

    pub fn speed_evade(&self) -> i32 {
        SheetRules::evade(self.final_stats["SPD"])
    }

    pub fn tutor_points(&self) -> i32 {
        SheetRules::tutor_points_with_adjustment(
            self.state.level,
            self.state.tutor_points_adjustment,
        )
    }
}

/// Produces the Markdown and HTML ("Google Doc") versions of a sheet.
#[derive(Clone, Copy, Debug, Default)]
pub struct SheetExporter;

impl SheetExporter {
    pub const DEFAULT_IMAGE_BASE_URL: &'static str = DEFAULT_IMAGE_BASE_URL;

    pub fn image_url(image_base_url: &str, pokemon_name: &str) -> String {
        format!(
            "{}/images/{}",
            image_base_url.trim_end_matches('/'),
            ImageResolver::website_image_name(pokemon_name)
        )
    }

    pub fn to_markdown(snapshot: &SheetSnapshot, image_base_url: &str) -> String {
        let mut output = String::new();
        let state = &snapshot.state;
        let species = &snapshot.species;

        writeln!(
            output,
            "![]({})",
            Self::image_url(image_base_url, &species.name)
        )
        .unwrap();
        write!(output, "# {}", Formatting::capitalize(&species.name)).unwrap();
        if !snapshot.nickname.trim().is_empty()
            && !eq_ignore_case(&snapshot.nickname, &species.name)
        {
            write!(output, " — {}", snapshot.nickname).unwrap();
        }
        output.push('\n');
        writeln!(output, "Card: {}", state.card).unwrap();
        writeln!(output, "Gender: {}", state.gender).unwrap();
        output.push_str("Item: \n");
        writeln!(output, "Nature: {}", snapshot.nature).unwrap();
        writeln!(output, "Level: {}", SheetRules::format_level(state.level)).unwrap();
        writeln!(output, "Loyalty: {}", state.loyalty).unwrap();
        writeln!(output, "Type: {}", species.pokemon_types.join(",")).unwrap();
        writeln!(output, "Rarity: {}", state.rarity).unwrap();
        writeln!(output, "Weight: {}", option_text(species.weight.as_deref())).unwrap();
        writeln!(
            output,
            "Height: {}\n",
            option_text(species.height.as_deref())
        )
        .unwrap();

        output.push_str("## **Abilities**\n\n| **Ability** | **Effect** |\n| ---------------- | ------------------ |\n");
        for ability in &snapshot.abilities {
            writeln!(
                output,
                "| {} |  {} | ",
                markdown_cell(ability.name.as_str()),
                markdown_cell(option_text(ability.effect.as_deref()))
            )
            .unwrap();
        }
        output.push_str("\n\n");

        output.push_str("## **Capabilities**\n\n| **Capability** | **Value** |\n| ---------------- | ------------------ |\n");
        for capability in species
            .capabilities
            .iter()
            .filter(|capability| !capability.name.is_empty())
        {
            writeln!(
                output,
                "| {} | {} | ",
                markdown_cell(&capability.name),
                markdown_cell(option_text(capability.value.as_deref()))
            )
            .unwrap();
        }
        output.push_str("\n\n");

        output.push_str("## **Skills**\n\n| **Skill** | **Roll** |\n| ---------------- | ------------------ |\n");
        for skill in species.skills.iter().filter(|skill| !skill.name.is_empty()) {
            writeln!(
                output,
                "| {} | {} | ",
                markdown_cell(&skill.name),
                markdown_cell(option_text(skill.roll.as_deref()))
            )
            .unwrap();
        }
        output.push_str("\n\n");

        output.push_str("## **Stats**\n\n");
        writeln!(
            output,
            "| **Hit Points Max :{}**                           | **Hit Points: {}/{}** |",
            snapshot.hit_points(),
            snapshot.hit_points(),
            snapshot.hit_points()
        )
        .unwrap();
        output.push_str("|-------------------------------------------------------------|---------------------------------------------|\n");
        for (label, stat, key) in STAT_ROWS {
            writeln!(
                output,
                "| **Max {label}**: {}              | **Current {label}**:{}                 |",
                stat_formula(snapshot, stat, key),
                snapshot.final_stats[key]
            )
            .unwrap();
        }
        output.push('\n');
        output.push_str(
            "| **Derived stats** |                |\n|-------------------|----------------|\n",
        );
        writeln!(
            output,
            "| Phys Evade        | {}    |",
            snapshot.phys_evade()
        )
        .unwrap();
        writeln!(
            output,
            "| Spec Evade        | {}    |",
            snapshot.spec_evade()
        )
        .unwrap();
        writeln!(
            output,
            "| Speed Evade       | {}  |",
            snapshot.speed_evade()
        )
        .unwrap();
        output.push_str("| Injuries          | 0     |\n\n");
        output.push_str("*Pokémon Hit Points = Pokémon Level + (HP x3) + 10*\n\n");

        output.push_str("## **Moves** :\n\n");
        output.push_str(MOVE_MARKDOWN_HEADER);
        output.push_str("|-------------|------------------|-----------|-------------|-------------|--------------------|--------------|-------------------|\n");
        let mut added = 0_usize;
        let mut split = false;
        for move_data in &snapshot.sheet_moves {
            if added == SheetRules::FIRST_TABLE_MOVES {
                split_markdown_move_table(&mut output);
                split = true;
            }
            writeln!(
                output,
                "|{}|{}|{}|{}|{}|{}|{}|{}|",
                markdown_cell(&move_data.name),
                markdown_cell(option_text(move_data.frequency.as_deref())),
                markdown_cell(&move_ac(move_data)),
                move_types(move_data),
                move_roll(move_data),
                SheetRules::format_class(move_data.move_class.as_deref()),
                markdown_cell(option_text(move_data.range.as_deref())),
                markdown_cell(option_text(move_data.effect.as_deref()))
            )
            .unwrap();
            added += 1;
        }
        while added < SheetRules::MIN_SHEET_ROWS {
            if added == SheetRules::FIRST_TABLE_MOVES && !split {
                split_markdown_move_table(&mut output);
            }
            output.push_str("|               |   |   |   |   |   |   |   |\n");
            added += 1;
        }
        output.push('\n');
        writeln!(output, "Tutor points = {}\n", snapshot.tutor_points()).unwrap();
        if !state.tutor_notes.trim().is_empty() {
            write!(output, "Tutor notes :\n{}\n\n", state.tutor_notes.trim()).unwrap();
        }
        output.push('\n');
        output.push_str("## **Notes**\n\n");
        if !state.held_object.trim().is_empty() {
            writeln!(output, "object held : {}", one_line(&state.held_object)).unwrap();
        }
        writeln!(output, "egg moves : {}", names_or_none(&state.egg_moves)).unwrap();
        writeln!(output, "TM moves : {}", names_or_none(&state.tm_moves)).unwrap();
        writeln!(
            output,
            "tutor moves : {}",
            names_or_none(&state.tutor_moves)
        )
        .unwrap();
        if !snapshot.notes.trim().is_empty() {
            write!(output, "\n\n{}", snapshot.notes.trim()).unwrap();
        }
        output
    }

    pub fn to_markdown_default(snapshot: &SheetSnapshot) -> String {
        Self::to_markdown(snapshot, DEFAULT_IMAGE_BASE_URL)
    }

    /// HTML fragment pasted into Google Docs / Word (website "Copy google doc
    /// version").
    pub fn to_html_fragment(snapshot: &SheetSnapshot, image_base_url: &str) -> String {
        let mut output = String::new();
        let state = &snapshot.state;
        let species = &snapshot.species;

        write!(
            output,
            "<img src=\"{}\" width=\"200\">",
            html_encode(&Self::image_url(image_base_url, &species.name))
        )
        .unwrap();
        write!(
            output,
            "<h1>{}</h1>",
            html_encode(&Formatting::capitalize(&species.name))
        )
        .unwrap();
        write!(
            output,
            "<p>Card: {}<br>Gender: {}<br>Item:<br>Nature: {}<br>Level: {}<br>Loyalty: {}<br>Type: {}<br>Rarity: {}<br>Weight: {}<br>Height: {}</p>",
            html_encode(&state.card),
            html_encode(&state.gender),
            html_encode(&snapshot.nature),
            SheetRules::format_level(state.level),
            state.loyalty,
            html_encode(&species.pokemon_types.join(",")),
            html_encode(&state.rarity),
            html_encode(option_text(species.weight.as_deref())),
            html_encode(option_text(species.height.as_deref()))
        )
        .unwrap();

        output.push_str("<h2>Abilities</h2>");
        output.push_str(HTML_TABLE);
        output.push_str("<tr><th>Ability</th><th>Effect</th></tr>");
        for ability in &snapshot.abilities {
            write!(
                output,
                "<tr><td>{}</td><td>{}</td></tr>",
                html_encode(&ability.name),
                html_encode(option_text(ability.effect.as_deref())).replace('\n', "<br>")
            )
            .unwrap();
        }
        output.push_str("</table>");

        output.push_str("<h2>Capabilities</h2>");
        output.push_str(HTML_TABLE);
        output.push_str("<tr><th>Capability</th><th>Value</th></tr>");
        for capability in species
            .capabilities
            .iter()
            .filter(|capability| !capability.name.is_empty())
        {
            write!(
                output,
                "<tr><td>{}</td><td>{}</td></tr>",
                html_encode(&capability.name),
                html_encode(option_text(capability.value.as_deref()))
            )
            .unwrap();
        }
        output.push_str("</table>");

        output.push_str("<h2>Skills</h2>");
        output.push_str(HTML_TABLE);
        output.push_str("<tr><th>Skill</th><th>Roll</th></tr>");
        for skill in species.skills.iter().filter(|skill| !skill.name.is_empty()) {
            write!(
                output,
                "<tr><td>{}</td><td>{}</td></tr>",
                html_encode(&skill.name),
                html_encode(option_text(skill.roll.as_deref()))
            )
            .unwrap();
        }
        output.push_str("</table>");

        output.push_str("<h2>Stats</h2>");
        output.push_str(HTML_TABLE);
        write!(
            output,
            "<tr><td><b>Hit Points Max: {0}</b></td><td><b>Hit Points: {0}/{0}</b></td></tr>",
            snapshot.hit_points()
        )
        .unwrap();
        for (label, stat, key) in STAT_ROWS {
            write!(
                output,
                "<tr><td><b>Max {label}</b>: {}</td><td><b>Current {label}</b>: {}</td></tr>",
                stat_formula(snapshot, stat, key),
                snapshot.final_stats[key]
            )
            .unwrap();
        }
        output.push_str("</table>");

        output.push_str("<h3>Derived Stats</h3>");
        output.push_str(HTML_TABLE);
        write!(
            output,
            "<tr><td>Phys Evade</td><td>{}</td></tr><tr><td>Spec Evade</td><td>{}</td></tr><tr><td>Speed Evade</td><td>{}</td></tr><tr><td>Injuries</td><td>0</td></tr></table>",
            snapshot.phys_evade(),
            snapshot.spec_evade(),
            snapshot.speed_evade()
        )
        .unwrap();

        output.push_str("<h2>Moves</h2>");
        output.push_str(HTML_TABLE);
        output.push_str(MOVE_HTML_HEADER);
        let mut added = 0_usize;
        for move_data in &snapshot.sheet_moves {
            if added == SheetRules::FIRST_TABLE_MOVES {
                split_html_move_table(&mut output);
            }
            write!(
                output,
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                html_encode(&move_data.name),
                html_encode(option_text(move_data.frequency.as_deref())),
                html_encode(&move_ac(move_data)),
                html_encode(&move_types(move_data)),
                html_encode(&move_roll(move_data)),
                html_encode(SheetRules::format_class(move_data.move_class.as_deref())),
                html_encode(option_text(move_data.range.as_deref())),
                html_encode(option_text(move_data.effect.as_deref()))
            )
            .unwrap();
            added += 1;
        }
        while added < SheetRules::MIN_SHEET_ROWS {
            if added == SheetRules::FIRST_TABLE_MOVES {
                split_html_move_table(&mut output);
            }
            output.push_str(
                "<tr><td></td><td></td><td></td><td></td><td></td><td></td><td></td><td></td></tr>",
            );
            added += 1;
        }
        output.push_str("</table>");

        write!(
            output,
            "<p><b>Tutor points:</b> {}</p>",
            snapshot.tutor_points()
        )
        .unwrap();
        if !state.tutor_notes.trim().is_empty() {
            write!(
                output,
                "<p><b>Tutor notes:</b><br>{}</p>",
                html_encode(state.tutor_notes.trim()).replace('\n', "<br>")
            )
            .unwrap();
        }
        output.push_str("<h2>Notes</h2>");
        if !state.held_object.trim().is_empty() {
            write!(
                output,
                "<p><b>Object held:</b> {}</p>",
                html_encode(state.held_object.trim()).replace('\n', "<br>")
            )
            .unwrap();
        }
        write!(
            output,
            "<p>Egg moves: {}</p>",
            html_encode(&names_or_none(&state.egg_moves).replace(',', ", "))
        )
        .unwrap();
        write!(
            output,
            "<p>TM moves: {}</p>",
            html_encode(&names_or_none(&state.tm_moves).replace(',', ", "))
        )
        .unwrap();
        write!(
            output,
            "<p>Tutor moves: {}</p>",
            html_encode(&names_or_none(&state.tutor_moves).replace(',', ", "))
        )
        .unwrap();
        if !snapshot.notes.trim().is_empty() {
            write!(
                output,
                "<p>{}</p>",
                html_encode(snapshot.notes.trim()).replace('\n', "<br>")
            )
            .unwrap();
        }
        output
    }

    pub fn to_html_fragment_default(snapshot: &SheetSnapshot) -> String {
        Self::to_html_fragment(snapshot, DEFAULT_IMAGE_BASE_URL)
    }

    /// Full standalone HTML document for "Export HTML" and printing.
    pub fn to_html_document(snapshot: &SheetSnapshot, image_base_url: &str) -> String {
        let title = if snapshot.nickname.trim().is_empty() {
            Formatting::capitalize(&snapshot.species.name)
        } else {
            snapshot.nickname.clone()
        };
        format!(
            "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{}</title><style>body{{font-family:sans-serif;color:#111;max-width:960px;margin:24px auto;padding:0 16px}}td,th{{padding:4px 8px;vertical-align:top}}table{{margin-bottom:12px}}</style></head><body>{}</body></html>",
            html_encode(&title),
            Self::to_html_fragment(snapshot, image_base_url)
        )
    }

    pub fn to_html_document_default(snapshot: &SheetSnapshot) -> String {
        Self::to_html_document(snapshot, DEFAULT_IMAGE_BASE_URL)
    }

    /// Wrap an HTML fragment in the Windows `HTML Format` clipboard envelope.
    /// All offsets are UTF-8 byte offsets, not Rust string indices or chars.
    pub fn to_windows_clipboard_html(fragment: &str) -> String {
        fn header(
            start_html: usize,
            end_html: usize,
            start_fragment: usize,
            end_fragment: usize,
        ) -> String {
            format!(
                "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_fragment:010}\r\nEndFragment:{end_fragment:010}\r\n"
            )
        }

        const PRE: &str = "<html><body>\r\n<!--StartFragment-->";
        const POST: &str = "<!--EndFragment-->\r\n</body></html>";
        let start_html = header(0, 0, 0, 0).len();
        let start_fragment = start_html + PRE.len();
        let end_fragment = start_fragment + fragment.len();
        let end_html = end_fragment + POST.len();
        let mut output = header(start_html, end_html, start_fragment, end_fragment);
        output.push_str(PRE);
        output.push_str(fragment);
        output.push_str(POST);
        output
    }
}

pub fn image_url(image_base_url: &str, pokemon_name: &str) -> String {
    SheetExporter::image_url(image_base_url, pokemon_name)
}

pub fn to_markdown(snapshot: &SheetSnapshot, image_base_url: &str) -> String {
    SheetExporter::to_markdown(snapshot, image_base_url)
}

pub fn to_markdown_default(snapshot: &SheetSnapshot) -> String {
    SheetExporter::to_markdown_default(snapshot)
}

pub fn to_html_fragment(snapshot: &SheetSnapshot, image_base_url: &str) -> String {
    SheetExporter::to_html_fragment(snapshot, image_base_url)
}

pub fn to_html_fragment_default(snapshot: &SheetSnapshot) -> String {
    SheetExporter::to_html_fragment_default(snapshot)
}

pub fn to_html_document(snapshot: &SheetSnapshot, image_base_url: &str) -> String {
    SheetExporter::to_html_document(snapshot, image_base_url)
}

pub fn to_html_document_default(snapshot: &SheetSnapshot) -> String {
    SheetExporter::to_html_document_default(snapshot)
}

pub fn to_windows_clipboard_html(fragment: &str) -> String {
    SheetExporter::to_windows_clipboard_html(fragment)
}

fn option_text(value: Option<&str>) -> &str {
    value.unwrap_or("")
}

fn eq_ignore_case(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

fn move_types(move_data: &MoveData) -> String {
    move_data
        .types
        .iter()
        .map(|value| value.trim())
        .collect::<Vec<_>>()
        .join(" /")
        .trim()
        .to_owned()
}

fn move_roll(move_data: &MoveData) -> String {
    let roll = option_text(move_data.roll.as_deref());
    roll.split('/').next().unwrap_or("").to_owned()
}

fn move_ac(move_data: &MoveData) -> String {
    let ac = option_text(move_data.ac.as_deref());
    if ac.eq_ignore_ascii_case("none") {
        "/".to_owned()
    } else {
        ac.to_owned()
    }
}

fn stat_formula(snapshot: &SheetSnapshot, stat: Stat, key: &str) -> String {
    format!(
        "{}+{}+{}={}",
        snapshot.species.base_stat(stat),
        snapshot.buffs[key],
        snapshot.state.points(stat),
        snapshot.final_stats[key]
    )
    .replace("+-", "-")
}

fn names_or_none(names: &[String]) -> String {
    if names.is_empty() {
        "None".to_owned()
    } else {
        names.join(",")
    }
}

fn markdown_cell(value: &str) -> String {
    value
        .replace('|', "\\|")
        .replace('\r', "")
        .replace('\n', "<br>")
}

fn html_encode(value: &str) -> String {
    // System.Net.WebUtility.HtmlEncode on the reference's net10.0 target:
    // five ASCII escapes, decimal entities for U+00A0..U+00FF, and decimal
    // entities for valid UTF-16 surrogate pairs (Rust chars > U+FFFF).
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&#39;"),
            '\u{00a0}'..='\u{00ff}' => {
                write!(output, "&#{};", character as u32).unwrap();
            }
            _ if character as u32 > 0xffff => {
                write!(output, "&#{};", character as u32).unwrap();
            }
            _ => output.push(character),
        }
    }
    output
}

fn one_line(value: &str) -> String {
    value
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn split_markdown_move_table(output: &mut String) {
    output.push('\n');
    output.push_str(MOVE_MARKDOWN_HEADER);
    output.push_str("|---------------|---|---|---|---|---|---|---|\n");
}

fn split_html_move_table(output: &mut String) {
    output.push_str("</table><br>");
    output.push_str(HTML_TABLE);
    output.push_str(MOVE_HTML_HEADER);
}
