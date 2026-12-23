#![forbid(unsafe_code)]

use tauri::State;

use crate::domain::cleanup::{
    BatchSafetyInspectionResponse, CleanupBatchReport, CleanupConfirmationOperation,
    CleanupConfirmationSummary, CleanupOverviewSnapshot, CleanupPreviewSummary,
    ManualDeleteInspectionSummary, ManualRemovalMode, PermanentDeleteReport, RestoreItemResponse,
    RestoreResolutionStrategy,
};
use crate::domain::error::{AppError, AppResult};
use crate::domain::runway::RunwayForecast;
use crate::state::AppState;

fn normalize_opt_str(input: Option<String>) -> Option<String> {
    input
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[tauri::command]
pub async fn get_cleanup_overview(
    state: State<'_, AppState>,
    volume_id: Option<String>,
) -> AppResult<CleanupOverviewSnapshot> {
    let app = state.inner().clone();
    let vid = normalize_opt_str(volume_id);
    tokio::task::spawn_blocking(move || app.cleanup.get_overview(vid.as_deref()))
        .await
        .map_err(|e| AppError::Internal(format!("Cleanup overview worker failure: {e}")))?
}

#[tauri::command]
pub async fn get_volume_runway(
    state: State<'_, AppState>,
    volume_id: String,
) -> AppResult<RunwayForecast> {
    let trimmed = volume_id.trim().to_string();
    if trimmed.is_empty() {
        return Err(AppError::Validation(
            "volumeId is required to compute storage runway.".into(),
        ));
    }
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.cleanup.get_runway_for_volume(&trimmed))
        .await
        .map_err(|e| AppError::Internal(format!("Runway forecast worker failure: {e}")))?
}

#[tauri::command]
pub async fn pick_cleanup_folder(
    state: State<'_, AppState>,
    title: Option<String>,
) -> AppResult<Option<String>> {
    let app = state.inner().clone();
    let dlg_title =
        normalize_opt_str(title).unwrap_or_else(|| "Choose Folder for GRAVITY Safe Cleanup".into());
    tokio::task::spawn_blocking(move || Ok(app.cleanup.pick_folder(&dlg_title)))
        .await
        .map_err(|e| AppError::Internal(format!("Folder picker worker failure: {e}")))?
}

#[tauri::command]
pub async fn add_cleanup_scope(
    state: State<'_, AppState>,
    root_path: String,
    selected_volume_id: Option<String>,
) -> AppResult<CleanupOverviewSnapshot> {
    let app = state.inner().clone();
    let sel_vid = normalize_opt_str(selected_volume_id);
    tokio::task::spawn_blocking(move || {
        let added = app.cleanup.add_scope_root(&root_path)?;
        let effective_vid = sel_vid.as_deref().or(Some(added.volume_id.as_str()));
        app.cleanup.get_overview(effective_vid)
    })
    .await
    .map_err(|e| AppError::Internal(format!("Add cleanup scope worker failure: {e}")))?
}

#[tauri::command]
pub async fn set_cleanup_scope_enabled(
    state: State<'_, AppState>,
    scope_id: String,
    enabled: bool,
    selected_volume_id: Option<String>,
) -> AppResult<CleanupOverviewSnapshot> {
    let app = state.inner().clone();
    let sel_vid = normalize_opt_str(selected_volume_id);
    tokio::task::spawn_blocking(move || {
        app.cleanup.set_scope_enabled(scope_id.trim(), enabled)?;
        app.cleanup.get_overview(sel_vid.as_deref())
    })
    .await
    .map_err(|e| AppError::Internal(format!("Toggle cleanup scope worker failure: {e}")))?
}

#[tauri::command]
pub async fn remove_cleanup_scope(
    state: State<'_, AppState>,
    scope_id: String,
    selected_volume_id: Option<String>,
) -> AppResult<CleanupOverviewSnapshot> {
    let app = state.inner().clone();
    let sel_vid = normalize_opt_str(selected_volume_id);
    tokio::task::spawn_blocking(move || {
        app.cleanup.remove_scope_root(scope_id.trim())?;
        app.cleanup.get_overview(sel_vid.as_deref())
    })
    .await
    .map_err(|e| AppError::Internal(format!("Remove cleanup scope worker failure: {e}")))?
}

#[tauri::command]
pub async fn set_cleanup_quarantine_location(
    state: State<'_, AppState>,
    custom_path: Option<String>,
    selected_volume_id: Option<String>,
) -> AppResult<CleanupOverviewSnapshot> {
    let app = state.inner().clone();
    let clean_custom = normalize_opt_str(custom_path);
    let sel_vid = normalize_opt_str(selected_volume_id);
    tokio::task::spawn_blocking(move || {
        app.cleanup
            .set_quarantine_root(clean_custom.as_deref(), sel_vid.as_deref())?;
        app.cleanup.get_overview(sel_vid.as_deref())
    })
    .await
    .map_err(|e| AppError::Internal(format!("Set Quarantine Vault worker failure: {e}")))?
}

#[tauri::command]
pub async fn set_cleanup_stale_build_days(
    state: State<'_, AppState>,
    days: u64,
    selected_volume_id: Option<String>,
) -> AppResult<CleanupOverviewSnapshot> {
    let app = state.inner().clone();
    let sel_vid = normalize_opt_str(selected_volume_id);
    tokio::task::spawn_blocking(move || {
        app.cleanup.set_stale_build_days(days)?;
        app.cleanup.get_overview(sel_vid.as_deref())
    })
    .await
    .map_err(|e| AppError::Internal(format!("Set staleness days worker failure: {e}")))?
}

#[tauri::command]
pub async fn preview_cleanup_candidates(
    state: State<'_, AppState>,
    volume_id: Option<String>,
) -> AppResult<CleanupPreviewSummary> {
    let app = state.inner().clone();
    let vid = normalize_opt_str(volume_id);
    tokio::task::spawn_blocking(move || app.cleanup.preview_candidates(vid.as_deref()))
        .await
        .map_err(|e| AppError::Internal(format!("Cleanup preview worker failure: {e}")))?
}

#[tauri::command]
pub async fn scan_drive_cleanup_candidates(
    state: State<'_, AppState>,
    volume_id: String,
) -> AppResult<CleanupPreviewSummary> {
    let app = state.inner().clone();
    let trimmed = volume_id.trim().to_string();
    tokio::task::spawn_blocking(move || app.cleanup.scan_drive_candidates(&trimmed))
        .await
        .map_err(|e| AppError::Internal(format!("Drive cleanup scan worker failure: {e}")))?
}

#[tauri::command]
pub async fn cancel_cleanup_operation(state: State<'_, AppState>) -> AppResult<bool> {
    Ok(state.cleanup.cancel_active_operation())
}

#[tauri::command]
pub async fn prepare_cleanup_confirmation(
    state: State<'_, AppState>,
    preview_id: String,
    operation: CleanupConfirmationOperation,
    candidate_ids: Vec<String>,
) -> AppResult<CleanupConfirmationSummary> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        app.cleanup
            .prepare_cleanup_confirmation(preview_id.trim(), operation, &candidate_ids)
    })
    .await
    .map_err(|e| AppError::Internal(format!("Prepare cleanup confirmation worker failure: {e}")))?
}

#[tauri::command]
pub async fn revoke_cleanup_confirmations(
    state: State<'_, AppState>,
    confirmation_id: Option<String>,
    preview_id: Option<String>,
    volume_id: Option<String>,
) -> AppResult<usize> {
    let cid = normalize_opt_str(confirmation_id);
    let pid = normalize_opt_str(preview_id);
    let vid = normalize_opt_str(volume_id);
    Ok(state
        .cleanup
        .revoke_cleanup_confirmations(cid.as_deref(), pid.as_deref(), vid.as_deref()))
}

#[tauri::command]
pub async fn execute_cleanup_delete(
    state: State<'_, AppState>,
    confirmation_id: String,
    preview_id: String,
    candidate_ids: Vec<String>,
) -> AppResult<PermanentDeleteReport> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        app.cleanup.execute_permanent_delete(
            confirmation_id.trim(),
            preview_id.trim(),
            &candidate_ids,
        )
    })
    .await
    .map_err(|e| AppError::Internal(format!("Cleanup permanent delete worker failure: {e}")))?
}

#[tauri::command]
pub async fn execute_cleanup_move(
    state: State<'_, AppState>,
    confirmation_id: String,
    preview_id: String,
    candidate_ids: Vec<String>,
) -> AppResult<CleanupBatchReport> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        app.cleanup
            .execute_move(confirmation_id.trim(), preview_id.trim(), &candidate_ids)
    })
    .await
    .map_err(|e| AppError::Internal(format!("Cleanup move worker failure: {e}")))?
}

#[tauri::command]
pub async fn restore_quarantine_item(
    state: State<'_, AppState>,
    item_id: String,
    resolution: RestoreResolutionStrategy,
) -> AppResult<RestoreItemResponse> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.cleanup.restore_item(item_id.trim(), resolution))
        .await
        .map_err(|e| AppError::Internal(format!("Quarantine restore worker failure: {e}")))?
}

#[tauri::command]
pub async fn inspect_files_safety(
    state: State<'_, AppState>,
    volume_id: String,
    paths: Vec<String>,
) -> AppResult<BatchSafetyInspectionResponse> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.cleanup.inspect_files_safety(volume_id.trim(), &paths))
        .await
        .map_err(|e| AppError::Internal(format!("File safety inspection worker failure: {e}")))?
}

#[tauri::command]
pub async fn inspect_manual_delete_targets(
    state: State<'_, AppState>,
    volume_id: String,
    paths: Vec<String>,
    removal_mode: Option<ManualRemovalMode>,
) -> AppResult<ManualDeleteInspectionSummary> {
    let app = state.inner().clone();
    let mode = removal_mode.unwrap_or(ManualRemovalMode::RecycleBin);
    tokio::task::spawn_blocking(move || {
        app.cleanup
            .inspect_manual_removal_targets(volume_id.trim(), &paths, mode)
    })
    .await
    .map_err(|e| AppError::Internal(format!("Manual removal inspection worker failure: {e}")))?
}

#[tauri::command]
pub async fn execute_manual_delete(
    state: State<'_, AppState>,
    session_id: String,
) -> AppResult<PermanentDeleteReport> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.cleanup.execute_manual_delete(session_id.trim()))
        .await
        .map_err(|e| AppError::Internal(format!("Manual permanent delete worker failure: {e}")))?
}

#[tauri::command]
pub async fn revoke_manual_delete_sessions(
    state: State<'_, AppState>,
    session_id: Option<String>,
    volume_id: Option<String>,
) -> AppResult<usize> {
    let sid = normalize_opt_str(session_id);
    let vid = normalize_opt_str(volume_id);
    Ok(state
        .cleanup
        .revoke_manual_sessions(sid.as_deref(), vid.as_deref()))
}

#[tauri::command]
pub async fn revoke_cleanup_preview_session(
    state: State<'_, AppState>,
    preview_id: Option<String>,
    volume_id: Option<String>,
) -> AppResult<bool> {
    let pid = normalize_opt_str(preview_id);
    let vid = normalize_opt_str(volume_id);
    Ok(state
        .cleanup
        .revoke_preview_session(pid.as_deref(), vid.as_deref()))
}

#[tauri::command]
pub async fn add_verified_personal_root(
    state: State<'_, AppState>,
    root_path: String,
    selected_volume_id: Option<String>,
) -> AppResult<CleanupOverviewSnapshot> {
    let app = state.inner().clone();
    let sel_vid = normalize_opt_str(selected_volume_id);
    tokio::task::spawn_blocking(move || {
        let added = app.cleanup.add_verified_personal_root(&root_path)?;
        let effective_vid = sel_vid.as_deref().or(Some(added.volume_id.as_str()));
        app.cleanup.get_overview(effective_vid)
    })
    .await
    .map_err(|e| AppError::Internal(format!("Add verified personal root worker failure: {e}")))?
}

#[tauri::command]
pub async fn remove_verified_personal_root(
    state: State<'_, AppState>,
    root_id: String,
    selected_volume_id: Option<String>,
) -> AppResult<CleanupOverviewSnapshot> {
    let app = state.inner().clone();
    let sel_vid = normalize_opt_str(selected_volume_id);
    tokio::task::spawn_blocking(move || {
        app.cleanup.remove_verified_personal_root(root_id.trim())?;
        app.cleanup.get_overview(sel_vid.as_deref())
    })
    .await
    .map_err(|e| AppError::Internal(format!("Remove verified personal root worker failure: {e}")))?
}
