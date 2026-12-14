import { describe, expect, it } from "vitest";
import type { CleanupService } from "../../services/ipc/cleanupApi";
import { createManualDeleteStore, normalizeWinPathKey } from "./manualDeleteStore";

describe("manualDeleteStore", () => {
  it("supports single and multi-file selection, hides delete when user is not allowed, keeps files untouched on cancel, and prunes deleted rows on confirm", async () => {
    const volId = "vol:{c-manual}";
    let executeCalledCount = 0;

    const mockApi = {
      inspectManualDeleteTargets: async (
        volumeId: string,
        paths: readonly string[],
      ) => {
        const targets = paths.map((p, idx) => {
          const isProtected = p.toLowerCase().includes("ntuser.dat");
          const isGame = p.toLowerCase().includes("steamapps\\common\\hades");
          return {
            targetId: `mtarget-${idx + 1}`,
            name: p.split("\\").pop() ?? p,
            path: p,
            logicalBytes: isProtected ? 0 : 10 * 1024 * 1024,
            allocatedBytes: isProtected ? 0 : 10 * 1024 * 1024,
            canRemove: !isProtected,
            isCurrentlyInUse: false,
            hasMultipleHardlinks: false,
            blockReason: isProtected ? ("system_critical" as const) : null,
            blockMessage: isProtected
              ? "Protected Windows user registry hive (NTUSER)."
              : null,
            installedGame: isGame ? "Hades" : null,
          };
        });
        const removable = targets.filter((t) => t.canRemove);
        return {
          sessionId: `sess-${paths.length}`,
          volumeId,
          driveDisplayName: "System (C:)",
          mountPoint: "C:\\",
          targets,
          removableCount: removable.length,
          blockedCount: targets.length - removable.length,
          totalEstimatedBytes: removable.reduce(
            (sum, t) => sum + t.allocatedBytes,
            0,
          ),
          hasInstalledGameFiles: removable.some((t) => t.installedGame !== null),
          affectedGames: removable.some((t) => t.installedGame !== null)
            ? ["Hades"]
            : [],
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
          startedAt: "2026-12-08T01:00:00.000Z",
          finishedAt: "2026-12-08T01:00:01.000Z",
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
              name: "Hades.pkg",
              path: "C:\\Program Files (x86)\\Steam\\steamapps\\common\\Hades\\Hades.pkg",
              deleted: false,
              logicalBytes: 0,
              allocatedBytes: 0,
              skipReason: "in_use_by_another_process" as const,
              message: "File is currently open in another process.",
            },
          ],
        };
      },
    } as unknown as CleanupService;

    const store = createManualDeleteStore(mockApi);

    // 1. Disallowed single-file right-click reports removableCount === 0
    await store.getState().openContextMenuForFile({
      x: 100,
      y: 120,
      volumeId: volId,
      clickedFile: {
        path: "C:\\Users\\Alice\\NTUSER.DAT",
        name: "NTUSER.DAT",
        estimatedBytes: 4096,
      },
    });
    expect(store.getState().contextMenu?.inspection?.removableCount).toBe(0);
    store.getState().openConfirmationFromContextMenu();
    expect(store.getState().confirmModalOpen).toBe(false);

    // 2. Multi-file selection + right-click preserves selection and detects installed game
    store.getState().clearVolumeSelection(volId);
    const f1 = {
      path: "C:\\Users\\Alice\\Videos\\clip.mp4",
      name: "clip.mp4",
      estimatedBytes: 10 * 1024 * 1024,
    };
    const f2 = {
      path: "C:\\Program Files (x86)\\Steam\\steamapps\\common\\Hades\\Hades.pkg",
      name: "Hades.pkg",
      estimatedBytes: 10 * 1024 * 1024,
    };
    store.getState().toggleFileSelection(volId, f1);
    store.getState().toggleFileSelection(volId, f2);

    await store.getState().openContextMenuForFile({
      x: 140,
      y: 180,
      volumeId: volId,
      clickedFile: f2,
    });
    expect(store.getState().contextMenu?.inspection?.removableCount).toBe(2);
    expect(store.getState().contextMenu?.inspection?.hasInstalledGameFiles).toBe(
      true,
    );
    expect(store.getState().contextMenu?.inspection?.affectedGames).toEqual([
      "Hades",
    ]);

    // 3. Cancel confirmation keeps files untouched (0 executeManualDelete calls)
    store.getState().openConfirmationFromContextMenu();
    expect(store.getState().confirmModalOpen).toBe(true);
    store.getState().cancelConfirmation();
    expect(store.getState().confirmModalOpen).toBe(false);
    expect(executeCalledCount).toBe(0);

    // 4. Confirm deletion executes once, prunes deleted file, keeps skipped file reported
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
    expect(callbackDeletedKeys).toEqual([normalizeWinPathKey(f1.path)]);
    expect(
      store.getState().deletedByVolumeScan[`${volId}::scan-1`]?.[
        normalizeWinPathKey(f1.path)
      ],
    ).toBe(true);
  });
});
