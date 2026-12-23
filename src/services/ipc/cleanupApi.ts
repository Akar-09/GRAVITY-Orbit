import { invokeCommand } from "./client";
import type {
  BatchSafetyInspectionResponse,
  CleanupBatchReport,
  CleanupConfirmationOperation,
  CleanupConfirmationSummary,
  CleanupOverviewSnapshot,
  CleanupPreviewSummary,
  ManualDeleteInspectionSummary,
  ManualRemovalMode,
  PermanentDeleteReport,
  RestoreItemResponse,
  RestoreResolutionStrategy,
} from "../../types/cleanup";
import type { RunwayForecast } from "../../types/runway";

export interface CleanupService {
  getCleanupOverview(volumeId?: string | null): Promise<CleanupOverviewSnapshot>;
  getVolumeRunway(volumeId: string): Promise<RunwayForecast>;
  pickCleanupFolder(title?: string): Promise<string | null>;
  addCleanupScope(
    rootPath: string,
    selectedVolumeId?: string | null,
  ): Promise<CleanupOverviewSnapshot>;
  setCleanupScopeEnabled(
    scopeId: string,
    enabled: boolean,
    selectedVolumeId?: string | null,
  ): Promise<CleanupOverviewSnapshot>;
  removeCleanupScope(
    scopeId: string,
    selectedVolumeId?: string | null,
  ): Promise<CleanupOverviewSnapshot>;
  setCleanupQuarantineLocation(
    customPath: string | null,
    selectedVolumeId?: string | null,
  ): Promise<CleanupOverviewSnapshot>;
  setCleanupStaleBuildDays(
    days: number,
    selectedVolumeId?: string | null,
  ): Promise<CleanupOverviewSnapshot>;
  previewCleanupCandidates(
    volumeId?: string | null,
  ): Promise<CleanupPreviewSummary>;
  scanDriveCleanupCandidates(volumeId: string): Promise<CleanupPreviewSummary>;
  cancelCleanupOperation(): Promise<boolean>;
  prepareCleanupConfirmation(
    previewId: string,
    operation: CleanupConfirmationOperation,
    candidateIds: readonly string[],
  ): Promise<CleanupConfirmationSummary>;
  revokeCleanupConfirmations?(params?: {
    confirmationId?: string | null;
    previewId?: string | null;
    volumeId?: string | null;
  }): Promise<number>;
  executeCleanupMove(
    confirmationId: string,
    previewId: string,
    candidateIds: readonly string[],
  ): Promise<CleanupBatchReport>;
  executeCleanupDelete(
    confirmationId: string,
    previewId: string,
    candidateIds: readonly string[],
  ): Promise<PermanentDeleteReport>;
  restoreQuarantineItem(
    itemId: string,
    resolution: RestoreResolutionStrategy,
  ): Promise<RestoreItemResponse>;
  inspectFilesSafety?(
    volumeId: string,
    paths: readonly string[],
  ): Promise<BatchSafetyInspectionResponse>;
  inspectManualDeleteTargets(
    volumeId: string,
    paths: readonly string[],
    removalMode?: ManualRemovalMode,
  ): Promise<ManualDeleteInspectionSummary>;
  executeManualDelete(sessionId: string): Promise<PermanentDeleteReport>;
  revokeManualDeleteSessions?(params?: {
    sessionId?: string | null;
    volumeId?: string | null;
  }): Promise<number>;
  revokeCleanupPreviewSession?(params?: {
    previewId?: string | null;
    volumeId?: string | null;
  }): Promise<boolean>;
  addVerifiedPersonalRoot?(
    rootPath: string,
    selectedVolumeId?: string | null,
  ): Promise<CleanupOverviewSnapshot>;
  removeVerifiedPersonalRoot?(
    rootId: string,
    selectedVolumeId?: string | null,
  ): Promise<CleanupOverviewSnapshot>;
}

export const tauriCleanupApi: CleanupService = {
  getCleanupOverview: (volumeId) =>
    invokeCommand<CleanupOverviewSnapshot>("get_cleanup_overview", {
      volumeId: volumeId ?? null,
    }),

  getVolumeRunway: (volumeId) =>
    invokeCommand<RunwayForecast>("get_volume_runway", { volumeId }),

  pickCleanupFolder: (title) =>
    invokeCommand<string | null>("pick_cleanup_folder", {
      title: title ?? null,
    }),

  addCleanupScope: (rootPath, selectedVolumeId) =>
    invokeCommand<CleanupOverviewSnapshot>("add_cleanup_scope", {
      rootPath,
      selectedVolumeId: selectedVolumeId ?? null,
    }),

  setCleanupScopeEnabled: (scopeId, enabled, selectedVolumeId) =>
    invokeCommand<CleanupOverviewSnapshot>("set_cleanup_scope_enabled", {
      scopeId,
      enabled,
      selectedVolumeId: selectedVolumeId ?? null,
    }),

  removeCleanupScope: (scopeId, selectedVolumeId) =>
    invokeCommand<CleanupOverviewSnapshot>("remove_cleanup_scope", {
      scopeId,
      selectedVolumeId: selectedVolumeId ?? null,
    }),

  setCleanupQuarantineLocation: (customPath, selectedVolumeId) =>
    invokeCommand<CleanupOverviewSnapshot>("set_cleanup_quarantine_location", {
      customPath,
      selectedVolumeId: selectedVolumeId ?? null,
    }),

  setCleanupStaleBuildDays: (days, selectedVolumeId) =>
    invokeCommand<CleanupOverviewSnapshot>("set_cleanup_stale_build_days", {
      days,
      selectedVolumeId: selectedVolumeId ?? null,
    }),

  previewCleanupCandidates: (volumeId) =>
    invokeCommand<CleanupPreviewSummary>("preview_cleanup_candidates", {
      volumeId: volumeId ?? null,
    }),

  scanDriveCleanupCandidates: (volumeId) =>
    invokeCommand<CleanupPreviewSummary>("scan_drive_cleanup_candidates", {
      volumeId,
    }),

  cancelCleanupOperation: () =>
    invokeCommand<boolean>("cancel_cleanup_operation"),

  prepareCleanupConfirmation: (previewId, operation, candidateIds) =>
    invokeCommand<CleanupConfirmationSummary>("prepare_cleanup_confirmation", {
      previewId,
      operation,
      candidateIds: [...candidateIds],
    }),

  revokeCleanupConfirmations: (params) =>
    invokeCommand<number>("revoke_cleanup_confirmations", {
      confirmationId: params?.confirmationId ?? null,
      previewId: params?.previewId ?? null,
      volumeId: params?.volumeId ?? null,
    }),

  executeCleanupMove: (confirmationId, previewId, candidateIds) =>
    invokeCommand<CleanupBatchReport>("execute_cleanup_move", {
      confirmationId,
      previewId,
      candidateIds: [...candidateIds],
    }),

  executeCleanupDelete: (confirmationId, previewId, candidateIds) =>
    invokeCommand<PermanentDeleteReport>("execute_cleanup_delete", {
      confirmationId,
      previewId,
      candidateIds: [...candidateIds],
    }),

  restoreQuarantineItem: (itemId, resolution) =>
    invokeCommand<RestoreItemResponse>("restore_quarantine_item", {
      itemId,
      resolution,
    }),

  inspectFilesSafety: (volumeId, paths) =>
    invokeCommand<BatchSafetyInspectionResponse>("inspect_files_safety", {
      volumeId,
      paths: [...paths],
    }),

  inspectManualDeleteTargets: (volumeId, paths, removalMode) =>
    invokeCommand<ManualDeleteInspectionSummary>(
      "inspect_manual_delete_targets",
      {
        volumeId,
        paths: [...paths],
        removalMode: removalMode ?? "recycle_bin",
      },
    ),

  executeManualDelete: (sessionId) =>
    invokeCommand<PermanentDeleteReport>("execute_manual_delete", {
      sessionId,
    }),

  revokeManualDeleteSessions: (params) =>
    invokeCommand<number>("revoke_manual_delete_sessions", {
      sessionId: params?.sessionId ?? null,
      volumeId: params?.volumeId ?? null,
    }),

  revokeCleanupPreviewSession: (params) =>
    invokeCommand<boolean>("revoke_cleanup_preview_session", {
      previewId: params?.previewId ?? null,
      volumeId: params?.volumeId ?? null,
    }),

  addVerifiedPersonalRoot: (rootPath, selectedVolumeId) =>
    invokeCommand<CleanupOverviewSnapshot>("add_verified_personal_root", {
      rootPath,
      selectedVolumeId: selectedVolumeId ?? null,
    }),

  removeVerifiedPersonalRoot: (rootId, selectedVolumeId) =>
    invokeCommand<CleanupOverviewSnapshot>("remove_verified_personal_root", {
      rootId,
      selectedVolumeId: selectedVolumeId ?? null,
    }),
};
