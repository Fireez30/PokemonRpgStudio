use pokemon_rpg_studio_core::models::{ItemWikiBook, Shop, ShopBook, ShopItem, WikiItem};

fn shops(groups: &[(&str, Vec<ShopItem>)]) -> ShopBook {
    ShopBook {
        shops: groups
            .iter()
            .map(|(name, items)| Shop {
                name: (*name).to_owned(),
                items: items.clone(),
                ..Shop::default()
            })
            .collect(),
        ..ShopBook::default()
    }
}

fn item(name: &str) -> ShopItem {
    ShopItem {
        name: name.to_owned(),
        ..ShopItem::default()
    }
}

#[test]
fn shop_items_are_added_once_by_name_ignoring_case() {
    let mut wiki = ItemWikiBook::default();
    wiki.items.push(WikiItem {
        name: "Potion".to_owned(),
        ..WikiItem::default()
    });
    let shops = shops(&[
        (
            "Mart",
            vec![item("potion "), item("Super Potion"), item("  ")],
        ),
        (
            "Other",
            vec![ShopItem {
                effect: "Heals 50 HP".to_owned(),
                ..item("SUPER POTION")
            }],
        ),
    ]);

    let added = wiki.add_shop_items(&shops, |_| None);
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].name, "Super Potion");
    assert_eq!(added[0].effect, "Heals 50 HP");
    assert_eq!(added[0].section, "");
    assert_eq!(wiki.items.len(), 2);
    assert!(wiki.add_shop_items(&shops, |_| None).is_empty());
}

#[test]
fn shop_pictures_are_copied_and_a_failing_copy_keeps_the_item() {
    let mut wiki = ItemWikiBook::default();
    let shops = shops(&[(
        "Mart",
        vec![
            ShopItem {
                picture: Some("ball.png".to_owned()),
                ..item("Ball")
            },
            ShopItem {
                picture: Some("broken.png".to_owned()),
                ..item("Broken")
            },
        ],
    )]);

    wiki.add_shop_items_fallible(&shops, |picture| {
        if picture == "broken.png" {
            Err(std::io::Error::other("copy failed"))
        } else {
            Ok(Some(format!("copy-{picture}")))
        }
    });
    assert_eq!(
        wiki.find_item(Some("ball")).unwrap().picture.as_deref(),
        Some("copy-ball.png")
    );
    assert_eq!(wiki.find_item(Some("broken")).unwrap().picture, None);
}

#[test]
fn renaming_and_removing_a_section_moves_its_items() {
    let mut wiki = ItemWikiBook {
        sections: vec!["Medicine".to_owned(), "Balls".to_owned()],
        ..ItemWikiBook::default()
    };
    wiki.items.push(WikiItem {
        name: "Potion".to_owned(),
        section: "Medicine".to_owned(),
        ..WikiItem::default()
    });

    assert!(!wiki.rename_section("Medicine", "balls"));
    assert!(!wiki.rename_section("Medicine", " "));
    assert!(wiki.rename_section("Medicine", "Healing"));
    assert_eq!(wiki.items[0].section, "Healing");
    wiki.remove_section("healing");
    assert_eq!(wiki.sections, ["Balls"]);
    assert_eq!(wiki.items[0].section, "");
}

#[test]
fn normalize_restores_lost_sections_and_fixes_case_and_duplicates() {
    let json = r#"{
        "sections":["Balls","balls",""],
        "items":[
          {"id":"a","name":"Poké Ball","section":"BALLS"},
          {"id":"a","name":"Rare Candy","section":"Misc"},
          null
        ]
    }"#;
    let wiki = ItemWikiBook::from_json(json).unwrap();
    assert_eq!(wiki.sections, ["Balls", "Misc"]);
    assert_eq!(
        wiki.items
            .iter()
            .map(|item| item.section.as_str())
            .collect::<Vec<_>>(),
        ["Balls", "Misc"]
    );
    assert_eq!(
        wiki.items
            .iter()
            .map(|item| item.id.as_str())
            .collect::<std::collections::HashSet<_>>()
            .len(),
        2
    );
    assert_eq!(wiki.version, ItemWikiBook::CURRENT_VERSION);
}

#[test]
fn wiki_survives_json_save_and_load_without_display_properties() {
    let mut wiki = ItemWikiBook {
        sections: vec!["Key items".to_owned()],
        ..ItemWikiBook::default()
    };
    wiki.items.push(WikiItem {
        name: "Bike".to_owned(),
        section: "Key items".to_owned(),
        effect: "Go fast".to_owned(),
        description: "From the shop".to_owned(),
        ..WikiItem::default()
    });
    let json = wiki.to_json().unwrap();
    assert!(!json.contains("DisplayName"));
    let loaded = ItemWikiBook::from_json(&json).unwrap();
    assert_eq!(loaded.items.len(), 1);
    let item = &loaded.items[0];
    assert_eq!(item.name, "Bike");
    assert_eq!(item.section, "Key items");
    assert_eq!(item.effect, "Go fast");
    assert_eq!(item.description, "From the shop");
}
