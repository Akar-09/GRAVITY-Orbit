export type InstalledEntryKind = "windows_app" | "managed_game";

export type AppLauncherKind =
  | "windows_app"
  | "xbox"
  | "steam"
  | "epic_games"
  | "gog_galaxy"
  | "ea_app"
  | "ubisoft_connect"
  | "battle_net"
  | "riot_client";

export type UninstallRouteKind =
  | "msi_uninstall"
  | "verified_vendor_uninstaller"
  | "steam_uninstall"
  | "xbox_package_manager"
  | "unsupported_route";

export interface InstalledAppEntry {
  readonly appId: string;
  readonly displayName: string;
  readonly publisher: string | null;
  readonly displayVersion: string | null;
  readonly kind: InstalledEntryKind;
  readonly launcher: AppLauncherKind;
  readonly launcherDisplayName: string;
  readonly actionLabel: string;
  readonly routeKind: UninstallRouteKind;
  readonly routeSummary?: string | undefined;
  readonly canUninstall: boolean;
  readonly uninstallUnavailableReason: string | null;
  readonly launcherAvailable: boolean;
  readonly handoffInstructions: string;
  readonly installLocation: string | null;
  readonly volumeId: string | null;
  readonly driveLabel: string | null;
  readonly launcherDriveLabel: string | null;
  readonly estimatedOnDiskBytes: number | null;
  readonly sizeScanId: string | null;
  readonly stableExternalId: string | null;
  readonly locationNote: string | null;
}

export interface InstalledAppsDiscoveryResponse {
  readonly supported: boolean;
  readonly unsupportedReason: string | null;
  readonly generatedAt: string;
  readonly entries: readonly InstalledAppEntry[];
  readonly protectedOrFilteredCount: number;
  readonly warnings: readonly string[];
}

export type UninstallSessionStatus =
  | "running_uninstaller"
  | "awaiting_return"
  | "handoff_failed"
  | "rescanning"
  | "measured"
  | "measurement_incomplete"
  | "cancelled";

export type UninstallCompletionVerification =
  | "no_longer_detected"
  | "still_detected"
  | "unverified";

export type MeasurementIssueKind =
  | "volume_disconnected"
  | "volume_identity_changed"
  | "unstable_volume_identity"
  | "capacity_unavailable"
  | "scan_failed"
  | "scan_cancelled"
  | "scan_busy"
  | "no_tracked_volume";

export interface UninstallBaselineSnapshot {
  readonly volumeId: string;
  readonly isStableVolumeId: boolean;
  readonly mountPointAtStart: string;
  readonly driveLabel: string;
  readonly capturedAt: string;
  readonly freeBytesBefore: number | null;
  readonly totalBytesBefore: number | null;
  readonly baselineUnavailableReason: string | null;
  readonly appEstimatedOnDiskBytes: number | null;
}

export interface UninstallSpaceMeasurement {
  readonly measuredAt: string;
  readonly rescanScanId: string | null;
  readonly rescanWasPartial: boolean;
  readonly rescanCoverageNote: string | null;
  readonly volumeId: string;
  readonly mountPointAtFinish: string;
  readonly freeBytesBefore: number;
  readonly freeBytesAfter: number;
  readonly freeSpaceDeltaBytes: number;
  readonly totalBytesAfter: number;
  readonly completionVerification: UninstallCompletionVerification;
  readonly verificationLabel: string;
  readonly localPresenceNote: string;
  readonly otherActivityNote: string;
}

export interface UninstallTrackingSession {
  readonly sessionId: string;
  readonly appId: string;
  readonly displayName: string;
  readonly launcher: AppLauncherKind;
  readonly launcherDisplayName: string;
  readonly actionLabel: string;
  readonly routeKind: UninstallRouteKind;
  readonly routeSummary?: string | undefined;
  readonly handoffInstructions: string;
  readonly installLocation: string | null;
  readonly status: UninstallSessionStatus;
  readonly handoffLaunched: boolean;
  readonly handoffError: string | null;
  readonly uninstallerExited?: boolean | undefined;
  readonly uninstallerExitCode?: number | null | undefined;
  readonly verificationState?: UninstallCompletionVerification | undefined;
  readonly verificationMessage?: string | null | undefined;
  readonly baseline: UninstallBaselineSnapshot | null;
  readonly measurement: UninstallSpaceMeasurement | null;
  readonly issueKind: MeasurementIssueKind | null;
  readonly issueMessage: string | null;
  readonly retryable: boolean;
  readonly updatedAt: string;
}

export interface CompleteUninstallMeasurementRequest {
  readonly sessionId: string;
  readonly rescanScanId?: string | null;
  readonly scanOutcome?: string | null;
  readonly scanErrorMessage?: string | null;
}
