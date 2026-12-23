import { create, type StoreApi, type UseBoundStore } from "zustand";
import { normalizeIpcError } from "../../services/ipc/client";
import {
  type ExplorerService,
  tauriExplorerApi,
} from "../../services/ipc/explorerApi";
import type {
  ExplorerItemRow,
  ExplorerListingResponse,
  ExplorerSortField,
  FileCategory,
  LargestFileItem,
  LargestFilesScope,
  SortDirection,
} from "../../types/explorer";
import type { GravityIpcError } from "../../types/ipc";

export const DEFAULT_PAGE_LIMIT = 200;
export const MAX_BUFFERED_ROWS = 400;

export interface RevealRowRequest {
  readonly key: string;
  readonly seq: number;
}

export interface VolumeExplorerView {
  readonly scanId: string;
  readonly currentDirId: number;
  readonly pendingRootEntryName: string | null;
  readonly categoryFilter: FileCategory | null;
  readonly sortField: ExplorerSortField;
  readonly sortDirection: SortDirection;
  readonly windowOffset: number;
  readonly highlightedKey: string | null;
  readonly revealRequest: RevealRowRequest | null;
  readonly mapNotice: string | null;
  readonly listing: ExplorerListingResponse | null;
  readonly items: readonly ExplorerItemRow[];
  readonly isLoading: boolean;
  readonly isLoadingMore: boolean;
  readonly isLoadingEarlier: boolean;
  readonly error: GravityIpcError | null;
}

function createInitialView(
  scanId: string,
  pendingRootEntryName: string | null = null,
): VolumeExplorerView {
  return {
    scanId,
    currentDirId: 0,
    pendingRootEntryName,
    categoryFilter: null,
    sortField: "estimated_bytes",
    sortDirection: "desc",
    windowOffset: 0,
    highlightedKey: null,
    revealRequest: null,
    mapNotice: null,
    listing: null,
    items: [],
    isLoading: false,
    isLoadingMore: false,
    isLoadingEarlier: false,
    error: null,
  };
}

type FetchMergeMode = "replace" | "append" | "prepend";

export type ExplorerBrowseMode =
  | "folders"
  | "largest_files"
  | "apps_and_games";

export interface LargestFilesView {
  readonly scanId: string;
  readonly scope: LargestFilesScope;
  readonly categoryFilter: FileCategory | null;
  readonly items: readonly LargestFileItem[];
  readonly totalFilesScanned: number;
  readonly userFilesMatched: number;
  readonly protectedFilesMatched: number;
  readonly tempFilesMatched?: number | undefined;
  readonly unverifiedFilesMatched?: number | undefined;
  readonly isLoading: boolean;
  readonly error: GravityIpcError | null;
}

export interface ExplorerStoreState {
  viewsByVolume: Record<string, VolumeExplorerView | undefined>;
  largestFilesByVolume: Record<string, LargestFilesView | undefined>;
  browseModeByVolume: Record<string, ExplorerBrowseMode | undefined>;
  reqSeqByVolume: Record<string, number>;
  largestSeqByVolume: Record<string, number>;
  revealSeq: number;

  setBrowseMode: (volumeId: string, mode: ExplorerBrowseMode) => void;
  loadLargestFiles: (
    volumeId: string,
    scanId: string,
    categoryFilter?: FileCategory | null,
    limit?: number,
    scope?: LargestFilesScope,
  ) => Promise<void>;
  openDirectoryAndReveal: (
    volumeId: string,
    scanId: string,
    dirId: number,
    revealKey: string,
  ) => Promise<void>;
  showInExplorer: (
    volumeId: string | null,
    path: string,
    selectItem?: boolean,
  ) => Promise<void>;
  queueOpenRootFolder: (
    volumeId: string,
    scanId: string,
    folderName: string,
  ) => void;
  syncVolumeScan: (
    volumeId: string,
    scanId: string,
    hasNestedTree: boolean,
  ) => Promise<void>;
  navigateToDir: (
    volumeId: string,
    scanId: string,
    dirId: number,
  ) => Promise<void>;
  setCategoryFilter: (
    volumeId: string,
    scanId: string,
    category: FileCategory | null,
  ) => Promise<void>;
  setSort: (
    volumeId: string,
    scanId: string,
    field: ExplorerSortField,
  ) => Promise<void>;
  revealItemInTable: (
    volumeId: string,
    scanId: string,
    itemKey: string,
  ) => Promise<void>;
  showMapAggregateNotice: (volumeId: string, tileName: string) => void;
  loadMoreItems: (volumeId: string, scanId: string) => Promise<void>;
  loadEarlierItems: (volumeId: string, scanId: string) => Promise<void>;
  setHighlightedKey: (volumeId: string, key: string | null) => void;
}

export function createExplorerStore(
  api: ExplorerService = tauriExplorerApi,
): UseBoundStore<StoreApi<ExplorerStoreState>> {
  async function fetchListingForState(
    set: StoreApi<ExplorerStoreState>["setState"],
    get: StoreApi<ExplorerStoreState>["getState"],
    params: {
      volumeId: string;
      scanId: string;
      dirId: number | null;
      focusRootEntryName?: string | null;
      revealKey?: string | null;
      categoryFilter: FileCategory | null;
      sortField: ExplorerSortField;
      sortDirection: SortDirection;
      offset: number;
      limit?: number;
      mode: FetchMergeMode;
    },
  ): Promise<void> {
    const {
      volumeId,
      scanId,
      dirId,
      focusRootEntryName = null,
      revealKey = null,
      categoryFilter,
      sortField,
      sortDirection,
      offset,
      limit = DEFAULT_PAGE_LIMIT,
      mode,
    } = params;

    const nextSeq = (get().reqSeqByVolume[volumeId] ?? 0) + 1;

    set((state) => {
      const prevView =
        state.viewsByVolume[volumeId]?.scanId === scanId
          ? state.viewsByVolume[volumeId]!
          : createInitialView(scanId);
      const hasCommittedListing = prevView.listing !== null;

      return {
        reqSeqByVolume: {
          ...state.reqSeqByVolume,
          [volumeId]: nextSeq,
        },
        viewsByVolume: {
          ...state.viewsByVolume,
          [volumeId]: {
            ...prevView,
            scanId,
            currentDirId: hasCommittedListing
              ? prevView.currentDirId
              : (dirId ?? prevView.currentDirId),
            pendingRootEntryName: null,
            categoryFilter: hasCommittedListing
              ? prevView.categoryFilter
              : categoryFilter,
            sortField: hasCommittedListing ? prevView.sortField : sortField,
            sortDirection: hasCommittedListing
              ? prevView.sortDirection
              : sortDirection,
            mapNotice: null,
            isLoading: mode === "replace",
            isLoadingMore: mode === "append",
            isLoadingEarlier: mode === "prepend",
            error: null,
          },
        },
      };
    });

    try {
      const response = await api.getExplorerListing({
        volumeId,
        scanId,
        dirId,
        focusRootEntryName,
        revealKey,
        categoryFilter,
        sortField,
        sortDirection,
        offset,
        limit,
      });

      if (get().reqSeqByVolume[volumeId] !== nextSeq) {
        return;
      }
      const latestView = get().viewsByVolume[volumeId];
      if (!latestView || latestView.scanId !== scanId) {
        return;
      }

      set((state) => {
        const cur = state.viewsByVolume[volumeId];
        if (!cur || cur.scanId !== scanId) {
          return state;
        }

        let nextWindowOffset = response.offset;
        let nextItems: readonly ExplorerItemRow[] = response.items;

        if (mode === "append") {
          const combined = [...cur.items, ...response.items];
          if (combined.length > MAX_BUFFERED_ROWS) {
            const trimCount = combined.length - MAX_BUFFERED_ROWS;
            nextItems = combined.slice(trimCount);
            nextWindowOffset = cur.windowOffset + trimCount;
          } else {
            nextItems = combined;
            nextWindowOffset = cur.windowOffset;
          }
        } else if (mode === "prepend") {
          const combined = [...response.items, ...cur.items];
          nextItems =
            combined.length > MAX_BUFFERED_ROWS
              ? combined.slice(0, MAX_BUFFERED_ROWS)
              : combined;
          nextWindowOffset = response.offset;
        }

        const matchedReveal =
          revealKey !== null && nextItems.some((r) => r.key === revealKey);
        const nextRevealSeq = matchedReveal
          ? state.revealSeq + 1
          : state.revealSeq;

        return {
          revealSeq: nextRevealSeq,
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...cur,
              currentDirId: response.currentDirId,
              categoryFilter,
              sortField,
              sortDirection,
              windowOffset: nextWindowOffset,
              listing: response,
              items: nextItems,
              highlightedKey: matchedReveal
                ? revealKey
                : mode === "replace"
                  ? null
                  : cur.highlightedKey,
              revealRequest: matchedReveal
                ? { key: revealKey!, seq: nextRevealSeq }
                : mode === "replace"
                  ? null
                  : cur.revealRequest,
              mapNotice: null,
              isLoading: false,
              isLoadingMore: false,
              isLoadingEarlier: false,
              error: null,
            },
          },
        };
      });
    } catch (err: unknown) {
      if (get().reqSeqByVolume[volumeId] !== nextSeq) {
        return;
      }
      const normalized = normalizeIpcError(err, "INTERNAL_ERROR");
      set((state) => {
        const cur = state.viewsByVolume[volumeId];
        if (!cur || cur.scanId !== scanId) {
          return state;
        }
        return {
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...cur,
              isLoading: false,
              isLoadingMore: false,
              isLoadingEarlier: false,
              error: normalized,
            },
          },
        };
      });
    }
  }

  return create<ExplorerStoreState>((set, get) => ({
    viewsByVolume: {},
    largestFilesByVolume: {},
    browseModeByVolume: {},
    reqSeqByVolume: {},
    largestSeqByVolume: {},
    revealSeq: 0,

    setBrowseMode: (volumeId, mode) => {
      set((state) => ({
        browseModeByVolume: {
          ...state.browseModeByVolume,
          [volumeId]: mode,
        },
      }));
    },

    loadLargestFiles: async (
      volumeId,
      scanId,
      categoryFilter = null,
      limit = 100,
      scope = "user_files",
    ) => {
      if (!api.getLargestFiles) {
        return;
      }
      const nextSeq = (get().largestSeqByVolume[volumeId] ?? 0) + 1;
      set((state) => {
        const prev = state.largestFilesByVolume[volumeId];
        const sameContext =
          prev?.scanId === scanId && prev?.scope === scope;
        return {
          largestSeqByVolume: {
            ...state.largestSeqByVolume,
            [volumeId]: nextSeq,
          },
          largestFilesByVolume: {
            ...state.largestFilesByVolume,
            [volumeId]: {
              scanId,
              scope,
              categoryFilter,
              items: sameContext ? prev.items : [],
              totalFilesScanned: prev?.totalFilesScanned ?? 0,
              userFilesMatched: prev?.userFilesMatched ?? 0,
              protectedFilesMatched: prev?.protectedFilesMatched ?? 0,
              tempFilesMatched: prev?.tempFilesMatched ?? 0,
              unverifiedFilesMatched: prev?.unverifiedFilesMatched ?? 0,
              isLoading: true,
              error: null,
            },
          },
        };
      });

      try {
        const res = await api.getLargestFiles({
          volumeId,
          scanId,
          scope,
          categoryFilter,
          limit,
        });
        if (get().largestSeqByVolume[volumeId] !== nextSeq) {
          return;
        }
        set((state) => ({
          largestFilesByVolume: {
            ...state.largestFilesByVolume,
            [volumeId]: {
              scanId: res.scanId,
              scope: res.scope ?? scope,
              categoryFilter,
              items: res.items,
              totalFilesScanned: res.totalFilesScanned,
              userFilesMatched: res.userFilesMatched ?? res.items.length,
              protectedFilesMatched: res.protectedFilesMatched ?? 0,
              tempFilesMatched: res.tempFilesMatched ?? 0,
              unverifiedFilesMatched: res.unverifiedFilesMatched ?? 0,
              isLoading: false,
              error: null,
            },
          },
        }));
      } catch (err: unknown) {
        if (get().largestSeqByVolume[volumeId] !== nextSeq) {
          return;
        }
        set((state) => ({
          largestFilesByVolume: {
            ...state.largestFilesByVolume,
            [volumeId]: {
              scanId,
              scope,
              categoryFilter,
              items: [],
              totalFilesScanned: 0,
              userFilesMatched: 0,
              protectedFilesMatched: 0,
              isLoading: false,
              error: normalizeIpcError(err),
            },
          },
        }));
      }
    },

    openDirectoryAndReveal: async (volumeId, scanId, dirId, revealKey) => {
      set((state) => ({
        browseModeByVolume: {
          ...state.browseModeByVolume,
          [volumeId]: "folders",
        },
      }));
      await fetchListingForState(set, get, {
        volumeId,
        scanId,
        dirId,
        revealKey,
        categoryFilter: null,
        sortField: "estimated_bytes",
        sortDirection: "desc",
        offset: 0,
        mode: "replace",
      });
    },

    showInExplorer: async (volumeId, path, selectItem = true) => {
      if (!api.showInExplorer) {
        return;
      }
      try {
        await api.showInExplorer({
          volumeId,
          path,
          selectItem,
        });
      } catch {
        // Non-fatal outside live Windows desktop runtime
      }
    },

    queueOpenRootFolder: (
      volumeId: string,
      scanId: string,
      folderName: string,
    ) => {
      const nextSeq = (get().reqSeqByVolume[volumeId] ?? 0) + 1;
      set((state) => ({
        browseModeByVolume: {
          ...state.browseModeByVolume,
          [volumeId]: "folders",
        },
        reqSeqByVolume: {
          ...state.reqSeqByVolume,
          [volumeId]: nextSeq,
        },
        viewsByVolume: {
          ...state.viewsByVolume,
          [volumeId]: createInitialView(scanId, folderName),
        },
      }));
    },

    syncVolumeScan: async (
      volumeId: string,
      scanId: string,
      hasNestedTree: boolean,
    ) => {
      if (!hasNestedTree) {
        const nextSeq = (get().reqSeqByVolume[volumeId] ?? 0) + 1;
        set((state) => ({
          reqSeqByVolume: {
            ...state.reqSeqByVolume,
            [volumeId]: nextSeq,
          },
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: createInitialView(scanId, null),
          },
        }));
        return;
      }

      const existing = get().viewsByVolume[volumeId];
      if (
        existing &&
        existing.scanId === scanId &&
        existing.pendingRootEntryName === null &&
        (existing.listing !== null || existing.isLoading)
      ) {
        return;
      }

      const pendingFolder =
        existing && existing.scanId === scanId
          ? existing.pendingRootEntryName
          : null;

      await fetchListingForState(set, get, {
        volumeId,
        scanId,
        dirId: pendingFolder ? null : 0,
        focusRootEntryName: pendingFolder,
        categoryFilter: null,
        sortField: "estimated_bytes",
        sortDirection: "desc",
        offset: 0,
        mode: "replace",
      });
    },

    navigateToDir: async (
      volumeId: string,
      scanId: string,
      dirId: number,
    ) => {
      const cur =
        get().viewsByVolume[volumeId]?.scanId === scanId
          ? get().viewsByVolume[volumeId]!
          : createInitialView(scanId);

      await fetchListingForState(set, get, {
        volumeId,
        scanId,
        dirId,
        categoryFilter: cur.categoryFilter,
        sortField: cur.sortField,
        sortDirection: cur.sortDirection,
        offset: 0,
        mode: "replace",
      });
    },

    setCategoryFilter: async (
      volumeId: string,
      scanId: string,
      category: FileCategory | null,
    ) => {
      const cur =
        get().viewsByVolume[volumeId]?.scanId === scanId
          ? get().viewsByVolume[volumeId]!
          : createInitialView(scanId);

      if (
        cur.listing !== null &&
        cur.categoryFilter === category &&
        cur.error === null
      ) {
        return;
      }

      const baseDirId = cur.listing?.currentDirId ?? cur.currentDirId;

      await fetchListingForState(set, get, {
        volumeId,
        scanId,
        dirId: baseDirId,
        categoryFilter: category,
        sortField: cur.sortField,
        sortDirection: cur.sortDirection,
        offset: 0,
        mode: "replace",
      });
    },

    setSort: async (
      volumeId: string,
      scanId: string,
      field: ExplorerSortField,
    ) => {
      const cur =
        get().viewsByVolume[volumeId]?.scanId === scanId
          ? get().viewsByVolume[volumeId]!
          : createInitialView(scanId);

      const nextDirection: SortDirection =
        cur.sortField === field
          ? cur.sortDirection === "desc"
            ? "asc"
            : "desc"
          : field === "name"
            ? "asc"
            : "desc";

      const baseDirId = cur.listing?.currentDirId ?? cur.currentDirId;

      await fetchListingForState(set, get, {
        volumeId,
        scanId,
        dirId: baseDirId,
        categoryFilter: cur.categoryFilter,
        sortField: field,
        sortDirection: nextDirection,
        offset: 0,
        mode: "replace",
      });
    },

    revealItemInTable: async (
      volumeId: string,
      scanId: string,
      itemKey: string,
    ) => {
      const cur = get().viewsByVolume[volumeId];
      if (!cur || cur.scanId !== scanId || !cur.listing || cur.isLoading) {
        return;
      }

      // Fast path: matching row is already present in the currently loaded bounded window
      if (cur.items.some((r) => r.key === itemKey)) {
        set((state) => {
          const view = state.viewsByVolume[volumeId];
          if (!view || view.scanId !== scanId) {
            return state;
          }
          const nextRevealSeq = state.revealSeq + 1;
          return {
            revealSeq: nextRevealSeq,
            viewsByVolume: {
              ...state.viewsByVolume,
              [volumeId]: {
                ...view,
                highlightedKey: itemKey,
                revealRequest: { key: itemKey, seq: nextRevealSeq },
                mapNotice: null,
              },
            },
          };
        });
        return;
      }

      // Off-page path: load a bounded 200-row window centered around `itemKey`,
      // preserving the current sort and file-type filter.
      await fetchListingForState(set, get, {
        volumeId,
        scanId,
        dirId: cur.listing.currentDirId,
        revealKey: itemKey,
        categoryFilter: cur.categoryFilter,
        sortField: cur.sortField,
        sortDirection: cur.sortDirection,
        offset: 0,
        limit: DEFAULT_PAGE_LIMIT,
        mode: "replace",
      });
    },

    showMapAggregateNotice: (volumeId: string, tileName: string) => {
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
              mapNotice: `"${tileName}" is an informational map summary of smaller entries. Browse or sort the Explorer Table to inspect individual items.`,
            },
          },
        };
      });
    },

    loadMoreItems: async (volumeId: string, scanId: string) => {
      const cur = get().viewsByVolume[volumeId];
      if (
        !cur ||
        cur.scanId !== scanId ||
        !cur.listing ||
        cur.isLoading ||
        cur.isLoadingMore ||
        cur.isLoadingEarlier
      ) {
        return;
      }
      const totalAvailable =
        cur.listing.totalMeasuredItems + cur.listing.totalSkippedItems;
      const loadedEnd = cur.windowOffset + cur.items.length;
      if (loadedEnd >= totalAvailable) {
        return;
      }

      await fetchListingForState(set, get, {
        volumeId,
        scanId,
        dirId: cur.listing.currentDirId,
        categoryFilter: cur.categoryFilter,
        sortField: cur.sortField,
        sortDirection: cur.sortDirection,
        offset: loadedEnd,
        limit: DEFAULT_PAGE_LIMIT,
        mode: "append",
      });
    },

    loadEarlierItems: async (volumeId: string, scanId: string) => {
      const cur = get().viewsByVolume[volumeId];
      if (
        !cur ||
        cur.scanId !== scanId ||
        !cur.listing ||
        cur.isLoading ||
        cur.isLoadingMore ||
        cur.isLoadingEarlier ||
        cur.windowOffset <= 0
      ) {
        return;
      }

      const step = Math.min(DEFAULT_PAGE_LIMIT, cur.windowOffset);
      const nextOffset = cur.windowOffset - step;

      await fetchListingForState(set, get, {
        volumeId,
        scanId,
        dirId: cur.listing.currentDirId,
        categoryFilter: cur.categoryFilter,
        sortField: cur.sortField,
        sortDirection: cur.sortDirection,
        offset: nextOffset,
        limit: step,
        mode: "prepend",
      });
    },

    setHighlightedKey: (volumeId: string, key: string | null) => {
      set((state) => {
        const cur = state.viewsByVolume[volumeId];
        if (!cur || cur.highlightedKey === key) {
          return state;
        }
        return {
          viewsByVolume: {
            ...state.viewsByVolume,
            [volumeId]: {
              ...cur,
              highlightedKey: key,
            },
          },
        };
      });
    },
  }));
}

export const useExplorerStore = createExplorerStore();
