#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

use crate::domain::detective::{DiffConfidence, MeasurementGapRelation};
use crate::domain::file_category::FileCategory;
use crate::domain::runway::RunwayStatus;
use crate::domain::settings::{AiProviderFormat, AiSummaryMode, UnitSystem};

pub const MAX_AI_AUDIT_LOG_ROWS: usize = 50;
pub const SANITIZED_SUMMARY_SCHEMA_VERSION: &str = "gravity.summary.v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SummaryQuestionIntent {
    #[default]
    SinceBaseline,
    SelectedComparison,
    RecentDrops,
    RunwayOutlook,
}

impl SummaryQuestionIntent {
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::SinceBaseline => "since_baseline",
            Self::SelectedComparison => "selected_comparison",
            Self::RecentDrops => "recent_drops",
            Self::RunwayOutlook => "runway_outlook",
        }
    }

    pub fn from_db_str(raw: &str) -> Self {
        match raw {
            "selected_comparison" => Self::SelectedComparison,
            "recent_drops" => Self::RecentDrops,
            "runway_outlook" => Self::RunwayOutlook,
            _ => Self::SinceBaseline,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageSummaryRequest {
    pub volume_id: String,
    #[serde(default)]
    pub question_intent: Option<SummaryQuestionIntent>,
    #[serde(default)]
    pub user_question: Option<String>,
    #[serde(default)]
    pub from_snapshot_id: Option<String>,
    #[serde(default)]
    pub to_snapshot_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryEvidenceFact {
    pub label: String,
    pub value: String,
    pub source_note: String,
}

/// Strictly LOCAL-ONLY hotspot folder reference so the Storage Detective UI can jump directly
/// to a folder inside the diff inspector. Never serialized into outbound AI payloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryLocalHotspotRef {
    pub display_path: String,
    pub relative_path: String,
    pub allocated_delta_bytes: i64,
    pub files_count_delta: i64,
    pub confidence: DiffConfidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SummaryUncertaintyKind {
    CoverageChanged,
    SkippedPaths,
    GroupedFiles,
    SparseHistory,
    SingleBaselineOnly,
    NoBaselineYet,
    PartitionResized,
    ReadOnlyScopeNote,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryUncertaintyNotice {
    pub kind: SummaryUncertaintyKind,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltInStorageSummary {
    pub volume_id: String,
    pub drive_display_name: String,
    pub mount_point: String,
    pub resolved_intent: SummaryQuestionIntent,
    pub interpreted_question: String,
    pub generated_at: String,
    pub from_timestamp: Option<String>,
    pub from_label: Option<String>,
    pub to_timestamp: Option<String>,
    pub to_label: Option<String>,
    pub live_measured_at: String,
    pub headline: String,
    pub answer_paragraphs: Vec<String>,
    pub evidence_facts: Vec<SummaryEvidenceFact>,
    pub local_hotspots: Vec<SummaryLocalHotspotRef>,
    pub uncertainties: Vec<SummaryUncertaintyNotice>,
    pub suggested_next_steps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedDriveMeasurements {
    /// Generic drive designator (e.g. `"Drive C:"` or `"Local Fixed Drive"`). Never includes Volume GUIDs or user labels.
    pub drive_designator: String,
    pub drive_type: String,
    pub file_system: String,
    pub current_total_bytes: Option<u64>,
    pub current_free_bytes: Option<u64>,
    pub measured_at_utc: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedCategoryDelta {
    pub category: FileCategory,
    pub allocated_delta_bytes: i64,
    pub files_count_delta: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedAnonymizedHotspot {
    pub rank: usize,
    pub allocated_delta_bytes: i64,
    pub files_count_delta: i64,
    pub confidence: DiffConfidence,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedSnapshotComparison {
    pub from_captured_at_utc: String,
    pub from_is_baseline: bool,
    pub to_captured_at_utc: String,
    pub windows_free_delta_bytes: Option<i64>,
    pub windows_used_delta_bytes: Option<i64>,
    pub scanned_allocated_delta_bytes: i64,
    pub measurement_gap_bytes: Option<i64>,
    pub measurement_gap_relation: MeasurementGapRelation,
    pub files_count_delta: i64,
    pub folders_count_delta: i64,
    pub category_deltas: Vec<SanitizedCategoryDelta>,
    pub anonymized_growth_hotspots: Vec<SanitizedAnonymizedHotspot>,
    pub anonymized_shrinkage_hotspots: Vec<SanitizedAnonymizedHotspot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedSingleBaselineDrift {
    pub baseline_captured_at_utc: String,
    pub baseline_free_bytes: Option<u64>,
    pub live_free_delta_bytes: Option<i64>,
    pub baseline_skipped_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedAlertMeasurement {
    pub detected_at_utc: String,
    pub dropped_bytes: u64,
    pub window_duration_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedRunwayMeasurement {
    pub status: RunwayStatus,
    pub net_daily_free_change_bytes: Option<i64>,
    pub days_to_low_space_warning: Option<f64>,
    pub days_to_full_depletion: Option<f64>,
    pub populated_six_hour_buckets: usize,
    pub required_six_hour_buckets: usize,
    pub history_span_hours: f64,
    pub has_large_gap_over_72h: bool,
    pub partition_capacity_changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedUncertaintyItem {
    pub kind: SummaryUncertaintyKind,
    pub summary: String,
}

/// Strictly sanitized, path-free, tree-free measurement packet eligible for user inspection
/// and per-request outbound approval when Optional AI Mode is enabled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SanitizedAiMeasurementPacket {
    pub schema_version: String,
    pub question_intent: SummaryQuestionIntent,
    pub canonical_question: String,
    pub unit_system: UnitSystem,
    pub drive: SanitizedDriveMeasurements,
    pub snapshot_comparison: Option<SanitizedSnapshotComparison>,
    pub single_baseline_drift: Option<SanitizedSingleBaselineDrift>,
    pub alerts_in_window: Vec<SanitizedAlertMeasurement>,
    pub runway: SanitizedRunwayMeasurement,
    pub uncertainties: Vec<SanitizedUncertaintyItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiPayloadPreviewResponse {
    pub approval_token: String,
    pub mode: AiSummaryMode,
    pub provider_format: AiProviderFormat,
    pub endpoint_url: String,
    pub endpoint_origin: String,
    pub model_name: String,
    pub has_saved_api_key: bool,
    pub system_prompt: String,
    pub exact_payload_json: String,
    pub payload_bytes: usize,
    pub exclusion_guarantees: Vec<String>,
}

/// One-time user approval submission bound to the exact destination, provider format, model,
/// and sanitized JSON payload displayed in `AiPayloadApprovalModal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiPayloadApprovalSubmission {
    pub approval_token: String,
    pub endpoint_url: String,
    pub provider_format: AiProviderFormat,
    pub model_name: String,
    pub approved_payload_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiExplanationResult {
    pub request_id: String,
    pub generated_at: String,
    pub provider_mode: AiSummaryMode,
    pub provider_format: AiProviderFormat,
    pub endpoint_origin: String,
    pub model_name: String,
    pub payload_bytes: usize,
    pub explanation_paragraphs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiAuditLogEntry {
    pub request_id: String,
    pub created_at: String,
    pub provider_mode: AiSummaryMode,
    pub provider_format: AiProviderFormat,
    pub endpoint_origin: String,
    pub model_name: String,
    pub question_intent: SummaryQuestionIntent,
    pub payload_bytes: u64,
    pub succeeded: bool,
    pub http_status: Option<u16>,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderStatusSnapshot {
    pub mode: AiSummaryMode,
    pub provider_format: AiProviderFormat,
    pub endpoint_url: String,
    pub model_name: String,
    pub has_saved_api_key: bool,
    pub masked_key_hint: Option<String>,
    pub total_recorded_requests: usize,
    pub recent_audit_entries: Vec<AiAuditLogEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageSummaryReport {
    pub built_in_summary: BuiltInStorageSummary,
    pub ai_mode: AiSummaryMode,
    pub ai_available_for_approval: bool,
}
