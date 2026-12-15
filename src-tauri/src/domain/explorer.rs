use serde::{Deserialize, Serialize};

use crate::domain::cleanup::{FileSafetyClass, FileSafetyReasonCode};
use crate::domain::file_category::FileCategory;
use crate::domain::scan::SkipReason;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LargestFilesScope {
    /// Default view: ordinary user-controlled files for manual review (excludes OS, boot/EFI,
    /// paging/hibernation, Program Files, ProgramData, AppData packages/state, managed games,
    /// other users' profiles, and GRAVITY data).
    #[default]
    UserFiles,
    /// Full disk-accounting view across all indexed files (read-only for protected entries).
    AllFiles,
    /// Read-only view of operating system, installed software, game, and protected files.
    SystemAndProtected,
}

/// Distinct scan-tree bucket separating personal user candidates, temporary-file candidates,
/// positively protected system/app/game files, and unclassified `Check required` entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScannedFileGroup {
    PersonalCandidate,
    TemporaryCandidate,
    Protected,
    CheckRequired,
}

/// Structural safety classification derived from the central safety policy for scan-tree rows.
/// Never grants destructive eligibility on its own (UI destructive controls still require live
/// `inspect_files_safety` confirmation), while separating protected system/app/game entries from
/// temporary candidates and unverified paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedSafetyHint {
    pub safety_class: FileSafetyClass,
    pub reason_code: FileSafetyReasonCode,
    pub group: ScannedFileGroup,
    pub is_structurally_protected: bool,
    pub badge_label: String,
    pub detail_headline: String,
    pub detail_reason: String,
    pub uninstall_guidance: Option<String>,
    pub installed_game: Option<String>,
    pub launcher_label: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExplorerSortField {
    #[default]
    EstimatedBytes,
    LogicalBytes,
    FilesCount,
    Name,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SortDirection {
    Asc,
    #[default]
    Desc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplorerItemKind {
    Directory,
    File,
    RemainingFilesAggregate,
    SkippedEntry,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BreadcrumbSegment {
    pub dir_id: u32,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryBreakdownItem {
    pub category: FileCategory,
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub files_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TreemapTile {
    pub key: String,
    pub name: String,
    pub kind: ExplorerItemKind,
    pub is_map_only_aggregate: bool,
    pub dir_id: Option<u32>,
    pub category: Option<FileCategory>,
    /// Estimated on-disk size in bytes (filtered by active category when a filter is set).
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub files_count: u64,
    pub folders_count: u64,
    pub skipped_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplorerItemRow {
    pub key: String,
    pub name: String,
    pub kind: ExplorerItemKind,
    pub dir_id: Option<u32>,
    pub category: Option<FileCategory>,
    pub extension: Option<String>,
    pub skip_reason: Option<SkipReason>,
    /// Estimated on-disk size in bytes (`None` for skipped/unreadable items).
    pub allocated_bytes: Option<u64>,
    pub logical_bytes: Option<u64>,
    pub files_count: u64,
    pub folders_count: u64,
    pub skipped_count: u64,
    #[serde(default)]
    pub safety_hint: Option<ScannedSafetyHint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplorerListingRequest {
    pub volume_id: String,
    pub scan_id: String,
    #[serde(default)]
    pub dir_id: Option<u32>,
    #[serde(default)]
    pub focus_root_entry_name: Option<String>,
    #[serde(default)]
    pub reveal_key: Option<String>,
    #[serde(default)]
    pub category_filter: Option<FileCategory>,
    #[serde(default)]
    pub sort_field: ExplorerSortField,
    #[serde(default)]
    pub sort_direction: SortDirection,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "default_listing_limit")]
    pub limit: usize,
}

const fn default_listing_limit() -> usize {
    200
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExplorerListingResponse {
    pub scan_id: String,
    pub volume_id: String,
    pub current_dir_id: u32,
    pub parent_dir_id: Option<u32>,
    pub current_path: String,
    pub breadcrumbs: Vec<BreadcrumbSegment>,
    pub dir_total_allocated_bytes: u64,
    pub dir_total_logical_bytes: u64,
    pub dir_total_files_count: u64,
    pub dir_total_folders_count: u64,
    pub dir_total_skipped_count: u64,
    pub filtered_allocated_bytes: u64,
    pub filtered_logical_bytes: u64,
    pub filtered_files_count: u64,
    pub category_breakdown: Vec<CategoryBreakdownItem>,
    pub treemap_tiles: Vec<TreemapTile>,
    pub items: Vec<ExplorerItemRow>,
    pub total_measured_items: usize,
    pub total_skipped_items: usize,
    pub offset: usize,
    pub limit: usize,
    pub revealed_index: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LargestFilesRequest {
    pub volume_id: String,
    pub scan_id: String,
    #[serde(default)]
    pub scope: LargestFilesScope,
    #[serde(default)]
    pub category_filter: Option<FileCategory>,
    #[serde(default = "default_largest_files_limit")]
    pub limit: usize,
}

const fn default_largest_files_limit() -> usize {
    100
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LargestFileItem {
    pub key: String,
    pub name: String,
    pub path: String,
    pub parent_path: String,
    pub parent_dir_id: u32,
    pub category: FileCategory,
    pub extension: Option<String>,
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub safety_hint: ScannedSafetyHint,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LargestFilesResponse {
    pub scan_id: String,
    pub volume_id: String,
    pub scope: LargestFilesScope,
    pub items: Vec<LargestFileItem>,
    pub total_files_scanned: u64,
    pub user_files_matched: u64,
    pub protected_files_matched: u64,
    #[serde(default)]
    pub temp_files_matched: u64,
    #[serde(default)]
    pub unverified_files_matched: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShowInExplorerRequest {
    #[serde(default)]
    pub volume_id: Option<String>,
    pub path: String,
    #[serde(default = "default_select_true")]
    pub select_item: bool,
}

const fn default_select_true() -> bool {
    true
}
