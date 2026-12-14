import { describe, expect, it } from "vitest";
import type { DetectiveService } from "../../services/ipc/detectiveApi";
import type {
  DetectiveFolderInspectorResponse,
  SnapshotComparisonOverview,
  SnapshotListResponse,
  SnapshotStorageStats,
  SnapshotSummary,
} from "../../types/detective";
import {
  chooseDefaultComparisonPair,
  createDetectiveStore,
} from "./detectiveStore";

const SAMPLE_STATS: SnapshotStorageStats = {
  volumeSnapshotCount: 2,
  maxSnapshotsPerVolume: 8,
  volumeBlobBytes: 2_621_440,
  maxBytesPerVolume: 67_108_864,
  totalBlobBytes: 2_621_440,
  maxTotalBytes: 201_326_592,
  databaseFileBytes: 4_194_304,
};

function makeSnapshot(
  snapshotId: string,
  scanId: string,
  volumeId: string,
  capturedAt: string,
  isBaseline: boolean,
  freeBytes: number,
  allocBytes: number,
): SnapshotSummary {
  return {
    snapshotId,
    scanId,
    volumeId,
    capturedAt,
    savedAt: capturedAt,
    label: isBaseline ? "Initial Baseline" : null,
    isBaseline,
    captureMode: isBaseline ? "manual_baseline" : "auto_after_baseline",
    mountPointAtScan: "D:\\",
    outcome: "partial",
    filesCount: 1000,
    foldersCount: 80,
    scannedAllocatedBytes: allocBytes,
    scannedLogicalBytes: allocBytes,
    volumeTotalBytesAtScan: 500_000_000_000,
    volumeUsedBytesAtScan: 500_000_000_000 - freeBytes,
    volumeFreeBytesAtScan: freeBytes,
    callerAvailableFreeBytesAtScan: freeBytes,
    skippedTotalCount: 2,
    skippedAccessDeniedCount: 1,
    skippedReparseCount: 1,
    skippedIoErrorCount: 0,
    vanishedDuringScanCount: 0,
    blobBytes: 1_310_720,
    uncompressedBytes: 8_388_608,
  };
}

describe("detectiveStore", () => {
  it("selects Baseline -> Latest by default when >= 2 snapshots exist", () => {
    const vol = "vol:{d-test}";
    const newest = makeSnapshot(
      "snap-3",
      "scan-3",
      vol,
      "2026-12-05T15:00:00Z",
      false,
      90_000_000_000,
      410_000_000_000,
    );
    const middle = makeSnapshot(
      "snap-2",
      "scan-2",
      vol,
      "2026-12-05T12:00:00Z",
      false,
      95_000_000_000,
      405_000_000_000,
    );
    const baseline = makeSnapshot(
      "snap-1",
      "scan-1",
      vol,
      "2026-12-05T09:00:00Z",
      true,
      100_000_000_000,
      400_000_000_000,
    );

    const pair = chooseDefaultComparisonPair(
      [newest, middle, baseline],
      null,
      null,
    );
    expect(pair).toEqual({ fromId: "snap-1", toId: "snap-3" });
  });

  it("isolates snapshot lists and comparisons per volume even under out-of-order IPC responses", async () => {
    const volC = "vol:{c-1}";
    const volD = "vol:{d-1}";

    let resolveStaleC: ((v: SnapshotListResponse) => void) | undefined;
    const staleCPromise = new Promise<SnapshotListResponse>((res) => {
      resolveStaleC = res;
    });

    const snapD1 = makeSnapshot(
      "snap-d1",
      "scan-d1",
      volD,
      "2026-12-05T09:00:00Z",
      true,
      100_000_000_000,
      390_000_000_000,
    );
    const snapD2 = makeSnapshot(
      "snap-d2",
      "scan-d2",
      volD,
      "2026-12-05T14:00:00Z",
      false,
      88_000_000_000,
      400_000_000_000,
    );

    const mockComparisonD: SnapshotComparisonOverview = {
      volumeId: volD,
      fromSnapshot: snapD1,
      toSnapshot: snapD2,
      mountPointChanged: false,
      partitionTotalChanged: false,
      windowsFreeDeltaBytes: -12_000_000_000,
      windowsUsedDeltaBytes: 12_000_000_000,
      windowsTotalDeltaBytes: 0,
      scannedAllocatedDeltaBytes: 10_000_000_000,
      scannedLogicalDeltaBytes: 10_000_000_000,
      filesCountDelta: 42,
      foldersCountDelta: 3,
      measurementGapBytes: 2_000_000_000,
      measurementGapRelation: "windows_higher_than_scanned",
      hasCoverageUncertainty: false,
      coverageSummary: {
        fromSkippedTotal: 2,
        toSkippedTotal: 2,
        coverageFlippedFoldersCount: 0,
        newlyUnreadableFoldersCount: 0,
        newlyUnreadableBaselineBytes: 0,
        newlyReadableFoldersCount: 0,
        newlyReadableTargetBytes: 0,
        partialCoverageFoldersCount: 1,
        groupedRemainderFoldersCount: 0,
        renamePolicyNote: "Path-based snapshots never guess renames.",
      },
      categoryDeltas: [],
      topGrowthFolders: [],
      topShrinkageFolders: [],
      coverageChangedFolders: [],
    };

    const mockRootInspectD: DetectiveFolderInspectorResponse = {
      volumeId: volD,
      fromSnapshotId: "snap-d1",
      toSnapshotId: "snap-d2",
      currentRelativePath: "",
      parentRelativePath: null,
      displayPath: "D:\\",
      breadcrumbs: [{ relativePath: "", label: "D:\\" }],
      folderConfidence: "verified",
      folderConfidenceNote: null,
      fromAllocatedBytes: 390_000_000_000,
      toAllocatedBytes: 400_000_000_000,
      allocatedDeltaBytes: 10_000_000_000,
      fromOmittedFilesCount: 0,
      toOmittedFilesCount: 0,
      items: [],
      totalChangedItems: 0,
      unchangedItemsHidden: 4,
      offset: 0,
      limit: 200,
    };

    let cCalls = 0;
    const mockApi: DetectiveService = {
      listVolumeSnapshots: async (volumeId) => {
        if (volumeId === volC) {
          cCalls += 1;
          if (cCalls === 1) {
            return staleCPromise;
          }
          return {
            volumeId: volC,
            snapshots: [],
            storageStats: { ...SAMPLE_STATS, volumeSnapshotCount: 0 },
            latestUnsavedScanId: "scan-c-latest",
          };
        }
        return {
          volumeId: volD,
          snapshots: [snapD2, snapD1],
          storageStats: SAMPLE_STATS,
          latestUnsavedScanId: null,
        };
      },
      saveScanSnapshot: async () => ({
        volumeId: volC,
        snapshots: [],
        storageStats: SAMPLE_STATS,
        latestUnsavedScanId: null,
      }),
      setBaselineSnapshot: async () => ({
        volumeId: volD,
        snapshots: [snapD2, snapD1],
        storageStats: SAMPLE_STATS,
        latestUnsavedScanId: null,
      }),
      deleteScanSnapshot: async () => ({
        volumeId: volD,
        snapshots: [snapD1],
        storageStats: { ...SAMPLE_STATS, volumeSnapshotCount: 1 },
        latestUnsavedScanId: null,
      }),
      compareVolumeSnapshots: async () => mockComparisonD,
      inspectSnapshotDiffFolder: async () => mockRootInspectD,
    };

    const store = createDetectiveStore(mockApi);

    // Kick off slow C: load, then switch to D: and kick off newer C: load
    const firstC = store.getState().loadSnapshotsForVolume(volC);
    await store.getState().loadSnapshotsForVolume(volD);
    await store.getState().loadSnapshotsForVolume(volC);

    // Resolve stale first C: response with a bogus snapshot -> must be ignored!
    resolveStaleC!({
      volumeId: volC,
      snapshots: [
        makeSnapshot(
          "stale-c",
          "scan-stale",
          volC,
          "2026-12-01T00:00:00Z",
          true,
          50_000_000_000,
          100_000_000_000,
        ),
      ],
      storageStats: SAMPLE_STATS,
      latestUnsavedScanId: null,
    });
    await firstC;

    expect(store.getState().viewsByVolume[volC]?.snapshots).toHaveLength(0);
    expect(store.getState().viewsByVolume[volC]?.latestUnsavedScanId).toBe(
      "scan-c-latest",
    );
    expect(store.getState().viewsByVolume[volD]?.snapshots).toHaveLength(2);
    expect(
      store.getState().viewsByVolume[volD]?.comparison?.windowsFreeDeltaBytes,
    ).toBe(-12_000_000_000);

    // Deleting snap-d2 drops D: back to 1 snapshot and clears comparison cleanly
    await store.getState().deleteSnapshotForVolume(volD, "snap-d2");
    expect(store.getState().viewsByVolume[volD]?.snapshots).toHaveLength(1);
    expect(store.getState().viewsByVolume[volD]?.comparison).toBeNull();
  });

  it("reports skippedSnapshotNotice cleanly without throwing when snapshot budget is exceeded", async () => {
    const volE = "vol:{e-budget}";
    const skipMsg =
      "Historical snapshot was skipped because adding 12.00 MiB would exceed the 64 MiB per-drive snapshot budget while preserving pinned baselines. The completed scan remains available in Storage Explorer.";

    const mockApi: DetectiveService = {
      listVolumeSnapshots: async () => ({
        volumeId: volE,
        snapshots: [],
        storageStats: SAMPLE_STATS,
        latestUnsavedScanId: "scan-e-over",
        skippedSnapshotNotice: null,
      }),
      saveScanSnapshot: async () => ({
        volumeId: volE,
        snapshots: [],
        storageStats: SAMPLE_STATS,
        latestUnsavedScanId: "scan-e-over",
        skippedSnapshotNotice: skipMsg,
      }),
      setBaselineSnapshot: async () => ({
        volumeId: volE,
        snapshots: [],
        storageStats: SAMPLE_STATS,
        latestUnsavedScanId: null,
      }),
      deleteScanSnapshot: async () => ({
        volumeId: volE,
        snapshots: [],
        storageStats: SAMPLE_STATS,
        latestUnsavedScanId: null,
      }),
      compareVolumeSnapshots: async () => {
        throw new Error("not called");
      },
      inspectSnapshotDiffFolder: async () => {
        throw new Error("not called");
      },
    };

    const store = createDetectiveStore(mockApi);
    const saved = await store.getState().saveSnapshotForVolume(
      volE,
      "scan-e-over",
      { label: "Try Save", setAsBaseline: true },
    );

    expect(saved).toBe(false);
    expect(store.getState().viewsByVolume[volE]?.error).toBeNull();
    expect(store.getState().viewsByVolume[volE]?.skippedSnapshotNotice).toBe(
      skipMsg,
    );
  });
});
