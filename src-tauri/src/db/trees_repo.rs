use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension};

use crate::domain::error::{AppError, AppResult};
use crate::scanner::tree_index::{
    EncodedTreeBlob, ScanTreeIndex, TreeBlobEncoding, TREE_BINARY_FORMAT_VERSION,
};

fn to_sql_i64(field: &str, val: usize) -> AppResult<i64> {
    i64::try_from(val).map_err(|_| {
        AppError::Validation(format!(
            "Tree byte counter '{field}' exceeds SQLite signed 64-bit integer range."
        ))
    })
}

/// Inserts a deduplicated nested tree blob keyed by `scan_id` and updates `latest_volume_trees`
/// so `Storage Explorer` immediately resolves the volume's latest scan while any saved snapshots
/// keep their own `scan_id` blobs intact.
pub fn upsert_encoded_latest_scan_tree(
    conn: &Connection,
    volume_id: &str,
    scan_id: &str,
    encoded: &EncodedTreeBlob,
) -> AppResult<()> {
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let uncompressed_i64 = to_sql_i64("uncompressed_bytes", encoded.uncompressed_bytes)?;
    let blob_i64 = to_sql_i64("blob_bytes", encoded.bytes.len())?;

    conn.execute(
        r#"
        INSERT INTO scan_tree_blobs (
            scan_id,
            volume_id,
            format_version,
            encoding,
            uncompressed_bytes,
            blob_bytes,
            created_at,
            tree_blob
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
        ON CONFLICT(scan_id) DO UPDATE SET
            format_version     = excluded.format_version,
            encoding           = excluded.encoding,
            uncompressed_bytes = excluded.uncompressed_bytes,
            blob_bytes         = excluded.blob_bytes,
            tree_blob          = excluded.tree_blob
        "#,
        params![
            scan_id,
            volume_id,
            TREE_BINARY_FORMAT_VERSION,
            encoded.encoding.as_db_str(),
            uncompressed_i64,
            blob_i64,
            now,
            &encoded.bytes,
        ],
    )
    .map_err(|e| AppError::database("Failed persisting nested scan tree blob.", e))?;

    conn.execute(
        r#"
        INSERT INTO latest_volume_trees (volume_id, scan_id, updated_at)
        VALUES (?1, ?2, ?3)
        ON CONFLICT(volume_id) DO UPDATE SET
            scan_id    = excluded.scan_id,
            updated_at = excluded.updated_at
        "#,
        params![volume_id, scan_id, now],
    )
    .map_err(|e| AppError::database("Failed updating latest volume tree pointer.", e))?;

    Ok(())
}

/// Convenience helper for raw or pre-encoded tree bytes (used in tests and legacy callers).
pub fn upsert_scan_tree(
    conn: &Connection,
    volume_id: &str,
    scan_id: &str,
    tree_blob: &[u8],
) -> AppResult<()> {
    let encoding = if tree_blob.starts_with(b"GRVTRZ\x01\x00") {
        TreeBlobEncoding::ZlibV1
    } else {
        TreeBlobEncoding::RawV1
    };
    let encoded = EncodedTreeBlob {
        encoding,
        uncompressed_bytes: tree_blob.len(),
        bytes: tree_blob.to_vec(),
    };
    upsert_encoded_latest_scan_tree(conn, volume_id, scan_id, &encoded)
}

pub fn get_scan_tree_blob(
    conn: &Connection,
    volume_id: &str,
    scan_id: &str,
) -> AppResult<Option<Vec<u8>>> {
    conn.query_row(
        r#"
        SELECT tree_blob
        FROM scan_tree_blobs
        WHERE volume_id = ?1
          AND scan_id = ?2
          AND format_version = ?3
        "#,
        params![volume_id, scan_id, TREE_BINARY_FORMAT_VERSION],
        |row| row.get(0),
    )
    .optional()
    .map_err(|e| AppError::database("Failed reading persisted scan tree.", e))
}

/// If `scan_id` was migrated from Phase 03 as an uncompressed `raw_v1` blob, compresses it
/// in-place to `zlib_v1` when promoted into a long-lived snapshot so disk usage stays small.
pub fn recompress_raw_tree_blob_if_needed(
    conn: &Connection,
    volume_id: &str,
    scan_id: &str,
) -> AppResult<()> {
    let maybe_raw: Option<Vec<u8>> = conn
        .query_row(
            r#"
            SELECT tree_blob
            FROM scan_tree_blobs
            WHERE volume_id = ?1
              AND scan_id = ?2
              AND format_version = ?3
              AND encoding = 'raw_v1'
            "#,
            params![volume_id, scan_id, TREE_BINARY_FORMAT_VERSION],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| AppError::database("Failed checking scan tree encoding.", e))?;

    let Some(raw_bytes) = maybe_raw else {
        return Ok(());
    };

    if let Ok(decoded) = ScanTreeIndex::decode_binary(&raw_bytes) {
        if let Some(compressed) = decoded.encode_compressed_binary() {
            let uncompressed_i64 = to_sql_i64("uncompressed_bytes", compressed.uncompressed_bytes)?;
            let blob_i64 = to_sql_i64("blob_bytes", compressed.bytes.len())?;
            conn.execute(
                r#"
                UPDATE scan_tree_blobs
                SET encoding           = 'zlib_v1',
                    uncompressed_bytes = ?3,
                    blob_bytes         = ?4,
                    tree_blob          = ?5
                WHERE volume_id = ?1
                  AND scan_id = ?2
                "#,
                params![
                    volume_id,
                    scan_id,
                    uncompressed_i64,
                    blob_i64,
                    &compressed.bytes
                ],
            )
            .map_err(|e| AppError::database("Failed recompressing legacy scan tree blob.", e))?;
        }
    }

    Ok(())
}
