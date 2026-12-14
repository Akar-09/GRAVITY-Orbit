import { create, type StoreApi, type UseBoundStore } from "zustand";
import { normalizeIpcError } from "../../services/ipc/client";
import {
  type DetectiveService,
  tauriDetectiveApi,
} from "../../services/ipc/detectiveApi";
import type {
  DetectiveDiffRow,
  DetectiveDiffSortField,
  DetectiveFolderInspectorResponse,
  SnapshotComparisonOverview,
  SnapshotListResponse,
  SnapshotStorageStats,
  SnapshotSummary,
} from "../../types/detective";
import type { GravityIpcError } from "../../types/ipc";

const DIFF_PAGE_LIMIT = 200;
const MAX_DIFF_BUFFERED_ROWS = 400;

export interface VolumeDetectiveView {
  readonly snapshots: readonly SnapshotSummary[];
  readonly storageStats: SnapshotStorageStats | null;
  readonly latestUnsavedScanId: string | null;
  readonly skippedSnapshotNotice: string | null;
  readonly fromSnapshotId: string | null;
  readonly toSnapshotId: string | null;
  readonly comparison: SnapshotComparisonOverview | null;
  readonly inspector: DetectiveFolderInspectorResponse | null;
  readonly inspectorItems: readonly DetectiveDiffRow[];
  readonly inspectorWindowOffset: number;
  readonly inspectorPath: string;
  readonly inspectorSortField: DetectiveDiffSortField;
  readonly isLoadingSnapshots: boolean;
  readonly isSavingSnapshot: boolean;
  readonly isMutatingSnapshot: boolean;
  readonly isComparing: boolean;
  readonly isInspectingFolder: boolean;
  readonly isLoadingMoreDiffRows: boolean;
  readonly error: GravityIpcError | null;
  readonly statusMessage: string | null;
}

export interface DetectiveStoreState {
  viewsByVolume: Record<string, VolumeDetectiveView>;
  listSeqByVolume: Record<string, number>;
  compareSeqByVolume: Record<string, number>;
  inspectSeqByVolume: Record<string, number>;

  loadSnapshotsForVolume: (volumeId: string) => Promise<void>;
  saveSnapshotForVolume: (
    volumeId: string,
    scanId: string,
    options?: { label?: string | null; setAsBaseline?: boolean },
  ) => Promise<boolean>;
  setBaselineForVolume: (
    volumeId: string,
    snapshotId: string,
  ) => Promise<void>;
  deleteSnapshotForVolume: (
    volumeId: string,
    snapshotId: string,
  ) => Promise<void>;
  selectComparisonPair: (
    volumeId: string,
    fromSnapshotId: string,
    toSnapshotId: string,
  ) => Promise<void>;
  resetComparisonToBaselineAndLatest: (volumeId: string) => Promise<void>;
  inspectDiffFolder: (
    volumeId: string,
    relativePath: string,
  ) => Promise<void>;
  setInspectorSort: (
    volumeId: string,
    sortField: DetectiveDiffSortField,
  ) => Promise<void>;
  loadMoreDiffRows: (volumeId: string) => Promise<void>;
  clearStatusMessage: (volumeId: string) => void;
}

function createInitialDetectiveView(): VolumeDetectiveView {
  return {
    snapshots: [],
    storageStats: null,
    latestUnsavedScanId: null,
    skippedSnapshotNotice: null,
    fromSnapshotId: null,
    toSnapshotId: null,
    comparison: null,
    inspector: null,
    inspectorItems: [],
    inspectorWindowOffset: 0,
    inspectorPath: "",
    inspectorSortField: "abs_delta_desc",
    isLoadingSnapshots: false,
    isSavingSnapshot: false,
    isMutatingSnapshot: false,
    isComparing: false,
    isInspectingFolder: false,
    isLoadingMoreDiffRows: false,
    error: null,
    statusMessage: null,
  };
}

/**
 * Picks a deterministic `(fromSnapshotId, toSnapshotId)` pair when >= 2 snapshots exist
 * (snapshots are ordered newest-first from the backend):
 * - Preserves existing user choice when both IDs still exist and are distinct.
 * - Otherwise picks `Baseline -> Latest` if a designated baseline exists and is older than Latest,
 *   or `Second-Newest -> Latest` when the Latest snapshot itself is the Baseline.
 */
export function chooseDefaultComparisonPair(
  snapshots: readonly SnapshotSummary[],
  existingFromId: string | null,
  existingToId: string | null,
): { readonly fromId: string | null; readonly toId: string | null } {
  if (snapshots.length < 2) {
    return { fromId: null, toId: null };
  }

  if (
    existingFromId !== null &&
    existingToId !== null &&
    existingFromId !== existingToId &&
    snapshots.some((s) => s.snapshotId === existingFromId) &&
    snapshots.some((s) => s.snapshotId === existingToId)
  ) {
    return { fromId: existingFromId, toId: existingToId };
  }

  const latest = snapshots[0]!;
  const baseline = snapshots.find((s) => s.isBaseline) ?? null;

  if (baseline && baseline.snapshotId !== latest.snapshotId) {
    return { fromId: baseline.snapshotId, toId: latest.snapshotId };
  }

  const secondNewest = snapshots[1]!;
  return { fromId: secondNewest.snapshotId, toId: latest.snapshotId };
}

export function createDetectiveStore(
  api: DetectiveService = tauriDetectiveApi,
): UseBoundStore<StoreApi<DetectiveStoreState>> {
  async function runComparisonAndRootInspect(
    set: StoreApi<DetectiveStoreState>["setState"],
    get: StoreApi<DetectiveStoreState>["getState"],
    volumeId: string,
    fromSnapshotId: string,
    toSnapshotId: string,
  ): Promise<void> {
    const nextCmpSeq = (get().compareSeqByVolume[volumeId] ?? 0) + 1;
    const nextInspSeq = (get().inspectSeqByVolume[volumeId] ?? 0) + 1;

    set((state) => {
      const cur =
        state.viewsByVolume[volumeId] ?? createInitialDetectiveView();
      const pairChanged =
        cur.comparison?.fromSnapshot.snapshotId !== fromSnapshotId ||
        cur.comparison?.toSnapshot.snapshotId !== toSnapshotId;
      return {
        compareSeqByVolume: {
          ...state.compareSeqByVolume,
          [volumeId]: nextCmpSeq,
        },
        inspectSeqByVolume: {
          ...state.inspectSeqByVolume,
          [volumeId]: nextInspSeq,
        },
        viewsByVolume: {
          ...state.viewsByVolume,
          [volumeId]: {
            ...cur,
            fromSnapshotId,
            toSnapshotId,
            comparison: pairChanged ? null : cur.comparison,
            inspector: pairChanged ? null : cur.inspector,
            inspectorItems: pairChanged ? [] : cur.inspectorItems,
            inspectorWindowOffset: pairChanged ? 0 : cur.inspectorWindowOffset,
            inspectorPath: pairChanged ? "" : cur.inspectorPath,
            isComparing: true,
            isInspectingFolder: true,
            error: null,
          },
        },
      };
    });

    try {
      const sortField =
        get().viewsByVolume[volumeId]?.inspectorSortField ?? "abs_delta_desc";
      const [overview, rootInspect] = await Promise.all([
        api.compareVolumeSnapshots(volumeId, fromSnapshotId, toSnapshotId),
        api.inspectSnapshotDiffFolder({
          volumeId,
          fromSnapshotId,
          toSnapshotId,
          relativePath: "",
          sortField,
          offset: 0,
          limit: DIFF_PAGE_LIMIT,
        }),
      ]);

      if (get().compareSeqByVolume[volumeId] !== nextCmpSeq) {
        return;
      }
      const applyRootInspect =
        get().inspectSeqByVolume[volumeId] === nextInspSeq;

      set((state) => {
        const cur = state.viewsByVolume[volumeId];
        if (!cur) {
          return state;
        }
        return {
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...cur,
              comparison: overview,
              inspector: applyRootInspect ? rootInspect : cur.inspector,
              inspectorItems: applyRootInspect
                ? rootInspect.items
                : cur.inspectorItems,
              inspectorWindowOffset: applyRootInspect
                ? rootInspect.offset
                : cur.inspectorWindowOffset,
              inspectorPath: applyRootInspect
                ? rootInspect.currentRelativePath
                : cur.inspectorPath,
              isComparing: false,
              isInspectingFolder: applyRootInspect
                ? false
                : cur.isInspectingFolder,
              error: null,
            },
          },
        };
      });
    } catch (err: unknown) {
      if (get().compareSeqByVolume[volumeId] !== nextCmpSeq) {
        return;
      }
      const normalized = normalizeIpcError(err, "INTERNAL_ERROR");
      set((state) => {
        const cur = state.viewsByVolume[volumeId];
        if (!cur) {
          return state;
        }
        return {
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...cur,
              isComparing: false,
              isInspectingFolder: false,
              error: normalized,
            },
          },
        };
      });
    }
  }

  async function applySnapshotListResponse(
    set: StoreApi<DetectiveStoreState>["setState"],
    get: StoreApi<DetectiveStoreState>["getState"],
    volumeId: string,
    response: SnapshotListResponse,
    options?: {
      forceBaselineToLatest?: boolean;
      statusMessage?: string | null;
    },
  ): Promise<void> {
    const existing =
      get().viewsByVolume[volumeId] ?? createInitialDetectiveView();

    const pair = chooseDefaultComparisonPair(
      response.snapshots,
      options?.forceBaselineToLatest ? null : existing.fromSnapshotId,
      options?.forceBaselineToLatest ? null : existing.toSnapshotId,
    );

    const samePairAlreadyLoaded =
      pair.fromId !== null &&
      pair.toId !== null &&
      existing.comparison?.fromSnapshot.snapshotId === pair.fromId &&
      existing.comparison?.toSnapshot.snapshotId === pair.toId;

    set((state) => {
      const cur =
        state.viewsByVolume[volumeId] ?? createInitialDetectiveView();
      return {
        viewsByVolume: {
          ...state.viewsByVolume,
          [volumeId]: {
            ...cur,
            snapshots: response.snapshots,
            storageStats: response.storageStats,
            latestUnsavedScanId: response.latestUnsavedScanId,
            skippedSnapshotNotice: response.skippedSnapshotNotice ?? null,
            fromSnapshotId: pair.fromId,
            toSnapshotId: pair.toId,
            comparison:
              pair.fromId === null || pair.toId === null
                ? null
                : cur.comparison,
            inspector:
              pair.fromId === null || pair.toId === null
                ? null
                : cur.inspector,
            inspectorItems:
              pair.fromId === null || pair.toId === null
                ? []
                : cur.inspectorItems,
            isLoadingSnapshots: false,
            isSavingSnapshot: false,
            isMutatingSnapshot: false,
            error: null,
            statusMessage:
              options?.statusMessage !== undefined
                ? options.statusMessage
                : cur.statusMessage,
          },
        },
      };
    });

    if (
      pair.fromId !== null &&
      pair.toId !== null &&
      !samePairAlreadyLoaded
    ) {
      await runComparisonAndRootInspect(
        set,
        get,
        volumeId,
        pair.fromId,
        pair.toId,
      );
    }
  }

  return create<DetectiveStoreState>((set, get) => ({
    viewsByVolume: {},
    listSeqByVolume: {},
    compareSeqByVolume: {},
    inspectSeqByVolume: {},

    loadSnapshotsForVolume: async (volumeId: string) => {
      const nextSeq = (get().listSeqByVolume[volumeId] ?? 0) + 1;
      set((state) => {
        const cur =
          state.viewsByVolume[volumeId] ?? createInitialDetectiveView();
        return {
          listSeqByVolume: {
            ...state.listSeqByVolume,
            [volumeId]: nextSeq,
          },
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...cur,
              isLoadingSnapshots: true,
              error: null,
            },
          },
        };
      });

      try {
        const response = await api.listVolumeSnapshots(volumeId);
        if (get().listSeqByVolume[volumeId] !== nextSeq) {
          return;
        }
        await applySnapshotListResponse(set, get, volumeId, response);
      } catch (err: unknown) {
        if (get().listSeqByVolume[volumeId] !== nextSeq) {
          return;
        }
        const normalized = normalizeIpcError(err, "DATABASE_ERROR");
        set((state) => {
          const cur =
            state.viewsByVolume[volumeId] ?? createInitialDetectiveView();
          return {
            viewsByVolume: {
              ...state.viewsByVolume,
              [volumeId]: {
                ...cur,
                isLoadingSnapshots: false,
                error: normalized,
              },
            },
          };
        });
      }
    },

    saveSnapshotForVolume: async (volumeId, scanId, options) => {
      const nextSeq = (get().listSeqByVolume[volumeId] ?? 0) + 1;
      set((state) => {
        const cur =
          state.viewsByVolume[volumeId] ?? createInitialDetectiveView();
        return {
          listSeqByVolume: {
            ...state.listSeqByVolume,
            [volumeId]: nextSeq,
          },
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...cur,
              isSavingSnapshot: true,
              error: null,
              statusMessage: null,
            },
          },
        };
      });

      try {
        const response = await api.saveScanSnapshot({
          volumeId,
          scanId,
          label: options?.label ?? null,
          setAsBaseline: options?.setAsBaseline ?? false,
        });
        if (get().listSeqByVolume[volumeId] !== nextSeq) {
          return true;
        }
        const savedSnap = response.snapshots.find((s) => s.scanId === scanId);
        if (!savedSnap) {
          await applySnapshotListResponse(set, get, volumeId, response, {
            statusMessage: null,
          });
          return false;
        }
        const msg = savedSnap.isBaseline
          ? "Saved baseline snapshot. Subsequent manual scans on this drive will record dated snapshots automatically."
          : "Saved dated snapshot for comparison.";
        await applySnapshotListResponse(set, get, volumeId, response, {
          forceBaselineToLatest: true,
          statusMessage: msg,
        });
        return true;
      } catch (err: unknown) {
        if (get().listSeqByVolume[volumeId] !== nextSeq) {
          return false;
        }
        const normalized = normalizeIpcError(err, "INCOMPATIBLE_SNAPSHOT");
        set((state) => {
          const cur =
            state.viewsByVolume[volumeId] ?? createInitialDetectiveView();
          return {
            viewsByVolume: {
              ...state.viewsByVolume,
              [volumeId]: {
                ...cur,
                isSavingSnapshot: false,
                error: normalized,
              },
            },
          };
        });
        return false;
      }
    },

    setBaselineForVolume: async (volumeId, snapshotId) => {
      const nextSeq = (get().listSeqByVolume[volumeId] ?? 0) + 1;
      set((state) => {
        const cur =
          state.viewsByVolume[volumeId] ?? createInitialDetectiveView();
        return {
          listSeqByVolume: {
            ...state.listSeqByVolume,
            [volumeId]: nextSeq,
          },
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...cur,
              isMutatingSnapshot: true,
              error: null,
            },
          },
        };
      });

      try {
        const response = await api.setBaselineSnapshot(volumeId, snapshotId);
        if (get().listSeqByVolume[volumeId] !== nextSeq) {
          return;
        }
        await applySnapshotListResponse(set, get, volumeId, response, {
          forceBaselineToLatest: true,
          statusMessage: "Updated active baseline snapshot.",
        });
      } catch (err: unknown) {
        if (get().listSeqByVolume[volumeId] !== nextSeq) {
          return;
        }
        const normalized = normalizeIpcError(err, "SNAPSHOT_NOT_FOUND");
        set((state) => {
          const cur =
            state.viewsByVolume[volumeId] ?? createInitialDetectiveView();
          return {
            viewsByVolume: {
              ...state.viewsByVolume,
              [volumeId]: {
                ...cur,
                isMutatingSnapshot: false,
                error: normalized,
              },
            },
          };
        });
      }
    },

    deleteSnapshotForVolume: async (volumeId, snapshotId) => {
      const nextSeq = (get().listSeqByVolume[volumeId] ?? 0) + 1;
      // Bump compare/inspect sequences too so an in-flight diff referencing the deleted snapshot drops cleanly
      const nextCmpSeq = (get().compareSeqByVolume[volumeId] ?? 0) + 1;
      const nextInspSeq = (get().inspectSeqByVolume[volumeId] ?? 0) + 1;

      set((state) => {
        const cur =
          state.viewsByVolume[volumeId] ?? createInitialDetectiveView();
        return {
          listSeqByVolume: {
            ...state.listSeqByVolume,
            [volumeId]: nextSeq,
          },
          compareSeqByVolume: {
            ...state.compareSeqByVolume,
            [volumeId]: nextCmpSeq,
          },
          inspectSeqByVolume: {
            ...state.inspectSeqByVolume,
            [volumeId]: nextInspSeq,
          },
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...cur,
              isMutatingSnapshot: true,
              error: null,
            },
          },
        };
      });

      try {
        const response = await api.deleteScanSnapshot(volumeId, snapshotId);
        if (get().listSeqByVolume[volumeId] !== nextSeq) {
          return;
        }
        await applySnapshotListResponse(set, get, volumeId, response, {
          statusMessage: "Deleted snapshot and reclaimed unreferenced storage.",
        });
      } catch (err: unknown) {
        if (get().listSeqByVolume[volumeId] !== nextSeq) {
          return;
        }
        const normalized = normalizeIpcError(err, "SNAPSHOT_NOT_FOUND");
        set((state) => {
          const cur =
            state.viewsByVolume[volumeId] ?? createInitialDetectiveView();
          return {
            viewsByVolume: {
              ...state.viewsByVolume,
              [volumeId]: {
                ...cur,
                isMutatingSnapshot: false,
                error: normalized,
              },
            },
          };
        });
      }
    },

    selectComparisonPair: async (volumeId, fromSnapshotId, toSnapshotId) => {
      if (fromSnapshotId === toSnapshotId) {
        set((state) => {
          const cur =
            state.viewsByVolume[volumeId] ?? createInitialDetectiveView();
          return {
            viewsByVolume: {
              ...state.viewsByVolume,
              [volumeId]: {
                ...cur,
                error: normalizeIpcError(
                  {
                    code: "VALIDATION_ERROR",
                    message: "Choose two distinct snapshots to compare.",
                    recoverable: true,
                  },
                  "VALIDATION_ERROR",
                ),
              },
            },
          };
        });
        return;
      }

      await runComparisonAndRootInspect(
        set,
        get,
        volumeId,
        fromSnapshotId,
        toSnapshotId,
      );
    },

    resetComparisonToBaselineAndLatest: async (volumeId) => {
      const cur = get().viewsByVolume[volumeId];
      if (!cur || cur.snapshots.length < 2) {
        return;
      }
      const pair = chooseDefaultComparisonPair(cur.snapshots, null, null);
      if (pair.fromId && pair.toId) {
        await runComparisonAndRootInspect(
          set,
          get,
          volumeId,
          pair.fromId,
          pair.toId,
        );
      }
    },

    inspectDiffFolder: async (volumeId, relativePath) => {
      const cur = get().viewsByVolume[volumeId];
      if (!cur || !cur.fromSnapshotId || !cur.toSnapshotId) {
        return;
      }

      const nextInspSeq = (get().inspectSeqByVolume[volumeId] ?? 0) + 1;
      set((state) => {
        const v = state.viewsByVolume[volumeId];
        if (!v) {
          return state;
        }
        return {
          inspectSeqByVolume: {
            ...state.inspectSeqByVolume,
            [volumeId]: nextInspSeq,
          },
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...v,
              isInspectingFolder: true,
              error: null,
            },
          },
        };
      });

      try {
        const resp = await api.inspectSnapshotDiffFolder({
          volumeId,
          fromSnapshotId: cur.fromSnapshotId,
          toSnapshotId: cur.toSnapshotId,
          relativePath,
          sortField: cur.inspectorSortField,
          offset: 0,
          limit: DIFF_PAGE_LIMIT,
        });
        if (get().inspectSeqByVolume[volumeId] !== nextInspSeq) {
          return;
        }
        set((state) => {
          const v = state.viewsByVolume[volumeId];
          if (!v) {
            return state;
          }
          return {
            viewsByVolume: {
              ...state.viewsByVolume,
              [volumeId]: {
                ...v,
                inspector: resp,
                inspectorItems: resp.items,
                inspectorWindowOffset: resp.offset,
                inspectorPath: resp.currentRelativePath,
                isInspectingFolder: false,
                error: null,
              },
            },
          };
        });
      } catch (err: unknown) {
        if (get().inspectSeqByVolume[volumeId] !== nextInspSeq) {
          return;
        }
        const normalized = normalizeIpcError(err, "VALIDATION_ERROR");
        set((state) => {
          const v = state.viewsByVolume[volumeId];
          if (!v) {
            return state;
          }
          return {
            viewsByVolume: {
              ...state.viewsByVolume,
              [volumeId]: {
                ...v,
                isInspectingFolder: false,
                error: normalized,
              },
            },
          };
        });
      }
    },

    setInspectorSort: async (volumeId, sortField) => {
      const cur = get().viewsByVolume[volumeId];
      if (!cur || !cur.fromSnapshotId || !cur.toSnapshotId) {
        return;
      }

      const nextInspSeq = (get().inspectSeqByVolume[volumeId] ?? 0) + 1;
      set((state) => {
        const v = state.viewsByVolume[volumeId];
        if (!v) {
          return state;
        }
        return {
          inspectSeqByVolume: {
            ...state.inspectSeqByVolume,
            [volumeId]: nextInspSeq,
          },
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...v,
              inspectorSortField: sortField,
              isInspectingFolder: true,
              error: null,
            },
          },
        };
      });

      try {
        const resp = await api.inspectSnapshotDiffFolder({
          volumeId,
          fromSnapshotId: cur.fromSnapshotId,
          toSnapshotId: cur.toSnapshotId,
          relativePath: cur.inspectorPath,
          sortField,
          offset: 0,
          limit: DIFF_PAGE_LIMIT,
        });
        if (get().inspectSeqByVolume[volumeId] !== nextInspSeq) {
          return;
        }
        set((state) => {
          const v = state.viewsByVolume[volumeId];
          if (!v) {
            return state;
          }
          return {
            viewsByVolume: {
              ...state.viewsByVolume,
              [volumeId]: {
                ...v,
                inspector: resp,
                inspectorItems: resp.items,
                inspectorWindowOffset: resp.offset,
                isInspectingFolder: false,
                error: null,
              },
            },
          };
        });
      } catch (err: unknown) {
        if (get().inspectSeqByVolume[volumeId] !== nextInspSeq) {
          return;
        }
        const normalized = normalizeIpcError(err, "INTERNAL_ERROR");
        set((state) => {
          const v = state.viewsByVolume[volumeId];
          if (!v) {
            return state;
          }
          return {
            viewsByVolume: {
              ...state.viewsByVolume,
              [volumeId]: {
                ...v,
                isInspectingFolder: false,
                error: normalized,
              },
            },
          };
        });
      }
    },

    loadMoreDiffRows: async (volumeId) => {
      const cur = get().viewsByVolume[volumeId];
      if (
        !cur ||
        !cur.fromSnapshotId ||
        !cur.toSnapshotId ||
        !cur.inspector ||
        cur.isInspectingFolder ||
        cur.isLoadingMoreDiffRows
      ) {
        return;
      }
      const loadedEnd = cur.inspectorWindowOffset + cur.inspectorItems.length;
      if (loadedEnd >= cur.inspector.totalChangedItems) {
        return;
      }

      const nextInspSeq = (get().inspectSeqByVolume[volumeId] ?? 0) + 1;
      set((state) => {
        const v = state.viewsByVolume[volumeId];
        if (!v) {
          return state;
        }
        return {
          inspectSeqByVolume: {
            ...state.inspectSeqByVolume,
            [volumeId]: nextInspSeq,
          },
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...v,
              isLoadingMoreDiffRows: true,
              error: null,
            },
          },
        };
      });

      try {
        const resp = await api.inspectSnapshotDiffFolder({
          volumeId,
          fromSnapshotId: cur.fromSnapshotId,
          toSnapshotId: cur.toSnapshotId,
          relativePath: cur.inspectorPath,
          sortField: cur.inspectorSortField,
          offset: loadedEnd,
          limit: DIFF_PAGE_LIMIT,
        });
        if (get().inspectSeqByVolume[volumeId] !== nextInspSeq) {
          return;
        }
        set((state) => {
          const v = state.viewsByVolume[volumeId];
          if (!v) {
            return state;
          }
          const combined = [...v.inspectorItems, ...resp.items];
          let nextItems = combined;
          let nextOffset = v.inspectorWindowOffset;
          if (combined.length > MAX_DIFF_BUFFERED_ROWS) {
            const drop = combined.length - MAX_DIFF_BUFFERED_ROWS;
            nextItems = combined.slice(drop);
            nextOffset += drop;
          }
          return {
            viewsByVolume: {
              ...state.viewsByVolume,
              [volumeId]: {
                ...v,
                inspector: resp,
                inspectorItems: nextItems,
                inspectorWindowOffset: nextOffset,
                isLoadingMoreDiffRows: false,
                error: null,
              },
            },
          };
        });
      } catch (err: unknown) {
        if (get().inspectSeqByVolume[volumeId] !== nextInspSeq) {
          return;
        }
        const normalized = normalizeIpcError(err, "INTERNAL_ERROR");
        set((state) => {
          const v = state.viewsByVolume[volumeId];
          if (!v) {
            return state;
          }
          return {
            viewsByVolume: {
              ...state.viewsByVolume,
              [volumeId]: {
                ...v,
                isLoadingMoreDiffRows: false,
                error: normalized,
              },
            },
          };
        });
      }
    },

    clearStatusMessage: (volumeId) => {
      set((state) => {
        const cur = state.viewsByVolume[volumeId];
        if (!cur || cur.statusMessage === null) {
          return state;
        }
        return {
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...cur,
              statusMessage: null,
            },
          },
        };
      });
    },
  }));
}

export const useDetectiveStore = createDetectiveStore();
