import { describe, expect, it } from "vitest";
import type { ExplorerService } from "../../services/ipc/explorerApi";
import type {
  ExplorerListingRequest,
  ExplorerListingResponse,
} from "../../types/explorer";
import { createExplorerStore } from "./explorerStore";

function makeListingResponse(
  req: ExplorerListingRequest,
  overrides: Partial<ExplorerListingResponse> = {},
): ExplorerListingResponse {
  const currentDirId = req.dirId ?? 0;
  return {
    scanId: req.scanId,
    volumeId: req.volumeId,
    currentDirId,
    parentDirId: currentDirId === 0 ? null : 0,
    currentPath: currentDirId === 0 ? "C:\\" : `C:\\Folder_${currentDirId}`,
    breadcrumbs:
      currentDirId === 0
        ? [{ dirId: 0, name: "C:\\" }]
        : [
            { dirId: 0, name: "C:\\" },
            { dirId: currentDirId, name: `Folder_${currentDirId}` },
          ],
    dirTotalAllocatedBytes: 100_000_000,
    dirTotalLogicalBytes: 98_000_000,
    dirTotalFilesCount: 50,
    dirTotalFoldersCount: 4,
    dirTotalSkippedCount: 1,
    filteredAllocatedBytes: req.categoryFilter ? 40_000_000 : 100_000_000,
    filteredLogicalBytes: req.categoryFilter ? 39_500_000 : 98_000_000,
    filteredFilesCount: req.categoryFilter ? 5 : 50,
    categoryBreakdown: [
      {
        category: "videos",
        allocatedBytes: 40_000_000,
        logicalBytes: 39_500_000,
        filesCount: 5,
      },
    ],
    treemapTiles: [
      {
        key: "dir:1",
        name: "Users",
        kind: "directory",
        isMapOnlyAggregate: false,
        dirId: 1,
        category: req.categoryFilter ?? null,
        allocatedBytes: 40_000_000,
        logicalBytes: 39_500_000,
        filesCount: 5,
        foldersCount: 2,
        skippedCount: 0,
      },
    ],
    items: [
      {
        key: "dir:1",
        name: "Users",
        kind: "directory",
        dirId: 1,
        category: req.categoryFilter ?? null,
        extension: null,
        skipReason: null,
        allocatedBytes: 40_000_000,
        logicalBytes: 39_500_000,
        filesCount: 5,
        foldersCount: 2,
        skippedCount: 0,
      },
    ],
    totalMeasuredItems: 1,
    totalSkippedItems: 0,
    offset: req.offset ?? 0,
    limit: req.limit ?? 200,
    revealedIndex: null,
    ...overrides,
  };
}

describe("explorerStore", () => {
  it("keeps explorer state isolated per volume and discards late out-of-order responses", async () => {
    let resolveSlowC!: (res: ExplorerListingResponse) => void;
    const calls: ExplorerListingRequest[] = [];

    const mockApi: ExplorerService = {
      getExplorerListing: (req) => {
        calls.push(req);
        if (req.volumeId === "vol:{c}" && req.dirId === 1) {
          return new Promise<ExplorerListingResponse>((res) => {
            resolveSlowC = res;
          });
        }
        return Promise.resolve(
          makeListingResponse(req, {
            currentPath: req.volumeId === "vol:{d}" ? "D:\\" : "C:\\",
          }),
        );
      },
    };

    const store = createExplorerStore(mockApi);

    await store.getState().syncVolumeScan("vol:{c}", "scan-c-1", true);
    expect(store.getState().viewsByVolume["vol:{c}"]?.listing?.currentPath).toBe("C:\\");

    const pendingSlow = store.getState().navigateToDir("vol:{c}", "scan-c-1", 1);
    await store.getState().navigateToDir("vol:{c}", "scan-c-1", 2);
    await store.getState().syncVolumeScan("vol:{d}", "scan-d-1", true);

    resolveSlowC(
      makeListingResponse(
        { volumeId: "vol:{c}", scanId: "scan-c-1", dirId: 1 },
        { currentDirId: 1, currentPath: "C:\\StaleFolder" },
      ),
    );
    await pendingSlow;

    expect(store.getState().viewsByVolume["vol:{c}"]?.currentDirId).toBe(2);
    expect(store.getState().viewsByVolume["vol:{d}"]?.listing?.currentPath).toBe("D:\\");
    expect(calls.length).toBe(4);
  });

  it("resets explorer path when a new scanId completes and skips IPC for legacy summary-only scans", async () => {
    let ipcCalls = 0;
    const mockApi: ExplorerService = {
      getExplorerListing: async (req) => {
        ipcCalls += 1;
        return makeListingResponse(req);
      },
    };

    const store = createExplorerStore(mockApi);

    await store.getState().syncVolumeScan("vol:{d}", "scan-legacy-p02", false);
    expect(ipcCalls).toBe(0);
    expect(store.getState().viewsByVolume["vol:{d}"]?.listing).toBeNull();

    await store.getState().syncVolumeScan("vol:{d}", "scan-new-p03", true);
    await store.getState().navigateToDir("vol:{d}", "scan-new-p03", 9);
    expect(store.getState().viewsByVolume["vol:{d}"]?.currentDirId).toBe(9);

    await store.getState().setCategoryFilter("vol:{d}", "scan-new-p03", "videos");
    expect(store.getState().viewsByVolume["vol:{d}"]?.categoryFilter).toBe("videos");

    await store.getState().setSort("vol:{d}", "scan-new-p03", "name");
    expect(store.getState().viewsByVolume["vol:{d}"]?.sortField).toBe("name");
    expect(store.getState().viewsByVolume["vol:{d}"]?.sortDirection).toBe("asc");

    await store.getState().syncVolumeScan("vol:{d}", "scan-newer-p03", true);
    expect(store.getState().viewsByVolume["vol:{d}"]?.currentDirId).toBe(0);
    expect(store.getState().viewsByVolume["vol:{d}"]?.categoryFilter).toBeNull();
  });

  it("reveals off-page file rows with bounded windowing while preserving active sort and category filter", async () => {
    const requests: ExplorerListingRequest[] = [];
    const allRows = Array.from({ length: 260 }, (_, idx) => {
      const isLastGiantFile = idx === 259;
      return {
        key: isLastGiantFile ? "file:0:giant" : `dir:${idx + 1}`,
        name: isLastGiantFile
          ? "zz_giant_video.mp4"
          : `folder_${String(idx + 1).padStart(3, "0")}`,
        kind: isLastGiantFile ? ("file" as const) : ("directory" as const),
        dirId: isLastGiantFile ? null : idx + 1,
        category: "videos" as const,
        extension: isLastGiantFile ? "mp4" : null,
        skipReason: null,
        allocatedBytes: isLastGiantFile ? 50_000_000_000 : 1_000_000,
        logicalBytes: isLastGiantFile ? 50_000_000_000 : 1_000_000,
        filesCount: 1,
        foldersCount: 0,
        skippedCount: 0,
      };
    });

    const mockApi: ExplorerService = {
      getExplorerListing: async (req) => {
        requests.push(req);
        const limit = req.limit ?? 200;
        let offset = req.offset ?? 0;
        let revealedIndex: number | null = null;
        if (req.revealKey) {
          const found = allRows.findIndex((r) => r.key === req.revealKey);
          if (found >= 0) {
            revealedIndex = found;
            offset = Math.min(
              Math.max(0, found - Math.floor(limit / 2)),
              allRows.length - limit,
            );
          }
        }
        return makeListingResponse(req, {
          totalMeasuredItems: allRows.length,
          offset,
          limit,
          revealedIndex,
          items: allRows.slice(offset, offset + limit),
        });
      },
    };

    const store = createExplorerStore(mockApi);
    await store.getState().syncVolumeScan("vol:{d}", "scan-260", true);
    await store.getState().setCategoryFilter("vol:{d}", "scan-260", "videos");
    await store.getState().setSort("vol:{d}", "scan-260", "name");

    const beforeReveal = store.getState().viewsByVolume["vol:{d}"]!;
    expect(beforeReveal.items).toHaveLength(200);
    expect(beforeReveal.windowOffset).toBe(0);
    expect(beforeReveal.items.some((r) => r.key === "file:0:giant")).toBe(false);

    // Map-only aggregate notice leaves rows, sort, filter, and highlight untouched
    store.getState().showMapAggregateNotice("vol:{d}", "Other 220 smaller items");
    expect(store.getState().viewsByVolume["vol:{d}"]?.mapNotice).toContain(
      "Other 220 smaller items",
    );
    expect(store.getState().viewsByVolume["vol:{d}"]?.highlightedKey).toBeNull();

    // Reveal off-page file:0:giant -> loads bounded 200-row window [60..260] preserving Name asc & Videos filter
    await store.getState().revealItemInTable("vol:{d}", "scan-260", "file:0:giant");
    const afterReveal = store.getState().viewsByVolume["vol:{d}"]!;
    expect(afterReveal.sortField).toBe("name");
    expect(afterReveal.sortDirection).toBe("asc");
    expect(afterReveal.categoryFilter).toBe("videos");
    expect(afterReveal.windowOffset).toBe(60);
    expect(afterReveal.items).toHaveLength(200);
    expect(afterReveal.highlightedKey).toBe("file:0:giant");
    expect(afterReveal.revealRequest?.key).toBe("file:0:giant");
    expect(afterReveal.items[afterReveal.items.length - 1]?.name).toBe(
      "zz_giant_video.mp4",
    );
    expect(requests[requests.length - 1]).toMatchObject({
      revealKey: "file:0:giant",
      sortField: "name",
      sortDirection: "asc",
      categoryFilter: "videos",
    });
  });

  it("loads largest files per volume, navigates directly to a file's containing directory, and invokes Show in Explorer", async () => {
    const revealedCalls: { volumeId?: string | null; path: string; selectItem?: boolean }[] = [];
    const mockApi: ExplorerService = {
      getExplorerListing: async (req) =>
        makeListingResponse(req, {
          currentDirId: req.dirId ?? 0,
          currentPath: req.dirId === 7 ? "D:\\XboxGames\\Call of Duty" : "D:\\",
          revealedIndex: req.revealKey ? 0 : null,
          ...(req.dirId === 7
            ? {
                items: [
                  {
                    key: "file:7:0",
                    name: "base_content.xpak",
                    kind: "file",
                    dirId: null,
                    category: "archives",
                    extension: "xpak",
                    skipReason: null,
                    allocatedBytes: 40_000_000_000,
                    logicalBytes: 40_000_000_000,
                    filesCount: 1,
                    foldersCount: 0,
                    skippedCount: 0,
                  },
                ],
              }
            : {}),
        }),
      getLargestFiles: async (req) => ({
        scanId: req.scanId,
        volumeId: req.volumeId,
        totalFilesScanned: 412,
        items: [
          {
            key: "file:7:0",
            name: "base_content.xpak",
            path: "D:\\XboxGames\\Call of Duty\\base_content.xpak",
            parentPath: "D:\\XboxGames\\Call of Duty",
            parentDirId: 7,
            category: "archives",
            extension: "xpak",
            allocatedBytes: 40_000_000_000,
            logicalBytes: 40_000_000_000,
          },
        ],
      }),
      showInExplorer: async (req) => {
        revealedCalls.push(req);
      },
    };

    const store = createExplorerStore(mockApi);
    await store.getState().loadLargestFiles("vol:{d}", "scan-d-1", null, 50);
    expect(store.getState().largestFilesByVolume["vol:{d}"]?.items).toHaveLength(1);
    expect(
      store.getState().largestFilesByVolume["vol:{d}"]?.items[0]?.name,
    ).toBe("base_content.xpak");

    store.getState().setBrowseMode("vol:{d}", "largest_files");
    expect(store.getState().browseModeByVolume["vol:{d}"]).toBe("largest_files");

    await store
      .getState()
      .openDirectoryAndReveal("vol:{d}", "scan-d-1", 7, "file:7:0");
    expect(store.getState().browseModeByVolume["vol:{d}"]).toBe("folders");
    expect(store.getState().viewsByVolume["vol:{d}"]?.currentDirId).toBe(7);
    expect(store.getState().viewsByVolume["vol:{d}"]?.highlightedKey).toBe(
      "file:7:0",
    );

    await store
      .getState()
      .showInExplorer(
        "vol:{d}",
        "D:\\XboxGames\\Call of Duty\\base_content.xpak",
        true,
      );
    expect(revealedCalls).toEqual([
      {
        volumeId: "vol:{d}",
        path: "D:\\XboxGames\\Call of Duty\\base_content.xpak",
        selectItem: true,
      },
    ]);
  });
});
