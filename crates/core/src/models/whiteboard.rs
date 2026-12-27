//! Whiteboard geometry, hit-testing, grid operations, and legacy migration.

use crate::json::json_model;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BoardItemKind {
    #[default]
    Stroke = 0,
    Line = 1,
    Arrow = 2,
    Rectangle = 3,
    Ellipse = 4,
    Text = 5,
    Image = 6,
}

impl BoardItemKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stroke => "Stroke",
            Self::Line => "Line",
            Self::Arrow => "Arrow",
            Self::Rectangle => "Rectangle",
            Self::Ellipse => "Ellipse",
            Self::Text => "Text",
            Self::Image => "Image",
        }
    }
}

impl Serialize for BoardItemKind {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for BoardItemKind {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        match value {
            Value::String(name) => match name.to_lowercase().as_str() {
                "stroke" => Ok(Self::Stroke),
                "line" => Ok(Self::Line),
                "arrow" => Ok(Self::Arrow),
                "rectangle" => Ok(Self::Rectangle),
                "ellipse" => Ok(Self::Ellipse),
                "text" => Ok(Self::Text),
                "image" => Ok(Self::Image),
                _ => Err(serde::de::Error::custom(format!(
                    "unknown whiteboard item kind: {name}"
                ))),
            },
            Value::Number(number) => match number.as_i64() {
                Some(0) => Ok(Self::Stroke),
                Some(1) => Ok(Self::Line),
                Some(2) => Ok(Self::Arrow),
                Some(3) => Ok(Self::Rectangle),
                Some(4) => Ok(Self::Ellipse),
                Some(5) => Ok(Self::Text),
                Some(6) => Ok(Self::Image),
                _ => Err(serde::de::Error::custom("unknown whiteboard item kind")),
            },
            _ => Err(serde::de::Error::custom("expected a whiteboard item kind")),
        }
    }
}

json_model! {
    #[derive(Copy)]
    pub struct BoardPoint {
        #[serde(rename = "X", with = "crate::json::flexible::f64")]
        pub x: f64 => "X" = 0.0,
        #[serde(rename = "Y", with = "crate::json::flexible::f64")]
        pub y: f64 => "Y" = 0.0
    }
}

impl BoardPoint {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

json_model! {
    #[derive(Copy)]
    pub struct BoardRect {
        #[serde(rename = "X", with = "crate::json::flexible::f64")]
        pub x: f64 => "X" = 0.0,
        #[serde(rename = "Y", with = "crate::json::flexible::f64")]
        pub y: f64 => "Y" = 0.0,
        #[serde(rename = "Width", with = "crate::json::flexible::f64")]
        pub width: f64 => "Width" = 0.0,
        #[serde(rename = "Height", with = "crate::json::flexible::f64")]
        pub height: f64 => "Height" = 0.0
    }
}

impl BoardRect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(&self) -> f64 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }

    pub fn contains(&self, point: BoardPoint, tolerance: f64) -> bool {
        point.x >= self.x - tolerance
            && point.x <= self.right() + tolerance
            && point.y >= self.y - tolerance
            && point.y <= self.bottom() + tolerance
    }

    pub fn from_points(a: BoardPoint, b: BoardPoint) -> Self {
        Self::new(
            a.x.min(b.x),
            a.y.min(b.y),
            (a.x - b.x).abs(),
            (a.y - b.y).abs(),
        )
    }

    pub fn union(&self, other: BoardRect) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self::new(
            x,
            y,
            self.right().max(other.right()) - x,
            self.bottom().max(other.bottom()) - y,
        )
    }
}

json_model! {
    /// One element of a whiteboard cell.
    pub struct BoardItem {
        #[serde(rename = "Kind", deserialize_with = "crate::json::null_default")]
        pub kind: BoardItemKind => "Kind" = BoardItemKind::Stroke,
        #[serde(rename = "Color", deserialize_with = "crate::json::null_default")]
        pub color: String => "Color" = "#1d1d1d".to_owned(),
        #[serde(rename = "Thickness", with = "crate::json::flexible::f64")]
        pub thickness: f64 => "Thickness" = 3.0,
        #[serde(rename = "Filled", deserialize_with = "crate::json::null_default")]
        pub filled: bool => "Filled" = false,
        #[serde(rename = "Points", with = "crate::json::vec_ignore_null")]
        pub points: Vec<BoardPoint> => "Points" = Vec::new(),
        #[serde(rename = "X", with = "crate::json::flexible::f64")]
        pub x: f64 => "X" = 0.0,
        #[serde(rename = "Y", with = "crate::json::flexible::f64")]
        pub y: f64 => "Y" = 0.0,
        #[serde(rename = "Width", with = "crate::json::flexible::f64")]
        pub width: f64 => "Width" = 0.0,
        #[serde(rename = "Height", with = "crate::json::flexible::f64")]
        pub height: f64 => "Height" = 0.0,
        #[serde(rename = "Text", deserialize_with = "crate::json::null_default")]
        pub text: Option<String> => "Text" = None,
        #[serde(rename = "FontSize", with = "crate::json::flexible::f64")]
        pub font_size: f64 => "FontSize" = 24.0,
        #[serde(rename = "ImageFile", deserialize_with = "crate::json::null_default")]
        pub image_file: Option<String> => "ImageFile" = None,
        #[serde(rename = "Pokemon", deserialize_with = "crate::json::null_default")]
        pub pokemon: Option<String> => "Pokemon" = None
    }
}

impl BoardItem {
    pub fn uses_points(&self) -> bool {
        matches!(
            self.kind,
            BoardItemKind::Stroke | BoardItemKind::Line | BoardItemKind::Arrow
        )
    }

    pub fn bounds(&self) -> BoardRect {
        if !self.uses_points() {
            return BoardRect::new(self.x, self.y, self.width, self.height);
        }
        if self.points.is_empty() {
            return BoardRect::default();
        }
        let min_x = self
            .points
            .iter()
            .map(|point| point.x)
            .fold(f64::INFINITY, f64::min);
        let min_y = self
            .points
            .iter()
            .map(|point| point.y)
            .fold(f64::INFINITY, f64::min);
        let max_x = self
            .points
            .iter()
            .map(|point| point.x)
            .fold(f64::NEG_INFINITY, f64::max);
        let max_y = self
            .points
            .iter()
            .map(|point| point.y)
            .fold(f64::NEG_INFINITY, f64::max);
        BoardRect::new(min_x, min_y, max_x - min_x, max_y - min_y)
    }

    pub fn move_by(&mut self, dx: f64, dy: f64) {
        if self.uses_points() {
            for point in &mut self.points {
                point.x += dx;
                point.y += dy;
            }
        } else {
            self.x += dx;
            self.y += dy;
        }
    }

    /// Stretch from one rectangle to another. Text keeps its proportions and
    /// retains the reference implementation's from-rectangle sizing behavior.
    pub fn resize(&mut self, from: BoardRect, to: BoardRect) {
        let sx = if from.width > 0.0 {
            to.width / from.width
        } else {
            1.0
        };
        let sy = if from.height > 0.0 {
            to.height / from.height
        } else {
            1.0
        };
        if self.uses_points() {
            for point in &mut self.points {
                point.x = to.x + (point.x - from.x) * sx;
                point.y = to.y + (point.y - from.y) * sy;
            }
            return;
        }
        self.x = to.x;
        self.y = to.y;
        if self.kind == BoardItemKind::Text {
            let scale = sx.max(sy).max(0.05);
            self.font_size = (self.font_size * scale).clamp(6.0, 400.0);
            self.width = from.width * scale;
            self.height = from.height * scale;
            return;
        }
        self.width = to.width.max(4.0);
        self.height = to.height.max(4.0);
    }

    pub fn hit_test(&self, point: BoardPoint, tolerance: f64) -> bool {
        if !self.uses_points() {
            return self.bounds().contains(point, tolerance);
        }
        let reach = self.thickness / 2.0 + tolerance;
        if self.points.len() == 1 {
            return Self::distance(point, self.points[0]) <= reach;
        }
        for index in 1..self.points.len() {
            if Self::distance_to_segment(point, self.points[index - 1], self.points[index]) <= reach
            {
                return true;
            }
        }
        false
    }

    pub fn distance(a: BoardPoint, b: BoardPoint) -> f64 {
        ((a.x - b.x) * (a.x - b.x) + (a.y - b.y) * (a.y - b.y)).sqrt()
    }

    pub fn distance_to_segment(point: BoardPoint, a: BoardPoint, b: BoardPoint) -> f64 {
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let length_squared = dx * dx + dy * dy;
        if length_squared == 0.0 {
            return Self::distance(point, a);
        }
        let t = (((point.x - a.x) * dx + (point.y - a.y) * dy) / length_squared).clamp(0.0, 1.0);
        Self::distance(point, BoardPoint::new(a.x + t * dx, a.y + t * dy))
    }
}

json_model! {
    /// One cell; items are drawn bottom to top and use cell-local coordinates.
    pub struct BoardCell {
        #[serde(rename = "Items", with = "crate::json::vec_ignore_null")]
        pub items: Vec<BoardItem> => "Items" = Vec::new()
    }
}

impl BoardCell {
    pub fn hit_test_index(&self, point: BoardPoint, tolerance: f64) -> Option<usize> {
        self.items
            .iter()
            .rposition(|item| item.hit_test(point, tolerance))
    }

    pub fn hit_test(&self, point: BoardPoint, tolerance: f64) -> Option<&BoardItem> {
        self.hit_test_index(point, tolerance)
            .map(|index| &self.items[index])
    }

    pub fn hit_test_mut(&mut self, point: BoardPoint, tolerance: f64) -> Option<&mut BoardItem> {
        let index = self.hit_test_index(point, tolerance)?;
        Some(&mut self.items[index])
    }
}

json_model! {
    /// A row-major grid of square whiteboard cells.
    pub struct Whiteboard {
        #[serde(rename = "Cells", with = "crate::json::vec_ignore_null")]
        pub cells: Vec<BoardCell> => "Cells" = Vec::new(),
        #[serde(rename = "Columns", with = "crate::json::flexible::i32")]
        pub columns: i32 => "Columns" = Whiteboard::DEFAULT_COLUMNS,
        #[serde(rename = "Rows", with = "crate::json::flexible::i32")]
        pub rows: i32 => "Rows" = Whiteboard::DEFAULT_ROWS,
        #[serde(rename = "CellSize", with = "crate::json::flexible::f64")]
        pub cell_size: f64 => "CellSize" = Whiteboard::DEFAULT_CELL_SIZE,
        #[serde(rename = "ShowGrid", deserialize_with = "crate::json::null_default")]
        pub show_grid: bool => "ShowGrid" = false,
        #[serde(rename = "GridSize", with = "crate::json::flexible::f64")]
        pub grid_size: f64 => "GridSize" = 50.0,
        #[serde(rename = "Items", with = "crate::json::option_vec_ignore_null", skip_serializing_if = "Option::is_none")]
        pub legacy_items: Option<Vec<BoardItem>> => "Items" = None,
        #[serde(rename = "Boxes", with = "crate::json::option_vec_ignore_null", skip_serializing_if = "Option::is_none")]
        pub legacy_boxes: Option<Vec<BoardCell>> => "Boxes" = None
    }
}

impl Whiteboard {
    pub const MAX_CELLS: i32 = 12;
    pub const DEFAULT_COLUMNS: i32 = 3;
    pub const DEFAULT_ROWS: i32 = 2;
    pub const DEFAULT_CELL_SIZE: f64 = 500.0;

    pub fn all_items(&self) -> impl Iterator<Item = &BoardItem> {
        self.cells.iter().flat_map(|cell| cell.items.iter())
    }

    pub fn cell_rect(&self, index: i32) -> BoardRect {
        BoardRect::new(
            (index % self.columns) as f64 * self.cell_size,
            (index / self.columns) as f64 * self.cell_size,
            self.cell_size,
            self.cell_size,
        )
    }

    pub fn to_local(&self, index: i32, point: BoardPoint) -> BoardPoint {
        let cell = self.cell_rect(index);
        BoardPoint::new(point.x - cell.x, point.y - cell.y)
    }

    /// Index of the cell under a board-coordinate point, or -1 outside.
    pub fn cell_at(&self, point: BoardPoint) -> i32 {
        if point.x < 0.0 || point.y < 0.0 {
            return -1;
        }
        let column = (point.x / self.cell_size) as i32;
        let row = (point.y / self.cell_size) as i32;
        if column < self.columns && row < self.rows {
            row * self.columns + column
        } else {
            -1
        }
    }

    fn locate_item(&self, item: &BoardItem) -> Option<(usize, usize)> {
        // Preserve reference identity when the caller borrowed directly from
        // this board, with value matching as a safe owned-Rust convenience.
        for (cell_index, cell) in self.cells.iter().enumerate() {
            if let Some(item_index) = cell
                .items
                .iter()
                .position(|candidate| std::ptr::eq(candidate, item))
            {
                return Some((cell_index, item_index));
            }
        }
        for (cell_index, cell) in self.cells.iter().enumerate() {
            if let Some(item_index) = cell.items.iter().position(|candidate| candidate == item) {
                return Some((cell_index, item_index));
            }
        }
        None
    }

    pub fn index_of_cell_with(&self, item: &BoardItem) -> i32 {
        self.locate_item(item)
            .map(|(cell, _)| cell as i32)
            .unwrap_or(-1)
    }

    pub fn hit_test(&self, point: BoardPoint, tolerance: f64) -> Option<(i32, &BoardItem)> {
        let index = self.cell_at(point);
        if index < 0 {
            return None;
        }
        let cell = self.cells.get(index as usize)?;
        cell.hit_test(self.to_local(index, point), tolerance)
            .map(|item| (index, item))
    }

    /// Move an item to a target cell, preserving board position as far as
    /// possible and then nudging its bounds inside that cell.
    pub fn move_item_to_cell(&mut self, item: &BoardItem, target: i32) {
        let Some((source, item_index)) = self.locate_item(item) else {
            return;
        };
        self.move_item_at(source as i32, item_index as i32, target);
    }

    /// Index-based variant for UI code that already has a selection index.
    pub fn move_item_at(&mut self, source: i32, item_index: i32, target: i32) {
        if source < 0
            || item_index < 0
            || target < 0
            || source >= self.cells.len() as i32
            || target >= self.cells.len() as i32
            || source == target
            || item_index >= self.cells[source as usize].items.len() as i32
        {
            return;
        }
        let from = self.cell_rect(source);
        let to = self.cell_rect(target);
        let mut item = self.cells[source as usize]
            .items
            .remove(item_index as usize);
        item.move_by(from.x - to.x, from.y - to.y);
        let bounds = item.bounds();
        let dx = if bounds.width >= self.cell_size {
            -bounds.x
        } else {
            bounds.x.clamp(0.0, self.cell_size - bounds.width) - bounds.x
        };
        let dy = if bounds.height >= self.cell_size {
            -bounds.y
        } else {
            bounds.y.clamp(0.0, self.cell_size - bounds.height) - bounds.y
        };
        item.move_by(dx, dy);
        self.cells[target as usize].items.push(item);
    }

    pub fn swap_cells(&mut self, a: i32, b: i32) {
        if a == b || a < 0 || b < 0 || a >= self.cells.len() as i32 || b >= self.cells.len() as i32
        {
            return;
        }
        self.cells.swap(a as usize, b as usize);
    }

    /// Number of items that a proposed grid size would drop.
    pub fn items_outside(&self, rows: i32, columns: i32) -> i32 {
        let mut count = 0;
        for index in 0..self.cells.len() as i32 {
            if index / self.columns >= rows || index % self.columns >= columns {
                count += self.cells[index as usize].items.len() as i32;
            }
        }
        count
    }

    /// Resize while keeping every retained cell at its original row/column.
    pub fn resize(&mut self, rows: i32, columns: i32) {
        let rows = rows.clamp(1, Self::MAX_CELLS);
        let columns = columns.clamp(1, Self::MAX_CELLS);
        let mut old_cells = std::mem::take(&mut self.cells);
        let mut cells = Vec::with_capacity((rows * columns) as usize);
        for row in 0..rows {
            for column in 0..columns {
                let old_index = row * self.columns + column;
                let cell = if row < self.rows
                    && column < self.columns
                    && old_index >= 0
                    && old_index < old_cells.len() as i32
                {
                    std::mem::take(&mut old_cells[old_index as usize])
                } else {
                    BoardCell::default()
                };
                cells.push(cell);
            }
        }
        self.cells = cells;
        self.rows = rows;
        self.columns = columns;
    }

    pub fn extent(&self) -> BoardRect {
        BoardRect::new(
            0.0,
            0.0,
            self.columns as f64 * self.cell_size,
            self.rows as f64 * self.cell_size,
        )
    }

    /// Fix grid values and migrate pre-cell and short-lived boxed layouts.
    pub fn normalize(&mut self) -> &mut Self {
        if self.cell_size < 50.0 || self.cell_size.is_nan() {
            self.cell_size = Self::DEFAULT_CELL_SIZE;
        }
        if self.grid_size <= 0.0 || self.grid_size.is_nan() {
            self.grid_size = 50.0;
        }

        if let Some(mut legacy) = self.legacy_items.take()
            && !legacy.is_empty()
        {
            const MARGIN: f64 = 40.0;
            let mut extent: Option<BoardRect> = None;
            for item in &legacy {
                extent = Some(match extent {
                    Some(current) => current.union(item.bounds()),
                    None => item.bounds(),
                });
            }
            let extent = extent.expect("nonempty legacy items have an extent");
            for item in &mut legacy {
                item.move_by(MARGIN - extent.x, MARGIN - extent.y);
            }
            self.cell_size = self
                .cell_size
                .max(extent.width.max(extent.height) + 2.0 * MARGIN);
            self.cells.insert(0, BoardCell { items: legacy });
        }

        if let Some(boxes) = self.legacy_boxes.take()
            && !boxes.is_empty()
            && self.cells.is_empty()
        {
            self.cells = boxes;
            self.columns = self.columns.clamp(1, Self::MAX_CELLS);
            self.rows = (self.cells.len() as i32 + self.columns - 1) / self.columns;
            self.cell_size = 800.0;
        }

        let mut rows = self.rows.clamp(1, Self::MAX_CELLS);
        let columns = self.columns.clamp(1, Self::MAX_CELLS);
        while (self.cells.len() as i32) < rows * columns {
            self.cells.push(BoardCell::default());
        }
        // Damaged files with extra cells gain rows instead of losing items.
        while self.cells.len() as i32 > rows * columns && rows < Self::MAX_CELLS {
            rows += 1;
        }
        while (self.cells.len() as i32) < rows * columns {
            self.cells.push(BoardCell::default());
        }
        self.cells.truncate((rows * columns) as usize);
        self.rows = rows;
        self.columns = columns;
        self
    }

    pub fn normalized(mut self) -> Self {
        self.normalize();
        self
    }

    /// Replace the mutable board content. As in C#, legacy migration fields
    /// are not part of this undo/redo snapshot.
    pub fn copy_from(&mut self, other: &Whiteboard) {
        self.cells = other.cells.clone();
        self.columns = other.columns;
        self.rows = other.rows;
        self.cell_size = other.cell_size;
        self.show_grid = other.show_grid;
        self.grid_size = other.grid_size;
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        crate::json::to_string_compact(self)
    }

    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        let parsed: Option<Self> = crate::json::from_str_lenient(json)?;
        Ok(parsed.unwrap_or_default().normalized())
    }
}
