use tauri::State;

use crate::domain::error::{AppError, AppResult};
use crate::domain::installed_apps::{
    BindUninstallRescanRequest, CancelUninstallSessionRequest, CompleteUninstallMeasurementRequest,
    InstalledAppsDiscoveryResponse, RetryUninstallHandoffRequest, StartUninstallHandoffRequest,
    UninstallTrackingSession,
};
use crate::state::AppState;

#[tauri::command]
pub async fn list_installed_apps(
    state: State<'_, AppState>,
) -> AppResult<InstalledAppsDiscoveryResponse> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.apps.list_installed_apps())
        .await
        .map_err(|join_err| {
            AppError::Internal(format!(
                "Installed apps discovery worker failure: {join_err}"
            ))
        })?
}

#[tauri::command]
pub async fn get_active_uninstall_session(
    state: State<'_, AppState>,
) -> AppResult<Option<UninstallTrackingSession>> {
    Ok(state.apps.get_active_session())
}

#[tauri::command]
pub async fn start_uninstall_handoff(
    state: State<'_, AppState>,
    request: StartUninstallHandoffRequest,
) -> AppResult<UninstallTrackingSession> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.apps.start_uninstall_handoff(&request.app_id))
        .await
        .map_err(|join_err| {
            AppError::Internal(format!("Uninstall handoff worker failure: {join_err}"))
        })?
}

#[tauri::command]
pub async fn retry_uninstall_handoff(
    state: State<'_, AppState>,
    request: RetryUninstallHandoffRequest,
) -> AppResult<UninstallTrackingSession> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.apps.retry_uninstall_handoff(&request.session_id))
        .await
        .map_err(|join_err| {
            AppError::Internal(format!("Uninstall retry worker failure: {join_err}"))
        })?
}

#[tauri::command]
pub async fn bind_uninstall_rescan(
    state: State<'_, AppState>,
    request: BindUninstallRescanRequest,
) -> AppResult<UninstallTrackingSession> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        app.apps
            .bind_uninstall_rescan(&request.session_id, &request.scan_id)
    })
    .await
    .map_err(|join_err| {
        AppError::Internal(format!(
            "Uninstall rescan binding worker failure: {join_err}"
        ))
    })?
}

#[tauri::command]
pub async fn complete_uninstall_measurement(
    state: State<'_, AppState>,
    request: CompleteUninstallMeasurementRequest,
) -> AppResult<UninstallTrackingSession> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        app.apps.complete_uninstall_measurement(
            &request.session_id,
            request.rescan_scan_id.as_deref(),
            request.scan_outcome.as_deref(),
            request.scan_error_message.as_deref(),
        )
    })
    .await
    .map_err(|join_err| {
        AppError::Internal(format!("Uninstall measurement worker failure: {join_err}"))
    })?
}

#[tauri::command]
pub async fn cancel_uninstall_session(
    state: State<'_, AppState>,
    request: CancelUninstallSessionRequest,
) -> AppResult<UninstallTrackingSession> {
    state.apps.cancel_uninstall_session(&request.session_id)
}
