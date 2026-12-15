#![forbid(unsafe_code)]

use tauri::{AppHandle, State};

use crate::domain::error::{AppError, AppResult};
use crate::domain::monitoring::MonitoringStatusSnapshot;
use crate::state::AppState;

#[tauri::command]
pub async fn get_monitoring_status(
    state: State<'_, AppState>,
) -> AppResult<MonitoringStatusSnapshot> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.monitor.get_status())
        .await
        .map_err(|join_err| {
            AppError::Internal(format!("Monitoring status worker failure: {join_err}"))
        })?
}

#[tauri::command]
pub async fn set_volume_monitoring(
    state: State<'_, AppState>,
    volume_id: String,
    enabled: bool,
) -> AppResult<MonitoringStatusSnapshot> {
    let trimmed = volume_id.trim().to_string();
    if trimmed.is_empty() {
        return Err(AppError::Validation(
            "volumeId is required to configure background monitoring.".into(),
        ));
    }

    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.monitor.set_volume_enabled(&trimmed, enabled))
        .await
        .map_err(|join_err| {
            AppError::Internal(format!("Monitoring toggle worker failure: {join_err}"))
        })?
}

#[tauri::command]
pub async fn set_monitoring_paused(
    state: State<'_, AppState>,
    paused: bool,
) -> AppResult<MonitoringStatusSnapshot> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.monitor.set_paused(paused))
        .await
        .map_err(|join_err| {
            AppError::Internal(format!("Monitoring pause worker failure: {join_err}"))
        })?
}

#[tauri::command]
pub async fn run_monitoring_sample_now(
    state: State<'_, AppState>,
) -> AppResult<MonitoringStatusSnapshot> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.monitor.sample_now())
        .await
        .map_err(|join_err| {
            AppError::Internal(format!("Monitoring sample worker failure: {join_err}"))
        })?
}

#[tauri::command]
pub async fn acknowledge_storage_alert(
    state: State<'_, AppState>,
    alert_id: Option<String>,
    volume_id: Option<String>,
) -> AppResult<MonitoringStatusSnapshot> {
    let clean_aid = alert_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let clean_vid = volume_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        app.monitor
            .acknowledge_alert(clean_aid.as_deref(), clean_vid.as_deref())
    })
    .await
    .map_err(|join_err| {
        AppError::Internal(format!("Alert acknowledge worker failure: {join_err}"))
    })?
}

#[tauri::command]
pub async fn quit_application(app_handle: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        crate::perform_graceful_exit(
            &app_handle,
            &app,
            "app.quit",
            "Explicit application quit requested.",
        );
        Ok(())
    })
    .await
    .map_err(|join_err| AppError::Internal(format!("Quit worker failure: {join_err}")))?
}
