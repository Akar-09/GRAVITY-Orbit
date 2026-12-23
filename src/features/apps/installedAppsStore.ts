import { create, type StoreApi, type UseBoundStore } from "zustand";
import { normalizeIpcError } from "../../services/ipc/client";
import {
  type InstalledAppsService,
  tauriInstalledAppsApi,
} from "../../services/ipc/installedAppsApi";
import { normalizePlatformPathKey } from "../../services/platform/platform";
import type {
  InstalledAppEntry,
  MeasurementIssueKind,
  UninstallTrackingSession,
} from "../../types/installedApps";
import type { GravityIpcError } from "../../types/ipc";
import type { ScanProgressEvent, ScanSummary } from "../../types/scan";

export interface PendingUninstallRescan {
  readonly sessionId: string;
  readonly volumeId: string;
  readonly scanId: string | null;
  readonly bound: boolean;
  readonly attemptSeq: number;
}

export interface ScanLookupSnapshot {
  readonly activeScan: ScanProgressEvent | null;
  readonly lastAttemptByVolume: Record<string, ScanSummary | null>;
  readonly finishedSummariesById?: Record<string, ScanSummary | undefined>;
  readonly errorByVolume: Record<string, GravityIpcError | null>;
}

export interface BeginDoneRescanParams {
  readonly activeScan: ScanProgressEvent | null;
  readonly isCleanupScanBusy: boolean;
  readonly startScan: (volumeId: string) => Promise<string | null | void>;
  readonly getScanSnapshot: () => ScanLookupSnapshot;
  readonly onAfterMeasure?: (() => Promise<void>) | undefined;
}

export interface InstalledAppsStoreState {
  supported: boolean;
  unsupportedReason: string | null;
  entries: readonly InstalledAppEntry[];
  protectedOrFilteredCount: number;
  warnings: readonly string[];
  generatedAt: string | null;
  isLoading: boolean;
  hasLoaded: boolean;
  error: GravityIpcError | null;
  listSeq: number;

  reviewingEntry: InstalledAppEntry | null;
  activeSession: UninstallTrackingSession | null;
  isStartingHandoff: boolean;
  isRetryingHandoff: boolean;
  isCompletingMeasurement: boolean;
  rescanWait: PendingUninstallRescan | null;
  rescanAttemptSeq: number;
  sessionSeq: number;
  sessionError: GravityIpcError | null;

  loadInstalledApps: () => Promise<void>;
  syncActiveSession: () => Promise<void>;
  openReview: (entry: InstalledAppEntry) => void;
  closeReview: () => void;
  confirmAndStartHandoff: () => Promise<UninstallTrackingSession | null>;
  retryHandoff: () => Promise<UninstallTrackingSession | null>;
  beginDoneRescan: (params: BeginDoneRescanParams) => Promise<void>;
  handleObservedScanResult: (
    summary: ScanSummary,
    onAfterMeasure?: () => Promise<void>,
  ) => Promise<void>;
  cancelTracking: () => Promise<void>;
  dismissMeasuredSession: () => Promise<void>;
  dismissSessionError: () => void;
}

/**
 * Matches a browsed folder or focused protected file path to a verified eligible installed app or
 * managed game strictly by canonical install-location containment (never by folder name alone).
 */
export function findMatchingInstalledAppForPath(
  entries: readonly InstalledAppEntry[],
  targetPath: string | null | undefined,
): InstalledAppEntry | null {
  if (!targetPath) {
    return null;
  }
  const targetKey = normalizePlatformPathKey(targetPath, false);
  if (!targetKey) {
    return null;
  }

  let best: InstalledAppEntry | null = null;
  let bestLen = 0;

  for (const entry of entries) {
    if (!entry.installLocation) {
      continue;
    }
    const locKey = normalizePlatformPathKey(entry.installLocation, false);
    if (!locKey) {
      continue;
    }
    const matches =
      targetKey === locKey ||
      targetKey.startsWith(`${locKey}\\`) ||
      targetKey.startsWith(`${locKey}/`);
    if (matches && locKey.length > bestLen) {
      best = entry;
      bestLen = locKey.length;
    }
  }
  return best;
}

export function createInstalledAppsStore(
  apiOrGetter:
    | InstalledAppsService
    | (() => InstalledAppsService) = tauriInstalledAppsApi,
): UseBoundStore<StoreApi<InstalledAppsStoreState>> {
  const getApi = (): InstalledAppsService =>
    typeof apiOrGetter === "function" ? apiOrGetter() : apiOrGetter;
  let inFlightBind: {
    sessionId: string;
    scanId: string;
    promise: Promise<UninstallTrackingSession>;
  } | null = null;

  const ensureScanBoundOnBackend = async (
    sessionId: string,
    scanId: string,
  ): Promise<UninstallTrackingSession> => {
    if (
      inFlightBind !== null &&
      inFlightBind.sessionId === sessionId &&
      inFlightBind.scanId === scanId
    ) {
      return inFlightBind.promise;
    }
    const promise = getApi().bindUninstallRescan(sessionId, scanId);
    inFlightBind = { sessionId, scanId, promise };
    try {
      return await promise;
    } finally {
      if (inFlightBind?.promise === promise) {
        inFlightBind = null;
      }
    }
  };

  const findFinishedSummaryForExactScanId = (
    snap: ScanLookupSnapshot,
    volumeId: string,
    scanId: string,
  ): ScanSummary | null => {
    const byId = snap.finishedSummariesById?.[scanId];
    if (byId && byId.volumeId === volumeId && byId.scanId === scanId) {
      return byId;
    }
    const latest = snap.lastAttemptByVolume[volumeId];
    if (latest && latest.volumeId === volumeId && latest.scanId === scanId) {
      return latest;
    }
    return null;
  };

  return create<InstalledAppsStoreState>((set, get) => {
    const isAttemptCurrent = (
      expectedSessionSeq: number,
      expectedAttemptSeq: number,
      targetSessionId: string,
    ): boolean =>
      get().sessionSeq === expectedSessionSeq &&
      get().rescanAttemptSeq === expectedAttemptSeq &&
      get().activeSession?.sessionId === targetSessionId &&
      get().activeSession?.status !== "cancelled";

    const transitionToRetryableRescanFailure = (
      expectedSessionSeq: number,
      expectedAttemptSeq: number,
      targetSessionId: string,
      err: GravityIpcError,
      issueKind: MeasurementIssueKind = "scan_failed",
    ): void => {
      if (
        !isAttemptCurrent(
          expectedSessionSeq,
          expectedAttemptSeq,
          targetSessionId,
        )
      ) {
        return;
      }
      set((state) => ({
        rescanWait: null,
        isCompletingMeasurement: false,
        sessionError: err,
        activeSession:
          state.activeSession &&
          state.activeSession.sessionId === targetSessionId &&
          state.activeSession.status !== "cancelled"
            ? {
                ...state.activeSession,
                status: "measurement_incomplete",
                measurement: null,
                issueKind,
                issueMessage: `${err.message} Your original Free before baseline is preserved so you can retry.`,
                retryable: true,
              }
            : state.activeSession,
      }));
    };

    return {
    supported: true,
    unsupportedReason: null,
    entries: [],
    protectedOrFilteredCount: 0,
    warnings: [],
    generatedAt: null,
    isLoading: false,
    hasLoaded: false,
    error: null,
    listSeq: 0,

    reviewingEntry: null,
    activeSession: null,
    isStartingHandoff: false,
    isRetryingHandoff: false,
    isCompletingMeasurement: false,
    rescanWait: null,
    rescanAttemptSeq: 0,
    sessionSeq: 0,
    sessionError: null,

    loadInstalledApps: async () => {
      const nextSeq = get().listSeq + 1;
      set({
        listSeq: nextSeq,
        isLoading: true,
        error: null,
      });

      try {
        const res = await getApi().listInstalledApps();
        if (get().listSeq !== nextSeq) {
          return;
        }
        set({
          supported: res.supported,
          unsupportedReason: res.unsupportedReason,
          entries: res.entries,
          protectedOrFilteredCount: res.protectedOrFilteredCount,
          warnings: res.warnings,
          generatedAt: res.generatedAt,
          isLoading: false,
          hasLoaded: true,
          error: null,
        });
      } catch (err: unknown) {
        if (get().listSeq !== nextSeq) {
          return;
        }
        set({
          isLoading: false,
          hasLoaded: true,
          error: normalizeIpcError(err, "INTERNAL_ERROR"),
        });
      }
    },

    syncActiveSession: async () => {
      try {
        const existing = await getApi().getActiveUninstallSession();
        if (get().activeSession === null && existing !== null) {
          set({ activeSession: existing });
        }
      } catch {
        // Non-fatal outside Tauri runtime
      }
    },

    openReview: (entry) => {
      set({
        reviewingEntry: entry,
        sessionError: null,
      });
    },

    closeReview: () => {
      if (get().isStartingHandoff) {
        return;
      }
      set({ reviewingEntry: null });
    },

    confirmAndStartHandoff: async () => {
      const target = get().reviewingEntry;
      if (!target || get().isStartingHandoff) {
        return null;
      }

      const nextSessionSeq = get().sessionSeq + 1;
      const nextAttemptSeq = get().rescanAttemptSeq + 1;
      set({
        sessionSeq: nextSessionSeq,
        rescanAttemptSeq: nextAttemptSeq,
        isStartingHandoff: true,
        rescanWait: null,
        sessionError: null,
      });

      try {
        const session = await getApi().startUninstallHandoff(target.appId);
        if (get().sessionSeq !== nextSessionSeq) {
          return null;
        }
        set({
          reviewingEntry: null,
          activeSession: session,
          isStartingHandoff: false,
          sessionError: null,
        });
        return session;
      } catch (err: unknown) {
        if (get().sessionSeq !== nextSessionSeq) {
          return null;
        }
        set({
          isStartingHandoff: false,
          sessionError: normalizeIpcError(err, "VALIDATION_ERROR"),
        });
        return null;
      }
    },

    retryHandoff: async () => {
      const current = get().activeSession;
      if (!current || get().isRetryingHandoff) {
        return null;
      }

      const expectedSeq = get().sessionSeq;
      set({
        isRetryingHandoff: true,
        sessionError: null,
      });

      try {
        const updated = await getApi().retryUninstallHandoff(current.sessionId);
        if (
          get().sessionSeq !== expectedSeq ||
          get().activeSession?.sessionId !== current.sessionId
        ) {
          return null;
        }
        set({
          activeSession: updated,
          isRetryingHandoff: false,
          sessionError: null,
        });
        return updated;
      } catch (err: unknown) {
        if (get().sessionSeq !== expectedSeq) {
          return null;
        }
        set({
          isRetryingHandoff: false,
          sessionError: normalizeIpcError(err, "VALIDATION_ERROR"),
        });
        return null;
      }
    },

    beginDoneRescan: async ({
      activeScan,
      isCleanupScanBusy,
      startScan,
      getScanSnapshot,
      onAfterMeasure,
    }) => {
      const session = get().activeSession;
      if (!session || session.status === "cancelled") {
        return;
      }
      if (get().rescanWait !== null || get().isCompletingMeasurement) {
        return;
      }

      const sessionSeq = get().sessionSeq;
      const attemptSeq = get().rescanAttemptSeq + 1;
      set({ rescanAttemptSeq: attemptSeq });
      const baseline = session.baseline;
      if (!baseline || !baseline.isStableVolumeId) {
        set({ isCompletingMeasurement: true, sessionError: null });
        try {
          const updated = await getApi().completeUninstallMeasurement({
            sessionId: session.sessionId,
          });
          if (isAttemptCurrent(sessionSeq, attemptSeq, session.sessionId)) {
            set({
              activeSession: updated,
              isCompletingMeasurement: false,
            });
          }
        } catch (err: unknown) {
          if (isAttemptCurrent(sessionSeq, attemptSeq, session.sessionId)) {
            set({
              isCompletingMeasurement: false,
              sessionError: normalizeIpcError(err, "INTERNAL_ERROR"),
            });
          }
        }
        return;
      }

      const trackedVolumeId = baseline.volumeId;

      // Guard: never start a duplicate scan if cleanup scan or another drive's scan is running.
      if (isCleanupScanBusy) {
        set({ isCompletingMeasurement: true, sessionError: null });
        try {
          const updated = await getApi().completeUninstallMeasurement({
            sessionId: session.sessionId,
            scanOutcome: "busy",
          });
          if (isAttemptCurrent(sessionSeq, attemptSeq, session.sessionId)) {
            set({
              activeSession: updated,
              isCompletingMeasurement: false,
            });
          }
        } catch (err: unknown) {
          transitionToRetryableRescanFailure(
            sessionSeq,
            attemptSeq,
            session.sessionId,
            normalizeIpcError(err, "INTERNAL_ERROR"),
            "scan_busy",
          );
        }
        return;
      }

      if (activeScan !== null) {
        if (
          activeScan.volumeId === trackedVolumeId &&
          activeScan.status === "running"
        ) {
          const joinedScanId = activeScan.scanId;
          // Bind and wait for the already-running scan on the exact tracked volume without duplicating it.
          set((state) => ({
            rescanWait: {
              sessionId: session.sessionId,
              volumeId: trackedVolumeId,
              scanId: joinedScanId,
              bound: false,
              attemptSeq,
            },
            activeSession: state.activeSession
              ? {
                  ...state.activeSession,
                  status: "rescanning",
                  issueKind: null,
                  issueMessage: null,
                }
              : null,
            sessionError: null,
          }));
          try {
            const boundSession = await ensureScanBoundOnBackend(
              session.sessionId,
              joinedScanId,
            );
            if (!isAttemptCurrent(sessionSeq, attemptSeq, session.sessionId)) {
              return;
            }
            const waitAfterBind = get().rescanWait;
            if (
              waitAfterBind &&
              waitAfterBind.sessionId === session.sessionId &&
              waitAfterBind.attemptSeq === attemptSeq &&
              waitAfterBind.scanId === joinedScanId
            ) {
              set({
                activeSession: boundSession,
                rescanWait: { ...waitAfterBind, bound: true },
              });
              const finishedNow = findFinishedSummaryForExactScanId(
                getScanSnapshot(),
                trackedVolumeId,
                joinedScanId,
              );
              if (finishedNow !== null) {
                await get().handleObservedScanResult(
                  finishedNow,
                  onAfterMeasure,
                );
              }
            }
          } catch (err: unknown) {
            transitionToRetryableRescanFailure(
              sessionSeq,
              attemptSeq,
              session.sessionId,
              normalizeIpcError(err, "VALIDATION_ERROR"),
              "scan_failed",
            );
          }
          return;
        }

        // Scanner is busy with another drive or cancelling — record honest retryable busy state.
        set({ isCompletingMeasurement: true, sessionError: null });
        try {
          const updated = await getApi().completeUninstallMeasurement({
            sessionId: session.sessionId,
            scanOutcome: "busy",
          });
          if (isAttemptCurrent(sessionSeq, attemptSeq, session.sessionId)) {
            set({
              activeSession: updated,
              isCompletingMeasurement: false,
            });
          }
        } catch (err: unknown) {
          transitionToRetryableRescanFailure(
            sessionSeq,
            attemptSeq,
            session.sessionId,
            normalizeIpcError(err, "INTERNAL_ERROR"),
            "scan_busy",
          );
        }
        return;
      }

      const prevAttemptId =
        getScanSnapshot().lastAttemptByVolume[trackedVolumeId]?.scanId ?? null;

      set((state) => ({
        rescanWait: {
          sessionId: session.sessionId,
          volumeId: trackedVolumeId,
          scanId: null,
          bound: false,
          attemptSeq,
        },
        activeSession: state.activeSession
          ? {
              ...state.activeSession,
              status: "rescanning",
              issueKind: null,
              issueMessage: null,
            }
          : null,
        sessionError: null,
      }));

      // Trigger the existing scanStore scan on the ORIGINAL tracked volume ID (never selectedVolumeId!).
      // While `rescanWait.scanId === null`, any earlier completed scan is ignored until this attempt's
      // exact scan ID is returned or established.
      let returnedScanId: string | null | void;
      try {
        returnedScanId = await startScan(trackedVolumeId);
      } catch (err: unknown) {
        transitionToRetryableRescanFailure(
          sessionSeq,
          attemptSeq,
          session.sessionId,
          normalizeIpcError(err, "INTERNAL_ERROR"),
          "scan_failed",
        );
        return;
      }

      // Re-check session & attempt guards in case user cancelled or retried while startScan awaited IPC.
      const waitNow = get().rescanWait;
      if (
        !isAttemptCurrent(sessionSeq, attemptSeq, session.sessionId) ||
        !waitNow ||
        waitNow.attemptSeq !== attemptSeq ||
        waitNow.sessionId !== session.sessionId
      ) {
        return;
      }

      const snap = getScanSnapshot();
      const startErr = snap.errorByVolume[trackedVolumeId];
      if (startErr) {
        set({ rescanWait: null, isCompletingMeasurement: true });
        const errIssueKind: MeasurementIssueKind =
          startErr.code === "SCAN_ALREADY_RUNNING" ||
          startErr.code === "CLEANUP_BUSY"
            ? "scan_busy"
            : "scan_failed";
        try {
          const updated = await getApi().completeUninstallMeasurement({
            sessionId: session.sessionId,
            scanOutcome: errIssueKind === "scan_busy" ? "busy" : "failed",
            scanErrorMessage: startErr.message,
          });
          if (isAttemptCurrent(sessionSeq, attemptSeq, session.sessionId)) {
            set({
              activeSession: updated,
              isCompletingMeasurement: false,
            });
          }
        } catch (err: unknown) {
          transitionToRetryableRescanFailure(
            sessionSeq,
            attemptSeq,
            session.sessionId,
            normalizeIpcError(err, "INTERNAL_ERROR"),
            errIssueKind,
          );
        }
        return;
      }

      let startedScanId: string | null =
        typeof returnedScanId === "string" && returnedScanId.trim().length > 0
          ? returnedScanId.trim()
          : null;
      if (
        startedScanId === null &&
        snap.activeScan &&
        snap.activeScan.volumeId === trackedVolumeId &&
        snap.activeScan.scanId !== prevAttemptId
      ) {
        startedScanId = snap.activeScan.scanId;
      }
      if (startedScanId === null) {
        const latestAttempt = snap.lastAttemptByVolume[trackedVolumeId];
        if (
          latestAttempt &&
          latestAttempt.volumeId === trackedVolumeId &&
          latestAttempt.scanId !== prevAttemptId
        ) {
          startedScanId = latestAttempt.scanId;
        }
      }

      if (startedScanId === null) {
        transitionToRetryableRescanFailure(
          sessionSeq,
          attemptSeq,
          session.sessionId,
          normalizeIpcError(
            new Error(
              "GRAVITY could not confirm the new drive rescan ID. Retry rescan to check free space.",
            ),
            "INTERNAL_ERROR",
          ),
          "scan_failed",
        );
        return;
      }

      // Lock this attempt strictly to the new scan ID before checking any finished result or binding.
      set((state) =>
        state.rescanWait &&
        state.rescanWait.sessionId === session.sessionId &&
        state.rescanWait.attemptSeq === attemptSeq
          ? {
              rescanWait: {
                ...state.rescanWait,
                scanId: startedScanId,
              },
            }
          : state,
      );

      // Handle fast scans that already completed before the startScan IPC promise resolved — once only.
      const alreadyFinished = findFinishedSummaryForExactScanId(
        snap,
        trackedVolumeId,
        startedScanId,
      );
      if (alreadyFinished !== null) {
        await get().handleObservedScanResult(alreadyFinished, onAfterMeasure);
        return;
      }

      try {
        const boundSession = await ensureScanBoundOnBackend(
          session.sessionId,
          startedScanId,
        );
        if (!isAttemptCurrent(sessionSeq, attemptSeq, session.sessionId)) {
          return;
        }
        const waitAfterBind = get().rescanWait;
        if (
          waitAfterBind &&
          waitAfterBind.sessionId === session.sessionId &&
          waitAfterBind.attemptSeq === attemptSeq &&
          waitAfterBind.scanId === startedScanId
        ) {
          set({
            activeSession: boundSession,
            rescanWait: {
              ...waitAfterBind,
              bound: true,
            },
          });
          const finishedDuringBind = findFinishedSummaryForExactScanId(
            getScanSnapshot(),
            trackedVolumeId,
            startedScanId,
          );
          if (finishedDuringBind !== null) {
            await get().handleObservedScanResult(
              finishedDuringBind,
              onAfterMeasure,
            );
          }
        }
      } catch (err: unknown) {
        transitionToRetryableRescanFailure(
          sessionSeq,
          attemptSeq,
          session.sessionId,
          normalizeIpcError(err, "VALIDATION_ERROR"),
          "scan_failed",
        );
      }
    },

    handleObservedScanResult: async (summary, onAfterMeasure) => {
      const wait = get().rescanWait;
      const session = get().activeSession;
      if (!wait || !session) {
        return;
      }
      if (
        wait.sessionId !== session.sessionId ||
        wait.volumeId !== summary.volumeId
      ) {
        return;
      }
      // Never allow an earlier or unrelated scan to claim an attempt whose scan ID is still pending.
      if (wait.scanId === null || wait.scanId !== summary.scanId) {
        return;
      }
      const expectedSessionSeq = get().sessionSeq;
      const expectedAttemptSeq = wait.attemptSeq;
      if (get().rescanAttemptSeq !== expectedAttemptSeq) {
        return;
      }

      const targetSessionId = session.sessionId;
      const alreadyBound = wait.bound && wait.scanId === summary.scanId;
      set({
        rescanWait: null,
        isCompletingMeasurement: true,
        sessionError: null,
      });

      try {
        if (!alreadyBound) {
          await ensureScanBoundOnBackend(targetSessionId, summary.scanId);
          if (
            !isAttemptCurrent(
              expectedSessionSeq,
              expectedAttemptSeq,
              targetSessionId,
            )
          ) {
            return;
          }
        }

        const updated = await getApi().completeUninstallMeasurement({
          sessionId: targetSessionId,
          rescanScanId: summary.scanId,
          scanOutcome: summary.outcome,
          scanErrorMessage: summary.failureReason,
        });

        if (
          !isAttemptCurrent(
            expectedSessionSeq,
            expectedAttemptSeq,
            targetSessionId,
          )
        ) {
          return;
        }

        set({
          activeSession: updated,
          isCompletingMeasurement: false,
          sessionError: null,
        });

        if (
          (summary.outcome === "completed" || summary.outcome === "partial") &&
          onAfterMeasure
        ) {
          await onAfterMeasure();
        }
      } catch (err: unknown) {
        transitionToRetryableRescanFailure(
          expectedSessionSeq,
          expectedAttemptSeq,
          targetSessionId,
          normalizeIpcError(err, "INTERNAL_ERROR"),
          "scan_failed",
        );
      }
    },

    cancelTracking: async () => {
      const current = get().activeSession;
      const nextSeq = get().sessionSeq + 1;
      const nextAttemptSeq = get().rescanAttemptSeq + 1;
      set({
        sessionSeq: nextSeq,
        rescanAttemptSeq: nextAttemptSeq,
        rescanWait: null,
        activeSession: null,
        isStartingHandoff: false,
        isRetryingHandoff: false,
        isCompletingMeasurement: false,
        sessionError: null,
      });

      if (current && current.status !== "cancelled") {
        try {
          await getApi().cancelUninstallSession(current.sessionId);
        } catch {
          // Session already cancelled/superseded on backend
        }
      }
    },

    dismissMeasuredSession: async () => {
      await get().cancelTracking();
    },

    dismissSessionError: () => {
      set({ sessionError: null });
    },
    };
  });
}

let activeInstalledAppsService: InstalledAppsService = tauriInstalledAppsApi;

export function setInstalledAppsServiceForTests(
  service: InstalledAppsService = tauriInstalledAppsApi,
): void {
  activeInstalledAppsService = service;
}

export const useInstalledAppsStore = createInstalledAppsStore(
  () => activeInstalledAppsService,
);
