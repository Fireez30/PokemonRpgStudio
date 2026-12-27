//! Shared shop state and the read-only shop catalogue.
//!
//! The two shop pages deliberately share one [`ShopWorkspace`]. The workspace
//! contains the core `ShopBook`, not a second UI-only copy, so a mutation made
//! in the editor is immediately visible in the viewer (and vice versa for
//! selection). An initialized workspace also holds the core `ShopStore`: native
//! save/load remains in `AppServices`, while this type owns portable picture
//! and Version 2 exchange operations.

use std::cell::RefCell;
use std::error::Error;
use std::fmt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use eframe::egui;
use pokemon_rpg_studio_core::models::{Shop, ShopBook, ShopItem};
use pokemon_rpg_studio_core::storage::{ShopStore, StorageError};

use crate::services::{DEFAULT_DECODE_WIDTH, ImageTextureCache, decode_image};
use crate::theme::{CARD_CORNER_RADIUS, SPACING_SM, context_palette};
use crate::widgets::card;

/// The currency used by the original shop views.
pub const SHOP_CURRENCY: &str = "₽";

/// An error produced by a shop mutation or a local JSON operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShopError {
    message: String,
}

impl ShopError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for ShopError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for ShopError {}

impl From<std::io::Error> for ShopError {
    fn from(error: std::io::Error) -> Self {
        Self::new(error.to_string())
    }
}

impl From<serde_json::Error> for ShopError {
    fn from(error: serde_json::Error) -> Self {
        Self::new(error.to_string())
    }
}

impl From<StorageError> for ShopError {
    fn from(error: StorageError) -> Self {
        Self::new(error.to_string())
    }
}

pub type ShopResult<T> = Result<T, ShopError>;

/// The handle passed to both shop pages by the application shell.
pub type SharedShopWorkspace = Rc<RefCell<ShopWorkspace>>;
/// Backwards-friendly plural alias for callers that name the feature "Shops".
pub type SharedShopsWorkspace = SharedShopWorkspace;
/// Plural alias for the workspace value itself.
pub type ShopsWorkspace = ShopWorkspace;

/// Item, unit, and stock-value totals for one shop.
///
/// `stock_value` is kept as a decimal string rather than an `f64`.  This avoids
/// losing cents (or introducing binary floating point rounding) and also keeps
/// this app crate independent of the core crate's decimal dependency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShopTotals {
    pub item_count: usize,
    pub unit_count: i64,
    pub stock_value: String,
}

impl ShopTotals {
    pub fn items(&self) -> usize {
        self.item_count
    }

    pub fn units(&self) -> i64 {
        self.unit_count
    }

    /// The stock value formatted for display, without a currency suffix.
    pub fn stock_value_text(&self) -> String {
        format_price(&self.stock_value)
    }

    pub fn summary(&self) -> String {
        format!(
            "{} item(s) · {} in stock · stock value {} {}",
            self.item_count,
            self.unit_count,
            self.stock_value_text(),
            SHOP_CURRENCY
        )
    }
}

/// Calculate totals using the core model's decimal arithmetic.
///
/// Decimal operations saturate on the extremely unlikely event of overflow;
/// ordinary shop values are exact and never pass through a float.
pub fn totals_for_shop(shop: &Shop) -> ShopTotals {
    let mut unit_count = 0_i64;
    // Taking the zero from the model lets this crate use Decimal without
    // adding a direct rust_decimal dependency to the app manifest.
    let mut stock_value = ShopItem::default().price;
    for item in &shop.items {
        unit_count = unit_count.saturating_add(i64::from(item.quantity));
        let line_value = item.price.saturating_mul(item.quantity.into());
        stock_value = stock_value.saturating_add(line_value);
    }
    ShopTotals {
        item_count: shop.items.len(),
        unit_count,
        stock_value: stock_value.to_string(),
    }
}

/// Format a decimal-like value for people without converting it to `f64`.
/// Integer digits are grouped and insignificant fractional zeroes are removed.
pub fn format_price(value: impl ToString) -> String {
    let raw = value.to_string();
    let raw = raw.trim();
    if raw.is_empty() {
        return "0".to_owned();
    }
    // Decimal's Display implementation is fixed-point.  Leave any unusual
    // exponent notation from another caller untouched rather than corrupting it.
    if raw.contains('e') || raw.contains('E') {
        return raw.to_owned();
    }
    let (sign, unsigned) = raw
        .strip_prefix('-')
        .map_or(("", raw), |unsigned| ("-", unsigned));
    let (integer, fraction) = unsigned
        .split_once('.')
        .map_or((unsigned, ""), |(integer, fraction)| (integer, fraction));
    let integer = if integer.is_empty() { "0" } else { integer };
    let mut grouped = String::with_capacity(integer.len() + integer.len() / 3);
    for (index, character) in integer.chars().enumerate() {
        if index > 0 && (integer.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(character);
    }
    let fraction = fraction.trim_end_matches('0');
    if fraction.is_empty() {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped}.{fraction}")
    }
}

pub fn format_item_price(item: &ShopItem) -> String {
    format!("{} {}", format_price(item.price), SHOP_CURRENCY)
}

pub fn item_display_name(item: &ShopItem) -> String {
    if item.name.trim().is_empty() {
        "Unnamed item".to_owned()
    } else {
        item.name.trim().to_owned()
    }
}

pub fn item_stock_text(item: &ShopItem) -> String {
    if item.quantity == 0 {
        "Sold out".to_owned()
    } else {
        format!("{} in stock", item.quantity)
    }
}

/// Return all validation messages for an item in its current, possibly
/// in-progress, state.  A blank name is allowed while typing but is never
/// valid for export or for the checked mutation APIs.
pub fn item_validation_errors(item: &ShopItem) -> Vec<&'static str> {
    let mut errors = Vec::new();
    if item.name.trim().is_empty() {
        errors.push("A name is required.");
    }
    if item.quantity < 0 {
        errors.push("Quantity must be a nonnegative integer.");
    }
    if item.price.is_sign_negative() && !item.price.is_zero() {
        errors.push("Price must be a nonnegative decimal.");
    }
    errors
}

pub fn validate_item(item: &ShopItem) -> ShopResult<()> {
    let errors = item_validation_errors(item);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(ShopError::new(errors.join(" ")))
    }
}

/// Validation messages with shop and item context, suitable for inline import
/// and export errors.
pub fn book_validation_errors(book: &ShopBook) -> Vec<String> {
    let mut errors = Vec::new();
    for shop in &book.shops {
        for (index, item) in shop.items.iter().enumerate() {
            for error in item_validation_errors(item) {
                errors.push(format!(
                    "{} item {}: {}",
                    shop.display_name(),
                    index + 1,
                    error
                ));
            }
        }
    }
    errors
}

/// Parse and validate the integer quantity accepted by the editor.
pub fn parse_item_quantity(text: &str) -> ShopResult<i32> {
    let value = text.trim().parse::<i32>().map_err(|_| {
        ShopError::new("Quantity must be a nonnegative integer (for example, 0 or 12).")
    })?;
    if value < 0 {
        return Err(ShopError::new(
            "Quantity must be a nonnegative integer (for example, 0 or 12).",
        ));
    }
    Ok(value)
}

/// Parse a decimal price into a copy of `item`.
///
/// Returning the copy keeps the actual decimal type in the core model while
/// giving the UI a convenient, testable validation boundary.
pub fn parse_item_price(item: &ShopItem, text: &str) -> ShopResult<ShopItem> {
    let mut candidate = item.clone();
    match text.trim().parse() {
        Ok(parsed) => candidate.price = parsed,
        Err(_) => {
            return Err(ShopError::new(
                "Price must be a nonnegative decimal (for example, 0 or 12.50).",
            ));
        }
    }
    if candidate.price.is_sign_negative() && !candidate.price.is_zero() {
        return Err(ShopError::new(
            "Price must be a nonnegative decimal (for example, 0 or 12.50).",
        ));
    }
    Ok(candidate)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShopExportScope {
    Selected,
    All,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShopImportReport {
    pub shop_count: usize,
    pub item_count: usize,
    pub warnings: Vec<String>,
}

/// All mutable shop state shared by the viewer and editor.
///
/// Selection is stored by shop ID rather than by a vector index.  Item APIs use
/// an index because the stable core `ShopItem` model intentionally has no ID.
#[derive(Clone, Debug)]
pub struct ShopWorkspace {
    book: ShopBook,
    selection: Option<String>,
    dirty: bool,
    edit_requested: bool,
    store: Option<ShopStore>,
    picture_root: Option<PathBuf>,
}

impl Default for ShopWorkspace {
    fn default() -> Self {
        Self {
            book: ShopBook::default().normalized(),
            selection: None,
            dirty: false,
            edit_requested: false,
            store: None,
            picture_root: None,
        }
    }
}

impl ShopWorkspace {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_book(book: ShopBook) -> Self {
        let mut workspace = Self {
            book: book.normalized(),
            ..Self::default()
        };
        workspace.ensure_selection();
        workspace
    }

    pub fn new_shared() -> SharedShopWorkspace {
        Rc::new(RefCell::new(Self::new()))
    }

    pub fn with_book_shared(book: ShopBook) -> SharedShopWorkspace {
        Rc::new(RefCell::new(Self::with_book(book)))
    }

    /// Construct a clean workspace backed by an explicit store. Tests and
    /// portable hosts can therefore use a tempdir without any global paths.
    pub fn with_shop_store(book: ShopBook, store: ShopStore) -> Self {
        let mut workspace = Self::with_book(book);
        workspace.set_shop_store(store);
        workspace
    }

    pub fn with_shop_store_shared(book: ShopBook, store: ShopStore) -> SharedShopWorkspace {
        Rc::new(RefCell::new(Self::with_shop_store(book, store)))
    }

    /// Configure portable picture and exchange operations without changing the
    /// book, selection, or dirty flag. The image root is always store-owned.
    pub fn set_shop_store(&mut self, store: ShopStore) {
        self.picture_root = Some(store.images_directory());
        self.store = Some(store);
    }

    pub fn shop_store(&self) -> Option<&ShopStore> {
        self.store.as_ref()
    }

    /// Restore a loaded/saved snapshot while retaining selection by stable shop
    /// ID. Editor drafts live in the page and are deliberately not cleared.
    pub fn restore_book(&mut self, book: ShopBook) {
        let previous_selection = self.selected_shop_id().map(str::to_owned);
        let book = book.normalized();
        if self.book != book {
            self.book = book;
            self.selection = previous_selection;
        }
        self.ensure_selection();
        self.dirty = false;
    }

    /// Read the complete core book for persistence or Item Wiki integration.
    pub fn book(&self) -> &ShopBook {
        &self.book
    }

    /// Alias making the integration boundary explicit at call sites.
    pub fn shop_book(&self) -> &ShopBook {
        self.book()
    }

    /// Mutate the core book directly.  The workspace is marked dirty up front;
    /// call `ensure_selection` after structural changes made through this raw
    /// escape hatch.  Prefer the checked mutation methods when possible.
    pub fn book_mut(&mut self) -> &mut ShopBook {
        self.dirty = true;
        &mut self.book
    }

    pub fn shop_book_mut(&mut self) -> &mut ShopBook {
        self.book_mut()
    }

    pub fn replace_book(&mut self, book: ShopBook) {
        let previous_selection = self.selected_shop_id().map(str::to_owned);
        self.book = book.normalized();
        self.selection = previous_selection;
        self.ensure_selection();
        self.dirty = true;
    }

    pub fn set_book(&mut self, book: ShopBook) {
        self.replace_book(book);
    }

    pub fn shops(&self) -> &[Shop] {
        &self.book.shops
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn dirty(&self) -> bool {
        self.is_dirty()
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// Mark the book clean only after a persistence provider successfully saves it.
    pub fn mark_clean(&mut self) {
        self.dirty = false;
    }

    /// Take the pending-change flag for a persistence provider.
    pub fn take_dirty(&mut self) -> bool {
        let dirty = self.dirty;
        self.dirty = false;
        dirty
    }

    /// Repair selection after callers use `book_mut` for structural edits.
    pub fn ensure_selection(&mut self) {
        let next = self
            .selection
            .as_deref()
            .and_then(|id| self.book.shops.iter().find(|shop| shop.id == id))
            .or_else(|| self.book.shops.first())
            .map(|shop| shop.id.clone());
        self.selection = next;
    }

    pub fn selected_shop(&self) -> Option<&Shop> {
        self.selection
            .as_deref()
            .and_then(|id| self.book.shops.iter().find(|shop| shop.id == id))
            .or_else(|| self.book.shops.first())
    }

    pub fn selected_shop_mut(&mut self) -> Option<&mut Shop> {
        let id = self.selected_shop_id().map(str::to_owned)?;
        let shop = self.book.shops.iter_mut().find(|shop| shop.id == id)?;
        self.dirty = true;
        Some(shop)
    }

    pub fn selected_shop_id(&self) -> Option<&str> {
        self.selected_shop().map(|shop| shop.id.as_str())
    }

    pub fn selected_index(&self) -> Option<usize> {
        let id = self.selected_shop_id()?;
        self.book.shops.iter().position(|shop| shop.id == id)
    }

    pub fn shop(&self, shop_id: &str) -> Option<&Shop> {
        self.book.shops.iter().find(|shop| shop.id == shop_id)
    }

    pub fn select_shop(&mut self, shop_id: &str) -> bool {
        if self.shop(shop_id).is_some() {
            self.selection = Some(shop_id.to_owned());
            true
        } else {
            false
        }
    }

    pub fn select_shop_index(&mut self, index: usize) -> bool {
        let Some(shop) = self.book.shops.get(index) else {
            return false;
        };
        self.selection = Some(shop.id.clone());
        true
    }

    pub fn selected_totals(&self) -> Option<ShopTotals> {
        self.selected_shop().map(totals_for_shop)
    }

    pub fn totals_for(&self, shop_id: &str) -> Option<ShopTotals> {
        self.shop(shop_id).map(totals_for_shop)
    }

    /// Create and select a shop with the same useful default as the reference UI.
    pub fn new_shop(&mut self) -> usize {
        self.create_shop("New shop")
    }

    pub fn create_shop(&mut self, name: impl Into<String>) -> usize {
        self.add_shop(Shop {
            name: name.into(),
            ..Shop::default()
        })
    }

    /// Add a shop, repairing an empty or colliding ID before inserting it.
    pub fn add_shop(&mut self, mut shop: Shop) -> usize {
        if shop.id.trim().is_empty()
            || self
                .book
                .shops
                .iter()
                .any(|existing| existing.id == shop.id)
        {
            shop.id = new_shop_id();
        }
        self.book.shops.push(shop);
        let index = self.book.shops.len() - 1;
        self.selection = Some(self.book.shops[index].id.clone());
        self.dirty = true;
        index
    }

    pub fn rename_shop(&mut self, shop_id: &str, name: impl Into<String>) -> ShopResult<()> {
        let name = name.into();
        let index = self.shop_index(shop_id)?;
        if self.book.shops[index].name != name {
            self.book.shops[index].name = name;
            self.dirty = true;
        }
        Ok(())
    }

    pub fn rename_selected_shop(&mut self, name: impl Into<String>) -> ShopResult<()> {
        let id = self
            .selected_shop_id()
            .map(str::to_owned)
            .ok_or_else(|| ShopError::new("Select a shop before renaming it."))?;
        self.rename_shop(&id, name)
    }

    /// Duplicate a shop and all of its items, assigning a fresh shop ID.
    /// Picture references are cloned; copying picture files belongs to ShopStore.
    pub fn duplicate_shop(&mut self, shop_id: &str) -> ShopResult<usize> {
        let source = self
            .shop(shop_id)
            .cloned()
            .ok_or_else(|| ShopError::new(format!("Shop '{shop_id}' no longer exists.")))?;
        let copy = Shop {
            id: new_shop_id(),
            name: format!("{} (copy)", source.display_name()),
            items: source.items,
        };
        Ok(self.add_shop(copy))
    }

    pub fn duplicate_selected_shop(&mut self) -> ShopResult<usize> {
        let id = self
            .selected_shop_id()
            .map(str::to_owned)
            .ok_or_else(|| ShopError::new("Select a shop before duplicating it."))?;
        self.duplicate_shop(&id)
    }

    pub fn delete_shop(&mut self, shop_id: &str) -> ShopResult<Shop> {
        let index = self.shop_index(shop_id)?;
        let was_selected = self.selected_shop_id() == Some(shop_id);
        let removed = self.book.shops.remove(index);
        if was_selected {
            self.selection = self
                .book
                .shops
                .get(index.min(self.book.shops.len().saturating_sub(1)))
                .or_else(|| self.book.shops.last())
                .map(|shop| shop.id.clone());
        } else {
            self.ensure_selection();
        }
        self.dirty = true;
        Ok(removed)
    }

    pub fn remove_shop(&mut self, shop_id: &str) -> ShopResult<Shop> {
        self.delete_shop(shop_id)
    }

    pub fn delete_selected_shop(&mut self) -> ShopResult<Shop> {
        let id = self
            .selected_shop_id()
            .map(str::to_owned)
            .ok_or_else(|| ShopError::new("Select a shop before deleting it."))?;
        self.delete_shop(&id)
    }

    /// Add a fully valid item.  Use `add_empty_item` for the reference UI's
    /// in-progress blank row; blank rows are rejected by export validation.
    pub fn add_item(&mut self, shop_id: &str, item: ShopItem) -> ShopResult<usize> {
        validate_item(&item)?;
        self.insert_item(shop_id, item)
    }

    pub fn add_item_to_selected(&mut self, item: ShopItem) -> ShopResult<usize> {
        let id = self
            .selected_shop_id()
            .map(str::to_owned)
            .ok_or_else(|| ShopError::new("Select a shop before adding an item."))?;
        self.add_item(&id, item)
    }

    /// Add an in-progress item with quantity one and no name/price/picture.
    pub fn add_empty_item(&mut self, shop_id: &str) -> ShopResult<usize> {
        self.insert_item(
            shop_id,
            ShopItem {
                quantity: 1,
                ..ShopItem::default()
            },
        )
    }

    pub fn add_empty_item_to_selected(&mut self) -> ShopResult<usize> {
        let id = self
            .selected_shop_id()
            .map(str::to_owned)
            .ok_or_else(|| ShopError::new("Select a shop before adding an item."))?;
        self.add_empty_item(&id)
    }

    pub fn create_item(
        &mut self,
        shop_id: &str,
        name: impl Into<String>,
        quantity: i32,
        price_text: &str,
    ) -> ShopResult<usize> {
        let item = ShopItem {
            name: name.into(),
            quantity,
            ..ShopItem::default()
        };
        let item = parse_item_price(&item, price_text)?;
        self.add_item(shop_id, item)
    }

    fn insert_item(&mut self, shop_id: &str, item: ShopItem) -> ShopResult<usize> {
        let index = self.shop_index(shop_id)?;
        self.book.shops[index].items.push(item);
        self.dirty = true;
        Ok(self.book.shops[index].items.len() - 1)
    }

    /// Replace an item after validating all required fields.
    pub fn update_item(
        &mut self,
        shop_id: &str,
        item_index: usize,
        item: ShopItem,
    ) -> ShopResult<()> {
        validate_item(&item)?;
        let shop_index = self.shop_index(shop_id)?;
        let Some(current) = self.book.shops[shop_index].items.get_mut(item_index) else {
            return Err(item_not_found(item_index));
        };
        if *current != item {
            *current = item;
            self.dirty = true;
        }
        Ok(())
    }

    /// Change a name while it is being edited.  Validation is intentionally
    /// separate so clearing the field can show an inline required-name error.
    pub fn set_item_name(
        &mut self,
        shop_id: &str,
        item_index: usize,
        name: impl Into<String>,
    ) -> ShopResult<()> {
        let name = name.into();
        let item = self.item_mut(shop_id, item_index)?;
        if item.name != name {
            item.name = name;
            self.dirty = true;
        }
        Ok(())
    }

    pub fn set_item_quantity(
        &mut self,
        shop_id: &str,
        item_index: usize,
        quantity: i32,
    ) -> ShopResult<()> {
        if quantity < 0 {
            return Err(ShopError::new(
                "Quantity must be a nonnegative integer (for example, 0 or 12).",
            ));
        }
        let item = self.item_mut(shop_id, item_index)?;
        if item.quantity != quantity {
            item.quantity = quantity;
            self.dirty = true;
        }
        Ok(())
    }

    pub fn set_item_quantity_text(
        &mut self,
        shop_id: &str,
        item_index: usize,
        quantity: &str,
    ) -> ShopResult<()> {
        let quantity = parse_item_quantity(quantity)?;
        self.set_item_quantity(shop_id, item_index, quantity)
    }

    pub fn set_item_price_text(
        &mut self,
        shop_id: &str,
        item_index: usize,
        price: &str,
    ) -> ShopResult<()> {
        let candidate = {
            let shop = self.shop(shop_id).ok_or_else(|| shop_not_found(shop_id))?;
            let item = shop
                .items
                .get(item_index)
                .ok_or_else(|| item_not_found(item_index))?;
            parse_item_price(item, price)?
        };
        let item = self.item_mut(shop_id, item_index)?;
        if item.price != candidate.price {
            item.price = candidate.price;
            self.dirty = true;
        }
        Ok(())
    }

    pub fn set_item_effect(
        &mut self,
        shop_id: &str,
        item_index: usize,
        effect: impl Into<String>,
    ) -> ShopResult<()> {
        let effect = effect.into();
        let item = self.item_mut(shop_id, item_index)?;
        if item.effect != effect {
            item.effect = effect;
            self.dirty = true;
        }
        Ok(())
    }

    /// Set a ShopStore-compatible plain picture file name. Absolute paths,
    /// traversal, and separators are rejected rather than persisted as
    /// machine-local references. A data URI is imported through `ShopStore`'s
    /// public exchange protocol and replaced with its generated file name.
    pub fn set_item_picture(
        &mut self,
        shop_id: &str,
        item_index: usize,
        picture: Option<String>,
    ) -> ShopResult<()> {
        let picture = picture.and_then(|picture| {
            let trimmed = picture.trim().to_owned();
            (!trimmed.is_empty()).then_some(trimmed)
        });
        if let Some(data_uri) = picture.as_deref().filter(|picture| is_data_uri(picture)) {
            return self
                .import_item_picture_data_uri(shop_id, item_index, data_uri)
                .map(|_| ());
        }
        if picture
            .as_deref()
            .is_some_and(|picture| portable_picture_name(picture).is_none())
        {
            return Err(ShopError::new(
                "Picture must be a plain file name inside the ShopStore images directory.",
            ));
        }
        let item = self.item_mut(shop_id, item_index)?;
        if item.picture != picture {
            item.picture = picture;
            self.dirty = true;
        }
        Ok(())
    }

    /// Decode and validate a picked image, copy it through `ShopStore`, and
    /// store only the generated portable name. The source path is never kept.
    pub fn set_item_picture_from_file(
        &mut self,
        shop_id: &str,
        item_index: usize,
        source: &Path,
    ) -> ShopResult<String> {
        self.ensure_item(shop_id, item_index)?;
        decode_image(source, DEFAULT_DECODE_WIDTH)
            .map_err(|error| ShopError::new(format!("This image can't be read: {error}")))?;
        let store = self.require_shop_store()?;
        let name = store
            .import_image(source)
            .map_err(|error| ShopError::new(format!("Could not add the picture: {error}")))?;
        if let Err(error) = self.set_item_picture(shop_id, item_index, Some(name.clone())) {
            if let Some(path) = store.image_path(&name) {
                let _ = std::fs::remove_file(path);
            }
            return Err(error);
        }
        Ok(name)
    }

    pub fn import_item_picture(
        &mut self,
        shop_id: &str,
        item_index: usize,
        source: &Path,
    ) -> ShopResult<String> {
        self.set_item_picture_from_file(shop_id, item_index, source)
    }

    /// Import an embedded picture using the same core Version 2 import protocol
    /// as file exchange. No app-local base64 or image-file naming is involved.
    pub fn import_item_picture_data_uri(
        &mut self,
        shop_id: &str,
        item_index: usize,
        data_uri: &str,
    ) -> ShopResult<String> {
        self.ensure_item(shop_id, item_index)?;
        let store = self.require_shop_store()?;
        let json = serde_json::json!([{
            "Name": "Embedded picture",
            "Quantity": 1,
            "Price": 0,
            "Picture": data_uri,
        }])
        .to_string();
        let mut warnings = Vec::new();
        let imported = store
            .import(&json, "Embedded picture", None, &mut warnings)
            .map_err(|error| ShopError::new(format!("Could not import the picture: {error}")))?;
        let name = imported
            .first()
            .and_then(|shop| shop.items.first())
            .and_then(|item| item.picture.clone())
            .ok_or_else(|| {
                ShopError::new(if warnings.is_empty() {
                    "Could not import the embedded picture.".to_owned()
                } else {
                    format!(
                        "Could not import the embedded picture: {}",
                        warnings.join(" ")
                    )
                })
            })?;
        if let Err(error) = self.set_item_picture(shop_id, item_index, Some(name.clone())) {
            if let Some(path) = store.image_path(&name) {
                let _ = std::fs::remove_file(path);
            }
            return Err(error);
        }
        Ok(name)
    }

    pub fn remove_item_picture(&mut self, shop_id: &str, item_index: usize) -> ShopResult<()> {
        self.set_item_picture(shop_id, item_index, None)
    }

    pub fn delete_item(&mut self, shop_id: &str, item_index: usize) -> ShopResult<ShopItem> {
        let shop_index = self.shop_index(shop_id)?;
        if item_index >= self.book.shops[shop_index].items.len() {
            return Err(item_not_found(item_index));
        }
        let removed = self.book.shops[shop_index].items.remove(item_index);
        self.dirty = true;
        Ok(removed)
    }

    pub fn remove_item(&mut self, shop_id: &str, item_index: usize) -> ShopResult<ShopItem> {
        self.delete_item(shop_id, item_index)
    }

    /// Export selected/all shops through the core `pokemon-rpg-studio/shops`
    /// Version 2 protocol, including embedded data-URI pictures. Native
    /// `ShopBook` save/load is intentionally separate and lives in AppServices.
    pub fn export_json(&self, scope: ShopExportScope) -> ShopResult<String> {
        if scope == ShopExportScope::All && self.book.shops.is_empty() {
            return Err(ShopError::new("There are no shops to export."));
        }
        let shops = match scope {
            ShopExportScope::All => self.book.shops.clone(),
            ShopExportScope::Selected => vec![
                self.selected_shop()
                    .cloned()
                    .ok_or_else(|| ShopError::new("Select a shop before exporting it."))?,
            ],
        };
        let candidate = ShopBook {
            shops: shops.clone(),
            ..ShopBook::default()
        };
        let errors = book_validation_errors(&candidate);
        if !errors.is_empty() {
            return Err(ShopError::new(format!(
                "Every item must be valid before exporting. {}",
                errors.join(" ")
            )));
        }
        self.require_shop_store()?
            .export(&shops)
            .map_err(|error| ShopError::new(format!("Could not export shops: {error}")))
    }

    /// Backwards-compatible name; this now returns portable Version 2 exchange
    /// JSON, not a raw native ShopBook document.
    pub fn export_book_json(&self, scope: ShopExportScope) -> ShopResult<String> {
        self.export_json(scope)
    }

    pub fn export_selected_json(&self) -> ShopResult<String> {
        self.export_json(ShopExportScope::Selected)
    }

    pub fn export_all_json(&self) -> ShopResult<String> {
        self.export_json(ShopExportScope::All)
    }

    /// Import every root shape accepted by `ShopStore`, then append atomically.
    /// Core import assigns fresh IDs, copies confined/data-URI pictures, and
    /// returns mandatory-field/picture warnings. No book or selection mutation
    /// occurs when parsing or validation of the root fails.
    pub fn import_json_in_folder(
        &mut self,
        json: &str,
        fallback_name: &str,
        base_directory: Option<&Path>,
    ) -> ShopResult<ShopImportReport> {
        let store = self.require_shop_store()?;
        let mut warnings = Vec::new();
        let mut imported = store
            .import(json, fallback_name, base_directory, &mut warnings)
            .map_err(|error| ShopError::new(format!("Invalid shops file: {error}")))?;
        if imported.is_empty() {
            return Err(ShopError::new("This file holds no shop."));
        }

        // ShopStore already supplies fresh IDs. Retain the workspace's collision
        // guard for hand-built stores/models without weakening that protocol.
        let mut used_ids: std::collections::BTreeSet<String> =
            self.book.shops.iter().map(|shop| shop.id.clone()).collect();
        for shop in &mut imported {
            while shop.id.trim().is_empty() || used_ids.contains(&shop.id) {
                shop.id = new_shop_id();
            }
            used_ids.insert(shop.id.clone());
        }

        let shop_count = imported.len();
        let item_count = imported.iter().map(|shop| shop.items.len()).sum();
        let first_imported_id = imported.first().map(|shop| shop.id.clone());
        self.book.shops.extend(imported);
        self.selection = first_imported_id;
        self.dirty = true;
        Ok(ShopImportReport {
            shop_count,
            item_count,
            warnings,
        })
    }

    pub fn import_json(&mut self, json: &str) -> ShopResult<ShopImportReport> {
        self.import_json_in_folder(json, "Imported shop", None)
    }

    /// Backwards-compatible name using the portable ShopStore import protocol.
    /// Relative file pictures need `import_json_in_folder`; data URIs need no base.
    pub fn import_book_json(&mut self, json: &str) -> ShopResult<ShopImportReport> {
        self.import_json(json)
    }

    /// Configure a service-free preview root. Choosing a custom root opts out
    /// of store-backed exchange; initialized apps should use `set_shop_store`.
    /// This configuration never marks the book dirty.
    pub fn set_picture_root(&mut self, root: Option<PathBuf>) {
        self.store = None;
        self.picture_root = root;
    }

    pub fn clear_shop_store(&mut self) {
        self.store = None;
        self.picture_root = None;
    }

    pub fn picture_root(&self) -> Option<&Path> {
        self.picture_root.as_deref()
    }

    pub fn resolve_picture_path(&self, picture: Option<&str>) -> Option<PathBuf> {
        let picture = picture.map(str::trim);
        if let Some(store) = &self.store {
            store.image_path_opt(picture)
        } else {
            resolve_picture_path(self.picture_root(), picture)
        }
    }

    pub fn request_edit(&mut self) {
        self.edit_requested = true;
    }

    pub fn edit_requested(&self) -> bool {
        self.edit_requested
    }

    pub fn take_edit_request(&mut self) -> bool {
        std::mem::take(&mut self.edit_requested)
    }

    fn require_shop_store(&self) -> ShopResult<ShopStore> {
        self.store.clone().ok_or_else(|| {
            ShopError::new(
                "ShopStore is not configured. Initialize the app or attach an explicit store.",
            )
        })
    }

    fn ensure_item(&self, shop_id: &str, item_index: usize) -> ShopResult<()> {
        let shop_index = self.shop_index(shop_id)?;
        if self.book.shops[shop_index].items.get(item_index).is_none() {
            return Err(item_not_found(item_index));
        }
        Ok(())
    }

    fn shop_index(&self, shop_id: &str) -> ShopResult<usize> {
        self.book
            .shops
            .iter()
            .position(|shop| shop.id == shop_id)
            .ok_or_else(|| shop_not_found(shop_id))
    }

    fn item_mut(&mut self, shop_id: &str, item_index: usize) -> ShopResult<&mut ShopItem> {
        let shop_index = self.shop_index(shop_id)?;
        self.book.shops[shop_index]
            .items
            .get_mut(item_index)
            .ok_or_else(|| item_not_found(item_index))
    }
}

fn new_shop_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn shop_not_found(shop_id: &str) -> ShopError {
    ShopError::new(format!("Shop '{shop_id}' no longer exists."))
}

fn item_not_found(item_index: usize) -> ShopError {
    ShopError::new(format!("Item {} no longer exists.", item_index + 1))
}

fn is_data_uri(picture: &str) -> bool {
    picture
        .trim()
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:"))
}

/// Return only the plain, portable file names accepted by ShopStore.
fn portable_picture_name(picture: &str) -> Option<&str> {
    let picture = picture.trim();
    if picture.is_empty()
        || is_data_uri(picture)
        || picture.contains(['/', '\\', '\0'])
        || matches!(picture, "." | "..")
    {
        return None;
    }
    let path = Path::new(picture);
    let mut components = path.components();
    if !matches!(components.next(), Some(std::path::Component::Normal(_)))
        || components.next().is_some()
    {
        return None;
    }
    Some(picture)
}

/// Resolve a confined picture reference without doing any file copying.
pub fn resolve_picture_path(root: Option<&Path>, picture: Option<&str>) -> Option<PathBuf> {
    let picture = portable_picture_name(picture?)?;
    let path = PathBuf::from(picture);
    Some(root.map_or_else(|| path.clone(), |root| root.join(&path)))
}

/// Load a shop picture through the application's existing decoding/texture cache.
pub(crate) fn load_shop_image(
    cache: &mut ImageTextureCache,
    ctx: &egui::Context,
    root: Option<&Path>,
    picture: Option<&str>,
) -> Result<Option<egui::TextureHandle>, String> {
    // Data URIs are converted to generated store file names by workspace
    // import/setter APIs. An unimported URI simply has no filesystem texture.
    let Some(path) = resolve_picture_path(root, picture) else {
        return Ok(None);
    };
    cache
        .get(ctx, path, DEFAULT_DECODE_WIDTH)
        .map(Some)
        .map_err(|error| error.to_string())
}

/// Read-only catalogue page.  Its `new` constructor owns an independent
/// workspace for tests; the shell uses `with_workspace` to share one with the editor.
pub struct ShopsPage {
    workspace: SharedShopWorkspace,
    image_cache: ImageTextureCache,
}

impl Default for ShopsPage {
    fn default() -> Self {
        Self::new()
    }
}

impl ShopsPage {
    pub fn new() -> Self {
        Self::with_workspace(ShopWorkspace::new_shared())
    }

    pub fn with_workspace(workspace: SharedShopWorkspace) -> Self {
        Self {
            workspace,
            image_cache: ImageTextureCache::new(),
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

    pub fn take_edit_request(&self) -> bool {
        self.workspace.borrow_mut().take_edit_request()
    }

    pub fn request_edit(&self) {
        self.workspace.borrow_mut().request_edit();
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

        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Shop catalogue").heading().strong());
            if ui.button("✏ Edit shops").clicked() {
                self.request_edit();
            }
        });
        ui.add_space(SPACING_SM);

        if shops.is_empty() {
            card(ui, |ui| {
                ui.label(egui::RichText::new("No shops yet").strong());
                ui.add_space(SPACING_SM);
                ui.label("Create a shop or import portable shops JSON in the Edit tab.");
                ui.add_space(SPACING_SM);
                if ui.button("✏ Open the shop editor").clicked() {
                    self.request_edit();
                }
            });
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
            self.workspace.borrow_mut().select_shop(&shop_id);
        }
        ui.add_space(SPACING_SM);
        ui.separator();
        ui.add_space(SPACING_SM);

        let Some(shop) = selected else {
            ui.label("Select a shop to view its catalogue.");
            return;
        };
        let totals = totals_for_shop(&shop);
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(shop.display_name()).heading().strong());
            if ui.button("✏ Edit this shop").clicked() {
                self.request_edit();
            }
        });
        ui.label(egui::RichText::new(totals.summary()).weak());
        ui.add_space(SPACING_SM);

        if shop.items.is_empty() {
            card(ui, |ui| {
                ui.label("This shop has no items yet. Add items in the Edit tab.");
            });
            return;
        }

        ui.horizontal_wrapped(|ui| {
            for item in &shop.items {
                self.show_catalogue_card(ui, item, picture_root.as_deref());
            }
        });
    }

    fn show_catalogue_card(&mut self, ui: &mut egui::Ui, item: &ShopItem, root: Option<&Path>) {
        let colors = context_palette(ui.ctx());
        let sold_out = item.quantity == 0;
        let foreground = if sold_out { colors.muted } else { colors.text };
        let frame = egui::Frame::NONE
            .fill(if sold_out {
                colors.background
            } else {
                colors.surface
            })
            .stroke(egui::Stroke::new(1.0, colors.border))
            .corner_radius(egui::CornerRadius::same(CARD_CORNER_RADIUS))
            .inner_margin(egui::Margin::same(12))
            .outer_margin(egui::Margin::symmetric(0, 4));
        frame.show(ui, |ui| {
            ui.set_width(206.0);
            match load_shop_image(
                &mut self.image_cache,
                ui.ctx(),
                root,
                item.picture.as_deref(),
            ) {
                Ok(Some(texture)) => {
                    ui.add(
                        egui::Image::from_texture(&texture)
                            .max_size(egui::vec2(182.0, 120.0))
                            .alt_text(item_display_name(item)),
                    );
                }
                Ok(None) => {
                    ui.vertical_centered(|ui| {
                        ui.add_space(34.0);
                        ui.label(egui::RichText::new("🛍").size(40.0).weak());
                        ui.add_space(34.0);
                    });
                }
                Err(error) => {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!("Picture unavailable: {error}"))
                                .small()
                                .color(colors.error),
                        )
                        .wrap(),
                    );
                }
            }
            ui.add_space(SPACING_SM);
            ui.label(
                egui::RichText::new(item_display_name(item))
                    .strong()
                    .color(foreground),
            );
            if item.name.trim().is_empty() {
                ui.label(
                    egui::RichText::new("A name is required.")
                        .small()
                        .color(colors.error),
                );
            }
            if !item.effect.trim().is_empty() {
                ui.label(
                    egui::RichText::new(item.effect.trim())
                        .weak()
                        .color(foreground),
                );
            }
            ui.add_space(SPACING_SM);
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(format_item_price(item)).strong().color(
                    if sold_out {
                        colors.muted
                    } else {
                        colors.accent
                    },
                ));
                ui.label(
                    egui::RichText::new(item_stock_text(item))
                        .small()
                        .color(if sold_out { colors.error } else { colors.muted }),
                );
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;

    use super::*;
    use crate::pages::ShopEditorPage;

    fn item(name: &str, quantity: i32, price: &str) -> ShopItem {
        let item = ShopItem {
            name: name.to_owned(),
            quantity,
            ..ShopItem::default()
        };
        parse_item_price(&item, price).expect("valid test price")
    }

    #[test]
    fn viewer_and_editor_share_book_selection_and_dirty_flag() {
        let workspace = ShopWorkspace::new_shared();
        let viewer = ShopsPage::with_workspace(Rc::clone(&workspace));
        let editor = ShopEditorPage::with_workspace(Rc::clone(&workspace));
        assert!(Rc::ptr_eq(&viewer.workspace(), &editor.workspace()));

        let (first_id, second_id) = {
            let mut state = workspace.borrow_mut();
            let first = state.create_shop("First");
            let first_id = state.shops()[first].id.clone();
            let second = state.create_shop("Second");
            let second_id = state.shops()[second].id.clone();
            assert!(state.select_shop(&first_id));
            (first_id, second_id)
        };
        assert_eq!(viewer.with_book(|book| book.shops.len()), 2);
        assert_eq!(
            workspace.borrow().selected_shop_id(),
            Some(first_id.as_str())
        );
        assert!(workspace.borrow().is_dirty());

        workspace.borrow_mut().select_shop(&second_id);
        assert_eq!(
            viewer.workspace().borrow().selected_shop_id(),
            Some(second_id.as_str())
        );
        workspace.borrow_mut().mark_clean();
        assert!(!editor.is_dirty());
    }

    #[test]
    fn shop_and_item_mutations_preserve_selection_and_validate() {
        let mut workspace = ShopWorkspace::new();
        let first = workspace.create_shop("Mart");
        let first_id = workspace.shops()[first].id.clone();
        workspace
            .add_item(&first_id, item("Potion", 5, "300.25"))
            .expect("valid item");
        workspace
            .set_item_effect(&first_id, 0, "Heals 20 HP")
            .expect("effect");
        workspace
            .set_item_picture(&first_id, 0, Some("potion.png".to_owned()))
            .expect("picture");
        assert_eq!(workspace.selected_shop_id(), Some(first_id.as_str()));
        assert_eq!(workspace.shops()[0].items[0].effect, "Heals 20 HP");

        let duplicate = workspace.duplicate_selected_shop().expect("duplicate");
        let duplicate_id = workspace.shops()[duplicate].id.clone();
        assert_ne!(duplicate_id, first_id);
        assert_eq!(
            workspace.shops()[duplicate].items,
            workspace.shops()[first].items
        );
        assert_eq!(workspace.selected_shop_id(), Some(duplicate_id.as_str()));

        workspace
            .set_item_quantity(&duplicate_id, 0, 0)
            .expect("zero quantity");
        assert_eq!(
            item_stock_text(&workspace.shops()[duplicate].items[0]),
            "Sold out"
        );
        assert!(workspace.set_item_quantity(&duplicate_id, 0, -1).is_err());
        assert!(
            workspace
                .set_item_quantity_text(&duplicate_id, 0, "1.5")
                .is_err()
        );
        assert!(
            workspace
                .set_item_price_text(&duplicate_id, 0, "-0.01")
                .is_err()
        );
        assert!(
            workspace
                .set_item_price_text(&duplicate_id, 0, "not-a-price")
                .is_err()
        );
        workspace
            .set_item_price_text(&duplicate_id, 0, "0.00")
            .expect("zero price");

        workspace
            .delete_item(&duplicate_id, 0)
            .expect("delete item");
        assert!(workspace.shops()[duplicate].items.is_empty());
        workspace.delete_shop(&first_id).expect("delete first shop");
        assert_eq!(workspace.selected_shop_id(), Some(duplicate_id.as_str()));
        workspace
            .delete_selected_shop()
            .expect("delete remaining shop");
        assert!(workspace.shops().is_empty());
        assert_eq!(workspace.selected_shop_id(), None);
    }

    #[test]
    fn totals_are_decimal_and_include_items_units_and_stock_value() {
        let shop = Shop {
            name: "Mart".to_owned(),
            items: vec![item("A", 3, "0.10"), item("B", 2, "1.25")],
            ..Shop::default()
        };
        let totals = totals_for_shop(&shop);
        assert_eq!(totals.item_count, 2);
        assert_eq!(totals.unit_count, 5);
        assert_eq!(totals.stock_value_text(), "2.8");
        assert_eq!(format_price("1234.50"), "1,234.5");
        assert!(totals.summary().contains("5 in stock"));
    }

    #[test]
    fn portable_exchange_validates_items_and_imports_with_fresh_ids() {
        let temp = tempfile::tempdir().unwrap();
        let store = ShopStore::new(temp.path().join("shops"));
        let mut workspace = ShopWorkspace::with_shop_store(ShopBook::default(), store);
        let shop = workspace.create_shop("Mart");
        let shop_id = workspace.shops()[shop].id.clone();
        workspace.add_empty_item(&shop_id).expect("blank draft");
        assert!(!item_validation_errors(&workspace.shops()[0].items[0]).is_empty());
        assert!(workspace.export_all_json().is_err());

        workspace
            .set_item_name(&shop_id, 0, "Potion")
            .expect("name can be edited");
        workspace
            .set_item_price_text(&shop_id, 0, "12.50")
            .expect("price");
        let json = workspace.export_selected_json().expect("valid export");
        let root: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(root["Format"], "pokemon-rpg-studio/shops");
        assert_eq!(root["Version"], 2);
        assert!(root["Shops"].is_array());

        let original_id = workspace.shops()[0].id.clone();
        let report = workspace.import_book_json(&json).expect("import");
        assert_eq!(report.shop_count, 1);
        assert_eq!(report.item_count, 1);
        assert!(report.warnings.is_empty());
        assert_eq!(workspace.shops().len(), 2);
        assert_ne!(original_id, workspace.shops()[1].id);

        let before = workspace.book().clone();
        let selection = workspace.selected_shop_id().map(str::to_owned);
        let dirty = workspace.is_dirty();
        assert!(workspace.import_book_json("{\"foo\":1}").is_err());
        assert_eq!(workspace.book(), &before, "failed imports are atomic");
        assert_eq!(workspace.selected_shop_id(), selection.as_deref());
        assert_eq!(workspace.is_dirty(), dirty);

        assert!(ShopWorkspace::new().export_all_json().is_err());
        let empty = ShopWorkspace::with_shop_store(
            ShopBook::default(),
            ShopStore::new(temp.path().join("empty")),
        );
        assert!(empty.export_all_json().is_err());
    }

    #[test]
    fn data_uri_export_import_preserves_bytes_and_assigns_fresh_ids() {
        let temp = tempfile::tempdir().unwrap();
        let source_image = temp.path().join("source.png");
        image::RgbaImage::from_pixel(2, 3, image::Rgba([1, 2, 3, 255]))
            .save(&source_image)
            .unwrap();
        let expected_bytes = fs::read(&source_image).unwrap();
        let source_store = ShopStore::new(temp.path().join("source-shops"));
        let copied = source_store.import_image(&source_image).unwrap();
        let mut source = ShopWorkspace::with_shop_store(ShopBook::default(), source_store.clone());
        let shop_index = source.create_shop("Mart");
        let shop_id = source.shops()[shop_index].id.clone();
        source.add_item(&shop_id, item("Ball", 2, "200")).unwrap();
        source
            .set_item_picture(&shop_id, 0, Some(copied.clone()))
            .unwrap();
        let original_id = shop_id.clone();

        let exported = source.export_selected_json().unwrap();
        let root: serde_json::Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(root["Format"], "pokemon-rpg-studio/shops");
        assert_eq!(root["Version"], 2);
        let data_uri = root["Shops"][0]["Items"][0]["Picture"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(data_uri.starts_with("data:image/png;base64,"));
        assert_eq!(
            source.shops()[0].items[0].picture.as_deref(),
            Some(copied.as_str())
        );

        let target_store = ShopStore::new(temp.path().join("target-shops"));
        let mut target = ShopWorkspace::with_shop_store(ShopBook::default(), target_store.clone());
        let report = target.import_json(&exported).unwrap();
        assert_eq!(report.shop_count, 1);
        assert_eq!(report.item_count, 1);
        assert!(report.warnings.is_empty());
        assert_ne!(target.shops()[0].id, original_id);
        let imported_name = target.shops()[0].items[0]
            .picture
            .as_deref()
            .unwrap()
            .to_owned();
        assert_ne!(imported_name, copied);
        assert_eq!(
            portable_picture_name(&imported_name),
            Some(imported_name.as_str())
        );
        let imported_path = target
            .resolve_picture_path(Some(&imported_name))
            .expect("store picture path");
        assert_eq!(
            imported_path,
            target_store.images_directory().join(&imported_name)
        );
        assert_eq!(fs::read(imported_path).unwrap(), expected_bytes);

        // Direct embedded pictures use the same core import path and become a
        // generated file name rather than reaching the UI as an integration error.
        let direct_index = target.create_shop("Direct");
        let direct_id = target.shops()[direct_index].id.clone();
        target
            .add_item(&direct_id, item("Direct ball", 1, "200"))
            .unwrap();
        target
            .set_item_picture(&direct_id, 0, Some(data_uri.clone()))
            .unwrap();
        let direct_name = target.shops()[direct_index].items[0]
            .picture
            .clone()
            .unwrap();
        assert_eq!(
            portable_picture_name(&direct_name),
            Some(direct_name.as_str())
        );
        let direct_path = target.resolve_picture_path(Some(&direct_name)).unwrap();
        assert_eq!(fs::read(&direct_path).unwrap(), expected_bytes);
        let mut cache = ImageTextureCache::new();
        assert!(
            load_shop_image(
                &mut cache,
                &egui::Context::default(),
                target.picture_root(),
                Some(&direct_name),
            )
            .unwrap()
            .is_some()
        );
    }

    #[test]
    fn ui_import_accepts_every_core_root_shape() {
        let temp = tempfile::tempdir().unwrap();
        let cases = [
            (
                "item-array",
                r#"[{"Name":"Potion","Quantity":1,"Price":300}]"#,
                1,
                1,
                "Fallback",
            ),
            (
                "shop-array",
                r#"[{"Name":"A","Items":[]},{"Name":"B","Items":[]}]"#,
                2,
                0,
                "A",
            ),
            (
                "versioned-wrapper",
                r#"{"Format":"pokemon-rpg-studio/shops","Version":2,"Shops":[{"Id":"old","Name":"One","Items":[]},{"Id":"old","Name":"Two","Items":[]}]}"#,
                2,
                0,
                "One",
            ),
            (
                "native-book",
                r#"{"version":2,"shops":[{"id":"native","name":"Native","items":[]}]}"#,
                1,
                0,
                "Native",
            ),
            (
                "single-shop",
                r#"{"Name":"Single","Items":[{"Name":"Potion","Quantity":"2","Price":"12.5"}]}"#,
                1,
                1,
                "Single",
            ),
            ("empty-array", "[]", 1, 0, "Fallback"),
        ];
        let mut all_ids = BTreeSet::new();
        for (name, json, shop_count, item_count, first_name) in cases {
            let store = ShopStore::new(temp.path().join(name));
            let mut workspace = ShopWorkspace::with_shop_store(ShopBook::default(), store);
            let report = workspace
                .import_json_in_folder(json, "Fallback", None)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(report.shop_count, shop_count, "{name}");
            assert_eq!(report.item_count, item_count, "{name}");
            assert!(report.warnings.is_empty(), "{name}: {:?}", report.warnings);
            assert_eq!(workspace.shops()[0].name, first_name, "{name}");
            for shop in workspace.shops() {
                assert_ne!(shop.id, "old");
                assert_ne!(shop.id, "native");
                assert!(all_ids.insert(shop.id.clone()), "duplicate fresh ID");
            }
        }
    }

    #[test]
    fn import_warnings_relative_confinement_and_failures_follow_core_protocol() {
        let temp = tempfile::tempdir().unwrap();
        let store = ShopStore::new(temp.path().join("warnings"));
        let mut workspace = ShopWorkspace::with_shop_store(ShopBook::default(), store);
        let report = workspace
            .import_json(
                r#"{"Name":"Black market","Items":[
                    {"Name":"Free","Quantity":0,"Price":0},
                    {"Name":"No price","Quantity":1},
                    {"Quantity":1,"Price":10}
                ]}"#,
            )
            .unwrap();
        assert_eq!(report.shop_count, 1);
        assert_eq!(report.item_count, 1);
        assert_eq!(workspace.shops()[0].items[0].name, "Free");
        assert_eq!(report.warnings.len(), 2);
        assert!(report.warnings[0].contains("missing price"));
        assert!(report.warnings[1].contains("missing name"));

        let shared = temp.path().join("shared");
        fs::create_dir_all(shared.join("images")).unwrap();
        image::RgbaImage::from_pixel(1, 1, image::Rgba([4, 5, 6, 255]))
            .save(shared.join("images/ball.png"))
            .unwrap();
        let expected_bytes = fs::read(shared.join("images/ball.png")).unwrap();
        let secret = temp.path().join("secret.png");
        fs::write(&secret, [9, 8, 7]).unwrap();
        let json = serde_json::json!([
            {"Name":"Traversal","Quantity":1,"Price":1,"Picture":"../secret.png"},
            {"Name":"Absolute","Quantity":1,"Price":1,"Picture":secret.to_string_lossy()},
            {"Name":"Contained","Quantity":1,"Price":1,"Picture":"images/ball.png"}
        ])
        .to_string();
        let confined_store = ShopStore::new(temp.path().join("confined"));
        let mut confined =
            ShopWorkspace::with_shop_store(ShopBook::default(), confined_store.clone());
        let report = confined
            .import_json_in_folder(&json, "Fallback", Some(&shared))
            .unwrap();
        assert_eq!(report.item_count, 3);
        assert_eq!(report.warnings.len(), 2, "{:?}", report.warnings);
        assert!(
            report
                .warnings
                .iter()
                .all(|warning| warning.contains("picture not imported"))
        );
        let items = &confined.shops()[0].items;
        assert_eq!(items[0].picture, None);
        assert_eq!(items[1].picture, None);
        let contained = items[2].picture.as_deref().unwrap();
        assert_eq!(
            fs::read(confined_store.image_path(contained).unwrap()).unwrap(),
            expected_bytes
        );
        assert_eq!(
            fs::read_dir(confined_store.images_directory())
                .unwrap()
                .count(),
            1
        );
        assert_eq!(fs::read(&secret).unwrap(), [9, 8, 7]);

        let before = confined.book().clone();
        let selection = confined.selected_shop_id().map(str::to_owned);
        let dirty = confined.is_dirty();
        assert!(
            confined
                .import_json_in_folder("{ broken", "Fallback", Some(&shared))
                .is_err()
        );
        assert_eq!(confined.book(), &before);
        assert_eq!(confined.selected_shop_id(), selection.as_deref());
        assert_eq!(confined.is_dirty(), dirty);
    }

    #[test]
    fn picked_pictures_are_validated_copied_and_resolved_by_portable_name() {
        let temp = tempfile::tempdir().unwrap();
        let store = ShopStore::new(temp.path().join("shops"));
        let mut workspace = ShopWorkspace::with_shop_store(ShopBook::default(), store.clone());
        let shop_index = workspace.create_shop("Mart");
        let shop_id = workspace.shops()[shop_index].id.clone();
        workspace
            .add_item(&shop_id, item("Potion", 1, "300"))
            .unwrap();
        let source = temp.path().join("picked.PNG");
        image::RgbaImage::from_pixel(3, 2, image::Rgba([7, 8, 9, 255]))
            .save(&source)
            .unwrap();
        let expected_bytes = fs::read(&source).unwrap();

        let name = workspace
            .set_item_picture_from_file(&shop_id, 0, &source)
            .unwrap();
        assert_eq!(name.len(), 32 + ".png".len());
        assert!(name.ends_with(".png"));
        assert_eq!(portable_picture_name(&name), Some(name.as_str()));
        assert_eq!(
            workspace.shops()[0].items[0].picture.as_deref(),
            Some(name.as_str())
        );
        let stored = workspace.resolve_picture_path(Some(&name)).unwrap();
        assert_eq!(stored, store.images_directory().join(&name));
        assert_eq!(fs::read(&stored).unwrap(), expected_bytes);
        assert!(!workspace.book().to_json().unwrap().contains("picked.PNG"));
        fs::remove_file(&source).unwrap();
        assert!(
            stored.is_file(),
            "the store copy is independent of the source"
        );

        assert!(
            workspace
                .set_item_picture(&shop_id, 0, Some(stored.to_string_lossy().into_owned()))
                .is_err()
        );
        assert_eq!(
            workspace.shops()[0].items[0].picture.as_deref(),
            Some(name.as_str())
        );
        assert_eq!(
            resolve_picture_path(Some(&store.images_directory()), Some("../secret.png")),
            None
        );
        assert_eq!(
            resolve_picture_path(
                Some(&store.images_directory()),
                Some(&stored.to_string_lossy())
            ),
            None
        );

        let invalid = temp.path().join("invalid.png");
        fs::write(&invalid, b"not an image").unwrap();
        assert!(
            workspace
                .set_item_picture_from_file(&shop_id, 0, &invalid)
                .is_err()
        );
        assert_eq!(fs::read_dir(store.images_directory()).unwrap().count(), 1);
        assert_eq!(
            workspace.shops()[0].items[0].picture.as_deref(),
            Some(name.as_str())
        );
    }

    #[test]
    fn populated_viewer_and_editor_render_in_egui() {
        let workspace = ShopWorkspace::new_shared();
        let shop_id = {
            let mut state = workspace.borrow_mut();
            let index = state.create_shop("Pewter Mart");
            let shop_id = state.shops()[index].id.clone();
            state
                .add_item(&shop_id, item("Potion", 4, "300.00"))
                .expect("potion");
            state
                .add_item(&shop_id, item("Sold out ball", 0, "200.00"))
                .expect("ball");
            state.add_empty_item(&shop_id).expect("blank draft");
            shop_id
        };
        workspace
            .borrow_mut()
            .set_item_effect(&shop_id, 0, "Heals 20 HP")
            .expect("effect");
        let mut viewer = ShopsPage::with_workspace(Rc::clone(&workspace));
        let mut editor = ShopEditorPage::with_workspace(workspace);

        egui::__run_test_ui(|ui| {
            ui.set_max_width(1000.0);
            viewer.ui(ui);
        });
        egui::__run_test_ui(|ui| {
            ui.set_max_width(1000.0);
            editor.ui(ui);
        });
    }
}
