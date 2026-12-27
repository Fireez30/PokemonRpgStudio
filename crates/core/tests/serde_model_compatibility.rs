use pokemon_rpg_studio_core::models::{
    AbilityRef, BoardItem, Formatting, LearnsetMove, MoveData, PokemonSpecies, SheetPlayState,
    SheetRecord, SheetState, Shop, ShopItem, Stat, TeamRecord, TeamSlot, Whiteboard, WikiItem,
    ZoneRecord, ZoneSections, ZoneTier,
};
use serde_json::{Value, json};

fn round_trip<T>(value: &T) -> T
where
    T: serde::Serialize + serde::de::DeserializeOwned,
{
    let json = serde_json::to_string(value).unwrap();
    serde_json::from_str(&json).unwrap()
}

#[test]
fn pokemon_species_matches_case_insensitive_keys_and_preserves_unknown_fields() {
    // System.Text.Json matches property names case-insensitively but otherwise
    // ordinally, so keys that differ only by case still match the canonical
    // snake_case name.
    let species: PokemonSpecies = serde_json::from_str(
        r#"{
            "Name":"pikachu",
            "STAT_HP":"7",
            "STAT_SP_ATK":8,
            "POKEMON_TYPES":"Electric",
            "GENDER_RATIO_M":"50.0",
            "BASE_ABILITIES":[{"Name":"Static","Id":"4"}],
            "FutureField":{"nested":[1,true,null]}
        }"#,
    )
    .unwrap();
    assert_eq!(species.name, "pikachu");
    assert_eq!(species.stat_hp, 7);
    assert_eq!(species.stat_sp_atk, 8);
    assert_eq!(species.pokemon_types, ["Electric"]);
    assert_eq!(species.gender_ratio_m, Some(50.0));
    assert_eq!(species.base_abilities[0].name, "Static");
    assert_eq!(species.base_abilities[0].id, 4);
    assert_eq!(
        species.extra["FutureField"],
        json!({"nested":[1,true,null]})
    );

    // Separators are significant: a variant that drops the underscores does
    // NOT match and is preserved as extension data instead of collapsing onto
    // the field (the C# reference behaves identically).
    let separated: PokemonSpecies = serde_json::from_str(
        r#"{"name":"pikachu","stat_hp":7,"StatSpAtk":8,"pokemonTypes":"Electric"}"#,
    )
    .unwrap();
    assert_eq!(separated.stat_hp, 7);
    assert_eq!(
        separated.stat_sp_atk, 0,
        "StatSpAtk must not match stat_sp_atk"
    );
    assert_eq!(separated.pokemon_types, Vec::<String>::new());
    assert_eq!(separated.extra["StatSpAtk"], json!(8));
    assert_eq!(separated.extra["pokemonTypes"], json!("Electric"));

    let encoded = serde_json::to_value(&species).unwrap();
    assert_eq!(encoded["FutureField"], species.extra["FutureField"]);
    assert!(encoded.get("Name").is_none());
    let decoded: PokemonSpecies = serde_json::from_value(encoded).unwrap();
    assert_eq!(decoded, species);
}

#[test]
fn move_data_matches_case_insensitive_keys_and_round_trips_extension_data() {
    let move_data: MoveData = serde_json::from_str(
        r#"{
            "Name":"Ember",
            "TYPES":"Fire",
            "ac":2,
            "DAMAGE_BASE":"4",
            "M_CLASS":"Special",
            "Roll":6,
            "FutureMove":{"x":1}
        }"#,
    )
    .unwrap();
    assert_eq!(move_data.name, "Ember");
    assert_eq!(move_data.types, ["Fire"]);
    assert_eq!(move_data.ac.as_deref(), Some("2"));
    assert_eq!(move_data.damage_base, 4);
    assert_eq!(move_data.move_class.as_deref(), Some("Special"));
    assert_eq!(move_data.roll.as_deref(), Some("6"));
    assert_eq!(move_data.extra["FutureMove"], json!({"x":1}));

    // Separator-dropping variants do not match and are kept as extension data.
    let separated: MoveData =
        serde_json::from_str(r#"{"name":"Ember","DamageBase":"4","MClass":"Special"}"#).unwrap();
    assert_eq!(
        separated.damage_base, -1,
        "DamageBase must not match damage_base"
    );
    assert_eq!(separated.extra["DamageBase"], json!("4"));
    assert_eq!(separated.extra["MClass"], json!("Special"));

    assert_eq!(round_trip(&move_data), move_data);
}

#[test]
fn sheet_state_matches_case_insensitive_keys_clamps_and_round_trips_extension_data() {
    let state: SheetState = serde_json::from_str(
        r#"{
            "CHOSEN_POKEMON":"pikachu",
            "POKEMON_LEVEL":"12.5",
            "POKEMON_EXPERIENCE":150,
            "POKEMON_LOYALTY":-3,
            "POKEMON_BASE_ABILITY":"Blaze",
            "POKEMON_CHOSEN_MOVES":[{"name":"Tackle"}],
            "REMAINING_ROLLS":"5",
            "FutureState":[1,{"x":true}]
        }"#,
    )
    .unwrap();
    assert_eq!(state.chosen_pokemon, "pikachu");
    assert_eq!(state.level, 12.5);
    assert_eq!(state.experience, 100);
    assert_eq!(state.loyalty, 1);
    assert_eq!(state.base_abilities, ["Blaze"]);
    assert_eq!(state.chosen_moves, ["Tackle"]);
    assert_eq!(state.remaining_rolls, 5);
    assert_eq!(state.extra["FutureState"], json!([1,{"x":true}]));

    // A separator-dropping variant falls to extension data rather than
    // collapsing onto the field.
    let separated: SheetState =
        serde_json::from_str(r#"{"chosen_pokemon":"pikachu","PokemonLevel":12}"#).unwrap();
    assert_eq!(separated.chosen_pokemon, "pikachu");
    assert_eq!(
        separated.level, 0.0,
        "PokemonLevel must not match pokemon_level"
    );
    assert_eq!(separated.extra["PokemonLevel"], json!(12));

    assert_eq!(round_trip(&state), state);
}

#[test]
fn sheet_record_matches_case_insensitive_keys_and_round_trips_extension_data() {
    let record: SheetRecord = serde_json::from_str(
        r#"{
            "ID":"a",
            "Nickname":"Sparky",
            "PokemonName":"pikachu",
            "STATE":{"pokemon_level":12},
            "CreatedAt":"2026-05-07T09:45:12.931Z",
            "UpdatedAt":"2026-05-07T10:30:52.338+00:00",
            "FutureRecord":{"keep":[1,2,3]}
        }"#,
    )
    .unwrap();
    assert_eq!(record.id, "a");
    assert_eq!(record.nickname, "Sparky");
    assert_eq!(record.pokemon_name, "pikachu");
    assert_eq!(record.state.level, 12.0);
    assert_eq!(record.extra["FutureRecord"], json!({"keep":[1,2,3]}));

    // pokemonName vs pokemon_name must not collapse: separators are
    // significant, so the snake_case variant is extension data. Likewise
    // {"pokemon_level":12,"PokemonLevel":99} keeps level=12 and preserves
    // PokemonLevel in the state's extension data instead of overwriting it.
    let separated: SheetRecord = serde_json::from_str(
        r#"{"pokemonName":"pikachu","pokemon_name":"other","state":{"pokemon_level":12,"PokemonLevel":99}}"#,
    )
    .unwrap();
    assert_eq!(separated.pokemon_name, "pikachu");
    assert_eq!(separated.extra["pokemon_name"], json!("other"));
    assert_eq!(separated.state.level, 12.0);
    assert_eq!(separated.state.extra["PokemonLevel"], json!(99));

    let encoded = serde_json::to_value(&record).unwrap();
    assert_eq!(encoded["FutureRecord"], record.extra["FutureRecord"]);
    assert_eq!(round_trip(&record), record);
}

#[test]
fn model_defaults_match_the_reference() {
    let ability = AbilityRef::default();
    assert_eq!(ability.name, "");
    assert_eq!(ability.effect.as_deref(), Some(""));
    assert_eq!(ability.id, -1);

    let learnset = LearnsetMove::default();
    assert_eq!(learnset.level, -1);
    assert_eq!(learnset.types, None);
    assert_eq!(learnset.r#type, None);

    let move_data = MoveData::default();
    assert_eq!(move_data.damage_base, -1);
    assert_eq!(move_data.roll.as_deref(), Some(""));
    assert_eq!(move_data.ac.as_deref(), Some(""));

    let state = SheetState::default();
    assert_eq!(state.experience, 0);
    assert_eq!(state.loyalty, 1);
    assert_eq!(state.remaining_rolls, 3);
    assert_eq!(state.rarity, "Normal");
    assert_eq!(state.card, "None");
    assert_eq!(state.points_by_stat.len(), 6);
    assert!(state.points_by_stat.values().all(|value| *value == 0));
    assert_eq!(SheetRecord::default().status, "Unused");
    assert_eq!(TeamSlot::default().rarity, "normal");
    assert_eq!(TeamRecord::default().selected_type, "Fire");
    assert_eq!(TeamRecord::default().slots.len(), 6);
}

#[test]
fn experience_and_loyalty_are_clamped_on_every_deserialize() {
    for (value, expected) in [
        ("42", 42),
        ("\"57\"", 57),
        ("150", 100),
        ("-5", 0),
        ("null", 0),
        ("\"invalid\"", 0),
    ] {
        let state: SheetState =
            serde_json::from_str(&format!("{{\"pokemon_experience\":{value}}}")).unwrap();
        assert_eq!(state.experience, expected);
    }
    for (value, expected) in [
        ("4", 4),
        ("\"8\"", 8),
        ("15", 10),
        ("0", 1),
        ("-3", 1),
        ("null", 1),
        ("\"invalid\"", 1),
    ] {
        let state: SheetState =
            serde_json::from_str(&format!("{{\"pokemon_loyalty\":{value}}}")).unwrap();
        assert_eq!(state.loyalty, expected);
    }
    let old: SheetRecord = serde_json::from_str(
        "{\"id\":\"a\",\"state\":{\"chosen_pokemon\":\"pikachu\",\"pokemon_level\":12}}",
    )
    .unwrap();
    assert_eq!(old.state.experience, 0);
    assert_eq!(old.state.loyalty, 1);
    assert_eq!(old.state.level, 12.0);

    let mut state = SheetState::default();
    state.set_experience(73);
    state.set_loyalty(6);
    assert_eq!(round_trip(&state).experience, 73);
    assert_eq!(round_trip(&state).loyalty, 6);
    state.set_experience(1000);
    state.set_loyalty(-1);
    assert_eq!((state.experience, state.loyalty), (100, 1));
}

#[test]
fn integer_maps_and_play_state_accept_numeric_strings() {
    let state: SheetState = serde_json::from_str(
        r#"{
            "pokemon_points_by_stats":{"HP":"3","ATK":2},
            "pokemon_db_buff_by_move_name":{"Ember":"4"}
        }"#,
    )
    .unwrap();
    assert_eq!(state.points(Stat::HP), 3);
    assert_eq!(state.points(Stat::ATK), 2);
    assert_eq!(state.db_buff_by_move["Ember"], 4);

    let play: SheetPlayState = serde_json::from_str(
        r#"{
            "currentHp":"5",
            "injuries":"2",
            "maxHpModifier":"10",
            "statModifiers":{"ATK":"2"},
            "combatStages":{"SPD":"-1"},
            "skillModifiers":{"Athl":"3"}
        }"#,
    )
    .unwrap();
    assert_eq!(play.current_hp, Some(5));
    assert_eq!(play.injuries, 2);
    assert_eq!(play.max_hp_modifier, 10);
    assert_eq!(play.modifier("ATK"), 2);
    assert_eq!(play.combat_stage("SPD"), -1);
    assert_eq!(play.skill_modifier("Athl"), 3);
    let json = serde_json::to_value(&play).unwrap();
    assert_eq!(json["currentHp"], json!(5));
    assert_eq!(json["statModifiers"]["ATK"], json!(2));
    assert_eq!(round_trip(&play), play);
}

#[test]
fn optional_fields_are_omitted_only_where_the_reference_omits_them() {
    let record = SheetRecord::default();
    let record_json = serde_json::to_value(&record).unwrap();
    assert!(record_json.get("play").is_none());
    assert!(record_json["state"].get("rolled_natures").is_none());
    assert!(
        serde_json::to_value(TeamRecord::default())
            .unwrap()
            .get("trainerImagePath")
            .is_none()
    );
    assert!(
        serde_json::to_value(ZoneRecord::default())
            .unwrap()
            .get("zoneName")
            .is_none()
    );
    let board_json = serde_json::to_value(Whiteboard::default()).unwrap();
    assert!(board_json.get("Items").is_none());
    assert!(board_json.get("Boxes").is_none());
    let learnset_json = serde_json::to_value(LearnsetMove::default()).unwrap();
    assert!(learnset_json.get("types").is_none());
    assert!(learnset_json.get("type").is_none());

    let move_json = serde_json::to_value(MoveData {
        frequency: None,
        ac: None,
        roll: None,
        move_class: None,
        range: None,
        effect: None,
        ..MoveData::default()
    })
    .unwrap();
    for key in ["frequency", "AC", "roll", "m_class", "range", "effect"] {
        assert_eq!(move_json[key], Value::Null, "{key} should be explicit null");
    }
    assert_eq!(
        serde_json::to_value(ShopItem::default()).unwrap()["Picture"],
        Value::Null
    );
    assert_eq!(
        serde_json::to_value(WikiItem::default()).unwrap()["Picture"],
        Value::Null
    );
    assert_eq!(
        serde_json::to_value(SheetPlayState::default()).unwrap()["currentHp"],
        Value::Null
    );
    assert_eq!(
        serde_json::to_value(TeamSlot::default()).unwrap()["cardId"],
        Value::Null
    );
    let board_item = serde_json::to_value(BoardItem::default()).unwrap();
    assert_eq!(board_item["Text"], Value::Null);
    assert_eq!(board_item["ImageFile"], Value::Null);
    assert_eq!(board_item["Pokemon"], Value::Null);
}

#[test]
fn guid_defaults_use_dotnet_d_and_n_formats() {
    for id in [
        SheetRecord::default().id,
        TeamRecord::default().id,
        ZoneRecord::default().id,
    ] {
        assert_eq!(id.len(), 36);
        assert_eq!(id.chars().filter(|character| *character == '-').count(), 4);
        assert_eq!(
            uuid::Uuid::parse_str(&id).unwrap().hyphenated().to_string(),
            id
        );
    }
    for id in [Shop::default().id, WikiItem::default().id] {
        assert_eq!(id.len(), 32);
        assert!(!id.contains('-'));
        assert!(id.chars().all(|character| character.is_ascii_hexdigit()));
        assert_eq!(uuid::Uuid::parse_str(&id).unwrap().simple().to_string(), id);
    }
}

#[test]
fn team_slots_normalize_to_six_and_levels_keep_their_flexible_format() {
    let team = TeamRecord::from_json(r#"{"name":"A","slots":[null,{"level":12.5},{"level":"7"}]}"#)
        .unwrap();
    assert_eq!(team.slots.len(), 6);
    assert_eq!(team.slots[0], None);
    assert_eq!(team.slots[1].as_ref().unwrap().level, "12.5");
    assert_eq!(team.slots[2].as_ref().unwrap().level, "7");
    assert!(team.slots[3..].iter().all(Option::is_none));
    let json = serde_json::to_value(&team).unwrap();
    assert_eq!(json["slots"][1]["level"], json!(12.5));
    assert_eq!(json["slots"][2]["level"], json!(7));

    let team = TeamRecord::from_json("{\"slots\":[{},{},{},{},{},{},{}]}").unwrap();
    assert_eq!(team.slots.len(), 6);
    assert_eq!(team.display_name(), " (6/6)");
}

#[test]
fn formatting_stat_and_zone_helpers_match_the_models() {
    assert_eq!(
        Formatting::title_case("pikachu delta form"),
        "Pikachu Delta Form"
    );
    assert_eq!(Formatting::title_case("two  spaces"), "Two  Spaces");
    assert_eq!(Formatting::capitalize("fIRE"), "FIRE");
    assert_eq!(Formatting::signed_number(2), "+2");
    assert_eq!(Formatting::signed_number(0), "0");
    assert_eq!(Formatting::signed_number(-2), "-2");
    assert_eq!(Formatting::collapse_whitespace("  a\n b\t"), "a b");
    assert_eq!(serde_json::to_string(&Stat::SPATK).unwrap(), "3");
    assert_eq!(serde_json::from_str::<Stat>("4").unwrap(), Stat::SPDEF);

    let mut sections = ZoneSections::default();
    sections.get_mut(ZoneTier::SuperRare).push("Mew".to_owned());
    assert_eq!(sections.get(ZoneTier::SuperRare), &["Mew".to_owned()]);
}

#[test]
fn species_display_gender_and_move_labels() {
    let species = PokemonSpecies {
        name: "mr. mime".to_owned(),
        gender_ratio_m: Some(-1.0),
        ..PokemonSpecies::default()
    };
    assert!(species.is_genderless());
    assert_eq!(species.display_name(), "Mr. Mime");
    assert_eq!(species.deep_clone(), species);
    let move_data = MoveData {
        types: vec![" Fire ".to_owned(), "".to_owned(), "Flying".to_owned()],
        ..MoveData::default()
    };
    assert_eq!(move_data.types_label(), "Fire / Flying");
    assert_eq!(MoveData::placeholder("Tackle").damage_base, 0);
}
