#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

use crate::domain::settings::UnitSystem;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitoredDriveStatus {
    Active,
    Paused,
    Disconnected,
    Unavailable,
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitoredVolumeState {
    pub volume_id: String,
    pub enabled: bool,
    pub display_name: String,
    pub mount_point: String,
    pub drive_letter: Option<String>,
    pub is_removable: bool,
    pub is_stable_id: bool,
    pub status: MonitoredDriveStatus,
    pub last_checked_at: Option<String>,
    pub last_free_bytes: Option<u64>,
    pub last_total_bytes: Option<u64>,
    pub last_error: Option<String>,
    pub last_alert_at: Option<String>,
    pub cooldown_until: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageDropAlert {
    pub alert_id: String,
    pub volume_id: String,
    pub drive_display_name: String,
    pub mount_point_at_alert: String,
    pub detected_at: String,
    pub window_started_at: String,
    pub window_duration_secs: u64,
    pub previous_free_bytes: u64,
    pub current_free_bytes: u64,
    pub dropped_bytes: u64,
    pub total_bytes_at_alert: u64,
    pub threshold_bytes: u64,
    pub acknowledged: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCloseAction {
    /// Hide the main window to the registered Windows system tray icon.
    HideToTray,
    /// Tray icon failed to register while close-to-tray monitoring is active:
    /// minimize to the Windows taskbar instead of hiding so the window stays accessible.
    MinimizeToTaskbar,
    /// Allow the window to close and shut down scanner, monitor, and tray cleanly.
    ExitApplication,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitoringStatusSnapshot {
    pub any_enabled: bool,
    pub enabled_count: usize,
    pub monitoring_paused: bool,
    pub tray_available: bool,
    pub interval_secs: u64,
    pub drop_window_secs: u64,
    pub sudden_drop_threshold_bytes: u64,
    pub alert_cooldown_secs: u64,
    pub desktop_notifications_enabled: bool,
    pub close_to_tray_when_monitoring: bool,
    pub next_check_at: Option<String>,
    pub monitored_volumes: Vec<MonitoredVolumeState>,
    pub recent_alerts: Vec<StorageDropAlert>,
    pub unacknowledged_alert_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenVolumeEventPayload {
    pub volume_id: String,
    pub alert_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayDriveLine {
    pub volume_id: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMenuState {
    pub tooltip: String,
    pub header_line: String,
    pub drive_lines: Vec<TrayDriveLine>,
    pub any_enabled: bool,
    pub is_paused: bool,
    pub latest_unacknowledged_alert: Option<(String, String, String)>, // (volume_id, alert_id, menu_label)
}

/// Computes the active rolling sudden-drop evaluation window in seconds.
/// Defaults to 60 minutes (3,600s), scaling up to `3 * interval_secs` when `interval_secs > 1,200`
/// so 30m and 60m sampling intervals always span at least 3 consecutive intervals.
pub const fn compute_drop_window_secs(interval_secs: u64) -> u64 {
    let three_intervals = interval_secs.saturating_mul(3);
    if three_intervals > 3_600 {
        three_intervals
    } else {
        3_600
    }
}

/// Formats integer byte counts for native Windows notification strings and system tray status lines,
/// matching `src/services/format/bytes.ts` conventions across all three unit systems.
pub fn format_bytes_for_unit(bytes: u64, unit_system: UnitSystem) -> String {
    if bytes == 0 {
        return "0 B".to_string();
    }

    let (base, units): (f64, &[&str]) = match unit_system {
        UnitSystem::WindowsBinary => (1024.0, &["B", "KB", "MB", "GB", "TB", "PB"]),
        UnitSystem::IecBinary => (1024.0, &["B", "KiB", "MiB", "GiB", "TiB", "PiB"]),
        UnitSystem::SiDecimal => (1000.0, &["B", "kB", "MB", "GB", "TB", "PB"]),
    };

    let bytes_f = bytes as f64;
    if bytes_f < base {
        return format!("{bytes} B");
    }

    let mut idx = 0usize;
    let mut val = bytes_f;
    while val >= base && idx + 1 < units.len() {
        val /= base;
        idx += 1;
    }

    format!("{val:.2} {}", units[idx])
}

/// Formats an elapsed duration in seconds into a concise human-readable period
/// (e.g., `"< 1m"`, `"15m"`, `"1h 15m"`, `"2h"`).
pub fn format_period_brief(secs: u64) -> String {
    if secs < 60 {
        return "< 1m".to_string();
    }
    let total_mins = (secs + 30) / 60;
    let hours = total_mins / 60;
    let mins = total_mins % 60;
    match (hours, mins) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_bytes_and_periods_consistently_across_unit_systems() {
        let five_gib = 5 * 1024 * 1024 * 1024u64;
        assert_eq!(
            format_bytes_for_unit(five_gib, UnitSystem::WindowsBinary),
            "5.00 GB"
        );
        assert_eq!(
            format_bytes_for_unit(five_gib, UnitSystem::IecBinary),
            "5.00 GiB"
        );
        assert_eq!(
            format_bytes_for_unit(five_gib, UnitSystem::SiDecimal),
            "5.37 GB"
        );
        assert_eq!(format_bytes_for_unit(0, UnitSystem::WindowsBinary), "0 B");
        assert_eq!(
            format_bytes_for_unit(512, UnitSystem::WindowsBinary),
            "512 B"
        );

        assert_eq!(format_period_brief(25), "< 1m");
        assert_eq!(format_period_brief(900), "15m");
        assert_eq!(format_period_brief(3_600), "1h");
        assert_eq!(format_period_brief(4_500), "1h 15m");
    }
}
