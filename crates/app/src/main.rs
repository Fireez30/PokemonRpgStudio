#![forbid(unsafe_code)]

pub mod app;
pub mod navigation;
pub mod omarchy;
pub mod pages;
pub mod services;
pub mod theme;
pub mod widgets;

use std::process::ExitCode;

use app::{
    APP_ID, APP_TITLE, DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH, MIN_WINDOW_HEIGHT,
    MIN_WINDOW_WIDTH, StudioApp,
};
use eframe::egui;
use pokemon_rpg_studio_core::data::ImageResolver;
use services::{AppServices, AppServicesError};

pub const EXIT_SUCCESS: u8 = 0;
pub const EXIT_FAILURE: u8 = 1;
pub const EXIT_NO_SPRITES: u8 = 2;
pub const EXIT_MISSING_DATA: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CliCommand {
    Run,
    Version,
    Check,
    Help,
}

/// Fully rendered result of the packaging self-test.
///
/// Keeping output beside the exit code makes all startup branches testable
/// without spawning a process or scattering `process::exit` calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckOutcome {
    pub exit_code: u8,
    pub stdout: String,
    pub stderr: String,
}

impl CheckOutcome {
    fn success(stdout: String, exit_code: u8) -> Self {
        Self {
            exit_code,
            stdout,
            stderr: String::new(),
        }
    }

    fn failure(stderr: String, exit_code: u8) -> Self {
        Self {
            exit_code,
            stdout: String::new(),
            stderr,
        }
    }

    pub fn emit(&self) {
        print!("{}", self.stdout);
        eprint!("{}", self.stderr);
    }
}

fn parse_args<I, S>(args: I) -> Result<CliCommand, String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let args = args.into_iter().map(Into::into).collect::<Vec<String>>();
    match args.as_slice() {
        [] => Ok(CliCommand::Run),
        [arg] if arg == "--version" || arg == "-V" => Ok(CliCommand::Version),
        [arg] if arg == "--check" => Ok(CliCommand::Check),
        [arg] if arg == "--help" || arg == "-h" => Ok(CliCommand::Help),
        _ => Err(format!(
            "Unrecognized arguments: {}\nUsage: {APP_ID} [--version | --check | --help]",
            args.join(" ")
        )),
    }
}

fn print_usage() {
    println!("Usage: {APP_ID} [--version | --check | --help]");
    println!("  --version  Print the application version and exit");
    println!("  --check    Validate game data and sprites without opening a window");
    println!("  --help     Print this help and exit");
}

/// Render a successful initialization using the original `--check` contract.
pub fn check_services(services: &AppServices) -> CheckOutcome {
    let images = match ImageResolver::try_count_images(services.images_dir()) {
        Ok(images) => images,
        Err(error) => {
            return CheckOutcome::failure(format!("FAILED: {error}\n"), EXIT_FAILURE);
        }
    };
    let mut stdout = format!(
        "OK: {} Pokémon, {} moves, {} abilities, {images} sprites\n",
        services.data().pokemon().len(),
        services.data().moves().len(),
        services.data().abilities().len(),
    );
    stdout.push_str(&format!("Data folder: {}", services.data_dir().display()));
    if !services.seeded_files().is_empty() {
        stdout.push_str(&format!(
            " (just copied from the defaults: {})",
            services.seeded_files().join(", ")
        ));
    }
    stdout.push('\n');
    stdout.push_str(&format!(
        "Sprites folder: {}",
        services.images_dir().display()
    ));
    if services.seeded_images() > 0 {
        stdout.push_str(&format!(
            " ({} sprites just copied from the defaults)",
            services.seeded_images()
        ));
    }
    stdout.push('\n');
    stdout.push_str(&format!("User folder: {}\n", services.user_dir().display()));
    CheckOutcome::success(
        stdout,
        if images > 0 {
            EXIT_SUCCESS
        } else {
            EXIT_NO_SPRITES
        },
    )
}

/// Convert either initialization success or failure into a check result.
pub fn check_initialization(result: Result<AppServices, AppServicesError>) -> CheckOutcome {
    match result {
        Ok(services) => check_services(&services),
        Err(error) => {
            if let Some(missing) = error.missing_data() {
                CheckOutcome::failure(
                    format!(
                        "MISSING DATA: {} in {} (put the PokemonRpgStudio-data folder next to the application, or start it to pick the files)\n",
                        missing.missing.join(", "),
                        missing.data_dir
                    ),
                    EXIT_MISSING_DATA,
                )
            } else {
                CheckOutcome::failure(format!("FAILED: {error}\n"), EXIT_FAILURE)
            }
        }
    }
}

/// Injectable check runner for tempdir tests and portable launchers.
pub fn run_check_with(
    initialize: impl FnOnce() -> Result<AppServices, AppServicesError>,
) -> CheckOutcome {
    check_initialization(initialize())
}

pub fn run_check() -> CheckOutcome {
    run_check_with(AppServices::initialize)
}

/// Load the bundled PNG into eframe's RGBA icon representation.
///
/// A bad optional icon must not prevent the application from starting, so this
/// returns `None` instead of unwrapping image data.
fn load_app_icon() -> Option<egui::IconData> {
    let source = image::load_from_memory_with_format(
        include_bytes!("../assets/app-icon.png"),
        image::ImageFormat::Png,
    )
    .ok()?;
    let rgba = source.to_rgba8();
    let (width, height) = (rgba.width(), rgba.height());
    let expected_len = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if width == 0 || height == 0 || expected_len != rgba.len() {
        return None;
    }
    Some(egui::IconData {
        rgba: rgba.into_raw(),
        width,
        height,
    })
}

fn native_options() -> eframe::NativeOptions {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(APP_TITLE)
        .with_app_id(APP_ID)
        .with_inner_size([DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT])
        .with_min_inner_size([MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT]);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }
    eframe::NativeOptions {
        viewport,
        ..Default::default()
    }
}

fn run_studio() -> eframe::Result<()> {
    // Return eframe's error unchanged: graphics/window initialization failures
    // follow the same clean Result path as errors from the app creator.
    eframe::run_native(
        APP_TITLE,
        native_options(),
        Box::new(|creation_context| Ok(Box::new(StudioApp::new(&creation_context.egui_ctx)))),
    )
}

fn main() -> ExitCode {
    let exit_code = match parse_args(std::env::args().skip(1)) {
        Ok(CliCommand::Run) => match run_studio() {
            Ok(()) => EXIT_SUCCESS,
            Err(error) => {
                eprintln!("FAILED: {error}");
                EXIT_FAILURE
            }
        },
        Ok(CliCommand::Version) => {
            println!("{APP_ID} {}", env!("CARGO_PKG_VERSION"));
            EXIT_SUCCESS
        }
        Ok(CliCommand::Check) => {
            let outcome = run_check();
            outcome.emit();
            outcome.exit_code
        }
        Ok(CliCommand::Help) => {
            print_usage();
            EXIT_SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            EXIT_FAILURE
        }
    };
    ExitCode::from(exit_code)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use pokemon_rpg_studio_core::storage::AppPaths;
    use tempfile::TempDir;

    use super::*;

    fn write_data(data_dir: &Path, pokemon: &str) {
        fs::create_dir_all(data_dir).unwrap();
        fs::write(data_dir.join("pokemon.json"), pokemon).unwrap();
        fs::write(data_dir.join("moves.json"), r#"[{"name":"Tackle"}]"#).unwrap();
        fs::write(data_dir.join("abilities.json"), r#"[{"name":"Run Away"}]"#).unwrap();
    }

    fn paths(temp: &TempDir) -> (AppPaths, PathBuf, PathBuf) {
        let root = temp.path().join("user");
        let data = temp.path().join("data");
        let images = temp.path().join("images");
        let paths = AppPaths::with_overrides(&root, Some(data.clone()), Some(images.clone()))
            .expect("explicit paths");
        (paths, data, images)
    }

    #[test]
    fn cli_supports_early_exit_commands() {
        assert_eq!(parse_args(Vec::<String>::new()), Ok(CliCommand::Run));
        assert_eq!(parse_args(["--version"]), Ok(CliCommand::Version));
        assert_eq!(parse_args(["-V"]), Ok(CliCommand::Version));
        assert_eq!(parse_args(["--check"]), Ok(CliCommand::Check));
        assert_eq!(parse_args(["--help"]), Ok(CliCommand::Help));
        assert!(parse_args(["--unknown"]).is_err());
        assert!(parse_args(["--version", "--check"]).is_err());
    }

    #[test]
    fn bundled_icon_is_valid_rgba() {
        let icon = load_app_icon().expect("bundled icon should decode");
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }

    #[test]
    fn check_prints_reference_counts_and_paths_and_maps_sprite_exit_codes() {
        let temp = tempfile::tempdir().unwrap();
        let (paths, data, images) = paths(&temp);
        write_data(&data, r#"[{"name":"Pikachu"}]"#);
        let services = AppServices::initialize_with(paths, Vec::<PathBuf>::new()).unwrap();

        let no_sprites = check_services(&services);
        assert_eq!(no_sprites.exit_code, EXIT_NO_SPRITES);
        assert!(no_sprites.stderr.is_empty());
        assert!(
            no_sprites
                .stdout
                .contains("OK: 1 Pokémon, 1 moves, 1 abilities, 0 sprites\n")
        );
        assert!(
            no_sprites
                .stdout
                .contains(&format!("Data folder: {}", data.display()))
        );
        assert!(
            no_sprites
                .stdout
                .contains(&format!("Sprites folder: {}", images.display()))
        );
        assert!(no_sprites.stdout.contains("User folder: "));
        assert!(no_sprites.stdout.contains("type_chart.json"));

        image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255]))
            .save(images.join("pikachu.png"))
            .unwrap();
        let outcome = run_check_with(|| Ok(services));
        assert_eq!(outcome.exit_code, EXIT_SUCCESS);
        assert!(outcome.stdout.contains("1 sprites\n"));
        assert!(outcome.stderr.is_empty());
    }

    #[test]
    fn check_maps_missing_data_and_other_failures_to_distinct_exit_codes() {
        let missing_temp = tempfile::tempdir().unwrap();
        let (missing_paths, missing_data, _) = paths(&missing_temp);
        let missing = AppServices::initialize_with(missing_paths, Vec::<PathBuf>::new())
            .expect_err("missing data");
        let outcome = check_initialization(Err(missing));
        assert_eq!(outcome.exit_code, EXIT_MISSING_DATA);
        assert!(outcome.stdout.is_empty());
        assert!(
            outcome
                .stderr
                .starts_with("MISSING DATA: pokemon.json, moves.json, abilities.json in ")
        );
        assert!(
            outcome
                .stderr
                .contains(&missing_data.to_string_lossy().into_owned())
        );

        // GameData checks absence before parsing, so a partial folder with a
        // malformed remaining file is still the missing-data exit branch.
        let partial_temp = tempfile::tempdir().unwrap();
        let (partial_paths, partial_data, _) = paths(&partial_temp);
        write_data(&partial_data, "not JSON");
        fs::remove_file(partial_data.join("moves.json")).unwrap();
        let partial = AppServices::initialize_with(partial_paths, Vec::<PathBuf>::new())
            .expect_err("partial data");
        let outcome = check_initialization(Err(partial));
        assert_eq!(outcome.exit_code, EXIT_MISSING_DATA);
        assert!(outcome.stderr.starts_with("MISSING DATA: moves.json in "));

        let invalid_temp = tempfile::tempdir().unwrap();
        let (invalid_paths, invalid_data, _) = paths(&invalid_temp);
        write_data(&invalid_data, "not JSON");
        let invalid = AppServices::initialize_with(invalid_paths, Vec::<PathBuf>::new())
            .expect_err("invalid data");
        let outcome = check_initialization(Err(invalid));
        assert_eq!(outcome.exit_code, EXIT_FAILURE);
        assert!(outcome.stdout.is_empty());
        assert!(outcome.stderr.starts_with("FAILED: "));
        assert!(outcome.stderr.contains("pokemon.json"));
    }
}
