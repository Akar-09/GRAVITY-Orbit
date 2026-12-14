use tauri::State;

use crate::db::LATEST_SCHEMA_VERSION;
use crate::domain::error::{AppError, AppResult};
use crate::domain::settings::AppInfo;
use crate::state::AppState;

#[tauri::command]
pub async fn get_app_info(state: State<'_, AppState>) -> AppResult<AppInfo> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let schema_version = app.db.schema_version().unwrap_or(LATEST_SCHEMA_VERSION);
        Ok(AppInfo {
            app_name: "GRAVITY — Intelligent Storage Detective".to_string(),
            tagline: "Every gigabyte has a story.".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            phase: "v1.2.0 — GRAVITY Orbit".to_string(),
            database_path: app.db.path().display().to_string(),
            log_directory: app.logger.log_dir().display().to_string(),
            schema_version,
            os_platform: std::env::consts::OS.to_string(),
            telemetry_enabled: false,
        })
    })
    .await
    .map_err(|join_err| AppError::Internal(format!("AppInfo worker failure: {join_err}")))?
}
