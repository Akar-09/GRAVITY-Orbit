use tauri::State;

use crate::db::{monitoring_repo, settings_repo};
use crate::domain::error::{AppError, AppResult};
use crate::domain::settings::UserSettings;
use crate::state::AppState;

#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> AppResult<UserSettings> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.db.with_conn(|conn| settings_repo::load_settings(conn)))
        .await
        .map_err(|join_err| AppError::Internal(format!("Settings worker failure: {join_err}")))?
}

#[tauri::command]
pub async fn update_settings(
    state: State<'_, AppState>,
    settings: UserSettings,
) -> AppResult<UserSettings> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let saved = app.db.with_conn(|conn| {
            let prev = settings_repo::load_settings(conn)?;
            let next = settings_repo::save_settings(conn, &settings)?;
            if prev.monitoring_paused != next.monitoring_paused {
                monitoring_repo::clear_all_epoch_anchors(conn)?;
            }
            Ok(next)
        })?;
        app.monitor.notify_config_changed();
        app.logger
            .info("settings.update", "Updated user preferences.");
        Ok(saved)
    })
    .await
    .map_err(|join_err| AppError::Internal(format!("Settings save worker failure: {join_err}")))?
}

#[tauri::command]
pub async fn reset_settings(state: State<'_, AppState>) -> AppResult<UserSettings> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let defaults = app.db.with_conn(|conn| {
            let prev = settings_repo::load_settings(conn)?;
            let next = settings_repo::reset_settings(conn)?;
            if prev.monitoring_paused != next.monitoring_paused {
                monitoring_repo::clear_all_epoch_anchors(conn)?;
            }
            Ok(next)
        })?;
        app.monitor.notify_config_changed();
        app.logger
            .info("settings.reset", "Restored default user preferences.");
        Ok(defaults)
    })
    .await
    .map_err(|join_err| AppError::Internal(format!("Settings reset worker failure: {join_err}")))?
}
