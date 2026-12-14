import { describe, expect, it } from "vitest";
import type { ScansService } from "../../services/ipc/scansApi";
import {
  compareEstimateWithWindowsUsed,
  type ScanProgressEvent,
  type ScanSummary,
} from "../../types/scan";
import { createScanStore } from "./scanStore";

function makeSampleSummary(
  scanId: string,
  volumeId: string,
  mountPoint: string,
  outcome: ScanSummary["outcome"] = "partial",
): ScanSummary {
  const scannedAllocatedBytes = 171_000_000_000;
  const volumeUsedBytesAtScan = 205_000_000_000;
  return {
    scanId,
    volumeId,
    mountPointAtScan: mountPoint,
    startedAt: "2026-12-04T11:50:00.000Z",
    finishedAt: "2026-12-04T11:50:04.000Z",
    durationMs: 4000,
    outcome,
    failureReason: null,
    hasNestedTree: true,
    filesCount: 2500,
    foldersCount: 180,
    scannedLogicalBytes: 170_000_000_000,
    scannedAllocatedBytes,
    volumeTotalBytesAtScan: 255_000_000_000,
    volumeUsedBytesAtScan,
    windowsComparison: compareEstimateWithWindowsUsed(
      scannedAllocatedBytes,
      volumeUsedBytesAtScan,
    ),
    skippedAccessDeniedCount: 2,
    skippedReparseCount: 4,
    skippedIoErrorCount: 0,
    vanishedDuringScanCount: 1,
    topEntries: [
      {
        name: "Users",
        relativePath: "Users",
        kind: "directory",
        allocatedBytes: 110_000_000_000,
        logicalBytes: 109_500_000_000,
        filesCount: 1800,
        foldersCount: 120,
        skippedCount: 1,
      },
    ],
    skippedSamples: [
      {
        path: `${mountPoint}System Volume Information`,
        reason: "access_denied",
        detail: "Win32 error 5",
      },
    ],
  };
}

describe("scanStore", () => {
  it("isolates scan events by volumeId so a background C: scan never overwrites D: results", async () => {
    const handlers: Array<(ev: ScanProgressEvent) => void> = [];
    const summaryD = makeSampleSummary("scan-d-prev", "vol:{d}", "D:\\", "completed");

    const mockApi: ScansService = {
      startVolumeScan: async (volumeId) => ({
        scanId: "scan-c-live",
        volumeId,
        mountPoint: "C:\\",
        status: "running",
        startedAt: "2026-12-04T11:55:00.000Z",
        elapsedMs: 0,
        filesCount: 0,
        foldersCount: 0,
        scannedLogicalBytes: 0,
        scannedAllocatedBytes: 0,
        skippedTotalCount: 0,
        currentPathSample: "C:\\",
        finishedSummary: null,
      }),
      cancelVolumeScan: async (scanId) => ({
        scanId,
        volumeId: "vol:{c}",
        mountPoint: "C:\\",
        status: "cancelling",
        startedAt: "2026-12-04T11:55:00.000Z",
        elapsedMs: 500,
        filesCount: 120,
        foldersCount: 15,
        scannedLogicalBytes: 5_000_000,
        scannedAllocatedBytes: 5_120_000,
        skippedTotalCount: 1,
        currentPathSample: "C:\\Windows",
        finishedSummary: null,
      }),
      getActiveScan: async () => null,
      getLatestScanSummary: async (volumeId) =>
        volumeId === "vol:{d}" ? summaryD : null,
      subscribeScanProgress: async (cb) => {
        handlers.push(cb);
        return () => {};
      },
    };

    const store = createScanStore(mockApi);
    await store.getState().initScanEvents();

    // User starts scan on C:
    await store.getState().startScan("vol:{c}");
    expect(store.getState().activeScan?.volumeId).toBe("vol:{c}");

    // User switches selected drive to D: and loads D:'s saved SQLite summary
    await store.getState().loadLatestSummaryForVolume("vol:{d}");
    expect(store.getState().usableSummariesByVolume["vol:{d}"]?.scanId).toBe("scan-d-prev");

    // Background C: scan finishes and emits terminal event
    const finishedC = makeSampleSummary("scan-c-live", "vol:{c}", "C:\\", "partial");
    for (const emit of handlers) {
      emit({
        scanId: "scan-c-live",
        volumeId: "vol:{c}",
        mountPoint: "C:\\",
        status: "partial",
        startedAt: finishedC.startedAt,
        elapsedMs: finishedC.durationMs,
        filesCount: finishedC.filesCount,
        foldersCount: finishedC.foldersCount,
        scannedLogicalBytes: finishedC.scannedLogicalBytes,
        scannedAllocatedBytes: finishedC.scannedAllocatedBytes,
        skippedTotalCount: 6,
        currentPathSample: null,
        finishedSummary: finishedC,
      });
    }

    // C: receives its new summary, while D:'s summary remains untouched!
    expect(store.getState().activeScan).toBeNull();
    expect(store.getState().usableSummariesByVolume["vol:{c}"]?.scanId).toBe("scan-c-live");
    expect(store.getState().usableSummariesByVolume["vol:{d}"]?.scanId).toBe("scan-d-prev");
  });

  it("preserves prior usable summary when a subsequent scan is cancelled", async () => {
    const existingUsable = makeSampleSummary("scan-1", "vol:{c}", "C:\\", "partial");

    const mockApi: ScansService = {
      startVolumeScan: async (volumeId) => ({
        scanId: "scan-2",
        volumeId,
        mountPoint: "C:\\",
        status: "running",
        startedAt: "2026-12-04T11:56:00.000Z",
        elapsedMs: 0,
        filesCount: 0,
        foldersCount: 0,
        scannedLogicalBytes: 0,
        scannedAllocatedBytes: 0,
        skippedTotalCount: 0,
        currentPathSample: "C:\\",
        finishedSummary: null,
      }),
      cancelVolumeScan: async (scanId) => ({
        scanId,
        volumeId: "vol:{c}",
        mountPoint: "C:\\",
        status: "cancelling",
        startedAt: "2026-12-04T11:56:00.000Z",
        elapsedMs: 300,
        filesCount: 40,
        foldersCount: 5,
        scannedLogicalBytes: 1_000_000,
        scannedAllocatedBytes: 1_024_000,
        skippedTotalCount: 0,
        currentPathSample: "C:\\Users",
        finishedSummary: null,
      }),
      getActiveScan: async () => null,
      getLatestScanSummary: async () => existingUsable,
      subscribeScanProgress: async () => () => {},
    };

    const store = createScanStore(mockApi);
    await store.getState().loadLatestSummaryForVolume("vol:{c}");
    expect(store.getState().usableSummariesByVolume["vol:{c}"]?.scanId).toBe("scan-1");

    await store.getState().startScan("vol:{c}");
    await store.getState().cancelActiveScan();
    expect(store.getState().activeScan?.status).toBe("cancelling");

    const cancelledSummary = makeSampleSummary("scan-2", "vol:{c}", "C:\\", "cancelled");
    store.getState().applyProgressEvent({
      scanId: "scan-2",
      volumeId: "vol:{c}",
      mountPoint: "C:\\",
      status: "cancelled",
      startedAt: cancelledSummary.startedAt,
      elapsedMs: 350,
      filesCount: 42,
      foldersCount: 5,
      scannedLogicalBytes: 1_000_000,
      scannedAllocatedBytes: 1_024_000,
      skippedTotalCount: 0,
      currentPathSample: null,
      finishedSummary: cancelledSummary,
    });

    expect(store.getState().lastAttemptByVolume["vol:{c}"]?.outcome).toBe("cancelled");
    expect(store.getState().usableSummariesByVolume["vol:{c}"]?.scanId).toBe("scan-1");
  });

  it("does not resurrect activeScan if terminal event arrives before startVolumeScan resolves, and ignores stale SQLite summary reads", async () => {
    const handlers: Array<(ev: ScanProgressEvent) => void> = [];
    let resolveStart!: (ev: ScanProgressEvent) => void;
    let resolveSqliteRead!: (s: ScanSummary | null) => void;

    const staleDbSummary = makeSampleSummary("scan-old", "vol:{c}", "C:\\", "partial");
    const freshLiveSummary = makeSampleSummary("scan-fast", "vol:{c}", "C:\\", "completed");

    const mockApi: ScansService = {
      startVolumeScan: () =>
        new Promise<ScanProgressEvent>((res) => {
          resolveStart = res;
        }),
      cancelVolumeScan: async () => {
        throw new Error("not used");
      },
      getActiveScan: async () => null,
      getLatestScanSummary: () =>
        new Promise<ScanSummary | null>((res) => {
          resolveSqliteRead = res;
        }),
      subscribeScanProgress: async (cb) => {
        handlers.push(cb);
        return () => {};
      },
    };

    const store = createScanStore(mockApi);
    await store.getState().initScanEvents();

    // Start slow SQLite read for C: AND start a super-fast live scan on C:
    const pendingDbLoad = store.getState().loadLatestSummaryForVolume("vol:{c}");
    const pendingStart = store.getState().startScan("vol:{c}");

    // Terminal event arrives BEFORE `startVolumeScan` promise resolves!
    for (const emit of handlers) {
      emit({
        scanId: "scan-fast",
        volumeId: "vol:{c}",
        mountPoint: "C:\\",
        status: "completed",
        startedAt: freshLiveSummary.startedAt,
        elapsedMs: 12,
        filesCount: freshLiveSummary.filesCount,
        foldersCount: freshLiveSummary.foldersCount,
        scannedLogicalBytes: freshLiveSummary.scannedLogicalBytes,
        scannedAllocatedBytes: freshLiveSummary.scannedAllocatedBytes,
        skippedTotalCount: 0,
        currentPathSample: null,
        finishedSummary: freshLiveSummary,
      });
    }

    // Now startVolumeScan resolves with its initial running snapshot
    resolveStart({
      scanId: "scan-fast",
      volumeId: "vol:{c}",
      mountPoint: "C:\\",
      status: "running",
      startedAt: freshLiveSummary.startedAt,
      elapsedMs: 0,
      filesCount: 0,
      foldersCount: 0,
      scannedLogicalBytes: 0,
      scannedAllocatedBytes: 0,
      skippedTotalCount: 0,
      currentPathSample: "C:\\",
      finishedSummary: null,
    });
    await pendingStart;

    // activeScan must remain null (not wedged in running!), and usable summary must be scan-fast
    expect(store.getState().activeScan).toBeNull();
    expect(store.getState().usableSummariesByVolume["vol:{c}"]?.scanId).toBe("scan-fast");

    // Stale SQLite read resolves late with scan-old — must NOT overwrite scan-fast!
    resolveSqliteRead(staleDbSummary);
    await pendingDbLoad;
    expect(store.getState().usableSummariesByVolume["vol:{c}"]?.scanId).toBe("scan-fast");
  });
});
