//! Regression tests for the checked, non-destructive storage load APIs and
//! the atomic data/sprite copy replacement. Every test uses a synthetic
//! tempdir; no real user data is touched.

use chrono::{Duration, TimeZone, Utc};
use pokemon_rpg_studio_core::data::{GameData, ImageResolver};
use pokemon_rpg_studio_core::models::{
    ItemWikiBook, SheetRecord, Shop, ShopBook, ShopItem, WikiItem,
};
use pokemon_rpg_studio_core::storage::{ItemWikiStore, JsonRecordStore, ShopStore, StorageError};
use rust_decimal::Decimal;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn sheet(nickname: &str) -> SheetRecord {
    SheetRecord {
        nickname: nickname.to_owned(),
        pokemon_name: "pikachu".to_owned(),
        ..SheetRecord::default()
    }
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

fn assert_no_temp_files(dir: &Path) {
    let leftovers: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().ends_with(".tmp"))
        })
        .collect();
    assert!(
        leftovers.is_empty(),
        "leftover temporary files: {leftovers:?}"
    );
}

/// Encode text the way a Windows tool would: UTF-16 LE with a BOM.
fn utf16_le_bom(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

// ── JsonRecordStore checked variants ────────────────────────────────────────

#[test]
fn get_checked_distinguishes_missing_valid_corrupt_and_unreadable() {
    let temp = TempDir::new().unwrap();
    let store = JsonRecordStore::<SheetRecord>::new(temp.path()).unwrap();

    // A genuinely missing file is Ok(None); an invalid id is an error.
    assert!(store.get_checked("missing").unwrap().is_none());
    assert!(matches!(
        store.get_checked("../escape"),
        Err(StorageError::InvalidId(_))
    ));

    // A valid record round-trips.
    let mut record = sheet("Sparky");
    store.save(&mut record, false).unwrap();
    assert_eq!(
        store.get_checked(&record.id).unwrap().unwrap().nickname,
        "Sparky"
    );

    // An existing corrupt file is an Err with path context, never Ok(None).
    let corrupt = temp.path().join("corrupt.json");
    fs::write(&corrupt, "{ definitely not json").unwrap();
    let error = store.get_checked("corrupt").unwrap_err();
    assert!(
        error.to_string().contains("corrupt.json"),
        "error should name the path: {error}"
    );
    // The lenient compatibility API keeps collapsing corruption to None.
    assert!(store.get("corrupt").unwrap().is_none());

    // An existing but unreadable record file (a directory in its place) is
    // also an Err, never Ok(None); the lenient get still returns Ok(None).
    fs::create_dir_all(temp.path().join("dir.json")).unwrap();
    let error = store.get_checked("dir").unwrap_err();
    assert!(error.to_string().contains("dir.json"));
    assert!(store.get("dir").unwrap().is_none());
}

#[test]
fn list_checked_aborts_on_any_corrupt_candidate_without_a_partial_snapshot() {
    let temp = TempDir::new().unwrap();
    let store = JsonRecordStore::<SheetRecord>::new(temp.path()).unwrap();
    let timestamp = Utc.with_ymd_and_hms(2020, 1, 1, 0, 0, 0).unwrap();
    let mut newer = sheet("Newer");
    newer.created_at = timestamp + Duration::days(2);
    let mut older = sheet("Older");
    older.created_at = timestamp + Duration::days(1);
    store.save(&mut newer, false).unwrap();
    store.save(&mut older, false).unwrap();

    // Non-JSON files stay ignored.
    fs::write(temp.path().join("notes.txt"), "not a record").unwrap();

    // One corrupt candidate poisons the whole checked listing.
    fs::write(temp.path().join("broken.json"), "{ nope").unwrap();
    let error = store.list_checked().unwrap_err();
    assert!(
        error.to_string().contains("broken.json"),
        "error should name the path: {error}"
    );
    // The lenient list keeps skipping the corrupt file individually.
    assert_eq!(store.list().unwrap().len(), 2);
    fs::remove_file(temp.path().join("broken.json")).unwrap();

    // A directory with a .json name is not a regular record file: the checked
    // listing reports it instead of silently omitting it, while the lenient
    // list keeps skipping it.
    fs::create_dir_all(temp.path().join("nested.json")).unwrap();
    let error = store.list_checked().unwrap_err();
    assert!(
        error.to_string().contains("nested.json"),
        "error should name the path: {error}"
    );
    assert_eq!(store.list().unwrap().len(), 2);
    fs::remove_dir_all(temp.path().join("nested.json")).unwrap();

    // With every candidate readable, the checked listing is complete and
    // sorted by ascending CreatedAt like the lenient one.
    let listed = store.list_checked().unwrap();
    let names: Vec<_> = listed
        .iter()
        .map(|record| record.nickname.as_str())
        .collect();
    assert_eq!(names, ["Older", "Newer"]);
}

#[test]
fn list_checked_treats_a_missing_directory_as_empty() {
    let temp = TempDir::new().unwrap();
    let directory = temp.path().join("gone");
    let store = JsonRecordStore::<SheetRecord>::new(&directory).unwrap();
    fs::remove_dir_all(&directory).unwrap();

    assert!(store.list_checked().unwrap().is_empty());
    // The lenient list keeps surfacing the directory I/O error.
    assert!(store.list().is_err());
}

#[cfg(unix)]
#[test]
fn checked_reads_report_an_unreadable_candidate() {
    use std::os::unix::fs::PermissionsExt;

    let temp = TempDir::new().unwrap();
    let store = JsonRecordStore::<SheetRecord>::new(temp.path()).unwrap();
    let mut record = sheet("Sparky");
    store.save(&mut record, false).unwrap();
    let locked = temp.path().join("locked.json");
    fs::write(&locked, r#"{"id":"locked","nickname":"Locked"}"#).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

    let unreadable = fs::read(&locked).is_err();
    // Capture every result while the file is still locked.
    let listed = store.list_checked();
    let got = store.get_checked("locked");
    let lenient_listed = store.list();
    let lenient_got = store.get("locked");
    // Restore permissions so the tempdir cleanup can remove the file.
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
    if !unreadable {
        // A user that bypasses permission bits (e.g. root) could still read
        // the file, so there is nothing to assert.
        return;
    }
    assert!(
        listed.unwrap_err().to_string().contains("locked.json"),
        "list_checked must name the unreadable path"
    );
    assert!(
        got.unwrap_err().to_string().contains("locked.json"),
        "get_checked must name the unreadable path"
    );
    // The lenient APIs keep skipping/collapsing the unreadable record.
    assert_eq!(lenient_listed.unwrap().len(), 1);
    assert!(lenient_got.unwrap().is_none());
}

#[test]
fn checked_record_reads_compose_with_the_bom_aware_decoder() {
    let temp = TempDir::new().unwrap();
    let store = JsonRecordStore::<SheetRecord>::new(temp.path()).unwrap();

    // UTF-16 LE with BOM, like a Windows tool would write.
    let json = r#"{"id":"bom","nickname":"Snow","pokemonName":"pikachu"}"#;
    fs::write(temp.path().join("bom.json"), utf16_le_bom(json)).unwrap();
    assert_eq!(store.get_checked("bom").unwrap().unwrap().nickname, "Snow");

    // UTF-8 BOM.
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(br#"{"id":"utf8bom","nickname":"Frost"}"#);
    fs::write(temp.path().join("utf8bom.json"), &bytes).unwrap();
    assert_eq!(
        store.get_checked("utf8bom").unwrap().unwrap().nickname,
        "Frost"
    );

    assert_eq!(store.list_checked().unwrap().len(), 2);

    // try_read_checked: missing -> Ok(None); corrupt -> Err with path
    // context; the lenient try_read keeps collapsing errors to None.
    assert!(
        JsonRecordStore::<SheetRecord>::try_read_checked(temp.path().join("missing.json"))
            .unwrap()
            .is_none()
    );
    let corrupt = temp.path().join("corrupt.json");
    fs::write(&corrupt, "{ nope").unwrap();
    let error = JsonRecordStore::<SheetRecord>::try_read_checked(&corrupt).unwrap_err();
    assert!(error.to_string().contains("corrupt.json"));
    assert!(JsonRecordStore::<SheetRecord>::try_read(&corrupt).is_none());
}

// ── ItemWikiStore / ShopStore load_checked ──────────────────────────────────

#[test]
fn wiki_load_checked_distinguishes_missing_corrupt_and_unreadable() {
    let temp = TempDir::new().unwrap();

    // Missing file -> normalized default book, no backup created.
    let missing = ItemWikiStore::new(temp.path().join("missing"));
    let book = missing.load_checked().unwrap();
    assert_eq!(book, ItemWikiBook::default().normalized());
    assert!(!suffixed(&missing.items_file(), ".broken").exists());

    // Valid file -> the stored book.
    let store = ItemWikiStore::new(temp.path().join("wiki"));
    let wiki = ItemWikiBook {
        items: vec![WikiItem {
            name: "Bike".to_owned(),
            ..WikiItem::default()
        }],
        ..ItemWikiBook::default()
    };
    store.save(&wiki).unwrap();
    let loaded = store.load_checked().unwrap();
    assert_eq!(loaded.items.len(), 1);
    assert_eq!(loaded.items[0].name, "Bike");

    // Corrupt file -> Err with path context, best-effort .broken backup, and
    // the original file left untouched. Never a fallback empty success.
    let corrupt = ItemWikiStore::new(temp.path().join("corrupt"));
    fs::create_dir_all(corrupt.directory()).unwrap();
    fs::write(corrupt.items_file(), "{ broken wiki").unwrap();
    let error = corrupt.load_checked().unwrap_err();
    assert!(
        error.to_string().contains("items.json"),
        "error should name the path: {error}"
    );
    assert_eq!(
        fs::read_to_string(suffixed(&corrupt.items_file(), ".broken")).unwrap(),
        "{ broken wiki"
    );
    assert_eq!(
        fs::read_to_string(corrupt.items_file()).unwrap(),
        "{ broken wiki"
    );
    // The lenient compatibility load still falls back to an empty book.
    assert!(corrupt.load().items.is_empty());

    // Unreadable file (a directory in place of items.json) -> Err; the
    // lenient load still falls back to an empty book.
    let unreadable = ItemWikiStore::new(temp.path().join("unreadable"));
    fs::create_dir_all(unreadable.items_file()).unwrap();
    let error = unreadable.load_checked().unwrap_err();
    assert!(error.to_string().contains("items.json"));
    assert!(unreadable.load().items.is_empty());
}

#[test]
fn shop_load_checked_distinguishes_missing_corrupt_and_unreadable() {
    let temp = TempDir::new().unwrap();

    // Missing file -> normalized default book, no backup created.
    let missing = ShopStore::new(temp.path().join("missing"));
    assert_eq!(
        missing.load_checked().unwrap(),
        ShopBook::default().normalized()
    );
    assert!(!suffixed(&missing.shops_file(), ".broken").exists());

    // Valid file -> the stored book.
    let store = ShopStore::new(temp.path().join("shops"));
    let book = ShopBook {
        shops: vec![Shop {
            name: "Mart".to_owned(),
            items: vec![ShopItem {
                name: "Potion".to_owned(),
                quantity: 5,
                price: Decimal::from(300),
                ..ShopItem::default()
            }],
            ..Shop::default()
        }],
        ..ShopBook::default()
    };
    store.save(&book).unwrap();
    let loaded = store.load_checked().unwrap();
    assert_eq!(loaded.shops[0].name, "Mart");
    assert_eq!(loaded.shops[0].items[0].name, "Potion");

    // Corrupt file -> Err with path context, best-effort .broken backup, and
    // the original file left untouched. Never a fallback empty success.
    let corrupt = ShopStore::new(temp.path().join("corrupt"));
    fs::create_dir_all(corrupt.directory()).unwrap();
    fs::write(corrupt.shops_file(), "{ broken shop").unwrap();
    let error = corrupt.load_checked().unwrap_err();
    assert!(
        error.to_string().contains("shops.json"),
        "error should name the path: {error}"
    );
    assert_eq!(
        fs::read_to_string(suffixed(&corrupt.shops_file(), ".broken")).unwrap(),
        "{ broken shop"
    );
    assert_eq!(
        fs::read_to_string(corrupt.shops_file()).unwrap(),
        "{ broken shop"
    );
    // The lenient compatibility load still falls back to an empty book.
    assert!(corrupt.load().shops.is_empty());

    // Unreadable file (a directory in place of shops.json) -> Err; the
    // lenient load still falls back to an empty book.
    let unreadable = ShopStore::new(temp.path().join("unreadable"));
    fs::create_dir_all(unreadable.shops_file()).unwrap();
    let error = unreadable.load_checked().unwrap_err();
    assert!(error.to_string().contains("shops.json"));
    assert!(unreadable.load().shops.is_empty());
}

#[test]
fn shop_load_checked_normalizes_in_memory_without_rewriting_the_file() {
    let temp = TempDir::new().unwrap();
    let store = ShopStore::new(temp.path().join("shops"));
    fs::create_dir_all(store.directory()).unwrap();
    let v1 = r#"{"version":1,"shops":[{"id":"a","name":"Mart","items":[{"name":"Potion","quantity":5,"price":300}]}]}"#;
    fs::write(store.shops_file(), v1).unwrap();

    // The checked load normalizes in memory only: the document on disk is
    // not rewritten and no .broken backup appears for a valid file.
    let book = store.load_checked().unwrap();
    assert_eq!(book.version, ShopBook::CURRENT_VERSION);
    assert_eq!(book.shops[0].items[0].effect, "");
    assert_eq!(fs::read_to_string(store.shops_file()).unwrap(), v1);
    assert!(!suffixed(&store.shops_file(), ".broken").exists());

    // The compatibility load keeps its rewrite-on-normalize behavior.
    let loaded = store.load();
    assert_eq!(loaded.version, ShopBook::CURRENT_VERSION);
    let rewritten = fs::read_to_string(store.shops_file()).unwrap();
    assert!(rewritten.contains("\"Version\": 2"));
    assert!(!suffixed(&store.shops_file(), ".tmp").exists());
}

#[test]
fn checked_loads_never_authorize_image_cleanup_implicitly() {
    let temp = TempDir::new().unwrap();

    let wiki = ItemWikiStore::new(temp.path().join("wiki"));
    fs::create_dir_all(wiki.images_directory()).unwrap();
    let wiki_image = wiki.images_directory().join("precious.png");
    fs::write(&wiki_image, "wiki-bytes").unwrap();
    fs::write(wiki.items_file(), "{ broken wiki").unwrap();
    assert!(wiki.load_checked().is_err());
    assert!(
        wiki_image.is_file(),
        "a failed checked wiki load must not delete images"
    );

    let shops = ShopStore::new(temp.path().join("shops"));
    fs::create_dir_all(shops.images_directory()).unwrap();
    let shop_image = shops.images_directory().join("precious.png");
    fs::write(&shop_image, "shop-bytes").unwrap();
    fs::write(shops.shops_file(), "{ broken shop").unwrap();
    assert!(shops.load_checked().is_err());
    assert!(
        shop_image.is_file(),
        "a failed checked shop load must not delete images"
    );

    // Even a successful checked load performs no implicit cleanup; the
    // explicit delete_unused_images call remains the only cleanup path.
    fs::write(wiki.items_file(), "{}").unwrap();
    let book = wiki.load_checked().unwrap();
    assert!(wiki_image.is_file());
    wiki.delete_unused_images(&book).unwrap();
    assert!(!wiki_image.exists());

    fs::write(shops.shops_file(), "{}").unwrap();
    let book = shops.load_checked().unwrap();
    assert!(shop_image.is_file());
    shops.delete_unused_images(&book).unwrap();
    assert!(!shop_image.exists());
}

#[test]
fn checked_document_loads_compose_with_the_bom_aware_decoder() {
    let temp = TempDir::new().unwrap();

    // A UTF-16 LE wiki file loads through the checked (and lenient) path.
    let wiki = ItemWikiStore::new(temp.path().join("wiki"));
    fs::create_dir_all(wiki.directory()).unwrap();
    let wiki_json =
        r#"{"Sections":["Misc"],"Items":[{"Id":"a","Name":"Potion","Section":"Misc"}]}"#;
    fs::write(wiki.items_file(), utf16_le_bom(wiki_json)).unwrap();
    assert_eq!(wiki.load_checked().unwrap().items[0].name, "Potion");
    assert_eq!(wiki.load().items[0].name, "Potion");

    // A UTF-8 BOM shop file loads through the checked path.
    let shops = ShopStore::new(temp.path().join("shops"));
    fs::create_dir_all(shops.directory()).unwrap();
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(
        br#"{"Version":2,"Shops":[{"Id":"a","Name":"Mart","Items":[{"Name":"Potion","Quantity":5,"Price":300}]}]}"#,
    );
    fs::write(shops.shops_file(), bytes).unwrap();
    let book = shops.load_checked().unwrap();
    assert_eq!(book.shops[0].name, "Mart");
    assert_eq!(book.shops[0].items[0].name, "Potion");
}

// ── Atomic data-file and sprite copy replacement ────────────────────────────

#[test]
fn install_data_file_replacement_is_atomic_and_failures_preserve_the_old_file() {
    let temp = TempDir::new().unwrap();
    let data_dir = temp.path().join("data");
    let sources = temp.path().join("sources");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&sources).unwrap();
    let target = data_dir.join("pokemon.json");
    fs::write(&target, r#"[{"name":"Old"}]"#).unwrap();

    // A successful replacement swaps the complete file and leaves no temp.
    let source = sources.join("pokemon.json");
    fs::write(&source, r#"[{"name":"New"},{"name":"Newer"}]"#).unwrap();
    assert_eq!(
        GameData::install_data_file(&source, &data_dir).unwrap(),
        "pokemon.json: 2 entries"
    );
    let installed = fs::read_to_string(&target).unwrap();
    assert!(installed.contains("New"));
    assert!(!installed.contains("Old"));
    assert_no_temp_files(&data_dir);

    // A corrupt source fails validation before any copy: the previously
    // installed file survives untouched.
    fs::write(&source, "{ not json").unwrap();
    assert!(GameData::install_data_file(&source, &data_dir).is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), installed);
    assert_no_temp_files(&data_dir);

    // A missing source fails before any copy as well.
    fs::remove_file(&source).unwrap();
    assert!(GameData::install_data_file(&source, &data_dir).is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), installed);
    assert_no_temp_files(&data_dir);

    // Destination obstruction: the atomic persist over a non-empty directory
    // fails, the previous destination survives, and the temp file is cleaned.
    fs::remove_file(&target).unwrap();
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("marker.txt"), "keep").unwrap();
    fs::write(&source, r#"[{"name":"New"}]"#).unwrap();
    assert!(GameData::install_data_file(&source, &data_dir).is_err());
    assert!(target.is_dir());
    assert_eq!(
        fs::read_to_string(target.join("marker.txt")).unwrap(),
        "keep"
    );
    assert_no_temp_files(&data_dir);
}

#[test]
fn seed_data_folder_overwrite_failure_preserves_the_old_file() {
    let temp = TempDir::new().unwrap();
    let defaults = temp.path().join("defaults");
    let data_dir = temp.path().join("data");
    fs::create_dir_all(&defaults).unwrap();
    fs::create_dir_all(&data_dir).unwrap();
    fs::write(defaults.join("pokemon.json"), r#"[{"name":"Default"}]"#).unwrap();
    let target = data_dir.join("pokemon.json");
    fs::write(&target, r#"[{"name":"User"}]"#).unwrap();

    // Without overwrite the user file is retained.
    assert!(
        GameData::seed_data_folder(&data_dir, [&defaults], false)
            .unwrap()
            .is_empty()
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), r#"[{"name":"User"}]"#);

    // Overwrite replaces atomically.
    assert_eq!(
        GameData::seed_data_folder(&data_dir, [&defaults], true).unwrap(),
        ["pokemon.json"]
    );
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        r#"[{"name":"Default"}]"#
    );
    assert_no_temp_files(&data_dir);

    // Overwrite with an obstructed destination fails and preserves it.
    fs::remove_file(&target).unwrap();
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("marker.txt"), "keep").unwrap();
    assert!(GameData::seed_data_folder(&data_dir, [&defaults], true).is_err());
    assert!(target.is_dir());
    assert_eq!(
        fs::read_to_string(target.join("marker.txt")).unwrap(),
        "keep"
    );
    assert_no_temp_files(&data_dir);
}

#[test]
fn install_image_replacement_is_atomic_and_failures_preserve_the_old_sprite() {
    let temp = TempDir::new().unwrap();
    let images = temp.path().join("images");
    let sources = temp.path().join("sources");
    fs::create_dir_all(&images).unwrap();
    fs::create_dir_all(&sources).unwrap();
    let destination = images.join("pikachu.png");
    fs::write(&destination, "old-sprite").unwrap();

    // A successful replacement swaps the complete file and leaves no temp.
    let source = sources.join("pikachu.png");
    fs::write(&source, "new-sprite").unwrap();
    assert_eq!(
        ImageResolver::install_image(&source, &images).unwrap(),
        "pikachu.png"
    );
    assert_eq!(fs::read_to_string(&destination).unwrap(), "new-sprite");
    assert_no_temp_files(&images);

    // A missing source fails inside the atomic copy: the old sprite survives
    // and the sibling temporary file is cleaned up.
    fs::remove_file(&source).unwrap();
    assert!(ImageResolver::install_image(&source, &images).is_err());
    assert_eq!(fs::read_to_string(&destination).unwrap(), "new-sprite");
    assert_no_temp_files(&images);

    // A non-image extension is rejected before touching the destination.
    let notes = sources.join("pikachu.txt");
    fs::write(&notes, "not a sprite").unwrap();
    assert!(ImageResolver::install_image(&notes, &images).is_err());
    assert_eq!(fs::read_to_string(&destination).unwrap(), "new-sprite");
    assert_no_temp_files(&images);

    // Destination obstruction: the atomic persist over a non-empty directory
    // fails, the previous destination survives, and no temp file remains.
    let obstructed = images.join("eevee.png");
    fs::create_dir_all(&obstructed).unwrap();
    fs::write(obstructed.join("marker.txt"), "keep").unwrap();
    let eevee = sources.join("eevee.png");
    fs::write(&eevee, "new-eevee").unwrap();
    assert!(ImageResolver::install_image(&eevee, &images).is_err());
    assert!(obstructed.is_dir());
    assert_eq!(
        fs::read_to_string(obstructed.join("marker.txt")).unwrap(),
        "keep"
    );
    assert_no_temp_files(&images);
}

#[test]
fn seed_images_overwrite_failure_preserves_the_old_sprite() {
    let temp = TempDir::new().unwrap();
    let defaults = temp.path().join("defaults");
    let images = temp.path().join("images");
    fs::create_dir_all(&defaults).unwrap();
    fs::create_dir_all(&images).unwrap();
    fs::write(defaults.join("pikachu.png"), "default-sprite").unwrap();
    let destination = images.join("pikachu.png");
    fs::write(&destination, "user-sprite").unwrap();

    // Without overwrite the user sprite is retained.
    assert_eq!(
        ImageResolver::seed_images(&images, [&defaults], false).unwrap(),
        0
    );
    assert_eq!(fs::read_to_string(&destination).unwrap(), "user-sprite");

    // Overwrite replaces atomically.
    assert_eq!(
        ImageResolver::seed_images(&images, [&defaults], true).unwrap(),
        1
    );
    assert_eq!(fs::read_to_string(&destination).unwrap(), "default-sprite");
    assert_no_temp_files(&images);

    // Overwrite with an obstructed destination fails and preserves it.
    fs::remove_file(&destination).unwrap();
    fs::create_dir_all(&destination).unwrap();
    fs::write(destination.join("marker.txt"), "keep").unwrap();
    assert!(ImageResolver::seed_images(&images, [&defaults], true).is_err());
    assert!(destination.is_dir());
    assert_eq!(
        fs::read_to_string(destination.join("marker.txt")).unwrap(),
        "keep"
    );
    assert_no_temp_files(&images);
}
