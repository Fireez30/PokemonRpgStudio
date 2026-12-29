//! Integration tests for trainer sheet storage, export, and import.

use pokemon_rpg_studio_core::export::TrainerExporter;
use pokemon_rpg_studio_core::models::{
    CustomSkill, MAX_POKEDOLLS, NamedBuff, ProgressionEntry, SkillValue, TrainerClass, TrainerItem,
    TrainerRecord, TrainerStat,
};
use pokemon_rpg_studio_core::rules::TrainerRules;
use pokemon_rpg_studio_core::storage::{AppPaths, JsonRecordStore, UserLibrary, export_all};
use std::fs;
use tempfile::TempDir;

fn library(root: &std::path::Path) -> UserLibrary {
    let paths = AppPaths::with_overrides(root, None, None).unwrap();
    UserLibrary::new(paths).unwrap()
}

fn sample_trainer(name: &str) -> TrainerRecord {
    let mut record = TrainerRecord {
        name: name.to_owned(),
        gender: "Male".to_owned(),
        age: 21,
        level: 14.2,
        background: "Wild Child".to_owned(),
        ..TrainerRecord::default()
    };
    record
        .skills_current
        .insert("Athletics".to_owned(), SkillValue::new(3, 1));
    record
        .skills_current
        .insert("Acrobatics".to_owned(), SkillValue::new(4, 1));
    record.custom_skills.push(CustomSkill {
        name: "Lockpicking".to_owned(),
        initial: SkillValue::new(2, 0),
        current: SkillValue::new(4, 1),
    });
    record
        .final_edges
        .push(NamedBuff::new("Acrobat", "(Jump H/L +1)"));
    record.items.push(TrainerItem {
        name: "Potion".to_owned(),
        effect: "Heal 20 HP".to_owned(),
        quantity: 26,
    });
    record.normalized()
}

#[test]
fn app_paths_create_a_trainers_directory() {
    let temp = TempDir::new().unwrap();
    let paths = AppPaths::with_overrides(temp.path(), None, None).unwrap();
    assert!(paths.trainers().is_dir());
    assert_eq!(paths.trainers(), paths.root().join("trainers"));
}

#[test]
fn user_library_exposes_a_trainer_store() {
    let temp = TempDir::new().unwrap();
    let library = library(temp.path());
    assert!(library.paths.trainers().is_dir());
    // The store starts empty and lists cleanly.
    assert!(library.trainers.list_checked().unwrap().is_empty());
}

#[test]
fn trainer_round_trips_through_the_record_store() {
    let temp = TempDir::new().unwrap();
    let library = library(temp.path());

    let mut record = sample_trainer("Liam Forgeacier");
    let id = record.id.clone();
    library.trainers.save_touched(&mut record).unwrap();

    // One JSON file per trainer, named by id.
    let file = library.paths.trainers().join(format!("{id}.json"));
    assert!(file.is_file(), "expected {file:?} to exist");

    let loaded = library.trainers.list_checked().unwrap();
    assert_eq!(loaded.len(), 1);
    let loaded = &loaded[0];
    assert_eq!(loaded.name, "Liam Forgeacier");
    assert_eq!(loaded.skill("Athletics").dice_text(), "3d6(+1)");
    assert_eq!(loaded.custom_skills.len(), 1);
    assert_eq!(loaded.custom_skills[0].name, "Lockpicking");
    assert_eq!(loaded.custom_skills[0].current.dice_text(), "4d6(+1)");
    assert_eq!(loaded.final_edges.len(), 1);
    assert_eq!(loaded.items[0].quantity, 26);
    // Normalization filled every skill and stat.
    assert_eq!(loaded.skills_current.len(), 17);
    assert_eq!(loaded.stats.len(), 6);

    // get_checked reads a single record back.
    let single = library.trainers.get_checked(&id).unwrap().unwrap();
    assert_eq!(single.display_name(), "Liam Forgeacier");
}

#[test]
fn trainer_group_folder_round_trips_without_a_format_migration() {
    let temp = TempDir::new().unwrap();
    let library = library(temp.path());
    let mut record = sample_trainer("Grouped Trainer");
    record.folder = "Elite Four".to_owned();
    library.trainers.save_touched(&mut record).unwrap();

    let loaded = library.trainers.list_checked().unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].folder, "Elite Four");

    let json = record.to_json().unwrap();
    assert!(json.contains("\"folder\": \"Elite Four\""));
    let parsed = TrainerRecord::from_json(&json).unwrap();
    assert_eq!(parsed.folder, "Elite Four");

    let legacy = TrainerRecord::from_json(r#"{"name":"Legacy"}"#).unwrap();
    assert_eq!(legacy.folder, "");
}

#[test]
fn trainer_delete_removes_the_file() {
    let temp = TempDir::new().unwrap();
    let library = library(temp.path());
    let mut record = sample_trainer("Temp");
    let id = record.id.clone();
    library.trainers.save_touched(&mut record).unwrap();
    assert!(library.trainers.exists(&id));
    assert!(library.trainers.delete(&id).unwrap());
    assert!(!library.trainers.exists(&id));
    assert!(library.trainers.list_checked().unwrap().is_empty());
}

#[test]
fn export_all_serializes_every_trainer() {
    let temp = TempDir::new().unwrap();
    let library = library(temp.path());
    let mut first = sample_trainer("A");
    let mut second = sample_trainer("B");
    library.trainers.save_touched(&mut first).unwrap();
    library.trainers.save_touched(&mut second).unwrap();

    let json = export_all(&library.trainers).unwrap();
    let parsed: Vec<TrainerRecord> =
        pokemon_rpg_studio_core::json::from_str_lenient(&json).unwrap();
    assert_eq!(parsed.len(), 2);
}

#[test]
fn markdown_export_reflects_the_record_and_derived_stats() {
    let record = sample_trainer("Liam Forgeacier");
    let markdown = TrainerExporter::to_markdown(&record);

    assert!(markdown.contains("# Fiche Liam Forgeacier"));
    assert!(markdown.contains("Background: Wild Child"));
    // Athletics 3 + Acrobatics 4 => Overland 3 + (3+4)/2 = 6.5, Swim 3.25.
    assert!(
        markdown.contains("Overland : 6.5, Swim : 3.25"),
        "missing derived capabilities:\n{markdown}"
    );
    assert!(markdown.contains("| Athletics | 2d6 | 3d6(+1) |"));
    assert!(markdown.contains("**Custom Skills**"));
    assert!(markdown.contains("| Lockpicking | 2d6 | 4d6(+1) |"));
    assert!(markdown.contains("| Acrobat | (Jump H/L +1) |"));
    assert!(markdown.contains("| Potion | Heal 20 HP | 26 |"));
}

#[test]
fn json_export_reimports_as_an_equivalent_record() {
    let record = sample_trainer("Round Trip");
    let json = record.to_json().unwrap();
    let parsed = TrainerRecord::from_json(&json).unwrap();
    assert_eq!(parsed.name, record.name);
    assert_eq!(
        parsed.skill("Acrobatics").dice_text(),
        record.skill("Acrobatics").dice_text()
    );
    assert_eq!(parsed.final_edges, record.final_edges);
    assert_eq!(parsed.custom_skills, record.custom_skills);
    assert_eq!(parsed.items, record.items);
}

#[test]
fn custom_and_qualified_rulebook_values_survive_json_unchanged() {
    let mut record = TrainerRecord {
        name: "Homebrew".to_owned(),
        background: "GM Approved Background".to_owned(),
        background_buffs: "Custom rank choices".to_owned(),
        ..TrainerRecord::default()
    };
    record.initial_edges = vec!["Basic Skill Intuition".to_owned(), "Trapper".to_owned()];
    record.initial_features = vec!["Natural Fighter".to_owned()];
    record.final_edges = vec![NamedBuff::new("Skill Adept Combat", "Custom effect")];
    record.final_features = vec![NamedBuff::new("Ability Training Agility", "Custom effect")];
    record.classes = vec![TrainerClass {
        name: "ACE Ghost".to_owned(),
        specialization: "Custom Aura".to_owned(),
        features: vec![NamedBuff::new("Shared Senses", "Homebrew feature")],
    }];
    record.progression = vec![ProgressionEntry {
        level: 7,
        edge_feature: "ACE Trainer Ghost".to_owned(),
        stat_points: "+1 SPATK".to_owned(),
    }];
    let record = record.normalized();

    let json = record.to_json().unwrap();
    let parsed = TrainerRecord::from_json(&json).unwrap().normalized();
    assert_eq!(parsed.background, record.background);
    assert_eq!(parsed.background_buffs, record.background_buffs);
    assert_eq!(parsed.initial_edges, record.initial_edges);
    assert_eq!(parsed.initial_features, record.initial_features);
    assert_eq!(parsed.final_edges, record.final_edges);
    assert_eq!(parsed.final_features, record.final_features);
    assert_eq!(parsed.classes, record.classes);
    assert_eq!(parsed.classes[0].display_name(), "ACE Ghost (Custom Aura)");
    assert_eq!(parsed.progression, record.progression);

    // Older hand-written files may omit every new picker-related field.
    let legacy = TrainerRecord::from_json(
        r#"{"name":"Legacy","classes":[{"name":"Custom Class","features":null}]}"#,
    )
    .unwrap();
    assert_eq!(legacy.classes.len(), 1);
    assert_eq!(legacy.classes[0].name, "Custom Class");
    assert_eq!(legacy.classes[0].specialization, "");
    assert!(legacy.classes[0].features.is_empty());
}

#[test]
fn class_specialization_defaults_and_round_trips_into_markdown() {
    let legacy = TrainerRecord::from_json(
        r#"{"name":"Legacy","classes":[{"name":"Type Ace","features":[]}]}"#,
    )
    .unwrap();
    assert_eq!(legacy.classes[0].specialization, "");
    assert_eq!(legacy.classes[0].display_name(), "Type Ace");
    assert!(!legacy.to_json().unwrap().contains("specialization"));
    assert_eq!(TrainerClass::default().display_name(), "");

    let mut record = sample_trainer("Specialized");
    record.classes = vec![TrainerClass {
        name: "Type Ace".to_owned(),
        specialization: "Grass".to_owned(),
        features: Vec::new(),
    }];
    let json = record.to_json().unwrap();
    assert!(json.contains("\"specialization\": \"Grass\""));
    let parsed = TrainerRecord::from_json(&json).unwrap();
    assert_eq!(parsed.classes[0].display_name(), "Type Ace (Grass)");
    let markdown = TrainerExporter::to_markdown(&parsed);
    assert!(markdown.contains("**Class : Type Ace (Grass)**"));
}

#[test]
fn pokedolls_support_one_billion_and_normalize_larger_values() {
    let mut record = sample_trainer("PokeDolls");
    record.pokedolls = MAX_POKEDOLLS;
    let parsed = TrainerRecord::from_json(&record.to_json().unwrap()).unwrap();
    assert_eq!(parsed.pokedolls, 1_000_000_000);

    record.pokedolls = MAX_POKEDOLLS + 1;
    assert_eq!(record.normalize().pokedolls, MAX_POKEDOLLS);
    record.pokedolls = -1;
    assert_eq!(record.normalize().pokedolls, 0);
}

#[test]
fn stat_bonuses_hp_state_and_legacy_notes_round_trip() {
    let mut record = sample_trainer("Play State");
    record.stats.insert(
        "Atk".to_owned(),
        TrainerStat {
            max: 10,
            current: Some(7),
            bonus: 3,
            note: "+1 BU".to_owned(),
        },
    );
    record.current_trainer_hp = Some(40);
    record.injuries = 2;
    record.injuries_include_damage = true;

    let json = record.to_json().unwrap();
    assert!(json.contains("\"bonus\": 3"));
    assert!(json.contains("\"currentTrainerHp\": 40"));
    assert!(json.contains("\"injuriesIncludeDamage\": true"));
    let parsed = TrainerRecord::from_json(&json).unwrap();
    assert_eq!(parsed.stat("Atk").effective_max(), 13);
    assert_eq!(parsed.stat("Atk").current_or_max(), 7);
    assert_eq!(parsed.stat("Atk").note, "+1 BU");
    assert_eq!(parsed.current_trainer_hp, Some(40));

    let markdown = TrainerExporter::to_markdown(&parsed);
    assert!(markdown.contains("Max Atk: 13 +3 bonus"));
    assert!(markdown.contains("+1 BU"));
    assert!(markdown.contains("Hit Points: 40/42"));
    assert!(markdown.contains("Max HP after 2 injuries: 42"));

    let legacy = TrainerRecord::from_json(
        r#"{"stats":{"Atk":{"max":10,"current":7,"note":"+1 BU"}},"injuries":2}"#,
    )
    .unwrap();
    assert_eq!(legacy.stat("Atk").bonus, 0);
    assert_eq!(legacy.stat("Atk").effective_max(), 10);
    assert_eq!(legacy.stat("Atk").note, "+1 BU");
    assert_eq!(legacy.current_trainer_hp, None);
    assert!(!legacy.injuries_include_damage);
    assert!(!legacy.to_json().unwrap().contains("\"bonus\""));
    let hp = TrainerRules::hp_status(&legacy);
    assert_eq!((hp.current_hp, hp.max_hp, hp.injuries), (21, 21, 2));
}

#[test]
fn trainer_hp_play_state_round_trips_without_double_counting_injuries() {
    let mut record = TrainerRecord {
        level: 1.0,
        ..TrainerRecord::default()
    };
    record.stats.insert(
        "HP".to_owned(),
        TrainerStat {
            max: 15,
            current: None,
            bonus: 0,
            note: String::new(),
        },
    );

    let damaged = TrainerRules::damage_trainer(&mut record, 30);
    let parsed = TrainerRecord::from_json(&record.to_json().unwrap()).unwrap();
    assert!(parsed.injuries_include_damage);
    assert_eq!(TrainerRules::hp_status(&parsed), damaged.after);
}

#[test]
fn manual_overrides_win_in_exports() {
    let mut record = sample_trainer("Override");
    record.overland = Some(9.0);
    let markdown = TrainerExporter::to_markdown(&record);
    assert!(
        markdown.contains("Overland : 9"),
        "override not honored:\n{markdown}"
    );
    assert_eq!(TrainerRules::effective_overland(&record), 9.0);
}

#[test]
fn corrupt_trainer_file_is_reported_not_silently_dropped() {
    let temp = TempDir::new().unwrap();
    let library = library(temp.path());
    let mut record = sample_trainer("Good");
    library.trainers.save_touched(&mut record).unwrap();
    // Write a corrupt sibling file.
    let corrupt = library.paths.trainers().join("corrupt.json");
    fs::write(&corrupt, "{ not valid json").unwrap();

    // The lenient list ignores the corrupt file…
    let lenient = library.trainers.list().unwrap();
    assert_eq!(lenient.len(), 1);
    // …but the checked list surfaces it as an error.
    assert!(library.trainers.list_checked().is_err());
}

#[test]
fn store_rejects_invalid_ids() {
    let temp = TempDir::new().unwrap();
    let library = library(temp.path());
    assert!(library.trainers.get_checked("../evil").is_err());
    assert!(!JsonRecordStore::<TrainerRecord>::is_valid_id("../evil"));
    assert!(JsonRecordStore::<TrainerRecord>::is_valid_id("abc-123"));
}
