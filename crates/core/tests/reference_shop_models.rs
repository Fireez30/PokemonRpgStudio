use pokemon_rpg_studio_core::models::{Shop, ShopBook, ShopItem};
use rust_decimal::Decimal;
use serde_json::json;
use std::str::FromStr;

#[test]
fn shops_survive_json_save_and_load_with_numeric_prices() {
    let mut book = ShopBook::default();
    book.shops.push(Shop {
        name: "Mart".to_owned(),
        items: vec![ShopItem {
            name: "Potion".to_owned(),
            quantity: 5,
            price: Decimal::from_str("300.25").unwrap(),
            ..ShopItem::default()
        }],
        ..Shop::default()
    });
    let json = book.to_json().unwrap();
    assert!(!json.contains("DisplayName"));
    assert!(json.contains("\"Price\": 300.25"));
    let loaded = ShopBook::from_json(&json).unwrap();
    let item = &loaded.shops[0].items[0];
    assert_eq!(item.name, "Potion");
    assert_eq!(item.quantity, 5);
    assert_eq!(item.price, Decimal::from_str("300.25").unwrap());
    assert_eq!(item.picture, None);
    assert_eq!(item.effect, "");
}

#[test]
fn old_files_without_effect_load_and_are_upgraded() {
    let book = ShopBook::from_json(
        r#"{"version":1,"shops":[{"id":"a","name":"Mart","items":[{"name":"Potion","quantity":5,"price":300}]}]}"#,
    )
    .unwrap();
    assert_eq!(book.version, ShopBook::CURRENT_VERSION);
    assert_eq!(book.shops[0].items[0].effect, "");
    let saved = book.to_json().unwrap();
    assert!(saved.contains("\"Effect\": \"\""));
    assert!(saved.contains(&format!("\"Version\": {}", ShopBook::CURRENT_VERSION)));
}

#[test]
fn effect_and_picture_survive_json_round_trips() {
    let book = ShopBook {
        shops: vec![Shop {
            name: "Mart".to_owned(),
            items: vec![ShopItem {
                name: "Potion".to_owned(),
                quantity: 1,
                price: Decimal::ZERO,
                picture: Some("potion.png".to_owned()),
                effect: "Heals 20 HP.".to_owned(),
            }],
            ..Shop::default()
        }],
        ..ShopBook::default()
    };
    let loaded = ShopBook::from_json(&book.to_json().unwrap()).unwrap();
    assert_eq!(loaded.shops[0].items[0].effect, "Heals 20 HP.");
    assert_eq!(
        loaded.shops[0].items[0].picture.as_deref(),
        Some("potion.png")
    );

    let old = ShopBook::from_json(
        "{\"shops\":[{\"items\":[{\"name\":\"Ball\",\"quantity\":1,\"price\":200}]}]}",
    )
    .unwrap();
    assert_eq!(old.shops[0].items[0].effect, "");
    assert_eq!(old.shops[0].items[0].picture, None);
}

#[test]
fn normalize_fixes_negative_values_duplicate_ids_null_lists_and_pictures() {
    let book = ShopBook::from_json(
        r#"{
            "version":-4,
            "shops":[
                {"id":"x","name":null,"items":[
                    {"name":"A","quantity":-2,"price":-1,"picture":"  "},
                    null
                ]},
                {"id":"x","items":null},
                {"id":"  ","items":[]},
                null
            ]
        }"#,
    )
    .unwrap();
    assert_eq!(book.version, 2);
    assert_eq!(book.shops.len(), 3);
    assert_eq!(book.shops[0].name, "");
    assert_eq!(book.shops[0].items.len(), 1);
    assert_eq!(book.shops[0].items[0].quantity, 0);
    assert_eq!(book.shops[0].items[0].price, Decimal::ZERO);
    assert_eq!(book.shops[0].items[0].picture, None);
    assert!(book.shops[1].items.is_empty());
    assert_ne!(book.shops[0].id, book.shops[1].id);
    assert_ne!(book.shops[2].id, "");
    assert_ne!(book.shops[2].id, "  ");
    assert_eq!(book.shops[2].id.len(), 32);
    assert_eq!(book.all_items().count(), 1);
}

#[test]
fn normalize_accepts_null_root_and_missing_lists() {
    let book = ShopBook::from_json("null").unwrap();
    assert_eq!(book.version, ShopBook::CURRENT_VERSION);
    assert!(book.shops.is_empty());
    let book = ShopBook::from_json("{}").unwrap();
    assert!(book.shops.is_empty());
    let value = serde_json::to_value(book).unwrap();
    assert_eq!(value["Version"], json!(2));
    assert_eq!(value["Shops"], json!([]));
}

#[test]
fn display_names_are_trimmed_with_unnamed_fallbacks() {
    assert_eq!(Shop::default().display_name(), "Unnamed shop");
    assert_eq!(
        Shop {
            name: "  Mart  ".to_owned(),
            ..Shop::default()
        }
        .display_name(),
        "Mart"
    );
}
