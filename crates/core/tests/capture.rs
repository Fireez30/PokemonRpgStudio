use pokemon_rpg_studio_core::rules::capture::{
    CAPTURE_AC, CaptureError, CaptureEvolution, CaptureOutcome, CaptureRateInput, CaptureRollInput,
    CaptureVariant, resolve_capture_attempt, roll_capture_attempt,
};
use rand::{SeedableRng, rngs::StdRng};

fn input(level: i32, current_hp: i32, max_hp: i32) -> CaptureRateInput {
    CaptureRateInput {
        pokemon_level: level,
        current_hp,
        max_hp,
        ..CaptureRateInput::default()
    }
}

fn pikachu() -> CaptureRateInput {
    CaptureRateInput {
        volatile_conditions: 1,
        ..input(10, 70, 100)
    }
}

fn caterpie() -> CaptureRateInput {
    CaptureRateInput {
        evolution: CaptureEvolution::TwoOrMore,
        variant: CaptureVariant::Shiny,
        injuries: 1,
        ..input(30, 40, 100)
    }
}

fn hydreigon() -> CaptureRateInput {
    CaptureRateInput {
        evolution: CaptureEvolution::Final,
        persistent_conditions: 2,
        injuries: 1,
        ..input(80, 1, 100)
    }
}

#[test]
fn published_capture_rate_examples_match_page_214() {
    let pikachu = pikachu().capture_rate().expect("Pikachu rate");
    assert_eq!(pikachu.total, 70);
    assert_eq!(pikachu.level_modifier, -20);
    assert_eq!(pikachu.health_modifier, -15);
    assert_eq!(pikachu.evolution_modifier, 0);
    assert_eq!(pikachu.volatile_modifier, 5);
    assert!(pikachu.formula().ends_with("= 70"));

    let caterpie = caterpie().capture_rate().expect("Caterpie rate");
    assert_eq!(caterpie.total, 45);
    assert_eq!(caterpie.level_modifier, -60);
    assert_eq!(caterpie.health_modifier, 0);
    assert_eq!(caterpie.evolution_modifier, 10);
    assert_eq!(caterpie.shiny_modifier, -10);
    assert_eq!(caterpie.injury_modifier, 5);

    let hydreigon = hydreigon().capture_rate().expect("Hydreigon rate");
    assert_eq!(hydreigon.total, -15);
    assert_eq!(hydreigon.level_modifier, -160);
    assert_eq!(hydreigon.health_modifier, 30);
    assert_eq!(hydreigon.evolution_modifier, -10);
    assert_eq!(hydreigon.persistent_modifier, 20);
    assert_eq!(hydreigon.injury_modifier, 5);
}

#[test]
fn hp_thresholds_are_inclusive_and_exactly_one_hp_overrides() {
    for (current_hp, expected) in [
        (151, -30),
        (150, -15),
        (101, -15),
        (100, 0),
        (51, 0),
        (50, 15),
        (2, 15),
        (1, 30),
    ] {
        let rate = input(1, current_hp, 200).capture_rate().expect("valid HP");
        assert_eq!(
            rate.health_modifier, expected,
            "current HP {current_hp}/200"
        );
    }
}

#[test]
fn fainted_and_invalid_inputs_are_rejected() {
    assert_eq!(input(1, 0, 100).capture_rate(), Err(CaptureError::Fainted));
    assert_eq!(input(1, -1, 100).capture_rate(), Err(CaptureError::Fainted));
    assert_eq!(
        input(1, 1, 0).capture_rate(),
        Err(CaptureError::InvalidMaxHp)
    );
    assert_eq!(
        input(1, 101, 100).capture_rate(),
        Err(CaptureError::CurrentHpAboveMax)
    );
    assert_eq!(
        input(-1, 100, 100).capture_rate(),
        Err(CaptureError::NegativeInput)
    );

    let mut negative_conditions = input(1, 100, 100);
    negative_conditions.persistent_conditions = -1;
    assert_eq!(
        negative_conditions.capture_rate(),
        Err(CaptureError::NegativeInput)
    );
}

#[test]
fn evolution_rarity_conditions_injuries_and_custom_modifiers_stack() {
    let rate = CaptureRateInput {
        evolution: CaptureEvolution::TwoOrMore,
        variant: CaptureVariant::Shiny,
        legendary: true,
        persistent_conditions: 2,
        volatile_conditions: 3,
        injuries: 2,
        stuck: true,
        slow: true,
        custom_modifier: -5,
        ..input(1, 50, 100)
    }
    .capture_rate()
    .expect("stacked rate");

    assert_eq!(rate.health_modifier, 0);
    assert_eq!(rate.evolution_modifier, 10);
    assert_eq!(rate.shiny_modifier, -10);
    assert_eq!(rate.legendary_modifier, -30);
    assert_eq!(rate.persistent_modifier, 20);
    assert_eq!(rate.volatile_modifier, 15);
    assert_eq!(rate.injury_modifier, 10);
    assert_eq!(rate.stuck_modifier, 10);
    assert_eq!(rate.slow_modifier, 5);
    assert_eq!(rate.custom_modifier, -5);
    assert_eq!(rate.total, 123);
}

#[test]
fn platine_replaces_shiny_and_stacks_with_legendary() {
    let base = input(10, 100, 100);
    assert_eq!(base.capture_rate().expect("normal rate").total, 50);

    let shiny = CaptureRateInput {
        variant: CaptureVariant::Shiny,
        ..base.clone()
    }
    .capture_rate()
    .expect("shiny rate");
    assert_eq!(shiny.shiny_modifier, -10);
    assert_eq!(shiny.platine_modifier, 0);
    assert_eq!(shiny.total, 40);

    let mut platine = CaptureRateInput {
        variant: CaptureVariant::Platine,
        ..base
    };
    let rate = platine.capture_rate().expect("platine rate");
    assert_eq!(rate.shiny_modifier, 0);
    assert_eq!(rate.platine_modifier, -20);
    assert_eq!(rate.total, 30);

    platine.legendary = true;
    let legendary = platine.capture_rate().expect("platine legendary rate");
    assert_eq!(legendary.platine_modifier, -20);
    assert_eq!(legendary.legendary_modifier, -30);
    assert_eq!(legendary.total, 0);
    assert!(legendary.formula().contains("platine"));
    assert!(legendary.formula().contains("legendary"));
    assert!(!legendary.formula().contains("shiny"));
}

#[test]
fn accuracy_miss_lands_harmlessly_without_a_capture_roll() {
    let throw = CaptureRollInput::default();
    let attempt =
        resolve_capture_attempt(&input(10, 100, 100), &throw, 5, None).expect("missed attempt");

    assert!(!attempt.accuracy_hit);
    assert_eq!(attempt.outcome, CaptureOutcome::Missed);
    assert_eq!(attempt.capture_roll, None);
    assert_eq!(attempt.modified_capture_roll, None);
    assert_eq!(attempt.natural_20_modifier, 0);
    assert_eq!(attempt.throw_range, 6);
}

#[test]
fn capture_roll_subtracts_trainer_equipment_and_natural_20() {
    let throw = CaptureRollInput {
        trainer_level: 10,
        athletics_rank: 2,
        equipment_feature_modifier: 5,
    };
    let attempt = resolve_capture_attempt(&input(10, 100, 100), &throw, 20, Some(50))
        .expect("natural 20 attempt");

    assert!(attempt.accuracy_hit);
    assert_eq!(attempt.natural_20_modifier, -10);
    assert_eq!(attempt.modified_capture_roll, Some(25));
    assert_eq!(attempt.outcome, CaptureOutcome::Captured);
    let formula = attempt.capture_roll_formula().expect("roll formula");
    assert!(formula.contains("trainer level"));
    assert!(formula.contains("equipment/features"));
    assert!(formula.contains("natural 20"));
    assert!(formula.ends_with("= 25"));

    let normal = resolve_capture_attempt(&input(10, 100, 100), &throw, 19, Some(50))
        .expect("normal accuracy");
    assert_eq!(normal.natural_20_modifier, 0);
    assert_eq!(normal.modified_capture_roll, Some(35));
}

#[test]
fn roll_under_or_equal_captures_and_natural_100_always_captures() {
    let throw = CaptureRollInput {
        trainer_level: 0,
        athletics_rank: 0,
        equipment_feature_modifier: 0,
    };
    let rate = input(10, 100, 100);
    let equal = resolve_capture_attempt(&rate, &throw, CAPTURE_AC, Some(50)).expect("equal roll");
    assert_eq!(equal.modified_capture_roll, Some(50));
    assert_eq!(equal.rate.total, 50);
    assert_eq!(equal.outcome, CaptureOutcome::Captured);

    let above = resolve_capture_attempt(&rate, &throw, CAPTURE_AC, Some(51)).expect("above roll");
    assert_eq!(above.outcome, CaptureOutcome::Failed);

    let low_rate = hydreigon();
    assert_eq!(low_rate.capture_rate().expect("low rate").total, -15);
    let natural_100 =
        resolve_capture_attempt(&low_rate, &throw, 10, Some(100)).expect("natural 100");
    assert_eq!(natural_100.modified_capture_roll, Some(100));
    assert_eq!(natural_100.outcome, CaptureOutcome::Captured);

    let natural_1 = resolve_capture_attempt(&low_rate, &throw, 10, Some(1))
        .expect("natural 1 is not an automatic capture");
    assert_eq!(natural_1.outcome, CaptureOutcome::Failed);
}

#[test]
fn high_level_trainer_can_capture_with_a_negative_rate() {
    let throw = CaptureRollInput {
        trainer_level: 80,
        athletics_rank: 2,
        equipment_feature_modifier: 0,
    };
    let attempt =
        resolve_capture_attempt(&hydreigon(), &throw, 10, Some(50)).expect("high-level attempt");
    assert_eq!(attempt.rate.total, -15);
    assert_eq!(attempt.modified_capture_roll, Some(-30));
    assert_eq!(attempt.outcome, CaptureOutcome::Captured);
}

#[test]
fn invalid_dice_and_throw_inputs_are_rejected() {
    let rate = input(10, 100, 100);
    let throw = CaptureRollInput::default();
    assert!(matches!(
        resolve_capture_attempt(&rate, &throw, 0, None),
        Err(CaptureError::InvalidRoll { sides: 20, .. })
    ));
    assert_eq!(
        resolve_capture_attempt(&rate, &throw, CAPTURE_AC, None),
        Err(CaptureError::MissingCaptureRoll)
    );
    assert!(matches!(
        resolve_capture_attempt(&rate, &throw, 10, Some(101)),
        Err(CaptureError::InvalidRoll { sides: 100, .. })
    ));

    let invalid_throw = CaptureRollInput {
        trainer_level: -1,
        ..throw
    };
    assert_eq!(
        resolve_capture_attempt(&rate, &invalid_throw, 10, Some(50)),
        Err(CaptureError::NegativeInput)
    );
}

#[test]
fn seeded_attempts_are_consistent_and_cover_hit_and_miss_branches() {
    let rate = input(10, 100, 100);
    let throw = CaptureRollInput::default();
    let mut saw_hit = false;
    let mut saw_miss = false;

    for seed in 0..32 {
        let mut rng = StdRng::seed_from_u64(seed);
        let attempt = roll_capture_attempt(&rate, &throw, &mut rng).expect("seeded attempt");
        assert!((1..=20).contains(&attempt.accuracy_roll));
        if attempt.accuracy_hit {
            saw_hit = true;
            let raw = attempt.capture_roll.expect("hit capture roll");
            assert!((1..=100).contains(&raw));
            assert!(attempt.modified_capture_roll.is_some());
            if raw == 100 {
                assert_eq!(attempt.outcome, CaptureOutcome::Captured);
            }
        } else {
            saw_miss = true;
            assert_eq!(attempt.outcome, CaptureOutcome::Missed);
            assert_eq!(attempt.capture_roll, None);
        }
    }
    assert!(
        saw_hit && saw_miss,
        "seeded sequence should cover both branches"
    );
}
