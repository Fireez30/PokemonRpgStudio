//! Shop and shop-item models.

use super::new_guid_simple;
use crate::json::json_model;
use rust_decimal::Decimal;
use std::collections::HashSet;

json_model! {
    /// One article of a shop. Price always serializes as a JSON number.
    pub struct ShopItem {
        #[serde(rename = "Name", deserialize_with = "crate::json::null_default")]
        pub name: String => "Name" = String::new(),
        #[serde(rename = "Quantity", with = "crate::json::strict::i32")]
        pub quantity: i32 => "Quantity" = 0,
        #[serde(rename = "Price", with = "crate::json::flexible::decimal_number")]
        pub price: Decimal => "Price" = Decimal::ZERO,
        #[serde(rename = "Picture", deserialize_with = "crate::json::null_default")]
        pub picture: Option<String> => "Picture" = None,
        #[serde(rename = "Effect", deserialize_with = "crate::json::null_default")]
        pub effect: String => "Effect" = String::new()
    }
}

json_model! {
    pub struct Shop {
        #[serde(rename = "Id", deserialize_with = "crate::json::null_default")]
        pub id: String => "Id" = new_guid_simple(),
        #[serde(rename = "Name", deserialize_with = "crate::json::null_default")]
        pub name: String => "Name" = String::new(),
        #[serde(rename = "Items", with = "crate::json::vec_ignore_null")]
        pub items: Vec<ShopItem> => "Items" = Vec::new()
    }
}

impl Shop {
    pub fn display_name(&self) -> String {
        if self.name.trim().is_empty() {
            "Unnamed shop".to_owned()
        } else {
            self.name.trim().to_owned()
        }
    }
}

json_model! {
    /// Every shop of the Tools section, saved as `shops.json`.
    pub struct ShopBook {
        #[serde(rename = "Version", with = "crate::json::strict::i32")]
        pub version: i32 => "Version" = ShopBook::CURRENT_VERSION,
        #[serde(rename = "Shops", with = "crate::json::vec_ignore_null")]
        pub shops: Vec<Shop> => "Shops" = Vec::new()
    }
}

impl ShopBook {
    pub const CURRENT_VERSION: i32 = 2;

    /// Repair values that a hand-edited file could break.
    pub fn normalize(&mut self) -> &mut Self {
        self.version = Self::CURRENT_VERSION;
        let mut ids = HashSet::new();
        for shop in &mut self.shops {
            if shop.id.trim().is_empty() || !ids.insert(shop.id.clone()) {
                shop.id = new_guid_simple();
                ids.insert(shop.id.clone());
            }
            for item in &mut shop.items {
                item.quantity = item.quantity.max(0);
                item.price = item.price.max(Decimal::ZERO);
                if item
                    .picture
                    .as_deref()
                    .is_some_and(|picture| picture.trim().is_empty())
                {
                    item.picture = None;
                }
            }
        }
        self
    }

    pub fn normalized(mut self) -> Self {
        self.normalize();
        self
    }

    pub fn all_items(&self) -> impl Iterator<Item = &ShopItem> {
        self.shops.iter().flat_map(|shop| shop.items.iter())
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        crate::json::to_string_pretty(self)
    }

    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        let parsed: Option<Self> = crate::json::from_str_lenient(json)?;
        Ok(parsed.unwrap_or_default().normalized())
    }
}
