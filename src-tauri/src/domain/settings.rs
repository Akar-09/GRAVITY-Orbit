use serde::{Deserialize, Serialize};

use crate::domain::platform::PlatformCapabilities;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppearanceMode {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitSystem {
    WindowsBinary,
    IecBinary,
    SiDecimal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiDensity {
    Compact,
    Comfortable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionPreference {
    System,
    Reduced,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AiSummaryMode {
    #[default]
    Off,
    LocalLoopback,
    ExternalHttps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AiProviderFormat {
    #[default]
    OpenaiCompatible,
    GoogleGemini,
    OllamaChat,
}

pub const DEFAULT_MONITORING_INTERVAL_SECS: u64 = 900;
pub const DEFAULT_SUDDEN_DROP_THRESHOLD_BYTES: u64 = 5 * 1024 * 1024 * 1024;
pub const DEFAULT_ALERT_COOLDOWN_SECS: u64 = 3_600;
pub const DEFAULT_CLEANUP_BUILD_STALE_DAYS: u64 = 14;
pub const MIN_SUDDEN_DROP_THRESHOLD_BYTES: u64 = 1024 * 1024 * 1024;
pub const MAX_SUDDEN_DROP_THRESHOLD_BYTES: u64 = 100 * 1024 * 1024 * 1024;

pub const ALLOWED_MONITORING_INTERVALS_SECS: [u64; 4] = [300, 900, 1_800, 3_600];
pub const ALLOWED_ALERT_COOLDOWNS_SECS: [u64; 4] = [1_800, 3_600, 10_800, 21_600];
pub const ALLOWED_CLEANUP_BUILD_STALE_DAYS: [u64; 3] = [7, 14, 30];

const fn default_cleanup_build_stale_days() -> u64 {
    DEFAULT_CLEANUP_BUILD_STALE_DAYS
}

const fn default_monitoring_interval_secs() -> u64 {
    DEFAULT_MONITORING_INTERVAL_SECS
}

const fn default_sudden_drop_threshold_bytes() -> u64 {
    DEFAULT_SUDDEN_DROP_THRESHOLD_BYTES
}

const fn default_alert_cooldown_secs() -> u64 {
    DEFAULT_ALERT_COOLDOWN_SECS
}

const fn default_true() -> bool {
    true
}

fn snap_to_allowed(value: u64, allowed: &[u64], fallback: u64) -> u64 {
    if allowed.contains(&value) {
        return value;
    }
    allowed
        .iter()
        .copied()
        .min_by_key(|candidate| candidate.abs_diff(value))
        .unwrap_or(fallback)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserSettings {
    pub appearance: AppearanceMode,
    pub unit_system: UnitSystem,
    pub sidebar_collapsed: bool,
    pub show_header_drive_summary: bool,
    pub ui_density: UiDensity,
    pub motion_preference: MotionPreference,
    pub telemetry_enabled: bool,
    #[serde(default)]
    pub monitoring_paused: bool,
    #[serde(default = "default_monitoring_interval_secs")]
    pub monitoring_interval_secs: u64,
    #[serde(default = "default_sudden_drop_threshold_bytes")]
    pub sudden_drop_threshold_bytes: u64,
    #[serde(default = "default_alert_cooldown_secs")]
    pub alert_cooldown_secs: u64,
    #[serde(default = "default_true")]
    pub desktop_notifications_enabled: bool,
    #[serde(default = "default_true")]
    pub close_to_tray_when_monitoring: bool,
    #[serde(default = "default_cleanup_build_stale_days")]
    pub cleanup_build_stale_days: u64,
    #[serde(default)]
    pub custom_quarantine_root: Option<String>,
    #[serde(default)]
    pub ai_summary_mode: AiSummaryMode,
    #[serde(default)]
    pub ai_provider_format: AiProviderFormat,
    #[serde(default)]
    pub ai_endpoint_url: String,
    #[serde(default)]
    pub ai_model_name: String,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            appearance: AppearanceMode::Dark,
            unit_system: UnitSystem::WindowsBinary,
            sidebar_collapsed: false,
            show_header_drive_summary: true,
            ui_density: UiDensity::Compact,
            motion_preference: MotionPreference::System,
            telemetry_enabled: false,
            monitoring_paused: false,
            monitoring_interval_secs: DEFAULT_MONITORING_INTERVAL_SECS,
            sudden_drop_threshold_bytes: DEFAULT_SUDDEN_DROP_THRESHOLD_BYTES,
            alert_cooldown_secs: DEFAULT_ALERT_COOLDOWN_SECS,
            desktop_notifications_enabled: true,
            close_to_tray_when_monitoring: true,
            cleanup_build_stale_days: DEFAULT_CLEANUP_BUILD_STALE_DAYS,
            custom_quarantine_root: None,
            ai_summary_mode: AiSummaryMode::Off,
            ai_provider_format: AiProviderFormat::OpenaiCompatible,
            ai_endpoint_url: String::new(),
            ai_model_name: String::new(),
        }
    }
}

impl UserSettings {
    /// Enforces privacy & bounds invariants: telemetry remains off and numeric intervals/thresholds stay valid.
    pub fn sanitized(mut self) -> Self {
        self.telemetry_enabled = false;
        self.monitoring_interval_secs = snap_to_allowed(
            self.monitoring_interval_secs,
            &ALLOWED_MONITORING_INTERVALS_SECS,
            DEFAULT_MONITORING_INTERVAL_SECS,
        );
        self.sudden_drop_threshold_bytes = self.sudden_drop_threshold_bytes.clamp(
            MIN_SUDDEN_DROP_THRESHOLD_BYTES,
            MAX_SUDDEN_DROP_THRESHOLD_BYTES,
        );
        self.alert_cooldown_secs = snap_to_allowed(
            self.alert_cooldown_secs,
            &ALLOWED_ALERT_COOLDOWNS_SECS,
            DEFAULT_ALERT_COOLDOWN_SECS,
        );
        self.cleanup_build_stale_days = snap_to_allowed(
            self.cleanup_build_stale_days,
            &ALLOWED_CLEANUP_BUILD_STALE_DAYS,
            DEFAULT_CLEANUP_BUILD_STALE_DAYS,
        );
        self.custom_quarantine_root = self
            .custom_quarantine_root
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        self.ai_endpoint_url = self
            .ai_endpoint_url
            .chars()
            .filter(|c| !c.is_control())
            .take(256)
            .collect::<String>()
            .trim()
            .to_string();
        self.ai_model_name = self
            .ai_model_name
            .chars()
            .filter(|c| !c.is_control())
            .take(120)
            .collect::<String>()
            .trim()
            .to_string();
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub app_name: String,
    pub tagline: String,
    pub version: String,
    pub phase: String,
    pub database_path: String,
    pub log_directory: String,
    pub schema_version: i64,
    pub os_platform: String,
    pub telemetry_enabled: bool,
    #[serde(default)]
    pub capabilities: Option<PlatformCapabilities>,
}
