use chrono::Utc;
use tauri::State;

use crate::db::{observations_repo, volumes_repo};
use crate::domain::drive::{HistoryRange, VolumeInfo, VolumeObservation};
use crate::domain::error::{AppError, AppResult};
use crate::state::AppState;

#[tauri::command]
pub async fn list_volumes(state: State<'_, AppState>) -> AppResult<Vec<VolumeInfo>> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let volumes = app.drives.list_volumes().inspect_err(|err| {
            app.logger
                .error("drives.list_volumes", &format!("Discovery failed: {err}"));
        })?;

        if let Err(db_err) = app
            .db
            .with_conn(|conn| volumes_repo::upsert_volumes(conn, &volumes))
        {
            // Non-fatal metadata persistence warning: never block showing real drive capacities
            app.logger.warn(
                "drives.list_volumes",
                &format!("Volume metadata sync warning: {db_err}"),
            );
        }

        Ok(volumes)
    })
    .await
    .map_err(|join_err| AppError::Internal(format!("Drive worker join failure: {join_err}")))?
}

#[tauri::command]
pub async fn get_volume_detail(
    state: State<'_, AppState>,
    volume_id: String,
) -> AppResult<VolumeInfo> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let vol = app.drives.get_volume(&volume_id)?;
        let _ = app
            .db
            .with_conn(|conn| volumes_repo::upsert_volumes(conn, std::slice::from_ref(&vol)));
        Ok(vol)
    })
    .await
    .map_err(|join_err| AppError::Internal(format!("Drive detail worker failure: {join_err}")))?
}

#[tauri::command]
pub async fn get_volume_observations(
    state: State<'_, AppState>,
    volume_id: String,
    range: HistoryRange,
) -> AppResult<Vec<VolumeObservation>> {
    let trimmed = volume_id.trim().to_string();
    if trimmed.is_empty() {
        return Err(AppError::Validation(
            "volumeId is required to query historical observations.".into(),
        ));
    }

    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let now = Utc::now();
        app.db
            .with_conn(|conn| observations_repo::list_observations(conn, &trimmed, range, now))
    })
    .await
    .map_err(|join_err| AppError::Internal(format!("Observation query join failure: {join_err}")))?
}
