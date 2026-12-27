//! User-maintained item wiki.

use super::new_guid_simple;
use super::shop::ShopBook;
use crate::json::json_model;
use std::collections::HashSet;
use std::convert::Infallible;

json_model! {
    /// One entry of the item wiki.
    pub struct WikiItem {
        #[serde(rename = "Id", deserialize_with = "crate::json::null_default")]
        pub id: String => "Id" = new_guid_simple(),
        #[serde(rename = "Name", deserialize_with = "crate::json::null_default")]
        pub name: String => "Name" = String::new(),
        #[serde(rename = "Section", deserialize_with = "crate::json::null_default")]
        pub section: String => "Section" = String::new(),
        #[serde(rename = "Effect", deserialize_with = "crate::json::null_default")]
        pub effect: String => "Effect" = String::new(),
        #[serde(rename = "Description", deserialize_with = "crate::json::null_default")]
        pub description: String => "Description" = String::new(),
        #[serde(rename = "Picture", deserialize_with = "crate::json::null_default")]
        pub picture: Option<String> => "Picture" = None
    }
}

impl WikiItem {
    pub fn display_name(&self) -> String {
        if self.name.trim().is_empty() {
            "Unnamed item".to_owned()
        } else {
            self.name.trim().to_owned()
        }
    }
}

json_model! {
    /// The item wiki of the Tools menu, saved as `wiki/items.json`.
    pub struct ItemWikiBook {
        #[serde(rename = "Version", with = "crate::json::flexible::i32")]
        pub version: i32 => "Version" = ItemWikiBook::CURRENT_VERSION,
        #[serde(rename = "Sections", with = "crate::json::vec_ignore_null")]
        pub sections: Vec<String> => "Sections" = Vec::new(),
        #[serde(rename = "Items", with = "crate::json::vec_ignore_null")]
        pub items: Vec<WikiItem> => "Items" = Vec::new()
    }
}

impl ItemWikiBook {
    pub const CURRENT_VERSION: i32 = 1;

    pub fn key_of(name: Option<&str>) -> String {
        name.unwrap_or("").trim().to_uppercase()
    }

    pub fn find_section(&self, name: Option<&str>) -> Option<&str> {
        let key = Self::key_of(name);
        if key.is_empty() {
            return None;
        }
        self.sections
            .iter()
            .find(|section| Self::key_of(Some(section)) == key)
            .map(String::as_str)
    }

    pub fn find_item(&self, name: Option<&str>) -> Option<&WikiItem> {
        let key = Self::key_of(name);
        if key.is_empty() {
            return None;
        }
        self.items
            .iter()
            .find(|item| Self::key_of(Some(&item.name)) == key)
    }

    pub fn find_item_mut(&mut self, name: Option<&str>) -> Option<&mut WikiItem> {
        let key = Self::key_of(name);
        if key.is_empty() {
            return None;
        }
        self.items
            .iter_mut()
            .find(|item| Self::key_of(Some(&item.name)) == key)
    }

    /// Repair duplicate ids and sections and restore sections referenced by
    /// items but missing from the section list.
    pub fn normalize(&mut self) -> &mut Self {
        self.version = Self::CURRENT_VERSION;
        let mut sections: Vec<String> = Vec::new();
        for section in &self.sections {
            let name = section.trim();
            if !name.is_empty()
                && !sections
                    .iter()
                    .any(|existing| Self::key_of(Some(existing)) == Self::key_of(Some(name)))
            {
                sections.push(name.to_owned());
            }
        }
        self.sections = sections;

        let mut ids = HashSet::new();
        for index in 0..self.items.len() {
            if self.items[index].id.trim().is_empty() || !ids.insert(self.items[index].id.clone()) {
                self.items[index].id = new_guid_simple();
                ids.insert(self.items[index].id.clone());
            }
            if self.items[index]
                .picture
                .as_deref()
                .is_some_and(|picture| picture.trim().is_empty())
            {
                self.items[index].picture = None;
            }

            let section = self.items[index].section.trim().to_owned();
            if !section.is_empty() {
                let known = self
                    .find_section(Some(&section))
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        self.sections.push(section.clone());
                        section.clone()
                    });
                self.items[index].section = known;
            } else {
                self.items[index].section.clear();
            }
        }
        self
    }

    pub fn normalized(mut self) -> Self {
        self.normalize();
        self
    }

    /// Add each named shop item once, ignoring case. The closure returns the
    /// copied picture name, or None when no picture should be attached.
    pub fn add_shop_items<F>(&mut self, shops: &ShopBook, copy_picture: F) -> Vec<WikiItem>
    where
        F: FnMut(&str) -> Option<String>,
    {
        let mut copy_picture = copy_picture;
        self.add_shop_items_impl(shops, |source| {
            Ok::<Option<String>, Infallible>(copy_picture(source))
        })
    }

    /// Fallible variant of `add_shop_items`: a picture-copy error is ignored
    /// and the item is still added without that picture, matching the C# API.
    pub fn add_shop_items_fallible<F, E>(
        &mut self,
        shops: &ShopBook,
        copy_picture: F,
    ) -> Vec<WikiItem>
    where
        F: FnMut(&str) -> Result<Option<String>, E>,
    {
        self.add_shop_items_impl(shops, copy_picture)
    }

    fn add_shop_items_impl<F, E>(&mut self, shops: &ShopBook, mut copy_picture: F) -> Vec<WikiItem>
    where
        F: FnMut(&str) -> Result<Option<String>, E>,
    {
        // Vec groups preserve the first-occurrence order of LINQ GroupBy.
        let mut groups: Vec<(String, Vec<&super::shop::ShopItem>)> = Vec::new();
        for item in shops.all_items() {
            if item.name.trim().is_empty() {
                continue;
            }
            let key = Self::key_of(Some(&item.name));
            if let Some((_, group)) = groups.iter_mut().find(|(candidate, _)| candidate == &key) {
                group.push(item);
            } else {
                groups.push((key, vec![item]));
            }
        }

        let mut added = Vec::new();
        for (key, group) in groups {
            if self.find_item(Some(&key)).is_some() {
                continue;
            }
            let first = group[0];
            let picture = group
                .iter()
                .find_map(|item| item.picture.as_deref())
                .and_then(|source| copy_picture(source).ok().flatten());
            let effect = group
                .iter()
                .map(|item| item.effect.trim())
                .find(|effect| !effect.is_empty())
                .unwrap_or("")
                .to_owned();
            let item = WikiItem {
                name: first.name.trim().to_owned(),
                effect,
                picture,
                ..WikiItem::default()
            };
            self.items.push(item.clone());
            added.push(item);
        }
        added
    }

    /// Remove a section and return its items to the implicit Unsorted section.
    pub fn remove_section(&mut self, section: &str) {
        let key = Self::key_of(Some(section));
        self.sections
            .retain(|candidate| Self::key_of(Some(candidate)) != key);
        for item in &mut self.items {
            if Self::key_of(Some(&item.section)) == key {
                item.section.clear();
            }
        }
    }

    /// Rename a section and move its items. Returns false for an empty name,
    /// a missing old section, or a name already used by another section.
    pub fn rename_section(&mut self, section: &str, new_name: &str) -> bool {
        let new_name = new_name.trim();
        let old_key = Self::key_of(Some(section));
        let Some(index) = self
            .sections
            .iter()
            .position(|candidate| Self::key_of(Some(candidate)) == old_key)
        else {
            return false;
        };
        if new_name.is_empty() {
            return false;
        }
        if let Some(other) = self.find_section(Some(new_name))
            && Self::key_of(Some(other)) != old_key
        {
            return false;
        }
        let old = self.sections[index].clone();
        self.sections[index] = new_name.to_owned();
        let previous_key = Self::key_of(Some(&old));
        for item in &mut self.items {
            if Self::key_of(Some(&item.section)) == previous_key {
                item.section = new_name.to_owned();
            }
        }
        true
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        crate::json::to_string_pretty(self)
    }

    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        let parsed: Option<Self> = crate::json::from_str_lenient(json)?;
        Ok(parsed.unwrap_or_default().normalized())
    }
}
