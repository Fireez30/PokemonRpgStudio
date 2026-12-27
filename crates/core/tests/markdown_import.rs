use pokemon_rpg_studio_core::data::GameData;
use pokemon_rpg_studio_core::models::{AbilityData, AbilityRef, MoveData, PokemonSpecies};
use pokemon_rpg_studio_core::rules::SheetRules;
use pokemon_rpg_studio_core::storage::{MarkdownImportError, MarkdownSheetImporter};

fn move_data(name: &str, types: &[&str], damage_base: i32, roll: &str, class: &str) -> MoveData {
    MoveData {
        name: name.to_owned(),
        types: types.iter().map(|value| (*value).to_owned()).collect(),
        frequency: Some("At-Will".to_owned()),
        ac: Some("2".to_owned()),
        damage_base,
        roll: Some(roll.to_owned()),
        move_class: Some(class.to_owned()),
        range: Some("Short".to_owned()),
        effect: Some(String::new()),
        ..MoveData::default()
    }
}

fn bulbasaur() -> PokemonSpecies {
    PokemonSpecies {
        name: "bulbasaur".to_owned(),
        stat_hp: 5,
        stat_atk: 5,
        stat_def: 5,
        stat_sp_atk: 7,
        stat_sp_def: 7,
        stat_spd: 5,
        pokemon_types: vec!["Grass".to_owned(), "Poison".to_owned()],
        base_abilities: vec![AbilityRef::new("Overgrow")],
        advanced_abilities: vec![AbilityRef::new("Confidence")],
        high_abilities: vec![AbilityRef::new("High Ability")],
        custom_abilities: Some(
            [("custom".to_owned(), AbilityRef::new("Custom"))]
                .into_iter()
                .collect(),
        ),
        gender_ratio_m: Some(50.0),
        ..PokemonSpecies::default()
    }
}

fn data() -> GameData {
    let pokemon = vec![
        bulbasaur(),
        PokemonSpecies {
            name: "pokémon".to_owned(),
            stat_hp: 5,
            gender_ratio_m: Some(50.0),
            ..PokemonSpecies::default()
        },
    ];
    let moves = vec![
        move_data("Vine Whip", &["Grass"], 4, "1d8+6", "Physical"),
        move_data("Tackle", &["Normal"], 3, "1d6+5", "Physical"),
        move_data("Mud-Slap", &["Ground"], 3, "1d6+5", "Special"),
        move_data("Safeguard", &["Normal"], -1, "", "Status"),
        move_data("Café Strike", &["Fire"], 5, "1d8+8", "Physical"),
        move_data("Charm", &["Normal"], -1, "2d8+10", "Status"),
        move_data("TM Strike", &["Normal"], 3, "1d6+5", "Physical"),
        move_data("Tutor Strike", &["Grass"], 4, "1d8+6", "Physical"),
    ];
    let abilities: Vec<AbilityData> = [
        "Overgrow",
        "Confidence",
        "High Ability",
        "Custom",
        "Extra Ability",
    ]
    .into_iter()
    .map(|name| AbilityData {
        name: name.to_owned(),
        effect: Some(String::new()),
        ..AbilityData::default()
    })
    .collect();
    GameData::from_lists(pokemon, moves, abilities)
}

fn minimal_markdown(title: &str, image: &str) -> String {
    format!(
        "{image}# {title}\nCard: None\nGender: Female\nNature: Neutral (HP)\nLevel: 1\nRarity: Normal\n\n## **Stats**\n\n| **Max HP**: 5+0+0=5 |\n\n## **Moves** :\n\n| **Move** | **Freq** |\n|---|---|\n\nTutor points = 0\n\n## **Notes**\n\ntutor moves : None\n"
    )
}

#[test]
fn looks_like_sheet_and_species_fallbacks_are_utf8_safe() {
    let data = data();
    let valid = minimal_markdown("Bulbasaur", "");
    assert!(MarkdownSheetImporter::looks_like_sheet(&valid));
    assert!(MarkdownSheetImporter::looks_like_sheet(
        &valid.replace("## **Moves**", "## **moves**")
    ));
    assert!(!MarkdownSheetImporter::looks_like_sheet("# Just a readme"));
    assert!(!MarkdownSheetImporter::looks_like_sheet(
        &valid.replace("**Max HP**", "Max HP")
    ));

    let titled =
        MarkdownSheetImporter::parse_default(&minimal_markdown("Pokémon — Flambé", ""), &data)
            .unwrap();
    assert_eq!(titled.sheet.pokemon_name, "pokémon");
    assert_eq!(titled.sheet.nickname, "Flambé");

    let from_image = MarkdownSheetImporter::parse_default(
        &minimal_markdown("Unknown", "![](https://img.test/images/pok%C3%A9mon.png)\n"),
        &data,
    )
    .unwrap();
    assert_eq!(from_image.sheet.pokemon_name, "pokémon");
    assert_eq!(from_image.sheet.nickname, "Pokémon");

    let from_filename =
        MarkdownSheetImporter::parse(&minimal_markdown("Unknown", ""), &data, Some("pokémon.md"))
            .unwrap();
    assert_eq!(from_filename.sheet.pokemon_name, "pokémon");

    assert!(matches!(
        MarkdownSheetImporter::parse_default(&minimal_markdown("Missing", ""), &data),
        Err(MarkdownImportError::UnknownPokemon(title)) if title == "Missing"
    ));
}

#[test]
fn hand_edited_terms_win_fractional_level_and_free_notes_are_preserved() {
    let data = data();
    let markdown = r#"# Bulbasaur
Card : None
Gender : Female
Nature : Neutral (HP)
Level : 15,5
Loyalty : 7,5
Rarity : Normal

## **Abilities**

| **Ability** | **Effect** |
| --- | --- |
| Overgrow | Static |
| Keywords - Defensive | |
| Trigger: the user is hit | |

## **Stats**

| **Max HP**: 5+2+4=11 | x |
| **Max ATK**: 5+2+4=11 | x |
| **Max DEF**: 5+2+4=11 | x |
| **Max SPATK**: 7+2+4=13 | x |
| **Max SPDEF**: 7+2+4=13 | x |
| **Max SPEED**: 5+2+4=11 | x |

**Attack&#xA;**

Stab d&eacute;j&agrave; mis &alpha;

| Move | Freq | AC | Type | Roll |
| --- | --- | --- | --- | --- |
| **Vine whip** | At-Will | 2 | Grass | 1d8+6 |
| Lashes the target. |  |  |  |  |
| Tackle | At-Will | 2 | Normal | 1d6+5 |

## **Notes**

egg move : todo
"#;
    let result = MarkdownSheetImporter::parse(markdown, &data, Some("bulbasaur.md")).unwrap();
    assert_eq!(result.warnings, Vec::<String>::new());
    let state = &result.sheet.state;
    assert_eq!(state.level, 15.5);
    assert_eq!(state.loyalty, 8, "Math.Round uses ties-to-even");
    assert_eq!(state.buffed_stat, "HP");
    assert_eq!(state.lowered_stat, "HP");
    for key in SheetRules::STAT_NAMES {
        assert_eq!(state.points_by_stat[*key], 4, "written terms win for {key}");
    }
    assert_eq!(
        SheetRules::available_points(state.level, &state.points_by_stat),
        0
    );
    assert_eq!(state.base_abilities, ["Overgrow"]);
    assert_eq!(state.chosen_moves, ["Vine Whip", "Tackle"]);
    assert!(result.sheet.notes.contains("Stab déjà mis α"));
    assert!(result.sheet.notes.contains("egg move : todo"));
    assert!(!result.sheet.notes.contains("level-up points to check"));
}

#[test]
fn website_fields_ability_tiers_locked_moves_db_buffs_and_warnings_are_imported() {
    let data = data();
    let markdown = r#"![](http://faeresdev.site/images/bulbasaur.png)
# Bulbasaur — Bulby
Card: Normal
Gender: Female
Item:
Nature: Bold (+DEF/-ATK)
Level: 22
Loyalty: 7
Type: Grass,Poison
Rarity: Shiny

## **Abilities**

| **Ability** | **Effect** |
| --- | --- |
| Overgrow | Static |
| Confidence (disabled) | Something |
| High Ability | High |
| Custom | Custom |
| Extra Ability | Extra |
| Keywords - Defensive | |

## **Stats**

| **Max HP**: 5+3+4=12 | x |
| **Max ATK**: 5+1+3=9 | x |
| **Max DEF**: 5+7+6=18 | x |
| **Max SPATK**: 7+3+8=18 | x |
| **Max SPDEF**: 7+3+6=16 | x |
| **Max SPEED**: 5+3+4=12 | x |

## **Moves** :

| **Move** | **Freq** | **AC** | **Type** | **Roll** | **Dmg. Type** | **Range** | **Special Effect** |
|---|---|---|---|---|---|---|---|
| Vine Whip | At-Will | 2 | Grass | 2d6+10 | Phys | Short | Effect |
| Tackle | At-Will | 2 | Normal | 1d6+5 | Phys | Short | Effect |
| Mud Slap | At-Will | 2 | Ground | 1d6+5 | Spec | Short | Effect |
| Safeguard (used) | At-Will | 2 | Normal |  | Status | Short | Effect |
| Caf&#xE9; Strike | At-Will | 2 | Fire | 1d8+8 | Phys | Short | Effect |
| Charm | At-Will | 2 | Normal | 2d8+10 | Status | Short | Effect |
| TM Strike | At-Will | 2 | Normal | 1d6+5 | Phys | Short | Effect |
| Tutor Strike | At-Will | 2 | Grass | 2d6+8 | Phys | Short | Effect |
| Homebrew | At-Will | 2 | Normal | 1d6+5 | Phys | Short | Effect |
| Lashes the target. |  |  |  |  |  |  |  |

Tutor points = 3
Tutor notes :
Spent & saved

## **Notes**

object held : Leftovers
egg move list : Charm
TM moves : tm strike
tutor moves : Tutor Strike

Grumpy &amp; tired
"#;
    let result = MarkdownSheetImporter::parse(markdown, &data, Some("bulbasaur.md")).unwrap();
    assert_eq!(result.warnings.len(), 4, "{:#?}", result.warnings);
    assert!(result.warnings[0].contains("Confidence (disabled)"));
    assert!(result.warnings[1].contains("Extra Ability"));
    assert!(result.warnings[2].contains("Safeguard (used)"));
    assert!(result.warnings[3].contains("Homebrew"));

    assert_eq!(result.sheet.nickname, "Bulby");
    assert_eq!(result.sheet.notes, "Grumpy &amp; tired");
    let state = &result.sheet.state;
    assert_eq!(state.level, 22.0);
    assert_eq!(state.loyalty, 7);
    assert_eq!(state.card, "Normal");
    assert_eq!(state.rarity, "Shiny");
    assert_eq!(state.gender, "Female");
    assert_eq!(state.buffed_stat, "DEF");
    assert_eq!(state.lowered_stat, "ATK");
    for (key, value) in [
        ("HP", 4),
        ("ATK", 3),
        ("DEF", 6),
        ("SPATK", 8),
        ("SPDEF", 6),
        ("SPD", 4),
    ] {
        assert_eq!(state.points_by_stat[key], value, "wrong points for {key}");
    }
    assert_eq!(state.base_abilities, ["Overgrow"]);
    assert_eq!(state.advanced_abilities, ["Confidence"]);
    assert_eq!(state.high_abilities, ["High Ability"]);
    assert_eq!(state.custom_abilities, ["Custom"]);
    assert_eq!(state.extra_abilities, ["Extra Ability"]);
    assert_eq!(
        state.chosen_moves,
        [
            "Vine Whip",
            "Tackle",
            "Mud-Slap",
            "Safeguard",
            "Café Strike",
            "Homebrew"
        ]
    );
    assert_eq!(state.locked_egg_moves, ["Charm"]);
    assert_eq!(state.locked_tm_moves, ["TM Strike"]);
    assert_eq!(state.locked_tutor_moves, ["Tutor Strike"]);
    assert_eq!(state.egg_moves, ["Charm"]);
    assert_eq!(state.tm_moves, ["TM Strike"]);
    assert_eq!(state.tutor_moves, ["Tutor Strike"]);
    assert_eq!(state.db_buff_by_move.get("Vine Whip"), Some(&1));
    assert!(!state.db_buff_by_move.contains_key("Tackle"));
    assert_eq!(state.tutor_points_adjustment, -1);
    assert_eq!(state.tutor_notes, "Spent & saved");
    assert_eq!(state.held_object, "Leftovers");
    assert!(SheetRules::is_complete(state));
}

#[test]
fn invalid_header_fields_and_neutral_or_unknown_natures_return_warnings() {
    let data = data();
    let markdown = minimal_markdown("Bulbasaur", "")
        .replace("Card: None", "Card: Strange")
        .replace("Rarity: Normal", "Rarity: Mystery")
        .replace("Nature: Neutral (HP)", "Nature: Neutral")
        .replace("Level: 1", "Level: unknown");
    let result = MarkdownSheetImporter::parse_default(&markdown, &data).unwrap();
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.contains("Unknown card \"Strange\": set to None."))
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.contains("Unknown rarity \"Mystery\": set to Normal."))
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.contains("Level not found: set to 1."))
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.contains("Neutral nature without a stat"))
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.contains("Level-up points don't add up"))
    );
    assert_eq!(result.sheet.state.level, 1.0);
    assert_eq!(result.sheet.state.card, "None");
    assert_eq!(result.sheet.state.rarity, "Normal");
    assert_eq!(result.sheet.state.buffed_stat, "HP");
    assert_eq!(result.sheet.state.lowered_stat, "HP");
    assert!(result.sheet.notes.contains("Stats on the imported sheet"));

    let unknown = MarkdownSheetImporter::parse_default(
        &minimal_markdown("Bulbasaur", "").replace("Nature: Neutral (HP)", "Nature: Sparkly"),
        &data,
    )
    .unwrap();
    assert!(
        unknown
            .warnings
            .contains(&"Nature \"Sparkly\" not understood.".to_owned())
    );
    assert_eq!(unknown.sheet.state.buffed_stat, "");
    assert_eq!(unknown.sheet.state.lowered_stat, "");
}
