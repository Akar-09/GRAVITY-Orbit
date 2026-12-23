import type { RunwayForecast } from "./runway";

export type CleanupEntryKind = "file" | "directory";

export type CleanupCategory = "temporary_file" | "stale_build_artifact";

export type CleanupSafetyLevel = "safe_temp" | "rebuildable_artifact";

export type CleanupRuleId =
  | "windows_installer_temp"
  | "win32_temp_file_name"
  | "windows_ole_scratch_temp"
  | "installer_unpack_temp"
  | "squirrel_updater_temp"
  | "guid_scratch_temp"
  | "posix_mktemp_file"
  | "posix_browser_scratch_temp"
  | "user_temp_stale"
  | "explicit_temp_extension"
  | "rust_cargo_target"
  | "web_bundler_cache"
  | "python_cache"
  | "dotnet_msbuild_obj"
  | "cmake_build_dir"
  | "standard_cachedir_tag";

export interface CleanupScopeRoot {
  readonly scopeId: string;
  readonly volumeId: string;
  readonly rootPath: string;
  readonly label: string;
  readonly enabled: boolean;
  readonly isAvailable: boolean;
  readonly addedAt: string;
  readonly lastPreviewedAt: string | null;
}

export type CleanupPreviewMode = "folder_scopes" | "drive_scan";

export type CleanupScanOutcome = "completed" | "partial" | "cancelled";

export type CleanupConfirmationOperation =
  | "quarantine_move"
  | "permanent_delete";

export interface CleanupConfirmationSummary {
  readonly confirmationId: string;
  readonly previewId: string;
  readonly volumeId: string;
  readonly operation: CleanupConfirmationOperation;
  readonly approvedCandidateIds: readonly string[];
  readonly totalAllocatedBytes: number;
  readonly expiresInSecs: number;
}

export type CleanupSkipReason =
  | "protected_system_location"
  | "other_user_profile"
  | "gravity_data_or_vault"
  | "backup_or_crash_dump"
  | "reparse_or_junction"
  | "cloud_placeholder"
  | "locked_or_in_use"
  | "multiple_hard_links"
  | "access_denied"
  | "read_only_or_system_file"
  | "io_error";

export interface CleanupSkippedSample {
  readonly path: string;
  readonly reason: CleanupSkipReason;
  readonly detail: string;
}

export interface CleanupCandidate {
  readonly candidateId: string;
  readonly volumeId: string;
  readonly scopeId: string;
  readonly scopeLabel: string;
  readonly path: string;
  readonly name: string;
  readonly entryKind: CleanupEntryKind;
  readonly category: CleanupCategory;
  readonly safetyLevel: CleanupSafetyLevel;
  readonly ruleId: CleanupRuleId;
  readonly reason: string;
  readonly logicalBytes: number;
  readonly allocatedBytes: number;
  readonly filesCount: number;
  readonly lastModifiedAt: string;
  readonly ageSecs: number;
  readonly hasSharedHardlinks: boolean;
  readonly canPermanentDelete: boolean;
}

export interface CleanupPreviewSummary {
  readonly previewId: string;
  readonly generatedAt: string;
  readonly mode: CleanupPreviewMode;
  readonly outcome: CleanupScanOutcome;
  readonly targetVolumeId: string | null;
  readonly targetMountPoint: string | null;
  readonly volumeFreeBytesAtScan: number | null;
  readonly coverageExplanation: string;
  readonly staleBuildDays: number;
  readonly tempStaleHours: number;
  readonly scannedScopesCount: number;
  readonly candidates: readonly CleanupCandidate[];
  readonly totalAllocatedBytes: number;
  readonly totalLogicalBytes: number;
  readonly skippedReparseCount: number;
  readonly skippedAccessDeniedCount: number;
  readonly skippedInUseOrCloudCount: number;
  readonly skippedHardlinkCount: number;
  readonly skippedProtectedCount: number;
  readonly skippedSamples: readonly CleanupSkippedSample[];
  readonly wasCancelled: boolean;
}

export type CleanupBatchStatus =
  | "in_progress"
  | "completed"
  | "partial"
  | "interrupted";

export type MoveItemSkipReason =
  | "changed_since_preview"
  | "reparse_point_detected"
  | "in_use_by_another_process"
  | "vanished_before_move"
  | "protected_or_invalid_path"
  | "cancelled"
  | "io_error";

export interface MovedItemOutcome {
  readonly candidateId: string;
  readonly path: string;
  readonly moved: boolean;
  readonly quarantineItemId: string | null;
  readonly allocatedBytes: number;
  readonly skipReason: MoveItemSkipReason | null;
  readonly message: string;
}

export interface CleanupBatchReport {
  readonly batchId: string;
  readonly sourceVolumeId: string;
  readonly quarantineVolumeId: string;
  readonly quarantineRootPath: string;
  readonly sameVolumeMove: boolean;
  readonly startedAt: string;
  readonly finishedAt: string | null;
  readonly status: CleanupBatchStatus;
  readonly requestedItemsCount: number;
  readonly movedItemsCount: number;
  readonly skippedItemsCount: number;
  readonly movedLogicalBytes: number;
  readonly movedAllocatedBytes: number;
  readonly sourceFreeBytesBefore: number | null;
  readonly sourceFreeBytesAfter: number | null;
  readonly sourceFreeDeltaBytes: number | null;
  readonly quarantineFreeBytesBefore: number | null;
  readonly quarantineFreeBytesAfter: number | null;
  readonly freeSpaceExplanation: string;
  readonly itemOutcomes: readonly MovedItemOutcome[];
}

export type QuarantineItemState =
  | "moving"
  | "quarantined"
  | "needs_recovery"
  | "restoring"
  | "restored"
  | "aborted_source_intact"
  | "missing_payload";

export interface QuarantineItemRecord {
  readonly itemId: string;
  readonly batchId: string;
  readonly sourceVolumeId: string;
  readonly originalPath: string;
  readonly mountPointAtMove: string;
  readonly entryKind: CleanupEntryKind;
  readonly category: CleanupCategory;
  readonly ruleId: CleanupRuleId;
  readonly reason: string;
  readonly logicalBytes: number;
  readonly allocatedBytes: number;
  readonly quarantineVolumeId: string;
  readonly quarantineSlotPath: string;
  readonly quarantinePayloadPath: string;
  readonly state: QuarantineItemState;
  readonly payloadPresentOnDisk: boolean;
  readonly movedAt: string;
  readonly restoredAt: string | null;
  readonly restoredToPath: string | null;
  readonly lastError: string | null;
}

export type RestoreResolutionStrategy =
  | { readonly strategy: "original_path" }
  | {
      readonly strategy: "rename_with_suffix";
      readonly directoryPath?: string | undefined;
    }
  | { readonly strategy: "recreate_missing_parents" }
  | { readonly strategy: "custom_directory"; readonly directoryPath: string };

export type RestoreConflictKind =
  | "destination_already_exists"
  | "parent_directory_missing"
  | "unsafe_reparse_ancestor"
  | "protected_destination"
  | "source_volume_unavailable"
  | "insufficient_space"
  | "payload_missing";

export interface RestoreItemResponse {
  readonly restored: boolean;
  readonly itemId: string;
  readonly restoredToPath: string | null;
  readonly conflict: RestoreConflictKind | null;
  readonly conflictTargetPath: string | null;
  readonly suggestedSuffixPath: string | null;
  readonly message: string;
  readonly updatedItem: QuarantineItemRecord | null;
}

export interface QuarantineVaultStatus {
  readonly rootPath: string;
  readonly isCustom: boolean;
  readonly volumeId: string | null;
  readonly mountPoint: string | null;
  readonly freeBytes: number | null;
  readonly activeItemsCount: number;
  readonly activeQuarantinedBytes: number;
}

export type ManualRemovalMode = "recycle_bin" | "permanent_delete";

export type DeleteItemSkipReason =
  | "directory_not_allowed"
  | "multiple_hard_links"
  | "changed_since_preview"
  | "reparse_point_detected"
  | "in_use_by_another_process"
  | "vanished_before_delete"
  | "permission_denied"
  | "system_critical_protected"
  | "gravity_data_protected"
  | "protected_or_invalid_path"
  | "unverified_identity"
  | "recycle_bin_unavailable"
  | "cancelled"
  | "io_error";

export type FileSafetyClass =
  | "recognized_temporary_file"
  | "ordinary_eligible_user_file"
  | "protected"
  | "unknown_or_unverified";

export type FileSafetyReasonCode =
  | "documented_temp_rule"
  | "approved_user_location"
  | "standalone_portable_app"
  | "windows_os_or_boot"
  | "paging_or_hibernation_file"
  | "system_volume_metadata"
  | "registry_or_credential_store"
  | "installed_application_or_runtime"
  | "managed_game_installation"
  | "gravity_application_data"
  | "other_user_profile"
  | "system_attribute_protected"
  | "read_only_attribute"
  | "locked_or_in_use"
  | "multiple_hard_links"
  | "reparse_or_symlink"
  | "contains_protected_items"
  | "cloud_placeholder"
  | "directory_not_allowed"
  | "permission_denied"
  | "malformed_or_alias_path"
  | "outside_selected_volume"
  | "not_found"
  | "unverified_personal_location"
  | "unverified_identity_or_role"
  | "volume_unavailable_or_stale";

export interface FileSafetyInspectionItem {
  readonly requestedPath: string;
  readonly normalizedPathKey: string;
  readonly canonicalPath: string | null;
  readonly entryKind?: CleanupEntryKind | undefined;
  readonly safetyClass: FileSafetyClass;
  readonly reasonCode: FileSafetyReasonCode;
  readonly canRecycle?: boolean | undefined;
  readonly canManualDelete: boolean;
  readonly canAutoCleanup: boolean;
  readonly canQuarantine: boolean;
  readonly badgeLabel: string;
  readonly detailHeadline: string;
  readonly detailReason: string;
  readonly uninstallGuidance: string | null;
  readonly installedGame: string | null;
  readonly launcherLabel: string | null;
  readonly allocatedBytes: number;
  readonly logicalBytes: number;
  readonly hardlinkCount: number;
  readonly isInUse: boolean;
  readonly isReadonly: boolean;
}

export interface BatchSafetyInspectionResponse {
  readonly volumeId: string;
  readonly inspectedAt: string;
  readonly items: readonly FileSafetyInspectionItem[];
}

export type ManualDeleteBlockReason =
  | "permission_denied"
  | "system_critical"
  | "installed_app_or_game"
  | "other_user_profile"
  | "gravity_data"
  | "locked_or_in_use"
  | "multiple_hard_links"
  | "malformed_or_alias_path"
  | "directory_not_allowed"
  | "reparse_or_symlink"
  | "contains_protected_items"
  | "cloud_placeholder"
  | "not_found"
  | "outside_volume"
  | "unverified_location"
  | "unverified_identity"
  | "io_error";

export interface ManualDeleteTargetInspection {
  readonly targetId: string;
  readonly name: string;
  readonly path: string;
  readonly entryKind?: CleanupEntryKind | undefined;
  readonly itemCount?: number | undefined;
  readonly logicalBytes: number;
  readonly allocatedBytes: number;
  readonly canRemove: boolean;
  readonly safetyClass?: FileSafetyClass | undefined;
  readonly reasonCode?: FileSafetyReasonCode | undefined;
  readonly badgeLabel?: string | undefined;
  readonly isCurrentlyInUse: boolean;
  readonly hasMultipleHardlinks: boolean;
  readonly blockReason: ManualDeleteBlockReason | null;
  readonly blockMessage: string | null;
  readonly uninstallGuidance?: string | null | undefined;
  readonly installedGame: string | null;
}

export interface ManualDeleteInspectionSummary {
  readonly sessionId: string;
  readonly volumeId: string;
  readonly driveDisplayName: string;
  readonly mountPoint: string;
  readonly removalMode?: ManualRemovalMode | undefined;
  readonly targets: readonly ManualDeleteTargetInspection[];
  readonly eligibleTargets?: readonly ManualDeleteTargetInspection[] | undefined;
  readonly excludedTargets?: readonly ManualDeleteTargetInspection[] | undefined;
  readonly removableCount: number;
  readonly blockedCount: number;
  readonly totalEstimatedBytes: number;
  readonly hasInstalledGameFiles: boolean;
  readonly affectedGames: readonly string[];
}

export interface DeletedFileOutcome {
  readonly candidateId: string;
  readonly name: string;
  readonly path: string;
  readonly entryKind?: CleanupEntryKind | undefined;
  readonly deleted: boolean;
  readonly logicalBytes: number;
  readonly allocatedBytes: number;
  readonly skipReason: DeleteItemSkipReason | null;
  readonly message: string;
}

export interface PermanentDeleteReport {
  readonly deletionId: string;
  readonly volumeId: string;
  readonly driveDisplayName: string;
  readonly mountPoint: string;
  readonly removalMode?: ManualRemovalMode | undefined;
  readonly isStableVolumeId?: boolean | undefined;
  readonly recycleBinUnavailablePaths?: readonly string[] | undefined;
  readonly startedAt: string;
  readonly finishedAt: string;
  readonly status: CleanupBatchStatus;
  readonly requestedFilesCount: number;
  readonly deletedFilesCount: number;
  readonly skippedFilesCount: number;
  readonly deletedLogicalBytes: number;
  readonly deletedAllocatedBytes: number;
  readonly volumeFreeBytesBefore: number | null;
  readonly volumeFreeBytesAfter: number | null;
  readonly volumeFreeDeltaBytes: number | null;
  readonly freeSpaceExplanation: string;
  readonly itemOutcomes: readonly DeletedFileOutcome[];
}

export interface VerifiedPersonalRoot {
  readonly rootId: string;
  readonly volumeId: string;
  readonly rootPath: string;
  readonly label: string;
  readonly addedAt: string;
  readonly isAvailable: boolean;
}

export interface CleanupOverviewSnapshot {
  readonly selectedVolumeId: string | null;
  readonly suggestedUserTempPath: string | null;
  readonly staleBuildDays: number;
  readonly quarantineVault: QuarantineVaultStatus;
  readonly scopes: readonly CleanupScopeRoot[];
  readonly verifiedPersonalRoots?: readonly VerifiedPersonalRoot[] | undefined;
  readonly quarantineItems: readonly QuarantineItemRecord[];
  readonly latestBatch: CleanupBatchReport | null;
  readonly latestDeleteReport: PermanentDeleteReport | null;
  readonly startupRecoveryNotice: string | null;
  readonly runway: RunwayForecast | null;
}
