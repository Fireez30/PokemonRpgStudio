//! Regression tests for the C# JSON/storage compatibility fixes.
//!
//! Each test names the finding it guards. The expected behaviors are taken
//! from the C# reference (`System.Text.Json` with `PropertyNameCaseInsensitive`,
//! `AllowReadingFromString`, and the explicit `FlexibleIntConverter` fields).

use pokemon_rpg_studio_core::data::GameData;
use pokemon_rpg_studio_core::json::{decode_text_bytes, read_text_file};
use pokemon_rpg_studio_core::models::{
    AbilityData, AppSettings, MoveData, MoveSortKey, PokemonSpecies, SheetPlayState, SheetRecord,
    SheetSortKey, SheetState, ShopItem, TeamRecord, TeamSlot,
};
use pokemon_rpg_studio_core::storage::{
    AppPaths, MarkdownSheetImporter, ShopStore, UserLibrary, WebsiteImporter,
};
use rust_decimal::Decimal;
use serde_json::json;
use std::fs;
use std::str::FromStr;
use tempfile::TempDir;

// ── Finding 1: key matching is case-insensitive only, not separator-insensitive ──

#[test]
fn f1_separator_variants_fall_to_extension_data_instead_of_collapsing() {
    // C# reads {"pokemon_level":12,"PokemonLevel":99} as Level=12 with
    // PokemonLevel preserved in [JsonExtensionData]; it must not overwrite.
    let state: SheetState =
        serde_json::from_str(r#"{"pokemon_level":12,"PokemonLevel":99}"#).unwrap();
    assert_eq!(state.level, 12.0);
    assert_eq!(state.extra["PokemonLevel"], json!(99));

    // pokemonName vs pokemon_name are distinct keys.
    let record: SheetRecord =
        serde_json::from_str(r#"{"pokemonName":"a","pokemon_name":"b"}"#).unwrap();
    assert_eq!(record.pokemon_name, "a");
    assert_eq!(record.extra["pokemon_name"], json!("b"));
}

#[test]
fn f1_exact_case_insensitive_duplicates_are_last_wins() {
    // Keys differing only by case both match; the last in document order wins,
    // matching System.Text.Json.
    let state: SheetState =
        serde_json::from_str(r#"{"pokemon_level":12,"Pokemon_Level":99}"#).unwrap();
    assert_eq!(state.level, 99.0);
    let state: SheetState =
        serde_json::from_str(r#"{"Pokemon_Level":99,"pokemon_level":12}"#).unwrap();
    assert_eq!(state.level, 12.0);
}

#[test]
fn f1_case_only_variants_still_match() {
    let state: SheetState =
        serde_json::from_str(r#"{"CHOSEN_POKEMON":"pikachu","POKEMON_LEVEL":7}"#).unwrap();
    assert_eq!(state.chosen_pokemon, "pikachu");
    assert_eq!(state.level, 7.0);
}

// ── Finding 2: null_default scoped to actual C# nullability ──

#[test]
fn f2_non_nullable_fields_reject_explicit_null() {
    // SheetState State and List<TeamSlot?> Slots are non-nullable reference
    // types in C#; the reference importer skips records that carry null.
    assert!(serde_json::from_str::<SheetRecord>(r#"{"state":null}"#).is_err());
    assert!(serde_json::from_str::<TeamRecord>(r#"{"slots":null}"#).is_err());
    // Non-nullable value types reject null outright.
    assert!(serde_json::from_str::<TeamSlot>(r#"{"isMega":null}"#).is_err());
    assert!(serde_json::from_str::<SheetPlayState>(r#"{"injuriesIncludeDamage":null}"#).is_err());
}

#[test]
fn f2_genuinely_nullable_fields_still_accept_null() {
    // Do not globally reject nullable fields the reference accepts.
    let record: SheetRecord = serde_json::from_str(r#"{"play":null}"#).unwrap();
    assert_eq!(record.play, None);
    let play: SheetPlayState = serde_json::from_str(r#"{"currentHp":null}"#).unwrap();
    assert_eq!(play.current_hp, None);
    let slot: TeamSlot = serde_json::from_str(r#"{"cardId":null}"#).unwrap();
    assert_eq!(slot.card_id, None);
    let team: TeamRecord = serde_json::from_str(r#"{"trainerImagePath":null}"#).unwrap();
    assert_eq!(team.trainer_image_path, None);
    // Missing non-nullable fields still fall back to their defaults.
    let record: SheetRecord = serde_json::from_str(r#"{"pokemonName":"x"}"#).unwrap();
    assert_eq!(record.state, SheetState::default());
    let team: TeamRecord = serde_json::from_str(r#"{"name":"t"}"#).unwrap();
    assert_eq!(team.slots.len(), TeamRecord::SIZE);
}

#[test]
fn f2_website_import_skips_null_state_and_null_slots() {
    let temp = TempDir::new().unwrap();
    let source = temp.path().join("server");
    fs::create_dir_all(source.join("pokemon_cards")).unwrap();
    fs::create_dir_all(source.join("teams")).unwrap();
    fs::write(
        source.join("pokemon_cards/null-state.json"),
        r#"{"id":"nullstate","pokemonName":"pikachu","state":null}"#,
    )
    .unwrap();
    fs::write(
        source.join("pokemon_cards/good.json"),
        r#"{"id":"good","pokemonName":"pikachu","state":{"pokemon_level":5}}"#,
    )
    .unwrap();
    fs::write(
        source.join("teams/null-slots.json"),
        r#"{"id":"nullslots","name":"T","slots":null}"#,
    )
    .unwrap();
    fs::write(
        source.join("teams/good.json"),
        r#"{"id":"goodteam","name":"T","slots":[]}"#,
    )
    .unwrap();

    let target =
        UserLibrary::new(AppPaths::with_overrides(temp.path().join("home"), None, None).unwrap())
            .unwrap();
    let report = WebsiteImporter::import_path_without_data(&source, &target).unwrap();
    assert_eq!(
        (report.sheets, report.teams, report.skipped),
        (1, 1, 2),
        "null state/slots records are skipped like the reference"
    );
    assert!(target.sheets.get("good").unwrap().is_some());
    assert!(target.sheets.get("nullstate").unwrap().is_none());
    assert!(target.teams.get("goodteam").unwrap().is_some());
    assert!(target.teams.get("nullslots").unwrap().is_none());
}

// ── Finding 3: strict numeric adapters on strict C# fields ──

#[test]
fn f3_strict_int_fields_reject_fraction_bool_null_and_out_of_range() {
    // Dictionary<string,int> points (no converter in C#).
    assert!(
        serde_json::from_str::<SheetState>(r#"{"pokemon_points_by_stats":{"HP":1.5}}"#).is_err()
    );
    assert!(
        serde_json::from_str::<SheetState>(r#"{"pokemon_points_by_stats":{"HP":true}}"#).is_err()
    );
    assert!(
        serde_json::from_str::<SheetState>(r#"{"pokemon_points_by_stats":{"HP":null}}"#).is_err()
    );
    assert!(
        serde_json::from_str::<SheetState>(r#"{"pokemon_points_by_stats":{"HP":5000000000}}"#)
            .is_err()
    );
    // Nullable int currentHp.
    assert!(serde_json::from_str::<SheetPlayState>(r#"{"currentHp":true}"#).is_err());
    assert!(serde_json::from_str::<SheetPlayState>(r#"{"currentHp":1.5}"#).is_err());
    // Plain int play-state fields.
    assert!(serde_json::from_str::<SheetPlayState>(r#"{"injuries":2.5}"#).is_err());
    assert!(serde_json::from_str::<SheetPlayState>(r#"{"maxHpModifier":null}"#).is_err());
    // Shop int Quantity / decimal Price.
    assert!(serde_json::from_str::<ShopItem>(r#"{"Name":"X","Quantity":1.5,"Price":1}"#).is_err());
    assert!(serde_json::from_str::<ShopItem>(r#"{"Name":"X","Quantity":1,"Price":null}"#).is_err());
    assert!(serde_json::from_str::<ShopItem>(r#"{"Name":"X","Quantity":null,"Price":1}"#).is_err());
}

#[test]
fn f3_strict_int_fields_still_accept_integer_numbers_and_numeric_strings() {
    // AllowReadingFromString: integer strings are fine.
    let state: SheetState =
        serde_json::from_str(r#"{"pokemon_points_by_stats":{"HP":"3","ATK":2}}"#).unwrap();
    assert_eq!(state.points_by_stat["HP"], 3);
    assert_eq!(state.points_by_stat["ATK"], 2);
    let play: SheetPlayState =
        serde_json::from_str(r#"{"currentHp":"5","injuries":"2","maxHpModifier":"10"}"#).unwrap();
    assert_eq!(play.current_hp, Some(5));
    assert_eq!(play.injuries, 2);
    assert_eq!(play.max_hp_modifier, 10);
    let item: ShopItem =
        serde_json::from_str(r#"{"Name":"Potion","Quantity":"3","Price":"12.50"}"#).unwrap();
    assert_eq!(item.quantity, 3);
    assert_eq!(item.price, Decimal::from_str("12.50").unwrap());
}

#[test]
fn f3_flexible_converter_fields_keep_their_rounding_and_string_behavior() {
    // Fields explicitly marked FlexibleIntConverter keep ties-to-even rounding
    // and numeric-string support (MoveData.damage_base, SheetState experience).
    for (input, expected) in [
        (json!(2.5), 2),
        (json!(3.5), 4),
        (json!(-2.5), -2),
        (json!("3.5"), 4),
        (json!(" 42 "), 42),
        (json!("bad"), 0),
        (serde_json::Value::Null, 0),
        (json!(true), 0),
    ] {
        let mv: MoveData = serde_json::from_value(json!({"damage_base": input})).unwrap();
        assert_eq!(mv.damage_base, expected, "input was {input}");
    }
    // experience clamps after the flexible read.
    let state: SheetState = serde_json::from_str(r#"{"pokemon_experience":150}"#).unwrap();
    assert_eq!(state.experience, 100);
    let state: SheetState = serde_json::from_str(r#"{"pokemon_experience":"57"}"#).unwrap();
    assert_eq!(state.experience, 57);
}

// ── Finding 4: undefined numeric enum settings must not reset the file ──

#[test]
fn f4_undefined_enum_value_preserves_other_settings() {
    let settings =
        AppSettings::from_json(r#"{"SheetSort":99,"Theme":"Light","MoveSort":77}"#).unwrap();
    assert_eq!(settings.theme, "Light");
    assert_eq!(settings.sheet_sort, SheetSortKey::Nickname);
    assert_eq!(settings.move_sort, MoveSortKey::Name);
    assert_eq!(settings.image_base_url, AppSettings::DEFAULT_IMAGE_BASE_URL);
}

#[test]
fn f4_null_and_fractional_enum_values_are_still_rejected() {
    // The reference throws for these, so the whole load falls back to defaults.
    assert!(AppSettings::from_json(r#"{"SheetSort":null}"#).is_err());
    assert!(AppSettings::from_json(r#"{"SheetSort":4.5}"#).is_err());
    assert!(AppSettings::from_json(r#"{"SheetSort":"bad"}"#).is_err());
    assert!(AppSettings::from_json(r#"{"SheetSort":true}"#).is_err());
    // Valid values (number or numeric string) still map to the right variant.
    let settings = AppSettings::from_json(r#"{"SheetSort":"4","MoveSort":3}"#).unwrap();
    assert_eq!(settings.sheet_sort, SheetSortKey::Updated);
    assert_eq!(settings.move_sort, MoveSortKey::Frequency);
}

// ── Finding 5: legacy move-object "name" is ordinal case-sensitive ──

#[test]
fn f5_legacy_move_name_key_is_case_sensitive() {
    let state: SheetState = serde_json::from_str(
        r#"{"pokemon_chosen_moves":[{"Name":"A"},{"NAME":"B"},{"name":"C"}]}"#,
    )
    .unwrap();
    assert_eq!(
        state.chosen_moves,
        ["C"],
        "only the exact lowercase 'name' key counts"
    );
}

// ── Finding 6: BOM-aware UTF-8/UTF-16/UTF-32 reading ──

#[test]
fn f6_decode_text_bytes_strips_bom_and_decodes_utf16_utf32() {
    // UTF-8 BOM.
    assert_eq!(decode_text_bytes(&[0xEF, 0xBB, 0xBF, b'a']), "a");
    // UTF-16 LE / BE.
    assert_eq!(
        decode_text_bytes(&[0xFF, 0xFE, b'a', 0x00, b'b', 0x00]),
        "ab"
    );
    assert_eq!(
        decode_text_bytes(&[0xFE, 0xFF, 0x00, b'a', 0x00, b'b']),
        "ab"
    );
    // UTF-32 LE / BE (checked before the UTF-16 LE marker they share).
    assert_eq!(
        decode_text_bytes(&[0xFF, 0xFE, 0x00, 0x00, b'a', 0x00, 0x00, 0x00]),
        "a"
    );
    assert_eq!(
        decode_text_bytes(&[0x00, 0x00, 0xFE, 0xFF, 0x00, 0x00, 0x00, b'a']),
        "a"
    );
    // No BOM is plain UTF-8; a non-ASCII char round-trips.
    assert_eq!(decode_text_bytes("Pokémon".as_bytes()), "Pokémon");
}

#[test]
fn f6_utf16_json_file_loads_through_the_record_store() {
    let temp = TempDir::new().unwrap();
    let library =
        UserLibrary::new(AppPaths::with_overrides(temp.path(), None, None).unwrap()).unwrap();
    let id = "11111111-2222-3333-4444-555555555555";
    let json = r#"{"id":"11111111-2222-3333-4444-555555555555","pokemonName":"pikachu","state":{"pokemon_level":9}}"#;
    // Encode as UTF-16 LE with BOM, like a Windows tool would write.
    let mut bytes = vec![0xFF, 0xFE];
    for unit in json.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let file = library.paths.sheets().join(format!("{id}.json"));
    fs::write(&file, &bytes).unwrap();

    // The shared reader decodes the UTF-16LE BOM back to the original JSON.
    assert_eq!(read_text_file(&file).unwrap(), json);

    let loaded = library
        .sheets
        .get(id)
        .unwrap()
        .expect("UTF-16 file should load");
    assert_eq!(loaded.pokemon_name, "pikachu");
    assert_eq!(loaded.state.level, 9.0);
}

#[test]
fn f6_markdown_title_after_bom_is_parsed_cleanly() {
    let temp = TempDir::new().unwrap();
    let source = temp.path().join("md");
    fs::create_dir_all(&source).unwrap();
    let markdown = format!("# Pikachu\n{}", minimal_sheet_body("1"));
    // UTF-8 BOM before the title must not leak into the parsed species name.
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(markdown.as_bytes());
    fs::write(source.join("pikachu.md"), &bytes).unwrap();

    let data = markdown_data();
    let target =
        UserLibrary::new(AppPaths::with_overrides(temp.path().join("home"), None, None).unwrap())
            .unwrap();
    let report = WebsiteImporter::import_path(&source, &target, Some(&data)).unwrap();
    assert_eq!(
        report.sheets, 1,
        "BOM markdown should import: {:?}",
        report.warnings
    );
    let sheet = target.sheets.list().unwrap().remove(0);
    assert_eq!(sheet.pokemon_name, "pikachu");
}

// ── Finding 7: timestamps reject null; offsets normalize to UTC ──

#[test]
fn f7_explicit_null_timestamp_is_rejected() {
    assert!(serde_json::from_str::<SheetRecord>(r#"{"createdAt":null}"#).is_err());
    assert!(serde_json::from_str::<TeamRecord>(r#"{"updatedAt":null}"#).is_err());
    // A missing timestamp still defaults (the field initializer).
    let record: SheetRecord = serde_json::from_str(r#"{"pokemonName":"x"}"#).unwrap();
    let _ = record.created_at;
}

#[test]
fn f7_offsets_are_normalized_to_utc_documented_difference() {
    // The reference DateTimeOffset keeps the original offset; the Rust models
    // store DateTime<Utc>, so the instant is preserved but the offset is not.
    let record: SheetRecord =
        serde_json::from_str(r#"{"createdAt":"2026-05-07T10:30:52+02:00"}"#).unwrap();
    let serialized = serde_json::to_value(&record).unwrap();
    assert_eq!(serialized["createdAt"], json!("2026-05-07T08:30:52+00:00"));
}

// ── Finding 8: decimal exponent notation ──

#[test]
fn f8_decimal_accepts_exponent_notation_without_precision_loss() {
    let item: ShopItem = serde_json::from_str(r#"{"Name":"X","Quantity":1,"Price":1e2}"#).unwrap();
    assert_eq!(item.price, Decimal::from(100));
    let item: ShopItem =
        serde_json::from_str(r#"{"Name":"X","Quantity":1,"Price":1.5e1}"#).unwrap();
    assert_eq!(item.price, Decimal::from_str("15").unwrap());
    let item: ShopItem =
        serde_json::from_str(r#"{"Name":"X","Quantity":1,"Price":9.7e-7}"#).unwrap();
    assert_eq!(item.price, Decimal::from_str("0.00000097").unwrap());
    // High-precision plain notation is still exact.
    let literal = "12345678901234567890.1234";
    let item: ShopItem =
        serde_json::from_str(&format!(r#"{{"Name":"X","Quantity":1,"Price":{literal}}}"#)).unwrap();
    assert_eq!(item.price, Decimal::from_str(literal).unwrap());
}

#[test]
fn f8_shop_book_load_save_round_trips_exponent_prices() {
    let temp = TempDir::new().unwrap();
    let store = ShopStore::new(temp.path());
    fs::create_dir_all(store.directory()).unwrap();
    fs::write(
        store.shops_file(),
        r#"{"Version":2,"Shops":[{"Id":"a","Name":"Mart","Items":[{"Name":"X","Quantity":1,"Price":1e2}]}]}"#,
    )
    .unwrap();
    let book = store.load();
    assert_eq!(book.shops[0].items[0].price, Decimal::from(100));
    // Saving writes a plain JSON number that loads back to the same value.
    store.save(&book).unwrap();
    let reloaded = store.load();
    assert_eq!(reloaded.shops[0].items[0].price, Decimal::from(100));
    let text = fs::read_to_string(store.shops_file()).unwrap();
    assert!(
        text.contains("\"Price\": 100") || text.contains("\"Price\":100"),
        "{text}"
    );
}

// ── Finding 9: Markdown loyalty is clamped to 1…10 ──

#[test]
fn f9_markdown_loyalty_is_clamped_to_the_reference_range() {
    let data = markdown_data();
    // Note: the number regex captures only digits (no sign), as in the
    // reference, so a written "-5" reads as 5 on both sides; the clamp cases
    // below are the ones that actually reach the setter out of range.
    for (raw, expected) in [
        ("0", 1),
        ("99", 10),
        ("7", 7),
        ("7.5", 8),   // Math.Round ties-to-even, in range
        ("0.4", 1),   // rounds to 0, then clamps to 1
        ("10.6", 10), // rounds to 11, then clamps to 10
    ] {
        let markdown = format!("# Pikachu\n{}", minimal_sheet_body(raw));
        let result = MarkdownSheetImporter::parse_default(&markdown, &data).unwrap();
        assert_eq!(result.sheet.state.loyalty, expected, "Loyalty: {raw}");
    }
}

// ── Finding 14: any-to-string keeps numeric spelling (arbitrary_precision) ──

#[test]
fn f14_any_to_string_preserves_plain_decimal_spelling() {
    // Numbers read from text keep their original spelling (matching
    // JsonElement.GetRawText for plain decimals).
    let mv: MoveData = serde_json::from_str(r#"{"roll":12.50}"#).unwrap();
    assert_eq!(mv.roll.as_deref(), Some("12.50"));
    // Known low-risk difference: object/array values are re-serialized
    // compactly rather than preserving the original whitespace.
    let mv: MoveData = serde_json::from_str("{\"roll\":{ \"x\": 1 }}").unwrap();
    assert_eq!(mv.roll.as_deref(), Some("{\"x\":1}"));
}

// ── shared fixtures ──

fn minimal_sheet_body(loyalty: &str) -> String {
    format!(
        "Card: None\nGender: Male\nNature: Neutral (HP)\nLevel: 1\nLoyalty: {loyalty}\nRarity: Normal\n\n## **Stats**\n\n| **Max HP**: 0+10=10 | x |\n| **Max ATK**: 0+0=0 | x |\n| **Max DEF**: 0+0=0 | x |\n| **Max SPATK**: 0+0=0 | x |\n| **Max SPDEF**: 0+0=0 | x |\n| **Max SPEED**: 0+0=0 | x |\n\n## **Moves** :\n\n| **Move** | **Freq** |\n|---|---|\n\nTutor points = 0\n\n## **Notes**\n\ntutor moves : None\n"
    )
}

fn markdown_data() -> GameData {
    GameData::from_lists(
        vec![PokemonSpecies {
            name: "pikachu".to_owned(),
            pokemon_types: vec!["Electric".to_owned()],
            gender_ratio_m: Some(50.0),
            ..PokemonSpecies::default()
        }],
        Vec::<MoveData>::new(),
        Vec::<AbilityData>::new(),
    )
}
