//! Final compatibility regressions: unterminated-comment safety, BOM-aware
//! document loading, and strict card-roll integers.
//!
//! These pin the C# reference behaviors fixed in the final review:
//! System.Text.Json rejects unterminated block comments, `File.ReadAllText`
//! sniffs byte-order marks, and plain `int` properties only honor the global
//! `AllowReadingFromString` option.

use pokemon_rpg_studio_core::json::{from_str_lenient, sanitize_lenient_json};
use pokemon_rpg_studio_core::models::{
    AppSettings, BoardItem, BoardItemKind, BoardPoint, ItemWikiBook, ShopBook, Whiteboard,
};
use pokemon_rpg_studio_core::rules::{CardRollSettings, TypeChart};
use pokemon_rpg_studio_core::storage::{ItemWikiStore, ShopStore, WhiteboardStore};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn utf16_le(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

fn utf16_be(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFE, 0xFF];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    bytes
}

fn utf8_bom(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(text.as_bytes());
    bytes
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

#[test]
fn unterminated_block_comment_after_valid_json_is_rejected() {
    for input in [
        r#"{"Version":1,"Sections":[],"Items":[]} /*"#,
        r#"{"Version":2,"Shops":[]} /*"#,
        r#"{"Cells":[],"Columns":2} /*"#,
        "{\"Theme\":\"Light\"} /*",
    ] {
        // The sanitizer hands the original text back unchanged ...
        let sanitized = sanitize_lenient_json(input);
        assert!(matches!(sanitized, Cow::Borrowed(_)), "input: {input:?}");
        assert_eq!(sanitized.as_ref(), input);
        // ... so serde diagnoses the trailing garbage instead of seeing a
        // valid document that could authorize an empty fallback.
        assert!(
            from_str_lenient::<Value>(input).is_err(),
            "input: {input:?}"
        );
    }

    let wiki = r#"{"Version":1,"Sections":[],"Items":[]} /*"#;
    assert!(ItemWikiBook::from_json(wiki).is_err());
    assert!(ShopBook::from_json(wiki).is_err());
    assert!(Whiteboard::from_json(wiki).is_err());
    assert!(AppSettings::from_json(wiki).is_err());
}

#[test]
fn unterminated_block_comment_inside_json_is_rejected() {
    for input in [
        r#"{"Version":1, /* "Sections": []}"#,
        r#"{"a": /* unterminated"#,
        r#"[1, 2, /*"#,
        "/* only an unterminated comment",
    ] {
        assert_eq!(sanitize_lenient_json(input).as_ref(), input);
        assert!(
            from_str_lenient::<Value>(input).is_err(),
            "accepted {input:?}"
        );
    }
}

#[test]
fn terminated_comments_and_line_comment_at_eof_remain_valid() {
    // A line comment running to EOF without a newline is valid in C#.
    let value: Value = from_str_lenient(r#"{"a":1} // trailing"#).unwrap();
    assert_eq!(value, json!({"a": 1}));
    let value: Value = from_str_lenient("{\"a\":1} // trailing\n").unwrap();
    assert_eq!(value, json!({"a": 1}));

    // Terminated block comments before, inside, and after the document.
    let value: Value = from_str_lenient("/* lead */ {\"a\": /* mid */ 1} /* tail */").unwrap();
    assert_eq!(value, json!({"a": 1}));

    // Comment markers inside strings are content, not comments.
    let value: Value = from_str_lenient(r#"{"a":"/* not a comment */ // x"}"#).unwrap();
    assert_eq!(value, json!({"a": "/* not a comment */ // x"}));

    // Trailing commas are still removed around blanked comments.
    let value: Value = from_str_lenient("{\"a\": [1, 2, /* c */],}").unwrap();
    assert_eq!(value, json!({"a": [1, 2]}));

    // A fully valid commented document still loads into a model.
    let book = ItemWikiBook::from_json(
        "/* header */ {\"Version\":1,\"Sections\":[\"General\"],// line\n\"Items\":[],} /* tail */",
    )
    .unwrap();
    assert_eq!(book.sections, ["General"]);
    assert!(book.items.is_empty());
}

#[test]
fn unterminated_comment_documents_fail_checked_store_loads() {
    let temp = TempDir::new().unwrap();

    let wiki = ItemWikiStore::new(temp.path().join("wiki"));
    fs::create_dir_all(wiki.directory()).unwrap();
    fs::write(
        wiki.items_file(),
        r#"{"Version":1,"Sections":[],"Items":[]} /*"#,
    )
    .unwrap();
    // The checked load reports the corruption instead of returning an empty
    // book that could authorize deleting every referenced picture.
    assert!(wiki.load_checked().is_err());
    assert!(suffixed(&wiki.items_file(), ".broken").is_file());
    // The compatibility wrapper still collapses to the default book.
    assert!(wiki.load().items.is_empty());

    let shops = ShopStore::new(temp.path().join("shops"));
    fs::create_dir_all(shops.directory()).unwrap();
    fs::write(shops.shops_file(), r#"{"Version":2,"Shops":[]} /*"#).unwrap();
    assert!(shops.load_checked().is_err());
    assert!(suffixed(&shops.shops_file(), ".broken").is_file());
    assert!(shops.load().shops.is_empty());
}

fn sample_board() -> Whiteboard {
    let mut board = Whiteboard {
        show_grid: true,
        columns: 2,
        rows: 1,
        ..Whiteboard::default()
    }
    .normalized();
    board.cells[0].items.push(BoardItem {
        kind: BoardItemKind::Stroke,
        thickness: 4.0,
        points: vec![BoardPoint::new(1.0, 2.0), BoardPoint::new(3.0, 4.0)],
        ..BoardItem::default()
    });
    board.cells[0].items.push(BoardItem {
        kind: BoardItemKind::Image,
        image_file: Some("pic.png".to_owned()),
        width: 10.0,
        height: 10.0,
        ..BoardItem::default()
    });
    board.cells[1].items.push(BoardItem {
        kind: BoardItemKind::Text,
        // Non-ASCII text including a surrogate pair exercises the UTF-16
        // decoder beyond plain ASCII.
        text: Some("Pokémon 🎉".to_owned()),
        ..BoardItem::default()
    });
    board
}

#[test]
fn whiteboard_loads_utf16_documents_without_losing_items() {
    let temp = TempDir::new().unwrap();
    let store = WhiteboardStore::new(temp.path().join("board"));
    let board = sample_board();
    store.save(&board).unwrap();
    let json = fs::read_to_string(store.board_file()).unwrap();

    for (name, bytes) in [
        ("utf16le", utf16_le(&json)),
        ("utf16be", utf16_be(&json)),
        ("utf8-bom", utf8_bom(&json)),
    ] {
        fs::write(store.board_file(), &bytes).unwrap();
        let loaded = store
            .load_checked()
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(loaded.all_items().count(), 3, "{name}");
        assert_eq!(loaded, board, "{name} round trip lost items");
        // The compatibility wrapper reads the same document identically.
        assert_eq!(store.load(), board, "{name}");
    }

    // Saving again writes compact UTF-8 which reloads losslessly.
    fs::write(store.board_file(), utf16_le(&json)).unwrap();
    let loaded = store.load_checked().unwrap();
    store.save(&loaded).unwrap();
    assert_eq!(store.load_checked().unwrap(), board);
    let saved = fs::read_to_string(store.board_file()).unwrap();
    assert!(!saved.contains('\n'));
}

#[test]
fn whiteboard_load_checked_distinguishes_missing_from_corrupt() {
    let temp = TempDir::new().unwrap();
    let store = WhiteboardStore::new(temp.path().join("board"));

    // Missing file: normalized default, not an error.
    let missing = store.load_checked().unwrap();
    assert_eq!(missing.all_items().count(), 0);
    assert_eq!(missing.cells.len(), 6);

    // Corrupt file: error annotated with the path; the file is untouched and
    // (unlike shop/wiki) no .broken backup is written.
    fs::create_dir_all(store.directory()).unwrap();
    fs::write(store.board_file(), "{ corrupt board").unwrap();
    let error = store
        .load_checked()
        .expect_err("corrupt board must not load as empty");
    assert!(error.to_string().contains("board.json"), "{error}");
    assert_eq!(
        fs::read_to_string(store.board_file()).unwrap(),
        "{ corrupt board"
    );
    assert!(!suffixed(&store.board_file(), ".broken").exists());
    // The compatibility wrapper still collapses to the normalized default.
    let fallback = store.load();
    assert_eq!(fallback.all_items().count(), 0);
    assert_eq!(fallback.cells.len(), 6);

    // An unterminated comment is corruption too, not an empty board.
    fs::write(store.board_file(), r#"{"Cells":[]} /*"#).unwrap();
    assert!(store.load_checked().is_err());

    // Unreadable file (a directory at board.json): also an error, distinct
    // from a missing document.
    fs::remove_file(store.board_file()).unwrap();
    fs::create_dir(store.board_file()).unwrap();
    assert!(store.load_checked().is_err());
}

#[test]
fn type_chart_loads_utf16_documents() {
    let temp = TempDir::new().unwrap();
    let file = temp.path().join(TypeChart::FILE_NAME);
    let json =
        r#"{"types":["Fire","Water"],"damage_taken":{"Fire":{"Water":0.5},"Water":{"Fire":2}}}"#;

    for (name, bytes) in [
        ("utf16le", utf16_le(json)),
        ("utf16be", utf16_be(json)),
        ("utf8-bom", utf8_bom(json)),
    ] {
        fs::write(&file, &bytes).unwrap();
        let chart = TypeChart::load(&file).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(chart.types, ["Fire", "Water"], "{name}");
        assert_eq!(chart.multiplier("Water", "Fire"), 0.5, "{name}");
        assert_eq!(chart.multiplier("Fire", "Water"), 2.0, "{name}");
        assert_eq!(chart.multiplier("Fire", "Fire"), 1.0, "{name}");
        let via_dir = TypeChart::load_or_default(temp.path()).unwrap();
        assert_eq!(via_dir, chart, "{name}");
    }

    // A missing file still falls back to the built-in chart.
    fs::remove_file(&file).unwrap();
    assert_eq!(
        TypeChart::load_or_default(temp.path()).unwrap(),
        TypeChart::default()
    );
}

#[test]
fn card_roll_settings_accept_integer_numbers_and_strings() {
    let settings: CardRollSettings = from_str_lenient(
        r#"{"Normal1":7,"Normal2":"33","Normal3":66,"Shiny1":"22","Shiny2":44,"Platine1":100,"Dexnav":"0"}"#,
    )
    .unwrap();
    assert_eq!(
        settings,
        CardRollSettings {
            normal1: 7,
            normal2: 33,
            normal3: 66,
            shiny1: 22,
            shiny2: 44,
            platine1: 100,
            dexnav: 0,
        }
    );

    // Missing fields keep their defaults and keys stay case-insensitive.
    let partial: CardRollSettings = from_str_lenient(r#"{"normal1":"5"}"#).unwrap();
    assert_eq!(partial.normal1, 5);
    assert_eq!(partial.normal2, 33);
    assert_eq!(partial.platine1, 100);

    // Boundary values and signed/whitespace-padded strings read like C#.
    let boundaries: CardRollSettings =
        from_str_lenient(r#"{"Normal1":-2147483648,"Normal2":2147483647,"Dexnav":" -5 "}"#)
            .unwrap();
    assert_eq!(boundaries.normal1, i32::MIN);
    assert_eq!(boundaries.normal2, i32::MAX);
    assert_eq!(boundaries.dexnav, -5);

    // Round-trip writes plain JSON numbers.
    let round_trip: CardRollSettings =
        from_str_lenient(&serde_json::to_string(&settings).unwrap()).unwrap();
    assert_eq!(round_trip, settings);
}

#[test]
fn card_roll_settings_reject_non_integer_values() {
    for value in [
        "1.5",         // fractional number
        "1.0",         // fractional text form, like C# GetInt32
        "1e2",         // exponent form
        "true",        // boolean
        "null",        // null for a non-nullable int
        r#""abc""#,    // non-numeric string
        r#""1.5""#,    // fractional string
        "2147483648",  // out of range positive
        "-2147483649", // out of range negative
    ] {
        for field in [
            "Normal1", "Normal2", "Normal3", "Shiny1", "Shiny2", "Platine1", "Dexnav",
        ] {
            let input = format!(r#"{{"{field}":{value}}}"#);
            assert!(
                from_str_lenient::<CardRollSettings>(&input).is_err(),
                "accepted {input}"
            );
        }
    }
}

#[test]
fn app_settings_nested_card_roll_settings_are_strict() {
    // Valid nested values, including integer strings, load like C#.
    let settings =
        AppSettings::from_json(r#"{"Theme":"Light","Cards":{"Normal1":"7","Shiny2":44}}"#).unwrap();
    assert_eq!(settings.theme, "Light");
    assert_eq!(settings.cards.normal1, 7);
    assert_eq!(settings.cards.shiny2, 44);
    assert_eq!(settings.cards.normal2, 33);

    // Invalid nested values reject the document instead of being coerced.
    for cards in [
        r#"{"Normal1":1.5}"#,
        r#"{"Normal1":true}"#,
        r#"{"Normal1":null}"#,
        r#"{"Normal1":"abc"}"#,
        r#"{"Dexnav":2147483648}"#,
    ] {
        let input = format!(r#"{{"Cards":{cards}}}"#);
        assert!(AppSettings::from_json(&input).is_err(), "accepted {input}");
    }

    // A null Cards object still means "missing" via null_default.
    let settings = AppSettings::from_json(r#"{"Cards":null}"#).unwrap();
    assert_eq!(settings.cards, CardRollSettings::default());
}

#[test]
fn app_settings_load_falls_back_to_defaults_on_invalid_card_values() {
    let temp = TempDir::new().unwrap();
    let file = temp.path().join("settings.json");

    fs::write(&file, r#"{"Theme":"Light","Cards":{"Normal1":1.5}}"#).unwrap();
    assert_eq!(AppSettings::load(&file), AppSettings::default());

    fs::write(&file, r#"{"Theme":"Light","Cards":{"Normal1":"7"}}"#).unwrap();
    let loaded = AppSettings::load(&file);
    assert_eq!(loaded.theme, "Light");
    assert_eq!(loaded.cards.normal1, 7);
}
