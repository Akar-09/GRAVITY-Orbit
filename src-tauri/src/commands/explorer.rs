use std::path::Path;
use std::sync::Arc;

use tauri::State;

use crate::db::trees_repo;
use crate::domain::error::{AppError, AppResult};
use crate::domain::explorer::{
    ExplorerListingRequest, ExplorerListingResponse, LargestFilesRequest, LargestFilesResponse,
    ShowInExplorerRequest,
};
use crate::scanner::ScanTreeIndex;
use crate::state::AppState;

fn load_or_decode_scan_tree(
    app: &AppState,
    volume_id: &str,
    scan_id: &str,
) -> AppResult<Arc<ScanTreeIndex>> {
    if let Some(cached_tree) = app.scanner.tree_cache().get_matching(volume_id, scan_id) {
        return Ok(cached_tree);
    }

    let maybe_blob = app
        .db
        .with_conn(|conn| trees_repo::get_scan_tree_blob(conn, volume_id, scan_id))?;

    let Some(blob) = maybe_blob else {
        return Err(AppError::TreeUnavailableForScan(scan_id.to_string()));
    };

    let decoded = Arc::new(ScanTreeIndex::decode_binary(&blob)?);
    app.scanner
        .tree_cache()
        .put_if_absent_for_volume(Arc::clone(&decoded));
    Ok(decoded)
}

#[tauri::command]
pub async fn get_explorer_listing(
    state: State<'_, AppState>,
    request: ExplorerListingRequest,
) -> AppResult<ExplorerListingResponse> {
    let volume_id = request.volume_id.trim().to_string();
    let scan_id = request.scan_id.trim().to_string();
    if volume_id.is_empty() || scan_id.is_empty() {
        return Err(AppError::Validation(
            "Both volumeId and scanId are required for Storage Explorer queries.".into(),
        ));
    }

    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let tree = load_or_decode_scan_tree(&app, &volume_id, &scan_id)?;
        let mount_path = Path::new(&tree.mount_point);
        let has_win = tree.tree_has_windows_root_dir();
        app.cleanup
            .with_safety_policy_context(&volume_id, mount_path, has_win, |policy_ctx| {
                tree.query_listing_with_policy(&request, policy_ctx)
            })?
    })
    .await
    .map_err(|join_err| {
        AppError::Internal(format!("Explorer listing worker failure: {join_err}"))
    })?
}

#[tauri::command]
pub async fn get_largest_files(
    state: State<'_, AppState>,
    request: LargestFilesRequest,
) -> AppResult<LargestFilesResponse> {
    let volume_id = request.volume_id.trim().to_string();
    let scan_id = request.scan_id.trim().to_string();
    if volume_id.is_empty() || scan_id.is_empty() {
        return Err(AppError::Validation(
            "Both volumeId and scanId are required to query largest files.".into(),
        ));
    }

    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let tree = load_or_decode_scan_tree(&app, &volume_id, &scan_id)?;
        let mount_path = Path::new(&tree.mount_point);
        let has_win = tree.tree_has_windows_root_dir();
        app.cleanup
            .with_safety_policy_context(&volume_id, mount_path, has_win, |policy_ctx| {
                tree.query_largest_files_with_policy(&request, policy_ctx)
            })?
    })
    .await
    .map_err(|join_err| AppError::Internal(format!("Largest files worker failure: {join_err}")))?
}

#[tauri::command]
pub async fn show_in_explorer(
    state: State<'_, AppState>,
    request: ShowInExplorerRequest,
) -> AppResult<()> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        app.cleanup.reveal_path_in_explorer(
            request.volume_id.as_deref(),
            &request.path,
            request.select_item,
        )
    })
    .await
    .map_err(|join_err| {
        AppError::Internal(format!("Show in Explorer worker failure: {join_err}"))
    })?
}
