//! Application-wide visual theme, spacing, text styles, and RPG badge colors.

use egui::{
    Color32, Context, CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle, Theme,
    ThemePreference, Ui, Visuals,
};

/// Small spacing unit used by cards and dense rows.
pub const SPACING_XS: f32 = 4.0;
/// Default spacing between related controls.
pub const SPACING_SM: f32 = 8.0;
/// Default section spacing.
pub const SPACING_MD: f32 = 16.0;
/// Large page spacing.
pub const SPACING_LG: f32 = 24.0;
/// Default card corner radius.
pub const CARD_CORNER_RADIUS: u8 = 8;
/// Default badge corner radius.
pub const BADGE_CORNER_RADIUS: u8 = 10;

/// User-facing theme preference. `System` delegates to egui's OS theme detection;
/// `Omarchy` is resolved by the app only when an active Omarchy palette exists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
    #[default]
    System,
    Omarchy,
}

impl ThemeMode {
    pub const ALL: [Self; 4] = [Self::Dark, Self::Light, Self::System, Self::Omarchy];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::System => "System",
            Self::Omarchy => "Omarchy",
        }
    }

    /// Resolve this preference to a concrete egui theme for color lookup.
    /// Omarchy without a detected palette safely uses the system fallback.
    pub fn resolve(self, ctx: &Context) -> Theme {
        match self {
            Self::Dark => Theme::Dark,
            Self::Light => Theme::Light,
            Self::System | Self::Omarchy => ctx.system_theme().unwrap_or(Theme::Dark),
        }
    }

    /// Apply this preference and the Studio style to an egui context.
    pub fn apply(self, ctx: &Context) {
        apply_theme(ctx, self);
    }
}

impl From<ThemeMode> for ThemePreference {
    fn from(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::Dark,
            ThemeMode::Light => Self::Light,
            ThemeMode::System | ThemeMode::Omarchy => Self::System,
        }
    }
}

/// Colors shared by the shell and feature pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub background: Color32,
    pub surface: Color32,
    pub surface_alt: Color32,
    pub input: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub selection: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub error: Color32,
    pub info: Color32,
}

/// A desktop-supplied concrete theme and its complete Studio palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CustomTheme {
    pub theme: Theme,
    pub palette: Palette,
}

/// The exact style applied to a context. Comparing this snapshot catches OS
/// dark/light changes and live desktop palette changes, not just mode changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedTheme {
    pub mode: ThemeMode,
    pub preference: ThemePreference,
    pub theme: Theme,
    pub palette: Palette,
}

/// Return the Studio palette for a concrete dark or light theme.
pub fn palette(theme: Theme) -> Palette {
    match theme {
        Theme::Dark => Palette {
            background: Color32::from_rgb(0x17, 0x19, 0x1f),
            surface: Color32::from_rgb(0x22, 0x26, 0x30),
            surface_alt: Color32::from_rgb(0x2b, 0x30, 0x3d),
            input: Color32::from_rgb(0x11, 0x13, 0x1a),
            border: Color32::from_rgb(0x3b, 0x42, 0x52),
            text: Color32::from_rgb(0xe6, 0xe9, 0xf0),
            muted: Color32::from_rgb(0xa0, 0xa8, 0xba),
            accent: Color32::from_rgb(0x7a, 0xa2, 0xf7),
            accent_hover: Color32::from_rgb(0x9b, 0xb8, 0xff),
            selection: Color32::from_rgb(0x7a, 0xa2, 0xf7).linear_multiply(0.35),
            success: Color32::from_rgb(0x7a, 0xc7, 0x4c),
            warning: Color32::from_rgb(0xf7, 0xd0, 0x2c),
            error: Color32::from_rgb(0xf9, 0x55, 0x87),
            info: Color32::from_rgb(0x63, 0x90, 0xf0),
        },
        Theme::Light => Palette {
            background: Color32::from_rgb(0xf4, 0xf6, 0xfb),
            surface: Color32::from_rgb(0xff, 0xff, 0xff),
            surface_alt: Color32::from_rgb(0xe9, 0xed, 0xf5),
            input: Color32::from_rgb(0xff, 0xff, 0xff),
            border: Color32::from_rgb(0xcb, 0xd2, 0xe0),
            text: Color32::from_rgb(0x20, 0x24, 0x31),
            muted: Color32::from_rgb(0x5d, 0x66, 0x78),
            accent: Color32::from_rgb(0x31, 0x5e, 0xfb),
            accent_hover: Color32::from_rgb(0x5b, 0x7d, 0xff),
            selection: Color32::from_rgb(0x31, 0x5e, 0xfb).linear_multiply(0.35),
            success: Color32::from_rgb(0x39, 0x84, 0x35),
            warning: Color32::from_rgb(0xa0, 0x72, 0x00),
            error: Color32::from_rgb(0xc4, 0x2b, 0x5a),
            info: Color32::from_rgb(0x35, 0x63, 0xc4),
        },
    }
}

fn palette_id() -> egui::Id {
    egui::Id::unique("pokemon_rpg_studio_context_palette")
}

/// Return the palette for the context's currently resolved theme.
pub fn context_palette(ctx: &Context) -> Palette {
    ctx.data(|data| data.get_temp(palette_id()))
        .unwrap_or_else(|| palette(ctx.theme()))
}

/// Height budget for an inner scroll region (list, table, details pane) on a
/// page hosted inside the shell's outer page `ScrollArea`.
///
/// Inside that outer scroll area `Ui::available_height` is unbounded, so inner
/// regions cannot fill the window on their own and would otherwise need a
/// fixed cap that wastes whatever space is free below them. This derives the
/// cap from the visible window height instead: `reserve` accounts for the
/// content stacked above the region (top bar, page heading, toolbars,
/// filters) plus a little breathing room below, and `min` keeps the region
/// usable on short windows. The outer page scroll still handles any overflow
/// when the estimate is off.
pub fn inner_scroll_max_height(ui: &Ui, reserve: f32, min: f32) -> f32 {
    let window_height = ui.ctx().input(|input| input.viewport_rect()).height();
    (window_height - reserve).clamp(min, 8_000.0)
}

/// Resolve a mode, optionally using a desktop-supplied Omarchy palette.
pub fn resolve_theme(mode: ThemeMode, ctx: &Context, custom: Option<CustomTheme>) -> ResolvedTheme {
    match mode {
        ThemeMode::Dark | ThemeMode::Light => {
            let theme = mode.resolve(ctx);
            ResolvedTheme {
                mode,
                preference: ThemePreference::from(mode),
                theme,
                palette: palette(theme),
            }
        }
        ThemeMode::System => {
            let theme = mode.resolve(ctx);
            ResolvedTheme {
                mode,
                preference: ThemePreference::System,
                theme,
                palette: palette(theme),
            }
        }
        ThemeMode::Omarchy => {
            if let Some(custom) = custom {
                ResolvedTheme {
                    mode,
                    preference: ThemePreference::from(custom.theme),
                    theme: custom.theme,
                    palette: custom.palette,
                }
            } else {
                let theme = mode.resolve(ctx);
                ResolvedTheme {
                    mode,
                    preference: ThemePreference::System,
                    theme,
                    palette: palette(theme),
                }
            }
        }
    }
}

/// Apply a mode without a desktop palette. The app uses `resolve_theme` and
/// `apply_resolved` directly when Omarchy sync is active.
pub fn apply_theme(ctx: &Context, mode: ThemeMode) {
    apply_resolved(ctx, resolve_theme(mode, ctx, None));
}

/// Apply an exact resolved palette and consistent Studio styling.
pub fn apply_resolved(ctx: &Context, resolved: ResolvedTheme) {
    ctx.set_theme(resolved.preference);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(SPACING_SM, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 6.0);
        style.spacing.window_margin = Margin::same(12);
        style.spacing.menu_margin = Margin::same(8);
        style.spacing.interact_size = egui::vec2(36.0, 32.0);
        style.spacing.indent = 16.0;

        style.text_styles.insert(
            TextStyle::Small,
            FontId::new(12.0, FontFamily::Proportional),
        );
        style
            .text_styles
            .insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
        style.text_styles.insert(
            TextStyle::Button,
            FontId::new(14.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Heading,
            FontId::new(24.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Monospace,
            FontId::new(13.0, FontFamily::Monospace),
        );
    });

    let dark_palette = if resolved.theme == Theme::Dark {
        resolved.palette
    } else {
        palette(Theme::Dark)
    };
    let light_palette = if resolved.theme == Theme::Light {
        resolved.palette
    } else {
        palette(Theme::Light)
    };
    ctx.set_visuals_of(Theme::Dark, visuals_for_palette(Theme::Dark, dark_palette));
    ctx.set_visuals_of(
        Theme::Light,
        visuals_for_palette(Theme::Light, light_palette),
    );
    ctx.data_mut(|data| data.insert_temp(palette_id(), resolved.palette));
}

/// Build the complete visuals for one concrete built-in theme.
pub fn visuals_for(theme: Theme) -> Visuals {
    visuals_for_palette(theme, palette(theme))
}

/// Build complete visuals from any desktop-supplied palette.
pub fn visuals_for_palette(theme: Theme, colors: Palette) -> Visuals {
    let mut visuals = theme.default_visuals();
    let radius = CornerRadius::same(CARD_CORNER_RADIUS);

    visuals.panel_fill = colors.background;
    visuals.window_fill = colors.surface;
    visuals.extreme_bg_color = colors.input;
    visuals.faint_bg_color = colors.surface_alt;
    visuals.window_stroke = Stroke::new(1.0, colors.border);
    visuals.window_corner_radius = radius;
    visuals.menu_corner_radius = radius;
    visuals.hyperlink_color = colors.accent;
    visuals.warn_fg_color = colors.warning;
    visuals.error_fg_color = colors.error;
    visuals.weak_text_color = Some(colors.muted);
    visuals.selection.bg_fill = colors.selection;
    visuals.selection.stroke = Stroke::new(1.0, colors.text);

    visuals.widgets.noninteractive.bg_fill = colors.surface;
    visuals.widgets.noninteractive.weak_bg_fill = colors.surface;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, colors.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, colors.text);
    visuals.widgets.noninteractive.corner_radius = radius;

    visuals.widgets.inactive.bg_fill = colors.surface_alt;
    visuals.widgets.inactive.weak_bg_fill = colors.surface_alt;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, colors.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, colors.text);
    visuals.widgets.inactive.corner_radius = radius;

    visuals.widgets.hovered.bg_fill = colors.accent_hover;
    visuals.widgets.hovered.weak_bg_fill = colors.accent_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, colors.accent_hover);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, colors.text);
    visuals.widgets.hovered.corner_radius = radius;

    visuals.widgets.active.bg_fill = colors.accent;
    visuals.widgets.active.weak_bg_fill = colors.accent;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, colors.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, colors.text);
    visuals.widgets.active.corner_radius = radius;

    visuals.widgets.open.bg_fill = colors.accent;
    visuals.widgets.open.weak_bg_fill = colors.accent;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, colors.accent);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, colors.text);
    visuals.widgets.open.corner_radius = radius;

    visuals
}

/// Mix two sRGB colors, with `amount = 0` returning `from` and `1` returning `to`.
pub(crate) fn mix(from: Color32, to: Color32, amount: f32) -> Color32 {
    let amount = amount.clamp(0.0, 1.0);
    let from = from.to_srgba_unmultiplied();
    let to = to.to_srgba_unmultiplied();
    let channel =
        |a: u8, b: u8| (f32::from(a) * (1.0 - amount) + f32::from(b) * amount).round() as u8;
    Color32::from_rgba_unmultiplied(
        channel(from[0], to[0]),
        channel(from[1], to[1]),
        channel(from[2], to[2]),
        channel(from[3], to[3]),
    )
}

/// RPG element types supported by the original application.
///
/// The first eighteen are the official types; Light, Data, and Sound are the
/// additional types used by this RPG's ruleset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RpgType {
    Normal,
    Fire,
    Water,
    Electric,
    Grass,
    Ice,
    Fighting,
    Poison,
    Ground,
    Flying,
    Psychic,
    Bug,
    Rock,
    Ghost,
    Dragon,
    Dark,
    Steel,
    Fairy,
    Light,
    Data,
    Sound,
}

impl RpgType {
    pub const ALL: [Self; 21] = [
        Self::Normal,
        Self::Fire,
        Self::Water,
        Self::Electric,
        Self::Grass,
        Self::Ice,
        Self::Fighting,
        Self::Poison,
        Self::Ground,
        Self::Flying,
        Self::Psychic,
        Self::Bug,
        Self::Rock,
        Self::Ghost,
        Self::Dragon,
        Self::Dark,
        Self::Steel,
        Self::Fairy,
        Self::Light,
        Self::Data,
        Self::Sound,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Fire => "Fire",
            Self::Water => "Water",
            Self::Electric => "Electric",
            Self::Grass => "Grass",
            Self::Ice => "Ice",
            Self::Fighting => "Fighting",
            Self::Poison => "Poison",
            Self::Ground => "Ground",
            Self::Flying => "Flying",
            Self::Psychic => "Psychic",
            Self::Bug => "Bug",
            Self::Rock => "Rock",
            Self::Ghost => "Ghost",
            Self::Dragon => "Dragon",
            Self::Dark => "Dark",
            Self::Steel => "Steel",
            Self::Fairy => "Fairy",
            Self::Light => "Light",
            Self::Data => "Data",
            Self::Sound => "Sound",
        }
    }

    /// Find a type by its display name, ignoring ASCII case and surrounding space.
    pub fn from_name(name: &str) -> Option<Self> {
        let name = name.trim();
        Self::ALL
            .iter()
            .copied()
            .find(|candidate| candidate.as_str().eq_ignore_ascii_case(name))
    }

    /// Badge background color, matching the C# reference palette.
    pub const fn color(self) -> Color32 {
        match self {
            Self::Normal => Color32::from_rgb(0xa8, 0xa7, 0x7a),
            Self::Fire => Color32::from_rgb(0xee, 0x81, 0x30),
            Self::Water => Color32::from_rgb(0x63, 0x90, 0xf0),
            Self::Electric => Color32::from_rgb(0xf7, 0xd0, 0x2c),
            Self::Grass => Color32::from_rgb(0x7a, 0xc7, 0x4c),
            Self::Ice => Color32::from_rgb(0x96, 0xd9, 0xd6),
            Self::Fighting => Color32::from_rgb(0xc2, 0x2e, 0x28),
            Self::Poison => Color32::from_rgb(0xa3, 0x3e, 0xa1),
            Self::Ground => Color32::from_rgb(0xe2, 0xbf, 0x65),
            Self::Flying => Color32::from_rgb(0xa9, 0x8f, 0xf3),
            Self::Psychic => Color32::from_rgb(0xf9, 0x55, 0x87),
            Self::Bug => Color32::from_rgb(0xa6, 0xb9, 0x1a),
            Self::Rock => Color32::from_rgb(0xb6, 0xa1, 0x36),
            Self::Ghost => Color32::from_rgb(0x73, 0x57, 0x97),
            Self::Dragon => Color32::from_rgb(0x6f, 0x35, 0xfc),
            Self::Dark => Color32::from_rgb(0x70, 0x57, 0x46),
            Self::Steel => Color32::from_rgb(0xb7, 0xb7, 0xce),
            Self::Fairy => Color32::from_rgb(0xd6, 0x85, 0xad),
            Self::Sound => Color32::from_rgb(0xb1, 0xb1, 0xb1),
            Self::Light => Color32::from_rgb(0xf5, 0xf7, 0xb0),
            Self::Data => Color32::from_rgb(0x2c, 0x2c, 0x2c),
        }
    }

    pub fn text_color(self) -> Color32 {
        text_on(self.color())
    }
}

/// Return a badge color for a type name. Unknown names use neutral gray so a
/// bad data file remains visible and editable instead of causing a panic.
pub fn type_color(name: &str) -> Color32 {
    RpgType::from_name(name).map_or_else(|| Color32::from_rgb(0x88, 0x88, 0x88), RpgType::color)
}

/// Return the Physical/Special/Status class color, or neutral gray for custom classes.
pub fn class_color(name: &str) -> Color32 {
    let name = name.trim();
    if name.eq_ignore_ascii_case("Physical") {
        Color32::from_rgb(0xc9, 0x48, 0x30)
    } else if name.eq_ignore_ascii_case("Special") {
        Color32::from_rgb(0x4c, 0x6e, 0xc4)
    } else if name.eq_ignore_ascii_case("Status") {
        Color32::from_rgb(0x7a, 0x7a, 0x7a)
    } else {
        Color32::from_rgb(0x88, 0x88, 0x88)
    }
}

/// Choose readable foreground text for a badge background.
pub fn text_on(background: Color32) -> Color32 {
    let [r, g, b, _] = background.to_srgba_unmultiplied();
    let luminance = (0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)) / 255.0;
    if luminance > 0.68 {
        Color32::from_rgb(0x1d, 0x1d, 0x1d)
    } else {
        Color32::WHITE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_rpg_types_have_names_and_colors() {
        assert_eq!(RpgType::ALL.len(), 21);
        for rpg_type in RpgType::ALL {
            assert!(!rpg_type.as_str().is_empty());
            assert_eq!(RpgType::from_name(rpg_type.as_str()), Some(rpg_type));
            assert_eq!(rpg_type.color().a(), 255);
        }
        assert_eq!(RpgType::from_name(" light "), Some(RpgType::Light));
        assert_eq!(RpgType::from_name("DATA"), Some(RpgType::Data));
        assert_eq!(RpgType::from_name("Sound"), Some(RpgType::Sound));
        assert_eq!(RpgType::from_name("Unknown"), None);
    }

    #[test]
    fn reference_custom_type_colors_are_preserved() {
        assert_eq!(type_color("Light"), Color32::from_rgb(0xf5, 0xf7, 0xb0));
        assert_eq!(type_color("Data"), Color32::from_rgb(0x2c, 0x2c, 0x2c));
        assert_eq!(type_color("Sound"), Color32::from_rgb(0xb1, 0xb1, 0xb1));
        assert_eq!(
            type_color("not-a-type"),
            Color32::from_rgb(0x88, 0x88, 0x88)
        );
        assert_eq!(class_color("physical"), Color32::from_rgb(0xc9, 0x48, 0x30));
        assert_eq!(class_color("Special"), Color32::from_rgb(0x4c, 0x6e, 0xc4));
        assert_eq!(class_color("Status"), Color32::from_rgb(0x7a, 0x7a, 0x7a));
    }

    #[test]
    fn badge_text_is_contrast_aware() {
        assert_eq!(
            text_on(RpgType::Light.color()),
            Color32::from_rgb(0x1d, 0x1d, 0x1d)
        );
        assert_eq!(text_on(RpgType::Data.color()), Color32::WHITE);
    }

    #[test]
    fn both_concrete_themes_have_distinct_palettes() {
        assert_ne!(
            palette(Theme::Dark).background,
            palette(Theme::Light).background
        );
        assert_eq!(ThemeMode::default(), ThemeMode::System);
    }

    #[test]
    fn omarchy_resolution_applies_the_custom_palette_and_has_a_system_fallback() {
        let context = Context::default();
        let mut custom_palette = palette(Theme::Light);
        custom_palette.background = Color32::from_rgb(0xef, 0xf1, 0xf5);
        custom_palette.accent = Color32::from_rgb(0x1e, 0x66, 0xf5);
        custom_palette.selection = Color32::from_rgb(0xcc, 0xd0, 0xda);
        let custom = CustomTheme {
            theme: Theme::Light,
            palette: custom_palette,
        };

        let resolved = resolve_theme(ThemeMode::Omarchy, &context, Some(custom));
        assert_eq!(resolved.preference, ThemePreference::Light);
        assert_eq!(resolved.theme, Theme::Light);
        assert_eq!(resolved.palette, custom_palette);
        apply_resolved(&context, resolved);
        assert_eq!(context_palette(&context), custom_palette);
        assert_eq!(
            context.style_of(Theme::Light).visuals.panel_fill,
            custom_palette.background
        );
        assert_eq!(
            context.style_of(Theme::Light).visuals.selection.bg_fill,
            custom_palette.selection
        );
        // egui derives RichText::strong() from the active widget foreground.
        // Keep it readable on panel backgrounds rather than deriving it from
        // the accent fill used by clicked buttons.
        assert_eq!(
            context.style_of(Theme::Light).visuals.strong_text_color(),
            custom_palette.text
        );

        let fallback = resolve_theme(ThemeMode::Omarchy, &context, None);
        assert_eq!(fallback.mode, ThemeMode::Omarchy);
        assert_eq!(fallback.preference, ThemePreference::System);
        assert_eq!(
            resolve_theme(ThemeMode::Dark, &context, Some(custom)).palette,
            palette(Theme::Dark)
        );
    }

    #[test]
    fn inner_scroll_max_height_tracks_the_window_and_respects_the_floor() {
        for (window_height, reserve, min, expected) in [
            (1_000.0, 280.0, 320.0, 720.0),
            (1_600.0, 280.0, 320.0, 1_320.0),
            (400.0, 280.0, 320.0, 320.0),
        ] {
            let context = Context::default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1_200.0, window_height),
                )),
                ..egui::RawInput::default()
            };
            let output = context.run_ui(input, |ui| {
                assert_eq!(
                    inner_scroll_max_height(ui, reserve, min),
                    expected,
                    "window {window_height}"
                );
            });
            output.drop_without_applying_deltas();
        }
    }
}
