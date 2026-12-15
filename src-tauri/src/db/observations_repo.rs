use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{params, Connection};

use crate::domain::drive::{HistoryRange, VolumeCapacity, VolumeObservation};
use crate::domain::error::{AppError, AppResult};

/// Supports 35 full days of 5-minute sampling (10,080 rows) + manual refreshes (~2.1 MiB/volume),
/// guaranteeing 100% coverage of the 30-day chart at every selectable interval.
pub const MAX_OBSERVATIONS_PER_VOLUME: usize = 10_500;
pub const MAX_OBSERVATION_AGE_DAYS: i64 = 90;

fn to_sql_i64(field: &str, bytes: u64) -> AppResult<i64> {
    i64::try_from(bytes).map_err(|_| {
        AppError::Validation(format!(
            "Byte count for '{field}' exceeds SQLite signed 64-bit integer range."
        ))
    })
}

fn from_sql_u64(value: i64) -> u64 {
    if value < 0 {
        0
    } else {
        value as u64
    }
}

pub fn insert_observation(
    conn: &Connection,
    volume_id: &str,
    observed_at: &str,
    capacity: &VolumeCapacity,
    source: &str,
) -> AppResult<i64> {
    let total = to_sql_i64("total_bytes", capacity.total_bytes)?;
    let used = to_sql_i64("used_bytes", capacity.used_bytes)?;
    let free = to_sql_i64("free_bytes", capacity.free_bytes)?;
    let available = to_sql_i64("available_free_bytes", capacity.available_free_bytes)?;

    conn.execute(
        r#"
        INSERT INTO volume_observations (
            volume_id,
            observed_at,
            total_bytes,
            used_bytes,
            free_bytes,
            available_free_bytes,
            source
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
        "#,
        params![volume_id, observed_at, total, used, free, available, source],
    )
    .map_err(|e| AppError::database("Failed inserting volume observation.", e))?;

    Ok(conn.last_insert_rowid())
}

pub fn list_observations(
    conn: &Connection,
    volume_id: &str,
    range: HistoryRange,
    now_utc: DateTime<Utc>,
) -> AppResult<Vec<VolumeObservation>> {
    let cutoff: Option<String> = match range {
        HistoryRange::Hours24 => {
            Some((now_utc - Duration::hours(24)).to_rfc3339_opts(SecondsFormat::Millis, true))
        }
        HistoryRange::Days7 => {
            Some((now_utc - Duration::days(7)).to_rfc3339_opts(SecondsFormat::Millis, true))
        }
        HistoryRange::Days30 => {
            Some((now_utc - Duration::days(30)).to_rfc3339_opts(SecondsFormat::Millis, true))
        }
        HistoryRange::All => None,
    };

    let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<VolumeObservation> {
        let total_raw: i64 = row.get(3)?;
        let used_raw: i64 = row.get(4)?;
        let free_raw: i64 = row.get(5)?;
        let avail_raw: i64 = row.get(6)?;

        Ok(VolumeObservation {
            id: row.get(0)?,
            volume_id: row.get(1)?,
            observed_at: row.get(2)?,
            total_bytes: from_sql_u64(total_raw),
            used_bytes: from_sql_u64(used_raw),
            free_bytes: from_sql_u64(free_raw),
            available_free_bytes: from_sql_u64(avail_raw),
            source: row.get(7)?,
        })
    };

    let mut results = Vec::new();

    if let Some(since_iso) = cutoff {
        let mut stmt = conn
            .prepare(
                r#"
                SELECT id, volume_id, observed_at, total_bytes, used_bytes, free_bytes, available_free_bytes, source
                FROM volume_observations
                WHERE volume_id = ?1 AND observed_at >= ?2
                ORDER BY observed_at ASC
                "#,
            )
            .map_err(|e| AppError::database("Failed preparing ranged observation query.", e))?;

        let iter = stmt
            .query_map(params![volume_id, since_iso], map_row)
            .map_err(|e| AppError::database("Failed executing ranged observation query.", e))?;

        for item in iter {
            results
                .push(item.map_err(|e| AppError::database("Failed decoding observation row.", e))?);
        }
    } else {
        let mut stmt = conn
            .prepare(
                r#"
                SELECT id, volume_id, observed_at, total_bytes, used_bytes, free_bytes, available_free_bytes, source
                FROM volume_observations
                WHERE volume_id = ?1
                ORDER BY observed_at ASC
                "#,
            )
            .map_err(|e| AppError::database("Failed preparing all-time observation query.", e))?;

        let iter = stmt
            .query_map(params![volume_id], map_row)
            .map_err(|e| AppError::database("Failed executing all-time observation query.", e))?;

        for item in iter {
            results
                .push(item.map_err(|e| AppError::database("Failed decoding observation row.", e))?);
        }
    }

    Ok(results)
}

pub fn list_observations_between(
    conn: &Connection,
    volume_id: &str,
    since_iso: &str,
    until_iso: &str,
) -> AppResult<Vec<VolumeObservation>> {
    let mut stmt = conn
        .prepare(
            r#"
            SELECT id, volume_id, observed_at, total_bytes, used_bytes, free_bytes, available_free_bytes, source
            FROM volume_observations
            WHERE volume_id = ?1
              AND observed_at >= ?2
              AND observed_at <= ?3
            ORDER BY observed_at ASC, id ASC
            "#,
        )
        .map_err(|e| AppError::database("Failed preparing windowed observation query.", e))?;

    let iter = stmt
        .query_map(params![volume_id, since_iso, until_iso], |row| {
            let total_raw: i64 = row.get(3)?;
            let used_raw: i64 = row.get(4)?;
            let free_raw: i64 = row.get(5)?;
            let avail_raw: i64 = row.get(6)?;

            Ok(VolumeObservation {
                id: row.get(0)?,
                volume_id: row.get(1)?,
                observed_at: row.get(2)?,
                total_bytes: from_sql_u64(total_raw),
                used_bytes: from_sql_u64(used_raw),
                free_bytes: from_sql_u64(free_raw),
                available_free_bytes: from_sql_u64(avail_raw),
                source: row.get(7)?,
            })
        })
        .map_err(|e| AppError::database("Failed executing windowed observation query.", e))?;

    let mut out = Vec::new();
    for item in iter {
        out.push(item.map_err(|e| AppError::database("Failed decoding observation row.", e))?);
    }
    Ok(out)
}

/// Bounds `volume_observations` per volume to <= `MAX_OBSERVATIONS_PER_VOLUME` (10,500) and
/// prunes non-snapshot-linked observations older than `MAX_OBSERVATION_AGE_DAYS` (90 days),
/// preserving full 30-day history and any observation matching a saved snapshot timestamp.
pub fn prune_observations_for_volume(
    conn: &Connection,
    volume_id: &str,
    now_utc: DateTime<Utc>,
) -> AppResult<()> {
    let age_cutoff = (now_utc - Duration::days(MAX_OBSERVATION_AGE_DAYS))
        .to_rfc3339_opts(SecondsFormat::Millis, true);

    conn.execute(
        r#"
        DELETE FROM volume_observations
        WHERE volume_id = ?1
          AND observed_at < ?2
          AND NOT EXISTS (
              SELECT 1
              FROM scan_snapshots sn
              WHERE sn.volume_id = volume_observations.volume_id
                AND sn.captured_at = volume_observations.observed_at
          )
        "#,
        params![volume_id, age_cutoff],
    )
    .map_err(|e| AppError::database("Failed pruning aged volume observations.", e))?;

    let keep_obs = i64::try_from(MAX_OBSERVATIONS_PER_VOLUME).unwrap_or(10_500);
    conn.execute(
        r#"
        DELETE FROM volume_observations
        WHERE volume_id = ?1
          AND id NOT IN (
              SELECT id
              FROM volume_observations
              WHERE volume_id = ?1
              ORDER BY observed_at DESC, id DESC
              LIMIT ?2
          )
          AND NOT EXISTS (
              SELECT 1
              FROM scan_snapshots sn
              WHERE sn.volume_id = volume_observations.volume_id
                AND sn.captured_at = volume_observations.observed_at
          )
        "#,
        params![volume_id, keep_obs],
    )
    .map_err(|e| AppError::database("Failed bounding volume observations.", e))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{settings_repo, volumes_repo, Database, LATEST_SCHEMA_VERSION};
    use crate::domain::drive::{
        compute_volume_wide_capacity, format_display_name, DriveType, StableIdKind, VolumeInfo,
        VolumeStatus,
    };
    use crate::domain::settings::{MotionPreference, UiDensity, UnitSystem, UserSettings};

    fn sample_volume(volume_id: &str, letter: &str, observed_at: &str) -> VolumeInfo {
        let cap = compute_volume_wide_capacity(
            500_000_000_000,
            120_000_000_000,
            120_000_000_000,
            Some(500_000_000_000),
        )
        .expect("sample capacity");
        VolumeInfo {
            volume_id: volume_id.to_string(),
            stable_id_kind: StableIdKind::VolumeGuid,
            is_stable_id: true,
            drive_letter: Some(letter.to_string()),
            mount_point: format!("{letter}:\\"),
            label: Some("USBData".to_string()),
            display_name: format_display_name(Some("USBData"), Some(letter), DriveType::Removable),
            file_system: Some("NTFS".to_string()),
            drive_type: DriveType::Removable,
            is_removable: true,
            status: VolumeStatus::Ready,
            capacity: Some(cap),
            caller_available_free_bytes: Some(120_000_000_000),
            unavailable_reason: None,
            status_message: None,
            observed_at: observed_at.to_string(),
            container_id: None,
            capacity_note: None,
            is_case_sensitive: None,
        }
    }

    #[test]
    fn initializes_on_first_launch_and_preserves_settings_across_reopen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("gravity.db");

        {
            let db = Database::open(db_path.clone()).expect("first open");
            assert_eq!(db.schema_version().expect("version"), LATEST_SCHEMA_VERSION);

            let initial = db
                .with_conn(|c| settings_repo::load_settings(c))
                .expect("load");
            assert_eq!(initial, UserSettings::default());

            let custom = UserSettings {
                unit_system: UnitSystem::IecBinary,
                sidebar_collapsed: true,
                show_header_drive_summary: false,
                ui_density: UiDensity::Comfortable,
                motion_preference: MotionPreference::Reduced,
                telemetry_enabled: true, // should be sanitized to false!
                ..UserSettings::default()
            };
            let saved = db
                .with_conn(|c| settings_repo::save_settings(c, &custom))
                .expect("save");
            assert!(!saved.telemetry_enabled);
        }

        // Reopen database from disk and verify persistence + reset defaults
        {
            let db_reopened = Database::open(db_path).expect("reopen");
            let loaded = db_reopened
                .with_conn(|c| settings_repo::load_settings(c))
                .expect("load reopened");
            assert_eq!(loaded.unit_system, UnitSystem::IecBinary);
            assert!(loaded.sidebar_collapsed);
            assert!(!loaded.show_header_drive_summary);
            assert_eq!(loaded.ui_density, UiDensity::Comfortable);
            assert_eq!(loaded.motion_preference, MotionPreference::Reduced);
            assert!(!loaded.telemetry_enabled);

            let reset = db_reopened
                .with_conn(settings_repo::reset_settings)
                .expect("reset");
            assert_eq!(reset, UserSettings::default());
        }
    }

    #[test]
    fn tracks_volume_across_drive_letter_change_and_filters_observations() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path().join("gravity.db")).expect("open");

        let vol_id = "vol:{11111111-2222-3333-4444-555555555555}";
        let now = Utc::now();
        let ten_days_ago = (now - Duration::days(10)).to_rfc3339_opts(SecondsFormat::Millis, true);
        let two_hours_ago = (now - Duration::hours(2)).to_rfc3339_opts(SecondsFormat::Millis, true);

        db.with_conn(|conn| {
            let v1 = sample_volume(vol_id, "E", &ten_days_ago);
            volumes_repo::upsert_volumes(conn, std::slice::from_ref(&v1))?;
            insert_observation(
                conn,
                vol_id,
                &ten_days_ago,
                v1.capacity.as_ref().unwrap(),
                "test_seed",
            )?;

            // Simulate removable USB drive reassigned from E: to F:
            let v2 = sample_volume(vol_id, "F", &two_hours_ago);
            volumes_repo::upsert_volumes(conn, std::slice::from_ref(&v2))?;
            insert_observation(
                conn,
                vol_id,
                &two_hours_ago,
                v2.capacity.as_ref().unwrap(),
                "test_seed",
            )?;

            let current_letter: Option<String> = conn
                .query_row(
                    "SELECT current_drive_letter FROM volumes WHERE volume_id = ?1",
                    params![vol_id],
                    |r| r.get(0),
                )
                .expect("query letter");
            assert_eq!(current_letter.as_deref(), Some("F"));

            let last_24h = list_observations(conn, vol_id, HistoryRange::Hours24, now)?;
            assert_eq!(last_24h.len(), 1);

            let last_30d = list_observations(conn, vol_id, HistoryRange::Days30, now)?;
            assert_eq!(last_30d.len(), 2);

            Ok(())
        })
        .expect("volume & observation test");
    }
}
