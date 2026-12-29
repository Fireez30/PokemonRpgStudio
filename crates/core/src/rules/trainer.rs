//! Derived trainer statistics computed from skills and combat stats.
//!
//! The formulas come from the Pokémon Tabletop United core rulebook
//! ("Step 6: Find Derived Stats") and match the reference card printed on the
//! group's trainer sheet. Every capability can be overridden on the record
//! itself; the `effective_*` helpers return the override when present and the
//! computed value otherwise.

use crate::models::TrainerRecord;
use crate::rules::injury::{HpStatus, InjuryRules};

/// The result of applying damage, healing, or a manual injury change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrainerHpTransition {
    pub before: HpStatus,
    pub after: HpStatus,
    pub massive_damage: bool,
}

/// Derived-stat rules for trainer sheets.
pub struct TrainerRules;

impl TrainerRules {
    /// Evasion gained from combat stats is capped at +6.
    pub const MAX_EVASION_FROM_STATS: i32 = 6;
    /// Base Action Points for a starting trainer.
    pub const BASE_ACTION_POINTS: i32 = 5;
    /// Base Power before skill bonuses.
    pub const BASE_POWER: i32 = 4;
    /// Base Throwing Range before the Athletics rank is added.
    pub const BASE_THROWING_RANGE: i32 = 4;
    /// Base Overland speed before the skill bonus.
    pub const BASE_OVERLAND: f64 = 3.0;

    /// The rank at which a skill counts as Novice or better.
    pub const NOVICE_RANK: i32 = 3;
    /// The rank at which a skill counts as Adept or better.
    pub const ADEPT_RANK: i32 = 4;
    /// The rank at which a skill counts as Master or better.
    pub const MASTER_RANK: i32 = 6;

    /// Overland movement speed: `3 + [(Athletics + Acrobatics) / 2]`.
    pub fn computed_overland(record: &TrainerRecord) -> f64 {
        let athletics = f64::from(record.skill_rank("Athletics"));
        let acrobatics = f64::from(record.skill_rank("Acrobatics"));
        Self::BASE_OVERLAND + (athletics + acrobatics) / 2.0
    }

    /// Swimming speed: half of Overland.
    pub fn computed_swim(record: &TrainerRecord) -> f64 {
        Self::computed_overland(record) / 2.0
    }

    /// Power: starts at 4, +1 if Athletics is at least Novice, +1 if Combat is
    /// at least Adept.
    pub fn computed_power(record: &TrainerRecord) -> i32 {
        let mut power = Self::BASE_POWER;
        if record.skill_rank("Athletics") >= Self::NOVICE_RANK {
            power += 1;
        }
        if record.skill_rank("Combat") >= Self::ADEPT_RANK {
            power += 1;
        }
        power
    }

    /// Throwing Range: `4 + Athletics rank`.
    pub fn computed_throwing_range(record: &TrainerRecord) -> i32 {
        Self::BASE_THROWING_RANGE + record.skill_rank("Athletics")
    }

    /// High Jump: starts at 0, +1 if Acrobatics is at least Adept, +1 more if
    /// it is at least Master.
    pub fn computed_jump_high(record: &TrainerRecord) -> f64 {
        let acrobatics = record.skill_rank("Acrobatics");
        let mut jump = 0.0;
        if acrobatics >= Self::ADEPT_RANK {
            jump += 1.0;
        }
        if acrobatics >= Self::MASTER_RANK {
            jump += 1.0;
        }
        jump
    }

    /// Long Jump: half the Acrobatics rank.
    pub fn computed_jump_long(record: &TrainerRecord) -> f64 {
        f64::from(record.skill_rank("Acrobatics")) / 2.0
    }

    /// Trainer Hit Points: `Level x 2 + (HP x 3) + 10`.
    pub fn computed_trainer_hp(record: &TrainerRecord) -> i32 {
        let level = if record.level.is_finite() {
            record.level
        } else {
            1.0
        };
        (level * 2.0 + f64::from(record.stat_max("HP") * 3) + 10.0).round() as i32
    }

    /// Current trainer HP and injuries, using the same damage markers as the
    /// Pokémon sheets. Legacy files store manual injuries separately; once a
    /// play action is applied, the stored total includes damage markers.
    pub fn hp_status(record: &TrainerRecord) -> HpStatus {
        let base_max = Self::computed_trainer_hp(record).max(0);
        let current = record.current_trainer_hp.unwrap_or(base_max);
        let injuries = if record.injuries_include_damage {
            record.injuries
        } else {
            record
                .injuries
                .wrapping_add(InjuryRules::markers_passed(base_max, base_max, current))
        };
        InjuryRules::create(base_max, current, injuries)
    }

    fn apply_hp_status(record: &mut TrainerRecord, after: HpStatus) {
        record.current_trainer_hp =
            (after.current_hp < after.base_max_hp).then_some(after.current_hp);
        record.injuries = after.injuries;
        record.injuries_include_damage = true;
    }

    /// Apply damage and any resulting massive-damage/marker injuries.
    pub fn damage_trainer(record: &mut TrainerRecord, amount: i32) -> TrainerHpTransition {
        let before = Self::hp_status(record);
        let amount = amount.max(0);
        let massive_damage = InjuryRules::is_massive_damage(before.base_max_hp, amount);
        let after = InjuryRules::damage(before, amount);
        Self::apply_hp_status(record, after);
        TrainerHpTransition {
            before,
            after,
            massive_damage,
        }
    }

    /// Heal trainer HP without removing injuries.
    pub fn heal_trainer(record: &mut TrainerRecord, amount: i32) -> TrainerHpTransition {
        let before = Self::hp_status(record);
        let after = InjuryRules::heal(before, amount.max(0));
        Self::apply_hp_status(record, after);
        TrainerHpTransition {
            before,
            after,
            massive_damage: false,
        }
    }

    /// Add an injury from another source.
    pub fn add_trainer_injury(record: &mut TrainerRecord) -> TrainerHpTransition {
        let before = Self::hp_status(record);
        let after = InjuryRules::with_injuries(before, before.injuries.saturating_add(1));
        Self::apply_hp_status(record, after);
        TrainerHpTransition {
            before,
            after,
            massive_damage: false,
        }
    }

    /// Remove one injury, returning an unchanged transition when at zero.
    pub fn remove_trainer_injury(record: &mut TrainerRecord) -> TrainerHpTransition {
        let before = Self::hp_status(record);
        if before.injuries <= 0 {
            return TrainerHpTransition {
                before,
                after: before,
                massive_damage: false,
            };
        }
        let after = InjuryRules::with_injuries(before, before.injuries - 1);
        Self::apply_hp_status(record, after);
        TrainerHpTransition {
            before,
            after,
            massive_damage: false,
        }
    }

    /// Restore HP to the injury-reduced maximum and AP to max. Injuries,
    /// stat bonuses, current-stat overrides, and notes are deliberately kept.
    pub fn rest_trainer(record: &mut TrainerRecord) -> HpStatus {
        let before = Self::hp_status(record);
        let after = InjuryRules::create(before.base_max_hp, before.max_hp, before.injuries);
        Self::apply_hp_status(record, after);
        record.ap_current = None;
        after
    }

    /// Action Points: 5, plus 1 more for every 5 full trainer levels.
    pub fn computed_action_points(record: &TrainerRecord) -> i32 {
        let level = if record.level.is_finite() {
            record.level
        } else {
            1.0
        };
        Self::BASE_ACTION_POINTS + (level / 5.0).floor() as i32
    }

    /// Evasion from a combat stat: one per 5 points, capped at +6.
    pub fn evasion_from_stat(stat_value: i32) -> i32 {
        (stat_value / 5).clamp(0, Self::MAX_EVASION_FROM_STATS)
    }

    /// Physical Evasion from Defense.
    pub fn computed_phy_evade(record: &TrainerRecord) -> i32 {
        Self::evasion_from_stat(record.stat_max("Def"))
    }

    /// Special Evasion from Special Defense.
    pub fn computed_spec_evade(record: &TrainerRecord) -> i32 {
        Self::evasion_from_stat(record.stat_max("SpDef"))
    }

    /// Speed Evasion from Speed.
    pub fn computed_spd_evade(record: &TrainerRecord) -> i32 {
        Self::evasion_from_stat(record.stat_max("Speed"))
    }

    /// Overland speed, honoring a manual override.
    pub fn effective_overland(record: &TrainerRecord) -> f64 {
        record
            .overland
            .unwrap_or_else(|| Self::computed_overland(record))
    }

    /// Swimming speed, honoring a manual override.
    pub fn effective_swim(record: &TrainerRecord) -> f64 {
        record.swim.unwrap_or_else(|| Self::computed_swim(record))
    }

    /// Power, honoring a manual override.
    pub fn effective_power(record: &TrainerRecord) -> i32 {
        record.power.unwrap_or_else(|| Self::computed_power(record))
    }

    /// Throwing Range, honoring a manual override.
    pub fn effective_throwing_range(record: &TrainerRecord) -> i32 {
        record
            .throwing_range
            .unwrap_or_else(|| Self::computed_throwing_range(record))
    }

    /// High Jump, honoring a manual override.
    pub fn effective_jump_high(record: &TrainerRecord) -> f64 {
        record
            .jump_high
            .unwrap_or_else(|| Self::computed_jump_high(record))
    }

    /// Long Jump, honoring a manual override.
    pub fn effective_jump_long(record: &TrainerRecord) -> f64 {
        record
            .jump_long
            .unwrap_or_else(|| Self::computed_jump_long(record))
    }

    /// Physical Evasion, honoring a manual override.
    pub fn effective_phy_evade(record: &TrainerRecord) -> i32 {
        record
            .phy_evade
            .unwrap_or_else(|| Self::computed_phy_evade(record))
    }

    /// Special Evasion, honoring a manual override.
    pub fn effective_spec_evade(record: &TrainerRecord) -> i32 {
        record
            .spec_evade
            .unwrap_or_else(|| Self::computed_spec_evade(record))
    }

    /// Speed Evasion, honoring a manual override.
    pub fn effective_spd_evade(record: &TrainerRecord) -> i32 {
        record
            .spd_evade
            .unwrap_or_else(|| Self::computed_spd_evade(record))
    }

    /// Base trainer Hit Points before the injury reduction. Use
    /// [`TrainerRules::hp_status`] for the current and injury-adjusted values.
    pub fn effective_trainer_hp(record: &TrainerRecord) -> i32 {
        Self::computed_trainer_hp(record)
    }

    /// Action Points maximum, honoring a manual override on `ap_max` when it
    /// differs from the computed default. The record's `ap_max` is authoritative
    /// once the user has edited it; this returns the computed value as a hint.
    pub fn computed_ap_hint(record: &TrainerRecord) -> i32 {
        Self::computed_action_points(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{SkillValue, TrainerStat};

    fn record_with_skills(athletics: i32, acrobatics: i32, combat: i32) -> TrainerRecord {
        let mut record = TrainerRecord::default();
        record
            .skills_current
            .insert("Athletics".to_owned(), SkillValue::new(athletics, 0));
        record
            .skills_current
            .insert("Acrobatics".to_owned(), SkillValue::new(acrobatics, 0));
        record
            .skills_current
            .insert("Combat".to_owned(), SkillValue::new(combat, 0));
        record
    }

    #[test]
    fn overland_and_swim_follow_the_formula() {
        // Athletics 3 (Novice), Acrobatics 4 (Adept): 3 + (3+4)/2 = 6.5
        let record = record_with_skills(3, 4, 2);
        assert!((TrainerRules::computed_overland(&record) - 6.5).abs() < f64::EPSILON);
        assert!((TrainerRules::computed_swim(&record) - 3.25).abs() < f64::EPSILON);
    }

    #[test]
    fn power_gains_skill_bonuses() {
        let base = record_with_skills(2, 2, 2);
        assert_eq!(TrainerRules::computed_power(&base), 4);
        let athletic = record_with_skills(3, 2, 2);
        assert_eq!(TrainerRules::computed_power(&athletic), 5);
        let combat = record_with_skills(3, 2, 4);
        assert_eq!(TrainerRules::computed_power(&combat), 6);
    }

    #[test]
    fn throwing_range_scales_with_athletics() {
        let record = record_with_skills(3, 2, 2);
        assert_eq!(TrainerRules::computed_throwing_range(&record), 7);
    }

    #[test]
    fn jump_scales_with_acrobatics() {
        let low = record_with_skills(2, 2, 2);
        assert_eq!(TrainerRules::computed_jump_high(&low), 0.0);
        assert_eq!(TrainerRules::computed_jump_long(&low), 1.0);
        let adept = record_with_skills(2, 4, 2);
        assert_eq!(TrainerRules::computed_jump_high(&adept), 1.0);
        assert_eq!(TrainerRules::computed_jump_long(&adept), 2.0);
        let master = record_with_skills(2, 6, 2);
        assert_eq!(TrainerRules::computed_jump_high(&master), 2.0);
    }

    #[test]
    fn trainer_hp_uses_level_and_hp_stat() {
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
        // 1*2 + 15*3 + 10 = 57 (matches the rulebook's level-1 example)
        assert_eq!(TrainerRules::computed_trainer_hp(&record), 57);
    }

    #[test]
    fn stat_bonus_changes_effective_max_and_derived_values() {
        let mut record = TrainerRecord {
            level: 1.0,
            ..TrainerRecord::default()
        };
        record.stats.insert(
            "HP".to_owned(),
            TrainerStat {
                max: 15,
                current: None,
                bonus: 2,
                note: String::new(),
            },
        );
        record.stats.insert(
            "Def".to_owned(),
            TrainerStat {
                max: 9,
                current: None,
                bonus: 1,
                note: String::new(),
            },
        );

        assert_eq!(record.stat("HP").effective_max(), 17);
        assert_eq!(record.stat("HP").current_or_max(), 17);
        assert_eq!(TrainerRules::computed_trainer_hp(&record), 63);
        assert_eq!(TrainerRules::computed_phy_evade(&record), 2);

        record.stats.get_mut("HP").unwrap().bonus = 0;
        assert_eq!(record.stat("HP").effective_max(), 15);
        assert_eq!(TrainerRules::computed_trainer_hp(&record), 57);
    }

    #[test]
    fn trainer_hp_damage_heal_rest_and_injuries_share_one_state() {
        let mut record = TrainerRecord {
            level: 1.0,
            ap_current: Some(1),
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
        record.stats.insert(
            "Def".to_owned(),
            TrainerStat {
                max: 9,
                current: Some(7),
                bonus: 2,
                note: "keep me".to_owned(),
            },
        );

        let initial = TrainerRules::hp_status(&record);
        assert_eq!(
            (initial.current_hp, initial.max_hp, initial.injuries),
            (57, 57, 0)
        );

        let damaged = TrainerRules::damage_trainer(&mut record, 30);
        assert!(damaged.massive_damage);
        assert_eq!(
            (
                damaged.after.current_hp,
                damaged.after.max_hp,
                damaged.after.injuries
            ),
            (27, 39, 3)
        );
        assert_eq!(record.current_trainer_hp, Some(27));
        assert!(record.injuries_include_damage);

        let healed = TrainerRules::heal_trainer(&mut record, 5);
        assert_eq!(healed.after.current_hp, 32);
        assert_eq!(healed.after.injuries, 3);

        let rested = TrainerRules::rest_trainer(&mut record);
        assert_eq!(
            (rested.current_hp, rested.max_hp, rested.injuries),
            (39, 39, 3)
        );
        assert_eq!(record.ap_current, None);
        assert_eq!(record.stat("Def").bonus, 2);
        assert_eq!(record.stat("Def").current, Some(7));
        assert_eq!(record.stat("Def").note, "keep me");

        let added = TrainerRules::add_trainer_injury(&mut record);
        assert_eq!((added.after.current_hp, added.after.max_hp), (34, 34));
        assert_eq!(added.after.injuries, 4);

        let removed = TrainerRules::remove_trainer_injury(&mut record);
        assert_eq!(removed.after.injuries, 3);
        assert_eq!(removed.after.max_hp, 39);
        assert_eq!(removed.after.current_hp, 34);
    }

    #[test]
    fn action_points_grow_every_five_levels() {
        let mut record = TrainerRecord {
            level: 1.0,
            ..TrainerRecord::default()
        };
        assert_eq!(TrainerRules::computed_action_points(&record), 5);
        record.level = 10.0;
        assert_eq!(TrainerRules::computed_action_points(&record), 7);
    }

    #[test]
    fn evasion_is_capped_at_six() {
        assert_eq!(TrainerRules::evasion_from_stat(0), 0);
        assert_eq!(TrainerRules::evasion_from_stat(9), 1);
        assert_eq!(TrainerRules::evasion_from_stat(10), 2);
        assert_eq!(TrainerRules::evasion_from_stat(30), 6);
        assert_eq!(TrainerRules::evasion_from_stat(100), 6);
    }

    #[test]
    fn overrides_win_over_computed_values() {
        let mut record = record_with_skills(3, 4, 2);
        assert!((TrainerRules::effective_overland(&record) - 6.5).abs() < f64::EPSILON);
        record.overland = Some(9.0);
        assert_eq!(TrainerRules::effective_overland(&record), 9.0);
        record.phy_evade = Some(3);
        assert_eq!(TrainerRules::effective_phy_evade(&record), 3);
    }
}
