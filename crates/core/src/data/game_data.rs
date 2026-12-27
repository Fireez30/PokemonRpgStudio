//! The species, move, and ability databases.
//!
//! Data is deliberately loaded from plain files in one user-visible folder.
//! The in-memory indexes are rebuilt whenever a snapshot is installed, and
//! species are kept sorted for the website/desktop selectors.

use crate::models::{
    AbilityData, LearnsetMove, MoveData, PokemonSpecies, ordinal_ignore_case_cmp,
    ordinal_ignore_case_key,
};
use crate::rules::{TypeChart, TypeChartError};
// Shared atomic file helpers, re-exported crate-internally from storage.
use crate::storage::local::{atomic_copy, atomic_write_bytes};
use serde::de::DeserializeOwned;
use std::borrow::Borrow;
use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use thiserror::Error;

pub const DATA_FILE_NAMES: [&str; 3] = ["pokemon.json", "moves.json", "abilities.json"];
pub const FILE_NAMES: [&str; 3] = DATA_FILE_NAMES;

/// One or more required data files are absent from a data folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingDataError {
    pub data_dir: String,
    pub missing: Vec<String>,
}

impl MissingDataError {
    pub fn new(data_dir: impl Into<String>, missing: Vec<String>) -> Self {
        Self {
            data_dir: data_dir.into(),
            missing,
        }
    }

    pub fn data_dir_path(&self) -> PathBuf {
        PathBuf::from(&self.data_dir)
    }
}

impl fmt::Display for MissingDataError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "Missing data file(s) in {}: {}",
            self.data_dir,
            self.missing.join(", ")
        )
    }
}

impl Error for MissingDataError {}

/// Backwards-compatible names for users porting code from the C# exception.
pub type MissingDataException = MissingDataError;
pub type MissingData = MissingDataError;

#[derive(Debug, Error)]
pub enum GameDataError {
    #[error(transparent)]
    MissingData(#[from] MissingDataError),
    #[error("Data file not found: {0}")]
    FileNotFound(String),
    #[error("Invalid data: {0}")]
    InvalidData(String),
    #[error("JSON error in {path}: {source}")]
    Json {
        path: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("I/O error at {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: io::Error,
    },
    #[error("No data folder configured.")]
    NoDataDir,
    #[error("Pokémon '{0}' not found.")]
    SpeciesNotFound(String),
    #[error("type_chart.json: {0}")]
    TypeChart(#[from] TypeChartError),
}

pub type DataError = GameDataError;
pub type GameDataResult<T> = Result<T, GameDataError>;

impl GameDataError {
    pub fn missing_data(&self) -> Option<&MissingDataError> {
        match self {
            Self::MissingData(error) => Some(error),
            _ => None,
        }
    }

    pub fn missing_files(&self) -> Option<&[String]> {
        self.missing_data().map(|error| error.missing.as_slice())
    }
}

fn io_error(path: &Path, source: io::Error) -> GameDataError {
    GameDataError::Io {
        path: path.to_string_lossy().into_owned(),
        source,
    }
}

fn json_error(path: &Path, source: serde_json::Error) -> GameDataError {
    GameDataError::Json {
        path: path.to_string_lossy().into_owned(),
        source,
    }
}

fn normalized(value: &str) -> String {
    ordinal_ignore_case_key(value.trim())
}

// GameData.cs trims move/ability keys and lookup queries, but its species
// dictionary is keyed by the original Name; only the query is trimmed. The
// original records remain the values; only their lookup keys are case-folded.
fn species_key(value: &str) -> String {
    ordinal_ignore_case_key(value)
}

fn compare_names(left: &str, right: &str) -> std::cmp::Ordering {
    ordinal_ignore_case_cmp(left, right)
}

/// The three reference-data snapshots and their case-insensitive indexes.
#[derive(Clone, Debug, Default)]
pub struct GameData {
    pub pokemon: Vec<PokemonSpecies>,
    pub moves: Vec<MoveData>,
    pub abilities: Vec<AbilityData>,
    pub data_dir: String,
    pub type_chart: TypeChart,
    species_by_name: HashMap<String, usize>,
    moves_by_name: HashMap<String, usize>,
    abilities_by_name: HashMap<String, usize>,
}

impl GameData {
    pub const FILE_NAMES: [&str; 3] = DATA_FILE_NAMES;
    #[allow(non_upper_case_globals)]
    pub const FileNames: [&str; 3] = DATA_FILE_NAMES;

    /// Load `pokemon.json`, `moves.json`, `abilities.json`, and the optional
    /// type chart from `data_dir`.
    pub fn load(data_dir: impl AsRef<Path>) -> GameDataResult<Self> {
        let data_dir = data_dir.as_ref();
        let missing = Self::missing_files(data_dir);
        if !missing.is_empty() {
            return Err(
                MissingDataError::new(data_dir.to_string_lossy().into_owned(), missing).into(),
            );
        }

        let mut data = Self {
            data_dir: data_dir.to_string_lossy().into_owned(),
            ..Self::default()
        };
        let pokemon = read_list::<PokemonSpecies>(&data.file_path("pokemon.json"))?;
        let moves = read_list::<MoveData>(&data.file_path("moves.json"))?;
        let abilities = read_list::<AbilityData>(&data.file_path("abilities.json"))?;
        data.set_pokemon(pokemon);
        data.set_moves(moves);
        data.set_abilities(abilities);
        data.type_chart = TypeChart::load_or_default(data_dir)?;
        Ok(data)
    }

    /// Return required file names that are not regular files in `data_dir`.
    pub fn missing_files(data_dir: impl AsRef<Path>) -> Vec<String> {
        let data_dir = data_dir.as_ref();
        DATA_FILE_NAMES
            .iter()
            .filter(|name| !data_dir.join(name).is_file())
            .map(|name| (*name).to_owned())
            .collect()
    }

    /// Copy missing data files from the first default folder containing each
    /// file.  Existing user files are retained unless `overwrite` is true.
    /// Each copy goes through a synced sibling temporary file and an atomic
    /// replace, so a failed copy leaves any previous destination untouched.
    pub fn seed_data_folder<D, I, P>(
        data_dir: D,
        default_dirs: I,
        overwrite: bool,
    ) -> GameDataResult<Vec<String>>
    where
        D: AsRef<Path>,
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let data_dir = data_dir.as_ref();
        let sources: Vec<PathBuf> = default_dirs
            .into_iter()
            .map(|path| path.as_ref().to_path_buf())
            .filter(|path| path.is_dir())
            .collect();
        fs::create_dir_all(data_dir).map_err(|error| io_error(data_dir, error))?;

        let mut copied = Vec::new();
        for name in DATA_FILE_NAMES {
            let target = data_dir.join(name);
            if target.is_file() && !overwrite {
                continue;
            }
            let source = sources
                .iter()
                .map(|directory| directory.join(name))
                .find(|path| path.is_file());
            let Some(source) = source else {
                continue;
            };
            if same_path(&source, &target) {
                continue;
            }
            atomic_copy(&source, &target).map_err(|error| io_error(&target, error))?;
            copied.push(name.to_owned());
        }
        Ok(copied)
    }

    pub fn seed_data_folder_default<D, I, P>(
        data_dir: D,
        default_dirs: I,
    ) -> GameDataResult<Vec<String>>
    where
        D: AsRef<Path>,
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        Self::seed_data_folder(data_dir, default_dirs, false)
    }

    /// Validate and install one data file, returning a human-readable summary.
    /// The in-memory snapshot is intentionally not changed; call `load` after
    /// installation to use the new file. Installation copies through a synced
    /// sibling temporary file and an atomic replace, so a failed copy leaves
    /// any previously installed file untouched.
    pub fn install_data_file(
        source_file: impl AsRef<Path>,
        data_dir: impl AsRef<Path>,
    ) -> GameDataResult<String> {
        let source_file = source_file.as_ref();
        let data_dir = data_dir.as_ref();
        let original_name = source_file
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        let name = original_name.to_lowercase();

        if name == TypeChart::FILE_NAME {
            let chart = TypeChart::load(source_file)?;
            fs::create_dir_all(data_dir).map_err(|error| io_error(data_dir, error))?;
            let target = data_dir.join(&name);
            copy_if_different(source_file, &target)?;
            return Ok(format!("{name}: {} types", chart.types.len()));
        }

        if !DATA_FILE_NAMES.contains(&name.as_str()) {
            return Err(GameDataError::InvalidData(format!(
                "\"{original_name}\" is not a data file: expected pokemon.json, moves.json, abilities.json or {}.",
                TypeChart::FILE_NAME
            )));
        }

        let count = match name.as_str() {
            "pokemon.json" => read_list::<PokemonSpecies>(source_file)?
                .iter()
                .filter(|entry| !entry.name.trim().is_empty())
                .count(),
            "moves.json" => read_list::<MoveData>(source_file)?
                .iter()
                .filter(|entry| !entry.name.trim().is_empty())
                .count(),
            "abilities.json" => read_list::<AbilityData>(source_file)?
                .iter()
                .filter(|entry| !entry.name.trim().is_empty())
                .count(),
            _ => unreachable!("the file name was checked above"),
        };
        if count == 0 {
            return Err(GameDataError::InvalidData(format!(
                "{name} contains no entries."
            )));
        }
        fs::create_dir_all(data_dir).map_err(|error| io_error(data_dir, error))?;
        let target = data_dir.join(&name);
        copy_if_different(source_file, &target)?;
        Ok(format!("{name}: {count} entries"))
    }

    /// Build an in-memory database from owned records.  The exact item types
    /// also let callers write `Vec::new()` for an empty list without type
    /// annotations.  Use [`GameData::from_borrowed_lists`] for slices.
    pub fn from_lists<P, M, A>(pokemon: P, moves: M, abilities: A) -> Self
    where
        P: IntoIterator<Item = PokemonSpecies>,
        M: IntoIterator<Item = MoveData>,
        A: IntoIterator<Item = AbilityData>,
    {
        let mut data = Self::default();
        data.set_pokemon(pokemon.into_iter().collect());
        data.set_moves(moves.into_iter().collect());
        data.set_abilities(abilities.into_iter().collect());
        data
    }

    /// Build an in-memory database from owned or borrowed iterators, cloning
    /// records into the new snapshot.
    pub fn from_borrowed_lists<P, M, A>(pokemon: P, moves: M, abilities: A) -> Self
    where
        P: IntoIterator,
        P::Item: Borrow<PokemonSpecies>,
        M: IntoIterator,
        M::Item: Borrow<MoveData>,
        A: IntoIterator,
        A::Item: Borrow<AbilityData>,
    {
        let mut data = Self::default();
        data.set_pokemon(
            pokemon
                .into_iter()
                .map(|entry| entry.borrow().clone())
                .collect(),
        );
        data.set_moves(
            moves
                .into_iter()
                .map(|entry| entry.borrow().clone())
                .collect(),
        );
        data.set_abilities(
            abilities
                .into_iter()
                .map(|entry| entry.borrow().clone())
                .collect(),
        );
        data
    }

    pub fn data_dir_path(&self) -> &Path {
        Path::new(&self.data_dir)
    }

    pub fn data_dir_string(&self) -> &str {
        &self.data_dir
    }

    pub fn file_path(&self, file_name: &str) -> PathBuf {
        self.data_dir_path().join(file_name)
    }

    pub fn pokemon_file(&self) -> PathBuf {
        self.file_path("pokemon.json")
    }

    pub fn pokemon(&self) -> &[PokemonSpecies] {
        &self.pokemon
    }

    pub fn moves(&self) -> &[MoveData] {
        &self.moves
    }

    pub fn abilities(&self) -> &[AbilityData] {
        &self.abilities
    }

    /// Find a species by a trimmed, case-insensitive name.
    pub fn find_pokemon(&self, name: &str) -> Option<&PokemonSpecies> {
        if name.trim().is_empty() {
            return None;
        }
        self.species_by_name
            .get(&normalized(name))
            .and_then(|index| self.pokemon.get(*index))
    }

    /// Find a move by name, ignoring colons used by learnset sheets.
    pub fn find_move(&self, name: &str) -> Option<&MoveData> {
        if name.trim().is_empty() {
            return None;
        }
        let name = name.replace(':', "");
        self.moves_by_name
            .get(&normalized(&name))
            .and_then(|index| self.moves.get(*index))
    }

    pub fn find_ability(&self, name: &str) -> Option<&AbilityData> {
        if name.trim().is_empty() {
            return None;
        }
        self.abilities_by_name
            .get(&normalized(name))
            .and_then(|index| self.abilities.get(*index))
    }

    /// Resolve learnset entries to full moves, skipping unknown moves and
    /// returning each resolved move only once.
    pub fn resolve_moves<I>(&self, learnset: I) -> Vec<MoveData>
    where
        I: IntoIterator,
        I::Item: Borrow<LearnsetMove>,
    {
        self.resolve_move_refs(learnset)
            .into_iter()
            .cloned()
            .collect()
    }

    /// Borrowing variant of [`GameData::resolve_moves`].
    pub fn resolve_move_refs<I>(&self, learnset: I) -> Vec<&MoveData>
    where
        I: IntoIterator,
        I::Item: Borrow<LearnsetMove>,
    {
        let mut result = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for entry in learnset {
            let entry = entry.borrow();
            if let Some(move_data) = self.find_move(&entry.name)
                && seen.insert(normalized(&move_data.name))
            {
                result.push(move_data);
            }
        }
        result
    }

    /// Egg moves usable by a species.  A species without its own egg moves
    /// borrows them from the first form listed in its evolution line.
    pub fn effective_egg_moves(&self, species: &PokemonSpecies) -> Vec<LearnsetMove> {
        self.effective_egg_move_refs(species)
            .into_iter()
            .cloned()
            .collect()
    }

    /// Borrowing variant of [`GameData::effective_egg_moves`].
    pub fn effective_egg_move_refs<'a>(
        &'a self,
        species: &'a PokemonSpecies,
    ) -> Vec<&'a LearnsetMove> {
        if !species.egg_moves.is_empty() {
            return species.egg_moves.iter().collect();
        }
        if let Some(first) = species.evolutions.first()
            && let Some(base) = self.find_pokemon(first.trim())
            && !base.egg_moves.is_empty()
        {
            return base.egg_moves.iter().collect();
        }
        Vec::new()
    }

    /// Replace a species and write the complete sorted species snapshot back
    /// to `pokemon.json` through a synced temporary file and atomic replacement.
    pub fn save_species<U>(
        &mut self,
        original_name: &str,
        updated: U,
    ) -> GameDataResult<PokemonSpecies>
    where
        U: Borrow<PokemonSpecies>,
    {
        if self.data_dir.is_empty() {
            return Err(GameDataError::NoDataDir);
        }
        let updated = updated.borrow();
        let index = self
            .pokemon
            .iter()
            .position(|entry| compare_names(&entry.name, original_name).is_eq())
            .ok_or_else(|| GameDataError::SpeciesNotFound(original_name.to_owned()))?;
        let mut list = self.pokemon.clone();
        list[index] = updated.clone();
        self.set_pokemon(list);

        let file = self.pokemon_file();
        let json = crate::json::to_string_pretty(&self.pokemon)
            .map_err(|error| json_error(&file, error))?;
        atomic_write_bytes(&file, json.as_bytes()).map_err(|error| io_error(&file, error))?;
        Ok(updated.clone())
    }

    /// Rebuild indexes after a caller deliberately edits a public snapshot.
    /// Normal loading and saving use the private setters, which also restore
    /// species uniqueness and ordering.
    pub fn rebuild_indexes(&mut self) {
        self.species_by_name.clear();
        self.moves_by_name.clear();
        self.abilities_by_name.clear();
        for (index, entry) in self.pokemon.iter().enumerate() {
            if !entry.name.trim().is_empty() {
                self.species_by_name
                    .entry(species_key(&entry.name))
                    .or_insert(index);
            }
        }
        for (index, entry) in self.moves.iter().enumerate() {
            if !entry.name.trim().is_empty() {
                self.moves_by_name
                    .entry(normalized(&entry.name))
                    .or_insert(index);
            }
        }
        for (index, entry) in self.abilities.iter().enumerate() {
            if !entry.name.trim().is_empty() {
                self.abilities_by_name
                    .entry(normalized(&entry.name))
                    .or_insert(index);
            }
        }
    }

    fn set_pokemon(&mut self, list: Vec<PokemonSpecies>) {
        // Keep the first entry per case-insensitive original name, then sort
        // the unique values alphabetically like the website selectors.
        let mut unique: HashMap<String, PokemonSpecies> = HashMap::new();
        for entry in list
            .into_iter()
            .filter(|entry| !entry.name.trim().is_empty())
        {
            unique.entry(species_key(&entry.name)).or_insert(entry);
        }
        self.pokemon = unique.into_values().collect();
        self.pokemon
            .sort_by(|left, right| compare_names(&left.name, &right.name));
        self.rebuild_indexes();
    }

    fn set_moves(&mut self, list: Vec<MoveData>) {
        // The reference retains the original move list (including ordering and
        // blank entries) while its lookup dictionary is first-win.
        self.moves = list;
        self.rebuild_indexes();
    }

    fn set_abilities(&mut self, list: Vec<AbilityData>) {
        self.abilities = list;
        self.rebuild_indexes();
    }
}

fn read_list<T>(file: &Path) -> GameDataResult<Vec<T>>
where
    T: DeserializeOwned,
{
    if !file.is_file() {
        return Err(GameDataError::FileNotFound(
            file.to_string_lossy().into_owned(),
        ));
    }
    let json = fs::read_to_string(file).map_err(|error| io_error(file, error))?;
    let value: Option<Vec<T>> =
        crate::json::from_str_lenient(&json).map_err(|error| json_error(file, error))?;
    Ok(value.unwrap_or_default())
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

/// Copy `source` over `target` unless they are the same file, using the
/// shared atomic copy helper: a failed copy leaves any previous destination
/// untouched and cleans up its sibling temporary file.
fn copy_if_different(source: &Path, target: &Path) -> GameDataResult<()> {
    if !same_path(source, target) {
        atomic_copy(source, target).map_err(|error| io_error(target, error))?;
    }
    Ok(())
}
