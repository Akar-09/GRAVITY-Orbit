use std::collections::HashMap;

use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection};

use crate::domain::cleanup::VerifiedPersonalRoot;
use crate::domain::error::{AppError, AppResult};
use crate::domain::settings::UserSettings;

const KEY_APPEARANCE: &str = "appearance";
const KEY_UNIT_SYSTEM: &str = "unit_system";
const KEY_SIDEBAR_COLLAPSED: &str = "sidebar_collapsed";
const KEY_SHOW_HEADER_DRIVE_SUMMARY: &str = "show_header_drive_summary";
const KEY_UI_DENSITY: &str = "ui_density";
const KEY_MOTION_PREFERENCE: &str = "motion_preference";
const KEY_TELEMETRY_ENABLED: &str = "telemetry_enabled";
const KEY_MONITORING_PAUSED: &str = "monitoring_paused";
const KEY_MONITORING_INTERVAL_SECS: &str = "monitoring_interval_secs";
const KEY_SUDDEN_DROP_THRESHOLD_BYTES: &str = "sudden_drop_threshold_bytes";
const KEY_ALERT_COOLDOWN_SECS: &str = "alert_cooldown_secs";
const KEY_DESKTOP_NOTIFICATIONS_ENABLED: &str = "desktop_notifications_enabled";
const KEY_CLOSE_TO_TRAY_WHEN_MONITORING: &str = "close_to_tray_when_monitoring";
const KEY_CLEANUP_BUILD_STALE_DAYS: &str = "cleanup_build_stale_days";
const KEY_CUSTOM_QUARANTINE_ROOT: &str = "custom_quarantine_root";
const KEY_AI_SUMMARY_MODE: &str = "ai_summary_mode";
const KEY_AI_PROVIDER_FORMAT: &str = "ai_provider_format";
const KEY_AI_ENDPOINT_URL: &str = "ai_endpoint_url";
const KEY_AI_MODEL_NAME: &str = "ai_model_name";
const KEY_VERIFIED_PERSONAL_ROOTS: &str = "verified_personal_roots";

pub fn ensure_defaults(conn: &mut Connection) -> AppResult<()> {
    let existing_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM settings", [], |row| row.get(0))
        .map_err(|e| AppError::database("Failed checking initial settings.", e))?;

    if existing_count == 0 {
        save_settings(conn, &UserSettings::default())?;
    }
    Ok(())
}

pub fn load_settings(conn: &Connection) -> AppResult<UserSettings> {
    let mut stmt = conn
        .prepare("SELECT key, value_json FROM settings")
        .map_err(|e| AppError::database("Failed preparing settings query.", e))?;

    let rows = stmt
        .query_map([], |row| {
            let key: String = row.get(0)?;
            let val: String = row.get(1)?;
            Ok((key, val))
        })
        .map_err(|e| AppError::database("Failed reading settings rows.", e))?;

    let mut map = HashMap::new();
    for row in rows {
        let (k, v) = row.map_err(|e| AppError::database("Failed decoding settings row.", e))?;
        map.insert(k, v);
    }

    let mut settings = UserSettings::default();

    if let Some(raw) = map.get(KEY_APPEARANCE) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.appearance = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_UNIT_SYSTEM) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.unit_system = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_SIDEBAR_COLLAPSED) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.sidebar_collapsed = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_SHOW_HEADER_DRIVE_SUMMARY) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.show_header_drive_summary = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_UI_DENSITY) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.ui_density = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_MOTION_PREFERENCE) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.motion_preference = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_MONITORING_PAUSED) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.monitoring_paused = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_MONITORING_INTERVAL_SECS) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.monitoring_interval_secs = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_SUDDEN_DROP_THRESHOLD_BYTES) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.sudden_drop_threshold_bytes = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_ALERT_COOLDOWN_SECS) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.alert_cooldown_secs = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_DESKTOP_NOTIFICATIONS_ENABLED) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.desktop_notifications_enabled = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_CLOSE_TO_TRAY_WHEN_MONITORING) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.close_to_tray_when_monitoring = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_CLEANUP_BUILD_STALE_DAYS) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.cleanup_build_stale_days = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_CUSTOM_QUARANTINE_ROOT) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.custom_quarantine_root = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_AI_SUMMARY_MODE) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.ai_summary_mode = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_AI_PROVIDER_FORMAT) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.ai_provider_format = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_AI_ENDPOINT_URL) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.ai_endpoint_url = parsed;
        }
    }
    if let Some(raw) = map.get(KEY_AI_MODEL_NAME) {
        if let Ok(parsed) = serde_json::from_str(raw) {
            settings.ai_model_name = parsed;
        }
    }

    Ok(settings.sanitized())
}

pub fn save_settings(conn: &mut Connection, incoming: &UserSettings) -> AppResult<UserSettings> {
    let clean = incoming.clone().sanitized();
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);

    let entries: [(&str, String); 19] = [
        (
            KEY_APPEARANCE,
            serde_json::to_string(&clean.appearance)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_UNIT_SYSTEM,
            serde_json::to_string(&clean.unit_system)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_SIDEBAR_COLLAPSED,
            serde_json::to_string(&clean.sidebar_collapsed)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_SHOW_HEADER_DRIVE_SUMMARY,
            serde_json::to_string(&clean.show_header_drive_summary)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_UI_DENSITY,
            serde_json::to_string(&clean.ui_density)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_MOTION_PREFERENCE,
            serde_json::to_string(&clean.motion_preference)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_TELEMETRY_ENABLED,
            serde_json::to_string(&false).map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_MONITORING_PAUSED,
            serde_json::to_string(&clean.monitoring_paused)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_MONITORING_INTERVAL_SECS,
            serde_json::to_string(&clean.monitoring_interval_secs)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_SUDDEN_DROP_THRESHOLD_BYTES,
            serde_json::to_string(&clean.sudden_drop_threshold_bytes)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_ALERT_COOLDOWN_SECS,
            serde_json::to_string(&clean.alert_cooldown_secs)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_DESKTOP_NOTIFICATIONS_ENABLED,
            serde_json::to_string(&clean.desktop_notifications_enabled)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_CLOSE_TO_TRAY_WHEN_MONITORING,
            serde_json::to_string(&clean.close_to_tray_when_monitoring)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_CLEANUP_BUILD_STALE_DAYS,
            serde_json::to_string(&clean.cleanup_build_stale_days)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_CUSTOM_QUARANTINE_ROOT,
            serde_json::to_string(&clean.custom_quarantine_root)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_AI_SUMMARY_MODE,
            serde_json::to_string(&clean.ai_summary_mode)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_AI_PROVIDER_FORMAT,
            serde_json::to_string(&clean.ai_provider_format)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_AI_ENDPOINT_URL,
            serde_json::to_string(&clean.ai_endpoint_url)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
        (
            KEY_AI_MODEL_NAME,
            serde_json::to_string(&clean.ai_model_name)
                .map_err(|e| AppError::Internal(e.to_string()))?,
        ),
    ];

    let tx = conn
        .transaction()
        .map_err(|e| AppError::database("Failed starting settings transaction.", e))?;

    for (key, value_json) in entries {
        tx.execute(
            r#"
            INSERT INTO settings (key, value_json, updated_at)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(key) DO UPDATE SET
                value_json = excluded.value_json,
                updated_at = excluded.updated_at
            "#,
            params![key, value_json, now],
        )
        .map_err(|e| AppError::database(format!("Failed saving setting '{key}'."), e))?;
    }

    tx.commit()
        .map_err(|e| AppError::database("Failed committing settings update.", e))?;

    Ok(clean)
}

pub fn reset_settings(conn: &mut Connection) -> AppResult<UserSettings> {
    save_settings(conn, &UserSettings::default())
}

pub fn load_verified_personal_roots(conn: &Connection) -> AppResult<Vec<VerifiedPersonalRoot>> {
    let raw_opt: Option<String> = match conn.query_row(
        "SELECT value_json FROM settings WHERE key = ?1",
        params![KEY_VERIFIED_PERSONAL_ROOTS],
        |row| row.get(0),
    ) {
        Ok(v) => Some(v),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => {
            return Err(AppError::database(
                "Failed reading verified personal roots.",
                e,
            ))
        }
    };

    if let Some(raw) = raw_opt {
        if let Ok(parsed) = serde_json::from_str::<Vec<VerifiedPersonalRoot>>(&raw) {
            return Ok(parsed);
        }
    }
    Ok(Vec::new())
}

pub fn save_verified_personal_roots(
    conn: &mut Connection,
    roots: &[VerifiedPersonalRoot],
) -> AppResult<()> {
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let value_json = serde_json::to_string(roots).map_err(|e| AppError::Internal(e.to_string()))?;
    conn.execute(
        r#"
        INSERT INTO settings (key, value_json, updated_at)
        VALUES (?1, ?2, ?3)
        ON CONFLICT(key) DO UPDATE SET
            value_json = excluded.value_json,
            updated_at = excluded.updated_at
        "#,
        params![KEY_VERIFIED_PERSONAL_ROOTS, value_json, now],
    )
    .map_err(|e| AppError::database("Failed saving verified personal roots.", e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::domain::settings::AppearanceMode;

    #[test]
    fn persists_light_and_dark_appearance_round_trip() {
        let temp = tempfile::tempdir().expect("tempdir");
        let db = Database::open(temp.path().join("settings.db")).expect("sqlite db");
        db.with_conn(|conn| {
            let initial = load_settings(&*conn)?;
            assert_eq!(initial.appearance, AppearanceMode::Dark);

            let mut next = initial.clone();
            next.appearance = AppearanceMode::Light;
            let saved = save_settings(conn, &next)?;
            assert_eq!(saved.appearance, AppearanceMode::Light);

            let reloaded = load_settings(&*conn)?;
            assert_eq!(reloaded.appearance, AppearanceMode::Light);

            let reset = reset_settings(conn)?;
            assert_eq!(reset.appearance, AppearanceMode::Dark);
            Ok(())
        })
        .expect("settings round-trip");
    }
}
