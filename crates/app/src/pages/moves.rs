//! Searchable move reference with learnset details.
//!
//! The page owns its [`GameData`] snapshot and caches catalog-derived rows.
//! Call [`MovesPage::set_data`] after loading or replacing game data; filter and
//! sort changes refresh the cached rows without rebuilding anything per frame.

use std::collections::BTreeMap;

use egui::{Label, RichText, ScrollArea, Sense, TextEdit, Ui};
use egui_extras::{Column, TableBuilder};
use pokemon_rpg_studio_core::data::{GameCatalog, GameData, MoveFilter, MoveLearner};
use pokemon_rpg_studio_core::models::{Formatting, MoveData, MoveSortKey};

use crate::services::copy_text;
use crate::theme::{SPACING_SM, context_palette, inner_scroll_max_height};
use crate::widgets::{card, class_badge, section, type_badge, type_badges};

pub const ANY_OPTION: &str = "All";
const DETAILS_BREAKPOINT: f32 = 1_050.0;
const DETAILS_WIDTH: f32 = 360.0;
const TABLE_MIN_WIDTH: f32 = 940.0;
/// Vertical budget above the table and details pane: top bar, page heading,
/// filter row and table header, plus breathing room below. The pages live
/// inside the shell's outer page scroll, so the height cap is derived from
/// the window height to fill the space free below instead of a fixed value.
const TABLE_HEIGHT_RESERVE: f32 = 280.0;
/// Shortest the table and details pane may get on small windows.
const TABLE_MIN_HEIGHT: f32 = 320.0;
// The wide layout places both panes inside `ui.horizontal`, whose children
// only see the current line height (about one widget) as available height.
// A scroll area sizes itself from that available height, so without an
// explicit floor the table collapses to a few rows and hides the rest
// behind its virtualization buffer. Passing the window-derived height as
// `min_scrolled_height` as well as the cap makes each pane fill the
// vertical space; `auto_shrink` still shrinks a pane when its content is
// shorter than that.
const LEARNER_METHOD_ORDER: [&str; 5] = ["Level-up", "Evolution", "TM", "Tutor", "Egg"];

/// One visible move and its distinct-Pokémon learner count.
#[derive(Clone, Debug)]
pub struct MoveRow {
    pub move_data: MoveData,
    pub learner_count: usize,
}

impl MoveRow {
    pub fn name(&self) -> &str {
        &self.move_data.name
    }

    pub fn frequency(&self) -> &str {
        self.move_data.frequency.as_deref().unwrap_or("")
    }

    pub fn normalized_frequency(&self) -> String {
        GameCatalog::normalize_frequency(self.frequency())
    }

    pub fn ac(&self) -> Option<i32> {
        GameCatalog::parse_ac(self.move_data.ac.as_deref())
    }

    pub fn damage_base(&self) -> Option<i32> {
        (self.move_data.damage_base > 0).then_some(self.move_data.damage_base)
    }

    pub fn roll(&self) -> &str {
        if self.damage_base().is_some() {
            self.move_data.roll.as_deref().unwrap_or("")
        } else {
            ""
        }
    }

    pub fn range(&self) -> String {
        Formatting::collapse_whitespace(self.move_data.range.as_deref().unwrap_or(""))
    }
}

/// Learners for one method. Level-up entries retain their level on each link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveLearnerGroup {
    pub method: String,
    pub learners: Vec<MoveLearner>,
}

impl MoveLearnerGroup {
    pub fn header(&self) -> String {
        format!("{} ({})", self.method, self.learners.len())
    }
}

/// Owned state for the Moves reference page.
#[derive(Debug)]
pub struct MovesPage {
    data: GameData,
    filter: MoveFilter,
    sort_key: MoveSortKey,
    sort_descending: bool,
    rows: Vec<MoveRow>,
    selected_name: Option<String>,
    learner_groups: Vec<MoveLearnerGroup>,
    pokemon_names: Vec<String>,
    type_options: Vec<String>,
    class_options: Vec<String>,
    frequency_options: Vec<String>,
    open_pokemon_request: Option<String>,
    status: Option<String>,
}

impl Default for MovesPage {
    fn default() -> Self {
        Self {
            data: GameData::default(),
            filter: MoveFilter::default(),
            sort_key: MoveSortKey::default(),
            sort_descending: false,
            rows: Vec::new(),
            selected_name: None,
            learner_groups: Vec::new(),
            pokemon_names: Vec::new(),
            type_options: vec![ANY_OPTION.to_owned()],
            class_options: vec![ANY_OPTION.to_owned()],
            frequency_options: vec![ANY_OPTION.to_owned()],
            open_pokemon_request: None,
            status: None,
        }
    }
}

impl MovesPage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Install a new snapshot and rebuild all catalog-derived options, rows,
    /// counts, and selected-move learner groups. Valid filter choices and a
    /// still-visible selection are retained.
    pub fn set_data(&mut self, data: GameData) {
        self.data = data;
        self.open_pokemon_request = None;
        self.status = None;
        self.rebuild_options();
        self.refresh();
    }

    pub fn data(&self) -> &GameData {
        &self.data
    }

    /// Build a catalog on demand for integrations that need uncached queries.
    /// The UI itself uses the rows refreshed by `set_data` and the setters.
    pub fn catalog(&self) -> GameCatalog<'_> {
        GameCatalog::new(&self.data)
    }

    pub fn filter(&self) -> &MoveFilter {
        &self.filter
    }

    /// Replace all filter state exactly, for restoration or external control.
    /// Data-dependent option lists are reconciled by `set_data`, not here.
    pub fn set_filter(&mut self, filter: MoveFilter) {
        self.filter = filter;
        self.refresh();
    }

    pub fn set_filter_text(&mut self, text: impl Into<String>) {
        let text = text.into();
        if self.filter.text.as_deref() != Some(text.as_str()) {
            self.filter.text = Some(text);
            self.refresh();
        }
    }

    pub fn set_search_effects(&mut self, search_effects: bool) {
        if self.filter.search_effects != search_effects {
            self.filter.search_effects = search_effects;
            self.refresh();
        }
    }

    pub fn set_type_filter(&mut self, value: Option<&str>) {
        self.filter.r#type = value.map(str::to_owned);
        self.refresh();
    }

    pub fn set_class_filter(&mut self, value: Option<&str>) {
        self.filter.move_class = value.map(str::to_owned);
        self.refresh();
    }

    pub fn set_frequency_filter(&mut self, value: Option<&str>) {
        self.filter.frequency = value.map(str::to_owned);
        self.refresh();
    }

    pub fn set_learnable_by_filter(&mut self, value: Option<&str>) {
        self.filter.learnable_by = value.map(str::to_owned);
        self.refresh();
    }

    pub fn clear_filters(&mut self) {
        self.filter = MoveFilter::default();
        self.refresh();
    }

    pub const fn sort_key(&self) -> MoveSortKey {
        self.sort_key
    }

    pub const fn sort_descending(&self) -> bool {
        self.sort_descending
    }

    pub const fn sort_state(&self) -> (MoveSortKey, bool) {
        (self.sort_key, self.sort_descending)
    }

    /// Restore an exact persisted sort state.
    pub fn set_sort_state(&mut self, key: MoveSortKey, descending: bool) {
        if self.sort_state() != (key, descending) {
            self.sort_key = key;
            self.sort_descending = descending;
            self.refresh();
        }
    }

    /// Change only the key, preserving the direction for settings restoration.
    pub fn set_sort_key(&mut self, key: MoveSortKey) {
        self.set_sort_state(key, self.sort_descending);
    }

    pub fn set_sort_descending(&mut self, descending: bool) {
        self.set_sort_state(self.sort_key, descending);
    }

    /// Header-click behavior: reverse the active column, or use the reference
    /// default for a new column (damage and learner count start descending).
    pub fn sort_by(&mut self, key: MoveSortKey) {
        let descending = if key == self.sort_key {
            !self.sort_descending
        } else {
            matches!(key, MoveSortKey::DamageBase | MoveSortKey::Learners)
        };
        self.set_sort_state(key, descending);
    }

    pub fn rows(&self) -> &[MoveRow] {
        &self.rows
    }

    pub fn visible_rows(&self) -> &[MoveRow] {
        self.rows()
    }

    pub fn selected_row(&self) -> Option<&MoveRow> {
        let selected = self.selected_name.as_deref()?;
        self.rows
            .iter()
            .find(|row| row.name().eq_ignore_ascii_case(selected))
    }

    pub fn selected_move(&self) -> Option<&MoveData> {
        self.selected_row().map(|row| &row.move_data)
    }

    pub fn selected_move_name(&self) -> Option<&str> {
        self.selected_row().map(MoveRow::name)
    }

    /// Select a currently visible move by its case-insensitive name.
    pub fn select_move(&mut self, name: &str) -> bool {
        let Some(canonical) = self
            .rows
            .iter()
            .find(|row| row.name().eq_ignore_ascii_case(name.trim()))
            .map(|row| row.name().to_owned())
        else {
            return false;
        };
        if self.selected_name.as_deref() != Some(canonical.as_str()) {
            self.selected_name = Some(canonical);
            self.refresh();
        }
        true
    }

    pub fn set_selected_move(&mut self, name: Option<&str>) -> bool {
        match name {
            Some(name) => self.select_move(name),
            None => {
                self.selected_name = None;
                self.learner_groups.clear();
                true
            }
        }
    }

    pub fn learner_groups(&self) -> &[MoveLearnerGroup] {
        &self.learner_groups
    }

    pub fn pokemon_names(&self) -> &[String] {
        &self.pokemon_names
    }

    /// Options include `All` at index zero, matching the reference view model.
    pub fn type_options(&self) -> &[String] {
        &self.type_options
    }

    pub fn class_options(&self) -> &[String] {
        &self.class_options
    }

    pub fn frequency_options(&self) -> &[String] {
        &self.frequency_options
    }

    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    /// Queue a shell navigation request. The details pane uses this same path
    /// when a learner button is clicked.
    pub fn request_open_pokemon(&mut self, pokemon: impl Into<String>) {
        let pokemon = pokemon.into();
        if !pokemon.trim().is_empty() {
            self.open_pokemon_request = Some(pokemon);
        }
    }

    /// Take the one-shot request so the shell can open the Pokédex page.
    pub fn take_open_pokemon_request(&mut self) -> Option<String> {
        self.open_pokemon_request.take()
    }

    /// TSV cells for pasting one move into Docs/Sheets.
    pub fn selected_row_text(&self) -> Option<String> {
        self.selected_move().map(move_row_text)
    }

    /// A labeled, plain-text representation of all standard move fields.
    pub fn selected_details_text(&self) -> Option<String> {
        self.selected_move().map(move_details_text)
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        if self.data.moves.is_empty() {
            section(ui, "Move reference", |ui| {
                ui.label(RichText::new("No move data is loaded yet.").strong());
                ui.add_space(SPACING_SM);
                ui.add(
                    Label::new(
                        "Load moves.json through the application shell to browse moves. \
                         pokemon.json supplies the learnable-by filter and learner details; \
                         abilities.json is not required for this page.",
                    )
                    .wrap(),
                );
            });
            return;
        }

        let (draft, clear) = self.filter_controls(ui);
        ui.add_space(SPACING_SM);
        if clear {
            self.clear_filters();
        } else if draft != self.filter {
            self.filter = draft;
            self.refresh();
        }

        if ui.available_width() >= DETAILS_BREAKPOINT {
            let total_width = ui.available_width();
            let table_width = (total_width - DETAILS_WIDTH - 16.0).max(320.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_min_width(table_width);
                    ui.set_max_width(table_width);
                    self.show_table(ui);
                });
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    ui.set_min_width(DETAILS_WIDTH);
                    ui.set_max_width(DETAILS_WIDTH);
                    self.show_details(ui);
                });
            });
        } else {
            self.show_table(ui);
            ui.add_space(16.0);
            self.show_details(ui);
        }
    }

    fn rebuild_options(&mut self) {
        self.pokemon_names = self
            .data
            .pokemon
            .iter()
            .map(|species| species.name.clone())
            .filter(|name| !name.trim().is_empty())
            .collect();
        self.pokemon_names
            .sort_by(|left, right| compare_text(left, right));

        let mut types = BTreeMap::<String, String>::new();
        let mut class_indexes = BTreeMap::<String, usize>::new();
        let mut classes = Vec::<(String, usize)>::new();
        for move_data in &self.data.moves {
            for value in &move_data.types {
                let value = value.trim();
                if !value.is_empty() {
                    types
                        .entry(value.to_lowercase())
                        .or_insert_with(|| value.to_owned());
                }
            }
            let class = move_data.move_class.as_deref().unwrap_or("").trim();
            if !class.is_empty() {
                let key = class.to_lowercase();
                if let Some(index) = class_indexes.get(&key).copied() {
                    classes[index].1 += 1;
                } else {
                    class_indexes.insert(key, classes.len());
                    classes.push((class.to_owned(), 1));
                }
            }
        }

        self.type_options = std::iter::once(ANY_OPTION.to_owned())
            .chain(types.into_values())
            .collect();
        // GroupBy + stable OrderByDescending in the reference retains first
        // appearance order when class frequencies are equal.
        classes.sort_by(|(_, left_count), (_, right_count)| right_count.cmp(left_count));
        self.class_options = std::iter::once(ANY_OPTION.to_owned())
            .chain(classes.into_iter().map(|(name, _)| name))
            .collect();
        self.frequency_options = std::iter::once(ANY_OPTION.to_owned())
            .chain(GameCatalog::sort_frequencies(self.data.moves.iter().map(
                |move_data| GameCatalog::normalize_frequency(move_data.frequency.as_deref()),
            )))
            .collect();

        let selected_type = self.filter.r#type.take();
        self.filter.r#type = keep_option(&self.type_options, selected_type);
        let selected_class = self.filter.move_class.take();
        self.filter.move_class = keep_option(&self.class_options, selected_class);
        let selected_frequency = self.filter.frequency.take();
        self.filter.frequency = keep_option(&self.frequency_options, selected_frequency);
        // Like the reference AutoCompleteBox, an unknown Pokémon name is kept
        // and simply produces no rows instead of silently clearing the filter.
    }

    fn refresh(&mut self) {
        let previous_selection = self.selected_name.clone();
        let filter = self.filter.clone();
        let (rows, selected_name, learner_groups) = {
            let catalog = GameCatalog::new(&self.data);
            let filtered = catalog.filter_moves(&filter);
            let sorted = catalog.sort_moves(filtered, self.sort_key, self.sort_descending);
            let mut rows = Vec::with_capacity(sorted.len());
            let mut selected_name = None;
            for move_data in sorted {
                if previous_selection
                    .as_deref()
                    .is_some_and(|selected| move_data.name.eq_ignore_ascii_case(selected))
                {
                    selected_name = Some(move_data.name.clone());
                }
                rows.push(MoveRow {
                    learner_count: catalog.learner_count(&move_data.name),
                    move_data: move_data.clone(),
                });
            }
            let learner_groups = selected_name
                .as_deref()
                .map(|name| group_learners(catalog.learners_of(name)))
                .unwrap_or_default();
            (rows, selected_name, learner_groups)
        };
        self.rows = rows;
        self.selected_name = selected_name;
        self.learner_groups = learner_groups;
    }

    fn filter_controls(&self, ui: &mut Ui) -> (MoveFilter, bool) {
        let mut draft = self.filter.clone();
        let mut clear = false;
        let search_width = ui.available_width().clamp(80.0, 260.0);
        ui.horizontal_wrapped(|ui| {
            let mut text = draft.text.clone().unwrap_or_default();
            if ui
                .add(
                    TextEdit::singleline(&mut text)
                        .hint_text("Search a move…")
                        .desired_width(search_width),
                )
                .changed()
            {
                draft.text = Some(text);
            }
            ui.checkbox(&mut draft.search_effects, "Search effects + range");

            ui.label("Type");
            combo_option(
                ui,
                "moves_type_filter",
                "All types",
                &self.type_options,
                &mut draft.r#type,
                120.0,
            );
            ui.label("Class");
            combo_option(
                ui,
                "moves_class_filter",
                "All classes",
                &self.class_options,
                &mut draft.move_class,
                120.0,
            );
            ui.label("Frequency");
            combo_option(
                ui,
                "moves_frequency_filter",
                "All frequencies",
                &self.frequency_options,
                &mut draft.frequency,
                130.0,
            );
            ui.label("Learnable by");
            combo_pokemon(
                ui,
                "moves_learnable_by_filter",
                &self.pokemon_names,
                &mut draft.learnable_by,
            );
            clear = ui.button("Clear filters").clicked();
        });
        (draft, clear)
    }

    fn show_table(&mut self, ui: &mut Ui) {
        let total = self.data.moves.len();
        ui.horizontal_wrapped(|ui| {
            if self.rows.len() == total {
                ui.label(format!("{} moves", self.rows.len()));
            } else {
                ui.label(format!("{} of {total} moves", self.rows.len()));
            }
            if let Some(status) = &self.status {
                ui.colored_label(context_palette(ui.ctx()).success, status);
            }
        });
        ui.add_space(4.0);

        if self.rows.is_empty() {
            let mut clear = false;
            card(ui, |ui| {
                ui.label("No moves match these filters.");
                if ui.button("Clear filters").clicked() {
                    clear = true;
                }
            });
            if clear {
                self.clear_filters();
            }
            return;
        }

        let outer_width = ui.available_width();
        let mut actions = TableActions::default();
        {
            let rows = &self.rows;
            let selected_name = self.selected_name.as_deref();
            let sort_key = self.sort_key;
            let descending = self.sort_descending;
            ScrollArea::horizontal()
                .id_salt("moves_table_horizontal")
                .show(ui, |ui| {
                    let width = outer_width.max(TABLE_MIN_WIDTH);
                    ui.set_min_width(width);
                    ui.set_max_width(width);
                    draw_table(ui, rows, selected_name, sort_key, descending, &mut actions);
                });
        }

        if let Some(key) = actions.sort {
            self.sort_by(key);
        }
        if let Some(name) = actions.select {
            self.select_move(&name);
        }
        if let Some(copy) = actions.copy {
            copy_text(ui.ctx(), copy.text);
            self.status = Some(format!("Copied: {}", copy.name));
        }
    }

    fn show_details(&mut self, ui: &mut Ui) {
        let mut actions = DetailsActions::default();
        {
            let selected = self.selected_row();
            draw_details(ui, selected, &self.learner_groups, &mut actions);
        }
        if let Some(pokemon) = actions.open_pokemon {
            self.request_open_pokemon(pokemon);
        }
        if let Some(copy) = actions.copy {
            copy_text(ui.ctx(), copy.text);
            self.status = Some(format!("Copied: {}", copy.name));
        }
    }
}

#[derive(Default)]
struct TableActions {
    sort: Option<MoveSortKey>,
    select: Option<String>,
    copy: Option<CopyRequest>,
}

#[derive(Default)]
struct DetailsActions {
    open_pokemon: Option<String>,
    copy: Option<CopyRequest>,
}

struct CopyRequest {
    name: String,
    text: String,
}

fn draw_table(
    ui: &mut Ui,
    rows: &[MoveRow],
    selected_name: Option<&str>,
    sort_key: MoveSortKey,
    descending: bool,
    actions: &mut TableActions,
) {
    let max_height = inner_scroll_max_height(ui, TABLE_HEIGHT_RESERVE, TABLE_MIN_HEIGHT);
    TableBuilder::new(ui)
        .id_salt("moves_reference_table")
        .sense(Sense::click())
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::exact(160.0).clip(true))
        .column(Column::exact(116.0).clip(true))
        .column(Column::exact(90.0).clip(true))
        .column(Column::exact(100.0).clip(true))
        .column(Column::exact(44.0).clip(true))
        .column(Column::exact(44.0).clip(true))
        .column(Column::exact(80.0).clip(true))
        .column(Column::remainder().at_least(150.0).clip(true))
        .column(Column::exact(64.0).clip(true))
        .column(Column::exact(58.0).clip(true))
        .min_scrolled_height(max_height)
        .max_scroll_height(max_height)
        .auto_shrink([false, true])
        .header(24.0, |mut header| {
            header.col(|ui| {
                if sort_header(ui, "Name", MoveSortKey::Name, sort_key, descending, None) {
                    actions.sort = Some(MoveSortKey::Name);
                }
            });
            header.col(|ui| {
                if sort_header(ui, "Type", MoveSortKey::Type, sort_key, descending, None) {
                    actions.sort = Some(MoveSortKey::Type);
                }
            });
            header.col(|ui| {
                if sort_header(ui, "Class", MoveSortKey::Class, sort_key, descending, None) {
                    actions.sort = Some(MoveSortKey::Class);
                }
            });
            header.col(|ui| {
                if sort_header(
                    ui,
                    "Frequency",
                    MoveSortKey::Frequency,
                    sort_key,
                    descending,
                    None,
                ) {
                    actions.sort = Some(MoveSortKey::Frequency);
                }
            });
            header.col(|ui| {
                if sort_header(
                    ui,
                    "AC",
                    MoveSortKey::AC,
                    sort_key,
                    descending,
                    Some("Accuracy check"),
                ) {
                    actions.sort = Some(MoveSortKey::AC);
                }
            });
            header.col(|ui| {
                if sort_header(
                    ui,
                    "DB",
                    MoveSortKey::DamageBase,
                    sort_key,
                    descending,
                    Some("Damage base"),
                ) {
                    actions.sort = Some(MoveSortKey::DamageBase);
                }
            });
            header.col(|ui| {
                ui.label(RichText::new("Roll").size(12.0).strong());
            });
            header.col(|ui| {
                if sort_header(ui, "Range", MoveSortKey::Range, sort_key, descending, None) {
                    actions.sort = Some(MoveSortKey::Range);
                }
            });
            header.col(|ui| {
                if sort_header(
                    ui,
                    "Pokémon",
                    MoveSortKey::Learners,
                    sort_key,
                    descending,
                    Some("Number of Pokémon that can learn the move"),
                ) {
                    actions.sort = Some(MoveSortKey::Learners);
                }
            });
            header.col(|ui| {
                ui.label("");
            });
        })
        .body(|body| {
            body.rows(28.0, rows.len(), |mut row| {
                let index = row.index();
                let item = &rows[index];
                let move_data = &item.move_data;
                row.set_selected(
                    selected_name
                        .is_some_and(|selected| item.name().eq_ignore_ascii_case(selected)),
                );
                row.col(|ui| {
                    ui.add(Label::new(RichText::new(item.name()).strong()).truncate());
                });
                row.col(|ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for value in &move_data.types {
                            if !value.trim().is_empty() {
                                type_badge(ui, value.trim());
                            }
                        }
                    });
                });
                row.col(|ui| {
                    let class = move_data.move_class.as_deref().unwrap_or("").trim();
                    if class.is_empty() {
                        ui.label("—");
                    } else {
                        class_badge(ui, class);
                    }
                });
                row.col(|ui| {
                    ui.add(Label::new(item.frequency()).truncate());
                });
                row.col(|ui| {
                    ui.label(
                        item.ac()
                            .map(|value| value.to_string())
                            .unwrap_or_else(|| "—".to_owned()),
                    );
                });
                row.col(|ui| {
                    ui.label(
                        item.damage_base()
                            .map(|value| value.to_string())
                            .unwrap_or_else(|| "—".to_owned()),
                    );
                });
                row.col(|ui| {
                    ui.add(Label::new(item.roll()).truncate());
                });
                row.col(|ui| {
                    let range = item.range();
                    ui.add(Label::new(range.as_str()).truncate())
                        .on_hover_text(range);
                });
                row.col(|ui| {
                    ui.label(item.learner_count.to_string());
                });
                row.col(|ui| {
                    if ui
                        .small_button("Copy")
                        .on_hover_text("Copy this move as a tab-separated row")
                        .clicked()
                    {
                        actions.copy = Some(CopyRequest {
                            name: item.name().to_owned(),
                            text: move_row_text(move_data),
                        });
                    }
                });
                if row.response().clicked() {
                    actions.select = Some(item.name().to_owned());
                }
            });
        });
}

fn draw_details(
    ui: &mut Ui,
    selected: Option<&MoveRow>,
    groups: &[MoveLearnerGroup],
    actions: &mut DetailsActions,
) {
    let max_height = inner_scroll_max_height(ui, TABLE_HEIGHT_RESERVE, TABLE_MIN_HEIGHT);
    ScrollArea::vertical()
        .id_salt("moves_details_scroll")
        .min_scrolled_height(max_height)
        .max_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let Some(row) = selected else {
                card(ui, |ui| {
                    ui.label(RichText::new("Select a move to see its details.").weak());
                });
                return;
            };
            let move_data = &row.move_data;
            card(ui, |ui| {
                ui.label(RichText::new(row.name()).size(20.0).strong());
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button("Copy row")
                        .on_hover_text("Copy as a tab-separated table row")
                        .clicked()
                    {
                        actions.copy = Some(CopyRequest {
                            name: row.name().to_owned(),
                            text: move_row_text(move_data),
                        });
                    }
                    if ui.button("Copy text").clicked() {
                        actions.copy = Some(CopyRequest {
                            name: row.name().to_owned(),
                            text: move_details_text(move_data),
                        });
                    }
                });
                ui.add_space(SPACING_SM);
                let types = move_data
                    .types
                    .iter()
                    .map(|value| value.trim())
                    .filter(|value| !value.is_empty())
                    .collect::<Vec<_>>();
                if types.is_empty() {
                    ui.label(RichText::new("No type listed").weak());
                } else {
                    type_badges(ui, types);
                }
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let class = move_data.move_class.as_deref().unwrap_or("").trim();
                    if !class.is_empty() {
                        class_badge(ui, class);
                    }
                    ui.label(format!("Frequency: {}", row.frequency()));
                    ui.label(format!("Normalized: {}", row.normalized_frequency()));
                });
                ui.add_space(SPACING_SM);
                detail_field(ui, "Class", move_data.move_class.as_deref().unwrap_or("—"));
                detail_field(ui, "Frequency", row.frequency());
                detail_field(ui, "AC", detail_ac(move_data));
                detail_field(
                    ui,
                    "Damage base",
                    &row.damage_base()
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "—".to_owned()),
                );
                detail_field(ui, "Roll", move_data.roll.as_deref().unwrap_or("—"));
                detail_field(ui, "Range", move_data.range.as_deref().unwrap_or("—"));
                ui.add_space(SPACING_SM);
                ui.label(RichText::new("Effect").size(17.0).strong());
                let effect = move_effect(move_data);
                ui.add(
                    Label::new(if effect.trim().is_empty() {
                        "No effect description."
                    } else {
                        effect
                    })
                    .wrap()
                    .selectable(true),
                );
            });

            ui.add_space(SPACING_SM);
            card(ui, |ui| {
                ui.label(
                    RichText::new(format!("Learned by {} Pokémon", row.learner_count))
                        .size(17.0)
                        .strong(),
                );
                if groups.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new("No Pokémon learns this move.").weak());
                    return;
                }
                ui.label(RichText::new("Click a Pokémon to open it in the Pokédex.").weak());
                for group in groups {
                    ui.add_space(6.0);
                    ui.label(RichText::new(group.header()).strong());
                    ui.horizontal_wrapped(|ui| {
                        for learner in &group.learners {
                            let name = Formatting::title_case(&learner.pokemon);
                            let text = match learner.level {
                                Some(level) => format!("{name} · Lv {level}"),
                                None => name,
                            };
                            if ui.small_button(text).clicked() {
                                actions.open_pokemon = Some(learner.pokemon.clone());
                            }
                        }
                    });
                }
            });
        });
}

fn sort_header(
    ui: &mut Ui,
    label: &str,
    key: MoveSortKey,
    active_key: MoveSortKey,
    descending: bool,
    tooltip: Option<&str>,
) -> bool {
    let active = key == active_key;
    let text = if active {
        format!("{label} {}", if descending { "▼" } else { "▲" })
    } else {
        label.to_owned()
    };
    let colors = context_palette(ui.ctx());
    let response = ui.add(
        egui::Button::new(RichText::new(text).size(12.0).strong().color(if active {
            colors.accent
        } else {
            colors.muted
        }))
        .frame(false)
        .small(),
    );
    if let Some(tooltip) = tooltip {
        response.clone().on_hover_text(tooltip);
    }
    response.clicked()
}

fn combo_option(
    ui: &mut Ui,
    id: &'static str,
    all_label: &str,
    options: &[String],
    selected: &mut Option<String>,
    width: f32,
) {
    let selected_text = selected.clone().unwrap_or_else(|| ANY_OPTION.to_owned());
    egui::ComboBox::from_id_salt(id)
        .selected_text(selected_text)
        .width(width)
        .show_ui(ui, |ui| {
            if ui
                .selectable_label(selected.is_none(), format!("{ANY_OPTION} ({all_label})"))
                .clicked()
            {
                *selected = None;
            }
            for option in options.iter().skip(1) {
                let active = selected.as_deref() == Some(option.as_str());
                if ui.selectable_label(active, option).clicked() {
                    *selected = Some(option.clone());
                }
            }
        });
}

fn combo_pokemon(
    ui: &mut Ui,
    id: &'static str,
    pokemon_names: &[String],
    selected: &mut Option<String>,
) {
    let selected_text = selected.clone().unwrap_or_else(|| "Any Pokémon".to_owned());
    egui::ComboBox::from_id_salt(id)
        .selected_text(selected_text)
        .width(200.0)
        .show_ui(ui, |ui| {
            // Search field above the list: with thousands of species, scrolling
            // the raw list is impractical, so the popup filters as the user
            // types. The text lives in egui's temp memory because the popup
            // contents are rebuilt every frame while it is open.
            let search_id = egui::Id::unique((id, "pokemon_search"));
            let mut search = ui
                .data(|data| data.get_temp::<String>(search_id))
                .unwrap_or_default();
            let search_response = ui.add(
                TextEdit::singleline(&mut search)
                    .hint_text("Search Pokémon…")
                    .desired_width(f32::INFINITY),
            );
            if search_response.changed() {
                ui.data_mut(|data| data.insert_temp(search_id, search.clone()));
            }
            // Type immediately after opening the combo, without an extra click.
            search_response.request_focus();

            let needle = search.trim().to_lowercase();
            if ui
                .selectable_label(selected.is_none(), "Any Pokémon")
                .clicked()
            {
                *selected = None;
            }
            ui.separator();
            ScrollArea::vertical()
                .id_salt((id, "pokemon_options"))
                .max_height(360.0)
                .show(ui, |ui| {
                    let mut shown = 0usize;
                    for name in pokemon_names.iter().filter(|name| {
                        needle.is_empty() || name.to_lowercase().contains(needle.as_str())
                    }) {
                        shown += 1;
                        let active = selected.as_deref() == Some(name.as_str());
                        if ui.selectable_label(active, name).clicked() {
                            *selected = Some(name.clone());
                        }
                    }
                    if shown == 0 {
                        ui.label(RichText::new("No Pokémon matches this search.").weak());
                    }
                });
        });
}

fn detail_field(ui: &mut Ui, label: &str, value: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(format!("{label}:")).strong());
        ui.add(
            Label::new(if value.trim().is_empty() {
                "—"
            } else {
                value
            })
            .wrap(),
        );
    });
}

fn group_learners(learners: &[MoveLearner]) -> Vec<MoveLearnerGroup> {
    let mut groups = Vec::<MoveLearnerGroup>::new();
    for learner in learners {
        if let Some(group) = groups
            .iter_mut()
            .find(|group| group.method == learner.method)
        {
            group.learners.push(learner.clone());
        } else {
            groups.push(MoveLearnerGroup {
                method: learner.method.clone(),
                learners: vec![learner.clone()],
            });
        }
    }
    for group in &mut groups {
        group.learners.sort_by(|left, right| {
            compare_text(&left.pokemon, &right.pokemon).then_with(|| left.level.cmp(&right.level))
        });
    }
    groups.sort_by(|left, right| {
        learner_method_rank(&left.method)
            .cmp(&learner_method_rank(&right.method))
            .then_with(|| compare_text(&left.method, &right.method))
    });
    groups
}

fn learner_method_rank(method: &str) -> usize {
    LEARNER_METHOD_ORDER
        .iter()
        .position(|candidate| *candidate == method)
        .unwrap_or(LEARNER_METHOD_ORDER.len())
}

fn keep_option(options: &[String], current: Option<String>) -> Option<String> {
    let current = current?;
    if current.trim().is_empty() || current == ANY_OPTION {
        return None;
    }
    options
        .iter()
        .skip(1)
        .find(|option| option.eq_ignore_ascii_case(current.trim()))
        .cloned()
}

fn compare_text(left: &str, right: &str) -> std::cmp::Ordering {
    left.to_lowercase().cmp(&right.to_lowercase())
}

fn move_effect(move_data: &MoveData) -> &str {
    match move_data.effect.as_deref() {
        Some("--") => "",
        Some(effect) => effect,
        None => "",
    }
}

fn detail_ac(move_data: &MoveData) -> &str {
    match move_data.ac.as_deref().map(str::trim) {
        None | Some("") | Some("0") | Some("/") => "--",
        Some(ac) => ac,
    }
}

/// Copy one move as the same eight TSV cells used by the reference app.
pub fn move_row_text(move_data: &MoveData) -> String {
    let damage = move_data.damage_base > 0;
    let cells = [
        move_data.name.clone(),
        move_data.frequency.clone().unwrap_or_default(),
        if damage {
            move_data.damage_base.to_string()
        } else {
            "0".to_owned()
        },
        move_data
            .types
            .iter()
            .map(|value| value.trim())
            .collect::<Vec<_>>()
            .join("/"),
        if damage {
            move_data.roll.clone().unwrap_or_else(|| "--".to_owned())
        } else {
            "--".to_owned()
        },
        move_data.move_class.clone().unwrap_or_default(),
        move_data.range.clone().unwrap_or_default(),
        move_effect(move_data).to_owned(),
    ];
    cells.join("\t")
}

/// Copy all standard move fields as readable plain text.
pub fn move_details_text(move_data: &MoveData) -> String {
    let damage = if move_data.damage_base > 0 {
        move_data.damage_base.to_string()
    } else {
        "—".to_owned()
    };
    let effect = move_effect(move_data);
    format!(
        "{}\nTypes: {}\nClass: {}\nFrequency: {}\nAC: {}\nDamage base: {}\nRoll: {}\nRange: {}\nEffect:\n{}",
        move_data.name,
        move_data.types_label(),
        move_data.move_class.as_deref().unwrap_or(""),
        move_data.frequency.as_deref().unwrap_or(""),
        detail_ac(move_data),
        damage,
        move_data.roll.as_deref().unwrap_or(""),
        move_data.range.as_deref().unwrap_or(""),
        effect,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pokemon_rpg_studio_core::models::{LearnsetMove, PokemonSpecies};

    fn learn(name: &str, level: i32) -> LearnsetMove {
        LearnsetMove {
            name: name.to_owned(),
            level,
            ..LearnsetMove::default()
        }
    }

    fn synthetic_data() -> GameData {
        let moves = vec![
            MoveData {
                name: "Tackle".to_owned(),
                types: vec!["Normal".to_owned()],
                frequency: Some("At Will - Free Action".to_owned()),
                ac: Some("10".to_owned()),
                damage_base: 2,
                roll: Some("1d6".to_owned()),
                move_class: Some("Physical".to_owned()),
                range: Some("Melee".to_owned()),
                effect: Some("Basic hit".to_owned()),
                ..MoveData::default()
            },
            MoveData {
                name: "Ember".to_owned(),
                types: vec!["Fire".to_owned()],
                frequency: Some("Daily x1".to_owned()),
                ac: Some("8".to_owned()),
                damage_base: 3,
                roll: Some("1d8+2".to_owned()),
                move_class: Some("Special".to_owned()),
                range: Some("Ranged 2".to_owned()),
                effect: Some("Burn the target".to_owned()),
                ..MoveData::default()
            },
            MoveData {
                name: "Fire Fang".to_owned(),
                types: vec!["Fire".to_owned()],
                frequency: Some("2x Daily".to_owned()),
                ac: Some("not set".to_owned()),
                damage_base: 0,
                roll: None,
                move_class: Some("Physical".to_owned()),
                range: Some(String::new()),
                effect: Some("Bite and burn".to_owned()),
                ..MoveData::default()
            },
            MoveData {
                name: "Psi Wave".to_owned(),
                types: vec!["Psychic".to_owned()],
                frequency: Some("Scene x2".to_owned()),
                ac: None,
                damage_base: -1,
                roll: None,
                move_class: Some("Special".to_owned()),
                range: Some("Distant   telepathy".to_owned()),
                effect: Some("--".to_owned()),
                ..MoveData::default()
            },
            MoveData {
                name: "Mystery".to_owned(),
                types: Vec::new(),
                frequency: None,
                ac: Some("0".to_owned()),
                damage_base: 0,
                roll: None,
                move_class: None,
                range: Some("  ".to_owned()),
                effect: None,
                ..MoveData::default()
            },
        ];
        let pokemon = vec![
            PokemonSpecies {
                name: "pikachu".to_owned(),
                moves: vec![learn("Tackle", 10), learn("Tackle", 5), learn("Ember", 7)],
                tm_moves: vec![learn("Tackle", -1)],
                ..PokemonSpecies::default()
            },
            PokemonSpecies {
                name: "charmander".to_owned(),
                moves: vec![learn("Ember", 1)],
                evo_moves: Some(vec![learn("Tackle", -1), learn("Fire Fang", -1)]),
                tutor_moves: vec![learn("Tackle", -1)],
                ..PokemonSpecies::default()
            },
            PokemonSpecies {
                name: "bulbasaur".to_owned(),
                egg_moves: vec![learn("Tackle", -1)],
                ..PokemonSpecies::default()
            },
        ];
        GameData::from_lists(pokemon, moves, Vec::new())
    }

    fn page() -> MovesPage {
        let mut page = MovesPage::new();
        page.set_data(synthetic_data());
        page
    }

    fn names(page: &MovesPage) -> Vec<&str> {
        page.rows().iter().map(MoveRow::name).collect()
    }

    #[test]
    fn empty_default_and_set_data_rebuild_options_and_rows() {
        let mut page = MovesPage::new();
        assert!(page.data().moves.is_empty());
        assert!(page.rows().is_empty());
        assert_eq!(page.type_options(), [ANY_OPTION]);
        assert_eq!(page.frequency_options(), [ANY_OPTION]);

        page.set_data(synthetic_data());
        assert_eq!(page.data().moves.len(), 5);
        assert_eq!(page.rows().len(), 5);
        assert_eq!(page.pokemon_names(), ["bulbasaur", "charmander", "pikachu"]);
        assert_eq!(
            page.type_options(),
            [ANY_OPTION, "Fire", "Normal", "Psychic"]
        );
        assert_eq!(page.class_options(), [ANY_OPTION, "Physical", "Special"]);
        assert_eq!(
            page.frequency_options(),
            [
                ANY_OPTION, "At-Will", "Scene x2", "Daily x2", "Daily", "Other"
            ]
        );
        assert!(
            !page
                .frequency_options()
                .iter()
                .any(|value| value == "2x Daily")
        );
    }

    #[test]
    fn equal_count_class_options_keep_first_appearance_order() {
        let moves = ["Zeta", "Alpha"]
            .into_iter()
            .enumerate()
            .map(|(index, class)| MoveData {
                name: format!("Move {index}"),
                move_class: Some(class.to_owned()),
                ..MoveData::default()
            })
            .collect::<Vec<_>>();
        let mut page = MovesPage::new();
        page.set_data(GameData::from_lists(Vec::new(), moves, Vec::new()));
        assert_eq!(page.class_options(), [ANY_OPTION, "Zeta", "Alpha"]);
    }

    #[test]
    fn text_effect_range_type_class_frequency_and_learner_filters() {
        let mut page = page();
        page.set_filter_text("burn");
        assert!(page.rows().is_empty(), "names alone must not match effects");
        page.set_search_effects(true);
        assert_eq!(names(&page), ["Ember", "Fire Fang"]);

        page.clear_filters();
        page.set_filter_text("distant");
        assert!(page.rows().is_empty());
        page.set_search_effects(true);
        assert_eq!(names(&page), ["Psi Wave"], "range is searchable too");

        page.clear_filters();
        page.set_type_filter(Some("fire"));
        assert_eq!(names(&page), ["Ember", "Fire Fang"]);
        page.set_class_filter(Some("physical"));
        assert_eq!(names(&page), ["Fire Fang"]);
        page.set_frequency_filter(Some("Daily x2"));
        assert_eq!(names(&page), ["Fire Fang"]);
        assert_eq!(page.rows()[0].normalized_frequency(), "Daily x2");

        page.clear_filters();
        page.set_learnable_by_filter(Some("PIKACHU"));
        assert_eq!(names(&page), ["Ember", "Tackle"]);
        page.set_learnable_by_filter(Some("missing species"));
        assert!(page.rows().is_empty());
        assert_eq!(
            page.filter().learnable_by.as_deref(),
            Some("missing species"),
            "external filter state is not silently rewritten"
        );

        page.clear_filters();
        assert_eq!(page.rows().len(), 5);
        assert!(!page.filter().search_effects);
        assert_eq!(page.filter().text.as_deref(), None);

        let restored = MoveFilter {
            text: Some("Ember".to_owned()),
            search_effects: true,
            ..MoveFilter::default()
        };
        page.set_filter(restored.clone());
        assert_eq!(page.filter(), &restored);
        assert_eq!(names(&page), ["Ember"]);
    }

    #[test]
    fn every_sort_key_and_direction_matches_reference_order() {
        let mut page = page();
        let cases = [
            (
                MoveSortKey::Name,
                ["Ember", "Fire Fang", "Mystery", "Psi Wave", "Tackle"],
                ["Tackle", "Psi Wave", "Mystery", "Fire Fang", "Ember"],
            ),
            (
                MoveSortKey::Type,
                ["Ember", "Fire Fang", "Tackle", "Psi Wave", "Mystery"],
                ["Psi Wave", "Tackle", "Ember", "Fire Fang", "Mystery"],
            ),
            (
                MoveSortKey::Class,
                ["Fire Fang", "Tackle", "Ember", "Psi Wave", "Mystery"],
                ["Ember", "Psi Wave", "Fire Fang", "Tackle", "Mystery"],
            ),
            (
                MoveSortKey::Frequency,
                ["Tackle", "Psi Wave", "Fire Fang", "Ember", "Mystery"],
                ["Mystery", "Ember", "Fire Fang", "Psi Wave", "Tackle"],
            ),
            (
                MoveSortKey::AC,
                ["Ember", "Tackle", "Fire Fang", "Mystery", "Psi Wave"],
                ["Tackle", "Ember", "Fire Fang", "Mystery", "Psi Wave"],
            ),
            (
                MoveSortKey::DamageBase,
                ["Tackle", "Ember", "Fire Fang", "Mystery", "Psi Wave"],
                ["Ember", "Tackle", "Fire Fang", "Mystery", "Psi Wave"],
            ),
            (
                MoveSortKey::Range,
                ["Psi Wave", "Tackle", "Ember", "Fire Fang", "Mystery"],
                ["Ember", "Tackle", "Psi Wave", "Fire Fang", "Mystery"],
            ),
            (
                MoveSortKey::Learners,
                ["Mystery", "Psi Wave", "Fire Fang", "Ember", "Tackle"],
                ["Tackle", "Ember", "Fire Fang", "Mystery", "Psi Wave"],
            ),
        ];

        for (key, ascending, descending) in cases {
            page.set_sort_state(key, false);
            assert_eq!(names(&page), ascending, "{key:?} ascending");
            assert_eq!(page.sort_state(), (key, false));
            page.set_sort_state(key, true);
            assert_eq!(names(&page), descending, "{key:?} descending");
            assert_eq!(page.sort_state(), (key, true));
        }
    }

    #[test]
    fn missing_values_stay_last_and_header_defaults_match_reference() {
        let mut page = page();
        for descending in [false, true] {
            page.set_sort_state(MoveSortKey::AC, descending);
            assert_eq!(&names(&page)[2..], ["Fire Fang", "Mystery", "Psi Wave"]);
            page.set_sort_state(MoveSortKey::DamageBase, descending);
            assert_eq!(&names(&page)[2..], ["Fire Fang", "Mystery", "Psi Wave"]);
            page.set_sort_state(MoveSortKey::Range, descending);
            assert_eq!(&names(&page)[3..], ["Fire Fang", "Mystery"]);
            page.set_sort_state(MoveSortKey::Type, descending);
            assert_eq!(names(&page).last(), Some(&"Mystery"));
            page.set_sort_state(MoveSortKey::Class, descending);
            assert_eq!(names(&page).last(), Some(&"Mystery"));
        }

        page.set_sort_state(MoveSortKey::Name, false);
        page.sort_by(MoveSortKey::DamageBase);
        assert_eq!(page.sort_state(), (MoveSortKey::DamageBase, true));
        page.sort_by(MoveSortKey::DamageBase);
        assert_eq!(page.sort_state(), (MoveSortKey::DamageBase, false));
        page.sort_by(MoveSortKey::Learners);
        assert_eq!(page.sort_state(), (MoveSortKey::Learners, true));
        page.sort_by(MoveSortKey::Range);
        assert_eq!(page.sort_state(), (MoveSortKey::Range, false));
    }

    #[test]
    fn selected_move_has_grouped_learners_levels_and_one_shot_navigation() {
        let mut page = page();
        assert!(page.select_move("tAcKlE"));
        assert_eq!(page.selected_move_name(), Some("Tackle"));
        assert_eq!(page.selected_row().map(|row| row.learner_count), Some(3));
        let groups = page.learner_groups();
        assert_eq!(
            groups
                .iter()
                .map(|group| group.method.as_str())
                .collect::<Vec<_>>(),
            ["Level-up", "Evolution", "TM", "Tutor", "Egg"]
        );
        assert_eq!(groups[0].learners[0].pokemon, "pikachu");
        assert_eq!(groups[0].learners[0].level, Some(5));
        assert_eq!(groups[0].header(), "Level-up (1)");
        assert_eq!(groups[1].learners[0].pokemon, "charmander");
        assert_eq!(groups[4].learners[0].pokemon, "bulbasaur");

        page.request_open_pokemon("pikachu");
        assert_eq!(page.take_open_pokemon_request().as_deref(), Some("pikachu"));
        assert_eq!(page.take_open_pokemon_request(), None);

        page.set_type_filter(Some("Fire"));
        assert_eq!(page.selected_move(), None);
        assert!(page.learner_groups().is_empty());
        assert!(!page.select_move("Tackle"));
        assert!(page.set_selected_move(None));
    }

    #[test]
    fn selection_and_valid_filters_survive_data_replacement() {
        let mut page = page();
        page.select_move("Tackle");
        page.set_type_filter(Some("Normal"));
        page.set_data(synthetic_data());
        assert_eq!(page.selected_move_name(), Some("Tackle"));
        assert_eq!(names(&page), ["Tackle"]);
        assert_eq!(page.filter().r#type.as_deref(), Some("Normal"));

        let ember_only = GameData::from_lists(
            Vec::new(),
            vec![synthetic_data().moves[1].clone()],
            Vec::new(),
        );
        page.set_data(ember_only);
        assert_eq!(page.filter().r#type, None);
        assert_eq!(page.selected_move(), None);
        assert_eq!(names(&page), ["Ember"]);
    }

    #[test]
    fn copy_row_and_full_text_include_standard_fields() {
        let data = synthetic_data();
        let tackle = data.find_move("Tackle").unwrap();
        assert_eq!(
            move_row_text(tackle),
            "Tackle\tAt Will - Free Action\t2\tNormal\t1d6\tPhysical\tMelee\tBasic hit"
        );
        let details = move_details_text(tackle);
        assert!(details.contains("Damage base: 2"));
        assert!(details.contains("Roll: 1d6"));
        assert!(details.contains("Effect:\nBasic hit"));

        let psi = data.find_move("Psi Wave").unwrap();
        assert!(move_row_text(psi).ends_with('\t'));
        assert!(move_row_text(psi).contains("\t0\tPsychic\t--\tSpecial\t"));

        let mut page = page();
        page.select_move("Tackle");
        assert_eq!(
            page.selected_row_text().as_deref(),
            Some(move_row_text(tackle).as_str())
        );
        assert_eq!(
            page.selected_details_text().as_deref(),
            Some(move_details_text(tackle).as_str())
        );
    }

    #[test]
    fn ui_smoke_test_covers_empty_narrow_and_wide_layouts() {
        let mut empty = MovesPage::new();
        egui::__run_test_ui(|ui| empty.ui(ui));

        let mut page = page();
        page.select_move("Tackle");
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
}
