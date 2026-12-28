//! Searchable ability reference with tiered Pokémon holder details.
//!
//! The page owns its [`GameData`] snapshot and caches catalog-derived rows.
//! Call [`AbilitiesPage::set_data`] after loading or replacing game data.

use egui::{Label, RichText, ScrollArea, Sense, TextEdit, Ui};
use egui_extras::{Column, TableBuilder};
use pokemon_rpg_studio_core::data::{AbilityFilter, AbilityHolder, GameCatalog, GameData};
use pokemon_rpg_studio_core::models::{AbilityData, AbilitySortKey, Formatting};

use crate::services::copy_text;
use crate::theme::{SPACING_SM, context_palette, inner_scroll_max_height};
use crate::widgets::{card, colored_badge, section};

pub const ANY_OPTION: &str = "All";
const DETAILS_BREAKPOINT: f32 = 1_000.0;
const DETAILS_WIDTH: f32 = 400.0;
const TABLE_MIN_WIDTH: f32 = 720.0;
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
const HOLDER_TIER_ORDER: [&str; 4] = ["Base", "Advanced", "High", "Mega"];

/// One visible ability, its normalized frequency, summary, and holder count.
#[derive(Clone, Debug)]
pub struct AbilityRow {
    pub ability_data: AbilityData,
    pub frequency: String,
    pub summary: String,
    pub holder_count: usize,
}

impl AbilityRow {
    fn new(ability_data: &AbilityData, holder_count: usize) -> Self {
        Self {
            frequency: GameCatalog::ability_frequency(ability_data),
            summary: ability_summary(ability_data),
            ability_data: ability_data.clone(),
            holder_count,
        }
    }

    pub fn name(&self) -> &str {
        &self.ability_data.name
    }

    pub fn effect(&self) -> &str {
        self.ability_data.effect.as_deref().unwrap_or("")
    }
}

/// Pokémon sharing an ability in one base/advanced/high/mega/custom tier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AbilityHolderGroup {
    pub tier: String,
    pub holders: Vec<AbilityHolder>,
}

impl AbilityHolderGroup {
    pub fn header(&self) -> String {
        format!("{} ({})", self.tier, self.holders.len())
    }
}

/// Owned state for the Abilities reference page.
#[derive(Debug)]
pub struct AbilitiesPage {
    data: GameData,
    filter: AbilityFilter,
    sort_key: AbilitySortKey,
    sort_descending: bool,
    rows: Vec<AbilityRow>,
    selected_name: Option<String>,
    holder_groups: Vec<AbilityHolderGroup>,
    pokemon_names: Vec<String>,
    frequency_options: Vec<String>,
    open_pokemon_request: Option<String>,
    status: Option<String>,
}

impl Default for AbilitiesPage {
    fn default() -> Self {
        Self {
            data: GameData::default(),
            filter: AbilityFilter::default(),
            sort_key: AbilitySortKey::default(),
            sort_descending: false,
            rows: Vec::new(),
            selected_name: None,
            holder_groups: Vec::new(),
            pokemon_names: Vec::new(),
            frequency_options: vec![ANY_OPTION.to_owned()],
            open_pokemon_request: None,
            status: None,
        }
    }
}

impl AbilitiesPage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Install a new snapshot and rebuild catalog-derived options, rows,
    /// counts, and selected-ability holder groups.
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
    pub fn catalog(&self) -> GameCatalog<'_> {
        GameCatalog::new(&self.data)
    }

    pub fn filter(&self) -> &AbilityFilter {
        &self.filter
    }

    /// Replace all filter state exactly, for restoration or external control.
    pub fn set_filter(&mut self, filter: AbilityFilter) {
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

    pub fn set_frequency_filter(&mut self, value: Option<&str>) {
        self.filter.frequency = value.map(str::to_owned);
        self.refresh();
    }

    pub fn set_pokemon_filter(&mut self, value: Option<&str>) {
        self.filter.pokemon = value.map(str::to_owned);
        self.refresh();
    }

    pub fn set_only_used(&mut self, only_used: bool) {
        if self.filter.only_used != only_used {
            self.filter.only_used = only_used;
            self.refresh();
        }
    }

    pub fn clear_filters(&mut self) {
        self.filter = AbilityFilter::default();
        self.refresh();
    }

    pub const fn sort_key(&self) -> AbilitySortKey {
        self.sort_key
    }

    pub const fn sort_descending(&self) -> bool {
        self.sort_descending
    }

    pub const fn sort_state(&self) -> (AbilitySortKey, bool) {
        (self.sort_key, self.sort_descending)
    }

    /// Restore an exact persisted sort state.
    pub fn set_sort_state(&mut self, key: AbilitySortKey, descending: bool) {
        if self.sort_state() != (key, descending) {
            self.sort_key = key;
            self.sort_descending = descending;
            self.refresh();
        }
    }

    pub fn set_sort_key(&mut self, key: AbilitySortKey) {
        self.set_sort_state(key, self.sort_descending);
    }

    pub fn set_sort_descending(&mut self, descending: bool) {
        self.set_sort_state(self.sort_key, descending);
    }

    /// Header-click behavior: reverse the active column, or start holder count
    /// descending and text/frequency columns ascending.
    pub fn sort_by(&mut self, key: AbilitySortKey) {
        let descending = if key == self.sort_key {
            !self.sort_descending
        } else {
            key == AbilitySortKey::Holders
        };
        self.set_sort_state(key, descending);
    }

    pub fn rows(&self) -> &[AbilityRow] {
        &self.rows
    }

    pub fn visible_rows(&self) -> &[AbilityRow] {
        self.rows()
    }

    pub fn selected_row(&self) -> Option<&AbilityRow> {
        let selected = self.selected_name.as_deref()?;
        self.rows
            .iter()
            .find(|row| row.name().eq_ignore_ascii_case(selected))
    }

    pub fn selected_ability(&self) -> Option<&AbilityData> {
        self.selected_row().map(|row| &row.ability_data)
    }

    pub fn selected_ability_name(&self) -> Option<&str> {
        self.selected_row().map(AbilityRow::name)
    }

    pub fn select_ability(&mut self, name: &str) -> bool {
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

    pub fn set_selected_ability(&mut self, name: Option<&str>) -> bool {
        match name {
            Some(name) => self.select_ability(name),
            None => {
                self.selected_name = None;
                self.holder_groups.clear();
                true
            }
        }
    }

    pub fn holder_groups(&self) -> &[AbilityHolderGroup] {
        &self.holder_groups
    }

    pub fn pokemon_names(&self) -> &[String] {
        &self.pokemon_names
    }

    /// Normalized frequency options, including `All` at index zero.
    pub fn frequency_options(&self) -> &[String] {
        &self.frequency_options
    }

    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    /// Queue a shell navigation request. Holder buttons use this same path.
    pub fn request_open_pokemon(&mut self, pokemon: impl Into<String>) {
        let pokemon = pokemon.into();
        if !pokemon.trim().is_empty() {
            self.open_pokemon_request = Some(pokemon);
        }
    }

    pub fn take_open_pokemon_request(&mut self) -> Option<String> {
        self.open_pokemon_request.take()
    }

    /// Copy the selected ability name and its complete effect as plain text.
    pub fn selected_copy_text(&self) -> Option<String> {
        self.selected_ability().map(ability_copy_text)
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        if self.data.abilities.is_empty() {
            section(ui, "Ability reference", |ui| {
                ui.label(RichText::new("No ability data is loaded yet.").strong());
                ui.add_space(SPACING_SM);
                ui.add(
                    Label::new(
                        "Load abilities.json through the application shell to browse abilities. \
                         pokemon.json supplies the Pokémon filter and tiered holder details; \
                         moves.json is not required for this page.",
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
        self.frequency_options = std::iter::once(ANY_OPTION.to_owned())
            .chain(GameCatalog::sort_frequencies(
                self.data
                    .abilities
                    .iter()
                    .map(GameCatalog::ability_frequency),
            ))
            .collect();
        let selected_frequency = self.filter.frequency.take();
        self.filter.frequency = keep_option(&self.frequency_options, selected_frequency);
        // Unknown Pokémon names remain active and produce zero rows, matching
        // the reference AutoCompleteBox rather than silently clearing state.
    }

    fn refresh(&mut self) {
        let previous_selection = self.selected_name.clone();
        let filter = self.filter.clone();
        let (rows, selected_name, holder_groups) = {
            let catalog = GameCatalog::new(&self.data);
            let filtered = catalog.filter_abilities(&filter);
            let sorted = catalog.sort_abilities(filtered, self.sort_key, self.sort_descending);
            let mut rows = Vec::with_capacity(sorted.len());
            let mut selected_name = None;
            for ability in sorted {
                if previous_selection
                    .as_deref()
                    .is_some_and(|selected| ability.name.eq_ignore_ascii_case(selected))
                {
                    selected_name = Some(ability.name.clone());
                }
                rows.push(AbilityRow::new(
                    ability,
                    catalog.holder_count(&ability.name),
                ));
            }
            let holder_groups = selected_name
                .as_deref()
                .map(|name| group_holders(catalog.holders_of(name)))
                .unwrap_or_default();
            (rows, selected_name, holder_groups)
        };
        self.rows = rows;
        self.selected_name = selected_name;
        self.holder_groups = holder_groups;
    }

    fn filter_controls(&self, ui: &mut Ui) -> (AbilityFilter, bool) {
        let mut draft = self.filter.clone();
        let mut clear = false;
        let search_width = ui.available_width().clamp(80.0, 260.0);
        ui.horizontal_wrapped(|ui| {
            let mut text = draft.text.clone().unwrap_or_default();
            if ui
                .add(
                    TextEdit::singleline(&mut text)
                        .hint_text("Search an ability…")
                        .desired_width(search_width),
                )
                .changed()
            {
                draft.text = Some(text);
            }
            ui.checkbox(&mut draft.search_effects, "Search in effects");
            ui.label("Frequency");
            combo_frequency(ui, &self.frequency_options, &mut draft.frequency);
            ui.label("Pokémon");
            combo_pokemon(ui, &self.pokemon_names, &mut draft.pokemon);
            ui.checkbox(&mut draft.only_used, "Only abilities a Pokémon has");
            clear = ui.button("Clear filters").clicked();
        });
        (draft, clear)
    }

    fn show_table(&mut self, ui: &mut Ui) {
        let total = self.data.abilities.len();
        ui.horizontal_wrapped(|ui| {
            if self.rows.len() == total {
                ui.label(format!("{} abilities", self.rows.len()));
            } else {
                ui.label(format!("{} of {total} abilities", self.rows.len()));
            }
            if let Some(status) = &self.status {
                ui.colored_label(context_palette(ui.ctx()).success, status);
            }
        });
        ui.add_space(4.0);

        if self.rows.is_empty() {
            let mut clear = false;
            card(ui, |ui| {
                ui.label("No abilities match these filters.");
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
                .id_salt("abilities_table_horizontal")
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
            self.select_ability(&name);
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
            draw_details(ui, selected, &self.holder_groups, &mut actions);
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
    sort: Option<AbilitySortKey>,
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
    rows: &[AbilityRow],
    selected_name: Option<&str>,
    sort_key: AbilitySortKey,
    descending: bool,
    actions: &mut TableActions,
) {
    let max_height = inner_scroll_max_height(ui, TABLE_HEIGHT_RESERVE, TABLE_MIN_HEIGHT);
    TableBuilder::new(ui)
        .id_salt("abilities_reference_table")
        .sense(Sense::click())
        .striped(true)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::exact(180.0).clip(true))
        .column(Column::exact(110.0).clip(true))
        .column(Column::remainder().at_least(220.0).clip(true))
        .column(Column::exact(86.0).clip(true))
        .column(Column::exact(58.0).clip(true))
        .min_scrolled_height(max_height)
        .max_scroll_height(max_height)
        .auto_shrink([false, true])
        .header(24.0, |mut header| {
            header.col(|ui| {
                if sort_header(ui, "Name", AbilitySortKey::Name, sort_key, descending, None) {
                    actions.sort = Some(AbilitySortKey::Name);
                }
            });
            header.col(|ui| {
                if sort_header(
                    ui,
                    "Frequency",
                    AbilitySortKey::Frequency,
                    sort_key,
                    descending,
                    Some("Normalized from the first effect line"),
                ) {
                    actions.sort = Some(AbilitySortKey::Frequency);
                }
            });
            header.col(|ui| {
                ui.label(RichText::new("Effect").size(12.0).strong());
            });
            header.col(|ui| {
                if sort_header(
                    ui,
                    "Pokémon",
                    AbilitySortKey::Holders,
                    sort_key,
                    descending,
                    Some("Number of Pokémon that can have the ability"),
                ) {
                    actions.sort = Some(AbilitySortKey::Holders);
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
                row.set_selected(
                    selected_name
                        .is_some_and(|selected| item.name().eq_ignore_ascii_case(selected)),
                );
                row.col(|ui| {
                    ui.add(Label::new(RichText::new(item.name()).strong()).truncate());
                });
                row.col(|ui| {
                    frequency_badge(ui, &item.frequency);
                });
                row.col(|ui| {
                    ui.add(
                        Label::new(item.summary.as_str())
                            .truncate()
                            .selectable(false),
                    )
                    .on_hover_text(item.summary.as_str());
                });
                row.col(|ui| {
                    ui.label(item.holder_count.to_string());
                });
                row.col(|ui| {
                    if ui
                        .small_button("Copy")
                        .on_hover_text("Copy the ability name and full effect")
                        .clicked()
                    {
                        actions.copy = Some(CopyRequest {
                            name: item.name().to_owned(),
                            text: ability_copy_text(&item.ability_data),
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
    selected: Option<&AbilityRow>,
    groups: &[AbilityHolderGroup],
    actions: &mut DetailsActions,
) {
    let max_height = inner_scroll_max_height(ui, TABLE_HEIGHT_RESERVE, TABLE_MIN_HEIGHT);
    ScrollArea::vertical()
        .id_salt("abilities_details_scroll")
        .min_scrolled_height(max_height)
        .max_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let Some(row) = selected else {
                card(ui, |ui| {
                    ui.label(RichText::new("Select an ability to see its details.").weak());
                });
                return;
            };
            card(ui, |ui| {
                ui.label(RichText::new(row.name()).size(20.0).strong());
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    frequency_badge(ui, &row.frequency);
                    if ui.button("Copy text").clicked() {
                        actions.copy = Some(CopyRequest {
                            name: row.name().to_owned(),
                            text: ability_copy_text(&row.ability_data),
                        });
                    }
                });
                ui.add_space(SPACING_SM);
                let effect = row.effect().trim();
                ui.add(
                    Label::new(if effect.is_empty() {
                        "No description."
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
                    RichText::new(format!("Pokémon with this ability: {}", row.holder_count))
                        .size(17.0)
                        .strong(),
                );
                if groups.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new("No Pokémon has this ability.").weak());
                    return;
                }
                ui.label(RichText::new("Click a Pokémon to open it in the Pokédex.").weak());
                for group in groups {
                    ui.add_space(6.0);
                    ui.label(RichText::new(group.header()).strong());
                    ui.horizontal_wrapped(|ui| {
                        for holder in &group.holders {
                            if ui
                                .small_button(Formatting::title_case(&holder.pokemon))
                                .clicked()
                            {
                                actions.open_pokemon = Some(holder.pokemon.clone());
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
    key: AbilitySortKey,
    active_key: AbilitySortKey,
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

fn frequency_badge(ui: &mut Ui, frequency: &str) {
    let colors = context_palette(ui.ctx());
    colored_badge(ui, frequency, colors.surface_alt);
}

fn combo_frequency(ui: &mut Ui, options: &[String], selected: &mut Option<String>) {
    let selected_text = selected.clone().unwrap_or_else(|| ANY_OPTION.to_owned());
    egui::ComboBox::from_id_salt("abilities_frequency_filter")
        .selected_text(selected_text)
        .width(130.0)
        .show_ui(ui, |ui| {
            if ui
                .selectable_label(selected.is_none(), ANY_OPTION)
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

fn combo_pokemon(ui: &mut Ui, pokemon_names: &[String], selected: &mut Option<String>) {
    let selected_text = selected.clone().unwrap_or_else(|| "Any Pokémon".to_owned());
    egui::ComboBox::from_id_salt("abilities_pokemon_filter")
        .selected_text(selected_text)
        .width(200.0)
        .show_ui(ui, |ui| {
            // Search field above the list: with thousands of species, scrolling
            // the raw list is impractical, so the popup filters as the user
            // types. The text lives in egui's temp memory because the popup
            // contents are rebuilt every frame while it is open.
            let search_id = egui::Id::unique(("abilities_pokemon_filter", "pokemon_search"));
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
                .id_salt("abilities_pokemon_options")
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

fn group_holders(holders: &[AbilityHolder]) -> Vec<AbilityHolderGroup> {
    let mut groups = Vec::<AbilityHolderGroup>::new();
    for holder in holders {
        if let Some(group) = groups.iter_mut().find(|group| group.tier == holder.tier) {
            group.holders.push(holder.clone());
        } else {
            groups.push(AbilityHolderGroup {
                tier: holder.tier.clone(),
                holders: vec![holder.clone()],
            });
        }
    }
    for group in &mut groups {
        group
            .holders
            .sort_by(|left, right| compare_text(&left.pokemon, &right.pokemon));
    }
    groups.sort_by(|left, right| {
        holder_tier_rank(&left.tier)
            .cmp(&holder_tier_rank(&right.tier))
            .then_with(|| compare_text(&left.tier, &right.tier))
    });
    groups
}

fn holder_tier_rank(tier: &str) -> usize {
    HOLDER_TIER_ORDER
        .iter()
        .position(|candidate| *candidate == tier)
        .unwrap_or(HOLDER_TIER_ORDER.len())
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

fn starts_with_ignore_ascii_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// Effect summary without a recognized frequency line, `Effect:` prefixes, or
/// keyword lines. Whitespace is collapsed and the result is capped at 220
/// Unicode scalar values plus an ellipsis.
pub fn ability_summary(ability: &AbilityData) -> String {
    let mut lines = ability
        .effect
        .as_deref()
        .unwrap_or("")
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if lines.len() > 1 && GameCatalog::normalize_frequency(lines[0].as_str()) != "Other" {
        lines.remove(0);
    }
    let summary = lines
        .iter()
        .filter(|line| !starts_with_ignore_ascii_case(line, "Keywords"))
        .map(|line| {
            if starts_with_ignore_ascii_case(line, "Effect:") {
                line.get(7..).unwrap_or(line.as_str()).trim()
            } else {
                line.as_str()
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let summary = Formatting::collapse_whitespace(&summary);
    if summary.chars().count() > 220 {
        let truncated = summary.chars().take(220).collect::<String>();
        format!("{}…", truncated.trim_end())
    } else {
        summary
    }
}

/// Copy an ability name followed by its complete, trimmed effect.
pub fn ability_copy_text(ability: &AbilityData) -> String {
    format!(
        "{}\n{}",
        ability.name,
        ability.effect.as_deref().unwrap_or("").trim()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pokemon_rpg_studio_core::models::{AbilityRef, PokemonSpecies};

    fn ability(name: &str, effect: Option<&str>) -> AbilityData {
        AbilityData {
            name: name.to_owned(),
            effect: effect.map(str::to_owned),
            ..AbilityData::default()
        }
    }

    fn synthetic_data() -> GameData {
        let abilities = vec![
            ability(
                "Static",
                Some("Static\nEffect: Body contact   may paralyze\nKeywords: Contact"),
            ),
            ability(
                "Fire Ball",
                Some("2x Daily - Free Action\nEffect: Deal   fire damage\nKeywords: Fire"),
            ),
            ability("Unused", Some("Scene x2\nEffect: No Pokémon has this")),
            ability("Daily One", Some("Daily x1\nEffect: Once per day")),
            ability("No Info", None),
        ];
        let mut mega = serde_json::Map::new();
        mega.insert(
            "ability".to_owned(),
            serde_json::Value::String("Fire Ball".to_owned()),
        );
        let pokemon = vec![
            PokemonSpecies {
                name: "pikachu".to_owned(),
                base_abilities: vec![AbilityRef::new("Static")],
                advanced_abilities: vec![AbilityRef::new("Fire Ball")],
                high_abilities: vec![AbilityRef::new("Static")],
                ..PokemonSpecies::default()
            },
            PokemonSpecies {
                name: "charmander".to_owned(),
                base_abilities: vec![AbilityRef::new("Static")],
                custom_abilities: Some(std::collections::BTreeMap::from([(
                    "Custom Tier".to_owned(),
                    AbilityRef::new("Fire Ball"),
                )])),
                mega_evolution: Some(mega),
                ..PokemonSpecies::default()
            },
            PokemonSpecies {
                name: "bulbasaur".to_owned(),
                high_abilities: vec![AbilityRef::new("Daily One")],
                ..PokemonSpecies::default()
            },
        ];
        GameData::from_lists(pokemon, Vec::new(), abilities)
    }

    fn page() -> AbilitiesPage {
        let mut page = AbilitiesPage::new();
        page.set_data(synthetic_data());
        page
    }

    fn names(page: &AbilitiesPage) -> Vec<&str> {
        page.rows().iter().map(AbilityRow::name).collect()
    }

    #[test]
    fn empty_default_and_data_injection_rebuild_normalized_options() {
        let mut page = AbilitiesPage::new();
        assert!(page.data().abilities.is_empty());
        assert!(page.rows().is_empty());
        assert_eq!(page.frequency_options(), [ANY_OPTION]);

        page.set_data(synthetic_data());
        assert_eq!(page.data().abilities.len(), 5);
        assert_eq!(page.rows().len(), 5);
        assert_eq!(page.pokemon_names(), ["bulbasaur", "charmander", "pikachu"]);
        assert_eq!(
            page.frequency_options(),
            [
                ANY_OPTION, "Static", "Scene x2", "Daily x2", "Daily", "Other"
            ]
        );
        assert!(
            !page
                .frequency_options()
                .iter()
                .any(|value| value == "2x Daily - Free Action")
        );
    }

    #[test]
    fn text_effect_normalized_frequency_pokemon_and_only_used_filters() {
        let mut page = page();
        page.set_filter_text("paralyze");
        assert!(page.rows().is_empty());
        page.set_search_effects(true);
        assert_eq!(names(&page), ["Static"]);

        page.clear_filters();
        page.set_frequency_filter(Some("Daily x2"));
        assert_eq!(names(&page), ["Fire Ball"]);
        assert_eq!(page.rows()[0].frequency, "Daily x2");

        page.clear_filters();
        page.set_pokemon_filter(Some("PIKACHU"));
        assert_eq!(names(&page), ["Fire Ball", "Static"]);
        page.set_pokemon_filter(Some("missing species"));
        assert!(page.rows().is_empty());
        assert_eq!(page.filter().pokemon.as_deref(), Some("missing species"));

        page.clear_filters();
        page.set_only_used(true);
        assert_eq!(names(&page), ["Daily One", "Fire Ball", "Static"]);
        assert!(!names(&page).contains(&"Unused"));
        assert!(!names(&page).contains(&"No Info"));

        page.clear_filters();
        assert_eq!(page.rows().len(), 5);
        assert!(!page.filter().only_used);
        assert!(!page.filter().search_effects);

        let restored = AbilityFilter {
            text: Some("Static".to_owned()),
            search_effects: true,
            ..AbilityFilter::default()
        };
        page.set_filter(restored.clone());
        assert_eq!(page.filter(), &restored);
        assert_eq!(names(&page), ["Static"]);
    }

    #[test]
    fn name_frequency_and_holder_sorting_cover_both_directions() {
        let mut page = page();
        let cases = [
            (
                AbilitySortKey::Name,
                ["Daily One", "Fire Ball", "No Info", "Static", "Unused"],
                ["Unused", "Static", "No Info", "Fire Ball", "Daily One"],
            ),
            (
                AbilitySortKey::Frequency,
                ["Static", "Unused", "Fire Ball", "Daily One", "No Info"],
                ["No Info", "Daily One", "Fire Ball", "Unused", "Static"],
            ),
            (
                AbilitySortKey::Holders,
                ["No Info", "Unused", "Daily One", "Fire Ball", "Static"],
                ["Fire Ball", "Static", "Daily One", "No Info", "Unused"],
            ),
        ];
        for (key, ascending, descending) in cases {
            page.set_sort_state(key, false);
            assert_eq!(names(&page), ascending, "{key:?} ascending");
            page.set_sort_state(key, true);
            assert_eq!(names(&page), descending, "{key:?} descending");
            assert_eq!(page.sort_state(), (key, true));
        }

        page.set_sort_state(AbilitySortKey::Name, false);
        page.sort_by(AbilitySortKey::Holders);
        assert_eq!(page.sort_state(), (AbilitySortKey::Holders, true));
        page.sort_by(AbilitySortKey::Holders);
        assert_eq!(page.sort_state(), (AbilitySortKey::Holders, false));
        page.sort_by(AbilitySortKey::Frequency);
        assert_eq!(page.sort_state(), (AbilitySortKey::Frequency, false));
    }

    #[test]
    fn summaries_are_compact_but_selected_details_keep_full_effect() {
        let data = synthetic_data();
        let static_ability = data.find_ability("Static").unwrap();
        assert_eq!(ability_summary(static_ability), "Body contact may paralyze");
        assert_eq!(GameCatalog::ability_frequency(static_ability), "Static");

        let fire = data.find_ability("Fire Ball").unwrap();
        assert_eq!(ability_summary(fire), "Deal fire damage");
        assert_eq!(GameCatalog::ability_frequency(fire), "Daily x2");

        let mut page = page();
        page.select_ability("Static");
        assert_eq!(
            page.selected_ability()
                .and_then(|value| value.effect.as_deref()),
            Some("Static\nEffect: Body contact   may paralyze\nKeywords: Contact")
        );
        assert_eq!(
            page.selected_row().map(|row| row.summary.as_str()),
            Some("Body contact may paralyze")
        );

        let long = AbilityData {
            name: "Long".to_owned(),
            effect: Some(format!("Scene\nEffect: {}", "🦀".repeat(221))),
            ..AbilityData::default()
        };
        let summary = ability_summary(&long);
        assert!(summary.ends_with('…'));
        assert_eq!(summary.chars().count(), 221);
    }

    #[test]
    fn holders_are_grouped_by_tier_and_navigation_is_one_shot() {
        let mut page = page();
        assert!(page.select_ability("fire ball"));
        assert_eq!(page.selected_ability_name(), Some("Fire Ball"));
        assert_eq!(page.selected_row().map(|row| row.holder_count), Some(2));
        let groups = page.holder_groups();
        assert_eq!(
            groups
                .iter()
                .map(|group| group.tier.as_str())
                .collect::<Vec<_>>(),
            ["Advanced", "Mega", "Custom Tier"]
        );
        assert_eq!(groups[0].holders[0].pokemon, "pikachu");
        assert_eq!(groups[1].holders[0].pokemon, "charmander");
        assert_eq!(groups[2].header(), "Custom Tier (1)");

        page.select_ability("Static");
        assert_eq!(
            page.holder_groups()
                .iter()
                .map(|group| group.tier.as_str())
                .collect::<Vec<_>>(),
            ["Base", "High"]
        );
        assert_eq!(
            page.holder_groups()[0]
                .holders
                .iter()
                .map(|holder| holder.pokemon.as_str())
                .collect::<Vec<_>>(),
            ["charmander", "pikachu"]
        );
        assert_eq!(page.selected_row().map(|row| row.holder_count), Some(2));

        page.request_open_pokemon("charmander");
        assert_eq!(
            page.take_open_pokemon_request().as_deref(),
            Some("charmander")
        );
        assert_eq!(page.take_open_pokemon_request(), None);

        page.set_only_used(true);
        page.set_pokemon_filter(Some("bulbasaur"));
        assert_eq!(page.selected_ability(), None);
        assert!(page.holder_groups().is_empty());
        assert!(!page.select_ability("Static"));
        assert!(page.set_selected_ability(None));
    }

    #[test]
    fn unused_ability_has_no_holders_and_copy_preserves_full_effect() {
        let mut page = page();
        page.select_ability("Unused");
        assert_eq!(page.selected_row().map(|row| row.holder_count), Some(0));
        assert!(page.holder_groups().is_empty());

        page.select_ability("Fire Ball");
        let expected =
            "Fire Ball\n2x Daily - Free Action\nEffect: Deal   fire damage\nKeywords: Fire";
        assert_eq!(page.selected_copy_text().as_deref(), Some(expected));
        assert_eq!(
            ability_copy_text(page.selected_ability().unwrap()),
            expected
        );
    }

    #[test]
    fn valid_state_survives_data_replacement_and_invalid_frequency_is_reconciled() {
        let mut page = page();
        page.select_ability("Static");
        page.set_frequency_filter(Some("Static"));
        page.set_data(synthetic_data());
        assert_eq!(page.selected_ability_name(), Some("Static"));
        assert_eq!(names(&page), ["Static"]);

        let static_only = GameData::from_lists(
            Vec::new(),
            Vec::new(),
            vec![synthetic_data().abilities[0].clone()],
        );
        page.set_frequency_filter(Some("Daily"));
        page.set_data(static_only);
        assert_eq!(page.filter().frequency, None);
        assert_eq!(page.selected_ability(), None);
        assert_eq!(names(&page), ["Static"]);
    }

    #[test]
    fn ui_smoke_test_covers_empty_narrow_and_wide_layouts() {
        let mut empty = AbilitiesPage::new();
        egui::__run_test_ui(|ui| empty.ui(ui));

        let mut page = page();
        page.select_ability("Fire Ball");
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
