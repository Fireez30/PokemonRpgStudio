//! Dice expressions, attack rolls, encounters, and card rolls.

use crate::json::json_model;
use crate::rules::sheet::CRITICAL_ACCURACY;
use rand::Rng;
use regex::Regex;
use std::cmp::Reverse;
use std::sync::OnceLock;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq)]
pub struct DiceGroupRoll {
    pub dice: String,
    pub results: Vec<i32>,
}

impl DiceGroupRoll {
    pub fn new(dice: impl Into<String>, results: Vec<i32>) -> Self {
        Self {
            dice: dice.into(),
            results,
        }
    }

    pub fn total(&self) -> i32 {
        self.results
            .iter()
            .fold(0_i32, |sum, value| sum.wrapping_add(*value))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiceExpressionResult {
    pub expression: String,
    pub rolls: Vec<DiceGroupRoll>,
    pub final_value: f64,
}

impl DiceExpressionResult {
    pub fn describe(&self) -> String {
        let mut lines = vec![format!("Result = {}", format_double(self.final_value))];
        lines.extend(self.rolls.iter().map(|roll| {
            format!(
                "{} : ( {} )",
                roll.dice,
                roll.results
                    .iter()
                    .map(i32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            )
        }));
        lines.join("\n")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncounterRuleResult {
    pub label: String,
    pub detail: String,
}

impl EncounterRuleResult {
    pub fn new(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            detail: detail.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatBonus {
    pub stat: String,
    pub value: i32,
}

impl StatBonus {
    pub fn new(stat: impl Into<String>, value: i32) -> Self {
        Self {
            stat: stat.into(),
            value,
        }
    }

    pub fn label(&self) -> &str {
        DamageRollResult::stat_label(&self.stat)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DamageRollResult {
    pub formula: String,
    pub roll: DiceExpressionResult,
    pub critical: bool,
    pub stats: Vec<StatBonus>,
    pub total: f64,
}

impl DamageRollResult {
    pub fn stat_total(&self) -> i32 {
        self.stats
            .iter()
            .fold(0_i32, |sum, stat| sum.wrapping_add(stat.value))
    }

    pub fn describe(&self) -> String {
        let dice = self
            .roll
            .rolls
            .iter()
            .map(|roll| {
                format!(
                    "{} ({})",
                    roll.dice,
                    roll.results
                        .iter()
                        .map(i32::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join(" + ");
        let mut text = format!(
            "{}: {} = {}",
            self.formula,
            dice,
            format_double(self.roll.final_value)
        );
        for stat in &self.stats {
            text.push_str(&format!(" + {} {}", stat.label(), stat.value));
        }
        text.push_str(&format!(" → {}", format_double(self.total)));
        text
    }

    pub fn stat_label(stat: &str) -> &str {
        match stat {
            "SPATK" => "SP.ATK",
            "SPDEF" => "SP.DEF",
            "SPD" => "SPEED",
            _ => stat,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AttackRollResult {
    pub accuracy: i32,
    pub ac: Option<i32>,
    pub critical: bool,
    pub meets_ac: bool,
    pub damage: Option<DamageRollResult>,
}

impl AttackRollResult {
    pub fn accuracy_text(&self) -> String {
        let mut text = format!("Accuracy d20 = {}", self.accuracy);
        if let Some(ac) = self.ac {
            text.push_str(&format!(
                " vs AC {ac} ({})",
                if self.meets_ac {
                    "meets AC"
                } else {
                    "below AC"
                }
            ));
        }
        if self.critical {
            text.push_str(" — CRITICAL HIT, twice as many damage dice");
        } else if self.accuracy == 1 {
            text.push_str(" — natural 1");
        }
        text
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum CardRollTier {
    Platinum = 0,
    Shiny = 1,
    Hit = 2,
    Miss = 3,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardRollBatches {
    pub platine_tier: Vec<i32>,
    pub shiny_tier: Vec<i32>,
    pub base_tier: Vec<i32>,
}

json_model! {
    /// Persisted dice settings (stored in cookies by the website).
    ///
    /// The C# model declares plain `int` properties with no explicit
    /// converter, so only the global `NumberHandling.AllowReadingFromString`
    /// applies: integer numbers and integer strings are read, while fractional
    /// numbers, booleans, null, and out-of-range values are rejected instead of
    /// being rounded or defaulted.
    pub struct CardRollSettings {
        #[serde(rename = "Normal1", with = "crate::json::strict::i32")]
        pub normal1: i32 => "Normal1" = 1,
        #[serde(rename = "Normal2", with = "crate::json::strict::i32")]
        pub normal2: i32 => "Normal2" = 33,
        #[serde(rename = "Normal3", with = "crate::json::strict::i32")]
        pub normal3: i32 => "Normal3" = 66,
        #[serde(rename = "Shiny1", with = "crate::json::strict::i32")]
        pub shiny1: i32 => "Shiny1" = 22,
        #[serde(rename = "Shiny2", with = "crate::json::strict::i32")]
        pub shiny2: i32 => "Shiny2" = 44,
        #[serde(rename = "Platine1", with = "crate::json::strict::i32")]
        pub platine1: i32 => "Platine1" = 100,
        #[serde(rename = "Dexnav", with = "crate::json::strict::i32")]
        pub dexnav: i32 => "Dexnav" = 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct DiceError(pub String);

impl DiceError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

fn format_double(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_owned()
    } else if value == f64::INFINITY {
        "Infinity".to_owned()
    } else if value == f64::NEG_INFINITY {
        "-Infinity".to_owned()
    } else {
        value.to_string()
    }
}

fn dice_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"(?i)(\d+)\s*d\s*(\d+)").expect("valid dice regex"))
}

fn ac_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"\d+").expect("valid AC regex"))
}

pub struct Dice;

impl Dice {
    pub fn roll<R: Rng + ?Sized>(sides: i32, rng: &mut R) -> i32 {
        // Random.Next(1, 1) returns 1 in .NET, hence the original Roll(0)
        // behavior; negative sides still produce an invalid-range panic.
        if sides == 0 {
            1
        } else {
            rng.gen_range(1..=sides)
        }
    }

    pub fn roll_auto(sides: i32) -> i32 {
        Self::roll(sides, &mut rand::thread_rng())
    }

    pub fn roll_many<R: Rng + ?Sized>(count: i32, sides: i32, rng: &mut R) -> i32 {
        let mut total = 0_i32;
        for _ in 0..count {
            total = total.wrapping_add(Self::roll(sides, rng));
        }
        total
    }

    pub fn roll_range<R: Rng + ?Sized>(min: i32, max: i32, rng: &mut R) -> i32 {
        assert!(min <= max, "min value must not exceed max value");
        rng.gen_range(min..=max)
    }

    pub fn roll_range_auto(min: i32, max: i32) -> i32 {
        Self::roll_range(min, max, &mut rand::thread_rng())
    }

    pub fn roll_expression<R: Rng + ?Sized>(
        expression: &str,
        rng: &mut R,
    ) -> Result<DiceExpressionResult, DiceError> {
        Self::roll_expression_with_multiplier(expression, 1, rng)
    }

    pub fn roll_expression_auto(expression: &str) -> Result<DiceExpressionResult, DiceError> {
        Self::roll_expression(expression, &mut rand::thread_rng())
    }

    pub fn roll_expression_with_multiplier<R: Rng + ?Sized>(
        expression: &str,
        dice_multiplier: i32,
        rng: &mut R,
    ) -> Result<DiceExpressionResult, DiceError> {
        if expression.trim().is_empty() {
            return Err(DiceError::new("Enter an expression, e.g. 2d6+1d8+4."));
        }
        Self::roll_expression_fallible(expression, dice_multiplier.max(1), rng)
    }

    fn replace_dice_group<R: Rng + ?Sized>(
        captures: &regex::Captures<'_>,
        multiplier: i32,
        rng: &mut R,
        rolls: &mut Vec<DiceGroupRoll>,
    ) -> Result<String, DiceError> {
        let base_count = captures[1]
            .parse::<i32>()
            .map_err(|_| DiceError::new("Dice count is too large."))?;
        let sides = captures[2]
            .parse::<i32>()
            .map_err(|_| DiceError::new("Die side count is too large."))?;
        let count = base_count
            .checked_mul(multiplier)
            .ok_or_else(|| DiceError::new("Too many dice (max 1000 per group)."))?;
        if count > 1000 {
            return Err(DiceError::new("Too many dice (max 1000 per group)."));
        }
        if sides < 1 {
            return Err(DiceError::new("A die needs at least one side."));
        }
        if count < 0 {
            return Err(DiceError::new("Dice count cannot be negative."));
        }
        let mut results = Vec::with_capacity(count as usize);
        for _ in 0..count {
            results.push(Self::roll(sides, rng));
        }
        let total = results
            .iter()
            .fold(0_i32, |sum, value| sum.wrapping_add(*value));
        rolls.push(DiceGroupRoll::new(format!("{count}d{sides}"), results));
        Ok(total.to_string())
    }

    /// Replace each dice group in source order while allowing roll validation
    /// errors to propagate without consuming random values a second time.
    fn roll_expression_fallible<R: Rng + ?Sized>(
        expression: &str,
        multiplier: i32,
        rng: &mut R,
    ) -> Result<DiceExpressionResult, DiceError> {
        let mut rolls = Vec::new();
        let mut replaced = String::with_capacity(expression.len());
        let mut last = 0;
        for captures in dice_regex().captures_iter(expression) {
            let matched = captures.get(0).expect("whole regex match");
            replaced.push_str(&expression[last..matched.start()]);
            let replacement = Self::replace_dice_group(&captures, multiplier, rng, &mut rolls)?;
            replaced.push_str(&replacement);
            last = matched.end();
        }
        replaced.push_str(&expression[last..]);
        let value = ArithmeticParser::new(&replaced).parse()?;
        Ok(DiceExpressionResult {
            expression: expression.to_owned(),
            rolls,
            final_value: round_four(value),
        })
    }

    pub fn roll_damage<R: Rng + ?Sized>(
        formula: &str,
        stats: &[StatBonus],
        critical: bool,
        rng: &mut R,
    ) -> Result<DamageRollResult, DiceError> {
        let roll =
            Self::roll_expression_with_multiplier(formula, if critical { 2 } else { 1 }, rng)?;
        let stat_total = stats
            .iter()
            .fold(0_i32, |sum, stat| sum.wrapping_add(stat.value));
        Ok(DamageRollResult {
            formula: formula.to_owned(),
            total: roll.final_value + stat_total as f64,
            roll,
            critical,
            stats: stats.to_vec(),
        })
    }

    pub fn roll_damage_with_stat<R: Rng + ?Sized>(
        formula: &str,
        stat_bonus: i32,
        stat_name: Option<&str>,
        critical: bool,
        rng: &mut R,
    ) -> Result<DamageRollResult, DiceError> {
        Self::roll_damage(formula, &single_stat(stat_bonus, stat_name), critical, rng)
    }

    pub fn roll_attack<R: Rng + ?Sized>(
        damage_formula: Option<&str>,
        ac: Option<i32>,
        stats: &[StatBonus],
        rng: &mut R,
    ) -> Result<AttackRollResult, DiceError> {
        let accuracy = Self::roll(20, rng);
        let critical = accuracy >= CRITICAL_ACCURACY;
        let damage = match damage_formula {
            Some(formula) if !formula.trim().is_empty() && formula.trim() != "--" => {
                Some(Self::roll_damage(formula, stats, critical, rng)?)
            }
            _ => None,
        };
        Ok(AttackRollResult {
            accuracy,
            ac,
            critical,
            meets_ac: ac.is_none_or(|ac| accuracy >= ac),
            damage,
        })
    }

    pub fn roll_attack_with_stat<R: Rng + ?Sized>(
        damage_formula: Option<&str>,
        ac: Option<i32>,
        stat_bonus: i32,
        stat_name: Option<&str>,
        rng: &mut R,
    ) -> Result<AttackRollResult, DiceError> {
        Self::roll_attack(damage_formula, ac, &single_stat(stat_bonus, stat_name), rng)
    }

    pub fn with_modifier(formula: &str, modifier: i32) -> String {
        if modifier == 0 {
            return formula.to_owned();
        }
        let magnitude = modifier
            .checked_abs()
            .expect("Math.Abs/int minimum value overflow");
        format!(
            "{}{}{}",
            formula.trim(),
            if modifier > 0 { "+" } else { "-" },
            magnitude
        )
    }

    pub fn parse_ac(ac: Option<&str>) -> Option<i32> {
        let captures = ac_regex().find(ac.unwrap_or(""))?;
        Some(
            captures
                .as_str()
                .parse::<i32>()
                .expect("AC number is too large"),
        )
    }

    pub fn resolve_encounter_rule<R: Rng + ?Sized>(value: i32, rng: &mut R) -> EncounterRuleResult {
        if value >= 20 {
            let outbreak = Self::roll_range(1, 100, rng);
            if outbreak <= 50 {
                let a = Self::roll_many(1, 12, rng);
                let b = Self::roll_many(2, 8, rng);
                return EncounterRuleResult::new(
                    format!("Outbreak: {} Pokemon", a.wrapping_add(b)),
                    format!(
                        "d100 ({outbreak}) -> 1d12 ({a}) + 2d8 ({b}) = {}",
                        a.wrapping_add(b)
                    ),
                );
            }
            if outbreak <= 70 {
                let a = Self::roll_range(15, 25, rng);
                let b = Self::roll_many(2, 10, rng);
                return EncounterRuleResult::new(
                    format!("Outbreak: {} Pokemon", a.wrapping_add(b)),
                    format!(
                        "d100 ({outbreak}) -> 15-25 ({a}) + 2d10 ({b}) = {}",
                        a.wrapping_add(b)
                    ),
                );
            }
            if outbreak <= 90 {
                let a = Self::roll_range(25, 40, rng);
                let b = Self::roll_many(2, 12, rng);
                return EncounterRuleResult::new(
                    format!("Outbreak: {} Pokemon", a.wrapping_add(b)),
                    format!(
                        "d100 ({outbreak}) -> 25-40 ({a}) + 2d12 ({b}) = {}",
                        a.wrapping_add(b)
                    ),
                );
            }
            if outbreak <= 95 {
                let a = Self::roll_range(40, 60, rng);
                let b = Self::roll_many(2, 20, rng);
                return EncounterRuleResult::new(
                    format!("Outbreak: {} Pokemon", a.wrapping_add(b)),
                    format!(
                        "d100 ({outbreak}) -> 40-60 ({a}) + 2d20 ({b}) = {}",
                        a.wrapping_add(b)
                    ),
                );
            }
            let c = Self::roll_range(70, 75, rng);
            let d = Self::roll_many(2, 20, rng);
            return EncounterRuleResult::new(
                format!("Outbreak: {} Pokemon", c.wrapping_add(d)),
                format!(
                    "d100 ({outbreak}) -> 70-75 ({c}) + 2d20 ({d}) = {}",
                    c.wrapping_add(d)
                ),
            );
        }
        if value >= 18 {
            let bonus = Self::roll_many(2, 8, rng);
            return EncounterRuleResult::new(
                format!("{} encounters", 10_i32.wrapping_add(bonus)),
                format!("10 encounters + 2d8 ({bonus})"),
            );
        }
        if value >= 16 {
            let bonus = Self::roll_many(2, 6, rng);
            return EncounterRuleResult::new(
                format!("{} encounters", 8_i32.wrapping_add(bonus)),
                format!("8 encounters + 2d6 ({bonus})"),
            );
        }
        if value >= 11 {
            let bonus = Self::roll_many(1, 6, rng);
            return EncounterRuleResult::new(
                format!("{} encounters", 6_i32.wrapping_add(bonus)),
                format!("6 encounters + 1d6 ({bonus})"),
            );
        }
        if value >= 6 {
            let bonus = Self::roll_many(1, 4, rng);
            return EncounterRuleResult::new(
                format!("{} encounters", 4_i32.wrapping_add(bonus)),
                format!("4 encounters + 1d4 ({bonus})"),
            );
        }
        if value >= 1 {
            return EncounterRuleResult::new("2 encounters", "2 encounters + 0");
        }
        EncounterRuleResult::new("0 encounter", "No encounter")
    }

    pub fn resolve_encounter_rule_auto(value: i32) -> EncounterRuleResult {
        Self::resolve_encounter_rule(value, &mut rand::thread_rng())
    }

    pub fn roll_shiny_batch<R: Rng + ?Sized>(
        count: i32,
        shiny_number: i32,
        dexnav: i32,
        rng: &mut R,
    ) -> Vec<i32> {
        let mut reroll_window = dexnav;
        if shiny_number < dexnav {
            reroll_window = reroll_window.wrapping_add(1);
        }
        reroll_window = reroll_window.min(90);
        let mut final_rolls = Vec::new();
        let mut pending = count.max(0);
        while pending > 0 {
            let mut next = 0;
            for _ in 0..pending {
                let roll = Self::roll(100, rng);
                if roll > reroll_window || roll == shiny_number {
                    final_rolls.push(roll);
                } else {
                    next += 1;
                }
            }
            pending = next;
        }
        let has_target = final_rolls.contains(&shiny_number);
        final_rolls
            .sort_by_key(|roll| Reverse(*roll == shiny_number || (*roll == 100 && has_target)));
        final_rolls
    }

    pub fn roll_card_batch<R: Rng + ?Sized>(
        count: i32,
        dexnav: i32,
        targets: &[i32],
        rng: &mut R,
    ) -> Vec<i32> {
        let inside = targets.iter().filter(|target| **target < dexnav).count() as i32;
        let reroll_window = dexnav.wrapping_add(inside).min(90);
        let mut final_rolls = Vec::new();
        let mut pending = count.max(0);
        while pending > 0 {
            let mut next = 0;
            for _ in 0..pending {
                let roll = Self::roll(100, rng);
                if roll > reroll_window || targets.contains(&roll) {
                    final_rolls.push(roll);
                } else {
                    next += 1;
                }
            }
            pending = next;
        }
        final_rolls
    }

    pub fn card_tier(
        roll: i32,
        settings: &CardRollSettings,
        can_shiny: bool,
        can_platine: bool,
    ) -> CardRollTier {
        if roll == settings.normal1 || roll == settings.normal2 || roll == settings.normal3 {
            return CardRollTier::Hit;
        }
        if can_shiny && (roll == settings.shiny1 || roll == settings.shiny2) {
            return CardRollTier::Shiny;
        }
        if can_platine && roll == settings.platine1 {
            return CardRollTier::Platinum;
        }
        CardRollTier::Miss
    }

    pub fn roll_cards<R: Rng + ?Sized>(
        count: i32,
        settings: &CardRollSettings,
        is_shiny: bool,
        is_platine: bool,
        rng: &mut R,
    ) -> CardRollBatches {
        let normal = [settings.normal1, settings.normal2, settings.normal3];
        let shiny = [
            settings.normal1,
            settings.normal2,
            settings.normal3,
            settings.shiny1,
            settings.shiny2,
        ];
        let full = [
            settings.normal1,
            settings.normal2,
            settings.normal3,
            settings.shiny1,
            settings.shiny2,
            settings.platine1,
        ];
        let special = is_shiny || is_platine;
        fn sort_rolls(
            mut rolls: Vec<i32>,
            settings: &CardRollSettings,
            can_shiny: bool,
            can_platine: bool,
        ) -> Vec<i32> {
            rolls.sort_by_key(|roll| {
                Dice::card_tier(*roll, settings, can_shiny, can_platine) as i32
            });
            rolls
        }

        let platine_tier = if special {
            sort_rolls(
                Self::roll_card_batch(count, settings.dexnav, &full, rng),
                settings,
                true,
                true,
            )
        } else {
            Vec::new()
        };
        let shiny_tier = if special {
            sort_rolls(
                Self::roll_card_batch(count, settings.dexnav, &shiny, rng),
                settings,
                true,
                false,
            )
        } else {
            Vec::new()
        };
        let base_tier = sort_rolls(
            Self::roll_card_batch(count, settings.dexnav, &normal, rng),
            settings,
            false,
            false,
        );
        CardRollBatches {
            platine_tier,
            shiny_tier,
            base_tier,
        }
    }
}

fn single_stat(value: i32, stat: Option<&str>) -> Vec<StatBonus> {
    stat.map(|stat| vec![StatBonus::new(stat, value)])
        .unwrap_or_default()
}

fn round_four(value: f64) -> f64 {
    (value * 10_000.0).round_ties_even() / 10_000.0
}

/// Minimal recursive-descent evaluator for + - * / and parentheses.
struct ArithmeticParser<'a> {
    input: &'a str,
    position: usize,
}

impl<'a> ArithmeticParser<'a> {
    fn new(input: &'a str) -> Self {
        Self { input, position: 0 }
    }

    fn parse(mut self) -> Result<f64, DiceError> {
        let value = self.parse_expression()?;
        self.skip_whitespace();
        if let Some(character) = self.peek() {
            return Err(DiceError::new(format!(
                "Unexpected '{character}' in expression."
            )));
        }
        Ok(value)
    }

    fn peek(&self) -> Option<char> {
        self.input[self.position..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let character = self.peek()?;
        self.position += character.len_utf8();
        Some(character)
    }

    fn skip_whitespace(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.bump();
        }
    }

    fn parse_expression(&mut self) -> Result<f64, DiceError> {
        let mut value = self.parse_term()?;
        loop {
            self.skip_whitespace();
            match self.peek() {
                Some('+') => {
                    self.bump();
                    value += self.parse_term()?;
                }
                Some('-') => {
                    self.bump();
                    value -= self.parse_term()?;
                }
                _ => return Ok(value),
            }
        }
    }

    fn parse_term(&mut self) -> Result<f64, DiceError> {
        let mut value = self.parse_factor()?;
        loop {
            self.skip_whitespace();
            match self.peek() {
                Some('*') => {
                    self.bump();
                    value *= self.parse_factor()?;
                }
                Some('/') => {
                    self.bump();
                    let divisor = self.parse_factor()?;
                    if divisor == 0.0 {
                        return Err(DiceError::new("Division by zero."));
                    }
                    value /= divisor;
                }
                _ => return Ok(value),
            }
        }
    }

    fn parse_factor(&mut self) -> Result<f64, DiceError> {
        self.skip_whitespace();
        let Some(character) = self.peek() else {
            return Err(DiceError::new("Incomplete expression."));
        };
        if character == '+' {
            self.bump();
            return self.parse_factor();
        }
        if character == '-' {
            self.bump();
            return Ok(-self.parse_factor()?);
        }
        if character == '(' {
            self.bump();
            let value = self.parse_expression()?;
            self.skip_whitespace();
            if self.peek() != Some(')') {
                return Err(DiceError::new("Missing ')'."));
            }
            self.bump();
            return Ok(value);
        }
        let start = self.position;
        while self
            .peek()
            .is_some_and(|character| character.is_ascii_digit() || character == '.')
        {
            self.bump();
        }
        if start == self.position {
            return Err(DiceError::new(format!(
                "Unexpected '{character}' in expression."
            )));
        }
        self.input[start..self.position]
            .parse::<f64>()
            .map_err(|_| {
                DiceError::new(format!(
                    "Invalid number '{}' in expression.",
                    &self.input[start..self.position]
                ))
            })
    }
}
