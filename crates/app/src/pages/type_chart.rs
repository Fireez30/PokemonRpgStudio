//! The Tools > Type Chart page.
//!
//! The chart is deliberately rendered from the injected [`TypeChart`], rather
//! than from the built-in type enum.  This keeps hand-edited `type_chart.json`
//! files (including their display order and custom types) visible in the UI.

use std::path::PathBuf;

use egui::{
    Align2, Color32, CornerRadius, FontId, Frame, Label, RichText, ScrollArea, Sense, Stroke,
    StrokeKind, Ui,
};
use pokemon_rpg_studio_core::data::GameData;
use pokemon_rpg_studio_core::rules::TypeChart;

use crate::theme::{Palette, SPACING_MD, SPACING_SM, context_palette, text_on, type_color};
use crate::widgets::{card, section, type_badges};

pub const NO_TYPE: &str = "—";
const EMPTY_CHART_ERROR: &str =
    "The type chart has no types. Add types to type_chart.json and reload the data.";
const ROW_HEADER_WIDTH: f32 = 96.0;
const CELL_WIDTH: f32 = 58.0;
const CELL_HEIGHT: f32 = 28.0;
const CELL_GAP: f32 = 2.0;

/// One cell of the chart: `attacking` used on `defending`.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeChartCell {
    pub attacking: String,
    pub defending: String,
    pub multiplier: f64,
}

impl TypeChartCell {
    pub fn text(&self) -> String {
        format!("×{}", TypeChart::format(self.multiplier))
    }

    pub fn tooltip(&self) -> String {
        format!(
            "{} → {}: ×{} ({})",
            self.attacking,
            self.defending,
            TypeChart::format(self.multiplier),
            TypeChart::describe(self.multiplier)
        )
    }
}

/// One defending-type row, with cells in attacking chart order.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeChartRow {
    pub defending: String,
    pub cells: Vec<TypeChartCell>,
}

/// Attacking types grouped by the damage multiplier they deal to the chosen
/// defender.  Neutral groups are intentionally not constructed.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeMultiplierGroup {
    pub multiplier: f64,
    pub types: Vec<String>,
}

impl TypeMultiplierGroup {
    pub fn label(&self) -> String {
        format!("×{}", TypeChart::format(self.multiplier))
    }

    pub fn description(&self) -> &'static str {
        TypeChart::describe(self.multiplier)
    }
}

/// Owned state for the Type Chart tool.
///
/// `set_data` installs a complete shared snapshot and takes its chart and data
/// path.  `set_type_chart` can subsequently override just the chart; the
/// override is also reflected in the owned `GameData` snapshot so the two
/// accessors cannot disagree.
#[derive(Clone, Debug)]
pub struct TypeChartPage {
    data: GameData,
    chart: TypeChart,
    rows: Vec<TypeChartRow>,
    first_type: Option<String>,
    second_type: Option<String>,
    defender_types: Vec<String>,
    groups: Vec<TypeMultiplierGroup>,
    error: Option<String>,
}

impl Default for TypeChartPage {
    fn default() -> Self {
        let mut page = Self {
            data: GameData::default(),
            chart: TypeChart::default(),
            rows: Vec::new(),
            first_type: None,
            second_type: None,
            defender_types: Vec::new(),
            groups: Vec::new(),
            error: None,
        };
        page.rebuild();
        page
    }
}

impl TypeChartPage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Install a shared game-data snapshot, including its editable chart.
    pub fn set_data(&mut self, data: GameData) {
        let chart = data.type_chart.clone();
        self.data = data;
        self.set_type_chart(chart);
    }

    /// Install a chart without discarding the current data-folder path.
    /// Selection is retained when the same type still exists, and otherwise
    /// falls back to the first chart type (or no selection for an empty chart).
    pub fn set_type_chart(&mut self, chart: TypeChart) {
        self.data.type_chart = chart.clone();
        self.chart = chart;
        self.rebuild();
    }

    pub fn data(&self) -> &GameData {
        &self.data
    }

    pub fn chart(&self) -> &TypeChart {
        &self.chart
    }

    /// Alias for callers that prefer the model's full name.
    pub fn type_chart(&self) -> &TypeChart {
        self.chart()
    }

    pub fn types(&self) -> &[String] {
        &self.chart.types
    }

    pub fn rows(&self) -> &[TypeChartRow] {
        &self.rows
    }

    pub fn first_type(&self) -> Option<&str> {
        self.first_type.as_deref()
    }

    /// `None` means a single defending type.
    pub fn second_type(&self) -> Option<&str> {
        self.second_type.as_deref()
    }

    pub fn defender_types(&self) -> &[String] {
        &self.defender_types
    }

    /// Non-neutral damage-taken groups, sorted from largest to smallest
    /// multiplier; types within each group retain chart order.
    pub fn groups(&self) -> &[TypeMultiplierGroup] {
        &self.groups
    }

    /// Alias emphasizing that these groups are the damage-taken summary.
    pub fn damage_taken_groups(&self) -> &[TypeMultiplierGroup] {
        self.groups()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The editable chart path, or `None` while using the built-in chart with
    /// no configured data folder.
    pub fn chart_file(&self) -> Option<PathBuf> {
        if self.data.data_dir_string().trim().is_empty() {
            None
        } else {
            Some(self.data.file_path(TypeChart::FILE_NAME))
        }
    }

    /// Select the first defending type.  Returns `false` and leaves the old
    /// selection intact when the name is not in the injected chart.
    pub fn set_first_type(&mut self, type_name: impl AsRef<str>) -> bool {
        let second = self.second_type.clone();
        self.set_defending_types(type_name, second.as_deref())
    }

    /// Select the optional second defending type.  `None` and blank strings
    /// both mean single-type damage taken.
    pub fn set_second_type(&mut self, type_name: Option<&str>) -> bool {
        let first = self.first_type.clone();
        let Some(first) = first else {
            if type_name
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .is_none()
            {
                self.second_type = None;
                self.error = empty_chart_error(&self.chart);
                self.update_defender();
                return true;
            }
            self.error =
                Some("Choose a first defending type before choosing a second type.".to_owned());
            return false;
        };
        self.set_defending_types(first, type_name)
    }

    pub fn clear_second_type(&mut self) {
        self.second_type = None;
        self.error = empty_chart_error(&self.chart);
        self.update_defender();
    }

    /// Set both defending types atomically.  Duplicate types are allowed in
    /// the controls but are counted once, matching `TypeChart`'s rules.
    pub fn set_defending_types(&mut self, first: impl AsRef<str>, second: Option<&str>) -> bool {
        let first_value = first.as_ref().trim();
        let Some(first) = canonical_type(&self.chart.types, first_value) else {
            self.error = Some(format!(
                "The defending type “{first_value}” is not present in this chart."
            ));
            return false;
        };
        let second = match second.map(str::trim).filter(|value| !value.is_empty()) {
            None => None,
            Some(value) => match canonical_type(&self.chart.types, value) {
                Some(value) => Some(value),
                None => {
                    self.error = Some(format!(
                        "The defending type “{value}” is not present in this chart."
                    ));
                    return false;
                }
            },
        };
        self.first_type = Some(first);
        self.second_type = second;
        self.error = None;
        self.update_defender();
        true
    }

    /// Clicking a row header uses this operation: pick that row as a single
    /// defender and clear the second type.
    pub fn select_defender(&mut self, type_name: impl AsRef<str>) -> bool {
        self.set_defending_types(type_name, None)
    }

    /// Multiplier for one attacking type against the current defender.
    pub fn damage_multiplier(&self, attacking: &str) -> f64 {
        self.chart
            .multiplier(attacking, self.defender_types.as_slice())
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Type Chart").heading().strong());
        ui.label(
            RichText::new(
                "Damage multiplier of an attacking type (column) on a defending type (row). Dual types multiply; neutral ×1 results are omitted from the summary.",
            )
            .weak(),
        );
        ui.add_space(SPACING_SM);
        self.show_messages(ui);
        self.show_defender(ui);
        ui.add_space(SPACING_MD);
        self.show_chart(ui);
    }

    fn rebuild(&mut self) {
        self.rows = build_rows(&self.chart);
        self.reconcile_selection();
        self.update_defender();
        self.error = empty_chart_error(&self.chart);
    }

    fn reconcile_selection(&mut self) {
        let types = self.chart.types.clone();
        self.first_type = self
            .first_type
            .as_deref()
            .and_then(|value| canonical_type(&types, value))
            .or_else(|| types.first().cloned());
        self.second_type = self
            .second_type
            .as_deref()
            .and_then(|value| canonical_type(&types, value));
    }

    fn update_defender(&mut self) {
        let candidates = [self.first_type.clone(), self.second_type.clone()];
        let mut defenders: Vec<String> = Vec::new();
        for candidate in candidates.into_iter().flatten() {
            let candidate = candidate.trim();
            if candidate.is_empty()
                || defenders
                    .iter()
                    .any(|existing| same_type(existing, candidate))
            {
                continue;
            }
            defenders.push(candidate.to_owned());
        }
        self.groups = build_groups(&self.chart, &defenders);
        self.defender_types = defenders;
    }

    fn show_messages(&self, ui: &mut Ui) {
        let Some(error) = self.error.clone() else {
            return;
        };
        let colors = context_palette(ui.ctx());
        Frame::NONE
            .fill(colors.error.linear_multiply(0.12))
            .stroke(Stroke::new(1.0, colors.error))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.colored_label(colors.error, format!("⚠ {error}"));
            });
        ui.add_space(SPACING_SM);
    }

    fn show_defender(&mut self, ui: &mut Ui) {
        section(ui, "Damage taken by a Pokémon", |ui| {
            if self.chart.types.is_empty() {
                ui.label("No defending types are available in the injected chart.");
                return;
            }

            let types = self.chart.types.clone();
            let mut first = self.first_type.clone();
            let mut second = self.second_type.clone();
            ui.horizontal_wrapped(|ui| {
                ui.label("Type 1");
                egui::ComboBox::from_id_salt("type_chart_first_type")
                    .selected_text(first.clone().unwrap_or_else(|| "Select type".to_owned()))
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for name in &types {
                            if ui
                                .selectable_label(first.as_deref() == Some(name.as_str()), name)
                                .clicked()
                            {
                                first = Some(name.clone());
                                ui.close();
                            }
                        }
                    });

                ui.label("Type 2");
                egui::ComboBox::from_id_salt("type_chart_second_type")
                    .selected_text(second.clone().unwrap_or_else(|| NO_TYPE.to_owned()))
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(second.is_none(), format!("{NO_TYPE} (single type)"))
                            .clicked()
                        {
                            second = None;
                            ui.close();
                        }
                        for name in &types {
                            if ui
                                .selectable_label(second.as_deref() == Some(name.as_str()), name)
                                .clicked()
                            {
                                second = Some(name.clone());
                                ui.close();
                            }
                        }
                    });
            });

            if first != self.first_type || second != self.second_type {
                self.first_type = first;
                self.second_type = second;
                self.error = None;
                self.update_defender();
            }

            ui.add_space(SPACING_SM);
            if self.defender_types.is_empty() {
                ui.label("Choose a defending type to see its matchups.");
            } else {
                type_badges(ui, self.defender_types.iter().map(String::as_str));
            }

            ui.add_space(SPACING_SM);
            if self.groups.is_empty() {
                if !self.defender_types.is_empty() {
                    ui.label(
                        "No weaknesses, resistances, or immunities: every attacking type is neutral (×1).",
                    );
                }
            } else {
                let groups = self.groups.clone();
                for group in groups {
                    ui.horizontal_wrapped(|ui| {
                        let _ = multiplier_badge(ui, group.multiplier, &context_palette(ui.ctx()));
                        ui.label(RichText::new(group.description()).weak());
                        type_badges(ui, group.types.iter().map(String::as_str));
                    });
                    ui.add_space(2.0);
                }
            }
        });
    }

    fn show_chart(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            ui.label(
                RichText::new("Complete effectiveness matrix")
                    .size(17.0)
                    .strong(),
            );
            ui.label(
                RichText::new("Rows are defending types; columns are attacking types. Scroll horizontally to see every column. Click a row header to use that type as a single defender.")
                    .weak(),
            );
            ui.add_space(SPACING_SM);

            if self.chart.types.is_empty() {
                ui.label("The matrix is empty because the injected chart contains no types.");
                return;
            }

            let types = self.chart.types.clone();
            let rows = self.rows.clone();
            let colors = context_palette(ui.ctx());
            let mut picked = None;
            let matrix_width = ROW_HEADER_WIDTH + types.len() as f32 * (CELL_WIDTH + CELL_GAP);

            ScrollArea::horizontal()
                .id_salt("type_chart_matrix_horizontal")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_min_width(matrix_width);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = CELL_GAP;
                            let _ = paint_cell(
                                ui,
                                egui::vec2(ROW_HEADER_WIDTH, CELL_HEIGHT),
                                "Def ↓  Atk →",
                                colors.surface_alt,
                                colors.text,
                                "Defending types are rows; attacking types are columns",
                                Sense::hover(),
                                11.0,
                            );
                            for attacking in &types {
                                let fill = type_color(attacking);
                                let _ = paint_cell(
                                    ui,
                                    egui::vec2(CELL_WIDTH, CELL_HEIGHT),
                                    attacking,
                                    fill,
                                    text_on(fill),
                                    format!("Attacking type: {attacking}"),
                                    Sense::hover(),
                                    10.0,
                                );
                            }
                        });
                        ui.add_space(CELL_GAP);

                        for row in &rows {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = CELL_GAP;
                                let fill = type_color(&row.defending);
                                let selected = self
                                    .defender_types
                                    .iter()
                                    .any(|selected| same_type(selected, &row.defending));
                                let response = ui.add_sized(
                                    [ROW_HEADER_WIDTH, CELL_HEIGHT],
                                    egui::Button::new(
                                        RichText::new(&row.defending)
                                            .size(11.0)
                                            .strong()
                                            .color(text_on(fill)),
                                    )
                                    .fill(fill)
                                    .stroke(Stroke::new(
                                        if selected { 2.0 } else { 1.0 },
                                        if selected {
                                            colors.accent
                                        } else {
                                            colors.border
                                        },
                                    ))
                                    .corner_radius(CornerRadius::same(4)),
                                );
                                if response
                                    .on_hover_text(format!("Show what hits {}", row.defending))
                                    .clicked()
                                {
                                    picked = Some(row.defending.clone());
                                }

                                for cell in &row.cells {
                                    let fill = effectiveness_fill(cell.multiplier, &colors);
                                    let _ = paint_cell(
                                        ui,
                                        egui::vec2(CELL_WIDTH, CELL_HEIGHT),
                                        cell.text(),
                                        fill,
                                        colors.text,
                                        cell.tooltip(),
                                        Sense::hover(),
                                        12.0,
                                    );
                                }
                            });
                            ui.add_space(CELL_GAP);
                        }
                    });
                });

            if let Some(type_name) = picked {
                let _ = self.select_defender(type_name);
            }

            ui.add_space(SPACING_SM);
            self.show_legend(ui, &colors);
            ui.add_space(SPACING_SM);
            if let Some(path) = self.chart_file() {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Editable data:");
                    ui.add(Label::new(path.display().to_string()).selectable(true));
                });
                ui.label(
                    RichText::new(
                        "Edit this JSON file, then use Settings → Game data → Reload data. Missing multipliers mean neutral ×1.",
                    )
                    .weak(),
                );
            } else {
                ui.label(
                    RichText::new(
                        "Using the built-in default chart. Inject GameData with a data folder to show the editable type_chart.json path.",
                    )
                    .weak(),
                );
            }
        });
    }

    fn show_legend(&self, ui: &mut Ui, colors: &Palette) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Legend:").strong());
            for (multiplier, label) in [
                (0.0, "no effect"),
                (0.5, "resisted"),
                (1.0, "neutral"),
                (2.0, "super effective"),
                (4.0, "dual-type weakness"),
            ] {
                let _ = multiplier_badge(ui, multiplier, colors);
                ui.label(label);
            }
        });
    }
}

fn empty_chart_error(chart: &TypeChart) -> Option<String> {
    if chart.types.is_empty() {
        Some(EMPTY_CHART_ERROR.to_owned())
    } else {
        None
    }
}

fn same_type(left: &str, right: &str) -> bool {
    left.trim().to_lowercase() == right.trim().to_lowercase()
}

fn canonical_type(types: &[String], value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    types
        .iter()
        .find(|candidate| same_type(candidate, value))
        .cloned()
}

fn build_rows(chart: &TypeChart) -> Vec<TypeChartRow> {
    chart
        .types
        .iter()
        .map(|defending| TypeChartRow {
            defending: defending.clone(),
            cells: chart
                .types
                .iter()
                .map(|attacking| TypeChartCell {
                    attacking: attacking.clone(),
                    defending: defending.clone(),
                    multiplier: chart.multiplier(attacking.as_str(), defending.as_str()),
                })
                .collect(),
        })
        .collect()
}

fn build_groups(chart: &TypeChart, defenders: &[String]) -> Vec<TypeMultiplierGroup> {
    let mut groups: Vec<TypeMultiplierGroup> = Vec::new();
    for (attacking, multiplier) in chart.damage_taken(defenders) {
        if multiplier == 1.0 {
            continue;
        }
        if let Some(group) = groups
            .iter_mut()
            .find(|group| group.multiplier == multiplier)
        {
            group.types.push(attacking);
        } else {
            groups.push(TypeMultiplierGroup {
                multiplier,
                types: vec![attacking],
            });
        }
    }
    groups.sort_by(|left, right| right.multiplier.total_cmp(&left.multiplier));
    groups
}

fn effectiveness_fill(multiplier: f64, colors: &Palette) -> Color32 {
    if multiplier == 0.0 {
        colors.muted.linear_multiply(0.45)
    } else if multiplier < 1.0 {
        colors.error.linear_multiply(0.35)
    } else if multiplier > 1.0 {
        colors.success.linear_multiply(0.35)
    } else {
        colors.surface_alt
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_cell(
    ui: &mut Ui,
    size: egui::Vec2,
    text: impl ToString,
    fill: Color32,
    text_color: Color32,
    tooltip: impl Into<String>,
    sense: Sense,
    font_size: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, sense);
    let radius = CornerRadius::same(4);
    ui.painter().rect_filled(rect, radius, fill);
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, context_palette(ui.ctx()).border),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(font_size),
        text_color,
    );
    response.on_hover_text(tooltip.into())
}

fn multiplier_badge(ui: &mut Ui, multiplier: f64, colors: &Palette) -> egui::Response {
    let fill = effectiveness_fill(multiplier, colors);
    paint_cell(
        ui,
        egui::vec2(64.0, 24.0),
        format!("×{}", TypeChart::format(multiplier)),
        fill,
        colors.text,
        TypeChart::describe(multiplier),
        Sense::hover(),
        12.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group_types(page: &TypeChartPage, multiplier: f64) -> Vec<&str> {
        page.groups()
            .iter()
            .find(|group| group.multiplier == multiplier)
            .map(|group| group.types.iter().map(String::as_str).collect::<Vec<_>>())
            .unwrap_or_default()
    }

    #[test]
    fn default_chart_is_complete_and_in_reference_order() {
        let page = TypeChartPage::new();
        let expected = TypeChart::DEFAULT_TYPES
            .iter()
            .map(|value| (*value).to_owned())
            .collect::<Vec<_>>();
        assert_eq!(page.types(), expected.as_slice());
        assert_eq!(page.types().len(), 21);
        assert_eq!(page.rows().len(), 21);
        assert!(page.rows().iter().all(|row| row.cells.len() == 21));
        assert_eq!(page.rows()[0].defending, "Bug");
        assert_eq!(page.rows()[0].cells[0].attacking, "Bug");
        assert_eq!(page.rows()[6].defending, "Fire");
        assert_eq!(page.rows()[6].cells[17].attacking, "Water");
        assert_eq!(page.rows()[6].cells[17].multiplier, 2.0);
        assert_eq!(page.first_type(), Some("Bug"));
        assert_eq!(page.second_type(), None);
    }

    #[test]
    fn dual_type_summary_multiplies_and_excludes_neutral() {
        let mut page = TypeChartPage::new();
        assert!(page.set_defending_types("Fire", Some("Flying")));
        assert_eq!(page.defender_types(), ["Fire", "Flying"]);

        // These are products from the built-in chart, not hard-coded UI
        // values: Bug .5*.5, Fighting 1*.5, Ground 2*0, Rock 2*2,
        // and Water 2*1 respectively.
        assert_eq!(page.damage_multiplier("Bug"), 0.25);
        assert_eq!(page.damage_multiplier("Fighting"), 0.5);
        assert_eq!(page.damage_multiplier("Ground"), 0.0);
        assert_eq!(page.damage_multiplier("Rock"), 4.0);
        assert_eq!(page.damage_multiplier("Water"), 2.0);
        assert_eq!(group_types(&page, 4.0), ["Rock"]);
        assert_eq!(group_types(&page, 2.0), ["Electric", "Water", "Sound"]);
        assert_eq!(
            group_types(&page, 0.5),
            ["Fairy", "Fighting", "Fire", "Steel"]
        );
        assert_eq!(group_types(&page, 0.25), ["Bug", "Grass"]);
        assert_eq!(group_types(&page, 0.0), ["Ground"]);
        assert_eq!(page.groups().len(), 5);
        assert!(page.groups().iter().all(|group| group.multiplier != 1.0));
        assert!(page.groups().iter().all(|group| {
            group.label() == format!("×{}", TypeChart::format(group.multiplier))
        }));
    }

    #[test]
    fn injected_chart_controls_row_column_order_and_missing_values() {
        let chart = TypeChart::from_json(
            r#"{
                "types": ["Water", "Fire", "Grass"],
                "damage_taken": {
                    "Water": { "Fire": 0.5, "Grass": 2 },
                    "Fire": { "Water": 2 },
                    "Grass": { "Fire": 2, "Water": 2 }
                }
            }"#,
        )
        .unwrap();
        let mut page = TypeChartPage::new();
        page.set_type_chart(chart);

        assert_eq!(page.types(), ["Water", "Fire", "Grass"]);
        assert_eq!(
            page.rows()
                .iter()
                .map(|row| row.defending.as_str())
                .collect::<Vec<_>>(),
            ["Water", "Fire", "Grass"]
        );
        assert_eq!(
            page.rows()[0]
                .cells
                .iter()
                .map(|cell| cell.attacking.as_str())
                .collect::<Vec<_>>(),
            ["Water", "Fire", "Grass"]
        );
        // Water → Water is absent and therefore neutral; Fire → Water is
        // read from damage_taken[Water][Fire].
        assert_eq!(page.rows()[0].cells[0].multiplier, 1.0);
        assert_eq!(page.rows()[0].cells[1].multiplier, 0.5);
        assert_eq!(page.rows()[0].cells[2].multiplier, 2.0);
        assert_eq!(page.first_type(), Some("Water"));
        assert_eq!(page.data().type_chart.types, ["Water", "Fire", "Grass"]);
    }

    #[test]
    fn data_injection_installs_chart_and_editable_path() {
        let mut data = GameData::default();
        data.type_chart = TypeChart::from_json(
            r#"{
                "types": ["Sound", "Light"],
                "damage_taken": { "Sound": { "Light": 4 } }
            }"#,
        )
        .unwrap();
        data.data_dir = "/tmp/pokemon-chart-data".to_owned();
        let mut page = TypeChartPage::new();
        page.set_data(data);

        assert_eq!(page.types(), ["Sound", "Light"]);
        assert_eq!(page.rows()[0].cells[1].multiplier, 4.0);
        assert_eq!(
            page.chart_file(),
            Some(std::path::PathBuf::from(
                "/tmp/pokemon-chart-data/type_chart.json"
            ))
        );
        assert_eq!(page.data().type_chart.types, ["Sound", "Light"]);
    }

    #[test]
    fn duplicate_defenders_are_counted_once_and_empty_charts_are_safe() {
        let mut page = TypeChartPage::new();
        assert!(page.set_defending_types("Fire", Some("fire")));
        assert_eq!(page.defender_types(), ["Fire"]);
        assert_eq!(page.damage_multiplier("Water"), 2.0);

        let mut empty = TypeChart::default();
        empty.types.clear();
        page.set_type_chart(empty);
        assert!(page.rows().is_empty());
        assert!(page.groups().is_empty());
        assert_eq!(page.first_type(), None);
        assert!(page.error().is_some());
        page.clear_second_type();
        assert!(page.error().is_some());
        egui::__run_test_ui(|ui| page.ui(ui));
    }

    #[test]
    fn populated_page_renders_in_egui() {
        let mut page = TypeChartPage::new();
        page.set_defending_types("Fire", Some("Flying"));
        egui::__run_test_ui(|ui| {
            ui.set_max_width(1000.0);
            page.ui(ui);
        });
    }
}
