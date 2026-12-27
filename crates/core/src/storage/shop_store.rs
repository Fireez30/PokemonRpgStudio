//! Shop persistence and the versioned, picture-embedding exchange format.

use super::StorageError;
use super::common::{
    atomic_write, backup_broken_copy, delete_unused_images, image_path, import_image, json_error,
    read_error, save_image_bytes,
};
use crate::json::json_model;
use crate::models::{Shop, ShopBook, ShopItem};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

mod optional_decimal {
    use super::*;
    use serde::{Deserializer, Serializer};
    use serde_json::Value;

    pub fn serialize<S>(value: &Option<Decimal>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match value {
            Some(value) => crate::json::flexible::decimal_number::serialize(value, serializer),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<Decimal>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = <Option<Value> as serde::Deserialize>::deserialize(deserializer)?;
        match value {
            None | Some(Value::Null) => Ok(None),
            Some(value @ (Value::Number(_) | Value::String(_))) => {
                crate::json::flexible::decimal_number::from_value(value)
                    .map(Some)
                    .map_err(serde::de::Error::custom)
            }
            Some(other) => Err(serde::de::Error::custom(format!(
                "expected a decimal number, got {other}"
            ))),
        }
    }
}

// These import DTOs intentionally have no Id: every imported shop receives a
// fresh id. Nullable quantity/price distinguish missing values from zero.
json_model! {
    pub struct ImportedShop {
        #[serde(rename = "Name", deserialize_with = "crate::json::null_default")]
        pub name: Option<String> => "Name" = None,
        #[serde(rename = "Items", deserialize_with = "crate::json::null_default")]
        pub items: Option<Vec<Option<ImportedItem>>> => "Items" = None
    }
}

json_model! {
    pub struct ImportedItem {
        #[serde(rename = "Name", deserialize_with = "crate::json::null_default")]
        pub name: Option<String> => "Name" = None,
        #[serde(rename = "Quantity", with = "optional_decimal")]
        pub quantity: Option<Decimal> => "Quantity" = None,
        #[serde(rename = "Price", with = "optional_decimal")]
        pub price: Option<Decimal> => "Price" = None,
        #[serde(rename = "Picture", deserialize_with = "crate::json::null_default")]
        pub picture: Option<String> => "Picture" = None,
        #[serde(rename = "Effect", deserialize_with = "crate::json::null_default")]
        pub effect: Option<String> => "Effect" = None
    }
}

#[derive(Serialize)]
struct ExportFile {
    #[serde(rename = "Format")]
    format: &'static str,
    #[serde(rename = "Version")]
    version: i32,
    #[serde(rename = "Shops")]
    shops: Vec<Shop>,
}

#[derive(Clone, Debug)]
pub struct ShopStore {
    directory: PathBuf,
}

impl ShopStore {
    pub const EXPORT_FORMAT: &'static str = "pokemon-rpg-studio/shops";

    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn images_directory(&self) -> PathBuf {
        self.directory.join("images")
    }

    pub fn shops_file(&self) -> PathBuf {
        self.directory.join("shops.json")
    }

    /// Load and normalize shops, distinguishing a missing file from a corrupt
    /// or unreadable one. A missing `shops.json` returns the normalized
    /// default book. An existing file that cannot be read or parsed is copied
    /// to `shops.json.broken` on a best-effort basis and returned as `Err`
    /// annotated with the path — never as a fallback empty success. Reading
    /// goes through the BOM-aware text decoder. Unlike [`ShopStore::load`], a
    /// valid file is normalized in memory only and is never rewritten, and no
    /// image cleanup is performed; callers must only call
    /// [`ShopStore::delete_unused_images`] after a successful checked load.
    pub fn load_checked(&self) -> Result<ShopBook, StorageError> {
        let file = self.shops_file();
        let text = match crate::json::read_text_file(&file) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(ShopBook::default().normalized());
            }
            Err(error) => {
                backup_broken_copy(&file);
                return Err(read_error(&file, error));
            }
        };
        ShopBook::from_json(&text).map_err(|error| {
            backup_broken_copy(&file);
            json_error(&file, error)
        })
    }

    /// Load and normalize shops, collapsing any read or parse failure into
    /// the normalized default book, as the reference application does. The
    /// checked load has already copied a corrupt file to `shops.json.broken`
    /// best-effort. Unlike [`ShopStore::load_checked`], a valid file whose
    /// normalization changes the text (for example a v1 file) is rewritten
    /// when possible; a read-only folder is upgraded at the next explicit
    /// save. This compatibility wrapper must not be used to authorize image
    /// cleanup; use [`ShopStore::load_checked`] for that.
    pub fn load(&self) -> ShopBook {
        let file = self.shops_file();
        match self.load_checked() {
            Ok(book) => {
                if file.is_file()
                    && let Ok(text) = crate::json::read_text_file(&file)
                    && let Ok(current) = book.to_json()
                    && current != text
                {
                    let _ = self.save(&book);
                }
                book
            }
            Err(_) => ShopBook::default().normalized(),
        }
    }

    pub fn save(&self, book: &ShopBook) -> Result<(), StorageError> {
        atomic_write(&self.shops_file(), &book.to_json()?)
    }

    pub fn import_image(&self, source_file: impl AsRef<Path>) -> Result<String, StorageError> {
        import_image(&self.images_directory(), source_file.as_ref())
    }

    pub fn image_path(&self, file_name: &str) -> Option<PathBuf> {
        image_path(&self.images_directory(), file_name)
    }

    pub fn image_path_opt(&self, file_name: Option<&str>) -> Option<PathBuf> {
        file_name.and_then(|name| self.image_path(name))
    }

    pub fn delete_unused_images(&self, book: &ShopBook) -> Result<(), StorageError> {
        delete_unused_images(
            &self.images_directory(),
            book.all_items().map(|item| item.picture.as_deref()),
        )
    }

    /// Export shops with pictures embedded as data URIs. The source models are
    /// not mutated. The wrapper is `Format = pokemon-rpg-studio/shops`,
    /// `Version = 2`, and a root `Shops` array.
    pub fn export(&self, shops: &[Shop]) -> Result<String, StorageError> {
        let mut exported = Vec::with_capacity(shops.len());
        for shop in shops {
            let mut copy = shop.clone();
            for item in &mut copy.items {
                let picture = item.picture.clone();
                item.picture = self.picture_to_data_uri(picture.as_deref())?;
            }
            exported.push(copy);
        }
        let payload = ExportFile {
            format: Self::EXPORT_FORMAT,
            version: ShopBook::CURRENT_VERSION,
            shops: exported,
        };
        Ok(crate::json::to_string_pretty(&payload)?)
    }

    pub fn export_book(&self, book: &ShopBook) -> Result<String, StorageError> {
        self.export(&book.shops)
    }

    fn picture_to_data_uri(&self, file_name: Option<&str>) -> Result<Option<String>, StorageError> {
        let Some(path) = file_name.and_then(|name| self.image_path(name)) else {
            return Ok(None);
        };
        if !path.is_file() {
            return Ok(None);
        }
        let mime = mime_by_extension(&path).unwrap_or("application/octet-stream");
        let bytes = fs::read(path)?;
        Ok(Some(format!("data:{mime};base64,{}", BASE64.encode(bytes))))
    }

    /// Import any of the supported root shapes. Invalid picture imports are
    /// reported in `warnings` and leave the otherwise valid item in place.
    pub fn import(
        &self,
        json: &str,
        fallback_name: &str,
        base_directory: Option<&Path>,
        warnings: &mut Vec<String>,
    ) -> Result<Vec<Shop>, StorageError> {
        let root: serde_json::Value = crate::json::from_str_lenient(json)?;
        if root.is_null() {
            return Err(StorageError::InvalidImport("Empty file.".to_owned()));
        }

        let sources: Vec<Option<ImportedShop>> = match root {
            serde_json::Value::Array(array) => {
                let are_shops = !array.is_empty()
                    && array.iter().all(|node| {
                        node.as_object().is_some_and(|object| {
                            get(object, "items").is_some_and(serde_json::Value::is_array)
                        })
                    });
                if are_shops {
                    deserialize(serde_json::Value::Array(array))?
                } else {
                    let items = deserialize(serde_json::Value::Array(array))?;
                    vec![Some(ImportedShop {
                        name: None,
                        items: Some(items),
                    })]
                }
            }
            serde_json::Value::Object(object)
                if get(&object, "shops").is_some_and(serde_json::Value::is_array) =>
            {
                let list = get(&object, "shops").expect("matched above").clone();
                deserialize(list)?
            }
            serde_json::Value::Object(object)
                if get(&object, "items").is_some_and(serde_json::Value::is_array) =>
            {
                vec![Some(deserialize(serde_json::Value::Object(object))?)]
            }
            _ => {
                return Err(StorageError::InvalidImport(
                    "No shops or items found in this file.".to_owned(),
                ));
            }
        };

        let mut result = Vec::new();
        for source in sources.into_iter().flatten() {
            let ImportedShop { name, items } = source;
            let name = match name.as_deref().map(str::trim) {
                Some("") | None => fallback_name.to_owned(),
                Some(name) => name.to_owned(),
            };
            let mut shop = Shop {
                name,
                ..Shop::default()
            };

            for (index, item) in items.unwrap_or_default().into_iter().enumerate() {
                let location = format!("{}, item {}", shop.display_name(), index + 1);
                let Some(item) = item else {
                    continue;
                };
                let ImportedItem {
                    name,
                    quantity,
                    price,
                    picture,
                    effect,
                } = item;
                let item_name = name.as_deref().map(str::trim).unwrap_or("");
                let mut missing = Vec::new();
                if item_name.is_empty() {
                    missing.push("name");
                }
                if quantity.is_none() {
                    missing.push("quantity");
                }
                if price.is_none() {
                    missing.push("price");
                }
                if !missing.is_empty() {
                    let named = if item_name.is_empty() {
                        String::new()
                    } else {
                        format!(" ({item_name})")
                    };
                    warnings.push(format!(
                        "{location}{named}: skipped, missing {}.",
                        missing.join(", ")
                    ));
                    continue;
                }

                let imported_picture =
                    match picture.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
                        Some(picture) => match self.import_picture(picture, base_directory) {
                            Ok(picture) => Some(picture),
                            Err(error) => {
                                warnings.push(format!(
                                    "{location} ({item_name}): picture not imported ({error})."
                                ));
                                None
                            }
                        },
                        None => None,
                    };
                let quantity = quantity.expect("required quantity checked above");
                let price = price.expect("required price checked above");
                shop.items.push(ShopItem {
                    name: item_name.to_owned(),
                    quantity: import_quantity(quantity),
                    price: price.max(Decimal::ZERO),
                    picture: imported_picture,
                    effect: effect.unwrap_or_default().trim().to_owned(),
                });
            }
            result.push(shop);
        }
        Ok(result)
    }

    fn import_picture(
        &self,
        picture: &str,
        base_directory: Option<&Path>,
    ) -> Result<String, StorageError> {
        if picture
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:"))
        {
            return self.import_data_uri(picture);
        }
        self.import_file_picture(picture, base_directory)
    }

    fn import_data_uri(&self, picture: &str) -> Result<String, StorageError> {
        let comma = picture
            .find(',')
            .ok_or_else(|| StorageError::InvalidImport("unsupported data URI".to_owned()))?;
        let header = &picture[..comma];
        if !header.to_ascii_lowercase().ends_with(";base64") {
            return Err(StorageError::InvalidImport(
                "unsupported data URI".to_owned(),
            ));
        }
        let mime = picture[5..comma].split(';').next().unwrap_or("");
        let extension = extension_for_mime(mime);
        // Convert.FromBase64String ignores ASCII whitespace.
        let encoded: Vec<u8> = picture[comma + 1..]
            .bytes()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect();
        let bytes = BASE64.decode(encoded)?;
        save_image_bytes(&self.images_directory(), &bytes, extension)
    }

    fn import_file_picture(
        &self,
        picture: &str,
        base_directory: Option<&Path>,
    ) -> Result<String, StorageError> {
        let base_directory = base_directory.ok_or_else(|| {
            StorageError::InvalidImport("file pictures need the shop file's folder".to_owned())
        })?;
        // Treat both separator styles as separators on every host. This keeps
        // crafted Windows traversal paths safe when imported on Unix.
        let portable = picture.replace('\\', "/");
        let picture_path = Path::new(&portable);
        if mime_by_extension(picture_path).is_none() {
            return Err(StorageError::InvalidImport("not an image file".to_owned()));
        }

        let root = fs::canonicalize(base_directory)?;
        let joined = if picture_path.is_absolute() {
            picture_path.to_path_buf()
        } else {
            root.join(picture_path)
        };
        let mut path = normalize_lexical(&joined);
        if !path.is_file() && is_bare_file_name(picture_path) {
            // A shops.json copied from another computer keeps pictures in the
            // adjacent images folder.
            path = normalize_lexical(&root.join("images").join(picture_path));
        }
        if !is_inside(&path, &root) {
            return Err(StorageError::InvalidImport(
                "picture outside the shop file's folder".to_owned(),
            ));
        }
        if !path.is_file() {
            return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "file not found").into());
        }

        // Lexical `..` checks alone would allow an in-folder symlink to expose
        // an arbitrary external file. Resolve the existing file as a second
        // confinement check, but retain the original name for its extension.
        let canonical = fs::canonicalize(&path)?;
        if !is_inside(&canonical, &root) {
            return Err(StorageError::InvalidImport(
                "picture outside the shop file's folder".to_owned(),
            ));
        }
        self.import_image(&path)
    }
}

fn deserialize<T: DeserializeOwned>(value: serde_json::Value) -> Result<T, StorageError> {
    Ok(serde_json::from_value(value)?)
}

fn get<'a>(
    object: &'a serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> Option<&'a serde_json::Value> {
    object
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value)
}

fn import_quantity(quantity: Decimal) -> i32 {
    quantity
        .floor()
        .max(Decimal::ZERO)
        .min(Decimal::from(i32::MAX))
        .to_i32()
        .unwrap_or(0)
}

fn mime_by_extension(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_string_lossy().to_lowercase();
    match extension.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

fn extension_for_mime(mime: &str) -> &'static str {
    if mime.eq_ignore_ascii_case("image/png") {
        ".png"
    } else if mime.eq_ignore_ascii_case("image/jpeg") {
        ".jpg"
    } else if mime.eq_ignore_ascii_case("image/webp") {
        ".webp"
    } else if mime.eq_ignore_ascii_case("image/bmp") {
        ".bmp"
    } else if mime.eq_ignore_ascii_case("image/gif") {
        ".gif"
    } else {
        ".png"
    }
}

fn is_bare_file_name(path: &Path) -> bool {
    let mut components = path.components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

/// Lexically resolve `.` and `..` without requiring the path to exist.
fn normalize_lexical(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => result.push(prefix.as_os_str()),
            Component::RootDir => result.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            Component::Normal(value) => result.push(value),
        }
    }
    result
}

/// Component-aware confinement; unlike a raw string prefix this rejects a
/// sibling such as `shop-files-evil` when the root is `shop-files`.
fn is_inside(path: &Path, root: &Path) -> bool {
    let mut path_components = path.components();
    let mut root_components = root.components();
    loop {
        match root_components.next() {
            None => return path_components.next().is_some(),
            Some(root_component) => {
                let Some(path_component) = path_components.next() else {
                    return false;
                };
                let equal = if cfg!(windows) {
                    path_component.as_os_str().to_string_lossy().to_lowercase()
                        == root_component.as_os_str().to_string_lossy().to_lowercase()
                } else {
                    path_component == root_component
                };
                if !equal {
                    return false;
                }
            }
        }
    }
}
