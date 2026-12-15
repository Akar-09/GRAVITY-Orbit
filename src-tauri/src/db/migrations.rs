use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection};

use crate::domain::error::{AppError, AppResult};

pub const LATEST_SCHEMA_VERSION: i64 = 10;

struct Migration {
    version: i64,
    name: &'static str,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "0001_initial_foundation",
        sql: r#"
            CREATE TABLE IF NOT EXISTS settings (
                key         TEXT PRIMARY KEY,
                value_json  TEXT NOT NULL,
                updated_at  TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS volumes (
                volume_id            TEXT PRIMARY KEY,
                stable_id_kind       TEXT NOT NULL CHECK (stable_id_kind IN ('volume_guid', 'volume_serial', 'mount_fallback')),
                current_drive_letter TEXT,
                current_mount_point  TEXT NOT NULL,
                label                TEXT,
                file_system          TEXT,
                drive_type           TEXT NOT NULL CHECK (drive_type IN ('fixed', 'removable', 'ramdisk', 'other')),
                is_removable         INTEGER NOT NULL CHECK (is_removable IN (0, 1)),
                first_seen_at        TEXT NOT NULL,
                last_seen_at         TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS volume_observations (
                id                   INTEGER PRIMARY KEY AUTOINCREMENT,
                volume_id            TEXT NOT NULL REFERENCES volumes(volume_id) ON DELETE CASCADE,
                observed_at          TEXT NOT NULL,
                total_bytes          INTEGER NOT NULL CHECK (total_bytes >= 0),
                used_bytes           INTEGER NOT NULL CHECK (used_bytes >= 0),
                free_bytes           INTEGER NOT NULL CHECK (free_bytes >= 0),
                available_free_bytes INTEGER NOT NULL CHECK (available_free_bytes >= 0),
                source               TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_volume_observations_volume_time
                ON volume_observations (volume_id, observed_at DESC);
        "#,
    },
    Migration {
        version: 2,
        name: "0002_scan_summaries",
        sql: r#"
            CREATE TABLE IF NOT EXISTS scan_summaries (
                scan_id                      TEXT PRIMARY KEY,
                volume_id                    TEXT NOT NULL REFERENCES volumes(volume_id) ON DELETE CASCADE,
                mount_point_at_scan          TEXT NOT NULL,
                started_at                   TEXT NOT NULL,
                finished_at                  TEXT NOT NULL,
                duration_ms                  INTEGER NOT NULL CHECK (duration_ms >= 0),
                outcome                      TEXT NOT NULL CHECK (outcome IN ('completed', 'partial', 'cancelled', 'failed')),
                failure_reason               TEXT,
                files_count                  INTEGER NOT NULL CHECK (files_count >= 0),
                folders_count                INTEGER NOT NULL CHECK (folders_count >= 0),
                scanned_logical_bytes        INTEGER NOT NULL CHECK (scanned_logical_bytes >= 0),
                scanned_allocated_bytes      INTEGER NOT NULL CHECK (scanned_allocated_bytes >= 0),
                volume_total_bytes_at_scan   INTEGER CHECK (volume_total_bytes_at_scan IS NULL OR volume_total_bytes_at_scan >= 0),
                volume_used_bytes_at_scan    INTEGER CHECK (volume_used_bytes_at_scan IS NULL OR volume_used_bytes_at_scan >= 0),
                unaccounted_bytes            INTEGER CHECK (unaccounted_bytes IS NULL OR unaccounted_bytes >= 0),
                skipped_access_denied_count  INTEGER NOT NULL CHECK (skipped_access_denied_count >= 0),
                skipped_reparse_count        INTEGER NOT NULL CHECK (skipped_reparse_count >= 0),
                skipped_io_error_count       INTEGER NOT NULL CHECK (skipped_io_error_count >= 0),
                vanished_during_scan_count   INTEGER NOT NULL CHECK (vanished_during_scan_count >= 0),
                top_entries_json             TEXT NOT NULL,
                skipped_samples_json         TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_scan_summaries_volume_finished
                ON scan_summaries (volume_id, finished_at DESC);
        "#,
    },
    Migration {
        version: 3,
        name: "0003_scan_trees",
        sql: r#"
            CREATE TABLE IF NOT EXISTS scan_trees (
                volume_id       TEXT PRIMARY KEY REFERENCES volumes(volume_id) ON DELETE CASCADE,
                scan_id         TEXT NOT NULL REFERENCES scan_summaries(scan_id) ON DELETE CASCADE,
                format_version  INTEGER NOT NULL CHECK (format_version >= 1),
                created_at      TEXT NOT NULL,
                tree_blob       BLOB NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_scan_trees_scan_id
                ON scan_trees (scan_id);
        "#,
    },
    Migration {
        version: 4,
        name: "0004_snapshots_and_detective",
        sql: r#"
            ALTER TABLE scan_summaries
                ADD COLUMN volume_free_bytes_at_scan INTEGER
                CHECK (volume_free_bytes_at_scan IS NULL OR volume_free_bytes_at_scan >= 0);

            ALTER TABLE scan_summaries
                ADD COLUMN caller_available_free_bytes_at_scan INTEGER
                CHECK (caller_available_free_bytes_at_scan IS NULL OR caller_available_free_bytes_at_scan >= 0);

            UPDATE scan_summaries
            SET volume_free_bytes_at_scan = volume_total_bytes_at_scan - volume_used_bytes_at_scan,
                caller_available_free_bytes_at_scan = volume_total_bytes_at_scan - volume_used_bytes_at_scan
            WHERE volume_total_bytes_at_scan IS NOT NULL
              AND volume_used_bytes_at_scan IS NOT NULL
              AND volume_total_bytes_at_scan >= volume_used_bytes_at_scan;

            INSERT INTO volume_observations (
                volume_id,
                observed_at,
                total_bytes,
                used_bytes,
                free_bytes,
                available_free_bytes,
                source
            )
            SELECT
                ss.volume_id,
                ss.finished_at,
                ss.volume_total_bytes_at_scan,
                ss.volume_used_bytes_at_scan,
                ss.volume_free_bytes_at_scan,
                COALESCE(ss.caller_available_free_bytes_at_scan, ss.volume_free_bytes_at_scan),
                'scan_backfill'
            FROM scan_summaries ss
            WHERE ss.outcome IN ('completed', 'partial')
              AND ss.volume_total_bytes_at_scan IS NOT NULL
              AND ss.volume_used_bytes_at_scan IS NOT NULL
              AND ss.volume_free_bytes_at_scan IS NOT NULL
              AND NOT EXISTS (
                  SELECT 1
                  FROM volume_observations vo
                  WHERE vo.volume_id = ss.volume_id
                    AND vo.observed_at = ss.finished_at
              );

            CREATE TABLE IF NOT EXISTS scan_tree_blobs (
                scan_id             TEXT PRIMARY KEY REFERENCES scan_summaries(scan_id) ON DELETE CASCADE,
                volume_id           TEXT NOT NULL REFERENCES volumes(volume_id) ON DELETE CASCADE,
                format_version      INTEGER NOT NULL CHECK (format_version >= 1),
                encoding            TEXT NOT NULL CHECK (encoding IN ('raw_v1', 'zlib_v1')),
                uncompressed_bytes  INTEGER NOT NULL CHECK (uncompressed_bytes >= 0),
                blob_bytes          INTEGER NOT NULL CHECK (blob_bytes >= 0),
                created_at          TEXT NOT NULL,
                tree_blob           BLOB NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_scan_tree_blobs_volume
                ON scan_tree_blobs (volume_id, created_at DESC);

            INSERT OR IGNORE INTO scan_tree_blobs (
                scan_id,
                volume_id,
                format_version,
                encoding,
                uncompressed_bytes,
                blob_bytes,
                created_at,
                tree_blob
            )
            SELECT
                scan_id,
                volume_id,
                format_version,
                'raw_v1',
                LENGTH(tree_blob),
                LENGTH(tree_blob),
                created_at,
                tree_blob
            FROM scan_trees;

            CREATE TABLE IF NOT EXISTS latest_volume_trees (
                volume_id   TEXT PRIMARY KEY REFERENCES volumes(volume_id) ON DELETE CASCADE,
                scan_id     TEXT NOT NULL REFERENCES scan_tree_blobs(scan_id) ON DELETE CASCADE,
                updated_at  TEXT NOT NULL
            );

            INSERT OR IGNORE INTO latest_volume_trees (volume_id, scan_id, updated_at)
            SELECT volume_id, scan_id, created_at
            FROM scan_trees;

            DROP TABLE scan_trees;

            CREATE TABLE IF NOT EXISTS scan_snapshots (
                snapshot_id   TEXT PRIMARY KEY,
                volume_id     TEXT NOT NULL REFERENCES volumes(volume_id) ON DELETE CASCADE,
                scan_id       TEXT NOT NULL REFERENCES scan_tree_blobs(scan_id) ON DELETE RESTRICT,
                captured_at   TEXT NOT NULL,
                saved_at      TEXT NOT NULL,
                label         TEXT,
                is_baseline   INTEGER NOT NULL DEFAULT 0 CHECK (is_baseline IN (0, 1)),
                capture_mode  TEXT NOT NULL CHECK (capture_mode IN ('manual_baseline', 'manual_snapshot', 'auto_after_baseline')),
                UNIQUE (volume_id, scan_id)
            );

            CREATE INDEX IF NOT EXISTS idx_scan_snapshots_volume_captured
                ON scan_snapshots (volume_id, captured_at DESC);

            CREATE UNIQUE INDEX IF NOT EXISTS idx_scan_snapshots_one_baseline_per_volume
                ON scan_snapshots (volume_id)
                WHERE is_baseline = 1;
        "#,
    },
    Migration {
        version: 5,
        name: "0005_snapshot_budget_notices",
        sql: r#"
            ALTER TABLE scan_summaries
                ADD COLUMN snapshot_skipped_reason TEXT;
        "#,
    },
    Migration {
        version: 6,
        name: "0006_monitoring_and_alerts",
        sql: r#"
            CREATE TABLE IF NOT EXISTS monitored_volumes (
                volume_id               TEXT PRIMARY KEY REFERENCES volumes(volume_id) ON DELETE CASCADE,
                enabled                 INTEGER NOT NULL CHECK (enabled IN (0, 1)),
                added_at                TEXT NOT NULL,
                updated_at              TEXT NOT NULL,
                last_checked_at         TEXT,
                last_status             TEXT NOT NULL DEFAULT 'idle'
                                        CHECK (last_status IN ('idle', 'ready', 'disconnected', 'unavailable')),
                last_total_bytes        INTEGER CHECK (last_total_bytes IS NULL OR last_total_bytes >= 0),
                last_free_bytes         INTEGER CHECK (last_free_bytes IS NULL OR last_free_bytes >= 0),
                last_error              TEXT,
                epoch_anchor_at         TEXT,
                alert_anchor_at         TEXT,
                last_alert_at           TEXT,
                cooldown_until          TEXT
            );

            CREATE TABLE IF NOT EXISTS storage_alerts (
                alert_id                TEXT PRIMARY KEY,
                volume_id               TEXT NOT NULL REFERENCES volumes(volume_id) ON DELETE CASCADE,
                drive_display_name      TEXT NOT NULL,
                mount_point_at_alert    TEXT NOT NULL,
                detected_at             TEXT NOT NULL,
                window_started_at       TEXT NOT NULL,
                window_duration_secs    INTEGER NOT NULL CHECK (window_duration_secs >= 0),
                previous_free_bytes     INTEGER NOT NULL CHECK (previous_free_bytes >= 0),
                current_free_bytes      INTEGER NOT NULL CHECK (current_free_bytes >= 0),
                dropped_bytes           INTEGER NOT NULL CHECK (dropped_bytes > 0),
                total_bytes_at_alert    INTEGER NOT NULL CHECK (total_bytes_at_alert >= 0),
                threshold_bytes         INTEGER NOT NULL CHECK (threshold_bytes > 0),
                acknowledged            INTEGER NOT NULL DEFAULT 0 CHECK (acknowledged IN (0, 1))
            );

            CREATE INDEX IF NOT EXISTS idx_storage_alerts_detected
                ON storage_alerts (detected_at DESC, alert_id DESC);

            CREATE INDEX IF NOT EXISTS idx_storage_alerts_volume_detected
                ON storage_alerts (volume_id, detected_at DESC);
        "#,
    },
    Migration {
        version: 7,
        name: "0007_safe_cleanup_quarantine",
        sql: r#"
            CREATE TABLE IF NOT EXISTS cleanup_scope_roots (
                scope_id           TEXT PRIMARY KEY,
                volume_id          TEXT NOT NULL,
                root_path          TEXT NOT NULL UNIQUE COLLATE NOCASE,
                label              TEXT NOT NULL,
                enabled            INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
                added_at           TEXT NOT NULL,
                last_previewed_at  TEXT
            );

            CREATE INDEX IF NOT EXISTS idx_cleanup_scope_roots_volume
                ON cleanup_scope_roots (volume_id, added_at ASC);

            CREATE TABLE IF NOT EXISTS cleanup_batches (
                batch_id                      TEXT PRIMARY KEY,
                source_volume_id              TEXT NOT NULL,
                quarantine_volume_id          TEXT NOT NULL,
                quarantine_root_path          TEXT NOT NULL,
                same_volume_move              INTEGER NOT NULL CHECK (same_volume_move IN (0, 1)),
                started_at                    TEXT NOT NULL,
                finished_at                   TEXT,
                status                        TEXT NOT NULL CHECK (status IN ('in_progress', 'completed', 'partial', 'interrupted')),
                requested_items_count         INTEGER NOT NULL CHECK (requested_items_count >= 0),
                moved_items_count             INTEGER NOT NULL CHECK (moved_items_count >= 0),
                skipped_items_count           INTEGER NOT NULL CHECK (skipped_items_count >= 0),
                moved_logical_bytes           INTEGER NOT NULL CHECK (moved_logical_bytes >= 0),
                moved_allocated_bytes         INTEGER NOT NULL CHECK (moved_allocated_bytes >= 0),
                source_free_bytes_before      INTEGER CHECK (source_free_bytes_before IS NULL OR source_free_bytes_before >= 0),
                source_free_bytes_after       INTEGER CHECK (source_free_bytes_after IS NULL OR source_free_bytes_after >= 0),
                quarantine_free_bytes_before  INTEGER CHECK (quarantine_free_bytes_before IS NULL OR quarantine_free_bytes_before >= 0),
                quarantine_free_bytes_after   INTEGER CHECK (quarantine_free_bytes_after IS NULL OR quarantine_free_bytes_after >= 0),
                free_space_explanation        TEXT NOT NULL DEFAULT ''
            );

            CREATE INDEX IF NOT EXISTS idx_cleanup_batches_started
                ON cleanup_batches (started_at DESC, batch_id DESC);

            CREATE TABLE IF NOT EXISTS cleanup_quarantine_items (
                item_id                  TEXT PRIMARY KEY,
                batch_id                 TEXT NOT NULL REFERENCES cleanup_batches(batch_id) ON DELETE CASCADE,
                source_volume_id         TEXT NOT NULL,
                original_path            TEXT NOT NULL,
                mount_point_at_move      TEXT NOT NULL,
                entry_kind               TEXT NOT NULL CHECK (entry_kind IN ('file', 'directory')),
                category                 TEXT NOT NULL CHECK (category IN ('temporary_file', 'stale_build_artifact')),
                rule_id                  TEXT NOT NULL,
                reason                   TEXT NOT NULL,
                logical_bytes            INTEGER NOT NULL CHECK (logical_bytes >= 0),
                allocated_bytes          INTEGER NOT NULL CHECK (allocated_bytes >= 0),
                quarantine_volume_id     TEXT NOT NULL,
                quarantine_slot_path     TEXT NOT NULL,
                quarantine_payload_path  TEXT NOT NULL,
                state                    TEXT NOT NULL CHECK (state IN ('moving', 'quarantined', 'restoring', 'restored', 'aborted_source_intact', 'missing_payload')),
                moved_at                 TEXT NOT NULL,
                restored_at              TEXT,
                restored_to_path         TEXT,
                last_error               TEXT
            );

            CREATE INDEX IF NOT EXISTS idx_cleanup_quarantine_items_state_moved
                ON cleanup_quarantine_items (state, moved_at DESC, item_id DESC);

            CREATE INDEX IF NOT EXISTS idx_cleanup_quarantine_items_source_vol
                ON cleanup_quarantine_items (source_volume_id, moved_at DESC);
        "#,
    },
    Migration {
        version: 8,
        name: "0008_quarantine_recovery_safety",
        sql: r#"
            CREATE TABLE cleanup_quarantine_items_v8 (
                item_id                  TEXT PRIMARY KEY,
                batch_id                 TEXT NOT NULL REFERENCES cleanup_batches(batch_id) ON DELETE CASCADE,
                source_volume_id         TEXT NOT NULL,
                original_path            TEXT NOT NULL,
                mount_point_at_move      TEXT NOT NULL,
                entry_kind               TEXT NOT NULL CHECK (entry_kind IN ('file', 'directory')),
                category                 TEXT NOT NULL CHECK (category IN ('temporary_file', 'stale_build_artifact')),
                rule_id                  TEXT NOT NULL,
                reason                   TEXT NOT NULL,
                logical_bytes            INTEGER NOT NULL CHECK (logical_bytes >= 0),
                allocated_bytes          INTEGER NOT NULL CHECK (allocated_bytes >= 0),
                quarantine_volume_id     TEXT NOT NULL,
                quarantine_slot_path     TEXT NOT NULL,
                quarantine_payload_path  TEXT NOT NULL,
                state                    TEXT NOT NULL CHECK (state IN ('moving', 'quarantined', 'needs_recovery', 'restoring', 'restored', 'aborted_source_intact', 'missing_payload')),
                moved_at                 TEXT NOT NULL,
                restored_at              TEXT,
                restored_to_path         TEXT,
                last_error               TEXT
            );

            INSERT INTO cleanup_quarantine_items_v8 (
                item_id, batch_id, source_volume_id, original_path, mount_point_at_move,
                entry_kind, category, rule_id, reason, logical_bytes, allocated_bytes,
                quarantine_volume_id, quarantine_slot_path, quarantine_payload_path,
                state, moved_at, restored_at, restored_to_path, last_error
            )
            SELECT
                item_id, batch_id, source_volume_id, original_path, mount_point_at_move,
                entry_kind, category, rule_id, reason, logical_bytes, allocated_bytes,
                quarantine_volume_id, quarantine_slot_path, quarantine_payload_path,
                state, moved_at, restored_at, restored_to_path, last_error
            FROM cleanup_quarantine_items;

            DROP TABLE cleanup_quarantine_items;
            ALTER TABLE cleanup_quarantine_items_v8 RENAME TO cleanup_quarantine_items;

            CREATE INDEX IF NOT EXISTS idx_cleanup_quarantine_items_state_moved
                ON cleanup_quarantine_items (state, moved_at DESC, item_id DESC);

            CREATE INDEX IF NOT EXISTS idx_cleanup_quarantine_items_source_vol
                ON cleanup_quarantine_items (source_volume_id, moved_at DESC);
        "#,
    },
    Migration {
        version: 9,
        name: "0009_optional_ai_audit_log",
        sql: r#"
            CREATE TABLE IF NOT EXISTS ai_request_audit_log (
                request_id       TEXT PRIMARY KEY,
                created_at       TEXT NOT NULL,
                provider_mode    TEXT NOT NULL CHECK (provider_mode IN ('local_loopback', 'external_https')),
                provider_format  TEXT NOT NULL CHECK (provider_format IN ('openai_compatible', 'google_gemini', 'ollama_chat')),
                endpoint_origin  TEXT NOT NULL,
                model_name       TEXT NOT NULL,
                question_intent  TEXT NOT NULL,
                payload_bytes    INTEGER NOT NULL CHECK (payload_bytes >= 0),
                outcome          TEXT NOT NULL CHECK (outcome IN ('succeeded', 'failed')),
                http_status      INTEGER,
                error_code       TEXT
            );

            CREATE INDEX IF NOT EXISTS idx_ai_request_audit_log_created
                ON ai_request_audit_log (created_at DESC, request_id DESC);
        "#,
    },
    Migration {
        version: 10,
        name: "0010_cross_platform_scope_keys",
        sql: r#"
            CREATE TABLE cleanup_scope_roots_v10 (
                scope_id           TEXT PRIMARY KEY,
                volume_id          TEXT NOT NULL,
                root_path          TEXT NOT NULL,
                normalized_key     TEXT NOT NULL UNIQUE,
                label              TEXT NOT NULL,
                enabled            INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
                added_at           TEXT NOT NULL,
                last_previewed_at  TEXT
            );

            INSERT INTO cleanup_scope_roots_v10 (
                scope_id, volume_id, root_path, normalized_key, label, enabled, added_at, last_previewed_at
            )
            SELECT
                scope_id,
                volume_id,
                root_path,
                CASE
                    WHEN root_path LIKE '/%' THEN
                        CASE
                            WHEN TRIM(root_path) = '/' THEN '/'
                            ELSE RTRIM(TRIM(root_path), '/')
                        END
                    ELSE LOWER(RTRIM(REPLACE(TRIM(root_path), '/', '\'), '\'))
                END,
                label,
                enabled,
                added_at,
                last_previewed_at
            FROM cleanup_scope_roots;

            DROP TABLE cleanup_scope_roots;
            ALTER TABLE cleanup_scope_roots_v10 RENAME TO cleanup_scope_roots;

            CREATE INDEX IF NOT EXISTS idx_cleanup_scope_roots_volume
                ON cleanup_scope_roots (volume_id, added_at ASC);
        "#,
    },
];

pub fn run_migrations(conn: &mut Connection) -> AppResult<i64> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS schema_migrations (
            version     INTEGER PRIMARY KEY,
            name        TEXT NOT NULL,
            applied_at  TEXT NOT NULL
        );
        "#,
    )
    .map_err(|e| AppError::database("Failed to initialize schema_migrations table.", e))?;

    let current_version = query_schema_version(conn)?;

    for migration in MIGRATIONS {
        if migration.version > current_version {
            let tx = conn
                .transaction()
                .map_err(|e| AppError::database("Failed to begin migration transaction.", e))?;

            tx.execute_batch(migration.sql).map_err(|e| {
                AppError::database(format!("Failed migration {}.", migration.name), e)
            })?;

            let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
            tx.execute(
                "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
                params![migration.version, migration.name, now],
            )
            .map_err(|e| {
                AppError::database(format!("Failed recording migration {}.", migration.name), e)
            })?;

            tx.commit().map_err(|e| {
                AppError::database(
                    format!("Failed committing migration {}.", migration.name),
                    e,
                )
            })?;
        }
    }

    query_schema_version(conn)
}

pub fn query_schema_version(conn: &Connection) -> AppResult<i64> {
    conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )
    .map_err(|e| AppError::database("Failed to query current schema version.", e))
}
