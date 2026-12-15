use serde::{Deserialize, Serialize};

use crate::domain::platform::HostOsFamily;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StableIdKind {
    VolumeGuid,
    VolumeSerial,
    MountFallback,
}

impl StableIdKind {
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::VolumeGuid => "volume_guid",
            Self::VolumeSerial => "volume_serial",
            Self::MountFallback => "mount_fallback",
        }
    }

    pub const fn is_stable(self) -> bool {
        matches!(self, Self::VolumeGuid | Self::VolumeSerial)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriveType {
    Fixed,
    Removable,
    Ramdisk,
    Other,
}

impl DriveType {
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::Fixed => "fixed",
            Self::Removable => "removable",
            Self::Ramdisk => "ramdisk",
            Self::Other => "other",
        }
    }

    pub const fn default_label(self) -> &'static str {
        match self {
            Self::Fixed => "Local Disk",
            Self::Removable => "Removable Disk",
            Self::Ramdisk => "RAM Disk",
            Self::Other => "Local Volume",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VolumeStatus {
    Ready,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnavailableReason {
    MediaNotPresent,
    AccessDenied,
    Locked,
    Disconnected,
    UnreliableVolumeTotal,
    IoError,
}

impl UnavailableReason {
    pub const fn user_message(self) -> &'static str {
        self.user_message_for_os(HostOsFamily::current())
    }

    pub const fn user_message_for_os(self, os_family: HostOsFamily) -> &'static str {
        match (self, os_family) {
            (Self::MediaNotPresent, _) => "No media is currently inserted in this removable drive.",
            (Self::AccessDenied, HostOsFamily::Windows) => {
                "Windows denied read access to this volume under current user permissions."
            }
            (Self::AccessDenied, HostOsFamily::Macos) => {
                "macOS denied read access to this volume under current user permissions."
            }
            (Self::AccessDenied, HostOsFamily::Linux) => {
                "Linux denied read access to this volume under current user permissions."
            }
            (Self::Locked, HostOsFamily::Windows) => {
                "This volume is encrypted or locked (for example, BitLocker)."
            }
            (Self::Locked, HostOsFamily::Macos) => {
                "This volume is encrypted or locked (for example, FileVault or APFS encryption)."
            }
            (Self::Locked, HostOsFamily::Linux) => {
                "This volume is encrypted or locked (for example, LUKS / dm-crypt)."
            }
            (Self::Disconnected, _) => "This volume was disconnected or unmounted.",
            (Self::UnreliableVolumeTotal, HostOsFamily::Windows) => {
                "Windows could not provide a reliable volume-wide total capacity under standard user privileges (caller total is quota-limited or unverified)."
            }
            (Self::UnreliableVolumeTotal, HostOsFamily::Macos) => {
                "macOS could not provide a reliable volume-wide total capacity for this mount."
            }
            (Self::UnreliableVolumeTotal, HostOsFamily::Linux) => {
                "The filesystem did not report a reliable volume-wide total capacity."
            }
            (Self::IoError, HostOsFamily::Windows) => {
                "Windows could not read capacity metadata from this volume."
            }
            (Self::IoError, HostOsFamily::Macos) => {
                "macOS could not read capacity metadata from this volume."
            }
            (Self::IoError, HostOsFamily::Linux) => {
                "Linux could not read capacity metadata from this volume."
            }
        }
    }
}

/// Consistent volume-wide capacity metrics paired with distinct caller-available free space.
///
/// - `total_bytes`: Reliable volume-wide total capacity (`ActualTotalAllocationUnits * unit_bytes`).
/// - `free_bytes`: Reliable volume-wide free space (`ActualAvailableAllocationUnits * unit_bytes`).
/// - `used_bytes`: Volume-wide used space (`total_bytes - free_bytes`).
/// - `available_free_bytes`: Distinct free space available to the current Windows user,
///   accounting for per-user disk quotas (`CallerAvailableAllocationUnits * unit_bytes`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeCapacity {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub available_free_bytes: u64,
    pub percent_used: f64,
    pub has_quota_restriction: bool,
}

/// Raw space counters returned by Windows volume space APIs prior to consistency validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawVolumeSpace {
    /// From Win32 `GetDiskSpaceInformationW` (`DISK_SPACE_INFORMATION`, Windows 10 1809+ / Windows 11),
    /// which separates volume-wide (`Actual*`) allocation units from quota-limited (`Caller*`) units.
    DiskSpaceInfo {
        actual_total_units: u64,
        actual_available_units: u64,
        caller_total_units: u64,
        caller_available_units: u64,
        sectors_per_unit: u32,
        bytes_per_sector: u32,
    },
    /// Fallback from Win32 `GetDiskFreeSpaceExW` when `GetDiskSpaceInformationW` is unavailable.
    /// Because `lpTotalNumberOfBytes` (`caller_total_bytes`) can be capped by per-user quotas while
    /// `lpTotalNumberOfFreeBytes` (`volume_free_bytes`) is volume-wide, this fallback is accepted
    /// only when the filesystem is confirmed not to support per-user quotas and counters are consistent.
    FreeSpaceExFallback {
        caller_total_bytes: u64,
        volume_free_bytes: u64,
        caller_available_free_bytes: u64,
        filesystem_supports_quotas: Option<bool>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnreliableVolumeTotalError {
    pub caller_available_free_bytes: Option<u64>,
}

/// Computes consistent volume-wide capacity metrics when both `volume_total_bytes` and
/// `volume_free_bytes` are known to be true volume-wide measurements.
///
/// Returns `None` if `volume_total_bytes == 0` or `volume_free_bytes > volume_total_bytes`
/// rather than clamping mismatched counters.
pub fn compute_volume_wide_capacity(
    volume_total_bytes: u64,
    volume_free_bytes: u64,
    caller_available_free_bytes: u64,
    caller_total_bytes: Option<u64>,
) -> Option<VolumeCapacity> {
    if volume_total_bytes == 0 || volume_free_bytes > volume_total_bytes {
        return None;
    }

    let used_bytes = volume_total_bytes - volume_free_bytes;
    let raw_pct = (used_bytes as f64 / volume_total_bytes as f64) * 100.0;
    let percent_used = (raw_pct.clamp(0.0, 100.0) * 100.0).round() / 100.0;

    let quota_limits_total = caller_total_bytes
        .map(|ct| ct < volume_total_bytes)
        .unwrap_or(false);
    let has_quota_restriction =
        caller_available_free_bytes < volume_free_bytes || quota_limits_total;

    Some(VolumeCapacity {
        total_bytes: volume_total_bytes,
        used_bytes,
        free_bytes: volume_free_bytes,
        available_free_bytes: caller_available_free_bytes,
        percent_used,
        has_quota_restriction,
    })
}

/// Validates and resolves raw Windows space counters into consistent volume-wide metrics,
/// or returns `Err(UnreliableVolumeTotalError)` if Windows could not supply a reliable
/// volume-wide total under standard user privileges.
pub fn resolve_volume_capacity(
    raw: RawVolumeSpace,
) -> Result<VolumeCapacity, UnreliableVolumeTotalError> {
    match raw {
        RawVolumeSpace::DiskSpaceInfo {
            actual_total_units,
            actual_available_units,
            caller_total_units,
            caller_available_units,
            sectors_per_unit,
            bytes_per_sector,
        } => {
            let unit_bytes = u64::from(sectors_per_unit)
                .checked_mul(u64::from(bytes_per_sector))
                .filter(|&u| u > 0)
                .ok_or(UnreliableVolumeTotalError {
                    caller_available_free_bytes: None,
                })?;

            let caller_available_free_bytes = caller_available_units.checked_mul(unit_bytes);
            let volume_total_bytes =
                actual_total_units
                    .checked_mul(unit_bytes)
                    .ok_or(UnreliableVolumeTotalError {
                        caller_available_free_bytes,
                    })?;
            let volume_free_bytes = actual_available_units.checked_mul(unit_bytes).ok_or(
                UnreliableVolumeTotalError {
                    caller_available_free_bytes,
                },
            )?;
            let caller_total_bytes = caller_total_units.checked_mul(unit_bytes);
            let caller_avail = caller_available_free_bytes.ok_or(UnreliableVolumeTotalError {
                caller_available_free_bytes: None,
            })?;

            compute_volume_wide_capacity(
                volume_total_bytes,
                volume_free_bytes,
                caller_avail,
                caller_total_bytes,
            )
            .ok_or(UnreliableVolumeTotalError {
                caller_available_free_bytes: Some(caller_avail),
            })
        }

        RawVolumeSpace::FreeSpaceExFallback {
            caller_total_bytes,
            volume_free_bytes,
            caller_available_free_bytes,
            filesystem_supports_quotas,
        } => {
            // In GetDiskFreeSpaceExW, `caller_total_bytes` (`lpTotalNumberOfBytes`) may be quota-capped
            // while `volume_free_bytes` (`lpTotalNumberOfFreeBytes`) is volume-wide.
            // Never combine them if:
            //   1. `caller_total_bytes < volume_free_bytes` (quota total smaller than volume-wide free),
            //   2. `caller_available_free_bytes != volume_free_bytes` (active per-user quota detected), or
            //   3. The filesystem supports quotas (or quota capability is unknown), so `caller_total_bytes`
            //      cannot be verified as unrestricted volume-wide capacity.
            if caller_total_bytes == 0
                || caller_total_bytes < volume_free_bytes
                || caller_available_free_bytes != volume_free_bytes
                || filesystem_supports_quotas != Some(false)
            {
                return Err(UnreliableVolumeTotalError {
                    caller_available_free_bytes: Some(caller_available_free_bytes),
                });
            }

            compute_volume_wide_capacity(
                caller_total_bytes,
                volume_free_bytes,
                caller_available_free_bytes,
                Some(caller_total_bytes),
            )
            .ok_or(UnreliableVolumeTotalError {
                caller_available_free_bytes: Some(caller_available_free_bytes),
            })
        }
    }
}

/// Normalizes a Windows volume GUID path such as `\\?\Volume{abcd-1234}\`
/// into a canonical, case-insensitive identifier `vol:{abcd-1234}`.
pub fn normalize_volume_guid(raw_guid_path: &str) -> Option<String> {
    let trimmed = raw_guid_path.trim().trim_end_matches('\\');
    let lower = trimmed.to_ascii_lowercase();
    let start = lower.find('{')?;
    let end = lower.rfind('}')?;
    if end <= start + 1 {
        return None;
    }
    let inner = &lower[start..=end];
    Some(format!("vol:{inner}"))
}

pub fn format_display_name(
    label: Option<&str>,
    drive_letter: Option<&str>,
    drive_type: DriveType,
) -> String {
    let base_label = label
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| drive_type.default_label());

    match drive_letter {
        Some(letter) if !letter.is_empty() => format!("{base_label} ({letter}:)"),
        _ => base_label.to_string(),
    }
}

/// Formats a clear, unambiguous display name for POSIX/macOS volumes that carry mount paths
/// rather than Windows drive letters.
pub fn format_unix_volume_display_name(
    label: Option<&str>,
    mount_point: &str,
    drive_type: DriveType,
    os_family: HostOsFamily,
) -> String {
    let clean_mount = if mount_point.trim() == "/" {
        "/"
    } else {
        mount_point.trim().trim_end_matches('/')
    };
    let clean_label = label.map(str::trim).filter(|s| !s.is_empty());

    match (clean_label, clean_mount) {
        (Some(lbl), "/") => format!("{lbl} (/)"),
        (None, "/") => match os_family {
            HostOsFamily::Macos => "Macintosh HD (/)".to_string(),
            _ => "System Root (/)".to_string(),
        },
        (Some(lbl), mnt) => format!("{lbl} ({mnt})"),
        (None, "/home") => "Home (/home)".to_string(),
        (None, mnt) => {
            let leaf = mnt.rsplit('/').next().unwrap_or("");
            if !leaf.is_empty()
                && (mnt.starts_with("/Volumes/")
                    || mnt.starts_with("/media/")
                    || mnt.starts_with("/run/media/")
                    || mnt.starts_with("/mnt/"))
            {
                format!("{leaf} ({mnt})")
            } else {
                format!("{} ({mnt})", drive_type.default_label())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeInfo {
    pub volume_id: String,
    pub stable_id_kind: StableIdKind,
    pub is_stable_id: bool,
    pub drive_letter: Option<String>,
    pub mount_point: String,
    pub label: Option<String>,
    pub display_name: String,
    pub file_system: Option<String>,
    pub drive_type: DriveType,
    pub is_removable: bool,
    pub status: VolumeStatus,
    pub capacity: Option<VolumeCapacity>,
    pub caller_available_free_bytes: Option<u64>,
    pub unavailable_reason: Option<UnavailableReason>,
    pub status_message: Option<String>,
    pub observed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity_note: Option<String>,
    /// Per-volume case-sensitivity reported natively (`pathconf(_PC_CASE_SENSITIVE)` on macOS,
    /// filesystem semantics on Linux, `false` on Windows). When `Some(true)` (including
    /// case-sensitive APFS volumes on macOS), path keys preserve exact case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_case_sensitive: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HistoryRange {
    #[serde(rename = "24h")]
    Hours24,
    #[serde(rename = "7d")]
    Days7,
    #[serde(rename = "30d")]
    Days30,
    #[serde(rename = "all")]
    All,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeObservation {
    pub id: i64,
    pub volume_id: String,
    pub observed_at: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub available_free_bytes: u64,
    pub source: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_standard_volume_wide_capacity_accurately() {
        let cap = compute_volume_wide_capacity(
            255_250_657_280,
            57_020_395_520,
            57_020_395_520,
            Some(255_250_657_280),
        )
        .expect("valid volume-wide capacity");
        assert_eq!(cap.total_bytes, 255_250_657_280);
        assert_eq!(cap.free_bytes, 57_020_395_520);
        assert_eq!(cap.used_bytes, 198_230_261_760);
        assert_eq!(cap.available_free_bytes, 57_020_395_520);
        assert_eq!(cap.percent_used, 77.66);
        assert!(!cap.has_quota_restriction);
    }

    #[test]
    fn resolves_consistent_volume_wide_metrics_when_quota_total_smaller_than_volume_free() {
        // 1 TiB physical volume (4096-byte clusters), 600 GiB volume-wide free,
        // 100 GiB per-user quota limit (smaller than 600 GiB volume-wide free!),
        // 80 GiB remaining in user's quota.
        let gib_clusters = |gib: u64| (gib * 1024 * 1024 * 1024) / 4096;

        let cap = resolve_volume_capacity(RawVolumeSpace::DiskSpaceInfo {
            actual_total_units: gib_clusters(1000),
            actual_available_units: gib_clusters(600),
            caller_total_units: gib_clusters(100),
            caller_available_units: gib_clusters(80),
            sectors_per_unit: 8,
            bytes_per_sector: 512,
        })
        .expect("GetDiskSpaceInformationW provides reliable ActualTotal");

        let gib = 1024_u64.pow(3);
        assert_eq!(cap.total_bytes, 1000 * gib);
        assert_eq!(cap.free_bytes, 600 * gib);
        assert_eq!(cap.used_bytes, 400 * gib);
        assert_eq!(cap.available_free_bytes, 80 * gib);
        assert_eq!(cap.percent_used, 40.0);
        assert!(cap.has_quota_restriction);
    }

    #[test]
    fn regression_marks_unavailable_when_quota_limited_total_is_smaller_than_volume_wide_free() {
        // Regression test: GetDiskFreeSpaceExW returns a quota-limited lpTotalNumberOfBytes (100 GB)
        // alongside a larger volume-wide lpTotalNumberOfFreeBytes (600 GB) and caller free (80 GB).
        // GRAVITY must NOT clamp or combine these mismatched counters; it must report an unreliable
        // volume-wide total while preserving the caller-available free space (80 GB).
        let fallback_ntfs = RawVolumeSpace::FreeSpaceExFallback {
            caller_total_bytes: 100_000_000_000,
            volume_free_bytes: 600_000_000_000,
            caller_available_free_bytes: 80_000_000_000,
            filesystem_supports_quotas: Some(true),
        };
        let err = resolve_volume_capacity(fallback_ntfs)
            .expect_err("must reject quota-limited total smaller than volume-wide free");
        assert_eq!(err.caller_available_free_bytes, Some(80_000_000_000));

        // Even if a driver misreported filesystem_supports_quotas = false, `caller_total < volume_free`
        // must still be rejected rather than clamped.
        let fallback_inconsistent = RawVolumeSpace::FreeSpaceExFallback {
            caller_total_bytes: 100_000_000_000,
            volume_free_bytes: 600_000_000_000,
            caller_available_free_bytes: 80_000_000_000,
            filesystem_supports_quotas: Some(false),
        };
        assert!(resolve_volume_capacity(fallback_inconsistent).is_err());
    }

    #[test]
    fn rejects_fallback_when_quota_active_or_quota_capable_even_if_total_exceeds_free() {
        // Quota limit 500 GB >= volume-wide free 400 GB, caller free 100 GB:
        // Combining 500 GB (quota limit) - 400 GB (volume free) = 100 GB used would be wrong.
        let active_quota = RawVolumeSpace::FreeSpaceExFallback {
            caller_total_bytes: 500_000_000_000,
            volume_free_bytes: 400_000_000_000,
            caller_available_free_bytes: 100_000_000_000,
            filesystem_supports_quotas: Some(true),
        };
        let err = resolve_volume_capacity(active_quota).expect_err("must reject mixed scopes");
        assert_eq!(err.caller_available_free_bytes, Some(100_000_000_000));

        // Non-quota filesystem (e.g. FAT32/exFAT where FILE_VOLUME_QUOTAS == 0) with matching free bytes succeeds
        let fat32_fallback = RawVolumeSpace::FreeSpaceExFallback {
            caller_total_bytes: 64_000_000_000,
            volume_free_bytes: 24_000_000_000,
            caller_available_free_bytes: 24_000_000_000,
            filesystem_supports_quotas: Some(false),
        };
        let ok = resolve_volume_capacity(fat32_fallback).expect("FAT32 fallback valid");
        assert_eq!(ok.total_bytes, 64_000_000_000);
        assert_eq!(ok.used_bytes, 40_000_000_000);
        assert_eq!(ok.free_bytes, 24_000_000_000);
        assert!(!ok.has_quota_restriction);
    }

    #[test]
    fn rejects_zero_and_inverted_volume_wide_counts_without_clamping() {
        assert!(compute_volume_wide_capacity(0, 0, 0, None).is_none());
        assert!(compute_volume_wide_capacity(100, 250, 100, None).is_none());
    }

    #[test]
    fn normalizes_windows_volume_guid_paths() {
        let raw = r"\\?\Volume{4F8E2B10-91AC-4D22-8F10-001122334455}\";
        assert_eq!(
            normalize_volume_guid(raw),
            Some("vol:{4f8e2b10-91ac-4d22-8f10-001122334455}".to_string())
        );
        assert_eq!(normalize_volume_guid("invalid"), None);
    }
}
