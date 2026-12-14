#![forbid(unsafe_code)]

use rusqlite::{params, Connection, OptionalExtension};

use crate::domain::drive::{format_display_name, DriveType, StableIdKind};
use crate::domain::error::{AppError, AppResult};
use crate::domain::monitoring::StorageDropAlert;

pub const MAX_ALERTS_PER_VOLUME: usize = 50;
pub const MAX_RECENT_ALERTS_LISTED: usize = 25;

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

fn parse_drive_type(raw: &str) -> DriveType {
    match raw {
        "fixed" => DriveType::Fixed,
        "removable" => DriveType::Removable,
        "ramdisk" => DriveType::Ramdisk,
        _ => DriveType::Other,
    }
}

fn parse_stable_id_kind(raw: &str) -> StableIdKind {
    match raw {
        "volume_guid" => StableIdKind::VolumeGuid,
        "volume_serial" => StableIdKind::VolumeSerial,
        _ => StableIdKind::MountFallback,
    }
}

#[derive(Debug, Clone)]
pub struct MonitoredVolumeRow {
    pub volume_id: String,
    pub enabled: bool,
    pub last_checked_at: Option<String>,
    pub last_status: String,
    pub last_total_bytes: Option<u64>,
    pub last_free_bytes: Option<u64>,
    pub last_error: Option<String>,
    pub epoch_anchor_at: Option<String>,
    pub alert_anchor_at: Option<String>,
    pub last_alert_at: Option<String>,
    pub cooldown_until: Option<String>,
    pub stable_id_kind: StableIdKind,
    pub current_drive_letter: Option<String>,
    pub current_mount_point: String,
    pub label: Option<String>,
    pub drive_type: DriveType,
    pub is_removable: bool,
}

impl MonitoredVolumeRow {
    pub fn display_name(&self) -> String {
        format_display_name(
            self.label.as_deref(),
            self.current_drive_letter.as_deref(),
            self.drive_type,
        )
    }

    pub fn is_stable_id(&self) -> bool {
        self.stable_id_kind != StableIdKind::MountFallback
    }
}

#[derive(Debug, Clone)]
pub struct MonitoredCheckUpdate<'a> {
    pub volume_id: &'a str,
    pub checked_at: &'a str,
    pub last_status: &'a str,
    pub last_total_bytes: Option<u64>,
    pub last_free_bytes: Option<u64>,
    pub last_error: Option<&'a str>,
    pub epoch_anchor_at: Option<&'a str>,
    pub alert_anchor_at: Option<&'a str>,
    pub last_alert_at: Option<&'a str>,
    pub cooldown_until: Option<&'a str>,
}

pub fn set_volume_monitoring_enabled(
    conn: &Connection,
    volume_id: &str,
    enabled: bool,
    now_iso: &str,
) -> AppResult<()> {
    let exists: i64 = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM volumes WHERE volume_id = ?1)",
            params![volume_id],
            |row| row.get(0),
        )
        .map_err(|e| {
            AppError::database("Failed verifying volume before toggling monitoring.", e)
        })?;

    if exists == 0 {
        return Err(AppError::VolumeNotFound(volume_id.to_string()));
    }

    let enabled_int = i64::from(enabled);
    conn.execute(
        r#"
        INSERT INTO monitored_volumes (
            volume_id,
            enabled,
            added_at,
            updated_at,
            last_status,
            epoch_anchor_at,
            cooldown_until
        )
        VALUES (?1, ?2, ?3, ?3, 'idle', NULL, NULL)
        ON CONFLICT(volume_id) DO UPDATE SET
            enabled         = excluded.enabled,
            updated_at      = excluded.updated_at,
            epoch_anchor_at = NULL,
            cooldown_until  = CASE WHEN excluded.enabled = 0 THEN NULL ELSE monitored_volumes.cooldown_until END
        "#,
        params![volume_id, enabled_int, now_iso],
    )
    .map_err(|e| AppError::database("Failed updating monitored volume toggle.", e))?;

    Ok(())
}

pub fn clear_all_epoch_anchors(conn: &Connection) -> AppResult<()> {
    conn.execute("UPDATE monitored_volumes SET epoch_anchor_at = NULL", [])
        .map_err(|e| AppError::database("Failed clearing monitoring epoch anchors.", e))?;
    Ok(())
}

pub fn count_enabled_monitored_volumes(conn: &Connection) -> AppResult<usize> {
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM monitored_volumes WHERE enabled = 1",
            [],
            |row| row.get(0),
        )
        .map_err(|e| AppError::database("Failed counting enabled monitored volumes.", e))?;
    Ok(usize::try_from(count.max(0)).unwrap_or(0))
}

pub fn list_monitored_volume_rows(conn: &Connection) -> AppResult<Vec<MonitoredVolumeRow>> {
    let mut stmt = conn
        .prepare(
            r#"
            SELECT
                mv.volume_id,
                mv.enabled,
                mv.last_checked_at,
                mv.last_status,
                mv.last_total_bytes,
                mv.last_free_bytes,
                mv.last_error,
                mv.epoch_anchor_at,
                mv.alert_anchor_at,
                mv.last_alert_at,
                mv.cooldown_until,
                v.stable_id_kind,
                v.current_drive_letter,
                v.current_mount_point,
                v.label,
                v.drive_type,
                v.is_removable
            FROM monitored_volumes mv
            INNER JOIN volumes v ON v.volume_id = mv.volume_id
            ORDER BY
                COALESCE(v.current_drive_letter, v.current_mount_point) ASC,
                mv.volume_id ASC
            "#,
        )
        .map_err(|e| AppError::database("Failed preparing monitored volumes query.", e))?;

    let iter = stmt
        .query_map([], |row| {
            let enabled_int: i64 = row.get(1)?;
            let total_opt: Option<i64> = row.get(4)?;
            let free_opt: Option<i64> = row.get(5)?;
            let stable_raw: String = row.get(11)?;
            let drive_type_raw: String = row.get(15)?;
            let is_rem_int: i64 = row.get(16)?;

            Ok(MonitoredVolumeRow {
                volume_id: row.get(0)?,
                enabled: enabled_int != 0,
                last_checked_at: row.get(2)?,
                last_status: row.get(3)?,
                last_total_bytes: total_opt.map(from_sql_u64),
                last_free_bytes: free_opt.map(from_sql_u64),
                last_error: row.get(6)?,
                epoch_anchor_at: row.get(7)?,
                alert_anchor_at: row.get(8)?,
                last_alert_at: row.get(9)?,
                cooldown_until: row.get(10)?,
                stable_id_kind: parse_stable_id_kind(&stable_raw),
                current_drive_letter: row.get(12)?,
                current_mount_point: row.get(13)?,
                label: row.get(14)?,
                drive_type: parse_drive_type(&drive_type_raw),
                is_removable: is_rem_int != 0,
            })
        })
        .map_err(|e| AppError::database("Failed reading monitored volumes.", e))?;

    let mut out = Vec::new();
    for item in iter {
        out.push(item.map_err(|e| AppError::database("Failed decoding monitored volume row.", e))?);
    }
    Ok(out)
}

pub fn update_monitored_volume_check(
    conn: &Connection,
    upd: &MonitoredCheckUpdate<'_>,
) -> AppResult<()> {
    let total_sql = upd
        .last_total_bytes
        .map(|b| to_sql_i64("last_total_bytes", b))
        .transpose()?;
    let free_sql = upd
        .last_free_bytes
        .map(|b| to_sql_i64("last_free_bytes", b))
        .transpose()?;

    conn.execute(
        r#"
        UPDATE monitored_volumes
        SET updated_at       = ?2,
            last_checked_at  = ?2,
            last_status      = ?3,
            last_total_bytes = ?4,
            last_free_bytes  = ?5,
            last_error       = ?6,
            epoch_anchor_at  = ?7,
            alert_anchor_at  = ?8,
            last_alert_at    = ?9,
            cooldown_until   = ?10
        WHERE volume_id = ?1
        "#,
        params![
            upd.volume_id,
            upd.checked_at,
            upd.last_status,
            total_sql,
            free_sql,
            upd.last_error,
            upd.epoch_anchor_at,
            upd.alert_anchor_at,
            upd.last_alert_at,
            upd.cooldown_until,
        ],
    )
    .map_err(|e| AppError::database("Failed updating monitored volume check result.", e))?;

    Ok(())
}

pub fn insert_storage_alert_and_prune(
    conn: &Connection,
    alert: &StorageDropAlert,
) -> AppResult<()> {
    let dur_sql = to_sql_i64("window_duration_secs", alert.window_duration_secs)?;
    let prev_sql = to_sql_i64("previous_free_bytes", alert.previous_free_bytes)?;
    let curr_sql = to_sql_i64("current_free_bytes", alert.current_free_bytes)?;
    let drop_sql = to_sql_i64("dropped_bytes", alert.dropped_bytes)?;
    let total_sql = to_sql_i64("total_bytes_at_alert", alert.total_bytes_at_alert)?;
    let thresh_sql = to_sql_i64("threshold_bytes", alert.threshold_bytes)?;
    let ack_int = i64::from(alert.acknowledged);

    conn.execute(
        r#"
        INSERT INTO storage_alerts (
            alert_id,
            volume_id,
            drive_display_name,
            mount_point_at_alert,
            detected_at,
            window_started_at,
            window_duration_secs,
            previous_free_bytes,
            current_free_bytes,
            dropped_bytes,
            total_bytes_at_alert,
            threshold_bytes,
            acknowledged
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
        "#,
        params![
            &alert.alert_id,
            &alert.volume_id,
            &alert.drive_display_name,
            &alert.mount_point_at_alert,
            &alert.detected_at,
            &alert.window_started_at,
            dur_sql,
            prev_sql,
            curr_sql,
            drop_sql,
            total_sql,
            thresh_sql,
            ack_int,
        ],
    )
    .map_err(|e| AppError::database("Failed inserting storage drop alert.", e))?;

    let keep = i64::try_from(MAX_ALERTS_PER_VOLUME).unwrap_or(50);
    conn.execute(
        r#"
        DELETE FROM storage_alerts
        WHERE volume_id = ?1
          AND alert_id NOT IN (
              SELECT alert_id
              FROM storage_alerts
              WHERE volume_id = ?1
              ORDER BY detected_at DESC, rowid DESC
              LIMIT ?2
          )
        "#,
        params![&alert.volume_id, keep],
    )
    .map_err(|e| AppError::database("Failed pruning old storage alerts.", e))?;

    Ok(())
}

pub fn list_recent_alerts(conn: &Connection, limit: usize) -> AppResult<Vec<StorageDropAlert>> {
    let lim = i64::try_from(limit.clamp(1, 200)).unwrap_or(25);
    let mut stmt = conn
        .prepare(
            r#"
            SELECT
                alert_id,
                volume_id,
                drive_display_name,
                mount_point_at_alert,
                detected_at,
                window_started_at,
                window_duration_secs,
                previous_free_bytes,
                current_free_bytes,
                dropped_bytes,
                total_bytes_at_alert,
                threshold_bytes,
                acknowledged
            FROM storage_alerts
            ORDER BY acknowledged ASC, detected_at DESC, rowid DESC
            LIMIT ?1
            "#,
        )
        .map_err(|e| AppError::database("Failed preparing storage alerts query.", e))?;

    let iter = stmt
        .query_map(params![lim], |row| {
            let dur_raw: i64 = row.get(6)?;
            let prev_raw: i64 = row.get(7)?;
            let curr_raw: i64 = row.get(8)?;
            let drop_raw: i64 = row.get(9)?;
            let total_raw: i64 = row.get(10)?;
            let thresh_raw: i64 = row.get(11)?;
            let ack_raw: i64 = row.get(12)?;

            Ok(StorageDropAlert {
                alert_id: row.get(0)?,
                volume_id: row.get(1)?,
                drive_display_name: row.get(2)?,
                mount_point_at_alert: row.get(3)?,
                detected_at: row.get(4)?,
                window_started_at: row.get(5)?,
                window_duration_secs: from_sql_u64(dur_raw),
                previous_free_bytes: from_sql_u64(prev_raw),
                current_free_bytes: from_sql_u64(curr_raw),
                dropped_bytes: from_sql_u64(drop_raw),
                total_bytes_at_alert: from_sql_u64(total_raw),
                threshold_bytes: from_sql_u64(thresh_raw),
                acknowledged: ack_raw != 0,
            })
        })
        .map_err(|e| AppError::database("Failed executing storage alerts query.", e))?;

    let mut out = Vec::new();
    for item in iter {
        out.push(item.map_err(|e| AppError::database("Failed decoding storage alert row.", e))?);
    }
    Ok(out)
}

pub fn list_alerts_for_volume(
    conn: &Connection,
    volume_id: &str,
    limit: usize,
) -> AppResult<Vec<StorageDropAlert>> {
    let lim = i64::try_from(limit.clamp(1, 200)).unwrap_or(25);
    let mut stmt = conn
        .prepare(
            r#"
            SELECT
                alert_id,
                volume_id,
                drive_display_name,
                mount_point_at_alert,
                detected_at,
                window_started_at,
                window_duration_secs,
                previous_free_bytes,
                current_free_bytes,
                dropped_bytes,
                total_bytes_at_alert,
                threshold_bytes,
                acknowledged
            FROM storage_alerts
            WHERE volume_id = ?1
            ORDER BY detected_at DESC, rowid DESC
            LIMIT ?2
            "#,
        )
        .map_err(|e| AppError::database("Failed preparing volume storage alerts query.", e))?;

    let iter = stmt
        .query_map(params![volume_id, lim], |row| {
            let dur_raw: i64 = row.get(6)?;
            let prev_raw: i64 = row.get(7)?;
            let curr_raw: i64 = row.get(8)?;
            let drop_raw: i64 = row.get(9)?;
            let total_raw: i64 = row.get(10)?;
            let thresh_raw: i64 = row.get(11)?;
            let ack_raw: i64 = row.get(12)?;

            Ok(StorageDropAlert {
                alert_id: row.get(0)?,
                volume_id: row.get(1)?,
                drive_display_name: row.get(2)?,
                mount_point_at_alert: row.get(3)?,
                detected_at: row.get(4)?,
                window_started_at: row.get(5)?,
                window_duration_secs: from_sql_u64(dur_raw),
                previous_free_bytes: from_sql_u64(prev_raw),
                current_free_bytes: from_sql_u64(curr_raw),
                dropped_bytes: from_sql_u64(drop_raw),
                total_bytes_at_alert: from_sql_u64(total_raw),
                threshold_bytes: from_sql_u64(thresh_raw),
                acknowledged: ack_raw != 0,
            })
        })
        .map_err(|e| AppError::database("Failed executing volume storage alerts query.", e))?;

    let mut out = Vec::new();
    for item in iter {
        out.push(item.map_err(|e| AppError::database("Failed decoding storage alert row.", e))?);
    }
    Ok(out)
}

pub fn get_latest_unacknowledged_alert(conn: &Connection) -> AppResult<Option<StorageDropAlert>> {
    conn.query_row(
        r#"
        SELECT
            alert_id,
            volume_id,
            drive_display_name,
            mount_point_at_alert,
            detected_at,
            window_started_at,
            window_duration_secs,
            previous_free_bytes,
            current_free_bytes,
            dropped_bytes,
            total_bytes_at_alert,
            threshold_bytes,
            acknowledged
        FROM storage_alerts
        WHERE acknowledged = 0
        ORDER BY detected_at DESC, rowid DESC
        LIMIT 1
        "#,
        [],
        |row| {
            let dur_raw: i64 = row.get(6)?;
            let prev_raw: i64 = row.get(7)?;
            let curr_raw: i64 = row.get(8)?;
            let drop_raw: i64 = row.get(9)?;
            let total_raw: i64 = row.get(10)?;
            let thresh_raw: i64 = row.get(11)?;
            let ack_raw: i64 = row.get(12)?;

            Ok(StorageDropAlert {
                alert_id: row.get(0)?,
                volume_id: row.get(1)?,
                drive_display_name: row.get(2)?,
                mount_point_at_alert: row.get(3)?,
                detected_at: row.get(4)?,
                window_started_at: row.get(5)?,
                window_duration_secs: from_sql_u64(dur_raw),
                previous_free_bytes: from_sql_u64(prev_raw),
                current_free_bytes: from_sql_u64(curr_raw),
                dropped_bytes: from_sql_u64(drop_raw),
                total_bytes_at_alert: from_sql_u64(total_raw),
                threshold_bytes: from_sql_u64(thresh_raw),
                acknowledged: ack_raw != 0,
            })
        },
    )
    .optional()
    .map_err(|e| AppError::database("Failed querying latest unacknowledged alert.", e))
}

pub fn count_unacknowledged_alerts(conn: &Connection) -> AppResult<usize> {
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM storage_alerts WHERE acknowledged = 0",
            [],
            |row| row.get(0),
        )
        .map_err(|e| AppError::database("Failed counting unacknowledged alerts.", e))?;
    Ok(usize::try_from(count.max(0)).unwrap_or(0))
}

pub fn acknowledge_alerts(
    conn: &Connection,
    alert_id: Option<&str>,
    volume_id: Option<&str>,
) -> AppResult<()> {
    match (alert_id, volume_id) {
        (Some(aid), _) => {
            conn.execute(
                "UPDATE storage_alerts SET acknowledged = 1 WHERE alert_id = ?1",
                params![aid],
            )
            .map_err(|e| AppError::database("Failed acknowledging storage alert.", e))?;
        }
        (None, Some(vid)) => {
            conn.execute(
                "UPDATE storage_alerts SET acknowledged = 1 WHERE volume_id = ?1 AND acknowledged = 0",
                params![vid],
            )
            .map_err(|e| AppError::database("Failed acknowledging volume storage alerts.", e))?;
        }
        (None, None) => {
            conn.execute(
                "UPDATE storage_alerts SET acknowledged = 1 WHERE acknowledged = 0",
                [],
            )
            .map_err(|e| AppError::database("Failed acknowledging all storage alerts.", e))?;
        }
    }
    Ok(())
}
