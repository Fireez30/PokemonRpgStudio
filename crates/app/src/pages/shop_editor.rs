//! Editor for the shared shop workspace.
//!
//! This page intentionally contains no independent `ShopBook`.  Numeric text
//! drafts are the only temporary editing state; every committed value goes
//! through `ShopWorkspace` so the viewer and later integrations see the same
//! data and dirty flag.

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use eframe::egui;
use pokemon_rpg_studio_core::models::{Shop, ShopBook, ShopItem};

use crate::pages::shops::{
    SharedShopWorkspace, ShopError, ShopExportScope, ShopResult, ShopWorkspace, format_item_price,
    item_display_name, load_shop_image, parse_item_price, parse_item_quantity, totals_for_shop,
};
use crate::services::ImageTextureCache;
use crate::theme::{CARD_CORNER_RADIUS, SPACING_SM, context_palette};
use crate::widgets::card;

#[derive(Clone, Debug)]
struct ItemDraft {
    quantity: String,
    price: String,
    quantity_error: Option<String>,
    price_error: Option<String>,
}

impl ItemDraft {
    fn new(item: &ShopItem) -> Self {
        let quantity = item.quantity.to_string();
        let price = item.price.to_string();
        let quantity_error = parse_item_quantity(&quantity)
            .err()
            .map(|error| error.to_string());
        let price_error = parse_item_price(item, &price)
            .err()
            .map(|error| error.to_string());
        Self {
            quantity,
            price,
            quantity_error,
            price_error,
        }
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct DraftKey {
    shop_id: String,
    item_index: usize,
}

#[derive(Clone, Debug)]
enum EditorAction {
    NewShop,
    SelectShop(String),
    RenameShop {
        shop_id: String,
        name: String,
    },
    DuplicateShop,
    AskDeleteShop(String),
    ConfirmDeleteShop(String),
    CancelDeleteShop,
    AddItem,
    SetItemName {
        shop_id: String,
        item_index: usize,
        name: String,
    },
    SetItemQuantity {
        shop_id: String,
        item_index: usize,
        quantity: String,
    },
    SetItemPrice {
        shop_id: String,
        item_index: usize,
        price: String,
    },
    SetItemEffect {
        shop_id: String,
        item_index: usize,
        effect: String,
    },
    DeleteItem {
        shop_id: String,
        item_index: usize,
    },
    ChoosePicture {
        shop_id: String,
        item_index: usize,
    },
    RemovePicture {
        shop_id: String,
        item_index: usize,
    },
    ImportBook,
    ExportSelected,
    ExportAll,
}

/// Egui editor bound to the same [`ShopWorkspace`] as [`crate::pages::ShopsPage`].
pub struct ShopEditorPage {
    workspace: SharedShopWorkspace,
    image_cache: ImageTextureCache,
    drafts: HashMap<DraftKey, ItemDraft>,
    pending_delete: Option<String>,
    error: Option<String>,
    notice: Option<String>,
}

impl Default for ShopEditorPage {
    fn default() -> Self {
        Self::new()
    }
}

impl ShopEditorPage {
    pub fn new() -> Self {
        Self::with_workspace(ShopWorkspace::new_shared())
    }

    pub fn with_workspace(workspace: SharedShopWorkspace) -> Self {
        Self {
            workspace,
            image_cache: ImageTextureCache::new(),
            drafts: HashMap::new(),
            pending_delete: None,
            error: None,
            notice: None,
        }
    }

    pub fn with_shared_workspace(workspace: SharedShopWorkspace) -> Self {
        Self::with_workspace(workspace)
    }

    /// Clone the shared handle for persistence or Item Wiki integration.
    pub fn workspace(&self) -> SharedShopWorkspace {
        Rc::clone(&self.workspace)
    }

    pub fn shop_workspace(&self) -> SharedShopWorkspace {
        self.workspace()
    }

    pub fn with_book<R>(&self, read: impl FnOnce(&ShopBook) -> R) -> R {
        read(self.workspace.borrow().book())
    }

    pub fn is_dirty(&self) -> bool {
        self.workspace.borrow().is_dirty()
    }

    pub fn clear_image_cache(&mut self) {
        self.image_cache.clear();
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let (shops, selected, picture_root) = {
            let mut workspace = self.workspace.borrow_mut();
            workspace.ensure_selection();
            (
                workspace.book().shops.clone(),
                workspace.selected_shop().cloned(),
                workspace.picture_root().map(|path| path.to_path_buf()),
            )
        };
        if self
            .pending_delete
            .as_ref()
            .is_some_and(|pending| !shops.iter().any(|shop| shop.id == *pending))
        {
            self.pending_delete = None;
        }

        let mut actions = Vec::new();
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Edit shops").heading().strong());
            if ui.button("+ New shop").clicked() {
                actions.push(EditorAction::NewShop);
            }
            if ui.button("Import shops…").clicked() {
                actions.push(EditorAction::ImportBook);
            }
            if ui
                .add_enabled(!shops.is_empty(), egui::Button::new("Export all…"))
                .clicked()
            {
                actions.push(EditorAction::ExportAll);
            }
        });
        ui.add_space(SPACING_SM);
        self.show_messages(ui);

        if shops.is_empty() {
            card(ui, |ui| {
                ui.label(egui::RichText::new("No shops yet").strong());
                ui.add_space(SPACING_SM);
                ui.label(
                    "Create a shop to keep stock, prices, effects, and optional pictures. \
                     Portable import accepts exported shops, native shop books, one shop, or item arrays.",
                );
                ui.add_space(SPACING_SM);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("+ Create a shop").clicked() {
                        actions.push(EditorAction::NewShop);
                    }
                    if ui.button("Import shops…").clicked() {
                        actions.push(EditorAction::ImportBook);
                    }
                });
            });
            self.apply_actions(actions);
            return;
        }

        let mut selection = None;
        ui.horizontal_wrapped(|ui| {
            for shop in &shops {
                let active = selected
                    .as_ref()
                    .is_some_and(|selected| selected.id == shop.id);
                let label = format!("{} · {} item(s)", shop.display_name(), shop.items.len());
                if ui.selectable_label(active, label).clicked() {
                    selection = Some(shop.id.clone());
                }
            }
        });
        if let Some(shop_id) = selection {
            actions.push(EditorAction::SelectShop(shop_id));
        }
        ui.add_space(SPACING_SM);
        ui.separator();
        ui.add_space(SPACING_SM);

        if let Some(shop) = selected {
            self.show_shop_editor(ui, &shop, picture_root.as_deref(), &mut actions);
        }
        self.apply_actions(actions);
    }

    fn show_messages(&mut self, ui: &mut egui::Ui) {
        let colors = context_palette(ui.ctx());
        if let Some(error) = self.error.clone() {
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(format!("Error: {error}"))
                            .color(colors.error)
                            .strong(),
                    );
                    if ui.small_button("Dismiss").clicked() {
                        self.error = None;
                    }
                });
            });
            ui.add_space(SPACING_SM);
        }
        if let Some(notice) = self.notice.clone() {
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(notice).color(colors.success));
                    if ui.small_button("Dismiss").clicked() {
                        self.notice = None;
                    }
                });
            });
            ui.add_space(SPACING_SM);
        }
    }

    fn show_shop_editor(
        &mut self,
        ui: &mut egui::Ui,
        shop: &Shop,
        picture_root: Option<&Path>,
        actions: &mut Vec<EditorAction>,
    ) {
        let totals = totals_for_shop(shop);
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Shop name");
                let mut name = shop.name.clone();
                let response = ui.add(
                    egui::TextEdit::singleline(&mut name)
                        .hint_text("Name of the shop")
                        .desired_width(280.0),
                );
                if response.changed() {
                    actions.push(EditorAction::RenameShop {
                        shop_id: shop.id.clone(),
                        name,
                    });
                }
                if ui.button("Export shop…").clicked() {
                    actions.push(EditorAction::ExportSelected);
                }
                if ui.button("Duplicate").clicked() {
                    actions.push(EditorAction::DuplicateShop);
                }
                if ui.button("Delete").clicked() {
                    actions.push(EditorAction::AskDeleteShop(shop.id.clone()));
                }
            });
            ui.add_space(SPACING_SM);
            ui.label(egui::RichText::new(totals.summary()).weak());
        });
        ui.add_space(SPACING_SM);

        if self.pending_delete.as_deref() == Some(shop.id.as_str()) {
            let colors = context_palette(ui.ctx());
            card(ui, |ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "Delete “{}” and its {} item(s)? This cannot be undone.",
                        shop.display_name(),
                        shop.items.len()
                    ))
                    .color(colors.error)
                    .strong(),
                );
                ui.add_space(SPACING_SM);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Delete permanently").clicked() {
                        actions.push(EditorAction::ConfirmDeleteShop(shop.id.clone()));
                    }
                    if ui.button("Cancel").clicked() {
                        actions.push(EditorAction::CancelDeleteShop);
                    }
                });
            });
            ui.add_space(SPACING_SM);
        }

        ui.horizontal_wrapped(|ui| {
            if ui.button("+ Add item").clicked() {
                actions.push(EditorAction::AddItem);
            }
            ui.label("Name is required; quantity must be a nonnegative integer and price a nonnegative decimal.");
        });
        ui.add_space(SPACING_SM);

        if shop.items.is_empty() {
            card(ui, |ui| {
                ui.label("This shop has no items yet. Use + Add item to create the first one.");
            });
            return;
        }

        // Split the fields so rendering a draft never holds a RefCell borrow or
        // borrows the whole page while the image cache is being used.
        let drafts = &mut self.drafts;
        let image_cache = &mut self.image_cache;
        for (item_index, item) in shop.items.iter().enumerate() {
            let key = DraftKey {
                shop_id: shop.id.clone(),
                item_index,
            };
            let draft = drafts.entry(key).or_insert_with(|| ItemDraft::new(item));
            render_item_row(
                ui,
                &shop.id,
                item_index,
                item,
                draft,
                image_cache,
                picture_root,
                actions,
            );
        }
    }

    fn apply_actions(&mut self, actions: Vec<EditorAction>) {
        for action in actions {
            self.apply_action(action);
        }
    }

    fn apply_action(&mut self, action: EditorAction) {
        match action {
            EditorAction::NewShop => {
                self.workspace.borrow_mut().new_shop();
                self.error = None;
                self.notice = Some("Shop created. Give it a name and add items.".to_owned());
            }
            EditorAction::SelectShop(shop_id) => {
                self.workspace.borrow_mut().select_shop(&shop_id);
                self.pending_delete = None;
            }
            EditorAction::RenameShop { shop_id, name } => {
                let result = self.workspace.borrow_mut().rename_shop(&shop_id, name);
                self.record_result(result, None);
            }
            EditorAction::DuplicateShop => {
                let result = self
                    .workspace
                    .borrow_mut()
                    .duplicate_selected_shop()
                    .map(|_| ());
                self.record_result(result, Some("Shop duplicated.".to_owned()));
            }
            EditorAction::AskDeleteShop(shop_id) => {
                self.pending_delete = Some(shop_id);
            }
            EditorAction::ConfirmDeleteShop(shop_id) => {
                let result = self
                    .workspace
                    .borrow_mut()
                    .delete_shop(&shop_id)
                    .map(|_| ());
                self.pending_delete = None;
                self.clear_drafts_for_shop(&shop_id);
                self.record_result(result, Some("Shop deleted.".to_owned()));
            }
            EditorAction::CancelDeleteShop => {
                self.pending_delete = None;
            }
            EditorAction::AddItem => {
                let result = self
                    .workspace
                    .borrow_mut()
                    .add_empty_item_to_selected()
                    .map(|_| ());
                self.record_result(
                    result,
                    Some("Item added. Enter its required name and values.".to_owned()),
                );
            }
            EditorAction::SetItemName {
                shop_id,
                item_index,
                name,
            } => {
                let result = self
                    .workspace
                    .borrow_mut()
                    .set_item_name(&shop_id, item_index, name);
                self.record_result(result, None);
            }
            EditorAction::SetItemQuantity {
                shop_id,
                item_index,
                quantity,
            } => {
                let result = self
                    .workspace
                    .borrow_mut()
                    .set_item_quantity_text(&shop_id, item_index, &quantity);
                self.record_result(result, None);
            }
            EditorAction::SetItemPrice {
                shop_id,
                item_index,
                price,
            } => {
                let result = self
                    .workspace
                    .borrow_mut()
                    .set_item_price_text(&shop_id, item_index, &price);
                self.record_result(result, None);
            }
            EditorAction::SetItemEffect {
                shop_id,
                item_index,
                effect,
            } => {
                let result = self
                    .workspace
                    .borrow_mut()
                    .set_item_effect(&shop_id, item_index, effect);
                self.record_result(result, None);
            }
            EditorAction::DeleteItem {
                shop_id,
                item_index,
            } => {
                let result = self
                    .workspace
                    .borrow_mut()
                    .delete_item(&shop_id, item_index)
                    .map(|_| ());
                self.clear_drafts_for_shop(&shop_id);
                self.record_result(result, Some("Item deleted.".to_owned()));
            }
            EditorAction::ChoosePicture {
                shop_id,
                item_index,
            } => self.choose_picture(&shop_id, item_index),
            EditorAction::RemovePicture {
                shop_id,
                item_index,
            } => {
                let result = self
                    .workspace
                    .borrow_mut()
                    .remove_item_picture(&shop_id, item_index);
                self.image_cache.clear();
                self.record_result(result, Some("Picture removed.".to_owned()));
            }
            EditorAction::ImportBook => self.import_book(),
            EditorAction::ExportSelected => self.export_book(ShopExportScope::Selected),
            EditorAction::ExportAll => self.export_book(ShopExportScope::All),
        }
    }

    fn record_result(&mut self, result: ShopResult<()>, success: Option<String>) {
        match result {
            Ok(()) => {
                self.error = None;
                if let Some(success) = success {
                    self.notice = Some(success);
                }
            }
            Err(error) => {
                self.notice = None;
                self.error = Some(error.to_string());
            }
        }
    }

    fn clear_drafts_for_shop(&mut self, shop_id: &str) {
        self.drafts.retain(|key, _| key.shop_id != shop_id);
    }

    fn choose_picture(&mut self, shop_id: &str, item_index: usize) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Choose the item's picture")
            .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
            .pick_file()
        else {
            return;
        };
        let result = self.import_picture(shop_id, item_index, &path);
        self.image_cache.clear();
        self.record_result(result, Some("Picture attached.".to_owned()));
    }

    fn import_picture(&mut self, shop_id: &str, item_index: usize, path: &Path) -> ShopResult<()> {
        self.workspace
            .borrow_mut()
            .set_item_picture_from_file(shop_id, item_index, path)
            .map(|_| ())
    }

    fn import_book(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Import shops (.json)")
            .add_filter("JSON", &["json"])
            .pick_file()
        else {
            return;
        };
        let fallback_name = path
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "Imported shop".to_owned());
        let base_directory = path.parent().map(Path::to_path_buf);
        let result = std::fs::read_to_string(&path)
            .map_err(|error| ShopError::new(format!("Could not read the shops file: {error}")))
            .and_then(|json| {
                self.workspace.borrow_mut().import_json_in_folder(
                    &json,
                    &fallback_name,
                    base_directory.as_deref(),
                )
            });
        match result {
            Ok(report) => {
                self.notice = Some(format!(
                    "Imported {} shop(s) and {} item(s) with fresh IDs and store-owned pictures.",
                    report.shop_count, report.item_count
                ));
                self.error = (!report.warnings.is_empty())
                    .then(|| format!("Import warnings:\n{}", report.warnings.join("\n")));
            }
            Err(error) => self.record_result(Err(error), None),
        }
    }

    fn export_book(&mut self, scope: ShopExportScope) {
        let (result, suggested_name) = {
            let workspace = self.workspace.borrow();
            let suggested_name = match scope {
                ShopExportScope::Selected => workspace
                    .selected_shop()
                    .map(|shop| safe_file_name(&shop.display_name())),
                ShopExportScope::All => Some("shops".to_owned()),
            }
            .unwrap_or_else(|| "shop".to_owned());
            (workspace.export_json(scope), suggested_name)
        };
        let json = match result {
            Ok(json) => json,
            Err(error) => {
                self.record_result(Err(error), None);
                return;
            }
        };
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export portable shops JSON")
            .set_file_name(format!("{suggested_name}.json"))
            .add_filter("JSON", &["json"])
            .save_file()
        else {
            return;
        };
        let result = std::fs::write(&path, json)
            .map_err(|error| ShopError::new(format!("Could not write the shops file: {error}")));
        self.record_result(
            result,
            Some(format!(
                "Exported Version 2 shops JSON with embedded pictures to {}.",
                path.display()
            )),
        );
    }
}

fn sync_draft_with_item(item: &ShopItem, draft: &mut ItemDraft) {
    // A valid draft normally equals the model after the previous frame's
    // action.  If another workspace user changed the model, follow that authoritative
    // value instead of displaying stale text.  Invalid drafts are preserved so
    // their inline validation message does not disappear while the user types.
    if let Ok(quantity) = parse_item_quantity(&draft.quantity)
        && quantity != item.quantity
    {
        draft.quantity = item.quantity.to_string();
        draft.quantity_error = None;
    }
    if let Ok(candidate) = parse_item_price(item, &draft.price)
        && candidate.price != item.price
    {
        draft.price = item.price.to_string();
        draft.price_error = None;
    }
}

#[allow(clippy::too_many_arguments)]
fn render_item_row(
    ui: &mut egui::Ui,
    shop_id: &str,
    item_index: usize,
    item: &ShopItem,
    draft: &mut ItemDraft,
    image_cache: &mut ImageTextureCache,
    picture_root: Option<&Path>,
    actions: &mut Vec<EditorAction>,
) {
    sync_draft_with_item(item, draft);
    let colors = context_palette(ui.ctx());
    let mut edited = item.clone();
    let frame = egui::Frame::NONE
        .fill(colors.surface)
        .stroke(egui::Stroke::new(1.0, colors.border))
        .corner_radius(egui::CornerRadius::same(CARD_CORNER_RADIUS))
        .inner_margin(egui::Margin::same(10))
        .outer_margin(egui::Margin::symmetric(0, 4));
    frame.show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.vertical(|ui| {
                match load_shop_image(image_cache, ui.ctx(), picture_root, item.picture.as_deref())
                {
                    Ok(Some(texture)) => {
                        ui.add(
                            egui::Image::from_texture(&texture)
                                .max_size(egui::vec2(64.0, 64.0))
                                .alt_text(item_display_name(item)),
                        );
                    }
                    Ok(None) => {
                        ui.label(egui::RichText::new("🖼").size(28.0).weak());
                    }
                    Err(error) => {
                        ui.label(
                            egui::RichText::new(format!("Picture error: {error}"))
                                .small()
                                .color(colors.error),
                        );
                    }
                }
                if ui.small_button("Choose picture…").clicked() {
                    actions.push(EditorAction::ChoosePicture {
                        shop_id: shop_id.to_owned(),
                        item_index,
                    });
                }
                if item.picture.is_some() && ui.small_button("Remove picture").clicked() {
                    actions.push(EditorAction::RemovePicture {
                        shop_id: shop_id.to_owned(),
                        item_index,
                    });
                }
            });

            ui.vertical(|ui| {
                ui.label("Name (required)");
                let response = ui.add(
                    egui::TextEdit::singleline(&mut edited.name)
                        .hint_text("Item name")
                        .desired_width(220.0),
                );
                if response.changed() {
                    actions.push(EditorAction::SetItemName {
                        shop_id: shop_id.to_owned(),
                        item_index,
                        name: edited.name.clone(),
                    });
                }
                if edited.name.trim().is_empty() {
                    ui.label(
                        egui::RichText::new("A name is required.")
                            .small()
                            .color(colors.error),
                    );
                }
                if edited.quantity == 0 {
                    ui.label(egui::RichText::new("Sold out").small().color(colors.error));
                }
            });

            ui.vertical(|ui| {
                ui.label("Quantity");
                let response = ui.add(
                    egui::TextEdit::singleline(&mut draft.quantity)
                        .hint_text("0")
                        .desired_width(100.0),
                );
                if response.changed() {
                    match parse_item_quantity(&draft.quantity) {
                        Ok(_) => {
                            draft.quantity_error = None;
                            actions.push(EditorAction::SetItemQuantity {
                                shop_id: shop_id.to_owned(),
                                item_index,
                                quantity: draft.quantity.clone(),
                            });
                        }
                        Err(error) => draft.quantity_error = Some(error.to_string()),
                    }
                }
                if let Some(error) = &draft.quantity_error {
                    ui.label(egui::RichText::new(error).small().color(colors.error));
                } else if edited.quantity < 0 {
                    ui.label(
                        egui::RichText::new("Quantity must be a nonnegative integer.")
                            .small()
                            .color(colors.error),
                    );
                }
            });

            ui.vertical(|ui| {
                ui.label("Price");
                let response = ui.add(
                    egui::TextEdit::singleline(&mut draft.price)
                        .hint_text("0.00")
                        .desired_width(130.0),
                );
                if response.changed() {
                    match parse_item_price(item, &draft.price) {
                        Ok(_) => {
                            draft.price_error = None;
                            actions.push(EditorAction::SetItemPrice {
                                shop_id: shop_id.to_owned(),
                                item_index,
                                price: draft.price.clone(),
                            });
                        }
                        Err(error) => draft.price_error = Some(error.to_string()),
                    }
                }
                if let Some(error) = &draft.price_error {
                    ui.label(egui::RichText::new(error).small().color(colors.error));
                } else if edited.price.is_sign_negative() && !edited.price.is_zero() {
                    ui.label(
                        egui::RichText::new("Price must be a nonnegative decimal.")
                            .small()
                            .color(colors.error),
                    );
                }
                ui.label(egui::RichText::new(format_item_price(item)).small().weak());
            });

            if ui
                .small_button("✕")
                .on_hover_text("Remove this item")
                .clicked()
            {
                actions.push(EditorAction::DeleteItem {
                    shop_id: shop_id.to_owned(),
                    item_index,
                });
            }
        });

        ui.add_space(SPACING_SM);
        let effect_width = ui.available_width().max(200.0);
        let response = ui.add(
            egui::TextEdit::multiline(&mut edited.effect)
                .hint_text("Effect (optional): what the item does")
                .desired_width(effect_width)
                .desired_rows(2),
        );
        if response.changed() {
            actions.push(EditorAction::SetItemEffect {
                shop_id: shop_id.to_owned(),
                item_index,
                effect: edited.effect.clone(),
            });
        }
    });
}

fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|character| {
            if character.is_control() || "<>:\"/\\|?*".contains(character) {
                '_'
            } else {
                character
            }
        })
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        "shop".to_owned()
    } else {
        cleaned.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_drafts_show_errors_without_changing_the_model() {
        let item = ShopItem {
            name: "Potion".to_owned(),
            quantity: 1,
            ..ShopItem::default()
        };
        let mut draft = ItemDraft::new(&item);
        draft.quantity = "1.5".to_owned();
        assert!(parse_item_quantity(&draft.quantity).is_err());
        draft.quantity = "-2".to_owned();
        assert!(parse_item_quantity(&draft.quantity).is_err());
        draft.price = "-1.00".to_owned();
        assert!(parse_item_price(&item, &draft.price).is_err());
        draft.price = "12.50".to_owned();
        assert!(parse_item_price(&item, &draft.price).is_ok());
        assert_eq!(item.quantity, 1);
    }

    #[test]
    fn valid_drafts_follow_shared_model_changes() {
        let mut item = ShopItem {
            name: "Potion".to_owned(),
            quantity: 1,
            ..ShopItem::default()
        };
        item = parse_item_price(&item, "1.00").expect("initial price");
        let mut draft = ItemDraft::new(&item);
        draft.quantity = "2".to_owned();
        draft.price = "2.50".to_owned();
        item.quantity = 7;
        item = parse_item_price(&item, "9.00").expect("shared price");
        sync_draft_with_item(&item, &mut draft);
        assert_eq!(draft.quantity, "7");
        assert_eq!(draft.price, "9.00");

        draft.quantity = "not an integer".to_owned();
        draft.price = "not a price".to_owned();
        sync_draft_with_item(&item, &mut draft);
        assert_eq!(draft.quantity, "not an integer");
        assert_eq!(draft.price, "not a price");
    }

    #[test]
    fn file_names_are_safe_and_nonempty() {
        assert_eq!(safe_file_name("  "), "shop");
        assert_eq!(safe_file_name("a/b:c"), "a_b_c");
    }
}
