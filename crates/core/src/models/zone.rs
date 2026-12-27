//! Zone encounter records.

use super::{FolderRecord, StoredRecord, new_guid};
use crate::json::json_model;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::fmt;

json_model! {
    pub struct ZoneSections {
        #[serde(rename = "common", with = "crate::json::vec_ignore_null")]
        pub common: Vec<String> => "common" = Vec::new(),
        #[serde(rename = "uncommon", with = "crate::json::vec_ignore_null")]
        pub uncommon: Vec<String> => "uncommon" = Vec::new(),
        #[serde(rename = "rare", with = "crate::json::vec_ignore_null")]
        pub rare: Vec<String> => "rare" = Vec::new(),
        #[serde(rename = "superRare", with = "crate::json::vec_ignore_null")]
        pub super_rare: Vec<String> => "superRare" = Vec::new()
    }
}

impl ZoneSections {
    pub fn get(&self, tier: ZoneTier) -> &Vec<String> {
        match tier {
            ZoneTier::Common => &self.common,
            ZoneTier::Uncommon => &self.uncommon,
            ZoneTier::Rare => &self.rare,
            ZoneTier::SuperRare => &self.super_rare,
        }
    }

    pub fn get_mut(&mut self, tier: ZoneTier) -> &mut Vec<String> {
        match tier {
            ZoneTier::Common => &mut self.common,
            ZoneTier::Uncommon => &mut self.uncommon,
            ZoneTier::Rare => &mut self.rare,
            ZoneTier::SuperRare => &mut self.super_rare,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ZoneTier {
    Common = 0,
    Uncommon = 1,
    Rare = 2,
    SuperRare = 3,
}

impl Serialize for ZoneTier {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_i32(*self as i32)
    }
}

impl<'de> Deserialize<'de> for ZoneTier {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        let numeric = match &value {
            Value::Number(number) => number.as_i64(),
            Value::String(text) => text.parse::<i64>().ok(),
            _ => None,
        };
        match numeric {
            Some(0) => Ok(Self::Common),
            Some(1) => Ok(Self::Uncommon),
            Some(2) => Ok(Self::Rare),
            Some(3) => Ok(Self::SuperRare),
            _ => Err(serde::de::Error::custom(format!(
                "unknown ZoneTier value: {value}"
            ))),
        }
    }
}

json_model! {
    pub struct ZoneRecord {
        #[serde(rename = "id", deserialize_with = "crate::json::null_default")]
        pub id: String => "id" = new_guid(),
        #[serde(rename = "name", deserialize_with = "crate::json::null_default")]
        pub name: String => "name" = String::new(),
        #[serde(rename = "zoneName", deserialize_with = "crate::json::null_default", skip_serializing_if = "Option::is_none")]
        pub zone_name: Option<String> => "zoneName" = None,
        #[serde(rename = "sections", deserialize_with = "crate::json::null_default")]
        pub sections: ZoneSections => "sections" = ZoneSections::default(),
        #[serde(rename = "folder", deserialize_with = "crate::json::null_default")]
        pub folder: String => "folder" = String::new(),
        #[serde(rename = "createdAt", with = "crate::json::datetime_offset")]
        pub created_at: DateTime<Utc> => "createdAt" = Utc::now(),
        #[serde(rename = "updatedAt", with = "crate::json::datetime_offset")]
        pub updated_at: DateTime<Utc> => "updatedAt" = Utc::now()
    }
}

impl ZoneRecord {
    pub fn display_name(&self) -> &str {
        &self.name
    }
}

impl fmt::Display for ZoneRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.name)
    }
}

impl StoredRecord for ZoneRecord {
    fn id(&self) -> &str {
        &self.id
    }

    fn set_id(&mut self, id: String) {
        self.id = id;
    }

    fn display_name(&self) -> String {
        self.name.clone()
    }

    fn created_at(&self) -> DateTime<Utc> {
        self.created_at
    }

    fn set_created_at(&mut self, value: DateTime<Utc>) {
        self.created_at = value;
    }

    fn updated_at(&self) -> DateTime<Utc> {
        self.updated_at
    }

    fn set_updated_at(&mut self, value: DateTime<Utc>) {
        self.updated_at = value;
    }
}

impl FolderRecord for ZoneRecord {
    fn folder(&self) -> &str {
        &self.folder
    }

    fn set_folder(&mut self, folder: String) {
        self.folder = folder;
    }
}
