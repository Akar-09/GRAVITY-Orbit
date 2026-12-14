use serde::{Deserialize, Serialize};

pub const MAX_SKIPPED_SAMPLES: usize = 50;
pub const MAX_TOP_ROOT_ENTRIES: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanOutcome {
    Completed,
    Partial,
    Cancelled,
    Failed,
}

impl ScanOutcome {
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Partial => "partial",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }

    pub fn from_db_str(raw: &str) -> Option<Self> {
        match raw {
            "completed" => Some(Self::Completed),
            "partial" => Some(Self::Partial),
            "cancelled" => Some(Self::Cancelled),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    pub const fn to_phase_status(self) -> ScanPhaseStatus {
        match self {
            Self::Completed => ScanPhaseStatus::Completed,
            Self::Partial => ScanPhaseStatus::Partial,
            Self::Cancelled => ScanPhaseStatus::Cancelled,
            Self::Failed => ScanPhaseStatus::Failed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanPhaseStatus {
    Running,
    Cancelling,
    Completed,
    Partial,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    AccessDenied,
    JunctionOrMountPoint,
    Symlink,
    OtherReparse,
    IoError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RootEntryKind {
    Directory,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EstimateComparisonRelation {
    HigherThanWindows,
    LowerThanWindows,
    EqualToWindows,
    WindowsUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EstimateVsWindowsComparison {
    pub relation: EstimateComparisonRelation,
    pub difference_bytes: Option<u64>,
}

/// Compares the scanner's estimated on-disk size against Windows' volume-wide used space
/// captured at scan time without assuming one figure is a subset of the other.
pub const fn compare_estimate_with_windows_used(
    estimated_on_disk_bytes: u64,
    windows_used_bytes_at_scan: Option<u64>,
) -> EstimateVsWindowsComparison {
    let Some(windows_used) = windows_used_bytes_at_scan else {
        return EstimateVsWindowsComparison {
            relation: EstimateComparisonRelation::WindowsUnavailable,
            difference_bytes: None,
        };
    };

    if estimated_on_disk_bytes > windows_used {
        EstimateVsWindowsComparison {
            relation: EstimateComparisonRelation::HigherThanWindows,
            difference_bytes: Some(estimated_on_disk_bytes - windows_used),
        }
    } else if estimated_on_disk_bytes < windows_used {
        EstimateVsWindowsComparison {
            relation: EstimateComparisonRelation::LowerThanWindows,
            difference_bytes: Some(windows_used - estimated_on_disk_bytes),
        }
    } else {
        EstimateVsWindowsComparison {
            relation: EstimateComparisonRelation::EqualToWindows,
            difference_bytes: Some(0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedEntrySample {
    pub path: String,
    pub reason: SkipReason,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RootEntrySummary {
    pub name: String,
    pub relative_path: String,
    pub kind: RootEntryKind,
    /// Estimated on-disk size in bytes for this root-level folder or file.
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub files_count: u64,
    pub folders_count: u64,
    pub skipped_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanSummary {
    pub scan_id: String,
    pub volume_id: String,
    pub mount_point_at_scan: String,
    pub started_at: String,
    pub finished_at: String,
    pub duration_ms: u64,
    pub outcome: ScanOutcome,
    pub failure_reason: Option<String>,
    #[serde(default)]
    pub has_nested_tree: bool,
    /// Populated when a completed/partial scan remains available in Storage Explorer,
    /// but saving its historical snapshot was skipped to respect snapshot byte/count budgets.
    #[serde(default)]
    pub snapshot_skipped_reason: Option<String>,
    pub files_count: u64,
    pub folders_count: u64,
    pub scanned_logical_bytes: u64,
    /// Estimated on-disk size in bytes across all scanned entries.
    pub scanned_allocated_bytes: u64,
    pub volume_total_bytes_at_scan: Option<u64>,
    /// Windows volume-wide used space captured at scan time, if available.
    pub volume_used_bytes_at_scan: Option<u64>,
    /// Windows volume-wide free space captured at scan time, if available.
    #[serde(default)]
    pub volume_free_bytes_at_scan: Option<u64>,
    /// Free space available to the calling user at scan time, if available.
    #[serde(default)]
    pub caller_available_free_bytes_at_scan: Option<u64>,
    pub windows_comparison: EstimateVsWindowsComparison,
    pub skipped_access_denied_count: u64,
    pub skipped_reparse_count: u64,
    pub skipped_io_error_count: u64,
    pub vanished_during_scan_count: u64,
    pub top_entries: Vec<RootEntrySummary>,
    pub skipped_samples: Vec<SkippedEntrySample>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgressEvent {
    pub scan_id: String,
    pub volume_id: String,
    pub mount_point: String,
    pub status: ScanPhaseStatus,
    pub started_at: String,
    pub elapsed_ms: u64,
    pub files_count: u64,
    pub folders_count: u64,
    pub scanned_logical_bytes: u64,
    pub scanned_allocated_bytes: u64,
    pub skipped_total_count: u64,
    pub current_path_sample: Option<String>,
    pub finished_summary: Option<ScanSummary>,
}

/// Rounds a non-zero logical file size up to the volume's allocation cluster size (`unit_bytes`).
/// Zero-byte files occupy zero data clusters on Windows filesystems.
pub const fn align_to_cluster_bytes(logical_bytes: u64, cluster_bytes: u64) -> u64 {
    if logical_bytes == 0 || cluster_bytes <= 1 {
        return logical_bytes;
    }
    let rem = logical_bytes % cluster_bytes;
    if rem == 0 {
        logical_bytes
    } else {
        logical_bytes.saturating_add(cluster_bytes - rem)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns_standard_file_sizes_to_cluster_boundaries() {
        assert_eq!(align_to_cluster_bytes(0, 4096), 0);
        assert_eq!(align_to_cluster_bytes(1, 4096), 4096);
        assert_eq!(align_to_cluster_bytes(4096, 4096), 4096);
        assert_eq!(align_to_cluster_bytes(4097, 4096), 8192);
        assert_eq!(align_to_cluster_bytes(10_000, 4096), 12_288);
    }

    #[test]
    fn compares_estimate_above_below_equal_and_unavailable_windows_used_space() {
        let lower = compare_estimate_with_windows_used(173_946_175_488, Some(198_230_261_760));
        assert_eq!(lower.relation, EstimateComparisonRelation::LowerThanWindows);
        assert_eq!(lower.difference_bytes, Some(24_284_086_272));

        let higher = compare_estimate_with_windows_used(214_748_364_800, Some(198_230_261_760));
        assert_eq!(
            higher.relation,
            EstimateComparisonRelation::HigherThanWindows
        );
        assert_eq!(higher.difference_bytes, Some(16_518_103_040));

        let equal = compare_estimate_with_windows_used(100_000_000, Some(100_000_000));
        assert_eq!(equal.relation, EstimateComparisonRelation::EqualToWindows);
        assert_eq!(equal.difference_bytes, Some(0));

        let unavailable = compare_estimate_with_windows_used(173_946_175_488, None);
        assert_eq!(
            unavailable.relation,
            EstimateComparisonRelation::WindowsUnavailable
        );
        assert_eq!(unavailable.difference_bytes, None);
    }
}
