//! The Tools > Analyzer page.
//!
//! All move aggregation is performed by [`PokedexHelpers::analyze_move_types`]
//! so the page has exactly the same level-up, effective-egg, TM, tutor,
//! duplicate-entry, and multi-type-move semantics as the core rules.

use egui::{CornerRadius, Frame, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui};
use pokemon_rpg_studio_core::data::GameData;
use pokemon_rpg_studio_core::models::{LearnsetMove, PokemonSpecies};
use pokemon_rpg_studio_core::rules::{MoveTypeAnalysis, PokedexHelpers, TypeCount};

use crate::theme::{Palette, SPACING_MD, SPACING_SM, context_palette, type_color};
use crate::widgets::{section, type_badge, type_badges};

const MAX_BAR_WIDTH: f32 = 520.0;
const SEARCH_RESULTS_HEIGHT: f32 = 240.0;

/// Owned state for the Pokémon Analyzer tool.
///
/// The page starts with an empty [`GameData`].  A selected name is retained as
/// a request even if a newly injected snapshot does not contain it yet; this
/// lets shared-state integration restore the selection after a data reload.
#[derive(Clone, Debug, Default)]
pub struct AnalyzerPage {
    data: GameData,
    search: String,
    selected_name: Option<String>,
    selected_species: Option<PokemonSpecies>,
    analysis: Option<MoveTypeAnalysis>,
    unresolved_moves: usize,
    error: Option<String>,
}

impl AnalyzerPage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Install a shared game-data snapshot and recompute the current selection.
    pub fn set_data(&mut self, data: GameData) {
        self.data = data;
        self.refresh_selection();
    }

    pub fn data(&self) -> &GameData {
        &self.data
    }

    pub fn search(&self) -> &str {
        &self.search
    }

    /// Change only the species filter.  Selection happens when a result is
    /// clicked or when [`set_selected_name`](Self::set_selected_name) is called.
    pub fn set_search(&mut self, search: impl AsRef<str>) {
        self.search = search.as_ref().to_owned();
    }

    /// The requested/selected species name.  It can remain present while a
    /// data snapshot is empty or while an inline not-found error is shown.
    pub fn selected_name(&self) -> Option<&str> {
        self.selected_name.as_deref()
    }

    pub fn selected_species(&self) -> Option<&PokemonSpecies> {
        self.selected_species.as_ref()
    }

    pub fn analysis(&self) -> Option<&MoveTypeAnalysis> {
        self.analysis.as_ref()
    }

    pub fn counts(&self) -> &[TypeCount] {
        self.analysis
            .as_ref()
            .map_or(&[], |analysis| analysis.counts.as_slice())
    }

    pub fn total_moves(&self) -> i32 {
        self.analysis
            .as_ref()
            .map_or(0, |analysis| analysis.total_moves)
    }

    pub fn used_fallback_egg_moves(&self) -> bool {
        self.analysis
            .as_ref()
            .is_some_and(|analysis| analysis.used_fallback_egg_moves)
    }

    /// Number of learnset entries skipped because their move names do not
    /// resolve in `moves.json`.  The core analyzer intentionally skips these.
    pub fn unresolved_moves(&self) -> usize {
        self.unresolved_moves
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Select a species by a trimmed, case-insensitive name.
    ///
    /// Returns whether the name resolves in the current snapshot.  An unknown
    /// name clears the old analysis and produces an inline error rather than
    /// leaving stale results for another species visible.
    pub fn set_selected_name(&mut self, name: impl AsRef<str>) -> bool {
        let name = name.as_ref().trim();
        if name.is_empty() {
            self.clear_selected_name();
            return true;
        }
        self.selected_name = Some(name.to_owned());
        self.refresh_selection();
        self.selected_species.is_some()
    }

    /// Optional-name convenience for shared-state adapters.
    pub fn set_selected_name_opt(&mut self, name: Option<&str>) -> bool {
        match name {
            Some(name) => self.set_selected_name(name),
            None => {
                self.clear_selected_name();
                true
            }
        }
    }

    /// Alias for UI/integration code that uses species terminology.
    pub fn select_species(&mut self, name: impl AsRef<str>) -> bool {
        self.set_selected_name(name)
    }

    pub fn clear_selected_name(&mut self) {
        self.selected_name = None;
        self.selected_species = None;
        self.analysis = None;
        self.unresolved_moves = 0;
        self.error = None;
    }

    /// Species names containing the current search string, sorted for the
    /// selector.  Matching is case-insensitive and includes display names.
    pub fn filtered_species_names(&self) -> Vec<String> {
        let query = self.search.trim().to_lowercase();
        let mut names = self
            .data
            .pokemon
            .iter()
            .filter(|species| !species.name.trim().is_empty())
            .filter(|species| {
                query.is_empty()
                    || species.name.to_lowercase().contains(&query)
                    || species.display_name().to_lowercase().contains(&query)
            })
            .map(|species| species.name.clone())
            .collect::<Vec<_>>();
        names.sort_by(|left, right| {
            left.to_lowercase()
                .cmp(&right.to_lowercase())
                .then_with(|| left.cmp(right))
        });
        names.dedup_by(|left, right| left.to_lowercase() == right.to_lowercase());
        names
    }

    /// Human-readable total using the same four learnset sources as core.
    pub fn summary(&self) -> String {
        let Some(analysis) = &self.analysis else {
            return String::new();
        };
        if analysis.total_moves == 0 {
            "No moves found for this Pokémon.".to_owned()
        } else {
            format!(
                "{} move{} (level-up, effective egg, TM and tutor)",
                analysis.total_moves,
                if analysis.total_moves == 1 { "" } else { "s" }
            )
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Pokémon Analyzer").heading().strong());
        ui.label(
            RichText::new(
                "Number of moves of each type a Pokémon can learn from level-up, effective egg, TM and tutor learnsets.",
            )
            .weak(),
        );
        ui.add_space(SPACING_SM);
        self.show_messages(ui);
        self.show_species_picker(ui);
        ui.add_space(SPACING_MD);
        self.show_analysis(ui);
    }

    fn refresh_selection(&mut self) {
        let Some(requested) = self.selected_name.clone() else {
            self.selected_species = None;
            self.analysis = None;
            self.unresolved_moves = 0;
            self.error = None;
            return;
        };
        let resolved = self.data.find_pokemon(requested.trim()).cloned();
        match resolved {
            Some(species) => {
                self.selected_name = Some(species.name.clone());
                self.analysis = Some(PokedexHelpers::analyze_move_types(&species, &self.data));
                self.unresolved_moves = count_unresolved_moves(&species, &self.data);
                self.selected_species = Some(species);
                self.error = None;
            }
            None => {
                self.selected_species = None;
                self.analysis = None;
                self.unresolved_moves = 0;
                self.error = Some(format!(
                    "Pokémon “{}” was not found in the loaded data. Choose a species from the search results.",
                    requested.trim()
                ));
            }
        }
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

    fn show_species_picker(&mut self, ui: &mut Ui) {
        section(ui, "Pokémon", |ui| {
            if self.data.pokemon.is_empty() {
                ui.label(
                    "No Pokémon data is loaded. Load pokemon.json and moves.json, then reload game data to search species.",
                );
                return;
            }

            let mut clear_search = false;
            let mut clear_selection = false;
            ui.horizontal_wrapped(|ui| {
                ui.label("Search");
                ui.add(
                    TextEdit::singleline(&mut self.search)
                        .hint_text("Search a Pokémon…")
                        .desired_width(320.0),
                );
                if ui.small_button("Clear search").clicked() {
                    clear_search = true;
                }
                if self.selected_name.is_some() && ui.small_button("Clear selection").clicked() {
                    clear_selection = true;
                }
            });
            if clear_search {
                self.search.clear();
            }
            if clear_selection {
                self.clear_selected_name();
            }

            let matches = self.filtered_species_names();
            if matches.is_empty() {
                let colors = context_palette(ui.ctx());
                ui.colored_label(
                    colors.warning,
                    format!("No Pokémon match “{}”.", self.search.trim()),
                );
                return;
            }

            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("{} matching species", matches.len())).weak());
                if self.selected_species.is_none() {
                    ui.label(RichText::new("Choose a result to analyze it.").weak());
                }
            });
            let selected = self.selected_name.clone();
            let mut chosen = None;
            ScrollArea::vertical()
                .id_salt("analyzer_species_results")
                .max_height(SEARCH_RESULTS_HEIGHT)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for name in &matches {
                        if ui
                            .selectable_label(selected.as_deref() == Some(name.as_str()), name)
                            .clicked()
                        {
                            chosen = Some(name.clone());
                        }
                    }
                });
            if let Some(name) = chosen {
                let _ = self.set_selected_name(&name);
                // Keep the text field and the selected result in sync, as an
                // autocomplete box does. Clear search to browse all species.
                self.search = self.selected_name.clone().unwrap_or(name);
            }
        });
    }

    fn show_analysis(&self, ui: &mut Ui) {
        let Some(species) = self.selected_species.clone() else {
            return;
        };
        let Some(analysis) = self.analysis.clone() else {
            let colors = context_palette(ui.ctx());
            ui.colored_label(
                colors.error,
                "Move-type analysis is unavailable for this selection.",
            );
            return;
        };
        let colors = context_palette(ui.ctx());
        section(ui, "Move-type analysis", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(species.display_name()).size(20.0).strong());
                if species.pokemon_types.is_empty() {
                    ui.label(RichText::new("No types listed").weak());
                } else {
                    type_badges(ui, species.pokemon_types.iter().map(String::as_str));
                }
            });
            ui.label(self.summary());
            ui.label(
                RichText::new(
                    "Resolved learnset entries are counted, including duplicates. A multi-type move contributes to each of its types.",
                )
                .weak(),
            );

            if analysis.used_fallback_egg_moves {
                ui.add_space(SPACING_SM);
                ui.label(
                    RichText::new(
                        "This Pokémon has no egg moves of its own: the egg moves of its base form are counted.",
                    )
                    .italics()
                    .color(colors.warning),
                );
            }
            if self.unresolved_moves > 0 {
                ui.label(
                    RichText::new(format!(
                        "{} learnset entr{} could not be resolved in moves.json and {} not counted.",
                        self.unresolved_moves,
                        if self.unresolved_moves == 1 { "y" } else { "ies" },
                        if self.unresolved_moves == 1 { "is" } else { "are" }
                    ))
                    .color(colors.warning),
                );
            }

            ui.add_space(SPACING_SM);
            if analysis.counts.is_empty() {
                ui.label("No resolvable moves found for this Pokémon. Check its learnsets and moves.json.");
            } else {
                let max_count = analysis
                    .counts
                    .iter()
                    .map(|count| count.count)
                    .max()
                    .unwrap_or(1)
                    .max(1);
                for count in &analysis.counts {
                    show_count_row(ui, count, max_count, &colors);
                    ui.add_space(2.0);
                }
            }
        });
    }
}

fn count_unresolved_moves(species: &PokemonSpecies, data: &GameData) -> usize {
    let egg_moves = data.effective_egg_moves(species);
    let lists: [&[LearnsetMove]; 4] = [
        &species.moves,
        &egg_moves,
        &species.tm_moves,
        &species.tutor_moves,
    ];
    lists
        .into_iter()
        .flat_map(|list| list.iter())
        .filter(|entry| data.find_move(&entry.name).is_none())
        .count()
}

fn show_count_row(ui: &mut Ui, count: &TypeCount, max_count: i32, colors: &Palette) {
    ui.horizontal(|ui| {
        let _ = type_badge(ui, &count.r#type);
        let track_width = (ui.available_width() - 42.0).clamp(40.0, MAX_BAR_WIDTH);
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(track_width, 16.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), colors.surface_alt);
        let fraction = (count.count.max(0) as f32 / max_count.max(1) as f32).clamp(0.0, 1.0);
        let fill_width = (track_width * fraction).max(4.0).min(track_width);
        let fill_rect = egui::Rect::from_min_size(rect.min, egui::vec2(fill_width, rect.height()));
        ui.painter()
            .rect_filled(fill_rect, CornerRadius::same(6), type_color(&count.r#type));
        let _ = response.on_hover_text(format!(
            "{}: {} resolved move entr{}",
            count.r#type,
            count.count,
            if count.count == 1 { "y" } else { "ies" }
        ));
        ui.label(RichText::new(count.count.to_string()).strong());
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use pokemon_rpg_studio_core::models::MoveData;

    fn learn(name: &str) -> LearnsetMove {
        LearnsetMove {
            name: name.to_owned(),
            ..LearnsetMove::default()
        }
    }

    fn move_with_types(name: &str, types: &[&str]) -> MoveData {
        MoveData {
            name: name.to_owned(),
            types: types.iter().map(|value| (*value).to_owned()).collect(),
            ..MoveData::default()
        }
    }

    fn synthetic_data() -> GameData {
        let base = PokemonSpecies {
            name: "Base".to_owned(),
            pokemon_types: vec!["Grass".to_owned()],
            egg_moves: vec![learn("Egg Leaf")],
            ..PokemonSpecies::default()
        };
        let evolved = PokemonSpecies {
            name: "Evolved".to_owned(),
            pokemon_types: vec!["Fire".to_owned(), "Flying".to_owned()],
            evolutions: vec!["Base".to_owned()],
            moves: vec![learn("Flame"), learn("Dual"), learn("Flame")],
            tm_moves: vec![learn("Aqua")],
            tutor_moves: vec![learn("Flame"), learn("Missing")],
            ..PokemonSpecies::default()
        };
        let own_egg = PokemonSpecies {
            name: "Own Egg".to_owned(),
            evolutions: vec!["Base".to_owned()],
            egg_moves: vec![learn("Aqua")],
            ..PokemonSpecies::default()
        };
        GameData::from_lists(
            vec![base, evolved, own_egg],
            vec![
                move_with_types("Flame", &["Fire"]),
                move_with_types("Dual", &["Fire", "Flying"]),
                move_with_types("Aqua", &["Water"]),
                move_with_types("Egg Leaf", &["Grass"]),
            ],
            Vec::new(),
        )
    }

    fn count_tuple(page: &AnalyzerPage) -> Vec<(&str, i32)> {
        page.counts()
            .iter()
            .map(|count| (count.r#type.as_str(), count.count))
            .collect()
    }

    #[test]
    fn analyzer_uses_all_sources_duplicates_multi_types_and_fallback_eggs() {
        let mut page = AnalyzerPage::new();
        page.set_data(synthetic_data());
        assert_eq!(page.selected_name(), None);
        assert!(page.analysis().is_none());

        assert!(page.set_selected_name("  eVoLvEd  "));
        assert_eq!(page.selected_name(), Some("Evolved"));
        assert_eq!(page.selected_species().unwrap().name, "Evolved");
        assert_eq!(page.total_moves(), 6);
        assert!(page.used_fallback_egg_moves());
        assert_eq!(page.unresolved_moves(), 1);
        assert_eq!(
            count_tuple(&page),
            [("Fire", 4), ("Flying", 1), ("Grass", 1), ("Water", 1)]
        );
        assert!(page.summary().contains("6 moves"));
        assert!(page.summary().contains("effective egg"));

        // Own egg moves win over the base form's fallback and reset the
        // indicator when selection changes.
        assert!(page.set_selected_name("Own Egg"));
        assert_eq!(page.total_moves(), 1);
        assert!(!page.used_fallback_egg_moves());
        assert_eq!(count_tuple(&page), [("Water", 1)]);
        assert_eq!(page.unresolved_moves(), 0);
    }

    #[test]
    fn search_and_selection_are_case_insensitive_and_replace_stale_results() {
        let mut page = AnalyzerPage::new();
        page.set_data(synthetic_data());
        page.set_search("evo");
        assert_eq!(page.filtered_species_names(), ["Evolved"]);
        page.set_search("");
        assert_eq!(
            page.filtered_species_names(),
            ["Base", "Evolved", "Own Egg"]
        );

        assert!(page.set_selected_name("base"));
        assert_eq!(page.total_moves(), 1);
        assert!(!page.set_selected_name("Not a species"));
        assert!(page.selected_species().is_none());
        assert!(page.analysis().is_none());
        assert_eq!(page.counts().len(), 0);
        assert!(page.error().is_some());

        // A later data injection retries the retained requested name.
        assert!(page.set_selected_name("Evolved"));
        page.set_data(GameData::default());
        assert!(page.selected_species().is_none());
        assert!(page.analysis().is_none());
        page.set_data(synthetic_data());
        assert_eq!(page.selected_name(), Some("Evolved"));
        assert_eq!(page.total_moves(), 6);
        assert_eq!(page.error(), None);

        page.clear_selected_name();
        assert_eq!(page.selected_name(), None);
        assert_eq!(page.total_moves(), 0);
    }

    #[test]
    fn empty_and_populated_pages_render_in_egui() {
        let mut empty = AnalyzerPage::new();
        assert_eq!(empty.error(), None);
        assert!(!empty.set_selected_name("Missing"));
        assert!(empty.error().is_some());
        empty.clear_selected_name();
        egui::__run_test_ui(|ui| empty.ui(ui));

        let mut page = AnalyzerPage::new();
        page.set_data(synthetic_data());
        page.set_selected_name("Evolved");
        egui::__run_test_ui(|ui| {
            ui.set_max_width(1000.0);
            page.ui(ui);
        });
    }
}
