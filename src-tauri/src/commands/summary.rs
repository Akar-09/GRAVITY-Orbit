#![forbid(unsafe_code)]

use tauri::State;

use crate::domain::error::{AppError, AppResult};
use crate::domain::summary::{
    AiExplanationResult, AiPayloadApprovalSubmission, AiPayloadPreviewResponse,
    AiProviderStatusSnapshot, StorageSummaryReport, StorageSummaryRequest,
};
use crate::state::AppState;

#[tauri::command]
pub async fn generate_storage_summary(
    state: State<'_, AppState>,
    request: StorageSummaryRequest,
) -> AppResult<StorageSummaryReport> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.summary.generate_summary(&request))
        .await
        .map_err(|join_err| AppError::Internal(format!("Summary worker failure: {join_err}")))?
}

#[tauri::command]
pub async fn preview_ai_summary_payload(
    state: State<'_, AppState>,
    request: StorageSummaryRequest,
) -> AppResult<AiPayloadPreviewResponse> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.summary.preview_ai_payload(&request))
        .await
        .map_err(|join_err| {
            AppError::Internal(format!("AI payload preview worker failure: {join_err}"))
        })?
}

#[tauri::command]
pub async fn send_approved_ai_summary(
    state: State<'_, AppState>,
    request: StorageSummaryRequest,
    approval: AiPayloadApprovalSubmission,
) -> AppResult<AiExplanationResult> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.summary.send_approved_ai_summary(&request, &approval))
        .await
        .map_err(|join_err| AppError::Internal(format!("AI summary worker failure: {join_err}")))?
}

#[tauri::command]
pub async fn get_ai_provider_status(
    state: State<'_, AppState>,
) -> AppResult<AiProviderStatusSnapshot> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.summary.get_provider_status())
        .await
        .map_err(|join_err| AppError::Internal(format!("AI status worker failure: {join_err}")))?
}

#[tauri::command]
pub async fn save_ai_api_key(
    state: State<'_, AppState>,
    api_key: String,
) -> AppResult<AiProviderStatusSnapshot> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.summary.save_api_key(&api_key))
        .await
        .map_err(|join_err| AppError::Internal(format!("AI key save worker failure: {join_err}")))?
}

#[tauri::command]
pub async fn clear_ai_api_key(state: State<'_, AppState>) -> AppResult<AiProviderStatusSnapshot> {
    let app = state.inner().clone();
    tokio::task::spawn_blocking(move || app.summary.clear_api_key())
        .await
        .map_err(|join_err| {
            AppError::Internal(format!("AI key clear worker failure: {join_err}"))
        })?
}
