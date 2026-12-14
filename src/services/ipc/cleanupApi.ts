import { invokeCommand } from "./client";
import type {
  CleanupBatchReport,
  CleanupOverviewSnapshot,
  CleanupPreviewSummary,
  ManualDeleteInspectionSummary,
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
  executeCleanupMove(
    previewId: string,
    candidateIds: readonly string[],
  ): Promise<CleanupBatchReport>;
  executeCleanupDelete(
    previewId: string,
    candidateIds: readonly string[],
  ): Promise<PermanentDeleteReport>;
  restoreQuarantineItem(
    itemId: string,
    resolution: RestoreResolutionStrategy,
  ): Promise<RestoreItemResponse>;
  inspectManualDeleteTargets(
    volumeId: string,
    paths: readonly string[],
  ): Promise<ManualDeleteInspectionSummary>;
  executeManualDelete(sessionId: string): Promise<PermanentDeleteReport>;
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

  executeCleanupMove: (previewId, candidateIds) =>
    invokeCommand<CleanupBatchReport>("execute_cleanup_move", {
      previewId,
      candidateIds: [...candidateIds],
    }),

  executeCleanupDelete: (previewId, candidateIds) =>
    invokeCommand<PermanentDeleteReport>("execute_cleanup_delete", {
      previewId,
      candidateIds: [...candidateIds],
    }),

  restoreQuarantineItem: (itemId, resolution) =>
    invokeCommand<RestoreItemResponse>("restore_quarantine_item", {
      itemId,
      resolution,
    }),

  inspectManualDeleteTargets: (volumeId, paths) =>
    invokeCommand<ManualDeleteInspectionSummary>(
      "inspect_manual_delete_targets",
      {
        volumeId,
        paths: [...paths],
      },
    ),

  executeManualDelete: (sessionId) =>
    invokeCommand<PermanentDeleteReport>("execute_manual_delete", {
      sessionId,
    }),
};
