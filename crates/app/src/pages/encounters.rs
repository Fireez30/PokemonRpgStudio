//! Local zone building and encounter rolling.
//!
//! The page owns a `Vec<ZoneRecord>` so it is useful before the persistent
//! library is connected. Library integration can load records with
//! [`EncountersPage::set_zones`], observe [`EncountersPage::is_dirty`], and call
//! [`EncountersPage::mark_clean`] only after a successful save.

use chrono::Utc;
use egui::{CornerRadius, Frame, Margin, RichText, ScrollArea, TextEdit, Ui};
use pokemon_rpg_studio_core::models::{Formatting, ZoneRecord, ZoneSections, ZoneTier};
use pokemon_rpg_studio_core::rules::{Dice, EncounterRuleResult};
use pokemon_rpg_studio_core::storage::folders;
use rand::Rng;
use serde::Serialize;
use uuid::Uuid;

use crate::theme::{SPACING_MD, SPACING_SM, context_palette};
use crate::widgets::section;

const SECTION_TIERS: [ZoneTier; 4] = [
    ZoneTier::Common,
    ZoneTier::Uncommon,
    ZoneTier::Rare,
    ZoneTier::SuperRare,
];

const ENCOUNTER_BRACKETS: &[(&str, &str)] = &[
    ("0", "No encounter"),
    ("1–5", "2 encounters"),
    ("6–10", "4 + 1d4 encounters"),
    ("11–15", "6 + 1d6 encounters"),
    ("16–17", "8 + 2d6 encounters"),
    ("18–19", "10 + 2d8 encounters"),
    ("20", "Outbreak — roll on the d100 table below"),
];

const OUTBREAK_TABLE: &[(&str, &str)] = &[
    ("1–50", "1d12 + 2d8"),
    ("51–70", "15–25 + 2d10"),
    ("71–90", "25–40 + 2d12"),
    ("91–95", "40–60 + 2d20"),
    ("96–100", "70–75 + 2d20"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
enum FolderFilter {
    All,
    Unfiled,
    Folder(String),
}

impl FolderFilter {
    fn label(&self) -> String {
        match self {
            Self::All => "All zones".to_owned(),
            Self::Unfiled => "No folder".to_owned(),
            Self::Folder(path) => format!("📁 {path}"),
        }
    }

    fn option_label(&self) -> String {
        match self {
            Self::Folder(path) => {
                format!("{}📁 {path}", "    ".repeat(folders::depth(path)))
            }
            _ => self.label(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PokemonRoll {
    zone_id: String,
    tier: ZoneTier,
    name: String,
}

#[derive(Clone, Debug)]
struct ZoneListItem {
    id: String,
    name: String,
    folder: String,
    pokemon_count: usize,
}

#[derive(Serialize)]
struct WebsiteZoneExport<'a> {
    #[serde(rename = "zoneName")]
    zone_name: &'a str,
    sections: &'a ZoneSections,
}

/// Owned state for the Encounters page.
#[derive(Debug)]
pub struct EncountersPage {
    zones: Vec<ZoneRecord>,
    selected_zone_id: Option<String>,
    dirty: bool,
    folder_filter: FolderFilter,
    known_folders: Vec<String>,

    new_zone_name: String,
    new_zone_folder: String,
    name_draft: String,
    folder_draft: String,
    pending_names: [String; 4],
    pokemon_rolls: [Option<PokemonRoll>; 4],
    confirm_delete: bool,

    encounter_value: i32,
    encounter_rule: Option<EncounterRuleResult>,

    error: Option<String>,
    status: Option<String>,
    needs_repaint: bool,
}

impl Default for EncountersPage {
    fn default() -> Self {
        Self {
            zones: Vec::new(),
            selected_zone_id: None,
            dirty: false,
            folder_filter: FolderFilter::All,
            known_folders: Vec::new(),
            new_zone_name: String::new(),
            new_zone_folder: String::new(),
            name_draft: String::new(),
            folder_draft: String::new(),
            pending_names: std::array::from_fn(|_| String::new()),
            pokemon_rolls: std::array::from_fn(|_| None),
            confirm_delete: false,
            encounter_value: 0,
            encounter_rule: Some(Dice::resolve_encounter_rule_auto(0)),
            error: None,
            status: None,
            needs_repaint: false,
        }
    }
}

impl EncountersPage {
    pub fn new() -> Self {
        Self::default()
    }

    /// All local records, including records hidden by the current folder filter.
    pub fn zones(&self) -> &[ZoneRecord] {
        &self.zones
    }

    /// Mutable local records for shared-folder or library integration.
    ///
    /// Taking this mutable borrow marks the page dirty because mutations made
    /// through the returned slice cannot be observed individually. Selection is
    /// reconciled at the start of the next [`ui`](Self::ui) call.
    pub fn zones_mut(&mut self) -> &mut Vec<ZoneRecord> {
        self.mark_dirty();
        &mut self.zones
    }

    /// Replace the local records from an external library load.
    ///
    /// This is a load operation, so it marks the collection clean. The current
    /// selection is retained when still visible; otherwise the first visible
    /// zone is selected.
    pub fn set_zones(&mut self, zones: Vec<ZoneRecord>) {
        self.zones = zones;
        self.dirty = false;
        self.error = None;
        self.status = None;
        let had_selection = self.selected_zone_id.is_some();
        self.reconcile_selection();
        if !had_selection {
            self.selected_zone_id = self
                .visible_zone_items()
                .first()
                .map(|item| item.id.clone());
        }
        self.after_selection_change();
        self.needs_repaint = true;
    }

    /// Settings representation of the folder filter: `None` means all zones,
    /// `Some("")` means unfiled, and any other value is a normalized path.
    pub fn folder_filter_setting(&self) -> Option<&str> {
        match &self.folder_filter {
            FolderFilter::All => None,
            FolderFilter::Unfiled => Some(""),
            FolderFilter::Folder(path) => Some(path),
        }
    }

    /// Restore a settings folder filter without touching zone records.
    pub fn restore_folder_filter(&mut self, filter: Option<&str>) {
        let filter = match filter {
            None => FolderFilter::All,
            Some(path) if folders::normalize(path).is_empty() => FolderFilter::Unfiled,
            Some(path) => FolderFilter::Folder(folders::normalize(path)),
        };
        self.set_folder_filter(filter);
    }

    /// Saved folders are retained even when they currently contain no zones.
    pub fn set_known_folders<I, S>(&mut self, folders: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let saved = folders
            .into_iter()
            .map(|path| path.as_ref().to_owned())
            .collect::<Vec<_>>();
        self.known_folders =
            folders::all_paths(std::iter::empty::<&str>(), saved.iter().map(String::as_str));
        self.needs_repaint = true;
    }

    pub fn known_folders(&self) -> &[String] {
        &self.known_folders
    }

    /// Record folders plus saved empty folders and all of their parents.
    pub fn folder_options(&self) -> Vec<String> {
        folders::all_paths(
            self.zones.iter().map(|zone| zone.folder.as_str()),
            self.known_folders.iter().map(String::as_str),
        )
    }

    pub fn error_message(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn status_message(&self) -> Option<&str> {
        self.status.as_deref()
    }

    /// Surface a persistence/validation failure in the page as well as in the
    /// shell's notification center.
    pub fn report_error(&mut self, message: impl Into<String>) {
        self.set_error(message.into());
    }

    pub fn report_status(&mut self, message: impl Into<String>) {
        self.set_status(message.into());
    }

    /// The selected record id, or `None` when the id no longer exists.
    pub fn selected_zone_id(&self) -> Option<&str> {
        self.selected_zone_id
            .as_deref()
            .filter(|selected| self.zones.iter().any(|zone| zone.id == *selected))
    }

    /// Short alias for [`selected_zone_id`](Self::selected_zone_id).
    pub fn selected_id(&self) -> Option<&str> {
        self.selected_zone_id()
    }

    /// Select a record by id. Selecting a record outside the active filter
    /// switches the list to `All zones` so the selection remains visible.
    /// Returns `false` without changing selection when the id is unknown.
    pub fn set_selected_zone_id(&mut self, id: Option<&str>) -> bool {
        let Some(id) = id else {
            if self.selected_zone_id.is_some() {
                self.selected_zone_id = None;
                self.after_selection_change();
            }
            return true;
        };

        if !self.zones.iter().any(|zone| zone.id == id) {
            return false;
        }
        if !self.zone_matches_filter(id) {
            self.folder_filter = FolderFilter::All;
        }
        if self.selected_zone_id.as_deref() == Some(id) {
            return true;
        }
        self.selected_zone_id = Some(id.to_owned());
        self.error = None;
        self.status = None;
        self.after_selection_change();
        true
    }

    /// Convenience wrapper for selecting an existing zone.
    pub fn select_zone(&mut self, id: &str) -> bool {
        self.set_selected_zone_id(Some(id))
    }

    pub fn selected_zone(&self) -> Option<&ZoneRecord> {
        let id = self.selected_zone_id.as_deref()?;
        self.zones.iter().find(|zone| zone.id == id)
    }

    /// Whether local edits still need to be written by a future library owner.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Alias for [`is_dirty`](Self::is_dirty).
    pub fn dirty(&self) -> bool {
        self.is_dirty()
    }

    /// Explicitly mark an external mutation as needing persistence.
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
        self.status = None;
        self.needs_repaint = true;
    }

    /// Mark the current records clean after a successful external save.
    pub fn mark_clean(&mut self) {
        self.dirty = false;
        self.needs_repaint = true;
    }

    /// Create, select, and return the id of a local zone.
    pub fn create_zone(&mut self, name: &str, folder: &str) -> Result<String, String> {
        let name = required_name(name, "Give the zone a name first.")?;
        let now = Utc::now();
        let zone = ZoneRecord {
            id: new_zone_id(),
            name,
            zone_name: None,
            sections: ZoneSections::default(),
            folder: folders::normalize(folder),
            created_at: now,
            updated_at: now,
        };
        let id = zone.id.clone();
        self.zones.push(zone);
        self.mark_dirty();
        self.reveal_and_select(&id);
        Ok(id)
    }

    /// Rename the selected zone, trimming surrounding whitespace.
    pub fn rename_selected_zone(&mut self, name: &str) -> Result<(), String> {
        let name = required_name(name, "The zone name cannot be empty.")?;
        let index = self.selected_index().ok_or_else(no_zone_selected)?;
        let changed = {
            let zone = &mut self.zones[index];
            if zone.name == name && zone.zone_name.is_none() {
                false
            } else {
                zone.name = name;
                zone.zone_name = None;
                zone.updated_at = Utc::now();
                true
            }
        };
        if changed {
            self.mark_dirty();
        }
        Ok(())
    }

    /// Move the selected zone to a normalized slash-separated local folder.
    pub fn set_selected_folder(&mut self, folder: &str) -> Result<(), String> {
        let folder = folders::normalize(folder);
        let index = self.selected_index().ok_or_else(no_zone_selected)?;
        let changed = {
            let zone = &mut self.zones[index];
            if zone.folder == folder {
                false
            } else {
                zone.folder = folder;
                zone.updated_at = Utc::now();
                true
            }
        };
        if changed {
            self.mark_dirty();
            let id = self.zones[index].id.clone();
            if !self.zone_matches_filter(&id) {
                self.folder_filter = FolderFilter::All;
            }
        }
        Ok(())
    }

    /// Deep-copy the selected zone with a fresh id and timestamps.
    pub fn duplicate_selected_zone(&mut self) -> Result<String, String> {
        let source = self.selected_zone().cloned().ok_or_else(no_zone_selected)?;
        let base = if source.name.trim().is_empty() {
            "Untitled zone (Copy)".to_owned()
        } else {
            format!("{} (Copy)", source.name.trim())
        };
        let name = self.unique_zone_name(&base);
        let now = Utc::now();
        let mut duplicate = source;
        duplicate.id = new_zone_id();
        duplicate.name = name;
        duplicate.zone_name = None;
        duplicate.created_at = now;
        duplicate.updated_at = now;
        let id = duplicate.id.clone();
        self.zones.push(duplicate);
        self.mark_dirty();
        self.reveal_and_select(&id);
        Ok(id)
    }

    /// Delete the selected zone and select the first remaining visible zone.
    pub fn delete_selected_zone(&mut self) -> Result<(), String> {
        let index = self.selected_index().ok_or_else(no_zone_selected)?;
        self.zones.remove(index);
        self.mark_dirty();
        self.confirm_delete = false;
        let next = self
            .visible_zone_items()
            .first()
            .map(|item| item.id.clone());
        self.selected_zone_id = next;
        self.after_selection_change();
        Ok(())
    }

    /// Add a non-empty, case-insensitively unique Pokémon name to a section.
    pub fn add_pokemon(&mut self, tier: ZoneTier, name: &str) -> Result<(), String> {
        let name = required_name(name, "Enter a Pokémon name first.")?;
        let index = self.selected_index().ok_or_else(no_zone_selected)?;
        if self.zones[index]
            .sections
            .get(tier)
            .iter()
            .any(|existing| names_equal(existing, &name))
        {
            return Err(format!(
                "{name} is already in the {} section.",
                tier_label(tier)
            ));
        }
        self.zones[index].sections.get_mut(tier).push(name);
        self.zones[index].updated_at = Utc::now();
        self.pokemon_rolls[tier_index(tier)] = None;
        self.mark_dirty();
        Ok(())
    }

    /// Remove a Pokémon name case-insensitively and return its stored spelling.
    pub fn remove_pokemon(&mut self, tier: ZoneTier, name: &str) -> Result<String, String> {
        let index = self.selected_index().ok_or_else(no_zone_selected)?;
        let position = self.zones[index]
            .sections
            .get(tier)
            .iter()
            .position(|existing| names_equal(existing, name.trim()))
            .ok_or_else(|| format!("{name} is not in the {} section.", tier_label(tier)))?;
        let removed = self.zones[index].sections.get_mut(tier).remove(position);
        self.zones[index].updated_at = Utc::now();
        self.pokemon_rolls[tier_index(tier)] = None;
        self.mark_dirty();
        Ok(removed)
    }

    /// Roll one Pokémon from the selected zone's section.
    pub fn roll_pokemon(&mut self, tier: ZoneTier) -> Result<String, String> {
        let mut rng = rand::thread_rng();
        self.roll_pokemon_with_rng(tier, &mut rng)
    }

    fn roll_pokemon_with_rng<R: Rng + ?Sized>(
        &mut self,
        tier: ZoneTier,
        rng: &mut R,
    ) -> Result<String, String> {
        let index = self.selected_index().ok_or_else(no_zone_selected)?;
        let zone = &self.zones[index];
        let names = zone.sections.get(tier);
        if names.is_empty() {
            return Err(format!(
                "Add at least one Pokémon to {} before rolling.",
                tier_label(tier)
            ));
        }
        let name = names[rng.gen_range(0..names.len())].clone();
        self.pokemon_rolls[tier_index(tier)] = Some(PokemonRoll {
            zone_id: zone.id.clone(),
            tier,
            name: name.clone(),
        });
        self.needs_repaint = true;
        Ok(name)
    }

    /// The current valid roll for a section, cleared by selection or mutation.
    pub fn rolled_pokemon(&self, tier: ZoneTier) -> Option<&str> {
        let roll = self.pokemon_rolls[tier_index(tier)].as_ref()?;
        if roll.tier != tier {
            return None;
        }
        let zone = self.selected_zone()?;
        if zone.id != roll.zone_id
            || !zone
                .sections
                .get(tier)
                .iter()
                .any(|name| name == &roll.name)
        {
            return None;
        }
        Some(&roll.name)
    }

    pub fn encounter_value(&self) -> i32 {
        self.encounter_value
    }

    /// Set the manual encounter value, clamped to the original 0–20 control.
    /// Changing the value invalidates the previous random rule result.
    pub fn set_encounter_value(&mut self, value: i32) {
        let value = value.clamp(0, 20);
        if self.encounter_value != value {
            self.encounter_value = value;
            self.encounter_rule = None;
            self.needs_repaint = true;
        }
    }

    pub fn encounter_rule(&self) -> Option<&EncounterRuleResult> {
        self.encounter_rule.as_ref()
    }

    /// Resolve the complete core rule for the current manual value.
    pub fn roll_encounter_rule(&mut self) -> EncounterRuleResult {
        let mut rng = rand::thread_rng();
        self.roll_encounter_rule_with_rng(&mut rng)
    }

    fn roll_encounter_rule_with_rng<R: Rng + ?Sized>(
        &mut self,
        rng: &mut R,
    ) -> EncounterRuleResult {
        self.encounter_value = self.encounter_value.clamp(0, 20);
        let result = Dice::resolve_encounter_rule(self.encounter_value, rng);
        self.encounter_rule = Some(result.clone());
        self.needs_repaint = true;
        result
    }

    /// Roll a d20, store its value, and resolve the complete core rule.
    pub fn roll_encounter_d20(&mut self) -> EncounterRuleResult {
        let mut rng = rand::thread_rng();
        self.roll_encounter_d20_with_rng(&mut rng)
    }

    fn roll_encounter_d20_with_rng<R: Rng + ?Sized>(&mut self, rng: &mut R) -> EncounterRuleResult {
        self.encounter_value = Dice::roll(20, rng);
        self.roll_encounter_rule_with_rng(rng)
    }

    /// Serialize the selected zone in the website's `zoneName` + `sections`
    /// shape. Desktop ids, folders, and timestamps are deliberately omitted.
    pub fn export_selected_zone_json(&self) -> Result<String, String> {
        let zone = self.selected_zone().ok_or_else(no_zone_selected)?;
        website_zone_json(zone)
    }

    /// Import website or full `ZoneRecord` JSON as a new local zone.
    ///
    /// A fresh id and timestamps are always assigned. The destination is the
    /// current folder filter (`All zones` and `No folder` both mean unfiled).
    pub fn import_zone_json(&mut self, json: &str, fallback_name: &str) -> Result<String, String> {
        let folder = self.current_folder();
        self.import_zone_json_in_folder(json, fallback_name, &folder)
    }

    fn import_zone_json_in_folder(
        &mut self,
        json: &str,
        fallback_name: &str,
        folder: &str,
    ) -> Result<String, String> {
        let zone = parse_zone_import(json, fallback_name, folder)?;
        let id = zone.id.clone();
        self.zones.push(zone);
        self.mark_dirty();
        self.reveal_and_select(&id);
        Ok(id)
    }

    /// Draw the complete page inside the shell's existing scroll area.
    pub fn ui(&mut self, ui: &mut Ui) {
        self.reconcile_selection();

        ui.label(RichText::new("Encounter Generator").heading().strong());
        ui.label(
            RichText::new(
                "Build local zones, roll a Pokémon from any rarity section, and resolve the encounter-count rules.",
            )
            .weak(),
        );
        ui.add_space(SPACING_SM);
        self.show_messages(ui);

        self.show_encounter_rules(ui);
        ui.add_space(SPACING_MD);
        self.show_zone_manager(ui);
        ui.add_space(SPACING_MD);
        if self.selected_zone().is_some() {
            self.show_zone_editor(ui);
        }

        if std::mem::take(&mut self.needs_repaint) {
            ui.ctx().request_repaint();
        }
    }

    fn show_encounter_rules(&mut self, ui: &mut Ui) {
        section(ui, "Encounter rules", |ui| {
            ui.label(
                RichText::new(
                    "Choose a value from 0–20, or roll a d20 and immediately resolve its rule.",
                )
                .weak(),
            );
            ui.add_space(SPACING_SM);
            ui.horizontal_wrapped(|ui| {
                ui.label("Value (0–20)");
                let mut value = self.encounter_value;
                ui.add(
                    egui::DragValue::new(&mut value)
                        .range(0..=20)
                        .speed(1.0)
                        .min_size(egui::vec2(80.0, 32.0)),
                );
                if value != self.encounter_value {
                    self.set_encounter_value(value);
                }
                if ui.button("Roll rule").clicked() {
                    self.error = None;
                    self.status = None;
                    self.roll_encounter_rule();
                }
                if ui.button("Roll d20 + rules").clicked() {
                    self.error = None;
                    self.status = None;
                    self.roll_encounter_d20();
                }
            });

            ui.add_space(SPACING_SM);
            if let Some(rule) = &self.encounter_rule {
                ui.label(RichText::new(rule.label.as_str()).size(22.0).strong());
                ui.label(RichText::new(rule.detail.as_str()).weak());
            } else {
                ui.label(
                    RichText::new(format!(
                        "Roll the rule for the selected value ({}).",
                        self.encounter_value
                    ))
                    .weak(),
                );
            }

            ui.add_space(SPACING_SM);
            egui::CollapsingHeader::new("Rule and outbreak table")
                .id_salt("encounter_rule_reference")
                .show(ui, |ui| {
                    egui::Grid::new("encounter_brackets")
                        .num_columns(2)
                        .striped(true)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Value").strong());
                            ui.label(RichText::new("Result").strong());
                            ui.end_row();
                            for (value, result) in ENCOUNTER_BRACKETS {
                                ui.label(*value);
                                ui.label(*result);
                                ui.end_row();
                            }
                        });
                    ui.add_space(SPACING_SM);
                    ui.label(RichText::new("Value 20 outbreak table (d100)").strong());
                    egui::Grid::new("outbreak_table")
                        .num_columns(2)
                        .striped(true)
                        .show(ui, |ui| {
                            ui.label(RichText::new("d100").strong());
                            ui.label(RichText::new("Pokémon count").strong());
                            ui.end_row();
                            for (roll, result) in OUTBREAK_TABLE {
                                ui.label(*roll);
                                ui.label(*result);
                                ui.end_row();
                            }
                        });
                });
        });
    }

    fn show_zone_manager(&mut self, ui: &mut Ui) {
        section(ui, "Zone library", |ui| {
            self.show_folder_filter(ui);
            ui.add_space(SPACING_SM);

            let visible_count = self.visible_zone_items().len();
            ui.horizontal_wrapped(|ui| {
                ui.label(format!(
                    "{visible_count} of {} zone(s) shown",
                    self.zones.len()
                ));
                if self.dirty {
                    ui.colored_label(context_palette(ui.ctx()).warning, "● Unsaved local changes");
                } else {
                    ui.label(RichText::new("No unsaved local changes").weak());
                }
            });
            ui.add_space(SPACING_SM);

            let mut create = false;
            let mut import = false;
            ui.horizontal_wrapped(|ui| {
                ui.label("New zone");
                let mut name = self.new_zone_name.clone();
                ui.add(
                    TextEdit::singleline(&mut name)
                        .hint_text("Zone name")
                        .desired_width(180.0),
                );
                self.new_zone_name = name;
                let mut folder = self.new_zone_folder.clone();
                ui.add(
                    TextEdit::singleline(&mut folder)
                        .hint_text("Folder, e.g. Region/Forest")
                        .desired_width(220.0),
                );
                self.new_zone_folder = folder;
                create = ui.button("+ Create zone").clicked();
                import = ui
                    .button("Import JSON…")
                    .on_hover_text(format!(
                        "Import as a new zone in: {}",
                        import_destination_label(&self.folder_filter)
                    ))
                    .clicked();
            });

            if create {
                let name = self.new_zone_name.clone();
                let folder = self.new_zone_folder.clone();
                let result = self.create_zone(&name, &folder);
                if let Ok(id) = self.handle_result(result) {
                    self.new_zone_name.clear();
                    let zone_name = self
                        .zones
                        .iter()
                        .find(|zone| zone.id == id)
                        .map(|zone| zone.name.clone())
                        .unwrap_or_default();
                    self.set_status(format!("Created zone “{zone_name}”."));
                }
            }
            if import {
                self.import_json_dialog();
            }

            ui.add_space(SPACING_SM);
            ui.separator();
            ui.add_space(SPACING_SM);
            self.show_zone_list(ui);
        });
    }

    fn show_folder_filter(&mut self, ui: &mut Ui) {
        let mut options = vec![FolderFilter::All, FolderFilter::Unfiled];
        options.extend(self.folder_options().into_iter().map(FolderFilter::Folder));
        if let FolderFilter::Folder(path) = &self.folder_filter
            && !options.contains(&self.folder_filter)
        {
            options.push(FolderFilter::Folder(path.clone()));
        }

        let current = self.folder_filter.clone();
        let mut chosen = None;
        ui.horizontal_wrapped(|ui| {
            ui.label("Folder filter");
            egui::ComboBox::from_id_salt("encounter_folder_filter")
                .selected_text(current.label())
                .width(260.0)
                .show_ui(ui, |ui| {
                    for option in options {
                        if ui
                            .selectable_label(current == option, option.option_label())
                            .clicked()
                        {
                            chosen = Some(option);
                        }
                    }
                })
                .response
                .on_hover_text("Includes zones in subfolders; No folder shows only unfiled zones.");
        });
        if let Some(filter) = chosen {
            self.set_folder_filter(filter);
        }
    }

    fn show_zone_list(&mut self, ui: &mut Ui) {
        let items = self.visible_zone_items();
        if items.is_empty() {
            if self.zones.is_empty() {
                ui.label(
                    "No zones yet. Enter a name above and choose Create zone, or import JSON.",
                );
            } else {
                ui.label(
                    "No zones match this folder filter. Choose All zones or create a zone here.",
                );
            }
            return;
        }

        let selected_id = self.selected_zone_id.clone();
        let mut chosen = None;
        ScrollArea::horizontal()
            .id_salt("encounter_zone_list")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for item in items {
                        let folder = if item.folder.is_empty() {
                            "No folder".to_owned()
                        } else {
                            item.folder.clone()
                        };
                        let response = ui
                            .add(
                                egui::Button::new(format!(
                                    "{}\n{} · {} Pokémon",
                                    item.name, folder, item.pokemon_count
                                ))
                                .selected(selected_id.as_deref() == Some(item.id.as_str()))
                                .min_size(egui::vec2(220.0, 54.0)),
                            )
                            .on_hover_text(format!("Open {} · {}", item.name, folder));
                        if response.clicked() {
                            chosen = Some(item.id.clone());
                        }
                        ui.add_space(SPACING_SM);
                    }
                });
            });
        if let Some(id) = chosen
            && !self.select_zone(&id)
        {
            self.set_error(format!("The zone with id {id} no longer exists."));
        }
    }

    fn show_zone_editor(&mut self, ui: &mut Ui) {
        let title = self
            .selected_zone()
            .map(|zone| format!("Zone editor — {}", effective_zone_name(zone)))
            .unwrap_or_else(|| "Zone editor".to_owned());
        section(ui, &title, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Zone name");
                let mut draft = self.name_draft.clone();
                let response = ui.add(
                    TextEdit::singleline(&mut draft)
                        .hint_text("Required")
                        .desired_width(260.0),
                );
                if response.changed() {
                    self.name_draft = draft.clone();
                    let result = self.rename_selected_zone(&draft);
                    let _ = self.handle_result(result);
                } else {
                    self.name_draft = if response.has_focus() {
                        draft
                    } else {
                        self.selected_zone()
                            .map(effective_zone_name)
                            .unwrap_or_default()
                            .to_owned()
                    };
                }

                ui.label("Folder");
                let mut draft = self.folder_draft.clone();
                let response = ui.add(
                    TextEdit::singleline(&mut draft)
                        .hint_text("Blank = no folder; / for subfolders")
                        .desired_width(260.0),
                );
                if response.changed() {
                    self.folder_draft = draft.clone();
                    let result = self.set_selected_folder(&draft);
                    let _ = self.handle_result(result);
                } else {
                    self.folder_draft = if response.has_focus() {
                        draft
                    } else {
                        self.selected_zone()
                            .map(|zone| zone.folder.clone())
                            .unwrap_or_default()
                    };
                }
            });
            ui.label(
                RichText::new("Name and folder edits apply to the local record immediately.")
                    .weak()
                    .small(),
            );
            ui.add_space(SPACING_SM);

            let mut duplicate = false;
            let mut export = false;
            let mut delete = false;
            ui.horizontal_wrapped(|ui| {
                duplicate = ui.button("Duplicate zone").clicked();
                export = ui.button("Export JSON…").clicked();
                delete = ui.button("Delete…").clicked();
            });
            if duplicate {
                let result = self.duplicate_selected_zone();
                if let Ok(id) = self.handle_result(result) {
                    let name = self
                        .zones
                        .iter()
                        .find(|zone| zone.id == id)
                        .map(|zone| zone.name.clone())
                        .unwrap_or_default();
                    self.set_status(format!("Duplicated zone as “{name}”."));
                }
            }
            if export {
                self.export_json_dialog();
            }
            if delete {
                self.confirm_delete = true;
                self.error = None;
                self.status = None;
                self.needs_repaint = true;
            }

            if self.confirm_delete {
                let name = self
                    .selected_zone()
                    .map(effective_zone_name)
                    .unwrap_or_default()
                    .to_owned();
                let colors = context_palette(ui.ctx());
                Frame::NONE
                    .fill(colors.warning.linear_multiply(0.12))
                    .stroke(egui::Stroke::new(1.0, colors.warning))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.colored_label(
                            colors.warning,
                            format!("Delete “{name}”? This cannot be undone."),
                        );
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Confirm delete").clicked() {
                                let result = self.delete_selected_zone();
                                if self.handle_result(result).is_ok() {
                                    self.set_status(format!("Deleted zone “{name}”."));
                                }
                            }
                            if ui.button("Cancel").clicked() {
                                self.confirm_delete = false;
                                self.needs_repaint = true;
                            }
                        });
                    });
                ui.add_space(SPACING_SM);
            }

            ui.separator();
            ui.add_space(SPACING_SM);
            for tier in SECTION_TIERS {
                self.show_section(ui, tier);
                ui.add_space(SPACING_SM);
            }
        });
    }

    fn show_section(&mut self, ui: &mut Ui, tier: ZoneTier) {
        section(ui, tier_label(tier), |ui| {
            let index = tier_index(tier);
            let mut pending = self.pending_names[index].clone();
            let mut add = false;
            let mut roll = false;
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    TextEdit::singleline(&mut pending)
                        .hint_text("Add a Pokémon name…")
                        .desired_width(260.0),
                );
                add = ui.button("Add").clicked();
                roll = ui.button("Roll Pokémon").clicked();
            });
            self.pending_names[index] = pending.clone();

            if add {
                let result = self.add_pokemon(tier, &pending);
                if let Ok(()) = self.handle_result(result) {
                    self.pending_names[index].clear();
                    self.set_status(format!("Added {pending} to {}.", tier_label(tier)));
                }
            }
            if roll {
                let result = self.roll_pokemon(tier);
                if let Ok(name) = self.handle_result(result) {
                    self.set_status(format!(
                        "Rolled {} in {}.",
                        Formatting::title_case(&name),
                        tier_label(tier)
                    ));
                }
            }

            let names = self
                .selected_zone()
                .map(|zone| zone.sections.get(tier).clone())
                .unwrap_or_default();
            let rolled = self.rolled_pokemon(tier).map(str::to_owned);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("{} Pokémon", names.len())).weak());
                if let Some(name) = &rolled {
                    ui.label(
                        RichText::new(format!("Rolled: {}", Formatting::title_case(name)))
                            .strong()
                            .color(context_palette(ui.ctx()).accent),
                    );
                }
            });

            if names.is_empty() {
                ui.label(RichText::new("No Pokémon in this section yet.").weak());
            } else {
                ui.add_space(SPACING_SM);
                let colors = context_palette(ui.ctx());
                let mut remove = None;
                ui.horizontal_wrapped(|ui| {
                    for name in &names {
                        let is_rolled = rolled.as_deref() == Some(name.as_str());
                        Frame::NONE
                            .fill(if is_rolled {
                                colors.accent.linear_multiply(0.25)
                            } else {
                                colors.surface_alt
                            })
                            .stroke(egui::Stroke::new(
                                if is_rolled { 2.0 } else { 1.0 },
                                if is_rolled {
                                    colors.accent
                                } else {
                                    colors.border
                                },
                            ))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(Formatting::title_case(name)).strong());
                                    if ui
                                        .small_button("×")
                                        .on_hover_text(format!("Remove {name}"))
                                        .clicked()
                                    {
                                        remove = Some(name.clone());
                                    }
                                });
                            });
                        ui.add_space(4.0);
                    }
                });
                if let Some(name) = remove {
                    let result = self.remove_pokemon(tier, &name);
                    if self.handle_result(result).is_ok() {
                        self.set_status(format!("Removed {name} from {}.", tier_label(tier)));
                    }
                }
            }
        });
    }

    fn show_messages(&self, ui: &mut Ui) {
        if let Some(error) = &self.error {
            let colors = context_palette(ui.ctx());
            Frame::NONE
                .fill(colors.error.linear_multiply(0.12))
                .stroke(egui::Stroke::new(1.0, colors.error))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.colored_label(colors.error, format!("Error: {error}"));
                });
            ui.add_space(SPACING_SM);
        }
        if let Some(status) = &self.status {
            ui.colored_label(context_palette(ui.ctx()).success, status);
            ui.add_space(SPACING_SM);
        }
    }

    fn import_json_dialog(&mut self) {
        let path = rfd::FileDialog::new()
            .set_title("Import a zone (.json)")
            .add_filter("JSON", &["json"])
            .pick_file();
        let Some(path) = path else {
            return;
        };
        let fallback = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("Imported zone")
            .to_owned();
        let json = match std::fs::read_to_string(&path) {
            Ok(json) => json,
            Err(error) => {
                self.set_error(format!("Could not read {}: {error}", path.display()));
                return;
            }
        };
        let result = self.import_zone_json(&json, &fallback);
        if let Ok(id) = self.handle_result(result) {
            let name = self
                .zones
                .iter()
                .find(|zone| zone.id == id)
                .map(|zone| zone.name.clone())
                .unwrap_or_default();
            self.set_status(format!("Imported “{name}” as a new local zone."));
        }
    }

    fn export_json_dialog(&mut self) {
        let result = self.export_selected_zone_json();
        let json = match self.handle_result(result) {
            Ok(json) => json,
            Err(_) => return,
        };
        let name = self
            .selected_zone()
            .map(effective_zone_name)
            .unwrap_or("zone");
        let path = rfd::FileDialog::new()
            .set_title("Export zone")
            .add_filter("JSON", &["json"])
            .set_file_name(format!("{}.json", safe_file_stem(name)))
            .save_file();
        let Some(path) = path else {
            return;
        };
        match std::fs::write(&path, json) {
            Ok(()) => self.set_status(format!("Exported website JSON to {}.", path.display())),
            Err(error) => self.set_error(format!("Could not write {}: {error}", path.display())),
        }
    }

    fn handle_result<T>(&mut self, result: Result<T, String>) -> Result<T, String> {
        match &result {
            Ok(_) => {
                self.error = None;
                self.needs_repaint = true;
            }
            Err(message) => self.set_error(message.clone()),
        }
        result
    }

    fn set_error(&mut self, message: String) {
        self.error = Some(message);
        self.status = None;
        self.needs_repaint = true;
    }

    fn set_status(&mut self, message: String) {
        self.status = Some(message);
        self.error = None;
        self.needs_repaint = true;
    }

    fn selected_index(&self) -> Option<usize> {
        let id = self.selected_zone_id.as_deref()?;
        self.zones.iter().position(|zone| zone.id == id)
    }

    fn current_folder(&self) -> String {
        match &self.folder_filter {
            FolderFilter::Folder(path) => path.clone(),
            FolderFilter::All | FolderFilter::Unfiled => String::new(),
        }
    }

    fn set_folder_filter(&mut self, filter: FolderFilter) {
        if self.folder_filter == filter {
            return;
        }
        self.folder_filter = filter;
        self.new_zone_folder = self.current_folder();
        self.error = None;
        self.status = None;
        self.confirm_delete = false;
        self.reconcile_selection();
        self.after_selection_change();
        self.needs_repaint = true;
    }

    fn reconcile_selection(&mut self) {
        let Some(selected) = self.selected_zone_id.clone() else {
            return;
        };
        let visible = self.visible_zone_items();
        if !visible.iter().any(|item| item.id == selected) {
            self.selected_zone_id = visible.first().map(|item| item.id.clone());
            self.after_selection_change();
        }
    }

    fn reveal_and_select(&mut self, id: &str) {
        if !self.zone_matches_filter(id) {
            self.folder_filter = FolderFilter::All;
        }
        self.selected_zone_id = Some(id.to_owned());
        self.error = None;
        self.status = None;
        self.after_selection_change();
    }

    fn after_selection_change(&mut self) {
        self.pokemon_rolls = std::array::from_fn(|_| None);
        self.pending_names = std::array::from_fn(|_| String::new());
        self.confirm_delete = false;
        let (name, folder) = self
            .selected_zone()
            .map(|zone| (effective_zone_name(zone).to_owned(), zone.folder.clone()))
            .unwrap_or_default();
        self.name_draft = name;
        self.folder_draft = folder;
        self.needs_repaint = true;
    }

    fn zone_matches_filter(&self, id: &str) -> bool {
        let Some(zone) = self.zones.iter().find(|zone| zone.id == id) else {
            return false;
        };
        match &self.folder_filter {
            FolderFilter::All => true,
            FolderFilter::Unfiled => folders::normalize(&zone.folder).is_empty(),
            FolderFilter::Folder(folder) => {
                folders::is_inside(&folders::normalize(&zone.folder), folder)
            }
        }
    }

    fn visible_zone_items(&self) -> Vec<ZoneListItem> {
        let mut zones = self
            .zones
            .iter()
            .filter(|zone| self.zone_matches_filter(&zone.id))
            .collect::<Vec<_>>();
        zones.sort_by(|left, right| {
            effective_zone_name(left)
                .to_lowercase()
                .cmp(&effective_zone_name(right).to_lowercase())
                .then_with(|| left.folder.to_lowercase().cmp(&right.folder.to_lowercase()))
                .then_with(|| left.id.cmp(&right.id))
        });
        zones
            .into_iter()
            .map(|zone| ZoneListItem {
                id: zone.id.clone(),
                name: effective_zone_name(zone).to_owned(),
                folder: folders::normalize(&zone.folder),
                pokemon_count: SECTION_TIERS
                    .iter()
                    .map(|tier| zone.sections.get(*tier).len())
                    .sum(),
            })
            .collect()
    }

    fn unique_zone_name(&self, base: &str) -> String {
        let base = base.trim();
        if !self
            .zones
            .iter()
            .any(|zone| names_equal(effective_zone_name(zone), base))
        {
            return base.to_owned();
        }
        for suffix in 2.. {
            let candidate = format!("{base} {suffix}");
            if !self
                .zones
                .iter()
                .any(|zone| names_equal(effective_zone_name(zone), &candidate))
            {
                return candidate;
            }
        }
        unreachable!("the suffix loop always returns")
    }
}

fn tier_index(tier: ZoneTier) -> usize {
    match tier {
        ZoneTier::Common => 0,
        ZoneTier::Uncommon => 1,
        ZoneTier::Rare => 2,
        ZoneTier::SuperRare => 3,
    }
}

fn tier_label(tier: ZoneTier) -> &'static str {
    match tier {
        ZoneTier::Common => "Common",
        ZoneTier::Uncommon => "Uncommon",
        ZoneTier::Rare => "Rare",
        ZoneTier::SuperRare => "Super Rare",
    }
}

fn new_zone_id() -> String {
    Uuid::new_v4().hyphenated().to_string()
}

fn no_zone_selected() -> String {
    "Select a zone first.".to_owned()
}

fn required_name(value: &str, message: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        Err(message.to_owned())
    } else {
        Ok(value.to_owned())
    }
}

fn names_equal(left: &str, right: &str) -> bool {
    left.trim().to_lowercase() == right.trim().to_lowercase()
}

fn effective_zone_name(zone: &ZoneRecord) -> &str {
    let name = zone.name.trim();
    if !name.is_empty() {
        return name;
    }
    if let Some(name) = zone
        .zone_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        return name;
    }
    "(unnamed zone)"
}

fn normalize_section_names(sections: &mut ZoneSections) {
    for tier in SECTION_TIERS {
        let mut cleaned: Vec<String> = Vec::new();
        for name in sections.get(tier).iter() {
            let name = name.trim();
            if !name.is_empty() && !cleaned.iter().any(|existing| names_equal(existing, name)) {
                cleaned.push(name.to_owned());
            }
        }
        *sections.get_mut(tier) = cleaned;
    }
}

fn website_zone_json(zone: &ZoneRecord) -> Result<String, String> {
    let name = zone.name.trim();
    let name = if name.is_empty() {
        zone.zone_name.as_deref().unwrap_or_default().trim()
    } else {
        name
    };
    if name.is_empty() {
        return Err("Give the zone a name before exporting it.".to_owned());
    }
    let payload = WebsiteZoneExport {
        zone_name: name,
        sections: &zone.sections,
    };
    serde_json::to_string_pretty(&payload)
        .map_err(|error| format!("Could not encode zone: {error}"))
}

fn parse_zone_import(json: &str, fallback_name: &str, folder: &str) -> Result<ZoneRecord, String> {
    if json.trim().is_empty() {
        return Err("Invalid zone file: the file is empty.".to_owned());
    }
    let sanitized = pokemon_rpg_studio_core::json::sanitize_lenient_json(json);
    let mut zone = serde_json::from_str::<ZoneRecord>(sanitized.as_ref())
        .map_err(|error| format!("Invalid zone file: {error}"))?;
    let name = if !zone.name.trim().is_empty() {
        zone.name.trim().to_owned()
    } else if let Some(name) = zone
        .zone_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        name.to_owned()
    } else {
        fallback_name.trim().to_owned()
    };
    if name.is_empty() {
        return Err("Invalid zone file: no zoneName, name, or filename was supplied.".to_owned());
    }

    let now = Utc::now();
    zone.id = new_zone_id();
    zone.name = name;
    zone.zone_name = None;
    zone.folder = folders::normalize(folder);
    zone.created_at = now;
    zone.updated_at = now;
    normalize_section_names(&mut zone.sections);
    Ok(zone)
}

fn import_destination_label(filter: &FolderFilter) -> String {
    match filter {
        FolderFilter::All | FolderFilter::Unfiled => "No folder".to_owned(),
        FolderFilter::Folder(path) => path.clone(),
    }
}

fn safe_file_stem(name: &str) -> String {
    let stem = name
        .chars()
        .map(|character| {
            if character.is_alphanumeric() || matches!(character, '-' | '_' | ' ') {
                character
            } else {
                '-'
            }
        })
        .collect::<String>();
    let stem = stem.trim().trim_matches('.');
    if stem.is_empty() {
        "zone".to_owned()
    } else {
        stem.chars().take(80).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand::rngs::StdRng;
    use serde_json::json;

    fn page_with_zone() -> EncountersPage {
        let mut page = EncountersPage::new();
        page.create_zone("Viridian Forest", "Kanto").unwrap();
        page
    }

    #[test]
    fn external_zone_loading_and_mutation_expose_integration_state() {
        let mut page = EncountersPage::new();
        let external = ZoneRecord {
            id: "external-zone".to_owned(),
            name: "External Zone".to_owned(),
            folder: "Shared".to_owned(),
            ..ZoneRecord::default()
        };
        page.set_zones(vec![external]);
        assert!(!page.is_dirty());
        assert_eq!(page.selected_zone_id(), Some("external-zone"));

        assert!(page.set_selected_zone_id(None));
        assert_eq!(page.selected_zone_id(), None);
        page.zones_mut()[0].name = "Edited externally".to_owned();
        assert!(page.is_dirty());
        assert_eq!(page.zones()[0].name, "Edited externally");
        page.mark_clean();
        assert!(!page.is_dirty());

        page.zones_mut().clear();
        assert_eq!(page.selected_zone_id(), None);
        assert!(page.selected_zone().is_none());
    }

    #[test]
    fn zone_creation_rename_duplicate_delete_and_dirty_tracking() {
        let mut page = EncountersPage::new();
        assert!(page.zones().is_empty());
        assert!(!page.is_dirty());
        assert!(page.create_zone("  ", "").is_err());

        let id = page
            .create_zone("  Viridian Forest  ", " Region / /Kanto ")
            .unwrap();
        assert_eq!(page.selected_zone_id(), Some(id.as_str()));
        assert_eq!(page.selected_id(), Some(id.as_str()));
        assert_eq!(page.zones()[0].name, "Viridian Forest");
        assert_eq!(page.zones()[0].folder, "Region/Kanto");
        assert!(page.is_dirty());

        page.mark_clean();
        assert!(!page.dirty());
        page.rename_selected_zone("  Route 2  ").unwrap();
        assert_eq!(page.selected_zone().unwrap().name, "Route 2");
        assert!(page.is_dirty());

        let duplicate = page.duplicate_selected_zone().unwrap();
        assert_ne!(duplicate, id);
        assert_eq!(page.zones().len(), 2);
        let copy = page.selected_zone().unwrap();
        assert_eq!(copy.name, "Route 2 (Copy)");
        assert_eq!(copy.folder, "Region/Kanto");
        assert_eq!(copy.sections, page.zones()[0].sections);

        assert!(page.select_zone(&id));
        page.delete_selected_zone().unwrap();
        assert_eq!(page.zones().len(), 1);
        assert_eq!(page.selected_zone_id(), Some(duplicate.as_str()));
        assert!(!page.select_zone("missing"));
    }

    #[test]
    fn section_mutation_and_seeded_pokemon_rolling() {
        let mut page = page_with_zone();
        for (tier, name) in [
            (ZoneTier::Common, "Pikachu"),
            (ZoneTier::Uncommon, "Pidgey"),
            (ZoneTier::Rare, "Abra"),
            (ZoneTier::SuperRare, "Mew"),
        ] {
            page.add_pokemon(tier, name).unwrap();
            assert_eq!(page.selected_zone().unwrap().sections.get(tier), &[name]);
        }
        page.add_pokemon(ZoneTier::Common, "Bulbasaur").unwrap();
        page.add_pokemon(ZoneTier::Common, "Charmander").unwrap();
        assert!(page.add_pokemon(ZoneTier::Common, " pikachu ").is_err());
        assert!(page.add_pokemon(ZoneTier::Common, " ").is_err());

        let names = page.selected_zone().unwrap().sections.common.clone();
        let mut expected_rng = StdRng::seed_from_u64(42);
        let expected = names[expected_rng.gen_range(0..names.len())].clone();
        let mut rng = StdRng::seed_from_u64(42);
        let rolled = page
            .roll_pokemon_with_rng(ZoneTier::Common, &mut rng)
            .unwrap();
        assert_eq!(rolled, expected);
        assert_eq!(page.rolled_pokemon(ZoneTier::Common), Some(rolled.as_str()));

        let removed = page
            .remove_pokemon(ZoneTier::Common, &rolled.to_uppercase())
            .unwrap();
        assert_eq!(removed, rolled);
        assert_eq!(page.rolled_pokemon(ZoneTier::Common), None);
        assert!(
            !page
                .selected_zone()
                .unwrap()
                .sections
                .common
                .contains(&rolled)
        );
        assert!(
            page.roll_pokemon_with_rng(ZoneTier::Rare, &mut StdRng::seed_from_u64(1))
                .is_ok()
        );
        page.remove_pokemon(ZoneTier::Rare, "Abra").unwrap();
        assert!(
            page.roll_pokemon_with_rng(ZoneTier::Rare, &mut StdRng::seed_from_u64(1))
                .is_err()
        );
    }

    #[test]
    fn encounter_values_d20_and_outbreak_use_the_complete_core_rule() {
        let mut page = EncountersPage::new();
        page.set_encounter_value(-4);
        assert_eq!(page.encounter_value(), 0);
        assert_eq!(
            page.roll_encounter_rule_with_rng(&mut StdRng::seed_from_u64(1))
                .label,
            "0 encounter"
        );

        page.set_encounter_value(3);
        assert_eq!(
            page.roll_encounter_rule_with_rng(&mut StdRng::seed_from_u64(1))
                .label,
            "2 encounters"
        );
        page.set_encounter_value(99);
        assert_eq!(page.encounter_value(), 20);
        let outbreak = page.roll_encounter_rule_with_rng(&mut StdRng::seed_from_u64(7));
        assert!(outbreak.label.starts_with("Outbreak: "));
        assert!(outbreak.detail.contains("d100 ("));
        assert!(outbreak.detail.contains(" = "));

        let mut expected_rng = StdRng::seed_from_u64(19);
        let expected_value = Dice::roll(20, &mut expected_rng);
        let expected_rule = Dice::resolve_encounter_rule(expected_value, &mut expected_rng);
        let mut rng = StdRng::seed_from_u64(19);
        let actual_rule = page.roll_encounter_d20_with_rng(&mut rng);
        assert_eq!(page.encounter_value(), expected_value);
        assert_eq!(actual_rule, expected_rule);
        assert_eq!(page.encounter_rule(), Some(&expected_rule));
        assert_eq!(OUTBREAK_TABLE.len(), 5);
    }

    #[test]
    fn folder_filters_include_descendants_and_import_uses_website_shape() {
        let mut page = EncountersPage::new();
        page.create_zone("Forest", "Region/Forest").unwrap();
        page.add_pokemon(ZoneTier::SuperRare, "Mew").unwrap();
        page.create_zone("Cave", "Region/Cave").unwrap();
        page.create_zone("Other", "Elsewhere").unwrap();
        page.create_zone("Unfiled", "").unwrap();

        page.set_folder_filter(FolderFilter::Folder("region".to_owned()));
        let visible = page
            .visible_zone_items()
            .into_iter()
            .map(|item| item.name)
            .collect::<Vec<_>>();
        assert_eq!(visible, ["Cave", "Forest"]);

        let export_page = {
            let mut page = EncountersPage::new();
            page.create_zone("Website Zone", "Desktop/Only").unwrap();
            page.add_pokemon(ZoneTier::Common, "Pikachu").unwrap();
            page.add_pokemon(ZoneTier::SuperRare, "Mew").unwrap();
            page
        };
        let json = export_page.export_selected_zone_json().unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value.as_object().unwrap().len(), 2);
        assert_eq!(value["zoneName"], json!("Website Zone"));
        assert_eq!(value["sections"]["common"], json!(["Pikachu"]));
        assert_eq!(value["sections"]["superRare"], json!(["Mew"]));
        assert!(value.get("id").is_none());
        assert!(value.get("folder").is_none());

        let mut imported = EncountersPage::new();
        imported.set_folder_filter(FolderFilter::Folder("Region/Imported".to_owned()));
        let new_id = imported.import_zone_json(&json, "fallback").unwrap();
        let zone = imported.selected_zone().unwrap();
        assert_eq!(zone.id, new_id);
        assert_eq!(zone.name, "Website Zone");
        assert_eq!(zone.zone_name, None);
        assert_eq!(zone.folder, "Region/Imported");
        assert_eq!(zone.sections, export_page.zones()[0].sections);
        assert!(imported.is_dirty());

        let before = imported.zones().len();
        assert!(imported.import_zone_json("not json", "fallback").is_err());
        assert_eq!(imported.zones().len(), before);
    }

    #[test]
    fn import_cleans_names_and_deduplicates_section_entries() {
        let mut page = EncountersPage::new();
        let id = page
            .import_zone_json(
                r#"{
                    // Website exports may be hand edited.
                    "zoneName": "  Imported Zone  ",
                    "sections": {
                        "common": [" Pikachu ", "pikachu", null, ""],
                        "uncommon": null,
                        "rare": ["Abra"],
                        "superRare": ["Mew",],
                    },
                }"#,
                "fallback",
            )
            .unwrap();
        let zone = page.zones().iter().find(|zone| zone.id == id).unwrap();
        assert_eq!(zone.name, "Imported Zone");
        assert_eq!(zone.sections.common, ["Pikachu"]);
        assert_eq!(zone.sections.rare, ["Abra"]);
        assert_eq!(zone.sections.super_rare, ["Mew"]);
    }

    #[test]
    fn populated_page_renders_in_egui() {
        let mut page = page_with_zone();
        for tier in SECTION_TIERS {
            page.add_pokemon(tier, "Pikachu").unwrap();
            page.add_pokemon(tier, "Mew").unwrap();
            page.roll_pokemon_with_rng(tier, &mut StdRng::seed_from_u64(5))
                .unwrap();
        }
        page.set_encounter_value(20);
        page.roll_encounter_rule_with_rng(&mut StdRng::seed_from_u64(7));

        egui::__run_test_ui(|ui| {
            ui.set_max_width(1000.0);
            page.ui(ui);
        });
    }
}
