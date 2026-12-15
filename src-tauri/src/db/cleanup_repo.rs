#![forbid(unsafe_code)]

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};

use crate::domain::cleanup::{
    compute_signed_free_delta, normalize_win_path_key, CleanupBatchReport, CleanupBatchStatus,
    CleanupCategory, CleanupEntryKind, CleanupRuleId, CleanupScopeRoot, QuarantineItemRecord,
    QuarantineItemState, MAX_TERMINAL_QUARANTINE_HISTORY_ROWS,
};
use crate::domain::error::{AppError, AppResult};

fn to_sql_i64(field: &str, bytes: u64) -> AppResult<i64> {
    i64::try_from(bytes).map_err(|_| {
        AppError::Validation(format!(
            "Byte count for '{field}' exceeds SQLite signed 64-bit integer range."
        ))
    })
}

fn opt_to_sql_i64(field: &str, bytes: Option<u64>) -> AppResult<Option<i64>> {
    bytes.map(|b| to_sql_i64(field, b)).transpose()
}

fn from_sql_u64(value: i64) -> u64 {
    if value < 0 {
        0
    } else {
        value as u64
    }
}

pub fn list_scope_roots(conn: &Connection) -> AppResult<Vec<CleanupScopeRoot>> {
    let mut stmt = conn
        .prepare(
            r#"
            SELECT scope_id, volume_id, root_path, label, enabled, added_at, last_previewed_at
            FROM cleanup_scope_roots
            ORDER BY added_at ASC, scope_id ASC
            "#,
        )
        .map_err(|e| AppError::database("Failed preparing cleanup_scope_roots query.", e))?;

    let rows = stmt
        .query_map([], |row| {
            let enabled_raw: i64 = row.get(4)?;
            Ok(CleanupScopeRoot {
                scope_id: row.get(0)?,
                volume_id: row.get(1)?,
                root_path: row.get(2)?,
                label: row.get(3)?,
                enabled: enabled_raw != 0,
                is_available: true,
                added_at: row.get(5)?,
                last_previewed_at: row.get(6)?,
            })
        })
        .map_err(|e| AppError::database("Failed querying cleanup_scope_roots.", e))?;

    let mut out = Vec::new();
    for item in rows {
        out.push(
            item.map_err(|e| AppError::database("Failed decoding cleanup_scope_roots row.", e))?,
        );
    }
    Ok(out)
}

pub fn upsert_scope_root(
    conn: &Connection,
    scope_id: &str,
    volume_id: &str,
    root_path: &str,
    label: &str,
    now_iso: &str,
) -> AppResult<()> {
    let normalized_key = normalize_win_path_key(Path::new(root_path));
    conn.execute(
        r#"
        INSERT INTO cleanup_scope_roots (
            scope_id, volume_id, root_path, normalized_key, label, enabled, added_at, last_previewed_at
        )
        VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, NULL)
        ON CONFLICT(normalized_key) DO UPDATE SET
            root_path = excluded.root_path,
            volume_id = excluded.volume_id,
            label = excluded.label,
            enabled = 1
        "#,
        params![scope_id, volume_id, root_path, normalized_key, label, now_iso],
    )
    .map_err(|e| AppError::database("Failed upserting cleanup scope root.", e))?;
    Ok(())
}

pub fn set_scope_root_enabled(conn: &Connection, scope_id: &str, enabled: bool) -> AppResult<()> {
    conn.execute(
        "UPDATE cleanup_scope_roots SET enabled = ?2 WHERE scope_id = ?1",
        params![scope_id, i64::from(enabled)],
    )
    .map_err(|e| AppError::database("Failed updating cleanup scope enabled flag.", e))?;
    Ok(())
}

pub fn remove_scope_root(conn: &Connection, scope_id: &str) -> AppResult<()> {
    conn.execute(
        "DELETE FROM cleanup_scope_roots WHERE scope_id = ?1",
        params![scope_id],
    )
    .map_err(|e| AppError::database("Failed removing cleanup scope root.", e))?;
    Ok(())
}

pub fn touch_scope_previewed_at(
    conn: &Connection,
    scope_ids: &[String],
    now_iso: &str,
) -> AppResult<()> {
    for sid in scope_ids {
        conn.execute(
            "UPDATE cleanup_scope_roots SET last_previewed_at = ?2 WHERE scope_id = ?1",
            params![sid, now_iso],
        )
        .map_err(|e| AppError::database("Failed updating cleanup scope preview timestamp.", e))?;
    }
    Ok(())
}

pub struct NewCleanupBatch<'a> {
    pub batch_id: &'a str,
    pub source_volume_id: &'a str,
    pub quarantine_volume_id: &'a str,
    pub quarantine_root_path: &'a str,
    pub same_volume_move: bool,
    pub started_at: &'a str,
    pub requested_items_count: usize,
    pub source_free_bytes_before: Option<u64>,
    pub quarantine_free_bytes_before: Option<u64>,
}

pub fn insert_cleanup_batch_started(
    conn: &Connection,
    batch: &NewCleanupBatch<'_>,
) -> AppResult<()> {
    let req_i64 = i64::try_from(batch.requested_items_count).unwrap_or(i64::MAX);
    let src_before = opt_to_sql_i64("source_free_bytes_before", batch.source_free_bytes_before)?;
    let quar_before = opt_to_sql_i64(
        "quarantine_free_bytes_before",
        batch.quarantine_free_bytes_before,
    )?;

    conn.execute(
        r#"
        INSERT INTO cleanup_batches (
            batch_id,
            source_volume_id,
            quarantine_volume_id,
            quarantine_root_path,
            same_volume_move,
            started_at,
            finished_at,
            status,
            requested_items_count,
            moved_items_count,
            skipped_items_count,
            moved_logical_bytes,
            moved_allocated_bytes,
            source_free_bytes_before,
            source_free_bytes_after,
            quarantine_free_bytes_before,
            quarantine_free_bytes_after,
            free_space_explanation
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, 'in_progress', ?7, 0, 0, 0, 0, ?8, NULL, ?9, NULL, '')
        "#,
        params![
            batch.batch_id,
            batch.source_volume_id,
            batch.quarantine_volume_id,
            batch.quarantine_root_path,
            i64::from(batch.same_volume_move),
            batch.started_at,
            req_i64,
            src_before,
            quar_before,
        ],
    )
    .map_err(|e| AppError::database("Failed inserting cleanup batch.", e))?;
    Ok(())
}

pub struct FinalizeCleanupBatch<'a> {
    pub batch_id: &'a str,
    pub finished_at: &'a str,
    pub status: CleanupBatchStatus,
    pub moved_items_count: usize,
    pub skipped_items_count: usize,
    pub moved_logical_bytes: u64,
    pub moved_allocated_bytes: u64,
    pub source_free_bytes_after: Option<u64>,
    pub quarantine_free_bytes_after: Option<u64>,
    pub free_space_explanation: &'a str,
}

pub fn finalize_cleanup_batch(conn: &Connection, fin: &FinalizeCleanupBatch<'_>) -> AppResult<()> {
    let moved_cnt = i64::try_from(fin.moved_items_count).unwrap_or(i64::MAX);
    let skipped_cnt = i64::try_from(fin.skipped_items_count).unwrap_or(i64::MAX);
    let log_b = to_sql_i64("moved_logical_bytes", fin.moved_logical_bytes)?;
    let alloc_b = to_sql_i64("moved_allocated_bytes", fin.moved_allocated_bytes)?;
    let src_after = opt_to_sql_i64("source_free_bytes_after", fin.source_free_bytes_after)?;
    let quar_after = opt_to_sql_i64(
        "quarantine_free_bytes_after",
        fin.quarantine_free_bytes_after,
    )?;

    conn.execute(
        r#"
        UPDATE cleanup_batches
        SET finished_at = ?2,
            status = ?3,
            moved_items_count = ?4,
            skipped_items_count = ?5,
            moved_logical_bytes = ?6,
            moved_allocated_bytes = ?7,
            source_free_bytes_after = ?8,
            quarantine_free_bytes_after = ?9,
            free_space_explanation = ?10
        WHERE batch_id = ?1
        "#,
        params![
            fin.batch_id,
            fin.finished_at,
            fin.status.as_db_str(),
            moved_cnt,
            skipped_cnt,
            log_b,
            alloc_b,
            src_after,
            quar_after,
            fin.free_space_explanation,
        ],
    )
    .map_err(|e| AppError::database("Failed finalizing cleanup batch.", e))?;
    Ok(())
}

pub fn get_latest_cleanup_batch(
    conn: &Connection,
    source_volume_id: Option<&str>,
) -> AppResult<Option<CleanupBatchReport>> {
    let decode_batch = |row: &rusqlite::Row<'_>| -> rusqlite::Result<CleanupBatchReport> {
        let same_vol: i64 = row.get(4)?;
        let status_raw: String = row.get(7)?;
        let req_raw: i64 = row.get(8)?;
        let moved_raw: i64 = row.get(9)?;
        let skip_raw: i64 = row.get(10)?;
        let log_raw: i64 = row.get(11)?;
        let alloc_raw: i64 = row.get(12)?;
        let src_before_raw: Option<i64> = row.get(13)?;
        let src_after_raw: Option<i64> = row.get(14)?;
        let quar_before_raw: Option<i64> = row.get(15)?;
        let quar_after_raw: Option<i64> = row.get(16)?;

        let src_before = src_before_raw.map(from_sql_u64);
        let src_after = src_after_raw.map(from_sql_u64);

        Ok(CleanupBatchReport {
            batch_id: row.get(0)?,
            source_volume_id: row.get(1)?,
            quarantine_volume_id: row.get(2)?,
            quarantine_root_path: row.get(3)?,
            same_volume_move: same_vol != 0,
            started_at: row.get(5)?,
            finished_at: row.get(6)?,
            status: CleanupBatchStatus::from_db_str(&status_raw),
            requested_items_count: usize::try_from(req_raw.max(0)).unwrap_or(0),
            moved_items_count: usize::try_from(moved_raw.max(0)).unwrap_or(0),
            skipped_items_count: usize::try_from(skip_raw.max(0)).unwrap_or(0),
            moved_logical_bytes: from_sql_u64(log_raw),
            moved_allocated_bytes: from_sql_u64(alloc_raw),
            source_free_bytes_before: src_before,
            source_free_bytes_after: src_after,
            source_free_delta_bytes: compute_signed_free_delta(src_before, src_after),
            quarantine_free_bytes_before: quar_before_raw.map(from_sql_u64),
            quarantine_free_bytes_after: quar_after_raw.map(from_sql_u64),
            free_space_explanation: row.get(17)?,
            item_outcomes: Vec::new(),
        })
    };

    if let Some(vol_id) = source_volume_id {
        conn.query_row(
            r#"
            SELECT batch_id, source_volume_id, quarantine_volume_id, quarantine_root_path,
                   same_volume_move, started_at, finished_at, status, requested_items_count,
                   moved_items_count, skipped_items_count, moved_logical_bytes, moved_allocated_bytes,
                   source_free_bytes_before, source_free_bytes_after,
                   quarantine_free_bytes_before, quarantine_free_bytes_after, free_space_explanation
            FROM cleanup_batches
            WHERE source_volume_id = ?1
            ORDER BY started_at DESC, batch_id DESC
            LIMIT 1
            "#,
            params![vol_id],
            decode_batch,
        )
        .optional()
        .map_err(|e| AppError::database("Failed querying latest cleanup batch for volume.", e))
    } else {
        conn.query_row(
            r#"
            SELECT batch_id, source_volume_id, quarantine_volume_id, quarantine_root_path,
                   same_volume_move, started_at, finished_at, status, requested_items_count,
                   moved_items_count, skipped_items_count, moved_logical_bytes, moved_allocated_bytes,
                   source_free_bytes_before, source_free_bytes_after,
                   quarantine_free_bytes_before, quarantine_free_bytes_after, free_space_explanation
            FROM cleanup_batches
            ORDER BY started_at DESC, batch_id DESC
            LIMIT 1
            "#,
            [],
            decode_batch,
        )
        .optional()
        .map_err(|e| AppError::database("Failed querying latest cleanup batch.", e))
    }
}

pub struct NewQuarantineItem<'a> {
    pub item_id: &'a str,
    pub batch_id: &'a str,
    pub source_volume_id: &'a str,
    pub original_path: &'a str,
    pub mount_point_at_move: &'a str,
    pub entry_kind: CleanupEntryKind,
    pub category: CleanupCategory,
    pub rule_id: CleanupRuleId,
    pub reason: &'a str,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub quarantine_volume_id: &'a str,
    pub quarantine_slot_path: &'a str,
    pub quarantine_payload_path: &'a str,
    pub state: QuarantineItemState,
    pub moved_at: &'a str,
}

pub fn insert_quarantine_item(conn: &Connection, item: &NewQuarantineItem<'_>) -> AppResult<()> {
    let log_b = to_sql_i64("logical_bytes", item.logical_bytes)?;
    let alloc_b = to_sql_i64("allocated_bytes", item.allocated_bytes)?;

    conn.execute(
        r#"
        INSERT INTO cleanup_quarantine_items (
            item_id, batch_id, source_volume_id, original_path, mount_point_at_move,
            entry_kind, category, rule_id, reason, logical_bytes, allocated_bytes,
            quarantine_volume_id, quarantine_slot_path, quarantine_payload_path,
            state, moved_at, restored_at, restored_to_path, last_error
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, NULL, NULL, NULL)
        "#,
        params![
            item.item_id,
            item.batch_id,
            item.source_volume_id,
            item.original_path,
            item.mount_point_at_move,
            item.entry_kind.as_db_str(),
            item.category.as_db_str(),
            item.rule_id.as_db_str(),
            item.reason,
            log_b,
            alloc_b,
            item.quarantine_volume_id,
            item.quarantine_slot_path,
            item.quarantine_payload_path,
            item.state.as_db_str(),
            item.moved_at,
        ],
    )
    .map_err(|e| AppError::database("Failed inserting quarantine item.", e))?;
    Ok(())
}

pub fn update_quarantine_item_state(
    conn: &Connection,
    item_id: &str,
    state: QuarantineItemState,
    restored_at: Option<&str>,
    restored_to_path: Option<&str>,
    last_error: Option<&str>,
) -> AppResult<()> {
    conn.execute(
        r#"
        UPDATE cleanup_quarantine_items
        SET state = ?2,
            restored_at = COALESCE(?3, restored_at),
            restored_to_path = COALESCE(?4, restored_to_path),
            last_error = ?5
        WHERE item_id = ?1
        "#,
        params![
            item_id,
            state.as_db_str(),
            restored_at,
            restored_to_path,
            last_error,
        ],
    )
    .map_err(|e| AppError::database("Failed updating quarantine item state.", e))?;
    Ok(())
}

pub fn set_quarantine_item_state_exact(
    conn: &Connection,
    item_id: &str,
    state: QuarantineItemState,
    restored_at: Option<&str>,
    restored_to_path: Option<&str>,
    last_error: Option<&str>,
) -> AppResult<()> {
    conn.execute(
        r#"
        UPDATE cleanup_quarantine_items
        SET state = ?2,
            restored_at = ?3,
            restored_to_path = ?4,
            last_error = ?5
        WHERE item_id = ?1
        "#,
        params![
            item_id,
            state.as_db_str(),
            restored_at,
            restored_to_path,
            last_error,
        ],
    )
    .map_err(|e| AppError::database("Failed setting exact quarantine item state.", e))?;
    Ok(())
}

fn decode_quarantine_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<QuarantineItemRecord> {
    let kind_raw: String = row.get(5)?;
    let cat_raw: String = row.get(6)?;
    let rule_raw: String = row.get(7)?;
    let log_raw: i64 = row.get(9)?;
    let alloc_raw: i64 = row.get(10)?;
    let state_raw: String = row.get(14)?;

    Ok(QuarantineItemRecord {
        item_id: row.get(0)?,
        batch_id: row.get(1)?,
        source_volume_id: row.get(2)?,
        original_path: row.get(3)?,
        mount_point_at_move: row.get(4)?,
        entry_kind: CleanupEntryKind::from_db_str(&kind_raw),
        category: CleanupCategory::from_db_str(&cat_raw),
        rule_id: CleanupRuleId::from_db_str(&rule_raw),
        reason: row.get(8)?,
        logical_bytes: from_sql_u64(log_raw),
        allocated_bytes: from_sql_u64(alloc_raw),
        quarantine_volume_id: row.get(11)?,
        quarantine_slot_path: row.get(12)?,
        quarantine_payload_path: row.get(13)?,
        state: QuarantineItemState::from_db_str(&state_raw),
        payload_present_on_disk: false,
        moved_at: row.get(15)?,
        restored_at: row.get(16)?,
        restored_to_path: row.get(17)?,
        last_error: row.get(18)?,
    })
}

pub fn get_quarantine_item(
    conn: &Connection,
    item_id: &str,
) -> AppResult<Option<QuarantineItemRecord>> {
    conn.query_row(
        r#"
        SELECT item_id, batch_id, source_volume_id, original_path, mount_point_at_move,
               entry_kind, category, rule_id, reason, logical_bytes, allocated_bytes,
               quarantine_volume_id, quarantine_slot_path, quarantine_payload_path,
               state, moved_at, restored_at, restored_to_path, last_error
        FROM cleanup_quarantine_items
        WHERE item_id = ?1
        "#,
        params![item_id],
        decode_quarantine_row,
    )
    .optional()
    .map_err(|e| AppError::database("Failed reading quarantine item by ID.", e))
}

pub fn ensure_recovery_batch_exists(
    conn: &Connection,
    batch_id: &str,
    source_volume_id: &str,
    quarantine_volume_id: &str,
    quarantine_root_path: &str,
    started_at: &str,
) -> AppResult<()> {
    let same_vol = i64::from(source_volume_id == quarantine_volume_id);
    conn.execute(
        r#"
        INSERT OR IGNORE INTO cleanup_batches (
            batch_id,
            source_volume_id,
            quarantine_volume_id,
            quarantine_root_path,
            same_volume_move,
            started_at,
            finished_at,
            status,
            requested_items_count,
            moved_items_count,
            skipped_items_count,
            moved_logical_bytes,
            moved_allocated_bytes,
            source_free_bytes_before,
            source_free_bytes_after,
            quarantine_free_bytes_before,
            quarantine_free_bytes_after,
            free_space_explanation
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, 'interrupted', 1, 0, 0, 0, 0, NULL, NULL, NULL, NULL, 'Reconciled preserved Quarantine Vault payload for recovery.')
        "#,
        params![
            batch_id,
            source_volume_id,
            quarantine_volume_id,
            quarantine_root_path,
            same_vol,
            started_at,
        ],
    )
    .map_err(|e| AppError::database("Failed ensuring recovery cleanup batch.", e))?;
    Ok(())
}

pub fn list_quarantine_items(
    conn: &Connection,
    terminal_limit: usize,
) -> AppResult<Vec<QuarantineItemRecord>> {
    let mut out = Vec::new();

    // Always return 100% of active / recovery items (`needs_recovery`, `quarantined`, `moving`, `restoring`)
    // without a row limit so preserved payloads can never be hidden behind terminal history.
    let mut active_stmt = conn
        .prepare(
            r#"
            SELECT item_id, batch_id, source_volume_id, original_path, mount_point_at_move,
                   entry_kind, category, rule_id, reason, logical_bytes, allocated_bytes,
                   quarantine_volume_id, quarantine_slot_path, quarantine_payload_path,
                   state, moved_at, restored_at, restored_to_path, last_error
            FROM cleanup_quarantine_items
            WHERE state IN ('needs_recovery', 'quarantined', 'moving', 'restoring')
            ORDER BY
                CASE state
                    WHEN 'needs_recovery' THEN 0
                    WHEN 'quarantined' THEN 1
                    WHEN 'moving' THEN 2
                    ELSE 3
                END ASC,
                moved_at DESC,
                item_id DESC
            "#,
        )
        .map_err(|e| AppError::database("Failed preparing active quarantine items query.", e))?;

    let active_iter = active_stmt
        .query_map([], decode_quarantine_row)
        .map_err(|e| AppError::database("Failed executing active quarantine items query.", e))?;
    for item in active_iter {
        out.push(item.map_err(|e| AppError::database("Failed decoding quarantine item row.", e))?);
    }

    let lim = i64::try_from(terminal_limit).unwrap_or(100);
    let mut term_stmt = conn
        .prepare(
            r#"
            SELECT item_id, batch_id, source_volume_id, original_path, mount_point_at_move,
                   entry_kind, category, rule_id, reason, logical_bytes, allocated_bytes,
                   quarantine_volume_id, quarantine_slot_path, quarantine_payload_path,
                   state, moved_at, restored_at, restored_to_path, last_error
            FROM cleanup_quarantine_items
            WHERE state IN ('restored', 'aborted_source_intact', 'missing_payload')
            ORDER BY moved_at DESC, item_id DESC
            LIMIT ?1
            "#,
        )
        .map_err(|e| AppError::database("Failed preparing terminal quarantine items query.", e))?;

    let term_iter = term_stmt
        .query_map(params![lim], decode_quarantine_row)
        .map_err(|e| AppError::database("Failed executing terminal quarantine items query.", e))?;
    for item in term_iter {
        out.push(item.map_err(|e| AppError::database("Failed decoding quarantine item row.", e))?);
    }

    Ok(out)
}

pub fn list_reconcilable_quarantine_items(
    conn: &Connection,
) -> AppResult<Vec<QuarantineItemRecord>> {
    let mut stmt = conn
        .prepare(
            r#"
            SELECT item_id, batch_id, source_volume_id, original_path, mount_point_at_move,
                   entry_kind, category, rule_id, reason, logical_bytes, allocated_bytes,
                   quarantine_volume_id, quarantine_slot_path, quarantine_payload_path,
                   state, moved_at, restored_at, restored_to_path, last_error
            FROM cleanup_quarantine_items
            WHERE state IN ('moving', 'restoring', 'needs_recovery', 'aborted_source_intact', 'missing_payload')
            ORDER BY moved_at ASC, item_id ASC
            "#,
        )
        .map_err(|e| AppError::database("Failed preparing reconcilable quarantine query.", e))?;

    let iter = stmt
        .query_map([], decode_quarantine_row)
        .map_err(|e| AppError::database("Failed reading reconcilable quarantine items.", e))?;

    let mut out = Vec::new();
    for item in iter {
        out.push(
            item.map_err(|e| {
                AppError::database("Failed decoding reconcilable quarantine row.", e)
            })?,
        );
    }
    Ok(out)
}

pub fn mark_all_in_progress_batches_interrupted(
    conn: &Connection,
    now_iso: &str,
) -> AppResult<usize> {
    let updated = conn
        .execute(
            r#"
            UPDATE cleanup_batches
            SET status = 'interrupted',
                finished_at = COALESCE(finished_at, ?1),
                free_space_explanation = CASE
                    WHEN free_space_explanation = '' THEN 'Operation was interrupted before completion; GRAVITY reconciled in-flight items on startup.'
                    ELSE free_space_explanation
                END
            WHERE status = 'in_progress'
            "#,
            params![now_iso],
        )
        .map_err(|e| AppError::database("Failed marking interrupted cleanup batches.", e))?;
    Ok(updated)
}

pub fn summarize_active_quarantine(conn: &Connection) -> AppResult<(usize, u64)> {
    let (cnt_raw, bytes_raw): (i64, i64) = conn
        .query_row(
            r#"
            SELECT COUNT(*), COALESCE(SUM(allocated_bytes), 0)
            FROM cleanup_quarantine_items
            WHERE state IN ('quarantined', 'needs_recovery')
            "#,
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|e| AppError::database("Failed summarizing active quarantine totals.", e))?;

    Ok((
        usize::try_from(cnt_raw.max(0)).unwrap_or(0),
        from_sql_u64(bytes_raw),
    ))
}

/// Prunes terminal history rows (`restored`, `aborted_source_intact`, `missing_payload`) beyond
/// `MAX_TERMINAL_QUARANTINE_HISTORY_ROWS`, while NEVER pruning active `quarantined`, `moving`, or `restoring` items.
pub fn prune_terminal_quarantine_history(conn: &Connection) -> AppResult<()> {
    let cap = i64::try_from(MAX_TERMINAL_QUARANTINE_HISTORY_ROWS).unwrap_or(500);
    conn.execute(
        r#"
        DELETE FROM cleanup_quarantine_items
        WHERE state IN ('restored', 'aborted_source_intact', 'missing_payload')
          AND item_id NOT IN (
              SELECT item_id
              FROM cleanup_quarantine_items
              WHERE state IN ('restored', 'aborted_source_intact', 'missing_payload')
              ORDER BY moved_at DESC, item_id DESC
              LIMIT ?1
          )
        "#,
        params![cap],
    )
    .map_err(|e| AppError::database("Failed pruning terminal quarantine history.", e))?;
    Ok(())
}
