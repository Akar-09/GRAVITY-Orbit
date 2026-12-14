export type MonitoredDriveStatus =
  | "active"
  | "paused"
  | "disconnected"
  | "unavailable"
  | "disabled";

export interface MonitoredVolumeState {
  readonly volumeId: string;
  readonly enabled: boolean;
  readonly displayName: string;
  readonly mountPoint: string;
  readonly driveLetter: string | null;
  readonly isRemovable: boolean;
  readonly isStableId: boolean;
  readonly status: MonitoredDriveStatus;
  readonly lastCheckedAt: string | null;
  readonly lastFreeBytes: number | null;
  readonly lastTotalBytes: number | null;
  readonly lastError: string | null;
  readonly lastAlertAt: string | null;
  readonly cooldownUntil: string | null;
}

export interface StorageDropAlert {
  readonly alertId: string;
  readonly volumeId: string;
  readonly driveDisplayName: string;
  readonly mountPointAtAlert: string;
  readonly detectedAt: string;
  readonly windowStartedAt: string;
  readonly windowDurationSecs: number;
  readonly previousFreeBytes: number;
  readonly currentFreeBytes: number;
  readonly droppedBytes: number;
  readonly totalBytesAtAlert: number;
  readonly thresholdBytes: number;
  readonly acknowledged: boolean;
}

export interface MonitoringStatusSnapshot {
  readonly anyEnabled: boolean;
  readonly enabledCount: number;
  readonly monitoringPaused: boolean;
  readonly trayAvailable: boolean;
  readonly intervalSecs: number;
  readonly dropWindowSecs: number;
  readonly suddenDropThresholdBytes: number;
  readonly alertCooldownSecs: number;
  readonly desktopNotificationsEnabled: boolean;
  readonly closeToTrayWhenMonitoring: boolean;
  readonly nextCheckAt: string | null;
  readonly monitoredVolumes: readonly MonitoredVolumeState[];
  readonly recentAlerts: readonly StorageDropAlert[];
  readonly unacknowledgedAlertCount: number;
}

export interface OpenVolumeEventPayload {
  readonly volumeId: string;
  readonly alertId: string | null;
}
