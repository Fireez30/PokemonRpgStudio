use pokemon_rpg_studio_core::data::GameData;
use pokemon_rpg_studio_core::models::{
    AbilityRef, LearnsetMove, MoveData, PokemonSpecies, SheetState,
};
use pokemon_rpg_studio_core::rules::{PokedexHelpers, SheetIssues, SheetValidation, TypeChart};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use tempfile::tempdir;

fn learn(name: &str, level: i32) -> LearnsetMove {
    LearnsetMove {
        name: name.to_owned(),
        level,
        ..LearnsetMove::default()
    }
}

fn move_with_types(name: &str, types: &[&str]) -> MoveData {
    MoveData {
        name: name.to_owned(),
        types: types.iter().map(|value| (*value).to_owned()).collect(),
        ..MoveData::default()
    }
}

fn mega_species(value: serde_json::Value) -> PokemonSpecies {
    PokemonSpecies {
        name: "Charizard".to_owned(),
        mega_evolution: Some(value.as_object().unwrap().clone()),
        ..PokemonSpecies::default()
    }
}

fn assert_no_temp_files(dir: &Path) {
    let leftovers: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().ends_with(".tmp"))
        })
        .collect();
    assert!(
        leftovers.is_empty(),
        "leftover temporary files: {leftovers:?}"
    );
}

#[test]
fn default_type_chart_has_the_exact_order_and_reference_multipliers() {
    let chart = TypeChart::default();
    assert_eq!(chart.types.len(), 21);
    assert_eq!(
        chart.types.iter().map(String::as_str).collect::<Vec<_>>(),
        [
            "Bug", "Dark", "Dragon", "Electric", "Fairy", "Fighting", "Fire", "Flying", "Ghost",
            "Grass", "Ground", "Ice", "Normal", "Poison", "Psychic", "Rock", "Steel", "Water",
            "Light", "Data", "Sound",
        ]
    );
    for (attacking, defending, expected) in [
        ("Fire", "Bug", 2.0),
        ("Fighting", "Bug", 0.5),
        ("Dragon", "Fairy", 0.0),
        ("Ghost", "Normal", 0.0),
        ("Normal", "Ghost", 0.0),
        ("Electric", "Ground", 0.0),
        ("Ground", "Flying", 0.0),
        ("Psychic", "Dark", 0.0),
        ("Poison", "Steel", 0.0),
        ("Light", "Steel", 0.0),
        ("Data", "Ice", 0.0),
        ("Data", "Data", 0.5),
        ("Sound", "Water", 2.0),
        ("Water", "Fire", 2.0),
        ("Unknown", "Fire", 1.0),
    ] {
        assert_eq!(
            chart.multiplier(attacking, defending),
            expected,
            "{attacking} → {defending}"
        );
    }
    assert_eq!(chart.multiplier("fire", "bUg"), 2.0);
    assert_eq!(chart.multiplier("", "Fire"), 1.0);
    assert_eq!(chart.multiplier("Fire", ""), 1.0);
    assert_eq!(TypeChart::format(0.5), "0.5");
    assert_eq!(TypeChart::format(0.25), "0.25");
    assert_eq!(TypeChart::format(1.0), "1");
    assert_eq!(TypeChart::describe(0.0), "no effect");
    assert_eq!(TypeChart::describe(0.5), "not very effective");
    assert_eq!(TypeChart::describe(1.0), "neutral");
    assert_eq!(TypeChart::describe(2.0), "super effective");
}

#[test]
fn dual_types_multiply_and_duplicate_defenders_are_ignored() {
    let chart = TypeChart::default();
    assert_eq!(chart.multiplier("Ice", ["Dragon", "Flying"]), 4.0);
    assert_eq!(chart.multiplier("Electric", ["Water", "Ground"]), 0.0);
    assert_eq!(chart.multiplier("Grass", vec!["Fire", "Dragon"]), 0.25);
    assert_eq!(chart.multiplier("Fire", ["Bug", "Bug"]), 2.0);
    let owned = vec!["Dragon".to_owned(), "Flying".to_owned()];
    assert_eq!(chart.multiplier("Ice", &owned), 4.0);
    assert_eq!(chart.multiplier_for_types("Ice", ["Dragon", "Flying"]), 4.0);
    assert_eq!(chart.damage_taken(&owned).len(), 21);
    assert_eq!(chart.damage_taken_for_types(["Dragon", "Flying"]).len(), 21);
}

#[test]
fn type_chart_lenient_json_round_trip_validation_and_atomic_files() {
    let chart = TypeChart::default();
    let copy = TypeChart::from_json(&chart.to_json().unwrap()).unwrap();
    assert_eq!(chart.types, copy.types);
    for attacking in &chart.types {
        for defending in &chart.types {
            assert_eq!(
                chart.multiplier(attacking, defending),
                copy.multiplier(attacking, defending),
                "{attacking} → {defending}"
            );
        }
    }

    let custom = TypeChart::from_json(
        r#"{
          // Property names are case-insensitive and numbers may be strings.
          "Types": ["Fire", "Water",],
          "Damage_Taken": {"Fire": {"Water": "2"}, "Water": null,},
        }"#,
    )
    .unwrap();
    assert_eq!(custom.types, ["Fire", "Water"]);
    assert_eq!(custom.multiplier("Water", "Fire"), 2.0);
    assert_eq!(custom.multiplier("Fire", "Water"), 1.0);
    let from_rows = TypeChart::from_json(r#"{"damage_taken":{"Z":{"A":2}}}"#).unwrap();
    assert_eq!(from_rows.types, ["Z", "A"]);
    assert_eq!(from_rows.multiplier("A", "Z"), 2.0);

    for invalid in [
        r#"{"types":["Fire"],"damage_taken":{"Fire":{"Fire":-1}}}"#,
        r#"{"types":["Fire"],"damage_taken":{"Fire":{"Fire":"NaN"}}}"#,
        r#"{"types":["Fire"],"damage_taken":{"Fire":{"Fire":"Infinity"}}}"#,
        r#"{"types":[],"damage_taken":{}}"#,
        "null",
    ] {
        assert!(TypeChart::from_json(invalid).is_err(), "accepted {invalid}");
    }

    let temp = tempdir().unwrap();
    let dir = temp.path().join("nested");
    assert!(TypeChart::ensure_file(&dir, false).unwrap());
    assert!(!TypeChart::ensure_file(&dir, false).unwrap());
    assert!(dir.join(TypeChart::FILE_NAME).is_file());
    assert_no_temp_files(&dir);
    let loaded = TypeChart::load_or_default(&dir).unwrap();
    assert_eq!(loaded.types.len(), 21);
    custom.save(dir.join("custom.json")).unwrap();
    assert_eq!(
        TypeChart::load(dir.join("custom.json")).unwrap().types,
        ["Fire", "Water"]
    );
    assert!(TypeChart::ensure_file(&dir, true).unwrap());
    assert_no_temp_files(&dir);
}

#[test]
fn evolution_entries_are_utf8_safe_and_group_branches_and_fragments() {
    assert_eq!(
        PokedexHelpers::parse_evol_entry("Ivysaur Minimum 15"),
        ("Ivysaur".to_owned(), "Minimum 15".to_owned())
    );
    assert_eq!(
        PokedexHelpers::parse_evol_entry("Farigiraf (30)"),
        ("Farigiraf".to_owned(), "(30)".to_owned())
    );
    assert_eq!(
        PokedexHelpers::parse_evol_entry("Pichu"),
        ("Pichu".to_owned(), String::new())
    );
    // The marker offset follows a multibyte character.  Subtracting one byte
    // here would panic or split the UTF-8 encoding.
    assert_eq!(
        PokedexHelpers::parse_evol_entry("Flambébé Minimum 15"),
        ("Flambébé".to_owned(), "Minimum 15".to_owned())
    );
    assert_eq!(
        PokedexHelpers::parse_evol_entry("Pokémon (30)"),
        ("Pokémon".to_owned(), "(30)".to_owned())
    );
    assert_eq!(PokedexHelpers::norm_li("L"), "i");
    assert_eq!(PokedexHelpers::norm_li("I"), "i");
    assert!(PokedexHelpers::are_siblings("Minimum 17", "Minimum 17"));
    assert!(PokedexHelpers::are_siblings("Male", "Female"));
    assert!(!PokedexHelpers::are_siblings("Minimum 17", "Minimum 36"));

    let data = GameData::from_lists(
        vec![
            PokemonSpecies {
                name: "Snivy".to_owned(),
                ..PokemonSpecies::default()
            },
            PokemonSpecies {
                name: "Servine".to_owned(),
                ..PokemonSpecies::default()
            },
            PokemonSpecies {
                name: "Serperior".to_owned(),
                ..PokemonSpecies::default()
            },
            PokemonSpecies {
                name: "Lilligant".to_owned(),
                ..PokemonSpecies::default()
            },
        ],
        Vec::new(),
        Vec::new(),
    );
    assert!(PokedexHelpers::find_evol_match("Iilligant", &data).is_some());
    let groups = PokedexHelpers::build_evolution_groups(
        ["Snivy", "Servine Minimum 17", "Serperior Minimum 17"],
        &data,
    );
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[1].len(), 2);
    assert_eq!(groups[1][0].name, "Servine");
    assert_eq!(groups[1][1].name, "Serperior");
    assert!(groups[1][0].match_species().is_some());

    let wrapped = PokedexHelpers::build_evolution_groups(["Snivy", "Servine Minimum", "17"], &data);
    assert_eq!(wrapped.len(), 2);
    assert_eq!(wrapped[1][0].name, "Servine");
    assert_eq!(wrapped[1][0].condition, "Minimum 17");
}

#[test]
fn mega_object_and_text_stats_are_parsed_in_source_order() {
    let object = mega_species(json!({
        "type": ["Fire", " Flying ", "", null],
        "ability": " Blaze ",
        "stats": {
            "stats": {"ATK": "+2", "DEF": "-1"},
            "ignored": "+9"
        }
    }));
    let mega = PokedexHelpers::parse_mega(&object).unwrap();
    assert_eq!(mega.types, ["Fire", "Flying"]);
    assert_eq!(mega.ability, "Blaze");
    assert_eq!(
        mega.stats,
        [
            ("ATK".to_owned(), "+2".to_owned()),
            ("DEF".to_owned(), "-1".to_owned())
        ]
    );

    let text = mega_species(json!({
        "type": "Fire",
        "ability": "Solar Power",
        "stats": "+2 ATK, -1 Sp. Def +3 SPD"
    }));
    let mega = PokedexHelpers::parse_mega(&text).unwrap();
    assert_eq!(mega.types, ["Fire"]);
    assert_eq!(
        mega.stats,
        [
            ("ATK".to_owned(), "+2".to_owned()),
            ("Sp. Def".to_owned(), "-1".to_owned()),
            ("SPD".to_owned(), "+3".to_owned()),
        ]
    );
    assert!(PokedexHelpers::parse_mega(&PokemonSpecies::default()).is_none());
}

#[test]
fn analyzer_counts_duplicates_and_fallback_egg_moves() {
    let base = PokemonSpecies {
        name: "Base".to_owned(),
        egg_moves: vec![learn("Egg", -1)],
        ..PokemonSpecies::default()
    };
    let evolved = PokemonSpecies {
        name: "Evolved".to_owned(),
        evolutions: vec!["Base".to_owned()],
        moves: vec![learn("Fire", 1), learn("Fire", 2), learn("Unknown", 3)],
        tm_moves: vec![learn("Water", -1)],
        tutor_moves: vec![learn("Fire", -1)],
        ..PokemonSpecies::default()
    };
    let data = GameData::from_lists(
        vec![base, evolved],
        vec![
            move_with_types("Fire", &["Fire"]),
            move_with_types("Water", &["Water"]),
            move_with_types("Egg", &["Grass"]),
        ],
        Vec::new(),
    );
    let analysis = PokedexHelpers::analyze_move_types(data.find_pokemon("Evolved").unwrap(), &data);
    assert_eq!(analysis.total_moves, 5);
    assert!(analysis.used_fallback_egg_moves);
    assert_eq!(
        analysis
            .counts
            .iter()
            .map(|count| (count.r#type.as_str(), count.count))
            .collect::<Vec<_>>(),
        [("Fire", 3), ("Grass", 1), ("Water", 1)]
    );
}

fn validation_data() -> GameData {
    let basic = PokemonSpecies {
        name: "snivy".to_owned(),
        pokemon_types: vec!["Grass".to_owned()],
        gender_ratio_m: Some(87.5),
        base_abilities: vec![AbilityRef::new("Overgrow")],
        moves: vec![learn("Tackle", 1), learn("Mega Drain", 12)],
        evolutions: vec!["Snivy".to_owned(), "Servine Minimum 17".to_owned()],
        ..PokemonSpecies::default()
    };
    let evolved = PokemonSpecies {
        name: "servine".to_owned(),
        pokemon_types: vec!["Grass".to_owned()],
        gender_ratio_m: Some(87.5),
        base_abilities: vec![AbilityRef::new("Overgrow")],
        high_abilities: vec![AbilityRef::new("Contrary")],
        moves: vec![learn("Tackle", 1), learn("Leaf Tornado", 30)],
        tm_moves: vec![learn("Giga Drain", -1)],
        evolutions: vec!["Snivy".to_owned(), "Servine Minimum 17".to_owned()],
        ..PokemonSpecies::default()
    };
    let moves = ["Tackle", "Mega Drain", "Leaf Tornado", "Giga Drain"]
        .into_iter()
        .map(|name| MoveData {
            name: name.to_owned(),
            move_class: Some("Special".to_owned()),
            ..MoveData::default()
        })
        .collect::<Vec<_>>();
    GameData::from_lists(vec![basic, evolved], moves, Vec::new())
}

fn valid_sheet() -> SheetState {
    let mut points = BTreeMap::new();
    points.insert("HP".to_owned(), 29);
    SheetState {
        chosen_pokemon: "servine".to_owned(),
        level: 20.0,
        rarity: "Normal".to_owned(),
        card: "None".to_owned(),
        gender: "Male".to_owned(),
        buffed_stat: "ATK".to_owned(),
        lowered_stat: "DEF".to_owned(),
        points_by_stat: points,
        base_abilities: vec!["Overgrow".to_owned()],
        chosen_moves: vec!["Tackle".to_owned(), "Mega Drain".to_owned()],
        tm_moves: vec!["Giga Drain".to_owned()],
        ..SheetState::default()
    }
}

#[test]
fn validation_accepts_valid_and_early_learned_sheet_values() {
    let data = validation_data();
    assert!(
        SheetValidation::check(&valid_sheet(), &data)
            .all()
            .is_empty()
    );
    let mut early = valid_sheet();
    early.high_abilities = vec!["Contrary".to_owned()];
    early.chosen_moves.push("Leaf Tornado".to_owned());
    early.extra_abilities = vec!["Damp".to_owned(), "Levitate".to_owned()];
    assert!(!SheetValidation::check(&early, &data).has_issues());
    let line = SheetValidation::line(data.find_pokemon("servine").unwrap(), &data);
    assert_eq!(
        line.iter()
            .map(|species| species.name.as_str())
            .collect::<Vec<_>>(),
        ["snivy", "servine"]
    );
}

#[test]
fn validation_reports_unfinished_incorrect_and_unknown_values() {
    let data = validation_data();
    let mut unfinished = valid_sheet();
    unfinished.gender.clear();
    let issues = SheetValidation::check(&unfinished, &data);
    assert!(issues.is_unfinished());
    assert!(!issues.is_incorrect());
    assert_eq!(issues.summary(), "not finished");

    let mut incorrect = valid_sheet();
    incorrect.base_abilities = vec!["Damp".to_owned()];
    incorrect.chosen_moves.push("Hyper Beam".to_owned());
    incorrect.gender = "Genderless".to_owned();
    let issues = SheetValidation::check(&incorrect, &data);
    assert!(!issues.is_unfinished());
    assert_eq!(issues.errors.len(), 4, "{:#?}", issues.errors);
    assert!(issues.errors.iter().any(|error| error.contains("Damp")));
    assert!(
        issues
            .errors
            .iter()
            .any(|error| error.starts_with("Moves missing from moves.json")
                && error.contains("Hyper Beam"))
    );

    let mut unknown = valid_sheet();
    unknown.chosen_pokemon = "missingno".to_owned();
    assert!(
        SheetValidation::check(&unknown, &data)
            .errors
            .iter()
            .any(|error| error.contains("not in the Pokédex"))
    );

    let issues = SheetIssues::new(
        vec!["missing".to_owned()],
        vec!["one".to_owned(), "two".to_owned()],
    );
    assert_eq!(issues.all(), ["one", "two", "missing"]);
    assert_eq!(issues.summary(), "2 errors · not finished");
}

#[test]
fn validation_checks_locked_lists_and_negative_points() {
    let data = validation_data();
    let mut state = valid_sheet();
    state.locked_tm_moves = vec!["Giga Drain".to_owned()];
    state.tm_moves.clear();
    state.points_by_stat.insert("ATK".to_owned(), -1);
    let issues = SheetValidation::check(&state, &data);
    assert!(
        issues
            .errors
            .iter()
            .any(|error| error.contains("Locked TM moves"))
    );
    assert!(
        issues
            .errors
            .iter()
            .any(|error| error.contains("Negative level-up points"))
    );
}

#[test]
fn type_chart_save_leaves_no_temporary_file_after_overwrite() {
    let temp = tempdir().unwrap();
    let file = temp.path().join(TypeChart::FILE_NAME);
    let chart = TypeChart::default();
    chart.save(&file).unwrap();
    let first = fs::read_to_string(&file).unwrap();
    assert_no_temp_files(temp.path());

    // Replace an existing type_chart.json with a different complete chart.
    let replacement =
        TypeChart::from_json(r#"{"types":["Fire","Water"],"damage_taken":{"Fire":{"Water":2}}}"#)
            .unwrap();
    replacement.save(&file).unwrap();
    let second = fs::read_to_string(&file).unwrap();
    assert_ne!(second, first);
    let loaded = TypeChart::load(&file).unwrap();
    assert_eq!(loaded.types, ["Fire", "Water"]);
    assert_eq!(loaded.multiplier("Water", "Fire"), 2.0);
    assert_eq!(loaded.multiplier("Fire", "Water"), 1.0);
    assert_no_temp_files(temp.path());
}
