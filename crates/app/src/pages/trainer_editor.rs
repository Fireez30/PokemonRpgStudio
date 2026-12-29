//! The trainer sheet editor page (the "Edit" tab).
//!
//! The editor edits the selected [`TrainerRecord`] inside the shared
//! [`TrainerWorkspace`](super::trainers::TrainerWorkspace). It renders against
//! a local copy of the record and writes the copy back when it changed, which
//! keeps egui's immediate-mode borrows simple while the workspace tracks the
//! record as dirty for the shell to persist.

use std::rc::Rc;

use eframe::egui;
use pokemon_rpg_studio_core::models::{
    BODY_SKILLS, COMBAT_STATS, CustomSkill, MAX_POKEDOLLS, MIND_SKILLS, NamedBuff,
    ProgressionEntry, SPIRIT_SKILLS, TrainerClass, TrainerItem, TrainerRecord, TrainerStat,
};
use pokemon_rpg_studio_core::rules::{
    TRAINER_BACKGROUNDS, TRAINER_CLASSES, TRAINER_EDGES, TRAINER_GENERAL_FEATURES,
    TRAINER_STAT_POINTS, TrainerChoice, TrainerRules, find_trainer_choice,
    trainer_background_rule_text, trainer_class_specializations,
};

use super::trainers::{
    SharedTrainerWorkspace, TrainerExportFormat, TrainerExportScope, render_trainer_hp_section,
};
use crate::theme::{SPACING_SM, context_palette};
use crate::widgets::card;

/// High-level toolbar actions that need the whole workspace.
enum ToolbarAction {
    New,
    Duplicate,
    Import,
    Export(TrainerExportFormat, TrainerExportScope),
    Select(String),
}

/// The trainer sheet editor page.
pub struct TrainerEditorPage {
    workspace: SharedTrainerWorkspace,
    status: Option<String>,
    status_is_error: bool,
    pending_delete: bool,
    hp_amount: i32,
}

impl Default for TrainerEditorPage {
    fn default() -> Self {
        Self::new()
    }
}

impl TrainerEditorPage {
    pub fn new() -> Self {
        Self::with_workspace(super::trainers::TrainerWorkspace::new_shared())
    }

    pub fn with_workspace(workspace: SharedTrainerWorkspace) -> Self {
        Self {
            workspace,
            status: None,
            status_is_error: false,
            pending_delete: false,
            hp_amount: 1,
        }
    }

    pub fn workspace(&self) -> SharedTrainerWorkspace {
        Rc::clone(&self.workspace)
    }

    pub fn is_dirty(&self) -> bool {
        self.workspace.borrow().is_dirty()
    }

    fn set_status(&mut self, message: impl Into<String>, is_error: bool) {
        self.status = Some(message.into());
        self.status_is_error = is_error;
    }

    fn show_status(&mut self, ui: &mut egui::Ui) {
        let Some(status) = self.status.clone() else {
            return;
        };
        let colors = context_palette(ui.ctx());
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let color = if self.status_is_error {
                    colors.error
                } else {
                    colors.success
                };
                ui.label(egui::RichText::new(status).color(color));
                if ui.small_button("Dismiss").clicked() {
                    self.status = None;
                }
            });
        });
        ui.add_space(SPACING_SM);
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        self.show_status(ui);

        let (records, selected_id) = {
            let mut workspace = self.workspace.borrow_mut();
            workspace.ensure_selection();
            (
                workspace
                    .records_by_group()
                    .into_iter()
                    .map(|record| (record.id.clone(), record.display_name()))
                    .collect::<Vec<_>>(),
                workspace.selected_id().map(str::to_owned),
            )
        };

        // Toolbar.
        let mut actions = Vec::new();
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Edit trainers").heading().strong());
            if ui.button("+ New trainer").clicked() {
                actions.push(ToolbarAction::New);
            }
            if ui
                .add_enabled(selected_id.is_some(), egui::Button::new("Duplicate"))
                .clicked()
            {
                actions.push(ToolbarAction::Duplicate);
            }
            if ui.button("Import…").clicked() {
                actions.push(ToolbarAction::Import);
            }
            ui.menu_button("Export ▾", |ui| {
                if ui.button("Export selected JSON…").clicked() {
                    actions.push(ToolbarAction::Export(
                        TrainerExportFormat::Json,
                        TrainerExportScope::Selected,
                    ));
                }
                if ui.button("Export selected Markdown…").clicked() {
                    actions.push(ToolbarAction::Export(
                        TrainerExportFormat::Markdown,
                        TrainerExportScope::Selected,
                    ));
                }
                if ui.button("Export all JSON…").clicked() {
                    actions.push(ToolbarAction::Export(
                        TrainerExportFormat::Json,
                        TrainerExportScope::All,
                    ));
                }
            });
            if ui
                .add_enabled(selected_id.is_some(), egui::Button::new("Delete"))
                .clicked()
            {
                self.pending_delete = true;
            }
        });
        ui.add_space(SPACING_SM);

        // Trainer selector.
        if !records.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label("Trainer");
                let current = selected_id
                    .as_deref()
                    .and_then(|id| records.iter().find(|(rid, _)| rid == id))
                    .map(|(_, name)| name.clone())
                    .unwrap_or_else(|| "Select…".to_owned());
                egui::ComboBox::from_id_salt("trainer_editor_selector")
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        for (id, name) in &records {
                            if ui
                                .selectable_label(selected_id.as_deref() == Some(id), name)
                                .clicked()
                            {
                                actions.push(ToolbarAction::Select(id.clone()));
                            }
                        }
                    });
            });
            ui.add_space(SPACING_SM);
        }

        for action in actions {
            self.apply_toolbar(action);
        }

        if self.pending_delete {
            self.show_delete_confirmation(ui);
        }

        let original = self.workspace.borrow().selected_record().cloned();
        let Some(original) = original else {
            card(ui, |ui| {
                ui.label("No trainer selected.");
                ui.add_space(SPACING_SM);
                if ui.button("+ New trainer").clicked() {
                    self.apply_toolbar(ToolbarAction::New);
                }
            });
            return;
        };

        // Edit a local copy; write it back when it changed.
        let groups = self.workspace.borrow().groups();
        let mut working = original.clone();
        let hp_message = render_editor(ui, &mut working, &groups, &mut self.hp_amount);
        if working != original {
            let mut workspace = self.workspace.borrow_mut();
            if let Some(record) = workspace.selected_record_mut() {
                *record = working;
            }
        }
        if let Some(message) = hp_message {
            self.set_status(message, false);
        }
    }

    fn apply_toolbar(&mut self, action: ToolbarAction) {
        match action {
            ToolbarAction::New => {
                self.workspace.borrow_mut().new_trainer();
                self.set_status("Created a new trainer.", false);
            }
            ToolbarAction::Duplicate => {
                let id = self.workspace.borrow().selected_id().map(str::to_owned);
                if let Some(id) = id {
                    let result = self.workspace.borrow_mut().duplicate_trainer(&id);
                    match result {
                        Ok(_) => self.set_status("Duplicated the trainer.", false),
                        Err(error) => self.set_status(error.to_string(), true),
                    }
                }
            }
            ToolbarAction::Select(id) => {
                self.workspace.borrow_mut().select_record(&id);
            }
            ToolbarAction::Import => self.import_dialog(),
            ToolbarAction::Export(format, scope) => self.export_dialog(format, scope),
        }
    }

    fn show_delete_confirmation(&mut self, ui: &mut egui::Ui) {
        let name = self
            .workspace
            .borrow()
            .selected_record()
            .map(|record| record.display_name())
            .unwrap_or_else(|| "this trainer".to_owned());
        let colors = context_palette(ui.ctx());
        card(ui, |ui| {
            ui.label(
                egui::RichText::new(format!("Delete “{name}”? This cannot be undone."))
                    .color(colors.error)
                    .strong(),
            );
            ui.add_space(SPACING_SM);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Delete permanently").clicked() {
                    let id = self.workspace.borrow().selected_id().map(str::to_owned);
                    if let Some(id) = id {
                        self.workspace.borrow_mut().delete_trainer(&id);
                    }
                    self.pending_delete = false;
                    self.set_status(
                        "Trainer deleted; the file is removed on the next save.",
                        false,
                    );
                }
                if ui.button("Cancel").clicked() {
                    self.pending_delete = false;
                }
            });
        });
        ui.add_space(SPACING_SM);
    }

    fn import_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Import trainers (.json)")
            .add_filter("JSON", &["json"])
            .pick_file()
        else {
            return;
        };
        let result = std::fs::read_to_string(&path)
            .map_err(|error| format!("Could not read the file: {error}"))
            .and_then(|json| {
                self.workspace
                    .borrow_mut()
                    .import_json(&json)
                    .map_err(|error| error.to_string())
            });
        match result {
            Ok(report) => {
                let mut message = format!("Imported {} trainer(s).", report.len());
                if !report.warnings.is_empty() {
                    message.push_str(&format!(" Warnings: {}", report.warnings.join(" | ")));
                }
                self.set_status(message, false);
            }
            Err(error) => self.set_status(error, true),
        }
    }

    fn export_dialog(&mut self, format: TrainerExportFormat, scope: TrainerExportScope) {
        let (result, suggested_name) = {
            let workspace = self.workspace.borrow();
            let suggested = match scope {
                TrainerExportScope::Selected => workspace
                    .selected_record()
                    .map(|record| safe_file_name(&record.display_name())),
                TrainerExportScope::All => Some("trainers".to_owned()),
            }
            .unwrap_or_else(|| "trainer".to_owned());
            let result = match format {
                TrainerExportFormat::Json => workspace.export_json(scope),
                TrainerExportFormat::Markdown => workspace.export_markdown(),
            };
            (result, suggested)
        };
        let contents = match result {
            Ok(contents) => contents,
            Err(error) => {
                self.set_status(error.to_string(), true);
                return;
            }
        };
        let Some(path) = rfd::FileDialog::new()
            .set_title(format!("Export trainer as {}", format.label()))
            .set_file_name(format!("{suggested_name}.{}", format.extension()))
            .add_filter(format.label(), &[format.extension()])
            .save_file()
        else {
            return;
        };
        match std::fs::write(&path, contents.as_bytes()) {
            Ok(()) => self.set_status(
                format!("Exported {} to {}.", format.label(), path.display()),
                false,
            ),
            Err(error) => {
                self.set_status(format!("Could not write {}: {error}", path.display()), true)
            }
        }
    }
}

/// Sanitize a name for use as a file stem.
fn safe_file_name(name: &str) -> String {
    let sanitized: String = name
        .chars()
        .map(|character| match character {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            other => other,
        })
        .collect();
    let trimmed = sanitized.trim();
    if trimmed.is_empty() {
        "trainer".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Wide editors use two full-height columns; narrower windows keep one column.
const TRAINER_EDITOR_TWO_COLUMN_MIN_WIDTH: f32 = 1_000.0;

fn trainer_editor_uses_two_columns(available_width: f32) -> bool {
    available_width >= TRAINER_EDITOR_TWO_COLUMN_MIN_WIDTH
}

/// Identity, skills, derived values, and play controls form the primary column.
fn render_editor_primary_sections(
    ui: &mut egui::Ui,
    record: &mut TrainerRecord,
    groups: &[String],
    hp_amount: &mut i32,
) -> Option<String> {
    render_identity_section(ui, record, groups);
    ui.add_space(SPACING_SM);
    render_skills_section(ui, record);
    ui.add_space(SPACING_SM);
    render_level_section(ui, record);
    ui.add_space(SPACING_SM);
    render_trainer_hp_section(ui, record, hp_amount)
}

/// Creation, equipment, progression, and notes form the secondary column.
fn render_editor_secondary_sections(ui: &mut egui::Ui, record: &mut TrainerRecord) {
    render_stats_section(ui, record);
    ui.add_space(SPACING_SM);
    render_initial_stats_section(ui, record);
    ui.add_space(SPACING_SM);
    render_equipment_section(ui, record);
    ui.add_space(SPACING_SM);
    render_edges_features_section(ui, record);
    ui.add_space(SPACING_SM);
    render_classes_section(ui, record);
    ui.add_space(SPACING_SM);
    render_items_section(ui, record);
    ui.add_space(SPACING_SM);
    render_progression_section(ui, record);
    ui.add_space(SPACING_SM);
    render_notes_section(ui, record);
    ui.add_space(SPACING_SM);
}

/// Render every editor section against the working copy of the record.
fn render_editor(
    ui: &mut egui::Ui,
    record: &mut TrainerRecord,
    groups: &[String],
    hp_amount: &mut i32,
) -> Option<String> {
    if trainer_editor_uses_two_columns(ui.available_width()) {
        let mut hp_message = None;
        ui.columns(2, |columns| {
            hp_message = render_editor_primary_sections(&mut columns[0], record, groups, hp_amount);
            render_editor_secondary_sections(&mut columns[1], record);
        });
        hp_message
    } else {
        ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
            let hp_message = render_editor_primary_sections(ui, record, groups, hp_amount);
            render_editor_secondary_sections(ui, record);
            hp_message
        })
        .inner
    }
}

fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.label(egui::RichText::new(title).size(17.0).strong());
    ui.add_space(SPACING_SM);
}

fn render_identity_section(ui: &mut egui::Ui, record: &mut TrainerRecord, groups: &[String]) {
    card(ui, |ui| {
        section_title(ui, "Identity");
        egui::Grid::new("trainer_edit_identity")
            .num_columns(2)
            .spacing(egui::vec2(12.0, 6.0))
            .show(ui, |ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut record.name).desired_width(260.0));
                ui.end_row();
                ui.label("Group");
                ui.horizontal(|ui| {
                    ui.add_sized(
                        egui::vec2(220.0, 28.0),
                        egui::TextEdit::singleline(&mut record.folder)
                            .hint_text("New or existing group"),
                    );
                    egui::ComboBox::from_id_salt("trainer_edit_group_picker")
                        .selected_text("Existing…")
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(record.folder.trim().is_empty(), "Ungrouped")
                                .clicked()
                            {
                                record.folder.clear();
                            }
                            for group in groups {
                                if ui
                                    .selectable_label(
                                        record.folder.as_str() == group.as_str(),
                                        group,
                                    )
                                    .clicked()
                                {
                                    record.folder = group.clone();
                                }
                            }
                        });
                });
                ui.end_row();
                ui.label("Gender");
                ui.add(egui::TextEdit::singleline(&mut record.gender).desired_width(160.0));
                ui.end_row();
                ui.label("Age");
                ui.add(egui::DragValue::new(&mut record.age).range(0..=200));
                ui.end_row();
                ui.label("Height");
                ui.add(egui::TextEdit::singleline(&mut record.height).desired_width(160.0));
                ui.end_row();
                ui.label("Weight");
                ui.add(egui::TextEdit::singleline(&mut record.weight).desired_width(160.0));
                ui.end_row();
                ui.label("Background");
                rulebook_picker(
                    ui,
                    egui::Id::unique("trainer_edit_background"),
                    &mut record.background,
                    &[TRAINER_BACKGROUNDS],
                    "Custom / homebrew background",
                    260.0,
                );
                ui.end_row();
                ui.label("Background buffs");
                ui.add(
                    egui::TextEdit::multiline(&mut record.background_buffs)
                        .hint_text("Chosen rank ups/downs or custom buffs")
                        .desired_rows(2)
                        .desired_width(320.0),
                );
                ui.end_row();
                ui.label("PokeDolls");
                ui.add(egui::DragValue::new(&mut record.pokedolls).range(0..=MAX_POKEDOLLS));
                ui.end_row();
                ui.label("Pokemon Shiny Roll");
                ui.add(egui::DragValue::new(&mut record.pokemon_shiny_roll).range(0..=100));
                ui.end_row();
            });
        if let Some(rule_text) = trainer_background_rule_text(&record.background) {
            ui.add_space(SPACING_SM);
            ui.label(
                egui::RichText::new("Sample background rules (PDF p. 14)")
                    .small()
                    .strong(),
            );
            ui.add(egui::Label::new(egui::RichText::new(rule_text).small().weak()).wrap());
            let button_text = if record.background_buffs.trim().is_empty() {
                "Use rule text as buffs"
            } else {
                "Replace buffs with rule text"
            };
            if ui.small_button(button_text).clicked() {
                // Backgrounds can offer alternatives (for example Athletics or
                // Stealth), so copy the rules only on this explicit action and
                // never change the skill maps behind the user's back.
                record.background_buffs = rule_text.to_owned();
            }
        }
        ui.add_space(SPACING_SM);
        ui.label("Description");
        ui.add(
            egui::TextEdit::multiline(&mut record.description)
                .desired_rows(2)
                .desired_width(ui.available_width().max(200.0)),
        );
        ui.add_space(SPACING_SM);
        render_roll_list(ui, "Card rolls", &mut record.card_rolls, 3);
        render_roll_list(ui, "Card shiny rolls", &mut record.card_shiny_rolls, 2);
    });
}

fn render_roll_list(ui: &mut egui::Ui, label: &str, rolls: &mut Vec<i32>, max: usize) {
    ui.horizontal_wrapped(|ui| {
        ui.label(label);
        let mut remove = None;
        for (index, roll) in rolls.iter_mut().enumerate() {
            ui.add(
                egui::DragValue::new(roll)
                    .range(0..=100)
                    .min_size(egui::vec2(64.0, 28.0)),
            );
            if ui.small_button("✕").clicked() {
                remove = Some(index);
            }
        }
        if let Some(index) = remove {
            rolls.remove(index);
        }
        if rolls.len() < max && ui.small_button("+").clicked() {
            rolls.push(0);
        }
        ui.label(egui::RichText::new("/100 each").small().weak());
    });
}

fn render_skills_section(ui: &mut egui::Ui, record: &mut TrainerRecord) {
    card(ui, |ui| {
        section_title(ui, "Skills");
        for (title, skills) in [
            ("Body", &BODY_SKILLS[..]),
            ("Mind", &MIND_SKILLS[..]),
            ("Spirit", &SPIRIT_SKILLS[..]),
        ] {
            ui.label(egui::RichText::new(title).strong());
            egui::Grid::new(format!("trainer_edit_skills_{title}"))
                .num_columns(6)
                .spacing(egui::vec2(6.0, 4.0))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Skill").strong());
                    ui.label(egui::RichText::new("Init rank").strong());
                    ui.label(egui::RichText::new("Init mod").strong());
                    ui.label(egui::RichText::new("Rank").strong());
                    ui.label(egui::RichText::new("Mod").strong());
                    ui.label(egui::RichText::new("Final roll").strong());
                    ui.end_row();
                    for skill in skills {
                        let initial = record
                            .skills_initial
                            .entry((*skill).to_owned())
                            .or_default();
                        let current = record
                            .skills_current
                            .entry((*skill).to_owned())
                            .or_default();
                        ui.label(*skill);
                        ui.add(
                            egui::DragValue::new(&mut initial.rank)
                                .range(1..=8)
                                .min_size(egui::vec2(48.0, 28.0)),
                        );
                        ui.add(
                            egui::DragValue::new(&mut initial.modifier)
                                .range(-9..=9)
                                .min_size(egui::vec2(48.0, 28.0)),
                        );
                        ui.add(
                            egui::DragValue::new(&mut current.rank)
                                .range(1..=8)
                                .min_size(egui::vec2(48.0, 28.0)),
                        );
                        ui.add(
                            egui::DragValue::new(&mut current.modifier)
                                .range(-9..=9)
                                .min_size(egui::vec2(48.0, 28.0)),
                        );
                        ui.label(
                            egui::RichText::new(current.dice_text())
                                .size(20.0)
                                .strong()
                                .monospace(),
                        );
                        ui.end_row();
                    }
                });
            ui.add_space(SPACING_SM);
        }

        ui.separator();
        ui.add_space(SPACING_SM);
        ui.label(egui::RichText::new("Custom Skills").strong());
        let mut remove = None;
        ui.label(
            egui::RichText::new("Name · initial rank/mod · current rank/mod · final roll")
                .small()
                .weak(),
        );
        for (index, skill) in record.custom_skills.iter_mut().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.add_sized(
                    egui::vec2(160.0, 28.0),
                    egui::TextEdit::singleline(&mut skill.name).hint_text("Custom skill name"),
                );
                ui.label(egui::RichText::new("Init").small().weak());
                ui.add(
                    egui::DragValue::new(&mut skill.initial.rank)
                        .range(1..=8)
                        .min_size(egui::vec2(48.0, 28.0)),
                );
                ui.add(
                    egui::DragValue::new(&mut skill.initial.modifier)
                        .range(-9..=9)
                        .min_size(egui::vec2(48.0, 28.0)),
                );
                ui.label(egui::RichText::new("Now").small().weak());
                ui.add(
                    egui::DragValue::new(&mut skill.current.rank)
                        .range(1..=8)
                        .min_size(egui::vec2(48.0, 28.0)),
                );
                ui.add(
                    egui::DragValue::new(&mut skill.current.modifier)
                        .range(-9..=9)
                        .min_size(egui::vec2(48.0, 28.0)),
                );
                ui.label(
                    egui::RichText::new(skill.current.dice_text())
                        .size(20.0)
                        .strong()
                        .monospace(),
                );
                if ui.small_button("✕").clicked() {
                    remove = Some(index);
                }
            });
            ui.add_space(4.0);
        }
        if let Some(index) = remove {
            record.custom_skills.remove(index);
        }
        if record.custom_skills.is_empty() {
            ui.label(egui::RichText::new("No custom skills yet.").small().weak());
        }
        if ui.button("+ Add custom skill").clicked() {
            record.custom_skills.push(CustomSkill::default());
        }
    });
}

fn render_level_section(ui: &mut egui::Ui, record: &mut TrainerRecord) {
    card(ui, |ui| {
        section_title(ui, "Level & Action Points");
        egui::Grid::new("trainer_edit_level")
            .num_columns(2)
            .spacing(egui::vec2(12.0, 6.0))
            .show(ui, |ui| {
                ui.label("Level");
                ui.add(
                    egui::DragValue::new(&mut record.level)
                        .range(0.0..=100.0)
                        .speed(0.1)
                        .fixed_decimals(1),
                );
                ui.end_row();
                ui.label("EXP");
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut record.experience).range(0..=999999));
                    ui.label("/");
                    ui.add(egui::DragValue::new(&mut record.experience_max).range(0..=999999));
                });
                ui.end_row();
                ui.label("Action Points max");
                ui.add(egui::DragValue::new(&mut record.ap_max).range(0..=999_999));
                ui.end_row();
                ui.label("Action Points current");
                ui.horizontal(|ui| {
                    let mut current = record.ap_current.unwrap_or(record.ap_max);
                    if ui
                        .add(egui::DragValue::new(&mut current).range(0..=999_999))
                        .changed()
                    {
                        record.ap_current = Some(current);
                    }
                    if ui
                        .small_button("Clear")
                        .on_hover_text("Clear the current AP override and use max AP")
                        .clicked()
                    {
                        record.ap_current = None;
                    }
                });
                ui.end_row();
            });
        ui.add_space(SPACING_SM);
        section_title(ui, "Capabilities");
        capability_i32(
            ui,
            "Physical Evasion",
            TrainerRules::computed_phy_evade(record),
            &mut record.phy_evade,
        );
        capability_i32(
            ui,
            "Special Evasion",
            TrainerRules::computed_spec_evade(record),
            &mut record.spec_evade,
        );
        capability_i32(
            ui,
            "Speed Evasion",
            TrainerRules::computed_spd_evade(record),
            &mut record.spd_evade,
        );
        capability_f64(
            ui,
            "Overland",
            TrainerRules::computed_overland(record),
            &mut record.overland,
        );
        capability_f64(
            ui,
            "Swim",
            TrainerRules::computed_swim(record),
            &mut record.swim,
        );
        capability_i32(
            ui,
            "Power",
            TrainerRules::computed_power(record),
            &mut record.power,
        );
        capability_i32(
            ui,
            "Throwing Range",
            TrainerRules::computed_throwing_range(record),
            &mut record.throwing_range,
        );
        capability_f64(
            ui,
            "Jump Long",
            TrainerRules::computed_jump_long(record),
            &mut record.jump_long,
        );
        capability_f64(
            ui,
            "Jump High",
            TrainerRules::computed_jump_high(record),
            &mut record.jump_high,
        );
    });
}

/// Render one large numeric input without changing the surrounding button text.
fn big_drag_value(
    ui: &mut egui::Ui,
    add: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> egui::Response {
    ui.scope(|ui| {
        ui.style_mut().text_styles.insert(
            egui::TextStyle::Button,
            egui::FontId::new(20.0, egui::FontFamily::Monospace),
        );
        add(ui)
    })
    .inner
}

/// A large capability value that becomes manual when edited and returns to the
/// computed value when the Auto button is pressed.
fn capability_i32(ui: &mut egui::Ui, label: &str, computed: i32, value: &mut Option<i32>) {
    let mut current = value.unwrap_or(computed);
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new(label).strong());
        let response = big_drag_value(ui, |ui| {
            ui.add(
                egui::DragValue::new(&mut current)
                    .range(0..=1_000_000)
                    .min_size(egui::vec2(96.0, 40.0)),
            )
        });
        if response.changed() {
            *value = Some(current);
        }
        if ui.button("Auto").clicked() {
            *value = None;
        }
        if value.is_some() {
            ui.label(egui::RichText::new("manual").small().weak());
        } else {
            ui.label(
                egui::RichText::new(format!("auto {computed}"))
                    .small()
                    .weak(),
            );
        }
    });
    ui.add_space(4.0);
}

/// Floating-point variant of [`capability_i32`].
fn capability_f64(ui: &mut egui::Ui, label: &str, computed: f64, value: &mut Option<f64>) {
    let mut current = value.unwrap_or(computed);
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new(label).strong());
        let response = big_drag_value(ui, |ui| {
            ui.add(
                egui::DragValue::new(&mut current)
                    .range(0.0..=1_000_000.0)
                    .speed(0.1)
                    .fixed_decimals(2)
                    .min_size(egui::vec2(110.0, 40.0)),
            )
        });
        if response.changed() {
            *value = Some(current);
        }
        if ui.button("Auto").clicked() {
            *value = None;
        }
        if value.is_some() {
            ui.label(egui::RichText::new("manual").small().weak());
        } else {
            ui.label(
                egui::RichText::new(format!("auto {computed:.2}"))
                    .small()
                    .weak(),
            );
        }
    });
    ui.add_space(4.0);
}

fn render_stat_derived_values(ui: &mut egui::Ui, value: &mut TrainerStat) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Final").small().weak());
        ui.label(
            egui::RichText::new(format!("{}", value.effective_max()))
                .size(20.0)
                .strong()
                .monospace(),
        );
    });
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Current").small().weak());
        let mut current = value.current_or_max();
        if ui
            .add(
                egui::DragValue::new(&mut current)
                    .range(0..=999)
                    .min_size(egui::vec2(64.0, 28.0)),
            )
            .changed()
        {
            value.current = Some(current);
        }
    });
}

fn render_stats_section(ui: &mut egui::Ui, record: &mut TrainerRecord) {
    card(ui, |ui| {
        section_title(ui, "Current Stats");
        ui.label(
            egui::RichText::new("Base max · bonus · final max · current value")
                .small()
                .weak(),
        );
        ui.add_space(SPACING_SM);
        // Below this width, give final/current their own row instead of letting
        // the complete editor row force the card beyond its available width.
        let split_derived = ui.available_width() < 480.0;
        for stat in COMBAT_STATS {
            let value = record.stats.entry(stat.to_owned()).or_default();
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(stat).size(16.0).strong());
                // Keep each label with its control when the narrow row wraps.
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Max").small().weak());
                    ui.add(
                        egui::DragValue::new(&mut value.max)
                            .range(0..=999)
                            .min_size(egui::vec2(64.0, 28.0)),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Bonus").small().weak());
                    ui.add(
                        egui::DragValue::new(&mut value.bonus)
                            .range(-999..=999)
                            .min_size(egui::vec2(64.0, 28.0)),
                    );
                    if ui
                        .add_enabled(value.bonus != 0, egui::Button::new("Clear"))
                        .on_hover_text("Reset this stat's bonus to 0")
                        .clicked()
                    {
                        value.bonus = 0;
                    }
                });
                if !split_derived {
                    render_stat_derived_values(ui, value);
                }
            });
            if split_derived {
                ui.horizontal_wrapped(|ui| render_stat_derived_values(ui, value));
            }
            ui.horizontal_wrapped(|ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Note").small().weak());
                    ui.add(
                        egui::TextEdit::singleline(&mut value.note)
                            .hint_text("Custom note (kept for compatibility)")
                            .desired_width(260.0),
                    );
                });
            });
            ui.add_space(6.0);
        }
        ui.add(
            egui::Label::new(
                egui::RichText::new(
                    "Bonuses are added to base max and included in derived HP and evasion.",
                )
                .small()
                .weak(),
            )
            .wrap(),
        );
    });
}

fn render_initial_stats_section(ui: &mut egui::Ui, record: &mut TrainerRecord) {
    card(ui, |ui| {
        section_title(ui, "Initial Stats (character creation)");
        egui::Grid::new("trainer_edit_initial_stats")
            .num_columns(3)
            .spacing(egui::vec2(8.0, 4.0))
            .show(ui, |ui| {
                ui.label(egui::RichText::new("Stat").strong());
                ui.label(egui::RichText::new("Initial").strong());
                ui.label(egui::RichText::new("Buff").strong());
                ui.end_row();
                for stat in COMBAT_STATS {
                    let value = record.initial_stats.entry(stat.to_owned()).or_default();
                    ui.label(stat);
                    ui.add(
                        egui::DragValue::new(&mut value.value)
                            .range(0..=999)
                            .min_size(egui::vec2(64.0, 28.0)),
                    );
                    ui.add(
                        egui::DragValue::new(&mut value.buff)
                            .range(-99..=99)
                            .min_size(egui::vec2(64.0, 28.0)),
                    );
                    ui.end_row();
                }
            });
    });
}

fn render_equipment_section(ui: &mut egui::Ui, record: &mut TrainerRecord) {
    card(ui, |ui| {
        section_title(ui, "Equipment");
        egui::Grid::new("trainer_edit_equipment")
            .num_columns(2)
            .spacing(egui::vec2(12.0, 6.0))
            .show(ui, |ui| {
                for (label, slot) in [
                    ("Head", &mut record.equipment.head),
                    ("Body", &mut record.equipment.body),
                    ("Main hand", &mut record.equipment.main_hand),
                    ("Off hand", &mut record.equipment.off_hand),
                    ("Feet", &mut record.equipment.feet),
                    ("Accessory", &mut record.equipment.accessory),
                ] {
                    ui.label(label);
                    ui.add(egui::TextEdit::singleline(slot).desired_width(280.0));
                    ui.end_row();
                }
            });
    });
}

fn render_edges_features_section(ui: &mut egui::Ui, record: &mut TrainerRecord) {
    card(ui, |ui| {
        section_title(ui, "Edges, Features & Abilities");
        ui.add(
            egui::Label::new(
                egui::RichText::new(
                    "Rulebook pickers include Custom / homebrew… for skill choices, qualifiers, and GM content.",
                )
                .small()
                .weak(),
            )
            .wrap(),
        );
        ui.add_space(SPACING_SM);
        edit_string_list(
            ui,
            "trainer_initial_edges",
            "Initial Edges",
            &mut record.initial_edges,
            &[TRAINER_EDGES],
        );
        ui.add_space(SPACING_SM);
        edit_string_list(
            ui,
            "trainer_initial_features",
            "Initial Features",
            &mut record.initial_features,
            &[TRAINER_GENERAL_FEATURES, TRAINER_CLASSES],
        );
        ui.add_space(SPACING_SM);
        edit_named_buff_list(
            ui,
            "trainer_final_edges",
            "Final Edges",
            &mut record.final_edges,
            Some(&[TRAINER_EDGES]),
        );
        ui.add_space(SPACING_SM);
        edit_named_buff_list(
            ui,
            "trainer_final_features",
            "Final Features",
            &mut record.final_features,
            Some(&[TRAINER_GENERAL_FEATURES, TRAINER_CLASSES]),
        );
        ui.add_space(SPACING_SM);
        edit_named_buff_list(
            ui,
            "trainer_abilities",
            "Abilities",
            &mut record.abilities,
            None,
        );
    });
}

fn render_classes_section(ui: &mut egui::Ui, record: &mut TrainerRecord) {
    card(ui, |ui| {
        section_title(ui, "Classes");
        let mut remove = None;
        for (index, class) in record.classes.iter_mut().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(format!("Class {}", index + 1)).strong());
                rulebook_picker(
                    ui,
                    egui::Id::unique(("trainer_class_name", index)),
                    &mut class.name,
                    &[TRAINER_CLASSES],
                    "Custom / homebrew class",
                    220.0,
                );
                if ui.small_button("✕").clicked() {
                    remove = Some(index);
                }
            });
            let specialization_choices = trainer_class_specializations(&class.name);
            if !specialization_choices.is_empty() || !class.specialization.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Specialization");
                    if specialization_choices.is_empty() {
                        // A custom class can still carry an imported or
                        // homebrew specialization even without a fixed list.
                        ui.add(
                            egui::TextEdit::singleline(&mut class.specialization)
                                .hint_text("Custom specialization")
                                .desired_width(220.0),
                        );
                    } else {
                        rulebook_picker(
                            ui,
                            egui::Id::unique(("trainer_class_specialization", index)),
                            &mut class.specialization,
                            &[specialization_choices],
                            "Custom / homebrew specialization",
                            220.0,
                        );
                    }
                });
                let note = match class.name.as_str() {
                    "Stat Ace" => Some("May be taken again with a different stat."),
                    "Style Expert" => Some("May be taken again with a different Contest stat."),
                    "Type Ace" => Some("Each repeated Type Ace must choose a different type."),
                    "Researcher" => Some(
                        "Choose two fields; use Custom / homebrew… to record both or alternate source wording.",
                    ),
                    "Survivalist" => Some(
                        "Analogous terrains may be allowed by the GM; use Custom / homebrew… for them.",
                    ),
                    _ => None,
                };
                if let Some(note) = note {
                    ui.add(egui::Label::new(egui::RichText::new(note).small().weak()).wrap());
                }
                ui.add_space(SPACING_SM);
            }
            ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        "Class features depend on the class and specialization; enter rulebook or homebrew names.",
                    )
                    .small()
                    .weak(),
                )
                .wrap(),
            );
            edit_named_buff_list(
                ui,
                &format!("trainer_class_{index}_features"),
                "Class features",
                &mut class.features,
                None,
            );
            ui.add_space(SPACING_SM);
            ui.separator();
            ui.add_space(SPACING_SM);
        }
        if let Some(index) = remove {
            record.classes.remove(index);
        }
        if ui.button("+ Add class").clicked() {
            record.classes.push(TrainerClass::default());
        }
    });
}

fn render_items_section(ui: &mut egui::Ui, record: &mut TrainerRecord) {
    card(ui, |ui| {
        section_title(ui, "Items");
        let mut remove = None;
        for (index, item) in record.items.iter_mut().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut item.name)
                        .hint_text("Item")
                        .desired_width(180.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut item.effect)
                        .hint_text("Effect")
                        .desired_width(240.0),
                );
                ui.add(
                    egui::DragValue::new(&mut item.quantity)
                        .range(0..=9999)
                        .min_size(egui::vec2(64.0, 28.0)),
                );
                if ui.small_button("✕").clicked() {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            record.items.remove(index);
        }
        if ui.button("+ Add item").clicked() {
            record.items.push(TrainerItem::default());
        }
    });
}

fn render_progression_section(ui: &mut egui::Ui, record: &mut TrainerRecord) {
    card(ui, |ui| {
        section_title(ui, "Progression");
        let mut remove = None;
        for (index, entry) in record.progression.iter_mut().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::DragValue::new(&mut entry.level)
                        .range(1..=100)
                        .min_size(egui::vec2(64.0, 28.0)),
                );
                rulebook_picker(
                    ui,
                    egui::Id::unique(("trainer_progression_edge", index)),
                    &mut entry.edge_feature,
                    &[TRAINER_EDGES, TRAINER_GENERAL_FEATURES, TRAINER_CLASSES],
                    "Custom edge / feature or qualified choice",
                    240.0,
                );
                rulebook_picker(
                    ui,
                    egui::Id::unique(("trainer_progression_stat", index)),
                    &mut entry.stat_points,
                    &[TRAINER_STAT_POINTS],
                    "Custom stat-point notation",
                    140.0,
                );
                if ui.small_button("✕").clicked() {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            record.progression.remove(index);
        }
        if ui.button("+ Add level").clicked() {
            let next_level = record
                .progression
                .last()
                .map(|entry| entry.level + 1)
                .unwrap_or(2);
            record.progression.push(ProgressionEntry {
                level: next_level,
                ..ProgressionEntry::default()
            });
        }
    });
}

fn render_notes_section(ui: &mut egui::Ui, record: &mut TrainerRecord) {
    card(ui, |ui| {
        section_title(ui, "Notes");
        ui.add(
            egui::TextEdit::multiline(&mut record.notes)
                .desired_rows(6)
                .desired_width(ui.available_width().max(200.0)),
        );
    });
}

/// A rulebook-backed string editor with an explicit custom/homebrew mode.
///
/// The persisted value is never normalized or rejected. Unknown imported values
/// therefore open directly in custom mode, while canonical choices can be
/// searched and selected without making the JSON format depend on these lists.
fn rulebook_picker(
    ui: &mut egui::Ui,
    id: egui::Id,
    value: &mut String,
    groups: &[&[TrainerChoice]],
    hint: &str,
    width: f32,
) -> egui::Response {
    const CUSTOM_LABEL: &str = "Custom / homebrew…";

    let custom_mode_id = egui::Id::unique((id, "custom_mode"));
    let search_id = egui::Id::unique((id, "search"));
    let known = find_trainer_choice(groups, value.as_str()).is_some();
    let custom_mode = ui
        .data(|data| data.get_temp::<bool>(custom_mode_id))
        .unwrap_or(false)
        || (!known && !value.trim().is_empty());
    let selected_text = if custom_mode {
        CUSTOM_LABEL.to_owned()
    } else if value.trim().is_empty() {
        "Select…".to_owned()
    } else {
        value.clone()
    };

    let mut combo_response = None;
    ui.vertical(|ui| {
        let combo = egui::ComboBox::from_id_salt(id)
            .selected_text(selected_text)
            .width(width)
            // The ComboBox owns the popup's only scroll region. A taller menu
            // keeps the search, custom action, and several choices visible.
            .height(460.0)
            .show_ui(ui, |ui| {
                // The popup is rebuilt every frame, so keep its search text in
                // egui's temporary memory rather than in the trainer record.
                let mut search = ui
                    .data(|data| data.get_temp::<String>(search_id))
                    .unwrap_or_default();
                let search_response = ui.add(
                    egui::TextEdit::singleline(&mut search)
                        .hint_text("Search rulebook choices…")
                        .desired_width(width),
                );
                if search_response.changed() {
                    ui.data_mut(|data| data.insert_temp(search_id, search.clone()));
                }
                search_response.request_focus();

                let needle = search.trim().to_lowercase();
                ui.separator();
                if ui.selectable_label(custom_mode, CUSTOM_LABEL).clicked() {
                    // Keep the current text so switching to custom mode never
                    // destroys a canonical or imported value by itself.
                    ui.data_mut(|data| data.insert_temp(custom_mode_id, true));
                }
                ui.separator();

                // Do not nest another ScrollArea here: ComboBox already owns
                // one, and nested scrolling pushes trailing actions after the
                // list's full (unclipped) content height.
                let mut shown = 0usize;
                let mut category = "";
                for choice in groups.iter().flat_map(|group| group.iter()) {
                    if !needle.is_empty() && !choice.name.to_lowercase().contains(needle.as_str()) {
                        continue;
                    }
                    if needle.is_empty() && choice.category != category {
                        if shown > 0 {
                            ui.separator();
                        }
                        ui.label(egui::RichText::new(choice.category).small().strong());
                        category = choice.category;
                    }
                    shown += 1;
                    let selected = !custom_mode && value.as_str() == choice.name;
                    if ui.selectable_label(selected, choice.name).clicked() {
                        if value.as_str() != choice.name {
                            *value = choice.name.to_owned();
                        }
                        ui.data_mut(|data| {
                            data.insert_temp(custom_mode_id, false);
                            data.insert_temp(search_id, String::new());
                        });
                    }
                }
                if shown == 0 {
                    ui.label(egui::RichText::new("No matching choice.").weak());
                }
            });
        combo_response = Some(combo.response);

        if custom_mode {
            ui.add(
                egui::TextEdit::singleline(value)
                    .hint_text(hint)
                    .desired_width(width),
            );
        }
    });
    combo_response.expect("the combo box button is always rendered")
}

/// Edit a simple list of rulebook-backed names with add/remove.
fn edit_string_list(
    ui: &mut egui::Ui,
    id_prefix: &str,
    label: &str,
    entries: &mut Vec<String>,
    groups: &[&[TrainerChoice]],
) {
    ui.label(egui::RichText::new(label).strong());
    let mut remove = None;
    for (index, entry) in entries.iter_mut().enumerate() {
        ui.horizontal_wrapped(|ui| {
            rulebook_picker(
                ui,
                egui::Id::unique((id_prefix, index)),
                entry,
                groups,
                "Custom / homebrew entry",
                320.0,
            );
            if ui.small_button("✕").clicked() {
                remove = Some(index);
            }
        });
    }
    if let Some(index) = remove {
        entries.remove(index);
    }
    if ui.small_button("+ Add").clicked() {
        entries.push(String::new());
    }
}

/// Edit a list of name+buff entries with add/remove. When `groups` is supplied,
/// the name uses a rulebook picker; effect text always remains free-form.
fn edit_named_buff_list(
    ui: &mut egui::Ui,
    id_prefix: &str,
    label: &str,
    entries: &mut Vec<NamedBuff>,
    groups: Option<&[&[TrainerChoice]]>,
) {
    ui.label(egui::RichText::new(label).strong());
    let mut remove = None;
    for (index, entry) in entries.iter_mut().enumerate() {
        ui.horizontal_wrapped(|ui| {
            if let Some(groups) = groups {
                rulebook_picker(
                    ui,
                    egui::Id::unique((id_prefix, index, "name")),
                    &mut entry.name,
                    groups,
                    "Custom / homebrew name",
                    220.0,
                );
            } else {
                ui.add(
                    egui::TextEdit::singleline(&mut entry.name)
                        .hint_text("Name")
                        .desired_width(220.0),
                );
            }
            ui.add(
                egui::TextEdit::singleline(&mut entry.buff)
                    .hint_text("Buff / effect")
                    .desired_width(280.0),
            );
            if ui.small_button("✕").clicked() {
                remove = Some(index);
            }
        });
    }
    if let Some(index) = remove {
        entries.remove(index);
    }
    if ui.small_button("+ Add").clicked() {
        entries.push(NamedBuff::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::trainers::TrainerWorkspace;
    use pokemon_rpg_studio_core::models::{CustomSkill, SkillValue};

    fn sample(name: &str) -> TrainerRecord {
        let mut record = TrainerRecord {
            name: name.to_owned(),
            level: 3.0,
            ..TrainerRecord::default()
        };
        record
            .skills_current
            .insert("Combat".to_owned(), SkillValue::new(4, 0));
        record.custom_skills.push(CustomSkill {
            name: "Lockpicking".to_owned(),
            initial: SkillValue::new(2, 0),
            current: SkillValue::new(4, 1),
        });
        record.normalized()
    }

    #[test]
    fn editing_a_local_copy_writes_back_only_when_changed() {
        let workspace = TrainerWorkspace::new_shared();
        workspace.borrow_mut().set_records(vec![sample("Edit Me")]);
        let id = workspace.borrow().selected_id().unwrap().to_owned();
        workspace.borrow_mut().mark_saved(&id);
        assert!(!workspace.borrow().is_dirty());

        // Simulate the editor's write-back path with an unchanged copy.
        let original = workspace.borrow().selected_record().cloned().unwrap();
        let working = original.clone();
        assert!(working == original, "unchanged copy is not written back");

        // A changed copy is written back and marked dirty.
        let mut changed = original.clone();
        changed.name = "Renamed".to_owned();
        changed.folder = "Elite Four".to_owned();
        assert!(changed != original);
        {
            let mut state = workspace.borrow_mut();
            if let Some(record) = state.selected_record_mut() {
                *record = changed;
            }
        }
        assert!(workspace.borrow().is_dirty());
        assert_eq!(
            workspace.borrow().selected_record().unwrap().name,
            "Renamed"
        );
        assert_eq!(
            workspace.borrow().selected_record().unwrap().folder,
            "Elite Four"
        );
    }

    #[test]
    fn editor_switches_to_two_columns_only_on_wide_layouts() {
        assert!(!trainer_editor_uses_two_columns(520.0));
        assert!(!trainer_editor_uses_two_columns(
            TRAINER_EDITOR_TWO_COLUMN_MIN_WIDTH - 1.0
        ));
        assert!(trainer_editor_uses_two_columns(
            TRAINER_EDITOR_TWO_COLUMN_MIN_WIDTH
        ));
        assert!(trainer_editor_uses_two_columns(1_400.0));
    }

    #[test]
    fn ui_smoke_test_covers_empty_and_populated_editor() {
        let mut empty = TrainerEditorPage::new();
        egui::__run_test_ui(|ui| empty.ui(ui));

        let workspace = TrainerWorkspace::new_shared();
        let mut smoke = sample("Smoke");
        smoke.folder = "Alpha".to_owned();
        smoke.background = "Wild Child".to_owned();
        smoke.background_buffs = "Adept Survival, Novice Athletics (chosen)".to_owned();
        smoke.initial_edges = vec!["Acrobat".to_owned(), "Basic Skill Intuition".to_owned()];
        smoke.initial_features = vec!["Agility Training".to_owned(), "Natural Fighter".to_owned()];
        smoke.final_edges = vec![
            NamedBuff::new("Mystic Senses", "Rulebook effect"),
            NamedBuff::new("Skill Adept Combat", "Custom effect"),
        ];
        smoke.final_features = vec![NamedBuff::new("Ability Training Agility", "Custom effect")];
        smoke.classes = vec![
            TrainerClass {
                name: "Survivalist".to_owned(),
                specialization: "Forest".to_owned(),
                features: vec![NamedBuff::new("Natural Fighter", "+1 HP")],
            },
            TrainerClass {
                name: "ACE Ghost".to_owned(),
                specialization: "Custom Aura".to_owned(),
                features: vec![NamedBuff::new("Shared Senses", "Homebrew")],
            },
        ];
        smoke.progression = vec![ProgressionEntry {
            level: 7,
            edge_feature: "Spirit Boost".to_owned(),
            stat_points: "+1 SPATK".to_owned(),
        }];
        smoke.pokedolls = pokemon_rpg_studio_core::models::MAX_POKEDOLLS;
        smoke.current_trainer_hp = Some(40);
        smoke.injuries = 2;
        smoke.injuries_include_damage = true;
        smoke.ap_current = Some(2);
        smoke.overland = Some(9.0);
        let atk = smoke.stats.get_mut("Atk").expect("sample Atk stat");
        atk.bonus = 3;
        atk.current = Some(7);
        atk.note = "+1 BU".to_owned();
        let mut other = sample("Other");
        other.folder = "Beta".to_owned();
        workspace.borrow_mut().set_records(vec![smoke, other]);
        let mut page = TrainerEditorPage::with_workspace(workspace);
        for width in [520.0, 1_400.0] {
            let context = egui::Context::default();
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 800.0),
                    )),
                    ..egui::RawInput::default()
                };
                let output = context.run_ui(input, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| page.ui(ui));
                });
                output.drop_without_applying_deltas();
            }
        }
    }

    type RenderedText = (String, egui::Pos2, egui::Vec2);

    fn collect_rendered_text(shapes: &[egui::epaint::ClippedShape]) -> Vec<RenderedText> {
        fn visit(shape: &egui::Shape, texts: &mut Vec<RenderedText>) {
            match shape {
                egui::Shape::Text(text) => {
                    texts.push((text.galley.text().to_owned(), text.pos, text.galley.size()))
                }
                egui::Shape::Vec(children) => {
                    for child in children {
                        visit(child, texts);
                    }
                }
                _ => {}
            }
        }

        let mut texts = Vec::new();
        for clipped in shapes {
            visit(&clipped.shape, &mut texts);
        }
        texts
    }

    fn rendered_text_center(texts: &[RenderedText], expected: &str) -> egui::Pos2 {
        texts
            .iter()
            .find(|(text, _, _)| text == expected)
            .map(|(_, position, size)| *position + *size * 0.5)
            .unwrap_or_else(|| {
                let rendered = texts
                    .iter()
                    .map(|(text, position, _)| format!("{text:?}@{position:?}"))
                    .collect::<Vec<_>>()
                    .join(" | ");
                panic!("missing rendered text {expected:?}; got: {rendered}")
            })
    }

    fn run_picker_frame(
        context: &egui::Context,
        value: &mut String,
        frame: u64,
        events: Vec<egui::Event>,
    ) -> (egui::Response, Vec<RenderedText>) {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 700.0),
            )),
            ..egui::RawInput::default()
        };
        input.time = Some(frame as f64 / 60.0);
        input.events = events;
        let mut response = None;
        let output = context.run_ui(input, |ui| {
            response = Some(rulebook_picker(
                ui,
                egui::Id::unique("rulebook_picker_test"),
                value,
                &[TRAINER_EDGES],
                "Custom edge",
                240.0,
            ));
        });
        let texts = collect_rendered_text(&output.shapes);
        output.drop_without_applying_deltas();
        (response.expect("picker response"), texts)
    }

    fn click_picker(
        context: &egui::Context,
        value: &mut String,
        frame: &mut u64,
        position: egui::Pos2,
    ) -> (egui::Response, Vec<RenderedText>) {
        *frame += 1;
        run_picker_frame(
            context,
            value,
            *frame,
            vec![egui::Event::PointerMoved(position)],
        );
        *frame += 1;
        run_picker_frame(
            context,
            value,
            *frame,
            vec![egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            }],
        );
        *frame += 1;
        run_picker_frame(
            context,
            value,
            *frame,
            vec![egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            }],
        )
    }

    #[test]
    fn rulebook_picker_selects_canonical_values_and_preserves_custom_mode() {
        let context = egui::Context::default();
        let mut value = String::new();
        let mut frame = 1;
        let (button, _) = run_picker_frame(&context, &mut value, frame, Vec::new());

        // Open the popup and choose the first visible canonical edge.
        click_picker(&context, &mut value, &mut frame, button.rect.center());
        frame += 1;
        let (_, texts) = run_picker_frame(&context, &mut value, frame, Vec::new());
        assert!(
            texts
                .iter()
                .any(|(text, _, _)| text == "Search rulebook choices…")
        );
        let option = rendered_text_center(&texts, "Basic Skills");
        click_picker(&context, &mut value, &mut frame, option);
        assert_eq!(value, "Basic Skills");

        // Reopen the selected value and enter custom mode. This changes only
        // picker state, not the persisted string.
        frame += 1;
        let (button, _) = run_picker_frame(&context, &mut value, frame, Vec::new());
        click_picker(&context, &mut value, &mut frame, button.rect.center());
        frame += 1;
        let (_, texts) = run_picker_frame(&context, &mut value, frame, Vec::new());
        let custom = rendered_text_center(&texts, "Custom / homebrew…");
        click_picker(&context, &mut value, &mut frame, custom);
        assert_eq!(value, "Basic Skills");

        frame += 1;
        let (_, texts) = run_picker_frame(&context, &mut value, frame, Vec::new());
        assert!(
            texts.iter().any(|(text, _, _)| text == "Basic Skills"),
            "custom mode should show the existing value in its text editor"
        );
        assert_eq!(value, "Basic Skills");
    }

    fn run_capability_frame(
        context: &egui::Context,
        value: &mut Option<i32>,
        frame: u64,
        events: Vec<egui::Event>,
    ) -> Vec<RenderedText> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 200.0),
            )),
            time: Some(frame as f64 / 60.0),
            events,
            ..egui::RawInput::default()
        };
        let output = context.run_ui(input, |ui| {
            capability_i32(ui, "Physical Evasion", 5, value);
        });
        let texts = collect_rendered_text(&output.shapes);
        output.drop_without_applying_deltas();
        texts
    }

    #[test]
    fn capability_auto_button_restores_the_computed_value() {
        let context = egui::Context::default();
        let mut value = Some(9);
        let mut frame = 0;
        let texts = run_capability_frame(&context, &mut value, frame, Vec::new());
        assert!(texts.iter().any(|(text, _, _)| text == "manual"));
        let auto = rendered_text_center(&texts, "Auto");

        for event in [
            egui::Event::PointerMoved(auto),
            egui::Event::PointerButton {
                pos: auto,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            },
            egui::Event::PointerButton {
                pos: auto,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            },
        ] {
            frame += 1;
            run_capability_frame(&context, &mut value, frame, vec![event]);
        }

        assert_eq!(value, None);
        frame += 1;
        let texts = run_capability_frame(&context, &mut value, frame, Vec::new());
        assert!(texts.iter().any(|(text, _, _)| text == "auto 5"));
        assert!(texts.iter().any(|(text, _, _)| text == "5"));
    }
}
