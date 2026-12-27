//! Free/ad-hoc team cards and the standalone 1708×960 PNG renderer.
//!
//! The rasterizer uses the same tiny-skia/fontdue/image dependencies as the
//! whiteboard exporter. Missing or broken artwork is represented by fallback
//! drawings and returned as inline warnings; it does not make an otherwise
//! valid card impossible to export.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use egui::{RichText, TextEdit, TextureHandle, Ui};
use fontdue::layout::{CoordinateSystem, Layout, LayoutSettings, TextStyle};
use fontdue::{Font, FontSettings};
use image::{DynamicImage, ImageFormat, RgbaImage};
use pokemon_rpg_studio_core::data::GameData;
use pokemon_rpg_studio_core::models::{Formatting, TeamRecord, TeamSlot};
use tiny_skia::{
    FillRule, FilterQuality, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint,
    PremultipliedColorU8, Shader, Transform,
};

pub use crate::pages::teams::{
    RARITY_OPTIONS, SharedTeamWorkspace, SharedTeamsWorkspace, THEME_TYPES, TeamCardMode,
    TeamNavigationRequest, TeamWorkspace, TeamWorkspaceError, TeamWorkspaceResult,
};
use crate::pages::teams::{
    canonical_theme, normalize_level_input, normalize_rarity, show_sprite_fallback,
    texture_from_image,
};
use crate::services::{FileDialogOptions, FileDialogs, FileFilter, ImageTextureCache};
use crate::theme::{SPACING_SM, context_palette};
use crate::widgets::card;

pub const CARD_WIDTH: u32 = 854;
pub const CARD_HEIGHT: u32 = 480;
pub const CARD_SCALE: u32 = 2;
pub const EXPORT_WIDTH: u32 = CARD_WIDTH * CARD_SCALE;
pub const EXPORT_HEIGHT: u32 = CARD_HEIGHT * CARD_SCALE;
pub const DEFAULT_TEAM_NAME: &str = "My Team";
const MAX_IMAGE_SIDE: u32 = 16_384;

/// One resolved slot in a render input. `image_path` is allowed to be stale or
/// invalid so the renderer can report the problem and draw fallback artwork.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamCardSlot {
    pub pokemon_name: String,
    pub label: String,
    pub types: Vec<String>,
    pub image_path: Option<PathBuf>,
    pub level: String,
    pub rarity: String,
    pub is_mega: bool,
}

impl Default for TeamCardSlot {
    fn default() -> Self {
        Self {
            pokemon_name: String::new(),
            label: String::new(),
            types: Vec::new(),
            image_path: None,
            level: String::new(),
            rarity: "normal".to_owned(),
            is_mega: false,
        }
    }
}

impl TeamCardSlot {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        pokemon_name: impl Into<String>,
        label: impl Into<String>,
        types: Vec<String>,
        image_path: Option<PathBuf>,
        level: impl Into<String>,
        rarity: impl Into<String>,
        is_mega: bool,
    ) -> Self {
        Self {
            pokemon_name: pokemon_name.into(),
            label: label.into(),
            types,
            image_path,
            level: level.into(),
            rarity: rarity.into(),
            is_mega,
        }
    }

    pub fn display_label(&self) -> String {
        if self.label.trim().is_empty() {
            Formatting::title_case(&self.pokemon_name)
        } else {
            self.label.clone()
        }
    }
}

/// Complete input for a card render. The renderer pads/truncates `slots` to
/// six entries, just like `TeamRecord::normalize`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamCardInput {
    pub team_name: String,
    pub theme_type: String,
    pub trainer_image_path: Option<PathBuf>,
    pub slots: Vec<Option<TeamCardSlot>>,
}

impl Default for TeamCardInput {
    fn default() -> Self {
        Self {
            team_name: String::new(),
            theme_type: "Fire".to_owned(),
            trainer_image_path: None,
            slots: empty_card_slots(),
        }
    }
}

impl TeamCardInput {
    pub fn new(
        team_name: impl Into<String>,
        theme_type: impl Into<String>,
        trainer_image_path: Option<PathBuf>,
        slots: Vec<Option<TeamCardSlot>>,
    ) -> Self {
        let mut slots = slots;
        slots.resize_with(6, || None);
        slots.truncate(6);
        Self {
            team_name: team_name.into(),
            theme_type: theme_type.into(),
            trainer_image_path,
            slots,
        }
    }

    pub fn occupied_slots(&self) -> usize {
        self.slots
            .iter()
            .flatten()
            .filter(|slot| !slot.pokemon_name.trim().is_empty())
            .count()
    }
}

fn empty_card_slots() -> Vec<Option<TeamCardSlot>> {
    (0..6).map(|_| None).collect()
}

/// A successful rasterization plus non-fatal artwork diagnostics.
#[derive(Clone, Debug)]
pub struct TeamCardRenderReport {
    pub image: RgbaImage,
    pub errors: Vec<String>,
}

impl TeamCardRenderReport {
    pub fn width(&self) -> u32 {
        self.image.width()
    }

    pub fn height(&self) -> u32 {
        self.image.height()
    }
}

/// Build a renderer input from a core record and injected game data. The
/// closure is the artwork boundary, allowing the workspace to use its
/// `ImageResolver` without making the renderer depend on app services.
pub fn build_team_card_input<F>(
    team: &TeamRecord,
    data: &GameData,
    resolve_sprite: F,
) -> TeamCardInput
where
    F: Fn(&str, bool) -> Option<PathBuf>,
{
    let mut slots = empty_card_slots();
    for (index, slot) in team.slots.iter().take(6).enumerate() {
        let Some(slot) = slot.as_ref() else {
            continue;
        };
        if slot.pokemon_name.trim().is_empty() {
            continue;
        }
        let species = data.find_pokemon(&slot.pokemon_name);
        let pokemon_name = species
            .map(|species| species.name.clone())
            .unwrap_or_else(|| slot.pokemon_name.trim().to_owned());
        let types = species
            .map(|species| species.pokemon_types.clone())
            .unwrap_or_default();
        let image_path = resolve_sprite(&pokemon_name, slot.is_mega);
        slots[index] = Some(TeamCardSlot {
            label: Formatting::title_case(&pokemon_name),
            pokemon_name,
            types,
            image_path,
            level: slot.level.clone(),
            rarity: normalize_rarity(&slot.rarity),
            is_mega: slot.is_mega,
        });
    }
    TeamCardInput::new(
        team.name.clone(),
        canonical_theme(&team.selected_type),
        team.trainer_image_path
            .as_ref()
            .filter(|path| !path.trim().is_empty())
            .map(PathBuf::from),
        slots,
    )
}

/// Namespace matching the original `TeamCardRenderer` service.
pub struct TeamCardRenderer;

impl TeamCardRenderer {
    pub const WIDTH: u32 = CARD_WIDTH;
    pub const HEIGHT: u32 = CARD_HEIGHT;
    pub const SCALE: u32 = CARD_SCALE;
    pub const EXPORT_WIDTH: u32 = EXPORT_WIDTH;
    pub const EXPORT_HEIGHT: u32 = EXPORT_HEIGHT;
    pub const DEFAULT_TEAM_NAME: &'static str = DEFAULT_TEAM_NAME;
    pub const THEME_TYPES: [&'static str; 21] = crate::pages::teams::THEME_TYPES;

    pub fn theme_types() -> &'static [&'static str; 21] {
        &THEME_TYPES
    }

    /// Return the three reference hex colors for a theme. Unknown values use
    /// the reference's warm fallback rather than panicking.
    pub fn theme_for(value: &str) -> [&'static str; 3] {
        let value = value.trim();
        if value.eq_ignore_ascii_case("Bug") {
            ["#6f9f2e", "#9fd65a", "#dff5a8"]
        } else if value.eq_ignore_ascii_case("Dark") {
            ["#171312", "#332927", "#6a5a54"]
        } else if value.eq_ignore_ascii_case("Dragon") {
            ["#4f2f9f", "#7b57dc", "#c1aeff"]
        } else if value.eq_ignore_ascii_case("Electric") {
            ["#c69312", "#f4d232", "#fff1a8"]
        } else if value.eq_ignore_ascii_case("Fairy") {
            ["#d58fb5", "#efbdd3", "#ffeaf3"]
        } else if value.eq_ignore_ascii_case("Fighting") {
            ["#8f4e3d", "#c9775f", "#efb29e"]
        } else if value.eq_ignore_ascii_case("Fire") {
            ["#c85e1f", "#ef8c36", "#ffd1a3"]
        } else if value.eq_ignore_ascii_case("Flying") {
            ["#9b8dd6", "#c3b7ef", "#ece8ff"]
        } else if value.eq_ignore_ascii_case("Ghost") {
            ["#473464", "#6c52a0", "#b9a8e0"]
        } else if value.eq_ignore_ascii_case("Grass") {
            ["#2f8a3a", "#59b85f", "#bfe9a8"]
        } else if value.eq_ignore_ascii_case("Ground") {
            ["#b48a52", "#d7b17a", "#f2dfba"]
        } else if value.eq_ignore_ascii_case("Ice") {
            ["#7ccfe3", "#a8e6f4", "#e2fbff"]
        } else if value.eq_ignore_ascii_case("Normal") {
            ["#7d7d7d", "#b0b0b0", "#e4e4e4"]
        } else if value.eq_ignore_ascii_case("Poison") {
            ["#5c2468", "#8a3e9f", "#cf9de2"]
        } else if value.eq_ignore_ascii_case("Psychic") {
            ["#d75c9a", "#ef95bf", "#ffd7e9"]
        } else if value.eq_ignore_ascii_case("Rock") {
            ["#9a764d", "#c59a6d", "#ead0aa"]
        } else if value.eq_ignore_ascii_case("Steel") {
            ["#7f8b94", "#b4c0c8", "#e5edf2"]
        } else if value.eq_ignore_ascii_case("Water") {
            ["#2d7fcb", "#63a9e9", "#c0e2ff"]
        } else if value.eq_ignore_ascii_case("Light") {
            ["#e4d57a", "#f4e79f", "#fff7d1"]
        } else if value.eq_ignore_ascii_case("Data") {
            ["#111111", "#2c2c2c", "#727272"]
        } else if value.eq_ignore_ascii_case("Sound") {
            ["#424242", "#6a6a6a", "#b5b5b5"]
        } else {
            ["#6d2a22", "#b84b3b", "#f0d0a0"]
        }
    }

    pub fn render_detailed(input: &TeamCardInput) -> Result<TeamCardRenderReport, String> {
        rasterize_card(input)
    }

    pub fn render(input: &TeamCardInput) -> Result<RgbaImage, String> {
        Ok(Self::render_detailed(input)?.image)
    }

    pub fn render_png(input: &TeamCardInput) -> Result<RgbaImage, String> {
        Self::render(input)
    }

    pub fn encode_png(image: &RgbaImage) -> Result<Vec<u8>, String> {
        let mut cursor = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image.clone())
            .write_to(&mut cursor, ImageFormat::Png)
            .map_err(|error| format!("Could not encode team card PNG: {error}"))?;
        Ok(cursor.into_inner())
    }

    pub fn save_png(image: &RgbaImage, path: impl AsRef<Path>) -> Result<(), String> {
        let path = path.as_ref();
        image
            .save_with_format(path, ImageFormat::Png)
            .map_err(|error| format!("Could not save team card PNG {}: {error}", path.display()))
    }

    pub fn png_bytes(input: &TeamCardInput) -> Result<Vec<u8>, String> {
        Self::encode_png(&Self::render_png(input)?)
    }

    pub fn export_png(input: &TeamCardInput, path: impl AsRef<Path>) -> Result<(), String> {
        Self::save_png(&Self::render_png(input)?, path)
    }
}

pub fn render_png(input: &TeamCardInput) -> Result<RgbaImage, String> {
    TeamCardRenderer::render_png(input)
}

pub fn png_bytes(input: &TeamCardInput) -> Result<Vec<u8>, String> {
    TeamCardRenderer::png_bytes(input)
}

pub fn export_png(input: &TeamCardInput, path: impl AsRef<Path>) -> Result<(), String> {
    TeamCardRenderer::export_png(input, path)
}

#[derive(Clone, Copy)]
struct CardRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl CardRect {
    fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    fn tiny(self) -> Option<tiny_skia::Rect> {
        tiny_skia::Rect::from_ltrb(
            logical(self.x),
            logical(self.y),
            logical(self.x + self.w),
            logical(self.y + self.h),
        )
    }
}

struct ExportFonts {
    regular: Font,
    bold: Font,
}

fn logical(value: f32) -> f32 {
    value * CARD_SCALE as f32
}

fn default_font_bytes() -> Result<Vec<u8>, String> {
    let definitions = egui::FontDefinitions::default();
    definitions
        .font_data
        .get("Ubuntu-Light")
        .or_else(|| definitions.font_data.get("Ubuntu-Regular"))
        .or_else(|| definitions.font_data.values().next())
        .map(|font| font.bytes().to_vec())
        .ok_or_else(|| "No bundled font is available for PNG text export.".to_owned())
}

fn load_fonts() -> Result<ExportFonts, String> {
    let definitions = egui::FontDefinitions::default();
    let regular_bytes = default_font_bytes()?;
    let bold_bytes = definitions
        .font_data
        .get("Ubuntu-Bold")
        .map(|font| font.bytes().to_vec())
        .unwrap_or_else(|| regular_bytes.clone());
    let regular = Font::from_bytes(regular_bytes, FontSettings::default())
        .map_err(|error| format!("Could not load the PNG export font: {error}"))?;
    let bold = Font::from_bytes(bold_bytes, FontSettings::default())
        .map_err(|error| format!("Could not load the PNG bold font: {error}"))?;
    Ok(ExportFonts { regular, bold })
}

fn hex_color(value: &str) -> egui::Color32 {
    let value = value.trim().trim_start_matches('#');
    let parse = |range: std::ops::Range<usize>| {
        u8::from_str_radix(value.get(range).unwrap_or("00"), 16).unwrap_or(0)
    };
    if value.len() >= 6 {
        egui::Color32::from_rgb(parse(0..2), parse(2..4), parse(4..6))
    } else {
        egui::Color32::GRAY
    }
}

fn alpha(color: egui::Color32, alpha: u8) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

fn paint(color: egui::Color32) -> Paint<'static> {
    Paint {
        shader: Shader::SolidColor(tiny_skia::Color::from_rgba8(
            color.r(),
            color.g(),
            color.b(),
            color.a(),
        )),
        anti_alias: true,
        ..Paint::default()
    }
}

fn stroke(width: f32) -> tiny_skia::Stroke {
    tiny_skia::Stroke {
        width: logical(width).max(0.1),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..tiny_skia::Stroke::default()
    }
}

fn fill_rect(pixmap: &mut Pixmap, rect: CardRect, color: egui::Color32) {
    if let Some(rect) = rect.tiny() {
        pixmap.fill_path(
            &PathBuilder::from_rect(rect),
            &paint(color),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn stroke_rect(pixmap: &mut Pixmap, rect: CardRect, width: f32, color: egui::Color32) {
    if let Some(rect) = rect.tiny() {
        pixmap.stroke_path(
            &PathBuilder::from_rect(rect),
            &paint(color),
            &stroke(width),
            Transform::identity(),
            None,
        );
    }
}

fn fill_circle(pixmap: &mut Pixmap, x: f32, y: f32, radius: f32, color: egui::Color32) {
    if let Some(path) = PathBuilder::from_circle(logical(x), logical(y), logical(radius)) {
        pixmap.fill_path(
            &path,
            &paint(color),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn fill_polygon(
    pixmap: &mut Pixmap,
    points: &[(f32, f32)],
    fill: egui::Color32,
    border: Option<(f32, egui::Color32)>,
) {
    if points.is_empty() {
        return;
    }
    let mut builder = PathBuilder::new();
    builder.move_to(logical(points[0].0), logical(points[0].1));
    for point in &points[1..] {
        builder.line_to(logical(point.0), logical(point.1));
    }
    builder.close();
    let Some(path) = builder.finish() else {
        return;
    };
    pixmap.fill_path(
        &path,
        &paint(fill),
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    if let Some((width, color)) = border {
        pixmap.stroke_path(
            &path,
            &paint(color),
            &stroke(width),
            Transform::identity(),
            None,
        );
    }
}

fn draw_gradient(pixmap: &mut Pixmap, theme: [&str; 3]) {
    let colors = theme.map(|value| {
        let color = hex_color(value);
        (color.r(), color.g(), color.b())
    });
    let width = pixmap.width().max(1);
    let height = pixmap.height().max(1);
    for (index, pixel) in pixmap.pixels_mut().iter_mut().enumerate() {
        let x = index as u32 % width;
        let y = index as u32 / width;
        let t = ((x as f32 / width as f32) + (y as f32 / height as f32)) * 0.5;
        let (a, b, local) = if t <= 0.55 {
            (colors[0], colors[1], t / 0.55)
        } else {
            (colors[1], colors[2], (t - 0.55) / 0.45)
        };
        let mix = |left: u8, right: u8| {
            (left as f32 + (right as f32 - left as f32) * local).round() as u8
        };
        *pixel = PremultipliedColorU8::from_rgba(mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2), 255)
            .unwrap_or(PremultipliedColorU8::TRANSPARENT);
    }
}

#[derive(Clone, Copy)]
enum TextAlign {
    Left,
    Center,
    Right,
}

fn text_width(font: &Font, text: &str, px: f32) -> f32 {
    text.chars()
        .map(|character| font.metrics(character, px).advance_width)
        .sum()
}

fn truncate_line(font: &Font, text: &str, px: f32, max_width: f32) -> String {
    if text_width(font, text, px) <= max_width {
        return text.to_owned();
    }
    let mut result = String::new();
    for character in text.chars() {
        let mut candidate = result.clone();
        candidate.push(character);
        if text_width(font, &candidate, px) > max_width {
            break;
        }
        result = candidate;
    }
    if !result.is_empty() {
        result.pop();
    }
    result.push('…');
    result
}

fn wrap_text(font: &Font, text: &str, px: f32, max_width: f32, max_lines: usize) -> Vec<String> {
    if max_lines == 0 {
        return Vec::new();
    }
    if max_lines == 1 {
        return vec![truncate_line(font, text, px, max_width)];
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_owned()
        } else {
            format!("{current} {word}")
        };
        if text_width(font, &candidate, px) <= max_width {
            current = candidate;
            continue;
        }
        if !current.is_empty() {
            lines.push(std::mem::take(&mut current));
            if lines.len() == max_lines {
                break;
            }
        }
        if text_width(font, word, px) > max_width {
            current = truncate_line(font, word, px, max_width);
        } else {
            current = word.to_owned();
        }
    }
    if lines.len() < max_lines && !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    if text.split_whitespace().count() > 0
        && lines.len() == max_lines
        && text_width(font, &lines[max_lines - 1], px) >= max_width
    {
        lines[max_lines - 1] = truncate_line(font, &lines[max_lines - 1], px, max_width);
    }
    lines
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    pixmap: &mut Pixmap,
    font: &Font,
    text: &str,
    x: f32,
    y: f32,
    size: f32,
    color: egui::Color32,
    max_width: f32,
    max_lines: usize,
    align: TextAlign,
    middle: bool,
) -> Result<f32, String> {
    if text.trim().is_empty() || max_width <= 0.0 || max_lines == 0 {
        return Ok(0.0);
    }
    let mut fitted = size;
    let minimum = size * 0.7;
    let longest = text
        .split_whitespace()
        .map(|word| text_width(font, word, logical(size)))
        .fold(0.0_f32, f32::max);
    while fitted > minimum
        && ((max_lines == 1 && text_width(font, text, logical(fitted)) > logical(max_width))
            || (max_lines > 1 && longest > logical(max_width)))
    {
        fitted -= 0.5;
    }
    let px = logical(fitted);
    let lines = wrap_text(font, text, px, logical(max_width), max_lines);
    let line_height = font
        .horizontal_line_metrics(px)
        .map(|metrics| metrics.new_line_size)
        .unwrap_or(px * 1.2)
        / CARD_SCALE as f32;
    let total_height = line_height * lines.len() as f32;
    let start_y = if middle { y - total_height * 0.5 } else { y };
    for (index, line) in lines.iter().enumerate() {
        let width = text_width(font, line, px) / CARD_SCALE as f32;
        let line_x = match align {
            TextAlign::Left => x,
            TextAlign::Center => x - width * 0.5,
            TextAlign::Right => x - width,
        };
        draw_text_line(
            pixmap,
            font,
            line,
            line_x,
            start_y + index as f32 * line_height,
            fitted,
            color,
        )?;
    }
    Ok(total_height)
}

fn draw_text_line(
    pixmap: &mut Pixmap,
    font: &Font,
    text: &str,
    x: f32,
    y: f32,
    size: f32,
    color: egui::Color32,
) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    let mut layout = Layout::new(CoordinateSystem::PositiveYDown);
    layout.reset(&LayoutSettings {
        x: logical(x),
        y: logical(y),
        ..LayoutSettings::default()
    });
    let fonts = [font];
    layout.append(&fonts, &TextStyle::new(text, logical(size), 0));
    for glyph in layout.glyphs() {
        let (metrics, bitmap) = font.rasterize_config(glyph.key);
        if metrics.width == 0 || metrics.height == 0 {
            continue;
        }
        if bitmap.len() < metrics.width.saturating_mul(metrics.height) {
            return Err("Font rasterizer returned an incomplete glyph bitmap.".to_owned());
        }
        let mut glyph_pixmap = Pixmap::new(metrics.width as u32, metrics.height as u32)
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
            None,
        );
    }
    Ok(())
}

fn premultiplied(color: egui::Color32, coverage: u8) -> PremultipliedColorU8 {
    let alpha = ((color.a() as u16 * coverage as u16 + 127) / 255) as u8;
    let multiply = |channel: u8| ((channel as u16 * alpha as u16 + 127) / 255) as u8;
    PremultipliedColorU8::from_rgba(
        multiply(color.r()),
        multiply(color.g()),
        multiply(color.b()),
        alpha,
    )
    .unwrap_or(PremultipliedColorU8::TRANSPARENT)
}

fn load_image(path: &Path) -> Result<DynamicImage, String> {
    let bytes = std::fs::read(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let image = image::load_from_memory(&bytes)
        .map_err(|error| format!("could not decode {}: {error}", path.display()))?;
    if image.width() == 0
        || image.height() == 0
        || image.width() > MAX_IMAGE_SIDE
        || image.height() > MAX_IMAGE_SIDE
    {
        return Err(format!(
            "image {} has unsupported dimensions {}×{}",
            path.display(),
            image.width(),
            image.height()
        ));
    }
    Ok(image)
}

fn draw_image(
    pixmap: &mut Pixmap,
    image: &DynamicImage,
    target: CardRect,
    cover: bool,
) -> Result<(), String> {
    let target_width = logical(target.w).round().max(1.0) as u32;
    let target_height = logical(target.h).round().max(1.0) as u32;
    let source_width = image.width().max(1);
    let source_height = image.height().max(1);
    let (resized, offset_x, offset_y) = if cover {
        let source_ratio = source_width as f32 / source_height as f32;
        let target_ratio = target_width as f32 / target_height as f32;
        let (crop_x, crop_y, crop_width, crop_height) = if source_ratio > target_ratio {
            let width = (source_height as f32 * target_ratio).round() as u32;
            (
                (source_width - width.min(source_width)) / 2,
                0,
                width.min(source_width),
                source_height,
            )
        } else {
            let height = (source_width as f32 / target_ratio).round() as u32;
            (
                0,
                (source_height - height.min(source_height)) / 2,
                source_width,
                height.min(source_height),
            )
        };
        let cropped =
            image::imageops::crop_imm(image, crop_x, crop_y, crop_width.max(1), crop_height.max(1))
                .to_image();
        (
            DynamicImage::ImageRgba8(cropped).resize_exact(
                target_width,
                target_height,
                image::imageops::FilterType::Lanczos3,
            ),
            logical(target.x).round() as i32,
            logical(target.y).round() as i32,
        )
    } else {
        let scale = (target_width as f32 / source_width as f32)
            .min(target_height as f32 / source_height as f32);
        let width = (source_width as f32 * scale).round().max(1.0) as u32;
        let height = (source_height as f32 * scale).round().max(1.0) as u32;
        (
            image.resize_exact(width, height, image::imageops::FilterType::Lanczos3),
            (logical(target.x) + (logical(target.w) - width as f32) * 0.5).round() as i32,
            (logical(target.y) + (logical(target.h) - height as f32) * 0.5).round() as i32,
        )
    };
    let rgba = resized.to_rgba8();
    let mut sprite = Pixmap::new(rgba.width(), rgba.height())
        .ok_or_else(|| "Could not allocate an image sprite for PNG export.".to_owned())?;
    for (pixel, channels) in sprite
        .pixels_mut()
        .iter_mut()
        .zip(rgba.as_raw().as_chunks::<4>().0)
    {
        *pixel = premultiplied(
            egui::Color32::from_rgba_unmultiplied(
                channels[0],
                channels[1],
                channels[2],
                channels[3],
            ),
            255,
        );
    }
    pixmap.draw_pixmap(
        offset_x,
        offset_y,
        sprite.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..PixmapPaint::default()
        },
        Transform::identity(),
        None,
    );
    Ok(())
}

fn draw_sprite_fallback(
    pixmap: &mut Pixmap,
    fonts: &ExportFonts,
    rect: CardRect,
    label: &str,
    occupied: bool,
    has_error: bool,
) -> Result<(), String> {
    fill_rect(pixmap, rect, hex_color("#ead7c1"));
    let center_x = rect.x + rect.w * 0.5;
    let center_y = rect.y + rect.h * 0.38;
    fill_circle(
        pixmap,
        center_x,
        center_y,
        rect.w.min(rect.h) * 0.22,
        alpha(hex_color("#6a3b34"), 45),
    );
    fill_circle(
        pixmap,
        center_x,
        center_y,
        rect.w.min(rect.h) * 0.12,
        alpha(hex_color("#fff9f2"), 180),
    );
    draw_text(
        pixmap,
        &fonts.bold,
        if occupied { "No image" } else { "Empty" },
        center_x,
        rect.y + rect.h * 0.72,
        13.0,
        alpha(hex_color("#6a3b34"), 150),
        rect.w - 8.0,
        1,
        TextAlign::Center,
        false,
    )?;
    if occupied && !label.trim().is_empty() {
        draw_text(
            pixmap,
            &fonts.regular,
            &label.chars().take(1).collect::<String>(),
            center_x,
            center_y - 8.0,
            18.0,
            alpha(hex_color("#6a3b34"), 180),
            rect.w - 12.0,
            1,
            TextAlign::Center,
            false,
        )?;
    }
    if has_error {
        draw_text(
            pixmap,
            &fonts.bold,
            "!",
            rect.x + rect.w - 5.0,
            rect.y + 3.0,
            15.0,
            hex_color("#b84b3b"),
            12.0,
            1,
            TextAlign::Right,
            false,
        )?;
    }
    Ok(())
}

fn draw_trainer_fallback(
    pixmap: &mut Pixmap,
    fonts: &ExportFonts,
    rect: CardRect,
    has_error: bool,
) -> Result<(), String> {
    fill_rect(pixmap, rect, hex_color("#efe2d0"));
    let center_x = rect.x + rect.w * 0.5;
    fill_circle(
        pixmap,
        center_x,
        rect.y + rect.h * 0.32,
        rect.w * 0.13,
        alpha(hex_color("#6a3b34"), 55),
    );
    fill_rect(
        pixmap,
        CardRect::new(
            rect.x + rect.w * 0.25,
            rect.y + rect.h * 0.48,
            rect.w * 0.5,
            rect.h * 0.25,
        ),
        alpha(hex_color("#6a3b34"), 45),
    );
    draw_text(
        pixmap,
        &fonts.bold,
        "Trainer image",
        center_x,
        rect.y + rect.h * 0.82,
        15.0,
        alpha(hex_color("#6a3b34"), 140),
        rect.w - 20.0,
        1,
        TextAlign::Center,
        false,
    )?;
    if has_error {
        draw_text(
            pixmap,
            &fonts.bold,
            "Image unavailable",
            center_x,
            rect.y + rect.h * 0.90,
            11.0,
            hex_color("#b84b3b"),
            rect.w - 20.0,
            1,
            TextAlign::Center,
            false,
        )?;
    }
    Ok(())
}

fn draw_star(
    pixmap: &mut Pixmap,
    center: egui::Pos2,
    outer: f32,
    inner: f32,
    color: egui::Color32,
    points: usize,
    sparkle: bool,
) {
    let mut vertices = Vec::with_capacity(points * 2);
    for index in 0..points * 2 {
        let angle = std::f32::consts::PI * 2.0 * index as f32 / (points * 2) as f32
            - std::f32::consts::FRAC_PI_2;
        let radius = if index % 2 == 0 { outer } else { inner };
        vertices.push((
            center.x + angle.cos() * radius,
            center.y + angle.sin() * radius,
        ));
    }
    fill_polygon(
        pixmap,
        &vertices,
        color,
        Some((1.5, alpha(hex_color("#4f2a24"), 220))),
    );
    if sparkle {
        fill_circle(
            pixmap,
            center.x - outer * 0.18,
            center.y - outer * 0.18,
            outer * 0.18,
            alpha(egui::Color32::WHITE, 205),
        );
    }
}

fn rasterize_card(input: &TeamCardInput) -> Result<TeamCardRenderReport, String> {
    let fonts = load_fonts()?;
    let mut pixmap = Pixmap::new(EXPORT_WIDTH, EXPORT_HEIGHT).ok_or_else(|| {
        format!("Could not allocate a {EXPORT_WIDTH}×{EXPORT_HEIGHT} PNG pixmap.")
    })?;
    let theme = TeamCardRenderer::theme_for(&input.theme_type);
    draw_gradient(&mut pixmap, theme);
    fill_circle(
        &mut pixmap,
        745.0,
        90.0,
        130.0,
        alpha(hex_color("#fff8ee"), 46),
    );
    fill_circle(
        &mut pixmap,
        90.0,
        420.0,
        110.0,
        alpha(hex_color("#fff8ee"), 31),
    );
    fill_rect(
        &mut pixmap,
        CardRect::new(
            32.0,
            32.0,
            CARD_WIDTH as f32 - 64.0,
            CARD_HEIGHT as f32 - 64.0,
        ),
        alpha(hex_color("#1a110d"), 46),
    );
    fill_rect(
        &mut pixmap,
        CardRect::new(
            36.0,
            36.0,
            CARD_WIDTH as f32 - 72.0,
            CARD_HEIGHT as f32 - 72.0,
        ),
        alpha(hex_color("#fffbf6"), 235),
    );

    let inset_x = 36.0;
    let inset_y = 36.0;
    let inner_w = CARD_WIDTH as f32 - 72.0;
    let inner_h = CARD_HEIGHT as f32 - 72.0;
    let left_w = 344.0;
    let gap = 24.0;
    let right_x = inset_x + left_w + gap;
    let right_w = inner_w - left_w - gap;
    let name = if input.team_name.trim().is_empty() {
        DEFAULT_TEAM_NAME
    } else {
        input.team_name.trim()
    };
    draw_text(
        &mut pixmap,
        &fonts.bold,
        name,
        right_x + right_w * 0.5,
        78.0,
        34.0,
        hex_color("#6a3b34"),
        right_w - 16.0,
        1,
        TextAlign::Center,
        true,
    )?;

    let hero = CardRect::new(
        inset_x + (left_w - 296.0) * 0.5,
        inset_y + (inner_h - 364.0) * 0.5,
        296.0,
        364.0,
    );
    fill_rect(&mut pixmap, hero, hex_color("#efe2d0"));
    let mut errors = Vec::new();
    match input.trainer_image_path.as_deref() {
        Some(path) => match load_image(path) {
            Ok(image) => {
                if let Err(error) = draw_image(&mut pixmap, &image, hero, false) {
                    errors.push(format!("Trainer image: {error}"));
                    draw_trainer_fallback(&mut pixmap, &fonts, hero, true)?;
                }
            }
            Err(error) => {
                errors.push(format!("Trainer image: {error}"));
                draw_trainer_fallback(&mut pixmap, &fonts, hero, true)?;
            }
        },
        None => draw_trainer_fallback(&mut pixmap, &fonts, hero, false)?,
    }
    stroke_rect(&mut pixmap, hero, 2.0, alpha(hex_color("#6a3b34"), 56));

    let cell_w = 198.0;
    let cell_h = 104.0;
    let gap_x = 18.0;
    let gap_y = 12.0;
    let grid_x = right_x + (right_w - (cell_w * 2.0 + gap_x)) * 0.5;
    let grid_y = 98.0;
    for index in 0..6 {
        let slot = input
            .slots
            .get(index)
            .and_then(Option::as_ref)
            .filter(|slot| !slot.pokemon_name.trim().is_empty());
        let x = grid_x + (index % 2) as f32 * (cell_w + gap_x);
        let y = grid_y + (index / 2) as f32 * (cell_h + gap_y);
        let cell = CardRect::new(x, y, cell_w, cell_h);
        fill_rect(&mut pixmap, cell, hex_color("#fff9f2"));
        stroke_rect(&mut pixmap, cell, 2.0, alpha(hex_color("#6a3b34"), 51));
        draw_text(
            &mut pixmap,
            &fonts.bold,
            &format!("#{}", index + 1),
            x + cell_w - 8.0,
            y + 5.0,
            14.0,
            hex_color("#8f3027"),
            40.0,
            1,
            TextAlign::Right,
            false,
        )?;
        let art = CardRect::new(x + 10.0, y + 10.0, 102.0, cell_h - 20.0);
        let text_x = x + 120.0;
        let text_w = cell_w - 132.0;
        let mut artwork_error = false;
        if let Some(slot) = slot {
            match slot.image_path.as_deref() {
                Some(path) => match load_image(path) {
                    Ok(image) => {
                        if let Err(error) = draw_image(&mut pixmap, &image, art, true) {
                            artwork_error = true;
                            errors.push(format!("{} sprite: {error}", slot.pokemon_name));
                        }
                    }
                    Err(error) => {
                        artwork_error = true;
                        errors.push(format!("{} sprite: {error}", slot.pokemon_name));
                    }
                },
                None => {
                    artwork_error = true;
                    errors.push(format!(
                        "No sprite artwork is available for {}.",
                        slot.pokemon_name
                    ));
                }
            }
            if artwork_error {
                draw_sprite_fallback(&mut pixmap, &fonts, art, &slot.pokemon_name, true, true)?;
            }
        } else {
            draw_sprite_fallback(&mut pixmap, &fonts, art, "", false, false)?;
        }

        let display = if let Some(slot) = slot {
            format!(
                "{}{}",
                if slot.is_mega { "(Mega) " } else { "" },
                slot.display_label()
            )
        } else {
            "Open slot".to_owned()
        };
        let name_height = draw_text(
            &mut pixmap,
            &fonts.bold,
            &display,
            text_x,
            y + 28.0,
            14.0,
            hex_color("#4f2a24"),
            text_w,
            2,
            TextAlign::Left,
            false,
        )?;
        if let Some(slot) = slot {
            if !slot.types.is_empty() {
                draw_text(
                    &mut pixmap,
                    &fonts.regular,
                    &slot.types.join(" / "),
                    text_x,
                    y + 28.0 + name_height + 4.0,
                    11.0,
                    alpha(hex_color("#4f2a24"), 209),
                    text_w,
                    2,
                    TextAlign::Left,
                    false,
                )?;
            }
            if !slot.level.trim().is_empty() {
                draw_text(
                    &mut pixmap,
                    &fonts.bold,
                    &format!("Level {}", slot.level),
                    text_x,
                    y + 88.0,
                    13.0,
                    alpha(hex_color("#4f2a24"), 204),
                    text_w,
                    1,
                    TextAlign::Left,
                    false,
                )?;
            }
            match normalize_rarity(&slot.rarity).as_str() {
                "shiny" => draw_star(
                    &mut pixmap,
                    egui::pos2(x + 14.0, y + 14.0),
                    10.0,
                    5.0,
                    hex_color("#f2c94c"),
                    5,
                    false,
                ),
                "platine" => draw_star(
                    &mut pixmap,
                    egui::pos2(x + 14.0, y + 14.0),
                    10.0,
                    3.8,
                    hex_color("#8fdcff"),
                    4,
                    true,
                ),
                _ => {}
            }
        } else {
            draw_text(
                &mut pixmap,
                &fonts.bold,
                "No Pokemon selected",
                text_x,
                y + 72.0,
                13.0,
                alpha(hex_color("#4f2a24"), 184),
                text_w,
                1,
                TextAlign::Left,
                false,
            )?;
        }
    }

    let bytes = pixmap.take_demultiplied();
    let image = RgbaImage::from_raw(EXPORT_WIDTH, EXPORT_HEIGHT, bytes)
        .ok_or_else(|| "The rasterizer returned an invalid RGBA buffer.".to_owned())?;
    Ok(TeamCardRenderReport { image, errors })
}

/// Egui free/ad-hoc card editor bound to the same workspace as `TeamsPage`.
pub struct TeamCardPage {
    workspace: SharedTeamWorkspace,
    image_cache: ImageTextureCache,
    preview: Option<TextureHandle>,
    preview_revision: Option<u64>,
    preview_status: String,
    render_errors: Vec<String>,
    error: Option<String>,
    notice: Option<String>,
}

impl Default for TeamCardPage {
    fn default() -> Self {
        Self::new()
    }
}

impl TeamCardPage {
    /// Independent workspace for tests and standalone card embedding.
    pub fn new() -> Self {
        Self::with_workspace(TeamWorkspace::new_shared())
    }

    pub fn with_workspace(workspace: SharedTeamWorkspace) -> Self {
        Self {
            workspace,
            image_cache: ImageTextureCache::new(),
            preview: None,
            preview_revision: None,
            preview_status: String::new(),
            render_errors: Vec::new(),
            error: None,
            notice: None,
        }
    }

    pub fn with_shared_workspace(workspace: SharedTeamWorkspace) -> Self {
        Self::with_workspace(workspace)
    }

    pub fn workspace(&self) -> SharedTeamWorkspace {
        Rc::clone(&self.workspace)
    }

    pub fn team_workspace(&self) -> SharedTeamWorkspace {
        self.workspace()
    }

    pub fn set_teams(&mut self, teams: Vec<TeamRecord>) {
        self.workspace.borrow_mut().set_teams(teams);
        self.preview_revision = None;
    }

    pub fn set_sheets(&mut self, sheets: Vec<pokemon_rpg_studio_core::models::SheetRecord>) {
        self.workspace.borrow_mut().set_sheets(sheets);
        self.preview_revision = None;
    }

    pub fn set_data(&mut self, data: GameData) {
        self.workspace.borrow_mut().set_data(data);
        self.preview_revision = None;
    }

    pub fn set_data_ref(&mut self, data: &GameData) {
        self.workspace.borrow_mut().set_data_ref(data);
        self.preview_revision = None;
    }

    pub fn set_image_resolver(&mut self, resolver: pokemon_rpg_studio_core::data::ImageResolver) {
        self.workspace.borrow_mut().set_image_resolver(resolver);
        self.image_cache.clear();
        self.preview_revision = None;
    }

    pub fn set_image_resolver_ref(
        &mut self,
        resolver: &pokemon_rpg_studio_core::data::ImageResolver,
    ) {
        self.workspace.borrow_mut().set_image_resolver_ref(resolver);
        self.image_cache.clear();
        self.preview_revision = None;
    }

    pub fn set_shared_image_resolver(
        &mut self,
        resolver: Arc<pokemon_rpg_studio_core::data::ImageResolver>,
    ) {
        self.workspace
            .borrow_mut()
            .set_shared_image_resolver(resolver);
        self.image_cache.clear();
        self.preview_revision = None;
    }

    pub fn records(&self) -> Vec<TeamRecord> {
        self.workspace.borrow().records().to_vec()
    }

    pub fn teams(&self) -> Vec<TeamRecord> {
        self.records()
    }

    pub fn selected_team(&self) -> Option<TeamRecord> {
        self.workspace.borrow().selected_team().cloned()
    }

    pub fn selected_team_id(&self) -> Option<String> {
        self.workspace
            .borrow()
            .selected_team_id()
            .map(str::to_owned)
    }

    pub fn select_team(&mut self, id: &str) -> bool {
        let selected = self.workspace.borrow_mut().select_team(id);
        self.preview_revision = None;
        selected
    }

    pub fn card_team(&self) -> TeamRecord {
        self.workspace.borrow().card_record()
    }

    pub fn card_mode(&self) -> TeamCardMode {
        self.workspace.borrow().card_mode()
    }

    pub fn set_card_team(&mut self, team: TeamRecord) {
        self.workspace.borrow_mut().set_card_team(team);
        self.preview_revision = None;
    }

    pub fn set_ad_hoc_team(&mut self, team: TeamRecord) {
        self.set_card_team(team);
    }

    pub fn load_selected_team(&mut self) -> bool {
        let loaded = self.workspace.borrow_mut().load_selected_team();
        self.preview_revision = None;
        loaded
    }

    pub fn new_ad_hoc_card(&mut self) {
        self.workspace.borrow_mut().new_ad_hoc_card();
        self.preview_revision = None;
    }

    pub fn set_card_name(&mut self, name: &str) {
        self.workspace.borrow_mut().set_card_name(name);
        self.preview_revision = None;
    }

    pub fn set_card_theme(&mut self, theme: &str) {
        self.workspace.borrow_mut().set_card_theme(theme);
        self.preview_revision = None;
    }

    pub fn set_card_trainer_image(&mut self, path: Option<String>) {
        self.workspace.borrow_mut().set_card_trainer_image(path);
        self.preview_revision = None;
    }

    pub fn set_card_slot_pokemon(
        &mut self,
        index: usize,
        name: Option<&str>,
    ) -> TeamWorkspaceResult<bool> {
        let result = self
            .workspace
            .borrow_mut()
            .set_card_slot_pokemon(index, name);
        self.preview_revision = None;
        result
    }

    pub fn set_card_slot_level(&mut self, index: usize, level: &str) -> TeamWorkspaceResult<bool> {
        let result = self
            .workspace
            .borrow_mut()
            .set_card_slot_level(index, level);
        self.preview_revision = None;
        result
    }

    pub fn set_card_slot_rarity(
        &mut self,
        index: usize,
        rarity: &str,
    ) -> TeamWorkspaceResult<bool> {
        let result = self
            .workspace
            .borrow_mut()
            .set_card_slot_rarity(index, rarity);
        self.preview_revision = None;
        result
    }

    pub fn set_card_slot_mega(&mut self, index: usize, mega: bool) -> TeamWorkspaceResult<bool> {
        let result = self.workspace.borrow_mut().set_card_slot_mega(index, mega);
        self.preview_revision = None;
        result
    }

    pub fn clear_card_slot(&mut self, index: usize) -> TeamWorkspaceResult<bool> {
        let result = self.workspace.borrow_mut().clear_card_slot(index);
        self.preview_revision = None;
        result
    }

    pub fn is_dirty(&self) -> bool {
        self.workspace.borrow().is_dirty()
    }

    pub fn mark_clean(&self) {
        self.workspace.borrow_mut().mark_clean();
    }

    pub fn mark_saved(&self, id: &str) {
        self.workspace.borrow_mut().mark_saved(id);
    }

    pub fn request_back(&self) {
        self.workspace.borrow_mut().request_back();
    }

    pub fn take_back_request(&self) -> bool {
        self.workspace.borrow_mut().take_back_request()
    }

    pub fn take_show_card_request(&self) -> bool {
        self.workspace.borrow_mut().take_show_card_request()
    }

    pub fn take_open_sheet_request(&self) -> Option<String> {
        self.workspace.borrow_mut().take_open_sheet_request()
    }

    pub fn take_navigation_requests(&self) -> Vec<TeamNavigationRequest> {
        self.workspace.borrow_mut().take_navigation_requests()
    }

    pub fn build_input(&self) -> TeamCardInput {
        self.workspace.borrow().card_input()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn render_errors(&self) -> &[String] {
        &self.render_errors
    }

    pub fn preview_status(&self) -> &str {
        &self.preview_status
    }

    /// Render the selected live team or the current unsaved ad-hoc draft.
    pub fn render_png(&mut self) -> Result<RgbaImage, String> {
        let input = self.workspace.borrow().card_input();
        let report = TeamCardRenderer::render_detailed(&input)?;
        self.render_errors = report.errors;
        self.preview_status = format!(
            "{} Pokémon · 1708 × 960 PNG{}",
            input.occupied_slots(),
            if input.trainer_image_path.is_some() {
                ""
            } else {
                " · no trainer image"
            }
        );
        Ok(report.image)
    }

    pub fn png_bytes(&mut self) -> Result<Vec<u8>, String> {
        let image = self.render_png()?;
        TeamCardRenderer::encode_png(&image)
    }

    pub fn export_png(&mut self, path: impl AsRef<Path>) -> Result<(), String> {
        let image = self.render_png()?;
        TeamCardRenderer::save_png(&image, path)
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let mut cache = std::mem::take(&mut self.image_cache);
        self.ui_with_image_cache(ui, &mut cache);
        self.image_cache = cache;
    }

    pub fn ui_with_image_cache(&mut self, ui: &mut Ui, cache: &mut ImageTextureCache) {
        let (original, revision, species_names) = {
            let workspace = self.workspace.borrow();
            (
                workspace.card_record(),
                workspace.revision(),
                workspace
                    .data()
                    .pokemon()
                    .iter()
                    .map(|species| species.name.clone())
                    .collect::<Vec<_>>(),
            )
        };
        let mut draft = original.clone();
        let mut back = false;
        let mut load_selected = false;
        let mut new_ad_hoc = false;
        let mut choose_trainer = false;
        let mut export = false;

        ui.horizontal_wrapped(|ui| {
            if ui.button("← Back to teams").clicked() {
                back = true;
            }
            ui.label(RichText::new("Team Card").heading().strong());
            if ui
                .add_enabled(
                    self.workspace.borrow().selected_team().is_some(),
                    egui::Button::new("Use selected team"),
                )
                .clicked()
            {
                load_selected = true;
            }
            if ui.button("New ad-hoc card").clicked() {
                new_ad_hoc = true;
            }
        });
        ui.label(
            RichText::new(match self.card_mode() {
                TeamCardMode::Selected => "Live selected team · editing detaches an unsaved copy",
                TeamCardMode::AdHoc => "Ad-hoc draft · nothing here is saved",
            })
            .small()
            .weak(),
        );
        ui.label(
            "Compose any team (trainers, NPCs, rivals…) with sprites, types, levels, rarity markers, and a trainer image.",
        );
        ui.add_space(SPACING_SM);

        card(ui, |ui| {
            ui.label(RichText::new("Team").size(17.0).strong());
            ui.horizontal_wrapped(|ui| {
                ui.label("Team name");
                ui.add(
                    TextEdit::singleline(&mut draft.name)
                        .hint_text(DEFAULT_TEAM_NAME)
                        .desired_width(240.0),
                );
                ui.label("Theme type");
                let mut theme = draft.selected_type.clone();
                egui::ComboBox::from_id_salt("free-card-theme")
                    .selected_text(&theme)
                    .show_ui(ui, |ui| {
                        for candidate in THEME_TYPES {
                            if ui.selectable_label(theme == candidate, candidate).clicked() {
                                theme = candidate.to_owned();
                                draft.selected_type = theme.clone();
                            }
                        }
                    });
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Trainer image");
                if ui.button("Choose…").clicked() {
                    choose_trainer = true;
                }
                if ui.button("Remove").clicked() {
                    draft.trainer_image_path = None;
                }
                ui.label(draft.trainer_image_path.as_deref().unwrap_or("No image"));
            });
        });
        ui.add_space(SPACING_SM);

        egui::Grid::new("free-card-slots")
            .num_columns(2)
            .spacing(egui::vec2(12.0, 12.0))
            .show(ui, |ui| {
                for index in 0..6 {
                    self.show_free_slot(ui, cache, &mut draft, index, &species_names);
                    if index % 2 == 1 {
                        ui.end_row();
                    }
                }
            });

        if choose_trainer {
            let options = FileDialogOptions::new()
                .with_title("Choose a trainer image")
                .with_filter(FileFilter::images());
            if let Some(path) = FileDialogs.open_file(&options) {
                draft.trainer_image_path = Some(path.to_string_lossy().into_owned());
            }
        }

        if load_selected {
            self.workspace.borrow_mut().load_selected_team();
        } else if new_ad_hoc {
            self.workspace.borrow_mut().new_ad_hoc_card();
        } else if draft != original {
            // This is the only card-editor commit path. It deliberately uses
            // set_card_team, never team_mut or a saved-team dirty marker.
            self.workspace.borrow_mut().set_card_team(draft);
        }
        if back {
            self.workspace.borrow_mut().request_back();
        }

        let current_revision = self.workspace.borrow().revision();
        self.show_preview(ui, current_revision, &mut export);
        if export {
            let name = self.workspace.borrow().card_team().name.clone();
            let normalized = pokemon_rpg_studio_core::data::ImageResolver::normalize_base_name(
                if name.trim().is_empty() {
                    DEFAULT_TEAM_NAME
                } else {
                    &name
                },
            );
            let options = FileDialogOptions::new()
                .with_title("Export team card")
                .with_file_name(format!(
                    "{}.png",
                    if normalized.is_empty() {
                        "pokemon_team_card"
                    } else {
                        &normalized
                    }
                ))
                .with_filter(FileFilter::new("PNG", ["png"]));
            if let Some(path) = FileDialogs.save_file(&options) {
                match self.export_png(&path) {
                    Ok(()) => {
                        self.notice = Some(format!("Team card exported to {}.", path.display()));
                        self.error = None;
                    }
                    Err(error) => self.error = Some(error),
                }
            }
        }
        if self.preview_revision.is_none() && revision == current_revision {
            self.preview_revision = Some(current_revision);
        }
        self.show_messages(ui);
    }

    fn show_free_slot(
        &mut self,
        ui: &mut Ui,
        cache: &mut ImageTextureCache,
        draft: &mut TeamRecord,
        index: usize,
        species_names: &[String],
    ) {
        let mut slot = draft
            .slots
            .get(index)
            .cloned()
            .flatten()
            .unwrap_or_default();
        let mut occupied = draft.slots.get(index).is_some_and(Option::is_some);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Slot {}", index + 1)).strong());
                let path = self
                    .workspace
                    .borrow()
                    .resolve_sprite(&slot.pokemon_name, slot.is_mega);
                show_sprite_fallback(ui, cache, path.as_deref(), &slot.pokemon_name, 56.0);
                ui.vertical(|ui| {
                    let response = ui.add(
                        TextEdit::singleline(&mut slot.pokemon_name)
                            .hint_text("Select a Pokémon…")
                            .desired_width(180.0),
                    );
                    if response.changed() {
                        occupied = !slot.pokemon_name.trim().is_empty();
                        slot.card_id = None;
                        if occupied {
                            slot.pokemon_name = self.canonical_species_name(&slot.pokemon_name);
                        }
                    }
                    let mut chosen = None;
                    egui::ComboBox::from_id_salt(("free-card-species", index))
                        .selected_text(if slot.pokemon_name.is_empty() {
                            "Species…"
                        } else {
                            &slot.pokemon_name
                        })
                        .show_ui(ui, |ui| {
                            let filter = slot.pokemon_name.to_lowercase();
                            for name in species_names
                                .iter()
                                .filter(|name| {
                                    filter.is_empty() || name.to_lowercase().contains(&filter)
                                })
                                .take(200)
                            {
                                if ui
                                    .selectable_label(slot.pokemon_name == *name, name)
                                    .clicked()
                                {
                                    chosen = Some(name.clone());
                                }
                            }
                        });
                    if let Some(name) = chosen {
                        slot.pokemon_name = name;
                        slot.card_id = None;
                        occupied = true;
                    }
                    if occupied
                        && self
                            .workspace
                            .borrow()
                            .data()
                            .find_pokemon(&slot.pokemon_name)
                            .is_none()
                    {
                        ui.colored_label(
                            context_palette(ui.ctx()).warning,
                            "Species not found; labeled fallback artwork will be used.",
                        );
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Level");
                        let level_response = ui.add(
                            TextEdit::singleline(&mut slot.level)
                                .hint_text("0-150")
                                .desired_width(64.0),
                        );
                        if level_response.changed() {
                            slot.level = normalize_level_input(&slot.level);
                        }
                        ui.label("Rarity");
                        let mut rarity = normalize_rarity(&slot.rarity);
                        egui::ComboBox::from_id_salt(("free-card-rarity", index))
                            .selected_text(&rarity)
                            .show_ui(ui, |ui| {
                                for candidate in RARITY_OPTIONS {
                                    if ui
                                        .selectable_label(rarity == candidate, candidate)
                                        .clicked()
                                    {
                                        rarity = candidate.to_owned();
                                        slot.rarity = rarity.clone();
                                    }
                                }
                            });
                        ui.add_enabled(occupied, egui::Checkbox::new(&mut slot.is_mega, "Mega"));
                        if ui.button("Clear").clicked() {
                            occupied = false;
                            slot = TeamSlot::default();
                        }
                    });
                    if occupied {
                        let types = self
                            .workspace
                            .borrow()
                            .data()
                            .find_pokemon(&slot.pokemon_name)
                            .map(|species| species.pokemon_types.clone())
                            .unwrap_or_default();
                        if !types.is_empty() {
                            ui.label(RichText::new(types.join(" / ")).small().weak());
                        }
                    }
                });
            });
        });
        if occupied && !slot.pokemon_name.trim().is_empty() {
            slot.rarity = normalize_rarity(&slot.rarity);
            draft.slots[index] = Some(slot);
        } else {
            draft.slots[index] = None;
        }
    }

    fn canonical_species_name(&self, name: &str) -> String {
        self.workspace
            .borrow()
            .data()
            .find_pokemon(name)
            .map(|species| species.name.clone())
            .unwrap_or_else(|| name.trim().to_owned())
    }

    fn show_preview(&mut self, ui: &mut Ui, revision: u64, export: &mut bool) {
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Preview").size(17.0).strong());
                if ui.button("Export PNG…").clicked() {
                    *export = true;
                }
            });
            if self.preview_revision != Some(revision) || self.preview.is_none() {
                match self.render_png() {
                    Ok(image) => {
                        self.preview = Some(texture_from_image(ui, "team-card-preview", &image));
                        self.preview_revision = Some(revision);
                    }
                    Err(error) => {
                        self.error = Some(error);
                        self.preview = None;
                        self.preview_revision = Some(revision);
                    }
                }
            }
            ui.label(RichText::new(self.preview_status.clone()).small().weak());
            for error in self.render_errors.clone() {
                ui.colored_label(context_palette(ui.ctx()).error, error);
            }
            if let Some(texture) = &self.preview {
                let available_width = ui.available_width();
                let width = if available_width.is_nan() {
                    160.0
                } else {
                    available_width.clamp(160.0, 854.0)
                };
                let height = width * 960.0 / 1708.0;
                ui.add(
                    egui::Image::from_texture(texture)
                        .fit_to_exact_size(egui::vec2(width, height))
                        .alt_text("Free team card PNG preview"),
                );
            }
        });
    }

    fn show_messages(&mut self, ui: &mut Ui) {
        if let Some(error) = self.error.clone() {
            ui.colored_label(context_palette(ui.ctx()).error, error);
        }
        if let Some(notice) = self.notice.clone() {
            ui.colored_label(context_palette(ui.ctx()).success, notice);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::teams::{TeamWorkspace, TeamsPage};
    use pokemon_rpg_studio_core::data::ImageResolver;
    use pokemon_rpg_studio_core::models::PokemonSpecies;
    use std::rc::Rc;

    fn input_with_missing_artwork() -> TeamCardInput {
        let mut slots = empty_card_slots();
        slots[0] = Some(TeamCardSlot::new(
            "Pikachu",
            "Pikachu",
            vec!["Electric".to_owned()],
            None,
            "12.5",
            "shiny",
            true,
        ));
        slots[1] = Some(TeamCardSlot::new(
            "MissingNo",
            "MissingNo",
            vec![],
            Some(PathBuf::from("/definitely/not/a/sprite.png")),
            "1",
            "platine",
            false,
        ));
        TeamCardInput::new("Synthetic team", "Electric", None, slots)
    }

    fn synthetic_data() -> GameData {
        let mut data = GameData::default();
        data.pokemon = vec![PokemonSpecies {
            name: "Pikachu".to_owned(),
            pokemon_types: vec!["Electric".to_owned()],
            ..PokemonSpecies::default()
        }];
        data.rebuild_indexes();
        data
    }

    #[test]
    fn png_has_exact_dimensions_decodes_and_reports_fallbacks() {
        let report = TeamCardRenderer::render_detailed(&input_with_missing_artwork())
            .expect("fallback artwork should still render");
        assert_eq!((report.image.width(), report.image.height()), (1708, 960));
        assert_eq!(report.errors.len(), 2);
        assert!(report.errors.iter().any(|error| error.contains("Pikachu")));

        let bytes = png_bytes(&input_with_missing_artwork()).expect("PNG encoding");
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        let decoded = image::load_from_memory(&bytes).expect("PNG decoding");
        assert_eq!(
            (decoded.width(), decoded.height()),
            (EXPORT_WIDTH, EXPORT_HEIGHT)
        );
    }

    #[test]
    fn export_png_writes_real_artwork_and_decodes_from_disk() {
        let directory = tempfile::tempdir().expect("tempdir");
        let sprite = directory.path().join("pikachu.png");
        let trainer = directory.path().join("trainer.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([240, 200, 40, 255]))
            .save(&sprite)
            .expect("sprite");
        image::RgbaImage::from_pixel(4, 6, image::Rgba([40, 80, 160, 255]))
            .save(&trainer)
            .expect("trainer");
        let mut slots = empty_card_slots();
        slots[0] = Some(TeamCardSlot::new(
            "Pikachu",
            "Pikachu",
            vec!["Electric".to_owned()],
            Some(sprite),
            "10",
            "normal",
            false,
        ));
        let input = TeamCardInput::new("Artwork", "Water", Some(trainer), slots);
        let report = TeamCardRenderer::render_detailed(&input).expect("render artwork");
        assert!(report.errors.is_empty(), "{:?}", report.errors);

        let destination = directory.path().join("card.png");
        export_png(&input, &destination).expect("export PNG");
        let decoded = image::open(&destination).expect("decode exported PNG");
        assert_eq!((decoded.width(), decoded.height()), (1708, 960));
    }

    #[test]
    fn page_render_methods_support_selected_and_ad_hoc_teams() {
        let shared = TeamWorkspace::new_shared();
        {
            let mut workspace = shared.borrow_mut();
            workspace.set_teams(vec![TeamRecord {
                id: "team-a".to_owned(),
                name: "Saved team".to_owned(),
                ..TeamRecord::default()
            }]);
            workspace.set_data(synthetic_data());
            workspace.set_image_resolver(ImageResolver::new("/no/sprites/here"));
        }
        let mut page = TeamCardPage::with_workspace(Rc::clone(&shared));
        assert!(page.load_selected_team());
        let selected = page.render_png().expect("selected card render");
        assert_eq!((selected.width(), selected.height()), (1708, 960));

        page.set_card_name("Unsaved rival");
        page.set_card_slot_pokemon(0, Some("Pikachu")).unwrap();
        page.set_card_slot_level(0, "12.5").unwrap();
        page.set_card_slot_rarity(0, "shiny").unwrap();
        page.set_card_slot_mega(0, true).unwrap();
        assert_eq!(page.card_mode(), TeamCardMode::AdHoc);
        assert!(!page.is_dirty());
        let bytes = page.png_bytes().expect("ad-hoc PNG bytes");
        assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 1708);
        assert_eq!(shared.borrow().selected_team().unwrap().name, "Saved team");
    }

    #[test]
    fn manager_and_card_ui_smoke_test_with_fallback_artwork() {
        let shared = TeamWorkspace::new_shared();
        {
            let mut workspace = shared.borrow_mut();
            workspace.set_teams(vec![TeamRecord {
                id: "team-a".to_owned(),
                name: "UI team".to_owned(),
                ..TeamRecord::default()
            }]);
            workspace.set_data(synthetic_data());
        }
        let mut manager = TeamsPage::with_workspace(Rc::clone(&shared));
        let mut card = TeamCardPage::with_workspace(shared);
        egui::__run_test_ui(|ui| {
            manager.ui(ui);
            card.ui(ui);
        });
    }
}
