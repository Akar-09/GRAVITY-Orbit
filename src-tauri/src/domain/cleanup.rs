#![forbid(unsafe_code)]

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::domain::platform::{
    is_same_or_descendant_key, normalize_path_key_for_os, path_keys_overlap, strip_root_path_key,
    FileObjectId, HostOsFamily,
};
use crate::domain::runway::RunwayForecast;
use crate::domain::settings::UnitSystem;

pub const DEFAULT_TEMP_STALE_HOURS: u64 = 24;
pub const MAX_TERMINAL_QUARANTINE_HISTORY_ROWS: usize = 500;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupEntryKind {
    #[default]
    File,
    Directory,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManualRemovalMode {
    #[default]
    RecycleBin,
    PermanentDelete,
}

impl CleanupEntryKind {
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Directory => "directory",
        }
    }

    pub fn from_db_str(raw: &str) -> Self {
        match raw {
            "directory" => Self::Directory,
            _ => Self::File,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupCategory {
    TemporaryFile,
    StaleBuildArtifact,
}

impl CleanupCategory {
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::TemporaryFile => "temporary_file",
            Self::StaleBuildArtifact => "stale_build_artifact",
        }
    }

    pub fn from_db_str(raw: &str) -> Self {
        match raw {
            "stale_build_artifact" => Self::StaleBuildArtifact,
            _ => Self::TemporaryFile,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupSafetyLevel {
    SafeTemp,
    RebuildableArtifact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupRuleId {
    WindowsInstallerTemp,
    Win32TempFileName,
    WindowsOleScratchTemp,
    InstallerUnpackTemp,
    SquirrelUpdaterTemp,
    GuidScratchTemp,
    PosixMktempFile,
    PosixBrowserScratchTemp,
    // Legacy rule IDs retained strictly for deserializing historical Quarantine Vault rows in SQLite
    UserTempStale,
    ExplicitTempExtension,
    RustCargoTarget,
    WebBundlerCache,
    PythonCache,
    DotnetMsbuildObj,
    CmakeBuildDir,
    StandardCachedirTag,
}

impl CleanupRuleId {
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::WindowsInstallerTemp => "windows_installer_temp",
            Self::Win32TempFileName => "win32_temp_file_name",
            Self::WindowsOleScratchTemp => "windows_ole_scratch_temp",
            Self::InstallerUnpackTemp => "installer_unpack_temp",
            Self::SquirrelUpdaterTemp => "squirrel_updater_temp",
            Self::GuidScratchTemp => "guid_scratch_temp",
            Self::PosixMktempFile => "posix_mktemp_file",
            Self::PosixBrowserScratchTemp => "posix_browser_scratch_temp",
            Self::UserTempStale => "user_temp_stale",
            Self::ExplicitTempExtension => "explicit_temp_extension",
            Self::RustCargoTarget => "rust_cargo_target",
            Self::WebBundlerCache => "web_bundler_cache",
            Self::PythonCache => "python_cache",
            Self::DotnetMsbuildObj => "dotnet_msbuild_obj",
            Self::CmakeBuildDir => "cmake_build_dir",
            Self::StandardCachedirTag => "standard_cachedir_tag",
        }
    }

    pub fn from_db_str(raw: &str) -> Self {
        match raw {
            "windows_installer_temp" => Self::WindowsInstallerTemp,
            "win32_temp_file_name" => Self::Win32TempFileName,
            "windows_ole_scratch_temp" => Self::WindowsOleScratchTemp,
            "installer_unpack_temp" => Self::InstallerUnpackTemp,
            "squirrel_updater_temp" => Self::SquirrelUpdaterTemp,
            "guid_scratch_temp" => Self::GuidScratchTemp,
            "posix_mktemp_file" => Self::PosixMktempFile,
            "posix_browser_scratch_temp" => Self::PosixBrowserScratchTemp,
            "user_temp_stale" => Self::UserTempStale,
            "rust_cargo_target" => Self::RustCargoTarget,
            "web_bundler_cache" => Self::WebBundlerCache,
            "python_cache" => Self::PythonCache,
            "dotnet_msbuild_obj" => Self::DotnetMsbuildObj,
            "cmake_build_dir" => Self::CmakeBuildDir,
            "standard_cachedir_tag" => Self::StandardCachedirTag,
            _ => Self::ExplicitTempExtension,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandidateFingerprint {
    File {
        logical_bytes: u64,
        modified_time_100ns: u64,
        creation_time_100ns: u64,
        file_id: Option<FileObjectId>,
        hardlink_count: u32,
    },
    Directory {
        files_count: u64,
        dirs_count: u64,
        total_logical_bytes: u64,
        max_modified_time_100ns: u64,
        root_creation_time_100ns: u64,
        root_file_id: Option<FileObjectId>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupScopeRoot {
    pub scope_id: String,
    pub volume_id: String,
    pub root_path: String,
    pub label: String,
    pub enabled: bool,
    pub is_available: bool,
    pub added_at: String,
    pub last_previewed_at: Option<String>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupPreviewMode {
    #[default]
    FolderScopes,
    DriveScan,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupScanOutcome {
    #[default]
    Completed,
    Partial,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupSkipReason {
    ProtectedSystemLocation,
    OtherUserProfile,
    GravityDataOrVault,
    BackupOrCrashDump,
    ReparseOrJunction,
    CloudPlaceholder,
    LockedOrInUse,
    MultipleHardLinks,
    AccessDenied,
    ReadOnlyOrSystemFile,
    IoError,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupSkippedSample {
    pub path: String,
    pub reason: CleanupSkipReason,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupCandidate {
    pub candidate_id: String,
    pub volume_id: String,
    pub scope_id: String,
    pub scope_label: String,
    pub path: String,
    pub name: String,
    pub entry_kind: CleanupEntryKind,
    pub category: CleanupCategory,
    pub safety_level: CleanupSafetyLevel,
    pub rule_id: CleanupRuleId,
    pub reason: String,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub files_count: u64,
    pub last_modified_at: String,
    pub age_secs: u64,
    pub has_shared_hardlinks: bool,
    #[serde(default)]
    pub can_permanent_delete: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupConfirmationOperation {
    QuarantineMove,
    PermanentDelete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupConfirmationSummary {
    pub confirmation_id: String,
    pub preview_id: String,
    pub volume_id: String,
    pub operation: CleanupConfirmationOperation,
    pub approved_candidate_ids: Vec<String>,
    pub total_allocated_bytes: u64,
    pub expires_in_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupPreviewSummary {
    pub preview_id: String,
    pub generated_at: String,
    #[serde(default)]
    pub mode: CleanupPreviewMode,
    #[serde(default)]
    pub outcome: CleanupScanOutcome,
    #[serde(default)]
    pub target_volume_id: Option<String>,
    #[serde(default)]
    pub target_mount_point: Option<String>,
    #[serde(default)]
    pub volume_free_bytes_at_scan: Option<u64>,
    #[serde(default)]
    pub coverage_explanation: String,
    pub stale_build_days: u64,
    pub temp_stale_hours: u64,
    pub scanned_scopes_count: usize,
    pub candidates: Vec<CleanupCandidate>,
    pub total_allocated_bytes: u64,
    pub total_logical_bytes: u64,
    pub skipped_reparse_count: u64,
    pub skipped_access_denied_count: u64,
    pub skipped_in_use_or_cloud_count: u64,
    #[serde(default)]
    pub skipped_hardlink_count: u64,
    #[serde(default)]
    pub skipped_protected_count: u64,
    #[serde(default)]
    pub skipped_samples: Vec<CleanupSkippedSample>,
    pub was_cancelled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupBatchStatus {
    InProgress,
    Completed,
    Partial,
    Interrupted,
}

impl CleanupBatchStatus {
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
            Self::Partial => "partial",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn from_db_str(raw: &str) -> Self {
        match raw {
            "in_progress" => Self::InProgress,
            "completed" => Self::Completed,
            "interrupted" => Self::Interrupted,
            _ => Self::Partial,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveItemSkipReason {
    ChangedSincePreview,
    ReparsePointDetected,
    InUseByAnotherProcess,
    VanishedBeforeMove,
    ProtectedOrInvalidPath,
    Cancelled,
    IoError,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovedItemOutcome {
    pub candidate_id: String,
    pub path: String,
    pub moved: bool,
    pub quarantine_item_id: Option<String>,
    pub allocated_bytes: u64,
    pub skip_reason: Option<MoveItemSkipReason>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupBatchReport {
    pub batch_id: String,
    pub source_volume_id: String,
    pub quarantine_volume_id: String,
    pub quarantine_root_path: String,
    pub same_volume_move: bool,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub status: CleanupBatchStatus,
    pub requested_items_count: usize,
    pub moved_items_count: usize,
    pub skipped_items_count: usize,
    pub moved_logical_bytes: u64,
    pub moved_allocated_bytes: u64,
    pub source_free_bytes_before: Option<u64>,
    pub source_free_bytes_after: Option<u64>,
    pub source_free_delta_bytes: Option<i64>,
    pub quarantine_free_bytes_before: Option<u64>,
    pub quarantine_free_bytes_after: Option<u64>,
    pub free_space_explanation: String,
    pub item_outcomes: Vec<MovedItemOutcome>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuarantineItemState {
    Moving,
    Quarantined,
    NeedsRecovery,
    Restoring,
    Restored,
    AbortedSourceIntact,
    MissingPayload,
}

impl QuarantineItemState {
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::Moving => "moving",
            Self::Quarantined => "quarantined",
            Self::NeedsRecovery => "needs_recovery",
            Self::Restoring => "restoring",
            Self::Restored => "restored",
            Self::AbortedSourceIntact => "aborted_source_intact",
            Self::MissingPayload => "missing_payload",
        }
    }

    pub fn from_db_str(raw: &str) -> Self {
        match raw {
            "moving" => Self::Moving,
            "quarantined" => Self::Quarantined,
            "needs_recovery" => Self::NeedsRecovery,
            "restoring" => Self::Restoring,
            "restored" => Self::Restored,
            "aborted_source_intact" => Self::AbortedSourceIntact,
            _ => Self::MissingPayload,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuarantineItemRecord {
    pub item_id: String,
    pub batch_id: String,
    pub source_volume_id: String,
    pub original_path: String,
    pub mount_point_at_move: String,
    pub entry_kind: CleanupEntryKind,
    pub category: CleanupCategory,
    pub rule_id: CleanupRuleId,
    pub reason: String,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub quarantine_volume_id: String,
    pub quarantine_slot_path: String,
    pub quarantine_payload_path: String,
    pub state: QuarantineItemState,
    pub payload_present_on_disk: bool,
    pub moved_at: String,
    pub restored_at: Option<String>,
    pub restored_to_path: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "strategy", rename_all = "snake_case")]
pub enum RestoreResolutionStrategy {
    OriginalPath,
    RenameWithSuffix {
        #[serde(default, rename = "directoryPath")]
        directory_path: Option<String>,
    },
    RecreateMissingParents,
    CustomDirectory {
        #[serde(rename = "directoryPath")]
        directory_path: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreConflictKind {
    DestinationAlreadyExists,
    ParentDirectoryMissing,
    UnsafeReparseAncestor,
    ProtectedDestination,
    SourceVolumeUnavailable,
    InsufficientSpace,
    PayloadMissing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreItemResponse {
    pub restored: bool,
    pub item_id: String,
    pub restored_to_path: Option<String>,
    pub conflict: Option<RestoreConflictKind>,
    pub conflict_target_path: Option<String>,
    pub suggested_suffix_path: Option<String>,
    pub message: String,
    pub updated_item: Option<QuarantineItemRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuarantineVaultStatus {
    pub root_path: String,
    pub is_custom: bool,
    pub volume_id: Option<String>,
    pub mount_point: Option<String>,
    pub free_bytes: Option<u64>,
    pub active_items_count: usize,
    pub active_quarantined_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeleteItemSkipReason {
    DirectoryNotAllowed,
    MultipleHardLinks,
    ChangedSincePreview,
    ReparsePointDetected,
    InUseByAnotherProcess,
    VanishedBeforeDelete,
    PermissionDenied,
    SystemCriticalProtected,
    GravityDataProtected,
    ProtectedOrInvalidPath,
    UnverifiedIdentity,
    RecycleBinUnavailable,
    Cancelled,
    IoError,
}

/// Central authoritative file-safety state shared across scan presentation, live inspection,
/// manual permanent deletion, automatic temp cleanup, and Quarantine moves/restores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileSafetyClass {
    /// Satisfies one of GRAVITY's 6 documented `(name + known temp location)` rules and live checks.
    /// May appear in Cleanup (always starts unchecked).
    RecognizedTemporaryFile,
    /// Verified regular user file inside an approved user-controlled location that passed live
    /// identity, attribute, single-hardlink, lock, and Windows DELETE permission checks.
    /// Eligible ONLY for explicit manual selection and confirmation; never suggested automatically.
    OrdinaryEligibleUserFile,
    /// Protected operating system, boot/EFI/recovery, paging/hibernation, registry/security,
    /// installed application/runtime, managed game installation, system-attribute, read-only,
    /// multi-hardlink, reparse/cloud, other user's profile, or GRAVITY application file.
    /// Strictly read-only across every route with zero destructive affordances.
    Protected,
    /// Uninspected, locked/in-use, vanished, inaccessible, ambiguous role, or failed identity query.
    /// Fails closed (read-only, zero destructive affordances, zero removable bytes).
    UnknownOrUnverified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileSafetyReasonCode {
    DocumentedTempRule,
    ApprovedUserLocation,
    StandalonePortableApp,
    WindowsOsOrBoot,
    PagingOrHibernationFile,
    SystemVolumeMetadata,
    RegistryOrCredentialStore,
    InstalledApplicationOrRuntime,
    ManagedGameInstallation,
    GravityApplicationData,
    OtherUserProfile,
    SystemAttributeProtected,
    ReadOnlyAttribute,
    LockedOrInUse,
    MultipleHardLinks,
    ReparseOrSymlink,
    ContainsProtectedItems,
    CloudPlaceholder,
    DirectoryNotAllowed,
    PermissionDenied,
    MalformedOrAliasPath,
    OutsideSelectedVolume,
    NotFound,
    UnverifiedPersonalLocation,
    UnverifiedIdentityOrRole,
    VolumeUnavailableOrStale,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSafetyInspectionItem {
    pub requested_path: String,
    pub normalized_path_key: String,
    pub canonical_path: Option<String>,
    #[serde(default)]
    pub entry_kind: CleanupEntryKind,
    pub safety_class: FileSafetyClass,
    pub reason_code: FileSafetyReasonCode,
    #[serde(default)]
    pub can_recycle: bool,
    pub can_manual_delete: bool,
    pub can_auto_cleanup: bool,
    pub can_quarantine: bool,
    pub badge_label: String,
    pub detail_headline: String,
    pub detail_reason: String,
    pub uninstall_guidance: Option<String>,
    pub installed_game: Option<String>,
    pub launcher_label: Option<String>,
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub hardlink_count: u32,
    pub is_in_use: bool,
    pub is_readonly: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchSafetyInspectionResponse {
    pub volume_id: String,
    pub inspected_at: String,
    pub items: Vec<FileSafetyInspectionItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManualDeleteBlockReason {
    PermissionDenied,
    SystemCritical,
    InstalledAppOrGame,
    OtherUserProfile,
    GravityData,
    LockedOrInUse,
    MultipleHardLinks,
    MalformedOrAliasPath,
    DirectoryNotAllowed,
    ReparseOrSymlink,
    ContainsProtectedItems,
    CloudPlaceholder,
    NotFound,
    OutsideVolume,
    UnverifiedLocation,
    UnverifiedIdentity,
    IoError,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualDeleteTargetInspection {
    pub target_id: String,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub entry_kind: CleanupEntryKind,
    #[serde(default = "default_item_count")]
    pub item_count: u64,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub can_remove: bool,
    pub safety_class: FileSafetyClass,
    pub reason_code: FileSafetyReasonCode,
    pub badge_label: String,
    pub is_currently_in_use: bool,
    pub has_multiple_hardlinks: bool,
    pub block_reason: Option<ManualDeleteBlockReason>,
    pub block_message: Option<String>,
    pub uninstall_guidance: Option<String>,
    pub installed_game: Option<String>,
}

fn default_item_count() -> u64 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualDeleteInspectionSummary {
    pub session_id: String,
    pub volume_id: String,
    pub drive_display_name: String,
    pub mount_point: String,
    #[serde(default)]
    pub removal_mode: ManualRemovalMode,
    pub targets: Vec<ManualDeleteTargetInspection>,
    pub eligible_targets: Vec<ManualDeleteTargetInspection>,
    pub excluded_targets: Vec<ManualDeleteTargetInspection>,
    pub removable_count: usize,
    pub blocked_count: usize,
    pub total_estimated_bytes: u64,
    pub has_installed_game_files: bool,
    pub affected_games: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletedFileOutcome {
    pub candidate_id: String,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub entry_kind: CleanupEntryKind,
    pub deleted: bool,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub skip_reason: Option<DeleteItemSkipReason>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermanentDeleteReport {
    pub deletion_id: String,
    pub volume_id: String,
    pub drive_display_name: String,
    pub mount_point: String,
    #[serde(default)]
    pub removal_mode: ManualRemovalMode,
    #[serde(default)]
    pub is_stable_volume_id: bool,
    #[serde(default)]
    pub recycle_bin_unavailable_paths: Vec<String>,
    pub started_at: String,
    pub finished_at: String,
    pub status: CleanupBatchStatus,
    pub requested_files_count: usize,
    pub deleted_files_count: usize,
    pub skipped_files_count: usize,
    pub deleted_logical_bytes: u64,
    pub deleted_allocated_bytes: u64,
    pub volume_free_bytes_before: Option<u64>,
    pub volume_free_bytes_after: Option<u64>,
    pub volume_free_delta_bytes: Option<i64>,
    pub free_space_explanation: String,
    pub item_outcomes: Vec<DeletedFileOutcome>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedPersonalRoot {
    pub root_id: String,
    pub volume_id: String,
    pub root_path: String,
    pub label: String,
    pub added_at: String,
    pub is_available: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupOverviewSnapshot {
    pub selected_volume_id: Option<String>,
    pub suggested_user_temp_path: Option<String>,
    pub stale_build_days: u64,
    pub quarantine_vault: QuarantineVaultStatus,
    pub scopes: Vec<CleanupScopeRoot>,
    #[serde(default)]
    pub verified_personal_roots: Vec<VerifiedPersonalRoot>,
    pub quarantine_items: Vec<QuarantineItemRecord>,
    pub latest_batch: Option<CleanupBatchReport>,
    #[serde(default)]
    pub latest_delete_report: Option<PermanentDeleteReport>,
    pub startup_recovery_notice: Option<String>,
    pub runway: Option<RunwayForecast>,
}

/// Pure denylist check preventing drive roots, Windows/system directories, and GRAVITY's own
/// `app_local_data_dir` or Quarantine Vault from ever being added as a cleanup scope root.
pub fn validate_user_scope_path_policy(
    candidate_root: &Path,
    mount_root: &Path,
    app_local_data_dir: &Path,
    active_quarantine_root: &Path,
) -> Result<(), String> {
    let cand_norm = normalize_win_path_key(candidate_root);
    let mount_norm = normalize_win_path_key(mount_root);
    let app_norm = normalize_win_path_key(app_local_data_dir);
    let quar_norm = normalize_win_path_key(active_quarantine_root);

    if cand_norm.is_empty() || cand_norm == mount_norm {
        return Err(
            "Choose a specific folder (such as Temp or a project workspace) rather than an entire drive root.".into(),
        );
    }

    if path_key_overlaps(&cand_norm, &app_norm) {
        return Err(
            "GRAVITY's own application data directory cannot be added as a cleanup target.".into(),
        );
    }

    if path_key_overlaps(&cand_norm, &quar_norm) {
        return Err(
            "The Quarantine Vault folder cannot overlap with a cleanup scan location.".into(),
        );
    }

    let rel_after_mount = strip_root_path_key(&cand_norm, &mount_norm).unwrap_or(&cand_norm);
    let segs: Vec<&str> = rel_after_mount
        .split(['\\', '/'])
        .filter(|s| !s.is_empty())
        .collect();
    let first_seg_lower = segs
        .first()
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    const PROTECTED_TOP_DIRS: &[&str] = &[
        "windows",
        "program files",
        "program files (x86)",
        "programdata",
        "$recycle.bin",
        "system volume information",
        "recovery",
        "perflogs",
        "boot",
        "efi",
        "system",
        "library",
        "applications",
        "cores",
        "bin",
        "sbin",
        "usr",
        "lib",
        "lib32",
        "lib64",
        "libx32",
        "etc",
        "dev",
        "proc",
        "sys",
        "run",
        "snap",
        "root",
        "lost+found",
    ];
    if PROTECTED_TOP_DIRS.contains(&first_seg_lower.as_str()) {
        return Err(format!(
            "Protected operating system directory ('{}') cannot be added to Cleanup.",
            candidate_root.display()
        ));
    }

    // Block `/var` and `/private` except explicit `/var/tmp` and `/private/tmp`
    if first_seg_lower == "var" && segs.get(1).copied() != Some("tmp") {
        return Err(format!(
            "Protected system directory ('{}') cannot be added to Cleanup.",
            candidate_root.display()
        ));
    }
    if first_seg_lower == "private" && segs.get(1).copied() != Some("tmp") {
        return Err(format!(
            "Protected macOS system directory ('{}') cannot be added to Cleanup.",
            candidate_root.display()
        ));
    }

    // Block choosing Users/home or an entire user profile root directly while allowing specific subfolders.
    if matches!(first_seg_lower.as_str(), "users" | "home") && segs.len() <= 2 {
        return Err(
            "Choose a specific subfolder inside your user profile (such as a Temp or workspace folder) rather than the entire user profile root.".into(),
        );
    }

    Ok(())
}

pub fn normalize_win_path_key(p: &Path) -> String {
    normalize_path_key_for_os(p, HostOsFamily::current())
}

pub fn path_key_overlaps(a: &str, b: &str) -> bool {
    path_keys_overlap(a, b)
}

/// Returns `true` iff `target` equals `protected_root` or resides strictly inside `protected_root`.
/// Returns `false` when `target` is an ancestor/parent directory above `protected_root`, allowing
/// the drive scanner to traverse parent directories while excluding GRAVITY's own data directory
/// and Quarantine Vault themselves.
pub fn is_same_or_descendant_path_key(target: &str, protected_root: &str) -> bool {
    is_same_or_descendant_key(target, protected_root)
}

pub fn compute_signed_free_delta(before: Option<u64>, after: Option<u64>) -> Option<i64> {
    let b = before?;
    let a = after?;
    if a >= b {
        let diff = a - b;
        Some(i64::try_from(diff).unwrap_or(i64::MAX))
    } else {
        let diff = b - a;
        Some(-i64::try_from(diff).unwrap_or(i64::MAX))
    }
}

pub fn build_free_space_explanation(
    same_volume_move: bool,
    moved_allocated_bytes: u64,
    source_free_delta_bytes: Option<i64>,
    had_hardlinked_items: bool,
    unit_system: UnitSystem,
) -> String {
    use crate::domain::monitoring::format_bytes_for_unit;

    if moved_allocated_bytes == 0 {
        return "No bytes were moved in this batch.".to_string();
    }

    let moved_str = format_bytes_for_unit(moved_allocated_bytes, unit_system);
    if same_volume_move {
        let measured_note = match source_free_delta_bytes {
            Some(0) => "Windows measured 0 B net free-space change.".to_string(),
            Some(delta) => {
                let abs_str = format_bytes_for_unit(delta.unsigned_abs(), unit_system);
                let sign = if delta > 0 { "+" } else { "-" };
                format!(
                    "Windows measured {sign}{abs_str} free-space change during the batch (reflecting Quarantine manifest/SQLite metadata or concurrent OS activity)."
                )
            }
            None => {
                "Windows volume-wide free space could not be measured for comparison.".to_string()
            }
        };
        return format!(
            "Moved {moved_str} atomically into the Quarantine Vault on the same drive. A same-drive move relocates directory entries on the same volume so items remain restorable in one click, which normally leaves free space unchanged. {measured_note}"
        );
    }

    match source_free_delta_bytes {
        Some(delta) => {
            let abs_str = format_bytes_for_unit(delta.unsigned_abs(), unit_system);
            let delta_label = if delta > 0 {
                format!("+{abs_str}")
            } else if delta < 0 {
                format!("-{abs_str}")
            } else {
                "0 B".to_string()
            };
            let hardlink_note = if had_hardlinked_items {
                " Hardlinked files share clusters with remaining directory entries until every link is removed."
            } else {
                ""
            };
            format!(
                "Moved {moved_str} off the source drive into the Quarantine Vault; Windows measured {delta_label} free-space change on the source drive.{hardlink_note} Shared hardlinks, MFT-resident small files, compression, and concurrent OS writes can make measured free space differ from bytes moved."
            )
        }
        None => format!(
            "Moved {moved_str} into the Quarantine Vault; Windows volume-wide free space could not be measured for comparison."
        ),
    }
}

pub fn build_permanent_delete_space_explanation(
    deleted_files_count: usize,
    deleted_allocated_bytes: u64,
    volume_free_delta_bytes: Option<i64>,
    unit_system: UnitSystem,
) -> String {
    use crate::domain::monitoring::format_bytes_for_unit;

    if deleted_files_count == 0 {
        return "No items were permanently deleted in this batch.".to_string();
    }

    let est_str = format_bytes_for_unit(deleted_allocated_bytes, unit_system);
    match volume_free_delta_bytes {
        Some(delta) => {
            let abs_str = format_bytes_for_unit(delta.unsigned_abs(), unit_system);
            let delta_label = if delta > 0 {
                format!("+{abs_str}")
            } else if delta < 0 {
                format!("-{abs_str}")
            } else {
                "0 B".to_string()
            };
            format!(
                "Permanently deleted {deleted_files_count} verified item(s) with an estimated on-disk size of {est_str}. Windows reported a {delta_label} change in volume free space immediately afterward. GRAVITY shows both figures separately because NTFS MFT-resident small files, compression, metadata allocation, or concurrent background writes on Windows can cause measured free-space changes to differ from individual cluster estimates."
            )
        }
        None => format!(
            "Permanently deleted {deleted_files_count} verified item(s) with an estimated on-disk size of {est_str}. Volume-wide Windows free space could not be measured for before/after comparison."
        ),
    }
}

pub fn build_recycle_bin_space_explanation(
    recycled_count: usize,
    recycled_allocated_bytes: u64,
    volume_free_delta_bytes: Option<i64>,
    unit_system: UnitSystem,
) -> String {
    use crate::domain::monitoring::format_bytes_for_unit;

    if recycled_count == 0 {
        return "No items were moved to the Recycle Bin in this batch.".to_string();
    }

    let est_str = format_bytes_for_unit(recycled_allocated_bytes, unit_system);
    match volume_free_delta_bytes {
        Some(delta) => {
            let abs_str = format_bytes_for_unit(delta.unsigned_abs(), unit_system);
            let delta_label = if delta > 0 {
                format!("+{abs_str}")
            } else if delta < 0 {
                format!("-{abs_str}")
            } else {
                "0 B".to_string()
            };
            format!(
                "Moved {recycled_count} verified item(s) ({est_str} estimated) to the Windows Recycle Bin. Windows reported a {delta_label} free-space change because items in the Recycle Bin stay on the same drive until you empty the Recycle Bin."
            )
        }
        None => format!(
            "Moved {recycled_count} verified item(s) ({est_str} estimated) to the Windows Recycle Bin. Volume-wide Windows free space could not be measured for comparison."
        ),
    }
}

pub fn build_collision_free_restore_path(
    original_path: &Path,
    entry_kind: CleanupEntryKind,
    suffix_tag: &str,
) -> std::path::PathBuf {
    let parent = original_path.parent().unwrap_or_else(|| Path::new(""));
    if entry_kind == CleanupEntryKind::File {
        let stem = original_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "item".to_string());
        if let Some(ext) = original_path
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .filter(|e| !e.is_empty())
        {
            return parent.join(format!("{stem}.gravity-restored-{suffix_tag}.{ext}"));
        }
    }
    let full_name = original_path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "item".to_string());
    parent.join(format!("{full_name}.gravity-restored-{suffix_tag}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descendant_path_key_excludes_protected_root_and_children_while_allowing_parent_traversal() {
        let app_dir = normalize_win_path_key(Path::new(
            r"C:\Users\Alice\AppData\Local\com.gravity.storagedetective",
        ));

        // Ancestors/parents must NOT match so the scanner can traverse down to sibling Temp/CrashDumps.
        for ancestor in [
            r"C:\",
            r"C:\Users",
            r"C:\Users\Alice",
            r"C:\Users\Alice\AppData",
            r"C:\Users\Alice\AppData\Local",
        ] {
            let key = normalize_win_path_key(Path::new(ancestor));
            assert!(
                !is_same_or_descendant_path_key(&key, &app_dir),
                "ancestor '{ancestor}' must remain traversable"
            );
        }

        // Sibling folders (including prefix-similar names) must NOT match.
        for sibling in [
            r"C:\Users\Alice\AppData\Local\Temp",
            r"C:\Users\Alice\AppData\Local\CrashDumps",
            r"C:\Users\Alice\AppData\Local\com.gravity.storagedetective_other",
        ] {
            let key = normalize_win_path_key(Path::new(sibling));
            assert!(
                !is_same_or_descendant_path_key(&key, &app_dir),
                "sibling '{sibling}' must not be excluded as GRAVITY data"
            );
        }

        // GRAVITY's data root itself and every descendant inside it MUST match.
        for protected in [
            r"C:\Users\Alice\AppData\Local\com.gravity.storagedetective",
            r"C:\Users\Alice\AppData\Local\com.gravity.storagedetective\gravity.db",
            r"C:\Users\Alice\AppData\Local\com.gravity.storagedetective\quarantine",
            r"C:\Users\Alice\AppData\Local\com.gravity.storagedetective\quarantine\batch-1\payload",
        ] {
            let key = normalize_win_path_key(Path::new(protected));
            assert!(
                is_same_or_descendant_path_key(&key, &app_dir),
                "protected path '{protected}' must be excluded"
            );
        }
    }
}
