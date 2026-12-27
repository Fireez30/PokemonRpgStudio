use pokemon_rpg_studio_core::models::{MoveData, PokemonSpecies, SheetPlayState, SheetState, Stat};
use pokemon_rpg_studio_core::rules::{CardRollSettings, Dice, InjuryRules, SheetRules, StatBonus};
use rand::SeedableRng;
use rand::rngs::StdRng;
use std::collections::BTreeMap;

fn species(types: &[&str]) -> PokemonSpecies {
    PokemonSpecies {
        name: "testmon".to_owned(),
        stat_hp: 5,
        stat_atk: 6,
        stat_def: 4,
        stat_sp_atk: 7,
        stat_sp_def: 5,
        stat_spd: 8,
        pokemon_types: types.iter().map(|value| (*value).to_owned()).collect(),
        gender_ratio_m: Some(50.0),
        ..PokemonSpecies::default()
    }
}

fn ember() -> MoveData {
    MoveData {
        name: "Ember".to_owned(),
        types: vec!["Fire".to_owned()],
        damage_base: 4,
        roll: Some("1d8+6".to_owned()),
        move_class: Some("Special".to_owned()),
        ..MoveData::default()
    }
}

#[test]
fn stats_buff_matches_the_website_rules() {
    let buffs = SheetRules::compute_stats_buff("None", "Normal", "ATK", "DEF");
    assert_eq!(buffs["ATK"], 2);
    assert_eq!(buffs["DEF"], -2);
    assert_eq!(buffs["HP"], 0);

    let buffs = SheetRules::compute_stats_buff("Normal", "Shiny", "ATK", "DEF");
    assert_eq!(buffs["ATK"], 7);
    assert_eq!(buffs["DEF"], 1);
    assert_eq!(buffs["SPD"], 3);

    let buffs = SheetRules::compute_stats_buff("Platine", "Platine", "SPD", "SPD");
    assert_eq!(buffs["SPD"], 7);
    assert_eq!(buffs["HP"], 7);
}

#[test]
fn final_stats_are_never_negative() {
    let mut subject = species(&["Fire"]);
    subject.stat_hp = -20;
    for card in SheetRules::CARDS {
        for rarity in SheetRules::RARITIES {
            let stats = SheetRules::compute_final_stats(
                &subject,
                card,
                rarity,
                "HP",
                "ATK",
                &BTreeMap::new(),
            );
            assert!(stats.values().all(|value| *value >= 0));
        }
    }
}

#[test]
fn auto_points_spend_exactly_the_available_points() {
    for subject in [species(&["Fire"]), PokemonSpecies::default()] {
        let mut rng = StdRng::seed_from_u64(42);
        let points = SheetRules::compute_points_automatically(&subject, 99, &mut rng);
        assert_eq!(points.values().sum::<i32>(), 99);
        assert!(points.values().all(|value| *value >= 0));
        assert_eq!(points.len(), 6);
    }

    let mut rng = StdRng::seed_from_u64(1);
    assert_eq!(
        SheetRules::compute_points_automatically(&species(&[]), -2, &mut rng)
            .values()
            .sum::<i32>(),
        0
    );
}

#[test]
fn auto_points_use_away_from_zero_for_initial_spd_and_threshold_midpoints() {
    fn rng_for_roll(target: i32) -> StdRng {
        let seed = (0..10_000)
            .find(|seed| {
                let mut rng = StdRng::seed_from_u64(*seed);
                Dice::roll_range(0, 99, &mut rng) == target
            })
            .expect("a seed with the requested first percentage roll");
        StdRng::seed_from_u64(seed)
    }

    // HP and ATK each have an exact initial value of 0.5. Away-from-zero
    // assigns HP's point immediately; ties-to-even would leave it for the
    // remainder roll of 75 to assign to ATK.
    let subject = PokemonSpecies {
        stat_hp: 1,
        stat_atk: 1,
        ..PokemonSpecies::default()
    };
    let points = SheetRules::compute_points_automatically(&subject, 1, &mut rng_for_roll(75));
    assert_eq!(points["HP"], 1);
    assert_eq!(points["ATK"], 0);

    // SPD's exact initial value is 0.5 and one point remains for it. A zero
    // remainder roll would select SPATK instead if SPD were rounded to even.
    let subject = PokemonSpecies {
        stat_sp_atk: 1,
        stat_sp_def: 1,
        stat_spd: 2,
        ..PokemonSpecies::default()
    };
    let points = SheetRules::compute_points_automatically(&subject, 1, &mut rng_for_roll(0));
    assert_eq!(points["SPD"], 1);
    assert_eq!(points["SPATK"], 0);
    assert_eq!(points["SPDEF"], 0);

    // DEF's 12.5% threshold rounds to 13 away from zero but 12 to even. The
    // remainder roll of 12 therefore selects DEF only with away-from-zero.
    let subject = PokemonSpecies {
        stat_def: 1,
        stat_sp_atk: 1,
        stat_sp_def: 3,
        stat_spd: 3,
        ..PokemonSpecies::default()
    };
    let points = SheetRules::compute_points_automatically(&subject, 1, &mut rng_for_roll(12));
    assert_eq!(points["DEF"], 1);
    assert_eq!(points["SPATK"], 0);
    assert_eq!(points.values().sum::<i32>(), 1);
}

#[test]
fn hp_evades_tutor_points_and_fractional_levels() {
    assert_eq!(SheetRules::hit_points(10.0, 8), 44);
    assert_eq!(SheetRules::hit_points(10.7, 8), 44);
    assert_eq!(SheetRules::evade(19), 1);
    assert_eq!(SheetRules::evade(-1), -1);
    assert_eq!(SheetRules::tutor_points(1.0), 0);
    assert_eq!(SheetRules::tutor_points(4.0), 0);
    assert_eq!(SheetRules::tutor_points(5.0), 1);
    assert_eq!(SheetRules::tutor_points(10.0), 2);
    assert_eq!(SheetRules::tutor_points(24.9), 4);
    assert_eq!(SheetRules::tutor_points(25.0), 5);
    assert_eq!(SheetRules::tutor_points_with_adjustment(12.0, 2), 4);
    assert_eq!(SheetRules::tutor_points_with_adjustment(12.0, -1), 1);
    assert_eq!(SheetRules::tutor_points_with_adjustment(12.0, -5), 0);
    assert_eq!(
        SheetRules::available_points(10.5, &BTreeMap::new()),
        19,
        "fractional levels do not grant the next level's points"
    );
    assert_eq!(SheetRules::format_level(12.5), "12.5");
    assert_eq!(SheetRules::format_level(12.0), "12");
    assert_eq!(SheetRules::format_level(12.3333), "12.33");
}

#[test]
fn overstated_sheets_are_allowed() {
    let mut state = SheetState {
        chosen_pokemon: "Bulbasaur".to_owned(),
        level: 10.0,
        rarity: "Normal".to_owned(),
        card: "None".to_owned(),
        gender: "Male".to_owned(),
        buffed_stat: "SPD".to_owned(),
        lowered_stat: "ATK".to_owned(),
        ..SheetState::default()
    };
    state.points_by_stat.insert("HP".to_owned(), 24);
    assert_eq!(
        SheetRules::available_points(10.0, &state.points_by_stat),
        -5
    );
    assert!(SheetRules::missing_requirements(&state).is_empty());
    assert!(SheetRules::is_complete(&state));
}

#[test]
fn nature_names_and_stat_aliases() {
    assert_eq!(
        SheetRules::nature_name("ATK", "SPATK"),
        "Adamant (+ATK/-SPATK)"
    );
    assert_eq!(SheetRules::nature_name("HP", "HP"), "Neutral (+HP/-HP)");
    assert_eq!(SheetRules::nature_name("", ""), "");
    assert_eq!(
        SheetRules::try_nature_stats(" timid "),
        Some(("SPD", "ATK"))
    );
    assert_eq!(SheetRules::try_nature_stats("Neutral"), None);
    assert_eq!(SheetRules::normalize_stat_key("Sp. Atk"), Some("SPATK"));
    assert_eq!(SheetRules::normalize_stat_key("SP.DEF"), Some("SPDEF"));
    assert_eq!(SheetRules::normalize_stat_key("Speed"), Some("SPD"));
    assert_eq!(SheetRules::normalize_stat_key("spe"), Some("SPD"));
    assert_eq!(SheetRules::normalize_stat_key("unknown"), None);
}

#[test]
fn stab_and_db_buff_raise_the_roll_and_status_ignores_manual_buff() {
    let fire = species(&["Fire"]);
    let water = species(&["Water"]);
    let ember = ember();
    assert_eq!(
        SheetRules::updated_roll(&fire, &BTreeMap::new(), &ember),
        "2d6+8"
    );
    let buffs = BTreeMap::from([("Ember".to_owned(), 1)]);
    assert_eq!(SheetRules::updated_roll(&fire, &buffs, &ember), "2d6+10");
    assert_eq!(
        SheetRules::updated_roll(&water, &BTreeMap::new(), &ember),
        "1d8+6"
    );

    let status = MoveData {
        name: "Gleam".to_owned(),
        types: vec!["Normal".to_owned()],
        move_class: Some(" Status ".to_owned()),
        damage_base: -1,
        roll: Some("2d8+10".to_owned()),
        ..MoveData::default()
    };
    assert!(!SheetRules::can_have_db_buff(&status));
    assert_eq!(
        SheetRules::updated_roll(&fire, &BTreeMap::new(), &status),
        SheetRules::updated_roll(&fire, &BTreeMap::from([("Gleam".to_owned(), 3)]), &status)
    );
}

#[test]
fn pick_moves_allows_more_than_six_and_deduplicates_locked_moves() {
    let subject = species(&["Normal"]);
    let state = SheetState {
        chosen_moves: (1..=8).map(|index| format!("M{index}")).collect(),
        locked_egg_moves: vec!["E1".to_owned(), "E2".to_owned()],
        locked_tm_moves: vec!["T1".to_owned(), "e1".to_owned()],
        ..SheetState::default()
    };
    let moves = SheetRules::pick_moves(&state, &subject, |_| None);
    let names: Vec<&str> = moves
        .iter()
        .map(|move_data| move_data.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "M1", "M2", "M3", "M4", "M5", "M6", "M7", "M8", "E1", "E2", "T1"
        ]
    );
}

#[test]
fn move_details_come_from_the_catalog_and_unknown_moves_use_learnset_types() {
    let mut subject = species(&["Fire"]);
    subject
        .moves
        .push(pokemon_rpg_studio_core::models::LearnsetMove {
            name: "Homebrew".to_owned(),
            level: 1,
            types: Some(vec!["Ice".to_owned()]),
            ..Default::default()
        });
    let catalog = BTreeMap::from([("Ember".to_owned(), ember())]);
    let state = SheetState {
        chosen_moves: vec!["Ember".to_owned(), "Homebrew".to_owned()],
        ..SheetState::default()
    };
    let moves = SheetRules::pick_moves(&state, &subject, |name| catalog.get(name));
    assert_eq!(moves[0].roll.as_deref(), Some("2d6+8"));
    assert_eq!(moves[1].types, ["Ice"]);

    let updated = BTreeMap::from([(
        "Ember".to_owned(),
        MoveData {
            damage_base: 6,
            roll: Some("2d6+8".to_owned()),
            ..ember()
        },
    )]);
    let moves = SheetRules::pick_moves(&state, &subject, |name| updated.get(name));
    assert_eq!(moves[0].roll.as_deref(), Some("2d8+10"));
}

#[test]
fn damage_stat_and_class_formatting() {
    assert_eq!(
        SheetRules::damage_stat(&MoveData {
            move_class: Some("Physical".to_owned()),
            ..MoveData::default()
        }),
        Some("ATK")
    );
    assert_eq!(
        SheetRules::damage_stat(&MoveData {
            move_class: Some(" Special".to_owned()),
            ..MoveData::default()
        }),
        Some("SPATK")
    );
    assert_eq!(
        SheetRules::damage_stat(&MoveData {
            move_class: Some("Status".to_owned()),
            ..MoveData::default()
        }),
        None
    );
    assert_eq!(SheetRules::format_class(Some(" physical ")), "Phys");
    assert_eq!(SheetRules::format_class(Some("Special")), "Spec");
    assert_eq!(SheetRules::format_class(Some(" other ")), " other ");
}

#[test]
fn dice_expression_is_evaluated_safely() {
    let mut rng = StdRng::seed_from_u64(3);
    let result = Dice::roll_expression("2d6+1d8+4", &mut rng).unwrap();
    assert_eq!(result.rolls.len(), 2);
    assert_eq!(
        result.rolls.iter().map(|roll| roll.total()).sum::<i32>() + 4,
        result.final_value as i32
    );
    let mut rng = StdRng::seed_from_u64(3);
    assert_eq!(
        Dice::roll_expression("(1+2)*3-2", &mut rng)
            .unwrap()
            .final_value,
        7.0
    );
    assert!(Dice::roll_expression("alert(1)", &mut rng).is_err());
    assert_eq!(
        Dice::roll_expression("1/0", &mut rng)
            .unwrap_err()
            .to_string(),
        "Division by zero."
    );
    assert!(Dice::roll_expression("1001d6", &mut rng).is_err());
    assert!(Dice::roll_expression("1d0", &mut rng).is_err());
    assert!(Dice::roll_expression(" ", &mut rng).is_err());
}

#[test]
fn damage_adds_stats_once_and_critical_doubles_only_dice() {
    let mut rng = StdRng::seed_from_u64(5);
    let damage = Dice::roll_damage_with_stat("2d6+8", 15, Some("SPATK"), false, &mut rng).unwrap();
    assert_eq!(
        damage.total,
        damage.roll.rolls[0].total() as f64 + 8.0 + 15.0
    );
    assert!(damage.describe().contains("SP.ATK 15"));

    let mut rng = StdRng::seed_from_u64(9);
    let critical = Dice::roll_damage_with_stat("2d6+8", 10, Some("ATK"), true, &mut rng).unwrap();
    assert_eq!(critical.roll.rolls[0].dice, "4d6");
    assert_eq!(critical.roll.rolls[0].results.len(), 4);
    assert_eq!(
        critical.total,
        critical.roll.rolls[0].total() as f64 + 8.0 + 10.0
    );

    let stats = [StatBonus::new("ATK", 13), StatBonus::new("SPD", 18)];
    let mut rng = StdRng::seed_from_u64(4);
    let damage = Dice::roll_damage("2d6+8", &stats, false, &mut rng).unwrap();
    assert_eq!(damage.stat_total(), 31);
    assert_eq!(damage.total, damage.roll.final_value + 31.0);
    assert!(damage.describe().contains("+ ATK 13 + SPEED 18"));

    let mut rng = StdRng::seed_from_u64(4);
    let critical = Dice::roll_damage("2d6+8", &stats, true, &mut rng).unwrap();
    assert_eq!(critical.roll.rolls[0].dice, "4d6");
    assert_eq!(critical.total, critical.roll.final_value + 31.0);
}

#[test]
fn accuracy_twenty_is_a_critical_hit() {
    let seed = (0..1000)
        .find(|seed| {
            let mut rng = StdRng::seed_from_u64(*seed);
            Dice::roll(20, &mut rng) == 20
        })
        .expect("a critical seed");
    let mut rng = StdRng::seed_from_u64(seed);
    let attack =
        Dice::roll_attack_with_stat(Some("1d8+6"), Some(4), 12, Some("ATK"), &mut rng).unwrap();
    assert_eq!(attack.accuracy, 20);
    assert!(attack.critical);
    assert!(attack.meets_ac);
    let damage = attack.damage.unwrap();
    assert_eq!(damage.roll.rolls[0].dice, "2d8");
    assert_eq!(damage.total, damage.roll.final_value + 12.0);
}

#[test]
fn ac_modifiers_and_level_constraints() {
    assert_eq!(Dice::parse_ac(Some("4")), Some(4));
    assert_eq!(Dice::parse_ac(Some("AC 2")), Some(2));
    assert_eq!(Dice::parse_ac(Some("--")), None);
    assert_eq!(Dice::parse_ac(None), None);
    assert_eq!(Dice::with_modifier("2d6+1", 2), "2d6+1+2");
    assert_eq!(Dice::with_modifier("3d6", -1), "3d6-1");
    assert_eq!(Dice::with_modifier(" 2d6 ", 0), " 2d6 ");

    let mut state = SheetState {
        level: 19.0,
        advanced_abilities: vec!["A".to_owned()],
        high_abilities: vec!["H".to_owned()],
        ..SheetState::default()
    };
    SheetRules::apply_level_constraints(&mut state);
    assert!(state.advanced_abilities.is_empty());
    assert!(state.high_abilities.is_empty());
}

#[test]
fn encounter_rules_follow_the_table() {
    let mut rng = StdRng::seed_from_u64(11);
    assert_eq!(
        Dice::resolve_encounter_rule(0, &mut rng).label,
        "0 encounter"
    );
    assert_eq!(
        Dice::resolve_encounter_rule(3, &mut rng).label,
        "2 encounters"
    );
    for _ in 0..50 {
        let result = Dice::resolve_encounter_rule(8, &mut rng);
        let count: i32 = result.label.split(' ').next().unwrap().parse().unwrap();
        assert!((5..=8).contains(&count));
        assert!(
            Dice::resolve_encounter_rule(20, &mut rng)
                .label
                .starts_with("Outbreak")
        );
    }
}

#[test]
fn shiny_and_card_rolls_respect_reroll_windows() {
    let mut rng = StdRng::seed_from_u64(7);
    let rolls = Dice::roll_shiny_batch(200, 50, 40, &mut rng);
    assert_eq!(rolls.len(), 200);
    assert!(rolls.iter().all(|roll| *roll > 40 || *roll == 50));

    let settings = CardRollSettings {
        dexnav: 30,
        ..CardRollSettings::default()
    };
    let mut rng = StdRng::seed_from_u64(1);
    let normal = Dice::roll_cards(5, &settings, false, false, &mut rng);
    assert!(normal.platine_tier.is_empty());
    assert!(normal.shiny_tier.is_empty());
    assert_eq!(normal.base_tier.len(), 5);

    let mut rng = StdRng::seed_from_u64(1);
    let shiny = Dice::roll_cards(5, &settings, true, false, &mut rng);
    assert_eq!(shiny.platine_tier.len(), 5);
    assert_eq!(shiny.shiny_tier.len(), 5);
    assert_eq!(shiny.base_tier.len(), 5);
    assert!(shiny.base_tier.iter().all(|roll| *roll > 31 || *roll == 1));
}

#[test]
fn combat_stages_are_twenty_percent_and_clamped() {
    for (stat, stages, expected) in [
        (20, 1, 4),
        (20, 3, 12),
        (20, -2, -8),
        (13, 1, 3),
        (13, -1, -3),
        (12, 1, 2),
        (20, 9, 24),
        (20, -9, -24),
    ] {
        assert_eq!(SheetRules::combat_stage_bonus(stat, stages), expected);
    }
}

#[test]
fn injury_markers_thresholds_and_max_hp() {
    for (current, expected) in [
        (100, 0),
        (76, 0),
        (75, 1),
        (50, 2),
        (25, 3),
        (1, 3),
        (0, 4),
        (-25, 5),
    ] {
        assert_eq!(InjuryRules::damage_injuries(100, current), expected);
    }
    assert_eq!(InjuryRules::damage_injuries(69, 51), 1);
    assert_eq!(InjuryRules::damage_injuries(69, 52), 0);
    assert_eq!(InjuryRules::injury_threshold(100, 1), 75);
    assert_eq!(InjuryRules::injury_threshold(100, 4), 0);
    assert_eq!(InjuryRules::max_hp_with_injuries(100, 0), 100);
    assert_eq!(InjuryRules::max_hp_with_injuries(100, 1), 90);
    assert_eq!(InjuryRules::max_hp_with_injuries(68, 1), 61);
    assert_eq!(InjuryRules::max_hp_with_injuries(100, 10), 0);
    assert_eq!(InjuryRules::max_hp_with_injuries(100, 14), 0);
}

#[test]
fn massive_damage_and_healing_follow_the_injury_rules() {
    assert!(!InjuryRules::is_massive_damage(100, 50));
    assert!(InjuryRules::is_massive_damage(100, 51));
    assert!(InjuryRules::is_massive_damage(69, 35));
    assert!(!InjuryRules::is_massive_damage(69, 34));
    assert!(!InjuryRules::is_massive_damage(0, 10));

    let mut hp = InjuryRules::full_heal(100, 0);
    hp = InjuryRules::damage(hp, 30);
    assert_eq!((hp.current_hp, hp.injuries, hp.max_hp), (70, 1, 90));
    assert_eq!(hp.next_injury_at(), 50);
    hp = InjuryRules::damage(hp, 25);
    assert_eq!((hp.current_hp, hp.injuries, hp.max_hp), (45, 2, 80));
    hp = InjuryRules::damage(hp, 50);
    assert_eq!((hp.current_hp, hp.injuries, hp.max_hp), (-5, 4, 60));
    assert!(hp.is_fainted());
    hp = InjuryRules::heal(hp, 1000);
    assert_eq!((hp.current_hp, hp.injuries, hp.max_hp), (60, 4, 60));

    let hp = InjuryRules::damage(InjuryRules::full_heal(100, 0), 60);
    assert_eq!((hp.current_hp, hp.injuries, hp.max_hp), (40, 3, 70));
}

#[test]
fn passing_a_marker_after_healing_can_add_another_injury() {
    let mut hp = InjuryRules::damage(InjuryRules::full_heal(100, 0), 30);
    hp = InjuryRules::heal(hp, 10);
    assert_eq!((hp.current_hp, hp.injuries), (80, 1));
    hp = InjuryRules::damage(hp, 4);
    assert_eq!(hp.injuries, 1);
    hp = InjuryRules::damage(hp, 1);
    assert_eq!(hp.injuries, 2);

    let hp = InjuryRules::full_heal(100, 2);
    let hp = InjuryRules::heal(InjuryRules::damage(hp, 50), 500);
    assert_eq!((hp.current_hp, hp.injuries, hp.max_hp), (60, 4, 60));
    let hp = InjuryRules::with_injuries(hp, hp.injuries - 1);
    assert_eq!((hp.current_hp, hp.injuries, hp.max_hp), (60, 3, 70));
}

#[test]
fn play_state_handles_legacy_injuries_and_rest() {
    let mut play = SheetPlayState {
        max_hp_modifier: 10,
        current_hp: Some(30),
        injuries: 1,
        ..SheetPlayState::default()
    };
    let hp = play.hp_status(50);
    assert_eq!((hp.base_max_hp, hp.injuries, hp.max_hp), (60, 3, 42));
    assert_eq!(hp.current_hp, 30);
    play.injuries_include_damage = true;
    assert_eq!(play.hp_status(50).injuries, 1);

    play.stat_modifiers.insert("ATK".to_owned(), 2);
    play.combat_stages.insert("ATK".to_owned(), 2);
    play.disabled_moves.push("Thunderbolt".to_owned());
    play.skill_modifiers.insert("Athl".to_owned(), -1);
    play.notes.insert("moves".to_owned(), "Disabled".to_owned());
    assert!(play.is_move_disabled("thunderbolt"));
    assert_eq!(play.skill_modifier("Athl"), -1);
    assert_eq!(play.note("moves"), "Disabled");
    play.reset();
    assert_eq!(play.current_hp, None);
    assert_eq!(play.injuries, 1);
    assert!(play.stat_modifiers.is_empty());
    assert!(play.combat_stages.is_empty());
    assert!(play.disabled_moves.is_empty());
    assert!(play.skill_modifiers.is_empty());
    assert_eq!(play.note("moves"), "Disabled");
    assert_eq!(SheetPlayState::default().hp_status(30).current_hp, 30);
    assert_eq!(
        SheetPlayState {
            max_hp_modifier: -99,
            ..SheetPlayState::default()
        }
        .effective_max_hp(50),
        1
    );
}

#[test]
fn injury_steps_use_sheet_max_not_temporary_max() {
    let play = SheetPlayState {
        max_hp_modifier: -40,
        ..SheetPlayState::default()
    };
    let mut hp = play.hp_status(100);
    assert_eq!(
        (hp.base_max_hp, hp.current_hp, hp.injuries, hp.real_max_hp),
        (60, 60, 0, 100)
    );
    assert_eq!(hp.next_injury_at(), 35);
    hp = InjuryRules::damage(hp, 24);
    assert_eq!(hp.injuries, 0);
    hp = InjuryRules::damage(hp, 1);
    assert_eq!(hp.injuries, 1);
}

#[test]
fn new_sheet_and_level_up_move_helpers() {
    let mut subject = species(&["Fire"]);
    subject.moves = vec![
        pokemon_rpg_studio_core::models::LearnsetMove {
            name: "Later".to_owned(),
            level: 10,
            ..Default::default()
        },
        pokemon_rpg_studio_core::models::LearnsetMove {
            name: "Early".to_owned(),
            level: 1,
            ..Default::default()
        },
    ];
    let state = SheetRules::new_sheet(&subject);
    assert_eq!(state.chosen_pokemon, "testmon");
    assert_eq!(state.level, 1.0);
    assert_eq!(state.remaining_rolls, 3);
    assert_eq!(state.gender, "");
    let moves = SheetRules::available_level_up_moves(&subject, 5.0);
    assert_eq!(moves.len(), 1);
    assert_eq!(moves[0].name, "Early");
    assert!(SheetRules::available_level_up_moves(&subject, 0.0).is_empty());
    assert_eq!(Stat::ALL.len(), 6);
}
