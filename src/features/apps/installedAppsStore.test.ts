import { describe, expect, it, vi } from "vitest";
import type { InstalledAppsService } from "../../services/ipc/installedAppsApi";
import type { ScansService } from "../../services/ipc/scansApi";
import type {
  InstalledAppEntry,
  UninstallTrackingSession,
} from "../../types/installedApps";
import {
  compareEstimateWithWindowsUsed,
  type ScanProgressEvent,
  type ScanSummary,
} from "../../types/scan";
import { createScanStore } from "../scanner/scanStore";
import {
  createInstalledAppsStore,
  findMatchingInstalledAppForPath,
} from "./installedAppsStore";

const XBOX_COD_ENTRY: InstalledAppEntry = {
  appId: "game:steam:1938090",
  displayName: "Call of Duty",
  publisher: "Activision",
  displayVersion: "1.42",
  kind: "managed_game",
  launcher: "steam",
  launcherDisplayName: "Steam",
  actionLabel: "Uninstall through Steam",
  routeKind: "steam_uninstall",
  routeSummary: "Steam uninstall dialog",
  canUninstall: true,
  uninstallUnavailableReason: null,
  launcherAvailable: true,
  handoffInstructions:
    'GRAVITY will open Steam\'s official uninstall confirmation dialog directly for "Call of Duty" on Games (D:), then rescan to measure free space.',
  installLocation: "D:\\SteamLibrary\\steamapps\\common\\Call of Duty",
  volumeId: "vol-d",
  driveLabel: "Games (D:)",
  launcherDriveLabel: "System (C:)",
  estimatedOnDiskBytes: 150_323_855_360,
  sizeScanId: "scan-d-1",
  stableExternalId: "1938090",
  locationNote: null,
};

function makeSession(
  overrides: Partial<UninstallTrackingSession> = {},
): UninstallTrackingSession {
  return {
    sessionId: "uninstall-1",
    appId: XBOX_COD_ENTRY.appId,
    displayName: XBOX_COD_ENTRY.displayName,
    launcher: "steam",
    launcherDisplayName: "Steam",
    actionLabel: "Uninstall through Steam",
    routeKind: "steam_uninstall",
    routeSummary: "Steam uninstall dialog",
    handoffInstructions: XBOX_COD_ENTRY.handoffInstructions,
    installLocation: XBOX_COD_ENTRY.installLocation,
    status: "awaiting_return",
    handoffLaunched: true,
    handoffError: null,
    baseline: {
      volumeId: "vol-d",
      isStableVolumeId: true,
      mountPointAtStart: "D:\\",
      driveLabel: "Games (D:)",
      capturedAt: "2026-12-16T10:00:00.000Z",
      freeBytesBefore: 40 * 1024 ** 3,
      totalBytesBefore: 1000 * 1024 ** 3,
      baselineUnavailableReason: null,
      appEstimatedOnDiskBytes: XBOX_COD_ENTRY.estimatedOnDiskBytes,
    },
    measurement: null,
    issueKind: null,
    issueMessage: null,
    retryable: true,
    updatedAt: "2026-12-16T10:00:00.000Z",
    ...overrides,
  };
}

describe("installedAppsStore", () => {
  it("matches only verified install folders and never matches lookalike folders", () => {
    expect(
      findMatchingInstalledAppForPath(
        [XBOX_COD_ENTRY],
        "D:\\SteamLibrary\\steamapps\\common\\Call of Duty",
      )?.appId,
    ).toBe(XBOX_COD_ENTRY.appId);
    expect(
      findMatchingInstalledAppForPath(
        [XBOX_COD_ENTRY],
        "D:\\SteamLibrary\\steamapps\\common\\Call of Duty\\Content\\cod.pak",
      )?.appId,
    ).toBe(XBOX_COD_ENTRY.appId);
    expect(
      findMatchingInstalledAppForPath(
        [XBOX_COD_ENTRY],
        "D:\\SteamLibrary\\steamapps\\common\\Call of Duty Fake",
      ),
    ).toBeNull();
    expect(
      findMatchingInstalledAppForPath(
        [XBOX_COD_ENTRY],
        "D:\\XboxGames\\LookalikeFolder",
      ),
    ).toBeNull();
  });

  it("canceling review makes zero backend calls, rescans tracked volume only once, and waits on busy scanner", async () => {
    const startHandoffMock = vi.fn(async () => makeSession());
    const bindMock = vi.fn(async () =>
      makeSession({ status: "rescanning" }),
    );
    const completeMock = vi.fn(async (req) => {
      if (req.scanOutcome === "busy") {
        return makeSession({
          status: "measurement_incomplete",
          issueKind: "scan_busy",
          issueMessage: "Another scan is running.",
        });
      }
      return makeSession({
        status: "measured",
        measurement: {
          measuredAt: "2026-12-16T10:05:00.000Z",
          rescanScanId: req.rescanScanId ?? null,
          rescanWasPartial: false,
          rescanCoverageNote: null,
          volumeId: "vol-d",
          mountPointAtFinish: "D:\\",
          freeBytesBefore: 40 * 1024 ** 3,
          freeBytesAfter: 58 * 1024 ** 3,
          freeSpaceDeltaBytes: 18 * 1024 ** 3,
          totalBytesAfter: 1000 * 1024 ** 3,
          completionVerification: "no_longer_detected",
          verificationLabel: "Uninstall status unverified",
          localPresenceNote: "No longer listed locally.",
          otherActivityNote: "Other disk activity can affect free space.",
        },
      });
    });

    const api: InstalledAppsService = {
      listInstalledApps: vi.fn(async () => ({
        supported: true,
        unsupportedReason: null,
        generatedAt: "2026-12-16T10:00:00.000Z",
        entries: [XBOX_COD_ENTRY],
        protectedOrFilteredCount: 5,
        warnings: [],
      })),
      getActiveUninstallSession: vi.fn(async () => null),
      startUninstallHandoff: startHandoffMock,
      retryUninstallHandoff: vi.fn(async () => makeSession()),
      bindUninstallRescan: bindMock,
      completeUninstallMeasurement: completeMock,
      cancelUninstallSession: vi.fn(async () =>
        makeSession({ status: "cancelled" }),
      ),
    };

    const store = createInstalledAppsStore(api);

    // 1. Open and cancel review -> zero backend calls
    store.getState().openReview(XBOX_COD_ENTRY);
    expect(store.getState().reviewingEntry?.appId).toBe(XBOX_COD_ENTRY.appId);
    store.getState().closeReview();
    expect(store.getState().reviewingEntry).toBeNull();
    expect(startHandoffMock).not.toHaveBeenCalled();

    // 2. Confirm handoff -> creates awaiting_return session
    store.getState().openReview(XBOX_COD_ENTRY);
    await store.getState().confirmAndStartHandoff();
    expect(startHandoffMock).toHaveBeenCalledWith(XBOX_COD_ENTRY.appId);
    expect(store.getState().activeSession?.status).toBe("awaiting_return");

    // 3. Busy scanner on ANOTHER drive -> does NOT start duplicate scan, marks busy cleanly
    const startScanSpy = vi.fn(async () => {});
    await store.getState().beginDoneRescan({
      activeScan: {
        scanId: "scan-c-running",
        volumeId: "vol-c",
        mountPoint: "C:\\",
        status: "running",
        startedAt: "2026-12-16T10:03:00.000Z",
        filesCount: 10,
        foldersCount: 2,
        scannedLogicalBytes: 1024,
        scannedAllocatedBytes: 4096,
        skippedTotalCount: 0,
        currentPathSample: "C:\\Users",
        elapsedMs: 500,
        finishedSummary: null,
      },
      isCleanupScanBusy: false,
      startScan: startScanSpy,
      getScanSnapshot: () => ({
        activeScan: null,
        lastAttemptByVolume: {},
        errorByVolume: {},
      }),
    });
    expect(startScanSpy).not.toHaveBeenCalled();
    expect(store.getState().activeSession?.issueKind).toBe("scan_busy");

    // 4. Already-running scan on SAME tracked volume D: -> attaches/waits without calling startScan!
    await store.getState().beginDoneRescan({
      activeScan: {
        scanId: "scan-d-already-running",
        volumeId: "vol-d",
        mountPoint: "D:\\",
        status: "running",
        startedAt: "2026-12-16T10:03:00.000Z",
        filesCount: 100,
        foldersCount: 10,
        scannedLogicalBytes: 4096,
        scannedAllocatedBytes: 4096,
        skippedTotalCount: 0,
        currentPathSample: "D:\\XboxGames",
        elapsedMs: 1200,
        finishedSummary: null,
      },
      isCleanupScanBusy: false,
      startScan: startScanSpy,
      getScanSnapshot: () => ({
        activeScan: null,
        lastAttemptByVolume: {},
        errorByVolume: {},
      }),
    });
    expect(startScanSpy).not.toHaveBeenCalled();
    expect(bindMock).toHaveBeenCalledWith(
      "uninstall-1",
      "scan-d-already-running",
    );
    expect(store.getState().rescanWait?.scanId).toBe("scan-d-already-running");
    expect(store.getState().rescanWait?.bound).toBe(true);

    // 5. Attached scan finishes -> completes measurement!
    const completedSummary: ScanSummary = {
      scanId: "scan-d-already-running",
      volumeId: "vol-d",
      mountPointAtScan: "D:\\",
      startedAt: "2026-12-16T10:04:00.000Z",
      finishedAt: "2026-12-16T10:04:10.000Z",
      durationMs: 10_000,
      outcome: "completed",
      failureReason: null,
      hasNestedTree: true,
      filesCount: 100,
      foldersCount: 10,
      scannedLogicalBytes: 4096,
      scannedAllocatedBytes: 4096,
      volumeTotalBytesAtScan: 1000 * 1024 ** 3,
      volumeUsedBytesAtScan: 942 * 1024 ** 3,
      windowsComparison: compareEstimateWithWindowsUsed(4096, 942 * 1024 ** 3),
      skippedAccessDeniedCount: 0,
      skippedReparseCount: 0,
      skippedIoErrorCount: 0,
      vanishedDuringScanCount: 0,
      topEntries: [],
      skippedSamples: [],
    };
    await store.getState().handleObservedScanResult(completedSummary);
    expect(store.getState().activeSession?.status).toBe("measured");
    expect(
      store.getState().activeSession?.measurement?.freeSpaceDeltaBytes,
    ).toBe(18 * 1024 ** 3);
  });

  it("prevents cancelled session from being updated by a late scan result", async () => {
    const bindMock = vi.fn(async () => makeSession({ status: "rescanning" }));
    const completeMock = vi.fn(async () => makeSession({ status: "measured" }));
    const cancelMock = vi.fn(async () => makeSession({ status: "cancelled" }));
    const api: InstalledAppsService = {
      listInstalledApps: vi.fn(async () => ({
        supported: true,
        unsupportedReason: null,
        generatedAt: "2026-12-16T10:00:00.000Z",
        entries: [XBOX_COD_ENTRY],
        protectedOrFilteredCount: 0,
        warnings: [],
      })),
      getActiveUninstallSession: vi.fn(async () => null),
      startUninstallHandoff: vi.fn(async () => makeSession()),
      retryUninstallHandoff: vi.fn(async () => makeSession()),
      bindUninstallRescan: bindMock,
      completeUninstallMeasurement: completeMock,
      cancelUninstallSession: cancelMock,
    };

    const store = createInstalledAppsStore(api);
    store.getState().openReview(XBOX_COD_ENTRY);
    await store.getState().confirmAndStartHandoff();

    const startScanSpy = vi.fn(async () => {});
    await store.getState().beginDoneRescan({
      activeScan: null,
      isCleanupScanBusy: false,
      startScan: startScanSpy,
      getScanSnapshot: () => ({
        activeScan: {
          scanId: "scan-d-late",
          volumeId: "vol-d",
          mountPoint: "D:\\",
          status: "running",
          startedAt: "2026-12-16T10:03:00.000Z",
          filesCount: 0,
          foldersCount: 0,
          scannedLogicalBytes: 0,
          scannedAllocatedBytes: 0,
          skippedTotalCount: 0,
          currentPathSample: "D:\\",
          elapsedMs: 100,
          finishedSummary: null,
        },
        lastAttemptByVolume: {},
        errorByVolume: {},
      }),
    });
    expect(startScanSpy).toHaveBeenCalledWith("vol-d");

    await store.getState().cancelTracking();
    expect(cancelMock).toHaveBeenCalledWith("uninstall-1");
    expect(store.getState().activeSession).toBeNull();

    // Late scan completion arrives after cancellation -> completely ignored!
    await store.getState().handleObservedScanResult({
      scanId: "scan-d-late",
      volumeId: "vol-d",
      mountPointAtScan: "D:\\",
      startedAt: "2026-12-16T10:04:00.000Z",
      finishedAt: "2026-12-16T10:04:10.000Z",
      durationMs: 10_000,
      outcome: "completed",
      failureReason: null,
      hasNestedTree: true,
      filesCount: 1,
      foldersCount: 1,
      scannedLogicalBytes: 4096,
      scannedAllocatedBytes: 4096,
      volumeTotalBytesAtScan: 1000 * 1024 ** 3,
      volumeUsedBytesAtScan: 942 * 1024 ** 3,
      windowsComparison: compareEstimateWithWindowsUsed(4096, 942 * 1024 ** 3),
      skippedAccessDeniedCount: 0,
      skippedReparseCount: 0,
      skippedIoErrorCount: 0,
      vanishedDuringScanCount: 0,
      topEntries: [],
      skippedSamples: [],
    });
    expect(completeMock).not.toHaveBeenCalled();
    expect(store.getState().activeSession).toBeNull();
  });

  it("reports unavailable baseline for mount fallback volumes without starting a rescan or fabricating a delta", async () => {
    const fallbackSession = makeSession({
      baseline: {
        volumeId: "mount:D:",
        isStableVolumeId: false,
        mountPointAtStart: "D:\\",
        driveLabel: "Games (D:)",
        capturedAt: "2026-12-16T10:00:00.000Z",
        freeBytesBefore: null,
        totalBytesBefore: null,
        baselineUnavailableReason:
          "Windows reported only a drive-letter mount fallback rather than a stable volume ID.",
        appEstimatedOnDiskBytes: null,
      },
    });
    const startScanSpy = vi.fn(async () => {});
    const bindMock = vi.fn(async () => fallbackSession);
    const completeMock = vi.fn(async () =>
      makeSession({
        ...fallbackSession,
        status: "measurement_incomplete",
        issueKind: "unstable_volume_identity",
        issueMessage:
          "Windows reported only a drive-letter mount fallback rather than a stable volume ID.",
        retryable: false,
      }),
    );

    const api: InstalledAppsService = {
      listInstalledApps: vi.fn(async () => ({
        supported: true,
        unsupportedReason: null,
        generatedAt: "2026-12-16T10:00:00.000Z",
        entries: [XBOX_COD_ENTRY],
        protectedOrFilteredCount: 0,
        warnings: [],
      })),
      getActiveUninstallSession: vi.fn(async () => null),
      startUninstallHandoff: vi.fn(async () => fallbackSession),
      retryUninstallHandoff: vi.fn(async () => fallbackSession),
      bindUninstallRescan: bindMock,
      completeUninstallMeasurement: completeMock,
      cancelUninstallSession: vi.fn(async () =>
        makeSession({ status: "cancelled" }),
      ),
    };

    const store = createInstalledAppsStore(api);
    store.getState().openReview(XBOX_COD_ENTRY);
    await store.getState().confirmAndStartHandoff();

    await store.getState().beginDoneRescan({
      activeScan: null,
      isCleanupScanBusy: false,
      startScan: startScanSpy,
      getScanSnapshot: () => ({
        activeScan: null,
        lastAttemptByVolume: {},
        errorByVolume: {},
      }),
    });

    expect(startScanSpy).not.toHaveBeenCalled();
    expect(bindMock).not.toHaveBeenCalled();
    expect(completeMock).toHaveBeenCalledWith({ sessionId: "uninstall-1" });
    expect(store.getState().activeSession?.status).toBe(
      "measurement_incomplete",
    );
    expect(store.getState().activeSession?.issueKind).toBe(
      "unstable_volume_identity",
    );
    expect(store.getState().activeSession?.measurement).toBeNull();
  });
});

describe("Codex review: existing completed scan before Done rescan", () => {
  it("ignores the old scan event until the new scan ID is known", async () => {
    const old = {
      volumeId: "vol-d",
      scanId: "scan-existing-before-done",
      startedAt: "2026-12-16T09:55:00.000Z",
      finishedAt: "2026-12-16T09:56:00.000Z",
      outcome: "completed",
    } as ScanSummary;
    const bind = vi.fn(async (_sessionId: string, _scanId: string) => {
      throw new Error("This scan finished before the uninstall session started.");
    });
    const api: InstalledAppsService = {
      listInstalledApps: vi.fn(),
      getActiveUninstallSession: vi.fn(),
      startUninstallHandoff: vi.fn(async () => makeSession()),
      retryUninstallHandoff: vi.fn(),
      bindUninstallRescan: bind,
      completeUninstallMeasurement: vi.fn(),
      cancelUninstallSession: vi.fn(),
    };
    const store = createInstalledAppsStore(api);
    store.getState().openReview(XBOX_COD_ENTRY);
    await store.getState().confirmAndStartHandoff();

    let releaseStart!: () => void;
    const startPending = new Promise<void>((resolve) => {
      releaseStart = resolve;
    });
    const waiting = store.getState().beginDoneRescan({
      activeScan: null,
      isCleanupScanBusy: false,
      startScan: vi.fn(() => startPending),
      getScanSnapshot: () => ({
        activeScan: null,
        lastAttemptByVolume: { "vol-d": old },
        errorByVolume: {},
      }),
    });

    // App.tsx forwards the current finished lastAttempt as soon as rescanWait is set.
    // At that point scanStore.startScan is still awaiting the new scan's IPC response.
    await store.getState().handleObservedScanResult(old);
    const observed = {
      bindCalls: bind.mock.calls,
      stillWaiting: store.getState().rescanWait !== null,
      status: store.getState().activeSession?.status,
      error: store.getState().sessionError?.message ?? null,
    };
    releaseStart();
    await waiting;
    expect(observed).toMatchObject({
      bindCalls: [],
      stillWaiting: true,
      status: "rescanning",
      error: null,
    });
    // After startScan resolves without establishing a new scan ID, the store exits "rescanning"
    // into a retryable failure state while preserving the original Free before baseline.
    expect(store.getState().activeSession?.status).toBe(
      "measurement_incomplete",
    );
    expect(store.getState().activeSession?.retryable).toBe(true);
    expect(
      store.getState().activeSession?.baseline?.freeBytesBefore,
    ).toBe(40 * 1024 ** 3);
  });

  it("handles a fast scan that finishes before startScan resolves exactly once and ignores old, wrong-drive, and wrong-ID results", async () => {
    const GIB = 1024 ** 3;
    const oldSummary: ScanSummary = {
      scanId: "scan-old-before-done",
      volumeId: "vol-d",
      mountPointAtScan: "D:\\",
      startedAt: "2026-12-16T09:50:00.000Z",
      finishedAt: "2026-12-16T09:51:00.000Z",
      durationMs: 1000,
      outcome: "completed",
      failureReason: null,
      hasNestedTree: true,
      filesCount: 10,
      foldersCount: 2,
      scannedLogicalBytes: 4096,
      scannedAllocatedBytes: 4096,
      volumeTotalBytesAtScan: 1000 * GIB,
      volumeUsedBytesAtScan: 960 * GIB,
      windowsComparison: compareEstimateWithWindowsUsed(4096, 960 * GIB),
      skippedAccessDeniedCount: 0,
      skippedReparseCount: 0,
      skippedIoErrorCount: 0,
      vanishedDuringScanCount: 0,
      topEntries: [],
      skippedSamples: [],
    };
    const fastNewSummary: ScanSummary = {
      ...oldSummary,
      scanId: "scan-fast-new-2",
      startedAt: "2026-12-16T10:02:00.000Z",
      finishedAt: "2026-12-16T10:02:01.000Z",
      volumeUsedBytesAtScan: 942 * GIB,
      windowsComparison: compareEstimateWithWindowsUsed(4096, 942 * GIB),
    };
    const wrongDriveSummary: ScanSummary = {
      ...fastNewSummary,
      scanId: "scan-c-other",
      volumeId: "vol-c",
      mountPointAtScan: "C:\\",
    };
    const wrongIdSameDriveSummary: ScanSummary = {
      ...fastNewSummary,
      scanId: "scan-d-unrelated",
    };

    const progressListeners: Array<(ev: ScanProgressEvent) => void> = [];
    let resolveStartIpc!: (ev: ScanProgressEvent) => void;
    const scansApi: ScansService = {
      startVolumeScan: vi.fn(
        () =>
          new Promise<ScanProgressEvent>((resolve) => {
            resolveStartIpc = resolve;
          }),
      ),
      cancelVolumeScan: vi.fn(),
      getActiveScan: vi.fn(async () => null),
      getLatestScanSummary: vi.fn(async () => oldSummary),
      subscribeScanProgress: vi.fn(async (cb) => {
        progressListeners.push(cb);
        return () => {};
      }),
    };
    const scanStore = createScanStore(scansApi);
    await scanStore.getState().initScanEvents();
    // Pre-populate an earlier completed scan on vol-d before clicking Done.
    scanStore.setState({
      finishedScanIds: { [oldSummary.scanId]: true },
      finishedSummariesById: { [oldSummary.scanId]: oldSummary },
      lastAttemptByVolume: { "vol-d": oldSummary },
    });

    const bindMock = vi.fn(async () => makeSession({ status: "rescanning" }));
    const completeMock = vi.fn(async (req) =>
      makeSession({
        status: "measured",
        measurement: {
          measuredAt: "2026-12-16T10:02:02.000Z",
          rescanScanId: req.rescanScanId ?? null,
          rescanWasPartial: false,
          rescanCoverageNote: null,
          volumeId: "vol-d",
          mountPointAtFinish: "D:\\",
          freeBytesBefore: 40 * GIB,
          freeBytesAfter: 58 * GIB,
          freeSpaceDeltaBytes: 18 * GIB,
          totalBytesAfter: 1000 * GIB,
          completionVerification: "no_longer_detected",
          verificationLabel: "Uninstall status unverified",
          localPresenceNote: "No longer listed locally.",
          otherActivityNote: "Other disk activity can affect free space.",
        },
      }),
    );
    const onAfterMeasure = vi.fn(async () => {});

    const appsApi: InstalledAppsService = {
      listInstalledApps: vi.fn(),
      getActiveUninstallSession: vi.fn(async () => null),
      startUninstallHandoff: vi.fn(async () => makeSession()),
      retryUninstallHandoff: vi.fn(),
      bindUninstallRescan: bindMock,
      completeUninstallMeasurement: completeMock,
      cancelUninstallSession: vi.fn(),
    };
    const appsStore = createInstalledAppsStore(appsApi);
    appsStore.getState().openReview(XBOX_COD_ENTRY);
    await appsStore.getState().confirmAndStartHandoff();

    const pendingDone = appsStore.getState().beginDoneRescan({
      activeScan: null,
      isCleanupScanBusy: false,
      startScan: (volId) => scanStore.getState().startScan(volId),
      getScanSnapshot: () => {
        const s = scanStore.getState();
        return {
          activeScan: s.activeScan,
          lastAttemptByVolume: s.lastAttemptByVolume,
          finishedSummariesById: s.finishedSummariesById,
          errorByVolume: s.errorByVolume,
        };
      },
      onAfterMeasure,
    });

    // While startVolumeScan is still pending: old scan, wrong-drive scan, and wrong-ID scan arrive.
    await appsStore.getState().handleObservedScanResult(oldSummary, onAfterMeasure);
    await appsStore.getState().handleObservedScanResult(wrongDriveSummary, onAfterMeasure);
    await appsStore.getState().handleObservedScanResult(wrongIdSameDriveSummary, onAfterMeasure);
    expect(bindMock).not.toHaveBeenCalled();
    expect(completeMock).not.toHaveBeenCalled();

    // Fast scan emits its terminal progress event BEFORE startVolumeScan IPC resolves!
    for (const emit of progressListeners) {
      emit({
        scanId: fastNewSummary.scanId,
        volumeId: "vol-d",
        mountPoint: "D:\\",
        status: "completed",
        startedAt: fastNewSummary.startedAt,
        elapsedMs: 1000,
        filesCount: 10,
        foldersCount: 2,
        scannedLogicalBytes: 4096,
        scannedAllocatedBytes: 4096,
        skippedTotalCount: 0,
        currentPathSample: null,
        finishedSummary: fastNewSummary,
      });
    }

    // Now startVolumeScan resolves with the fast scan's exact scanId.
    resolveStartIpc({
      scanId: fastNewSummary.scanId,
      volumeId: "vol-d",
      mountPoint: "D:\\",
      status: "running",
      startedAt: fastNewSummary.startedAt,
      elapsedMs: 0,
      filesCount: 0,
      foldersCount: 0,
      scannedLogicalBytes: 0,
      scannedAllocatedBytes: 0,
      skippedTotalCount: 0,
      currentPathSample: "D:\\",
      finishedSummary: null,
    });

    await pendingDone;

    // Duplicate delivery after handling must be a no-op.
    await appsStore.getState().handleObservedScanResult(fastNewSummary, onAfterMeasure);

    expect(bindMock).toHaveBeenCalledTimes(1);
    expect(bindMock).toHaveBeenCalledWith("uninstall-1", "scan-fast-new-2");
    expect(completeMock).toHaveBeenCalledTimes(1);
    expect(completeMock).toHaveBeenCalledWith(
      expect.objectContaining({
        sessionId: "uninstall-1",
        rescanScanId: "scan-fast-new-2",
        scanOutcome: "completed",
      }),
    );
    expect(onAfterMeasure).toHaveBeenCalledTimes(1);
    expect(appsStore.getState().activeSession?.status).toBe("measured");
    expect(appsStore.getState().activeSession?.measurement?.freeBytesBefore).toBe(40 * GIB);
    expect(appsStore.getState().activeSession?.measurement?.freeBytesAfter).toBe(58 * GIB);
    expect(appsStore.getState().activeSession?.measurement?.freeSpaceDeltaBytes).toBe(18 * GIB);
  });

  it("ignores wrong-drive and wrong-scan-ID results while waiting on a known scan ID", async () => {
    const GIB = 1024 ** 3;
    const bindMock = vi.fn(async () => makeSession({ status: "rescanning" }));
    const completeMock = vi.fn(async () => makeSession({ status: "measured" }));
    const api: InstalledAppsService = {
      listInstalledApps: vi.fn(),
      getActiveUninstallSession: vi.fn(async () => null),
      startUninstallHandoff: vi.fn(async () => makeSession()),
      retryUninstallHandoff: vi.fn(),
      bindUninstallRescan: bindMock,
      completeUninstallMeasurement: completeMock,
      cancelUninstallSession: vi.fn(),
    };
    const store = createInstalledAppsStore(api);
    store.getState().openReview(XBOX_COD_ENTRY);
    await store.getState().confirmAndStartHandoff();

    await store.getState().beginDoneRescan({
      activeScan: null,
      isCleanupScanBusy: false,
      startScan: vi.fn(async () => "scan-d-known-1"),
      getScanSnapshot: () => ({
        activeScan: {
          scanId: "scan-d-known-1",
          volumeId: "vol-d",
          mountPoint: "D:\\",
          status: "running",
          startedAt: "2026-12-16T10:03:00.000Z",
          filesCount: 0,
          foldersCount: 0,
          scannedLogicalBytes: 0,
          scannedAllocatedBytes: 0,
          skippedTotalCount: 0,
          currentPathSample: "D:\\",
          elapsedMs: 100,
          finishedSummary: null,
        },
        lastAttemptByVolume: {},
        errorByVolume: {},
      }),
    });

    const baseSummary: ScanSummary = {
      scanId: "scan-c-wrong",
      volumeId: "vol-c",
      mountPointAtScan: "C:\\",
      startedAt: "2026-12-16T10:03:00.000Z",
      finishedAt: "2026-12-16T10:03:05.000Z",
      durationMs: 5000,
      outcome: "completed",
      failureReason: null,
      hasNestedTree: true,
      filesCount: 1,
      foldersCount: 1,
      scannedLogicalBytes: 4096,
      scannedAllocatedBytes: 4096,
      volumeTotalBytesAtScan: 500 * GIB,
      volumeUsedBytesAtScan: 200 * GIB,
      windowsComparison: compareEstimateWithWindowsUsed(4096, 200 * GIB),
      skippedAccessDeniedCount: 0,
      skippedReparseCount: 0,
      skippedIoErrorCount: 0,
      vanishedDuringScanCount: 0,
      topEntries: [],
      skippedSamples: [],
    };

    // Wrong drive and wrong scan ID on D: are both ignored; wait remains intact.
    await store.getState().handleObservedScanResult(baseSummary);
    await store.getState().handleObservedScanResult({
      ...baseSummary,
      volumeId: "vol-d",
      mountPointAtScan: "D:\\",
      scanId: "scan-d-wrong-id",
    });
    expect(completeMock).not.toHaveBeenCalled();
    expect(store.getState().rescanWait?.scanId).toBe("scan-d-known-1");
    expect(store.getState().activeSession?.status).toBe("rescanning");
  });

  it("exits rescanning into a retryable failure preserving Free before on bind or measurement failure, and succeeds on retry", async () => {
    const GIB = 1024 ** 3;
    let bindCalls = 0;
    const bindMock = vi.fn(async (_sessionId: string, _scanId: string) => {
      bindCalls += 1;
      if (bindCalls === 1) {
        throw new Error("Temporary backend bind failure.");
      }
      return makeSession({ status: "rescanning" });
    });
    const completeMock = vi.fn(async (req) =>
      makeSession({
        status: "measured",
        measurement: {
          measuredAt: "2026-12-16T10:06:00.000Z",
          rescanScanId: req.rescanScanId ?? null,
          rescanWasPartial: false,
          rescanCoverageNote: null,
          volumeId: "vol-d",
          mountPointAtFinish: "D:\\",
          freeBytesBefore: 40 * GIB,
          freeBytesAfter: 58 * GIB,
          freeSpaceDeltaBytes: 18 * GIB,
          totalBytesAfter: 1000 * GIB,
          completionVerification: "no_longer_detected",
          verificationLabel: "Uninstall status unverified",
          localPresenceNote: "No longer listed locally.",
          otherActivityNote: "Other disk activity can affect free space.",
        },
      }),
    );

    const api: InstalledAppsService = {
      listInstalledApps: vi.fn(),
      getActiveUninstallSession: vi.fn(async () => null),
      startUninstallHandoff: vi.fn(async () => makeSession()),
      retryUninstallHandoff: vi.fn(),
      bindUninstallRescan: bindMock,
      completeUninstallMeasurement: completeMock,
      cancelUninstallSession: vi.fn(),
    };
    const store = createInstalledAppsStore(api);
    store.getState().openReview(XBOX_COD_ENTRY);
    await store.getState().confirmAndStartHandoff();

    // 1. Bind fails while joining an already-running same-drive scan -> exits "rescanning" cleanly!
    const startScanSpy = vi.fn(async () => "scan-should-not-start");
    const runningScan: ScanProgressEvent = {
      scanId: "scan-d-running-1",
      volumeId: "vol-d",
      mountPoint: "D:\\",
      status: "running",
      startedAt: "2026-12-16T10:03:00.000Z",
      filesCount: 12,
      foldersCount: 3,
      scannedLogicalBytes: 4096,
      scannedAllocatedBytes: 4096,
      skippedTotalCount: 0,
      currentPathSample: "D:\\XboxGames",
      elapsedMs: 400,
      finishedSummary: null,
    };
    await store.getState().beginDoneRescan({
      activeScan: runningScan,
      isCleanupScanBusy: false,
      startScan: startScanSpy,
      getScanSnapshot: () => ({
        activeScan: runningScan,
        lastAttemptByVolume: {},
        errorByVolume: {},
      }),
    });

    expect(startScanSpy).not.toHaveBeenCalled();
    expect(store.getState().rescanWait).toBeNull();
    expect(store.getState().activeSession?.status).toBe("measurement_incomplete");
    expect(store.getState().activeSession?.retryable).toBe(true);
    expect(store.getState().activeSession?.baseline?.freeBytesBefore).toBe(40 * GIB);
    expect(store.getState().activeSession?.issueMessage).toContain(
      "Temporary backend bind failure.",
    );

    // 2. Retrying joins the same running scan without duplicating it, binds cleanly, and measures!
    await store.getState().beginDoneRescan({
      activeScan: runningScan,
      isCleanupScanBusy: false,
      startScan: startScanSpy,
      getScanSnapshot: () => ({
        activeScan: runningScan,
        lastAttemptByVolume: {},
        errorByVolume: {},
      }),
    });
    expect(startScanSpy).not.toHaveBeenCalled();
    expect(store.getState().rescanWait?.scanId).toBe("scan-d-running-1");
    expect(store.getState().rescanWait?.bound).toBe(true);

    await store.getState().handleObservedScanResult({
      scanId: "scan-d-running-1",
      volumeId: "vol-d",
      mountPointAtScan: "D:\\",
      startedAt: "2026-12-16T10:03:00.000Z",
      finishedAt: "2026-12-16T10:03:10.000Z",
      durationMs: 10_000,
      outcome: "completed",
      failureReason: null,
      hasNestedTree: true,
      filesCount: 12,
      foldersCount: 3,
      scannedLogicalBytes: 4096,
      scannedAllocatedBytes: 4096,
      volumeTotalBytesAtScan: 1000 * GIB,
      volumeUsedBytesAtScan: 942 * GIB,
      windowsComparison: compareEstimateWithWindowsUsed(4096, 942 * GIB),
      skippedAccessDeniedCount: 0,
      skippedReparseCount: 0,
      skippedIoErrorCount: 0,
      vanishedDuringScanCount: 0,
      topEntries: [],
      skippedSamples: [],
    });

    expect(store.getState().activeSession?.status).toBe("measured");
    expect(store.getState().activeSession?.measurement?.freeBytesBefore).toBe(40 * GIB);
    expect(store.getState().activeSession?.measurement?.freeSpaceDeltaBytes).toBe(18 * GIB);
  });
});
