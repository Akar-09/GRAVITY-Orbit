use rusqlite::{params, Connection, OptionalExtension};

use crate::domain::error::{AppError, AppResult};
use crate::domain::scan::{
    compare_estimate_with_windows_used, RootEntrySummary, ScanOutcome, ScanSummary,
    SkippedEntrySample,
};
use crate::scanner::tree_index::TREE_BINARY_FORMAT_VERSION;

fn to_sql_i64(field: &str, val: u64) -> AppResult<i64> {
    i64::try_from(val).map_err(|_| {
        AppError::Validation(format!(
            "Scan counter '{field}' exceeds SQLite signed 64-bit integer range."
        ))
    })
}

fn to_opt_sql_i64(field: &str, val: Option<u64>) -> AppResult<Option<i64>> {
    val.map(|v| to_sql_i64(field, v)).transpose()
}

fn from_sql_u64(val: i64) -> u64 {
    if val < 0 {
        0
    } else {
        val as u64
    }
}

pub fn insert_scan_summary(conn: &Connection, summary: &ScanSummary) -> AppResult<()> {
    let top_entries_json = serde_json::to_string(&summary.top_entries)
        .map_err(|e| AppError::Internal(format!("Failed serializing top_entries: {e}")))?;
    let skipped_samples_json = serde_json::to_string(&summary.skipped_samples)
        .map_err(|e| AppError::Internal(format!("Failed serializing skipped_samples: {e}")))?;

    let duration_ms = to_sql_i64("duration_ms", summary.duration_ms)?;
    let files_count = to_sql_i64("files_count", summary.files_count)?;
    let folders_count = to_sql_i64("folders_count", summary.folders_count)?;
    let scanned_logical_bytes = to_sql_i64("scanned_logical_bytes", summary.scanned_logical_bytes)?;
    let scanned_allocated_bytes =
        to_sql_i64("scanned_allocated_bytes", summary.scanned_allocated_bytes)?;
    let volume_total = to_opt_sql_i64(
        "volume_total_bytes_at_scan",
        summary.volume_total_bytes_at_scan,
    )?;
    let volume_used = to_opt_sql_i64(
        "volume_used_bytes_at_scan",
        summary.volume_used_bytes_at_scan,
    )?;
    let volume_free = to_opt_sql_i64(
        "volume_free_bytes_at_scan",
        summary.volume_free_bytes_at_scan,
    )?;
    let caller_avail = to_opt_sql_i64(
        "caller_available_free_bytes_at_scan",
        summary.caller_available_free_bytes_at_scan,
    )?;
    let skipped_access = to_sql_i64(
        "skipped_access_denied_count",
        summary.skipped_access_denied_count,
    )?;
    let skipped_reparse = to_sql_i64("skipped_reparse_count", summary.skipped_reparse_count)?;
    let skipped_io = to_sql_i64("skipped_io_error_count", summary.skipped_io_error_count)?;
    let vanished = to_sql_i64(
        "vanished_during_scan_count",
        summary.vanished_during_scan_count,
    )?;

    conn.execute(
        r#"
        INSERT INTO scan_summaries (
            scan_id,
            volume_id,
            mount_point_at_scan,
            started_at,
            finished_at,
            duration_ms,
            outcome,
            failure_reason,
            files_count,
            folders_count,
            scanned_logical_bytes,
            scanned_allocated_bytes,
            volume_total_bytes_at_scan,
            volume_used_bytes_at_scan,
            volume_free_bytes_at_scan,
            caller_available_free_bytes_at_scan,
            skipped_access_denied_count,
            skipped_reparse_count,
            skipped_io_error_count,
            vanished_during_scan_count,
            top_entries_json,
            skipped_samples_json,
            snapshot_skipped_reason
        )
        VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
            ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23
        )
        "#,
        params![
            summary.scan_id,
            summary.volume_id,
            summary.mount_point_at_scan,
            summary.started_at,
            summary.finished_at,
            duration_ms,
            summary.outcome.as_db_str(),
            summary.failure_reason,
            files_count,
            folders_count,
            scanned_logical_bytes,
            scanned_allocated_bytes,
            volume_total,
            volume_used,
            volume_free,
            caller_avail,
            skipped_access,
            skipped_reparse,
            skipped_io,
            vanished,
            top_entries_json,
            skipped_samples_json,
            summary.snapshot_skipped_reason,
        ],
    )
    .map_err(|e| AppError::database("Failed inserting scan summary.", e))?;

    Ok(())
}

pub fn set_scan_snapshot_skipped_reason(
    conn: &Connection,
    volume_id: &str,
    scan_id: &str,
    reason: Option<&str>,
) -> AppResult<()> {
    conn.execute(
        r#"
        UPDATE scan_summaries
        SET snapshot_skipped_reason = ?3
        WHERE volume_id = ?1
          AND scan_id = ?2
        "#,
        params![volume_id, scan_id, reason],
    )
    .map_err(|e| AppError::database("Failed updating snapshot skipped notice.", e))?;
    Ok(())
}

fn row_to_scan_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<ScanSummary> {
    let outcome_str: String = row.get(6)?;
    let outcome = ScanOutcome::from_db_str(&outcome_str).unwrap_or(ScanOutcome::Partial);
    let top_json: String = row.get(20)?;
    let skipped_json: String = row.get(21)?;
    let has_nested_tree_int: i64 = row.get(22)?;
    let snapshot_skipped_reason: Option<String> = row.get(23)?;

    let top_entries: Vec<RootEntrySummary> = serde_json::from_str(&top_json).unwrap_or_default();
    let skipped_samples: Vec<SkippedEntrySample> =
        serde_json::from_str(&skipped_json).unwrap_or_default();

    let scanned_allocated_bytes = from_sql_u64(row.get(11)?);
    let vol_total_opt: Option<i64> = row.get(12)?;
    let vol_used_opt: Option<i64> = row.get(13)?;
    let vol_free_opt: Option<i64> = row.get(14)?;
    let caller_avail_opt: Option<i64> = row.get(15)?;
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
    let windows_comparison =
        compare_estimate_with_windows_used(scanned_allocated_bytes, volume_used_bytes_at_scan);

    Ok(ScanSummary {
        scan_id: row.get(0)?,
        volume_id: row.get(1)?,
        mount_point_at_scan: row.get(2)?,
        started_at: row.get(3)?,
        finished_at: row.get(4)?,
        duration_ms: from_sql_u64(row.get(5)?),
        outcome,
        failure_reason: row.get(7)?,
        has_nested_tree: has_nested_tree_int != 0,
        snapshot_skipped_reason,
        files_count: from_sql_u64(row.get(8)?),
        folders_count: from_sql_u64(row.get(9)?),
        scanned_logical_bytes: from_sql_u64(row.get(10)?),
        scanned_allocated_bytes,
        volume_total_bytes_at_scan,
        volume_used_bytes_at_scan,
        volume_free_bytes_at_scan,
        caller_available_free_bytes_at_scan,
        windows_comparison,
        skipped_access_denied_count: from_sql_u64(row.get(16)?),
        skipped_reparse_count: from_sql_u64(row.get(17)?),
        skipped_io_error_count: from_sql_u64(row.get(18)?),
        vanished_during_scan_count: from_sql_u64(row.get(19)?),
        top_entries,
        skipped_samples,
    })
}

/// Returns the persisted scan summary for an exact `scan_id` (any outcome: completed, partial,
/// cancelled, or failed) so backend flows can verify scan identity, volume, timing, and outcome.
pub fn get_scan_summary_by_id(conn: &Connection, scan_id: &str) -> AppResult<Option<ScanSummary>> {
    let mut stmt = conn
        .prepare(
            r#"
            SELECT
                scan_id,
                volume_id,
                mount_point_at_scan,
                started_at,
                finished_at,
                duration_ms,
                outcome,
                failure_reason,
                files_count,
                folders_count,
                scanned_logical_bytes,
                scanned_allocated_bytes,
                volume_total_bytes_at_scan,
                volume_used_bytes_at_scan,
                volume_free_bytes_at_scan,
                caller_available_free_bytes_at_scan,
                skipped_access_denied_count,
                skipped_reparse_count,
                skipped_io_error_count,
                vanished_during_scan_count,
                top_entries_json,
                skipped_samples_json,
                EXISTS (
                    SELECT 1
                    FROM scan_tree_blobs stb
                    WHERE stb.volume_id = scan_summaries.volume_id
                      AND stb.scan_id = scan_summaries.scan_id
                      AND stb.format_version = ?2
                ) AS has_nested_tree,
                snapshot_skipped_reason
            FROM scan_summaries
            WHERE scan_id = ?1
            LIMIT 1
            "#,
        )
        .map_err(|e| AppError::database("Failed preparing scan summary lookup query.", e))?;

    stmt.query_row(
        params![scan_id, TREE_BINARY_FORMAT_VERSION],
        row_to_scan_summary,
    )
    .optional()
    .map_err(|e| AppError::database("Failed reading scan summary by ID.", e))
}

/// Returns the most recent completed or partial scan summary for `volume_id`.
/// Cancelled or failed runs do not overwrite a previously completed/partial summary.
pub fn get_latest_usable_scan_summary(
    conn: &Connection,
    volume_id: &str,
) -> AppResult<Option<ScanSummary>> {
    let mut stmt = conn
        .prepare(
            r#"
            SELECT
                scan_id,
                volume_id,
                mount_point_at_scan,
                started_at,
                finished_at,
                duration_ms,
                outcome,
                failure_reason,
                files_count,
                folders_count,
                scanned_logical_bytes,
                scanned_allocated_bytes,
                volume_total_bytes_at_scan,
                volume_used_bytes_at_scan,
                volume_free_bytes_at_scan,
                caller_available_free_bytes_at_scan,
                skipped_access_denied_count,
                skipped_reparse_count,
                skipped_io_error_count,
                vanished_during_scan_count,
                top_entries_json,
                skipped_samples_json,
                EXISTS (
                    SELECT 1
                    FROM scan_tree_blobs stb
                    WHERE stb.volume_id = scan_summaries.volume_id
                      AND stb.scan_id = scan_summaries.scan_id
                      AND stb.format_version = ?2
                ) AS has_nested_tree,
                snapshot_skipped_reason
            FROM scan_summaries
            WHERE volume_id = ?1
              AND outcome IN ('completed', 'partial')
            ORDER BY finished_at DESC, rowid DESC
            LIMIT 1
            "#,
        )
        .map_err(|e| AppError::database("Failed preparing latest scan summary query.", e))?;

    stmt.query_row(
        params![volume_id, TREE_BINARY_FORMAT_VERSION],
        row_to_scan_summary,
    )
    .optional()
    .map_err(|e| AppError::database("Failed reading latest scan summary.", e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{volumes_repo, Database};
    use crate::domain::drive::{
        compute_volume_wide_capacity, format_display_name, DriveType, StableIdKind, VolumeInfo,
        VolumeStatus,
    };
    use crate::domain::scan::{EstimateComparisonRelation, RootEntryKind, SkipReason};

    fn seed_volume(conn: &mut Connection, volume_id: &str) {
        let cap = compute_volume_wide_capacity(
            500_000_000_000,
            200_000_000_000,
            200_000_000_000,
            Some(500_000_000_000),
        )
        .unwrap();
        let vol = VolumeInfo {
            volume_id: volume_id.to_string(),
            stable_id_kind: StableIdKind::VolumeGuid,
            is_stable_id: true,
            drive_letter: Some("D".to_string()),
            mount_point: "D:\\".to_string(),
            label: Some("Data".to_string()),
            display_name: format_display_name(Some("Data"), Some("D"), DriveType::Fixed),
            file_system: Some("NTFS".to_string()),
            drive_type: DriveType::Fixed,
            is_removable: false,
            status: VolumeStatus::Ready,
            capacity: Some(cap),
            caller_available_free_bytes: Some(200_000_000_000),
            unavailable_reason: None,
            status_message: None,
            observed_at: "2026-12-04T03:20:00.000Z".to_string(),
            container_id: None,
            capacity_note: None,
            is_case_sensitive: None,
        };
        volumes_repo::upsert_volumes(conn, std::slice::from_ref(&vol)).expect("seed volume");
    }

    #[test]
    fn persists_usable_scan_summary_and_ignores_later_cancelled_run_as_latest() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path().join("gravity.db")).expect("open db");
        let vol_id = "vol:{dddd0000-1111-2222-3333-444455556666}";

        db.with_conn(|conn| {
            seed_volume(conn, vol_id);

            let partial_summary = ScanSummary {
                scan_id: "scan-1".to_string(),
                volume_id: vol_id.to_string(),
                mount_point_at_scan: "D:\\".to_string(),
                started_at: "2026-12-04T03:21:00.000Z".to_string(),
                finished_at: "2026-12-04T03:21:05.000Z".to_string(),
                duration_ms: 5000,
                outcome: ScanOutcome::Partial,
                failure_reason: None,
                has_nested_tree: false,
                snapshot_skipped_reason: None,
                files_count: 1420,
                folders_count: 85,
                scanned_logical_bytes: 280_000_000_000,
                scanned_allocated_bytes: 280_500_000_000,
                volume_total_bytes_at_scan: Some(500_000_000_000),
                volume_used_bytes_at_scan: Some(300_000_000_000),
                volume_free_bytes_at_scan: Some(200_000_000_000),
                caller_available_free_bytes_at_scan: Some(200_000_000_000),
                windows_comparison: compare_estimate_with_windows_used(
                    280_500_000_000,
                    Some(300_000_000_000),
                ),
                skipped_access_denied_count: 1,
                skipped_reparse_count: 2,
                skipped_io_error_count: 0,
                vanished_during_scan_count: 0,
                top_entries: vec![RootEntrySummary {
                    name: "Projects".to_string(),
                    relative_path: "Projects".to_string(),
                    kind: RootEntryKind::Directory,
                    allocated_bytes: 200_000_000_000,
                    logical_bytes: 199_900_000_000,
                    files_count: 1200,
                    folders_count: 70,
                    skipped_count: 0,
                }],
                skipped_samples: vec![SkippedEntrySample {
                    path: "D:\\System Volume Information".to_string(),
                    reason: SkipReason::AccessDenied,
                    detail: Some("Win32 error 5".to_string()),
                }],
            };
            insert_scan_summary(conn, &partial_summary)?;

            let cancelled_summary = ScanSummary {
                scan_id: "scan-2".to_string(),
                finished_at: "2026-12-04T03:22:00.000Z".to_string(),
                outcome: ScanOutcome::Cancelled,
                ..partial_summary.clone()
            };
            insert_scan_summary(conn, &cancelled_summary)?;

            let loaded = get_latest_usable_scan_summary(conn, vol_id)?.expect("usable summary");
            assert_eq!(loaded.scan_id, "scan-1");
            assert_eq!(loaded.outcome, ScanOutcome::Partial);
            assert!(!loaded.has_nested_tree);
            assert_eq!(
                loaded.windows_comparison.relation,
                EstimateComparisonRelation::LowerThanWindows
            );
            assert_eq!(
                loaded.windows_comparison.difference_bytes,
                Some(19_500_000_000)
            );
            assert_eq!(loaded.top_entries.len(), 1);
            assert_eq!(loaded.skipped_samples.len(), 1);

            // Saved summary where estimate is ABOVE Windows figure (e.g. shared hard links)
            let higher_summary = ScanSummary {
                scan_id: "scan-3".to_string(),
                finished_at: "2026-12-04T03:23:00.000Z".to_string(),
                scanned_allocated_bytes: 315_000_000_000,
                volume_used_bytes_at_scan: Some(300_000_000_000),
                windows_comparison: compare_estimate_with_windows_used(
                    315_000_000_000,
                    Some(300_000_000_000),
                ),
                ..partial_summary.clone()
            };
            insert_scan_summary(conn, &higher_summary)?;
            let loaded_higher =
                get_latest_usable_scan_summary(conn, vol_id)?.expect("higher summary");
            assert_eq!(
                loaded_higher.windows_comparison.relation,
                EstimateComparisonRelation::HigherThanWindows
            );
            assert_eq!(
                loaded_higher.windows_comparison.difference_bytes,
                Some(15_000_000_000)
            );

            // Saved summary where Windows figure at scan time is UNAVAILABLE
            let unavail_summary = ScanSummary {
                scan_id: "scan-4".to_string(),
                finished_at: "2026-12-04T03:24:00.000Z".to_string(),
                volume_total_bytes_at_scan: None,
                volume_used_bytes_at_scan: None,
                volume_free_bytes_at_scan: None,
                caller_available_free_bytes_at_scan: None,
                windows_comparison: compare_estimate_with_windows_used(280_500_000_000, None),
                ..partial_summary
            };
            insert_scan_summary(conn, &unavail_summary)?;
            let loaded_unavail =
                get_latest_usable_scan_summary(conn, vol_id)?.expect("unavailable summary");
            assert_eq!(loaded_unavail.volume_used_bytes_at_scan, None);
            assert_eq!(
                loaded_unavail.windows_comparison.relation,
                EstimateComparisonRelation::WindowsUnavailable
            );
            assert_eq!(loaded_unavail.windows_comparison.difference_bytes, None);
            assert!(!loaded_unavail.has_nested_tree);

            // Attaching a Phase 03 nested tree blob marks has_nested_tree = true
            crate::db::trees_repo::upsert_scan_tree(conn, vol_id, "scan-4", b"GRVTREE\x01stub")?;
            let loaded_with_tree =
                get_latest_usable_scan_summary(conn, vol_id)?.expect("summary with tree");
            assert!(loaded_with_tree.has_nested_tree);
            Ok(())
        })
        .expect("scan repo test");
    }
}
