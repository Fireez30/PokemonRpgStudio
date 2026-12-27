//! Type effectiveness chart.
//!
//! The chart is stored as `damage_taken[defending][attacking]`.  Missing
//! entries are neutral, just as they are in the desktop application's
//! `type_chart.json` files.

use serde_json::{Map, Number, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::Path;
use thiserror::Error;

pub const FILE_NAME: &str = "type_chart.json";
pub const HELP_TEXT: &str = "damage_taken.<defending type>.<attacking type> = multiplier (0 no effect, 0.5 not very effective, 1 neutral, 2 super effective). Missing values are 1.";

#[derive(Debug, Error)]
pub enum TypeChartError {
    #[error("Invalid data: {0}")]
    InvalidData(String),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

fn invalid(message: impl Into<String>) -> TypeChartError {
    TypeChartError::InvalidData(message.into())
}

fn key(value: &str) -> String {
    value.trim().to_lowercase()
}

/// A value accepted by [`TypeChart::multiplier`].
///
/// Rust has no method overloading, so this small trait lets the same method
/// accept one type (`"Fire"`) and the usual owned or borrowed collections of
/// types (`&["Fire", "Flying"]`, `&Vec<String>`, ...).  It also keeps the
/// single-type and dual-type call sites source-compatible with the C# API.
pub trait DefendingTypes {
    fn defending_types(&self) -> Vec<&str>;
}

impl DefendingTypes for &str {
    fn defending_types(&self) -> Vec<&str> {
        vec![*self]
    }
}

impl DefendingTypes for String {
    fn defending_types(&self) -> Vec<&str> {
        vec![self.as_str()]
    }
}

impl DefendingTypes for &String {
    fn defending_types(&self) -> Vec<&str> {
        vec![self.as_str()]
    }
}

impl DefendingTypes for () {
    fn defending_types(&self) -> Vec<&str> {
        Vec::new()
    }
}

impl DefendingTypes for Vec<String> {
    fn defending_types(&self) -> Vec<&str> {
        self.iter().map(String::as_str).collect()
    }
}

impl DefendingTypes for &Vec<String> {
    fn defending_types(&self) -> Vec<&str> {
        self.iter().map(String::as_str).collect()
    }
}

impl DefendingTypes for &[String] {
    fn defending_types(&self) -> Vec<&str> {
        self.iter().map(String::as_str).collect()
    }
}

impl<const N: usize> DefendingTypes for [String; N] {
    fn defending_types(&self) -> Vec<&str> {
        self.iter().map(String::as_str).collect()
    }
}

impl<const N: usize> DefendingTypes for &[String; N] {
    fn defending_types(&self) -> Vec<&str> {
        self.iter().map(String::as_str).collect()
    }
}

impl DefendingTypes for Vec<&str> {
    fn defending_types(&self) -> Vec<&str> {
        self.to_vec()
    }
}

impl DefendingTypes for &Vec<&str> {
    fn defending_types(&self) -> Vec<&str> {
        self.to_vec()
    }
}

impl DefendingTypes for &[&str] {
    fn defending_types(&self) -> Vec<&str> {
        self.to_vec()
    }
}

impl<const N: usize> DefendingTypes for [&str; N] {
    fn defending_types(&self) -> Vec<&str> {
        self.to_vec()
    }
}

impl<const N: usize> DefendingTypes for &[&str; N] {
    fn defending_types(&self) -> Vec<&str> {
        self.to_vec()
    }
}

impl DefendingTypes for Vec<&String> {
    fn defending_types(&self) -> Vec<&str> {
        self.iter().map(|value| value.as_str()).collect()
    }
}

impl DefendingTypes for &Vec<&String> {
    fn defending_types(&self) -> Vec<&str> {
        self.iter().map(|value| value.as_str()).collect()
    }
}

impl DefendingTypes for &[&String] {
    fn defending_types(&self) -> Vec<&str> {
        self.iter().map(|value| value.as_str()).collect()
    }
}

impl<const N: usize> DefendingTypes for [&String; N] {
    fn defending_types(&self) -> Vec<&str> {
        self.iter().map(|value| value.as_str()).collect()
    }
}

impl<const N: usize> DefendingTypes for &[&String; N] {
    fn defending_types(&self) -> Vec<&str> {
        self.iter().map(|value| value.as_str()).collect()
    }
}

/// Type effectiveness of the RPG: how much damage an attacking type deals to
/// a defending type (0 = no effect, 0.5 = not very effective, 1 = neutral, 2
/// = super effective).
#[derive(Clone, Debug, PartialEq)]
pub struct TypeChart {
    /// Every type, in display order.
    pub types: Vec<String>,
    // Keys are normalized to lower case; values retain the display names in
    // `types`.  Keeping the table private prevents callers from accidentally
    // making the case-insensitive indexes stale.
    damage_taken: HashMap<String, HashMap<String, f64>>,
}

impl TypeChart {
    pub const FILE_NAME: &'static str = FILE_NAME;
    #[allow(non_upper_case_globals)]
    pub const FileName: &'static str = FILE_NAME;
    pub const HELP_TEXT: &'static str = HELP_TEXT;
    pub const DEFAULT_TYPES: &'static [&'static str] = &DEFAULT_TYPES;

    /// Multiplier of an attacking move on one defending type, or on a
    /// collection of defending types.  Unknown and blank types are neutral;
    /// duplicate defending types are counted only once.
    pub fn multiplier<D: DefendingTypes>(&self, attacking: &str, defending: D) -> f64 {
        let defending = defending;
        let types = defending.defending_types();
        self.multiplier_refs(attacking, &types)
    }

    /// Explicitly named collection variant for callers that prefer not to use
    /// the generic [`DefendingTypes`] conversion.
    pub fn multiplier_for_types<D: DefendingTypes>(&self, attacking: &str, defending: D) -> f64 {
        self.multiplier(attacking, defending)
    }

    fn multiplier_refs(&self, attacking: &str, defending: &[&str]) -> f64 {
        let mut result = 1.0;
        let mut seen = HashSet::new();
        for candidate in defending {
            let candidate = candidate.trim();
            if candidate.is_empty() || !seen.insert(key(candidate)) {
                continue;
            }
            result *= self.multiplier_one(attacking, candidate);
        }
        result
    }

    fn multiplier_one(&self, attacking: &str, defending: &str) -> f64 {
        if attacking.trim().is_empty() || defending.trim().is_empty() {
            return 1.0;
        }
        self.damage_taken
            .get(&key(defending))
            .and_then(|row| row.get(&key(attacking)))
            .copied()
            .unwrap_or(1.0)
    }

    /// Multiplier of every attacking type on a Pokémon of the given types, in
    /// chart order.
    pub fn damage_taken<D: DefendingTypes>(&self, defending: D) -> Vec<(String, f64)> {
        let defending = defending;
        let types = defending.defending_types();
        self.types
            .iter()
            .map(|attacking| (attacking.clone(), self.multiplier_refs(attacking, &types)))
            .collect()
    }

    pub fn damage_taken_for_types<D: DefendingTypes>(&self, defending: D) -> Vec<(String, f64)> {
        self.damage_taken(defending)
    }

    /// Format like the invariant .NET custom format `0.##`.
    pub fn format(multiplier: f64) -> String {
        if multiplier.is_nan() {
            return "NaN".to_owned();
        }
        if multiplier == f64::INFINITY {
            return "Infinity".to_owned();
        }
        if multiplier == f64::NEG_INFINITY {
            return "-Infinity".to_owned();
        }
        let mut text = format!("{multiplier:.2}");
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
        if text == "-0" {
            text = "0".to_owned();
        }
        text
    }

    pub fn describe(multiplier: f64) -> &'static str {
        if multiplier == 0.0 {
            "no effect"
        } else if multiplier < 1.0 {
            "not very effective"
        } else if multiplier > 1.0 {
            "super effective"
        } else {
            "neutral"
        }
    }

    /// Read the lenient JSON representation used by the desktop app.
    pub fn from_json(json: &str) -> Result<Self, TypeChartError> {
        let value: Value = crate::json::from_str_lenient(json)?;
        if value.is_null() {
            return Err(invalid("The type chart is empty."));
        }
        let object = value
            .as_object()
            .ok_or_else(|| invalid("The type chart must be a JSON object."))?;

        let types = match field(object, "types") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(values)) => {
                let mut types = Vec::with_capacity(values.len());
                for value in values {
                    match value {
                        Value::String(value) => types.push(value.clone()),
                        Value::Null => {}
                        _ => return Err(invalid("The type chart types must be strings.")),
                    }
                }
                types
            }
            Some(_) => return Err(invalid("The type chart types must be an array.")),
        };

        let empty = Map::new();
        let damage = match field(object, "damage_taken") {
            None | Some(Value::Null) => &empty,
            Some(Value::Object(value)) => value,
            Some(_) => return Err(invalid("damage_taken must be an object.")),
        };
        Self::from_parts(types, damage)
    }

    /// Load through the shared BOM-aware decoder, mirroring C#
    /// `File.ReadAllText`: UTF-8/UTF-16/UTF-32 files with a byte-order mark
    /// load the same way they do in the reference application, where a plain
    /// `fs::read_to_string` would fail on non-UTF-8 text.
    pub fn load(file: impl AsRef<Path>) -> Result<Self, TypeChartError> {
        let json = crate::json::read_text_file(file)?;
        Self::from_json(&json)
    }

    /// Read `type_chart.json` from a data folder, or return the built-in chart
    /// when the file does not exist.
    pub fn load_or_default(data_dir: impl AsRef<Path>) -> Result<Self, TypeChartError> {
        let file = data_dir.as_ref().join(FILE_NAME);
        if file.is_file() {
            Self::load(file)
        } else {
            Ok(Self::default())
        }
    }

    /// Serialize the complete chart, including neutral values, in display
    /// order.  This follows the crate's other JSON models and returns a
    /// `Result`; validated charts normally contain only finite numbers.
    pub fn to_json(&self) -> Result<String, TypeChartError> {
        self.try_to_json()
    }

    /// Infallible convenience for a validated chart.
    pub fn to_json_string(&self) -> String {
        self.try_to_json()
            .expect("a validated type chart is always serializable")
    }

    pub fn try_to_json(&self) -> Result<String, TypeChartError> {
        let mut root = Map::new();
        root.insert("_help".to_owned(), Value::String(HELP_TEXT.to_owned()));
        root.insert(
            "types".to_owned(),
            Value::Array(self.types.iter().cloned().map(Value::String).collect()),
        );
        let mut damage = Map::new();
        for defending in &self.types {
            let mut row = Map::new();
            for attacking in &self.types {
                let value = self.multiplier_one(attacking, defending);
                let number = Number::from_f64(value)
                    .ok_or_else(|| invalid("Non-finite multipliers cannot be written."))?;
                row.insert(attacking.clone(), Value::Number(number));
            }
            damage.insert(defending.clone(), Value::Object(row));
        }
        root.insert("damage_taken".to_owned(), Value::Object(damage));
        Ok(serde_json::to_string_pretty(&Value::Object(root))?)
    }

    /// Write the chart through a synced temporary file and atomically replace
    /// the destination, including when it already exists.
    pub fn save(&self, file: impl AsRef<Path>) -> Result<(), TypeChartError> {
        let file = file.as_ref();
        let json = self.to_json()?;
        atomic_write(file, &json)?;
        Ok(())
    }

    /// Write the built-in chart when the file is missing, or when `overwrite`
    /// is true.  Returns whether a file was written.
    pub fn ensure_file(
        data_dir: impl AsRef<Path>,
        overwrite: bool,
    ) -> Result<bool, TypeChartError> {
        let file = data_dir.as_ref().join(FILE_NAME);
        if file.is_file() && !overwrite {
            return Ok(false);
        }
        Self::default().save(file)?;
        Ok(true)
    }

    pub fn ensure_file_default(data_dir: impl AsRef<Path>) -> Result<bool, TypeChartError> {
        Self::ensure_file(data_dir, false)
    }

    fn from_parts(types: Vec<String>, damage: &Map<String, Value>) -> Result<Self, TypeChartError> {
        let mut ordered = Vec::new();
        let mut seen = HashSet::new();
        fn add_type(value: &str, ordered: &mut Vec<String>, seen: &mut HashSet<String>) {
            let value = value.trim();
            if !value.is_empty() && seen.insert(key(value)) {
                ordered.push(value.to_owned());
            }
        }

        for value in &types {
            add_type(value, &mut ordered, &mut seen);
        }
        // Types named only inside damage_taken are still shown.  Map iteration
        // is insertion ordered with serde_json's preserve_order feature, as
        // Dictionary enumeration is in the reference application.
        for (defending, row) in damage {
            add_type(defending, &mut ordered, &mut seen);
            match row {
                Value::Object(row) => {
                    for attacking in row.keys() {
                        add_type(attacking, &mut ordered, &mut seen);
                    }
                }
                Value::Null => {}
                _ => {
                    return Err(invalid(format!(
                        "The row for {defending} must be an object."
                    )));
                }
            }
        }
        if ordered.is_empty() {
            return Err(invalid("The type chart has no types."));
        }

        let mut table: HashMap<String, HashMap<String, f64>> = HashMap::new();
        for (defending, row) in damage {
            if defending.trim().is_empty() || row.is_null() {
                continue;
            }
            let Value::Object(row) = row else {
                return Err(invalid(format!(
                    "The row for {defending} must be an object."
                )));
            };
            let target = table.entry(key(defending)).or_default();
            for (attacking, value) in row {
                if attacking.trim().is_empty() {
                    continue;
                }
                let multiplier = parse_multiplier(value).ok_or_else(|| {
                    invalid(format!(
                        "Invalid multiplier {} for {attacking} → {defending}.",
                        display_value(value)
                    ))
                })?;
                if multiplier < 0.0 || !multiplier.is_finite() {
                    return Err(invalid(format!(
                        "Invalid multiplier {} for {attacking} → {defending}.",
                        display_value(value)
                    )));
                }
                // As in the reference, later case-variant rows/columns win
                // while the display-order list keeps its first spelling.
                target.insert(key(attacking), multiplier);
            }
        }
        Ok(Self {
            types: ordered,
            damage_taken: table,
        })
    }

    /// Construct the built-in chart without going through JSON parsing.
    pub fn default_chart() -> Self {
        Self::default()
    }
}

fn field<'a>(object: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    let wanted = normalized_field(name);
    // System.Text.Json's case-insensitive property matching uses the last
    // matching property when a hand-edited file contains case variants.
    object
        .iter()
        .filter(|(candidate, _)| normalized_field(candidate) == wanted)
        .map(|(_, value)| value)
        .next_back()
}

fn normalized_field(value: &str) -> String {
    value
        .chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn parse_multiplier(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn display_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Write and sync a randomly named sibling temporary file, then atomically
/// persist it over `file`. `NamedTempFile::persist` uses `rename` on Unix and
/// `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING` on Windows, so an existing
/// destination is replaced without first truncating it. Failed writes, syncs,
/// and persists drop the temporary file (including the file returned in a
/// persist error), cleaning up the sibling. The parent directory is not synced, so this is not
/// a crash-durability guarantee.
fn atomic_write(file: &Path, contents: &str) -> Result<(), std::io::Error> {
    let parent = file
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let mut temporary = tempfile::NamedTempFile::with_suffix_in(".tmp", parent)?;
    temporary.write_all(contents.as_bytes())?;
    temporary.as_file().sync_all()?;
    temporary.persist(file).map_err(|error| error.error)?;
    Ok(())
}

impl Default for TypeChart {
    fn default() -> Self {
        let mut table: HashMap<String, HashMap<String, f64>> = HashMap::new();
        for (row_index, defending) in DEFAULT_TYPES.iter().enumerate() {
            let mut row = HashMap::new();
            for (column_index, attacking) in DEFAULT_TYPES.iter().enumerate() {
                row.insert(key(attacking), DEFAULT_ROWS[row_index][column_index]);
            }
            table.insert(key(defending), row);
        }
        Self {
            types: DEFAULT_TYPES
                .iter()
                .map(|value| (*value).to_owned())
                .collect(),
            damage_taken: table,
        }
    }
}

/// The 18 official types plus Light, Data and Sound, in display order.
pub const DEFAULT_TYPES: [&str; 21] = [
    "Bug", "Dark", "Dragon", "Electric", "Fairy", "Fighting", "Fire", "Flying", "Ghost", "Grass",
    "Ground", "Ice", "Normal", "Poison", "Psychic", "Rock", "Steel", "Water", "Light", "Data",
    "Sound",
];

// One row per defending type; columns are attacking types in DEFAULT_TYPES
// order.  This is intentionally kept as a literal table: it is part of the
// save-file compatibility contract.
const DEFAULT_ROWS: [[f64; 21]; 21] = [
    // Bug
    [
        1.0, 1.0, 1.0, 1.0, 1.0, 0.5, 2.0, 2.0, 1.0, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0, 2.0, 1.0, 1.0,
        1.0, 1.0, 1.0,
    ],
    // Dark
    [
        2.0, 0.5, 1.0, 1.0, 2.0, 2.0, 1.0, 1.0, 0.5, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0,
        2.0, 1.0, 1.0,
    ],
    // Dragon
    [
        1.0, 1.0, 2.0, 0.5, 2.0, 1.0, 0.5, 1.0, 1.0, 0.5, 1.0, 2.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.5,
        1.0, 1.0, 0.5,
    ],
    // Electric
    [
        1.0, 1.0, 1.0, 0.5, 1.0, 1.0, 1.0, 0.5, 1.0, 1.0, 2.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.5, 1.0,
        1.0, 1.0, 0.5,
    ],
    // Fairy
    [
        0.5, 0.5, 0.0, 1.0, 1.0, 0.5, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 1.0, 1.0, 2.0, 1.0,
        0.5, 1.0, 2.0,
    ],
    // Fighting
    [
        0.5, 0.5, 1.0, 1.0, 2.0, 1.0, 1.0, 2.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 0.5, 1.0, 1.0,
        1.0, 1.0, 1.0,
    ],
    // Fire
    [
        0.5, 1.0, 1.0, 1.0, 0.5, 1.0, 0.5, 1.0, 1.0, 0.5, 2.0, 0.5, 1.0, 1.0, 1.0, 2.0, 0.5, 2.0,
        1.0, 1.0, 1.0,
    ],
    // Flying
    [
        0.5, 1.0, 1.0, 2.0, 1.0, 0.5, 1.0, 1.0, 1.0, 0.5, 0.0, 2.0, 1.0, 1.0, 1.0, 2.0, 1.0, 1.0,
        1.0, 1.0, 2.0,
    ],
    // Ghost
    [
        0.5, 2.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 2.0, 1.0, 1.0, 1.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0,
        2.0, 1.0, 1.0,
    ],
    // Grass
    [
        2.0, 1.0, 1.0, 0.5, 1.0, 1.0, 2.0, 2.0, 1.0, 0.5, 0.5, 2.0, 1.0, 2.0, 1.0, 1.0, 1.0, 0.5,
        1.0, 1.0, 1.0,
    ],
    // Ground
    [
        1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 1.0, 2.0, 1.0, 0.5, 1.0, 0.5, 1.0, 2.0,
        1.0, 1.0, 1.0,
    ],
    // Ice
    [
        1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 1.0, 1.0, 1.0, 1.0, 0.5, 1.0, 1.0, 1.0, 2.0, 2.0, 1.0,
        0.5, 0.0, 0.5,
    ],
    // Normal
    [
        1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
        1.0, 1.0, 1.0,
    ],
    // Poison
    [
        0.5, 1.0, 1.0, 1.0, 0.5, 0.5, 1.0, 1.0, 1.0, 0.5, 2.0, 1.0, 1.0, 0.5, 2.0, 1.0, 1.0, 1.0,
        1.0, 1.0, 1.0,
    ],
    // Psychic
    [
        2.0, 2.0, 1.0, 1.0, 1.0, 0.5, 1.0, 1.0, 2.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.5, 1.0, 1.0, 1.0,
        1.0, 0.5, 0.5,
    ],
    // Rock
    [
        1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 0.5, 0.5, 1.0, 2.0, 2.0, 1.0, 0.5, 0.5, 1.0, 1.0, 2.0, 2.0,
        1.0, 1.0, 1.0,
    ],
    // Steel
    [
        0.5, 1.0, 0.5, 1.0, 0.5, 2.0, 2.0, 0.5, 1.0, 0.5, 2.0, 0.5, 0.5, 0.0, 0.5, 0.5, 0.5, 1.0,
        0.0, 1.0, 1.0,
    ],
    // Water
    [
        1.0, 1.0, 1.0, 2.0, 1.0, 1.0, 0.5, 1.0, 1.0, 2.0, 1.0, 0.5, 1.0, 1.0, 1.0, 1.0, 0.5, 2.0,
        1.0, 1.0, 2.0,
    ],
    // Light
    [
        1.0, 2.0, 1.0, 0.5, 0.5, 1.0, 0.5, 1.0, 2.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.5, 0.5,
        1.0, 1.0, 0.5,
    ],
    // Data
    [
        2.0, 2.0, 0.0, 1.0, 0.0, 0.0, 2.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 2.0, 0.0, 0.0, 2.0,
        2.0, 0.5, 0.0,
    ],
    // Sound
    [
        1.0, 1.0, 2.0, 2.0, 0.5, 1.0, 1.0, 0.5, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.5,
        1.0, 0.5, 1.0,
    ],
];
