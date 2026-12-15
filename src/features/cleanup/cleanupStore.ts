import { create, type StoreApi, type UseBoundStore } from "zustand";
import { normalizeIpcError } from "../../services/ipc/client";
import {
  type CleanupService,
  tauriCleanupApi,
} from "../../services/ipc/cleanupApi";
import type {
  CleanupBatchReport,
  CleanupConfirmationOperation,
  CleanupConfirmationSummary,
  CleanupOverviewSnapshot,
  CleanupPreviewSummary,
  PermanentDeleteReport,
  QuarantineItemRecord,
  RestoreItemResponse,
  RestoreResolutionStrategy,
} from "../../types/cleanup";
import type { GravityIpcError } from "../../types/ipc";
import type { RunwayForecast } from "../../types/runway";

let defaultCleanupService: CleanupService = tauriCleanupApi;

export function setCleanupServiceForTests(
  service: CleanupService | null,
): void {
  defaultCleanupService = service ?? tauriCleanupApi;
}

export interface CleanupStoreState {
  overview: CleanupOverviewSnapshot | null;
  runwayByVolume: Record<string, RunwayForecast | undefined>;
  preview: CleanupPreviewSummary | null;
  previewByVolume: Record<string, CleanupPreviewSummary | undefined>;
  selectedCandidateIds: Record<string, boolean>;
  activeModalKind: CleanupConfirmationOperation | null;
  activeConfirmation: CleanupConfirmationSummary | null;
  isPreparingConfirmation: boolean;
  confirmSeq: number;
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
  openCleanupConfirmation: (
    operation: CleanupConfirmationOperation,
    volumeId: string | null,
  ) => Promise<void>;
  cancelCleanupConfirmation: (volumeId?: string | null) => void;
  invalidateCleanupPreviewForScan: (volumeId?: string | null) => void;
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
  customApi?: CleanupService,
): UseBoundStore<StoreApi<CleanupStoreState>> {
  const getApi = (): CleanupService => customApi ?? defaultCleanupService;
  return create<CleanupStoreState>((set, get) => ({
    overview: null,
    runwayByVolume: {},
    preview: null,
    previewByVolume: {},
    selectedCandidateIds: {},
    activeModalKind: null,
    activeConfirmation: null,
    isPreparingConfirmation: false,
    confirmSeq: 0,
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
      const prevSnapshot = get();
      const switchedOut =
        prevSnapshot.activeVolumeId !== null &&
        prevSnapshot.activeVolumeId !== volumeId;
      if (switchedOut) {
        void getApi().revokeCleanupConfirmations?.({
          confirmationId: prevSnapshot.activeConfirmation?.confirmationId ?? null,
          volumeId: prevSnapshot.activeVolumeId,
        });
      }
      set((prev) => {
        const switchedVolume =
          prev.activeVolumeId !== null && prev.activeVolumeId !== volumeId;
        const nextScanSeq =
          switchedVolume ||
          (prev.scanningVolumeId !== null && prev.scanningVolumeId !== volumeId)
            ? prev.scanSeq + 1
            : prev.scanSeq;
        const nextConfirmSeq = switchedVolume
          ? prev.confirmSeq + 1
          : prev.confirmSeq;

        if (volumeId === null) {
          return {
            activeVolumeId: null,
            scanSeq: nextScanSeq,
            confirmSeq: nextConfirmSeq,
            activeModalKind: switchedVolume ? null : prev.activeModalKind,
            activeConfirmation: switchedVolume ? null : prev.activeConfirmation,
            isPreparingConfirmation: switchedVolume
              ? false
              : prev.isPreparingConfirmation,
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
          prev.confirmSeq === nextConfirmSeq &&
          prev.preview?.previewId === stored?.previewId &&
          prev.preview === stored &&
          nextByVol === prev.previewByVolume
        ) {
          return prev;
        }
        return {
          activeVolumeId: volumeId,
          scanSeq: nextScanSeq,
          confirmSeq: nextConfirmSeq,
          activeModalKind: switchedVolume ? null : prev.activeModalKind,
          activeConfirmation: switchedVolume ? null : prev.activeConfirmation,
          isPreparingConfirmation: switchedVolume
            ? false
            : prev.isPreparingConfirmation,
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
      const api = getApi();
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
      const api = getApi();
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
        return await getApi().pickCleanupFolder(title);
      } catch (err: unknown) {
        set({ error: normalizeIpcError(err) });
        return null;
      }
    },

    addScope: async (rootPath, volumeId) => {
      const api = getApi();
      set((prev) => ({
        confirmSeq: prev.confirmSeq + 1,
        activeModalKind: null,
        activeConfirmation: null,
        isPreparingConfirmation: false,
        isMutatingScope: true,
        error: null,
        statusBanner: null,
      }));
      void api.revokeCleanupPreviewSession?.({ volumeId });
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
      const api = getApi();
      set((prev) => ({
        confirmSeq: prev.confirmSeq + 1,
        activeModalKind: null,
        activeConfirmation: null,
        isPreparingConfirmation: false,
        isMutatingScope: true,
        error: null,
      }));
      void api.revokeCleanupPreviewSession?.({ volumeId });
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
      const api = getApi();
      set((prev) => ({
        confirmSeq: prev.confirmSeq + 1,
        activeModalKind: null,
        activeConfirmation: null,
        isPreparingConfirmation: false,
        isMutatingScope: true,
        error: null,
        statusBanner: null,
      }));
      void api.revokeCleanupPreviewSession?.({ volumeId });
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
      const api = getApi();
      const prevConf = get().activeConfirmation;
      set((prev) => ({
        confirmSeq: prev.confirmSeq + 1,
        activeModalKind: null,
        activeConfirmation: null,
        isPreparingConfirmation: false,
        isMutatingScope: true,
        error: null,
        statusBanner: null,
      }));
      void api.revokeCleanupConfirmations?.({
        confirmationId: prevConf?.confirmationId ?? null,
        volumeId,
      });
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
      const api = getApi();
      set((prev) => ({
        confirmSeq: prev.confirmSeq + 1,
        activeModalKind: null,
        activeConfirmation: null,
        isPreparingConfirmation: false,
        isMutatingScope: true,
        error: null,
      }));
      void api.revokeCleanupPreviewSession?.({ volumeId });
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
      const api = getApi();
      const prevConf = get().activeConfirmation;
      const nextScanSeq = get().scanSeq + 1;
      set((prev) => ({
        scanSeq: nextScanSeq,
        confirmSeq: prev.confirmSeq + 1,
        activeModalKind: null,
        activeConfirmation: null,
        isPreparingConfirmation: false,
        isPreviewing: true,
        scanningVolumeId: volumeId,
        error: null,
        statusBanner: null,
        selectedCandidateIds: {},
      }));
      void api.revokeCleanupConfirmations?.({
        confirmationId: prevConf?.confirmationId ?? null,
        volumeId,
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
      const api = getApi();
      const prevConf = get().activeConfirmation;
      const nextScanSeq = get().scanSeq + 1;
      set((prev) => ({
        scanSeq: nextScanSeq,
        confirmSeq: prev.confirmSeq + 1,
        activeModalKind: null,
        activeConfirmation: null,
        isPreparingConfirmation: false,
        isScanningDrive: true,
        scanningVolumeId: volumeId,
        error: null,
        statusBanner: null,
        selectedCandidateIds: {},
      }));
      void api.revokeCleanupConfirmations?.({
        confirmationId: prevConf?.confirmationId ?? null,
        volumeId,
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
      const api = getApi();
      const prevConf = get().activeConfirmation;
      set((prev) => ({
        confirmSeq: prev.confirmSeq + 1,
        activeModalKind: null,
        activeConfirmation: null,
        isPreparingConfirmation: false,
      }));
      void api.revokeCleanupConfirmations?.({
        confirmationId: prevConf?.confirmationId ?? null,
        volumeId: get().activeVolumeId,
      });
      try {
        await api.cancelCleanupOperation();
      } catch {
        // Ignore non-fatal cancel race
      }
    },

    toggleCandidateSelection: (candidateId) => {
      const prevConf = get().activeConfirmation;
      const activeVol = get().activeVolumeId ?? prevConf?.volumeId ?? null;
      set((prev) => {
        const next = { ...prev.selectedCandidateIds };
        if (next[candidateId]) {
          delete next[candidateId];
        } else {
          next[candidateId] = true;
        }
        return {
          selectedCandidateIds: next,
          confirmSeq: prev.confirmSeq + 1,
          activeModalKind: null,
          activeConfirmation: null,
          isPreparingConfirmation: false,
        };
      });
      void getApi().revokeCleanupConfirmations?.({
        confirmationId: prevConf?.confirmationId ?? null,
        volumeId: activeVol,
      });
    },

    selectSafeTempCandidates: () => {
      const curPreview = get().preview;
      if (!curPreview) {
        return;
      }
      const prevConf = get().activeConfirmation;
      const activeVol =
        get().activeVolumeId ?? curPreview.targetVolumeId ?? null;
      const next: Record<string, boolean> = { ...get().selectedCandidateIds };
      for (const cand of curPreview.candidates) {
        if (cand.safetyLevel === "safe_temp") {
          next[cand.candidateId] = true;
        }
      }
      set((prev) => ({
        selectedCandidateIds: next,
        confirmSeq: prev.confirmSeq + 1,
        activeModalKind: null,
        activeConfirmation: null,
        isPreparingConfirmation: false,
      }));
      void getApi().revokeCleanupConfirmations?.({
        confirmationId: prevConf?.confirmationId ?? null,
        volumeId: activeVol,
      });
    },

    clearCandidateSelection: () => {
      const prevConf = get().activeConfirmation;
      const activeVol = get().activeVolumeId ?? prevConf?.volumeId ?? null;
      set((prev) => ({
        selectedCandidateIds: {},
        confirmSeq: prev.confirmSeq + 1,
        activeModalKind: null,
        activeConfirmation: null,
        isPreparingConfirmation: false,
      }));
      void getApi().revokeCleanupConfirmations?.({
        confirmationId: prevConf?.confirmationId ?? null,
        volumeId: activeVol,
      });
    },

    openCleanupConfirmation: async (operation, volumeId) => {
      const api = getApi();
      const curPreview = get().preview;
      if (!curPreview || !curPreview.previewId) {
        return;
      }
      const selectedIds = Object.keys(get().selectedCandidateIds).filter(
        (id) => get().selectedCandidateIds[id],
      );
      if (selectedIds.length === 0) {
        return;
      }
      const nextSeq = get().confirmSeq + 1;
      set({
        confirmSeq: nextSeq,
        activeModalKind: operation,
        activeConfirmation: null,
        isPreparingConfirmation: true,
        error: null,
      });
      try {
        const summary = await api.prepareCleanupConfirmation(
          curPreview.previewId,
          operation,
          selectedIds,
        );
        const curState = get();
        const stillCurrent =
          curState.confirmSeq === nextSeq &&
          curState.activeModalKind === operation;
        if (!stillCurrent) {
          if (summary.confirmationId) {
            void api.revokeCleanupConfirmations?.({
              confirmationId: summary.confirmationId,
              previewId: summary.previewId,
              volumeId: summary.volumeId || volumeId,
            });
          }
          return;
        }
        if (!summary.confirmationId) {
          set({
            activeModalKind: null,
            activeConfirmation: null,
            isPreparingConfirmation: false,
          });
          return;
        }
        set({
          activeConfirmation: summary,
          isPreparingConfirmation: false,
        });
      } catch (err: unknown) {
        if (get().confirmSeq === nextSeq) {
          set({
            activeModalKind: null,
            activeConfirmation: null,
            isPreparingConfirmation: false,
            error: normalizeIpcError(err),
          });
        }
      }
    },

    cancelCleanupConfirmation: (volumeId) => {
      const prevConf = get().activeConfirmation;
      const hadPending =
        prevConf !== null ||
        get().activeModalKind !== null ||
        get().isPreparingConfirmation;
      const effVol =
        volumeId ?? prevConf?.volumeId ?? get().activeVolumeId ?? null;
      set((prev) => ({
        confirmSeq: prev.confirmSeq + 1,
        activeModalKind: null,
        activeConfirmation: null,
        isPreparingConfirmation: false,
      }));
      if (hadPending) {
        void getApi().revokeCleanupConfirmations?.({
          confirmationId: prevConf?.confirmationId ?? null,
          previewId: prevConf?.previewId ?? null,
          volumeId: effVol,
        });
      }
    },

    invalidateCleanupPreviewForScan: (volumeId) => {
      const api = getApi();
      const prevConf = get().activeConfirmation;
      const targetVol = volumeId ?? null;
      set((prev) => {
        const nextByVol = { ...prev.previewByVolume };
        if (targetVol !== null) {
          delete nextByVol[targetVol];
        }
        const clearActivePreview =
          targetVol === null || prev.preview?.targetVolumeId === targetVol;
        return {
          confirmSeq: prev.confirmSeq + 1,
          activeModalKind: null,
          activeConfirmation: null,
          isPreparingConfirmation: false,
          preview: clearActivePreview ? null : prev.preview,
          previewByVolume: targetVol === null ? {} : nextByVol,
          selectedCandidateIds: clearActivePreview
            ? {}
            : prev.selectedCandidateIds,
        };
      });
      void api.revokeCleanupConfirmations?.({
        confirmationId: prevConf?.confirmationId ?? null,
        volumeId: targetVol,
      });
      void api.revokeCleanupPreviewSession?.({
        volumeId: targetVol,
      });
    },

    executeApprovedMove: async (volumeId) => {
      const api = getApi();
      const curPreview = get().preview;
      const conf = get().activeConfirmation;
      if (
        !curPreview ||
        !conf ||
        !conf.confirmationId ||
        conf.operation !== "quarantine_move" ||
        conf.previewId !== curPreview.previewId
      ) {
        return null;
      }
      const selectedIds = Object.keys(get().selectedCandidateIds).filter(
        (id) => get().selectedCandidateIds[id],
      );
      if (selectedIds.length === 0) {
        return null;
      }

      set((prev) => ({
        confirmSeq: prev.confirmSeq + 1,
        activeConfirmation: null,
        isPreparingConfirmation: false,
        isMoving: true,
        error: null,
        statusBanner: null,
      }));
      try {
        const report = await api.executeCleanupMove(
          conf.confirmationId,
          curPreview.previewId,
          selectedIds,
        );
        const movedSet = new Set(
          report.itemOutcomes
            .filter((o) => o.moved || o.quarantineItemId !== null)
            .map((o) => o.candidateId),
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
            activeModalKind: null,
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
                ? ` (${report.skippedItemsCount} skipped or flagged for recovery review)`
                : ""
            }.`,
          };
        });
        return report;
      } catch (err: unknown) {
        set({
          isMoving: false,
          activeModalKind: null,
          error: normalizeIpcError(err),
        });
        return null;
      }
    },

    executeApprovedDelete: async (volumeId) => {
      const api = getApi();
      const curPreview = get().preview;
      const conf = get().activeConfirmation;
      if (
        !curPreview ||
        !conf ||
        !conf.confirmationId ||
        conf.operation !== "permanent_delete" ||
        conf.previewId !== curPreview.previewId
      ) {
        return null;
      }
      const selectedIds = Object.keys(get().selectedCandidateIds).filter(
        (id) => get().selectedCandidateIds[id],
      );
      if (selectedIds.length === 0) {
        return null;
      }

      set((prev) => ({
        confirmSeq: prev.confirmSeq + 1,
        activeConfirmation: null,
        isPreparingConfirmation: false,
        isDeleting: true,
        error: null,
        statusBanner: null,
      }));
      try {
        const report = await api.executeCleanupDelete(
          conf.confirmationId,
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
            activeModalKind: null,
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
          activeModalKind: null,
          error: normalizeIpcError(err),
        });
        return null;
      }
    },

    restoreItem: async (item, resolution, volumeId) => {
      const api = getApi();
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
