//! Pokémon sprite lookup and installation.

use crate::models::{PokemonSpecies, filter_utf16_chars, invariant_lowercase, is_nonspacing_mark};
// Shared atomic copy helper, re-exported crate-internally from storage.
use crate::storage::local::atomic_copy;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use thiserror::Error;
use unicode_normalization::UnicodeNormalization;

pub const IMAGE_EXTENSIONS: [&str; 4] = ["png", "jpeg", "jpg", "webp"];

#[derive(Debug, Error)]
pub enum ImageError {
    #[error("Invalid data: {0}")]
    InvalidData(String),
    #[error("I/O error at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: io::Error,
    },
}

fn io_error(path: &Path, source: io::Error) -> ImageError {
    ImageError::Io {
        path: path.to_string_lossy().into_owned(),
        source,
    }
}

/// Finds sprites in a user-visible image folder.  Resolved paths, including
/// misses, are cached until `clear_cache` is called.
#[derive(Debug)]
pub struct ImageResolver {
    pub images_dir: PathBuf,
    cache: Mutex<HashMap<String, Option<PathBuf>>>,
    /// Cached result of [`image_count`](Self::image_count); `None` means the
    /// directory has not been counted since the last `clear_cache`.
    image_count: Mutex<Option<usize>>,
}

impl ImageResolver {
    pub const EXTENSIONS: [&str; 4] = IMAGE_EXTENSIONS;

    pub fn new(images_dir: impl AsRef<Path>) -> Self {
        Self {
            images_dir: images_dir.as_ref().to_path_buf(),
            cache: Mutex::new(HashMap::new()),
            image_count: Mutex::new(None),
        }
    }

    pub fn images_dir(&self) -> &Path {
        &self.images_dir
    }

    /// Forget resolved paths after sprites were added or replaced.
    pub fn clear_cache(&self) {
        self.cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        *self
            .image_count
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }

    pub fn is_image_file(path: impl AsRef<Path>) -> bool {
        path.as_ref()
            .extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| {
                IMAGE_EXTENSIONS.iter().any(|candidate| {
                    extension
                        .trim_start_matches('.')
                        .eq_ignore_ascii_case(candidate)
                })
            })
            .unwrap_or(false)
    }

    /// Count immediate image files in a directory.  A missing directory has
    /// count zero, matching Directory.Exists in the reference implementation.
    pub fn count_images(dir: impl AsRef<Path>) -> usize {
        Self::try_count_images(dir).unwrap_or(0)
    }

    /// Count the image files in this resolver's directory, caching the result
    /// until [`clear_cache`](Self::clear_cache) runs. Unlike
    /// [`count_images`](Self::count_images) this never touches the filesystem
    /// on a cache hit, so it is safe to call from per-frame UI code.
    pub fn image_count(&self) -> usize {
        let mut cached = self
            .image_count
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(count) = *cached {
            return count;
        }
        let count = Self::count_images(&self.images_dir);
        *cached = Some(count);
        count
    }

    pub fn try_count_images(dir: impl AsRef<Path>) -> Result<usize, ImageError> {
        let dir = dir.as_ref();
        if !dir.is_dir() {
            return Ok(0);
        }
        let entries = fs::read_dir(dir).map_err(|error| io_error(dir, error))?;
        let mut count = 0;
        for entry in entries {
            let entry = entry.map_err(|error| io_error(dir, error))?;
            let path = entry.path();
            if path.is_file() && Self::is_image_file(&path) {
                count += 1;
            }
        }
        Ok(count)
    }

    /// Copy sprites from default folders into `images_dir`, retaining existing
    /// files unless `overwrite` is true.  Each copy goes through a synced
    /// sibling temporary file and an atomic replace, so a failed copy leaves
    /// any previous destination untouched.  Returns the number of copies made.
    pub fn seed_images<D, I, P>(
        images_dir: D,
        default_dirs: I,
        overwrite: bool,
    ) -> Result<usize, ImageError>
    where
        D: AsRef<Path>,
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let images_dir = images_dir.as_ref();
        fs::create_dir_all(images_dir).map_err(|error| io_error(images_dir, error))?;
        let target = absolute_lexical(images_dir);
        let mut copied = 0;
        for dir in default_dirs {
            let dir = dir.as_ref();
            if !dir.is_dir() || absolute_lexical(dir) == target {
                continue;
            }
            let entries = fs::read_dir(dir).map_err(|error| io_error(dir, error))?;
            for entry in entries {
                let entry = entry.map_err(|error| io_error(dir, error))?;
                let source = entry.path();
                if !source.is_file() || !Self::is_image_file(&source) {
                    continue;
                }
                let Some(name) = source.file_name() else {
                    continue;
                };
                let destination = images_dir.join(name);
                if destination.is_file() && !overwrite {
                    continue;
                }
                ensure_safe_destination(images_dir, &destination)?;
                atomic_copy(&source, &destination)
                    .map_err(|error| io_error(&destination, error))?;
                copied += 1;
            }
        }
        Ok(copied)
    }

    pub fn seed_images_default<D, I, P>(images_dir: D, default_dirs: I) -> Result<usize, ImageError>
    where
        D: AsRef<Path>,
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        Self::seed_images(images_dir, default_dirs, false)
    }

    /// Add or replace one sprite.  Only its file name is used at the
    /// destination, so a source path cannot traverse out of `images_dir`.
    /// The copy goes through a synced sibling temporary file and an atomic
    /// replace: a failed source read or persist leaves any previous
    /// destination file untouched and cleans up the temporary file.
    pub fn install_image(
        source_file: impl AsRef<Path>,
        images_dir: impl AsRef<Path>,
    ) -> Result<String, ImageError> {
        let source_file = source_file.as_ref();
        let images_dir = images_dir.as_ref();
        if !Self::is_image_file(source_file) {
            return Err(ImageError::InvalidData(format!(
                "\"{}\" is not a sprite (png, jpg, jpeg or webp).",
                source_file
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("")
            )));
        }
        let original_name = source_file
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| {
                ImageError::InvalidData("The sprite has no valid file name.".to_owned())
            })?;
        let name = original_name.to_lowercase();
        fs::create_dir_all(images_dir).map_err(|error| io_error(images_dir, error))?;
        let destination = images_dir.join(&name);
        if !same_path(source_file, &destination) {
            ensure_safe_destination(images_dir, &destination)?;
            atomic_copy(source_file, &destination)
                .map_err(|error| io_error(&destination, error))?;
        }
        Ok(name)
    }

    /// File name used by the website (`/images/<name>.png`).
    pub fn website_image_name(pokemon_name: &str) -> String {
        format!(
            "{}.png",
            pokemon_name
                .to_lowercase()
                .replace(" (", "_(")
                .replace(") ", ")_")
                .replace(' ', "_")
        )
    }

    /// Same normalization as the website team card: decompose accents, strip
    /// BMP non-spacing marks and punctuation, and use underscores for other runs.
    pub fn normalize_base_name(value: &str) -> String {
        let decomposed = value.nfd().collect::<String>();
        let decomposed =
            filter_utf16_chars(&decomposed, |character| !is_nonspacing_mark(character));
        let lowered = invariant_lowercase(&decomposed).replace('&', "and");
        let mut cleaned = String::with_capacity(lowered.len());
        for character in lowered.chars() {
            if matches!(character, '\'' | '’' | '.' | '(' | ')') {
                continue;
            }
            cleaned.push(character);
        }

        // Equivalent to Regex.Replace(s, "[^a-z0-9]+", "_").Trim('_'),
        // without treating non-ASCII letters as word characters.
        let mut result = String::with_capacity(cleaned.len());
        let mut separator = false;
        for character in cleaned.chars() {
            if character.is_ascii_alphanumeric() {
                if separator && !result.is_empty() {
                    result.push('_');
                }
                separator = false;
                result.push(character);
            } else {
                separator = true;
            }
        }
        result
    }

    /// Candidate file names in lookup order.  With `mega`, all `_mega` bases
    /// precede the ordinary bases, and each base tries all extensions in
    /// `IMAGE_EXTENSIONS` order.
    pub fn candidate_names(&self, pokemon_name: &str, mega: bool) -> Vec<String> {
        let website = Self::website_image_name(pokemon_name);
        let mut bases = vec![
            file_stem_without_extension(&website),
            pokemon_name.replace(' ', "_").to_lowercase(),
            Self::normalize_base_name(pokemon_name),
        ];
        if mega {
            let ordinary = bases.clone();
            bases = bases
                .iter()
                .map(|base| format!("{base}_mega"))
                .chain(ordinary)
                .collect();
        }

        let mut seen = std::collections::HashSet::new();
        let mut candidates = Vec::new();
        for base in bases {
            if !seen.insert(base.clone()) {
                continue;
            }
            for extension in IMAGE_EXTENSIONS {
                candidates.push(format!("{base}.{extension}"));
            }
        }
        candidates
    }

    pub fn candidate_names_default(&self, pokemon_name: &str) -> Vec<String> {
        self.candidate_names(pokemon_name, false)
    }

    /// Resolve a sprite, caching both hits and misses.  The boolean is
    /// explicit because Rust has no default arguments; `resolve_default` is
    /// the ordinary (non-mega) shorthand.
    pub fn resolve(&self, pokemon_name: &str, mega: bool) -> Option<PathBuf> {
        if pokemon_name.trim().is_empty() {
            return None;
        }
        let key = format!("{}{}", if mega { "mega:" } else { "" }, pokemon_name).to_lowercase();
        if let Some(cached) = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&key)
            .cloned()
        {
            return cached;
        }
        let resolved = self.resolve_uncached(pokemon_name, mega);
        self.cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key, resolved.clone());
        resolved
    }

    pub fn resolve_default(&self, pokemon_name: &str) -> Option<PathBuf> {
        self.resolve(pokemon_name, false)
    }

    pub fn resolve_with_mega(&self, pokemon_name: &str, mega: bool) -> Option<PathBuf> {
        self.resolve(pokemon_name, mega)
    }

    fn resolve_uncached(&self, pokemon_name: &str, mega: bool) -> Option<PathBuf> {
        for candidate in self.candidate_names(pokemon_name, mega) {
            if let Some(path) = self.safe_existing_file(&candidate) {
                return Some(path);
            }
        }
        None
    }

    /// Image for the mega form, using `image_path` (or legacy `img_path`)
    /// when present, then falling back to the species name plus ` mega`.
    pub fn resolve_mega(&self, species: &PokemonSpecies) -> Option<PathBuf> {
        let mega = species.mega_evolution.as_ref();
        let image_path = mega
            .and_then(|object| object.get("image_path"))
            .and_then(json_node_string)
            .or_else(|| {
                mega.and_then(|object| object.get("img_path"))
                    .and_then(json_node_string)
            });
        if let Some(image_path) = image_path.filter(|value| !value.trim().is_empty()) {
            let base = file_stem_without_extension(&image_path);
            for candidate_base in [base.clone(), base.replace('-', "_")] {
                for extension in IMAGE_EXTENSIONS {
                    let candidate = format!("{candidate_base}.{extension}");
                    if let Some(path) = self.safe_existing_file(&candidate) {
                        return Some(path);
                    }
                }
            }
        }
        self.resolve(&format!("{} mega", species.name), false)
    }

    /// Join only a single normal file-name component.  In particular, reject
    /// `..`, absolute paths, and either Unix or Windows separators.
    fn safe_join(&self, candidate: &str) -> Option<PathBuf> {
        if candidate.is_empty()
            || candidate.contains('\0')
            || candidate.contains('/')
            || candidate.contains('\\')
        {
            return None;
        }
        let path = Path::new(candidate);
        let mut components = path.components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(_)), None) => Some(self.images_dir.join(path)),
            _ => None,
        }
    }

    /// Return an existing immediate child only when its canonical target is
    /// also an immediate child of the canonical image directory.  The second
    /// check stops an in-folder symlink from escaping the sprite folder.
    fn safe_existing_file(&self, candidate: &str) -> Option<PathBuf> {
        let path = self.safe_join(candidate)?;
        if !path.is_file() {
            return None;
        }
        let root = fs::canonicalize(&self.images_dir).ok()?;
        let canonical = fs::canonicalize(&path).ok()?;
        if canonical.parent() != Some(root.as_path()) {
            return None;
        }
        Some(path)
    }
}

fn json_node_string(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(value) => Some(value.clone()),
        Value::Bool(value) => Some(if *value { "True" } else { "False" }.to_owned()),
        other => Some(other.to_string()),
    }
}

fn file_stem_without_extension(value: &str) -> String {
    let path = Path::new(value);
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(value);
    Path::new(file_name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(file_name)
        .to_owned()
}

fn ensure_safe_destination(images_dir: &Path, destination: &Path) -> Result<(), ImageError> {
    // The caller creates the root and supplies a bare destination file name.
    // Existing links need a canonical check before fs::copy follows them.
    if fs::symlink_metadata(destination).is_err() {
        return Ok(());
    }
    let root = fs::canonicalize(images_dir).map_err(|error| io_error(images_dir, error))?;
    let canonical = fs::canonicalize(destination).map_err(|error| io_error(destination, error))?;
    if canonical.parent() != Some(root.as_path()) {
        return Err(ImageError::InvalidData(
            "Sprite destination escapes the image folder.".to_owned(),
        ));
    }
    Ok(())
}

fn same_path(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => absolute_lexical(left) == absolute_lexical(right),
    }
}

fn absolute_lexical(path: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    normalized
}
