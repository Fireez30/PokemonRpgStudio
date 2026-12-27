use pokemon_rpg_studio_core::json::{from_str_lenient, to_string_compact, to_string_pretty};
use pokemon_rpg_studio_core::models::{
    LearnsetMove, MoveData, PokemonSpecies, SheetState, ShopItem, TeamSlot,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use std::str::FromStr;

fn species_with_types(value: Value) -> PokemonSpecies {
    serde_json::from_value(json!({ "pokemon_types": value })).unwrap()
}

#[test]
fn string_or_list_reads_all_supported_shapes_and_always_writes_an_array() {
    assert_eq!(
        species_with_types(Value::Null).pokemon_types,
        Vec::<String>::new()
    );
    assert_eq!(
        species_with_types(json!(" Fire ")).pokemon_types,
        [" Fire "]
    );
    assert_eq!(
        species_with_types(json!("  ")).pokemon_types,
        Vec::<String>::new()
    );
    assert_eq!(
        species_with_types(json!(["Fire", null, 3, true, {"x": 1}, ["a"]])).pokemon_types,
        ["Fire", "3", "True", "{\"x\":1}", "[\"a\"]"]
    );
    assert_eq!(species_with_types(json!(12.5)).pokemon_types, ["12.5"]);
    assert_eq!(species_with_types(json!(false)).pokemon_types, ["False"]);

    let json = serde_json::to_value(species_with_types(json!("Fire"))).unwrap();
    assert_eq!(json["pokemon_types"], json!(["Fire"]));
}

#[test]
fn nullable_learnset_types_distinguish_missing_null_and_empty() {
    let missing: LearnsetMove = serde_json::from_str("{}").unwrap();
    assert_eq!(missing.types, None);
    assert!(
        serde_json::to_value(&missing)
            .unwrap()
            .get("types")
            .is_none()
    );

    let null: LearnsetMove = serde_json::from_str("{\"types\":null}").unwrap();
    assert_eq!(null.types, Some(Vec::new()));
    assert_eq!(serde_json::to_value(&null).unwrap()["types"], json!([]));

    let singular: LearnsetMove = serde_json::from_str("{\"type\":\"Fire\"}").unwrap();
    assert_eq!(singular.all_types(), ["Fire"]);
    let plural: LearnsetMove =
        serde_json::from_str("{\"type\":\"Fire\",\"types\":[\"Water\",\"Flying\"]}").unwrap();
    assert_eq!(plural.all_types(), ["Water", "Flying"]);
}

#[test]
fn move_name_list_accepts_legacy_objects_and_writes_names_only() {
    let state: SheetState = serde_json::from_str(
        r#"{"pokemon_chosen_moves":[
            {"name":" Thunder Shock ","types":["Electric"],"damage_base":4},
            " Growl ", "", " ", 4, null,
            {"name":"Charm"}, {"name":4}
        ]}"#,
    )
    .unwrap();
    assert_eq!(state.chosen_moves, ["Thunder Shock", "Growl", "", "Charm"]);
    let json = serde_json::to_value(&state).unwrap();
    assert_eq!(
        json["pokemon_chosen_moves"],
        json!(["Thunder Shock", "Growl", "", "Charm"])
    );
    assert!(!json.to_string().contains("damage_base"));

    // The legacy object key is ordinal and case-sensitive (the C#
    // MoveNameListConverter uses JsonElement.TryGetProperty("name")): only an
    // exact "name" key counts, so {"Name": ...} is not a legacy move name.
    let cased: SheetState = serde_json::from_str(
        r#"{"pokemon_chosen_moves":[{"Name":"Charm"},{"NAME":"Charm"},{"name":"Charm"}]}"#,
    )
    .unwrap();
    assert_eq!(
        cased.chosen_moves,
        ["Charm"],
        "only the exact 'name' key counts"
    );

    for value in [
        Value::Null,
        json!("Growl"),
        json!({"name":"Growl"}),
        json!(4),
    ] {
        let state: SheetState = serde_json::from_value(json!({
            "pokemon_chosen_moves": value
        }))
        .unwrap();
        assert!(state.chosen_moves.is_empty());
    }
}

#[test]
fn flexible_int_reads_numbers_and_strings_with_ties_to_even() {
    for (value, expected) in [
        (json!(2.5), 2),
        (json!(3.5), 4),
        (json!(-2.5), -2),
        (json!("3.5"), 4),
        (json!(" 42 "), 42),
        (json!("bad"), 0),
        (Value::Null, 0),
        (json!(true), 0),
    ] {
        let move_data: MoveData = serde_json::from_value(json!({"damage_base": value})).unwrap();
        assert_eq!(move_data.damage_base, expected, "input was {value}");
    }
    let move_data = MoveData {
        damage_base: 7,
        ..MoveData::default()
    };
    assert_eq!(
        serde_json::to_value(move_data).unwrap()["damage_base"],
        json!(7)
    );
}

#[test]
fn flexible_double_and_nullable_double_preserve_their_distinct_defaults() {
    for (value, expected) in [
        (json!("7.5"), 7.5),
        (json!(30), 30.0),
        (json!("bad"), 0.0),
        (Value::Null, 0.0),
        (json!(false), 0.0),
    ] {
        let state: SheetState = serde_json::from_value(json!({"pokemon_level": value})).unwrap();
        assert_eq!(state.level, expected);
    }

    for (value, expected) in [
        (json!(87.5), Some(87.5)),
        (json!("87.5"), Some(87.5)),
        (json!(""), None),
        (json!("bad"), None),
        (Value::Null, None),
        (json!(true), None),
    ] {
        let species: PokemonSpecies = serde_json::from_value(json!({
            "gender_ratio_m": value
        }))
        .unwrap();
        assert_eq!(species.gender_ratio_m, expected);
    }
    let species = PokemonSpecies::default();
    let json = serde_json::to_value(species).unwrap();
    assert_eq!(json["gender_ratio_m"], json!(""));
    assert_eq!(json["gender_ratio_f"], json!(""));
}

#[test]
fn any_to_string_handles_scalars_objects_and_null() {
    for (value, expected) in [
        (json!("text"), Some("text".to_owned())),
        (json!(12.50), Some("12.5".to_owned())),
        (json!(true), Some("true".to_owned())),
        (json!(false), Some("false".to_owned())),
        (json!({"x": 1}), Some("{\"x\":1}".to_owned())),
        (Value::Null, None),
    ] {
        let move_data: MoveData = serde_json::from_value(json!({"roll": value})).unwrap();
        assert_eq!(move_data.roll, expected, "input was {value}");
    }
    let raw: MoveData = serde_json::from_str("{\"roll\":12.50}").unwrap();
    assert_eq!(raw.roll.as_deref(), Some("12.50"));

    let move_data = MoveData {
        roll: Some("12.5".to_owned()),
        ..MoveData::default()
    };
    assert_eq!(
        serde_json::to_value(move_data).unwrap()["roll"],
        json!("12.5")
    );
    let move_data = MoveData {
        roll: None,
        ..MoveData::default()
    };
    assert_eq!(
        serde_json::to_value(move_data).unwrap()["roll"],
        Value::Null
    );
}

#[test]
fn level_string_reads_strings_or_numbers_and_writes_numeric_text_as_numbers() {
    for (value, expected) in [
        (json!("45"), "45"),
        (json!(45), "45"),
        (json!(12.50), "12.5"),
        (Value::Null, ""),
        (json!(true), ""),
        (json!({"level": 4}), ""),
    ] {
        let slot: TeamSlot = serde_json::from_value(json!({"level": value})).unwrap();
        assert_eq!(slot.level, expected);
    }
    let raw: TeamSlot = serde_json::from_str("{\"level\":12.50}").unwrap();
    assert_eq!(raw.level, "12.50");

    for (level, expected) in [
        ("45", json!(45)),
        ("12.5", json!(12.5)),
        ("abc", json!("abc")),
        ("", json!("")),
    ] {
        let slot = TeamSlot {
            level: level.to_owned(),
            ..TeamSlot::default()
        };
        assert_eq!(serde_json::to_value(slot).unwrap()["level"], expected);
    }
}

#[test]
fn shop_price_is_an_exact_json_number_not_a_string() {
    let literal = "12345678901234567890.1234";
    let item: ShopItem = serde_json::from_str(&format!(
        "{{\"Name\":\"Expensive\",\"Quantity\":1,\"Price\":{literal}}}"
    ))
    .unwrap();
    assert_eq!(item.price, Decimal::from_str(literal).unwrap());
    let encoded = serde_json::to_string(&item).unwrap();
    assert!(
        encoded.contains(&format!("\"Price\":{literal}")),
        "{encoded}"
    );
    let value: Value = serde_json::from_str(&encoded).unwrap();
    assert!(value["Price"].is_number());
    assert_eq!(value["Price"].as_str(), None);

    let from_string: ShopItem =
        serde_json::from_str("{\"Name\":\"Potion\",\"Quantity\":\"3\",\"Price\":\"12.50\"}")
            .unwrap();
    assert_eq!(from_string.quantity, 3);
    assert_eq!(from_string.price, Decimal::from_str("12.50").unwrap());
    assert!(serde_json::from_str::<ShopItem>("{\"Price\":false}").is_err());
}

#[test]
fn lenient_reader_skips_comments_and_trailing_commas_but_not_string_contents() {
    let input = r#"{
        // line comment with } and ],
        "name": "A // B /* C */ \"Q\"",
        "pokemon_types": ["Fire",],
        "stat_hp": "7",
        /* block comment , ] } */
        "moves": [{"name":"Tackle","level":1,},],
    }"#;
    let species: PokemonSpecies = from_str_lenient(input).unwrap();
    assert_eq!(species.name, "A // B /* C */ \"Q\"");
    assert_eq!(species.pokemon_types, ["Fire"]);
    assert_eq!(species.stat_hp, 7);
    assert_eq!(species.moves[0].name, "Tackle");

    let pretty = to_string_pretty(&species).unwrap();
    let compact = to_string_compact(&species).unwrap();
    assert!(pretty.contains('\n'));
    assert!(!compact.contains('\n'));
    let from_pretty: PokemonSpecies = from_str_lenient(&pretty).unwrap();
    let from_compact: PokemonSpecies = from_str_lenient(&compact).unwrap();
    assert_eq!(from_pretty, species);
    assert_eq!(from_compact, species);
}
