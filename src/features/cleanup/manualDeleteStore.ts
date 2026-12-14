import { create, type StoreApi, type UseBoundStore } from "zustand";
import {
  type CleanupService,
  tauriCleanupApi,
} from "../../services/ipc/cleanupApi";
import { normalizeIpcError } from "../../services/ipc/client";
import type {
  DeleteItemSkipReason,
  ManualDeleteInspectionSummary,
  PermanentDeleteReport,
} from "../../types/cleanup";
import type { GravityIpcError } from "../../types/ipc";

export interface ManualFileSelectionItem {
  readonly path: string;
  readonly name: string;
  readonly estimatedBytes: number;
}

export interface FileContextMenuState {
  readonly x: number;
  readonly y: number;
  readonly volumeId: string;
  readonly targetFiles: readonly ManualFileSelectionItem[];
  readonly isInspecting: boolean;
  readonly inspection: ManualDeleteInspectionSummary | null;
  readonly error: GravityIpcError | null;
}

export function normalizeWinPathKey(rawPath: string): string {
  const withoutExt = rawPath.startsWith("\\\\?\\UNC\\")
    ? `\\\\${rawPath.slice(8)}`
    : rawPath.startsWith("\\\\?\\")
      ? rawPath.slice(4)
      : rawPath;
  return withoutExt.replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
}

export function joinWinPath(parentDir: string, childRelative: string): string {
  const cleanChild = childRelative.replace(/\//g, "\\").replace(/^\\+/, "");
  if (!parentDir) {
    return cleanChild;
  }
  const cleanParent = parentDir.replace(/\//g, "\\").replace(/\\+$/, "");
  return `${cleanParent}\\${cleanChild}`;
}

export function formatDeleteSkipReasonBadge(
  reason: DeleteItemSkipReason | null,
): string {
  switch (reason) {
    case "permission_denied":
      return "Permission Denied";
    case "system_critical_protected":
      return "Protected System File";
    case "gravity_data_protected":
      return "GRAVITY Data Protected";
    case "directory_not_allowed":
      return "Directory Not Allowed";
    case "multiple_hard_links":
      return "Multiple Hard Links";
    case "changed_since_preview":
      return "Changed Before Delete";
    case "reparse_point_detected":
      return "Junction / Symlink";
    case "in_use_by_another_process":
      return "Locked / In Use";
    case "vanished_before_delete":
      return "Already Removed";
    case "protected_or_invalid_path":
      return "Protected / Restricted";
    case "unverified_identity":
      return "Unverified File Identity";
    case "cancelled":
      return "Cancelled";
    case "io_error":
    case null:
      return "Could Not Remove";
  }
}

export interface ManualDeleteStoreState {
  selectedByVolume: Record<
    string,
    Record<string, ManualFileSelectionItem> | undefined
  >;
  anchorPathKeyByVolume: Record<string, string | null | undefined>;
  deletedByVolumeScan: Record<string, Record<string, boolean> | undefined>;
  contextMenu: FileContextMenuState | null;
  confirmModalOpen: boolean;
  isOpeningConfirm: boolean;
  activeInspection: ManualDeleteInspectionSummary | null;
  isDeleting: boolean;
  lastReport: PermanentDeleteReport | null;
  error: GravityIpcError | null;
  inspectSeq: number;

  toggleFileSelection: (
    volumeId: string,
    file: ManualFileSelectionItem,
  ) => void;
  selectSingleFile: (volumeId: string, file: ManualFileSelectionItem) => void;
  selectFileRange: (
    volumeId: string,
    visibleFiles: readonly ManualFileSelectionItem[],
    targetFile: ManualFileSelectionItem,
  ) => void;
  clearVolumeSelection: (volumeId: string) => void;
  openContextMenuForFile: (params: {
    x: number;
    y: number;
    volumeId: string;
    clickedFile: ManualFileSelectionItem;
    explicitGroupFiles?: readonly ManualFileSelectionItem[] | undefined;
  }) => Promise<void>;
  closeContextMenu: () => void;
  openConfirmationFromContextMenu: () => void;
  openConfirmationForSelectedFiles: (volumeId: string) => Promise<void>;
  cancelConfirmation: () => void;
  executeConfirmedDelete: (options?: {
    activeScanId?: string | null | undefined;
    onAfterDelete?:
      | ((
          report: PermanentDeleteReport,
          deletedPathKeys: readonly string[],
        ) => Promise<void>)
      | undefined;
  }) => Promise<PermanentDeleteReport | null>;
  dismissReport: () => void;
  dismissError: () => void;
}

export function buildVolumeScanKey(volumeId: string, scanId: string): string {
  return `${volumeId}::${scanId}`;
}

export function createManualDeleteStore(
  api: CleanupService = tauriCleanupApi,
): UseBoundStore<StoreApi<ManualDeleteStoreState>> {
  return create<ManualDeleteStoreState>((set, get) => ({
    selectedByVolume: {},
    anchorPathKeyByVolume: {},
    deletedByVolumeScan: {},
    contextMenu: null,
    confirmModalOpen: false,
    isOpeningConfirm: false,
    activeInspection: null,
    isDeleting: false,
    lastReport: null,
    error: null,
    inspectSeq: 0,

    toggleFileSelection: (volumeId, file) => {
      const key = normalizeWinPathKey(file.path);
      if (!key) {
        return;
      }
      set((state) => {
        const curMap = { ...(state.selectedByVolume[volumeId] ?? {}) };
        if (curMap[key]) {
          delete curMap[key];
        } else {
          curMap[key] = file;
        }
        return {
          selectedByVolume: {
            ...state.selectedByVolume,
            [volumeId]: curMap,
          },
          anchorPathKeyByVolume: {
            ...state.anchorPathKeyByVolume,
            [volumeId]: key,
          },
        };
      });
    },

    selectSingleFile: (volumeId, file) => {
      const key = normalizeWinPathKey(file.path);
      if (!key) {
        return;
      }
      set((state) => ({
        selectedByVolume: {
          ...state.selectedByVolume,
          [volumeId]: { [key]: file },
        },
        anchorPathKeyByVolume: {
          ...state.anchorPathKeyByVolume,
          [volumeId]: key,
        },
      }));
    },

    selectFileRange: (volumeId, visibleFiles, targetFile) => {
      const targetKey = normalizeWinPathKey(targetFile.path);
      if (!targetKey) {
        return;
      }
      const anchorKey = get().anchorPathKeyByVolume[volumeId] ?? null;
      const anchorIdx =
        anchorKey !== null
          ? visibleFiles.findIndex(
              (f) => normalizeWinPathKey(f.path) === anchorKey,
            )
          : -1;
      const targetIdx = visibleFiles.findIndex(
        (f) => normalizeWinPathKey(f.path) === targetKey,
      );

      if (anchorIdx < 0 || targetIdx < 0) {
        get().toggleFileSelection(volumeId, targetFile);
        return;
      }

      const start = Math.min(anchorIdx, targetIdx);
      const end = Math.max(anchorIdx, targetIdx);
      set((state) => {
        const nextMap = { ...(state.selectedByVolume[volumeId] ?? {}) };
        for (let i = start; i <= end; i += 1) {
          const item = visibleFiles[i];
          if (item) {
            const k = normalizeWinPathKey(item.path);
            if (k) {
              nextMap[k] = item;
            }
          }
        }
        return {
          selectedByVolume: {
            ...state.selectedByVolume,
            [volumeId]: nextMap,
          },
        };
      });
    },

    clearVolumeSelection: (volumeId) => {
      set((state) => ({
        selectedByVolume: {
          ...state.selectedByVolume,
          [volumeId]: {},
        },
        anchorPathKeyByVolume: {
          ...state.anchorPathKeyByVolume,
          [volumeId]: null,
        },
      }));
    },

    openContextMenuForFile: async ({
      x,
      y,
      volumeId,
      clickedFile,
      explicitGroupFiles,
    }) => {
      const clickedKey = normalizeWinPathKey(clickedFile.path);
      if (!clickedKey) {
        return;
      }

      let targetFiles: ManualFileSelectionItem[];
      if (explicitGroupFiles && explicitGroupFiles.length > 0) {
        const inGroup = explicitGroupFiles.some(
          (f) => normalizeWinPathKey(f.path) === clickedKey,
        );
        targetFiles = inGroup ? [...explicitGroupFiles] : [clickedFile];
      } else {
        const existingMap = get().selectedByVolume[volumeId] ?? {};
        if (existingMap[clickedKey]) {
          targetFiles = Object.values(existingMap);
        } else {
          targetFiles = [clickedFile];
          set((state) => ({
            selectedByVolume: {
              ...state.selectedByVolume,
              [volumeId]: { [clickedKey]: clickedFile },
            },
            anchorPathKeyByVolume: {
              ...state.anchorPathKeyByVolume,
              [volumeId]: clickedKey,
            },
          }));
        }
      }

      const seq = get().inspectSeq + 1;
      set({
        inspectSeq: seq,
        contextMenu: {
          x,
          y,
          volumeId,
          targetFiles,
          isInspecting: true,
          inspection: null,
          error: null,
        },
      });

      try {
        const inspection = await api.inspectManualDeleteTargets(
          volumeId,
          targetFiles.map((f) => f.path),
        );
        if (get().inspectSeq !== seq) {
          return;
        }
        set((state) => {
          if (!state.contextMenu) {
            return state;
          }
          return {
            contextMenu: {
              ...state.contextMenu,
              isInspecting: false,
              inspection,
              error: null,
            },
          };
        });
      } catch (err: unknown) {
        if (get().inspectSeq !== seq) {
          return;
        }
        set((state) => {
          if (!state.contextMenu) {
            return state;
          }
          return {
            contextMenu: {
              ...state.contextMenu,
              isInspecting: false,
              inspection: null,
              error: normalizeIpcError(err, "VALIDATION_ERROR"),
            },
          };
        });
      }
    },

    closeContextMenu: () => {
      set((state) => ({
        inspectSeq: state.inspectSeq + 1,
        contextMenu: null,
      }));
    },

    openConfirmationFromContextMenu: () => {
      const menu = get().contextMenu;
      if (!menu || !menu.inspection || menu.inspection.removableCount === 0) {
        return;
      }
      set({
        contextMenu: null,
        confirmModalOpen: true,
        activeInspection: menu.inspection,
        error: null,
      });
    },

    openConfirmationForSelectedFiles: async (volumeId) => {
      const selectedMap = get().selectedByVolume[volumeId] ?? {};
      const selectedList = Object.values(selectedMap);
      if (selectedList.length === 0 || get().isOpeningConfirm || get().isDeleting) {
        return;
      }

      const seq = get().inspectSeq + 1;
      set({
        inspectSeq: seq,
        contextMenu: null,
        isOpeningConfirm: true,
        error: null,
      });

      try {
        const inspection = await api.inspectManualDeleteTargets(
          volumeId,
          selectedList.map((f) => f.path),
        );
        if (get().inspectSeq !== seq) {
          return;
        }
        if (inspection.removableCount === 0) {
          const reasonMsg =
            inspection.targets[0]?.blockMessage ??
            "None of the selected files can be removed by the current Windows user.";
          set({
            isOpeningConfirm: false,
            error: {
              name: "GravityIpcError",
              code: "PERMISSION_OR_POLICY_BLOCKED",
              message: reasonMsg,
              recoverable: true,
              details: null,
            } as unknown as GravityIpcError,
          });
          return;
        }
        set({
          isOpeningConfirm: false,
          confirmModalOpen: true,
          activeInspection: inspection,
          error: null,
        });
      } catch (err: unknown) {
        if (get().inspectSeq !== seq) {
          return;
        }
        set({
          isOpeningConfirm: false,
          error: normalizeIpcError(err, "VALIDATION_ERROR"),
        });
      }
    },

    cancelConfirmation: () => {
      if (get().isDeleting) {
        return;
      }
      set({
        confirmModalOpen: false,
        activeInspection: null,
      });
    },

    executeConfirmedDelete: async (options) => {
      const inspection = get().activeInspection;
      if (!inspection || get().isDeleting) {
        return null;
      }

      set({ isDeleting: true, error: null });
      try {
        const report = await api.executeManualDelete(inspection.sessionId);
        const deletedKeys = report.itemOutcomes
          .filter((o) => o.deleted)
          .map((o) => normalizeWinPathKey(o.path))
          .filter(Boolean);
        const deletedKeySet = new Set(deletedKeys);

        set((state) => {
          const nextSelectedMap = {
            ...(state.selectedByVolume[inspection.volumeId] ?? {}),
          };
          for (const k of deletedKeySet) {
            delete nextSelectedMap[k];
          }

          let nextDeletedByScan = state.deletedByVolumeScan;
          if (options?.activeScanId && deletedKeys.length > 0) {
            const scanBucketKey = buildVolumeScanKey(
              inspection.volumeId,
              options.activeScanId,
            );
            const curScanDeleted = {
              ...(state.deletedByVolumeScan[scanBucketKey] ?? {}),
            };
            for (const k of deletedKeys) {
              curScanDeleted[k] = true;
            }
            nextDeletedByScan = {
              ...state.deletedByVolumeScan,
              [scanBucketKey]: curScanDeleted,
            };
          }

          return {
            isDeleting: false,
            confirmModalOpen: false,
            activeInspection: null,
            lastReport: report,
            selectedByVolume: {
              ...state.selectedByVolume,
              [inspection.volumeId]: nextSelectedMap,
            },
            deletedByVolumeScan: nextDeletedByScan,
          };
        });

        if (options?.onAfterDelete) {
          await options.onAfterDelete(report, deletedKeys);
        }

        return report;
      } catch (err: unknown) {
        set({
          isDeleting: false,
          confirmModalOpen: false,
          activeInspection: null,
          error: normalizeIpcError(err, "INTERNAL_ERROR"),
        });
        return null;
      }
    },

    dismissReport: () => set({ lastReport: null }),
    dismissError: () => set({ error: null }),
  }));
}

export const useManualDeleteStore = createManualDeleteStore();
