import { create, type StoreApi, type UseBoundStore } from "zustand";
import { normalizeIpcError } from "../../services/ipc/client";
import {
  type CleanupService,
  tauriCleanupApi,
} from "../../services/ipc/cleanupApi";
import type {
  CleanupBatchReport,
  CleanupOverviewSnapshot,
  CleanupPreviewSummary,
  PermanentDeleteReport,
  QuarantineItemRecord,
  RestoreItemResponse,
  RestoreResolutionStrategy,
} from "../../types/cleanup";
import type { GravityIpcError } from "../../types/ipc";
import type { RunwayForecast } from "../../types/runway";

export interface CleanupStoreState {
  overview: CleanupOverviewSnapshot | null;
  runwayByVolume: Record<string, RunwayForecast | undefined>;
  preview: CleanupPreviewSummary | null;
  previewByVolume: Record<string, CleanupPreviewSummary | undefined>;
  selectedCandidateIds: Record<string, boolean>;
  lastBatchReport: CleanupBatchReport | null;
  lastDeleteReport: PermanentDeleteReport | null;
  pendingRestoreConflict: {
    readonly item: QuarantineItemRecord;
    readonly response: RestoreItemResponse;
  } | null;
  isLoadingOverview: boolean;
  isMutatingScope: boolean;
  isPreviewing: boolean;
  isScanningDrive: boolean;
  scanningVolumeId: string | null;
  activeVolumeId: string | null;
  isMoving: boolean;
  isDeleting: boolean;
  restoringItemId: string | null;
  error: GravityIpcError | null;
  statusBanner: string | null;
  overviewSeq: number;
  scanSeq: number;
  runwaySeqByVolume: Record<string, number>;

  syncActiveVolumePreview: (volumeId: string | null) => void;

  loadOverview: (volumeId: string | null) => Promise<void>;
  loadRunwayForVolume: (volumeId: string) => Promise<void>;
  browseFolderPath: (title?: string) => Promise<string | null>;
  addScope: (rootPath: string, volumeId: string | null) => Promise<boolean>;
  toggleScopeEnabled: (
    scopeId: string,
    enabled: boolean,
    volumeId: string | null,
  ) => Promise<void>;
  removeScope: (scopeId: string, volumeId: string | null) => Promise<void>;
  setQuarantineLocation: (
    customPath: string | null,
    volumeId: string | null,
  ) => Promise<void>;
  setStaleBuildDays: (days: number, volumeId: string | null) => Promise<void>;
  runPreview: (volumeId: string | null) => Promise<void>;
  runDriveScan: (volumeId: string) => Promise<void>;
  cancelActiveOp: () => Promise<void>;
  toggleCandidateSelection: (candidateId: string) => void;
  selectSafeTempCandidates: () => void;
  clearCandidateSelection: () => void;
  executeApprovedMove: (volumeId: string | null) => Promise<CleanupBatchReport | null>;
  executeApprovedDelete: (
    volumeId: string | null,
  ) => Promise<PermanentDeleteReport | null>;
  restoreItem: (
    item: QuarantineItemRecord,
    resolution: RestoreResolutionStrategy,
    volumeId: string | null,
  ) => Promise<RestoreItemResponse | null>;
  clearRestoreConflict: () => void;
  clearMessages: () => void;
}

export function createCleanupStore(
  api: CleanupService = tauriCleanupApi,
): UseBoundStore<StoreApi<CleanupStoreState>> {
  return create<CleanupStoreState>((set, get) => ({
    overview: null,
    runwayByVolume: {},
    preview: null,
    previewByVolume: {},
    selectedCandidateIds: {},
    lastBatchReport: null,
    lastDeleteReport: null,
    pendingRestoreConflict: null,
    isLoadingOverview: false,
    isMutatingScope: false,
    isPreviewing: false,
    isScanningDrive: false,
    scanningVolumeId: null,
    activeVolumeId: null,
    isMoving: false,
    isDeleting: false,
    restoringItemId: null,
    error: null,
    statusBanner: null,
    overviewSeq: 0,
    scanSeq: 0,
    runwaySeqByVolume: {},

    syncActiveVolumePreview: (volumeId) => {
      set((prev) => {
        const switchedVolume =
          prev.activeVolumeId !== null && prev.activeVolumeId !== volumeId;
        const nextScanSeq =
          switchedVolume ||
          (prev.scanningVolumeId !== null && prev.scanningVolumeId !== volumeId)
            ? prev.scanSeq + 1
            : prev.scanSeq;

        if (volumeId === null) {
          return {
            activeVolumeId: null,
            scanSeq: nextScanSeq,
            isScanningDrive: switchedVolume ? false : prev.isScanningDrive,
            isPreviewing: switchedVolume ? false : prev.isPreviewing,
            preview: null,
            selectedCandidateIds: {},
          };
        }
        const stored =
          prev.previewByVolume[volumeId] ??
          (prev.preview?.targetVolumeId === volumeId ? prev.preview : null);
        const nextByVol =
          stored && !prev.previewByVolume[volumeId]
            ? { ...prev.previewByVolume, [volumeId]: stored }
            : prev.previewByVolume;

        if (
          prev.activeVolumeId === volumeId &&
          prev.scanSeq === nextScanSeq &&
          prev.preview?.previewId === stored?.previewId &&
          prev.preview === stored &&
          nextByVol === prev.previewByVolume
        ) {
          return prev;
        }
        return {
          activeVolumeId: volumeId,
          scanSeq: nextScanSeq,
          isScanningDrive:
            prev.scanningVolumeId !== null && prev.scanningVolumeId !== volumeId
              ? false
              : prev.isScanningDrive,
          isPreviewing:
            prev.scanningVolumeId !== null && prev.scanningVolumeId !== volumeId
              ? false
              : prev.isPreviewing,
          previewByVolume: nextByVol,
          preview: stored,
          selectedCandidateIds: switchedVolume ? {} : prev.selectedCandidateIds,
          statusBanner: switchedVolume ? null : prev.statusBanner,
          error: switchedVolume ? null : prev.error,
        };
      });
    },

    loadOverview: async (volumeId) => {
      const nextSeq = get().overviewSeq + 1;
      set((prev) => ({
        overviewSeq: nextSeq,
        isLoadingOverview: prev.overview === null,
        error: null,
      }));
      try {
        const snap = await api.getCleanupOverview(volumeId);
        if (get().overviewSeq === nextSeq) {
          set((prev) => ({
            overview: snap,
            runwayByVolume:
              volumeId !== null && snap.runway !== null
                ? { ...prev.runwayByVolume, [volumeId]: snap.runway }
                : prev.runwayByVolume,
            lastBatchReport: prev.lastBatchReport ?? snap.latestBatch,
            lastDeleteReport: prev.lastDeleteReport ?? snap.latestDeleteReport,
            isLoadingOverview: false,
            error: null,
          }));
        }
      } catch (err: unknown) {
        if (get().overviewSeq === nextSeq) {
          set({
            isLoadingOverview: false,
            error: normalizeIpcError(err),
          });
        }
      }
    },

    loadRunwayForVolume: async (volumeId) => {
      const nextSeq = (get().runwaySeqByVolume[volumeId] ?? 0) + 1;
      set((prev) => ({
        runwaySeqByVolume: { ...prev.runwaySeqByVolume, [volumeId]: nextSeq },
      }));
      try {
        const forecast = await api.getVolumeRunway(volumeId);
        if (get().runwaySeqByVolume[volumeId] === nextSeq) {
          set((prev) => ({
            runwayByVolume: { ...prev.runwayByVolume, [volumeId]: forecast },
          }));
        }
      } catch {
        // Non-fatal on Overview/History secondary runway card
      }
    },

    browseFolderPath: async (title) => {
      try {
        return await api.pickCleanupFolder(title);
      } catch (err: unknown) {
        set({ error: normalizeIpcError(err) });
        return null;
      }
    },

    addScope: async (rootPath, volumeId) => {
      set({ isMutatingScope: true, error: null, statusBanner: null });
      try {
        const snap = await api.addCleanupScope(rootPath, volumeId);
        set({
          overview: snap,
          isMutatingScope: false,
          statusBanner: `Added cleanup location '${rootPath.trim()}'.`,
        });
        return true;
      } catch (err: unknown) {
        set({
          isMutatingScope: false,
          error: normalizeIpcError(err),
        });
        return false;
      }
    },

    toggleScopeEnabled: async (scopeId, enabled, volumeId) => {
      set({ isMutatingScope: true, error: null });
      try {
        const snap = await api.setCleanupScopeEnabled(
          scopeId,
          enabled,
          volumeId,
        );
        set({
          overview: snap,
          isMutatingScope: false,
        });
      } catch (err: unknown) {
        set({
          isMutatingScope: false,
          error: normalizeIpcError(err),
        });
      }
    },

    removeScope: async (scopeId, volumeId) => {
      set({ isMutatingScope: true, error: null, statusBanner: null });
      try {
        const snap = await api.removeCleanupScope(scopeId, volumeId);
        set((prev) => ({
          overview: snap,
          isMutatingScope: false,
          preview:
            prev.preview !== null
              ? {
                  ...prev.preview,
                  candidates: prev.preview.candidates.filter(
                    (c) => c.scopeId !== scopeId,
                  ),
                }
              : null,
          statusBanner: "Removed cleanup scan location.",
        }));
      } catch (err: unknown) {
        set({
          isMutatingScope: false,
          error: normalizeIpcError(err),
        });
      }
    },

    setQuarantineLocation: async (customPath, volumeId) => {
      set({ isMutatingScope: true, error: null, statusBanner: null });
      try {
        const snap = await api.setCleanupQuarantineLocation(
          customPath,
          volumeId,
        );
        set({
          overview: snap,
          isMutatingScope: false,
          statusBanner: customPath
            ? `Updated Quarantine Vault to '${snap.quarantineVault.rootPath}'.`
            : "Restored default app-local Quarantine Vault.",
        });
      } catch (err: unknown) {
        set({
          isMutatingScope: false,
          error: normalizeIpcError(err),
        });
      }
    },

    setStaleBuildDays: async (days, volumeId) => {
      set({ isMutatingScope: true, error: null });
      try {
        const snap = await api.setCleanupStaleBuildDays(days, volumeId);
        set({
          overview: snap,
          isMutatingScope: false,
          statusBanner: `Build artifact staleness threshold set to ${days} days.`,
        });
      } catch (err: unknown) {
        set({
          isMutatingScope: false,
          error: normalizeIpcError(err),
        });
      }
    },

    runPreview: async (volumeId) => {
      const nextScanSeq = get().scanSeq + 1;
      set({
        scanSeq: nextScanSeq,
        isPreviewing: true,
        scanningVolumeId: volumeId,
        error: null,
        statusBanner: null,
        selectedCandidateIds: {},
      });
      try {
        const summary = await api.previewCleanupCandidates(volumeId);
        const targetVid = summary.targetVolumeId ?? volumeId;
        set((prev) => {
          const existingForVol =
            targetVid !== null ? prev.previewByVolume[targetVid] : undefined;
          // Preserve previous valid result if cancelled with 0 partial results
          const effectiveSummary =
            summary.wasCancelled &&
            summary.candidates.length === 0 &&
            existingForVol !== undefined
              ? existingForVol
              : summary;
          const nextByVol =
            targetVid !== null
              ? { ...prev.previewByVolume, [targetVid]: effectiveSummary }
              : prev.previewByVolume;
          const stillSameContext = prev.scanSeq === nextScanSeq;
          return {
            previewByVolume: nextByVol,
            preview: stillSameContext ? effectiveSummary : prev.preview,
            selectedCandidateIds: stillSameContext
              ? {}
              : prev.selectedCandidateIds,
            isPreviewing: stillSameContext ? false : prev.isPreviewing,
            scanningVolumeId: stillSameContext ? null : prev.scanningVolumeId,
            statusBanner: stillSameContext
              ? summary.wasCancelled
                ? "Cleanup check cancelled."
                : summary.candidates.length === 0
                  ? "No qualifying disposable temporary files found in the selected locations."
                  : `Found ${summary.candidates.length} temporary file(s) ready for review.`
              : prev.statusBanner,
          };
        });
      } catch (err: unknown) {
        if (get().scanSeq === nextScanSeq) {
          set({
            isPreviewing: false,
            scanningVolumeId: null,
            error: normalizeIpcError(err),
          });
        }
      }
    },

    runDriveScan: async (volumeId) => {
      const nextScanSeq = get().scanSeq + 1;
      set({
        scanSeq: nextScanSeq,
        isScanningDrive: true,
        scanningVolumeId: volumeId,
        error: null,
        statusBanner: null,
        selectedCandidateIds: {},
      });
      try {
        const summary = await api.scanDriveCleanupCandidates(volumeId);
        const targetVid = summary.targetVolumeId ?? volumeId;
        set((prev) => {
          const existingForVol = prev.previewByVolume[targetVid];
          const effectiveSummary =
            summary.wasCancelled &&
            summary.candidates.length === 0 &&
            existingForVol !== undefined
              ? existingForVol
              : summary;
          const nextByVol = {
            ...prev.previewByVolume,
            [targetVid]: effectiveSummary,
          };
          const stillSameContext = prev.scanSeq === nextScanSeq;
          return {
            previewByVolume: nextByVol,
            preview: stillSameContext ? effectiveSummary : prev.preview,
            selectedCandidateIds: stillSameContext
              ? {}
              : prev.selectedCandidateIds,
            isScanningDrive: stillSameContext ? false : prev.isScanningDrive,
            scanningVolumeId: stillSameContext ? null : prev.scanningVolumeId,
            statusBanner: stillSameContext
              ? summary.wasCancelled
                ? existingForVol && summary.candidates.length === 0
                  ? "Temporary-file scan cancelled — kept previous results."
                  : `Temporary-file scan cancelled — showing ${summary.candidates.length} partial file(s).`
                : summary.candidates.length === 0
                  ? "No qualifying disposable temporary files found — nothing needs cleanup right now."
                  : `Found ${summary.candidates.length} temporary file(s) sorted largest first.`
              : prev.statusBanner,
          };
        });
      } catch (err: unknown) {
        if (get().scanSeq === nextScanSeq) {
          set({
            isScanningDrive: false,
            scanningVolumeId: null,
            error: normalizeIpcError(err),
          });
        }
      }
    },

    cancelActiveOp: async () => {
      try {
        await api.cancelCleanupOperation();
      } catch {
        // Ignore non-fatal cancel race
      }
    },

    toggleCandidateSelection: (candidateId) => {
      set((prev) => {
        const next = { ...prev.selectedCandidateIds };
        if (next[candidateId]) {
          delete next[candidateId];
        } else {
          next[candidateId] = true;
        }
        return { selectedCandidateIds: next };
      });
    },

    selectSafeTempCandidates: () => {
      const curPreview = get().preview;
      if (!curPreview) {
        return;
      }
      const next: Record<string, boolean> = { ...get().selectedCandidateIds };
      for (const cand of curPreview.candidates) {
        if (cand.safetyLevel === "safe_temp") {
          next[cand.candidateId] = true;
        }
      }
      set({ selectedCandidateIds: next });
    },

    clearCandidateSelection: () => {
      set({ selectedCandidateIds: {} });
    },

    executeApprovedMove: async (volumeId) => {
      const curPreview = get().preview;
      if (!curPreview) {
        return null;
      }
      const selectedIds = Object.keys(get().selectedCandidateIds).filter(
        (id) => get().selectedCandidateIds[id],
      );
      if (selectedIds.length === 0) {
        return null;
      }

      set({ isMoving: true, error: null, statusBanner: null });
      try {
        const report = await api.executeCleanupMove(
          curPreview.previewId,
          selectedIds,
        );
        const movedSet = new Set(
          report.itemOutcomes.filter((o) => o.moved).map((o) => o.candidateId),
        );
        const snap = await api.getCleanupOverview(volumeId);

        set((prev) => {
          const remainingCandidates = prev.preview
            ? prev.preview.candidates.filter(
                (c) => !movedSet.has(c.candidateId),
              )
            : [];
          const nextSelected: Record<string, boolean> = {};
          for (const [k, v] of Object.entries(prev.selectedCandidateIds)) {
            if (v && !movedSet.has(k)) {
              nextSelected[k] = true;
            }
          }
          const updatedPreview = prev.preview
            ? {
                ...prev.preview,
                candidates: remainingCandidates,
                totalAllocatedBytes: remainingCandidates.reduce(
                  (acc, c) => acc + c.allocatedBytes,
                  0,
                ),
                totalLogicalBytes: remainingCandidates.reduce(
                  (acc, c) => acc + c.logicalBytes,
                  0,
                ),
              }
            : null;
          const pVid = updatedPreview?.targetVolumeId ?? volumeId;
          return {
            isMoving: false,
            overview: snap,
            lastBatchReport: report,
            selectedCandidateIds: nextSelected,
            preview: updatedPreview,
            previewByVolume:
              pVid && updatedPreview
                ? { ...prev.previewByVolume, [pVid]: updatedPreview }
                : prev.previewByVolume,
            statusBanner: `Moved ${report.movedItemsCount} of ${report.requestedItemsCount} item(s) to Quarantine${
              report.skippedItemsCount > 0
                ? ` (${report.skippedItemsCount} skipped during pre-move recheck)`
                : ""
            }.`,
          };
        });
        return report;
      } catch (err: unknown) {
        set({
          isMoving: false,
          error: normalizeIpcError(err),
        });
        return null;
      }
    },

    executeApprovedDelete: async (volumeId) => {
      const curPreview = get().preview;
      if (!curPreview) {
        return null;
      }
      const selectedIds = Object.keys(get().selectedCandidateIds).filter(
        (id) => get().selectedCandidateIds[id],
      );
      if (selectedIds.length === 0) {
        return null;
      }

      set({ isDeleting: true, error: null, statusBanner: null });
      try {
        const report = await api.executeCleanupDelete(
          curPreview.previewId,
          selectedIds,
        );
        const deletedSet = new Set(
          report.itemOutcomes
            .filter((o) => o.deleted)
            .map((o) => o.candidateId),
        );
        const snap = await api.getCleanupOverview(volumeId);

        set((prev) => {
          const remainingCandidates = prev.preview
            ? prev.preview.candidates.filter(
                (c) => !deletedSet.has(c.candidateId),
              )
            : [];
          const nextSelected: Record<string, boolean> = {};
          for (const [k, v] of Object.entries(prev.selectedCandidateIds)) {
            if (v && !deletedSet.has(k)) {
              nextSelected[k] = true;
            }
          }
          const updatedPreview = prev.preview
            ? {
                ...prev.preview,
                candidates: remainingCandidates,
                totalAllocatedBytes: remainingCandidates.reduce(
                  (acc, c) => acc + c.allocatedBytes,
                  0,
                ),
                totalLogicalBytes: remainingCandidates.reduce(
                  (acc, c) => acc + c.logicalBytes,
                  0,
                ),
              }
            : null;
          const pVid = updatedPreview?.targetVolumeId ?? volumeId;
          return {
            isDeleting: false,
            overview: snap,
            lastDeleteReport: report,
            selectedCandidateIds: nextSelected,
            preview: updatedPreview,
            previewByVolume:
              pVid && updatedPreview
                ? { ...prev.previewByVolume, [pVid]: updatedPreview }
                : prev.previewByVolume,
            statusBanner: `Permanently deleted ${report.deletedFilesCount} of ${report.requestedFilesCount} selected file(s)${
              report.skippedFilesCount > 0
                ? ` (${report.skippedFilesCount} skipped safely during handle verification)`
                : ""
            }.`,
          };
        });
        return report;
      } catch (err: unknown) {
        set({
          isDeleting: false,
          error: normalizeIpcError(err),
        });
        return null;
      }
    },

    restoreItem: async (item, resolution, volumeId) => {
      set({
        restoringItemId: item.itemId,
        error: null,
        statusBanner: null,
      });
      try {
        const res = await api.restoreQuarantineItem(item.itemId, resolution);
        const snap = await api.getCleanupOverview(volumeId);

        if (res.restored) {
          set({
            restoringItemId: null,
            overview: snap,
            pendingRestoreConflict: null,
            statusBanner: res.message,
          });
        } else if (res.conflict !== null) {
          set({
            restoringItemId: null,
            overview: snap,
            pendingRestoreConflict: {
              item: res.updatedItem ?? item,
              response: res,
            },
          });
        } else {
          set({
            restoringItemId: null,
            overview: snap,
            statusBanner: res.message,
          });
        }
        return res;
      } catch (err: unknown) {
        set({
          restoringItemId: null,
          error: normalizeIpcError(err),
        });
        return null;
      }
    },

    clearRestoreConflict: () => {
      set({ pendingRestoreConflict: null });
    },

    clearMessages: () => {
      set({ error: null, statusBanner: null });
    },
  }));
}

export const useCleanupStore = createCleanupStore();
