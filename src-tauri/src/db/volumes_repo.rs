use rusqlite::{params, Connection};

use crate::domain::drive::VolumeInfo;
use crate::domain::error::{AppError, AppResult};

pub fn upsert_single_volume(conn: &Connection, vol: &VolumeInfo) -> AppResult<()> {
    let is_removable_int: i64 = if vol.is_removable { 1 } else { 0 };
    conn.execute(
        r#"
        INSERT INTO volumes (
            volume_id,
            stable_id_kind,
            current_drive_letter,
            current_mount_point,
            label,
            file_system,
            drive_type,
            is_removable,
            first_seen_at,
            last_seen_at
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)
        ON CONFLICT(volume_id) DO UPDATE SET
            stable_id_kind       = excluded.stable_id_kind,
            current_drive_letter = excluded.current_drive_letter,
            current_mount_point  = excluded.current_mount_point,
            label                = COALESCE(excluded.label, volumes.label),
            file_system          = COALESCE(excluded.file_system, volumes.file_system),
            drive_type           = excluded.drive_type,
            is_removable         = excluded.is_removable,
            last_seen_at         = excluded.last_seen_at
        "#,
        params![
            vol.volume_id,
            vol.stable_id_kind.as_db_str(),
            vol.drive_letter,
            vol.mount_point,
            vol.label,
            vol.file_system,
            vol.drive_type.as_db_str(),
            is_removable_int,
            vol.observed_at,
        ],
    )
    .map_err(|e| {
        AppError::database(
            format!("Failed upserting metadata for volume '{}'.", vol.volume_id),
            e,
        )
    })?;
    Ok(())
}

pub fn upsert_volumes(conn: &mut Connection, volumes: &[VolumeInfo]) -> AppResult<()> {
    let tx = conn
        .transaction()
        .map_err(|e| AppError::database("Failed starting volume metadata transaction.", e))?;

    for vol in volumes {
        upsert_single_volume(&tx, vol)?;
    }

    tx.commit()
        .map_err(|e| AppError::database("Failed committing volume metadata.", e))?;
    Ok(())
}
