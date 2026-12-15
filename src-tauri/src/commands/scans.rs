use std::sync::Arc;

use tauri::{AppHandle, Emitter, State};

use crate::db::scans_repo;
use crate::domain::error::{AppError, AppResult};
use crate::domain::scan::{ScanProgressEvent, ScanSummary};
use crate::state::AppState;

pub const SCAN_PROGRESS_EVENT_NAME: &str = "scan://progress";

#[tauri::command]
pub async fn start_volume_scan(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    volume_id: String,
) -> AppResult<ScanProgressEvent> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        if app.cleanup.active_readonly_scan_label().is_some() {
            return Err(AppError::CleanupBusy(
                "Wait for the active temporary-file check to finish or cancel it before scanning the drive."
                    .into(),
            ));
        }
        let _ = app
            .cleanup
            .revoke_manual_sessions(None, Some(volume_id.trim()));
        let _ = app
            .cleanup
            .revoke_cleanup_confirmations(None, None, Some(volume_id.trim()));
        let _ = app
            .cleanup
            .revoke_preview_session(None, Some(volume_id.trim()));
        let handle_for_emit = app_handle.clone();
        app.scanner.start_scan(
            &volume_id,
            Arc::clone(&app.drives),
            Arc::clone(&app.db),
            Arc::clone(&app.logger),
            move |progress| {
                let _ = handle_for_emit.emit(SCAN_PROGRESS_EVENT_NAME, progress);
            },
        )
    })
    .await
    .map_err(|join_err| AppError::Internal(format!("Scan start worker failure: {join_err}")))?
}

#[tauri::command]
pub async fn cancel_volume_scan(
    app_handle: AppHandle,
    state: State<'_, AppState>,
    scan_id: String,
) -> AppResult<ScanProgressEvent> {
    let snapshot = state.scanner.cancel_scan(scan_id.trim())?;
    let _ = app_handle.emit(SCAN_PROGRESS_EVENT_NAME, &snapshot);
    Ok(snapshot)
}

#[tauri::command]
pub async fn get_active_scan(state: State<'_, AppState>) -> AppResult<Option<ScanProgressEvent>> {
    Ok(state.scanner.active_snapshot())
}

#[tauri::command]
pub async fn get_latest_scan_summary(
    state: State<'_, AppState>,
    volume_id: String,
) -> AppResult<Option<ScanSummary>> {
    let trimmed = volume_id.trim().to_string();
    if trimmed.is_empty() {
        return Err(AppError::Validation(
            "volumeId is required to load the latest scan summary.".into(),
        ));
    }

    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        app.db
            .with_conn(|conn| scans_repo::get_latest_usable_scan_summary(conn, &trimmed))
    })
    .await
    .map_err(|join_err| AppError::Internal(format!("Latest scan worker failure: {join_err}")))?
}
