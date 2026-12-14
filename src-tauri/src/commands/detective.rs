use std::sync::Arc;

use tauri::State;

use crate::db::{snapshots_repo, trees_repo};
use crate::detective::{
    compare_snapshot_trees, inspect_snapshot_diff_folder as run_inspect_diff_folder,
};
use crate::domain::detective::{
    DetectiveFolderInspectorRequest, DetectiveFolderInspectorResponse, SaveSnapshotRequest,
    SnapshotCaptureMode, SnapshotComparisonOverview, SnapshotListResponse, SnapshotSaveOutcome,
    SnapshotSummary,
};
use crate::domain::error::{AppError, AppResult};
use crate::scanner::ScanTreeIndex;
use crate::state::AppState;

fn load_snapshot_and_tree(
    app: &AppState,
    volume_id: &str,
    snapshot_id: &str,
) -> AppResult<(SnapshotSummary, Arc<ScanTreeIndex>)> {
    let summary = app
        .db
        .with_conn(|conn| snapshots_repo::get_snapshot_summary(conn, volume_id, snapshot_id))?;

    if let Some(cached) = app
        .scanner
        .tree_cache()
        .get_matching(volume_id, &summary.scan_id)
    {
        return Ok((summary, cached));
    }

    let maybe_blob = app
        .db
        .with_conn(|conn| trees_repo::get_scan_tree_blob(conn, volume_id, &summary.scan_id))?;

    let Some(blob) = maybe_blob else {
        return Err(AppError::TreeUnavailableForScan(summary.scan_id));
    };

    // Decode (and decompress if zlib_v1) outside the SQLite mutex
    let decoded = Arc::new(ScanTreeIndex::decode_binary(&blob)?);
    app.scanner
        .tree_cache()
        .put_if_absent_for_volume(Arc::clone(&decoded));
    Ok((summary, decoded))
}

#[tauri::command]
pub async fn list_volume_snapshots(
    state: State<'_, AppState>,
    volume_id: String,
) -> AppResult<SnapshotListResponse> {
    let trimmed = volume_id.trim().to_string();
    if trimmed.is_empty() {
        return Err(AppError::Validation(
            "volumeId is required to list snapshots.".into(),
        ));
    }

    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let db_bytes = app.db.file_size_bytes();
        app.db.with_conn(|conn| {
            snapshots_repo::list_volume_snapshots_response(conn, &trimmed, db_bytes)
        })
    })
    .await
    .map_err(|join_err| AppError::Internal(format!("Snapshot list worker failure: {join_err}")))?
}

#[tauri::command]
pub async fn save_scan_snapshot(
    state: State<'_, AppState>,
    request: SaveSnapshotRequest,
) -> AppResult<SnapshotListResponse> {
    let volume_id = request.volume_id.trim().to_string();
    let scan_id = request.scan_id.trim().to_string();
    if volume_id.is_empty() || scan_id.is_empty() {
        return Err(AppError::Validation(
            "Both volumeId and scanId are required to save a snapshot.".into(),
        ));
    }

    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        app.db.with_conn(|conn| {
            let tx = conn
                .transaction()
                .map_err(|e| AppError::database("Failed starting save snapshot transaction.", e))?;

            let has_existing_baseline = snapshots_repo::has_baseline_snapshot(&tx, &volume_id)?;
            let promote_baseline = request.set_as_baseline || !has_existing_baseline;
            let mode = if promote_baseline {
                SnapshotCaptureMode::ManualBaseline
            } else {
                SnapshotCaptureMode::ManualSnapshot
            };

            let save_outcome = snapshots_repo::try_save_snapshot_from_scan(
                &tx,
                &volume_id,
                &scan_id,
                request.label.as_deref(),
                promote_baseline,
                mode,
            )?;

            tx.commit().map_err(|e| {
                AppError::database("Failed committing save snapshot transaction.", e)
            })?;

            match save_outcome {
                SnapshotSaveOutcome::Saved(saved) => {
                    app.logger.info(
                        "detective.save_snapshot",
                        &format!(
                            "Saved snapshot {} for volume {} (scan={}, baseline={}).",
                            saved.snapshot_id, volume_id, scan_id, saved.is_baseline
                        ),
                    );
                }
                SnapshotSaveOutcome::SkippedBudgetExceeded { ref message, .. } => {
                    app.logger.info(
                        "detective.snapshot_skipped",
                        &format!(
                            "Skipped snapshot for volume {} (scan={}): {}",
                            volume_id, scan_id, message
                        ),
                    );
                }
            }
            Ok(())
        })?;

        let db_bytes = app.db.file_size_bytes();
        app.db.with_conn(|conn| {
            snapshots_repo::list_volume_snapshots_response(conn, &volume_id, db_bytes)
        })
    })
    .await
    .map_err(|join_err| AppError::Internal(format!("Save snapshot worker failure: {join_err}")))?
}

#[tauri::command]
pub async fn set_baseline_snapshot(
    state: State<'_, AppState>,
    volume_id: String,
    snapshot_id: String,
) -> AppResult<SnapshotListResponse> {
    let vol = volume_id.trim().to_string();
    let snap = snapshot_id.trim().to_string();
    if vol.is_empty() || snap.is_empty() {
        return Err(AppError::Validation(
            "Both volumeId and snapshotId are required to set a baseline.".into(),
        ));
    }

    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        app.db.with_conn(|conn| {
            let tx = conn.transaction().map_err(|e| {
                AppError::database("Failed starting baseline update transaction.", e)
            })?;
            snapshots_repo::set_snapshot_as_baseline(&tx, &vol, &snap)?;
            tx.commit().map_err(|e| {
                AppError::database("Failed committing baseline update transaction.", e)
            })?;
            Ok(())
        })?;

        let db_bytes = app.db.file_size_bytes();
        app.db
            .with_conn(|conn| snapshots_repo::list_volume_snapshots_response(conn, &vol, db_bytes))
    })
    .await
    .map_err(|join_err| AppError::Internal(format!("Set baseline worker failure: {join_err}")))?
}

#[tauri::command]
pub async fn delete_scan_snapshot(
    state: State<'_, AppState>,
    volume_id: String,
    snapshot_id: String,
) -> AppResult<SnapshotListResponse> {
    let vol = volume_id.trim().to_string();
    let snap = snapshot_id.trim().to_string();
    if vol.is_empty() || snap.is_empty() {
        return Err(AppError::Validation(
            "Both volumeId and snapshotId are required to delete a snapshot.".into(),
        ));
    }

    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let deleted_scan_id = app.db.with_conn(|conn| {
            let tx = conn.transaction().map_err(|e| {
                AppError::database("Failed starting delete snapshot transaction.", e)
            })?;
            let scan_id = snapshots_repo::delete_snapshot(&tx, &vol, &snap)?;
            tx.commit().map_err(|e| {
                AppError::database("Failed committing delete snapshot transaction.", e)
            })?;
            Ok(scan_id)
        })?;

        // If the deleted snapshot's blob was also garbage-collected (not the latest tree),
        // evict it from the in-memory tree cache.
        let still_exists = app
            .db
            .with_conn(|conn| trees_repo::get_scan_tree_blob(conn, &vol, &deleted_scan_id))
            .ok()
            .flatten()
            .is_some();
        if !still_exists {
            app.scanner.tree_cache().evict(&vol, &deleted_scan_id);
        }

        let db_bytes = app.db.file_size_bytes();
        app.db
            .with_conn(|conn| snapshots_repo::list_volume_snapshots_response(conn, &vol, db_bytes))
    })
    .await
    .map_err(|join_err| AppError::Internal(format!("Delete snapshot worker failure: {join_err}")))?
}

#[tauri::command]
pub async fn compare_volume_snapshots(
    state: State<'_, AppState>,
    volume_id: String,
    from_snapshot_id: String,
    to_snapshot_id: String,
) -> AppResult<SnapshotComparisonOverview> {
    let vol = volume_id.trim().to_string();
    let from_id = from_snapshot_id.trim().to_string();
    let to_id = to_snapshot_id.trim().to_string();
    if vol.is_empty() || from_id.is_empty() || to_id.is_empty() {
        return Err(AppError::Validation(
            "volumeId, fromSnapshotId, and toSnapshotId are required.".into(),
        ));
    }

    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let (from_snap, from_tree) = load_snapshot_and_tree(&app, &vol, &from_id)?;
        let (to_snap, to_tree) = load_snapshot_and_tree(&app, &vol, &to_id)?;
        compare_snapshot_trees(from_snap, &from_tree, to_snap, &to_tree)
    })
    .await
    .map_err(|join_err| {
        AppError::Internal(format!("Snapshot comparison worker failure: {join_err}"))
    })?
}

#[tauri::command]
pub async fn inspect_snapshot_diff_folder(
    state: State<'_, AppState>,
    request: DetectiveFolderInspectorRequest,
) -> AppResult<DetectiveFolderInspectorResponse> {
    let vol = request.volume_id.trim().to_string();
    let from_id = request.from_snapshot_id.trim().to_string();
    let to_id = request.to_snapshot_id.trim().to_string();
    if vol.is_empty() || from_id.is_empty() || to_id.is_empty() {
        return Err(AppError::Validation(
            "volumeId, fromSnapshotId, and toSnapshotId are required.".into(),
        ));
    }

    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let (from_snap, from_tree) = load_snapshot_and_tree(&app, &vol, &from_id)?;
        let (to_snap, to_tree) = load_snapshot_and_tree(&app, &vol, &to_id)?;
        let mut normalized_req = request;
        normalized_req.volume_id = vol;
        normalized_req.from_snapshot_id = from_id;
        normalized_req.to_snapshot_id = to_id;
        run_inspect_diff_folder(&from_snap, &from_tree, &to_snap, &to_tree, &normalized_req)
    })
    .await
    .map_err(|join_err| {
        AppError::Internal(format!("Folder diff inspector worker failure: {join_err}"))
    })?
}
