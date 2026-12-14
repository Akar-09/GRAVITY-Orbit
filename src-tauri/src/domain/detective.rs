#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

use crate::domain::file_category::FileCategory;
use crate::domain::scan::ScanOutcome;

pub const MAX_HOTSPOT_FOLDERS: usize = 25;
pub const DEFAULT_DIFF_PAGE_LIMIT: usize = 200;

const fn default_diff_limit() -> usize {
    DEFAULT_DIFF_PAGE_LIMIT
}

const fn default_diff_sort() -> DetectiveDiffSortField {
    DetectiveDiffSortField::AbsDeltaDesc
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotCaptureMode {
    ManualBaseline,
    ManualSnapshot,
    AutoAfterBaseline,
}

impl SnapshotCaptureMode {
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::ManualBaseline => "manual_baseline",
            Self::ManualSnapshot => "manual_snapshot",
            Self::AutoAfterBaseline => "auto_after_baseline",
        }
    }

    pub fn from_db_str(raw: &str) -> Self {
        match raw {
            "manual_baseline" => Self::ManualBaseline,
            "auto_after_baseline" => Self::AutoAfterBaseline,
            _ => Self::ManualSnapshot,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotSummary {
    pub snapshot_id: String,
    pub scan_id: String,
    pub volume_id: String,
    pub captured_at: String,
    pub saved_at: String,
    pub label: Option<String>,
    pub is_baseline: bool,
    pub capture_mode: SnapshotCaptureMode,
    pub mount_point_at_scan: String,
    pub outcome: ScanOutcome,
    pub files_count: u64,
    pub folders_count: u64,
    pub scanned_allocated_bytes: u64,
    pub scanned_logical_bytes: u64,
    pub volume_total_bytes_at_scan: Option<u64>,
    pub volume_used_bytes_at_scan: Option<u64>,
    pub volume_free_bytes_at_scan: Option<u64>,
    pub caller_available_free_bytes_at_scan: Option<u64>,
    pub skipped_total_count: u64,
    pub skipped_access_denied_count: u64,
    pub skipped_reparse_count: u64,
    pub skipped_io_error_count: u64,
    pub vanished_during_scan_count: u64,
    pub blob_bytes: u64,
    pub uncompressed_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotStorageStats {
    pub volume_snapshot_count: usize,
    pub max_snapshots_per_volume: usize,
    pub volume_blob_bytes: u64,
    pub max_bytes_per_volume: u64,
    pub total_blob_bytes: u64,
    pub max_total_bytes: u64,
    pub database_file_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotListResponse {
    pub volume_id: String,
    pub snapshots: Vec<SnapshotSummary>,
    pub storage_stats: SnapshotStorageStats,
    pub latest_unsaved_scan_id: Option<String>,
    #[serde(default)]
    pub skipped_snapshot_notice: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotBudgetSkipKind {
    PerVolumeByteLimit,
    GlobalByteLimit,
    PerVolumeCountLimit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotSaveOutcome {
    Saved(Box<SnapshotSummary>),
    SkippedBudgetExceeded {
        kind: SnapshotBudgetSkipKind,
        candidate_blob_bytes: u64,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveSnapshotRequest {
    pub volume_id: String,
    pub scan_id: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub set_as_baseline: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffConfidence {
    Verified,
    PartialCoverage,
    UncertainGroupedFiles,
    UncertainCoverageChanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffChangeKind {
    Added,
    Removed,
    Grew,
    Shrank,
    CoverageChanged,
    GroupedRemainderChanged,
    UncertainGroupedMembership,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementGapRelation {
    WindowsHigherThanScanned,
    ScannedHigherThanWindows,
    ExactMatch,
    WindowsUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageUncertaintySummary {
    pub from_skipped_total: u64,
    pub to_skipped_total: u64,
    pub coverage_flipped_folders_count: usize,
    pub newly_unreadable_folders_count: usize,
    pub newly_unreadable_baseline_bytes: u64,
    pub newly_readable_folders_count: usize,
    pub newly_readable_target_bytes: u64,
    pub partial_coverage_folders_count: usize,
    pub grouped_remainder_folders_count: usize,
    pub rename_policy_note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryDeltaItem {
    pub category: FileCategory,
    pub from_allocated_bytes: u64,
    pub to_allocated_bytes: u64,
    pub allocated_delta_bytes: i64,
    pub from_files_count: u64,
    pub to_files_count: u64,
    pub files_count_delta: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderHotspotItem {
    pub relative_path: String,
    pub display_path: String,
    pub name: String,
    pub collapsed_from_path: Option<String>,
    pub change_kind: DiffChangeKind,
    pub confidence: DiffConfidence,
    pub confidence_note: Option<String>,
    pub from_allocated_bytes: Option<u64>,
    pub to_allocated_bytes: Option<u64>,
    pub allocated_delta_bytes: i64,
    pub logical_delta_bytes: i64,
    pub files_count_delta: i64,
    pub from_skipped_count: u64,
    pub to_skipped_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotComparisonOverview {
    pub volume_id: String,
    pub from_snapshot: SnapshotSummary,
    pub to_snapshot: SnapshotSummary,
    pub mount_point_changed: bool,
    pub partition_total_changed: bool,
    pub windows_free_delta_bytes: Option<i64>,
    pub windows_used_delta_bytes: Option<i64>,
    pub windows_total_delta_bytes: Option<i64>,
    pub scanned_allocated_delta_bytes: i64,
    pub scanned_logical_delta_bytes: i64,
    pub files_count_delta: i64,
    pub folders_count_delta: i64,
    /// Signed arithmetic difference `(windows_used_delta_bytes - scanned_allocated_delta_bytes)`.
    pub measurement_gap_bytes: Option<i64>,
    pub measurement_gap_relation: MeasurementGapRelation,
    pub has_coverage_uncertainty: bool,
    pub coverage_summary: CoverageUncertaintySummary,
    pub category_deltas: Vec<CategoryDeltaItem>,
    pub top_growth_folders: Vec<FolderHotspotItem>,
    pub top_shrinkage_folders: Vec<FolderHotspotItem>,
    pub coverage_changed_folders: Vec<FolderHotspotItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffBreadcrumbSegment {
    pub relative_path: String,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectiveDiffRowKind {
    Directory,
    File,
    GroupedRemainder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectiveDiffSortField {
    GrowthDesc,
    ShrinkageAsc,
    AbsDeltaDesc,
    NameAsc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectiveDiffRow {
    pub key: String,
    pub name: String,
    pub relative_path: Option<String>,
    pub kind: DetectiveDiffRowKind,
    pub category: Option<FileCategory>,
    pub change_kind: DiffChangeKind,
    pub confidence: DiffConfidence,
    pub evidence_note: Option<String>,
    pub from_allocated_bytes: Option<u64>,
    pub to_allocated_bytes: Option<u64>,
    pub allocated_delta_bytes: i64,
    pub logical_delta_bytes: i64,
    pub from_files_count: Option<u64>,
    pub to_files_count: Option<u64>,
    pub from_skipped_count: u64,
    pub to_skipped_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectiveFolderInspectorRequest {
    pub volume_id: String,
    pub from_snapshot_id: String,
    pub to_snapshot_id: String,
    #[serde(default)]
    pub relative_path: String,
    #[serde(default = "default_diff_sort")]
    pub sort_field: DetectiveDiffSortField,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "default_diff_limit")]
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectiveFolderInspectorResponse {
    pub volume_id: String,
    pub from_snapshot_id: String,
    pub to_snapshot_id: String,
    pub current_relative_path: String,
    pub parent_relative_path: Option<String>,
    pub display_path: String,
    pub breadcrumbs: Vec<DiffBreadcrumbSegment>,
    pub folder_confidence: DiffConfidence,
    pub folder_confidence_note: Option<String>,
    pub from_allocated_bytes: Option<u64>,
    pub to_allocated_bytes: Option<u64>,
    pub allocated_delta_bytes: i64,
    pub from_omitted_files_count: u64,
    pub to_omitted_files_count: u64,
    pub items: Vec<DetectiveDiffRow>,
    pub total_changed_items: usize,
    pub unchanged_items_hidden: usize,
    pub offset: usize,
    pub limit: usize,
}
