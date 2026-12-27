use chrono::{Duration, TimeZone, Utc};
use pokemon_rpg_studio_core::models::{
    AbilitySortKey, AppSettings, MoveSortKey, RolledNature, SheetPlayState, SheetRecord,
    SheetSortKey, SheetState, TeamRecord, ZoneRecord,
};
use pokemon_rpg_studio_core::storage::folders;
use pokemon_rpg_studio_core::storage::sorting;
use pokemon_rpg_studio_core::storage::{
    AppPaths, JsonRecordStore, LibraryExporter, SheetFolders, SheetSorting, StorageError,
    UserLibrary, export_all,
};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn paths(root: &Path) -> AppPaths {
    AppPaths::with_overrides(root, None, None).unwrap()
}

fn sheet(nickname: &str, pokemon: &str, folder: &str) -> SheetRecord {
    SheetRecord {
        nickname: nickname.to_owned(),
        pokemon_name: pokemon.to_owned(),
        folder: folder.to_owned(),
        ..SheetRecord::default()
    }
}

fn names(records: &[SheetRecord]) -> Vec<&str> {
    records
        .iter()
        .map(|record| record.nickname.as_str())
        .collect()
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

#[test]
fn app_paths_create_directories_and_resolve_data_image_overrides() {
    let temp = TempDir::new().unwrap();
    let home = temp.path().join("home");
    let data = temp.path().join("custom-data");
    let images = temp.path().join("custom-images");
    let paths = AppPaths::from_lookup(|name| match name {
        AppPaths::HOME_ENV_VAR => Some(home.to_string_lossy().into_owned()),
        AppPaths::DATA_ENV_VAR => Some(data.to_string_lossy().into_owned()),
        AppPaths::IMAGES_ENV_VAR => Some(images.to_string_lossy().into_owned()),
        _ => None,
    })
    .unwrap();

    assert_eq!(paths.root(), home);
    for directory in [
        paths.root.clone(),
        paths.sheets(),
        paths.teams(),
        paths.zones(),
        paths.data(),
    ] {
        assert!(
            directory.is_dir(),
            "{} was not created",
            directory.display()
        );
    }
    assert_eq!(paths.whiteboard(), home.join("whiteboard"));
    assert_eq!(paths.shops(), home.join("shops"));
    assert_eq!(paths.item_wiki(), home.join("wiki"));
    assert_eq!(paths.settings_file(), home.join("settings.json"));
    assert_eq!(paths.data(), home.join("data"));
    assert_eq!(paths.images(), home.join("data/images"));
    assert_eq!(paths.data_dir(), data);
    assert_eq!(paths.images_dir(), images);

    let data_only =
        AppPaths::with_overrides(temp.path().join("data-only"), Some(data.clone()), None).unwrap();
    assert_eq!(data_only.resolve_images_dir(), data.join("images"));
}

#[test]
fn record_ids_are_restricted_and_invalid_id_operations_are_safe() {
    let temp = TempDir::new().unwrap();
    let store = JsonRecordStore::<SheetRecord>::new(temp.path()).unwrap();
    assert!(JsonRecordStore::<SheetRecord>::is_valid_id("abc-123"));
    assert!(JsonRecordStore::<SheetRecord>::is_valid_id(&"a".repeat(64)));
    let too_long = "a".repeat(65);
    for invalid in ["", too_long.as_str(), "a_b", "../escape", "a/b", "pokémon"] {
        assert!(
            !JsonRecordStore::<SheetRecord>::is_valid_id(invalid),
            "{invalid}"
        );
    }

    assert!(!store.exists("../escape"));
    assert!(matches!(
        store.get("../escape"),
        Err(StorageError::InvalidId(_))
    ));
    assert!(matches!(
        store.delete("../escape"),
        Err(StorageError::InvalidId(_))
    ));
    assert_eq!(store.get("missing").unwrap().map(|_| ()), None);
    assert!(!store.delete("missing").unwrap());

    let mut record = sheet("Safe", "pikachu", "");
    record.id = "../escape".to_owned();
    store.save(&mut record, false).unwrap();
    assert!(JsonRecordStore::<SheetRecord>::is_valid_id(&record.id));
    assert_eq!(record.id.len(), 36);
    assert!(store.file_for(&record.id).unwrap().is_file());
    assert!(!temp.path().join("escape.json").exists());
}

#[test]
fn record_store_round_trips_atomically_touches_and_sorts_by_created_at() {
    let temp = TempDir::new().unwrap();
    let store = JsonRecordStore::<SheetRecord>::new(temp.path()).unwrap();
    let timestamp = Utc.with_ymd_and_hms(2020, 1, 1, 0, 0, 0).unwrap();
    let mut newer = sheet("Newer", "pikachu", "");
    newer.created_at = timestamp + Duration::days(2);
    newer.updated_at = timestamp;
    let mut older = sheet("Older", "bulbasaur", "");
    older.created_at = timestamp + Duration::days(1);
    older.updated_at = timestamp;

    store.save(&mut newer, false).unwrap();
    store.save(&mut older, false).unwrap();
    assert_eq!(newer.updated_at, timestamp);
    assert_eq!(older.updated_at, timestamp);
    fs::write(temp.path().join("broken.json"), "{ definitely not json").unwrap();
    fs::write(temp.path().join("ignored.txt"), "not a record").unwrap();

    let listed = store.list().unwrap();
    assert_eq!(names(&listed), ["Older", "Newer"]);
    assert_eq!(store.get(&newer.id).unwrap().unwrap().nickname, "Newer");
    assert!(store.get("broken").unwrap().is_none());

    let file = store.file_for(&newer.id).unwrap();
    let json = fs::read_to_string(&file).unwrap();
    assert!(json.contains("\n  \"nickname\": \"Newer\""));
    assert!(!suffixed(&file, ".tmp").exists());

    store.save(&mut newer, true).unwrap();
    assert!(newer.updated_at > timestamp);

    // Overwrite an existing destination and verify both the replacement and
    // cleanup of the randomly named sibling temporary file.
    newer.nickname = "Replacement".to_owned();
    store.save(&mut newer, false).unwrap();
    let replaced = fs::read_to_string(&file).unwrap();
    assert!(replaced.contains("\"nickname\": \"Replacement\""));
    assert!(!replaced.contains("\"nickname\": \"Newer\""));
    assert_eq!(
        store.get(&newer.id).unwrap().unwrap().nickname,
        "Replacement"
    );
    let leftovers: Vec<PathBuf> = fs::read_dir(temp.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().ends_with(".tmp"))
        })
        .collect();
    assert!(
        leftovers.is_empty(),
        "temporary files remain: {leftovers:?}"
    );

    assert!(store.exists(&newer.id));
    assert!(store.delete(&newer.id).unwrap());
    assert!(!store.delete(&newer.id).unwrap());
    assert_eq!(names(&store.list().unwrap()), ["Older"]);
}

#[test]
fn user_library_contains_sheet_team_zone_stores_and_exports_plain_arrays() {
    let temp = TempDir::new().unwrap();
    let paths = paths(&temp.path().join("home"));
    let library = UserLibrary::new(&paths).unwrap();
    let mut sheet = sheet("Sparky", "pikachu", "");
    let mut team = TeamRecord {
        name: "Main".to_owned(),
        ..TeamRecord::default()
    };
    let mut zone = ZoneRecord {
        name: "Forest".to_owned(),
        ..ZoneRecord::default()
    };
    library.sheets.save(&mut sheet, false).unwrap();
    library.teams.save(&mut team, false).unwrap();
    library.zones.save(&mut zone, false).unwrap();

    assert_eq!(
        library.sheets.get(&sheet.id).unwrap().unwrap().nickname,
        "Sparky"
    );
    assert_eq!(library.teams.get(&team.id).unwrap().unwrap().name, "Main");
    assert_eq!(library.zones.get(&zone.id).unwrap().unwrap().name, "Forest");
    assert!(paths.sheets().join(format!("{}.json", sheet.id)).is_file());
    assert!(paths.teams().join(format!("{}.json", team.id)).is_file());
    assert!(paths.zones().join(format!("{}.json", zone.id)).is_file());

    let sheets: Value = serde_json::from_str(&export_all(&library.sheets).unwrap()).unwrap();
    let teams: Value =
        serde_json::from_str(&LibraryExporter::export_all(&library.teams).unwrap()).unwrap();
    let zones: Value = serde_json::from_str(&export_all(&library.zones).unwrap()).unwrap();
    assert_eq!(sheets.as_array().unwrap().len(), 1);
    assert_eq!(teams.as_array().unwrap().len(), 1);
    assert_eq!(zones.as_array().unwrap().len(), 1);
    assert_eq!(sheets[0]["pokemonName"], json!("pikachu"));
    assert!(teams[0].get("slots").is_some());
    assert!(zones[0].get("sections").is_some());
}

#[test]
fn sheet_play_natures_and_website_fields_survive_record_storage() {
    let temp = TempDir::new().unwrap();
    let library = UserLibrary::new(paths(temp.path())).unwrap();
    let mut record = sheet("Sparky", "pikachu", "");
    record.state.chosen_pokemon = "pikachu".to_owned();
    record.state.level = 12.0;
    record
        .state
        .db_buff_by_move
        .insert("Thunder Shock".to_owned(), 2);
    record.state.rolled_natures = Some(vec![
        RolledNature::new("ATK", "DEF"),
        RolledNature::new("SPD", "HP"),
    ]);
    record.play = Some(SheetPlayState {
        current_hp: Some(30),
        max_hp_modifier: 10,
        injuries: 1,
        ..SheetPlayState::default()
    });
    record
        .play
        .as_mut()
        .unwrap()
        .stat_modifiers
        .insert("ATK".to_owned(), 2);
    record
        .play
        .as_mut()
        .unwrap()
        .disabled_moves
        .push("Thunderbolt".to_owned());
    record
        .play
        .as_mut()
        .unwrap()
        .notes
        .insert("moves".to_owned(), "Disabled".to_owned());
    library.sheets.save(&mut record, false).unwrap();

    let file = library.paths.sheets().join(format!("{}.json", record.id));
    let root: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(root["pokemonName"], json!("pikachu"));
    assert_eq!(root["state"]["pokemon_level"], json!(12.0));
    assert_eq!(
        root["state"]["pokemon_db_buff_by_move_name"]["Thunder Shock"],
        json!(2)
    );
    assert_eq!(root["state"]["rolled_natures"][1]["buffed"], json!("SPD"));
    assert_eq!(root["play"]["currentHp"], json!(30));

    let loaded = library.sheets.get(&record.id).unwrap().unwrap();
    let play = loaded.play.as_ref().unwrap();
    assert_eq!(play.effective_max_hp(50), 60);
    assert!(play.is_move_disabled("thunderbolt"));
    assert_eq!(play.note("moves"), "Disabled");
    assert_eq!(loaded.state.rolled_natures.unwrap().len(), 2);

    let mut plain = sheet("Plain", "eevee", "");
    library.sheets.save(&mut plain, false).unwrap();
    let plain_json =
        fs::read_to_string(library.paths.sheets().join(format!("{}.json", plain.id))).unwrap();
    assert!(!plain_json.contains("\"play\""));
    assert!(!plain_json.contains("rolled_natures"));
}

#[test]
fn legacy_full_move_objects_are_read_and_saved_as_names_only() {
    let temp = TempDir::new().unwrap();
    let library = UserLibrary::new(paths(temp.path())).unwrap();
    let id = "11111111-2222-3333-4444-555555555555";
    fs::write(
        library.paths.sheets().join(format!("{id}.json")),
        r#"{
            "id":"11111111-2222-3333-4444-555555555555",
            "nickname":"Old",
            "pokemonName":"pikachu",
            "state":{
                "pokemon_chosen_moves":[{"name":"Thunder Shock","damage_base":4},"Growl"],
                "pokemon_chosen_egg_moves":[{"name":"Charm"}],
                "pokemon_chosen_tmhm_moves":null
            }
        }"#,
    )
    .unwrap();
    let mut old = library.sheets.get(id).unwrap().unwrap();
    assert_eq!(old.state.chosen_moves, ["Thunder Shock", "Growl"]);
    assert_eq!(old.state.egg_moves, ["Charm"]);
    assert!(old.state.tm_moves.is_empty());
    library.sheets.save(&mut old, false).unwrap();
    let saved = fs::read_to_string(library.paths.sheets().join(format!("{id}.json"))).unwrap();
    let root: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(
        root["state"]["pokemon_chosen_moves"],
        json!(["Thunder Shock", "Growl"])
    );
    assert!(!saved.contains("damage_base"));
}

#[test]
fn settings_accept_casing_defaults_migrate_http_and_recover_from_corruption() {
    let temp = TempDir::new().unwrap();
    let file = temp.path().join("settings.json");
    let defaults = AppSettings::load(&file);
    assert_eq!(defaults, AppSettings::default());
    assert_eq!(defaults.theme, "Dark");
    assert_eq!(defaults.image_base_url, "https://faeresdev.site");
    assert_eq!(
        AppSettings::DEFAULT_IMAGE_BASE_URL,
        "https://faeresdev.site"
    );
    assert_eq!((defaults.shiny_number, defaults.shiny_dexnav), (1, 0));
    assert_eq!(defaults.sheet_sort, SheetSortKey::Nickname);
    assert_eq!(defaults.move_sort, MoveSortKey::Name);
    assert_eq!(defaults.ability_sort, AbilitySortKey::Name);
    assert_eq!(defaults.sheet_folder_filter, None);
    assert_eq!(defaults.zone_folder_filter, None);

    fs::write(
        &file,
        r#"{
            // Settings keys are case-insensitive and numbers may be strings.
            "theme":"Light",
            "imagebaseurl":"http://faeresdev.site///",
            "shinynumber":"7",
            "shinydexnav":2,
            "cards":{"normal1":9},
            "lastwebsiteimportfolder":"/tmp/import",
            "sheetsort":"4",
            "sheetsortdescending":true,
            "movesort":3,
            "abilitysort":"2",
            "sheetfolders":["A",null],
            "sheetfolderfilter":"",
            "zonefolders":["Z"],
            "zonefolderfilter":null,
            "sectionviews":{"sheets":"database"},
        }"#,
    )
    .unwrap();
    let settings = AppSettings::load(&file);
    assert_eq!(settings.theme, "Light");
    assert_eq!(settings.image_base_url, "https://faeresdev.site");
    assert_eq!((settings.shiny_number, settings.shiny_dexnav), (7, 2));
    assert_eq!(settings.cards.normal1, 9);
    assert_eq!(settings.cards.normal2, 33);
    assert_eq!(
        settings.last_website_import_folder.as_deref(),
        Some("/tmp/import")
    );
    assert_eq!(settings.sheet_sort, SheetSortKey::Updated);
    assert!(settings.sheet_sort_descending);
    assert_eq!(settings.move_sort, MoveSortKey::Frequency);
    assert_eq!(settings.ability_sort, AbilitySortKey::Holders);
    assert_eq!(settings.sheet_folders, ["A"]);
    assert_eq!(settings.sheet_folder_filter.as_deref(), Some(""));
    assert_eq!(settings.zone_folders, ["Z"]);
    assert_eq!(settings.zone_folder_filter, None);
    assert_eq!(
        settings.section_views.get("sheets").map(String::as_str),
        Some("database")
    );

    let saved_file = temp.path().join("saved.json");
    settings.save(&saved_file).unwrap();
    let saved = fs::read_to_string(&saved_file).unwrap();
    assert!(saved.contains("\n  \"Theme\": \"Light\""));
    assert!(saved.contains("\"SheetSort\": 4"));
    assert!(saved.contains("\"SheetFolderFilter\": \"\""));
    assert!(saved.contains("\"ZoneFolderFilter\": null"));
    assert_eq!(AppSettings::load(&saved_file), settings);

    fs::write(&file, "{ corrupt").unwrap();
    assert_eq!(AppSettings::load(&file), AppSettings::default());

    // An undefined enum value is permitted by System.Text.Json (it casts the
    // integer), so it must not reset unrelated settings. The closed Rust enum
    // maps it to the field default while preserving everything else.
    fs::write(&file, r#"{"SheetSort":99,"Theme":"Light"}"#).unwrap();
    let recovered = AppSettings::load(&file);
    assert_eq!(
        recovered.theme, "Light",
        "an undefined SheetSort must not reset Theme"
    );
    assert_eq!(recovered.sheet_sort, SheetSortKey::Nickname);
    assert_eq!(
        recovered.image_base_url,
        AppSettings::DEFAULT_IMAGE_BASE_URL
    );

    // A non-numeric string for an int and a null bool ARE rejected by the
    // reference, so those still fall back to defaults.
    fs::write(
        &file,
        r#"{"ShinyNumber":"bad","Theme":"Should not survive"}"#,
    )
    .unwrap();
    assert_eq!(AppSettings::load(&file), AppSettings::default());
    fs::write(
        &file,
        r#"{"SheetSortDescending":null,"Theme":"Should not survive"}"#,
    )
    .unwrap();
    assert_eq!(AppSettings::load(&file), AppSettings::default());
    fs::write(&file, r#"{"ImageBaseUrl":"http://example.com/"}"#).unwrap();
    assert_eq!(
        AppSettings::load(&file).image_base_url,
        "http://example.com/"
    );
}

#[test]
fn folder_paths_normalize_compare_and_sort_as_a_tree() {
    assert_eq!(
        folders::normalize(" Campaign / /Fire team \\"),
        "Campaign/Fire team"
    );
    assert_eq!(folders::normalize_optional(None), "");
    assert_eq!(folders::name("Campaign/Fire"), "Fire");
    assert_eq!(folders::name("Campaign"), "Campaign");
    assert_eq!(folders::parent("Campaign/Fire"), "Campaign");
    assert_eq!(folders::parent("Campaign"), "");
    assert_eq!(folders::depth(""), 0);
    assert_eq!(folders::depth("Campaign"), 0);
    assert_eq!(folders::depth("Campaign/Fire"), 1);
    assert_eq!(folders::combine(" Campaign ", " /Fire "), "Campaign/Fire");
    assert!(folders::is_inside("Campaign/Fire", "campaign"));
    assert!(!folders::is_inside("Campaigns", "Campaign"));
    assert!(folders::is_inside("", ""));
    assert!(!folders::is_inside("A", ""));
    assert_eq!(
        folders::rename("Campaign/Fire/Reserve", "campaign", "Archive"),
        "Archive/Fire/Reserve"
    );
    assert_eq!(folders::rename("Other", "Campaign", "Archive"), "Other");

    assert_eq!(
        folders::all_optional([Some("A/B/C"), Some(""), None], [Some("Z"), Some("a/b")]),
        ["A", "A/B", "A/B/C", "Z"]
    );
    assert_eq!(
        SheetFolders::all(["beta/Child", "Alpha"], ["alpha/Empty", "BETA/child/Grand"]),
        [
            "Alpha",
            "alpha/Empty",
            "beta",
            "beta/Child",
            "BETA/child/Grand"
        ]
    );
}

#[test]
fn folder_rename_move_and_delete_preserve_records_and_remap_empty_folders() {
    let temp = TempDir::new().unwrap();
    let library = UserLibrary::new(paths(temp.path())).unwrap();
    let mut saved = Vec::new();
    let mut a = sheet("A", "a", "Campaign/Fire");
    let mut b = sheet("B", "b", "Campaign/Fire/Reserve");
    let mut c = sheet("C", "c", "Other");
    library.sheets.save(&mut a, false).unwrap();
    library.sheets.save(&mut b, false).unwrap();
    library.sheets.save(&mut c, false).unwrap();
    assert_eq!(
        folders::create(&mut saved, "Campaign/Fire", "Empty"),
        "Campaign/Fire/Empty"
    );

    assert_eq!(
        folders::rename_folder(&library.sheets, &mut saved, "Campaign/Fire", "Flames").unwrap(),
        "Campaign/Flames"
    );
    assert_eq!(
        library.sheets.get(&a.id).unwrap().unwrap().folder,
        "Campaign/Flames"
    );
    assert_eq!(
        library.sheets.get(&b.id).unwrap().unwrap().folder,
        "Campaign/Flames/Reserve"
    );
    assert!(saved.iter().any(|folder| folder == "Campaign/Flames/Empty"));
    assert!(matches!(
        folders::move_folder(&library.sheets, &mut saved, "Campaign", "Campaign/Flames"),
        Err(StorageError::InvalidFolder(_))
    ));

    assert_eq!(
        folders::delete_folder(&library.sheets, &mut saved, "Campaign").unwrap(),
        2
    );
    assert_eq!(library.sheets.get(&a.id).unwrap().unwrap().folder, "Flames");
    assert_eq!(
        library.sheets.get(&b.id).unwrap().unwrap().folder,
        "Flames/Reserve"
    );
    assert_eq!(library.sheets.get(&c.id).unwrap().unwrap().folder, "Other");
    assert_eq!(library.sheets.list().unwrap().len(), 3);
    assert!(saved.iter().any(|folder| folder == "Flames/Empty"));

    assert_eq!(
        folders::move_folder(&library.sheets, &mut saved, "Other", "Flames").unwrap(),
        1
    );
    assert_eq!(library.sheets.get(&c.id).unwrap().unwrap().folder, "Flames");
    assert!(saved.iter().any(|folder| folder == "Flames"));
    assert_eq!(library.sheets.list().unwrap().len(), 3);
}

#[test]
fn zone_folder_operations_do_not_touch_sheet_records_or_settings() {
    let temp = TempDir::new().unwrap();
    let library = UserLibrary::new(paths(temp.path())).unwrap();
    let mut zone_saved = Vec::new();
    let sheet_saved: Vec<String> = Vec::new();
    let mut forest = ZoneRecord {
        name: "Forest".to_owned(),
        folder: "Kanto/Routes".to_owned(),
        ..ZoneRecord::default()
    };
    let mut sheet = sheet("A", "a", "Kanto/Routes");
    library.zones.save(&mut forest, false).unwrap();
    library.sheets.save(&mut sheet, false).unwrap();
    folders::create(&mut zone_saved, "Kanto", "Caves");

    assert_eq!(
        folders::all_records(&library.zones.list().unwrap(), &zone_saved),
        ["Kanto", "Kanto/Caves", "Kanto/Routes"]
    );
    assert_eq!(
        folders::rename_folder(&library.zones, &mut zone_saved, "Kanto", "Johto").unwrap(),
        "Johto"
    );
    assert_eq!(
        library.zones.get(&forest.id).unwrap().unwrap().folder,
        "Johto/Routes"
    );
    assert!(zone_saved.iter().any(|folder| folder == "Johto/Caves"));
    assert_eq!(
        library.sheets.get(&sheet.id).unwrap().unwrap().folder,
        "Kanto/Routes"
    );
    assert!(sheet_saved.is_empty());

    folders::delete_folder(&library.zones, &mut zone_saved, "Johto").unwrap();
    assert_eq!(
        library.zones.get(&forest.id).unwrap().unwrap().folder,
        "Routes"
    );
}

fn sorted_sheet(
    nickname: &str,
    pokemon: &str,
    level: f64,
    rarity: &str,
    updated_days_ago: i64,
    created_days_ago: i64,
) -> SheetRecord {
    let now = Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap();
    SheetRecord {
        nickname: nickname.to_owned(),
        pokemon_name: pokemon.to_owned(),
        state: SheetState {
            level,
            rarity: rarity.to_owned(),
            ..SheetState::default()
        },
        updated_at: now - Duration::days(updated_days_ago),
        created_at: now - Duration::days(created_days_ago),
        ..SheetRecord::default()
    }
}

#[test]
fn sheet_sorting_matches_every_key_direction_and_ascending_tie_breakers() {
    let all = vec![
        sorted_sheet("blaze", "charmander", 25.0, "Shiny", 1, 10),
        sorted_sheet("Aqua", "squirtle", 40.0, "Normal", 5, 3),
        sorted_sheet("Zap", "pikachu", 12.0, "Platine", 0, 20),
        sorted_sheet("Bulby", "bulbasaur", 40.0, "Normal", 3, 1),
    ];
    let sorted_names = |key, descending| {
        sorting::sort(&all, key, descending)
            .iter()
            .map(|record| record.nickname.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        sorted_names(SheetSortKey::Nickname, false),
        ["Aqua", "blaze", "Bulby", "Zap"]
    );
    assert_eq!(
        sorted_names(SheetSortKey::Nickname, true),
        ["Zap", "Bulby", "blaze", "Aqua"]
    );
    assert_eq!(
        sorted_names(SheetSortKey::Pokemon, false),
        ["Bulby", "blaze", "Zap", "Aqua"]
    );
    assert_eq!(
        sorted_names(SheetSortKey::Level, true),
        ["Aqua", "Bulby", "blaze", "Zap"]
    );
    assert_eq!(
        sorted_names(SheetSortKey::Rarity, true),
        ["Zap", "blaze", "Aqua", "Bulby"]
    );
    assert_eq!(
        sorted_names(SheetSortKey::Updated, true),
        ["Zap", "blaze", "Bulby", "Aqua"]
    );
    assert_eq!(
        sorted_names(SheetSortKey::Created, false),
        ["Zap", "blaze", "Aqua", "Bulby"]
    );

    let ties = vec![
        sorted_sheet("Same", "zelda", 40.0, "Normal", 0, 0),
        sorted_sheet("Same", "abra", 40.0, "Normal", 0, 0),
    ];
    let tied = sorting::sort(&ties, SheetSortKey::Level, true);
    assert_eq!(tied[0].pokemon_name, "abra");
    assert_eq!(tied[1].pokemon_name, "zelda");

    assert!(!SheetSorting::default_descending(SheetSortKey::Nickname));
    assert!(!SheetSorting::default_descending(SheetSortKey::Pokemon));
    for key in [
        SheetSortKey::Level,
        SheetSortKey::Rarity,
        SheetSortKey::Updated,
        SheetSortKey::Created,
    ] {
        assert!(SheetSorting::default_descending(key));
    }
    assert_eq!(SheetSorting::rarity_rank(" PLATINE "), 2);
    assert_eq!(SheetSorting::rarity_rank("shiny"), 1);
    assert_eq!(SheetSorting::rarity_rank("Normal"), 0);
    assert_eq!(SheetSorting::OPTIONS.len(), 6);
    assert_eq!(SheetSorting::OPTIONS[1].1, "Pokémon");
}
