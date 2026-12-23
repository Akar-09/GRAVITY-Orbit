import { describe, expect, it } from "vitest";
import type { CleanupService } from "../../services/ipc/cleanupApi";
import type {
  BatchSafetyInspectionResponse,
  FileSafetyInspectionItem,
  ManualDeleteInspectionSummary,
  ManualDeleteTargetInspection,
} from "../../types/cleanup";
import type { VolumeInfo } from "../../types/drive";
import type { ScanSummary } from "../../types/scan";
import {
  createManualDeleteStore,
  normalizeWinPathKey,
} from "./manualDeleteStore";

function makeSafetyItem(
  path: string,
  overrides: Partial<FileSafetyInspectionItem> = {},
): FileSafetyInspectionItem {
  const key = normalizeWinPathKey(path);
  return {
    requestedPath: path,
    normalizedPathKey: key,
    canonicalPath: path,
    safetyClass: "ordinary_eligible_user_file",
    reasonCode: "approved_user_location",
    canManualDelete: true,
    canAutoCleanup: false,
    canQuarantine: true,
    badgeLabel: "User file",
    detailHeadline: "Eligible for manual deletion after confirmation.",
    detailReason: "Verified regular user file in an approved personal folder.",
    uninstallGuidance: null,
    installedGame: null,
    launcherLabel: null,
    allocatedBytes: 10 * 1024 * 1024,
    logicalBytes: 10 * 1024 * 1024,
    hardlinkCount: 1,
    isInUse: false,
    isReadonly: false,
    ...overrides,
  };
}

function classifySyntheticLiveSafety(path: string): FileSafetyInspectionItem {
  const lower = path.toLowerCase();
  if (
    lower.endsWith("\\pagefile.sys") ||
    lower.endsWith("\\hiberfil.sys") ||
    lower.endsWith("\\swapfile.sys")
  ) {
    return makeSafetyItem(path, {
      safetyClass: "protected",
      reasonCode: "paging_or_hibernation_file",
      canManualDelete: false,
      canQuarantine: false,
      badgeLabel: "Protected • Windows needs this",
      detailHeadline: "This file can't be deleted in GRAVITY.",
      detailReason: "Active Windows paging or hibernation storage.",
      allocatedBytes: 16 * 1024 * 1024 * 1024,
      logicalBytes: 16 * 1024 * 1024 * 1024,
    });
  }
  if (lower.includes("ntuser.dat") || lower.includes("\\windows\\system32\\")) {
    return makeSafetyItem(path, {
      safetyClass: "protected",
      reasonCode: "windows_os_or_boot",
      canManualDelete: false,
      canQuarantine: false,
      badgeLabel: "Protected • Windows needs this",
      detailHeadline: "This file can't be deleted in GRAVITY.",
      detailReason: "Protected Windows OS or registry file.",
      allocatedBytes: 4 * 1024 * 1024,
      logicalBytes: 4 * 1024 * 1024,
    });
  }
  if (lower.includes("steamapps\\common\\hades")) {
    return makeSafetyItem(path, {
      safetyClass: "protected",
      reasonCode: "managed_game_installation",
      canManualDelete: false,
      canQuarantine: false,
      badgeLabel: "Protected • Uninstall through Steam",
      detailHeadline: "This file can't be deleted in GRAVITY.",
      detailReason: "Installed Steam game file (Hades).",
      uninstallGuidance: "Uninstall Hades through Steam.",
      installedGame: "Hades",
      launcherLabel: "Steam",
      allocatedBytes: 2 * 1024 * 1024 * 1024,
      logicalBytes: 2 * 1024 * 1024 * 1024,
    });
  }
  if (lower.includes("hardlinked_backup")) {
    return makeSafetyItem(path, {
      safetyClass: "protected",
      reasonCode: "multiple_hard_links",
      canManualDelete: false,
      canQuarantine: false,
      badgeLabel: "Protected • Multiple hard links",
      detailHeadline: "This file can't be deleted in GRAVITY.",
      detailReason:
        "File shares storage blocks across 2 directory links and won't free disk space if unlinked.",
      hardlinkCount: 2,
    });
  }
  if (lower.includes("locked_capture")) {
    return makeSafetyItem(path, {
      safetyClass: "protected",
      reasonCode: "locked_or_in_use",
      canManualDelete: false,
      canQuarantine: false,
      badgeLabel: "Protected • In use",
      detailHeadline: "This file can't be deleted in GRAVITY.",
      detailReason: "File is currently open in another process.",
      isInUse: true,
    });
  }
  return makeSafetyItem(path);
}

function toManualTarget(
  safety: FileSafetyInspectionItem,
  idx: number,
): ManualDeleteTargetInspection {
  const name = safety.requestedPath.split("\\").pop() ?? safety.requestedPath;
  return {
    targetId: `mtarget-${idx + 1}`,
    name,
    path: safety.requestedPath,
    logicalBytes: safety.canManualDelete ? safety.logicalBytes : 0,
    allocatedBytes: safety.canManualDelete ? safety.allocatedBytes : 0,
    canRemove: safety.canManualDelete,
    safetyClass: safety.safetyClass,
    reasonCode: safety.reasonCode,
    badgeLabel: safety.badgeLabel,
    uninstallGuidance: safety.uninstallGuidance,
    isCurrentlyInUse: safety.isInUse,
    hasMultipleHardlinks: safety.hardlinkCount > 1,
    blockReason: safety.canManualDelete ? null : "system_critical",
    blockMessage: safety.canManualDelete ? null : safety.detailReason,
    installedGame: safety.installedGame,
  };
}

describe("manualDeleteStore v1.2.1 safety policy enforcement", () => {
  it("fails closed before live inspection, blocks protected/game/locked/hardlinked files, skips blocked items in range and Select-all, and executes only confirmed user files", async () => {
    const volId = "vol:{c-manual}";
    let executeCalledCount = 0;

    const mockApi = {
      inspectFilesSafety: async (
        volumeId: string,
        paths: readonly string[],
      ): Promise<BatchSafetyInspectionResponse> => ({
        volumeId,
        inspectedAt: "2026-12-15T01:00:00.000Z",
        items: paths.map((p) => classifySyntheticLiveSafety(p)),
      }),
      inspectManualDeleteTargets: async (
        volumeId: string,
        paths: readonly string[],
      ) => {
        const targets = paths.map((p, idx) =>
          toManualTarget(classifySyntheticLiveSafety(p), idx),
        );
        const eligibleTargets = targets.filter((t) => t.canRemove);
        const excludedTargets = targets.filter((t) => !t.canRemove);
        return {
          sessionId:
            eligibleTargets.length > 0
              ? `sess-${eligibleTargets.length}`
              : "",
          volumeId,
          driveDisplayName: "System (C:)",
          mountPoint: "C:\\",
          targets,
          eligibleTargets,
          excludedTargets,
          removableCount: eligibleTargets.length,
          blockedCount: excludedTargets.length,
          totalEstimatedBytes: eligibleTargets.reduce(
            (sum, t) => sum + t.allocatedBytes,
            0,
          ),
          hasInstalledGameFiles: false,
          affectedGames: [],
        };
      },
      executeManualDelete: async (sessionId: string) => {
        executeCalledCount += 1;
        expect(sessionId).toBe("sess-2");
        return {
          deletionId: "mdel-exec-1",
          volumeId: volId,
          driveDisplayName: "System (C:)",
          mountPoint: "C:\\",
          startedAt: "2026-12-15T01:05:00.000Z",
          finishedAt: "2026-12-15T01:05:01.000Z",
          status: "partial" as const,
          requestedFilesCount: 2,
          deletedFilesCount: 1,
          skippedFilesCount: 1,
          deletedLogicalBytes: 10 * 1024 * 1024,
          deletedAllocatedBytes: 10 * 1024 * 1024,
          volumeFreeBytesBefore: 50_000_000_000,
          volumeFreeBytesAfter: 50_010_485_760,
          volumeFreeDeltaBytes: 10 * 1024 * 1024,
          freeSpaceExplanation:
            "Permanently deleted 1 verified regular file(s).",
          itemOutcomes: [
            {
              candidateId: "mtarget-1",
              name: "clip.mp4",
              path: "C:\\Users\\Alice\\Videos\\clip.mp4",
              deleted: true,
              logicalBytes: 10 * 1024 * 1024,
              allocatedBytes: 10 * 1024 * 1024,
              skipReason: null,
              message: "Permanently deleted via verified exclusive file handle.",
            },
            {
              candidateId: "mtarget-2",
              name: "archive_bundle.zip",
              path: "C:\\Users\\Alice\\Downloads\\archive_bundle.zip",
              deleted: false,
              logicalBytes: 0,
              allocatedBytes: 0,
              skipReason: "in_use_by_another_process" as const,
              message: "File became open in another process before delete.",
            },
          ],
        };
      },
    } as unknown as CleanupService;

    const store = createManualDeleteStore(mockApi);

    const fUser1 = {
      path: "C:\\Users\\Alice\\Videos\\clip.mp4",
      name: "clip.mp4",
      estimatedBytes: 10 * 1024 * 1024,
    };
    const fPagefile = {
      path: "C:\\pagefile.sys",
      name: "pagefile.sys",
      estimatedBytes: 16 * 1024 * 1024 * 1024,
    };
    const fGame = {
      path: "C:\\Program Files (x86)\\Steam\\steamapps\\common\\Hades\\Hades.pkg",
      name: "Hades.pkg",
      estimatedBytes: 2 * 1024 * 1024 * 1024,
    };
    const fHardlink = {
      path: "C:\\Users\\Alice\\Documents\\hardlinked_backup.tar",
      name: "hardlinked_backup.tar",
      estimatedBytes: 50 * 1024 * 1024,
    };
    const fLocked = {
      path: "C:\\Users\\Alice\\Videos\\locked_capture.mkv",
      name: "locked_capture.mkv",
      estimatedBytes: 80 * 1024 * 1024,
    };
    const fUser2 = {
      path: "C:\\Users\\Alice\\Downloads\\archive_bundle.zip",
      name: "archive_bundle.zip",
      estimatedBytes: 10 * 1024 * 1024,
    };
    const allVisible = [
      fUser1,
      fPagefile,
      fGame,
      fHardlink,
      fLocked,
      fUser2,
    ];

    // 1. BEFORE live inspection, even an ordinary user file cannot be selected!
    store.getState().toggleFileSelection(volId, fUser1);
    store.getState().selectSingleFile(volId, fUser1);
    store.getState().selectAllEligibleFiles(volId, allVisible);
    expect(Object.keys(store.getState().selectedByVolume[volId] ?? {})).toEqual(
      [],
    );
    expect(store.getState().focusedFileByVolume[volId]?.name).toBe("clip.mp4");

    // 2. Right-clicking protected pagefile.sys or installed Steam game reports removableCount === 0
    //    and NEVER adds the blocked item to selectedByVolume!
    for (const blocked of [fPagefile, fGame, fHardlink, fLocked]) {
      await store.getState().openContextMenuForFile({
        x: 100,
        y: 120,
        volumeId: volId,
        clickedFile: blocked,
      });
      expect(store.getState().contextMenu?.inspection?.removableCount).toBe(0);
      expect(
        Object.keys(store.getState().selectedByVolume[volId] ?? {}),
      ).toEqual([]);
      store.getState().openConfirmationFromContextMenu();
      expect(store.getState().confirmModalOpen).toBe(false);
    }

    // 3. Run live batch inspection for visible rows
    await store
      .getState()
      .inspectVisibleFilesSafety(
        volId,
        "scan-1",
        allVisible.map((f) => f.path),
      );
    expect(store.getState().isFileLiveEligible(volId, fUser1.path)).toBe(true);
    expect(store.getState().isFileLiveEligible(volId, fUser2.path)).toBe(true);
    expect(store.getState().isFileLiveEligible(volId, fPagefile.path)).toBe(
      false,
    );
    expect(store.getState().isFileLiveEligible(volId, fGame.path)).toBe(false);
    expect(store.getState().isFileLiveEligible(volId, fHardlink.path)).toBe(
      false,
    );
    expect(store.getState().isFileLiveEligible(volId, fLocked.path)).toBe(
      false,
    );

    // 4. Attempting to select protected/game/hardlink/locked files after inspection still does nothing
    store.getState().toggleFileSelection(volId, fPagefile);
    store.getState().toggleFileSelection(volId, fGame);
    store.getState().toggleFileSelection(volId, fHardlink);
    store.getState().toggleFileSelection(volId, fLocked);
    expect(Object.keys(store.getState().selectedByVolume[volId] ?? {})).toEqual(
      [],
    );

    // 5. Shift-range selection across mixed rows selects ONLY verified eligible user files!
    store.getState().toggleFileSelection(volId, fUser1);
    store.getState().selectFileRange(volId, allVisible, fUser2);
    expect(
      Object.keys(store.getState().selectedByVolume[volId] ?? {}).sort(),
    ).toEqual([
      normalizeWinPathKey(fUser2.path),
      normalizeWinPathKey(fUser1.path),
    ]);

    // 6. Select all eligible skips the 4 protected/locked/hardlinked items and surfaces a clear notice
    store.getState().clearVolumeSelection(volId);
    store.getState().selectAllEligibleFiles(volId, allVisible);
    expect(
      Object.keys(store.getState().selectedByVolume[volId] ?? {}).length,
    ).toBe(2);
    expect(store.getState().mixedSelectionNotice).toContain(
      "Selected 2 verified eligible user file(s). Skipped 4 protected, temporary, or unverified item(s).",
    );

    // 7. Cancel confirmation keeps files untouched (0 executeManualDelete calls)
    await store.getState().openConfirmationForSelectedFiles(volId);
    expect(store.getState().confirmModalOpen).toBe(true);
    store.getState().cancelConfirmation();
    expect(store.getState().confirmModalOpen).toBe(false);
    expect(executeCalledCount).toBe(0);

    // 8. Confirm deletion executes once, prunes deleted file, and reports skipped file
    await store.getState().openConfirmationForSelectedFiles(volId);
    expect(store.getState().confirmModalOpen).toBe(true);
    let callbackDeletedKeys: readonly string[] = [];
    const rep = await store.getState().executeConfirmedDelete({
      activeScanId: "scan-1",
      onAfterDelete: async (_r, keys) => {
        callbackDeletedKeys = keys;
      },
    });
    expect(executeCalledCount).toBe(1);
    expect(rep?.deletedFilesCount).toBe(1);
    expect(rep?.skippedFilesCount).toBe(1);
    expect(callbackDeletedKeys).toEqual([normalizeWinPathKey(fUser1.path)]);
    expect(
      store.getState().deletedByVolumeScan[`${volId}::scan-1`]?.[
        normalizeWinPathKey(fUser1.path)
      ],
    ).toBe(true);
  });

  it("prunes newly protected or locked items out of mixed selections before confirmation, fails closed on IPC errors, and drops stale responses across drive/scan invalidation", async () => {
    const volId = "vol:{c-mixed}";
    let secondFileBecameProtected = false;
    const delayedHolder: {
      resolve: ((res: BatchSafetyInspectionResponse) => void) | null;
    } = { resolve: null };

    const mockApi = {
      inspectFilesSafety: async (
        volumeId: string,
        paths: readonly string[],
      ): Promise<BatchSafetyInspectionResponse> => {
        if (paths.some((p) => p.includes("slow_late_response"))) {
          return new Promise<BatchSafetyInspectionResponse>((resolve) => {
            delayedHolder.resolve = resolve;
          });
        }
        if (paths.some((p) => p.includes("ipc_explosion"))) {
          throw new Error("Volume disconnected during metadata query");
        }
        return {
          volumeId,
          inspectedAt: "2026-12-15T01:10:00.000Z",
          items: paths.map((p) => makeSafetyItem(p)),
        };
      },
      inspectManualDeleteTargets: async (
        volumeId: string,
        paths: readonly string[],
      ) => {
        const targets = paths.map((p, idx) => {
          if (secondFileBecameProtected && p.includes("mutable_second.zip")) {
            return toManualTarget(
              makeSafetyItem(p, {
                safetyClass: "protected",
                reasonCode: "locked_or_in_use",
                canManualDelete: false,
                canQuarantine: false,
                badgeLabel: "Protected • In use",
                detailReason: "File was opened by another application.",
                isInUse: true,
              }),
              idx,
            );
          }
          return toManualTarget(makeSafetyItem(p), idx);
        });
        const eligibleTargets = targets.filter((t) => t.canRemove);
        const excludedTargets = targets.filter((t) => !t.canRemove);
        return {
          sessionId: "sess-pruned-1",
          volumeId,
          driveDisplayName: "System (C:)",
          mountPoint: "C:\\",
          targets,
          eligibleTargets,
          excludedTargets,
          removableCount: eligibleTargets.length,
          blockedCount: excludedTargets.length,
          totalEstimatedBytes: eligibleTargets.reduce(
            (sum, t) => sum + t.allocatedBytes,
            0,
          ),
          hasInstalledGameFiles: false,
          affectedGames: [],
        };
      },
      executeManualDelete: async () => {
        throw new Error("Should not execute without explicit confirmation");
      },
    } as unknown as CleanupService;

    const store = createManualDeleteStore(mockApi);
    const f1 = {
      path: "C:\\Users\\Alice\\Videos\\keep_eligible.mp4",
      name: "keep_eligible.mp4",
      estimatedBytes: 10 * 1024 * 1024,
    };
    const f2 = {
      path: "C:\\Users\\Alice\\Downloads\\mutable_second.zip",
      name: "mutable_second.zip",
      estimatedBytes: 10 * 1024 * 1024,
    };

    await store
      .getState()
      .inspectVisibleFilesSafety(volId, "scan-mix-1", [f1.path, f2.path]);
    store.getState().toggleFileSelection(volId, f1);
    store.getState().toggleFileSelection(volId, f2);
    expect(
      Object.keys(store.getState().selectedByVolume[volId] ?? {}).length,
    ).toBe(2);

    // File f2 becomes locked right before opening confirmation -> stripped from pending session & selection,
    // excluded bytes are NOT counted in totalEstimatedBytes, and visible mixedSelectionNotice explains why!
    secondFileBecameProtected = true;
    await store.getState().openConfirmationForSelectedFiles(volId);
    expect(store.getState().confirmModalOpen).toBe(true);
    expect(store.getState().activeInspection?.removableCount).toBe(1);
    expect(store.getState().activeInspection?.totalEstimatedBytes).toBe(
      10 * 1024 * 1024,
    );
    expect(store.getState().mixedSelectionNotice).toContain(
      "mutable_second.zip (Protected • In use)",
    );
    expect(
      Object.keys(store.getState().selectedByVolume[volId] ?? {}),
    ).toEqual([normalizeWinPathKey(f1.path)]);
    store.getState().cancelConfirmation();

    // Failing IPC query fails closed and prunes any affected file from selection
    await store
      .getState()
      .inspectVisibleFilesSafety(
        volId,
        "scan-mix-1",
        ["C:\\Users\\Alice\\Videos\\ipc_explosion.mp4"],
        { forceRevalidate: true },
      );
    const failedKey = normalizeWinPathKey(
      "C:\\Users\\Alice\\Videos\\ipc_explosion.mp4",
    );
    expect(
      store.getState().safetyByVolume[volId]?.[failedKey]?.canManualDelete,
    ).toBe(false);
    expect(
      store.getState().safetyByVolume[volId]?.[failedKey]?.safetyClass,
    ).toBe("unknown_or_unverified");

    // In-flight response arriving AFTER invalidateSafetyState (e.g. drive switch or rescan) is dropped!
    const latePath = "C:\\Users\\Alice\\Videos\\slow_late_response.mp4";
    const pendingPromise = store
      .getState()
      .inspectVisibleFilesSafety(volId, "scan-mix-1", [latePath]);
    store.getState().invalidateSafetyState(volId);
    expect(
      Object.keys(store.getState().selectedByVolume[volId] ?? {}),
    ).toEqual([]);

    delayedHolder.resolve?.({
      volumeId: volId,
      inspectedAt: "2026-12-15T01:12:00.000Z",
      items: [makeSafetyItem(latePath)],
    });
    await pendingPromise;
    expect(store.getState().isFileLiveEligible(volId, latePath)).toBe(false);
  });

  it("revokes backend confirmations on cancel, late prepare after cancel, selection mutation, and read-only System & protected entry, and never labels unapproved items 'User file'", async () => {
    const volId = "vol:{c-revoke}";
    const revokedCalls: Array<{
      sessionId?: string | null;
      volumeId?: string | null;
    }> = [];
    const prepareHolder: {
      resolve: ((summary: ManualDeleteInspectionSummary) => void) | null;
    } = { resolve: null };

    const mockApi = {
      inspectFilesSafety: async (
        volumeId: string,
        paths: readonly string[],
      ): Promise<BatchSafetyInspectionResponse> => ({
        volumeId,
        inspectedAt: "2026-12-15T02:00:00.000Z",
        items: paths.map((p) => {
          if (p.toLowerCase().endsWith(".tmp")) {
            return makeSafetyItem(p, {
              safetyClass: "recognized_temporary_file",
              reasonCode: "documented_temp_rule",
              canManualDelete: true,
              canAutoCleanup: true,
              canQuarantine: true,
              badgeLabel: "Temporary file",
            });
          }
          return makeSafetyItem(p);
        }),
      }),
      inspectManualDeleteTargets: async (
        volumeId: string,
        paths: readonly string[],
      ): Promise<ManualDeleteInspectionSummary> => {
        if (paths.some((p) => p.includes("slow_prepare"))) {
          return new Promise<ManualDeleteInspectionSummary>((resolve) => {
            prepareHolder.resolve = resolve;
          });
        }
        const targets = paths.map((p, idx) =>
          toManualTarget(makeSafetyItem(p), idx),
        );
        return {
          sessionId: "sess-live-42",
          volumeId,
          driveDisplayName: "System (C:)",
          mountPoint: "C:\\",
          targets,
          eligibleTargets: targets,
          excludedTargets: [],
          removableCount: targets.length,
          blockedCount: 0,
          totalEstimatedBytes: targets.length * 10 * 1024 * 1024,
          hasInstalledGameFiles: false,
          affectedGames: [],
        };
      },
      revokeManualDeleteSessions: async (params?: {
        sessionId?: string | null;
        volumeId?: string | null;
      }) => {
        revokedCalls.push(params ?? {});
        return 1;
      },
      executeManualDelete: async () => {
        throw new Error("Must never execute revoked confirmation");
      },
    } as unknown as CleanupService;

    const store = createManualDeleteStore(mockApi);
    const fUser = {
      path: "C:\\Users\\Alice\\Videos\\approved.mp4",
      name: "approved.mp4",
      estimatedBytes: 10 * 1024 * 1024,
    };
    const fSlow = {
      path: "C:\\Users\\Alice\\Videos\\slow_prepare.mp4",
      name: "slow_prepare.mp4",
      estimatedBytes: 10 * 1024 * 1024,
    };
    const fTemp = {
      path: "C:\\Users\\Alice\\AppData\\Local\\Temp\\MSI8888.tmp",
      name: "MSI8888.tmp",
      estimatedBytes: 4 * 1024 * 1024,
    };

    await store
      .getState()
      .inspectVisibleFilesSafety(volId, "scan-rev-1", [
        fUser.path,
        fSlow.path,
        fTemp.path,
      ]);

    // `selectAllEligibleFiles` selects ONLY `ordinary_eligible_user_file` items — NEVER `recognized_temporary_file`!
    store.getState().selectAllEligibleFiles(volId, [fUser, fTemp]);
    expect(Object.keys(store.getState().selectedByVolume[volId] ?? {})).toEqual(
      [normalizeWinPathKey(fUser.path)],
    );

    // 1. Explicit `cancelConfirmation()` revokes the active sessionId in Rust
    await store.getState().openConfirmationForSelectedFiles(volId);
    expect(store.getState().activeInspection?.sessionId).toBe("sess-live-42");
    revokedCalls.length = 0;
    store.getState().cancelConfirmation();
    expect(store.getState().confirmModalOpen).toBe(false);
    expect(store.getState().activeInspection).toBeNull();
    expect(revokedCalls).toContainEqual({
      sessionId: "sess-live-42",
      volumeId: volId,
    });

    // 2. Cancellation DURING preparation: late prepare response is discarded AND its sessionId is immediately revoked!
    store.getState().selectSingleFile(volId, fSlow);
    const prepPromise = store
      .getState()
      .openConfirmationForSelectedFiles(volId);
    expect(store.getState().isOpeningConfirm).toBe(true);
    revokedCalls.length = 0;
    store.getState().cancelConfirmation();
    expect(store.getState().isOpeningConfirm).toBe(false);

    prepareHolder.resolve?.({
      sessionId: "sess-late-99",
      volumeId: volId,
      driveDisplayName: "System (C:)",
      mountPoint: "C:\\",
      targets: [toManualTarget(makeSafetyItem(fSlow.path), 0)],
      eligibleTargets: [toManualTarget(makeSafetyItem(fSlow.path), 0)],
      excludedTargets: [],
      removableCount: 1,
      blockedCount: 0,
      totalEstimatedBytes: 10 * 1024 * 1024,
      hasInstalledGameFiles: false,
      affectedGames: [],
    });
    await prepPromise;
    expect(store.getState().confirmModalOpen).toBe(false);
    expect(store.getState().activeInspection).toBeNull();
    expect(revokedCalls).toContainEqual({
      sessionId: "sess-late-99",
      volumeId: volId,
    });

    // 3. Entering `System & protected` (`setReadOnlyProtectedView(volId, true)`) clears selection,
    //    revokes backend authorization, and blocks all selection/menu/confirmation mutations!
    store.getState().selectSingleFile(volId, fUser);
    expect(
      Object.keys(store.getState().selectedByVolume[volId] ?? {}).length,
    ).toBe(1);
    revokedCalls.length = 0;
    store.getState().setReadOnlyProtectedView(volId, true);
    expect(Object.keys(store.getState().selectedByVolume[volId] ?? {})).toEqual(
      [],
    );
    expect(revokedCalls).toContainEqual({ sessionId: null, volumeId: volId });

    store.getState().toggleFileSelection(volId, fUser);
    store.getState().selectSingleFile(volId, fUser);
    store.getState().selectAllEligibleFiles(volId, [fUser]);
    await store.getState().openContextMenuForFile({
      x: 50,
      y: 50,
      volumeId: volId,
      clickedFile: fUser,
    });
    await store.getState().openConfirmationForSelectedFiles(volId);
    expect(Object.keys(store.getState().selectedByVolume[volId] ?? {})).toEqual(
      [],
    );
    expect(store.getState().contextMenu).toBeNull();
    expect(store.getState().confirmModalOpen).toBe(false);
    expect(store.getState().isFileLiveEligible(volId, fUser.path)).toBe(false);
  });

  it("defaults to Recycle Bin, re-inspects for deliberate Permanent Delete, and ignores stale scans during post-removal rescan", async () => {
    const volId = "vol:{d-direct}";
    const requestedModes: Array<string | undefined> = [];
    const revokedSessions: Array<string | null> = [];
    let sessionCounter = 0;

    const mockApi = {
      inspectFilesSafety: async (
        volumeId: string,
        paths: readonly string[],
      ): Promise<BatchSafetyInspectionResponse> => ({
        volumeId,
        inspectedAt: "2026-12-16T22:00:00.000Z",
        items: paths.map((p) =>
          makeSafetyItem(p, {
            entryKind: p.endsWith("FastViewer") ? "directory" : "file",
            reasonCode: p.endsWith("FastViewer")
              ? "standalone_portable_app"
              : "approved_user_location",
            badgeLabel: p.endsWith("FastViewer")
              ? "Standalone app folder"
              : "User file",
          }),
        ),
      }),
      inspectManualDeleteTargets: async (
        volumeId: string,
        paths: readonly string[],
        removalMode?: "recycle_bin" | "permanent_delete",
      ): Promise<ManualDeleteInspectionSummary> => {
        requestedModes.push(removalMode);
        sessionCounter += 1;
        const targets = paths.map((p, idx) =>
          toManualTarget(
            makeSafetyItem(p, {
              entryKind: p.endsWith("FastViewer") ? "directory" : "file",
            }),
            idx,
          ),
        );
        return {
          sessionId: `sess-${removalMode ?? "default"}-${sessionCounter}`,
          volumeId,
          driveDisplayName: "Data (D:)",
          mountPoint: "D:\\",
          removalMode: removalMode ?? "recycle_bin",
          targets,
          eligibleTargets: targets,
          excludedTargets: [],
          removableCount: targets.length,
          blockedCount: 0,
          totalEstimatedBytes: targets.reduce((s, t) => s + t.allocatedBytes, 0),
          hasInstalledGameFiles: false,
          affectedGames: [],
        };
      },
      revokeManualDeleteSessions: async (params?: {
        sessionId?: string | null;
      }) => {
        revokedSessions.push(params?.sessionId ?? null);
        return 1;
      },
      executeManualDelete: async () => ({
        deletionId: "del-rescan-1",
        volumeId: volId,
        driveDisplayName: "Data (D:)",
        mountPoint: "D:\\",
        removalMode: "permanent_delete" as const,
        isStableVolumeId: true,
        recycleBinUnavailablePaths: [],
        startedAt: "2026-12-16T22:01:00.000Z",
        finishedAt: "2026-12-16T22:01:01.000Z",
        status: "completed" as const,
        requestedFilesCount: 1,
        deletedFilesCount: 1,
        skippedFilesCount: 0,
        deletedLogicalBytes: 500 * 1024 * 1024,
        deletedAllocatedBytes: 500 * 1024 * 1024,
        volumeFreeBytesBefore: 20_000_000_000,
        volumeFreeBytesAfter: 20_524_288_000,
        volumeFreeDeltaBytes: 524_288_000,
        freeSpaceExplanation: "Permanently deleted 1 item.",
        itemOutcomes: [
          {
            candidateId: "mtarget-1",
            name: "FastViewer",
            path: "D:\\PortableTools\\FastViewer",
            entryKind: "directory" as const,
            deleted: true,
            logicalBytes: 500 * 1024 * 1024,
            allocatedBytes: 500 * 1024 * 1024,
            skipReason: null,
            message: "Deleted directory tree.",
          },
        ],
      }),
    } as unknown as CleanupService;

    const store = createManualDeleteStore(mockApi);
    const portableDir = {
      path: "D:\\PortableTools\\FastViewer",
      name: "FastViewer",
      entryKind: "directory" as const,
      estimatedBytes: 500 * 1024 * 1024,
    };

    await store
      .getState()
      .inspectVisibleFilesSafety(volId, "scan-old", [portableDir.path]);
    expect(store.getState().isFileLiveEligible(volId, portableDir.path)).toBe(
      true,
    );

    // 1. Right-click defaults to Recycle Bin; choosing Delete permanently revokes recycle session & opens permanent_delete session!
    await store.getState().openContextMenuForFile({
      x: 100,
      y: 100,
      volumeId: volId,
      clickedFile: portableDir,
    });
    expect(requestedModes).toEqual(["recycle_bin"]);
    expect(store.getState().contextMenu?.inspection?.removalMode).toBe(
      "recycle_bin",
    );

    store.getState().openConfirmationFromContextMenu("permanent_delete");
    await new Promise((r) => setTimeout(r, 0));
    expect(revokedSessions).toContain("sess-recycle_bin-1");
    expect(requestedModes).toEqual(["recycle_bin", "permanent_delete"]);
    expect(store.getState().activeInspection?.removalMode).toBe(
      "permanent_delete",
    );

    // 2. Execute deletion & start post-removal rescan with an existing older finished scan in scanStore
    const report = await store.getState().executeConfirmedDelete({
      activeScanId: "scan-old",
    });
    expect(report?.deletedFilesCount).toBe(1);

    const oldSummary = {
      scanId: "scan-old",
      volumeId: volId,
      outcome: "completed",
    } as ScanSummary;

    let releaseStart!: () => void;
    const startGate = new Promise<string>((resolve) => {
      releaseStart = () => resolve("scan-fresh-after-delete");
    });
    let readFreshCalls = 0;
    const readFresh = async () => {
      readFreshCalls += 1;
      return {
        volumeId: volId,
        isStableId: true,
        capacity: { freeBytes: 20_524_288_000 },
      } as VolumeInfo;
    };

    const rescanPromise = store.getState().beginPostRemovalRescan({
      report: report!,
      activeScan: null,
      isCleanupScanBusy: false,
      startScan: () => startGate,
      getScanSnapshot: () => ({
        activeScan: null,
        lastAttemptByVolume: { [volId]: oldSummary },
        errorByVolume: {},
      }),
      readFreshVolume: readFresh,
    });

    // Stale scan MUST be ignored while scanId is pending!
    await store.getState().handleObservedRemovalScanResult(oldSummary, readFresh);
    expect(readFreshCalls).toBe(0);
    expect(store.getState().removalRescan?.status).toBe("rescanning");

    releaseStart();
    await rescanPromise;
    expect(store.getState().removalRescan?.scanId).toBe(
      "scan-fresh-after-delete",
    );

    // Still ignore stale scan even after scanId is set!
    await store.getState().handleObservedRemovalScanResult(oldSummary, readFresh);
    expect(readFreshCalls).toBe(0);

    // Exact fresh scan finishes -> measures ONCE!
    const freshSummary = {
      ...oldSummary,
      scanId: "scan-fresh-after-delete",
    };
    await store
      .getState()
      .handleObservedRemovalScanResult(freshSummary, readFresh);
    expect(readFreshCalls).toBe(1);
    expect(store.getState().removalRescan?.status).toBe("completed");
    expect(store.getState().removalRescan?.freeBytesBefore).toBe(20_000_000_000);
    expect(store.getState().removalRescan?.freeBytesAfter).toBe(20_524_288_000);
    expect(store.getState().removalRescan?.freeSpaceDeltaBytes).toBe(524_288_000);

    // Duplicate delivery of fresh scan does NOT re-measure!
    await store
      .getState()
      .handleObservedRemovalScanResult(freshSummary, readFresh);
    expect(readFreshCalls).toBe(1);
  });
});
