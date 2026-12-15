import type { FileSafetyClass, FileSafetyReasonCode } from "./cleanup";
import type { SkipReason } from "./scan";

export type LargestFilesScope =
  | "user_files"
  | "all_files"
  | "system_and_protected";

export type ScannedFileGroup =
  | "personal_candidate"
  | "temporary_candidate"
  | "protected"
  | "check_required";

export interface ScannedSafetyHint {
  readonly group?: ScannedFileGroup | undefined;
  readonly safetyClass: FileSafetyClass;
  readonly reasonCode: FileSafetyReasonCode;
  readonly isStructurallyProtected: boolean;
  readonly badgeLabel: string;
  readonly detailHeadline: string;
  readonly detailReason: string;
  readonly uninstallGuidance: string | null;
  readonly installedGame: string | null;
  readonly launcherLabel: string | null;
}

export type FileCategory =
  | "videos"
  | "images"
  | "audio"
  | "archives"
  | "disk_and_vm_images"
  | "apps_and_libraries"
  | "documents"
  | "code_and_data"
  | "system_and_logs"
  | "other";

export interface FileCategoryMeta {
  readonly id: FileCategory;
  readonly label: string;
  readonly shortLabel: string;
  readonly color: string;
}

export const FILE_CATEGORY_META: Record<FileCategory, FileCategoryMeta> = {
  videos: {
    id: "videos",
    label: "Videos",
    shortLabel: "Video",
    color: "#A294FF",
  },
  images: {
    id: "images",
    label: "Images",
    shortLabel: "Image",
    color: "#3DD9A0",
  },
  audio: {
    id: "audio",
    label: "Audio",
    shortLabel: "Audio",
    color: "#5CC8FF",
  },
  archives: {
    id: "archives",
    label: "Archives & Packages",
    shortLabel: "Archive",
    color: "#F5C469",
  },
  disk_and_vm_images: {
    id: "disk_and_vm_images",
    label: "Disk & VM Images",
    shortLabel: "Disk/VM",
    color: "#FF858D",
  },
  apps_and_libraries: {
    id: "apps_and_libraries",
    label: "Apps & Libraries",
    shortLabel: "App/Binary",
    color: "#7C8CFF",
  },
  documents: {
    id: "documents",
    label: "Documents",
    shortLabel: "Document",
    color: "#8CE0B8",
  },
  code_and_data: {
    id: "code_and_data",
    label: "Code & Data",
    shortLabel: "Code/Data",
    color: "#67B7DC",
  },
  system_and_logs: {
    id: "system_and_logs",
    label: "System & Logs",
    shortLabel: "System/Log",
    color: "#D19A66",
  },
  other: {
    id: "other",
    label: "Other",
    shortLabel: "Other",
    color: "#6E7891",
  },
};

export type ExplorerSortField =
  | "estimated_bytes"
  | "logical_bytes"
  | "files_count"
  | "name";

export type SortDirection = "asc" | "desc";

export type ExplorerItemKind =
  | "directory"
  | "file"
  | "remaining_files_aggregate"
  | "skipped_entry";

export interface BreadcrumbSegment {
  readonly dirId: number;
  readonly name: string;
}

export interface CategoryBreakdownItem {
  readonly category: FileCategory;
  readonly allocatedBytes: number;
  readonly logicalBytes: number;
  readonly filesCount: number;
}

export interface TreemapTile {
  readonly key: string;
  readonly name: string;
  readonly kind: ExplorerItemKind;
  readonly isMapOnlyAggregate: boolean;
  readonly dirId: number | null;
  readonly category: FileCategory | null;
  readonly allocatedBytes: number;
  readonly logicalBytes: number;
  readonly filesCount: number;
  readonly foldersCount: number;
  readonly skippedCount: number;
  readonly safetyHint?: ScannedSafetyHint | null | undefined;
}

export interface ExplorerItemRow {
  readonly key: string;
  readonly name: string;
  readonly kind: ExplorerItemKind;
  readonly dirId: number | null;
  readonly category: FileCategory | null;
  readonly extension: string | null;
  readonly skipReason: SkipReason | null;
  readonly allocatedBytes: number | null;
  readonly logicalBytes: number | null;
  readonly filesCount: number;
  readonly foldersCount: number;
  readonly skippedCount: number;
  readonly safetyHint?: ScannedSafetyHint | null | undefined;
}

export interface ExplorerListingRequest {
  readonly volumeId: string;
  readonly scanId: string;
  readonly dirId?: number | null;
  readonly focusRootEntryName?: string | null;
  readonly revealKey?: string | null;
  readonly categoryFilter?: FileCategory | null;
  readonly sortField?: ExplorerSortField;
  readonly sortDirection?: SortDirection;
  readonly offset?: number;
  readonly limit?: number;
}

export interface ExplorerListingResponse {
  readonly scanId: string;
  readonly volumeId: string;
  readonly currentDirId: number;
  readonly parentDirId: number | null;
  readonly currentPath: string;
  readonly breadcrumbs: readonly BreadcrumbSegment[];
  readonly dirTotalAllocatedBytes: number;
  readonly dirTotalLogicalBytes: number;
  readonly dirTotalFilesCount: number;
  readonly dirTotalFoldersCount: number;
  readonly dirTotalSkippedCount: number;
  readonly filteredAllocatedBytes: number;
  readonly filteredLogicalBytes: number;
  readonly filteredFilesCount: number;
  readonly categoryBreakdown: readonly CategoryBreakdownItem[];
  readonly treemapTiles: readonly TreemapTile[];
  readonly items: readonly ExplorerItemRow[];
  readonly totalMeasuredItems: number;
  readonly totalSkippedItems: number;
  readonly offset: number;
  readonly limit: number;
  readonly revealedIndex: number | null;
}

export interface LargestFilesRequest {
  readonly volumeId: string;
  readonly scanId: string;
  readonly scope?: LargestFilesScope;
  readonly categoryFilter?: FileCategory | null;
  readonly limit?: number;
}

export interface LargestFileItem {
  readonly key: string;
  readonly name: string;
  readonly path: string;
  readonly parentPath: string;
  readonly parentDirId: number;
  readonly category: FileCategory;
  readonly extension: string | null;
  readonly allocatedBytes: number;
  readonly logicalBytes: number;
  readonly safetyHint?: ScannedSafetyHint | undefined;
}

export interface LargestFilesResponse {
  readonly scanId: string;
  readonly volumeId: string;
  readonly scope?: LargestFilesScope | undefined;
  readonly items: readonly LargestFileItem[];
  readonly totalFilesScanned: number;
  readonly userFilesMatched?: number | undefined;
  readonly protectedFilesMatched?: number | undefined;
  readonly tempFilesMatched?: number | undefined;
  readonly unverifiedFilesMatched?: number | undefined;
}

export interface ShowInExplorerRequest {
  readonly volumeId?: string | null;
  readonly path: string;
  readonly selectItem?: boolean;
}
