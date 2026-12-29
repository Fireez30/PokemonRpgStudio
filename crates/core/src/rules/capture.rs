//! Pokémon capture rates and two-step Poké Ball attempts (PTU 1.05, p. 214).
//!
//! Capture is a roll-under check: lower modified d100 results are better. The
//! rate is deliberately not clamped to 0..=100 because the reference examples
//! include a negative rate and high-level trainers can still succeed.

use rand::Rng;
use thiserror::Error;

use super::dice::Dice;

pub const CAPTURE_AC: i32 = 6;
pub const CAPTURE_BASE_RATE: i32 = 100;
pub const NATURAL_20_CAPTURE_MODIFIER: i32 = -10;

/// Number of evolutions still remaining in the Pokémon's chain.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptureEvolution {
    TwoOrMore,
    #[default]
    One,
    Final,
}

impl CaptureEvolution {
    pub const ALL: [Self; 3] = [Self::TwoOrMore, Self::One, Self::Final];

    pub const fn label(self) -> &'static str {
        match self {
            Self::TwoOrMore => "2 or more (+10)",
            Self::One => "1 (no change)",
            Self::Final => "0 / fully evolved (−10)",
        }
    }

    pub const fn modifier(self) -> i32 {
        match self {
            Self::TwoOrMore => 10,
            Self::One => 0,
            Self::Final => -10,
        }
    }
}

/// Special variant of a Pokémon. Shiny and Platine are mutually exclusive;
/// Legendary is a separate input and can be combined with either variant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptureVariant {
    #[default]
    Normal,
    Shiny,
    Platine,
}

impl CaptureVariant {
    pub const ALL: [Self; 3] = [Self::Normal, Self::Shiny, Self::Platine];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Shiny => "Shiny (−10)",
            Self::Platine => "Platine (−20)",
        }
    }
}

/// Editable Pokémon properties used to calculate a capture rate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureRateInput {
    pub pokemon_level: i32,
    pub current_hp: i32,
    pub max_hp: i32,
    pub evolution: CaptureEvolution,
    pub variant: CaptureVariant,
    pub legendary: bool,
    /// Persistent conditions such as Burned or Poisoned, +10 each.
    pub persistent_conditions: i32,
    /// Volatile conditions such as Confused, +5 each. Stuck and Slow are
    /// separate inputs because page 214 grants their bonuses additionally.
    pub volatile_conditions: i32,
    pub injuries: i32,
    pub stuck: bool,
    pub slow: bool,
    /// Optional GM/species adjustment suggested by the Doxy note on p. 214.
    pub custom_modifier: i32,
}

impl Default for CaptureRateInput {
    fn default() -> Self {
        Self {
            pokemon_level: 10,
            current_hp: 100,
            max_hp: 100,
            evolution: CaptureEvolution::One,
            variant: CaptureVariant::Normal,
            legendary: false,
            persistent_conditions: 0,
            volatile_conditions: 0,
            injuries: 0,
            stuck: false,
            slow: false,
            custom_modifier: 0,
        }
    }
}

/// Every signed contribution to a capture rate, retained for transparent UI
/// breakdowns instead of reducing the rules to an unexplained final number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureRateBreakdown {
    pub level_modifier: i32,
    pub health_modifier: i32,
    pub evolution_modifier: i32,
    pub shiny_modifier: i32,
    pub platine_modifier: i32,
    pub legendary_modifier: i32,
    pub persistent_modifier: i32,
    pub volatile_modifier: i32,
    pub injury_modifier: i32,
    pub stuck_modifier: i32,
    pub slow_modifier: i32,
    pub custom_modifier: i32,
    pub total: i32,
}

impl CaptureRateBreakdown {
    pub fn modifiers(&self) -> [(&'static str, i32); 12] {
        [
            ("level", self.level_modifier),
            ("HP", self.health_modifier),
            ("evolution", self.evolution_modifier),
            ("shiny", self.shiny_modifier),
            ("platine", self.platine_modifier),
            ("legendary", self.legendary_modifier),
            ("persistent", self.persistent_modifier),
            ("volatile", self.volatile_modifier),
            ("injuries", self.injury_modifier),
            ("stuck", self.stuck_modifier),
            ("slow", self.slow_modifier),
            ("GM/custom", self.custom_modifier),
        ]
    }

    pub fn formula(&self) -> String {
        let mut formula = CAPTURE_BASE_RATE.to_string();
        for (label, value) in self.modifiers() {
            if value != 0 {
                formula.push_str(&format!(" {value:+} ({label})"));
            }
        }
        formula.push_str(&format!(" = {}", self.total));
        formula
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CaptureError {
    #[error("Levels, ranks, and condition/injury counts cannot be negative.")]
    NegativeInput,
    #[error("Max HP must be greater than zero.")]
    InvalidMaxHp,
    #[error("Current HP cannot exceed max HP.")]
    CurrentHpAboveMax,
    #[error("Pokémon reduced to 0 HP or less cannot be captured.")]
    Fainted,
    #[error("{die} must be between 1 and {sides}, got {value}.")]
    InvalidRoll {
        die: &'static str,
        sides: i32,
        value: i32,
    },
    #[error("A capture d100 is required after a successful accuracy check.")]
    MissingCaptureRoll,
}

impl CaptureRateInput {
    pub fn capture_rate(&self) -> Result<CaptureRateBreakdown, CaptureError> {
        self.validate()?;

        let level_modifier = self.pokemon_level.saturating_mul(2).saturating_neg();
        let health_modifier = health_modifier(self.current_hp, self.max_hp);
        let evolution_modifier = self.evolution.modifier();
        let shiny_modifier = if self.variant == CaptureVariant::Shiny {
            -10
        } else {
            0
        };
        let platine_modifier = if self.variant == CaptureVariant::Platine {
            -20
        } else {
            0
        };
        let legendary_modifier = if self.legendary { -30 } else { 0 };
        let persistent_modifier = self.persistent_conditions.saturating_mul(10);
        let volatile_modifier = self.volatile_conditions.saturating_mul(5);
        let injury_modifier = self.injuries.saturating_mul(5);
        let stuck_modifier = if self.stuck { 10 } else { 0 };
        let slow_modifier = if self.slow { 5 } else { 0 };
        let custom_modifier = self.custom_modifier;

        let total = [
            level_modifier,
            health_modifier,
            evolution_modifier,
            shiny_modifier,
            platine_modifier,
            legendary_modifier,
            persistent_modifier,
            volatile_modifier,
            injury_modifier,
            stuck_modifier,
            slow_modifier,
            custom_modifier,
        ]
        .into_iter()
        .fold(CAPTURE_BASE_RATE, i32::saturating_add);

        Ok(CaptureRateBreakdown {
            level_modifier,
            health_modifier,
            evolution_modifier,
            shiny_modifier,
            platine_modifier,
            legendary_modifier,
            persistent_modifier,
            volatile_modifier,
            injury_modifier,
            stuck_modifier,
            slow_modifier,
            custom_modifier,
            total,
        })
    }

    fn validate(&self) -> Result<(), CaptureError> {
        if self.max_hp <= 0 {
            return Err(CaptureError::InvalidMaxHp);
        }
        if self.current_hp <= 0 {
            return Err(CaptureError::Fainted);
        }
        if self.current_hp > self.max_hp {
            return Err(CaptureError::CurrentHpAboveMax);
        }
        if self.pokemon_level < 0
            || [
                self.persistent_conditions,
                self.volatile_conditions,
                self.injuries,
            ]
            .into_iter()
            .any(|value| value < 0)
        {
            return Err(CaptureError::NegativeInput);
        }
        Ok(())
    }
}

fn health_modifier(current_hp: i32, max_hp: i32) -> i32 {
    // Exactly 1 HP is a total +30, not +15 plus another +15. Compare using
    // integer cross-products so exact 75/50/25% boundaries never depend on
    // floating-point rounding.
    if current_hp == 1 {
        30
    } else if i64::from(current_hp) * 100 <= i64::from(max_hp) * 25 {
        15
    } else if i64::from(current_hp) * 100 <= i64::from(max_hp) * 50 {
        0
    } else if i64::from(current_hp) * 100 <= i64::from(max_hp) * 75 {
        -15
    } else {
        -30
    }
}

/// Trainer-controlled values for the accuracy throw and modified capture roll.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureRollInput {
    pub trainer_level: i32,
    pub athletics_rank: i32,
    /// Signed equipment/Feature modifier, subtracted from the d100 as directed
    /// on page 214. Positive values therefore improve the roll-under result.
    pub equipment_feature_modifier: i32,
}

impl Default for CaptureRollInput {
    fn default() -> Self {
        Self {
            trainer_level: 10,
            athletics_rank: 2,
            equipment_feature_modifier: 0,
        }
    }
}

impl CaptureRollInput {
    pub fn throw_range(&self) -> i32 {
        4_i32.saturating_add(self.athletics_rank)
    }

    fn validate(&self) -> Result<(), CaptureError> {
        if self.trainer_level < 0 || self.athletics_rank < 0 {
            Err(CaptureError::NegativeInput)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureOutcome {
    Missed,
    Failed,
    Captured,
}

impl CaptureOutcome {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Missed => "Poké Ball missed",
            Self::Failed => "Capture failed",
            Self::Captured => "Pokémon captured!",
        }
    }
}

/// Complete result of one two-step capture attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureAttemptResult {
    pub rate: CaptureRateBreakdown,
    pub throw_input: CaptureRollInput,
    pub accuracy_roll: i32,
    pub accuracy_hit: bool,
    pub throw_range: i32,
    pub capture_roll: Option<i32>,
    pub modified_capture_roll: Option<i32>,
    pub natural_20_modifier: i32,
    pub outcome: CaptureOutcome,
}

impl CaptureAttemptResult {
    pub fn capture_roll_formula(&self) -> Option<String> {
        let raw = self.capture_roll?;
        let modified = self.modified_capture_roll?;
        let mut formula = raw.to_string();
        if self.throw_input.trainer_level != 0 {
            formula.push_str(&format!(
                " - {} (trainer level)",
                self.throw_input.trainer_level
            ));
        }
        if self.throw_input.equipment_feature_modifier != 0 {
            formula.push_str(&format!(
                " - {} (equipment/features)",
                self.throw_input.equipment_feature_modifier
            ));
        }
        if self.natural_20_modifier != 0 {
            formula.push_str(&format!(" {} (natural 20)", self.natural_20_modifier));
        }
        formula.push_str(&format!(" = {modified}"));
        Some(formula)
    }
}

/// Resolve predetermined dice, useful for deterministic hosts and tests.
/// A missed accuracy check never consumes or requires a capture d100.
pub fn resolve_capture_attempt(
    rate_input: &CaptureRateInput,
    throw_input: &CaptureRollInput,
    accuracy_roll: i32,
    capture_roll: Option<i32>,
) -> Result<CaptureAttemptResult, CaptureError> {
    let rate = rate_input.capture_rate()?;
    throw_input.validate()?;
    validate_rolls(accuracy_roll, capture_roll)?;
    Ok(resolve_with_rate(
        rate,
        throw_input,
        accuracy_roll,
        capture_roll,
    ))
}

/// Roll a complete attempt with injectable randomness. Invalid inputs are
/// rejected before consuming random values; a miss consumes only the d20.
pub fn roll_capture_attempt<R: Rng + ?Sized>(
    rate_input: &CaptureRateInput,
    throw_input: &CaptureRollInput,
    rng: &mut R,
) -> Result<CaptureAttemptResult, CaptureError> {
    let rate = rate_input.capture_rate()?;
    throw_input.validate()?;
    let accuracy_roll = Dice::roll(20, rng);
    let capture_roll = (accuracy_roll >= CAPTURE_AC).then(|| Dice::roll(100, rng));
    Ok(resolve_with_rate(
        rate,
        throw_input,
        accuracy_roll,
        capture_roll,
    ))
}

fn validate_rolls(accuracy_roll: i32, capture_roll: Option<i32>) -> Result<(), CaptureError> {
    if !(1..=20).contains(&accuracy_roll) {
        return Err(CaptureError::InvalidRoll {
            die: "Accuracy d20",
            sides: 20,
            value: accuracy_roll,
        });
    }
    if accuracy_roll >= CAPTURE_AC && capture_roll.is_none() {
        return Err(CaptureError::MissingCaptureRoll);
    }
    if let Some(value) = capture_roll
        && !(1..=100).contains(&value)
    {
        return Err(CaptureError::InvalidRoll {
            die: "Capture d100",
            sides: 100,
            value,
        });
    }
    Ok(())
}

fn resolve_with_rate(
    rate: CaptureRateBreakdown,
    throw_input: &CaptureRollInput,
    accuracy_roll: i32,
    capture_roll: Option<i32>,
) -> CaptureAttemptResult {
    let accuracy_hit = accuracy_roll >= CAPTURE_AC;
    let throw_range = throw_input.throw_range();
    if !accuracy_hit {
        return CaptureAttemptResult {
            rate,
            throw_input: throw_input.clone(),
            accuracy_roll,
            accuracy_hit,
            throw_range,
            capture_roll: None,
            modified_capture_roll: None,
            natural_20_modifier: 0,
            outcome: CaptureOutcome::Missed,
        };
    }

    let raw = capture_roll.expect("validated successful attempts include a capture d100");
    let natural_20_modifier = if accuracy_roll == 20 {
        NATURAL_20_CAPTURE_MODIFIER
    } else {
        0
    };
    let modified = raw
        .saturating_sub(throw_input.trainer_level)
        .saturating_sub(throw_input.equipment_feature_modifier)
        .saturating_add(natural_20_modifier);
    let captured = raw == 100 || modified <= rate.total;

    CaptureAttemptResult {
        rate,
        throw_input: throw_input.clone(),
        accuracy_roll,
        accuracy_hit,
        throw_range,
        capture_roll: Some(raw),
        modified_capture_roll: Some(modified),
        natural_20_modifier,
        outcome: if captured {
            CaptureOutcome::Captured
        } else {
            CaptureOutcome::Failed
        },
    }
}
