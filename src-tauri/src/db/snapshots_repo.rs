use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};

use crate::db::{observations_repo, scans_repo, trees_repo};
use crate::domain::detective::{
    SnapshotBudgetSkipKind, SnapshotCaptureMode, SnapshotListResponse, SnapshotSaveOutcome,
    SnapshotStorageStats, SnapshotSummary,
};
use crate::domain::error::{AppError, AppResult};
use crate::domain::scan::ScanOutcome;
use crate::scanner::tree_index::TREE_BINARY_FORMAT_VERSION;

pub const MAX_SNAPSHOTS_PER_VOLUME: usize = 8;
pub const MAX_SNAPSHOT_BYTES_PER_VOLUME: u64 = 64 * 1024 * 1024;
pub const MAX_TOTAL_SNAPSHOT_BYTES: u64 = 192 * 1024 * 1024;
pub const MAX_UNREFERENCED_SUMMARIES_PER_VOLUME: usize = 50;
pub use crate::db::observations_repo::MAX_OBSERVATIONS_PER_VOLUME;
const MAX_SNAPSHOT_LABEL_CHARS: usize = 80;

fn from_sql_u64(val: i64) -> u64 {
    if val < 0 {
        0
    } else {
        val as u64
    }
}

pub fn sanitize_snapshot_label(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cleaned: String = trimmed
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_SNAPSHOT_LABEL_CHARS)
        .collect();
    let final_str = cleaned.trim();
    if final_str.is_empty() {
        None
    } else {
        Some(final_str.to_string())
    }
}

pub fn has_baseline_snapshot(conn: &Connection, volume_id: &str) -> AppResult<bool> {
    let exists: i64 = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM scan_snapshots WHERE volume_id = ?1 AND is_baseline = 1)",
            params![volume_id],
            |row| row.get(0),
        )
        .map_err(|e| AppError::database("Failed checking baseline snapshot status.", e))?;
    Ok(exists != 0)
}

fn map_snapshot_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SnapshotSummary> {
    let is_baseline_int: i64 = row.get(6)?;
    let capture_mode_str: String = row.get(7)?;
    let outcome_str: String = row.get(9)?;
    let outcome = ScanOutcome::from_db_str(&outcome_str).unwrap_or(ScanOutcome::Partial);

    let vol_total_opt: Option<i64> = row.get(14)?;
    let vol_used_opt: Option<i64> = row.get(15)?;
    let vol_free_opt: Option<i64> = row.get(16)?;
    let caller_avail_opt: Option<i64> = row.get(17)?;

    let volume_total_bytes_at_scan = vol_total_opt.map(from_sql_u64);
    let volume_used_bytes_at_scan = vol_used_opt.map(from_sql_u64);
    let volume_free_bytes_at_scan = vol_free_opt.map(from_sql_u64).or_else(|| {
        match (volume_total_bytes_at_scan, volume_used_bytes_at_scan) {
            (Some(t), Some(u)) if t >= u => Some(t - u),
            _ => None,
        }
    });
    let caller_available_free_bytes_at_scan = caller_avail_opt
        .map(from_sql_u64)
        .or(volume_free_bytes_at_scan);

    let skipped_access_denied_count = from_sql_u64(row.get(18)?);
    let skipped_reparse_count = from_sql_u64(row.get(19)?);
    let skipped_io_error_count = from_sql_u64(row.get(20)?);
    let skipped_total_count = skipped_access_denied_count
        .saturating_add(skipped_reparse_count)
        .saturating_add(skipped_io_error_count);

    Ok(SnapshotSummary {
        snapshot_id: row.get(0)?,
        scan_id: row.get(1)?,
        volume_id: row.get(2)?,
        captured_at: row.get(3)?,
        saved_at: row.get(4)?,
        label: row.get(5)?,
        is_baseline: is_baseline_int != 0,
        capture_mode: SnapshotCaptureMode::from_db_str(&capture_mode_str),
        mount_point_at_scan: row.get(8)?,
        outcome,
        files_count: from_sql_u64(row.get(10)?),
        folders_count: from_sql_u64(row.get(11)?),
        scanned_allocated_bytes: from_sql_u64(row.get(12)?),
        scanned_logical_bytes: from_sql_u64(row.get(13)?),
        volume_total_bytes_at_scan,
        volume_used_bytes_at_scan,
        volume_free_bytes_at_scan,
        caller_available_free_bytes_at_scan,
        skipped_total_count,
        skipped_access_denied_count,
        skipped_reparse_count,
        skipped_io_error_count,
        vanished_during_scan_count: from_sql_u64(row.get(21)?),
        blob_bytes: from_sql_u64(row.get(22)?),
        uncompressed_bytes: from_sql_u64(row.get(23)?),
    })
}

const SNAPSHOT_SELECT_COLUMNS: &str = r#"
    SELECT
        sn.snapshot_id,
        sn.scan_id,
        sn.volume_id,
        sn.captured_at,
        sn.saved_at,
        sn.label,
        sn.is_baseline,
        sn.capture_mode,
        ss.mount_point_at_scan,
        ss.outcome,
        ss.files_count,
        ss.folders_count,
        ss.scanned_allocated_bytes,
        ss.scanned_logical_bytes,
        ss.volume_total_bytes_at_scan,
        ss.volume_used_bytes_at_scan,
        ss.volume_free_bytes_at_scan,
        ss.caller_available_free_bytes_at_scan,
        ss.skipped_access_denied_count,
        ss.skipped_reparse_count,
        ss.skipped_io_error_count,
        ss.vanished_during_scan_count,
        stb.blob_bytes,
        stb.uncompressed_bytes
    FROM scan_snapshots sn
    INNER JOIN scan_summaries ss
        ON ss.scan_id = sn.scan_id AND ss.volume_id = sn.volume_id
    INNER JOIN scan_tree_blobs stb
        ON stb.scan_id = sn.scan_id AND stb.volume_id = sn.volume_id
"#;

pub fn get_snapshot_summary(
    conn: &Connection,
    volume_id: &str,
    snapshot_id: &str,
) -> AppResult<SnapshotSummary> {
    let sql = format!("{SNAPSHOT_SELECT_COLUMNS} WHERE sn.volume_id = ?1 AND sn.snapshot_id = ?2");
    conn.query_row(&sql, params![volume_id, snapshot_id], map_snapshot_row)
        .optional()
        .map_err(|e| AppError::database("Failed reading snapshot summary.", e))?
        .ok_or_else(|| AppError::SnapshotNotFound(snapshot_id.to_string()))
}

pub fn list_volume_snapshots(
    conn: &Connection,
    volume_id: &str,
) -> AppResult<Vec<SnapshotSummary>> {
    let sql = format!(
        "{SNAPSHOT_SELECT_COLUMNS} WHERE sn.volume_id = ?1 AND stb.format_version = ?2 ORDER BY sn.captured_at DESC, sn.saved_at DESC, sn.rowid DESC"
    );
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| AppError::database("Failed preparing snapshot list query.", e))?;
    let rows = stmt
        .query_map(
            params![volume_id, TREE_BINARY_FORMAT_VERSION],
            map_snapshot_row,
        )
        .map_err(|e| AppError::database("Failed executing snapshot list query.", e))?;

    let mut out = Vec::new();
    for item in rows {
        out.push(item.map_err(|e| AppError::database("Failed decoding snapshot row.", e))?);
    }
    Ok(out)
}

pub fn get_latest_unsaved_usable_scan_id(
    conn: &Connection,
    volume_id: &str,
) -> AppResult<Option<String>> {
    let latest_scan_opt: Option<String> = conn
        .query_row(
            r#"
            SELECT ss.scan_id
            FROM scan_summaries ss
            INNER JOIN scan_tree_blobs stb
                ON stb.scan_id = ss.scan_id
               AND stb.volume_id = ss.volume_id
               AND stb.format_version = ?2
            WHERE ss.volume_id = ?1
              AND ss.outcome IN ('completed', 'partial')
            ORDER BY ss.finished_at DESC, ss.rowid DESC
            LIMIT 1
            "#,
            params![volume_id, TREE_BINARY_FORMAT_VERSION],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| AppError::database("Failed querying latest nested scan.", e))?;

    let Some(latest_scan_id) = latest_scan_opt else {
        return Ok(None);
    };

    let already_saved: i64 = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM scan_snapshots WHERE volume_id = ?1 AND scan_id = ?2)",
            params![volume_id, &latest_scan_id],
            |row| row.get(0),
        )
        .map_err(|e| AppError::database("Failed checking whether latest scan is saved.", e))?;

    if already_saved != 0 {
        Ok(None)
    } else {
        Ok(Some(latest_scan_id))
    }
}

pub fn get_snapshot_storage_stats(
    conn: &Connection,
    volume_id: &str,
    database_file_bytes: u64,
) -> AppResult<SnapshotStorageStats> {
    let (vol_count, vol_bytes): (i64, i64) = conn
        .query_row(
            r#"
            SELECT
                COUNT(*),
                COALESCE(SUM(stb.blob_bytes), 0)
            FROM scan_snapshots sn
            INNER JOIN scan_tree_blobs stb
                ON stb.scan_id = sn.scan_id AND stb.volume_id = sn.volume_id
            WHERE sn.volume_id = ?1
            "#,
            params![volume_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|e| AppError::database("Failed querying volume snapshot storage stats.", e))?;

    let total_bytes: i64 = conn
        .query_row(
            r#"
            SELECT COALESCE(SUM(stb.blob_bytes), 0)
            FROM scan_snapshots sn
            INNER JOIN scan_tree_blobs stb
                ON stb.scan_id = sn.scan_id AND stb.volume_id = sn.volume_id
            "#,
            [],
            |row| row.get(0),
        )
        .map_err(|e| AppError::database("Failed querying global snapshot storage stats.", e))?;

    Ok(SnapshotStorageStats {
        volume_snapshot_count: usize::try_from(vol_count.max(0)).unwrap_or(0),
        max_snapshots_per_volume: MAX_SNAPSHOTS_PER_VOLUME,
        volume_blob_bytes: from_sql_u64(vol_bytes),
        max_bytes_per_volume: MAX_SNAPSHOT_BYTES_PER_VOLUME,
        total_blob_bytes: from_sql_u64(total_bytes),
        max_total_bytes: MAX_TOTAL_SNAPSHOT_BYTES,
        database_file_bytes,
    })
}

pub fn get_latest_skipped_snapshot_notice(
    conn: &Connection,
    volume_id: &str,
) -> AppResult<Option<String>> {
    let row_opt: Option<(String, Option<String>)> = conn
        .query_row(
            r#"
            SELECT scan_id, snapshot_skipped_reason
            FROM scan_summaries
            WHERE volume_id = ?1
              AND outcome IN ('completed', 'partial')
            ORDER BY finished_at DESC, rowid DESC
            LIMIT 1
            "#,
            params![volume_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| AppError::database("Failed querying skipped snapshot notice.", e))?;

    let Some((latest_scan_id, Some(reason))) = row_opt else {
        return Ok(None);
    };

    let is_saved: i64 = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM scan_snapshots WHERE volume_id = ?1 AND scan_id = ?2)",
            params![volume_id, &latest_scan_id],
            |row| row.get(0),
        )
        .map_err(|e| AppError::database("Failed checking saved status for skipped notice.", e))?;

    if is_saved != 0 {
        Ok(None)
    } else {
        Ok(Some(reason))
    }
}

pub fn list_volume_snapshots_response(
    conn: &Connection,
    volume_id: &str,
    database_file_bytes: u64,
) -> AppResult<SnapshotListResponse> {
    let snapshots = list_volume_snapshots(conn, volume_id)?;
    let storage_stats = get_snapshot_storage_stats(conn, volume_id, database_file_bytes)?;
    let latest_unsaved_scan_id = get_latest_unsaved_usable_scan_id(conn, volume_id)?;
    let skipped_snapshot_notice = get_latest_skipped_snapshot_notice(conn, volume_id)?;
    Ok(SnapshotListResponse {
        volume_id: volume_id.to_string(),
        snapshots,
        storage_stats,
        latest_unsaved_scan_id,
        skipped_snapshot_notice,
    })
}

pub fn try_save_snapshot_from_scan(
    conn: &Connection,
    volume_id: &str,
    scan_id: &str,
    label: Option<&str>,
    set_as_baseline: bool,
    capture_mode: SnapshotCaptureMode,
) -> AppResult<SnapshotSaveOutcome> {
    let scan_meta: Option<(String, String, i64)> = conn
        .query_row(
            r#"
            SELECT
                ss.outcome,
                ss.finished_at,
                EXISTS (
                    SELECT 1
                    FROM scan_tree_blobs stb
                    WHERE stb.volume_id = ss.volume_id
                      AND stb.scan_id = ss.scan_id
                      AND stb.format_version = ?3
                )
            FROM scan_summaries ss
            WHERE ss.volume_id = ?1
              AND ss.scan_id = ?2
            "#,
            params![volume_id, scan_id, TREE_BINARY_FORMAT_VERSION],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|e| AppError::database("Failed validating scan before saving snapshot.", e))?;

    let Some((outcome_str, finished_at, has_tree_int)) = scan_meta else {
        return Err(AppError::ScanNotFound(scan_id.to_string()));
    };

    let Some(outcome) = ScanOutcome::from_db_str(&outcome_str) else {
        return Err(AppError::IncompatibleSnapshot(
            "Unrecognized scan outcome.".into(),
        ));
    };
    if !matches!(outcome, ScanOutcome::Completed | ScanOutcome::Partial) {
        return Err(AppError::IncompatibleSnapshot(
            "Cancelled or failed scans cannot be saved as snapshots.".into(),
        ));
    }
    if has_tree_int == 0 {
        return Err(AppError::IncompatibleSnapshot(
            "This scan only contains a top-level summary. Run Re-analyze Storage once to index nested folders before saving a snapshot.".into(),
        ));
    }

    // Recompress migrated raw_v1 Phase 03 blobs in-place before measuring candidate byte size.
    trees_repo::recompress_raw_tree_blob_if_needed(conn, volume_id, scan_id)?;

    let candidate_blob_raw: i64 = conn
        .query_row(
            "SELECT blob_bytes FROM scan_tree_blobs WHERE volume_id = ?1 AND scan_id = ?2",
            params![volume_id, scan_id],
            |row| row.get(0),
        )
        .map_err(|e| AppError::database("Failed reading candidate tree blob size.", e))?;
    let candidate_blob_bytes = from_sql_u64(candidate_blob_raw);

    let clean_label = sanitize_snapshot_label(label);

    let existing_snapshot_id: Option<String> = conn
        .query_row(
            "SELECT snapshot_id FROM scan_snapshots WHERE volume_id = ?1 AND scan_id = ?2",
            params![volume_id, scan_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| AppError::database("Failed checking existing snapshot for scan.", e))?;

    if let Some(snap_id) = existing_snapshot_id {
        if set_as_baseline {
            conn.execute(
                "UPDATE scan_snapshots SET is_baseline = 0 WHERE volume_id = ?1 AND is_baseline = 1",
                params![volume_id],
            )
            .map_err(|e| AppError::database("Failed clearing previous baseline flag.", e))?;
            conn.execute(
                "UPDATE scan_snapshots SET is_baseline = 1 WHERE volume_id = ?1 AND snapshot_id = ?2",
                params![volume_id, &snap_id],
            )
            .map_err(|e| AppError::database("Failed promoting existing snapshot to baseline.", e))?;
        }
        if let Some(ref lbl) = clean_label {
            conn.execute(
                "UPDATE scan_snapshots SET label = ?3 WHERE volume_id = ?1 AND snapshot_id = ?2",
                params![volume_id, &snap_id, lbl],
            )
            .map_err(|e| AppError::database("Failed updating snapshot label.", e))?;
        }
        scans_repo::set_scan_snapshot_skipped_reason(conn, volume_id, scan_id, None)?;
        return get_snapshot_summary(conn, volume_id, &snap_id)
            .map(|s| SnapshotSaveOutcome::Saved(Box::new(s)));
    }

    let now = Utc::now();
    let saved_at = now.to_rfc3339_opts(SecondsFormat::Millis, true);
    let snapshot_id = format!("snap-{}-{scan_id}", now.timestamp_millis());
    let effective_baseline =
        set_as_baseline || matches!(capture_mode, SnapshotCaptureMode::ManualBaseline);

    // Stage insertion + eligible non-baseline evictions inside a SAVEPOINT so if protected
    // baselines still leave the candidate over the 64 MiB per-drive or 192 MiB global budget,
    // all existing snapshots stay untouched and the completed scan stays in Storage Explorer.
    conn.execute_batch("SAVEPOINT try_fit_snapshot;")
        .map_err(|e| AppError::database("Failed creating snapshot budget savepoint.", e))?;

    let attempt_res = (|| -> AppResult<(bool, bool, bool)> {
        if effective_baseline {
            conn.execute(
                "UPDATE scan_snapshots SET is_baseline = 0 WHERE volume_id = ?1 AND is_baseline = 1",
                params![volume_id],
            )
            .map_err(|e| AppError::database("Failed clearing previous baseline snapshot.", e))?;
        }

        conn.execute(
            r#"
            INSERT INTO scan_snapshots (
                snapshot_id,
                volume_id,
                scan_id,
                captured_at,
                saved_at,
                label,
                is_baseline,
                capture_mode
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            "#,
            params![
                &snapshot_id,
                volume_id,
                scan_id,
                &finished_at,
                &saved_at,
                clean_label,
                i64::from(effective_baseline),
                capture_mode.as_db_str(),
            ],
        )
        .map_err(|e| AppError::database("Failed inserting scan snapshot.", e))?;

        evict_eligible_non_baseline_snapshots(conn, volume_id, Some(&snapshot_id))?;

        let (vol_count, vol_bytes): (i64, i64) = conn
            .query_row(
                r#"
                SELECT
                    COUNT(*),
                    COALESCE(SUM(stb.blob_bytes), 0)
                FROM scan_snapshots sn
                INNER JOIN scan_tree_blobs stb
                    ON stb.scan_id = sn.scan_id AND stb.volume_id = sn.volume_id
                WHERE sn.volume_id = ?1
                "#,
                params![volume_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|e| AppError::database("Failed verifying post-eviction volume budget.", e))?;

        let global_bytes: i64 = conn
            .query_row(
                r#"
                SELECT COALESCE(SUM(stb.blob_bytes), 0)
                FROM scan_snapshots sn
                INNER JOIN scan_tree_blobs stb
                    ON stb.scan_id = sn.scan_id AND stb.volume_id = sn.volume_id
                "#,
                [],
                |row| row.get(0),
            )
            .map_err(|e| AppError::database("Failed verifying post-eviction global budget.", e))?;

        let over_vol_bytes = from_sql_u64(vol_bytes) > MAX_SNAPSHOT_BYTES_PER_VOLUME;
        let over_global_bytes = from_sql_u64(global_bytes) > MAX_TOTAL_SNAPSHOT_BYTES;
        let over_vol_count =
            usize::try_from(vol_count.max(0)).unwrap_or(0) > MAX_SNAPSHOTS_PER_VOLUME;

        Ok((over_vol_bytes, over_global_bytes, over_vol_count))
    })();

    let (over_vol_bytes, over_global_bytes, over_vol_count) = match attempt_res {
        Ok(flags) => flags,
        Err(err) => {
            let _ = conn.execute_batch(
                "ROLLBACK TO SAVEPOINT try_fit_snapshot; RELEASE SAVEPOINT try_fit_snapshot;",
            );
            return Err(err);
        }
    };

    if over_vol_bytes || over_global_bytes || over_vol_count {
        conn.execute_batch(
            "ROLLBACK TO SAVEPOINT try_fit_snapshot; RELEASE SAVEPOINT try_fit_snapshot;",
        )
        .map_err(|e| AppError::database("Failed rolling back over-budget snapshot.", e))?;

        let cand_mib = (candidate_blob_bytes as f64) / (1024.0 * 1024.0);
        let (kind, message) = if over_vol_bytes {
            (
                SnapshotBudgetSkipKind::PerVolumeByteLimit,
                format!(
                    "Historical snapshot was skipped because adding {:.2} MiB would exceed the 64 MiB per-drive snapshot budget while preserving pinned baselines. The completed scan remains available in Storage Explorer.",
                    cand_mib
                ),
            )
        } else if over_global_bytes {
            (
                SnapshotBudgetSkipKind::GlobalByteLimit,
                format!(
                    "Historical snapshot was skipped because adding {:.2} MiB would exceed the 192 MiB global snapshot budget across drives while preserving pinned baselines. The completed scan remains available in Storage Explorer.",
                    cand_mib
                ),
            )
        } else {
            (
                SnapshotBudgetSkipKind::PerVolumeCountLimit,
                "Historical snapshot was skipped because all 8 per-drive snapshot slots are occupied by protected snapshots. The completed scan remains available in Storage Explorer.".to_string(),
            )
        };

        scans_repo::set_scan_snapshot_skipped_reason(conn, volume_id, scan_id, Some(&message))?;
        cleanup_orphaned_blobs_and_history(conn, volume_id)?;

        return Ok(SnapshotSaveOutcome::SkippedBudgetExceeded {
            kind,
            candidate_blob_bytes,
            message,
        });
    }

    conn.execute_batch("RELEASE SAVEPOINT try_fit_snapshot;")
        .map_err(|e| AppError::database("Failed releasing snapshot budget savepoint.", e))?;

    scans_repo::set_scan_snapshot_skipped_reason(conn, volume_id, scan_id, None)?;
    cleanup_orphaned_blobs_and_history(conn, volume_id)?;

    let summary = get_snapshot_summary(conn, volume_id, &snapshot_id)?;
    Ok(SnapshotSaveOutcome::Saved(Box::new(summary)))
}

pub fn save_snapshot_from_scan(
    conn: &Connection,
    volume_id: &str,
    scan_id: &str,
    label: Option<&str>,
    set_as_baseline: bool,
    capture_mode: SnapshotCaptureMode,
) -> AppResult<SnapshotSummary> {
    match try_save_snapshot_from_scan(
        conn,
        volume_id,
        scan_id,
        label,
        set_as_baseline,
        capture_mode,
    )? {
        SnapshotSaveOutcome::Saved(summary) => Ok(*summary),
        SnapshotSaveOutcome::SkippedBudgetExceeded { message, .. } => {
            Err(AppError::IncompatibleSnapshot(message))
        }
    }
}

pub fn set_snapshot_as_baseline(
    conn: &Connection,
    volume_id: &str,
    snapshot_id: &str,
) -> AppResult<SnapshotSummary> {
    let exists: i64 = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM scan_snapshots WHERE volume_id = ?1 AND snapshot_id = ?2)",
            params![volume_id, snapshot_id],
            |row| row.get(0),
        )
        .map_err(|e| AppError::database("Failed verifying snapshot before setting baseline.", e))?;

    if exists == 0 {
        return Err(AppError::SnapshotNotFound(snapshot_id.to_string()));
    }

    conn.execute(
        "UPDATE scan_snapshots SET is_baseline = 0 WHERE volume_id = ?1 AND is_baseline = 1",
        params![volume_id],
    )
    .map_err(|e| AppError::database("Failed clearing previous baseline flag.", e))?;

    conn.execute(
        "UPDATE scan_snapshots SET is_baseline = 1 WHERE volume_id = ?1 AND snapshot_id = ?2",
        params![volume_id, snapshot_id],
    )
    .map_err(|e| AppError::database("Failed setting snapshot as baseline.", e))?;

    get_snapshot_summary(conn, volume_id, snapshot_id)
}

pub fn delete_snapshot(conn: &Connection, volume_id: &str, snapshot_id: &str) -> AppResult<String> {
    let scan_id_opt: Option<String> = conn
        .query_row(
            "SELECT scan_id FROM scan_snapshots WHERE volume_id = ?1 AND snapshot_id = ?2",
            params![volume_id, snapshot_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| AppError::database("Failed reading snapshot before deletion.", e))?;

    let Some(scan_id) = scan_id_opt else {
        return Err(AppError::SnapshotNotFound(snapshot_id.to_string()));
    };

    conn.execute(
        "DELETE FROM scan_snapshots WHERE volume_id = ?1 AND snapshot_id = ?2",
        params![volume_id, snapshot_id],
    )
    .map_err(|e| AppError::database("Failed deleting snapshot.", e))?;

    cleanup_orphaned_blobs_and_history(conn, volume_id)?;
    Ok(scan_id)
}

pub fn enforce_retention_limits(conn: &Connection, volume_id: &str) -> AppResult<()> {
    evict_eligible_non_baseline_snapshots(conn, volume_id, None)?;
    cleanup_orphaned_blobs_and_history(conn, volume_id)
}

fn evict_eligible_non_baseline_snapshots(
    conn: &Connection,
    volume_id: &str,
    protected_snapshot_id: Option<&str>,
) -> AppResult<()> {
    // 1. Per-volume count cap & byte budget cap (never evicting is_baseline = 1 or protected_snapshot_id)
    loop {
        let (vol_count, vol_bytes): (i64, i64) = conn
            .query_row(
                r#"
                SELECT
                    COUNT(*),
                    COALESCE(SUM(stb.blob_bytes), 0)
                FROM scan_snapshots sn
                INNER JOIN scan_tree_blobs stb
                    ON stb.scan_id = sn.scan_id AND stb.volume_id = sn.volume_id
                WHERE sn.volume_id = ?1
                "#,
                params![volume_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|e| AppError::database("Failed checking per-volume snapshot retention.", e))?;

        let over_count = usize::try_from(vol_count.max(0)).unwrap_or(0) > MAX_SNAPSHOTS_PER_VOLUME;
        let over_bytes = from_sql_u64(vol_bytes) > MAX_SNAPSHOT_BYTES_PER_VOLUME;
        if !over_count && !over_bytes {
            break;
        }

        let victim_opt: Option<String> = conn
            .query_row(
                r#"
                SELECT snapshot_id
                FROM scan_snapshots
                WHERE volume_id = ?1
                  AND is_baseline = 0
                  AND (?2 IS NULL OR snapshot_id != ?2)
                ORDER BY captured_at ASC, saved_at ASC, rowid ASC
                LIMIT 1
                "#,
                params![volume_id, protected_snapshot_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| AppError::database("Failed selecting snapshot eviction candidate.", e))?;

        let Some(victim_id) = victim_opt else {
            break;
        };

        conn.execute(
            "DELETE FROM scan_snapshots WHERE volume_id = ?1 AND snapshot_id = ?2",
            params![volume_id, &victim_id],
        )
        .map_err(|e| AppError::database("Failed evicting oldest volume snapshot.", e))?;
    }

    // 2. Global snapshot byte cap across all volumes
    loop {
        let total_bytes: i64 = conn
            .query_row(
                r#"
                SELECT COALESCE(SUM(stb.blob_bytes), 0)
                FROM scan_snapshots sn
                INNER JOIN scan_tree_blobs stb
                    ON stb.scan_id = sn.scan_id AND stb.volume_id = sn.volume_id
                "#,
                [],
                |row| row.get(0),
            )
            .map_err(|e| AppError::database("Failed checking global snapshot retention.", e))?;

        if from_sql_u64(total_bytes) <= MAX_TOTAL_SNAPSHOT_BYTES {
            break;
        }

        let victim_opt: Option<(String, String)> = conn
            .query_row(
                r#"
                SELECT volume_id, snapshot_id
                FROM scan_snapshots
                WHERE is_baseline = 0
                  AND (?1 IS NULL OR snapshot_id != ?1)
                ORDER BY captured_at ASC, saved_at ASC, rowid ASC
                LIMIT 1
                "#,
                params![protected_snapshot_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|e| {
                AppError::database("Failed selecting global snapshot eviction candidate.", e)
            })?;

        let Some((victim_vol, victim_id)) = victim_opt else {
            break;
        };

        conn.execute(
            "DELETE FROM scan_snapshots WHERE volume_id = ?1 AND snapshot_id = ?2",
            params![&victim_vol, &victim_id],
        )
        .map_err(|e| AppError::database("Failed evicting global oldest snapshot.", e))?;
    }

    Ok(())
}

pub fn cleanup_orphaned_blobs_and_history(conn: &Connection, volume_id: &str) -> AppResult<()> {
    // Delete any tree blobs neither referenced by latest_volume_trees nor by scan_snapshots
    conn.execute(
        r#"
        DELETE FROM scan_tree_blobs
        WHERE scan_id NOT IN (SELECT scan_id FROM latest_volume_trees)
          AND scan_id NOT IN (SELECT scan_id FROM scan_snapshots)
        "#,
        [],
    )
    .map_err(|e| AppError::database("Failed pruning orphaned scan tree blobs.", e))?;

    // Bound unreferenced scan_summaries per volume
    let keep_summaries = i64::try_from(MAX_UNREFERENCED_SUMMARIES_PER_VOLUME).unwrap_or(50);
    conn.execute(
        r#"
        DELETE FROM scan_summaries
        WHERE volume_id = ?1
          AND scan_id NOT IN (SELECT scan_id FROM scan_tree_blobs WHERE volume_id = ?1)
          AND scan_id NOT IN (
              SELECT scan_id
              FROM scan_summaries
              WHERE volume_id = ?1
                AND scan_id NOT IN (SELECT scan_id FROM scan_tree_blobs WHERE volume_id = ?1)
              ORDER BY finished_at DESC, rowid DESC
              LIMIT ?2
          )
        "#,
        params![volume_id, keep_summaries],
    )
    .map_err(|e| AppError::database("Failed pruning old unreferenced scan summaries.", e))?;

    // Bound volume_observations per volume (supports full 30-day series at 5m–60m intervals)
    observations_repo::prune_observations_for_volume(conn, volume_id, Utc::now())?;

    // Reclaim freed B-tree pages incrementally on databases initialized with auto_vacuum = INCREMENTAL
    let auto_vac: i64 = conn
        .query_row("PRAGMA auto_vacuum", [], |row| row.get(0))
        .unwrap_or(0);
    if auto_vac == 2 {
        let _ = conn.execute_batch("PRAGMA incremental_vacuum(256);");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{
        observations_repo, scans_repo, trees_repo, volumes_repo, Database, LATEST_SCHEMA_VERSION,
    };
    use crate::domain::drive::{
        compute_volume_wide_capacity, format_display_name, DriveType, HistoryRange, StableIdKind,
        VolumeInfo, VolumeStatus,
    };
    use crate::domain::error::AppError;
    use crate::domain::explorer::{ExplorerListingRequest, ExplorerSortField, SortDirection};
    use crate::domain::scan::{compare_estimate_with_windows_used, ScanOutcome, ScanSummary};
    use crate::scanner::tree_index::{
        EncodedTreeBlob, PartialDirRecord, ScanTreeIndex, TreeBlobEncoding,
    };
    use chrono::Utc;
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn make_volume(volume_id: &str, letter: &str) -> VolumeInfo {
        let cap = compute_volume_wide_capacity(
            500_000_000_000,
            200_000_000_000,
            200_000_000_000,
            Some(500_000_000_000),
        )
        .unwrap();
        VolumeInfo {
            volume_id: volume_id.to_string(),
            stable_id_kind: StableIdKind::VolumeGuid,
            is_stable_id: true,
            drive_letter: Some(letter.to_string()),
            mount_point: format!("{letter}:\\"),
            label: Some("Data".to_string()),
            display_name: format_display_name(Some("Data"), Some(letter), DriveType::Fixed),
            file_system: Some("NTFS".to_string()),
            drive_type: DriveType::Fixed,
            is_removable: false,
            status: VolumeStatus::Ready,
            capacity: Some(cap),
            caller_available_free_bytes: Some(200_000_000_000),
            unavailable_reason: None,
            status_message: None,
            observed_at: "2026-12-05T08:00:00.000Z".to_string(),
            container_id: None,
            capacity_note: None,
            is_case_sensitive: None,
        }
    }

    fn make_tree(scan_id: &str, volume_id: &str, file_bytes: u64) -> ScanTreeIndex {
        let mut root = PartialDirRecord::new(0, None, 0, "D:\\".into());
        root.add_regular_file("payload.bin".into(), file_bytes, file_bytes);
        ScanTreeIndex::from_partial_records(
            scan_id.into(),
            volume_id.into(),
            "D:\\".into(),
            1,
            vec![root],
        )
    }

    fn make_summary(
        scan_id: &str,
        volume_id: &str,
        finished_at: &str,
        outcome: ScanOutcome,
        has_tree: bool,
        alloc_bytes: u64,
        free_bytes: u64,
    ) -> ScanSummary {
        let total = 500_000_000_000u64;
        let used = total - free_bytes;
        ScanSummary {
            scan_id: scan_id.into(),
            volume_id: volume_id.into(),
            mount_point_at_scan: "D:\\".into(),
            started_at: finished_at.into(),
            finished_at: finished_at.into(),
            duration_ms: 1200,
            outcome,
            failure_reason: None,
            has_nested_tree: has_tree,
            snapshot_skipped_reason: None,
            files_count: 1,
            folders_count: 0,
            scanned_logical_bytes: alloc_bytes,
            scanned_allocated_bytes: alloc_bytes,
            volume_total_bytes_at_scan: Some(total),
            volume_used_bytes_at_scan: Some(used),
            volume_free_bytes_at_scan: Some(free_bytes),
            caller_available_free_bytes_at_scan: Some(free_bytes),
            windows_comparison: compare_estimate_with_windows_used(alloc_bytes, Some(used)),
            skipped_access_denied_count: 0,
            skipped_reparse_count: 0,
            skipped_io_error_count: 0,
            vanished_during_scan_count: 0,
            top_entries: Vec::new(),
            skipped_samples: Vec::new(),
        }
    }

    #[test]
    fn migrates_v3_scan_tree_promotes_baseline_enforces_retention_and_survives_restart() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("gravity_v3_upgrade.db");
        let vol_id = "vol:{aaaa1111-2222-3333-4444-555566667777}";

        // 1. Seed a genuine SQLite v3 database with a Phase 02 summary-only scan and a Phase 03 raw_v1 scan_trees row
        {
            let mut conn = rusqlite::Connection::open(&db_path).expect("open raw v3");
            conn.execute_batch(
                r#"
                PRAGMA foreign_keys = ON;
                CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL);
                CREATE TABLE settings (key TEXT PRIMARY KEY, value_json TEXT NOT NULL, updated_at TEXT NOT NULL);
                CREATE TABLE volumes (
                    volume_id TEXT PRIMARY KEY,
                    stable_id_kind TEXT NOT NULL,
                    current_drive_letter TEXT,
                    current_mount_point TEXT NOT NULL,
                    label TEXT,
                    file_system TEXT,
                    drive_type TEXT NOT NULL,
                    is_removable INTEGER NOT NULL,
                    first_seen_at TEXT NOT NULL,
                    last_seen_at TEXT NOT NULL
                );
                CREATE TABLE volume_observations (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    volume_id TEXT NOT NULL REFERENCES volumes(volume_id) ON DELETE CASCADE,
                    observed_at TEXT NOT NULL,
                    total_bytes INTEGER NOT NULL,
                    used_bytes INTEGER NOT NULL,
                    free_bytes INTEGER NOT NULL,
                    available_free_bytes INTEGER NOT NULL,
                    source TEXT NOT NULL
                );
                CREATE TABLE scan_summaries (
                    scan_id TEXT PRIMARY KEY,
                    volume_id TEXT NOT NULL REFERENCES volumes(volume_id) ON DELETE CASCADE,
                    mount_point_at_scan TEXT NOT NULL,
                    started_at TEXT NOT NULL,
                    finished_at TEXT NOT NULL,
                    duration_ms INTEGER NOT NULL,
                    outcome TEXT NOT NULL,
                    failure_reason TEXT,
                    files_count INTEGER NOT NULL,
                    folders_count INTEGER NOT NULL,
                    scanned_logical_bytes INTEGER NOT NULL,
                    scanned_allocated_bytes INTEGER NOT NULL,
                    volume_total_bytes_at_scan INTEGER,
                    volume_used_bytes_at_scan INTEGER,
                    unaccounted_bytes INTEGER,
                    skipped_access_denied_count INTEGER NOT NULL,
                    skipped_reparse_count INTEGER NOT NULL,
                    skipped_io_error_count INTEGER NOT NULL,
                    vanished_during_scan_count INTEGER NOT NULL,
                    top_entries_json TEXT NOT NULL,
                    skipped_samples_json TEXT NOT NULL
                );
                CREATE TABLE scan_trees (
                    volume_id TEXT PRIMARY KEY REFERENCES volumes(volume_id) ON DELETE CASCADE,
                    scan_id TEXT NOT NULL REFERENCES scan_summaries(scan_id) ON DELETE CASCADE,
                    format_version INTEGER NOT NULL,
                    created_at TEXT NOT NULL,
                    tree_blob BLOB NOT NULL
                );
                INSERT INTO schema_migrations VALUES (1, '0001_initial_foundation', '2026-12-03T00:00:00.000Z');
                INSERT INTO schema_migrations VALUES (2, '0002_scan_summaries', '2026-12-04T00:00:00.000Z');
                INSERT INTO schema_migrations VALUES (3, '0003_scan_trees', '2026-12-05T00:00:00.000Z');
                "#,
            )
            .expect("seed v3 schema");

            volumes_repo::upsert_volumes(&mut conn, &[make_volume(vol_id, "D")]).expect("seed vol");

            // Phase 02 summary-only scan (no nested tree)
            conn.execute(
                r#"
                INSERT INTO scan_summaries VALUES (
                    'scan-p02-legacy', ?1, 'D:\', '2026-12-04T01:00:00.000Z', '2026-12-04T01:00:05.000Z',
                    5000, 'completed', NULL, 10, 2, 40960, 40960, 500000000000, 300000000000, NULL,
                    0, 0, 0, 0, '[]', '[]'
                )
                "#,
                params![vol_id],
            )
            .expect("insert p02 summary");

            // Phase 03 nested scan with raw_v1 GRVTREE\x01 blob
            let p03_tree = make_tree("scan-p03-base", vol_id, 1_048_576);
            let raw_blob = p03_tree.encode_binary().expect("raw v1 blob");
            conn.execute(
                r#"
                INSERT INTO scan_summaries VALUES (
                    'scan-p03-base', ?1, 'D:\', '2026-12-05T01:00:00.000Z', '2026-12-05T01:00:03.000Z',
                    3000, 'completed', NULL, 1, 0, 1048576, 1048576, 500000000000, 310000000000, NULL,
                    0, 0, 0, 0, '[]', '[]'
                )
                "#,
                params![vol_id],
            )
            .expect("insert p03 summary");
            conn.execute(
                "INSERT INTO scan_trees VALUES (?1, 'scan-p03-base', 1, '2026-12-05T01:00:03.000Z', ?2)",
                params![vol_id, raw_blob],
            )
            .expect("insert v3 tree");
        }

        // 2. Open with Database::open -> runs migration 0004 automatically
        let baseline_snapshot_id = {
            let db = Database::open(db_path.clone()).expect("open & migrate to v4");
            assert_eq!(db.schema_version().expect("v4"), LATEST_SCHEMA_VERSION);

            db.with_conn(|conn| {
                // Backfilled volume_free_bytes_at_scan = 500 GB - 310 GB = 190 GB
                let latest = scans_repo::get_latest_usable_scan_summary(conn, vol_id)?
                    .expect("latest summary");
                assert_eq!(latest.scan_id, "scan-p03-base");
                assert!(latest.has_nested_tree);
                assert_eq!(latest.volume_free_bytes_at_scan, Some(190_000_000_000));

                // Backfilled volume_observations from usable summaries
                let obs = observations_repo::list_observations(
                    conn,
                    vol_id,
                    HistoryRange::All,
                    Utc::now(),
                )?;
                assert_eq!(obs.len(), 2);

                // Summary-only Phase 02 scan is rejected as incompatible for snapshots
                let legacy_err = save_snapshot_from_scan(
                    conn,
                    vol_id,
                    "scan-p02-legacy",
                    None,
                    true,
                    SnapshotCaptureMode::ManualBaseline,
                )
                .expect_err("summary-only must be rejected");
                assert!(matches!(legacy_err, AppError::IncompatibleSnapshot(_)));

                // Phase 03 scan promotes cleanly to Baseline and recompresses raw_v1 -> zlib_v1
                let base_snap = save_snapshot_from_scan(
                    conn,
                    vol_id,
                    "scan-p03-base",
                    Some("Initial Phase 03 Baseline"),
                    true,
                    SnapshotCaptureMode::ManualBaseline,
                )?;
                assert!(base_snap.is_baseline);
                assert_eq!(
                    base_snap.label.as_deref(),
                    Some("Initial Phase 03 Baseline")
                );
                assert_eq!(base_snap.volume_free_bytes_at_scan, Some(190_000_000_000));
                let encoding: String = conn
                    .query_row(
                        "SELECT encoding FROM scan_tree_blobs WHERE scan_id = 'scan-p03-base'",
                        [],
                        |r| r.get(0),
                    )
                    .expect("encoding");
                assert_eq!(encoding, "zlib_v1");

                // Add 9 rolling snapshots -> total 10 -> retention cap (8) evicts oldest 2 rolling snapshots, NEVER the baseline!
                for idx in 1..=9u64 {
                    let sid = format!("scan-roll-{idx:02}");
                    let ts = format!("2026-12-05T02:{idx:02}:00.000Z");
                    let summary = make_summary(
                        &sid,
                        vol_id,
                        &ts,
                        ScanOutcome::Completed,
                        true,
                        1_048_576 + idx * 4096,
                        190_000_000_000 - idx * 4096,
                    );
                    scans_repo::insert_scan_summary(conn, &summary)?;
                    let tree = make_tree(&sid, vol_id, 1_048_576 + idx * 4096);
                    let enc = tree.encode_compressed_binary().expect("compress");
                    trees_repo::upsert_encoded_latest_scan_tree(conn, vol_id, &sid, &enc)?;
                    save_snapshot_from_scan(
                        conn,
                        vol_id,
                        &sid,
                        None,
                        false,
                        SnapshotCaptureMode::AutoAfterBaseline,
                    )?;
                }

                // Cancelled scan later must NOT alter snapshots or latest usable scan
                let cancelled = make_summary(
                    "scan-cancelled-later",
                    vol_id,
                    "2026-12-05T03:00:00.000Z",
                    ScanOutcome::Cancelled,
                    false,
                    500_000,
                    189_000_000_000,
                );
                scans_repo::insert_scan_summary(conn, &cancelled)?;
                assert!(matches!(
                    save_snapshot_from_scan(
                        conn,
                        vol_id,
                        "scan-cancelled-later",
                        None,
                        false,
                        SnapshotCaptureMode::ManualSnapshot
                    ),
                    Err(AppError::IncompatibleSnapshot(_))
                ));
                enforce_retention_limits(conn, vol_id)?;

                let listed = list_volume_snapshots(conn, vol_id)?;
                assert_eq!(listed.len(), MAX_SNAPSHOTS_PER_VOLUME);
                assert!(listed
                    .iter()
                    .any(|s| s.scan_id == "scan-p03-base" && s.is_baseline));
                assert!(!listed.iter().any(|s| s.scan_id == "scan-roll-01"));
                assert!(!listed.iter().any(|s| s.scan_id == "scan-roll-02"));
                assert!(listed.iter().any(|s| s.scan_id == "scan-roll-09"));

                // Orphaned tree blobs for evicted rolling snapshots 01 & 02 were deleted
                assert!(trees_repo::get_scan_tree_blob(conn, vol_id, "scan-roll-01")?.is_none());
                assert!(trees_repo::get_scan_tree_blob(conn, vol_id, "scan-roll-02")?.is_none());
                assert!(trees_repo::get_scan_tree_blob(conn, vol_id, "scan-p03-base")?.is_some());

                Ok(base_snap.snapshot_id)
            })
            .expect("snapshot operations")
        };

        // 3. Reopen database from disk to verify full restart persistence
        {
            let db_reopened = Database::open(db_path).expect("reopen v4 db");
            db_reopened
                .with_conn(|conn| {
                    let listed = list_volume_snapshots(conn, vol_id)?;
                    assert_eq!(listed.len(), MAX_SNAPSHOTS_PER_VOLUME);
                    let base = listed
                        .iter()
                        .find(|s| s.snapshot_id == baseline_snapshot_id)
                        .expect("baseline persisted");
                    assert!(base.is_baseline);

                    let blob = trees_repo::get_scan_tree_blob(conn, vol_id, &base.scan_id)?
                        .expect("baseline blob persisted");
                    let decoded = ScanTreeIndex::decode_binary(&blob)?;
                    assert_eq!(decoded.dirs[0].subtree_allocated_bytes, 1_048_576);
                    Ok(())
                })
                .expect("verify reopened snapshots");
        }
    }

    fn make_sized_zlib_blob(
        scan_id: &str,
        volume_id: &str,
        mount_point: &str,
        marker_file_name: &str,
        approx_mib: usize,
    ) -> EncodedTreeBlob {
        // Each child dir stores one 60,000-byte ASCII filename (<= 65,536 MAX_DECODED_STRING_BYTES).
        // Wrapping raw GRVTREE\x01 in a stored-block ZlibV1 (GRVTRZ\x01\x00) stream builds a
        // 100% genuine, decodable multi-MiB tree blob in milliseconds without CPU-heavy deflate.
        let child_dirs = approx_mib.saturating_mul(1_048_576).div_ceil(60_400);
        let long_name = format!("{}.bin", "f".repeat(59_996));

        let mut records = Vec::with_capacity(child_dirs + 1);
        let mut root = PartialDirRecord::new(0, None, 0, mount_point.to_string());
        root.add_regular_file(marker_file_name.to_string(), 1_048_576, 1_048_576);
        records.push(root);

        for idx in 1..=child_dirs {
            let mut sub = PartialDirRecord::new(idx as u32, Some(0), 1, format!("dir_{idx:04}"));
            sub.add_regular_file(long_name.clone(), 4_096, 4_096);
            records.push(sub);
        }

        let tree = ScanTreeIndex::from_partial_records(
            scan_id.to_string(),
            volume_id.to_string(),
            mount_point.to_string(),
            child_dirs + 1,
            records,
        );
        let raw = tree.encode_binary().expect("encode raw tree");
        let uncompressed_bytes = raw.len();

        let mut out = Vec::with_capacity(uncompressed_bytes + 64_000);
        out.extend_from_slice(b"GRVTRZ\x01\x00");
        let mut enc = ZlibEncoder::new(out, Compression::none());
        enc.write_all(&raw).expect("write stored zlib");
        let bytes = enc.finish().expect("finish stored zlib");

        EncodedTreeBlob {
            encoding: TreeBlobEncoding::ZlibV1,
            uncompressed_bytes,
            bytes,
        }
    }

    #[test]
    fn regression_enforces_64_mib_per_drive_and_192_mib_global_budgets_preserving_baselines_and_keeping_scan_in_explorer(
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path().join("gravity_budget_limits.db")).expect("open db");

        let vol_c = "vol:{cccc0001-0000-0000-0000-000000000001}";
        let vol_d = "vol:{dddd0002-0000-0000-0000-000000000002}";
        let vol_e = "vol:{eeee0003-0000-0000-0000-000000000003}";
        let vol_f = "vol:{ffff0004-0000-0000-0000-000000000004}";

        db.with_conn(|conn| {
            volumes_repo::upsert_volumes(
                conn,
                &[
                    make_volume(vol_c, "C"),
                    make_volume(vol_d, "D"),
                    make_volume(vol_e, "E"),
                    make_volume(vol_f, "F"),
                ],
            )?;

            // -----------------------------------------------------------------
            // Part 1: 64 MiB per-drive budget when a pinned baseline fills ~59 MiB
            // -----------------------------------------------------------------
            let d_base_blob =
                make_sized_zlib_blob("scan-d-base", vol_d, "D:\\", "base_d.dat", 59);
            assert!(d_base_blob.bytes.len() > 58 * 1024 * 1024);
            assert!((d_base_blob.bytes.len() as u64) <= MAX_SNAPSHOT_BYTES_PER_VOLUME);
            scans_repo::insert_scan_summary(
                conn,
                &make_summary(
                    "scan-d-base",
                    vol_d,
                    "2026-12-05T08:00:00.000Z",
                    ScanOutcome::Completed,
                    true,
                    59_000_000,
                    200_000_000_000,
                ),
            )?;
            trees_repo::upsert_encoded_latest_scan_tree(
                conn,
                vol_d,
                "scan-d-base",
                &d_base_blob,
            )?;
            let d_base_snap = save_snapshot_from_scan(
                conn,
                vol_d,
                "scan-d-base",
                Some("Pinned 59 MiB Baseline"),
                true,
                SnapshotCaptureMode::ManualBaseline,
            )?;
            assert!(d_base_snap.is_baseline);

            // Add a small 3 MiB non-baseline snapshot on D:\ (~62 MiB <= 64 MiB)
            let d_roll_blob = make_sized_zlib_blob("scan-d-roll", vol_d, "D:\\", "roll_d.dat", 3);
            scans_repo::insert_scan_summary(
                conn,
                &make_summary(
                    "scan-d-roll",
                    vol_d,
                    "2026-12-05T08:30:00.000Z",
                    ScanOutcome::Completed,
                    true,
                    62_000_000,
                    199_000_000_000,
                ),
            )?;
            trees_repo::upsert_encoded_latest_scan_tree(
                conn,
                vol_d,
                "scan-d-roll",
                &d_roll_blob,
            )?;
            save_snapshot_from_scan(
                conn,
                vol_d,
                "scan-d-roll",
                None,
                false,
                SnapshotCaptureMode::AutoAfterBaseline,
            )?;

            // New completed scan on D:\ (~10 MiB): even after considering `scan-d-roll` for eviction,
            // 59 MiB baseline + 10 MiB candidate > 64 MiB per-drive limit!
            let d_over_blob = make_sized_zlib_blob(
                "scan-d-over-64",
                vol_d,
                "D:\\",
                "explorer_probe_64mib.dat",
                10,
            );
            scans_repo::insert_scan_summary(
                conn,
                &make_summary(
                    "scan-d-over-64",
                    vol_d,
                    "2026-12-05T09:00:00.000Z",
                    ScanOutcome::Completed,
                    true,
                    70_000_000,
                    198_000_000_000,
                ),
            )?;
            trees_repo::upsert_encoded_latest_scan_tree(
                conn,
                vol_d,
                "scan-d-over-64",
                &d_over_blob,
            )?;

            let per_vol_outcome = try_save_snapshot_from_scan(
                conn,
                vol_d,
                "scan-d-over-64",
                None,
                false,
                SnapshotCaptureMode::AutoAfterBaseline,
            )?;
            match &per_vol_outcome {
                SnapshotSaveOutcome::SkippedBudgetExceeded { kind, message, .. } => {
                    assert_eq!(*kind, SnapshotBudgetSkipKind::PerVolumeByteLimit);
                    assert!(message.contains("64 MiB"));
                    assert!(message.contains("Storage Explorer"));
                }
                SnapshotSaveOutcome::Saved(_) => {
                    panic!("expected PerVolumeByteLimit skip when baseline + candidate > 64 MiB");
                }
            }

            // Pinned baseline is preserved and D:\ snapshot bytes stay strictly <= 64 MiB
            let d_resp = list_volume_snapshots_response(conn, vol_d, 0)?;
            assert!(d_resp
                .snapshots
                .iter()
                .any(|s| s.scan_id == "scan-d-base" && s.is_baseline));
            assert!(
                !d_resp
                    .snapshots
                    .iter()
                    .any(|s| s.scan_id == "scan-d-over-64")
            );
            assert!(d_resp.storage_stats.volume_blob_bytes <= MAX_SNAPSHOT_BYTES_PER_VOLUME);
            assert!(d_resp
                .skipped_snapshot_notice
                .as_deref()
                .is_some_and(|m| m.contains("64 MiB")));

            // Completed scan `scan-d-over-64` remains usable and browsable in Storage Explorer!
            let d_latest_summary = scans_repo::get_latest_usable_scan_summary(conn, vol_d)?
                .expect("latest D summary");
            assert_eq!(d_latest_summary.scan_id, "scan-d-over-64");
            assert!(d_latest_summary.has_nested_tree);
            assert!(d_latest_summary
                .snapshot_skipped_reason
                .as_deref()
                .is_some_and(|m| m.contains("64 MiB")));

            let d_tree_bytes = trees_repo::get_scan_tree_blob(conn, vol_d, "scan-d-over-64")?
                .expect("latest D tree blob");
            let d_decoded = ScanTreeIndex::decode_binary(&d_tree_bytes)?;
            let d_listing = d_decoded.query_listing(&ExplorerListingRequest {
                volume_id: vol_d.into(),
                scan_id: "scan-d-over-64".into(),
                dir_id: Some(0),
                focus_root_entry_name: None,
                category_filter: None,
                sort_field: ExplorerSortField::EstimatedBytes,
                sort_direction: SortDirection::Desc,
                offset: 0,
                limit: 50,
                reveal_key: None,
            })?;
            assert!(d_listing
                .items
                .iter()
                .any(|item| item.name == "explorer_probe_64mib.dat"));

            // -----------------------------------------------------------------
            // Part 2: 192 MiB global budget across drives when protected baselines fill ~180 MiB
            // -----------------------------------------------------------------
            for (vol, sid, mount) in [
                (vol_c, "scan-c-base", "C:\\"),
                (vol_e, "scan-e-base", "E:\\"),
            ] {
                let blob = make_sized_zlib_blob(sid, vol, mount, "base.dat", 60);
                assert!((blob.bytes.len() as u64) <= MAX_SNAPSHOT_BYTES_PER_VOLUME);
                scans_repo::insert_scan_summary(
                    conn,
                    &make_summary(
                        sid,
                        vol,
                        "2026-12-05T09:15:00.000Z",
                        ScanOutcome::Completed,
                        true,
                        60_000_000,
                        200_000_000_000,
                    ),
                )?;
                trees_repo::upsert_encoded_latest_scan_tree(conn, vol, sid, &blob)?;
                let snap = save_snapshot_from_scan(
                    conn,
                    vol,
                    sid,
                    Some("Pinned 60 MiB Baseline"),
                    true,
                    SnapshotCaptureMode::ManualBaseline,
                )?;
                assert!(snap.is_baseline);
            }

            // Protected baselines across C:, D:, E: now occupy ~179 MiB (<= 192 MiB).
            // Complete a 16 MiB scan on F:\ (<= 64 MiB per-drive, so per-drive passes,
            // while ~179 MiB + 16 MiB = ~195 MiB > 192 MiB global budget even after evicting D:'s 3 MiB non-baseline!).
            let f_over_blob = make_sized_zlib_blob(
                "scan-f-over-192",
                vol_f,
                "F:\\",
                "explorer_probe_192mib.dat",
                16,
            );
            assert!((f_over_blob.bytes.len() as u64) <= MAX_SNAPSHOT_BYTES_PER_VOLUME);
            scans_repo::insert_scan_summary(
                conn,
                &make_summary(
                    "scan-f-over-192",
                    vol_f,
                    "2026-12-05T10:00:00.000Z",
                    ScanOutcome::Completed,
                    true,
                    16_000_000,
                    200_000_000_000,
                ),
            )?;
            trees_repo::upsert_encoded_latest_scan_tree(
                conn,
                vol_f,
                "scan-f-over-192",
                &f_over_blob,
            )?;

            let global_outcome = try_save_snapshot_from_scan(
                conn,
                vol_f,
                "scan-f-over-192",
                Some("Would Exceed Global Cap"),
                true,
                SnapshotCaptureMode::ManualBaseline,
            )?;
            match &global_outcome {
                SnapshotSaveOutcome::SkippedBudgetExceeded { kind, message, .. } => {
                    assert_eq!(*kind, SnapshotBudgetSkipKind::GlobalByteLimit);
                    assert!(message.contains("192 MiB"));
                    assert!(message.contains("Storage Explorer"));
                }
                SnapshotSaveOutcome::Saved(_) => {
                    panic!("expected GlobalByteLimit skip when protected baselines + candidate > 192 MiB");
                }
            }

            // All pinned baselines on C:, D:, E: remain intact, and global snapshot bytes stay <= 192 MiB
            assert!(list_volume_snapshots(conn, vol_c)?
                .iter()
                .any(|s| s.is_baseline));
            assert!(list_volume_snapshots(conn, vol_d)?
                .iter()
                .any(|s| s.is_baseline));
            assert!(list_volume_snapshots(conn, vol_e)?
                .iter()
                .any(|s| s.is_baseline));

            let f_resp = list_volume_snapshots_response(conn, vol_f, 0)?;
            assert!(f_resp.snapshots.is_empty());
            assert!(f_resp.storage_stats.total_blob_bytes <= MAX_TOTAL_SNAPSHOT_BYTES);
            assert!(f_resp
                .skipped_snapshot_notice
                .as_deref()
                .is_some_and(|m| m.contains("192 MiB")));

            // Completed scan `scan-f-over-192` remains available in Storage Explorer on F:\!
            let f_latest_summary = scans_repo::get_latest_usable_scan_summary(conn, vol_f)?
                .expect("latest F summary");
            assert_eq!(f_latest_summary.scan_id, "scan-f-over-192");
            assert!(f_latest_summary.has_nested_tree);
            assert!(f_latest_summary
                .snapshot_skipped_reason
                .as_deref()
                .is_some_and(|m| m.contains("192 MiB")));

            let f_tree_bytes = trees_repo::get_scan_tree_blob(conn, vol_f, "scan-f-over-192")?
                .expect("latest F tree blob");
            let f_decoded = ScanTreeIndex::decode_binary(&f_tree_bytes)?;
            let f_listing = f_decoded.query_listing(&ExplorerListingRequest {
                volume_id: vol_f.into(),
                scan_id: "scan-f-over-192".into(),
                dir_id: Some(0),
                focus_root_entry_name: None,
                category_filter: None,
                sort_field: ExplorerSortField::EstimatedBytes,
                sort_direction: SortDirection::Desc,
                offset: 0,
                limit: 50,
                reveal_key: None,
            })?;
            assert!(f_listing
                .items
                .iter()
                .any(|item| item.name == "explorer_probe_192mib.dat"));

            Ok(())
        })
        .expect("verify 64 MiB and 192 MiB snapshot byte budgets");
    }
}
