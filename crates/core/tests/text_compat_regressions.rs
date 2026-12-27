use pokemon_rpg_studio_core::data::{GameCatalog, GameData, ImageResolver};
use pokemon_rpg_studio_core::models::{
    AbilityData, AbilityRef, Formatting, LearnsetMove, MoveData, PokemonSpecies,
};
use pokemon_rpg_studio_core::storage::SheetSearch;

fn species(name: &str) -> PokemonSpecies {
    PokemonSpecies {
        name: name.to_owned(),
        ..PokemonSpecies::default()
    }
}

fn learning_species(name: &str, move_name: &str, ability_name: &str) -> PokemonSpecies {
    PokemonSpecies {
        name: name.to_owned(),
        moves: vec![LearnsetMove {
            name: move_name.to_owned(),
            level: 1,
            ..LearnsetMove::default()
        }],
        base_abilities: vec![AbilityRef::new(ability_name)],
        ..PokemonSpecies::default()
    }
}

fn move_named(name: &str, damage_base: i32) -> MoveData {
    MoveData {
        name: name.to_owned(),
        damage_base,
        ..MoveData::default()
    }
}

fn ability_named(name: &str, effect: &str) -> AbilityData {
    AbilityData {
        name: name.to_owned(),
        effect: Some(effect.to_owned()),
        ..AbilityData::default()
    }
}

#[test]
fn catalog_counts_use_case_and_whitespace_sensitive_distinct_names() {
    let data = GameData::from_lists(
        vec![
            learning_species("A", "M", "Ability"),
            learning_species("A ", "M", "Ability"),
        ],
        vec![move_named("M", 1)],
        vec![ability_named("Ability", "")],
    );
    let catalog = GameCatalog::new(&data);

    assert_eq!(catalog.learner_count("m"), 2);
    assert_eq!(catalog.holder_count("ability"), 2);
    assert_eq!(
        catalog
            .learners_of("M")
            .iter()
            .map(|learner| learner.pokemon.as_str())
            .collect::<Vec<_>>(),
        ["A", "A "]
    );

    // Exercise the default Distinct() case-sensitive rule independently of
    // GameData's normal ordinal-ignore-case species de-duplication.
    let mut snapshot = GameData::default();
    snapshot.pokemon = vec![
        learning_species("A", "M", "Ability"),
        learning_species("a", "M", "Ability"),
    ];
    let catalog = GameCatalog::new(&snapshot);
    assert_eq!(catalog.learner_count("M"), 2);
    assert_eq!(catalog.holder_count("Ability"), 2);
}

#[test]
fn game_data_indexes_use_ordinal_simple_case_and_keep_first_win_records() {
    let dotted = "\u{0130}";
    let combining = "i\u{0307}";
    let data = GameData::from_lists(
        vec![
            PokemonSpecies {
                name: dotted.to_owned(),
                stat_hp: 1,
                ..PokemonSpecies::default()
            },
            PokemonSpecies {
                name: combining.to_owned(),
                stat_hp: 2,
                ..PokemonSpecies::default()
            },
            PokemonSpecies {
                name: "Alpha".to_owned(),
                stat_hp: 3,
                ..PokemonSpecies::default()
            },
            PokemonSpecies {
                name: "alpha".to_owned(),
                stat_hp: 99,
                ..PokemonSpecies::default()
            },
        ],
        vec![
            move_named(dotted, 1),
            move_named(combining, 2),
            move_named("Tackle", 5),
            move_named("tackle", 99),
            move_named("\u{00df}", 7),
            move_named("SS", 8),
            move_named("\u{fb03}", 9),
            move_named("FFI", 10),
            move_named("\u{10428}", 11),
        ],
        vec![
            ability_named(dotted, "dotted"),
            ability_named(combining, "combining"),
            ability_named("Blaze", "first"),
            ability_named("blaze", "second"),
        ],
    );

    assert_eq!(data.pokemon.len(), 3);
    assert_eq!(data.find_pokemon(dotted).unwrap().stat_hp, 1);
    assert_eq!(data.find_pokemon(combining).unwrap().stat_hp, 2);
    assert_eq!(data.find_pokemon("I\u{0307}").unwrap().stat_hp, 2);
    assert_eq!(data.find_pokemon("ALPHA").unwrap().stat_hp, 3);
    assert!(data.pokemon.iter().any(|entry| entry.name == dotted));
    assert!(data.pokemon.iter().any(|entry| entry.name == combining));

    // Move and ability lists retain their original records and order, while
    // lookups use first-win ordinal-ignore-case indexes.
    assert_eq!(data.moves.len(), 9);
    assert_eq!(data.find_move(dotted).unwrap().damage_base, 1);
    assert_eq!(data.find_move(combining).unwrap().damage_base, 2);
    assert_eq!(data.find_move("TACKLE:").unwrap().damage_base, 5);
    assert_eq!(data.find_move("\u{00df}").unwrap().damage_base, 7);
    assert_eq!(data.find_move("ss").unwrap().damage_base, 8);
    assert_eq!(data.find_move("\u{fb03}").unwrap().damage_base, 9);
    assert_eq!(data.find_move("ffi").unwrap().damage_base, 10);
    assert_eq!(data.find_move("\u{10400}").unwrap().damage_base, 11);
    assert_eq!(
        data.find_ability(dotted).unwrap().effect.as_deref(),
        Some("dotted")
    );
    assert_eq!(
        data.find_ability(combining).unwrap().effect.as_deref(),
        Some("combining")
    );
    assert_eq!(
        data.find_ability("BLAZE").unwrap().effect.as_deref(),
        Some("first")
    );
}

#[test]
fn ordinal_indexes_keep_ordinal_specific_case_distinctions() {
    let data = GameData::from_lists(
        Vec::new(),
        vec![
            move_named("\u{017f}", 1),
            move_named("S", 2),
            move_named("\u{16ebb}", 3),
            move_named("\u{16ea0}", 4),
            move_named("\u{212a}", 5),
            move_named("k", 6),
            move_named("\u{1e9e}", 7),
            move_named("\u{00df}", 8),
        ],
        Vec::new(),
    );

    assert_eq!(data.moves.len(), 8);
    assert_eq!(data.find_move("s").unwrap().damage_base, 2);
    assert_eq!(data.find_move("\u{017f}").unwrap().damage_base, 1);
    assert_eq!(data.find_move("\u{16ebb}").unwrap().damage_base, 3);
    assert_eq!(data.find_move("\u{16ea0}").unwrap().damage_base, 4);
    assert_eq!(data.find_move("K").unwrap().damage_base, 6);
    assert_eq!(data.find_move("\u{212a}").unwrap().damage_base, 5);
    assert_eq!(data.find_move("\u{1e9e}").unwrap().damage_base, 7);
    assert_eq!(data.find_move("\u{00df}").unwrap().damage_base, 8);
}

#[test]
fn catalog_lookups_do_not_merge_unicode_distinct_move_or_ability_names() {
    let dotted = "\u{0130}";
    let combining = "i\u{0307}";
    let data = GameData::from_lists(
        vec![
            learning_species("Dotted", dotted, dotted),
            learning_species("Combining", combining, combining),
        ],
        vec![move_named(dotted, 1), move_named(combining, 2)],
        vec![ability_named(dotted, ""), ability_named(combining, "")],
    );
    let catalog = GameCatalog::new(&data);

    assert_eq!(catalog.learners_of(dotted)[0].pokemon, "Dotted");
    assert_eq!(catalog.learners_of(combining)[0].pokemon, "Combining");
    assert_eq!(catalog.holders_of(dotted)[0].pokemon, "Dotted");
    assert_eq!(catalog.holders_of(combining)[0].pokemon, "Combining");
    assert_eq!(catalog.learner_count(dotted), 1);
    assert_eq!(catalog.learner_count(combining), 1);
}

#[test]
fn species_sorting_uses_the_same_ordinal_ignore_case_comparer() {
    let data = GameData::from_lists(
        vec![
            species("\u{0130}"),
            species("i\u{0307}"),
            species("A "),
            species("a"),
        ],
        Vec::new(),
        Vec::new(),
    );
    assert_eq!(
        data.pokemon
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["a", "A ", "i\u{0307}", "\u{0130}"]
    );
}

#[test]
fn image_normalization_removes_only_bmp_nonspacing_marks() {
    assert_eq!(ImageResolver::normalize_base_name("a\u{0903}b"), "a_b");
    assert_eq!(ImageResolver::normalize_base_name("a\u{20dd}b"), "a_b");
    assert_eq!(ImageResolver::normalize_base_name("a\u{093c}b"), "ab");
    assert_eq!(ImageResolver::normalize_base_name("a\u{e0100}b"), "a_b");
    assert_eq!(ImageResolver::normalize_base_name("flabébé"), "flabebe");
}

#[test]
fn search_normalization_matches_utf16_marks_and_invariant_casing() {
    assert_eq!(SheetSearch::normalize("a\u{0301}b"), "ab");
    assert_eq!(SheetSearch::normalize("a\u{0903}b"), "a\u{0903}b");
    assert_eq!(SheetSearch::normalize("a\u{20dd}b"), "a\u{20dd}b");
    assert_eq!(SheetSearch::normalize("a\u{e0100}b"), "a\u{e0100}b");
    assert_eq!(SheetSearch::normalize("\u{0130}"), "I");
    assert_eq!(SheetSearch::normalize("i\u{0307}"), "i");
}

#[test]
fn capitalize_uses_one_utf16_code_unit_without_full_expansion() {
    assert_eq!(Formatting::capitalize("hello"), "Hello");
    assert_eq!(Formatting::capitalize("éclair"), "Éclair");
    assert_eq!(Formatting::capitalize("\u{017f}"), "S");
    assert_eq!(Formatting::capitalize("\u{fb03}oo"), "\u{fb03}oo");
    assert_eq!(Formatting::capitalize("\u{00df}eta"), "\u{00df}eta");
    assert_eq!(Formatting::capitalize("\u{10428}abc"), "\u{10428}abc");
    assert_eq!(
        Formatting::title_case("éclair \u{fb03}oo"),
        "Éclair \u{fb03}oo"
    );
}
