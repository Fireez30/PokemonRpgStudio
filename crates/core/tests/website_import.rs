use chrono::{DateTime, Utc};
use pokemon_rpg_studio_core::data::GameData;
use pokemon_rpg_studio_core::models::{
    AbilityData, MoveData, PokemonSpecies, SheetRecord, SheetState, TeamRecord, ZoneRecord,
};
use pokemon_rpg_studio_core::storage::{
    AppPaths, UserLibrary, WebsiteImporter, export_all, is_valid_id,
};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn library(root: &Path) -> UserLibrary {
    UserLibrary::new(AppPaths::with_overrides(root, None, None).unwrap()).unwrap()
}

fn write(path: &Path, contents: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn write_json(path: &Path, value: &Value) {
    write(path, &serde_json::to_string(value).unwrap());
}

fn timestamp(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .unwrap()
        .with_timezone(&Utc)
}

#[test]
fn server_folders_import_first_and_preserve_ids_timestamps_and_fallbacks() {
    let temp = TempDir::new().unwrap();
    let source = temp.path().join("server");
    let created = "2020-01-02T03:04:05Z";
    let updated = "2021-02-03T04:05:06Z";
    write_json(
        &source.join("pokemon_cards/a.json"),
        &json!({
            "id": "sheet-1",
            "nickname": "  ",
            "pokemonName": "liepard delta form",
            "state": {
                "pokemon_level": "45",
                "pokemon_base_ability": "Limber",
                "chosen_pokemon": " "
            },
            "notes": "",
            "createdAt": created,
            "updatedAt": updated
        }),
    );
    write_json(
        &source.join("teams/t.json"),
        &json!({
            "id": "team-1",
            "name": "Main",
            "selectedType": "Flying",
            "slots": [
                {
                    "cardId": "sheet-1",
                    "pokemonName": "liepard delta form",
                    "nickname": "Test",
                    "level": 45,
                    "rarity": "normal",
                    "isMega": false
                },
                null
            ],
            "createdAt": created,
            "updatedAt": updated
        }),
    );
    write_json(
        &source.join("zones/z.json"),
        &json!({
            "zoneName": "Desert",
            "sections": {"common": ["natu"], "uncommon": [], "rare": [], "superRare": []},
            "createdAt": created,
            "updatedAt": updated
        }),
    );
    // Any server-subfolder JSON suppresses the root JSON fallback.
    write_json(
        &source.join("root.json"),
        &json!({"id": "root-sheet", "pokemonName": "pikachu", "state": {}}),
    );

    let target = library(&temp.path().join("home"));
    let report = WebsiteImporter::import_path_without_data(&source, &target).unwrap();
    assert_eq!(
        (report.sheets, report.teams, report.zones, report.skipped),
        (1, 1, 1, 0)
    );
    assert_eq!(report.total(), 3);
    assert_eq!(
        report.to_string(),
        "Imported 1 sheet(s), 1 team(s), 1 zone(s)."
    );

    let sheet = target.sheets.get("sheet-1").unwrap().unwrap();
    assert_eq!(sheet.nickname, "liepard delta form");
    assert_eq!(sheet.state.chosen_pokemon, "liepard delta form");
    assert_eq!(sheet.state.level, 45.0);
    assert_eq!(sheet.state.base_abilities, ["Limber"]);
    assert_eq!(sheet.created_at, timestamp(created));
    assert_eq!(sheet.updated_at, timestamp(updated));
    assert!(target.sheets.get("root-sheet").unwrap().is_none());

    let team = target.teams.get("team-1").unwrap().unwrap();
    assert_eq!(team.slots.len(), 6);
    assert_eq!(team.slots[0].as_ref().unwrap().level, "45");
    assert_eq!(team.created_at, timestamp(created));
    assert_eq!(team.updated_at, timestamp(updated));

    let zones = target.zones.list().unwrap();
    assert_eq!(zones.len(), 1);
    assert_eq!(zones[0].name, "Desert");
    assert_eq!(zones[0].zone_name, None);
    assert!(is_valid_id(&zones[0].id));
    assert_eq!(zones[0].created_at, timestamp(created));
    assert_eq!(zones[0].updated_at, timestamp(updated));
}

#[test]
fn root_arrays_from_library_exporter_are_imported_when_subfolders_are_empty() {
    let temp = TempDir::new().unwrap();
    let source = library(&temp.path().join("source"));
    let created = timestamp("2022-03-04T05:06:07Z");
    let updated = timestamp("2023-04-05T06:07:08Z");
    let mut sparky = SheetRecord {
        id: "bundle-sheet".to_owned(),
        nickname: "Sparky".to_owned(),
        pokemon_name: "pikachu".to_owned(),
        state: SheetState {
            chosen_pokemon: "pikachu".to_owned(),
            held_object: "Light Ball".to_owned(),
            ..SheetState::default()
        },
        created_at: created,
        updated_at: updated,
        ..SheetRecord::default()
    };
    let mut leafy = SheetRecord {
        id: "bundle-sheet-2".to_owned(),
        nickname: "Leafy".to_owned(),
        pokemon_name: "bulbasaur".to_owned(),
        created_at: created,
        updated_at: updated,
        ..SheetRecord::default()
    };
    let mut team = TeamRecord {
        id: "bundle-team".to_owned(),
        name: "Main".to_owned(),
        slots: vec![None],
        created_at: created,
        updated_at: updated,
        ..TeamRecord::default()
    };
    let mut zone = ZoneRecord {
        id: "bundle-zone".to_owned(),
        name: "Forest".to_owned(),
        created_at: created,
        updated_at: updated,
        ..ZoneRecord::default()
    };
    source.sheets.save(&mut sparky, false).unwrap();
    source.sheets.save(&mut leafy, false).unwrap();
    source.teams.save(&mut team, false).unwrap();
    source.zones.save(&mut zone, false).unwrap();

    let bundles = temp.path().join("bundles");
    fs::create_dir_all(bundles.join("pokemon_cards")).unwrap();
    fs::create_dir_all(bundles.join("teams")).unwrap();
    fs::create_dir_all(bundles.join("zones")).unwrap();
    write(
        &bundles.join("all-sheets.json"),
        &export_all(&source.sheets).unwrap(),
    );
    write(
        &bundles.join("all-teams.json"),
        &export_all(&source.teams).unwrap(),
    );
    write(
        &bundles.join("all-zones.json"),
        &export_all(&source.zones).unwrap(),
    );

    let target = library(&temp.path().join("target"));
    let report = WebsiteImporter::import_path_without_data(&bundles, &target).unwrap();
    assert_eq!(
        (report.sheets, report.teams, report.zones, report.skipped),
        (2, 1, 1, 0)
    );
    let imported = target.sheets.get("bundle-sheet").unwrap().unwrap();
    assert_eq!(imported.state.held_object, "Light Ball");
    assert_eq!(imported.created_at, created);
    assert_eq!(imported.updated_at, updated);
    assert_eq!(
        target
            .teams
            .get("bundle-team")
            .unwrap()
            .unwrap()
            .slots
            .len(),
        6
    );
    assert_eq!(
        target.zones.get("bundle-zone").unwrap().unwrap().name,
        "Forest"
    );
}

#[test]
fn bad_files_and_items_are_skipped_and_invalid_ids_are_replaced_by_stores() {
    let temp = TempDir::new().unwrap();
    let source = temp.path().join("bad-import");
    let created = "2020-05-06T07:08:09Z";
    let updated = "2021-06-07T08:09:10Z";
    write(&source.join("bad.json"), "{ definitely not json");
    write_json(
        &source.join("array.json"),
        &json!([
            {
                "id": "../escape",
                "pokemonName": "pikachu",
                "state": {},
                "createdAt": created,
                "updatedAt": updated
            },
            {
                "id": "bad team",
                "name": "Team",
                "slots": [],
                "createdAt": created,
                "updatedAt": updated
            },
            {
                "id": "bad/id",
                "name": "",
                "sections": {"common": ["natu"]},
                "createdAt": created,
                "updatedAt": updated
            },
            {"State": {}, "pokemon_name": "case-sensitive-detection"},
            {"slots": "not-an-array"},
            42
        ]),
    );

    let target = library(&temp.path().join("home"));
    let report = WebsiteImporter::import_path_without_data(&source, &target).unwrap();
    assert_eq!(
        (report.sheets, report.teams, report.zones, report.skipped),
        (1, 1, 1, 4)
    );
    assert!(
        report.warnings.is_empty(),
        "JSON failures are counted, not warned"
    );
    assert!(!temp.path().join("escape.json").exists());

    let sheets = target.sheets.list().unwrap();
    let teams = target.teams.list().unwrap();
    let zones = target.zones.list().unwrap();
    assert_eq!(sheets.len(), 1);
    assert_eq!(teams.len(), 1);
    assert_eq!(zones.len(), 1);
    assert!(is_valid_id(&sheets[0].id));
    assert!(is_valid_id(&teams[0].id));
    assert!(is_valid_id(&zones[0].id));
    assert_ne!(sheets[0].id, "../escape");
    assert_ne!(teams[0].id, "bad team");
    assert_ne!(zones[0].id, "bad/id");
    assert_eq!(teams[0].slots.len(), 6);
    assert_eq!(
        zones[0].name, "array",
        "zone name falls back to the file stem"
    );
    assert_eq!(sheets[0].created_at, timestamp(created));
    assert_eq!(sheets[0].updated_at, timestamp(updated));
    assert_eq!(teams[0].updated_at, timestamp(updated));
    assert_eq!(zones[0].updated_at, timestamp(updated));
}

const VALID_MARKDOWN: &str = r#"# Pikachu
Card: None
Gender: Male
Nature: Neutral (HP)
Level: 1
Loyalty: 1
Rarity: Normal

## **Stats**

| **Max HP**: 0+10=10 | x |
| **Max ATK**: 0+0=0 | x |
| **Max DEF**: 0+0=0 | x |
| **Max SPATK**: 0+0=0 | x |
| **Max SPDEF**: 0+0=0 | x |
| **Max SPEED**: 0+0=0 | x |

## **Moves** :

| **Move** | **Freq** |
|---|---|

Tutor points = 0

## **Notes**

tutor moves : None
"#;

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

#[test]
fn markdown_discovery_is_root_only_and_direct_markdown_files_are_supported() {
    let temp = TempDir::new().unwrap();
    let source = temp.path().join("markdown");
    write(&source.join("pikachu.md"), VALID_MARKDOWN);
    write(&source.join("readme.md"), "# Just a readme");
    write(
        &source.join("unknown.md"),
        &VALID_MARKDOWN.replace("# Pikachu", "# Missing"),
    );
    write(&source.join("direct.markdown"), VALID_MARKDOWN);
    write(&source.join("nested/inside.md"), VALID_MARKDOWN);
    let data = markdown_data();
    let target = library(&temp.path().join("home"));

    let without_data = WebsiteImporter::import_path(&source, &target, None).unwrap();
    assert_eq!((without_data.total(), without_data.skipped), (0, 0));

    let report = WebsiteImporter::import_path(&source, &target, Some(&data)).unwrap();
    assert_eq!((report.sheets, report.skipped), (1, 2));
    assert_eq!(
        target.sheets.list().unwrap().len(),
        1,
        "nested and .markdown files are not discovered"
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.starts_with("readme.md: not a Pokémon sheet."))
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.starts_with("unknown.md: Unknown Pokémon \"Missing\""))
    );

    let direct =
        WebsiteImporter::import_path(source.join("direct.markdown"), &target, Some(&data)).unwrap();
    assert_eq!((direct.sheets, direct.skipped), (1, 0));
    assert!(direct.warnings.is_empty());
    assert_eq!(target.sheets.list().unwrap().len(), 2);

    let missing =
        WebsiteImporter::import_path_without_data(temp.path().join("does-not-exist"), &target);
    assert!(missing.is_err());
}
