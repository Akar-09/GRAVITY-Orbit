export type StableIdKind = "volume_guid" | "volume_serial" | "mount_fallback";

export type DriveType = "fixed" | "removable" | "ramdisk" | "other";

export type VolumeStatus = "ready" | "unavailable";

export type UnavailableReason =
  | "media_not_present"
  | "access_denied"
  | "locked"
  | "disconnected"
  | "unreliable_volume_total"
  | "io_error";

/**
 * Consistent volume-wide capacity counters paired with distinct caller-available free space,
 * stored as exact non-negative integer bytes.
 *
 * - totalBytes: Reliable volume-wide total capacity (ActualTotalAllocationUnits * unitBytes).
 * - freeBytes: Reliable volume-wide unallocated free bytes (ActualAvailableAllocationUnits * unitBytes).
 * - usedBytes: Volume-wide used bytes (totalBytes - freeBytes).
 * - availableFreeBytes: Distinct free bytes available to the calling Windows user
 *   (CallerAvailableAllocationUnits * unitBytes; reflects per-user NTFS disk quotas when active).
 * - percentUsed: (usedBytes / totalBytes) * 100 in [0, 100].
 */
export interface VolumeCapacity {
  readonly totalBytes: number;
  readonly usedBytes: number;
  readonly freeBytes: number;
  readonly availableFreeBytes: number;
  readonly percentUsed: number;
  readonly hasQuotaRestriction: boolean;
}

export interface VolumeInfo {
  readonly volumeId: string;
  readonly stableIdKind: StableIdKind;
  readonly isStableId: boolean;
  readonly driveLetter: string | null;
  readonly mountPoint: string;
  readonly label: string | null;
  readonly displayName: string;
  readonly fileSystem: string | null;
  readonly driveType: DriveType;
  readonly isRemovable: boolean;
  readonly status: VolumeStatus;
  readonly capacity: VolumeCapacity | null;
  readonly callerAvailableFreeBytes: number | null;
  readonly unavailableReason: UnavailableReason | null;
  readonly statusMessage: string | null;
  readonly observedAt: string;
  readonly containerId?: string | null | undefined;
  readonly capacityNote?: string | null | undefined;
  readonly isCaseSensitive?: boolean | null | undefined;
}

export type HistoryRange = "24h" | "7d" | "30d" | "all";

export interface VolumeObservation {
  readonly id: number;
  readonly volumeId: string;
  readonly observedAt: string;
  readonly totalBytes: number;
  readonly usedBytes: number;
  readonly freeBytes: number;
  readonly availableFreeBytes: number;
  readonly source: string;
}
