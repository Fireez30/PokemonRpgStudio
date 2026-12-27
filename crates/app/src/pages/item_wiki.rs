//! Local, core-backed item wiki.
//!
//! This page owns an [`ItemWikiBook`] snapshot and deliberately has no save
//! timer of its own. The Studio shell installs a clean book, scans the shared
//! shop workspace on activation, and calls [`ItemWikiPage::mark_clean`] only
//! after a successful ItemWikiStore write and wiki-image cleanup. Shop data,
//! picture locations, and the shared image resolver are injectable.

use std::borrow::Borrow;
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use egui::{Context, RichText, Sense, TextEdit, TextureHandle, Ui};
use pokemon_rpg_studio_core::data::ImageResolver;
use pokemon_rpg_studio_core::models::{ItemWikiBook, ShopBook, ShopItem, WikiItem};
use pokemon_rpg_studio_core::storage::ItemWikiStore;

use super::shops::SharedShopWorkspace;
use crate::services::file_dialogs::{FileDialogOptions, FileFilter, open_file};
use crate::services::{DEFAULT_DECODE_WIDTH, ImageTextureCache};
use crate::theme::{CARD_CORNER_RADIUS, SPACING_SM, context_palette};
use crate::widgets::card;

pub const UNSORTED_LABEL: &str = "Unsorted";
pub const ALL_ITEMS_LABEL: &str = "All items";
pub const UNNAMED_ITEM_LABEL: &str = "Unnamed item";
pub const SHOP_CURRENCY: &str = "₽";

/// A trusted picture lookup supplied by the application shell.
pub type ItemWikiImageResolver = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync + 'static>;

/// Conversion accepted by the explicit image-resolver adapter setters.
/// Closures and the core `ImageResolver` are supported; core adapters try an
/// exact flat file first. The primary setters use direct `Fn(&str)` bounds so
/// ordinary closure argument types can be inferred.
pub trait IntoItemWikiImageResolver {
    fn into_item_wiki_image_resolver(self) -> ItemWikiImageResolver;
}

impl<F> IntoItemWikiImageResolver for F
where
    F: Fn(&str) -> Option<PathBuf> + Send + Sync + 'static,
{
    fn into_item_wiki_image_resolver(self) -> ItemWikiImageResolver {
        Arc::new(self)
    }
}

impl IntoItemWikiImageResolver for ImageResolver {
    fn into_item_wiki_image_resolver(self) -> ItemWikiImageResolver {
        Arc::new(move |name| resolve_with_core_resolver(&self, name))
    }
}

impl IntoItemWikiImageResolver for &ImageResolver {
    fn into_item_wiki_image_resolver(self) -> ItemWikiImageResolver {
        // The core resolver is not Clone; retain an independent resolver over
        // the same directory, just as the other page integrations do.
        let resolver = ImageResolver::new(self.images_dir());
        Arc::new(move |name| resolve_with_core_resolver(&resolver, name))
    }
}

impl IntoItemWikiImageResolver for Arc<ImageResolver> {
    fn into_item_wiki_image_resolver(self) -> ItemWikiImageResolver {
        Arc::new(move |name| resolve_with_core_resolver(&self, name))
    }
}

/// Path configuration accepted by the picture-root setters. `None` clears a
/// root; owned and borrowed paths are accepted as a convenience.
pub trait IntoItemWikiPictureRoot {
    fn into_item_wiki_picture_root(self) -> Option<PathBuf>;
}
impl IntoItemWikiPictureRoot for Option<PathBuf> {
    fn into_item_wiki_picture_root(self) -> Option<PathBuf> {
        self
    }
}
impl IntoItemWikiPictureRoot for PathBuf {
    fn into_item_wiki_picture_root(self) -> Option<PathBuf> {
        Some(self)
    }
}
impl IntoItemWikiPictureRoot for &Path {
    fn into_item_wiki_picture_root(self) -> Option<PathBuf> {
        Some(self.to_path_buf())
    }
}
impl IntoItemWikiPictureRoot for &PathBuf {
    fn into_item_wiki_picture_root(self) -> Option<PathBuf> {
        Some(self.clone())
    }
}
impl IntoItemWikiPictureRoot for String {
    fn into_item_wiki_picture_root(self) -> Option<PathBuf> {
        Some(PathBuf::from(self))
    }
}
impl IntoItemWikiPictureRoot for &str {
    fn into_item_wiki_picture_root(self) -> Option<PathBuf> {
        Some(PathBuf::from(self))
    }
}
impl IntoItemWikiPictureRoot for () {
    fn into_item_wiki_picture_root(self) -> Option<PathBuf> {
        None
    }
}

/// The section shown in the item list. All and Unsorted are implicit.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum WikiSectionFilter {
    #[default]
    All,
    Unsorted,
    Section(String),
}
impl WikiSectionFilter {
    /// `None` = all, `Some("")` = Unsorted, non-empty = user section.
    pub fn section_name(&self) -> Option<&str> {
        match self {
            Self::All => None,
            Self::Unsorted => Some(""),
            Self::Section(name) => Some(name),
        }
    }
    pub fn label(&self) -> &str {
        match self {
            Self::All => ALL_ITEMS_LABEL,
            Self::Unsorted => UNSORTED_LABEL,
            Self::Section(name) => name,
        }
    }
    fn accepts_items(&self) -> bool {
        !matches!(self, Self::All)
    }
}

/// One shop row selling a wiki item; the complete ShopItem is retained.
#[derive(Clone, Debug)]
pub struct WikiShopSale {
    pub shop_id: String,
    pub shop_name: String,
    pub item: ShopItem,
}
impl WikiShopSale {
    pub fn price_text(&self) -> String {
        format_wiki_price(self.item.price)
    }
    pub fn stock_text(&self) -> String {
        stock_text(&self.item)
    }
    pub fn display_line(&self) -> String {
        format!(
            "{}: {} {} · {}",
            self.shop_name,
            self.price_text(),
            SHOP_CURRENCY,
            self.stock_text()
        )
    }
}

/// Result of an explicit shop scan. Picture failures are warnings; named items
/// are still added without a picture, matching the reference behavior.
#[derive(Clone, Debug, Default)]
pub struct ShopScanReport {
    pub added: Vec<WikiItem>,
    pub picture_warnings: Vec<String>,
}
impl ShopScanReport {
    pub fn added_count(&self) -> usize {
        self.added.len()
    }
    pub fn len(&self) -> usize {
        self.added.len()
    }
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
    }
}

#[derive(Clone, Debug)]
enum PendingDelete {
    Item(String),
    Section(String),
}
#[derive(Clone, Debug)]
enum WikiAction {
    SelectSection(WikiSectionFilter),
    SelectItem(String),
    CreateSection,
    RenameSection,
    DeleteSection,
    ShiftSection(i32),
    NewItem,
    DeleteItem(String),
    MoveItem(String, String),
    ScanShops,
    ChoosePicture(String),
    RemovePicture(String),
}
#[derive(Clone, Debug)]
struct ItemDragPayload(String);
#[derive(Clone, Default)]
struct PictureImportConfig {
    store: Option<ItemWikiStore>,
    root: Option<PathBuf>,
}

/// The complete local Item Wiki page.
pub struct ItemWikiPage {
    book: ItemWikiBook,
    shop_book: ShopBook,
    shop_workspace: Option<SharedShopWorkspace>,
    dirty: bool,
    section_filter: WikiSectionFilter,
    selected_item_id: Option<String>,
    search_text: String,
    new_section_name: String,
    rename_section_name: String,
    status_message: Option<String>,
    error_message: Option<String>,
    picture_root: Option<PathBuf>,
    shop_picture_root: Option<PathBuf>,
    store: Option<ItemWikiStore>,
    image_resolver: Option<ItemWikiImageResolver>,
    shop_image_resolver: Option<ItemWikiImageResolver>,
    image_cache: ImageTextureCache,
    pending_delete: Option<PendingDelete>,
}

impl Default for ItemWikiPage {
    fn default() -> Self {
        Self::new()
    }
}

impl ItemWikiPage {
    pub const UNSORTED_LABEL: &'static str = UNSORTED_LABEL;
    pub const ALL_ITEMS_LABEL: &'static str = ALL_ITEMS_LABEL;

    /// Create an empty, normalized, clean local wiki. No files are accessed.
    pub fn new() -> Self {
        Self {
            book: ItemWikiBook::default().normalized(),
            shop_book: ShopBook::default().normalized(),
            shop_workspace: None,
            dirty: false,
            section_filter: WikiSectionFilter::All,
            selected_item_id: None,
            search_text: String::new(),
            new_section_name: String::new(),
            rename_section_name: String::new(),
            status_message: None,
            error_message: None,
            picture_root: None,
            shop_picture_root: None,
            store: None,
            image_resolver: None,
            shop_image_resolver: None,
            image_cache: ImageTextureCache::new(),
            pending_delete: None,
        }
    }

    /// Construct around a freshly loaded book and mark it clean.
    pub fn with_book(book: ItemWikiBook) -> Self {
        let mut page = Self::new();
        page.set_book(book);
        page.mark_clean();
        page
    }

    pub fn book(&self) -> &ItemWikiBook {
        &self.book
    }

    /// Mutably access the model and conservatively mark the page dirty.
    pub fn book_mut(&mut self) -> &mut ItemWikiBook {
        self.dirty = true;
        &mut self.book
    }

    /// Replace and normalize the snapshot. Replacement is considered unsaved;
    /// use `set_book_clean` for a value just loaded successfully.
    pub fn set_book<B: Borrow<ItemWikiBook>>(&mut self, book: B) {
        let mut book = book.borrow().clone();
        book.normalize();
        self.book = book;
        self.dirty = true;
        self.section_filter = WikiSectionFilter::All;
        self.selected_item_id = None;
        self.pending_delete = None;
        self.rename_section_name.clear();
        self.image_cache.clear();
        self.reconcile_selection();
    }

    pub fn set_book_clean<B: Borrow<ItemWikiBook>>(&mut self, book: B) {
        self.set_book(book);
        self.mark_clean();
    }

    /// Install a successfully loaded/saved snapshot without throwing away the
    /// user's current section, item selection, search, or delete confirmation.
    /// This is used by the shell after a save; initial injection can use the
    /// simpler `set_book_clean` reset above.
    pub fn set_book_clean_preserving_view<B: Borrow<ItemWikiBook>>(&mut self, book: B) {
        let mut book = book.borrow().clone();
        book.normalize();
        if self.book == book {
            self.mark_clean();
            return;
        }

        let selected_item = self.selected_item_id.clone();
        let selected_filter = self.section_filter.clone();
        let pending_delete = self.pending_delete.clone();
        self.book = book;
        self.section_filter = match selected_filter {
            WikiSectionFilter::Section(name) => self
                .book
                .find_section(Some(&name))
                .map(|canonical| WikiSectionFilter::Section(canonical.to_owned()))
                .unwrap_or(WikiSectionFilter::All),
            other => other,
        };
        self.selected_item_id =
            selected_item.filter(|id| self.book.items.iter().any(|item| item.id == *id));
        self.pending_delete = match pending_delete {
            Some(PendingDelete::Item(id)) if self.book.items.iter().any(|item| item.id == id) => {
                Some(PendingDelete::Item(id))
            }
            Some(PendingDelete::Section(name)) if self.book.find_section(Some(&name)).is_some() => {
                Some(PendingDelete::Section(name))
            }
            _ => None,
        };
        self.image_cache.clear();
        self.dirty = false;
        self.reconcile_selection();
    }

    pub fn set_book_ref(&mut self, book: &ItemWikiBook) {
        self.set_book(book);
    }

    /// Repair ids, sections, and unknown item sections with core normalization.
    pub fn normalize_book(&mut self) {
        self.book.normalize();
        self.dirty = true;
        self.image_cache.clear();
        self.reconcile_selection();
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
    /// Mark clean only after the external persistence owner saves successfully.
    pub fn mark_clean(&mut self) {
        self.dirty = false;
    }
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }
    pub fn status_message(&self) -> Option<&str> {
        self.status_message.as_deref()
    }
    pub fn error_message(&self) -> Option<&str> {
        self.error_message.as_deref()
    }
    pub fn clear_messages(&mut self) {
        self.status_message = None;
        self.error_message = None;
    }

    /// Surface a persistence failure inline as well as through the shell's
    /// aggregated notifications. The dirty flag is intentionally untouched.
    pub fn report_error(&mut self, message: impl Into<String>) {
        self.status_message = None;
        self.error_message = Some(message.into());
    }

    pub fn report_status(&mut self, message: impl Into<String>) {
        self.error_message = None;
        self.status_message = Some(message.into());
    }

    // ---- Shop injection and sales ----

    /// Inject an owned or borrowed shop snapshot without marking the wiki dirty
    /// or writing files.
    pub fn set_shop_book<B: Borrow<ShopBook>>(&mut self, book: B) {
        self.shop_book = book.borrow().clone();
        self.shop_workspace = None;
    }
    pub fn set_shop_book_ref(&mut self, book: &ShopBook) {
        self.set_shop_book(book);
    }
    pub fn shop_book(&self) -> &ShopBook {
        &self.shop_book
    }
    /// Mutable shop snapshot access; shop persistence remains its owner's job.
    pub fn shop_book_mut(&mut self) -> &mut ShopBook {
        self.shop_workspace = None;
        &mut self.shop_book
    }
    pub fn clear_shop_book(&mut self) {
        self.set_shop_book(ShopBook::default().normalized());
    }

    /// Optional live shared-workspace integration. The snapshot refreshes at
    /// the start of `ui` and before scans; explicit `set_shop_book` also works.
    pub fn set_shop_workspace(&mut self, workspace: SharedShopWorkspace) {
        self.shop_workspace = Some(workspace);
        self.sync_shop_workspace();
    }
    pub fn set_shared_shop_workspace(&mut self, workspace: SharedShopWorkspace) {
        self.set_shop_workspace(workspace);
    }
    pub fn clear_shop_workspace(&mut self) {
        self.shop_workspace = None;
    }
    pub fn sync_shop_workspace(&mut self) {
        let Some(workspace) = &self.shop_workspace else {
            return;
        };
        // Do not panic if another page currently holds the RefCell borrow.
        if let Ok(workspace) = workspace.try_borrow() {
            self.shop_book = workspace.book().clone();
        }
    }

    /// All shop rows selling `name`, using trimmed case-insensitive keys.
    pub fn shops_selling(&self, name: &str) -> Vec<WikiShopSale> {
        let key = ItemWikiBook::key_of(Some(name));
        if key.is_empty() {
            return Vec::new();
        }
        let mut sales = Vec::new();
        for shop in &self.shop_book.shops {
            for item in &shop.items {
                if ItemWikiBook::key_of(Some(&item.name)) == key {
                    sales.push(WikiShopSale {
                        shop_id: shop.id.clone(),
                        shop_name: shop.display_name(),
                        item: item.clone(),
                    });
                }
            }
        }
        sales
    }
    pub fn sold_in_text(&self, name: &str) -> String {
        self.shops_selling(name)
            .iter()
            .map(WikiShopSale::display_line)
            .collect::<Vec<_>>()
            .join("\n")
    }

    // ---- Selection, filtering, and search ----

    pub fn section_filter(&self) -> &WikiSectionFilter {
        &self.section_filter
    }
    pub fn selected_section(&self) -> Option<&str> {
        self.section_filter.section_name()
    }

    /// Select All (`None`), Unsorted (`Some("")`), or a known user section.
    pub fn select_section(&mut self, section: Option<&str>) -> bool {
        let next = match section {
            None => WikiSectionFilter::All,
            Some(name) if name.trim().is_empty() => WikiSectionFilter::Unsorted,
            Some(name) => {
                let Some(canonical) = self.book.find_section(Some(name)).map(str::to_owned) else {
                    return false;
                };
                WikiSectionFilter::Section(canonical)
            }
        };
        self.section_filter = next;
        self.rename_section_name = self
            .selected_section()
            .filter(|name| !name.is_empty())
            .unwrap_or("")
            .to_owned();
        self.pending_delete = None;
        self.ensure_visible_selection();
        true
    }
    pub fn set_section_filter(&mut self, filter: WikiSectionFilter) -> bool {
        match &filter {
            WikiSectionFilter::Section(name) => self.select_section(Some(name)),
            WikiSectionFilter::Unsorted => self.select_section(Some("")),
            WikiSectionFilter::All => self.select_section(None),
        }
    }
    pub fn selected_item_id(&self) -> Option<&str> {
        self.selected_item_id
            .as_deref()
            .filter(|id| self.book.items.iter().any(|item| item.id == *id))
    }
    pub fn selected_item(&self) -> Option<&WikiItem> {
        let id = self.selected_item_id()?;
        self.book.items.iter().find(|item| item.id == id)
    }
    pub fn select_item(&mut self, id: &str) -> bool {
        if !self.book.items.iter().any(|item| item.id == id) {
            return false;
        }
        self.selected_item_id = Some(id.to_owned());
        self.pending_delete = None;
        true
    }
    pub fn set_selected_item(&mut self, id: Option<&str>) -> bool {
        match id {
            Some(id) => self.select_item(id),
            None => {
                self.selected_item_id = None;
                true
            }
        }
    }
    pub fn search(&self) -> &str {
        &self.search_text
    }
    pub fn set_search(&mut self, search: impl Into<String>) {
        self.search_text = search.into();
        self.ensure_visible_selection();
    }

    /// Visible items sorted by display name; unnamed/unknown entries remain.
    pub fn visible_items(&self) -> Vec<&WikiItem> {
        let search = self.search_text.trim().to_lowercase();
        let section_key = self
            .selected_section()
            .map(|section| ItemWikiBook::key_of(Some(section)));
        let mut items: Vec<&WikiItem> = self
            .book
            .items
            .iter()
            .filter(|item| {
                if let Some(section_key) = &section_key
                    && ItemWikiBook::key_of(Some(&item.section)) != *section_key
                {
                    return false;
                }
                search.is_empty()
                    || item.name.to_lowercase().contains(&search)
                    || item.effect.to_lowercase().contains(&search)
                    || item.description.to_lowercase().contains(&search)
            })
            .collect();
        items.sort_by(|left, right| {
            left.display_name()
                .to_lowercase()
                .cmp(&right.display_name().to_lowercase())
                .then_with(|| left.id.cmp(&right.id))
        });
        items
    }
    pub fn visible_item_count(&self) -> usize {
        self.visible_items().len()
    }
    pub fn section_item_count(&self, section: Option<&str>) -> usize {
        let Some(section) = section else {
            return self.book.items.len();
        };
        let key = ItemWikiBook::key_of(Some(section));
        self.book
            .items
            .iter()
            .filter(|item| ItemWikiBook::key_of(Some(&item.section)) == key)
            .count()
    }
    pub fn section_choices(&self) -> Vec<String> {
        std::iter::once(UNSORTED_LABEL.to_owned())
            .chain(self.book.sections.iter().cloned())
            .collect()
    }
    pub fn is_duplicate_item(&self, id: &str) -> bool {
        let Some(item) = self.book.items.iter().find(|item| item.id == id) else {
            return false;
        };
        self.is_duplicate_name(&item.name, Some(id))
    }
    fn is_duplicate_name(&self, name: &str, exclude_id: Option<&str>) -> bool {
        let key = ItemWikiBook::key_of(Some(name));
        if key.is_empty() {
            return false;
        }
        self.book
            .items
            .iter()
            .filter(|item| Some(item.id.as_str()) != exclude_id)
            .any(|item| ItemWikiBook::key_of(Some(&item.name)) == key)
    }
    fn reconcile_selection(&mut self) {
        if self
            .selected_item_id
            .as_deref()
            .is_some_and(|id| !self.book.items.iter().any(|item| item.id == id))
        {
            self.selected_item_id = None;
        }
        if self.selected_item_id.is_none() {
            self.selected_item_id = self.visible_items().first().map(|item| item.id.clone());
        }
    }
    fn ensure_visible_selection(&mut self) {
        let visible = self.visible_items();
        if self
            .selected_item_id
            .as_deref()
            .is_some_and(|id| visible.iter().any(|item| item.id == id))
        {
            return;
        }
        self.selected_item_id = visible.first().map(|item| item.id.clone());
    }

    // ---- Sections ----

    fn validate_section_name(&self, name: &str, current: Option<&str>) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("The section name cannot be empty.".to_owned());
        }
        if ItemWikiBook::key_of(Some(name)) == ItemWikiBook::key_of(Some(UNSORTED_LABEL)) {
            return Err(format!(
                "\"{UNSORTED_LABEL}\" is reserved for items without a section."
            ));
        }
        if let Some(other) = self.book.find_section(Some(name))
            && current.is_none_or(|current| {
                ItemWikiBook::key_of(Some(current)) != ItemWikiBook::key_of(Some(other))
            })
        {
            return Err(format!("There is already a section named \"{other}\"."));
        }
        Ok(name.to_owned())
    }

    /// Create, select, and return a trimmed section name.
    pub fn create_section(&mut self, name: &str) -> Result<String, String> {
        let name = self.validate_section_name(name, None)?;
        self.book.sections.push(name.clone());
        self.section_filter = WikiSectionFilter::Section(name.clone());
        self.rename_section_name = name.clone();
        self.selected_item_id = None;
        self.dirty = true;
        self.error_message = None;
        self.status_message = Some(format!("Section \"{name}\" created."));
        self.reconcile_selection();
        Ok(name)
    }
    pub fn add_section(&mut self, name: &str) -> Result<String, String> {
        self.create_section(name)
    }
    pub fn new_section(&mut self, name: &str) -> Result<String, String> {
        self.create_section(name)
    }

    pub fn rename_section_checked(&mut self, section: &str, new_name: &str) -> Result<(), String> {
        let old = self
            .book
            .find_section(Some(section))
            .map(str::to_owned)
            .ok_or_else(|| format!("Section \"{section}\" no longer exists."))?;
        let new_name = self.validate_section_name(new_name, Some(&old))?;
        if old == new_name {
            return Ok(());
        }
        if !self.book.rename_section(&old, &new_name) {
            return Err("The section could not be renamed.".to_owned());
        }
        if let WikiSectionFilter::Section(selected) = &mut self.section_filter
            && ItemWikiBook::key_of(Some(selected)) == ItemWikiBook::key_of(Some(&old))
        {
            *selected = new_name.clone();
        }
        self.rename_section_name = new_name.clone();
        self.dirty = true;
        self.error_message = None;
        self.status_message = Some(format!("Section renamed to \"{new_name}\"."));
        Ok(())
    }

    /// Rename a section and move its items; false for invalid/missing names.
    pub fn rename_section(&mut self, section: &str, new_name: &str) -> bool {
        match self.rename_section_checked(section, new_name) {
            Ok(()) => true,
            Err(error) => {
                self.error_message = Some(error);
                false
            }
        }
    }
    pub fn rename_selected_section(&mut self, new_name: &str) -> bool {
        let Some(section) = self
            .selected_section()
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
        else {
            self.error_message = Some("Select a user section before renaming it.".to_owned());
            return false;
        };
        self.rename_section(&section, new_name)
    }

    /// Delete a section without deleting items; they return to Unsorted.
    pub fn delete_section(&mut self, section: &str) -> bool {
        let Some(canonical) = self.book.find_section(Some(section)).map(str::to_owned) else {
            self.error_message = Some(format!("Section \"{section}\" no longer exists."));
            return false;
        };
        let count = self.section_item_count(Some(&canonical));
        self.book.remove_section(&canonical);
        if let WikiSectionFilter::Section(selected) = &self.section_filter
            && ItemWikiBook::key_of(Some(selected)) == ItemWikiBook::key_of(Some(&canonical))
        {
            self.section_filter = WikiSectionFilter::Unsorted;
        }
        self.rename_section_name.clear();
        self.pending_delete = None;
        self.dirty = true;
        self.error_message = None;
        self.status_message = Some(format!(
            "Section \"{canonical}\" deleted; {count} item(s) moved to {UNSORTED_LABEL}."
        ));
        self.ensure_visible_selection();
        true
    }
    pub fn remove_section(&mut self, section: &str) -> bool {
        self.delete_section(section)
    }
    pub fn delete_selected_section(&mut self) -> bool {
        let Some(section) = self
            .selected_section()
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
        else {
            self.error_message = Some("Select a user section before deleting it.".to_owned());
            return false;
        };
        self.delete_section(&section)
    }

    /// Shift a user section by `delta` positions in display order.
    pub fn move_section(&mut self, section: &str, delta: i32) -> bool {
        let Some(index) = self.book.sections.iter().position(|candidate| {
            ItemWikiBook::key_of(Some(candidate)) == ItemWikiBook::key_of(Some(section))
        }) else {
            return false;
        };
        let Some(target) = index.checked_add_signed(delta as isize) else {
            return false;
        };
        if target >= self.book.sections.len() {
            return false;
        }
        if target == index {
            return true;
        }
        self.book.sections.swap(index, target);
        self.dirty = true;
        self.error_message = None;
        self.status_message = Some("Section order updated.".to_owned());
        true
    }
    pub fn shift_section(&mut self, section: &str, delta: i32) -> bool {
        self.move_section(section, delta)
    }
    pub fn move_section_up(&mut self, section: &str) -> bool {
        self.move_section(section, -1)
    }
    pub fn move_section_down(&mut self, section: &str) -> bool {
        self.move_section(section, 1)
    }
    pub fn move_selected_section_up(&mut self) -> bool {
        let Some(section) = self
            .selected_section()
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
        else {
            return false;
        };
        self.move_section_up(&section)
    }
    pub fn move_selected_section_down(&mut self) -> bool {
        let Some(section) = self
            .selected_section()
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
        else {
            return false;
        };
        self.move_section_down(&section)
    }

    // ---- Items ----

    /// Add a blank item in the active section (or Unsorted for All/Unsorted).
    pub fn new_item(&mut self) -> String {
        let section = match &self.section_filter {
            WikiSectionFilter::Section(name) => name.clone(),
            _ => String::new(),
        };
        self.add_item(WikiItem {
            section,
            ..WikiItem::default()
        })
    }

    /// Create a named item in a known section. Blank names remain allowed.
    pub fn create_item(
        &mut self,
        name: impl Into<String>,
        section: &str,
    ) -> Result<String, String> {
        let section = self.canonical_existing_section(section)?;
        Ok(self.add_item(WikiItem {
            name: name.into(),
            section,
            ..WikiItem::default()
        }))
    }
    pub fn create_item_in_section(
        &mut self,
        name: impl Into<String>,
        section: &str,
    ) -> Result<String, String> {
        self.create_item(name, section)
    }

    /// Add a core item, repairing a missing/colliding id and preserving an
    /// unknown non-empty section by restoring it through normalization.
    pub fn add_item(&mut self, mut item: WikiItem) -> String {
        if item.id.trim().is_empty()
            || self
                .book
                .items
                .iter()
                .any(|existing| existing.id == item.id)
        {
            item.id = new_item_id();
        }
        let section = item.section.trim().to_owned();
        item.section = if section.is_empty() {
            String::new()
        } else {
            self.book
                .find_section(Some(&section))
                .map(str::to_owned)
                .unwrap_or(section)
        };
        self.book.items.push(item);
        self.book.normalize();
        let id = self
            .book
            .items
            .last()
            .expect("the item was just pushed")
            .id
            .clone();
        self.selected_item_id = Some(id.clone());
        self.dirty = true;
        self.error_message = None;
        self.status_message = Some("Item added to the local wiki.".to_owned());
        id
    }

    /// Replace an item while retaining its stable id. Unknown sections are
    /// restored by normalization rather than causing item loss.
    pub fn update_item(&mut self, id: &str, mut replacement: WikiItem) -> Result<(), String> {
        let Some(index) = self.book.items.iter().position(|item| item.id == id) else {
            return Err(format!("Item '{id}' no longer exists."));
        };
        replacement.id = self.book.items[index].id.clone();
        if self.book.items[index] == replacement {
            return Ok(());
        }
        self.book.items[index] = replacement;
        self.book.normalize();
        self.dirty = true;
        self.error_message = None;
        self.reconcile_selection();
        Ok(())
    }

    /// Delete an item by stable id. Picture-file cleanup belongs to the
    /// persistence owner (`ItemWikiStore::delete_unused_images`).
    pub fn delete_item(&mut self, id: &str) -> bool {
        let Some(index) = self.book.items.iter().position(|item| item.id == id) else {
            return false;
        };
        let removed = self.book.items.remove(index);
        if self.selected_item_id.as_deref() == Some(id) {
            self.selected_item_id = None;
        }
        self.pending_delete = None;
        self.dirty = true;
        self.error_message = None;
        self.status_message = Some(format!(
            "\"{}\" deleted from the local wiki.",
            removed.display_name()
        ));
        self.ensure_visible_selection();
        true
    }
    pub fn remove_item(&mut self, id: &str) -> bool {
        self.delete_item(id)
    }
    pub fn delete_selected_item(&mut self) -> bool {
        let Some(id) = self.selected_item_id().map(str::to_owned) else {
            return false;
        };
        self.delete_item(&id)
    }

    /// Move an item to Unsorted (`""`) or a known section, ignoring case.
    pub fn move_item(&mut self, id: &str, section: &str) -> bool {
        let section = if section.trim().is_empty() {
            String::new()
        } else {
            let Some(canonical) = self.book.find_section(Some(section)).map(str::to_owned) else {
                self.error_message = Some(format!("Section \"{section}\" no longer exists."));
                return false;
            };
            canonical
        };
        let Some(index) = self.book.items.iter().position(|item| item.id == id) else {
            return false;
        };
        if self.book.items[index].section == section {
            return true;
        }
        self.book.items[index].section = section;
        self.dirty = true;
        self.error_message = None;
        self.status_message = Some("Item moved.".to_owned());
        self.ensure_visible_selection();
        true
    }
    pub fn set_item_section(&mut self, id: &str, section: &str) -> bool {
        self.move_item(id, section)
    }
    pub fn drop_item(&mut self, id: &str, section: &str) -> bool {
        self.move_item(id, section)
    }

    pub fn set_item_name(&mut self, id: &str, name: impl Into<String>) -> bool {
        self.update_item_field(id, |item| item.name = name.into())
    }
    pub fn set_item_effect(&mut self, id: &str, effect: impl Into<String>) -> bool {
        self.update_item_field(id, |item| item.effect = effect.into())
    }
    pub fn set_item_description(&mut self, id: &str, description: impl Into<String>) -> bool {
        self.update_item_field(id, |item| item.description = description.into())
    }
    fn update_item_field(&mut self, id: &str, update: impl FnOnce(&mut WikiItem)) -> bool {
        let Some(item) = self.book.items.iter().find(|item| item.id == id).cloned() else {
            return false;
        };
        let mut replacement = item;
        update(&mut replacement);
        match self.update_item(id, replacement) {
            Ok(()) => true,
            Err(error) => {
                self.error_message = Some(error);
                false
            }
        }
    }

    /// Set a flat picture file name. Unsafe paths are rejected; old hand-edited
    /// values remain preserved in the book but are never resolved.
    pub fn set_item_picture(&mut self, id: &str, picture: Option<String>) -> bool {
        if picture
            .as_deref()
            .is_some_and(|picture| !is_safe_picture_name(picture))
        {
            self.error_message = Some(
                "Picture names must be one plain file name without path separators.".to_owned(),
            );
            return false;
        }
        self.update_item_field(id, |item| item.picture = picture)
    }
    pub fn set_item_picture_ref(&mut self, id: &str, picture: Option<&str>) -> bool {
        self.set_item_picture(id, picture.map(str::to_owned))
    }
    pub fn remove_item_picture(&mut self, id: &str) -> bool {
        self.set_item_picture(id, None)
    }

    fn canonical_existing_section(&self, section: &str) -> Result<String, String> {
        if section.trim().is_empty() {
            return Ok(String::new());
        }
        self.book
            .find_section(Some(section))
            .map(str::to_owned)
            .ok_or_else(|| format!("Section \"{section}\" no longer exists."))
    }

    // ---- Shop scanning ----

    /// Activation hook used by the application shell. It scans the current
    /// shared shop snapshot in place, so existing unsaved wiki edits remain in
    /// the same book and simply become part of the next save.
    pub fn on_activated(&mut self) -> ShopScanReport {
        self.scan_shops_report()
    }

    /// Scan injected shops and return the number of newly added items.
    pub fn scan_shops(&mut self) -> usize {
        self.scan_shops_report().added_count()
    }
    pub fn scan_shops_with_report(&mut self) -> ShopScanReport {
        self.scan_shops_report()
    }
    pub fn add_shop_items(&mut self) -> Vec<WikiItem> {
        self.scan_shops_report().added
    }

    pub fn scan_shops_report(&mut self) -> ShopScanReport {
        self.sync_shop_workspace();
        let shops = self.shop_book.clone();
        let config = self.picture_import_config();
        let shop_root = self.shop_picture_root.clone();
        let fallback_root = self.picture_root.clone();
        let shop_resolver = self.shop_image_resolver.clone();
        let resolver = self.image_resolver.clone();
        let mut picture_warnings = Vec::new();
        let added = self.book.add_shop_items_fallible(&shops, |source| {
            match import_shop_picture(
                &config,
                shop_root.as_deref(),
                fallback_root.as_deref(),
                shop_resolver.as_ref(),
                resolver.as_ref(),
                source,
            ) {
                Ok(picture) => Ok(picture),
                Err(error) => {
                    picture_warnings.push(format!("Picture '{source}' was not imported: {error}"));
                    Err(error)
                }
            }
        });
        if !added.is_empty() {
            self.dirty = true;
            self.error_message = None;
            self.status_message = Some(format!(
                "{} item(s) added from shops in {UNSORTED_LABEL}.",
                added.len()
            ));
            if matches!(self.section_filter, WikiSectionFilter::Section(_)) {
                self.section_filter = WikiSectionFilter::Unsorted;
            }
        } else {
            self.status_message = Some("Every named shop item is already in the wiki.".to_owned());
        }
        self.error_message = if picture_warnings.is_empty() {
            None
        } else {
            Some(picture_warnings.join("\n"))
        };
        self.reconcile_selection();
        ShopScanReport {
            added,
            picture_warnings,
        }
    }

    // ---- Picture integration ----

    /// Set the directory directly containing wiki pictures. Configuration does
    /// not mark the book dirty and performs no save.
    pub fn set_picture_root<R: IntoItemWikiPictureRoot>(&mut self, root: R) {
        self.picture_root = root.into_item_wiki_picture_root();
        self.store = None;
        self.image_cache.clear();
    }
    pub fn set_picture_root_path(&mut self, root: impl Into<PathBuf>) {
        self.set_picture_root(root.into());
    }
    pub fn clear_picture_root(&mut self) {
        self.set_picture_root(None);
    }
    /// Alias matching the other editable pages: this is the images directory,
    /// not the parent wiki document directory.
    pub fn set_image_directory(&mut self, directory: impl Into<PathBuf>) {
        self.set_picture_root(directory.into());
    }
    pub fn clear_image_directory(&mut self) {
        self.clear_picture_root();
    }
    pub fn picture_root(&self) -> Option<&Path> {
        self.picture_root.as_deref()
    }
    pub fn image_directory(&self) -> Option<&Path> {
        self.picture_root()
    }

    /// Set the source directory for shop pictures. If unset, the wiki root is
    /// used as a fallback for simple local integrations.
    pub fn set_shop_picture_root<R: IntoItemWikiPictureRoot>(&mut self, root: R) {
        self.shop_picture_root = root.into_item_wiki_picture_root();
        self.image_cache.clear();
    }
    pub fn clear_shop_picture_root(&mut self) {
        self.set_shop_picture_root(None);
    }
    pub fn set_shop_image_directory(&mut self, directory: impl Into<PathBuf>) {
        self.set_shop_picture_root(directory.into());
    }
    pub fn clear_shop_image_directory(&mut self) {
        self.clear_shop_picture_root();
    }
    pub fn shop_picture_root(&self) -> Option<&Path> {
        self.shop_picture_root.as_deref()
    }

    /// Configure an ItemWikiStore for safe paths/imports. Its `images` directory
    /// becomes the wiki root; this never saves the book.
    pub fn set_item_wiki_store(&mut self, store: ItemWikiStore) {
        self.picture_root = Some(store.images_directory());
        self.store = Some(store);
        self.image_cache.clear();
    }
    pub fn set_store(&mut self, store: ItemWikiStore) {
        self.set_item_wiki_store(store);
    }
    pub fn set_wiki_directory(&mut self, directory: impl Into<PathBuf>) {
        self.set_item_wiki_store(ItemWikiStore::new(directory));
    }
    pub fn store(&self) -> Option<&ItemWikiStore> {
        self.store.as_ref()
    }
    pub fn item_wiki_store(&self) -> Option<&ItemWikiStore> {
        self.store()
    }

    /// Set the resolver for wiki pictures and fallback shop sources.
    pub fn set_image_resolver<F>(&mut self, resolver: F)
    where
        F: Fn(&str) -> Option<PathBuf> + Send + Sync + 'static,
    {
        self.image_resolver = Some(Arc::new(resolver));
        self.image_cache.clear();
    }
    /// Adapter variant for an owned/borrowed core `ImageResolver` or another
    /// `IntoItemWikiImageResolver` implementation.
    pub fn set_image_resolver_adapter<R: IntoItemWikiImageResolver>(&mut self, resolver: R) {
        self.image_resolver = Some(resolver.into_item_wiki_image_resolver());
        self.image_cache.clear();
    }
    pub fn set_core_image_resolver(&mut self, resolver: ImageResolver) {
        self.set_image_resolver_adapter(resolver);
    }
    pub fn set_image_resolver_ref(&mut self, resolver: &ImageResolver) {
        self.set_image_resolver_adapter(resolver);
    }
    pub fn set_shared_core_image_resolver(&mut self, resolver: Arc<ImageResolver>) {
        self.set_image_resolver_adapter(resolver);
    }
    pub fn set_shared_image_resolver(&mut self, resolver: ItemWikiImageResolver) {
        self.image_resolver = Some(resolver);
        self.image_cache.clear();
    }
    pub fn clear_image_resolver(&mut self) {
        self.image_resolver = None;
        self.image_cache.clear();
    }
    pub fn image_resolver(&self) -> Option<&ItemWikiImageResolver> {
        self.image_resolver.as_ref()
    }
    pub fn set_shop_image_resolver<F>(&mut self, resolver: F)
    where
        F: Fn(&str) -> Option<PathBuf> + Send + Sync + 'static,
    {
        self.shop_image_resolver = Some(Arc::new(resolver));
        self.image_cache.clear();
    }
    pub fn set_shop_image_resolver_adapter<R: IntoItemWikiImageResolver>(&mut self, resolver: R) {
        self.shop_image_resolver = Some(resolver.into_item_wiki_image_resolver());
        self.image_cache.clear();
    }
    pub fn set_shop_core_image_resolver(&mut self, resolver: ImageResolver) {
        self.set_shop_image_resolver_adapter(resolver);
    }
    pub fn set_shop_image_resolver_ref(&mut self, resolver: &ImageResolver) {
        self.set_shop_image_resolver_adapter(resolver);
    }
    pub fn clear_shop_image_resolver(&mut self) {
        self.shop_image_resolver = None;
        self.image_cache.clear();
    }
    pub fn clear_image_caches(&mut self) {
        self.image_cache.clear();
    }
    pub fn image_cache(&self) -> &ImageTextureCache {
        &self.image_cache
    }
    pub fn image_cache_mut(&mut self) -> &mut ImageTextureCache {
        &mut self.image_cache
    }

    /// Resolve a model picture without joining an unsafe path. A local existing
    /// file wins; otherwise a trusted resolver can supply a path.
    pub fn resolve_picture_path(&self, picture: Option<&str>) -> Option<PathBuf> {
        let picture = picture?;
        if !is_safe_picture_name(picture) {
            return None;
        }
        let local_root = self
            .store
            .as_ref()
            .map(ItemWikiStore::images_directory)
            .or_else(|| self.picture_root.clone());
        // Use the page's confinement check for store paths too: ItemWikiStore
        // intentionally provides lexical flat-name checks, while the page also
        // rejects an existing symlink which escapes the image directory.
        let local = local_root
            .as_deref()
            .and_then(|root| safe_picture_path(root, picture));
        let local_candidate = local_root.as_deref().map(|root| root.join(picture));
        if local_candidate.as_ref().is_some_and(|path| path.exists()) {
            // An existing but rejected path (notably an escaping symlink) must
            // not fall through to a different resolver.
            return local.filter(|path| path.is_file());
        }
        if let Some(resolver) = &self.image_resolver
            && let Some(resolved) = resolver(picture)
        {
            return Some(resolved);
        }
        local
    }
    pub fn picture_path(&self, picture: Option<&str>) -> Option<PathBuf> {
        self.resolve_picture_path(picture)
    }
    /// ItemWikiStore-style singular accessor.
    pub fn image_path(&self, file_name: &str) -> Option<PathBuf> {
        self.resolve_picture_path(Some(file_name))
    }
    pub fn image_path_opt(&self, file_name: Option<&str>) -> Option<PathBuf> {
        self.resolve_picture_path(file_name)
    }

    /// Resolve a flat shop picture for scanning. Data URIs are handled by the
    /// importer instead and intentionally return `None` here.
    pub fn resolve_shop_picture_path(&self, picture: Option<&str>) -> Option<PathBuf> {
        let picture = picture?;
        if is_data_uri(picture) || !is_safe_picture_name(picture) {
            return None;
        }
        resolve_shop_source(
            picture,
            self.shop_picture_root.as_deref(),
            self.picture_root.as_deref(),
            self.shop_image_resolver.as_ref(),
            self.image_resolver.as_ref(),
        )
    }
    pub fn shop_image_path(&self, file_name: &str) -> Option<PathBuf> {
        self.resolve_shop_picture_path(Some(file_name))
    }
    pub fn shop_image_path_opt(&self, file_name: Option<&str>) -> Option<PathBuf> {
        self.resolve_shop_picture_path(file_name)
    }

    /// Validate and import one image, returning its generated flat file name.
    /// This does not attach it or mark the book dirty.
    pub fn import_picture(&mut self, source: impl AsRef<Path>) -> Result<String, String> {
        let config = self.picture_import_config();
        import_file_with_config(&config, source.as_ref())
    }
    pub fn import_image(&mut self, source: impl AsRef<Path>) -> Result<String, String> {
        self.import_picture(source)
    }

    /// Import, decode-validate, attach, and mark dirty only after success.
    pub fn set_item_picture_from_file(
        &mut self,
        id: &str,
        source: impl AsRef<Path>,
    ) -> Result<String, String> {
        if !self.book.items.iter().any(|item| item.id == id) {
            return Err(format!("Item '{id}' no longer exists."));
        }
        let picture = self.import_picture(source)?;
        if !self.set_item_picture(id, Some(picture.clone())) {
            return Err(self
                .error_message
                .clone()
                .unwrap_or_else(|| "The picture could not be attached.".to_owned()));
        }
        self.status_message = Some("Picture added to the item.".to_owned());
        Ok(picture)
    }

    /// Open the native rfd image picker. Cancellation returns `Ok(false)` and
    /// leaves the book untouched.
    pub fn choose_picture_for_item(&mut self, id: &str) -> Result<bool, String> {
        let options = FileDialogOptions::new()
            .with_title("Choose the item's picture")
            .with_filter(FileFilter::images());
        let Some(source) = open_file(&options) else {
            return Ok(false);
        };
        self.set_item_picture_from_file(id, source)?;
        Ok(true)
    }
    pub fn choose_picture(&mut self) -> Result<bool, String> {
        let Some(id) = self.selected_item_id().map(str::to_owned) else {
            return Err("Select an item before choosing a picture.".to_owned());
        };
        self.choose_picture_for_item(&id)
    }

    fn picture_import_config(&self) -> PictureImportConfig {
        PictureImportConfig {
            store: self.store.clone(),
            root: self.picture_root.clone(),
        }
    }
    fn picture_texture(&mut self, ctx: &Context, picture: Option<&str>) -> Option<TextureHandle> {
        let path = self.resolve_picture_path(picture)?;
        self.image_cache.get(ctx, path, DEFAULT_DECODE_WIDTH).ok()
    }

    // ---- egui view ----

    /// Render the local wiki. The page itself never writes files; the Studio
    /// shell flushes its dirty snapshot during automatic persistence, with
    /// close handling available when unsaved work needs an explicit choice.
    pub fn ui(&mut self, ui: &mut Ui) {
        self.sync_shop_workspace();
        self.reconcile_selection();
        let mut actions = Vec::new();
        ui.label(RichText::new("Local item wiki").heading().strong());
        ui.label(RichText::new(
            "Edit items and sections here. Studio saves dirty changes during automatic persistence flushes; if closing needs attention, choose Save & Close, Discard & Close, or Cancel. Shop items are also scanned whenever this page opens.",
        ).weak());
        ui.add_space(SPACING_SM);
        ui.horizontal_wrapped(|ui| {
            ui.label("Search");
            let response = ui.add(
                TextEdit::singleline(&mut self.search_text)
                    .hint_text("Name, effect, description…")
                    .desired_width(260.0),
            );
            if response.changed() {
                self.ensure_visible_selection();
            }
            if ui.button("+ New item").clicked() {
                actions.push(WikiAction::NewItem);
            }
            if ui.button("🛒 Scan shops").clicked() {
                actions.push(WikiAction::ScanShops);
            }
        });
        ui.add_space(SPACING_SM);
        self.show_section_panel(ui, &mut actions);
        ui.add_space(SPACING_SM);
        self.show_item_panel(ui, &mut actions);
        ui.add_space(SPACING_SM);
        self.show_details_panel(ui, &mut actions);
        self.apply_actions(actions);
        self.show_messages(ui);
        self.show_delete_confirmation(ui);
    }

    fn show_section_panel(&mut self, ui: &mut Ui, actions: &mut Vec<WikiAction>) {
        card(ui, |ui| {
            ui.label(RichText::new("Sections").size(17.0).strong());
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    TextEdit::singleline(&mut self.new_section_name)
                        .hint_text("New section name")
                        .desired_width(220.0),
                );
                if ui.button("+ New section").clicked() {
                    actions.push(WikiAction::CreateSection);
                }
            });
            ui.add_space(SPACING_SM);
            let filters = std::iter::once(WikiSectionFilter::All)
                .chain(std::iter::once(WikiSectionFilter::Unsorted))
                .chain(
                    self.book
                        .sections
                        .iter()
                        .cloned()
                        .map(WikiSectionFilter::Section),
                )
                .collect::<Vec<_>>();
            ui.horizontal_wrapped(|ui| {
                for filter in filters {
                    let count = self.section_item_count(filter.section_name());
                    let selected = self.section_filter == filter;
                    let label = format!("{} · {count}", filter.label());
                    let response = ui.add(
                        egui::Label::new(if selected {
                            RichText::new(label).strong()
                        } else {
                            RichText::new(label)
                        })
                        .sense(Sense::click()),
                    );
                    let response = if filter.accepts_items() {
                        self.section_drop_target(ui, response, &filter, actions)
                    } else {
                        response
                    };
                    if response.clicked() {
                        actions.push(WikiAction::SelectSection(filter));
                    }
                }
            });
            let selected = self.selected_section().map(str::to_owned);
            if let Some(section) = selected.filter(|section| !section.is_empty()) {
                ui.add_space(SPACING_SM);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Rename");
                    ui.add(
                        TextEdit::singleline(&mut self.rename_section_name).desired_width(180.0),
                    );
                    if ui.button("Rename section").clicked() {
                        actions.push(WikiAction::RenameSection);
                    }
                    if ui.button("↑").clicked() {
                        actions.push(WikiAction::ShiftSection(-1));
                    }
                    if ui.button("↓").clicked() {
                        actions.push(WikiAction::ShiftSection(1));
                    }
                    if ui.button("Delete section").clicked() {
                        actions.push(WikiAction::DeleteSection);
                    }
                });
                ui.label(RichText::new(format!(
                    "Deleting “{section}” moves its items to {UNSORTED_LABEL}; it does not delete items."
                )).small().weak());
            }
        });
    }

    fn section_drop_target(
        &self,
        ui: &mut Ui,
        response: egui::Response,
        filter: &WikiSectionFilter,
        actions: &mut Vec<WikiAction>,
    ) -> egui::Response {
        if response.dnd_hover_payload::<ItemDragPayload>().is_some() {
            let colors = context_palette(ui.ctx());
            ui.painter().rect_stroke(
                response.rect,
                egui::CornerRadius::same(CARD_CORNER_RADIUS),
                egui::Stroke::new(2.0, colors.accent),
                egui::StrokeKind::Inside,
            );
        }
        if let Some(payload) = response.dnd_release_payload::<ItemDragPayload>()
            && let Some(section) = filter.section_name()
        {
            actions.push(WikiAction::MoveItem(payload.0.clone(), section.to_owned()));
        }
        response
    }

    fn show_item_panel(&mut self, ui: &mut Ui, actions: &mut Vec<WikiAction>) {
        card(ui, |ui| {
            let title = self.section_filter.label().to_owned();
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(title).size(17.0).strong());
                ui.label(RichText::new(format!("{} item(s)", self.visible_item_count())).weak());
            });
            ui.label(RichText::new(
                "Drag an item onto Unsorted or a section to move it. Blank names remain visible as Unnamed item.",
            ).small().weak());
            ui.add_space(SPACING_SM);
            let items = self
                .visible_items()
                .into_iter()
                .cloned()
                .collect::<Vec<_>>();
            if items.is_empty() {
                ui.label("No item here yet.");
                return;
            }
            egui::ScrollArea::vertical()
                .id_salt("item_wiki_item_list")
                .max_height(260.0)
                .show(ui, |ui| {
                    for item in items {
                        let selected = self.selected_item_id() == Some(item.id.as_str());
                        let sold = !self.shops_selling(&item.name).is_empty();
                        let duplicate = self.is_duplicate_item(&item.id);
                        let section = if item.section.is_empty() {
                            UNSORTED_LABEL.to_owned()
                        } else {
                            item.section.clone()
                        };
                        let mut label = format!("{}  ·  {section}", item.display_name());
                        if sold {
                            label.push_str("  🛒");
                        }
                        if duplicate {
                            label.push_str("  ⚠");
                        }
                        let response = ui.add(
                            egui::Label::new(if selected {
                                RichText::new(label).strong()
                            } else {
                                RichText::new(label)
                            })
                            .sense(Sense::click_and_drag()),
                        );
                        response.dnd_set_drag_payload(ItemDragPayload(item.id.clone()));
                        if response.clicked() {
                            actions.push(WikiAction::SelectItem(item.id.clone()));
                        }
                        response.on_hover_text(if sold {
                            self.sold_in_text(&item.name)
                        } else {
                            "Not currently sold in the injected shops".to_owned()
                        });
                        ui.separator();
                    }
                });
        });
    }

    fn show_details_panel(&mut self, ui: &mut Ui, actions: &mut Vec<WikiAction>) {
        let Some(id) = self.selected_item_id().map(str::to_owned) else {
            card(ui, |ui| {
                ui.label("Select an item to see and edit it.");
            });
            return;
        };
        let Some(original) = self.selected_item().cloned() else {
            return;
        };
        let sales = self.shops_selling(&original.name);
        let mut draft = original.clone();
        let mut changed = false;
        let mut choose_picture = false;
        let mut remove_picture = false;
        card(ui, |ui| {
            ui.label(RichText::new("Item details").size(17.0).strong());
            ui.horizontal(|ui| {
                let picture = draft.picture.clone();
                if let Some(texture) = self.picture_texture(ui.ctx(), picture.as_deref()) {
                    ui.add(
                        egui::Image::from_texture(&texture)
                            .fit_to_exact_size(egui::vec2(96.0, 96.0))
                            .alt_text(draft.display_name()),
                    );
                } else {
                    ui.add(
                        egui::Label::new(RichText::new("🖼").size(36.0).weak())
                            .sense(Sense::hover()),
                    );
                }
                ui.vertical(|ui| {
                    if ui.button("Choose picture…").clicked() {
                        choose_picture = true;
                    }
                    if draft.picture.is_some() && ui.button("Remove picture").clicked() {
                        remove_picture = true;
                    }
                    ui.label(
                        RichText::new(
                            "PNG, JPEG, or WebP. Configure a picture root/store to import files.",
                        )
                        .small()
                        .weak(),
                    );
                });
            });
            ui.add_space(SPACING_SM);
            ui.label("Name");
            let response = ui.add(
                TextEdit::singleline(&mut draft.name)
                    .hint_text("Item name")
                    .desired_width(ui.available_width().max(120.0)),
            );
            changed |= response.changed();
            if draft.name.trim().is_empty() {
                ui.label(
                    RichText::new("A name is required.")
                        .small()
                        .color(context_palette(ui.ctx()).error),
                );
            }
            if self.is_duplicate_name(&draft.name, Some(&id)) {
                ui.label(
                    RichText::new("Another item has this name.")
                        .small()
                        .color(context_palette(ui.ctx()).error),
                );
            }
            ui.label("Section");
            let choices = self.section_choices();
            let current = if draft.section.is_empty() {
                UNSORTED_LABEL.to_owned()
            } else {
                draft.section.clone()
            };
            let mut moved_to = None;
            egui::ComboBox::from_id_salt("item_wiki_section_picker")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for choice in choices {
                        let value = if choice == UNSORTED_LABEL {
                            String::new()
                        } else {
                            choice.clone()
                        };
                        if ui
                            .selectable_label(value == draft.section, choice)
                            .clicked()
                        {
                            moved_to = Some(value);
                        }
                    }
                });
            if let Some(section) = moved_to {
                actions.push(WikiAction::MoveItem(id.clone(), section));
            }
            ui.label("Effect");
            let response = ui.add(
                TextEdit::multiline(&mut draft.effect)
                    .hint_text("What the item does")
                    .desired_rows(3)
                    .desired_width(ui.available_width().max(120.0)),
            );
            changed |= response.changed();
            ui.label("Description");
            let response = ui.add(
                TextEdit::multiline(&mut draft.description)
                    .hint_text("Notes, lore, where to find it…")
                    .desired_rows(4)
                    .desired_width(ui.available_width().max(120.0)),
            );
            changed |= response.changed();
            ui.add_space(SPACING_SM);
            ui.label(RichText::new("Sold in").strong());
            if sales.is_empty() {
                ui.label(RichText::new("No injected shop sells this item.").weak());
            } else {
                for sale in sales {
                    ui.label(sale.display_line());
                }
            }
            ui.add_space(SPACING_SM);
            if ui.button("Delete item").clicked() {
                actions.push(WikiAction::DeleteItem(id.clone()));
            }
        });
        if changed && let Err(error) = self.update_item(&id, draft) {
            self.error_message = Some(error);
        }
        if choose_picture {
            actions.push(WikiAction::ChoosePicture(id.clone()));
        }
        if remove_picture {
            actions.push(WikiAction::RemovePicture(id));
        }
    }

    fn apply_actions(&mut self, actions: Vec<WikiAction>) {
        for action in actions {
            match action {
                WikiAction::SelectSection(filter) => {
                    self.set_section_filter(filter);
                }
                WikiAction::SelectItem(id) => {
                    self.select_item(&id);
                }
                WikiAction::CreateSection => {
                    let name = std::mem::take(&mut self.new_section_name);
                    match self.create_section(&name) {
                        Ok(_) => self.new_section_name.clear(),
                        Err(error) => {
                            self.new_section_name = name;
                            self.error_message = Some(error);
                        }
                    }
                }
                WikiAction::RenameSection => {
                    let name = self.rename_section_name.clone();
                    self.rename_selected_section(&name);
                }
                WikiAction::DeleteSection => {
                    if let Some(section) = self
                        .selected_section()
                        .filter(|name| !name.is_empty())
                        .map(str::to_owned)
                    {
                        self.pending_delete = Some(PendingDelete::Section(section));
                    }
                }
                WikiAction::ShiftSection(delta) => {
                    if let Some(section) = self
                        .selected_section()
                        .filter(|name| !name.is_empty())
                        .map(str::to_owned)
                    {
                        self.move_section(&section, delta);
                    }
                }
                WikiAction::NewItem => {
                    self.new_item();
                }
                WikiAction::DeleteItem(id) => {
                    self.pending_delete = Some(PendingDelete::Item(id));
                }
                WikiAction::MoveItem(id, section) => {
                    self.move_item(&id, &section);
                }
                WikiAction::ScanShops => {
                    self.scan_shops_report();
                }
                WikiAction::ChoosePicture(id) => {
                    if let Err(error) = self.choose_picture_for_item(&id) {
                        self.error_message = Some(error);
                    }
                }
                WikiAction::RemovePicture(id) => {
                    self.remove_item_picture(&id);
                }
            }
        }
        self.reconcile_selection();
    }

    fn show_messages(&self, ui: &mut Ui) {
        let colors = context_palette(ui.ctx());
        if let Some(message) = &self.status_message {
            ui.label(RichText::new(message).small().color(colors.success));
        }
        if let Some(message) = &self.error_message {
            ui.label(RichText::new(message).small().color(colors.error));
        }
    }

    fn show_delete_confirmation(&mut self, ui: &mut Ui) {
        let Some(pending) = self.pending_delete.clone() else {
            return;
        };
        let (title, message) = match &pending {
            PendingDelete::Item(id) => {
                let item = self.book.items.iter().find(|item| item.id == *id);
                let name = item
                    .map(WikiItem::display_name)
                    .unwrap_or_else(|| "this item".to_owned());
                let warning = if item.is_some_and(|item| !self.shops_selling(&item.name).is_empty())
                {
                    " A shop still sells it, so a later scan can add it back."
                } else {
                    ""
                };
                (
                    "Delete item".to_owned(),
                    format!("Delete \"{name}\" from the wiki?{warning}"),
                )
            }
            PendingDelete::Section(section) => (
                "Delete section".to_owned(),
                format!(
                    "Delete \"{section}\"? Its items move to {UNSORTED_LABEL}; no item is deleted."
                ),
            ),
        };
        let mut confirmed = false;
        let mut cancelled = false;
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ui.ctx(), |ui| {
                ui.label(message);
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        cancelled = true;
                    }
                    if ui.button("Delete").clicked() {
                        confirmed = true;
                    }
                });
            });
        if cancelled {
            self.pending_delete = None;
        } else if confirmed {
            match pending {
                PendingDelete::Item(id) => {
                    self.delete_item(&id);
                }
                PendingDelete::Section(section) => {
                    self.delete_section(&section);
                }
            }
            self.pending_delete = None;
        }
    }
}

// ---- Pure helpers and picture safety ----

fn new_item_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn stock_text(item: &ShopItem) -> String {
    if item.quantity == 0 {
        "sold out".to_owned()
    } else {
        format!("{} in stock", item.quantity)
    }
}

/// Format a decimal-like value without converting through f64.
pub fn format_wiki_price(value: impl ToString) -> String {
    let raw = value.to_string();
    let raw = raw.trim();
    if raw.is_empty() {
        return "0".to_owned();
    }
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

fn is_data_uri(picture: &str) -> bool {
    picture
        .trim()
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:"))
}

/// Whether a model picture is one portable flat file name. Both separator
/// styles, absolute paths, traversal, NUL, and drive/ADS colons are rejected.
pub fn is_safe_picture_name(picture: &str) -> bool {
    if picture.is_empty()
        || picture.trim().is_empty()
        || picture.contains(['/', '\\', '\0', ':'])
        || is_data_uri(picture)
        || matches!(picture, "." | "..")
    {
        return false;
    }
    let path = Path::new(picture);
    if path.is_absolute() {
        return false;
    }
    let mut components = path.components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

/// Join a flat picture name to `root`, rejecting lexical traversal and an
/// existing symlink which escapes the immediate image directory.
pub fn safe_picture_path(root: &Path, picture: &str) -> Option<PathBuf> {
    if root.as_os_str().is_empty() || !is_safe_picture_name(picture) {
        return None;
    }
    let candidate = root.join(Path::new(picture));
    if candidate.exists() {
        let canonical_root = fs::canonicalize(root).ok()?;
        let canonical_candidate = fs::canonicalize(&candidate).ok()?;
        if canonical_candidate.parent() != Some(canonical_root.as_path()) {
            return None;
        }
    }
    Some(candidate)
}

fn resolve_existing_flat(root: &Path, picture: &str) -> Option<PathBuf> {
    safe_picture_path(root, picture).filter(|path| path.is_file())
}
fn resolve_with_core_resolver(resolver: &ImageResolver, picture: &str) -> Option<PathBuf> {
    resolve_existing_flat(resolver.images_dir(), picture)
        .or_else(|| resolver.resolve_default(picture))
}

fn resolve_shop_source(
    picture: &str,
    shop_root: Option<&Path>,
    fallback_root: Option<&Path>,
    shop_resolver: Option<&ItemWikiImageResolver>,
    resolver: Option<&ItemWikiImageResolver>,
) -> Option<PathBuf> {
    if is_data_uri(picture) || !is_safe_picture_name(picture) {
        return None;
    }
    if let Some(resolver) = shop_resolver
        && let Some(path) = resolver(picture)
    {
        return Some(path);
    }
    if let Some(resolver) = resolver
        && let Some(path) = resolver(picture)
    {
        return Some(path);
    }
    shop_root
        .or(fallback_root)
        .and_then(|root| safe_picture_path(root, picture))
}

fn picture_extension(format: image::ImageFormat) -> &'static str {
    match format {
        image::ImageFormat::Png => "png",
        image::ImageFormat::Jpeg => "jpg",
        image::ImageFormat::WebP => "webp",
        _ => "png",
    }
}
fn supported_image_format(format: image::ImageFormat) -> Result<image::ImageFormat, String> {
    if matches!(
        format,
        image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP
    ) {
        Ok(format)
    } else {
        Err(format!(
            "unsupported image format {format:?}; expected PNG, JPEG, or WebP"
        ))
    }
}
fn decode_image_bytes(bytes: &[u8]) -> Result<image::ImageFormat, String> {
    let format = image::guess_format(bytes)
        .map_err(|error| format!("cannot determine image format: {error}"))?;
    supported_image_format(format)?;
    image::load_from_memory_with_format(bytes, format)
        .map_err(|error| format!("this image can't be read: {error}"))?;
    Ok(format)
}
fn source_extension(source: &Path, format: image::ImageFormat) -> String {
    source
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_lowercase)
        .filter(|extension| matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "webp"))
        .unwrap_or_else(|| picture_extension(format).to_owned())
}

fn create_generated_file(
    root: &Path,
    extension: &str,
    mut write: impl FnMut(&mut fs::File) -> io::Result<()>,
) -> Result<String, String> {
    let extension = extension.trim_start_matches('.').to_lowercase();
    if !matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "webp") {
        return Err("unsupported picture extension".to_owned());
    }
    fs::create_dir_all(root)
        .map_err(|error| format!("cannot create picture folder {}: {error}", root.display()))?;
    for _ in 0..8 {
        let name = format!("{}.{}", new_item_id(), extension);
        let path = root.join(&name);
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("cannot create picture {}: {error}", path.display())),
        };
        if let Err(error) = write(&mut file).and_then(|()| file.flush()) {
            drop(file);
            let _ = fs::remove_file(&path);
            return Err(format!("cannot write picture {}: {error}", path.display()));
        }
        return Ok(name);
    }
    Err("could not allocate a unique picture file name".to_owned())
}

fn import_bytes_with_config(
    config: &PictureImportConfig,
    bytes: &[u8],
    format: image::ImageFormat,
    extension: Option<&str>,
) -> Result<String, String> {
    decode_image_bytes(bytes)?;
    let root = config
        .store
        .as_ref()
        .map(ItemWikiStore::images_directory)
        .or_else(|| config.root.clone())
        .ok_or_else(|| {
            "configure a wiki picture root or ItemWikiStore before importing pictures".to_owned()
        })?;
    let extension = extension
        .map(str::to_owned)
        .unwrap_or_else(|| picture_extension(format).to_owned());
    create_generated_file(&root, &extension, |file| file.write_all(bytes))
}

fn import_file_with_config(config: &PictureImportConfig, source: &Path) -> Result<String, String> {
    let bytes = fs::read(source)
        .map_err(|error| format!("cannot read image {}: {error}", source.display()))?;
    let format = decode_image_bytes(&bytes)?;
    if let Some(store) = &config.store {
        // The core store supplies the same UUID/flat-name policy. Bytes were
        // decoded before this copy, so a bad image is never attached.
        return store
            .import_image(source)
            .map_err(|error| format!("could not import picture: {error}"));
    }
    let root = config.root.as_deref().ok_or_else(|| {
        "configure a wiki picture root or ItemWikiStore before importing pictures".to_owned()
    })?;
    let extension = source_extension(source, format);
    create_generated_file(root, &extension, |file| file.write_all(&bytes))
}

fn import_data_uri(config: &PictureImportConfig, source: &str) -> Result<Option<String>, String> {
    if !is_data_uri(source) {
        return Ok(None);
    }
    let source = source.trim();
    let comma = source
        .find(',')
        .ok_or_else(|| "unsupported data URI".to_owned())?;
    let header = &source[..comma];
    if !header.to_ascii_lowercase().ends_with(";base64") {
        return Err("only base64 picture data URIs are supported".to_owned());
    }
    let mime = source[5..comma]
        .split(';')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let declared_extension = match mime.as_str() {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/webp" => Some("webp"),
        _ => None,
    };
    let encoded = source[comma + 1..]
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect::<Vec<_>>();
    let bytes = BASE64
        .decode(encoded)
        .map_err(|error| format!("invalid picture data URI: {error}"))?;
    let format = decode_image_bytes(&bytes)?;
    let extension = declared_extension.unwrap_or_else(|| picture_extension(format));
    import_bytes_with_config(config, &bytes, format, Some(extension)).map(Some)
}

fn import_shop_picture(
    config: &PictureImportConfig,
    shop_root: Option<&Path>,
    fallback_root: Option<&Path>,
    shop_resolver: Option<&ItemWikiImageResolver>,
    resolver: Option<&ItemWikiImageResolver>,
    source: &str,
) -> Result<Option<String>, String> {
    if source.trim().is_empty() {
        return Ok(None);
    }
    if is_data_uri(source) {
        return import_data_uri(config, source);
    }
    let path = resolve_shop_source(source, shop_root, fallback_root, shop_resolver, resolver)
        .ok_or_else(|| {
            "the shop picture path is not a safe flat file name or could not be resolved".to_owned()
        })?;
    import_file_with_config(config, &path).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pokemon_rpg_studio_core::models::Shop;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn shop_item(name: &str) -> ShopItem {
        ShopItem {
            name: name.to_owned(),
            ..ShopItem::default()
        }
    }

    fn shops(groups: &[(&str, Vec<ShopItem>)]) -> ShopBook {
        ShopBook {
            shops: groups
                .iter()
                .map(|(name, items)| Shop {
                    name: (*name).to_owned(),
                    items: items.clone(),
                    ..Shop::default()
                })
                .collect(),
            ..ShopBook::default()
        }
    }

    fn write_png(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 40, 60, 255]))
            .save(path)
            .unwrap();
    }

    #[test]
    fn shop_scan_deduplicates_case_and_whitespace_and_keeps_effect() {
        let mut page = ItemWikiPage::new();
        page.add_item(WikiItem {
            name: "Potion".to_owned(),
            ..WikiItem::default()
        });
        page.mark_clean();
        page.set_shop_book(shops(&[
            (
                "Mart",
                vec![
                    shop_item("potion "),
                    shop_item("Super Potion"),
                    shop_item("  "),
                ],
            ),
            (
                "Other",
                vec![ShopItem {
                    effect: "Heals 50 HP".to_owned(),
                    ..shop_item("SUPER POTION")
                }],
            ),
        ]));

        let report = page.scan_shops_report();
        assert_eq!(report.added_count(), 1);
        assert!(report.picture_warnings.is_empty());
        assert_eq!(report.added[0].name, "Super Potion");
        assert_eq!(report.added[0].effect, "Heals 50 HP");
        assert_eq!(report.added[0].section, "");
        assert_eq!(page.book().items.len(), 2);
        assert!(page.is_dirty());

        page.mark_clean();
        assert_eq!(page.scan_shops(), 0);
        assert!(
            !page.is_dirty(),
            "a no-op scan must not create a save request"
        );
        assert_eq!(page.book().items.len(), 2);
    }

    #[test]
    fn shop_scan_imports_valid_pictures_and_keeps_items_when_pictures_fail() {
        let temp = tempfile::tempdir().unwrap();
        let shop_images = temp.path().join("shop-images");
        let wiki_images = temp.path().join("wiki-images");
        write_png(&shop_images.join("ball.png"));
        let mut page = ItemWikiPage::new();
        page.set_picture_root(Some(wiki_images.clone()));
        page.set_shop_picture_root(Some(shop_images.clone()));
        page.set_shop_book(shops(&[(
            "Mart",
            vec![
                ShopItem {
                    picture: Some("ball.png".to_owned()),
                    ..shop_item("Ball")
                },
                ShopItem {
                    picture: Some("missing.png".to_owned()),
                    ..shop_item("Broken")
                },
            ],
        )]));

        let report = page.scan_shops_report();
        assert_eq!(report.added_count(), 2);
        assert_eq!(report.picture_warnings.len(), 1);
        let ball = page.book().find_item(Some("ball")).unwrap();
        let picture = ball.picture.as_deref().unwrap();
        assert!(is_safe_picture_name(picture));
        assert!(wiki_images.join(picture).is_file());
        assert!(
            page.book()
                .find_item(Some("broken"))
                .unwrap()
                .picture
                .is_none()
        );

        // A repeated scan neither duplicates items nor copies another picture.
        let files_before = fs::read_dir(&wiki_images).unwrap().count();
        page.mark_clean();
        assert_eq!(page.scan_shops(), 0);
        assert_eq!(fs::read_dir(&wiki_images).unwrap().count(), files_before);
    }

    #[test]
    fn section_rename_reorder_and_delete_preserve_items() {
        let mut page = ItemWikiPage::new();
        page.create_section("Medicine").unwrap();
        page.create_section("Balls").unwrap();
        let id = page.add_item(WikiItem {
            name: "Potion".to_owned(),
            section: "medicine".to_owned(),
            ..WikiItem::default()
        });
        assert_eq!(page.book().items[0].section, "Medicine");

        assert!(!page.rename_section("Medicine", "balls"));
        assert!(page.rename_section("medicine", "Healing"));
        assert_eq!(page.book().sections, ["Healing", "Balls"]);
        assert_eq!(page.book().items[0].section, "Healing");
        assert!(page.move_section_down("Healing"));
        assert_eq!(page.book().sections, ["Balls", "Healing"]);
        assert!(page.move_section_up("Healing"));
        assert_eq!(page.book().sections, ["Healing", "Balls"]);
        assert!(!page.move_section_up("Healing"));
        page.mark_clean();
        assert!(page.move_section("Healing", 0));
        assert!(!page.is_dirty(), "a zero-distance reorder is a no-op");

        assert!(page.delete_section("healing"));
        assert_eq!(page.book().sections, ["Balls"]);
        assert_eq!(page.book().items.len(), 1);
        assert_eq!(page.book().items[0].section, "");
        assert_eq!(page.book().items[0].id, id);
        assert!(!page.create_section("Unsorted").is_ok());
        assert!(!page.create_section(" balls ").is_ok());
    }

    #[test]
    fn item_moves_edits_search_and_delete_use_stable_ids() {
        let mut page = ItemWikiPage::new();
        page.create_section("Medicine").unwrap();
        page.create_section("Key items").unwrap();
        let potion = page.add_item(WikiItem {
            name: "Potion".to_owned(),
            effect: "Restores HP".to_owned(),
            section: "Medicine".to_owned(),
            ..WikiItem::default()
        });
        let bike = page.add_item(WikiItem {
            name: "Bike".to_owned(),
            description: "Go fast".to_owned(),
            section: "Key items".to_owned(),
            ..WikiItem::default()
        });

        assert!(page.move_item(&potion, "key ITEMS"));
        assert_eq!(
            page.book()
                .items
                .iter()
                .find(|item| item.id == potion)
                .unwrap()
                .section,
            "Key items"
        );
        assert!(!page.move_item(&potion, "Missing"));
        assert_eq!(
            page.book()
                .items
                .iter()
                .find(|item| item.id == potion)
                .unwrap()
                .section,
            "Key items"
        );
        assert!(page.move_item(&potion, ""));
        assert_eq!(
            page.book()
                .items
                .iter()
                .find(|item| item.id == potion)
                .unwrap()
                .section,
            ""
        );

        page.select_section(None);
        page.set_search("restores");
        assert_eq!(
            page.visible_items()
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            [potion.as_str()]
        );
        page.set_search("GO FAST");
        assert_eq!(
            page.visible_items()
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            [bike.as_str()]
        );
        page.set_search("");
        assert!(page.set_item_name(&potion, "Super Potion"));
        assert!(page.set_item_effect(&potion, "Heals 50"));
        assert!(page.set_item_description(&potion, "From the mart"));
        assert_eq!(
            page.book()
                .items
                .iter()
                .find(|item| item.id == potion)
                .unwrap()
                .name,
            "Super Potion"
        );
        assert!(page.delete_item(&bike));
        assert!(!page.delete_item(&bike));
        assert_eq!(page.book().items.len(), 1);
    }

    #[test]
    fn dirty_tracking_is_explicit_and_configuration_is_clean() {
        let mut page = ItemWikiPage::new();
        assert!(!page.is_dirty());
        page.set_shop_book(ShopBook::default());
        page.set_picture_root(Some(PathBuf::from("unused")));
        assert!(!page.is_dirty());

        let id = page.new_item();
        assert!(page.is_dirty());
        page.mark_clean();
        assert!(!page.is_dirty());
        assert!(!page.take_dirty());
        page.mark_dirty();
        assert!(page.take_dirty());
        assert!(!page.take_dirty());

        page.book_mut()
            .items
            .iter_mut()
            .for_each(|item| item.effect = "external".to_owned());
        assert!(page.is_dirty());
        page.mark_clean();
        assert!(!page.move_item(&id, "Unknown"));
        assert!(!page.is_dirty());
        assert!(page.set_item_name(&id, ""));
        assert!(!page.is_dirty(), "unchanged field edits are no-ops");

        let mut book = ItemWikiBook::default();
        book.items.push(WikiItem {
            name: "".to_owned(),
            section: "Unknown section".to_owned(),
            ..WikiItem::default()
        });
        page.set_book(book);
        assert!(page.is_dirty());
        assert_eq!(page.book().sections, ["Unknown section"]);
        assert_eq!(page.book().items.len(), 1, "unnamed items are preserved");
        page.set_book_clean(page.book().clone());
        assert!(!page.is_dirty());
    }

    #[test]
    fn picture_paths_are_flat_and_cannot_escape_the_root() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("images");
        fs::create_dir_all(&root).unwrap();
        write_png(&root.join("ball.png"));
        let outside = temp.path().join("outside.png");
        write_png(&outside);

        for unsafe_name in [
            "../outside.png",
            "..\\outside.png",
            "/tmp/outside.png",
            "nested/ball.png",
            "nested\\ball.png",
            "C:\\outside.png",
            "data:image/png;base64,AAAA",
            ".",
            "..",
            "",
        ] {
            assert!(
                !is_safe_picture_name(unsafe_name),
                "accepted {unsafe_name:?}"
            );
            assert!(safe_picture_path(&root, unsafe_name).is_none());
        }
        assert_eq!(
            safe_picture_path(&root, "ball.png"),
            Some(root.join("ball.png"))
        );

        let mut page = ItemWikiPage::new();
        page.set_picture_root(Some(root.clone()));
        assert_eq!(
            page.resolve_picture_path(Some("ball.png")),
            Some(root.join("ball.png"))
        );
        assert_eq!(page.resolve_picture_path(Some("../outside.png")), None);
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_for_resolver = Arc::clone(&calls);
        let outside_for_resolver = outside.clone();
        page.set_image_resolver(move |_: &str| -> Option<PathBuf> {
            calls_for_resolver.fetch_add(1, Ordering::SeqCst);
            Some(outside_for_resolver.clone())
        });
        assert_eq!(page.resolve_picture_path(Some("../outside.png")), None);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "unsafe names never reach a resolver"
        );

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("escape.png")).unwrap();
            assert!(safe_picture_path(&root, "escape.png").is_none());
            assert_eq!(page.resolve_picture_path(Some("escape.png")), None);

            let store = ItemWikiStore::new(temp.path().join("store"));
            fs::create_dir_all(store.images_directory()).unwrap();
            std::os::unix::fs::symlink(&outside, store.images_directory().join("escape.png"))
                .unwrap();
            page.clear_image_resolver();
            page.set_item_wiki_store(store);
            assert_eq!(page.resolve_picture_path(Some("escape.png")), None);
        }
    }

    #[test]
    fn picture_import_decodes_before_attaching_and_marks_dirty_only_on_success() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.png");
        let root = temp.path().join("wiki-images");
        write_png(&source);
        let mut page = ItemWikiPage::new();
        page.set_picture_root(Some(root.clone()));
        let id = page.add_item(WikiItem {
            name: "Ball".to_owned(),
            ..WikiItem::default()
        });
        page.mark_clean();

        let picture = page.set_item_picture_from_file(&id, &source).unwrap();
        assert!(is_safe_picture_name(&picture));
        assert_eq!(
            page.book().items[0].picture.as_deref(),
            Some(picture.as_str())
        );
        assert!(root.join(&picture).is_file());
        assert!(page.is_dirty());
        page.mark_clean();

        let bad = temp.path().join("bad.png");
        fs::write(&bad, b"not an image").unwrap();
        assert!(page.set_item_picture_from_file(&id, &bad).is_err());
        assert!(!page.is_dirty());
        assert_eq!(
            page.book().items[0].picture.as_deref(),
            Some(picture.as_str())
        );
        assert!(!page.set_item_picture(&id, Some("../escape.png".to_owned())));
        assert!(!page.is_dirty());
    }

    #[test]
    fn normalization_retains_unknown_items_and_repairs_ids() {
        let mut page = ItemWikiPage::new();
        let mut book = ItemWikiBook {
            sections: vec!["Balls".to_owned(), "balls".to_owned(), String::new()],
            ..ItemWikiBook::default()
        };
        book.items.push(WikiItem {
            id: "same".to_owned(),
            name: "Poké Ball".to_owned(),
            section: "BALLS".to_owned(),
            ..WikiItem::default()
        });
        book.items.push(WikiItem {
            id: "same".to_owned(),
            name: "".to_owned(),
            section: "Misc".to_owned(),
            ..WikiItem::default()
        });
        page.set_book(book);
        assert_eq!(page.book().sections, ["Balls", "Misc"]);
        assert_eq!(page.book().items.len(), 2);
        assert_eq!(page.book().items[0].section, "Balls");
        assert_eq!(page.book().items[1].section, "Misc");
        assert_ne!(page.book().items[0].id, page.book().items[1].id);
        assert_eq!(page.book().items[1].display_name(), UNNAMED_ITEM_LABEL);
    }

    #[test]
    fn ui_smoke_render_is_headless_and_does_not_save() {
        let mut page = ItemWikiPage::new();
        page.create_section("General").unwrap();
        page.new_item();
        let context = egui::Context::default();
        let mut output = context.run_ui(egui::RawInput::default(), |ui| page.ui(ui));
        output.textures_delta.clear();
        assert!(page.store().is_none());
        assert!(page.is_dirty());
    }
}
