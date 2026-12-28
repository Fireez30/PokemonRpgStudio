use pokemon_rpg_studio_core::data::{
    AbilityFilter, GameCatalog, GameData, GameDataError, ImageResolver, MoveFilter,
};
use pokemon_rpg_studio_core::models::{
    AbilityData, AbilityRef, AbilitySortKey, LearnsetMove, MoveData, MoveSortKey, PokemonSpecies,
};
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

fn move_data(
    name: &str,
    types: &[&str],
    frequency: &str,
    ac: &str,
    damage_base: i32,
    class: &str,
    effect: &str,
) -> MoveData {
    MoveData {
        name: name.to_owned(),
        types: types.iter().map(|value| (*value).to_owned()).collect(),
        frequency: Some(frequency.to_owned()),
        ac: Some(ac.to_owned()),
        damage_base,
        move_class: Some(class.to_owned()),
        effect: Some(effect.to_owned()),
        ..MoveData::default()
    }
}

fn ability(name: &str, effect: &str) -> AbilityData {
    AbilityData {
        name: name.to_owned(),
        effect: Some(effect.to_owned()),
        ..AbilityData::default()
    }
}

fn small_data() -> GameData {
    let moves = vec![
        move_data(
            "Ember",
            &["Fire"],
            "At-Will",
            "2",
            4,
            "Special",
            "Burns on 18+",
        ),
        move_data(
            "Flamethrower",
            &["Fire"],
            "Scene x2",
            "2",
            9,
            "Special",
            "Burns on 19+",
        ),
        move_data(
            "Growl",
            &["Normal"],
            "Daily x1",
            "/",
            0,
            "Status",
            "Lowers attack",
        ),
        move_data("Tackle", &["Normal"], "EOT", "2", 5, "Physical", ""),
    ];
    let abilities = vec![
        ability("Blaze", "Static\nEffect: fire moves +5 damage."),
        ability("Run Away", "Scene x2 – Free Action\nEffect: flee."),
        ability("Unused", "Daily x2 - Swift Action"),
    ];
    let charmander = PokemonSpecies {
        name: "Charmander".to_owned(),
        moves: vec![learn("Ember", 7), learn("growl", 1)],
        tm_moves: vec![learn("Flamethrower", -1)],
        base_abilities: vec![AbilityRef::new("Blaze")],
        ..PokemonSpecies::default()
    };
    let rattata = PokemonSpecies {
        name: "Rattata".to_owned(),
        moves: vec![learn("Tackle", 1), learn("Growl", 4)],
        base_abilities: vec![AbilityRef::new("Run Away")],
        high_abilities: vec![AbilityRef::new("Blaze")],
        ..PokemonSpecies::default()
    };
    GameData::from_lists(vec![charmander, rattata], moves, abilities)
}

fn names_of_moves(moves: Vec<&MoveData>) -> Vec<String> {
    moves.into_iter().map(|mov| mov.name.clone()).collect()
}

fn names_of_abilities(abilities: Vec<&AbilityData>) -> Vec<String> {
    abilities
        .into_iter()
        .map(|ability| ability.name.clone())
        .collect()
}

#[test]
fn frequency_prefixes_and_ranks_match_the_reference() {
    for (raw, expected) in [
        ("Daily x1", "Daily"),
        ("2x Daily", "Daily x2"),
        ("Scene x1", "Scene"),
        ("At Will - Free Action", "At-Will"),
        ("\"Static", "Static"),
        ("Scene x2 – Swift Action", "Scene x2"),
        ("Daily x1 Quick Action", "Daily"),
        ("TBD", "Other"),
    ] {
        assert_eq!(GameCatalog::normalize_frequency(raw), expected, "{raw}");
    }
    assert_eq!(
        GameCatalog::sort_frequencies([
            "Daily", "Other", "Scene", "EOT", "Daily x2", "At-Will", "Scene x2",
        ]),
        [
            "At-Will", "EOT", "Scene x2", "Scene", "Daily x2", "Daily", "Other"
        ]
    );
    assert_eq!(GameCatalog::frequency_rank("Scene x3"), 36);
    assert_eq!(GameCatalog::frequency_rank("Scene x2"), 37);
    assert_eq!(GameCatalog::frequency_rank("Scene"), 38);
    assert_eq!(GameCatalog::normalize_frequency(None), "Other");
    assert_eq!(GameCatalog::parse_ac(" 2 "), Some(2));
    assert_eq!(GameCatalog::parse_ac(None), None);
    assert_eq!(GameCatalog::parse_ac(Some("0")), None);
}

#[test]
fn learners_holders_and_filters_use_case_insensitive_indexes() {
    let data = small_data();
    let catalog = GameCatalog::new(&data);
    let growl: Vec<String> = catalog
        .learners_of("gRoWl:")
        .iter()
        .map(|learner| format!("{}:{}", learner.pokemon, learner.label()))
        .collect();
    assert_eq!(growl, ["Charmander:Lv 1", "Rattata:Lv 4"]);
    assert_eq!(catalog.learners_of("flamethrower")[0].method, "TM");
    assert_eq!(catalog.holder_count("blaze"), 2);
    assert_eq!(
        catalog
            .holders_of("Blaze")
            .iter()
            .map(|holder| holder.tier.as_str())
            .collect::<Vec<_>>(),
        ["Base", "High"]
    );
    assert!(catalog.holders_of("Unused").is_empty());

    let fire = MoveFilter {
        r#type: Some("fire".to_owned()),
        ..MoveFilter::default()
    };
    assert_eq!(
        names_of_moves(catalog.filter_moves(&fire)),
        ["Ember", "Flamethrower"]
    );
    let burn = MoveFilter {
        text: Some("burn".to_owned()),
        ..MoveFilter::default()
    };
    assert!(catalog.filter_moves(&burn).is_empty());
    let burn_effects = MoveFilter {
        search_effects: true,
        ..burn
    };
    assert_eq!(
        names_of_moves(catalog.filter_moves(&burn_effects)),
        ["Ember", "Flamethrower"]
    );
    let status = MoveFilter {
        move_class: Some("Status".to_owned()),
        ..MoveFilter::default()
    };
    assert_eq!(names_of_moves(catalog.filter_moves(&status)), ["Growl"]);
    let daily = MoveFilter {
        frequency: Some("Daily".to_owned()),
        ..MoveFilter::default()
    };
    assert_eq!(names_of_moves(catalog.filter_moves(&daily)), ["Growl"]);
    let charmander = MoveFilter {
        learnable_by: Some("charmander".to_owned()),
        ..MoveFilter::default()
    };
    assert_eq!(
        names_of_moves(catalog.filter_moves(&charmander)),
        ["Ember", "Flamethrower", "Growl"]
    );

    let used = AbilityFilter {
        only_used: true,
        ..AbilityFilter::default()
    };
    assert_eq!(
        names_of_abilities(catalog.filter_abilities(&used)),
        ["Blaze", "Run Away"]
    );
    let rattata = AbilityFilter {
        pokemon: Some("Rattata".to_owned()),
        ..AbilityFilter::default()
    };
    assert_eq!(
        names_of_abilities(catalog.filter_abilities(&rattata)),
        ["Blaze", "Run Away"]
    );
    let scene = AbilityFilter {
        frequency: Some("Scene x2".to_owned()),
        ..AbilityFilter::default()
    };
    assert_eq!(
        names_of_abilities(catalog.filter_abilities(&scene)),
        ["Run Away"]
    );
    let flee = AbilityFilter {
        text: Some("flee".to_owned()),
        search_effects: true,
        ..AbilityFilter::default()
    };
    assert_eq!(
        names_of_abilities(catalog.filter_abilities(&flee)),
        ["Run Away"]
    );
}

#[test]
fn move_and_ability_sorts_keep_missing_values_last_and_break_ties_by_name() {
    let data = small_data();
    let catalog = GameCatalog::new(&data);
    let all = catalog.filter_moves(MoveFilter::default());
    let sort = |key, descending| names_of_moves(catalog.sort_moves(all.clone(), key, descending));
    assert_eq!(
        sort(MoveSortKey::Name, true),
        ["Tackle", "Growl", "Flamethrower", "Ember"]
    );
    assert_eq!(
        sort(MoveSortKey::DamageBase, true),
        ["Flamethrower", "Tackle", "Ember", "Growl"]
    );
    assert_eq!(
        sort(MoveSortKey::DamageBase, false),
        ["Ember", "Tackle", "Flamethrower", "Growl"]
    );
    assert_eq!(sort(MoveSortKey::AC, true).last().unwrap(), "Growl");
    assert_eq!(sort(MoveSortKey::AC, false).last().unwrap(), "Growl");
    assert_eq!(
        sort(MoveSortKey::Frequency, false),
        ["Ember", "Tackle", "Flamethrower", "Growl"]
    );
    assert_eq!(sort(MoveSortKey::Learners, true)[0], "Growl");
    // All ranges are missing: missing rows are name-sorted, not reversed.
    assert_eq!(
        sort(MoveSortKey::Range, true),
        ["Ember", "Flamethrower", "Growl", "Tackle"]
    );

    let abilities = catalog.filter_abilities(AbilityFilter::default());
    assert_eq!(
        names_of_abilities(catalog.sort_abilities(
            abilities.clone(),
            AbilitySortKey::Holders,
            true
        )),
        ["Blaze", "Run Away", "Unused"]
    );
    assert_eq!(
        names_of_abilities(catalog.sort_abilities(abilities, AbilitySortKey::Frequency, false)),
        ["Blaze", "Run Away", "Unused"]
    );
}

#[test]
fn game_data_indexes_are_first_win_and_species_are_sorted() {
    let first = PokemonSpecies {
        name: "zeta".to_owned(),
        stat_hp: 1,
        ..PokemonSpecies::default()
    };
    let alpha = PokemonSpecies {
        name: "Alpha".to_owned(),
        stat_hp: 2,
        ..PokemonSpecies::default()
    };
    let duplicate = PokemonSpecies {
        name: "alpha".to_owned(),
        stat_hp: 99,
        ..PokemonSpecies::default()
    };
    let blank = PokemonSpecies::default();
    let tackle = move_data("Tackle", &["Normal"], "EOT", "2", 5, "Physical", "first");
    let duplicate_tackle = move_data("tackle", &["Normal"], "EOT", "2", 99, "Physical", "second");
    let data = GameData::from_lists(
        vec![first, alpha, duplicate, blank],
        vec![tackle, duplicate_tackle],
        vec![ability("Blaze", "first"), ability("blaze", "second")],
    );
    assert_eq!(
        data.pokemon
            .iter()
            .map(|species| species.name.as_str())
            .collect::<Vec<_>>(),
        ["Alpha", "zeta"]
    );
    assert_eq!(data.find_pokemon(" ALPHA ").unwrap().stat_hp, 2);
    assert_eq!(data.find_move(" Tackle: ").unwrap().damage_base, 5);
    assert_eq!(
        data.find_ability("BLAZE").unwrap().effect.as_deref(),
        Some("first")
    );
    assert!(data.find_pokemon(" ").is_none());
    assert!(data.find_move("unknown").is_none());
}

#[test]
fn egg_fallback_and_move_resolution_skip_unknowns_and_duplicates() {
    let base = PokemonSpecies {
        name: "Base".to_owned(),
        egg_moves: vec![learn("Egg", -1)],
        ..PokemonSpecies::default()
    };
    let evolved = PokemonSpecies {
        name: "Evolved".to_owned(),
        evolutions: vec!["Base".to_owned()],
        ..PokemonSpecies::default()
    };
    let data = GameData::from_lists(
        vec![base, evolved],
        vec![
            move_data("Egg", &["Grass"], "EOT", "", 1, "Special", ""),
            move_data("Tackle", &["Normal"], "EOT", "", 1, "Physical", ""),
        ],
        Vec::new(),
    );
    let evolved = data.find_pokemon("evolved").unwrap();
    assert_eq!(data.effective_egg_moves(evolved)[0].name, "Egg");
    let resolved = data.resolve_moves(vec![
        learn("Egg:", -1),
        learn("egg", -1),
        learn("Missing", -1),
        learn("Tackle", -1),
    ]);
    assert_eq!(
        resolved
            .iter()
            .map(|mov| mov.name.as_str())
            .collect::<Vec<_>>(),
        ["Egg", "Tackle"]
    );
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

fn write_default_data(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    fs::write(
        dir.join("pokemon.json"),
        r#"[
          // Lenient comments and trailing commas are accepted.
          {"Name":"abc", "stat_hp":"5", "pokemon_types":"Fire", "weird_field":1},
        ]"#,
    )
    .unwrap();
    fs::write(dir.join("moves.json"), "[]").unwrap();
}

#[test]
fn game_data_seed_install_missing_and_atomic_round_trip() {
    let temp = tempdir().unwrap();
    let defaults = temp.path().join("defaults");
    let data_dir = temp.path().join("data");
    write_default_data(&defaults);
    assert_eq!(
        GameData::seed_data_folder(&data_dir, [&defaults, &temp.path().join("nowhere")], false)
            .unwrap(),
        ["pokemon.json", "moves.json"]
    );
    let error = GameData::load(&data_dir).unwrap_err();
    match &error {
        GameDataError::MissingData(missing) => {
            assert_eq!(missing.data_dir, data_dir.to_string_lossy());
            assert_eq!(missing.missing, ["abilities.json"]);
        }
        other => panic!("unexpected error: {other}"),
    }
    assert!(error.to_string().contains("abilities.json"));

    let abilities_source = temp.path().join("abilities.json");
    fs::write(&abilities_source, r#"[{"name":"Blaze","effect":"x"}]"#).unwrap();
    assert_eq!(
        GameData::install_data_file(&abilities_source, &data_dir).unwrap(),
        "abilities.json: 1 entries"
    );
    let mut data = GameData::load(&data_dir).unwrap();
    assert_eq!(data.data_dir, data_dir.to_string_lossy());
    assert_eq!(data.find_pokemon("ABC").unwrap().stat_hp, 5);
    assert_eq!(data.type_chart.types.len(), 21);

    let mut edited = data.find_pokemon("abc").unwrap().clone();
    edited.stat_hp = 9;
    data.save_species("aBc", edited).unwrap();
    let loaded = GameData::load(&data_dir).unwrap();
    assert_eq!(loaded.find_pokemon("abc").unwrap().stat_hp, 9);
    let saved = fs::read_to_string(data_dir.join("pokemon.json")).unwrap();
    assert!(saved.contains("weird_field"));
    assert_no_temp_files(&data_dir);

    // Overwrite the existing pokemon.json again with different contents.
    let mut second_edit = data.find_pokemon("abc").unwrap().clone();
    second_edit.stat_hp = 10;
    data.save_species("abc", second_edit).unwrap();
    assert_eq!(
        GameData::load(&data_dir)
            .unwrap()
            .find_pokemon("abc")
            .unwrap()
            .stat_hp,
        10
    );
    assert_no_temp_files(&data_dir);

    // Seeding never overwrites the edited user file unless requested.
    assert!(
        GameData::seed_data_folder(&data_dir, [&defaults], false)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        GameData::load(&data_dir)
            .unwrap()
            .find_pokemon("abc")
            .unwrap()
            .stat_hp,
        10
    );
    assert_eq!(
        GameData::seed_data_folder(&data_dir, [&defaults], true).unwrap(),
        ["pokemon.json", "moves.json"]
    );
    // There is no abilities.json in this defaults folder, so the installed
    // user file is left in place during the overwrite seed as well.
    assert_eq!(
        GameData::load(&data_dir)
            .unwrap()
            .find_pokemon("abc")
            .unwrap()
            .stat_hp,
        5
    );

    let invalid = temp.path().join("nope.json");
    fs::write(&invalid, "[]").unwrap();
    assert!(GameData::install_data_file(&invalid, &data_dir).is_err());
    let empty = temp.path().join("moves.json");
    fs::write(&empty, "[]").unwrap();
    assert!(GameData::install_data_file(&empty, &data_dir).is_err());
}

#[test]
fn image_names_candidates_cache_seed_and_install_match_the_reference() {
    assert_eq!(
        ImageResolver::website_image_name("Nidoran (F)"),
        "nidoran_(f).png"
    );
    assert_eq!(ImageResolver::normalize_base_name("Mr. Mime"), "mr_mime");
    assert_eq!(ImageResolver::normalize_base_name("flabébé"), "flabebe");
    assert_eq!(
        ImageResolver::normalize_base_name("Farfetch’d & Co."),
        "farfetchd_and_co"
    );

    let temp = tempdir().unwrap();
    let defaults = temp.path().join("defaults");
    let images = temp.path().join("images");
    fs::create_dir_all(&defaults).unwrap();
    fs::write(defaults.join("pikachu.png"), "default-pikachu").unwrap();
    fs::write(defaults.join("eevee.png"), "default-eevee").unwrap();
    fs::write(defaults.join("notes.txt"), "not a sprite").unwrap();
    assert_eq!(
        ImageResolver::seed_images(&images, [&defaults], false).unwrap(),
        2
    );
    assert_eq!(ImageResolver::count_images(&images), 2);
    let resolver = ImageResolver::new(&images);
    assert_eq!(
        resolver.resolve("Pikachu", false),
        Some(images.join("pikachu.png"))
    );
    assert_eq!(resolver.resolve("charizard", false), None);

    let mine = temp.path().join("Charizard.PNG");
    fs::write(&mine, "my-charizard").unwrap();
    fs::write(images.join("pikachu.png"), "my-pikachu").unwrap();
    assert_eq!(
        ImageResolver::install_image(&mine, &images).unwrap(),
        "charizard.png"
    );
    assert!(ImageResolver::install_image(defaults.join("notes.txt"), &images).is_err());
    assert_eq!(
        resolver.resolve("charizard", false),
        None,
        "misses are cached"
    );
    resolver.clear_cache();
    assert_eq!(
        resolver.resolve("charizard", false),
        Some(images.join("charizard.png"))
    );
    assert_eq!(
        ImageResolver::seed_images(&images, [&defaults], false).unwrap(),
        0
    );
    assert_eq!(
        fs::read_to_string(images.join("pikachu.png")).unwrap(),
        "my-pikachu"
    );
    assert_eq!(
        ImageResolver::seed_images(&images, [&defaults], true).unwrap(),
        2
    );
    assert_eq!(
        fs::read_to_string(images.join("pikachu.png")).unwrap(),
        "default-pikachu"
    );

    let candidates = resolver.candidate_names("Mr. Mime", true);
    assert_eq!(
        &candidates[..4],
        [
            "mr._mime_mega.png",
            "mr._mime_mega.jpeg",
            "mr._mime_mega.jpg",
            "mr._mime_mega.webp"
        ]
    );
    assert!(candidates.iter().any(|name| name == "mr_mime.png"));
}

#[test]
fn image_count_is_cached_until_the_resolver_cache_is_cleared() {
    let temp = tempdir().unwrap();
    let images = temp.path().join("images");
    fs::create_dir_all(&images).unwrap();
    let resolver = ImageResolver::new(&images);

    assert_eq!(resolver.image_count(), 0, "empty directory");
    fs::write(images.join("pikachu.png"), "sprite").unwrap();
    fs::write(images.join("notes.txt"), "not a sprite").unwrap();
    assert_eq!(
        resolver.image_count(),
        0,
        "the first count is cached until clear_cache"
    );

    resolver.clear_cache();
    assert_eq!(resolver.image_count(), 1, "only image files are counted");
    assert_eq!(
        resolver.image_count(),
        1,
        "a warm cache never touches the directory again"
    );

    fs::write(images.join("eevee.png"), "sprite").unwrap();
    resolver.clear_cache();
    assert_eq!(resolver.image_count(), 2);
}

#[test]
fn mega_image_paths_are_normalized_and_traversal_is_contained() {
    let temp = tempdir().unwrap();
    let images = temp.path().join("images");
    fs::create_dir_all(&images).unwrap();
    fs::write(images.join("custom_form.webp"), "mega").unwrap();
    fs::write(temp.path().join("outside.png"), "outside").unwrap();
    let resolver = ImageResolver::new(&images);
    let species = PokemonSpecies {
        name: "Charizard".to_owned(),
        mega_evolution: Some(
            json!({"image_path": "custom-form.png"})
                .as_object()
                .unwrap()
                .clone(),
        ),
        ..PokemonSpecies::default()
    };
    assert_eq!(
        resolver.resolve_mega(&species),
        Some(images.join("custom_form.webp"))
    );

    let legacy = PokemonSpecies {
        name: "Charizard".to_owned(),
        mega_evolution: Some(
            json!({"img_path": "custom-form.png"})
                .as_object()
                .unwrap()
                .clone(),
        ),
        ..PokemonSpecies::default()
    };
    assert_eq!(
        resolver.resolve_mega(&legacy),
        Some(images.join("custom_form.webp"))
    );
    assert_eq!(resolver.resolve("../outside", false), None);
    let traversal = PokemonSpecies {
        name: "Charizard".to_owned(),
        mega_evolution: Some(
            json!({"image_path": "../outside.png"})
                .as_object()
                .unwrap()
                .clone(),
        ),
        ..PokemonSpecies::default()
    };
    assert_eq!(resolver.resolve_mega(&traversal), None);
}

#[test]
fn custom_ability_sections_and_mega_abilities_are_indexed() {
    let mut custom = BTreeMap::new();
    custom.insert("Special".to_owned(), AbilityRef::new("Custom Ability"));
    let species = PokemonSpecies {
        name: "Mew".to_owned(),
        custom_abilities: Some(custom),
        mega_evolution: Some(
            json!({"ability": "Mega Ability"})
                .as_object()
                .unwrap()
                .clone(),
        ),
        ..PokemonSpecies::default()
    };
    let data = GameData::from_lists(
        vec![species],
        Vec::new(),
        vec![ability("Custom Ability", ""), ability("Mega Ability", "")],
    );
    let catalog = GameCatalog::new(&data);
    assert_eq!(catalog.holders_of("Custom Ability")[0].tier, "Special");
    assert_eq!(catalog.holders_of("Mega Ability")[0].tier, "Mega");
}

#[cfg(unix)]
#[test]
fn image_lookup_and_install_reject_symlink_escape() {
    use std::os::unix::fs::symlink;

    let temp = tempdir().unwrap();
    let images = temp.path().join("images");
    fs::create_dir_all(&images).unwrap();
    let outside = temp.path().join("outside.png");
    fs::write(&outside, "outside").unwrap();
    symlink(&outside, images.join("pikachu.png")).unwrap();
    let resolver = ImageResolver::new(&images);
    assert_eq!(resolver.resolve("Pikachu", false), None);

    let source = temp.path().join("Pikachu.PNG");
    fs::write(&source, "replacement").unwrap();
    // Use the same lower-case destination as the link above.
    assert!(ImageResolver::install_image(&source, &images).is_err());
    assert_eq!(fs::read_to_string(&outside).unwrap(), "outside");
}
