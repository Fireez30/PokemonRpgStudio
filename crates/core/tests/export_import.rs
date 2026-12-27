use pokemon_rpg_studio_core::data::GameData;
use pokemon_rpg_studio_core::export::{SheetExporter, SheetSnapshot};
use pokemon_rpg_studio_core::models::{
    AbilityData, AbilityRef, MoveData, NameValue, PokemonSpecies, SheetState, SkillEntry,
};
use pokemon_rpg_studio_core::rules::SheetRules;
use pokemon_rpg_studio_core::storage::MarkdownSheetImporter;

fn move_data(name: &str, types: &[&str], damage_base: i32, roll: &str, class: &str) -> MoveData {
    MoveData {
        name: name.to_owned(),
        types: types.iter().map(|value| (*value).to_owned()).collect(),
        frequency: Some("At | Will".to_owned()),
        ac: Some(if name == "Ember" { "none" } else { "2" }.to_owned()),
        damage_base,
        roll: Some(roll.to_owned()),
        move_class: Some(class.to_owned()),
        range: Some("Short | Range".to_owned()),
        effect: Some("Effect | & <tag>\nNext 'line'".to_owned()),
        ..MoveData::default()
    }
}

fn species() -> PokemonSpecies {
    PokemonSpecies {
        name: "pokémon".to_owned(),
        stat_hp: 5,
        stat_atk: 6,
        stat_def: 4,
        stat_sp_atk: 7,
        stat_sp_def: 5,
        stat_spd: 8,
        pokemon_types: vec!["Fire".to_owned(), "Flying".to_owned()],
        base_abilities: vec![AbilityRef::new("Blaze")],
        advanced_abilities: vec![AbilityRef::new("Dazzling")],
        high_abilities: vec![AbilityRef::new("Huge Power")],
        custom_abilities: Some(
            [("custom".to_owned(), AbilityRef::new("Custom Ability"))]
                .into_iter()
                .collect(),
        ),
        gender_ratio_m: Some(50.0),
        height: Some("1 <2> \"m\"".to_owned()),
        weight: Some("5' kg".to_owned()),
        capabilities: vec![NameValue {
            name: "River | Sky".to_owned(),
            value: Some("A&B\nNext".to_owned()),
        }],
        skills: vec![SkillEntry {
            name: "Ace <One>".to_owned(),
            roll: Some("2d6+\"3\"".to_owned()),
        }],
        ..PokemonSpecies::default()
    }
}

fn data() -> GameData {
    let moves = vec![
        move_data("Ember", &["Fire", "Flying"], 4, "1d8+6", "Special"),
        move_data("Tackle", &["Normal"], 3, "1d6+5", "Physical"),
        move_data("Vine Whip", &["Grass"], 4, "1d8+6", "Physical"),
        move_data("Mud-Slap", &["Ground"], 3, "1d6+5", "Special"),
        move_data("Safeguard", &["Normal"], -1, "", "Status"),
        move_data("Café Strike", &["Fire"], 5, "1d8+8", "Physical"),
        move_data("Aerial Ace", &["Flying"], 6, "2d6+8", "Physical"),
        move_data("Protect", &["Normal"], -1, "", "Status"),
        move_data("Charm", &["Normal"], -1, "2d8+10", "Status"),
        move_data("TM Strike", &["Normal"], 3, "1d6+5", "Physical"),
        move_data("Tutor Strike", &["Fire"], 4, "1d8+6", "Special"),
    ];
    let abilities: Vec<AbilityData> = ["Blaze", "Dazzling", "Huge Power", "Custom Ability"]
        .into_iter()
        .map(|name| AbilityData {
            name: name.to_owned(),
            effect: Some(if name == "Blaze" {
                "Power | up\n& <fire>".to_owned()
            } else {
                format!("{name} effect")
            }),
            ..AbilityData::default()
        })
        .collect();
    GameData::from_lists(vec![species()], moves, abilities)
}

fn state(species: &PokemonSpecies) -> SheetState {
    let mut state = SheetRules::new_sheet(species);
    state.level = 30.0;
    state.rarity = "Shiny".to_owned();
    state.card = "Normal".to_owned();
    state.gender = "Male".to_owned();
    state.buffed_stat = "SPATK".to_owned();
    state.lowered_stat = "DEF".to_owned();
    for (key, value) in [
        ("HP", 4),
        ("ATK", 8),
        ("DEF", 6),
        ("SPATK", 8),
        ("SPDEF", 6),
        ("SPD", 7),
    ] {
        state.points_by_stat.insert(key.to_owned(), value);
    }
    state.base_abilities.push("Blaze".to_owned());
    state.advanced_abilities.push("Dazzling".to_owned());
    state.high_abilities.push("Huge Power".to_owned());
    state.custom_abilities.push("Custom Ability".to_owned());
    state.chosen_moves = [
        "Ember",
        "Tackle",
        "Vine Whip",
        "Mud-Slap",
        "Safeguard",
        "Café Strike",
        "Aerial Ace",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    state.egg_moves = vec!["Charm".to_owned()];
    state.locked_egg_moves = vec!["Charm".to_owned()];
    state.tm_moves = vec!["TM Strike".to_owned()];
    state.locked_tm_moves = vec!["TM Strike".to_owned()];
    state.tutor_moves = vec!["Tutor Strike".to_owned()];
    state.locked_tutor_moves = vec!["Tutor Strike".to_owned()];
    state.db_buff_by_move.insert("Ember".to_owned(), 2);
    state.tutor_points_adjustment = -2;
    state.tutor_notes = "Spent on Fire Punch\nSaving 1".to_owned();
    state.held_object = "Charcoal".to_owned();
    state.loyalty = 7;
    state
}

#[test]
fn snapshot_computes_buffs_final_stats_moves_abilities_and_derived_values() {
    let data = data();
    let species = data.find_pokemon("POKÉMON").unwrap();
    let state = state(species);
    let snapshot = SheetSnapshot::create(&state, species, &data, "notes", "Flambé");

    assert_eq!(snapshot.buffs["HP"], 3);
    assert_eq!(snapshot.buffs["DEF"], 1);
    assert_eq!(snapshot.buffs["SPATK"], 7);
    assert_eq!(snapshot.final_stats["HP"], 12);
    assert_eq!(snapshot.final_stats["ATK"], 17);
    assert_eq!(snapshot.final_stats["DEF"], 11);
    assert_eq!(snapshot.final_stats["SPATK"], 22);
    assert_eq!(snapshot.final_stats["SPDEF"], 14);
    assert_eq!(snapshot.final_stats["SPD"], 18);
    assert_eq!(snapshot.hit_points(), 76);
    assert_eq!(snapshot.phys_evade(), 1);
    assert_eq!(snapshot.spec_evade(), 1);
    assert_eq!(snapshot.speed_evade(), 1);
    assert_eq!(snapshot.tutor_points(), 4);
    assert_eq!(snapshot.nature, "Mild (+SPATK/-DEF)");
    assert_eq!(snapshot.sheet_moves.len(), 10);
    assert_eq!(
        snapshot
            .abilities
            .iter()
            .map(|ability| ability.name.as_str())
            .collect::<Vec<_>>(),
        ["Blaze", "Dazzling", "Huge Power", "Custom Ability"]
    );
    assert_eq!(
        SheetExporter::image_url("https://example.test/root///", &species.name),
        "https://example.test/root/images/pokémon.png"
    );
    assert_eq!(
        SheetExporter::image_url("https://example.test", "A B (Mega) X"),
        "https://example.test/images/a_b_(mega)_x.png"
    );
}

#[test]
fn markdown_and_html_preserve_golden_fragments_escaping_and_table_splits() {
    let data = data();
    let species = data.find_pokemon("pokémon").unwrap();
    let snapshot = SheetSnapshot::create(
        state(species),
        species,
        &data,
        "Line <one>\nLine \"two\" | three",
        "Flambé 😀 <&> \"Q\"",
    );
    let markdown = SheetExporter::to_markdown(&snapshot, "https://img.test/");
    assert!(markdown.starts_with(
        "![](https://img.test/images/pokémon.png)\n# Pokémon — Flambé 😀 <&> \"Q\"\nCard: Normal\nGender: Male\nItem: \nNature: Mild (+SPATK/-DEF)\nLevel: 30\nLoyalty: 7\nType: Fire,Flying\nRarity: Shiny\nWeight: 5' kg\nHeight: 1 <2> \"m\"\n\n"
    ));
    assert!(markdown.contains("| Blaze |  Power \\| up<br>& <fire> | \n"));
    assert!(markdown.contains("| River \\| Sky | A&B<br>Next | \n"));
    assert!(markdown.contains(
        "| **Max SPATK**: 7+7+8=22              | **Current SPATK**:22                 |\n"
    ));
    assert!(markdown.contains("|Ember|At \\| Will|/|Fire /Flying|2d8+10|Spec|Short \\| Range|Effect \\| & <tag><br>Next 'line'|\n"));
    assert_eq!(markdown.matches("| **Move**    | **Freq**").count(), 2);
    assert_eq!(
        markdown
            .matches("|---------------|---|---|---|---|---|---|---|")
            .count(),
        1
    );
    assert!(markdown.contains(
        "Tutor points = 4\n\nTutor notes :\nSpent on Fire Punch\nSaving 1\n\n\n## **Notes**"
    ));
    assert!(markdown.contains("object held : Charcoal\negg moves : Charm\nTM moves : TM Strike\ntutor moves : Tutor Strike\n\n\nLine <one>\nLine \"two\" | three"));

    let html = SheetExporter::to_html_fragment(&snapshot, "https://img.test/");
    assert!(html.starts_with("<img src=\"https://img.test/images/pok&#233;mon.png\" width=\"200\"><h1>Pok&#233;mon</h1><p>Card: Normal<br>Gender: Male<br>Item:<br>Nature: Mild (+SPATK/-DEF)<br>Level: 30<br>Loyalty: 7<br>Type: Fire,Flying<br>Rarity: Shiny<br>Weight: 5&#39; kg<br>Height: 1 &lt;2&gt; &quot;m&quot;</p>"));
    assert!(html.contains("<tr><td>Blaze</td><td>Power | up<br>&amp; &lt;fire&gt;</td></tr>"));
    assert!(html.contains("<tr><td>Ace &lt;One&gt;</td><td>2d6+&quot;3&quot;</td></tr>"));
    assert!(html.contains("<tr><td>Ember</td><td>At | Will</td><td>/</td><td>Fire /Flying</td><td>2d8+10</td><td>Spec</td><td>Short | Range</td><td>Effect | &amp; &lt;tag&gt;\nNext &#39;line&#39;</td></tr>"));
    assert_eq!(html.matches("<tr><th>Move</th><th>Freq</th>").count(), 2);
    assert_eq!(
        html.matches("</table><br><table border=\"1\" style=\"border-collapse:collapse\">")
            .count(),
        1
    );
    assert!(html.contains("<p>Line &lt;one&gt;<br>Line &quot;two&quot; | three</p>"));

    let document = SheetExporter::to_html_document(&snapshot, "https://img.test/");
    assert!(document.starts_with("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Flamb&#233; &#128512; &lt;&amp;&gt; &quot;Q&quot;</title><style>body{font-family:sans-serif;color:#111;max-width:960px;margin:24px auto;padding:0 16px}td,th{padding:4px 8px;vertical-align:top}table{margin-bottom:12px}</style></head><body>"));
    assert!(document.contains(&html));
    assert!(document.ends_with("</body></html>"));
}

#[test]
fn empty_move_list_still_splits_and_pads_to_nine_rows_in_both_formats() {
    let data = data();
    let species = data.find_pokemon("pokémon").unwrap();
    let mut empty = SheetRules::new_sheet(species);
    empty.buffed_stat = "SPD".to_owned();
    empty.lowered_stat = "ATK".to_owned();
    let snapshot = SheetSnapshot::create_default(&empty, species, &data);
    let markdown = SheetExporter::to_markdown_default(&snapshot);
    assert_eq!(markdown.matches("| **Move**    | **Freq**").count(), 2);
    assert_eq!(
        markdown
            .matches("|               |   |   |   |   |   |   |   |")
            .count(),
        9
    );

    let html = SheetExporter::to_html_fragment_default(&snapshot);
    let moves = html.split("<h2>Moves</h2>").nth(1).unwrap();
    assert_eq!(moves.matches("<tr><th>Move</th><th>Freq</th>").count(), 2);
    assert_eq!(
        moves
            .matches(
                "<tr><td></td><td></td><td></td><td></td><td></td><td></td><td></td><td></td></tr>"
            )
            .count(),
        9
    );
}

#[test]
fn windows_clipboard_html_offsets_are_utf8_byte_offsets() {
    let fragment = "<p>Pokémon 😀 &amp; Flambé</p>\r\n";
    let clipboard = SheetExporter::to_windows_clipboard_html(fragment);
    fn offset(text: &str, key: &str) -> usize {
        text.split("\r\n")
            .find_map(|line| line.strip_prefix(key))
            .unwrap()
            .parse()
            .unwrap()
    }

    let start_html = offset(&clipboard, "StartHTML:");
    let end_html = offset(&clipboard, "EndHTML:");
    let start_fragment = offset(&clipboard, "StartFragment:");
    let end_fragment = offset(&clipboard, "EndFragment:");
    assert_eq!(start_html, clipboard.find("<html><body>").unwrap());
    assert_eq!(start_fragment, clipboard.find(fragment).unwrap());
    assert_eq!(end_fragment, start_fragment + fragment.len());
    assert_eq!(end_html, clipboard.len());
    assert_eq!(&clipboard[start_fragment..end_fragment], fragment);
    assert!(clipboard.contains(&format!("StartFragment:{start_fragment:010}\r\n")));
    assert!(clipboard.contains(&format!("EndFragment:{end_fragment:010}\r\n")));
    assert!(clipboard.len() > clipboard.chars().count());
}

#[test]
fn markdown_export_import_round_trip_preserves_sheet_state_without_warnings() {
    let data = data();
    let species = data.find_pokemon("pokémon").unwrap();
    let original = state(species);
    let markdown = SheetExporter::to_markdown_default(&SheetSnapshot::create(
        &original,
        species,
        &data,
        "Line one\nLine two",
        "Flambé",
    ));
    let result = MarkdownSheetImporter::parse(&markdown, &data, Some("pokémon.md")).unwrap();
    assert_eq!(result.warnings, Vec::<String>::new());
    assert_eq!(result.sheet.nickname, "Flambé");
    assert_eq!(result.sheet.pokemon_name, "pokémon");
    assert_eq!(result.sheet.notes, "Line one\nLine two");
    let imported = &result.sheet.state;
    assert_eq!(imported.chosen_pokemon, "pokémon");
    assert_eq!(imported.level, 30.0);
    assert_eq!(imported.rarity, "Shiny");
    assert_eq!(imported.card, "Normal");
    assert_eq!(imported.gender, "Male");
    assert_eq!(imported.buffed_stat, "SPATK");
    assert_eq!(imported.lowered_stat, "DEF");
    assert_eq!(imported.points_by_stat, original.points_by_stat);
    assert_eq!(imported.base_abilities, original.base_abilities);
    assert_eq!(imported.advanced_abilities, original.advanced_abilities);
    assert_eq!(imported.high_abilities, original.high_abilities);
    assert_eq!(imported.custom_abilities, original.custom_abilities);
    assert_eq!(imported.chosen_moves, original.chosen_moves);
    assert_eq!(imported.locked_egg_moves, original.locked_egg_moves);
    assert_eq!(imported.locked_tm_moves, original.locked_tm_moves);
    assert_eq!(imported.locked_tutor_moves, original.locked_tutor_moves);
    assert_eq!(imported.egg_moves, original.egg_moves);
    assert_eq!(imported.tm_moves, original.tm_moves);
    assert_eq!(imported.tutor_moves, original.tutor_moves);
    assert_eq!(imported.db_buff_by_move.get("Ember"), Some(&2));
    assert_eq!(imported.tutor_points_adjustment, -2);
    assert_eq!(imported.tutor_notes, "Spent on Fire Punch\nSaving 1");
    assert_eq!(imported.held_object, "Charcoal");
    assert_eq!(imported.loyalty, 7);
    assert!(SheetRules::is_complete(imported));
}
