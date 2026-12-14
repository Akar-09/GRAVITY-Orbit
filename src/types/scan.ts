export type ScanOutcome = "completed" | "partial" | "cancelled" | "failed";

export type ScanPhaseStatus =
  | "running"
  | "cancelling"
  | "completed"
  | "partial"
  | "cancelled"
  | "failed";

export type SkipReason =
  | "access_denied"
  | "junction_or_mount_point"
  | "symlink"
  | "other_reparse"
  | "io_error";

export type RootEntryKind = "directory" | "file";

export type EstimateComparisonRelation =
  | "higher_than_windows"
  | "lower_than_windows"
  | "equal_to_windows"
  | "windows_unavailable";

export interface EstimateVsWindowsComparison {
  readonly relation: EstimateComparisonRelation;
  readonly differenceBytes: number | null;
}

export function compareEstimateWithWindowsUsed(
  estimatedOnDiskBytes: number,
  windowsUsedBytesAtScan: number | null,
): EstimateVsWindowsComparison {
  if (windowsUsedBytesAtScan === null) {
    return {
      relation: "windows_unavailable",
      differenceBytes: null,
    };
  }
  if (estimatedOnDiskBytes > windowsUsedBytesAtScan) {
    return {
      relation: "higher_than_windows",
      differenceBytes: estimatedOnDiskBytes - windowsUsedBytesAtScan,
    };
  }
  if (estimatedOnDiskBytes < windowsUsedBytesAtScan) {
    return {
      relation: "lower_than_windows",
      differenceBytes: windowsUsedBytesAtScan - estimatedOnDiskBytes,
    };
  }
  return {
    relation: "equal_to_windows",
    differenceBytes: 0,
  };
}

export interface SkippedEntrySample {
  readonly path: string;
  readonly reason: SkipReason;
  readonly detail: string | null;
}

export interface RootEntrySummary {
  readonly name: string;
  readonly relativePath: string;
  readonly kind: RootEntryKind;
  /** Estimated on-disk size in bytes for this root-level folder or file. */
  readonly allocatedBytes: number;
  readonly logicalBytes: number;
  readonly filesCount: number;
  readonly foldersCount: number;
  readonly skippedCount: number;
}

export interface ScanSummary {
  readonly scanId: string;
  readonly volumeId: string;
  readonly mountPointAtScan: string;
  readonly startedAt: string;
  readonly finishedAt: string;
  readonly durationMs: number;
  readonly outcome: ScanOutcome;
  readonly failureReason: string | null;
  readonly hasNestedTree: boolean;
  readonly snapshotSkippedReason?: string | null | undefined;
  readonly filesCount: number;
  readonly foldersCount: number;
  readonly scannedLogicalBytes: number;
  /** Estimated on-disk size in bytes across all scanned entries. */
  readonly scannedAllocatedBytes: number;
  readonly volumeTotalBytesAtScan: number | null;
  /** Windows volume-wide used space captured at scan time, if available. */
  readonly volumeUsedBytesAtScan: number | null;
  /** Windows volume-wide free space captured at scan time, if available. */
  readonly volumeFreeBytesAtScan?: number | null;
  /** Free space available to the calling user at scan time, if available. */
  readonly callerAvailableFreeBytesAtScan?: number | null;
  readonly windowsComparison: EstimateVsWindowsComparison;
  readonly skippedAccessDeniedCount: number;
  readonly skippedReparseCount: number;
  readonly skippedIoErrorCount: number;
  readonly vanishedDuringScanCount: number;
  readonly topEntries: readonly RootEntrySummary[];
  readonly skippedSamples: readonly SkippedEntrySample[];
}

export interface ScanProgressEvent {
  readonly scanId: string;
  readonly volumeId: string;
  readonly mountPoint: string;
  readonly status: ScanPhaseStatus;
  readonly startedAt: string;
  readonly elapsedMs: number;
  readonly filesCount: number;
  readonly foldersCount: number;
  readonly scannedLogicalBytes: number;
  /** Live estimated on-disk size in bytes accumulated so far. */
  readonly scannedAllocatedBytes: number;
  readonly skippedTotalCount: number;
  readonly currentPathSample: string | null;
  readonly finishedSummary: ScanSummary | null;
}
