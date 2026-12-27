//! Six-slot team records.

use super::{StoredRecord, new_guid};
use crate::json::json_model;
use chrono::{DateTime, Utc};
use std::fmt;

pub const TEAM_SIZE: usize = 6;

fn default_slots() -> Vec<Option<TeamSlot>> {
    (0..TEAM_SIZE).map(|_| None).collect()
}

json_model! {
    pub struct TeamSlot {
        #[serde(rename = "cardId", deserialize_with = "crate::json::null_default")]
        pub card_id: Option<String> => "cardId" = None,
        #[serde(rename = "pokemonName", deserialize_with = "crate::json::null_default")]
        pub pokemon_name: String => "pokemonName" = String::new(),
        #[serde(rename = "nickname", deserialize_with = "crate::json::null_default")]
        pub nickname: String => "nickname" = String::new(),
        #[serde(rename = "level", with = "crate::json::flexible::level_string")]
        pub level: String => "level" = String::new(),
        #[serde(rename = "rarity", deserialize_with = "crate::json::null_default")]
        pub rarity: String => "rarity" = "normal".to_owned(),
        #[serde(rename = "isMega")]
        pub is_mega: bool => "isMega" = false
    }
}

json_model! {
    pub struct TeamRecord {
        #[serde(rename = "id", deserialize_with = "crate::json::null_default")]
        pub id: String => "id" = new_guid(),
        #[serde(rename = "name", deserialize_with = "crate::json::null_default")]
        pub name: String => "name" = String::new(),
        #[serde(rename = "selectedType", deserialize_with = "crate::json::null_default")]
        pub selected_type: String => "selectedType" = "Fire".to_owned(),
        #[serde(rename = "slots")]
        pub slots: Vec<Option<TeamSlot>> => "slots" = default_slots(),
        #[serde(rename = "trainerImagePath", deserialize_with = "crate::json::null_default", skip_serializing_if = "Option::is_none")]
        pub trainer_image_path: Option<String> => "trainerImagePath" = None,
        #[serde(rename = "createdAt", with = "crate::json::datetime_offset")]
        pub created_at: DateTime<Utc> => "createdAt" = Utc::now(),
        #[serde(rename = "updatedAt", with = "crate::json::datetime_offset")]
        pub updated_at: DateTime<Utc> => "updatedAt" = Utc::now()
    }
}

impl TeamRecord {
    pub const SIZE: usize = TEAM_SIZE;

    pub fn display_name(&self) -> String {
        let occupied = self.slots.iter().filter(|slot| slot.is_some()).count();
        format!("{} ({occupied}/{})", self.name, Self::SIZE)
    }

    /// Pad with empty slots or truncate to exactly six entries.
    pub fn normalize(&mut self) -> &mut Self {
        self.slots.resize_with(TEAM_SIZE, || None);
        self.slots.truncate(TEAM_SIZE);
        self
    }

    pub fn normalized(mut self) -> Self {
        self.normalize();
        self
    }

    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        let parsed: Option<Self> = crate::json::from_str_lenient(json)?;
        Ok(parsed.unwrap_or_default().normalized())
    }
}

impl fmt::Display for TeamRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.display_name())
    }
}

impl StoredRecord for TeamRecord {
    fn id(&self) -> &str {
        &self.id
    }

    fn set_id(&mut self, id: String) {
        self.id = id;
    }

    fn display_name(&self) -> String {
        self.display_name()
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
