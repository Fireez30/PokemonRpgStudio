//! JSON compatibility helpers for the website and desktop save formats.
//!
//! The C# application uses `System.Text.Json` with case-insensitive property
//! names, comments, trailing commas, and numbers read from strings. Serde does
//! not enable those behaviors globally, so this module provides small adapters
//! and a `json_model!` macro for the persisted models.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::borrow::Cow;

/// Deserialize a model after removing JavaScript-style comments and trailing
/// commas. Comment markers inside strings are left untouched.
pub fn from_str_lenient<T>(json: &str) -> Result<T, serde_json::Error>
where
    T: DeserializeOwned,
{
    let sanitized = sanitize_lenient_json(json);
    serde_json::from_str(&sanitized)
}

/// Serialize using the indented format used by the desktop application.
pub fn to_string_pretty<T>(value: &T) -> Result<String, serde_json::Error>
where
    T: Serialize + ?Sized,
{
    serde_json::to_string_pretty(value)
}

/// Serialize without insignificant whitespace, for large data files.
pub fn to_string_compact<T>(value: &T) -> Result<String, serde_json::Error>
where
    T: Serialize + ?Sized,
{
    serde_json::to_string(value)
}

/// Read a text file the way C# `File.ReadAllText` does: sniff a byte-order mark
/// and decode UTF-8, UTF-16 LE/BE or UTF-32 LE/BE accordingly, stripping the
/// BOM. Without a BOM the text is UTF-8. Invalid sequences are replaced with
/// U+FFFD (the reference's default UTF-8 encoding does not throw on invalid
/// bytes), so only I/O failures surface as errors. This lets save files written
/// by tools that emit a BOM or UTF-16 load the same way they do in the
/// reference application, where a plain `fs::read_to_string` would fail.
pub fn read_text_file(path: impl AsRef<std::path::Path>) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(decode_text_bytes(&bytes))
}

/// Decode a byte buffer using BOM detection, mirroring `File.ReadAllText`.
pub fn decode_text_bytes(bytes: &[u8]) -> String {
    const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
    const UTF32_LE_BOM: &[u8] = &[0xFF, 0xFE, 0x00, 0x00];
    const UTF32_BE_BOM: &[u8] = &[0x00, 0x00, 0xFE, 0xFF];
    const UTF16_LE_BOM: &[u8] = &[0xFF, 0xFE];
    const UTF16_BE_BOM: &[u8] = &[0xFE, 0xFF];

    // Check the four-byte BOMs before the two-byte ones: UTF-32 LE begins with
    // the UTF-16 LE marker.
    if let Some(rest) = bytes.strip_prefix(UTF8_BOM) {
        String::from_utf8_lossy(rest).into_owned()
    } else if let Some(rest) = bytes.strip_prefix(UTF32_LE_BOM) {
        decode_utf32(rest, true)
    } else if let Some(rest) = bytes.strip_prefix(UTF32_BE_BOM) {
        decode_utf32(rest, false)
    } else if let Some(rest) = bytes.strip_prefix(UTF16_LE_BOM) {
        decode_utf16(rest, true)
    } else if let Some(rest) = bytes.strip_prefix(UTF16_BE_BOM) {
        decode_utf16(rest, false)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| {
            if little_endian {
                u16::from_le_bytes([chunk[0], chunk[1]])
            } else {
                u16::from_be_bytes([chunk[0], chunk[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

fn decode_utf32(bytes: &[u8], little_endian: bool) -> String {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| {
            let unit = if little_endian {
                u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
            } else {
                u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
            };
            char::from_u32(unit).unwrap_or(char::REPLACEMENT_CHARACTER)
        })
        .collect()
}

/// Remove `//` and `/* ... */` comments and commas immediately before `]` or
/// `}`. Invalid JSON is otherwise left for serde_json to diagnose.
///
/// Like System.Text.Json with `JsonCommentHandling.Skip`, an unterminated
/// block comment is rejected rather than ignored: when the input ends inside
/// a `/* ... */` comment the original text is returned unchanged, so serde_json
/// reports an error (a `/` outside a string is never valid JSON, neither inside
/// the document nor as trailing content). Blanking such a comment could
/// otherwise turn a corrupt file into a valid — possibly empty — document.
/// Unterminated *line* comments remain valid, matching the reference, which
/// reads them until the end of the line or of the input.
pub fn sanitize_lenient_json(json: &str) -> Cow<'_, str> {
    if !json.contains('/') && !json.contains(',') {
        return Cow::Borrowed(json);
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum State {
        Normal,
        String,
        LineComment,
        BlockComment,
    }

    let bytes = json.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut state = State::Normal;
    let mut escaped = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match state {
            State::Normal => {
                if b == b'"' {
                    state = State::String;
                    escaped = false;
                    output.push(b);
                    i += 1;
                } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    state = State::LineComment;
                    output.extend_from_slice(b"  ");
                    i += 2;
                } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                    state = State::BlockComment;
                    output.extend_from_slice(b"  ");
                    i += 2;
                } else {
                    output.push(b);
                    i += 1;
                }
            }
            State::String => {
                output.push(b);
                i += 1;
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    state = State::Normal;
                }
            }
            State::LineComment => {
                if b == b'\n' || b == b'\r' {
                    state = State::Normal;
                    output.push(b);
                } else {
                    output.push(b' ');
                }
                i += 1;
            }
            State::BlockComment => {
                if b == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    state = State::Normal;
                    output.extend_from_slice(b"  ");
                    i += 2;
                } else {
                    if b != b'\n' && b != b'\r' {
                        output.push(b' ');
                    } else {
                        output.push(b);
                    }
                    i += 1;
                }
            }
        }
    }

    if state == State::BlockComment {
        // EOF inside a `/* ... */` comment: C# rejects the document. Hand the
        // original input to serde_json untouched so the parse fails instead of
        // silently authorizing an empty fallback document.
        return Cow::Borrowed(json);
    }

    // A second pass makes trailing-comma detection independent of comments.
    let commented = String::from_utf8(output).expect("sanitizing JSON preserves UTF-8");
    let bytes = commented.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut in_string = false;
    let mut escaped = false;
    for (i, &b) in bytes.iter().enumerate() {
        if in_string {
            output.push(b);
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        if b == b'"' {
            in_string = true;
            escaped = false;
            output.push(b);
            continue;
        }
        if b == b',' {
            let mut next = i + 1;
            while next < bytes.len() && bytes[next].is_ascii_whitespace() {
                next += 1;
            }
            if next < bytes.len() && (bytes[next] == b']' || bytes[next] == b'}') {
                output.push(b' ');
                continue;
            }
        }
        output.push(b);
    }

    let sanitized = String::from_utf8(output).expect("sanitizing JSON preserves UTF-8");
    if sanitized == json {
        Cow::Borrowed(json)
    } else {
        Cow::Owned(sanitized)
    }
}

/// Match a property name the way System.Text.Json does with
/// `PropertyNameCaseInsensitive = true`: case-insensitive but otherwise
/// ordinal. Separators are significant, so `pokemonName` and `pokemon_name`
/// are different keys and `PokemonLevel` does not match `pokemon_level`.
/// Keys that match no known property keep their original spelling and fall
/// through to extension data instead of collapsing onto a known field.
fn normalized_key(key: &str) -> String {
    key.chars().flat_map(char::to_lowercase).collect()
}

/// Canonicalize only the current object. Nested models canonicalize themselves
/// when deserialize, and unknown object values are never recursively rewritten.
///
/// Matching is case-insensitive only (see `normalized_key`), mirroring
/// System.Text.Json. A key that matches no known property is left untouched so
/// it is captured by the model's flattened extension data. When several keys
/// differ only by case and map to the same property, the last one in document
/// order wins (serde_json is built with `preserve_order`), matching the
/// reference's behavior for case-insensitive duplicates.
#[doc(hidden)]
pub fn canonicalize_keys(value: Value, known_keys: &[&str]) -> Value {
    let Value::Object(object) = value else {
        return value;
    };
    let known: Vec<(String, &str)> = known_keys
        .iter()
        .filter(|key| !key.is_empty())
        .map(|key| (normalized_key(key), *key))
        .collect();
    let mut result = serde_json::Map::with_capacity(object.len());
    for (key, value) in object {
        let normalized = normalized_key(&key);
        let canonical = known
            .iter()
            .find(|(candidate, _)| candidate == &normalized)
            .map(|(_, canonical)| *canonical)
            .unwrap_or(&key);
        result.insert(canonical.to_owned(), value);
    }
    Value::Object(result)
}

/// Defines a serializable model with defaults and case-insensitive JSON keys.
///
/// Each field supplies its serde attributes, canonical key, and default value.
/// The private helper used for deserialization defaults missing fields from the
/// same expressions as the public model. A key of `""` is used for flattened
/// extension-data fields, which do not have a JSON property name of their own.
macro_rules! json_model {
    (
        $(#[$struct_meta:meta])*
        pub struct $name:ident {
            $(
                $(#[$field_meta:meta])*
                pub $field:ident : $ty:ty => $key:literal = $default:expr
            ),* $(,)?
        }
    ) => {
        $(#[$struct_meta])*
        #[derive(Clone, Debug, PartialEq, serde::Serialize)]
        pub struct $name {
            $(
                $(#[$field_meta])*
                pub $field: $ty
            ),*
        }

        impl Default for $name {
            fn default() -> Self {
                Self {
                    $($field: $default),*
                }
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                #[derive(serde::Deserialize)]
                #[serde(default)]
                struct Helper {
                    $(
                        $(#[$field_meta])*
                        $field: $ty
                    ),*
                }

                impl Default for Helper {
                    fn default() -> Self {
                        Self {
                            $($field: $default),*
                        }
                    }
                }

                let value = <serde_json::Value as serde::Deserialize>::deserialize(deserializer)?;
                let value = $crate::json::canonicalize_keys(value, &[$($key),*]);
                let helper: Helper = serde_json::from_value(value).map_err(serde::de::Error::custom)?;
                Ok(Self {
                    $($field: helper.$field),*
                })
            }
        }
    };
}

pub(crate) use json_model;

/// Treat JSON null like a missing value for a non-optional model field.
pub fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Deserialize an array while discarding null entries, as the C# normalizers
/// do for hand-edited shop, wiki, and whiteboard files.
pub mod vec_ignore_null {
    use super::*;

    pub fn serialize<S, T>(values: &[T], serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
        T: Serialize,
    {
        values.serialize(serializer)
    }

    pub fn deserialize<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
    where
        D: Deserializer<'de>,
        T: DeserializeOwned,
    {
        let value = Option::<Value>::deserialize(deserializer)?;
        match value {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(values)) => values
                .into_iter()
                .filter(|value| !value.is_null())
                .map(|value| serde_json::from_value(value).map_err(serde::de::Error::custom))
                .collect(),
            Some(other) => Err(serde::de::Error::custom(format!(
                "expected an array, got {other}"
            ))),
        }
    }
}

/// Optional-array variant that preserves None for a missing/null property and
/// discards null entries inside a present array.
pub mod option_vec_ignore_null {
    use super::*;

    pub fn serialize<S, T>(values: &Option<Vec<T>>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
        T: Serialize,
    {
        match values {
            Some(values) => values.serialize(serializer),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D, T>(deserializer: D) -> Result<Option<Vec<T>>, D::Error>
    where
        D: Deserializer<'de>,
        T: DeserializeOwned,
    {
        let value = Option::<Value>::deserialize(deserializer)?;
        match value {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Array(values)) => values
                .into_iter()
                .filter(|value| !value.is_null())
                .map(|value| serde_json::from_value(value).map_err(serde::de::Error::custom))
                .collect::<Result<Vec<_>, _>>()
                .map(Some),
            Some(other) => Err(serde::de::Error::custom(format!(
                "expected an array, got {other}"
            ))),
        }
    }
}

/// Flexible scalar conversions used by the original data files.
pub mod flexible {
    use super::*;
    use std::str::FromStr;

    fn number_to_i32(number: &serde_json::Number) -> i32 {
        if let Some(value) = number.as_i64() {
            return value as i32;
        }
        if let Some(value) = number.as_u64() {
            return value as i32;
        }
        number.as_f64().map(round_to_i32).unwrap_or(0)
    }

    fn round_to_i32(value: f64) -> i32 {
        if value.is_nan() {
            0
        } else {
            value.round_ties_even() as i32
        }
    }

    fn parse_i32(text: &str) -> i32 {
        let text = text.trim();
        if let Ok(value) = text.parse::<i32>() {
            return value;
        }
        text.parse::<f64>().map(round_to_i32).unwrap_or(0)
    }

    fn parse_f64(text: &str) -> Option<f64> {
        text.trim().parse::<f64>().ok()
    }

    fn value_to_i32(value: Value) -> i32 {
        match value {
            Value::Number(number) => number_to_i32(&number),
            Value::String(text) => parse_i32(&text),
            _ => 0,
        }
    }

    fn value_to_f64(value: Value) -> f64 {
        match value {
            Value::Number(number) => number.as_f64().unwrap_or(0.0),
            Value::String(text) => parse_f64(&text).unwrap_or(0.0),
            _ => 0.0,
        }
    }

    fn value_to_optional_f64(value: Value) -> Option<f64> {
        match value {
            Value::Number(number) => number.as_f64(),
            Value::String(text) => parse_f64(&text),
            _ => None,
        }
    }

    fn finite_f64<S>(value: f64, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if value.is_finite() {
            serializer.serialize_f64(value)
        } else {
            Err(serde::ser::Error::custom(
                "non-finite doubles cannot be written as JSON numbers",
            ))
        }
    }

    /// A string or an array, always written as an array of strings.
    pub mod string_or_list {
        use super::*;

        fn element_to_string(value: Value) -> Option<String> {
            match value {
                Value::Null => None,
                Value::String(text) => Some(text),
                Value::Bool(value) => Some(if value { "True" } else { "False" }.to_owned()),
                other => Some(other.to_string()),
            }
        }

        pub fn from_value(value: Value) -> Vec<String> {
            match value {
                Value::Null => Vec::new(),
                Value::String(text) => {
                    if text.trim().is_empty() {
                        Vec::new()
                    } else {
                        vec![text]
                    }
                }
                Value::Array(values) => values.into_iter().filter_map(element_to_string).collect(),
                other => element_to_string(other).into_iter().collect(),
            }
        }

        pub fn serialize<S>(values: &[String], serializer: S) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            values.serialize(serializer)
        }

        pub fn deserialize<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
        where
            D: Deserializer<'de>,
        {
            Ok(from_value(Value::deserialize(deserializer)?))
        }
    }

    /// Nullable learnset types: null becomes an present-but-empty list, while
    /// a missing property remains None and is omitted when writing.
    pub mod option_string_or_list {
        use super::*;

        pub fn serialize<S>(values: &Option<Vec<String>>, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            match values {
                Some(values) => values.serialize(serializer),
                None => serializer.serialize_none(),
            }
        }

        pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<Vec<String>>, D::Error>
        where
            D: Deserializer<'de>,
        {
            Ok(Some(string_or_list::from_value(Value::deserialize(
                deserializer,
            )?)))
        }
    }

    /// Move names from either strings or legacy full move objects.
    pub mod move_name_list {
        use super::*;

        pub fn from_value(value: Value) -> Vec<String> {
            let Value::Array(values) = value else {
                return Vec::new();
            };
            let mut names = Vec::new();
            for value in values {
                match value {
                    Value::String(name) if !name.is_empty() => names.push(name.trim().to_owned()),
                    Value::Object(object) => {
                        // The reference MoveNameListConverter reads the legacy
                        // object via JsonElement.TryGetProperty("name"), which
                        // is ordinal and case-sensitive: only an exact "name"
                        // key counts, so {"Name": ...} is not a legacy move.
                        let name = object.iter().find_map(|(key, value)| {
                            if key == "name" {
                                match value {
                                    Value::String(name) if !name.is_empty() => {
                                        Some(name.trim().to_owned())
                                    }
                                    _ => None,
                                }
                            } else {
                                None
                            }
                        });
                        if let Some(name) = name {
                            names.push(name);
                        }
                    }
                    _ => {}
                }
            }
            names
        }

        pub fn serialize<S>(values: &[String], serializer: S) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            values.serialize(serializer)
        }

        pub fn deserialize<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
        where
            D: Deserializer<'de>,
        {
            Ok(from_value(Value::deserialize(deserializer)?))
        }
    }

    pub mod i32 {
        use super::*;

        pub fn from_value(value: Value) -> i32 {
            value_to_i32(value)
        }

        pub fn serialize<S>(value: &i32, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            serializer.serialize_i32(*value)
        }

        pub fn deserialize<'de, D>(deserializer: D) -> Result<i32, D::Error>
        where
            D: Deserializer<'de>,
        {
            Ok(from_value(Value::deserialize(deserializer)?))
        }
    }

    /// Nullable integer handling for play-state fields under the original
    /// global AllowReadingFromString option.
    pub mod option_i32 {
        use super::*;

        pub fn from_value(value: Value) -> Option<std::primitive::i32> {
            match value {
                Value::Null => None,
                Value::Number(_) | Value::String(_) => Some(value_to_i32(value)),
                _ => None,
            }
        }

        pub fn serialize<S>(
            value: &Option<std::primitive::i32>,
            serializer: S,
        ) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            match value {
                Some(value) => serializer.serialize_i32(*value),
                None => serializer.serialize_none(),
            }
        }

        pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<std::primitive::i32>, D::Error>
        where
            D: Deserializer<'de>,
        {
            Ok(from_value(Value::deserialize(deserializer)?))
        }
    }

    /// String-keyed integer map with the same numeric-string support as the
    /// original global JsonSerializerOptions.
    pub mod i32_map {
        use super::*;
        use std::collections::BTreeMap;

        pub fn serialize<S>(
            values: &BTreeMap<String, std::primitive::i32>,
            serializer: S,
        ) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            values.serialize(serializer)
        }

        pub fn deserialize<'de, D>(
            deserializer: D,
        ) -> Result<BTreeMap<String, std::primitive::i32>, D::Error>
        where
            D: Deserializer<'de>,
        {
            let value = Option::<Value>::deserialize(deserializer)?;
            match value {
                None | Some(Value::Null) => Ok(BTreeMap::new()),
                Some(Value::Object(values)) => Ok(values
                    .into_iter()
                    .map(|(key, value)| (key, value_to_i32(value)))
                    .collect()),
                Some(other) => Err(serde::de::Error::custom(format!(
                    "expected an integer map, got {other}"
                ))),
            }
        }
    }

    pub mod f64 {
        use super::*;

        pub fn from_value(value: Value) -> f64 {
            value_to_f64(value)
        }

        pub fn serialize<S>(value: &f64, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            finite_f64(*value, serializer)
        }

        pub fn deserialize<'de, D>(deserializer: D) -> Result<f64, D::Error>
        where
            D: Deserializer<'de>,
        {
            Ok(from_value(Value::deserialize(deserializer)?))
        }
    }

    pub mod option_f64 {
        use super::*;

        pub fn from_value(value: Value) -> Option<f64> {
            value_to_optional_f64(value)
        }

        pub fn serialize<S>(value: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            match value {
                Some(value) => finite_f64(*value, serializer),
                None => serializer.serialize_str(""),
            }
        }

        pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<f64>, D::Error>
        where
            D: Deserializer<'de>,
        {
            Ok(from_value(Value::deserialize(deserializer)?))
        }
    }

    /// Read any JSON value as a string. Numbers and booleans use their JSON
    /// spelling; null remains None.
    pub mod any_to_string {
        use super::*;

        pub fn from_value(value: Value) -> Option<String> {
            match value {
                Value::Null => None,
                Value::String(text) => Some(text),
                Value::Bool(value) => Some(value.to_string()),
                other => Some(other.to_string()),
            }
        }

        pub fn serialize<S>(value: &Option<String>, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            match value {
                Some(value) => serializer.serialize_str(value),
                None => serializer.serialize_none(),
            }
        }

        pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
        where
            D: Deserializer<'de>,
        {
            Ok(from_value(Value::deserialize(deserializer)?))
        }
    }

    /// Team levels accept strings or numbers and write numeric text as a JSON
    /// number whenever possible.
    pub mod level_string {
        use super::*;

        pub fn from_value(value: Value) -> String {
            match value {
                Value::String(text) => text,
                Value::Number(number) => number.to_string(),
                Value::Null => String::new(),
                _ => String::new(),
            }
        }

        pub fn serialize<S>(value: &str, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            let text = value.trim();
            if let Ok(integer) = text.parse::<i32>() {
                return serializer.serialize_i32(integer);
            }
            if let Ok(double) = text.parse::<f64>()
                && double.is_finite()
            {
                return serializer.serialize_f64(double);
            }
            serializer.serialize_str(value)
        }

        pub fn deserialize<'de, D>(deserializer: D) -> Result<String, D::Error>
        where
            D: Deserializer<'de>,
        {
            Ok(from_value(Value::deserialize(deserializer)?))
        }
    }

    /// A decimal represented as a JSON number, never as a JSON string.
    ///
    /// Matches System.Text.Json reading a non-nullable `decimal` under the
    /// global `AllowReadingFromString`: numbers (including exponent notation
    /// such as `1e2`, which `Utf8JsonReader.GetDecimal` accepts) and numeric
    /// strings are read exactly, while null, booleans and other shapes are
    /// rejected instead of being defaulted.
    pub mod decimal_number {
        use super::*;
        use rust_decimal::Decimal;

        fn parse_decimal(text: &str) -> Result<Decimal, String> {
            // `Decimal::from_str` handles plain notation; exponent notation
            // (`1e2`, `1.5E-3`) is parsed by `from_scientific`. Both keep full
            // decimal precision (no f64 round-trip).
            Decimal::from_str(text)
                .or_else(|_| Decimal::from_scientific(text))
                .map_err(|error| error.to_string())
        }

        pub fn from_value(value: Value) -> Result<Decimal, String> {
            match value {
                Value::Number(number) => parse_decimal(&number.to_string()),
                Value::String(text) => parse_decimal(text.trim()),
                Value::Null => Err("expected a decimal number, got null".to_owned()),
                other => Err(format!("expected a decimal number, got {other}")),
            }
        }

        pub fn serialize<S>(value: &Decimal, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            let number = serde_json::Number::from_str(&value.to_string())
                .map_err(serde::ser::Error::custom)?;
            number.serialize(serializer)
        }

        pub fn deserialize<'de, D>(deserializer: D) -> Result<Decimal, D::Error>
        where
            D: Deserializer<'de>,
        {
            from_value(Value::deserialize(deserializer)?).map_err(serde::de::Error::custom)
        }
    }
}

/// Strict scalar conversions for fields that carry NO explicit converter in the
/// C# models, where only the global `NumberHandling.AllowReadingFromString`
/// applies. Unlike the `flexible` adapters (which round and default, matching
/// the fields explicitly marked `FlexibleIntConverter`), these reject
/// fractional numbers, booleans, null (for non-nullable targets) and
/// out-of-range values, because System.Text.Json throws for those instead of
/// silently coercing them.
pub mod strict {
    use super::*;
    use std::collections::BTreeMap;

    fn number_to_i32(number: &serde_json::Number) -> Result<std::primitive::i32, String> {
        // Textual integer only, mirroring Utf8JsonReader.TryGetInt32: a
        // fractional or exponent form is rejected rather than rounded, and an
        // out-of-range value is rejected rather than wrapped.
        if let Some(value) = number.as_i64() {
            return std::primitive::i32::try_from(value)
                .map_err(|_| format!("integer {value} is out of range"));
        }
        if let Some(value) = number.as_u64() {
            return std::primitive::i32::try_from(value)
                .map_err(|_| format!("integer {value} is out of range"));
        }
        Err(format!("expected an integer, got {number}"))
    }

    fn value_to_i32(value: Value) -> Result<std::primitive::i32, String> {
        match value {
            Value::Number(number) => number_to_i32(&number),
            Value::String(text) => text
                .trim()
                .parse::<std::primitive::i32>()
                .map_err(|_| format!("expected an integer, got {text:?}")),
            other => Err(format!("expected an integer, got {other}")),
        }
    }

    /// A non-nullable 32-bit integer (C# `int` under AllowReadingFromString).
    pub mod i32 {
        use super::*;

        pub fn serialize<S>(value: &std::primitive::i32, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            serializer.serialize_i32(*value)
        }

        pub fn deserialize<'de, D>(deserializer: D) -> Result<std::primitive::i32, D::Error>
        where
            D: Deserializer<'de>,
        {
            value_to_i32(Value::deserialize(deserializer)?).map_err(serde::de::Error::custom)
        }
    }

    /// A nullable 32-bit integer (C# `int?`): null stays `None`, but fractional
    /// numbers, booleans and out-of-range values are still rejected.
    pub mod option_i32 {
        use super::*;

        pub fn serialize<S>(
            value: &Option<std::primitive::i32>,
            serializer: S,
        ) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            match value {
                Some(value) => serializer.serialize_i32(*value),
                None => serializer.serialize_none(),
            }
        }

        pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<std::primitive::i32>, D::Error>
        where
            D: Deserializer<'de>,
        {
            match Value::deserialize(deserializer)? {
                Value::Null => Ok(None),
                value @ (Value::Number(_) | Value::String(_)) => value_to_i32(value)
                    .map(Some)
                    .map_err(serde::de::Error::custom),
                other => Err(serde::de::Error::custom(format!(
                    "expected an integer, got {other}"
                ))),
            }
        }
    }

    /// A string-keyed integer map (C# `Dictionary<string, int>`): integer
    /// numbers and numeric strings are read, but fractional, boolean and null
    /// values are rejected.
    pub mod i32_map {
        use super::*;

        pub fn serialize<S>(
            values: &BTreeMap<String, std::primitive::i32>,
            serializer: S,
        ) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            values.serialize(serializer)
        }

        pub fn deserialize<'de, D>(
            deserializer: D,
        ) -> Result<BTreeMap<String, std::primitive::i32>, D::Error>
        where
            D: Deserializer<'de>,
        {
            let value = Option::<Value>::deserialize(deserializer)?;
            match value {
                None | Some(Value::Null) => Ok(BTreeMap::new()),
                Some(Value::Object(values)) => values
                    .into_iter()
                    .map(|(key, value)| {
                        value_to_i32(value)
                            .map(|value| (key, value))
                            .map_err(serde::de::Error::custom)
                    })
                    .collect(),
                Some(other) => Err(serde::de::Error::custom(format!(
                    "expected an integer map, got {other}"
                ))),
            }
        }
    }
}

/// `DateTimeOffset`-compatible RFC3339 timestamps. UTC is always emitted with
/// a numeric `+00:00` offset (never `Z`) and at most seven fractional digits,
/// with trailing fractional zeros omitted like System.Text.Json. Reading also
/// accepts `Z` and numeric offsets.
///
/// Offsets are normalized to UTC because the public models and StoredRecord
/// trait use `DateTime<Utc>`; this intentionally does not preserve the
/// original offset the way a C# `DateTimeOffset` would (a known, deliberate
/// difference — see timestamp_compatibility tests). An explicit JSON null is
/// rejected, matching the non-nullable C# `DateTimeOffset` (previously it
/// silently became the epoch).
pub mod datetime_offset {
    use super::*;
    use chrono::{DateTime, Utc};

    pub fn format(value: &DateTime<Utc>) -> String {
        let mut output = value.format("%Y-%m-%dT%H:%M:%S").to_string();
        // DateTimeOffset has 100 ns tick precision. Truncating nanoseconds to
        // ticks also prevents chrono from emitting eight or nine digits.
        let ticks = value.timestamp_subsec_nanos() / 100;
        if ticks != 0 {
            let digits = format!("{ticks:07}");
            output.push('.');
            output.push_str(digits.trim_end_matches('0'));
        }
        output.push_str("+00:00");
        output
    }

    pub fn serialize<S>(value: &DateTime<Utc>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&format(value))
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<DateTime<Utc>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let text = Option::<String>::deserialize(deserializer)?;
        let Some(text) = text else {
            // A non-nullable C# DateTimeOffset rejects an explicit null.
            return Err(serde::de::Error::custom(
                "invalid DateTimeOffset 'null': timestamp cannot be null",
            ));
        };
        DateTime::parse_from_rfc3339(&text)
            .map(|value| value.with_timezone(&Utc))
            .map_err(|error| {
                serde::de::Error::custom(format!("invalid DateTimeOffset '{text}': {error}"))
            })
    }
}

/// Serde adapter for experience, including its deserialization clamp.
pub mod experience {
    use super::*;

    pub fn serialize<S>(value: &i32, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_i32(*value)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<i32, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = flexible::i32::from_value(Value::deserialize(deserializer)?);
        Ok(value.clamp(0, crate::rules::sheet::MAX_EXPERIENCE))
    }
}

/// Serde adapter for loyalty, including its deserialization clamp.
pub mod loyalty {
    use super::*;

    pub fn serialize<S>(value: &i32, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_i32(*value)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<i32, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = flexible::i32::from_value(Value::deserialize(deserializer)?);
        Ok(value.clamp(
            crate::rules::sheet::MIN_LOYALTY,
            crate::rules::sheet::MAX_LOYALTY,
        ))
    }
}
