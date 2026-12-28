//! Read-only integration with the active Omarchy desktop theme.
//!
//! Omarchy stages the current theme under `~/.local/state/omarchy/current`.
//! Polling that small colors file handles atomic theme-directory replacement
//! without a platform-specific file watcher or spawning Omarchy commands.

use crate::theme::{CustomTheme, Palette, mix, palette};
use egui::{Color32, Theme};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How often an active Omarchy sync checks for a theme change.
pub const POLL_INTERVAL: Duration = Duration::from_secs(1);

const COLOR_KEYS: [&str; 13] = [
    "accent",
    "background",
    "dark_background",
    "darker_background",
    "lighter_background",
    "foreground",
    "selection",
    "muted",
    "green",
    "yellow",
    "red",
    "blue",
    "cyan",
];

/// A successfully parsed snapshot of Omarchy's active theme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OmarchyTheme {
    name: String,
    custom: CustomTheme,
}

impl OmarchyTheme {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn custom(&self) -> CustomTheme {
        self.custom
    }
}

/// Disk-backed Omarchy theme monitor. Constructing it never writes to Omarchy.
#[derive(Debug)]
pub struct OmarchyMonitor {
    current_dir: PathBuf,
    current: Option<OmarchyTheme>,
    last_error: Option<String>,
    last_poll: Option<Instant>,
}

impl OmarchyMonitor {
    /// Detect an active Omarchy Hyprland session. Other desktops return `None`.
    pub fn detect() -> Option<Self> {
        let home = dirs::home_dir()?;
        let omarchy_path = std::env::var_os("OMARCHY_PATH");
        let desktop = std::env::var_os("XDG_CURRENT_DESKTOP");
        Self::detect_with(&home, omarchy_path.as_deref(), desktop.as_deref())
    }

    fn detect_with(
        home: &Path,
        omarchy_path: Option<&OsStr>,
        desktop: Option<&OsStr>,
    ) -> Option<Self> {
        let has_omarchy = omarchy_path.is_some_and(|value| !value.is_empty());
        let has_hyprland = desktop.is_some_and(|value| {
            value
                .to_string_lossy()
                .split(':')
                .any(|part| part.eq_ignore_ascii_case("hyprland"))
        });
        if !has_omarchy || !has_hyprland {
            return None;
        }

        Some(Self::from_current_dir(
            home.join(".local/state/omarchy/current"),
        ))
    }

    /// Construct a monitor for an explicit Omarchy `current` directory.
    /// This keeps tests and portable hosts independent of the real user session.
    pub fn from_current_dir(current_dir: impl Into<PathBuf>) -> Self {
        let mut monitor = Self {
            current_dir: current_dir.into(),
            current: None,
            last_error: None,
            last_poll: None,
        };
        monitor.reload();
        monitor
    }

    pub fn is_available(&self) -> bool {
        self.current.is_some()
    }

    pub fn current(&self) -> Option<&OmarchyTheme> {
        self.current.as_ref()
    }

    pub fn theme_name(&self) -> Option<&str> {
        self.current().map(OmarchyTheme::name)
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Reload immediately, returning whether the usable theme snapshot changed.
    /// A partial theme switch or malformed replacement keeps the last readable
    /// palette instead of flickering to the fallback for one polling interval.
    pub fn reload(&mut self) -> bool {
        let previous = self.current.clone();
        match Self::load(&self.current_dir) {
            Ok(theme) => {
                self.current = Some(theme);
                self.last_error = None;
            }
            Err(error) => {
                self.last_error = Some(error);
            }
        }
        self.current != previous
    }

    /// Poll at most once per interval. Reading the file contents, rather than
    /// relying only on mtime, also catches atomic replacement and equal mtimes.
    pub fn poll(&mut self, now: Instant) -> bool {
        if self
            .last_poll
            .is_some_and(|last| now.saturating_duration_since(last) < POLL_INTERVAL)
        {
            return false;
        }
        self.last_poll = Some(now);
        self.reload()
    }

    fn load(current_dir: &Path) -> Result<OmarchyTheme, String> {
        let colors_path = current_dir.join("theme/colors.toml");
        let input = fs::read_to_string(&colors_path)
            .map_err(|error| format!("Could not read {}: {error}", colors_path.display()))?;
        let name = fs::read_to_string(current_dir.join("theme.name"))
            .ok()
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Omarchy".to_owned());
        parse_theme(name, &input)
    }
}

fn parse_theme(name: String, input: &str) -> Result<OmarchyTheme, String> {
    let values = parse_values(input)?;
    let theme = match values.get("mode").map(String::as_str) {
        None | Some("dark") => Theme::Dark,
        Some("light") => Theme::Light,
        Some(mode) => return Err(format!("Unsupported Omarchy theme mode: {mode}")),
    };

    let mut colors = BTreeMap::new();
    for key in COLOR_KEYS {
        if let Some(value) = values.get(key) {
            let color = parse_hex(value).map_err(|error| format!("Invalid {key}: {error}"))?;
            colors.insert(key, color);
        }
    }

    let required = |key: &str| {
        colors
            .get(key)
            .copied()
            .ok_or_else(|| format!("Missing required Omarchy color: {key}"))
    };
    let background = required("background")?;
    let foreground = required("foreground")?;
    let accent = required("accent")?;
    let base = palette(theme);
    let color = |key: &str| colors.get(key).copied();
    let selection = color("selection").unwrap_or_else(|| accent.linear_multiply(0.35));

    let custom_palette = Palette {
        background,
        surface: color("lighter_background").unwrap_or(base.surface),
        surface_alt: selection,
        input: color("dark_background")
            .or_else(|| color("darker_background"))
            .unwrap_or(base.input),
        border: color("muted").unwrap_or(base.border),
        text: foreground,
        // Some light Omarchy themes use a very light `dark_foreground`, so a
        // foreground/background mix is more reliably readable than that key.
        muted: mix(foreground, background, 0.45),
        accent,
        accent_hover: mix(accent, foreground, 0.18),
        selection,
        success: color("green").unwrap_or(base.success),
        warning: color("yellow").unwrap_or(base.warning),
        error: color("red").unwrap_or(base.error),
        info: color("blue").or_else(|| color("cyan")).unwrap_or(base.info),
    };

    Ok(OmarchyTheme {
        name,
        custom: CustomTheme {
            theme,
            palette: custom_palette,
        },
    })
}

/// Parse the flat key/value subset used by Omarchy colors.toml. Both quoted and
/// bare colors are accepted, as are trailing comments and literal strings.
fn parse_values(input: &str) -> Result<BTreeMap<String, String>, String> {
    let mut values = BTreeMap::new();
    for (index, raw_line) in input.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, raw_value) = line.split_once('=').ok_or_else(|| {
            format!(
                "Invalid colors.toml line {}: expected key = value",
                index + 1
            )
        })?;
        let key = key.trim();
        if key.is_empty()
            || !key
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '_')
        {
            return Err(format!("Invalid colors.toml key on line {}", index + 1));
        }
        let value = parse_value(raw_value.trim())
            .map_err(|error| format!("Invalid value on line {}: {error}", index + 1))?;
        values.insert(key.to_owned(), value);
    }
    Ok(values)
}

fn parse_value(raw: &str) -> Result<String, String> {
    if raw.is_empty() {
        return Err("missing value".to_owned());
    }

    if raw.starts_with('"') {
        let bytes = raw.as_bytes();
        let mut escaped = false;
        for index in 1..bytes.len() {
            if escaped {
                escaped = false;
                continue;
            }
            match bytes[index] {
                b'\\' => escaped = true,
                b'"' => {
                    let trailing = raw[index + 1..].trim();
                    if !trailing.is_empty() && !trailing.starts_with('#') {
                        return Err("unexpected text after quoted value".to_owned());
                    }
                    return serde_json::from_str(&raw[..=index])
                        .map_err(|error| format!("invalid quoted string: {error}"));
                }
                _ => {}
            }
        }
        return Err("unterminated quoted string".to_owned());
    }

    if let Some(rest) = raw.strip_prefix('\'') {
        let end = rest
            .find('\'')
            .ok_or_else(|| "unterminated literal string".to_owned())?;
        let trailing = rest[end + 1..].trim();
        if !trailing.is_empty() && !trailing.starts_with('#') {
            return Err("unexpected text after literal string".to_owned());
        }
        return Ok(rest[..end].to_owned());
    }

    raw.split_whitespace()
        .next()
        .map(str::to_owned)
        .ok_or_else(|| "missing value".to_owned())
}

fn parse_hex(value: &str) -> Result<Color32, String> {
    let hex = value.trim().strip_prefix('#').unwrap_or(value.trim());
    let expanded;
    let digits = match hex.len() {
        3 | 4 => {
            expanded = hex
                .chars()
                .flat_map(|character| [character, character])
                .collect::<String>();
            &expanded
        }
        6 | 8 => hex,
        _ => {
            return Err(format!(
                "expected #RGB, #RGBA, #RRGGBB or #RRGGBBAA, got {value:?}"
            ));
        }
    };
    if !digits
        .chars()
        .all(|character| character.is_ascii_hexdigit())
    {
        return Err(format!("invalid hexadecimal color: {value:?}"));
    }

    let channel = |range: std::ops::Range<usize>| {
        u8::from_str_radix(&digits[range], 16).map_err(|error| error.to_string())
    };
    let red = channel(0..2)?;
    let green = channel(2..4)?;
    let blue = channel(4..6)?;
    let alpha = if digits.len() == 8 {
        channel(6..8)?
    } else {
        255
    };
    Ok(Color32::from_rgba_unmultiplied(red, green, blue, alpha))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: &str = r##"
        mode = "dark"
        accent = "#89b4fa"
        selection = "#45475a"
        muted = "#585b70"
        background = "#1e1e2e"
        dark_background = "#161622"
        darker_background = "#101019"
        lighter_background = "#313244"
        foreground = "#cdd6f4"
        green = "#a6e3a1"
        yellow = "#f9e2af"
        red = "#f38ba8"
        blue = "#89b4fa"
        cyan = "#94e2d5"
    "##;

    #[test]
    fn parses_dark_palette_and_derives_readable_secondary_colors() {
        let theme = parse_theme("catppuccin".to_owned(), DARK).unwrap();
        let custom = theme.custom();

        assert_eq!(theme.name(), "catppuccin");
        assert_eq!(custom.theme, Theme::Dark);
        assert_eq!(
            custom.palette.background,
            Color32::from_rgb(0x1e, 0x1e, 0x2e)
        );
        assert_eq!(custom.palette.surface, Color32::from_rgb(0x31, 0x32, 0x44));
        assert_eq!(custom.palette.input, Color32::from_rgb(0x16, 0x16, 0x22));
        assert_eq!(custom.palette.text, Color32::from_rgb(0xcd, 0xd6, 0xf4));
        assert_eq!(custom.palette.accent, Color32::from_rgb(0x89, 0xb4, 0xfa));
        assert_eq!(
            custom.palette.selection,
            Color32::from_rgb(0x45, 0x47, 0x5a)
        );
        assert_eq!(custom.palette.success, Color32::from_rgb(0xa6, 0xe3, 0xa1));
        assert_ne!(custom.palette.muted, custom.palette.text);
        assert_ne!(custom.palette.accent_hover, custom.palette.accent);
    }

    #[test]
    fn accepts_light_mode_bare_colors_literal_strings_and_trailing_comments() {
        let theme = parse_theme(
            "latte".to_owned(),
            r##"
                mode = 'light' # literal mode
                accent = #1e66f5 # bare color
                background = "#eff1f5" # quoted color
                foreground = '#4c4f69'
                selection = #ccd0da
                blue = "#1e66f5"
                icon_mark = "#8839ef" # unknown keys are ignored
            "##,
        )
        .unwrap();
        let custom = theme.custom();

        assert_eq!(custom.theme, Theme::Light);
        assert_eq!(
            custom.palette.background,
            Color32::from_rgb(0xef, 0xf1, 0xf5)
        );
        assert_eq!(custom.palette.accent, Color32::from_rgb(0x1e, 0x66, 0xf5));
        assert_eq!(
            custom.palette.selection,
            Color32::from_rgb(0xcc, 0xd0, 0xda)
        );
        assert_eq!(custom.palette.info, Color32::from_rgb(0x1e, 0x66, 0xf5));
        assert_eq!(custom.palette.success, palette(Theme::Light).success);
    }

    #[test]
    fn supports_short_and_alpha_hex_colors() {
        assert_eq!(
            parse_hex("#abc").unwrap(),
            Color32::from_rgb(0xaa, 0xbb, 0xcc)
        );
        assert_eq!(
            parse_hex("#11223344").unwrap(),
            Color32::from_rgba_unmultiplied(0x11, 0x22, 0x33, 0x44)
        );
        assert!(parse_hex("#12").is_err());
        assert!(parse_hex("not-a-color").is_err());
    }

    #[test]
    fn rejects_missing_required_or_invalid_known_colors() {
        assert!(parse_theme("broken".to_owned(), "mode = \"dark\"\naccent = \"#ffffff\"").is_err());
        assert!(
            parse_theme(
                "broken".to_owned(),
                "accent = \"#ffffff\"\nbackground = \"#000000\"\nforeground = \"#ffffff\"\ngreen = \"invalid\"",
            )
            .is_err()
        );
        assert!(parse_values("this is not a assignment").is_err());
    }

    #[test]
    fn detection_requires_both_omarchy_and_an_active_hyprland_session() {
        let temp = tempfile::tempdir().unwrap();
        let current = temp.path().join(".local/state/omarchy/current");
        fs::create_dir_all(current.join("theme")).unwrap();
        fs::write(current.join("theme/colors.toml"), DARK).unwrap();
        fs::write(current.join("theme.name"), "catppuccin\n").unwrap();

        assert!(
            OmarchyMonitor::detect_with(temp.path(), None, Some(OsStr::new("Hyprland"))).is_none()
        );
        assert!(
            OmarchyMonitor::detect_with(
                temp.path(),
                Some(OsStr::new("/usr/share/omarchy")),
                Some(OsStr::new("GNOME")),
            )
            .is_none()
        );
        let monitor = OmarchyMonitor::detect_with(
            temp.path(),
            Some(OsStr::new("/usr/share/omarchy")),
            Some(OsStr::new("Hyprland")),
        )
        .unwrap();
        assert!(monitor.is_available());
        assert_eq!(monitor.theme_name(), Some("catppuccin"));
    }

    #[test]
    fn malformed_replacement_keeps_the_last_readable_palette() {
        let temp = tempfile::tempdir().unwrap();
        let current = temp.path();
        fs::create_dir_all(current.join("theme")).unwrap();
        fs::write(current.join("theme/colors.toml"), DARK).unwrap();
        fs::write(current.join("theme.name"), "catppuccin\n").unwrap();
        let mut monitor = OmarchyMonitor::from_current_dir(current);

        fs::write(current.join("theme/colors.toml"), "not a valid palette").unwrap();
        assert!(!monitor.reload());
        assert!(monitor.is_available());
        assert_eq!(monitor.theme_name(), Some("catppuccin"));
        assert!(monitor.last_error().is_some());

        fs::write(current.join("theme/colors.toml"), DARK).unwrap();
        assert!(!monitor.reload());
        assert_eq!(monitor.last_error(), None);
    }

    #[test]
    fn monitor_reloads_replaced_theme_files_and_throttles_polls() {
        let temp = tempfile::tempdir().unwrap();
        let current = temp.path();
        fs::create_dir_all(current.join("theme")).unwrap();
        fs::write(current.join("theme/colors.toml"), DARK).unwrap();
        fs::write(current.join("theme.name"), "catppuccin\n").unwrap();
        let mut monitor = OmarchyMonitor::from_current_dir(current);
        let start = Instant::now();

        assert!(!monitor.poll(start));
        fs::write(
            current.join("theme/colors.toml"),
            r##"
                mode = "light"
                accent = "#1e66f5"
                background = "#eff1f5"
                foreground = "#4c4f69"
            "##,
        )
        .unwrap();
        fs::write(current.join("theme.name"), "catppuccin-latte\n").unwrap();

        assert!(!monitor.poll(start + Duration::from_millis(500)));
        assert_eq!(monitor.theme_name(), Some("catppuccin"));
        assert!(monitor.poll(start + POLL_INTERVAL));
        assert_eq!(monitor.theme_name(), Some("catppuccin-latte"));
        assert_eq!(monitor.current().unwrap().custom().theme, Theme::Light);
        assert_eq!(monitor.last_error(), None);
    }
}
