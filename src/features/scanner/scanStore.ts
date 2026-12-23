import { create, type StoreApi, type UseBoundStore } from "zustand";
import { normalizeIpcError } from "../../services/ipc/client";
import {
  type ScansService,
  tauriScansApi,
  type UnsubscribeFn,
} from "../../services/ipc/scansApi";
import type { GravityIpcError } from "../../types/ipc";
import type { ScanProgressEvent, ScanSummary } from "../../types/scan";

export interface ScanStoreState {
  activeScan: ScanProgressEvent | null;
  finishedScanIds: Record<string, true>;
  finishedSummariesById: Record<string, ScanSummary>;
  usableSummariesByVolume: Record<string, ScanSummary | null>;
  lastAttemptByVolume: Record<string, ScanSummary | null>;
  loadingSummaryByVolume: Record<string, boolean>;
  loadSeqByVolume: Record<string, number>;
  errorByVolume: Record<string, GravityIpcError | null>;
  isStarting: boolean;
  isCancelling: boolean;

  initScanEvents: () => Promise<UnsubscribeFn>;
  applyProgressEvent: (event: ScanProgressEvent) => void;
  loadLatestSummaryForVolume: (volumeId: string) => Promise<void>;
  startScan: (volumeId: string) => Promise<string | null | void>;
  cancelActiveScan: () => Promise<void>;
}

const MAX_RETAINED_FINISHED_SUMMARIES = 32;

function appendBoundedFinishedSummary(
  prev: Record<string, ScanSummary>,
  summary: ScanSummary,
): Record<string, ScanSummary> {
  const next: Record<string, ScanSummary> = {
    ...prev,
    [summary.scanId]: summary,
  };
  const keys = Object.keys(next);
  if (keys.length > MAX_RETAINED_FINISHED_SUMMARIES) {
    const overflow = keys.length - MAX_RETAINED_FINISHED_SUMMARIES;
    for (let i = 0; i < overflow; i += 1) {
      const oldestKey = keys[i];
      if (oldestKey !== undefined && oldestKey !== summary.scanId) {
        delete next[oldestKey];
      }
    }
  }
  return next;
}

export function createScanStore(
  api: ScansService = tauriScansApi,
): UseBoundStore<StoreApi<ScanStoreState>> {
  return create<ScanStoreState>((set, get) => ({
    activeScan: null,
    finishedScanIds: {},
    finishedSummariesById: {},
    usableSummariesByVolume: {},
    lastAttemptByVolume: {},
    loadingSummaryByVolume: {},
    loadSeqByVolume: {},
    errorByVolume: {},
    isStarting: false,
    isCancelling: false,

    initScanEvents: async () => {
      const unlisten = await api.subscribeScanProgress((event) => {
        get().applyProgressEvent(event);
      });

      try {
        const snapshot = await api.getActiveScan();
        if (snapshot !== null) {
          get().applyProgressEvent(snapshot);
        }
      } catch {
        // Non-fatal outside Tauri runtime
      }

      return unlisten;
    },

    applyProgressEvent: (event: ScanProgressEvent) => {
      const finished = event.finishedSummary;
      if (finished !== null) {
        set((state) => {
          const isUsable =
            finished.outcome === "completed" || finished.outcome === "partial";
          const nextActive =
            state.activeScan?.scanId === event.scanId ? null : state.activeScan;
          const prevLoadSeq = state.loadSeqByVolume[finished.volumeId] ?? 0;

          return {
            activeScan: nextActive,
            isCancelling: nextActive === null ? false : state.isCancelling,
            finishedScanIds: {
              ...state.finishedScanIds,
              [event.scanId]: true,
            },
            finishedSummariesById: appendBoundedFinishedSummary(
              state.finishedSummariesById,
              finished,
            ),
            // Bump loadSeqByVolume when a usable live scan completes so any earlier
            // in-flight SQLite read cannot overwrite this fresher live summary.
            loadSeqByVolume: isUsable
              ? {
                  ...state.loadSeqByVolume,
                  [finished.volumeId]: prevLoadSeq + 1,
                }
              : state.loadSeqByVolume,
            loadingSummaryByVolume: isUsable
              ? {
                  ...state.loadingSummaryByVolume,
                  [finished.volumeId]: false,
                }
              : state.loadingSummaryByVolume,
            lastAttemptByVolume: {
              ...state.lastAttemptByVolume,
              [finished.volumeId]: finished,
            },
            usableSummariesByVolume: isUsable
              ? {
                  ...state.usableSummariesByVolume,
                  [finished.volumeId]: finished,
                }
              : state.usableSummariesByVolume,
          };
        });
        return;
      }

      set((state) => {
        if (state.finishedScanIds[event.scanId]) {
          return state;
        }
        return {
          activeScan: event,
          isCancelling: event.status === "cancelling" ? true : state.isCancelling,
        };
      });
    },

    loadLatestSummaryForVolume: async (volumeId: string) => {
      const prevSeq = get().loadSeqByVolume[volumeId] ?? 0;
      const nextSeq = prevSeq + 1;

      set((state) => ({
        loadSeqByVolume: {
          ...state.loadSeqByVolume,
          [volumeId]: nextSeq,
        },
        loadingSummaryByVolume: {
          ...state.loadingSummaryByVolume,
          [volumeId]: true,
        },
      }));

      try {
        const summary = await api.getLatestScanSummary(volumeId);
        if (get().loadSeqByVolume[volumeId] !== nextSeq) {
          return;
        }

        set((state) => ({
          usableSummariesByVolume: {
            ...state.usableSummariesByVolume,
            [volumeId]: summary ?? state.usableSummariesByVolume[volumeId] ?? null,
          },
          loadingSummaryByVolume: {
            ...state.loadingSummaryByVolume,
            [volumeId]: false,
          },
        }));
      } catch {
        if (get().loadSeqByVolume[volumeId] !== nextSeq) {
          return;
        }
        set((state) => ({
          loadingSummaryByVolume: {
            ...state.loadingSummaryByVolume,
            [volumeId]: false,
          },
        }));
      }
    },

    startScan: async (volumeId: string): Promise<string | null> => {
      set((state) => ({
        isStarting: true,
        errorByVolume: {
          ...state.errorByVolume,
          [volumeId]: null,
        },
        lastAttemptByVolume: {
          ...state.lastAttemptByVolume,
          [volumeId]: null,
        },
      }));

      try {
        const initialEvent = await api.startVolumeScan(volumeId);
        set((state) => {
          // Guard against fast scans where `"scan://progress"` (or terminal completion)
          // arrived before the `start_volume_scan` IPC promise resolved.
          if (state.finishedScanIds[initialEvent.scanId]) {
            return { isStarting: false };
          }
          if (state.activeScan?.scanId === initialEvent.scanId) {
            return { isStarting: false };
          }
          return {
            activeScan: initialEvent,
            isStarting: false,
            isCancelling: false,
          };
        });
        return initialEvent.scanId;
      } catch (err: unknown) {
        set((state) => ({
          isStarting: false,
          errorByVolume: {
            ...state.errorByVolume,
            [volumeId]: normalizeIpcError(err, "INTERNAL_ERROR"),
          },
        }));
        return null;
      }
    },

    cancelActiveScan: async () => {
      const current = get().activeScan;
      if (!current) {
        return;
      }

      set({ isCancelling: true });
      try {
        const cancellingSnapshot = await api.cancelVolumeScan(current.scanId);
        get().applyProgressEvent(cancellingSnapshot);
      } catch (err: unknown) {
        const normalized = normalizeIpcError(err, "SCAN_NOT_FOUND");
        set((state) => {
          // If the backend already finished and cleared the scan right as Cancel was clicked,
          // clear any lingering matching activeScan rather than wedging the UI.
          if (normalized.code === "SCAN_NOT_FOUND") {
            return {
              activeScan:
                state.activeScan?.scanId === current.scanId
                  ? null
                  : state.activeScan,
              isCancelling: false,
            };
          }
          return {
            isCancelling: false,
            errorByVolume: {
              ...state.errorByVolume,
              [current.volumeId]: normalized,
            },
          };
        });
      }
    },
  }));
}

export const useScanStore = createScanStore();
