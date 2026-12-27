//! Injury and hit-point rules.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HpStatus {
    /// Max HP without injuries, including temporary modifiers.
    pub base_max_hp: i32,
    /// Current HP; this can be negative.
    pub current_hp: i32,
    pub injuries: i32,
    /// Max HP reduced by one tenth per injury.
    pub max_hp: i32,
    /// Theoretical sheet max HP on which the 25% markers are based.
    pub real_max_hp: i32,
}

impl HpStatus {
    pub const fn new(
        base_max_hp: i32,
        current_hp: i32,
        injuries: i32,
        max_hp: i32,
        real_max_hp: i32,
    ) -> Self {
        Self {
            base_max_hp,
            current_hp,
            injuries,
            max_hp,
            real_max_hp,
        }
    }

    pub fn injury_reduction(&self) -> i32 {
        self.base_max_hp.wrapping_sub(self.max_hp)
    }

    pub fn is_fainted(&self) -> bool {
        self.current_hp <= 0
    }

    pub fn next_injury_at(&self) -> i32 {
        InjuryRules::injury_threshold_with_real(
            self.base_max_hp,
            InjuryRules::markers_passed(self.base_max_hp, self.real_max_hp, self.current_hp)
                .wrapping_add(1),
            self.real_max_hp,
        )
    }
}

pub struct InjuryRules;

impl InjuryRules {
    pub const MAX_INJURIES: i32 = 10;
    pub const INJURIES_PER_MAX_HP: i64 = 4;

    /// Markers at or below current HP, counted from base max HP in quarters of
    /// the theoretical real max HP.
    pub fn markers_passed(base_max_hp: i32, real_max_hp: i32, current_hp: i32) -> i32 {
        if real_max_hp <= 0 {
            return 0;
        }
        let lost = (base_max_hp as i64).wrapping_sub(current_hp as i64);
        if lost <= 0 {
            return 0;
        }
        (lost.wrapping_mul(Self::INJURIES_PER_MAX_HP) / real_max_hp as i64) as i32
    }

    pub fn damage_injuries(max_hp: i32, current_hp: i32) -> i32 {
        Self::markers_passed(max_hp, max_hp, current_hp)
    }

    /// HP value of an injury marker when real max and base max are equal.
    pub fn injury_threshold(max_hp: i32, injury: i32) -> i32 {
        Self::injury_threshold_with_real(max_hp, injury, max_hp)
    }

    pub fn injury_threshold_with_real(base_max_hp: i32, injury: i32, real_max_hp: i32) -> i32 {
        (base_max_hp as f64 - injury.wrapping_mul(real_max_hp) as f64 / 4.0).floor() as i32
    }

    pub fn is_massive_damage(base_max_hp: i32, amount: i32) -> bool {
        base_max_hp > 0 && (amount as i64).wrapping_mul(2) > base_max_hp as i64
    }

    /// Direct calls retain the C# behavior for negative injuries; `create`
    /// clamps injuries to zero before calling this function.
    pub fn max_hp_with_injuries(base_max_hp: i32, injuries: i32) -> i32 {
        let remaining = Self::MAX_INJURIES.wrapping_sub(injuries.min(Self::MAX_INJURIES));
        ((base_max_hp.wrapping_mul(remaining) as f64 / Self::MAX_INJURIES as f64).floor() as i32)
            .max(0)
    }

    pub fn create(base_max_hp: i32, current_hp: i32, injuries: i32) -> HpStatus {
        Self::create_internal(base_max_hp, current_hp, injuries, base_max_hp)
    }

    pub fn create_with_real(
        base_max_hp: i32,
        current_hp: i32,
        injuries: i32,
        real_max_hp: i32,
    ) -> HpStatus {
        Self::create_internal(base_max_hp, current_hp, injuries, real_max_hp)
    }

    pub fn create_with_optional_real(
        base_max_hp: i32,
        current_hp: i32,
        injuries: i32,
        real_max_hp: Option<i32>,
    ) -> HpStatus {
        Self::create_internal(
            base_max_hp,
            current_hp,
            injuries,
            real_max_hp.unwrap_or(base_max_hp),
        )
    }

    fn create_internal(
        base_max_hp: i32,
        current_hp: i32,
        injuries: i32,
        real_max_hp: i32,
    ) -> HpStatus {
        let injuries = injuries.max(0);
        let max_hp = Self::max_hp_with_injuries(base_max_hp, injuries).max(0);
        HpStatus::new(
            base_max_hp,
            current_hp.min(max_hp),
            injuries,
            max_hp,
            real_max_hp,
        )
    }

    pub fn damage(status: HpStatus, amount: i32) -> HpStatus {
        let amount = amount.max(0);
        let after = status.current_hp.wrapping_sub(amount);
        let passed =
            Self::markers_passed(status.base_max_hp, status.real_max_hp, after).wrapping_sub(
                Self::markers_passed(status.base_max_hp, status.real_max_hp, status.current_hp),
            );
        let massive = i32::from(Self::is_massive_damage(status.base_max_hp, amount));
        let injuries = status
            .injuries
            .wrapping_add(passed.max(0))
            .wrapping_add(massive);
        Self::create_with_real(status.base_max_hp, after, injuries, status.real_max_hp)
    }

    pub fn heal(status: HpStatus, amount: i32) -> HpStatus {
        Self::create_with_real(
            status.base_max_hp,
            status.current_hp.wrapping_add(amount.max(0)),
            status.injuries,
            status.real_max_hp,
        )
    }

    pub fn with_injuries(status: HpStatus, injuries: i32) -> HpStatus {
        Self::create_with_real(
            status.base_max_hp,
            status.current_hp,
            injuries,
            status.real_max_hp,
        )
    }

    pub fn full_heal(base_max_hp: i32, injuries: i32) -> HpStatus {
        Self::create(base_max_hp, base_max_hp, injuries)
    }

    pub fn full_heal_with_real(base_max_hp: i32, injuries: i32, real_max_hp: i32) -> HpStatus {
        Self::create_with_real(base_max_hp, base_max_hp, injuries, real_max_hp)
    }
}
