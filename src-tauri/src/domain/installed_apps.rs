#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// Category of an eligible uninstallable software entry discovered on Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstalledEntryKind {
    WindowsApp,
    ManagedGame,
}

/// Identified launcher or Windows installer provider for an installed app or game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppLauncherKind {
    #[serde(alias = "windows_settings")]
    WindowsApp,
    Xbox,
    Steam,
    EpicGames,
    GogGalaxy,
    EaApp,
    UbisoftConnect,
    BattleNet,
    RiotClient,
}

impl AppLauncherKind {
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::WindowsApp => "Windows App",
            Self::Xbox => "Xbox",
            Self::Steam => "Steam",
            Self::EpicGames => "Epic Games",
            Self::GogGalaxy => "GOG Galaxy",
            Self::EaApp => "EA app",
            Self::UbisoftConnect => "Ubisoft Connect",
            Self::BattleNet => "Battle.net",
            Self::RiotClient => "Riot Client",
        }
    }

    pub const fn action_label(self) -> &'static str {
        match self {
            Self::WindowsApp => "Uninstall",
            Self::Xbox => "Uninstall",
            Self::Steam => "Uninstall through Steam",
            Self::EpicGames => "Uninstall",
            Self::GogGalaxy => "Uninstall",
            Self::EaApp => "Uninstall",
            Self::UbisoftConnect => "Uninstall",
            Self::BattleNet => "Uninstall",
            Self::RiotClient => "Uninstall",
        }
    }
}

/// Direct verified uninstall route resolved strictly by the Rust backend from a typed `app_id`.
/// Generic Windows Settings handoffs are intentionally excluded; every actionable route invokes
/// either a validated official uninstaller/MSI/Windows PackageManager API or a vetted launcher
/// uninstall route. Entries lacking a verified route receive `UnsupportedRoute`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UninstallRouteKind {
    /// Invokes `%SystemRoot%\System32\msiexec.exe /X {GUID}` directly with a validated product GUID.
    MsiUninstall,
    /// Invokes a strictly parsed, non-shell, containment-verified vendor uninstaller `.exe` directly.
    VerifiedVendorUninstaller,
    /// Invokes Valve's official `steam://uninstall/<numeric_appid>` dialog via verified `steam.exe`.
    SteamUninstall,
    /// Retained for schema compatibility only; disabled on Windows because WinRT
    /// `PackageManager::RemovePackageAsync` deletes local package `ApplicationData` and restricts
    /// `PreserveApplicationData` to development-mode packages, preventing verified save preservation.
    XboxPackageManager,
    /// No verified direct uninstall route exists for this provider or entry; Uninstall stays disabled
    /// and GRAVITY explains why.
    UnsupportedRoute,
}

impl UninstallRouteKind {
    pub const fn is_supported(self) -> bool {
        !matches!(self, Self::UnsupportedRoute | Self::XboxPackageManager)
    }

    pub const fn summary_label(self) -> &'static str {
        match self {
            Self::MsiUninstall => "Windows Installer (MSI)",
            Self::VerifiedVendorUninstaller => "Official app uninstaller",
            Self::SteamUninstall => "Steam uninstall dialog",
            Self::XboxPackageManager => "Windows Package Manager (Xbox / Store)",
            Self::UnsupportedRoute => "Uninstall unavailable",
        }
    }
}

/// One verified Windows application or managed game surfaced in `Files > Apps & games` and
/// matched in Storage Explorer detail/context actions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledAppEntry {
    pub app_id: String,
    pub display_name: String,
    pub publisher: Option<String>,
    pub display_version: Option<String>,
    pub kind: InstalledEntryKind,
    pub launcher: AppLauncherKind,
    pub launcher_display_name: String,
    pub action_label: String,
    pub route_kind: UninstallRouteKind,
    pub route_summary: String,
    pub can_uninstall: bool,
    pub uninstall_unavailable_reason: Option<String>,
    pub launcher_available: bool,
    pub handoff_instructions: String,
    pub install_location: Option<String>,
    pub volume_id: Option<String>,
    pub drive_label: Option<String>,
    pub launcher_drive_label: Option<String>,
    pub estimated_on_disk_bytes: Option<u64>,
    pub size_scan_id: Option<String>,
    pub stable_external_id: Option<String>,
    pub location_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledAppsDiscoveryResponse {
    pub supported: bool,
    pub unsupported_reason: Option<String>,
    pub generated_at: String,
    pub entries: Vec<InstalledAppEntry>,
    pub protected_or_filtered_count: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UninstallSessionStatus {
    RunningUninstaller,
    AwaitingReturn,
    HandoffFailed,
    Rescanning,
    Measured,
    MeasurementIncomplete,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UninstallCompletionVerification {
    NoLongerDetected,
    StillDetected,
    Unverified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementIssueKind {
    VolumeDisconnected,
    VolumeIdentityChanged,
    UnstableVolumeIdentity,
    CapacityUnavailable,
    ScanFailed,
    ScanCancelled,
    ScanBusy,
    NoTrackedVolume,
}

/// Fresh OS-reported volume baseline captured immediately before starting the official uninstaller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstallBaselineSnapshot {
    pub volume_id: String,
    /// True only when Windows reported a stable volume identity (GUID or serial, never a `mount:` fallback).
    pub is_stable_volume_id: bool,
    pub mount_point_at_start: String,
    pub drive_label: String,
    pub captured_at: String,
    pub free_bytes_before: Option<u64>,
    pub total_bytes_before: Option<u64>,
    pub baseline_unavailable_reason: Option<String>,
    /// Separate scan-based estimate of the verified install directory (never mixed with OS free bytes).
    pub app_estimated_on_disk_bytes: Option<u64>,
}

/// Fresh OS-reported volume free-space delta measured after the verified post-uninstall scan completes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstallSpaceMeasurement {
    pub measured_at: String,
    pub rescan_scan_id: Option<String>,
    pub rescan_was_partial: bool,
    pub rescan_coverage_note: Option<String>,
    pub volume_id: String,
    pub mount_point_at_finish: String,
    pub free_bytes_before: u64,
    pub free_bytes_after: u64,
    pub free_space_delta_bytes: i64,
    pub total_bytes_after: u64,
    pub completion_verification: UninstallCompletionVerification,
    pub verification_label: String,
    pub local_presence_note: String,
    pub other_activity_note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UninstallTrackingSession {
    pub session_id: String,
    pub app_id: String,
    pub display_name: String,
    pub launcher: AppLauncherKind,
    pub launcher_display_name: String,
    pub action_label: String,
    pub route_kind: UninstallRouteKind,
    pub route_summary: String,
    pub handoff_instructions: String,
    pub install_location: Option<String>,
    pub status: UninstallSessionStatus,
    pub handoff_launched: bool,
    pub handoff_error: Option<String>,
    pub uninstaller_exited: bool,
    pub uninstaller_exit_code: Option<i32>,
    pub verification_state: UninstallCompletionVerification,
    pub verification_message: Option<String>,
    pub baseline: Option<UninstallBaselineSnapshot>,
    pub measurement: Option<UninstallSpaceMeasurement>,
    pub issue_kind: Option<MeasurementIssueKind>,
    pub issue_message: Option<String>,
    pub retryable: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartUninstallHandoffRequest {
    pub app_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryUninstallHandoffRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BindUninstallRescanRequest {
    pub session_id: String,
    pub scan_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompleteUninstallMeasurementRequest {
    pub session_id: String,
    #[serde(default)]
    pub rescan_scan_id: Option<String>,
    #[serde(default)]
    pub scan_outcome: Option<String>,
    #[serde(default)]
    pub scan_error_message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelUninstallSessionRequest {
    pub session_id: String,
}

/// Computes the signed free-space change `after - before` in bytes without overflow.
pub fn compute_signed_free_space_delta(free_before: u64, free_after: u64) -> i64 {
    let diff = i128::from(free_after) - i128::from(free_before);
    diff.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

/// Validates a strict Windows MSI product code GUID `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}`.
pub fn is_valid_msi_product_guid(raw: &str) -> bool {
    let s = raw.trim();
    let b = s.as_bytes();
    if b.len() != 38 || b[0] != b'{' || b[37] != b'}' {
        return false;
    }
    for (idx, &ch) in b[1..37].iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if ch != b'-' {
                return false;
            }
        } else if !ch.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

/// Validates a strict Windows AppX/MSIX `PackageFullName` (`<Name>_<Version>_<Arch>_<ResourceId>_<PublisherId>`).
pub fn is_valid_appx_package_full_name(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() || s.len() > 160 || s.chars().any(char::is_control) {
        return false;
    }
    if !s
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return false;
    }
    let parts: Vec<&str> = s.split('_').collect();
    if parts.len() != 5 {
        return false;
    }
    let name = parts[0];
    let version = parts[1];
    let arch = parts[2];
    let publisher_id = parts[4];
    if name.len() < 3 || publisher_id.len() != 13 {
        return false;
    }
    if !version
        .split('.')
        .all(|seg| !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    matches!(
        arch.to_ascii_lowercase().as_str(),
        "x64" | "x86" | "arm64" | "arm" | "neutral"
    )
}

/// Builds a strictly allowlisted direct launcher uninstall URI (`steam://uninstall/<numeric_appid>` only).
/// Generic Windows Settings URIs (`ms-settings:`) are intentionally disallowed.
pub fn build_allowlisted_handoff_uri(
    route_kind: UninstallRouteKind,
    steam_app_id: Option<&str>,
) -> Option<String> {
    match route_kind {
        UninstallRouteKind::SteamUninstall => {
            let raw = steam_app_id?.trim();
            if raw.is_empty()
                || raw.len() > 10
                || !raw.bytes().all(|b| b.is_ascii_digit())
                || raw.parse::<u32>().ok().filter(|&n| n > 0).is_none()
            {
                return None;
            }
            Some(format!("steam://uninstall/{raw}"))
        }
        UninstallRouteKind::MsiUninstall
        | UninstallRouteKind::VerifiedVendorUninstaller
        | UninstallRouteKind::XboxPackageManager
        | UninstallRouteKind::UnsupportedRoute => None,
    }
}

/// Defense-in-depth allowlist for OS protocol URIs: strictly `steam://uninstall/<numeric_appid>` only.
pub fn is_allowlisted_handoff_uri(uri: &str) -> bool {
    if let Some(rest) = uri.strip_prefix("steam://uninstall/") {
        return !rest.is_empty()
            && rest.len() <= 10
            && rest.bytes().all(|b| b.is_ascii_digit())
            && rest.parse::<u32>().ok().filter(|&n| n > 0).is_some();
    }
    false
}
