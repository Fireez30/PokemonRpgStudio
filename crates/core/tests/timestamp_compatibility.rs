use chrono::{DateTime, TimeZone, Timelike, Utc};
use pokemon_rpg_studio_core::json::datetime_offset;
use pokemon_rpg_studio_core::models::{SheetRecord, StoredRecord, TeamRecord, ZoneRecord};
use serde::Serialize;

fn at(nanoseconds: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2024, 1, 2, 3, 4, 5)
        .single()
        .unwrap()
        .with_nanosecond(nanoseconds)
        .unwrap()
}

fn assert_timestamps<T: Serialize>(value: &T, created: &str, updated: &str) {
    let json = serde_json::to_value(value).unwrap();
    assert_eq!(json["createdAt"].as_str(), Some(created));
    assert_eq!(json["updatedAt"].as_str(), Some(updated));
    assert!(!json.to_string().contains('Z'));
}

fn assert_stored_record<T: StoredRecord>(record: &T) {
    let _ = record.id();
    let _ = record.created_at();
    let _ = record.updated_at();
    let _ = record.display_name();
}

#[test]
fn sheet_record_emits_datetime_offset_with_numeric_utc_offset() {
    let record = SheetRecord {
        created_at: at(123_456_700),
        updated_at: at(120_000_000),
        ..SheetRecord::default()
    };
    assert_timestamps(
        &record,
        "2024-01-02T03:04:05.1234567+00:00",
        "2024-01-02T03:04:05.12+00:00",
    );
    assert_stored_record(&record);
}

#[test]
fn team_record_emits_datetime_offset_and_omits_zero_fraction() {
    let record = TeamRecord {
        created_at: at(0),
        updated_at: at(1_000_000),
        ..TeamRecord::default()
    };
    assert_timestamps(
        &record,
        "2024-01-02T03:04:05+00:00",
        "2024-01-02T03:04:05.001+00:00",
    );
    assert_stored_record(&record);
}

#[test]
fn zone_record_emits_datetime_offset_with_numeric_utc_offset() {
    let record = ZoneRecord {
        created_at: at(100_000_000),
        updated_at: at(123_400_000),
        ..ZoneRecord::default()
    };
    assert_timestamps(
        &record,
        "2024-01-02T03:04:05.1+00:00",
        "2024-01-02T03:04:05.1234+00:00",
    );
    assert_stored_record(&record);
}

#[test]
fn fractions_are_limited_to_datetime_offset_tick_precision() {
    assert_eq!(
        datetime_offset::format(&at(123_456_799)),
        "2024-01-02T03:04:05.1234567+00:00"
    );
    assert_eq!(
        datetime_offset::format(&at(99)),
        "2024-01-02T03:04:05+00:00"
    );
}

#[test]
fn reads_z_and_numeric_offsets_and_normalizes_them_to_utc() {
    let record: SheetRecord = serde_json::from_str(
        r#"{
            "createdAt":"2026-05-07T09:45:12.931Z",
            "updatedAt":"2026-05-07T10:30:52.338+02:00"
        }"#,
    )
    .unwrap();
    assert_eq!(
        datetime_offset::format(&record.created_at),
        "2026-05-07T09:45:12.931+00:00"
    );
    assert_eq!(
        datetime_offset::format(&record.updated_at),
        "2026-05-07T08:30:52.338+00:00"
    );

    let json = serde_json::to_string(&record).unwrap();
    let round_trip: SheetRecord = serde_json::from_str(&json).unwrap();
    assert_eq!(round_trip.created_at, record.created_at);
    assert_eq!(round_trip.updated_at, record.updated_at);
}
