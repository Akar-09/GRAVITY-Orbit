/**
 * Storage unit display conventions:
 * - windows_binary: Base 1024 labeled GB / TB (matches Windows File Explorer "This PC" numbers 1:1).
 * - iec_binary: Base 1024 labeled GiB / TiB (unambiguous IEC technical notation).
 * - si_decimal: Base 1000 labeled GB / TB (drive manufacturer decimal notation).
 */
export type UnitSystem = "windows_binary" | "iec_binary" | "si_decimal";

export type UiDensity = "compact" | "comfortable";

export type MotionPreference = "system" | "reduced" | "full";

export type AppearanceMode = "dark" | "light";

export type MonitoringIntervalSecs = 300 | 900 | 1800 | 3600;

export type AlertCooldownSecs = 1800 | 3600 | 10800 | 21600;

export type AiSummaryMode = "off" | "local_loopback" | "external_https";

export type AiProviderFormat =
  | "openai_compatible"
  | "google_gemini"
  | "ollama_chat";

export interface UserSettings {
  readonly appearance: AppearanceMode;
  readonly unitSystem: UnitSystem;
  readonly sidebarCollapsed: boolean;
  readonly showHeaderDriveSummary: boolean;
  readonly uiDensity: UiDensity;
  readonly motionPreference: MotionPreference;
  readonly telemetryEnabled: false;
  readonly monitoringPaused: boolean;
  readonly monitoringIntervalSecs: number;
  readonly suddenDropThresholdBytes: number;
  readonly alertCooldownSecs: number;
  readonly desktopNotificationsEnabled: boolean;
  readonly closeToTrayWhenMonitoring: boolean;
  readonly cleanupBuildStaleDays: number;
  readonly customQuarantineRoot: string | null;
  readonly aiSummaryMode: AiSummaryMode;
  readonly aiProviderFormat: AiProviderFormat;
  readonly aiEndpointUrl: string;
  readonly aiModelName: string;
}

export type HostOsFamily = "windows" | "linux" | "macos";

export interface PlatformCapabilities {
  readonly osFamily: HostOsFamily;
  readonly arch: string;
  readonly pathSeparator: string;
  readonly defaultCaseSensitivePaths: boolean;
  readonly supportsVerifiedManualDelete: boolean;
  readonly supportsVerifiedCleanupDelete: boolean;
  readonly supportsVerifiedQuarantine: boolean;
  readonly supportsWindowsAppUninstall?: boolean | undefined;
  readonly supportsReadOnlyCleanupInspection: boolean;
  readonly supportsSystemTray: boolean;
  readonly supportsSecureAiKeyStore: boolean;
  readonly osDisplayName: string;
  readonly fileManagerName: string;
  readonly revealActionLabel: string;
  readonly trashName: string;
  readonly destructiveReadOnlyReason: string | null;
}

export interface AppInfo {
  readonly appName: string;
  readonly tagline: string;
  readonly version: string;
  readonly phase: string;
  readonly databasePath: string;
  readonly logDirectory: string;
  readonly schemaVersion: number;
  readonly osPlatform: string;
  readonly telemetryEnabled: false;
  readonly capabilities?: PlatformCapabilities | null | undefined;
}

export const DEFAULT_MONITORING_INTERVAL_SECS = 900;
export const DEFAULT_SUDDEN_DROP_THRESHOLD_BYTES = 5 * 1024 * 1024 * 1024; // 5 GiB
export const DEFAULT_ALERT_COOLDOWN_SECS = 3600;
export const DEFAULT_CLEANUP_BUILD_STALE_DAYS = 14;

export const DEFAULT_USER_SETTINGS: UserSettings = {
  appearance: "dark",
  unitSystem: "windows_binary",
  sidebarCollapsed: false,
  showHeaderDriveSummary: true,
  uiDensity: "compact",
  motionPreference: "system",
  telemetryEnabled: false,
  monitoringPaused: false,
  monitoringIntervalSecs: DEFAULT_MONITORING_INTERVAL_SECS,
  suddenDropThresholdBytes: DEFAULT_SUDDEN_DROP_THRESHOLD_BYTES,
  alertCooldownSecs: DEFAULT_ALERT_COOLDOWN_SECS,
  desktopNotificationsEnabled: true,
  closeToTrayWhenMonitoring: true,
  cleanupBuildStaleDays: DEFAULT_CLEANUP_BUILD_STALE_DAYS,
  customQuarantineRoot: null,
  aiSummaryMode: "off",
  aiProviderFormat: "openai_compatible",
  aiEndpointUrl: "",
  aiModelName: "",
};
