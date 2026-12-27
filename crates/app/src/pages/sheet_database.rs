//! Sortable/filterable database of every saved sheet.
//!
//! Rows are short-lived projections of the same [`SheetLibraryWorkspace`] used
//! by the list page.  Opening a row changes shared selection and queues an
//! [`OpenSheetRequest`](super::sheets::OpenSheetRequest); navigation remains a
//! shell responsibility.  `TableBuilder` virtualizes the visible body rows.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use eframe::egui::{self, Ui};
use egui_extras::{Column, TableBuilder};
use pokemon_rpg_studio_core::data::GameData;
use pokemon_rpg_studio_core::models::{PokemonSpecies, SheetRecord, SheetSortKey, Stat};
use pokemon_rpg_studio_core::rules::{SheetIssues, SheetRules, SheetValidation};
use pokemon_rpg_studio_core::storage::{SheetFolders, SheetSearch, SheetSorting};

use super::sheets::{
    OpenSheetRequest, SharedSheetLibraryWorkspace, SheetLibraryRequest, SheetLibraryWorkspace,
    SheetNavigationRequest, normalized_state, species_name,
};
use crate::theme::{SPACING_SM, context_palette};
use crate::widgets::type_badges;

pub const ANY_FILTER: &str = "All";
const TABLE_MIN_WIDTH: f32 = 1_540.0;
const TABLE_MAX_HEIGHT: f32 = 560.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SheetColumn {
    #[default]
    Nickname,
    Folder,
    Pokemon,
    Type,
    Level,
    Rarity,
    Card,
    Status,
    Nature,
    Hp,
    StatHp,
    Atk,
    Def,
    SpAtk,
    SpDef,
    Spd,
    Total,
    Updated,
}

impl SheetColumn {
    pub const ALL: [Self; 18] = [
        Self::Nickname,
        Self::Folder,
        Self::Pokemon,
        Self::Type,
        Self::Level,
        Self::Rarity,
        Self::Card,
        Self::Status,
        Self::Nature,
        Self::Hp,
        Self::StatHp,
        Self::Atk,
        Self::Def,
        Self::SpAtk,
        Self::SpDef,
        Self::Spd,
        Self::Total,
        Self::Updated,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Nickname => "Nickname",
            Self::Folder => "Folder",
            Self::Pokemon => "Pokémon",
            Self::Type => "Type",
            Self::Level => "Lv",
            Self::Rarity => "Rarity",
            Self::Card => "Card",
            Self::Status => "Status",
            Self::Nature => "Nature",
            Self::Hp => "HP now",
            Self::StatHp => "HP",
            Self::Atk => "ATK",
            Self::Def => "DEF",
            Self::SpAtk => "SP.ATK",
            Self::SpDef => "SP.DEF",
            Self::Spd => "SPD",
            Self::Total => "Total",
            Self::Updated => "Updated",
        }
    }

    /// Text columns start A→Z; numeric/rank/date columns start largest first.
    /// HP ratio follows the reference and starts lowest first.
    pub const fn default_descending(self) -> bool {
        !matches!(
            self,
            Self::Nickname | Self::Folder | Self::Pokemon | Self::Type | Self::Nature | Self::Hp
        )
    }

    fn core_sort_key(self) -> Option<SheetSortKey> {
        match self {
            Self::Nickname => Some(SheetSortKey::Nickname),
            Self::Pokemon => Some(SheetSortKey::Pokemon),
            Self::Level => Some(SheetSortKey::Level),
            Self::Rarity => Some(SheetSortKey::Rarity),
            Self::Updated => Some(SheetSortKey::Updated),
            _ => None,
        }
    }
}

/// One database row: identity, final stats, current HP, issues, and search text.
#[derive(Clone, Debug)]
pub struct SheetDatabaseRow {
    pub record: SheetRecord,
    pub types: Vec<String>,
    pub species_name: String,
    pub nature: String,
    pub issues: SheetIssues,
    pub known_species: bool,
    pub stats: BTreeMap<String, i32>,
    pub max_hp: i32,
    pub current_hp: i32,
    pub injuries: i32,
    pub search_index: String,
}

impl SheetDatabaseRow {
    pub fn new(record: SheetRecord, data: &GameData) -> Self {
        let state = normalized_state(&record);
        let name = species_name(&record);
        let species = data.find_pokemon(&name);
        let stats = species
            .map(|species| {
                SheetRules::compute_final_stats(
                    species,
                    &state.card,
                    &state.rarity,
                    &state.buffed_stat,
                    &state.lowered_stat,
                    &state.points_by_stat,
                )
            })
            .unwrap_or_default();
        let (max_hp, current_hp, injuries) = if species.is_some() {
            let sheet_max =
                SheetRules::hit_points(state.level, stats.get("HP").copied().unwrap_or(0));
            let hp = record.play.clone().unwrap_or_default().hp_status(sheet_max);
            (hp.max_hp, hp.current_hp, hp.injuries)
        } else {
            (0, 0, 0)
        };
        let search_index = SheetSearch::build_index(&record, species);
        let issues = SheetValidation::check(&state, data);
        let nature = SheetRules::nature_name(&state.buffed_stat, &state.lowered_stat);
        let species_name = species.map(PokemonSpecies::display_name).unwrap_or(name);
        let types = species
            .map(|species| species.pokemon_types.clone())
            .unwrap_or_default();
        Self {
            record,
            types,
            species_name,
            nature,
            issues,
            known_species: species.is_some(),
            stats,
            max_hp,
            current_hp,
            injuries,
            search_index,
        }
    }

    pub fn id(&self) -> &str {
        &self.record.id
    }

    pub fn nickname(&self) -> &str {
        if self.record.nickname.trim().is_empty() {
            "(no nickname)"
        } else {
            &self.record.nickname
        }
    }

    pub fn folder(&self) -> String {
        SheetFolders::normalize(&self.record.folder)
    }

    pub fn level_value(&self) -> f64 {
        self.record.state.level
    }

    pub fn level(&self) -> String {
        if self.level_value() > 0.0 {
            SheetRules::format_level(self.level_value())
        } else {
            "—".to_owned()
        }
    }

    pub fn rarity(&self) -> &str {
        if self.record.state.rarity.is_empty() {
            "Normal"
        } else {
            &self.record.state.rarity
        }
    }

    pub fn card(&self) -> &str {
        if self.record.state.card.is_empty() {
            "None"
        } else {
            &self.record.state.card
        }
    }

    pub fn hp_text(&self) -> String {
        if self.known_species {
            format!("{}/{}", self.current_hp, self.max_hp)
        } else {
            "—".to_owned()
        }
    }

    pub fn hp_tip(&self) -> String {
        match self.injuries {
            0 => "No injury".to_owned(),
            1 => "1 injury".to_owned(),
            value => format!("{value} injuries"),
        }
    }

    pub fn is_hurt(&self) -> bool {
        self.known_species && self.current_hp < self.max_hp
    }

    pub fn needs_hurt_filter(&self) -> bool {
        self.is_hurt() || self.injuries > 0
    }

    pub fn is_fainted(&self) -> bool {
        self.known_species && self.current_hp <= 0
    }

    pub fn total(&self) -> i32 {
        self.stats
            .values()
            .fold(0_i32, |sum, value| sum.wrapping_add(*value))
    }

    pub fn stat(&self, key: &str) -> Option<i32> {
        self.stats.get(key).copied()
    }

    pub fn stat_text(&self, key: &str) -> String {
        self.stat(key)
            .map_or_else(|| "—".to_owned(), |value| value.to_string())
    }

    pub fn total_text(&self) -> String {
        if self.stats.is_empty() {
            "—".to_owned()
        } else {
            self.total().to_string()
        }
    }

    /// UTC is used when the host has not supplied a user timezone.
    pub fn updated(&self) -> String {
        self.record.updated_at.format("%Y-%m-%d %H:%M").to_string()
    }

    pub fn warning(&self) -> String {
        self.issues
            .all()
            .into_iter()
            .map(|issue| format!("• {issue}"))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Database page with independent filter state and shared records/selection.
pub struct SheetDatabasePage {
    workspace: SharedSheetLibraryWorkspace,
    filter_text: String,
    folder_filter: Option<String>,
    status_filter: String,
    type_filter: String,
    rarity_filter: String,
    only_hurt: bool,
    only_issues: bool,
    sort_key: SheetColumn,
    sort_descending: bool,
    status: Option<String>,
}

impl Default for SheetDatabasePage {
    fn default() -> Self {
        Self::new()
    }
}

impl SheetDatabasePage {
    pub const ANY_OPTION: &'static str = ANY_FILTER;

    pub fn new() -> Self {
        Self::with_workspace(super::sheets::SheetLibraryWorkspace::new_shared())
    }

    pub fn with_workspace(workspace: SharedSheetLibraryWorkspace) -> Self {
        Self {
            workspace,
            filter_text: String::new(),
            folder_filter: None,
            status_filter: ANY_FILTER.to_owned(),
            type_filter: ANY_FILTER.to_owned(),
            rarity_filter: ANY_FILTER.to_owned(),
            only_hurt: false,
            only_issues: false,
            sort_key: SheetColumn::Nickname,
            sort_descending: false,
            status: None,
        }
    }

    pub fn with_shared_workspace(workspace: SharedSheetLibraryWorkspace) -> Self {
        Self::with_workspace(workspace)
    }

    pub fn workspace(&self) -> SharedSheetLibraryWorkspace {
        Rc::clone(&self.workspace)
    }

    pub fn sheet_library_workspace(&self) -> SharedSheetLibraryWorkspace {
        self.workspace()
    }

    pub fn read_workspace<R>(&self, read: impl FnOnce(&SheetLibraryWorkspace) -> R) -> R {
        read(&self.workspace.borrow())
    }

    pub fn write_workspace<R>(&self, write: impl FnOnce(&mut SheetLibraryWorkspace) -> R) -> R {
        write(&mut self.workspace.borrow_mut())
    }

    pub fn set_records(&mut self, records: Vec<SheetRecord>) {
        self.workspace.borrow_mut().set_records(records);
    }

    pub fn records(&self) -> Vec<SheetRecord> {
        self.workspace.borrow().records().to_vec()
    }

    pub fn set_data(&mut self, data: GameData) {
        self.workspace.borrow_mut().set_data(data);
    }

    pub fn set_selected_id(&mut self, id: Option<String>) -> bool {
        self.workspace.borrow_mut().set_selected_id(id)
    }

    pub fn set_selection(&mut self, id: Option<&str>) -> bool {
        self.workspace.borrow_mut().set_selection(id)
    }

    pub fn selected_id(&self) -> Option<String> {
        self.workspace.borrow().selected_id().map(str::to_owned)
    }

    pub fn selected_record(&self) -> Option<SheetRecord> {
        self.workspace.borrow().selected_record().cloned()
    }

    pub fn set_filter_text(&mut self, filter: impl Into<String>) {
        self.filter_text = filter.into();
    }

    pub fn set_folder_filter(&mut self, folder: Option<String>) {
        self.folder_filter = folder.map(|folder| SheetFolders::normalize(&folder));
    }

    pub fn set_status_filter(&mut self, status: impl Into<String>) {
        self.status_filter = status.into();
    }

    pub fn set_type_filter(&mut self, type_name: impl Into<String>) {
        self.type_filter = type_name.into();
    }

    pub fn set_rarity_filter(&mut self, rarity: impl Into<String>) {
        self.rarity_filter = rarity.into();
    }

    pub fn set_only_hurt(&mut self, only_hurt: bool) {
        self.only_hurt = only_hurt;
    }

    pub fn set_only_issues(&mut self, only_issues: bool) {
        self.only_issues = only_issues;
    }

    pub fn set_sorting(&mut self, key: SheetColumn, descending: bool) {
        self.sort_key = key;
        self.sort_descending = descending;
    }

    pub fn sort_by(&mut self, key: SheetColumn) {
        if self.sort_key == key {
            self.sort_descending = !self.sort_descending;
        } else {
            self.sort_key = key;
            self.sort_descending = key.default_descending();
        }
    }

    pub fn sort_column(&self) -> SheetColumn {
        self.sort_key
    }

    pub fn sort_descending(&self) -> bool {
        self.sort_descending
    }

    pub fn clear_filters(&mut self) {
        self.filter_text.clear();
        self.folder_filter = None;
        self.status_filter = ANY_FILTER.to_owned();
        self.type_filter = ANY_FILTER.to_owned();
        self.rarity_filter = ANY_FILTER.to_owned();
        self.only_hurt = false;
        self.only_issues = false;
    }

    pub fn all_rows(&self) -> Vec<SheetDatabaseRow> {
        let workspace = self.workspace.borrow();
        workspace
            .records()
            .iter()
            .cloned()
            .map(|record| SheetDatabaseRow::new(record, workspace.data()))
            .collect()
    }

    /// Recompute filtered rows from the shared snapshot on every call, so HP
    /// and edits made on the list page are immediately visible here.
    pub fn rows(&self) -> Vec<SheetDatabaseRow> {
        let terms = SheetSearch::terms(&self.filter_text);
        let rows = self.all_rows().into_iter().filter(|row| {
            if !SheetSearch::matches_terms(&row.search_index, &terms) {
                return false;
            }
            if let Some(folder) = &self.folder_filter
                && !SheetFolders::is_inside(&row.folder(), folder)
            {
                return false;
            }
            if selected_filter(&self.status_filter)
                .is_some_and(|status| !row.record.status.eq_ignore_ascii_case(status))
            {
                return false;
            }
            if selected_filter(&self.type_filter).is_some_and(|wanted| {
                !row.types
                    .iter()
                    .any(|candidate| candidate.trim().eq_ignore_ascii_case(wanted.trim()))
            }) {
                return false;
            }
            if selected_filter(&self.rarity_filter)
                .is_some_and(|rarity| !row.rarity().eq_ignore_ascii_case(rarity))
            {
                return false;
            }
            if self.only_issues && !row.issues.has_issues() {
                return false;
            }
            if self.only_hurt && !row.needs_hurt_filter() {
                return false;
            }
            true
        });
        self.sort_rows(rows.collect())
    }

    pub fn sort_rows(&self, rows: Vec<SheetDatabaseRow>) -> Vec<SheetDatabaseRow> {
        if let Some(key) = self.sort_key.core_sort_key() {
            let records: Vec<SheetRecord> = rows.iter().map(|row| row.record.clone()).collect();
            let sorted = SheetSorting::sort(&records, key, self.sort_descending);
            return reorder_rows(rows, sorted);
        }
        let descending = self.sort_descending;
        let column = self.sort_key;
        let mut rows = rows;
        rows.sort_by(|left, right| {
            let primary = compare_rows(left, right, column);
            let primary = if descending {
                primary.reverse()
            } else {
                primary
            };
            primary
                .then_with(|| compare_text(left.nickname(), right.nickname()))
                .then_with(|| compare_text(&left.species_name, &right.species_name))
        });
        rows
    }

    pub fn count_text(&self) -> String {
        let visible = self.rows().len();
        let total = self.read_workspace(|workspace| workspace.records().len());
        if visible == total {
            format!("{visible} sheets")
        } else {
            format!("{visible} of {total} sheets")
        }
    }

    pub fn select_row(&mut self, id: &str) -> bool {
        self.workspace.borrow_mut().select_record(id)
    }

    pub fn open_row(&mut self, id: &str) -> bool {
        let opened = self
            .workspace
            .borrow_mut()
            .request_open_sheet(id, super::sheets::SheetOpenSource::Database);
        if opened {
            self.status = Some(format!(
                "Open request queued for sheet {id}; navigation is handled by the shell."
            ));
        }
        opened
    }

    pub fn open_selected(&mut self) -> bool {
        let Some(id) = self.selected_id() else {
            self.status = Some("Select a sheet row before choosing Open selected.".to_owned());
            return false;
        };
        self.open_row(&id)
    }

    pub fn take_request(&self) -> Option<SheetLibraryRequest> {
        self.workspace.borrow_mut().take_request()
    }

    pub fn take_navigation_request(&self) -> Option<SheetNavigationRequest> {
        self.workspace.borrow_mut().take_navigation_request()
    }

    pub fn take_open_sheet_request(&self) -> Option<OpenSheetRequest> {
        self.workspace.borrow_mut().take_open_sheet_request()
    }

    pub fn take_open_sheet_id(&self) -> Option<String> {
        self.take_open_sheet_request()
            .map(|request| request.sheet_id)
    }

    pub fn take_open_database_request(&self) -> bool {
        self.workspace.borrow_mut().take_open_database_request()
    }

    pub fn is_dirty(&self) -> bool {
        self.workspace.borrow().is_dirty()
    }

    pub fn dirty_ids(&self) -> BTreeSet<String> {
        self.workspace.borrow().dirty_ids().clone()
    }

    pub fn deleted_ids(&self) -> BTreeSet<String> {
        self.workspace.borrow().deleted_ids().clone()
    }

    pub fn mark_saved(&self, id: &str) {
        self.workspace.borrow_mut().mark_saved(id);
    }

    pub fn mark_deleted_saved(&self, id: &str) {
        self.workspace.borrow_mut().mark_deleted_saved(id);
    }

    pub fn mark_clean(&self) {
        self.workspace.borrow_mut().mark_clean();
    }

    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        ui.label(egui::RichText::new("Sheet database").heading().strong());
        ui.add(egui::Label::new(egui::RichText::new("Every saved sheet in one table. Filter, click a column to sort, double-click a row or choose Open to queue it on the Sheets/List tab.").weak()).wrap());
        ui.add_space(SPACING_SM);
        self.show_filters(ui);
        if let Some(status) = self.status.clone() {
            ui.label(egui::RichText::new(status).small().weak());
        }
        let rows = self.rows();
        let total = self.read_workspace(|workspace| workspace.records().len());
        let selected_id = self.selected_id();
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(if rows.len() == total {
                    format!("{} sheets", rows.len())
                } else {
                    format!("{} of {} sheets", rows.len(), total)
                })
                .small()
                .weak(),
            );
            if ui
                .add_enabled(selected_id.is_some(), egui::Button::new("Open selected"))
                .clicked()
            {
                self.open_selected();
            }
        });
        if rows.is_empty() {
            ui.add_space(24.0);
            ui.label(
                egui::RichText::new(if total == 0 {
                    "No sheet yet: create or import one in the list view."
                } else {
                    "No sheet matches the filters."
                })
                .weak(),
            );
            return;
        }

        let mut sort_action = None;
        let mut selection = None;
        let mut open = None;
        let outer_width = ui.available_width();
        egui::ScrollArea::horizontal()
            .id_salt("sheet_database_horizontal")
            .show(ui, |ui| {
                let width = outer_width.max(TABLE_MIN_WIDTH);
                ui.set_min_width(width);
                ui.set_max_width(width);
                draw_table(
                    ui,
                    &rows,
                    selected_id.as_deref(),
                    self.sort_key,
                    self.sort_descending,
                    &mut sort_action,
                    &mut selection,
                    &mut open,
                );
            });
        if let Some(key) = sort_action {
            self.sort_by(key);
        }
        if let Some(id) = selection {
            self.select_row(&id);
        }
        if let Some(id) = open {
            self.open_row(&id);
        }
    }

    fn show_filters(&mut self, ui: &mut Ui) {
        let records = self.records();
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.filter_text)
                    .hint_text("Search name, type, move, ability, notes…")
                    .desired_width(260.0),
            );
            let mut folder = self.folder_filter.clone();
            egui::ComboBox::from_id_salt("sheet_database_folder")
                .selected_text(database_folder_label(&folder))
                .show_ui(ui, |ui| {
                    for option in database_folder_options(&records) {
                        ui.selectable_value(
                            &mut folder,
                            option.clone(),
                            database_folder_label(&option),
                        );
                    }
                });
            if folder != self.folder_filter {
                self.folder_filter = folder;
            }

            let mut status = self.status_filter.clone();
            egui::ComboBox::from_id_salt("sheet_database_status")
                .selected_text(&status)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut status, ANY_FILTER.to_owned(), ANY_FILTER);
                    for value in SheetRules::STATUSES.iter().rev() {
                        ui.selectable_value(&mut status, (*value).to_owned(), *value);
                    }
                });
            if status != self.status_filter {
                self.status_filter = status;
            }

            let mut type_filter = self.type_filter.clone();
            egui::ComboBox::from_id_salt("sheet_database_type")
                .selected_text(&type_filter)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut type_filter, ANY_FILTER.to_owned(), ANY_FILTER);
                    for value in SheetRules::ALL_TYPES {
                        ui.selectable_value(&mut type_filter, (*value).to_owned(), *value);
                    }
                });
            if type_filter != self.type_filter {
                self.type_filter = type_filter;
            }

            let mut rarity = self.rarity_filter.clone();
            egui::ComboBox::from_id_salt("sheet_database_rarity")
                .selected_text(&rarity)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut rarity, ANY_FILTER.to_owned(), ANY_FILTER);
                    for value in SheetRules::RARITIES {
                        ui.selectable_value(&mut rarity, (*value).to_owned(), *value);
                    }
                });
            if rarity != self.rarity_filter {
                self.rarity_filter = rarity;
            }

            ui.checkbox(&mut self.only_issues, "⚠ Needs attention")
                .on_hover_text("Sheets not finished or not correct");
            ui.checkbox(&mut self.only_hurt, "Hurt only")
                .on_hover_text("Sheets with missing HP or injuries");
            if ui.button("Clear filters").clicked() {
                self.clear_filters();
            }
        });
        ui.add_space(SPACING_SM);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_table(
    ui: &mut Ui,
    rows: &[SheetDatabaseRow],
    selected_id: Option<&str>,
    sort_key: SheetColumn,
    descending: bool,
    sort_action: &mut Option<SheetColumn>,
    selection: &mut Option<String>,
    open: &mut Option<String>,
) {
    TableBuilder::new(ui)
        .id_salt("sheet_database_table")
        .sense(egui::Sense::click())
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::exact(150.0).clip(true))
        .column(Column::exact(110.0).clip(true))
        .column(Column::exact(110.0).clip(true))
        .column(Column::exact(110.0).clip(true))
        .column(Column::exact(44.0).clip(true))
        .column(Column::exact(64.0).clip(true))
        .column(Column::exact(64.0).clip(true))
        .column(Column::exact(84.0).clip(true))
        .column(Column::exact(120.0).clip(true))
        .column(Column::exact(70.0).clip(true))
        .column(Column::exact(50.0).clip(true))
        .column(Column::exact(50.0).clip(true))
        .column(Column::exact(50.0).clip(true))
        .column(Column::exact(58.0).clip(true))
        .column(Column::exact(58.0).clip(true))
        .column(Column::exact(50.0).clip(true))
        .column(Column::exact(56.0).clip(true))
        .column(Column::exact(124.0).clip(true))
        .column(Column::exact(60.0).clip(true))
        .min_scrolled_height(200.0)
        .max_scroll_height(TABLE_MAX_HEIGHT)
        .auto_shrink([false, true])
        .header(26.0, |mut header| {
            for column in SheetColumn::ALL {
                header.col(|ui| {
                    if sort_header(ui, column, sort_key, descending) {
                        *sort_action = Some(column);
                    }
                });
            }
            header.col(|ui| {
                ui.label(egui::RichText::new("").small());
            });
        })
        .body(|body| {
            // TableBuilder only builds the visible row range, including for
            // large libraries; filtering/sorting still operates on all rows.
            body.rows(30.0, rows.len(), |mut row| {
                let index = row.index();
                let item = &rows[index];
                let id = item.id().to_owned();
                row.set_selected(selected_id == Some(item.id()));
                row.col(|ui| {
                    ui.horizontal(|ui| {
                        if item.issues.has_issues() {
                            let colors = context_palette(ui.ctx());
                            ui.label(egui::RichText::new("⚠").color(
                                if item.issues.is_incorrect() {
                                    colors.error
                                } else {
                                    colors.warning
                                },
                            ))
                            .on_hover_text(item.warning());
                        }
                        ui.add(
                            egui::Label::new(egui::RichText::new(item.nickname()).strong())
                                .truncate(),
                        );
                    });
                });
                row.col(|ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(item.folder()).small().weak())
                            .truncate(),
                    )
                    .on_hover_text(item.folder());
                });
                row.col(|ui| {
                    ui.add(egui::Label::new(&item.species_name).truncate());
                });
                row.col(|ui| {
                    type_badges(ui, &item.types);
                });
                row.col(|ui| {
                    ui.label(item.level());
                });
                row.col(|ui| {
                    ui.label(item.rarity());
                });
                row.col(|ui| {
                    ui.label(item.card());
                });
                row.col(|ui| {
                    ui.label(&item.record.status);
                });
                row.col(|ui| {
                    ui.add(egui::Label::new(&item.nature).truncate());
                });
                row.col(|ui| {
                    let colors = context_palette(ui.ctx());
                    let color = if item.is_fainted() {
                        colors.error
                    } else if item.is_hurt() {
                        colors.warning
                    } else {
                        colors.text
                    };
                    ui.label(egui::RichText::new(item.hp_text()).color(color).strong())
                        .on_hover_text(item.hp_tip());
                });
                for stat in Stat::ALL {
                    row.col(|ui| {
                        ui.label(item.stat_text(stat.as_str()));
                    });
                }
                row.col(|ui| {
                    ui.label(egui::RichText::new(item.total_text()).strong());
                });
                row.col(|ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(item.updated()).small().weak())
                            .truncate(),
                    );
                });
                row.col(|ui| {
                    if ui.small_button("Open").clicked() {
                        *open = Some(id.clone());
                    }
                });
                let response = row.response();
                if response.clicked() {
                    *selection = Some(id.clone());
                }
                if response.double_clicked() {
                    *open = Some(id.clone());
                }
            });
        });
}

fn sort_header(
    ui: &mut Ui,
    column: SheetColumn,
    active_key: SheetColumn,
    descending: bool,
) -> bool {
    let active = column == active_key;
    let text = if active {
        format!("{} {}", column.label(), if descending { "▼" } else { "▲" })
    } else {
        column.label().to_owned()
    };
    let colors = context_palette(ui.ctx());
    ui.add(
        egui::Button::new(
            egui::RichText::new(text)
                .size(12.0)
                .strong()
                .color(if active { colors.accent } else { colors.muted }),
        )
        .frame(false)
        .small(),
    )
    .on_hover_text("Click to sort; click again to reverse")
    .clicked()
}

fn selected_filter(value: &str) -> Option<&str> {
    (value != ANY_FILTER).then_some(value)
}

fn database_folder_options(records: &[SheetRecord]) -> Vec<Option<String>> {
    let mut options = vec![None, Some(String::new())];
    options.extend(
        SheetFolders::all_records(records, &[])
            .into_iter()
            .map(Some),
    );
    options
}

fn database_folder_label(folder: &Option<String>) -> String {
    match folder {
        None => "All folders".to_owned(),
        Some(folder) if folder.is_empty() => "No folder".to_owned(),
        Some(folder) => folder.clone(),
    }
}

fn reorder_rows(
    rows: Vec<SheetDatabaseRow>,
    sorted_records: Vec<SheetRecord>,
) -> Vec<SheetDatabaseRow> {
    let mut buckets: BTreeMap<String, VecDeque<usize>> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        buckets
            .entry(row.id().to_owned())
            .or_default()
            .push_back(index);
    }
    let mut slots: Vec<Option<SheetDatabaseRow>> = rows.into_iter().map(Some).collect();
    let mut output = Vec::with_capacity(slots.len());
    for record in sorted_records {
        if let Some(index) = buckets.get_mut(&record.id).and_then(VecDeque::pop_front)
            && let Some(row) = slots[index].take()
        {
            output.push(row);
        }
    }
    output.extend(slots.into_iter().flatten());
    output
}

fn compare_rows(
    left: &SheetDatabaseRow,
    right: &SheetDatabaseRow,
    column: SheetColumn,
) -> Ordering {
    match column {
        SheetColumn::Nickname => compare_text(left.nickname(), right.nickname()),
        SheetColumn::Folder => compare_text(&left.folder(), &right.folder()),
        SheetColumn::Pokemon => compare_text(&left.species_name, &right.species_name),
        SheetColumn::Type => compare_text(
            left.types.first().map(String::as_str).unwrap_or(""),
            right.types.first().map(String::as_str).unwrap_or(""),
        ),
        SheetColumn::Level => compare_f64(left.level_value(), right.level_value()),
        SheetColumn::Rarity => {
            SheetSorting::rarity_rank(left.rarity()).cmp(&SheetSorting::rarity_rank(right.rarity()))
        }
        SheetColumn::Card => {
            rank_of(SheetRules::CARDS, left.card()).cmp(&rank_of(SheetRules::CARDS, right.card()))
        }
        SheetColumn::Status => rank_of(SheetRules::STATUSES, &left.record.status)
            .cmp(&rank_of(SheetRules::STATUSES, &right.record.status)),
        SheetColumn::Nature => compare_text(&left.nature, &right.nature),
        SheetColumn::Hp => compare_f64(hp_ratio(left), hp_ratio(right)),
        SheetColumn::StatHp => compare_stat(left, right, "HP"),
        SheetColumn::Atk => compare_stat(left, right, "ATK"),
        SheetColumn::Def => compare_stat(left, right, "DEF"),
        SheetColumn::SpAtk => compare_stat(left, right, "SPATK"),
        SheetColumn::SpDef => compare_stat(left, right, "SPDEF"),
        SheetColumn::Spd => compare_stat(left, right, "SPD"),
        SheetColumn::Total => match (left.stats.is_empty(), right.stats.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => left.total().cmp(&right.total()),
        },
        SheetColumn::Updated => left.record.updated_at.cmp(&right.record.updated_at),
    }
}

fn compare_stat(left: &SheetDatabaseRow, right: &SheetDatabaseRow, key: &str) -> Ordering {
    left.stat(key)
        .unwrap_or(i32::MIN)
        .cmp(&right.stat(key).unwrap_or(i32::MIN))
}

fn hp_ratio(row: &SheetDatabaseRow) -> f64 {
    if row.max_hp <= 0 {
        -1.0
    } else {
        row.current_hp as f64 / row.max_hp as f64
    }
}

fn rank_of(options: &[&str], value: &str) -> i32 {
    options
        .iter()
        .position(|candidate| candidate.eq_ignore_ascii_case(value))
        .map(|index| index as i32)
        .unwrap_or(-1)
}

fn compare_text(left: &str, right: &str) -> Ordering {
    left.to_lowercase().cmp(&right.to_lowercase())
}

fn compare_f64(left: f64, right: f64) -> Ordering {
    match (left.is_nan(), right.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => left.partial_cmp(&right).unwrap_or(Ordering::Equal),
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;
    use crate::pages::sheets::test_fixtures::{data, incomplete, record, unknown};
    use crate::pages::sheets::{SheetLibraryWorkspace, SheetOpenSource, SheetsPage};

    fn page_with(records: Vec<SheetRecord>) -> SheetDatabasePage {
        let mut page = SheetDatabasePage::new();
        page.set_data(data());
        page.set_records(records);
        page
    }

    fn ids(rows: &[SheetDatabaseRow]) -> Vec<&str> {
        rows.iter().map(SheetDatabaseRow::id).collect()
    }

    #[test]
    fn database_search_filters_and_core_sort_are_live() {
        let mut page = page_with(vec![
            record("a", "Éclair", "pikachu", 10.0),
            record("b", "Beta", "eevee", 20.0),
            incomplete(),
        ]);
        page.set_sorting(SheetColumn::Level, true);
        assert_eq!(ids(&page.rows()), ["b", "a", "c"]);

        page.set_filter_text("eclair thunder");
        assert_eq!(ids(&page.rows()), ["a"]);
        page.clear_filters();
        page.set_type_filter("Electric");
        assert_eq!(ids(&page.rows()), ["a", "c"]);
        page.set_status_filter("Main");
        assert_eq!(ids(&page.rows()), ["a", "c"]);
        page.set_status_filter("Reserve");
        assert!(page.rows().is_empty());

        page.clear_filters();
        page.set_folder_filter(Some("Campaign".to_owned()));
        assert_eq!(ids(&page.rows()), ["a", "c"]);
        page.set_only_issues(true);
        assert_eq!(ids(&page.rows()), ["c"]);

        page.clear_filters();
        page.write_workspace(|workspace| {
            workspace.damage("a", 1).expect("shared HP mutation");
        });
        page.set_only_hurt(true);
        assert_eq!(ids(&page.rows()), ["a"]);

        page.clear_filters();
        page.set_sorting(SheetColumn::Atk, true);
        let rows = page.rows();
        assert!(rows.windows(2).all(|pair| {
            pair[0].stat("ATK").unwrap_or(i32::MIN) >= pair[1].stat("ATK").unwrap_or(i32::MIN)
        }));
        page.sort_by(SheetColumn::Atk);
        assert!(!page.sort_descending());
        page.sort_by(SheetColumn::Updated);
        assert_eq!(page.sort_column(), SheetColumn::Updated);
        assert!(page.sort_descending());
    }

    #[test]
    fn database_missing_stats_sort_lowest_and_rows_project_rules() {
        let mut page = page_with(vec![
            record("a", "A", "pikachu", 10.0),
            unknown(),
            incomplete(),
        ]);
        let rows = page.all_rows();
        let known = rows.iter().find(|row| row.id() == "a").expect("known row");
        assert!(known.known_species);
        assert_eq!(known.stats.len(), 6);
        assert!(known.max_hp > 0);
        assert_eq!(known.current_hp, known.max_hp);
        assert!(known.nature.contains("Lonely"));
        assert!(!known.issues.has_issues());
        let incomplete = rows.iter().find(|row| row.id() == "c").expect("incomplete");
        assert!(incomplete.issues.has_issues());
        let unknown = rows
            .iter()
            .find(|row| row.id() == "unknown")
            .expect("unknown");
        assert!(!unknown.known_species);
        assert_eq!(unknown.hp_text(), "—");
        assert_eq!(unknown.total_text(), "—");

        page.set_sorting(SheetColumn::Total, false);
        assert_eq!(page.rows()[0].id(), "unknown");
        page.set_sorting(SheetColumn::Total, true);
        assert_eq!(page.rows().last().expect("last row").id(), "unknown");
    }

    #[test]
    fn open_selected_shares_selection_and_queues_list_navigation() {
        let shared = SheetLibraryWorkspace::new_shared();
        let mut list = SheetsPage::with_workspace(Rc::clone(&shared));
        let mut database = SheetDatabasePage::with_workspace(Rc::clone(&shared));
        list.set_data(data());
        list.set_records(vec![
            record("a", "A", "pikachu", 10.0),
            record("b", "B", "eevee", 20.0),
        ]);
        assert!(database.set_selection(Some("b")));
        assert!(database.open_selected());
        assert_eq!(list.selected_id().as_deref(), Some("b"));
        let request = list.take_open_sheet_request().expect("open request");
        assert_eq!(request.sheet_id, "b");
        assert_eq!(request.source, SheetOpenSource::Database);
        assert!(request.activate_list_tab);
        assert!(database.take_open_sheet_id().is_none());

        assert!(!database.open_row("missing"));
        assert!(!database.set_selection(Some("missing")));
        assert_eq!(database.selected_id().as_deref(), Some("b"));
    }
}
