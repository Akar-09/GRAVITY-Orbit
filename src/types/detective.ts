import type { FileCategory } from "./explorer";
import type { ScanOutcome } from "./scan";

export type SnapshotCaptureMode =
  | "manual_baseline"
  | "manual_snapshot"
  | "auto_after_baseline";

export interface SnapshotSummary {
  readonly snapshotId: string;
  readonly scanId: string;
  readonly volumeId: string;
  readonly capturedAt: string;
  readonly savedAt: string;
  readonly label: string | null;
  readonly isBaseline: boolean;
  readonly captureMode: SnapshotCaptureMode;
  readonly mountPointAtScan: string;
  readonly outcome: ScanOutcome;
  readonly filesCount: number;
  readonly foldersCount: number;
  readonly scannedAllocatedBytes: number;
  readonly scannedLogicalBytes: number;
  readonly volumeTotalBytesAtScan: number | null;
  readonly volumeUsedBytesAtScan: number | null;
  readonly volumeFreeBytesAtScan: number | null;
  readonly callerAvailableFreeBytesAtScan: number | null;
  readonly skippedTotalCount: number;
  readonly skippedAccessDeniedCount: number;
  readonly skippedReparseCount: number;
  readonly skippedIoErrorCount: number;
  readonly vanishedDuringScanCount: number;
  readonly blobBytes: number;
  readonly uncompressedBytes: number;
}

export interface SnapshotStorageStats {
  readonly volumeSnapshotCount: number;
  readonly maxSnapshotsPerVolume: number;
  readonly volumeBlobBytes: number;
  readonly maxBytesPerVolume: number;
  readonly totalBlobBytes: number;
  readonly maxTotalBytes: number;
  readonly databaseFileBytes: number;
}

export interface SnapshotListResponse {
  readonly volumeId: string;
  readonly snapshots: readonly SnapshotSummary[];
  readonly storageStats: SnapshotStorageStats;
  readonly latestUnsavedScanId: string | null;
  readonly skippedSnapshotNotice?: string | null | undefined;
}

export interface SaveSnapshotRequest {
  readonly volumeId: string;
  readonly scanId: string;
  readonly label?: string | null | undefined;
  readonly setAsBaseline?: boolean | undefined;
}

export type DiffConfidence =
  | "verified"
  | "partial_coverage"
  | "uncertain_grouped_files"
  | "uncertain_coverage_changed";

export type DiffChangeKind =
  | "added"
  | "removed"
  | "grew"
  | "shrank"
  | "coverage_changed"
  | "grouped_remainder_changed"
  | "uncertain_grouped_membership";

export type MeasurementGapRelation =
  | "windows_higher_than_scanned"
  | "scanned_higher_than_windows"
  | "exact_match"
  | "windows_unavailable";

export interface CoverageUncertaintySummary {
  readonly fromSkippedTotal: number;
  readonly toSkippedTotal: number;
  readonly coverageFlippedFoldersCount: number;
  readonly newlyUnreadableFoldersCount: number;
  readonly newlyUnreadableBaselineBytes: number;
  readonly newlyReadableFoldersCount: number;
  readonly newlyReadableTargetBytes: number;
  readonly partialCoverageFoldersCount: number;
  readonly groupedRemainderFoldersCount: number;
  readonly renamePolicyNote: string;
}

export interface CategoryDeltaItem {
  readonly category: FileCategory;
  readonly fromAllocatedBytes: number;
  readonly toAllocatedBytes: number;
  readonly allocatedDeltaBytes: number;
  readonly fromFilesCount: number;
  readonly toFilesCount: number;
  readonly filesCountDelta: number;
}

export interface FolderHotspotItem {
  readonly relativePath: string;
  readonly displayPath: string;
  readonly name: string;
  readonly collapsedFromPath: string | null;
  readonly changeKind: DiffChangeKind;
  readonly confidence: DiffConfidence;
  readonly confidenceNote: string | null;
  readonly fromAllocatedBytes: number | null;
  readonly toAllocatedBytes: number | null;
  readonly allocatedDeltaBytes: number;
  readonly logicalDeltaBytes: number;
  readonly filesCountDelta: number;
  readonly fromSkippedCount: number;
  readonly toSkippedCount: number;
}

export interface SnapshotComparisonOverview {
  readonly volumeId: string;
  readonly fromSnapshot: SnapshotSummary;
  readonly toSnapshot: SnapshotSummary;
  readonly mountPointChanged: boolean;
  readonly partitionTotalChanged: boolean;
  readonly windowsFreeDeltaBytes: number | null;
  readonly windowsUsedDeltaBytes: number | null;
  readonly windowsTotalDeltaBytes: number | null;
  readonly scannedAllocatedDeltaBytes: number;
  readonly scannedLogicalDeltaBytes: number;
  readonly filesCountDelta: number;
  readonly foldersCountDelta: number;
  readonly measurementGapBytes: number | null;
  readonly measurementGapRelation: MeasurementGapRelation;
  readonly hasCoverageUncertainty: boolean;
  readonly coverageSummary: CoverageUncertaintySummary;
  readonly categoryDeltas: readonly CategoryDeltaItem[];
  readonly topGrowthFolders: readonly FolderHotspotItem[];
  readonly topShrinkageFolders: readonly FolderHotspotItem[];
  readonly coverageChangedFolders: readonly FolderHotspotItem[];
}

export interface DiffBreadcrumbSegment {
  readonly relativePath: string;
  readonly label: string;
}

export type DetectiveDiffRowKind = "directory" | "file" | "grouped_remainder";

export type DetectiveDiffSortField =
  | "growth_desc"
  | "shrinkage_asc"
  | "abs_delta_desc"
  | "name_asc";

export interface DetectiveDiffRow {
  readonly key: string;
  readonly name: string;
  readonly relativePath: string | null;
  readonly kind: DetectiveDiffRowKind;
  readonly category: FileCategory | null;
  readonly changeKind: DiffChangeKind;
  readonly confidence: DiffConfidence;
  readonly evidenceNote: string | null;
  readonly fromAllocatedBytes: number | null;
  readonly toAllocatedBytes: number | null;
  readonly allocatedDeltaBytes: number;
  readonly logicalDeltaBytes: number;
  readonly fromFilesCount: number | null;
  readonly toFilesCount: number | null;
  readonly fromSkippedCount: number;
  readonly toSkippedCount: number;
}

export interface DetectiveFolderInspectorRequest {
  readonly volumeId: string;
  readonly fromSnapshotId: string;
  readonly toSnapshotId: string;
  readonly relativePath?: string;
  readonly sortField?: DetectiveDiffSortField;
  readonly offset?: number;
  readonly limit?: number;
}

export interface DetectiveFolderInspectorResponse {
  readonly volumeId: string;
  readonly fromSnapshotId: string;
  readonly toSnapshotId: string;
  readonly currentRelativePath: string;
  readonly parentRelativePath: string | null;
  readonly displayPath: string;
  readonly breadcrumbs: readonly DiffBreadcrumbSegment[];
  readonly folderConfidence: DiffConfidence;
  readonly folderConfidenceNote: string | null;
  readonly fromAllocatedBytes: number | null;
  readonly toAllocatedBytes: number | null;
  readonly allocatedDeltaBytes: number;
  readonly fromOmittedFilesCount: number;
  readonly toOmittedFilesCount: number;
  readonly items: readonly DetectiveDiffRow[];
  readonly totalChangedItems: number;
  readonly unchangedItemsHidden: number;
  readonly offset: number;
  readonly limit: number;
}
