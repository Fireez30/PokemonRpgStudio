use pokemon_rpg_studio_core::models::{PokemonSpecies, SheetPlayState, SheetRecord, SheetState};
use pokemon_rpg_studio_core::storage::SheetSearch;

fn record() -> SheetRecord {
    let mut record = SheetRecord {
        nickname: "Flamèche".to_owned(),
        pokemon_name: "charmander".to_owned(),
        notes: "Caught in Lavender Town".to_owned(),
        status: "Main".to_owned(),
        folder: "Campaign/Fire".to_owned(),
        state: SheetState {
            chosen_pokemon: "charmander".to_owned(),
            level: 12.5,
            rarity: "Shiny".to_owned(),
            card: "Normal".to_owned(),
            gender: "Female".to_owned(),
            buffed_stat: "SPD".to_owned(),
            lowered_stat: "ATK".to_owned(),
            held_object: "Light Ball".to_owned(),
            chosen_moves: vec!["Ember".to_owned(), "Scratch".to_owned()],
            egg_moves: vec!["Egg Move".to_owned()],
            tm_moves: vec!["TM Move".to_owned()],
            tutor_moves: vec!["Tutor Move".to_owned()],
            locked_egg_moves: vec!["Locked Egg".to_owned()],
            locked_tm_moves: vec!["Locked TM".to_owned()],
            locked_tutor_moves: vec!["Locked Tutor".to_owned()],
            base_abilities: vec!["Base Ability".to_owned()],
            advanced_abilities: vec!["Advanced Ability".to_owned()],
            high_abilities: vec!["High Ability".to_owned()],
            custom_abilities: vec!["Custom Ability".to_owned()],
            extra_abilities: vec!["Extra Ability".to_owned()],
            ..SheetState::default()
        },
        ..SheetRecord::default()
    };
    record.play = Some(SheetPlayState {
        notes: [
            ("hp".to_owned(), "Burned by Willow".to_owned()),
            ("moves".to_owned(), "Session Move Note".to_owned()),
        ]
        .into_iter()
        .collect(),
        ..SheetPlayState::default()
    });
    record
}

fn species() -> PokemonSpecies {
    PokemonSpecies {
        name: "charmander".to_owned(),
        pokemon_types: vec!["Fire".to_owned(), "Flying".to_owned()],
        ..PokemonSpecies::default()
    }
}

#[test]
fn normalization_is_lowercase_nfd_without_nonspacing_marks_then_nfc() {
    assert_eq!(
        SheetSearch::normalize("FLAMÈCHE Pokémon İ"),
        // Invariant .NET lowercase leaves U+0130 unchanged; NFD then
        // decomposes it to capital I + U+0307 and the mark is removed.
        "flameche pokemon I"
    );
    assert_eq!(SheetSearch::normalize("Cafe\u{301}"), "cafe");
    assert_eq!(SheetSearch::normalize(""), "");
    assert_eq!(SheetSearch::normalize_optional(None), "");

    // U+093C (nukta) is Mn and is removed; U+0903 (visarga) is Mc and must
    // remain. This distinguishes NonSpacingMark from the broader Mark category.
    assert_eq!(SheetSearch::normalize("क\u{93c}\u{903}"), "क\u{903}");
    assert_eq!(
        SheetSearch::terms("  FIRE\tFlâmèche\n"),
        ["fire", "flameche"]
    );
}

#[test]
fn index_finds_every_sheet_move_ability_and_session_note_field() {
    let index = SheetSearch::build_index(&record(), Some(&species()));
    assert_eq!(index, SheetSearch::normalize(&index));
    for query in [
        "flameche",
        "FIRE",
        "flying",
        "lv12.5",
        "main",
        "shiny",
        "female",
        "timid",
        "lavender",
        "light ball",
        "campaign",
        "ember",
        "egg move",
        "tm move",
        "tutor move",
        "base ability",
        "advanced ability",
        "high ability",
        "custom ability",
        "extra ability",
        "willow",
        "session move",
        "fire scratch",
        "",
    ] {
        assert!(
            SheetSearch::matches(&index, query),
            "query {query:?} did not match index {index:?}"
        );
    }

    let terms = SheetSearch::terms("FIRE scratch");
    assert!(SheetSearch::matches_terms(&index, &terms));
    assert!(SheetSearch::matches_terms(&index, &[]));
}

#[test]
fn search_rejects_any_missing_term() {
    let index = SheetSearch::build_index(&record(), Some(&species()));
    // Orphaned locked-only values are not independently indexed.
    for query in [
        "water",
        "fire tackle",
        "willow missing",
        "lockedtm",
        "locked egg",
        "locked tm",
        "locked tutor",
    ] {
        assert!(
            !SheetSearch::matches(&index, query),
            "query {query:?} unexpectedly matched"
        );
    }

    // Species is optional; without it its unique type is not invented from the
    // record's other fields.
    let without_species = SheetSearch::build_index(&record(), None);
    assert!(!SheetSearch::matches(&without_species, "flying"));
    assert!(SheetSearch::matches(&without_species, "flameche ember"));
}
