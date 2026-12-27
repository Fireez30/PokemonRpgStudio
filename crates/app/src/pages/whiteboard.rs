//! Interactive, cell-based whiteboard for the Tools section.
//!
//! The core model owns persistence geometry: every item is stored in a
//! [`BoardCell`] and its coordinates are relative to that cell. This module
//! owns only the egui interaction state, image caches, and the optional export
//! rasterizer. Errors are rendered by the page itself, not StudioApp.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use egui::{
    Align2, Color32, ColorImage, Context, CursorIcon, FontId, Painter, Pos2, Rect, Response,
    RichText, Sense, Shape, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2, pos2,
    vec2,
};
use fontdue::layout::{CoordinateSystem, Layout, LayoutSettings, TextStyle};
use fontdue::{Font, FontSettings};
use image::{DynamicImage, ImageFormat, RgbaImage};
use pokemon_rpg_studio_core::models::{
    BoardCell, BoardItem, BoardItemKind, BoardPoint, BoardRect, Whiteboard,
};
use tiny_skia::{
    FillRule, FilterQuality, LineCap, LineJoin, Mask, Paint, PathBuilder, Pixmap, PixmapPaint,
    PremultipliedColorU8, Shader, Transform,
};

const MAX_UNDO: usize = 100;
const MIN_ZOOM: f32 = 0.1;
const MAX_ZOOM: f32 = 8.0;
const HANDLE_SIZE: f32 = 12.0;
const EXPORT_MARGIN: f64 = 24.0;
const MAX_EXPORT_SIDE: f64 = 8000.0;
const MAX_IMAGE_SIDE: u32 = 16_384;

type SharedImageBytes = Arc<Vec<u8>>;
type ImageCacheEntry = Result<Option<SharedImageBytes>, String>;
type ImageSource = (String, SharedImageBytes);
type ImageSourceResult = Result<Option<ImageSource>, String>;

const BOARD_COLOR: Color32 = Color32::from_rgb(251, 250, 247);
const GUTTER_COLOR: Color32 = Color32::from_rgb(228, 225, 217);
const CELL_LINE_COLOR: Color32 = Color32::from_rgb(168, 162, 150);
const GRID_COLOR: Color32 = Color32::from_rgba_unmultiplied_const(0, 0, 0, 30);
const ACCENT_COLOR: Color32 = Color32::from_rgb(124, 77, 219);
const MISSING_COLOR: Color32 = Color32::from_rgba_unmultiplied_const(136, 136, 136, 48);

const PALETTE: [&str; 10] = [
    "#1d1d1d", "#868e96", "#ffffff", "#e03131", "#f08c00", "#fab005", "#2f9e44", "#1971c2",
    "#7048e8", "#8d5524",
];
const CELL_SIZES: [f64; 4] = [250.0, 500.0, 800.0, 1200.0];

/// The active drawing instrument.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoardTool {
    Select,
    #[default]
    Pen,
    Eraser,
    Line,
    Arrow,
    Rectangle,
    Ellipse,
    Text,
}

impl BoardTool {
    const ALL: [Self; 8] = [
        Self::Select,
        Self::Pen,
        Self::Eraser,
        Self::Line,
        Self::Arrow,
        Self::Rectangle,
        Self::Ellipse,
        Self::Text,
    ];

    fn glyph(self) -> &'static str {
        match self {
            Self::Select => "↖",
            Self::Pen => "✏",
            Self::Eraser => "⌫",
            Self::Line => "╱",
            Self::Arrow => "➜",
            Self::Rectangle => "▭",
            Self::Ellipse => "◯",
            Self::Text => "T",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::Pen => "Pen",
            Self::Eraser => "Eraser",
            Self::Line => "Line",
            Self::Arrow => "Arrow",
            Self::Rectangle => "Rectangle",
            Self::Ellipse => "Ellipse",
            Self::Text => "Text",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Select => {
                "Click to select; drag to move (including between cells); drag the corner handle to resize; double-click text to edit; drag an empty cell onto another to swap them."
            }
            Self::Pen => "Drag to draw freely. A click makes a dot.",
            Self::Eraser => "Click or drag over items to erase them.",
            Self::Line => {
                "Drag to draw a line. Shift snaps to horizontal, vertical, or 45° diagonals."
            }
            Self::Arrow => "Drag to draw an arrow. Shift snaps its direction.",
            Self::Rectangle => "Drag to draw a rectangle. Shift makes a square.",
            Self::Ellipse => "Drag to draw an ellipse. Shift makes a circle.",
            Self::Text => {
                "Click inside a cell to add text. Double-click existing text with Select to edit it."
            }
        }
    }
}

/// A resolver supplied by the core integration for `BoardItem::image_file`.
pub type ImageResolver = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync + 'static>;
/// A resolver supplied by game data for a Pokémon species name. Without one,
/// tokens remain visible as labeled fallbacks.
pub type PokemonSpriteResolver = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync + 'static>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ItemId {
    cell: i32,
    item: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DragMode {
    #[default]
    None,
    Pan,
    Draw,
    Shape,
    Move,
    Resize,
    Erase,
    MoveCell,
}

struct DragState {
    mode: DragMode,
    button: Option<egui::PointerButton>,
    start_screen: Pos2,
    last_screen: Pos2,
    start_board: BoardPoint,
    last_board: BoardPoint,
    cell: i32,
    drop_target: i32,
    draft: Option<BoardItem>,
    selection: Option<ItemId>,
    selection_before: Option<ItemId>,
    before: Option<Whiteboard>,
    changed: bool,
    pan_offset: Vec2,
    resize_from: BoardRect,
    resize_original: Option<BoardItem>,
}

impl Default for DragState {
    fn default() -> Self {
        Self {
            mode: DragMode::None,
            button: None,
            start_screen: Pos2::ZERO,
            last_screen: Pos2::ZERO,
            start_board: BoardPoint::default(),
            last_board: BoardPoint::default(),
            cell: -1,
            drop_target: -1,
            draft: None,
            selection: None,
            selection_before: None,
            before: None,
            changed: false,
            pan_offset: Vec2::ZERO,
            resize_from: BoardRect::default(),
            resize_original: None,
        }
    }
}

#[derive(Clone)]
struct TextEditor {
    cell: i32,
    at: BoardPoint,
    existing: Option<ItemId>,
    buffer: String,
    color: Color32,
    font_size: f64,
}

/// The complete Tools > Whiteboard page.
///
/// `board_mut` records a conservative undo snapshot before returning the
/// mutable reference and marks the page dirty. Call `mark_saved` after a store
/// write, or `take_dirty` when polling for changes.
pub struct WhiteboardPage {
    board: Whiteboard,
    dirty: bool,
    tool: BoardTool,
    selected_color: Color32,
    selected_thickness: f64,
    filled: bool,
    selected: Option<ItemId>,
    active_cell: i32,
    undo: Vec<Whiteboard>,
    redo: Vec<Whiteboard>,
    drag: DragState,
    zoom: f32,
    offset: Vec2,
    view_initialized: bool,
    fit_requested: bool,
    last_canvas_size: Vec2,
    error_message: Option<String>,
    status_message: Option<String>,
    text_editor: Option<TextEditor>,
    pending_grid_resize: Option<(i32, i32)>,
    pending_clear_all: bool,
    pokemon_names: Vec<String>,
    pokemon_to_add: String,
    image_directory: Option<PathBuf>,
    image_resolver: Option<ImageResolver>,
    pokemon_resolver: Option<PokemonSpriteResolver>,
    image_bytes: HashMap<String, ImageCacheEntry>,
    textures: HashMap<String, Result<TextureHandle, String>>,
}

impl Default for WhiteboardPage {
    fn default() -> Self {
        Self::new()
    }
}

impl WhiteboardPage {
    /// Create an empty, normalized three-by-two board with the pen selected.
    pub fn new() -> Self {
        let mut board = Whiteboard::default();
        board.normalize();
        Self {
            board,
            dirty: false,
            tool: BoardTool::Pen,
            selected_color: parse_hex(PALETTE[0]),
            selected_thickness: 4.0,
            filled: false,
            selected: None,
            active_cell: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            drag: DragState::default(),
            zoom: 1.0,
            offset: vec2(40.0, 40.0),
            view_initialized: false,
            fit_requested: false,
            last_canvas_size: Vec2::ZERO,
            error_message: None,
            status_message: None,
            text_editor: None,
            pending_grid_resize: None,
            pending_clear_all: false,
            pokemon_names: Vec::new(),
            pokemon_to_add: String::new(),
            image_directory: None,
            image_resolver: None,
            pokemon_resolver: None,
            image_bytes: HashMap::new(),
            textures: HashMap::new(),
        }
    }

    /// The persisted core model.
    pub fn board(&self) -> &Whiteboard {
        &self.board
    }

    /// Mutably access the model, recording an undo snapshot and setting the
    /// dirty flag. The snapshot is conservative: even a read-only mutable
    /// borrow may create one history entry.
    pub fn board_mut(&mut self) -> &mut Whiteboard {
        self.checkpoint();
        self.dirty = true;
        &mut self.board
    }

    /// Replace the model, normalize its cells, and reset gesture/selection
    /// state. The replacement is considered unsaved until `mark_saved`.
    pub fn set_board(&mut self, mut board: Whiteboard) {
        board.normalize();
        self.board = board;
        self.dirty = true;
        self.selected = None;
        self.active_cell = 0;
        self.undo.clear();
        self.redo.clear();
        self.drag = DragState::default();
        self.text_editor = None;
        self.pending_grid_resize = None;
        self.pending_clear_all = false;
        self.view_initialized = false;
        self.fit_requested = true;
        self.clear_image_cache();
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }
    pub fn dirty(&self) -> bool {
        self.is_dirty()
    }
    pub fn mark_saved(&mut self) {
        self.dirty = false;
    }
    pub fn mark_clean(&mut self) {
        self.mark_saved();
    }
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// Save the current model as an undo checkpoint without changing it.
    pub fn checkpoint(&mut self) {
        self.undo.push(self.board.clone());
        if self.undo.len() > MAX_UNDO {
            let excess = self.undo.len() - MAX_UNDO;
            self.undo.drain(0..excess);
        }
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.board.clone());
        self.board.copy_from(&snapshot);
        self.after_history_restore();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.board.clone());
        self.board.copy_from(&snapshot);
        self.after_history_restore();
        true
    }

    fn after_history_restore(&mut self) {
        self.board.normalize();
        self.selected = None;
        self.drag = DragState::default();
        self.text_editor = None;
        self.active_cell = if self.board.cells.is_empty() {
            0
        } else {
            self.active_cell.clamp(0, self.board.cells.len() as i32 - 1)
        };
        self.pending_grid_resize = None;
        self.pending_clear_all = false;
        self.dirty = true;
        self.fit_requested = true;
    }

    pub fn selected_tool(&self) -> BoardTool {
        self.tool
    }

    pub fn set_tool(&mut self, tool: BoardTool) {
        if self.tool == tool {
            return;
        }
        self.cancel_drag();
        self.tool = tool;
        if tool != BoardTool::Select {
            self.selected = None;
        }
    }

    pub fn active_cell(&self) -> i32 {
        self.active_cell
    }
    pub fn set_active_cell(&mut self, cell: i32) {
        if cell >= 0 && cell < self.board.cells.len() as i32 {
            self.active_cell = cell;
        }
    }
    pub fn selected_item(&self) -> Option<&BoardItem> {
        self.selected.and_then(|id| self.item(id))
    }
    pub fn error_message(&self) -> Option<&str> {
        self.error_message.as_deref()
    }

    /// Add an item in cell-local coordinates. Invalid cells are rejected
    /// without creating a history entry.
    pub fn add_item(&mut self, cell: i32, item: BoardItem) -> bool {
        self.add_item_inner(cell, item, false).is_some()
    }

    fn add_item_inner(&mut self, cell: i32, item: BoardItem, select: bool) -> Option<ItemId> {
        if cell < 0 || cell >= self.board.cells.len() as i32 {
            return None;
        }
        self.checkpoint();
        let cell_usize = cell as usize;
        self.board.cells[cell_usize].items.push(item);
        let id = ItemId {
            cell,
            item: self.board.cells[cell_usize].items.len() as i32 - 1,
        };
        self.active_cell = cell;
        if select {
            self.selected = Some(id);
        }
        self.dirty = true;
        Some(id)
    }

    pub fn delete_selected(&mut self) -> bool {
        let Some(id) = self.selected else {
            return false;
        };
        if !self.valid_id(id) {
            self.selected = None;
            return false;
        }
        self.checkpoint();
        self.board.cells[id.cell as usize]
            .items
            .remove(id.item as usize);
        self.adjust_selection_after_removal(id.cell, id.item);
        self.dirty = true;
        true
    }

    pub fn bring_selected_to_front(&mut self) -> bool {
        self.reorder_selected(true)
    }
    pub fn send_selected_to_back(&mut self) -> bool {
        self.reorder_selected(false)
    }

    fn reorder_selected(&mut self, to_front: bool) -> bool {
        let Some(id) = self.selected else {
            return false;
        };
        if !self.valid_id(id) {
            self.selected = None;
            return false;
        }
        if self.board.cells[id.cell as usize].items.len() <= 1 {
            return false;
        }
        self.checkpoint();
        let items = &mut self.board.cells[id.cell as usize].items;
        let item = items.remove(id.item as usize);
        if to_front {
            items.push(item);
            self.selected = Some(ItemId {
                cell: id.cell,
                item: items.len() as i32 - 1,
            });
        } else {
            items.insert(0, item);
            self.selected = Some(ItemId {
                cell: id.cell,
                item: 0,
            });
        }
        self.dirty = true;
        true
    }

    pub fn clear_cell(&mut self, cell: i32) -> bool {
        if cell < 0 || cell >= self.board.cells.len() as i32 {
            return false;
        }
        if self.board.cells[cell as usize].items.is_empty() {
            return false;
        }
        self.checkpoint();
        self.board.cells[cell as usize].items.clear();
        if self.selected.is_some_and(|id| id.cell == cell) {
            self.selected = None;
        }
        self.dirty = true;
        true
    }

    pub fn clear_all(&mut self) -> bool {
        if self.board.all_items().next().is_none() {
            return false;
        }
        self.checkpoint();
        for cell in &mut self.board.cells {
            *cell = BoardCell::default();
        }
        self.selected = None;
        self.dirty = true;
        true
    }

    pub fn set_pokemon_names<I, S>(&mut self, names: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.pokemon_names = names.into_iter().map(Into::into).collect();
    }
    pub fn pokemon_names(&self) -> &[String] {
        &self.pokemon_names
    }

    pub fn set_pokemon_sprite_resolver<F>(&mut self, resolver: F)
    where
        F: Fn(&str) -> Option<PathBuf> + Send + Sync + 'static,
    {
        self.pokemon_resolver = Some(Arc::new(resolver));
        self.clear_image_cache();
    }
    pub fn clear_pokemon_sprite_resolver(&mut self) {
        self.pokemon_resolver = None;
        self.clear_image_cache();
    }
    pub fn resolve_pokemon_sprite(&self, name: &str) -> Option<PathBuf> {
        self.pokemon_resolver
            .as_ref()
            .and_then(|resolver| resolver(name))
    }
    pub fn set_image_resolver<F>(&mut self, resolver: F)
    where
        F: Fn(&str) -> Option<PathBuf> + Send + Sync + 'static,
    {
        self.image_resolver = Some(Arc::new(resolver));
        self.clear_image_cache();
    }
    pub fn clear_image_resolver(&mut self) {
        self.image_resolver = None;
        self.clear_image_cache();
    }

    /// Configure a store `images` directory. Imported files are copied into
    /// it under a UUID filename and only that filename is stored in the item.
    pub fn set_image_directory(&mut self, directory: impl Into<PathBuf>) {
        self.image_directory = Some(directory.into());
        self.clear_image_cache();
    }
    pub fn clear_image_directory(&mut self) {
        self.image_directory = None;
        self.clear_image_cache();
    }
    pub fn image_directory(&self) -> Option<&Path> {
        self.image_directory.as_deref()
    }
    pub fn clear_image_cache(&mut self) {
        self.image_bytes.clear();
        self.textures.clear();
    }

    /// Add a Pokémon token to the active cell. If a name list has been
    /// supplied, the name must match one entry case-insensitively.
    pub fn add_pokemon_token(&mut self, name: impl Into<String>) -> Result<(), String> {
        let requested = name.into();
        let requested = requested.trim();
        if requested.is_empty() {
            return Err("Pick a Pokémon name first.".to_owned());
        }
        let canonical = if self.pokemon_names.is_empty() {
            requested.to_owned()
        } else {
            self.pokemon_names
                .iter()
                .find(|candidate| candidate.eq_ignore_ascii_case(requested))
                .cloned()
                .ok_or_else(|| format!("Unknown Pokémon species: {requested}"))?
        };
        let size = (self.board.grid_size * 2.0)
            .min(self.board.cell_size * 0.9)
            .max(4.0);
        let item = BoardItem {
            kind: BoardItemKind::Image,
            pokemon: Some(canonical),
            width: size,
            height: size,
            ..BoardItem::default()
        };
        let cell = self.active_cell.max(0);
        self.add_centered_item(cell, item, size, size)?;
        self.tool = BoardTool::Select;
        Ok(())
    }

    /// Decode and add an image from a path. Public for native dialog callers
    /// and for store/integration tests.
    pub fn import_image_path(&mut self, path: impl AsRef<Path>) -> Result<(), String> {
        let path = path.as_ref();
        let bytes = std::fs::read(path)
            .map_err(|error| format!("Could not read image {}: {error}", path.display()))?;
        let decoded = decode_image_bytes(&bytes)
            .map_err(|error| format!("Could not decode image {}: {error}", path.display()))?;
        let (width, height) = (decoded.width() as f64, decoded.height() as f64);
        let bytes = Arc::new(bytes);
        let stored_name = if let Some(directory) = self.image_directory.clone() {
            std::fs::create_dir_all(&directory).map_err(|error| {
                format!(
                    "Could not create image directory {}: {error}",
                    directory.display()
                )
            })?;
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or("png")
                .to_ascii_lowercase();
            let name = format!("{}.{}", uuid::Uuid::new_v4().simple(), extension);
            let destination = directory.join(&name);
            std::fs::write(&destination, bytes.as_slice()).map_err(|error| {
                format!(
                    "Could not import image into {}: {error}",
                    destination.display()
                )
            })?;
            name
        } else {
            // Without a store directory, retain a directly resolvable source
            // path. A later store integration can replace this policy.
            std::fs::canonicalize(path)
                .unwrap_or_else(|_| path.to_path_buf())
                .to_string_lossy()
                .into_owned()
        };
        let scale = (self.board.cell_size * 0.95 / width.max(height)).min(1.0);
        let width = (width * scale).max(4.0);
        let height = (height * scale).max(4.0);
        let item = BoardItem {
            kind: BoardItemKind::Image,
            image_file: Some(stored_name.clone()),
            width,
            height,
            ..BoardItem::default()
        };
        let key = image_file_key(&stored_name);
        self.image_bytes.insert(key.clone(), Ok(Some(bytes)));
        self.textures.remove(&key);
        let cell = self.active_cell.max(0);
        self.add_centered_item(cell, item, width, height)?;
        self.tool = BoardTool::Select;
        self.status_message = Some(if self.image_directory.is_some() {
            format!("Imported image into cell {}.", cell + 1)
        } else {
            format!(
                "Imported image into cell {} from its source path; configure an image directory for portable store persistence.",
                cell + 1
            )
        });
        self.error_message = None;
        Ok(())
    }

    fn add_centered_item(
        &mut self,
        cell: i32,
        mut item: BoardItem,
        width: f64,
        height: f64,
    ) -> Result<ItemId, String> {
        if cell < 0 || cell >= self.board.cells.len() as i32 {
            return Err("The active cell no longer exists.".to_owned());
        }
        item.x = (self.board.cell_size - width) / 2.0;
        item.y = (self.board.cell_size - height) / 2.0;
        item.width = width;
        item.height = height;
        self.add_item_inner(cell, item, true)
            .ok_or_else(|| "The active cell no longer exists.".to_owned())
    }

    /// Render the complete board without selection/view overlays. The result
    /// includes a 24-unit margin and is capped at 8000 px on its longest side.
    pub fn render_png(&mut self) -> Result<RgbaImage, String> {
        let mut board = self.board.clone();
        board.normalize();
        let mut images = HashMap::new();
        for (cell_index, cell) in board.cells.iter().enumerate() {
            for (item_index, item) in cell.items.iter().enumerate() {
                if item.kind != BoardItemKind::Image {
                    continue;
                }
                if let Some((_, bytes)) = self.image_source(item)? {
                    let decoded = decode_image_bytes(&bytes).map_err(|error| {
                        format!("Could not export image in cell {}: {error}", cell_index + 1)
                    })?;
                    images.insert((cell_index, item_index), decoded);
                }
            }
        }
        let font_bytes = default_font_bytes()?;
        rasterize_board(&board, &images, &font_bytes)
    }

    pub fn png_bytes(&mut self) -> Result<Vec<u8>, String> {
        let image = self.render_png()?;
        let mut cursor = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image)
            .write_to(&mut cursor, ImageFormat::Png)
            .map_err(|error| format!("Could not encode whiteboard PNG: {error}"))?;
        Ok(cursor.into_inner())
    }

    pub fn export_png(&mut self, path: impl AsRef<Path>) -> Result<(), String> {
        let path = path.as_ref();
        let image = self.render_png()?;
        image
            .save_with_format(path, ImageFormat::Png)
            .map_err(|error| format!("Could not save whiteboard PNG {}: {error}", path.display()))
    }

    /// Draw the page using the stable API used by `app.rs`.
    pub fn ui(&mut self, ui: &mut Ui) {
        self.board.normalize();
        self.show_toolbar(ui);
        self.show_confirmations(ui);
        self.show_messages(ui);
        let available = ui.available_size();
        // The shell hosts pages in a vertical ScrollArea, whose content UI
        // can report infinite remaining height. Never allocate an infinite
        // canvas; use a useful fixed height in that case.
        let canvas_width = if available.x.is_finite() {
            available.x.max(280.0)
        } else {
            800.0
        };
        let canvas_height = if available.y.is_finite() {
            available.y.max(180.0)
        } else {
            480.0
        };
        let canvas_size = vec2(canvas_width, canvas_height);
        let (canvas_rect, response) = ui.allocate_exact_size(canvas_size, Sense::click_and_drag());
        self.last_canvas_size = canvas_rect.size();
        self.handle_canvas_input(ui, &response, canvas_rect);
        self.paint_canvas(ui, canvas_rect);
        self.show_status_line(ui);
        self.show_text_editor(ui.ctx());
    }

    fn show_toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for tool in BoardTool::ALL {
                if ui
                    .add(
                        egui::Button::new(RichText::new(tool.glyph()).size(17.0))
                            .selected(self.tool == tool),
                    )
                    .on_hover_text(format!("{} — {}", tool.label(), tool.hint()))
                    .clicked()
                {
                    self.set_tool(tool);
                }
            }
            ui.separator();
            for hex in PALETTE {
                let color = parse_hex(hex);
                if ui
                    .add(
                        egui::Button::new(RichText::new("●").size(18.0).color(color))
                            .selected(color == self.selected_color),
                    )
                    .on_hover_text(format!("Color {hex}; also changes the selected item"))
                    .clicked()
                {
                    self.selected_color = color;
                    self.apply_color_to_selection();
                }
            }
            let mut custom_color = self.selected_color;
            if ui
                .color_edit_button_srgba(&mut custom_color)
                .on_hover_text("Custom color")
                .changed()
            {
                self.selected_color = custom_color;
                self.apply_color_to_selection();
            }
            ui.separator();
            for (label, thickness) in [("Thin", 2.0), ("Medium", 4.0), ("Thick", 8.0)] {
                if ui
                    .selectable_label((self.selected_thickness - thickness).abs() < 0.01, label)
                    .clicked()
                {
                    self.selected_thickness = thickness;
                    self.apply_thickness_to_selection();
                }
            }
            let mut thickness = self.selected_thickness;
            if ui
                .add(
                    egui::DragValue::new(&mut thickness)
                        .range(1.0..=64.0)
                        .speed(0.5)
                        .suffix(" px"),
                )
                .on_hover_text("Thickness; also changes the selected stroke or shape")
                .changed()
            {
                self.selected_thickness = thickness;
                self.apply_thickness_to_selection();
            }
            let mut filled = self.filled;
            if ui.checkbox(&mut filled, "Fill").changed() {
                self.filled = filled;
                self.apply_fill_to_selection();
            }
            let mut show_grid = self.board.show_grid;
            if ui.checkbox(&mut show_grid, "Fine grid").changed() {
                self.checkpoint();
                self.board.show_grid = show_grid;
                self.dirty = true;
            }
            let mut grid_size = self.board.grid_size;
            if ui
                .add(
                    egui::DragValue::new(&mut grid_size)
                        .range(4.0..=1000.0)
                        .speed(1.0)
                        .suffix(" grid"),
                )
                .on_hover_text("Fine-grid spacing in board units")
                .changed()
            {
                self.checkpoint();
                self.board.grid_size = grid_size.max(4.0);
                self.dirty = true;
            }
            ui.separator();
            if ui
                .add_enabled(self.can_undo(), egui::Button::new("↶ Undo"))
                .on_hover_text("Undo (Ctrl+Z)")
                .clicked()
            {
                self.undo();
            }
            if ui
                .add_enabled(self.can_redo(), egui::Button::new("↷ Redo"))
                .on_hover_text("Redo (Ctrl+Y or Ctrl+Shift+Z)")
                .clicked()
            {
                self.redo();
            }
        });

        ui.horizontal_wrapped(|ui| {
            let has_selection = self.selected.is_some_and(|id| self.valid_id(id));
            if ui
                .add_enabled(has_selection, egui::Button::new("To front"))
                .clicked()
            {
                self.bring_selected_to_front();
            }
            if ui
                .add_enabled(has_selection, egui::Button::new("To back"))
                .clicked()
            {
                self.send_selected_to_back();
            }
            if ui
                .add_enabled(has_selection, egui::Button::new("Delete"))
                .on_hover_text("Delete the selected item (Delete/Backspace)")
                .clicked()
            {
                self.delete_selected();
            }
            ui.separator();
            ui.label("Grid");
            let mut columns = self.board.columns;
            if ui
                .add(egui::DragValue::new(&mut columns).range(1..=Whiteboard::MAX_CELLS))
                .on_hover_text("Columns")
                .changed()
            {
                self.request_grid_resize(self.board.rows, columns);
            }
            ui.label("×");
            let mut rows = self.board.rows;
            if ui
                .add(egui::DragValue::new(&mut rows).range(1..=Whiteboard::MAX_CELLS))
                .on_hover_text("Rows")
                .changed()
            {
                self.request_grid_resize(rows, self.board.columns);
            }
            let mut cell_size = self.board.cell_size;
            let mut cell_size_changed = false;
            egui::ComboBox::from_id_salt("whiteboard-cell-size")
                .selected_text(format!("{} cell", format_number(cell_size)))
                .show_ui(ui, |ui| {
                    for size in CELL_SIZES {
                        if ui
                            .selectable_label(
                                (cell_size - size).abs() < 0.01,
                                format!("{} units", format_number(size)),
                            )
                            .clicked()
                        {
                            cell_size = size;
                            cell_size_changed = true;
                        }
                    }
                });
            if cell_size_changed && (cell_size - self.board.cell_size).abs() > 0.01 {
                self.checkpoint();
                self.board.cell_size = cell_size;
                self.dirty = true;
                self.fit_requested = true;
            }
            if ui.button("Clear cell").clicked() {
                self.clear_cell(self.active_cell);
            }
            ui.separator();
            if ui
                .button("Fit")
                .on_hover_text("Show the whole grid")
                .clicked()
            {
                self.fit_requested = true;
            }
            if ui.button("−").on_hover_text("Zoom out").clicked() {
                self.zoom_by(1.0 / 1.15);
            }
            ui.label(format!("{}%", (self.zoom * 100.0).round() as i32));
            if ui.button("+").on_hover_text("Zoom in").clicked() {
                self.zoom_by(1.15);
            }
        });

        ui.horizontal_wrapped(|ui| {
            if ui.button("🖼 Image…").clicked() {
                let selected = rfd::FileDialog::new()
                    .set_title("Add an image to the whiteboard")
                    .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
                    .pick_file();
                if let Some(path) = selected
                    && let Err(error) = self.import_image_path(path) {
                        self.error_message = Some(error);
                        self.status_message = None;
                    }
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.pokemon_to_add)
                    .hint_text("Pokémon token…")
                    .desired_width(170.0),
            );
            if !self.pokemon_names.is_empty() {
                let names = self.pokemon_names.clone();
                let filter = self.pokemon_to_add.to_lowercase();
                let mut chosen = None;
                egui::ComboBox::from_id_salt("whiteboard-pokemon-species")
                    .selected_text("Species…")
                    .show_ui(ui, |ui| {
                        for name in names
                            .iter()
                            .filter(|name| {
                                filter.is_empty() || name.to_lowercase().contains(&filter)
                            })
                            .take(200)
                        {
                            if ui
                                .selectable_label(chosen.as_deref() == Some(name.as_str()), name)
                                .clicked()
                            {
                                chosen = Some(name.clone());
                                ui.close();
                            }
                        }
                    });
                if let Some(name) = chosen {
                    self.pokemon_to_add = name;
                }
            }
            if ui.button("Add token").clicked() {
                let name = self.pokemon_to_add.clone();
                if let Err(error) = self.add_pokemon_token(name) {
                    self.error_message = Some(error);
                    self.status_message = None;
                } else {
                    self.status_message = Some(if self.pokemon_resolver.is_some() {
                        "Pokémon token added with the configured sprite resolver.".to_owned()
                    } else {
                        "Pokémon token added as a labeled fallback; connect a sprite resolver for core artwork."
                            .to_owned()
                    });
                    self.error_message = None;
                }
            }
            if !self.pokemon_names.is_empty() {
                ui.label(format!("{} species", self.pokemon_names.len()))
                    .on_hover_text("Names supplied by the game-data integration");
            }
            ui.separator();
            if ui.button("Export PNG").clicked() {
                let selected = rfd::FileDialog::new()
                    .set_title("Export the whiteboard")
                    .set_file_name("whiteboard.png")
                    .add_filter("PNG", &["png"])
                    .save_file();
                if let Some(path) = selected {
                    match self.export_png(&path) {
                        Ok(()) => {
                            self.status_message = Some(format!("Exported {}", path.display()));
                            self.error_message = None;
                        }
                        Err(error) => {
                            self.error_message = Some(error);
                            self.status_message = None;
                        }
                    }
                }
            }
            if ui.button("Clear all").clicked()
                && self.board.all_items().next().is_some() {
                    self.pending_clear_all = true;
                }
        });
        ui.separator();
    }

    fn show_confirmations(&mut self, ui: &mut Ui) {
        if let Some((rows, columns)) = self.pending_grid_resize {
            let lost = self.board.items_outside(rows, columns);
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().warn_fg_color,
                    format!("Shrink the grid to {columns} × {rows}? {lost} item(s) in removed cells will be deleted (Undo can restore them)."));
                if ui.button("Resize and remove").clicked() {
                    self.pending_grid_resize = None;
                    self.apply_grid_resize(rows, columns);
                }
                if ui.button("Cancel").clicked() { self.pending_grid_resize = None; }
            });
        }
        if self.pending_clear_all {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().warn_fg_color,
                    "Remove everything from every cell? The grid remains; Undo can restore the items.");
                if ui.button("Clear everything").clicked() {
                    self.pending_clear_all = false;
                    self.clear_all();
                }
                if ui.button("Cancel").clicked() { self.pending_clear_all = false; }
            });
        }
    }

    fn show_messages(&mut self, ui: &mut Ui) {
        if let Some(error) = self.error_message.clone() {
            ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {error}"));
        }
        if let Some(status) = self.status_message.clone() {
            ui.colored_label(Color32::from_rgb(47, 158, 68), status);
        }
    }

    fn show_status_line(&mut self, ui: &mut Ui) {
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.small(self.tool.hint());
            ui.small(" · Wheel: zoom · Right/middle drag (or left outside the grid): pan · Ctrl+Z/Ctrl+Y: undo/redo · Delete: delete selection");
            if self.dirty { ui.small(" · Unsaved changes"); }
        });
    }

    fn show_text_editor(&mut self, ctx: &Context) {
        let Some(mut editor) = self.text_editor.take() else {
            return;
        };
        let mut open = true;
        let mut accept = false;
        let mut cancel = false;
        let title = if editor.existing.is_some() {
            "Edit whiteboard text"
        } else {
            "Add whiteboard text"
        };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut editor.buffer)
                        .desired_width(340.0)
                        .desired_rows(4)
                        .hint_text("Text"),
                );
                ui.horizontal(|ui| {
                    if ui.button("Accept").clicked() {
                        accept = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                    ui.small("Ctrl+Enter accepts");
                });
                if ui.input(|input| input.modifiers.command && input.key_pressed(egui::Key::Enter))
                {
                    accept = true;
                }
                if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
            });
        if !open {
            cancel = true;
        }
        if cancel {
            return;
        }
        if !accept {
            self.text_editor = Some(editor);
            return;
        }
        if editor.buffer.trim().is_empty() {
            self.error_message = Some("Text cannot be empty.".to_owned());
            self.text_editor = Some(editor);
            return;
        }
        let font_id = FontId::proportional(editor.font_size.max(6.0) as f32);
        let galley = ctx
            .fonts_mut(|fonts| fonts.layout_no_wrap(editor.buffer.clone(), font_id, editor.color));
        let width = (galley.size().x as f64).max(4.0);
        let height = (galley.size().y as f64).max(4.0);
        if let Some(id) = editor.existing {
            if self.valid_id(id) {
                self.checkpoint();
                let item = &mut self.board.cells[id.cell as usize].items[id.item as usize];
                item.text = Some(editor.buffer);
                item.color = color_to_hex(editor.color);
                item.font_size = editor.font_size;
                item.width = width;
                item.height = height;
                self.selected = Some(id);
                self.dirty = true;
            }
        } else {
            let item = BoardItem {
                kind: BoardItemKind::Text,
                color: color_to_hex(editor.color),
                text: Some(editor.buffer),
                font_size: editor.font_size,
                x: editor.at.x,
                y: editor.at.y,
                width,
                height,
                ..BoardItem::default()
            };
            if let Some(id) = self.add_item_inner(editor.cell, item, true) {
                self.selected = Some(id);
                self.tool = BoardTool::Select;
            }
        }
    }

    fn request_grid_resize(&mut self, rows: i32, columns: i32) {
        let rows = rows.clamp(1, Whiteboard::MAX_CELLS);
        let columns = columns.clamp(1, Whiteboard::MAX_CELLS);
        if rows == self.board.rows && columns == self.board.columns {
            return;
        }
        if self.board.items_outside(rows, columns) > 0 {
            self.pending_grid_resize = Some((rows, columns));
        } else {
            self.apply_grid_resize(rows, columns);
        }
    }

    fn apply_grid_resize(&mut self, rows: i32, columns: i32) {
        let rows = rows.clamp(1, Whiteboard::MAX_CELLS);
        let columns = columns.clamp(1, Whiteboard::MAX_CELLS);
        if rows == self.board.rows && columns == self.board.columns {
            return;
        }
        self.checkpoint();
        self.board.resize(rows, columns);
        self.selected = None;
        self.active_cell = self.active_cell.clamp(0, self.board.cells.len() as i32 - 1);
        self.dirty = true;
        self.fit_requested = true;
    }

    fn apply_color_to_selection(&mut self) {
        let Some(id) = self.selected else {
            return;
        };
        let Some(item) = self.item(id) else {
            return;
        };
        if item.kind == BoardItemKind::Image || item.color == color_to_hex(self.selected_color) {
            return;
        }
        let color = color_to_hex(self.selected_color);
        self.checkpoint();
        if let Some(item) = self.item_mut(id) {
            item.color = color;
            self.dirty = true;
        }
    }

    fn apply_thickness_to_selection(&mut self) {
        let Some(id) = self.selected else {
            return;
        };
        let Some(item) = self.item(id) else {
            return;
        };
        if matches!(item.kind, BoardItemKind::Image | BoardItemKind::Text)
            || (item.thickness - self.selected_thickness).abs() < 0.001
        {
            return;
        }
        let thickness = self.selected_thickness;
        self.checkpoint();
        if let Some(item) = self.item_mut(id) {
            item.thickness = thickness;
            self.dirty = true;
        }
    }

    fn apply_fill_to_selection(&mut self) {
        let Some(id) = self.selected else {
            return;
        };
        let Some(item) = self.item(id) else {
            return;
        };
        if !matches!(item.kind, BoardItemKind::Rectangle | BoardItemKind::Ellipse)
            || item.filled == self.filled
        {
            return;
        }
        let filled = self.filled;
        self.checkpoint();
        if let Some(item) = self.item_mut(id) {
            item.filled = filled;
            self.dirty = true;
        }
    }

    fn item(&self, id: ItemId) -> Option<&BoardItem> {
        if id.cell < 0 || id.item < 0 {
            return None;
        }
        self.board
            .cells
            .get(id.cell as usize)?
            .items
            .get(id.item as usize)
    }

    fn item_mut(&mut self, id: ItemId) -> Option<&mut BoardItem> {
        if id.cell < 0 || id.item < 0 {
            return None;
        }
        self.board
            .cells
            .get_mut(id.cell as usize)?
            .items
            .get_mut(id.item as usize)
    }

    fn valid_id(&self, id: ItemId) -> bool {
        self.item(id).is_some()
    }

    fn adjust_selection_after_removal(&mut self, cell: i32, item: i32) {
        self.selected = match self.selected {
            Some(selected) if selected.cell == cell && selected.item == item => None,
            Some(selected) if selected.cell == cell && selected.item > item => Some(ItemId {
                cell: selected.cell,
                item: selected.item - 1,
            }),
            other => other,
        };
    }

    fn begin_drag_change(&mut self) {
        if self.drag.changed {
            return;
        }
        let snapshot = self.board.clone();
        self.drag.before = Some(snapshot);
        self.drag.changed = true;
    }

    fn begin_drag(
        &mut self,
        mode: DragMode,
        button: egui::PointerButton,
        screen: Pos2,
        board: BoardPoint,
        cell: i32,
    ) {
        let selection_before = self.selected;
        self.drag = DragState {
            mode,
            button: Some(button),
            start_screen: screen,
            last_screen: screen,
            start_board: board,
            last_board: board,
            cell,
            selection_before,
            ..DragState::default()
        };
    }

    fn start_pan(&mut self, screen: Pos2, board: BoardPoint, button: egui::PointerButton) {
        self.begin_drag(DragMode::Pan, button, screen, board, -1);
        self.drag.pan_offset = self.offset;
    }

    fn cancel_drag(&mut self) {
        if self.drag.mode == DragMode::None {
            return;
        }
        let drag = std::mem::take(&mut self.drag);
        if let Some(before) = drag.before {
            self.board.copy_from(&before);
        }
        self.selected = drag.selection_before;
    }

    fn finish_drag(&mut self, commit: bool) {
        let drag = std::mem::take(&mut self.drag);
        if !commit {
            if let Some(before) = drag.before {
                self.board.copy_from(&before);
            }
            self.selected = drag.selection_before;
            return;
        }
        match drag.mode {
            DragMode::Draw | DragMode::Shape => {
                if let Some(draft) = drag.draft
                    && is_worth_keeping(&draft, self.zoom)
                    && drag.cell >= 0
                    && drag.cell < self.board.cells.len() as i32
                {
                    self.checkpoint();
                    self.board.cells[drag.cell as usize].items.push(draft);
                    self.active_cell = drag.cell;
                    self.dirty = true;
                }
            }
            DragMode::Move => {
                if drag.changed {
                    if drag.drop_target >= 0
                        && let Some(id) = drag.selection
                    {
                        let target = drag.drop_target;
                        if target < self.board.cells.len() as i32 && target != id.cell {
                            self.board.move_item_at(id.cell, id.item, target);
                            let new_index =
                                self.board.cells[target as usize].items.len() as i32 - 1;
                            self.selected = Some(ItemId {
                                cell: target,
                                item: new_index,
                            });
                            self.active_cell = target;
                        }
                    }
                    self.push_drag_history(drag.before);
                }
            }
            DragMode::Resize | DragMode::Erase => {
                if drag.changed {
                    self.push_drag_history(drag.before);
                }
            }
            DragMode::MoveCell => {
                if drag.drop_target >= 0
                    && drag.drop_target != drag.cell
                    && drag.drop_target < self.board.cells.len() as i32
                {
                    self.checkpoint();
                    self.board.swap_cells(drag.cell, drag.drop_target);
                    self.active_cell = drag.drop_target;
                    self.dirty = true;
                }
            }
            DragMode::None | DragMode::Pan => {}
        }
    }

    fn push_drag_history(&mut self, before: Option<Whiteboard>) {
        if let Some(before) = before {
            self.undo.push(before);
            if self.undo.len() > MAX_UNDO {
                let excess = self.undo.len() - MAX_UNDO;
                self.undo.drain(0..excess);
            }
            self.redo.clear();
            self.dirty = true;
        }
    }

    fn handle_canvas_input(&mut self, ui: &Ui, response: &Response, rect: Rect) {
        if !self.view_initialized || self.fit_requested {
            self.fit_view(rect.size());
        }
        self.handle_keyboard(ui, response);
        let pointer = ui.input(|input| input.pointer.interact_pos());
        let scroll = ui.input(|input| input.smooth_scroll_delta().y);
        if response.hovered() && scroll.abs() > 0.001 {
            if let Some(position) = pointer {
                self.zoom_at(1.15_f32.powf(scroll), position, rect);
            }
            // Do not let an enclosing ScrollArea pan at the same time.
            ui.input_mut(|input| input.smooth_scroll_delta = Vec2::ZERO);
        }
        let primary_pressed = ui.input(|input| input.pointer.primary_pressed());
        let secondary_pressed = ui.input(|input| input.pointer.secondary_pressed());
        let middle_pressed =
            ui.input(|input| input.pointer.button_pressed(egui::PointerButton::Middle));
        let primary_released = ui.input(|input| input.pointer.primary_released());
        let secondary_released = ui.input(|input| input.pointer.secondary_released());
        let middle_released =
            ui.input(|input| input.pointer.button_released(egui::PointerButton::Middle));
        let shift = ui.input(|input| input.modifiers.shift);

        if self.drag.mode != DragMode::None {
            let button = self.drag.button;
            let released = match button {
                Some(egui::PointerButton::Primary) => primary_released,
                Some(egui::PointerButton::Secondary) => secondary_released,
                Some(egui::PointerButton::Middle) => middle_released,
                _ => false,
            };
            if let Some(position) = pointer {
                // Include the release position as the final draft/move point.
                self.continue_drag(position, rect, shift);
            }
            if released {
                self.finish_drag(true);
            }
        } else if let Some(position) = pointer
            && rect.contains(position)
            && response.hovered()
        {
            if secondary_pressed {
                let board = self.screen_to_board(position, rect);
                self.start_pan(position, board, egui::PointerButton::Secondary);
                response.request_focus();
            } else if middle_pressed {
                let board = self.screen_to_board(position, rect);
                self.start_pan(position, board, egui::PointerButton::Middle);
                response.request_focus();
            } else if primary_pressed {
                response.request_focus();
                self.begin_primary(position, rect);
            }
        }
        if response.double_clicked()
            && self.drag.mode == DragMode::None
            && let Some(position) = pointer
        {
            self.try_edit_text_at(position, rect);
        }
        self.update_cursor(ui, response);
    }

    fn begin_primary(&mut self, screen: Pos2, rect: Rect) {
        let board_point = self.screen_to_board(screen, rect);
        if self.tool == BoardTool::Select
            && self
                .selection_handle_rect(rect)
                .is_some_and(|handle| handle.expand(3.0).contains(screen))
        {
            let id = self.selected.expect("handle implies selection");
            let original = self.item(id).cloned();
            let from = original.as_ref().map(BoardItem::bounds).unwrap_or_default();
            self.begin_drag(
                DragMode::Resize,
                egui::PointerButton::Primary,
                screen,
                board_point,
                id.cell,
            );
            self.drag.selection = Some(id);
            self.drag.resize_from = from;
            self.drag.resize_original = original;
            return;
        }
        let cell = self.board.cell_at(board_point);
        if cell < 0 {
            self.start_pan(screen, board_point, egui::PointerButton::Primary);
            return;
        }
        self.active_cell = cell;
        match self.tool {
            BoardTool::Select => {
                let local = self.board.to_local(cell, board_point);
                let hit = self
                    .board
                    .cells
                    .get(cell as usize)
                    .and_then(|data| data.hit_test_index(local, 4.0 / self.zoom as f64));
                if let Some(item_index) = hit {
                    let id = ItemId {
                        cell,
                        item: item_index as i32,
                    };
                    self.selected = Some(id);
                    self.begin_drag(
                        DragMode::Move,
                        egui::PointerButton::Primary,
                        screen,
                        board_point,
                        cell,
                    );
                    self.drag.selection = Some(id);
                } else {
                    self.selected = None;
                    self.begin_drag(
                        DragMode::MoveCell,
                        egui::PointerButton::Primary,
                        screen,
                        board_point,
                        cell,
                    );
                }
            }
            BoardTool::Eraser => {
                self.begin_drag(
                    DragMode::Erase,
                    egui::PointerButton::Primary,
                    screen,
                    board_point,
                    cell,
                );
                self.erase_at(board_point);
            }
            BoardTool::Text => {
                let local = self.board.to_local(cell, board_point);
                self.text_editor = Some(TextEditor {
                    cell,
                    at: local,
                    existing: None,
                    buffer: String::new(),
                    color: self.selected_color,
                    font_size: font_size_for_thickness(self.selected_thickness),
                });
            }
            BoardTool::Pen
            | BoardTool::Line
            | BoardTool::Arrow
            | BoardTool::Rectangle
            | BoardTool::Ellipse => {
                let local = self.board.to_local(cell, board_point);
                let kind = match self.tool {
                    BoardTool::Pen => BoardItemKind::Stroke,
                    BoardTool::Line => BoardItemKind::Line,
                    BoardTool::Arrow => BoardItemKind::Arrow,
                    BoardTool::Rectangle => BoardItemKind::Rectangle,
                    BoardTool::Ellipse => BoardItemKind::Ellipse,
                    _ => unreachable!(),
                };
                let mut item = BoardItem {
                    kind,
                    color: color_to_hex(self.selected_color),
                    thickness: self.selected_thickness,
                    filled: self.filled
                        && matches!(kind, BoardItemKind::Rectangle | BoardItemKind::Ellipse),
                    ..BoardItem::default()
                };
                let mode = if kind == BoardItemKind::Stroke {
                    item.points.push(local);
                    DragMode::Draw
                } else {
                    if item.uses_points() {
                        item.points = vec![local, local];
                    } else {
                        item.x = local.x;
                        item.y = local.y;
                    }
                    DragMode::Shape
                };
                self.begin_drag(
                    mode,
                    egui::PointerButton::Primary,
                    screen,
                    board_point,
                    cell,
                );
                self.drag.draft = Some(item);
            }
        }
    }

    fn continue_drag(&mut self, screen: Pos2, rect: Rect, shift: bool) {
        let board_point = self.screen_to_board(screen, rect);
        let mode = self.drag.mode;
        match mode {
            DragMode::Pan => self.offset = self.drag.pan_offset + (screen - self.drag.start_screen),
            DragMode::Draw => {
                let local = self.board.to_local(self.drag.cell, board_point);
                let zoom = self.zoom;
                if let Some(draft) = &mut self.drag.draft
                    && let Some(last) = draft.points.last()
                    && (local.x - last.x).abs() + (local.y - last.y).abs() >= 1.5 / zoom as f64
                {
                    draft.points.push(local);
                }
            }
            DragMode::Shape => {
                let cell = self.drag.cell;
                let start = self.board.to_local(cell, self.drag.start_board);
                let local = self.board.to_local(cell, board_point);
                if let Some(draft) = &mut self.drag.draft {
                    update_shape(draft, start, local, shift);
                }
            }
            DragMode::Move => {
                let dx = board_point.x - self.drag.last_board.x;
                let dy = board_point.y - self.drag.last_board.y;
                if dx != 0.0 || dy != 0.0 {
                    self.begin_drag_change();
                    if let Some(id) = self.drag.selection
                        && let Some(item) = self.item_mut(id)
                    {
                        item.move_by(dx, dy);
                    }
                }
                let target = self.board.cell_at(board_point);
                self.drag.drop_target =
                    if target >= 0 && self.drag.selection.is_some_and(|id| id.cell != target) {
                        target
                    } else {
                        -1
                    };
            }
            DragMode::Resize => {
                let cell = self.drag.cell;
                let local = self.board.to_local(cell, board_point);
                let original = self.drag.resize_original.clone();
                if let (Some(id), Some(original)) = (self.drag.selection, original) {
                    let keep_ratio = shift || original.kind == BoardItemKind::Image;
                    let resized =
                        resized_item(&original, local, keep_ratio, 8.0 / self.zoom as f64);
                    if resized != original {
                        self.begin_drag_change();
                        if let Some(item) = self.item_mut(id) {
                            *item = resized;
                        }
                    }
                }
            }
            DragMode::Erase => self.erase_at(board_point),
            DragMode::MoveCell => {
                let target = self.board.cell_at(board_point);
                self.drag.drop_target = if target >= 0 && target != self.drag.cell {
                    target
                } else {
                    -1
                };
            }
            DragMode::None => {}
        }
        self.drag.last_board = board_point;
        self.drag.last_screen = screen;
    }

    fn erase_at(&mut self, board_point: BoardPoint) {
        let cell = self.board.cell_at(board_point);
        if cell < 0 {
            return;
        }
        let local = self.board.to_local(cell, board_point);
        let hit = self
            .board
            .cells
            .get(cell as usize)
            .and_then(|data| data.hit_test_index(local, 6.0 / self.zoom as f64));
        if let Some(item_index) = hit {
            self.begin_drag_change();
            self.board.cells[cell as usize].items.remove(item_index);
            self.adjust_selection_after_removal(cell, item_index as i32);
        }
    }

    fn try_edit_text_at(&mut self, screen: Pos2, rect: Rect) {
        if self.tool != BoardTool::Select {
            return;
        }
        let board_point = self.screen_to_board(screen, rect);
        let cell = self.board.cell_at(board_point);
        if cell < 0 {
            return;
        }
        let local = self.board.to_local(cell, board_point);
        let hit = self
            .board
            .cells
            .get(cell as usize)
            .and_then(|data| data.hit_test_index(local, 4.0 / self.zoom as f64));
        let Some(item_index) = hit else {
            return;
        };
        let id = ItemId {
            cell,
            item: item_index as i32,
        };
        let Some(item) = self.item(id).cloned() else {
            return;
        };
        if item.kind != BoardItemKind::Text {
            return;
        }
        self.selected = Some(id);
        self.text_editor = Some(TextEditor {
            cell,
            at: BoardPoint::new(item.x, item.y),
            existing: Some(id),
            buffer: item.text.clone().unwrap_or_default(),
            color: parse_hex(&item.color),
            font_size: item.font_size,
        });
    }

    fn handle_keyboard(&mut self, ui: &Ui, response: &Response) {
        let escape = ui.input(|input| input.key_pressed(egui::Key::Escape));
        if escape && self.text_editor.is_none() {
            if self.drag.mode != DragMode::None {
                self.cancel_drag();
            } else {
                self.selected = None;
            }
            return;
        }
        if self.text_editor.is_some()
            || self.drag.mode != DragMode::None
            || !(response.has_focus() || response.hovered())
        {
            return;
        }
        let (command, shift, z, y, delete, backspace) = ui.input(|input| {
            (
                input.modifiers.command,
                input.modifiers.shift,
                input.key_pressed(egui::Key::Z),
                input.key_pressed(egui::Key::Y),
                input.key_pressed(egui::Key::Delete),
                input.key_pressed(egui::Key::Backspace),
            )
        });
        if command && z {
            if shift {
                self.redo();
            } else {
                self.undo();
            }
        } else if command && y {
            self.redo();
        } else if delete || backspace {
            self.delete_selected();
        }
    }

    fn update_cursor(&self, ui: &Ui, response: &Response) {
        if !response.hovered() && self.drag.mode == DragMode::None {
            return;
        }
        let cursor = match self.drag.mode {
            DragMode::Pan => CursorIcon::AllScroll,
            DragMode::Move | DragMode::MoveCell => CursorIcon::Move,
            DragMode::Resize => CursorIcon::Grab,
            DragMode::None => match self.tool {
                BoardTool::Select => CursorIcon::Default,
                BoardTool::Text => CursorIcon::Text,
                BoardTool::Eraser => CursorIcon::PointingHand,
                _ => CursorIcon::Crosshair,
            },
            _ => CursorIcon::Crosshair,
        };
        ui.ctx().set_cursor_icon(cursor);
    }

    fn screen_to_board(&self, screen: Pos2, rect: Rect) -> BoardPoint {
        BoardPoint::new(
            (screen.x - rect.min.x - self.offset.x) as f64 / self.zoom as f64,
            (screen.y - rect.min.y - self.offset.y) as f64 / self.zoom as f64,
        )
    }

    fn board_to_screen(&self, point: BoardPoint, rect: Rect) -> Pos2 {
        pos2(
            rect.min.x + self.offset.x + finite_f32(point.x) * self.zoom,
            rect.min.y + self.offset.y + finite_f32(point.y) * self.zoom,
        )
    }

    fn item_screen_bounds(&self, id: ItemId, rect: Rect) -> Option<Rect> {
        let item = self.item(id)?;
        let cell = self.board.cell_rect(id.cell);
        let bounds = item.bounds();
        let a = self.board_to_screen(BoardPoint::new(cell.x + bounds.x, cell.y + bounds.y), rect);
        let b = self.board_to_screen(
            BoardPoint::new(cell.x + bounds.right(), cell.y + bounds.bottom()),
            rect,
        );
        let padding = if item.uses_points() {
            finite_f32(item.thickness) * self.zoom * 0.5 + 4.0
        } else {
            4.0
        };
        Some(Rect::from_points(&[a, b]).expand(padding.max(0.0)))
    }

    fn selection_handle_rect(&self, rect: Rect) -> Option<Rect> {
        let selection = self.item_screen_bounds(self.selected?, rect)?;
        Some(Rect::from_center_size(
            pos2(selection.max.x, selection.max.y),
            Vec2::splat(HANDLE_SIZE),
        ))
    }

    fn fit_view(&mut self, size: Vec2) {
        self.last_canvas_size = size;
        self.view_initialized = true;
        self.fit_requested = false;
        let extent = self.board.extent();
        if size.x <= 1.0 || size.y <= 1.0 || extent.width <= 0.0 || extent.height <= 0.0 {
            self.zoom = 1.0;
            self.offset = vec2(40.0, 40.0);
            return;
        }
        let margin = 40.0;
        let width = extent.width.max(50.0) as f32;
        let height = extent.height.max(50.0) as f32;
        self.zoom = ((size.x - 2.0 * margin) / width)
            .min((size.y - 2.0 * margin) / height)
            .clamp(MIN_ZOOM, 4.0);
        self.offset = vec2(
            size.x / 2.0 - (extent.x + extent.width / 2.0) as f32 * self.zoom,
            size.y / 2.0 - (extent.y + extent.height / 2.0) as f32 * self.zoom,
        );
    }

    fn zoom_by(&mut self, factor: f32) {
        if self.last_canvas_size.x <= 0.0 || self.last_canvas_size.y <= 0.0 {
            self.fit_requested = true;
            return;
        }
        let center = pos2(self.last_canvas_size.x / 2.0, self.last_canvas_size.y / 2.0);
        let rect = Rect::from_min_size(Pos2::ZERO, self.last_canvas_size);
        self.zoom_at(factor, center, rect);
    }

    fn zoom_at(&mut self, factor: f32, screen: Pos2, rect: Rect) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let old_zoom = self.zoom;
        let new_zoom = (old_zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if (new_zoom - old_zoom).abs() < 0.00001 {
            return;
        }
        let local = screen - rect.min;
        self.offset = local - (local - self.offset) * (new_zoom / old_zoom);
        self.zoom = new_zoom;
        self.view_initialized = true;
    }

    fn paint_canvas(&mut self, ui: &Ui, rect: Rect) {
        let painter = ui.painter_at(rect).with_clip_rect(rect);
        painter.rect_filled(rect, 0.0, GUTTER_COLOR);
        let board = self.board.clone();
        let extent = board.extent();
        if let Some(extent_rect) = self.board_rect_screen(extent, rect) {
            painter.rect_filled(extent_rect, 0.0, BOARD_COLOR);
        }
        let drag_mode = self.drag.mode;
        let drag_cell = self.drag.cell;
        let drag_draft = self.drag.draft.clone();
        let drop_target = self.drag.drop_target;
        let floating = if drag_mode == DragMode::Move && self.drag.changed {
            self.drag.selection
        } else {
            None
        };

        for cell_index in 0..board.cells.len() {
            let cell_index_i32 = cell_index as i32;
            let cell_rect = board.cell_rect(cell_index_i32);
            let Some(screen_cell) = self.board_rect_screen(cell_rect, rect) else {
                continue;
            };
            if !screen_cell.intersects(rect) {
                continue;
            }
            let cell_painter = painter.with_clip_rect(screen_cell.intersect(rect));
            if board.show_grid && board.grid_size * self.zoom as f64 >= 6.0 {
                self.paint_fine_grid(&cell_painter, &board, cell_rect, rect);
            }
            for (item_index, item) in board.cells[cell_index].items.iter().enumerate() {
                let id = ItemId {
                    cell: cell_index_i32,
                    item: item_index as i32,
                };
                if floating == Some(id) {
                    continue;
                }
                self.paint_item(&cell_painter, item, cell_rect, rect);
            }
            if drag_cell == cell_index_i32
                && let Some(draft) = &drag_draft
            {
                self.paint_item(&cell_painter, draft, cell_rect, rect);
            }
            painter.rect_stroke(
                screen_cell,
                0.0,
                Stroke::new(1.5, CELL_LINE_COLOR),
                StrokeKind::Inside,
            );
        }
        if self.active_cell >= 0
            && self.active_cell < board.cells.len() as i32
            && let Some(active) = self.board_rect_screen(board.cell_rect(self.active_cell), rect)
        {
            painter.rect_stroke(
                active,
                0.0,
                Stroke::new(2.5, ACCENT_COLOR),
                StrokeKind::Inside,
            );
        }
        if drop_target >= 0
            && drop_target < board.cells.len() as i32
            && let Some(target) = self.board_rect_screen(board.cell_rect(drop_target), rect)
        {
            painter.rect_filled(
                target,
                0.0,
                Color32::from_rgba_unmultiplied(124, 77, 219, 32),
            );
            painter.rect_stroke(
                target,
                0.0,
                Stroke::new(3.0, ACCENT_COLOR),
                StrokeKind::Inside,
            );
        }
        if let Some(id) = floating
            && let Some(item) = self.item(id).cloned()
        {
            let cell = self.board.cell_rect(id.cell);
            let mut floating_painter = painter.clone();
            floating_painter.set_opacity(0.8);
            self.paint_item(&floating_painter, &item, cell, rect);
        }
        if let Some(id) = self.selected
            && let Some(selection) = self.item_screen_bounds(id, rect)
        {
            painter.rect_stroke(
                selection,
                0.0,
                Stroke::new(1.5, ACCENT_COLOR),
                StrokeKind::Outside,
            );
            let handle = Rect::from_center_size(
                pos2(selection.max.x, selection.max.y),
                Vec2::splat(HANDLE_SIZE),
            );
            painter.rect_filled(handle, 2.0, ACCENT_COLOR);
        }
    }

    fn board_rect_screen(&self, board_rect: BoardRect, rect: Rect) -> Option<Rect> {
        let a = self.board_to_screen(BoardPoint::new(board_rect.x, board_rect.y), rect);
        let b = self.board_to_screen(
            BoardPoint::new(board_rect.right(), board_rect.bottom()),
            rect,
        );
        let result = Rect::from_points(&[a, b]);
        (result.width() > 0.0 && result.height() > 0.0).then_some(result)
    }

    fn paint_fine_grid(&self, painter: &Painter, board: &Whiteboard, cell: BoardRect, rect: Rect) {
        let spacing = board.grid_size;
        if spacing <= 0.0 || !spacing.is_finite() {
            return;
        }
        let stroke = Stroke::new(1.0, GRID_COLOR);
        let mut x = 0.0;
        while x <= board.cell_size + 0.001 {
            let a = self.board_to_screen(BoardPoint::new(cell.x + x, cell.y), rect);
            let b = self.board_to_screen(BoardPoint::new(cell.x + x, cell.bottom()), rect);
            painter.line_segment([a, b], stroke);
            x += spacing;
        }
        let mut y = 0.0;
        while y <= board.cell_size + 0.001 {
            let a = self.board_to_screen(BoardPoint::new(cell.x, cell.y + y), rect);
            let b = self.board_to_screen(BoardPoint::new(cell.right(), cell.y + y), rect);
            painter.line_segment([a, b], stroke);
            y += spacing;
        }
    }

    fn paint_item(&mut self, painter: &Painter, item: &BoardItem, cell: BoardRect, rect: Rect) {
        let color = parse_hex(&item.color);
        let stroke = Stroke::new((finite_f32(item.thickness) * self.zoom).max(0.1), color);
        let point = |point: BoardPoint| {
            self.board_to_screen(BoardPoint::new(cell.x + point.x, cell.y + point.y), rect)
        };
        match item.kind {
            BoardItemKind::Stroke => {
                if item.points.is_empty() {
                    return;
                }
                if item.points.len() == 1 {
                    painter.circle_filled(
                        point(item.points[0]),
                        (finite_f32(item.thickness) * self.zoom * 0.5).max(0.5),
                        color,
                    );
                } else {
                    painter.line(item.points.iter().copied().map(point).collect(), stroke);
                }
            }
            BoardItemKind::Line | BoardItemKind::Arrow => {
                if item.points.len() < 2 {
                    return;
                }
                let a = point(item.points[0]);
                let b = point(item.points[1]);
                painter.line_segment([a, b], stroke);
                if item.kind == BoardItemKind::Arrow {
                    paint_egui_arrow_head(
                        painter,
                        a,
                        b,
                        color,
                        finite_f32(item.thickness),
                        self.zoom,
                    );
                }
            }
            BoardItemKind::Rectangle => {
                let bounds = item.bounds();
                let screen = Rect::from_points(&[
                    point(BoardPoint::new(bounds.x, bounds.y)),
                    point(BoardPoint::new(bounds.right(), bounds.bottom())),
                ]);
                let fill = if item.filled {
                    translucent(color, 0x60)
                } else {
                    Color32::TRANSPARENT
                };
                painter.rect(screen, 0.0, fill, stroke, StrokeKind::Inside);
            }
            BoardItemKind::Ellipse => {
                let bounds = item.bounds();
                let a = point(BoardPoint::new(bounds.x, bounds.y));
                let b = point(BoardPoint::new(bounds.right(), bounds.bottom()));
                let screen = Rect::from_points(&[a, b]);
                painter.add(egui::epaint::EllipseShape {
                    center: screen.center(),
                    radius: screen.size() * 0.5,
                    fill: if item.filled {
                        translucent(color, 0x60)
                    } else {
                        Color32::TRANSPARENT
                    },
                    stroke,
                    angle: 0.0,
                });
            }
            BoardItemKind::Text => {
                let text = item.text.as_deref().unwrap_or("");
                if !text.is_empty() {
                    painter.text(
                        point(BoardPoint::new(item.x, item.y)),
                        Align2::LEFT_TOP,
                        text,
                        FontId::proportional((finite_f32(item.font_size) * self.zoom).max(1.0)),
                        color,
                    );
                }
            }
            BoardItemKind::Image => {
                let bounds = item.bounds();
                let screen = Rect::from_points(&[
                    point(BoardPoint::new(bounds.x, bounds.y)),
                    point(BoardPoint::new(bounds.right(), bounds.bottom())),
                ]);
                match self.texture_for_item(painter.ctx(), item) {
                    Ok(texture) => {
                        painter.image(
                            texture.id(),
                            screen,
                            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                    Err(error) => {
                        if item.pokemon.is_none() && self.error_message.is_none() {
                            self.error_message = Some(error);
                        }
                        self.paint_image_fallback(painter, item, screen);
                    }
                }
            }
        }
    }

    fn paint_image_fallback(&self, painter: &Painter, item: &BoardItem, screen: Rect) {
        painter.rect_filled(screen, 3.0, MISSING_COLOR);
        painter.rect_stroke(
            screen,
            3.0,
            Stroke::new(1.0, CELL_LINE_COLOR),
            StrokeKind::Inside,
        );
        if let Some(name) = item.pokemon.as_deref() {
            let token_color = token_color(name);
            painter.circle(
                screen.center(),
                (screen.width().min(screen.height()) * 0.32).max(2.0),
                translucent(token_color, 0xD0),
                Stroke::new(1.0, Color32::WHITE),
            );
            let initial = name.chars().next().unwrap_or('?').to_string();
            painter.text(
                screen.center(),
                Align2::CENTER_CENTER,
                initial,
                FontId::proportional((screen.height() * 0.35).clamp(6.0, 64.0)),
                Color32::WHITE,
            );
            if screen.height() > 34.0 {
                painter.text(
                    pos2(screen.center().x, screen.max.y - 4.0),
                    Align2::CENTER_BOTTOM,
                    name,
                    FontId::proportional(11.0),
                    color_for_name(name),
                );
            }
        } else {
            painter.text(
                screen.center(),
                Align2::CENTER_CENTER,
                "Missing image",
                FontId::proportional(12.0),
                Color32::GRAY,
            );
        }
    }

    fn texture_for_item(
        &mut self,
        ctx: &Context,
        item: &BoardItem,
    ) -> Result<TextureHandle, String> {
        let Some((key, bytes)) = self.image_source(item)? else {
            return Err("No Pokémon sprite resolver is connected.".to_owned());
        };
        if let Some(cached) = self.textures.get(&key) {
            return cached.clone();
        }
        let result = decode_image_bytes(&bytes).and_then(|decoded| {
            let rgba = decoded.to_rgba8();
            let (width, height) = (rgba.width() as usize, rgba.height() as usize);
            let maximum = ctx.input(|input| input.max_texture_side);
            if width > maximum || height > maximum {
                return Err(format!(
                    "Image is {width}×{height}, exceeding egui's maximum texture side {maximum}."
                ));
            }
            let color = ColorImage::from_rgba_unmultiplied([width, height], rgba.as_raw());
            Ok(ctx.load_texture(format!("whiteboard:{key}"), color, TextureOptions::LINEAR))
        });
        self.textures.insert(key, result.clone());
        result
    }

    /// Return a stable cache key and encoded bytes for an image item.
    /// `Ok(None)` is the intentional unresolved-Pokémon-token case.
    fn image_source(&mut self, item: &BoardItem) -> ImageSourceResult {
        if item.kind != BoardItemKind::Image {
            return Ok(None);
        }
        let (key, path) = if let Some(file) = item.image_file.as_deref() {
            (image_file_key(file), self.resolve_image_path(file))
        } else if let Some(name) = item.pokemon.as_deref() {
            let Some(resolver) = self.pokemon_resolver.clone() else {
                return Ok(None);
            };
            let Some(path) = resolver(name) else {
                return Ok(None);
            };
            (format!("pokemon:{name}:{}", path.display()), Some(path))
        } else {
            return Ok(None);
        };
        if let Some(cached) = self.image_bytes.get(&key) {
            return match cached {
                Ok(Some(bytes)) => Ok(Some((key, bytes.clone()))),
                Ok(None) => Ok(None),
                Err(error) => Err(error.clone()),
            };
        }
        let result = match path {
            Some(path) => std::fs::read(&path)
                .map(|bytes| Some(Arc::new(bytes)))
                .map_err(|error| format!("Could not read image {}: {error}", path.display())),
            None => Err("The image path is empty or unsafe.".to_owned()),
        };
        self.image_bytes.insert(key.clone(), result.clone());
        match result {
            Ok(Some(bytes)) => Ok(Some((key, bytes))),
            Ok(None) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn resolve_image_path(&self, file: &str) -> Option<PathBuf> {
        if file.trim().is_empty() {
            return None;
        }
        if let Some(resolver) = &self.image_resolver
            && let Some(path) = resolver(file)
        {
            return Some(path);
        }
        let path = PathBuf::from(file);
        if path.is_absolute() {
            return Some(path);
        }
        // Store filenames must be plain names, not `../` traversal paths.
        if path.components().count() != 1
            || !matches!(path.components().next(), Some(Component::Normal(_)))
        {
            return None;
        }
        if let Some(directory) = &self.image_directory {
            Some(directory.join(path))
        } else {
            Some(path)
        }
    }
}

fn image_file_key(file: &str) -> String {
    format!("file:{file}")
}

fn finite_f32(value: f64) -> f32 {
    let converted = value as f32;
    if value.is_finite() && converted.is_finite() {
        converted
    } else {
        0.0
    }
}

fn parse_hex(hex: &str) -> Color32 {
    let value = hex.trim().trim_start_matches('#');
    let expanded = if value.len() == 3 || value.len() == 4 {
        value.chars().flat_map(|c| [c, c]).collect::<String>()
    } else {
        value.to_owned()
    };
    if expanded.len() != 6 && expanded.len() != 8 {
        return Color32::BLACK;
    }
    let channel = |range: std::ops::Range<usize>| {
        expanded
            .get(range)
            .and_then(|value| u8::from_str_radix(value, 16).ok())
            .unwrap_or(0)
    };
    let r = channel(0..2);
    let g = channel(2..4);
    let b = channel(4..6);
    let a = if expanded.len() == 8 {
        channel(6..8)
    } else {
        255
    };
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn color_to_hex(color: Color32) -> String {
    if color.a() == 255 {
        format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b())
    } else {
        format!(
            "#{:02x}{:02x}{:02x}{:02x}",
            color.r(),
            color.g(),
            color.b(),
            color.a()
        )
    }
}

fn translucent(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

fn font_size_for_thickness(thickness: f64) -> f64 {
    14.0 + thickness * 4.0
}

fn format_number(value: f64) -> String {
    if (value - value.round()).abs() < 0.001 {
        format!("{}", value.round() as i64)
    } else {
        format!("{value:.1}")
    }
}

fn token_color(name: &str) -> Color32 {
    let hash = name.as_bytes().iter().fold(0_u32, |hash, byte| {
        hash.wrapping_mul(33).wrapping_add(*byte as u32)
    });
    let colors = [
        Color32::from_rgb(25, 113, 194),
        Color32::from_rgb(112, 72, 232),
        Color32::from_rgb(47, 158, 68),
        Color32::from_rgb(224, 49, 49),
        Color32::from_rgb(240, 140, 0),
    ];
    colors[hash as usize % colors.len()]
}

fn color_for_name(name: &str) -> Color32 {
    token_color(name)
}

fn paint_egui_arrow_head(
    painter: &Painter,
    a: Pos2,
    b: Pos2,
    color: Color32,
    thickness: f32,
    zoom: f32,
) {
    let delta = b - a;
    let length = delta.length();
    if length < 0.001 {
        return;
    }
    let direction = delta / length;
    let normal = vec2(-direction.y, direction.x);
    let size = 12.0_f32.max(thickness * 4.0) * zoom;
    let back = b - direction * size;
    painter.add(Shape::convex_polygon(
        vec![b, back + normal * size * 0.5, back - normal * size * 0.5],
        color,
        Stroke::new(0.0, Color32::TRANSPARENT),
    ));
}

fn update_shape(draft: &mut BoardItem, start: BoardPoint, mut end: BoardPoint, shift: bool) {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    if draft.uses_points() {
        if shift {
            let angle = (dy.atan2(dx) / (std::f64::consts::PI / 4.0)).round()
                * (std::f64::consts::PI / 4.0);
            let length = dx.hypot(dy);
            end = BoardPoint::new(
                start.x + angle.cos() * length,
                start.y + angle.sin() * length,
            );
        }
        if draft.points.len() >= 2 {
            draft.points[1] = end;
        }
        return;
    }
    if shift {
        let side = dx.abs().max(dy.abs());
        let sign = |value: f64| if value == 0.0 { 0.0 } else { value.signum() };
        end = BoardPoint::new(start.x + sign(dx) * side, start.y + sign(dy) * side);
    }
    let rect = BoardRect::from_points(start, end);
    draft.x = rect.x;
    draft.y = rect.y;
    draft.width = rect.width;
    draft.height = rect.height;
}

fn resized_item(
    original: &BoardItem,
    corner: BoardPoint,
    keep_ratio: bool,
    minimum: f64,
) -> BoardItem {
    let from = original.bounds();
    let mut width = (corner.x - from.x).max(minimum);
    let mut height = (corner.y - from.y).max(minimum);
    if keep_ratio && from.width > 0.0 && from.height > 0.0 {
        let scale = (width / from.width).max(height / from.height);
        width = from.width * scale;
        height = from.height * scale;
    }
    // Horizontal and vertical lines retain their zero dimension.
    if from.width == 0.0 {
        width = 0.0;
    }
    if from.height == 0.0 {
        height = 0.0;
    }
    let mut resized = original.clone();
    resized.resize(
        from,
        BoardRect::new(from.x, from.y, width.max(0.0), height.max(0.0)),
    );
    resized
}

fn is_worth_keeping(item: &BoardItem, zoom: f32) -> bool {
    if item.kind == BoardItemKind::Stroke {
        return !item.points.is_empty();
    }
    let bounds = item.bounds();
    let minimum = 3.0 / zoom.max(MIN_ZOOM) as f64;
    if item.uses_points() {
        bounds.width >= minimum || bounds.height >= minimum
    } else {
        bounds.width >= minimum && bounds.height >= minimum
    }
}

fn decode_image_bytes(bytes: &[u8]) -> Result<DynamicImage, String> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| format!("unknown or unsupported image format: {error}"))?;
    let decoded = reader
        .decode()
        .map_err(|error| format!("image decoding failed: {error}"))?;
    let (width, height) = (decoded.width(), decoded.height());
    if width == 0 || height == 0 {
        return Err("image has empty dimensions".to_owned());
    }
    if width > MAX_IMAGE_SIDE || height > MAX_IMAGE_SIDE {
        return Err(format!(
            "image dimensions {width}×{height} exceed the {MAX_IMAGE_SIDE}-pixel safety limit"
        ));
    }
    Ok(decoded)
}

fn default_font_bytes() -> Result<Vec<u8>, String> {
    let definitions = egui::FontDefinitions::default();
    definitions
        .font_data
        .get("Ubuntu-Light")
        .or_else(|| definitions.font_data.values().next())
        .map(|font| font.bytes().to_vec())
        .ok_or_else(|| "No bundled font is available for PNG text export.".to_owned())
}

// ---------------------------------------------------------------------------
// PNG rasterizer
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct RasterTransform {
    scale: f32,
    offset_x: f32,
    offset_y: f32,
}

impl RasterTransform {
    fn point(self, point: BoardPoint) -> (f32, f32) {
        (
            finite_f32(point.x) * self.scale + self.offset_x,
            finite_f32(point.y) * self.scale + self.offset_y,
        )
    }

    fn rect(self, rect: BoardRect) -> Option<tiny_skia::Rect> {
        let (ax, ay) = self.point(BoardPoint::new(rect.x, rect.y));
        let (bx, by) = self.point(BoardPoint::new(rect.right(), rect.bottom()));
        tiny_skia::Rect::from_ltrb(ax.min(bx), ay.min(by), ax.max(bx), ay.max(by))
    }
}

fn rasterize_board(
    board: &Whiteboard,
    images: &HashMap<(usize, usize), DynamicImage>,
    font_bytes: &[u8],
) -> Result<RgbaImage, String> {
    let font = Font::from_bytes(font_bytes, FontSettings::default())
        .map_err(|error| format!("Could not load the PNG export font: {error}"))?;
    let extent = board.extent();
    if !extent.width.is_finite()
        || !extent.height.is_finite()
        || extent.width <= 0.0
        || extent.height <= 0.0
    {
        return Err("The board has invalid dimensions for PNG export.".to_owned());
    }
    let area = BoardRect::new(
        extent.x - EXPORT_MARGIN,
        extent.y - EXPORT_MARGIN,
        extent.width + 2.0 * EXPORT_MARGIN,
        extent.height + 2.0 * EXPORT_MARGIN,
    );
    if !area.x.is_finite()
        || !area.y.is_finite()
        || !area.width.is_finite()
        || !area.height.is_finite()
        || area.width <= 0.0
        || area.height <= 0.0
    {
        return Err("The board margin has invalid dimensions for PNG export.".to_owned());
    }
    let scale = (MAX_EXPORT_SIDE / area.width.max(area.height)).min(1.0);
    let width = (area.width * scale).ceil().max(1.0) as u32;
    let height = (area.height * scale).ceil().max(1.0) as u32;
    let pixel_count = (width as u64)
        .checked_mul(height as u64)
        .ok_or_else(|| "PNG dimensions overflow".to_owned())?;
    if pixel_count > 100_000_000 {
        return Err("PNG export would require more than 100 million pixels.".to_owned());
    }
    let mut pixmap = Pixmap::new(width, height)
        .ok_or_else(|| format!("Could not allocate a {width}×{height} PNG pixmap."))?;
    pixmap.fill(tiny_color(GUTTER_COLOR));
    let transform = RasterTransform {
        scale: scale as f32,
        offset_x: (-area.x * scale) as f32,
        offset_y: (-area.y * scale) as f32,
    };
    if let Some(rect) = transform.rect(extent) {
        raster_fill_rect(&mut pixmap, rect, BOARD_COLOR, None);
    }
    let mut clip = Mask::new(width, height)
        .ok_or_else(|| "Could not allocate the PNG cell clip mask.".to_owned())?;

    for (cell_index, cell_data) in board.cells.iter().enumerate() {
        let cell_rect = board.cell_rect(cell_index as i32);
        let Some(cell_screen) = transform.rect(cell_rect) else {
            continue;
        };
        clip.clear();
        clip.fill_path(
            &PathBuilder::from_rect(cell_screen),
            FillRule::Winding,
            false,
            Transform::identity(),
        );
        if board.show_grid && board.grid_size > 0.0 && board.grid_size * scale >= 6.0 {
            raster_fine_grid(&mut pixmap, board, cell_rect, transform, &clip);
        }
        for (item_index, item) in cell_data.items.iter().enumerate() {
            raster_item(
                &mut pixmap,
                item,
                cell_rect,
                transform,
                &clip,
                &font,
                images.get(&(cell_index, item_index)),
            )?;
        }
    }
    // Cell borders are drawn after all cell contents.
    for column in 0..=board.columns {
        let x = column as f64 * board.cell_size;
        raster_line(
            &mut pixmap,
            BoardPoint::new(x, extent.y),
            BoardPoint::new(x, extent.bottom()),
            1.5,
            CELL_LINE_COLOR,
            transform,
            None,
        );
    }
    for row in 0..=board.rows {
        let y = row as f64 * board.cell_size;
        raster_line(
            &mut pixmap,
            BoardPoint::new(extent.x, y),
            BoardPoint::new(extent.right(), y),
            1.5,
            CELL_LINE_COLOR,
            transform,
            None,
        );
    }
    let bytes = pixmap.take_demultiplied();
    RgbaImage::from_raw(width, height, bytes)
        .ok_or_else(|| "The rasterizer returned an invalid RGBA buffer.".to_owned())
}

fn tiny_color(color: Color32) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(color.r(), color.g(), color.b(), color.a())
}

fn raster_paint(color: Color32) -> Paint<'static> {
    Paint {
        shader: Shader::SolidColor(tiny_color(color)),
        anti_alias: true,
        ..Paint::default()
    }
}

fn raster_stroke(width: f32) -> tiny_skia::Stroke {
    tiny_skia::Stroke {
        width: width.max(0.0),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..tiny_skia::Stroke::default()
    }
}

fn raster_fill_rect(
    pixmap: &mut Pixmap,
    rect: tiny_skia::Rect,
    color: Color32,
    mask: Option<&Mask>,
) {
    pixmap.fill_path(
        &PathBuilder::from_rect(rect),
        &raster_paint(color),
        FillRule::Winding,
        Transform::identity(),
        mask,
    );
}

fn raster_stroke_rect(
    pixmap: &mut Pixmap,
    rect: tiny_skia::Rect,
    width: f32,
    color: Color32,
    mask: Option<&Mask>,
) {
    pixmap.stroke_path(
        &PathBuilder::from_rect(rect),
        &raster_paint(color),
        &raster_stroke(width),
        Transform::identity(),
        mask,
    );
}

fn raster_line(
    pixmap: &mut Pixmap,
    a: BoardPoint,
    b: BoardPoint,
    width: f32,
    color: Color32,
    transform: RasterTransform,
    mask: Option<&Mask>,
) {
    let (ax, ay) = transform.point(a);
    let (bx, by) = transform.point(b);
    let mut builder = PathBuilder::new();
    builder.move_to(ax, ay);
    builder.line_to(bx, by);
    if let Some(path) = builder.finish() {
        pixmap.stroke_path(
            &path,
            &raster_paint(color),
            &raster_stroke(width),
            Transform::identity(),
            mask,
        );
    }
}

fn raster_fine_grid(
    pixmap: &mut Pixmap,
    board: &Whiteboard,
    cell: BoardRect,
    transform: RasterTransform,
    mask: &Mask,
) {
    let mut x = 0.0;
    while x <= board.cell_size + 0.001 {
        raster_line(
            pixmap,
            BoardPoint::new(cell.x + x, cell.y),
            BoardPoint::new(cell.x + x, cell.bottom()),
            1.0,
            GRID_COLOR,
            transform,
            Some(mask),
        );
        x += board.grid_size;
    }
    let mut y = 0.0;
    while y <= board.cell_size + 0.001 {
        raster_line(
            pixmap,
            BoardPoint::new(cell.x, cell.y + y),
            BoardPoint::new(cell.right(), cell.y + y),
            1.0,
            GRID_COLOR,
            transform,
            Some(mask),
        );
        y += board.grid_size;
    }
}

fn raster_item(
    pixmap: &mut Pixmap,
    item: &BoardItem,
    cell: BoardRect,
    transform: RasterTransform,
    mask: &Mask,
    font: &Font,
    image: Option<&DynamicImage>,
) -> Result<(), String> {
    let color = parse_hex(&item.color);
    let width = (finite_f32(item.thickness) * transform.scale).max(0.1);
    let local = |point: BoardPoint| BoardPoint::new(cell.x + point.x, cell.y + point.y);
    match item.kind {
        BoardItemKind::Stroke => {
            if item.points.is_empty() {
                return Ok(());
            }
            if item.points.len() == 1 {
                let (x, y) = transform.point(local(item.points[0]));
                if let Some(path) = PathBuilder::from_circle(
                    x,
                    y,
                    (finite_f32(item.thickness) * transform.scale * 0.5).max(0.1),
                ) {
                    pixmap.fill_path(
                        &path,
                        &raster_paint(color),
                        FillRule::Winding,
                        Transform::identity(),
                        Some(mask),
                    );
                }
            } else {
                raster_points(
                    pixmap,
                    &item.points,
                    cell,
                    transform,
                    width,
                    color,
                    mask,
                    false,
                    Color32::TRANSPARENT,
                );
            }
        }
        BoardItemKind::Line | BoardItemKind::Arrow => {
            if item.points.len() < 2 {
                return Ok(());
            }
            raster_line(
                pixmap,
                local(item.points[0]),
                local(item.points[1]),
                width,
                color,
                transform,
                Some(mask),
            );
            if item.kind == BoardItemKind::Arrow {
                raster_arrow_head(pixmap, item, cell, transform, mask, color);
            }
        }
        BoardItemKind::Rectangle => {
            let bounds = item.bounds();
            let rect = transform.rect(BoardRect::new(
                cell.x + bounds.x,
                cell.y + bounds.y,
                bounds.width,
                bounds.height,
            ));
            if let Some(rect) = rect {
                if item.filled {
                    raster_fill_rect(pixmap, rect, translucent(color, 0x60), Some(mask));
                }
                raster_stroke_rect(pixmap, rect, width, color, Some(mask));
            }
        }
        BoardItemKind::Ellipse => {
            let bounds = item.bounds();
            let rect = transform.rect(BoardRect::new(
                cell.x + bounds.x,
                cell.y + bounds.y,
                bounds.width,
                bounds.height,
            ));
            if let Some(rect) = rect
                && let Some(path) = PathBuilder::from_oval(rect)
            {
                if item.filled {
                    pixmap.fill_path(
                        &path,
                        &raster_paint(translucent(color, 0x60)),
                        FillRule::Winding,
                        Transform::identity(),
                        Some(mask),
                    );
                }
                pixmap.stroke_path(
                    &path,
                    &raster_paint(color),
                    &raster_stroke(width),
                    Transform::identity(),
                    Some(mask),
                );
            }
        }
        BoardItemKind::Text => {
            raster_text(
                pixmap,
                font,
                item.text.as_deref().unwrap_or(""),
                local(BoardPoint::new(item.x, item.y)),
                item.font_size,
                color,
                transform,
                Some(mask),
            )?;
        }
        BoardItemKind::Image => {
            let bounds = item.bounds();
            let board_rect = BoardRect::new(
                cell.x + bounds.x,
                cell.y + bounds.y,
                bounds.width,
                bounds.height,
            );
            if let Some(image) = image {
                raster_image(pixmap, image, board_rect, transform, mask)?;
            } else {
                raster_image_fallback(pixmap, font, item, board_rect, transform, mask)?;
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn raster_points(
    pixmap: &mut Pixmap,
    points: &[BoardPoint],
    cell: BoardRect,
    transform: RasterTransform,
    width: f32,
    color: Color32,
    mask: &Mask,
    closed: bool,
    fill: Color32,
) {
    if points.is_empty() {
        return;
    }
    let mut builder = PathBuilder::new();
    let (first_x, first_y) =
        transform.point(BoardPoint::new(cell.x + points[0].x, cell.y + points[0].y));
    builder.move_to(first_x, first_y);
    for point in &points[1..] {
        let (x, y) = transform.point(BoardPoint::new(cell.x + point.x, cell.y + point.y));
        builder.line_to(x, y);
    }
    if closed {
        builder.close();
    }
    if let Some(path) = builder.finish() {
        if fill.a() > 0 {
            pixmap.fill_path(
                &path,
                &raster_paint(fill),
                FillRule::Winding,
                Transform::identity(),
                Some(mask),
            );
        }
        pixmap.stroke_path(
            &path,
            &raster_paint(color),
            &raster_stroke(width),
            Transform::identity(),
            Some(mask),
        );
    }
}

fn raster_arrow_head(
    pixmap: &mut Pixmap,
    item: &BoardItem,
    cell: BoardRect,
    transform: RasterTransform,
    mask: &Mask,
    color: Color32,
) {
    if item.points.len() < 2 {
        return;
    }
    let a = item.points[0];
    let b = item.points[1];
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let length = dx.hypot(dy);
    if length < 0.001 {
        return;
    }
    let ux = dx / length;
    let uy = dy / length;
    let size = 12.0_f64.max(item.thickness * 4.0);
    let back = BoardPoint::new(b.x - ux * size, b.y - uy * size);
    let normal = BoardPoint::new(-uy, ux);
    let points = [
        b,
        BoardPoint::new(
            back.x + normal.x * size * 0.5,
            back.y + normal.y * size * 0.5,
        ),
        BoardPoint::new(
            back.x - normal.x * size * 0.5,
            back.y - normal.y * size * 0.5,
        ),
    ];
    raster_points(
        pixmap,
        &points,
        cell,
        transform,
        finite_f32(item.thickness) * transform.scale,
        color,
        mask,
        true,
        color,
    );
}

#[allow(clippy::too_many_arguments)]
fn raster_text(
    pixmap: &mut Pixmap,
    font: &Font,
    text: &str,
    origin: BoardPoint,
    font_size: f64,
    color: Color32,
    transform: RasterTransform,
    mask: Option<&Mask>,
) -> Result<(), String> {
    if text.is_empty() || !font_size.is_finite() || font_size <= 0.0 {
        return Ok(());
    }
    let (x, y) = transform.point(origin);
    let px = font_size as f32 * transform.scale;
    if !px.is_finite() || px <= 0.0 {
        return Ok(());
    }
    let mut layout = Layout::new(CoordinateSystem::PositiveYDown);
    layout.reset(&LayoutSettings {
        x,
        y,
        ..LayoutSettings::default()
    });
    let fonts = [font];
    layout.append(&fonts, &TextStyle::new(text, px, 0));
    for glyph in layout.glyphs() {
        let (metrics, bitmap) = font.rasterize_config(glyph.key);
        let width = metrics.width;
        let height = metrics.height;
        if width == 0 || height == 0 {
            continue;
        }
        if bitmap.len() < width.saturating_mul(height) {
            return Err("Font rasterizer returned an incomplete glyph bitmap.".to_owned());
        }
        let mut glyph_pixmap = Pixmap::new(width as u32, height as u32)
            .ok_or_else(|| "Could not allocate a text glyph pixmap.".to_owned())?;
        for (pixel, coverage) in glyph_pixmap
            .pixels_mut()
            .iter_mut()
            .zip(bitmap.iter().copied())
        {
            *pixel = premultiplied(color, coverage);
        }
        pixmap.draw_pixmap(
            glyph.x.round() as i32,
            glyph.y.round() as i32,
            glyph_pixmap.as_ref(),
            &PixmapPaint {
                quality: FilterQuality::Bilinear,
                ..PixmapPaint::default()
            },
            Transform::identity(),
            mask,
        );
    }
    Ok(())
}

fn premultiplied(color: Color32, coverage: u8) -> PremultipliedColorU8 {
    let alpha = ((color.a() as u16 * coverage as u16 + 127) / 255) as u8;
    let multiply = |channel: u8| ((channel as u16 * alpha as u16 + 127) / 255) as u8;
    // The calculation above guarantees each channel is <= alpha.
    PremultipliedColorU8::from_rgba(
        multiply(color.r()),
        multiply(color.g()),
        multiply(color.b()),
        alpha,
    )
    .unwrap_or(PremultipliedColorU8::TRANSPARENT)
}

fn raster_image(
    pixmap: &mut Pixmap,
    image: &DynamicImage,
    rect: BoardRect,
    transform: RasterTransform,
    mask: &Mask,
) -> Result<(), String> {
    let Some(rect) = transform.rect(rect) else {
        return Ok(());
    };
    let left = rect.left().floor() as i32;
    let top = rect.top().floor() as i32;
    let right = rect.right().ceil() as i32;
    let bottom = rect.bottom().ceil() as i32;
    let width = (right - left).max(1) as u32;
    let height = (bottom - top).max(1) as u32;
    if width > MAX_EXPORT_SIDE as u32 || height > MAX_EXPORT_SIDE as u32 {
        return Err("An image is too large for the PNG export safety limit.".to_owned());
    }
    let resized = image
        .resize_exact(width, height, image::imageops::FilterType::Triangle)
        .to_rgba8();
    let mut sprite = Pixmap::new(width, height)
        .ok_or_else(|| "Could not allocate an image sprite for PNG export.".to_owned())?;
    for (pixel, rgba) in sprite
        .pixels_mut()
        .iter_mut()
        .zip(resized.as_raw().as_chunks::<4>().0)
    {
        let source = Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3]);
        *pixel = premultiplied(source, 255);
    }
    pixmap.draw_pixmap(
        left,
        top,
        sprite.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..PixmapPaint::default()
        },
        Transform::identity(),
        Some(mask),
    );
    Ok(())
}

fn raster_image_fallback(
    pixmap: &mut Pixmap,
    font: &Font,
    item: &BoardItem,
    rect: BoardRect,
    transform: RasterTransform,
    mask: &Mask,
) -> Result<(), String> {
    let Some(screen) = transform.rect(rect) else {
        return Ok(());
    };
    raster_fill_rect(pixmap, screen, MISSING_COLOR, Some(mask));
    raster_stroke_rect(pixmap, screen, 1.0, CELL_LINE_COLOR, Some(mask));
    if let Some(name) = item.pokemon.as_deref() {
        let color = token_color(name);
        raster_fill_rect(pixmap, screen, translucent(color, 0x50), Some(mask));
        let initial = name.chars().next().unwrap_or('?').to_string();
        let font_size = (rect.height * 0.35).clamp(6.0, 64.0);
        raster_text(
            pixmap,
            font,
            &initial,
            BoardPoint::new(rect.x + rect.width * 0.35, rect.y + rect.height * 0.2),
            font_size,
            Color32::WHITE,
            transform,
            Some(mask),
        )?;
        if rect.height > 34.0 {
            raster_text(
                pixmap,
                font,
                name,
                BoardPoint::new(rect.x + 3.0, rect.y + rect.height * 0.78),
                11.0,
                color,
                transform,
                Some(mask),
            )?;
        }
    } else {
        raster_text(
            pixmap,
            font,
            "Missing image",
            BoardPoint::new(rect.x + 3.0, rect.y + 3.0),
            12.0,
            Color32::GRAY,
            transform,
            Some(mask),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_page() -> WhiteboardPage {
        let mut board = Whiteboard {
            columns: 2,
            rows: 1,
            cell_size: 100.0,
            grid_size: 20.0,
            ..Whiteboard::default()
        };
        board.normalize();
        let mut page = WhiteboardPage::new();
        page.set_board(board);
        page.mark_saved();
        page
    }

    fn rectangle(x: f64, y: f64, width: f64, height: f64) -> BoardItem {
        BoardItem {
            kind: BoardItemKind::Rectangle,
            x,
            y,
            width,
            height,
            ..BoardItem::default()
        }
    }

    #[test]
    fn tool_changes_clear_selection_and_keep_tool_state() {
        let mut page = test_page();
        assert_eq!(page.selected_tool(), BoardTool::Pen);
        assert!(page.add_item(0, rectangle(1.0, 2.0, 20.0, 20.0)));
        page.selected = Some(ItemId { cell: 0, item: 0 });
        page.set_tool(BoardTool::Select);
        assert_eq!(page.selected_tool(), BoardTool::Select);
        assert!(page.selected_item().is_some());
        page.set_tool(BoardTool::Eraser);
        assert_eq!(page.selected_tool(), BoardTool::Eraser);
        assert!(page.selected_item().is_none());
    }

    #[test]
    fn undo_redo_restores_snapshots_and_dirty_state() {
        let mut page = test_page();
        assert!(!page.can_undo());
        assert!(page.add_item(0, rectangle(1.0, 2.0, 20.0, 20.0)));
        assert!(page.is_dirty());
        assert_eq!(page.board().all_items().count(), 1);
        assert!(page.undo());
        assert_eq!(page.board().all_items().count(), 0);
        assert!(page.can_redo());
        assert!(page.redo());
        assert_eq!(page.board().all_items().count(), 1);
        assert!(!page.redo());
        page.mark_saved();
        assert!(!page.is_dirty());
        assert!(!page.take_dirty());
    }

    #[test]
    fn mutable_board_access_is_undoable_and_dirty() {
        let mut page = test_page();
        page.board_mut().cells[0]
            .items
            .push(rectangle(4.0, 5.0, 10.0, 10.0));
        assert!(page.is_dirty());
        assert_eq!(page.board().all_items().count(), 1);
        assert!(page.undo());
        assert_eq!(page.board().all_items().count(), 0);
    }

    #[test]
    fn shift_geometry_and_resize_preserve_line_dimensions() {
        let mut line = BoardItem {
            kind: BoardItemKind::Line,
            points: vec![BoardPoint::new(0.0, 0.0), BoardPoint::new(0.0, 0.0)],
            ..BoardItem::default()
        };
        update_shape(
            &mut line,
            BoardPoint::new(0.0, 0.0),
            BoardPoint::new(10.0, 2.0),
            true,
        );
        // Shift snaps the angle but preserves the drag length, as in C#.
        assert!(line.points[1].y.abs() < 0.001);
        assert!((line.points[1].x - 10.0_f64.hypot(2.0)).abs() < 0.001);
        let original = rectangle(10.0, 20.0, 20.0, 10.0);
        let resized = resized_item(&original, BoardPoint::new(100.0, 100.0), true, 1.0);
        assert!((resized.width / resized.height - 2.0).abs() < 0.001);
        let horizontal = BoardItem {
            kind: BoardItemKind::Line,
            points: vec![BoardPoint::new(4.0, 8.0), BoardPoint::new(20.0, 8.0)],
            ..BoardItem::default()
        };
        let resized = resized_item(&horizontal, BoardPoint::new(50.0, 50.0), false, 1.0);
        assert_eq!(resized.bounds().height, 0.0);
    }

    #[test]
    fn mutation_reorder_delete_and_clear_use_cell_local_items() {
        let mut page = test_page();
        assert!(page.add_item(0, rectangle(5.0, 6.0, 10.0, 10.0)));
        assert!(page.add_item(0, rectangle(30.0, 30.0, 10.0, 10.0)));
        page.selected = Some(ItemId { cell: 0, item: 0 });
        assert!(page.bring_selected_to_front());
        assert_eq!(page.board().cells[0].items[1].x, 5.0);
        assert!(page.delete_selected());
        assert_eq!(page.board().cells[0].items.len(), 1);
        assert!(page.clear_cell(0));
        assert_eq!(page.board().all_items().count(), 0);
        assert!(!page.clear_all());
    }

    #[test]
    fn png_export_renders_vectors_and_text() {
        let mut page = test_page();
        assert!(page.add_item(0, rectangle(5.0, 5.0, 50.0, 30.0)));
        let text = BoardItem {
            kind: BoardItemKind::Text,
            text: Some("Pikachu".to_owned()),
            x: 5.0,
            y: 45.0,
            width: 60.0,
            height: 20.0,
            ..BoardItem::default()
        };
        assert!(page.add_item(0, text));
        let bytes = page.png_bytes().expect("PNG export should succeed");
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        let decoded = image::load_from_memory(&bytes).expect("encoded PNG should decode");
        assert!(decoded.width() > 100);
        assert!(decoded.height() > 50);
    }

    fn gesture_page(tool: BoardTool) -> (WhiteboardPage, Rect) {
        let mut page = test_page();
        page.set_tool(tool);
        page.zoom = 1.0;
        page.offset = Vec2::ZERO;
        page.view_initialized = true;
        page.fit_requested = false;
        (page, Rect::from_min_size(Pos2::ZERO, vec2(200.0, 100.0)))
    }

    #[test]
    fn pen_and_shape_gestures_commit_cell_local_geometry() {
        let (mut page, rect) = gesture_page(BoardTool::Pen);
        page.begin_primary(pos2(10.0, 10.0), rect);
        page.continue_drag(pos2(20.0, 20.0), rect, false);
        page.finish_drag(true);
        let stroke = &page.board().cells[0].items[0];
        assert_eq!(stroke.kind, BoardItemKind::Stroke);
        assert_eq!(
            stroke.points,
            vec![BoardPoint::new(10.0, 10.0), BoardPoint::new(20.0, 20.0)]
        );

        let (mut page, rect) = gesture_page(BoardTool::Rectangle);
        page.begin_primary(pos2(110.0, 10.0), rect);
        page.continue_drag(pos2(150.0, 40.0), rect, false);
        page.finish_drag(true);
        let shape = &page.board().cells[1].items[0];
        assert_eq!(shape.kind, BoardItemKind::Rectangle);
        assert_eq!(
            BoardRect::new(shape.x, shape.y, shape.width, shape.height),
            BoardRect::new(10.0, 10.0, 40.0, 30.0)
        );
        assert!(page.undo());
        assert!(page.board().cells[1].items.is_empty());
        assert!(page.redo());
        assert_eq!(page.board().cells[1].items.len(), 1);
    }

    #[test]
    fn move_resize_and_erase_gestures_are_single_undoable_changes() {
        let (mut page, rect) = gesture_page(BoardTool::Select);
        assert!(page.add_item(0, rectangle(70.0, 40.0, 20.0, 20.0)));
        page.begin_primary(pos2(75.0, 45.0), rect);
        page.continue_drag(pos2(175.0, 45.0), rect, false);
        page.finish_drag(true);
        assert!(page.board().cells[0].items.is_empty());
        assert_eq!(page.board().cells[1].items.len(), 1);
        assert_eq!(page.board().cells[1].items[0].x, 70.0);
        assert!(page.undo());
        assert_eq!(page.board().cells[0].items.len(), 1);
        assert!(page.board().cells[1].items.is_empty());
        assert!(page.redo());

        // Resize from the selection's bottom-right handle.
        page.selected = Some(ItemId { cell: 1, item: 0 });
        page.begin_primary(pos2(194.0, 64.0), rect);
        page.continue_drag(pos2(199.0, 84.0), rect, false);
        page.finish_drag(true);
        assert!(page.board().cells[1].items[0].width > 20.0);

        let (mut eraser, rect) = gesture_page(BoardTool::Eraser);
        assert!(eraser.add_item(0, rectangle(10.0, 10.0, 20.0, 20.0)));
        eraser.begin_primary(pos2(15.0, 15.0), rect);
        eraser.finish_drag(true);
        assert!(eraser.board().cells[0].items.is_empty());
        assert!(eraser.undo());
        assert_eq!(eraser.board().cells[0].items.len(), 1);
    }

    #[test]
    fn image_import_and_pokemon_fallback_are_exportable() {
        let directory = tempfile::tempdir().expect("temporary image directory");
        let source = directory.path().join("source.png");
        image::RgbaImage::from_pixel(3, 2, image::Rgba([255, 0, 0, 255]))
            .save(&source)
            .expect("write test image");
        let mut page = test_page();
        page.set_image_directory(directory.path().join("images"));
        page.import_image_path(&source)
            .expect("import should decode");
        let item = &page.board().cells[0].items[0];
        assert_eq!(item.kind, BoardItemKind::Image);
        let file = item.image_file.as_deref().expect("stored image filename");
        assert!(!file.contains('/'));
        assert!(directory.path().join("images").join(file).is_file());

        page.set_pokemon_names(["Pikachu"]);
        page.add_pokemon_token("pikachu")
            .expect("canonical token name");
        assert_eq!(
            page.board().cells[0].items[1].pokemon.as_deref(),
            Some("Pikachu")
        );
        let bytes = page
            .png_bytes()
            .expect("images and fallback tokens should export");
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn populated_page_renders_in_egui() {
        let directory = tempfile::tempdir().expect("temporary render directory");
        let source = directory.path().join("pixel.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 40, 60, 255]))
            .save(&source)
            .expect("write render image");
        let mut page = test_page();
        page.board.show_grid = true;
        page.set_image_directory(directory.path().join("images"));
        page.import_image_path(&source)
            .expect("import render image");
        page.add_item(
            0,
            BoardItem {
                kind: BoardItemKind::Stroke,
                points: vec![BoardPoint::new(2.0, 2.0), BoardPoint::new(20.0, 20.0)],
                ..BoardItem::default()
            },
        );
        page.add_item(
            0,
            BoardItem {
                kind: BoardItemKind::Line,
                points: vec![BoardPoint::new(0.0, 80.0), BoardPoint::new(90.0, 80.0)],
                ..BoardItem::default()
            },
        );
        page.add_item(
            0,
            BoardItem {
                kind: BoardItemKind::Arrow,
                points: vec![BoardPoint::new(0.0, 90.0), BoardPoint::new(90.0, 90.0)],
                ..BoardItem::default()
            },
        );
        page.add_item(0, rectangle(25.0, 25.0, 20.0, 20.0));
        page.add_item(
            0,
            BoardItem {
                kind: BoardItemKind::Ellipse,
                x: 50.0,
                y: 25.0,
                width: 20.0,
                height: 20.0,
                filled: true,
                ..BoardItem::default()
            },
        );
        page.add_item(
            0,
            BoardItem {
                kind: BoardItemKind::Text,
                text: Some("Notes".to_owned()),
                x: 5.0,
                y: 55.0,
                width: 40.0,
                height: 20.0,
                ..BoardItem::default()
            },
        );
        page.add_pokemon_token("Pikachu").expect("fallback token");
        egui::__run_test_ui(|ui| {
            ui.set_max_width(1000.0);
            // Match StudioApp::show_central_panel's actual parent.
            egui::ScrollArea::vertical().show(ui, |ui| page.ui(ui));
        });
    }

    #[test]
    fn raw_egui_pointer_dispatch_draws_a_stroke() {
        fn run_frame(
            context: &egui::Context,
            page: &mut WhiteboardPage,
            frame: &mut u64,
            events: Vec<egui::Event>,
        ) -> Rect {
            *frame += 1;
            let mut result = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
            let input = egui::RawInput {
                screen_rect: Some(result),
                time: Some(*frame as f64 / 60.0),
                events,
                ..egui::RawInput::default()
            };
            let mut output = context.run_ui(input, |ui| {
                let (rect, response) =
                    ui.allocate_exact_size(vec2(400.0, 300.0), Sense::click_and_drag());
                result = rect;
                page.handle_canvas_input(ui, &response, rect);
            });
            output.textures_delta.clear();
            result
        }
        fn at(rect: Rect, x: f32, y: f32) -> Pos2 {
            rect.min + vec2(x, y)
        }

        let context = egui::Context::default();
        let (mut page, _) = gesture_page(BoardTool::Pen);
        let mut frame = 0_u64;
        let mut canvas_rect = run_frame(
            &context,
            &mut page,
            &mut frame,
            vec![egui::Event::PointerMoved(Pos2::ZERO)],
        );
        let start = at(canvas_rect, 10.0, 10.0);
        canvas_rect = run_frame(
            &context,
            &mut page,
            &mut frame,
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::default(),
                },
            ],
        );
        let end = at(canvas_rect, 20.0, 20.0);
        run_frame(
            &context,
            &mut page,
            &mut frame,
            vec![egui::Event::PointerMoved(end)],
        );
        run_frame(
            &context,
            &mut page,
            &mut frame,
            vec![egui::Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            }],
        );
        assert_eq!(page.board().cells[0].items.len(), 1);
        assert_eq!(page.board().cells[0].items[0].kind, BoardItemKind::Stroke);
    }
}
