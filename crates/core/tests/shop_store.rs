use pokemon_rpg_studio_core::models::{ItemWikiBook, Shop, ShopBook, ShopItem, WikiItem};
use pokemon_rpg_studio_core::storage::{ItemWikiStore, ShopStore, StorageError};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn item(name: &str, quantity: i32, price: i32) -> ShopItem {
    ShopItem {
        name: name.to_owned(),
        quantity,
        price: Decimal::from(price),
        ..ShopItem::default()
    }
}

fn shop(name: &str, items: Vec<ShopItem>) -> Shop {
    Shop {
        name: name.to_owned(),
        items,
        ..Shop::default()
    }
}

fn book(shops: Vec<Shop>) -> ShopBook {
    ShopBook {
        shops,
        ..ShopBook::default()
    }
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

#[test]
fn shops_survive_an_atomic_save_and_load() {
    let temp = TempDir::new().unwrap();
    let store = ShopStore::new(temp.path().join("a"));
    let book = book(vec![shop("Mart", vec![item("Potion", 5, 300)])]);
    store.save(&book).unwrap();

    let text = fs::read_to_string(store.shops_file()).unwrap();
    assert!(text.contains("\n  \"Version\": 2"));
    assert!(!text.contains("DisplayName"));
    assert!(!suffixed(&store.shops_file(), ".tmp").exists());
    let loaded = store.load();
    let loaded_shop = &loaded.shops[0];
    let loaded_item = &loaded_shop.items[0];
    assert_eq!(loaded_shop.name, "Mart");
    assert_eq!(loaded_item.name, "Potion");
    assert_eq!(loaded_item.quantity, 5);
    assert_eq!(loaded_item.price, Decimal::from(300));
    assert_eq!(loaded_item.picture, None);
}

#[test]
fn old_shops_are_upgraded_and_corrupt_shops_are_backed_up() {
    let temp = TempDir::new().unwrap();
    let old = ShopStore::new(temp.path().join("old"));
    fs::create_dir_all(old.directory()).unwrap();
    fs::write(
        old.shops_file(),
        r#"{"version":1,"shops":[{"id":"a","name":"Mart","items":[{"name":"Potion","quantity":5,"price":300}]}]}"#,
    )
    .unwrap();
    let loaded = old.load();
    assert_eq!(loaded.version, ShopBook::CURRENT_VERSION);
    assert_eq!(loaded.shops[0].items[0].effect, "");
    let upgraded = fs::read_to_string(old.shops_file()).unwrap();
    assert!(upgraded.contains("\"Effect\": \"\""));
    assert!(upgraded.contains("\"Version\": 2"));
    assert!(!suffixed(&old.shops_file(), ".tmp").exists());

    let corrupt = ShopStore::new(temp.path().join("corrupt"));
    fs::create_dir_all(corrupt.directory()).unwrap();
    fs::write(corrupt.shops_file(), "{ broken shop json").unwrap();
    let empty = corrupt.load();
    assert_eq!(empty.version, ShopBook::CURRENT_VERSION);
    assert!(empty.shops.is_empty());
    assert_eq!(
        fs::read_to_string(suffixed(&corrupt.shops_file(), ".broken")).unwrap(),
        "{ broken shop json"
    );
    assert_eq!(
        fs::read_to_string(corrupt.shops_file()).unwrap(),
        "{ broken shop json"
    );
}

#[test]
fn effect_survives_save_export_and_import() {
    let temp = TempDir::new().unwrap();
    let store = ShopStore::new(temp.path());
    let mut effect_item = item("Potion", 1, 300);
    effect_item.effect = "Heals 20 HP.".to_owned();
    let book = book(vec![shop("Mart", vec![effect_item])]);
    store.save(&book).unwrap();
    assert_eq!(store.load().shops[0].items[0].effect, "Heals 20 HP.");

    let exported = store.export(&book.shops).unwrap();
    let mut warnings = Vec::new();
    let imported = store.import(&exported, "x", None, &mut warnings).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(imported[0].items[0].effect, "Heals 20 HP.");
    let without_effect = store
        .import(
            r#"[{"name":"Ball","quantity":1,"price":200}]"#,
            "x",
            None,
            &mut warnings,
        )
        .unwrap();
    assert_eq!(without_effect[0].items[0].effect, "");
}

#[test]
fn shop_normalization_fixes_negative_values_and_duplicate_ids() {
    let book = ShopBook::from_json(
        r#"{"shops":[{"id":"x","items":[{"name":"A","quantity":-2,"price":-1}]},{"id":"x"}]}"#,
    )
    .unwrap();
    assert_eq!(book.shops[0].items[0].quantity, 0);
    assert_eq!(book.shops[0].items[0].price, Decimal::ZERO);
    assert_ne!(book.shops[0].id, book.shops[1].id);
    assert!(book.shops[1].items.is_empty());
}

#[test]
fn export_embeds_data_uri_pictures_and_import_restores_bytes_with_new_ids() {
    let temp = TempDir::new().unwrap();
    let source = ShopStore::new(temp.path().join("src"));
    let png = temp.path().join("ball.PNG");
    fs::write(&png, [1, 2, 3, 4]).unwrap();
    let copied = source.import_image(&png).unwrap();
    assert!(copied.ends_with(".png"));
    assert_eq!(copied.len(), 32 + 4);
    fs::remove_file(&png).unwrap();

    let mut ball = item("Ball", 2, 200);
    ball.picture = Some(copied.clone());
    let original = shop("Mart", vec![ball]);
    let exported = source.export(std::slice::from_ref(&original)).unwrap();
    let root: Value = serde_json::from_str(&exported).unwrap();
    assert_eq!(root["Format"], json!("pokemon-rpg-studio/shops"));
    assert_eq!(root["Version"], json!(2));
    assert!(
        root["Shops"][0]["Items"][0]["Picture"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,AQIDBA==")
    );
    assert_eq!(original.items[0].picture.as_deref(), Some(copied.as_str()));

    let target = ShopStore::new(temp.path().join("dst"));
    let mut warnings = Vec::new();
    let imported = target
        .import(&exported, "fallback", None, &mut warnings)
        .unwrap();
    assert!(warnings.is_empty());
    assert_eq!(imported.len(), 1);
    assert_eq!(imported[0].name, "Mart");
    assert_ne!(imported[0].id, original.id);
    let picture = imported[0].items[0].picture.as_deref().unwrap();
    assert_ne!(picture, copied);
    assert_eq!(
        fs::read(target.image_path(picture).unwrap()).unwrap(),
        [1, 2, 3, 4]
    );
}

#[test]
fn import_skips_items_missing_mandatory_fields_but_keeps_zero() {
    let temp = TempDir::new().unwrap();
    let store = ShopStore::new(temp.path());
    let mut warnings = Vec::new();
    let json = r#"{
        "name":"Black market",
        "items":[
            {"name":"Rare Candy","quantity":"3","price":4800},
            {"name":"No price","quantity":1},
            {"quantity":1,"price":10},
            {"name":"Free","quantity":0,"price":0}
        ]
    }"#;
    let imported = store.import(json, "fallback", None, &mut warnings).unwrap();
    assert_eq!(imported.len(), 1);
    assert_eq!(
        imported[0]
            .items
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["Rare Candy", "Free"]
    );
    assert_eq!(imported[0].items[0].quantity, 3);
    assert_eq!(warnings.len(), 2);
    assert!(warnings[0].contains("missing price"));
    assert!(warnings[1].contains("missing name"));
}

#[test]
fn import_floors_and_clamps_quantities_and_makes_prices_nonnegative() {
    let temp = TempDir::new().unwrap();
    let store = ShopStore::new(temp.path());
    let mut warnings = Vec::new();
    let imported = store
        .import(
            r#"[
                {"name":"Fraction","quantity":3.9,"price":-2.5},
                {"name":"Negative","quantity":-2,"price":-1},
                {"name":"Huge","quantity":2147483648,"price":0}
            ]"#,
            "Numbers",
            None,
            &mut warnings,
        )
        .unwrap();
    assert!(warnings.is_empty());
    let items = &imported[0].items;
    assert_eq!(items[0].quantity, 3);
    assert_eq!(items[0].price, Decimal::ZERO);
    assert_eq!(items[1].quantity, 0);
    assert_eq!(items[1].price, Decimal::ZERO);
    assert_eq!(items[2].quantity, i32::MAX);
}

#[test]
fn import_accepts_every_root_shape_and_assigns_fresh_shop_ids() {
    let temp = TempDir::new().unwrap();
    let store = ShopStore::new(temp.path());
    let mut warnings = Vec::new();

    let bare = store
        .import(
            r#"[{"name":"Potion","quantity":1,"price":300}]"#,
            "Pewter Mart",
            None,
            &mut warnings,
        )
        .unwrap();
    assert_eq!(bare.len(), 1);
    assert_eq!(bare[0].name, "Pewter Mart");
    assert_eq!(bare[0].items.len(), 1);

    let shop_array = store
        .import(
            r#"[{"name":"A","items":[]},{"name":"B","items":[]}]"#,
            "fallback",
            None,
            &mut warnings,
        )
        .unwrap();
    assert_eq!(
        shop_array
            .iter()
            .map(|shop| shop.name.as_str())
            .collect::<Vec<_>>(),
        ["A", "B"]
    );

    let wrapped = store
        .import(
            r#"{
                "Format":"pokemon-rpg-studio/shops",
                "Version":2,
                "Shops":[{"Id":"old","Name":"One","Items":[]},{"Id":"old","Name":"Two","Items":[]}]
            }"#,
            "fallback",
            None,
            &mut warnings,
        )
        .unwrap();
    assert_eq!(wrapped.len(), 2);
    assert_ne!(wrapped[0].id, "old");
    assert_ne!(wrapped[1].id, "old");
    assert_ne!(wrapped[0].id, wrapped[1].id);

    let single = store
        .import(
            r#"{"name":"Single","items":[]}"#,
            "fallback",
            None,
            &mut warnings,
        )
        .unwrap();
    assert_eq!(single[0].name, "Single");

    // The reference treats an empty root array as a bare, empty item list.
    let empty = store
        .import("[]", "Empty fallback", None, &mut warnings)
        .unwrap();
    assert_eq!(empty.len(), 1);
    assert_eq!(empty[0].name, "Empty fallback");
    assert!(empty[0].items.is_empty());
    assert!(warnings.is_empty());
}

#[test]
fn import_rejects_unrelated_or_malformed_json() {
    let temp = TempDir::new().unwrap();
    let store = ShopStore::new(temp.path());
    let mut warnings = Vec::new();
    assert!(matches!(
        store.import(r#"{"foo":1}"#, "f", None, &mut warnings),
        Err(StorageError::InvalidImport(_))
    ));
    assert!(store.import("null", "f", None, &mut warnings).is_err());
    assert!(store.import("{ bad", "f", None, &mut warnings).is_err());
}

#[test]
fn import_copies_relative_pictures_with_images_fallback() {
    let temp = TempDir::new().unwrap();
    let shared = temp.path().join("shared");
    fs::create_dir_all(shared.join("images")).unwrap();
    fs::write(shared.join("images/ball.png"), [5, 6]).unwrap();
    fs::write(shared.join("UPPER.PNG"), [7, 8]).unwrap();
    let store = ShopStore::new(temp.path().join("pics"));
    let mut warnings = Vec::new();
    let json = r#"[
        {"name":"Ball","quantity":1,"price":200,"picture":"ball.png"},
        {"name":"Ball 2","quantity":1,"price":200,"picture":"images/ball.png"},
        {"name":"Ball 3","quantity":1,"price":200,"picture":"images\\ball.png"},
        {"name":"Upper","quantity":1,"price":200,"picture":"UPPER.PNG"}
    ]"#;
    let imported = store
        .import(json, "Mart", Some(&shared), &mut warnings)
        .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(imported[0].items.len(), 4);
    for (index, expected) in [[5, 6], [5, 6], [5, 6], [7, 8]].iter().enumerate() {
        let picture = imported[0].items[index].picture.as_deref().unwrap();
        assert_eq!(
            fs::read(store.image_path(picture).unwrap()).unwrap(),
            *expected
        );
    }

    let mut no_base_warnings = Vec::new();
    let no_base = store
        .import(
            r#"[{"name":"Ball","quantity":1,"price":1,"picture":"ball.png"}]"#,
            "Mart",
            None,
            &mut no_base_warnings,
        )
        .unwrap();
    assert_eq!(no_base[0].items[0].picture, None);
    assert_eq!(no_base_warnings.len(), 1);
}

#[test]
fn import_rejects_traversal_non_images_and_symlink_escape() {
    let temp = TempDir::new().unwrap();
    let shared = temp.path().join("shared");
    fs::create_dir_all(&shared).unwrap();
    let secret = temp.path().join("secret.png");
    fs::write(&secret, [9]).unwrap();
    let not_image = shared.join("id_rsa");
    fs::write(&not_image, "key").unwrap();

    let mut pictures = vec![
        secret.to_string_lossy().into_owned(),
        "../secret.png".to_owned(),
        "..\\secret.png".to_owned(),
        not_image.to_string_lossy().into_owned(),
        "id_rsa".to_owned(),
        "sub/../../secret.png".to_owned(),
    ];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&secret, shared.join("link.png")).unwrap();
        pictures.push("link.png".to_owned());
    }
    let items: Vec<Value> = pictures
        .iter()
        .enumerate()
        .map(|(index, picture)| {
            json!({"name":format!("Item {index}"),"quantity":1,"price":1,"picture":picture})
        })
        .collect();
    let store = ShopStore::new(temp.path().join("evil"));
    let mut warnings = Vec::new();
    let imported = store
        .import(
            &Value::Array(items).to_string(),
            "Mart",
            Some(&shared),
            &mut warnings,
        )
        .unwrap();
    assert_eq!(warnings.len(), pictures.len(), "{warnings:?}");
    assert!(imported[0].items.iter().all(|item| item.picture.is_none()));
    assert!(
        !store.images_directory().exists()
            || fs::read_dir(store.images_directory())
                .unwrap()
                .next()
                .is_none()
    );
    assert!(store.image_path("../shops.json").is_none());
    assert!(store.image_path("..\\shops.json").is_none());
    assert!(store.image_path("/tmp/shops.json").is_none());
}

#[test]
fn shop_image_cleanup_uses_case_insensitive_names_and_only_top_level_files() {
    let temp = TempDir::new().unwrap();
    let store = ShopStore::new(temp.path());
    fs::create_dir_all(store.images_directory().join("nested")).unwrap();
    for name in ["Used.PNG", "used.png", "unused.png", "notes.txt"] {
        fs::write(store.images_directory().join(name), [1]).unwrap();
    }
    fs::write(store.images_directory().join("nested/unused.png"), [1]).unwrap();
    let mut used = item("Used", 1, 1);
    used.picture = Some("USED.PNG".to_owned());
    let book = book(vec![shop("Mart", vec![used])]);
    store.delete_unused_images(&book).unwrap();

    assert!(store.images_directory().join("Used.PNG").is_file());
    assert!(store.images_directory().join("used.png").is_file());
    assert!(!store.images_directory().join("unused.png").exists());
    assert!(!store.images_directory().join("notes.txt").exists());
    assert!(store.images_directory().join("nested/unused.png").is_file());
}

#[test]
fn wiki_model_helpers_add_shop_items_once_and_keep_items_when_copy_fails() {
    let mut wiki = ItemWikiBook::default();
    wiki.items.push(WikiItem {
        name: "Potion".to_owned(),
        ..WikiItem::default()
    });
    let mut ball = item("Ball", 1, 200);
    ball.picture = Some("ball.png".to_owned());
    let mut broken = item("Broken", 1, 1);
    broken.picture = Some("broken.png".to_owned());
    let shops = book(vec![
        shop(
            "Mart",
            vec![
                item("potion ", 1, 1),
                item("Super Potion", 1, 1),
                item("  ", 1, 1),
                ball,
                broken,
            ],
        ),
        shop(
            "Other",
            vec![ShopItem {
                effect: "Heals 50 HP".to_owned(),
                ..item("SUPER POTION", 1, 1)
            }],
        ),
    ]);
    let added = wiki.add_shop_items_fallible(&shops, |picture| {
        if picture == "broken.png" {
            Err(std::io::Error::other("copy failed"))
        } else {
            Ok(Some(format!("copy-{picture}")))
        }
    });
    assert_eq!(added.len(), 3);
    assert_eq!(
        wiki.find_item(Some("super potion")).unwrap().effect,
        "Heals 50 HP"
    );
    assert_eq!(
        wiki.find_item(Some("ball")).unwrap().picture.as_deref(),
        Some("copy-ball.png")
    );
    assert_eq!(wiki.find_item(Some("broken")).unwrap().picture, None);
    assert!(wiki.add_shop_items(&shops, |_| None).is_empty());

    wiki.sections = vec!["Medicine".to_owned(), "Balls".to_owned()];
    wiki.items[0].section = "Medicine".to_owned();
    assert!(!wiki.rename_section("Medicine", "balls"));
    assert!(wiki.rename_section("Medicine", "Healing"));
    assert_eq!(wiki.items[0].section, "Healing");
    wiki.remove_section("healing");
    assert_eq!(wiki.sections, ["Balls"]);
    assert_eq!(wiki.items[0].section, "");
}

#[test]
fn wiki_normalization_and_store_round_trip_match_the_reference() {
    let normalized = ItemWikiBook::from_json(
        r#"{"sections":["Balls","balls",""],"items":[
            {"id":"a","name":"Poké Ball","section":"BALLS"},
            {"id":"a","name":"Rare Candy","section":"Misc"},
            null
        ]}"#,
    )
    .unwrap();
    assert_eq!(normalized.sections, ["Balls", "Misc"]);
    assert_eq!(normalized.items[0].section, "Balls");
    assert_eq!(normalized.items[1].section, "Misc");
    assert_ne!(normalized.items[0].id, normalized.items[1].id);

    let temp = TempDir::new().unwrap();
    let store = ItemWikiStore::new(temp.path());
    let wiki = ItemWikiBook {
        sections: vec!["Key items".to_owned()],
        items: vec![WikiItem {
            name: "Bike".to_owned(),
            section: "Key items".to_owned(),
            effect: "Go fast".to_owned(),
            description: "From the shop".to_owned(),
            ..WikiItem::default()
        }],
        ..ItemWikiBook::default()
    };
    store.save(&wiki).unwrap();
    let text = fs::read_to_string(store.items_file()).unwrap();
    assert!(!text.contains("DisplayName"));
    assert!(!suffixed(&store.items_file(), ".tmp").exists());
    let loaded = store.load();
    assert_eq!(loaded.items.len(), 1);
    assert_eq!(loaded.items[0].name, "Bike");
    assert_eq!(loaded.items[0].section, "Key items");
    assert_eq!(loaded.items[0].effect, "Go fast");
    assert_eq!(loaded.items[0].description, "From the shop");
}

#[test]
fn corrupt_wiki_is_backed_up_and_unused_wiki_images_are_removed() {
    let temp = TempDir::new().unwrap();
    let store = ItemWikiStore::new(temp.path());
    fs::create_dir_all(store.directory()).unwrap();
    fs::write(store.items_file(), "not json").unwrap();
    assert!(store.load().items.is_empty());
    assert_eq!(
        fs::read_to_string(suffixed(&store.items_file(), ".broken")).unwrap(),
        "not json"
    );

    let source = temp.path().join("source.JPG");
    fs::write(&source, [1, 2]).unwrap();
    let copied = store.import_image(&source).unwrap();
    assert!(copied.ends_with(".jpg"));
    fs::write(store.images_directory().join("unused.png"), [1]).unwrap();
    let wiki = ItemWikiBook {
        items: vec![WikiItem {
            name: "Bike".to_owned(),
            picture: Some(copied.to_uppercase()),
            ..WikiItem::default()
        }],
        ..ItemWikiBook::default()
    };
    store.delete_unused_images(&wiki).unwrap();
    assert!(store.image_path(&copied).unwrap().is_file());
    assert!(!store.images_directory().join("unused.png").exists());
    assert!(store.image_path("../items.json").is_none());
}
