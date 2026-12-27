//! The Tools > Dice page.
//!
//! Randomness is created at the public roll-command boundary and passed into
//! the core rules explicitly. The page owns its editable personal numbers;
//! the application shell restores and persists the supported settings.

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, Frame, Label, Margin, RichText, TextEdit, Ui,
};
use pokemon_rpg_studio_core::rules::{
    CardRollSettings, CardRollTier, Dice, DiceExpressionResult, EncounterRuleResult,
};
use rand::Rng;

use crate::theme::{Palette, SPACING_MD, SPACING_SM, context_palette, text_on};
use crate::widgets::section;

const DEFAULT_EXPRESSION: &str = "2d6+1d8+4";
const MIN_BATCH_COUNT: i32 = 1;
const MAX_BATCH_COUNT: i32 = 500;

/// The visual meaning of one value in a shiny or card result batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollBadgeKind {
    Neutral,
    Hit,
    Shiny,
    Platinum,
}

impl RollBadgeKind {
    fn color(self, colors: &Palette) -> Color32 {
        match self {
            Self::Neutral => colors.surface_alt,
            Self::Hit => Color32::from_rgb(0x2e, 0x8b, 0x3d),
            Self::Shiny => Color32::from_rgb(0xc9, 0xa2, 0x27),
            Self::Platinum => Color32::from_rgb(0x3a, 0xa7, 0xd6),
        }
    }
}

/// One rolled d100 value and its result classification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RollBadge {
    pub value: i32,
    pub kind: RollBadgeKind,
}

impl RollBadge {
    fn new(value: i32, kind: RollBadgeKind) -> Self {
        Self { value, kind }
    }
}

/// A titled card-roll batch, retained in the order supplied by core.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RollTierGroup {
    pub title: String,
    pub rolls: Vec<RollBadge>,
}

/// Owned state and UI for all tools on the original Dice page.
#[derive(Clone, Debug)]
pub struct DicePage {
    expression: String,
    expression_result: Option<DiceExpressionResult>,
    expression_error: Option<String>,

    encounter_bracket: Option<i32>,
    encounter_count: Option<i32>,
    encounter_rule: Option<EncounterRuleResult>,
    capture_accuracy: Option<i32>,
    capture_rate: Option<i32>,

    shiny_number: i32,
    shiny_dexnav: i32,
    shiny_count: i32,
    shiny_results: Vec<RollBadge>,

    card_settings: CardRollSettings,
    card_count: i32,
    caught_is_shiny: bool,
    caught_is_platine: bool,
    card_results: Vec<RollTierGroup>,
}

impl Default for DicePage {
    fn default() -> Self {
        Self {
            expression: DEFAULT_EXPRESSION.to_owned(),
            expression_result: None,
            expression_error: None,
            encounter_bracket: None,
            encounter_count: None,
            encounter_rule: None,
            capture_accuracy: None,
            capture_rate: None,
            shiny_number: 1,
            shiny_dexnav: 0,
            shiny_count: 1,
            shiny_results: Vec::new(),
            card_settings: CardRollSettings::default(),
            card_count: 1,
            caught_is_shiny: false,
            caught_is_platine: false,
            card_results: Vec::new(),
        }
    }
}

impl DicePage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Personal card numbers restored and saved by the application shell.
    pub fn card_settings(&self) -> &CardRollSettings {
        &self.card_settings
    }

    /// Load personal card numbers, clamping them to the ranges offered by the
    /// original NumericUpDown controls.
    pub fn set_card_settings(&mut self, settings: CardRollSettings) {
        self.card_settings = normalized_card_settings(settings);
    }

    pub fn shiny_number(&self) -> i32 {
        self.shiny_number
    }

    pub fn set_shiny_number(&mut self, value: i32) {
        self.shiny_number = value.clamp(1, 100);
    }

    pub fn shiny_dexnav(&self) -> i32 {
        self.shiny_dexnav
    }

    pub fn set_shiny_dexnav(&mut self, value: i32) {
        self.shiny_dexnav = value.clamp(0, 90);
    }

    pub fn expression(&self) -> &str {
        &self.expression
    }

    pub fn set_expression(&mut self, expression: impl Into<String>) {
        self.expression = expression.into();
    }

    pub fn expression_result(&self) -> Option<&DiceExpressionResult> {
        self.expression_result.as_ref()
    }

    pub fn expression_error(&self) -> Option<&str> {
        self.expression_error.as_deref()
    }

    /// Per-group die values and totals for the latest successful expression.
    pub fn expression_details(&self) -> String {
        self.expression_result
            .as_ref()
            .map(format_expression_details)
            .unwrap_or_default()
    }

    pub fn encounter_bracket(&self) -> Option<i32> {
        self.encounter_bracket
    }

    pub fn encounter_count(&self) -> Option<i32> {
        self.encounter_count
    }

    pub fn encounter_rule(&self) -> Option<&EncounterRuleResult> {
        self.encounter_rule.as_ref()
    }

    pub fn capture_accuracy(&self) -> Option<i32> {
        self.capture_accuracy
    }

    pub fn capture_rate(&self) -> Option<i32> {
        self.capture_rate
    }

    pub fn shiny_count(&self) -> i32 {
        self.shiny_count
    }

    pub fn set_shiny_count(&mut self, value: i32) {
        self.shiny_count = value.clamp(MIN_BATCH_COUNT, MAX_BATCH_COUNT);
    }

    pub fn shiny_results(&self) -> &[RollBadge] {
        &self.shiny_results
    }

    pub fn card_count(&self) -> i32 {
        self.card_count
    }

    pub fn set_card_count(&mut self, value: i32) {
        self.card_count = value.clamp(MIN_BATCH_COUNT, MAX_BATCH_COUNT);
    }

    pub fn caught_is_shiny(&self) -> bool {
        self.caught_is_shiny
    }

    pub fn set_caught_is_shiny(&mut self, value: bool) {
        self.caught_is_shiny = value;
    }

    pub fn caught_is_platine(&self) -> bool {
        self.caught_is_platine
    }

    pub fn set_caught_is_platine(&mut self, value: bool) {
        self.caught_is_platine = value;
    }

    pub fn card_results(&self) -> &[RollTierGroup] {
        &self.card_results
    }

    /// Roll an encounter bracket, a count, and the rule result for that count.
    pub fn roll_encounter(&mut self) {
        let mut rng = rand::thread_rng();
        self.roll_encounter_with_rng(&mut rng);
    }

    fn roll_encounter_with_rng<R: Rng + ?Sized>(&mut self, rng: &mut R) {
        let bracket = Dice::roll(100, rng);
        let count = Dice::roll(20, rng);
        let rule = Dice::resolve_encounter_rule(count, rng);
        self.encounter_bracket = Some(bracket);
        self.encounter_count = Some(count);
        self.encounter_rule = Some(rule);
    }

    pub fn roll_capture(&mut self) {
        let mut rng = rand::thread_rng();
        self.roll_capture_with_rng(&mut rng);
    }

    fn roll_capture_with_rng<R: Rng + ?Sized>(&mut self, rng: &mut R) {
        self.capture_accuracy = Some(Dice::roll(20, rng));
        self.capture_rate = Some(Dice::roll(100, rng));
    }

    pub fn roll_expression(&mut self) {
        let mut rng = rand::thread_rng();
        self.roll_expression_with_rng(&mut rng);
    }

    fn roll_expression_with_rng<R: Rng + ?Sized>(&mut self, rng: &mut R) {
        match Dice::roll_expression(&self.expression, rng) {
            Ok(result) => {
                self.expression_result = Some(result);
                self.expression_error = None;
            }
            Err(error) => {
                self.expression_result = None;
                self.expression_error = Some(error.to_string());
            }
        }
    }

    pub fn roll_shiny(&mut self) {
        let mut rng = rand::thread_rng();
        self.roll_shiny_with_rng(&mut rng);
    }

    fn roll_shiny_with_rng<R: Rng + ?Sized>(&mut self, rng: &mut R) {
        self.shiny_count = self.shiny_count.clamp(MIN_BATCH_COUNT, MAX_BATCH_COUNT);
        self.shiny_number = self.shiny_number.clamp(1, 100);
        self.shiny_dexnav = self.shiny_dexnav.clamp(0, 90);

        let rolls =
            Dice::roll_shiny_batch(self.shiny_count, self.shiny_number, self.shiny_dexnav, rng);
        let has_target = rolls.contains(&self.shiny_number);
        self.shiny_results = rolls
            .into_iter()
            .map(|value| {
                let kind = if value == self.shiny_number {
                    RollBadgeKind::Hit
                } else if value == 100 && has_target {
                    RollBadgeKind::Platinum
                } else {
                    RollBadgeKind::Neutral
                };
                RollBadge::new(value, kind)
            })
            .collect();
    }

    pub fn roll_cards(&mut self) {
        let mut rng = rand::thread_rng();
        self.roll_cards_with_rng(&mut rng);
    }

    fn roll_cards_with_rng<R: Rng + ?Sized>(&mut self, rng: &mut R) {
        self.card_count = self.card_count.clamp(MIN_BATCH_COUNT, MAX_BATCH_COUNT);
        self.card_settings = normalized_card_settings(self.card_settings.clone());
        let settings = self.card_settings.clone();
        let batches = Dice::roll_cards(
            self.card_count,
            &settings,
            self.caught_is_shiny,
            self.caught_is_platine,
            rng,
        );

        let mut groups = Vec::new();
        if !batches.platine_tier.is_empty() {
            groups.push(card_group(
                "Platine / shiny / normal batch",
                batches.platine_tier,
                &settings,
                true,
                true,
            ));
        }
        if !batches.shiny_tier.is_empty() {
            groups.push(card_group(
                "Shiny / normal batch",
                batches.shiny_tier,
                &settings,
                true,
                false,
            ));
        }
        groups.push(card_group(
            "Normal batch",
            batches.base_tier,
            &settings,
            false,
            false,
        ));
        self.card_results = groups;
    }

    /// Draw the complete Dice page inside the shell's existing scroll area.
    pub fn ui(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Dice Rolls").heading().strong());
        ui.label(
            RichText::new(
                "Dice rolls for encounters, captures, shiny pulls, card drops and free expressions. Your shiny number, Dexnav values, and card numbers stay editable, are saved by the shell's automatic persistence flush, and are restored on startup.",
            )
            .weak(),
        );
        ui.add_space(SPACING_MD);

        self.show_encounter_and_capture(ui);
        ui.add_space(SPACING_MD);
        self.show_expression(ui);
        ui.add_space(SPACING_MD);
        self.show_shiny(ui);
        ui.add_space(SPACING_MD);
        self.show_cards(ui);
    }

    fn show_encounter_and_capture(&mut self, ui: &mut Ui) {
        if ui.available_width() >= 720.0 {
            ui.columns(2, |columns| {
                self.show_encounter_card(&mut columns[0]);
                self.show_capture_card(&mut columns[1]);
            });
        } else {
            self.show_encounter_card(ui);
            ui.add_space(SPACING_MD);
            self.show_capture_card(ui);
        }
    }

    fn show_encounter_card(&mut self, ui: &mut Ui) {
        section(ui, "Encounter rolls", |ui| {
            ui.label(
                RichText::new(
                    "Encounter bracket (d100) and count (d20). The count also resolves the encounter rule.",
                )
                .weak(),
            );
            ui.add_space(SPACING_SM);
            ui.horizontal_wrapped(|ui| {
                ui.label("Encounter bracket");
                ui.label(
                    RichText::new(roll_text(self.encounter_bracket, 100))
                        .size(22.0)
                        .strong(),
                );
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Encounter count");
                ui.label(
                    RichText::new(roll_text(self.encounter_count, 20))
                        .size(22.0)
                        .strong(),
                );
            });
            if ui.button("Roll encounter").clicked() {
                self.roll_encounter();
            }
            if let Some(rule) = &self.encounter_rule {
                ui.add_space(SPACING_SM);
                ui.label(RichText::new(rule.label.as_str()).size(18.0).strong());
                ui.label(RichText::new(rule.detail.as_str()).weak());
            }
        });
    }

    fn show_capture_card(&mut self, ui: &mut Ui) {
        section(ui, "Capture rolls", |ui| {
            ui.label(RichText::new("Capture accuracy (d20) and capture rate (d100).").weak());
            ui.add_space(SPACING_SM);
            ui.horizontal_wrapped(|ui| {
                ui.label("Capture accuracy");
                ui.label(
                    RichText::new(roll_text(self.capture_accuracy, 20))
                        .size(22.0)
                        .strong(),
                );
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Capture rate");
                ui.label(
                    RichText::new(roll_text(self.capture_rate, 100))
                        .size(22.0)
                        .strong(),
                );
            });
            if ui.button("Roll capture").clicked() {
                self.roll_capture();
            }
        });
    }

    fn show_expression(&mut self, ui: &mut Ui) {
        section(ui, "Expression roller", |ui| {
            ui.label(
                RichText::new("Formulas like 2d6+1d8+3 or (1d20+5)*2. Press Enter to roll.").weak(),
            );
            ui.add_space(SPACING_SM);
            let field_width = (ui.available_width() - 150.0).clamp(180.0, 520.0);
            let (response, button_clicked) = ui
                .horizontal_wrapped(|ui| {
                    let response = ui.add(
                        TextEdit::singleline(&mut self.expression)
                            .hint_text("2d6+1d8+4")
                            .desired_width(field_width),
                    );
                    let clicked = ui.button("Roll expression").clicked();
                    (response, clicked)
                })
                .inner;
            let enter_pressed =
                response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if button_clicked || enter_pressed {
                self.roll_expression();
            }

            if let Some(error) = self.expression_error.as_deref() {
                ui.add_space(SPACING_SM);
                let colors = context_palette(ui.ctx());
                ui.label(
                    RichText::new("Invalid expression")
                        .color(colors.error)
                        .strong(),
                );
                ui.label(RichText::new(error).color(colors.error));
            } else if let Some(result) = &self.expression_result {
                ui.add_space(SPACING_SM);
                ui.label(
                    RichText::new(format!("Result = {}", format_double(result.final_value)))
                        .size(22.0)
                        .strong(),
                );
                let details = format_expression_details(result);
                if !details.is_empty() {
                    ui.add(
                        Label::new(RichText::new(details).family(FontFamily::Monospace))
                            .selectable(true)
                            .wrap(),
                    );
                }
            }
        });
    }

    fn show_shiny(&mut self, ui: &mut Ui) {
        section(ui, "Shiny rolls", |ui| {
            ui.label(
                RichText::new(
                    "One d100 per Pokémon. Results at or under the Dexnav value are rerolled, except your shiny number.",
                )
                .weak(),
            );
            ui.add_space(SPACING_SM);
            {
                let shiny_number = &mut self.shiny_number;
                let shiny_dexnav = &mut self.shiny_dexnav;
                let shiny_count = &mut self.shiny_count;
                ui.horizontal_wrapped(|ui| {
                    labeled_drag_value(ui, "Your shiny number", shiny_number, 1, 100, 140.0);
                    labeled_drag_value(ui, "Dexnav", shiny_dexnav, 0, 90, 140.0);
                    labeled_drag_value(ui, "Number of rolls", shiny_count, 1, 500, 140.0);
                });
            }
            if ui.button("Roll shiny batch").clicked() {
                self.roll_shiny();
            }
            if !self.shiny_results.is_empty() {
                ui.add_space(SPACING_SM);
                let hits = self
                    .shiny_results
                    .iter()
                    .filter(|badge| badge.kind == RollBadgeKind::Hit)
                    .count();
                ui.label(format!(
                    "{} rolls · {} shiny hits",
                    self.shiny_results.len(),
                    hits
                ));
                show_badges(ui, &self.shiny_results);
            }
            ui.add_space(SPACING_SM);
            show_legend(
                ui,
                &[
                    (RollBadgeKind::Hit, "Shiny hit"),
                    (RollBadgeKind::Platinum, "Bonus roll (100) after a hit"),
                ],
            );
        });
    }

    fn show_cards(&mut self, ui: &mut Ui) {
        section(ui, "Card rolls", |ui| {
            ui.label(
                RichText::new(
                    "Normal card numbers always count. Shiny numbers count for shiny/platine Pokémon, and the platine number for platine Pokémon. The Dexnav window grows by one for each card number inside it.",
                )
                .weak(),
            );
            ui.add_space(SPACING_SM);
            {
                let settings = &mut self.card_settings;
                let card_count = &mut self.card_count;
                ui.horizontal_wrapped(|ui| {
                    labeled_drag_value(ui, "Normal #1", &mut settings.normal1, 1, 100, 120.0);
                    labeled_drag_value(ui, "Normal #2", &mut settings.normal2, 1, 100, 120.0);
                    labeled_drag_value(ui, "Normal #3", &mut settings.normal3, 1, 100, 120.0);
                    labeled_drag_value(ui, "Shiny #1", &mut settings.shiny1, 1, 100, 120.0);
                    labeled_drag_value(ui, "Shiny #2", &mut settings.shiny2, 1, 100, 120.0);
                    labeled_drag_value(ui, "Platine", &mut settings.platine1, 1, 100, 120.0);
                    labeled_drag_value(ui, "Card Dexnav", &mut settings.dexnav, 0, 90, 120.0);
                    labeled_drag_value(ui, "Number of rolls", card_count, 1, 500, 120.0);
                });
            }
            ui.add_space(SPACING_SM);
            let mut roll_requested = false;
            {
                let caught_is_shiny = &mut self.caught_is_shiny;
                let caught_is_platine = &mut self.caught_is_platine;
                ui.horizontal_wrapped(|ui| {
                    roll_requested = ui.button("Roll card batches").clicked();
                    ui.checkbox(caught_is_shiny, "Caught Pokémon is shiny");
                    ui.checkbox(caught_is_platine, "Caught Pokémon is platine");
                });
            }
            if roll_requested {
                self.roll_cards();
            }
            for group in &self.card_results {
                ui.add_space(SPACING_SM);
                ui.label(RichText::new(group.title.as_str()).strong());
                show_badges(ui, &group.rolls);
            }
            ui.add_space(SPACING_SM);
            show_legend(
                ui,
                &[
                    (RollBadgeKind::Hit, "Normal card"),
                    (RollBadgeKind::Shiny, "Shiny card"),
                    (RollBadgeKind::Platinum, "Platine card"),
                ],
            );
        });
    }
}

fn normalized_card_settings(mut settings: CardRollSettings) -> CardRollSettings {
    settings.normal1 = settings.normal1.clamp(1, 100);
    settings.normal2 = settings.normal2.clamp(1, 100);
    settings.normal3 = settings.normal3.clamp(1, 100);
    settings.shiny1 = settings.shiny1.clamp(1, 100);
    settings.shiny2 = settings.shiny2.clamp(1, 100);
    settings.platine1 = settings.platine1.clamp(1, 100);
    settings.dexnav = settings.dexnav.clamp(0, 90);
    settings
}

fn card_group(
    title: &str,
    rolls: Vec<i32>,
    settings: &CardRollSettings,
    can_shiny: bool,
    can_platine: bool,
) -> RollTierGroup {
    let rolls = rolls
        .into_iter()
        .map(|value| {
            let kind = match Dice::card_tier(value, settings, can_shiny, can_platine) {
                CardRollTier::Hit => RollBadgeKind::Hit,
                CardRollTier::Shiny => RollBadgeKind::Shiny,
                CardRollTier::Platinum => RollBadgeKind::Platinum,
                CardRollTier::Miss => RollBadgeKind::Neutral,
            };
            RollBadge::new(value, kind)
        })
        .collect();
    RollTierGroup {
        title: title.to_owned(),
        rolls,
    }
}

fn format_expression_details(result: &DiceExpressionResult) -> String {
    result
        .rolls
        .iter()
        .map(|roll| {
            let values = roll
                .results
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            format!("{} : ( {} ) = {}", roll.dice, values, roll.total())
        })
        .collect::<Vec<_>>()
        .join("\n")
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

fn roll_text(value: Option<i32>, sides: i32) -> String {
    value.map_or_else(|| "—".to_owned(), |value| format!("{value} / {sides}"))
}

fn labeled_drag_value(
    ui: &mut Ui,
    label: &str,
    value: &mut i32,
    minimum: i32,
    maximum: i32,
    width: f32,
) {
    ui.vertical(|ui| {
        ui.label(label);
        ui.add(
            egui::DragValue::new(value)
                .range(minimum..=maximum)
                .speed(1.0)
                .min_size(egui::vec2(width, 32.0)),
        );
    });
}

fn show_badges(ui: &mut Ui, badges: &[RollBadge]) {
    ui.horizontal_wrapped(|ui| {
        for badge in badges {
            roll_badge(ui, badge);
            ui.add_space(4.0);
        }
    });
}

fn roll_badge(ui: &mut Ui, badge: &RollBadge) {
    let colors = context_palette(ui.ctx());
    let background = badge.kind.color(&colors);
    Frame::NONE
        .fill(background)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.add_sized(
                [40.0, 20.0],
                Label::new(
                    RichText::new(badge.value.to_string())
                        .strong()
                        .color(text_on(background)),
                )
                .halign(Align::Center),
            );
        });
}

fn show_legend(ui: &mut Ui, entries: &[(RollBadgeKind, &str)]) {
    ui.horizontal_wrapped(|ui| {
        for (kind, text) in entries {
            ui.horizontal(|ui| {
                let colors = context_palette(ui.ctx());
                Frame::NONE
                    .fill(kind.color(&colors))
                    .corner_radius(CornerRadius::same(4))
                    .show(ui, |ui| {
                        ui.allocate_space(egui::vec2(14.0, 14.0));
                    });
                ui.label(*text);
            });
            ui.add_space(12.0);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    #[test]
    fn personal_settings_are_owned_and_clamped() {
        let mut page = DicePage::new();
        let other = DicePage::new();
        assert_eq!(page.shiny_number(), 1);
        assert_eq!(page.shiny_dexnav(), 0);
        assert_eq!(page.card_settings(), &CardRollSettings::default());

        page.set_shiny_number(0);
        page.set_shiny_dexnav(120);
        page.set_shiny_count(0);
        page.set_card_count(501);
        assert_eq!(page.shiny_number(), 1);
        assert_eq!(page.shiny_dexnav(), 90);
        assert_eq!(page.shiny_count(), 1);
        assert_eq!(page.card_count(), 500);
        assert_eq!(other.shiny_number(), 1);
        assert_eq!(other.card_count(), 1);

        let settings = CardRollSettings {
            normal1: 7,
            normal2: 8,
            normal3: 9,
            shiny1: 10,
            shiny2: 11,
            platine1: 12,
            dexnav: 13,
        };
        page.set_card_settings(settings.clone());
        page.set_shiny_number(42);
        page.set_shiny_dexnav(17);
        assert_eq!(page.card_settings(), &settings);
        assert_eq!(page.shiny_number(), 42);
        assert_eq!(page.shiny_dexnav(), 17);
    }

    #[test]
    fn expression_commands_keep_details_and_replace_errors() {
        let mut page = DicePage::new();
        let mut rng = StdRng::seed_from_u64(7);
        page.set_expression("2d1+1d1+4");
        page.roll_expression_with_rng(&mut rng);
        assert_eq!(page.expression_error(), None);
        assert_eq!(page.expression_result().unwrap().final_value, 7.0);
        assert_eq!(
            page.expression_details(),
            "2d1 : ( 1, 1 ) = 2\n1d1 : ( 1 ) = 1"
        );

        page.set_expression("1d6/0");
        page.roll_expression_with_rng(&mut rng);
        assert!(page.expression_result().is_none());
        assert_eq!(page.expression_error(), Some("Division by zero."));
        assert!(page.expression_details().is_empty());
    }

    #[test]
    fn encounter_and_capture_commands_store_all_results() {
        let mut page = DicePage::new();
        let mut rng = StdRng::seed_from_u64(11);
        page.roll_encounter_with_rng(&mut rng);
        assert!((1..=100).contains(&page.encounter_bracket().unwrap()));
        let count = page.encounter_count().unwrap();
        assert!((1..=20).contains(&count));
        let rule = page.encounter_rule().unwrap();
        assert!(!rule.label.is_empty());
        assert!(!rule.detail.is_empty());

        page.roll_capture_with_rng(&mut rng);
        assert!((1..=20).contains(&page.capture_accuracy().unwrap()));
        assert!((1..=100).contains(&page.capture_rate().unwrap()));
    }

    #[test]
    fn shiny_and_special_card_batches_keep_sorted_classified_results() {
        let mut page = DicePage::new();
        let mut rng = StdRng::seed_from_u64(7);
        page.set_shiny_number(50);
        page.set_shiny_dexnav(40);
        page.set_shiny_count(40);
        page.roll_shiny_with_rng(&mut rng);
        assert_eq!(page.shiny_results().len(), 40);
        let has_target = page.shiny_results().iter().any(|badge| badge.value == 50);
        let sort_keys = page
            .shiny_results()
            .iter()
            .map(|badge| i32::from(!(badge.value == 50 || (badge.value == 100 && has_target))))
            .collect::<Vec<_>>();
        assert!(sort_keys.windows(2).all(|pair| pair[0] <= pair[1]));
        assert!(page.shiny_results().iter().all(|badge| {
            badge.kind
                == if badge.value == 50 {
                    RollBadgeKind::Hit
                } else if badge.value == 100 && has_target {
                    RollBadgeKind::Platinum
                } else {
                    RollBadgeKind::Neutral
                }
        }));

        page.set_card_count(4);
        page.set_caught_is_shiny(true);
        page.roll_cards_with_rng(&mut rng);
        assert_eq!(page.card_results().len(), 3);
        assert_eq!(
            page.card_results()[0].title,
            "Platine / shiny / normal batch"
        );
        assert_eq!(page.card_results()[1].title, "Shiny / normal batch");
        assert_eq!(page.card_results()[2].title, "Normal batch");
        assert!(
            page.card_results()
                .iter()
                .all(|group| group.rolls.len() == 4)
        );

        page.set_caught_is_shiny(false);
        page.set_caught_is_platine(false);
        page.roll_cards_with_rng(&mut rng);
        assert_eq!(page.card_results().len(), 1);
        assert_eq!(page.card_results()[0].title, "Normal batch");
    }

    #[test]
    fn populated_page_renders_in_egui() {
        let mut page = DicePage::new();
        let mut rng = StdRng::seed_from_u64(19);
        page.roll_encounter_with_rng(&mut rng);
        page.roll_capture_with_rng(&mut rng);
        page.roll_expression_with_rng(&mut rng);
        page.set_shiny_count(3);
        page.roll_shiny_with_rng(&mut rng);
        page.set_card_count(3);
        page.set_caught_is_platine(true);
        page.roll_cards_with_rng(&mut rng);

        egui::__run_test_ui(|ui| {
            ui.set_max_width(1000.0);
            page.ui(ui);
        });
    }
}
