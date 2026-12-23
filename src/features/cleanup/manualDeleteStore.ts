import { create, type StoreApi, type UseBoundStore } from "zustand";
import {
  type CleanupService,
  tauriCleanupApi,
} from "../../services/ipc/cleanupApi";
import { normalizeIpcError } from "../../services/ipc/client";
import {
  joinPlatformPath,
  normalizePlatformPathKey,
  resolvePlatformProfile,
} from "../../services/platform/platform";
import { useDriveStore } from "../drives/driveStore";
import { useSettingsStore } from "../settings/settingsStore";
import type {
  CleanupEntryKind,
  DeleteItemSkipReason,
  FileSafetyInspectionItem,
  ManualDeleteInspectionSummary,
  ManualDeleteTargetInspection,
  ManualRemovalMode,
  PermanentDeleteReport,
} from "../../types/cleanup";
import type { VolumeInfo } from "../../types/drive";
import type { FileCategory, ScannedSafetyHint } from "../../types/explorer";
import type { GravityIpcError } from "../../types/ipc";
import type { ScanProgressEvent, ScanSummary } from "../../types/scan";

export const MAX_VISIBLE_SAFETY_BATCH = 200;

export interface ManualFileSelectionItem {
  readonly path: string;
  readonly name: string;
  readonly estimatedBytes: number;
  readonly entryKind?: CleanupEntryKind | undefined;
  readonly category?: FileCategory | null | undefined;
  readonly safetyHint?: ScannedSafetyHint | null | undefined;
}

export interface FocusedFileInspectionTarget {
  readonly path: string;
  readonly name: string;
  readonly entryKind?: CleanupEntryKind | undefined;
  readonly allocatedBytes: number;
  readonly logicalBytes: number;
  readonly category: FileCategory | null;
  readonly safetyHint: ScannedSafetyHint | null;
}

export interface ManualRemovalRescanState {
  readonly deletionId: string;
  readonly volumeId: string;
  readonly scanId: string | null;
  readonly attemptSeq: number;
  readonly status: "rescanning" | "completed" | "failed" | "skipped";
  readonly rescanWasPartial: boolean;
  readonly freeBytesBefore: number | null;
  readonly freeBytesAfter: number | null;
  readonly freeSpaceDeltaBytes: number | null;
  readonly note: string | null;
}

export interface RemovalScanLookupSnapshot {
  readonly activeScan: ScanProgressEvent | null;
  readonly lastAttemptByVolume: Record<string, ScanSummary | null>;
  readonly finishedSummariesById?: Record<string, ScanSummary | undefined>;
  readonly errorByVolume: Record<string, GravityIpcError | null>;
}

export interface BeginPostRemovalRescanParams {
  readonly report: PermanentDeleteReport;
  readonly activeScan: ScanProgressEvent | null;
  readonly isCleanupScanBusy: boolean;
  readonly startScan: (volumeId: string) => Promise<string | null | void>;
  readonly getScanSnapshot: () => RemovalScanLookupSnapshot;
  readonly readFreshVolume: (volumeId: string) => Promise<VolumeInfo | null>;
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
  const activeVolume = useDriveStore.getState().selectedVolume;
  const caseSensitive =
    activeVolume?.isCaseSensitive ??
    resolvePlatformProfile(useSettingsStore.getState().appInfo)
      .defaultCaseSensitivePaths;
  return normalizePlatformPathKey(rawPath, caseSensitive);
}

export function joinWinPath(parentDir: string, childRelative: string): string {
  return joinPlatformPath(parentDir, childRelative);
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
    case "recycle_bin_unavailable":
      return "Recycle Bin Unavailable";
    case "cancelled":
      return "Cancelled";
    case "io_error":
    case null:
      return "Could Not Remove";
  }
}

function buildExcludedItemsNotice(
  excluded: readonly ManualDeleteTargetInspection[],
): string | null {
  if (excluded.length === 0) {
    return null;
  }
  const preview = excluded
    .slice(0, 3)
    .map(
      (item) =>
        `${item.name} (${item.badgeLabel ?? item.blockMessage ?? "Protected"})`,
    )
    .join("; ");
  const extra =
    excluded.length > 3 ? ` (+${excluded.length - 3} more)` : "";
  return excluded.length === 1
    ? `Removed 1 non-eligible item from selection: ${preview}. Confirm the remaining eligible file(s) below.`
    : `Removed ${excluded.length} non-eligible items from selection: ${preview}${extra}. Confirm the remaining eligible file(s) below.`;
}

/**
 * Formats the non-protected status badge for a scanned file row, guaranteeing that a positive
 * `"User file"` label is shown ONLY after live backend approval (`ordinary_eligible_user_file`
 * with `canManualDelete === true`), while unverified items display `"Checking…"` or `"Check required"`.
 */
export function formatNonProtectedFileBadge(
  hint: ScannedSafetyHint | null | undefined,
  liveItem: FileSafetyInspectionItem | undefined,
  isChecking: boolean,
): string {
  if (isChecking) {
    return "Checking…";
  }
  if (liveItem) {
    if (
      liveItem.safetyClass === "ordinary_eligible_user_file" &&
      liveItem.canManualDelete
    ) {
      return liveItem.badgeLabel || "User file";
    }
    if (liveItem.safetyClass === "ordinary_eligible_user_file") {
      return liveItem.badgeLabel || "User file • Read-only";
    }
    if (liveItem.safetyClass === "recognized_temporary_file") {
      return "Temporary file • Review in Cleanup";
    }
    return liveItem.badgeLabel || "Check required";
  }
  const rawHintBadge = hint?.badgeLabel?.trim() ?? "";
  if (rawHintBadge === "User file • Read-only") {
    return rawHintBadge;
  }
  if (
    rawHintBadge &&
    !rawHintBadge.toLowerCase().startsWith("user file")
  ) {
    return rawHintBadge;
  }
  return "Check required";
}

export interface ManualDeleteStoreState {
  selectedByVolume: Record<
    string,
    Record<string, ManualFileSelectionItem> | undefined
  >;
  anchorPathKeyByVolume: Record<string, string | null | undefined>;
  deletedByVolumeScan: Record<string, Record<string, boolean> | undefined>;
  safetyByVolume: Record<
    string,
    Record<string, FileSafetyInspectionItem> | undefined
  >;
  safetyScanIdByVolume: Record<string, string | null | undefined>;
  checkingPathsByVolume: Record<
    string,
    Record<string, boolean> | undefined
  >;
  focusedFileByVolume: Record<
    string,
    FocusedFileInspectionTarget | null | undefined
  >;
  readOnlyProtectedByVolume: Record<string, boolean | undefined>;
  mixedSelectionNotice: string | null;
  contextMenu: FileContextMenuState | null;
  confirmModalOpen: boolean;
  isOpeningConfirm: boolean;
  activeInspection: ManualDeleteInspectionSummary | null;
  isDeleting: boolean;
  lastReport: PermanentDeleteReport | null;
  removalRescan: ManualRemovalRescanState | null;
  removalRescanSeq: number;
  error: GravityIpcError | null;
  inspectSeq: number;
  safetySeq: number;

  inspectVisibleFilesSafety: (
    volumeId: string,
    scanId: string,
    rawPaths: readonly string[],
    options?: { forceRevalidate?: boolean },
  ) => Promise<void>;
  invalidateSafetyState: (volumeId?: string | null) => void;
  setReadOnlyProtectedView: (volumeId: string, active: boolean) => void;
  revokeBackendAuthorizations: (params?: {
    sessionId?: string | null;
    volumeId?: string | null;
  }) => void;
  focusFileForInspection: (
    volumeId: string,
    target: FocusedFileInspectionTarget | null,
  ) => void;
  isFileLiveEligible: (volumeId: string, rawPath: string) => boolean;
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
  selectAllEligibleFiles: (
    volumeId: string,
    visibleFiles: readonly ManualFileSelectionItem[],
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
  openConfirmationFromContextMenu: (mode?: ManualRemovalMode) => void;
  openConfirmationForSelectedFiles: (
    volumeId: string,
    mode?: ManualRemovalMode,
  ) => Promise<void>;
  openConfirmationForPaths: (
    volumeId: string,
    paths: readonly string[],
    mode?: ManualRemovalMode,
  ) => Promise<void>;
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
  beginPostRemovalRescan: (
    params: BeginPostRemovalRescanParams,
  ) => Promise<void>;
  handleObservedRemovalScanResult: (
    summary: ScanSummary,
    readFreshVolume: (volumeId: string) => Promise<VolumeInfo | null>,
  ) => Promise<void>;
  dismissMixedSelectionNotice: () => void;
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
    safetyByVolume: {},
    safetyScanIdByVolume: {},
    checkingPathsByVolume: {},
    focusedFileByVolume: {},
    readOnlyProtectedByVolume: {},
    mixedSelectionNotice: null,
    contextMenu: null,
    confirmModalOpen: false,
    isOpeningConfirm: false,
    activeInspection: null,
    isDeleting: false,
    lastReport: null,
    removalRescan: null,
    removalRescanSeq: 0,
    error: null,
    inspectSeq: 0,
    safetySeq: 0,

    isFileLiveEligible: (volumeId, rawPath) => {
      if (get().readOnlyProtectedByVolume[volumeId]) {
        return false;
      }
      const key = normalizeWinPathKey(rawPath);
      if (!key) {
        return false;
      }
      return Boolean(get().safetyByVolume[volumeId]?.[key]?.canManualDelete);
    },

    revokeBackendAuthorizations: (params) => {
      if (api.revokeManualDeleteSessions) {
        void api
          .revokeManualDeleteSessions({
            sessionId: params?.sessionId ?? null,
            volumeId: params?.volumeId ?? null,
          })
          .catch(() => undefined);
      }
    },

    setReadOnlyProtectedView: (volumeId, active) => {
      if (!volumeId) {
        return;
      }
      const wasActive = Boolean(get().readOnlyProtectedByVolume[volumeId]);
      if (active) {
        const hadPendingOrSelection =
          Object.keys(get().selectedByVolume[volumeId] ?? {}).length > 0 ||
          get().activeInspection?.volumeId === volumeId ||
          get().isOpeningConfirm ||
          get().contextMenu?.volumeId === volumeId;
        set((state) => {
          const closeModal =
            state.activeInspection?.volumeId === volumeId ||
            state.confirmModalOpen ||
            state.isOpeningConfirm;
          const closeMenu = state.contextMenu?.volumeId === volumeId;
          return {
            safetySeq: state.safetySeq + 1,
            inspectSeq: state.inspectSeq + 1,
            readOnlyProtectedByVolume: {
              ...state.readOnlyProtectedByVolume,
              [volumeId]: true,
            },
            checkingPathsByVolume: {
              ...state.checkingPathsByVolume,
              [volumeId]: {},
            },
            selectedByVolume: {
              ...state.selectedByVolume,
              [volumeId]: {},
            },
            anchorPathKeyByVolume: {
              ...state.anchorPathKeyByVolume,
              [volumeId]: null,
            },
            contextMenu: closeMenu ? null : state.contextMenu,
            confirmModalOpen: closeModal ? false : state.confirmModalOpen,
            isOpeningConfirm: closeModal ? false : state.isOpeningConfirm,
            activeInspection: closeModal ? null : state.activeInspection,
            mixedSelectionNotice: null,
          };
        });
        if (!wasActive || hadPendingOrSelection) {
          get().revokeBackendAuthorizations({ volumeId });
        }
      } else if (wasActive) {
        set((state) => ({
          readOnlyProtectedByVolume: {
            ...state.readOnlyProtectedByVolume,
            [volumeId]: false,
          },
        }));
      }
    },

    focusFileForInspection: (volumeId, target) => {
      set((state) => ({
        focusedFileByVolume: {
          ...state.focusedFileByVolume,
          [volumeId]: target,
        },
      }));
    },

    invalidateSafetyState: (volumeId) => {
      get().revokeBackendAuthorizations({ volumeId: volumeId ?? null });
      set((state) => {
        const nextSafetySeq = state.safetySeq + 1;
        const nextInspectSeq = state.inspectSeq + 1;

        if (!volumeId) {
          return {
            safetySeq: nextSafetySeq,
            inspectSeq: nextInspectSeq,
            safetyByVolume: {},
            safetyScanIdByVolume: {},
            checkingPathsByVolume: {},
            selectedByVolume: {},
            anchorPathKeyByVolume: {},
            contextMenu: null,
            confirmModalOpen: false,
            isOpeningConfirm: false,
            activeInspection: null,
            mixedSelectionNotice: null,
          };
        }

        const nextSafety = { ...state.safetyByVolume };
        delete nextSafety[volumeId];
        const nextScanIds = { ...state.safetyScanIdByVolume };
        delete nextScanIds[volumeId];
        const nextChecking = { ...state.checkingPathsByVolume };
        delete nextChecking[volumeId];
        const nextSelected = { ...state.selectedByVolume, [volumeId]: {} };
        const nextAnchors = {
          ...state.anchorPathKeyByVolume,
          [volumeId]: null,
        };

        const closeModal =
          state.activeInspection?.volumeId === volumeId ||
          state.confirmModalOpen;
        const closeMenu = state.contextMenu?.volumeId === volumeId;

        return {
          safetySeq: nextSafetySeq,
          inspectSeq: nextInspectSeq,
          safetyByVolume: nextSafety,
          safetyScanIdByVolume: nextScanIds,
          checkingPathsByVolume: nextChecking,
          selectedByVolume: nextSelected,
          anchorPathKeyByVolume: nextAnchors,
          contextMenu: closeMenu ? null : state.contextMenu,
          confirmModalOpen: closeModal ? false : state.confirmModalOpen,
          isOpeningConfirm: closeModal ? false : state.isOpeningConfirm,
          activeInspection: closeModal ? null : state.activeInspection,
          mixedSelectionNotice: null,
        };
      });
    },

    inspectVisibleFilesSafety: async (
      volumeId,
      scanId,
      rawPaths,
      options,
    ) => {
      if (
        !volumeId ||
        !scanId ||
        rawPaths.length === 0 ||
        get().readOnlyProtectedByVolume[volumeId]
      ) {
        return;
      }

      const force = Boolean(options?.forceRevalidate);
      const prevScanId = get().safetyScanIdByVolume[volumeId] ?? null;
      const scanChanged = prevScanId !== null && prevScanId !== scanId;

      if (scanChanged) {
        get().revokeBackendAuthorizations({ volumeId });
        set((state) => ({
          safetySeq: state.safetySeq + 1,
          inspectSeq: state.inspectSeq + 1,
          safetyByVolume: {
            ...state.safetyByVolume,
            [volumeId]: {},
          },
          safetyScanIdByVolume: {
            ...state.safetyScanIdByVolume,
            [volumeId]: scanId,
          },
          checkingPathsByVolume: {
            ...state.checkingPathsByVolume,
            [volumeId]: {},
          },
          selectedByVolume: {
            ...state.selectedByVolume,
            [volumeId]: {},
          },
          anchorPathKeyByVolume: {
            ...state.anchorPathKeyByVolume,
            [volumeId]: null,
          },
          contextMenu:
            state.contextMenu?.volumeId === volumeId ? null : state.contextMenu,
          confirmModalOpen:
            state.activeInspection?.volumeId === volumeId
              ? false
              : state.confirmModalOpen,
          activeInspection:
            state.activeInspection?.volumeId === volumeId
              ? null
              : state.activeInspection,
        }));
      } else if (prevScanId === null) {
        set((state) => ({
          safetyScanIdByVolume: {
            ...state.safetyScanIdByVolume,
            [volumeId]: scanId,
          },
        }));
      }

      const curSafety = get().safetyByVolume[volumeId] ?? {};
      const curChecking = get().checkingPathsByVolume[volumeId] ?? {};
      const toCheckPaths: string[] = [];
      const toCheckKeys: string[] = [];
      const seenBatch = new Set<string>();

      for (const raw of rawPaths) {
        if (toCheckPaths.length >= MAX_VISIBLE_SAFETY_BATCH) {
          break;
        }
        const trimmed = raw.trim();
        if (!trimmed) {
          continue;
        }
        const key = normalizeWinPathKey(trimmed);
        if (!key || seenBatch.has(key)) {
          continue;
        }
        if (!force && (curSafety[key] || curChecking[key])) {
          continue;
        }
        seenBatch.add(key);
        toCheckPaths.push(trimmed);
        toCheckKeys.push(key);
      }

      if (toCheckPaths.length === 0) {
        return;
      }

      // Fail closed if the backend inspection service is unavailable
      if (!api.inspectFilesSafety) {
        set((state) => {
          const nextMap = { ...(state.safetyByVolume[volumeId] ?? {}) };
          for (let i = 0; i < toCheckPaths.length; i += 1) {
            const p = toCheckPaths[i]!;
            const k = toCheckKeys[i]!;
            nextMap[k] = {
              requestedPath: p,
              normalizedPathKey: k,
              canonicalPath: null,
              safetyClass: "unknown_or_unverified",
              reasonCode: "unverified_identity_or_role",
              canManualDelete: false,
              canAutoCleanup: false,
              canQuarantine: false,
              badgeLabel: "Check required",
              detailHeadline: "This file can't be deleted in GRAVITY.",
              detailReason:
                "Live safety verification is unavailable for this item.",
              uninstallGuidance: null,
              installedGame: null,
              launcherLabel: null,
              allocatedBytes: 0,
              logicalBytes: 0,
              hardlinkCount: 1,
              isInUse: false,
              isReadonly: false,
            };
          }
          return {
            safetyByVolume: {
              ...state.safetyByVolume,
              [volumeId]: nextMap,
            },
          };
        });
        return;
      }

      const expectedSafetySeq = get().safetySeq;
      set((state) => {
        const nextChecking = { ...(state.checkingPathsByVolume[volumeId] ?? {}) };
        for (const k of toCheckKeys) {
          nextChecking[k] = true;
        }
        return {
          checkingPathsByVolume: {
            ...state.checkingPathsByVolume,
            [volumeId]: nextChecking,
          },
        };
      });

      try {
        const response = await api.inspectFilesSafety(volumeId, toCheckPaths);
        // Drop stale / late IPC responses if safety state was invalidated or scan changed
        if (
          get().safetySeq !== expectedSafetySeq ||
          get().safetyScanIdByVolume[volumeId] !== scanId ||
          get().readOnlyProtectedByVolume[volumeId] ||
          response.volumeId !== volumeId
        ) {
          return;
        }

        set((state) => {
          const nextChecking = {
            ...(state.checkingPathsByVolume[volumeId] ?? {}),
          };
          for (const k of toCheckKeys) {
            delete nextChecking[k];
          }

          const nextSafety = { ...(state.safetyByVolume[volumeId] ?? {}) };
          for (const item of response.items) {
            const reqKey = normalizeWinPathKey(item.requestedPath);
            if (reqKey) {
              nextSafety[reqKey] = item;
            }
            if (item.normalizedPathKey) {
              nextSafety[item.normalizedPathKey] = item;
            }
            if (item.canonicalPath) {
              const canonKey = normalizeWinPathKey(item.canonicalPath);
              if (canonKey) {
                nextSafety[canonKey] = item;
              }
            }
          }
          // Any requested path missing from response fails closed!
          for (let i = 0; i < toCheckKeys.length; i += 1) {
            const k = toCheckKeys[i]!;
            const p = toCheckPaths[i]!;
            if (!nextSafety[k]) {
              nextSafety[k] = {
                requestedPath: p,
                normalizedPathKey: k,
                canonicalPath: null,
                safetyClass: "unknown_or_unverified",
                reasonCode: "unverified_identity_or_role",
                canManualDelete: false,
                canAutoCleanup: false,
                canQuarantine: false,
                badgeLabel: "Check required",
                detailHeadline: "This file can't be deleted in GRAVITY.",
                detailReason:
                  "Eligibility could not be confirmed by the backend.",
                uninstallGuidance: null,
                installedGame: null,
                launcherLabel: null,
                allocatedBytes: 0,
                logicalBytes: 0,
                hardlinkCount: 1,
                isInUse: false,
                isReadonly: false,
              };
            }
          }

          // Prune any selected file whose live revalidation is no longer eligible!
          const curSelected = state.selectedByVolume[volumeId] ?? {};
          const nextSelected: Record<string, ManualFileSelectionItem> = {};
          for (const [selKey, selVal] of Object.entries(curSelected)) {
            if (nextSafety[selKey]?.canManualDelete === true) {
              nextSelected[selKey] = selVal;
            }
          }

          return {
            checkingPathsByVolume: {
              ...state.checkingPathsByVolume,
              [volumeId]: nextChecking,
            },
            safetyByVolume: {
              ...state.safetyByVolume,
              [volumeId]: nextSafety,
            },
            selectedByVolume: {
              ...state.selectedByVolume,
              [volumeId]: nextSelected,
            },
          };
        });
      } catch {
        if (
          get().safetySeq !== expectedSafetySeq ||
          get().safetyScanIdByVolume[volumeId] !== scanId
        ) {
          return;
        }
        // Fail closed on IPC / volume query failure: mark checked keys unavailable and prune from selection
        set((state) => {
          const nextChecking = {
            ...(state.checkingPathsByVolume[volumeId] ?? {}),
          };
          const nextSafety = { ...(state.safetyByVolume[volumeId] ?? {}) };
          const nextSelected = { ...(state.selectedByVolume[volumeId] ?? {}) };

          for (let i = 0; i < toCheckKeys.length; i += 1) {
            const k = toCheckKeys[i]!;
            const p = toCheckPaths[i]!;
            delete nextChecking[k];
            delete nextSelected[k];
            nextSafety[k] = {
              requestedPath: p,
              normalizedPathKey: k,
              canonicalPath: null,
              safetyClass: "unknown_or_unverified",
              reasonCode: "volume_unavailable_or_stale",
              canManualDelete: false,
              canAutoCleanup: false,
              canQuarantine: false,
              badgeLabel: "Check required • Unavailable",
              detailHeadline: "This file can't be deleted in GRAVITY.",
              detailReason:
                "Drive or file metadata could not be verified. Rescan or check drive connection.",
              uninstallGuidance: null,
              installedGame: null,
              launcherLabel: null,
              allocatedBytes: 0,
              logicalBytes: 0,
              hardlinkCount: 1,
              isInUse: false,
              isReadonly: false,
            };
          }

          return {
            checkingPathsByVolume: {
              ...state.checkingPathsByVolume,
              [volumeId]: nextChecking,
            },
            safetyByVolume: {
              ...state.safetyByVolume,
              [volumeId]: nextSafety,
            },
            selectedByVolume: {
              ...state.selectedByVolume,
              [volumeId]: nextSelected,
            },
          };
        });
      }
    },

    toggleFileSelection: (volumeId, file) => {
      if (get().readOnlyProtectedByVolume[volumeId]) {
        return;
      }
      const key = normalizeWinPathKey(file.path);
      if (!key) {
        return;
      }
      const liveItem = get().safetyByVolume[volumeId]?.[key];
      // Strictly forbid selecting any file unless backend live inspection approved `canManualDelete`!
      if (!liveItem || !liveItem.canManualDelete) {
        set((state) => ({
          focusedFileByVolume: {
            ...state.focusedFileByVolume,
            [volumeId]: {
              path: file.path,
              name: file.name,
              allocatedBytes: file.estimatedBytes,
              logicalBytes: liveItem?.logicalBytes ?? file.estimatedBytes,
              category: file.category ?? null,
              safetyHint: file.safetyHint ?? null,
            },
          },
        }));
        return;
      }

      get().revokeBackendAuthorizations({ volumeId });
      set((state) => {
        const curMap = { ...(state.selectedByVolume[volumeId] ?? {}) };
        if (curMap[key]) {
          delete curMap[key];
        } else {
          curMap[key] = file;
        }
        const closeModal = state.activeInspection?.volumeId === volumeId;
        return {
          inspectSeq: state.inspectSeq + 1,
          selectedByVolume: {
            ...state.selectedByVolume,
            [volumeId]: curMap,
          },
          anchorPathKeyByVolume: {
            ...state.anchorPathKeyByVolume,
            [volumeId]: key,
          },
          focusedFileByVolume: {
            ...state.focusedFileByVolume,
            [volumeId]: null,
          },
          confirmModalOpen: closeModal ? false : state.confirmModalOpen,
          isOpeningConfirm: closeModal ? false : state.isOpeningConfirm,
          activeInspection: closeModal ? null : state.activeInspection,
        };
      });
    },

    selectSingleFile: (volumeId, file) => {
      if (get().readOnlyProtectedByVolume[volumeId]) {
        return;
      }
      const key = normalizeWinPathKey(file.path);
      if (!key) {
        return;
      }
      const liveItem = get().safetyByVolume[volumeId]?.[key];
      if (!liveItem || !liveItem.canManualDelete) {
        set((state) => ({
          focusedFileByVolume: {
            ...state.focusedFileByVolume,
            [volumeId]: {
              path: file.path,
              name: file.name,
              allocatedBytes: file.estimatedBytes,
              logicalBytes: liveItem?.logicalBytes ?? file.estimatedBytes,
              category: file.category ?? null,
              safetyHint: file.safetyHint ?? null,
            },
          },
        }));
        return;
      }
      get().revokeBackendAuthorizations({ volumeId });
      set((state) => {
        const closeModal = state.activeInspection?.volumeId === volumeId;
        return {
          inspectSeq: state.inspectSeq + 1,
          selectedByVolume: {
            ...state.selectedByVolume,
            [volumeId]: { [key]: file },
          },
          anchorPathKeyByVolume: {
            ...state.anchorPathKeyByVolume,
            [volumeId]: key,
          },
          focusedFileByVolume: {
            ...state.focusedFileByVolume,
            [volumeId]: null,
          },
          confirmModalOpen: closeModal ? false : state.confirmModalOpen,
          isOpeningConfirm: closeModal ? false : state.isOpeningConfirm,
          activeInspection: closeModal ? null : state.activeInspection,
        };
      });
    },

    selectFileRange: (volumeId, visibleFiles, targetFile) => {
      if (get().readOnlyProtectedByVolume[volumeId]) {
        return;
      }
      const targetKey = normalizeWinPathKey(targetFile.path);
      if (!targetKey) {
        return;
      }
      const safetyMap = get().safetyByVolume[volumeId] ?? {};
      if (!safetyMap[targetKey]?.canManualDelete) {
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

      get().revokeBackendAuthorizations({ volumeId });
      const start = Math.min(anchorIdx, targetIdx);
      const end = Math.max(anchorIdx, targetIdx);
      set((state) => {
        const curSafetyMap = state.safetyByVolume[volumeId] ?? {};
        const nextMap = { ...(state.selectedByVolume[volumeId] ?? {}) };
        for (let i = start; i <= end; i += 1) {
          const item = visibleFiles[i];
          if (item) {
            const k = normalizeWinPathKey(item.path);
            // Strictly skip protected / unknown / uninspected files during Shift+Click range selection!
            if (k && curSafetyMap[k]?.canManualDelete === true) {
              nextMap[k] = item;
            }
          }
        }
        const closeModal = state.activeInspection?.volumeId === volumeId;
        return {
          inspectSeq: state.inspectSeq + 1,
          selectedByVolume: {
            ...state.selectedByVolume,
            [volumeId]: nextMap,
          },
          focusedFileByVolume: {
            ...state.focusedFileByVolume,
            [volumeId]: null,
          },
          confirmModalOpen: closeModal ? false : state.confirmModalOpen,
          isOpeningConfirm: closeModal ? false : state.isOpeningConfirm,
          activeInspection: closeModal ? null : state.activeInspection,
        };
      });
    },

    selectAllEligibleFiles: (volumeId, visibleFiles) => {
      if (get().readOnlyProtectedByVolume[volumeId]) {
        return;
      }
      get().revokeBackendAuthorizations({ volumeId });
      set((state) => {
        const safetyMap = state.safetyByVolume[volumeId] ?? {};
        const nextMap: Record<string, ManualFileSelectionItem> = {};
        let excludedCount = 0;
        for (const item of visibleFiles) {
          const k = normalizeWinPathKey(item.path);
          if (!k) {
            continue;
          }
          const live = safetyMap[k];
          if (
            live?.canManualDelete === true &&
            live.safetyClass === "ordinary_eligible_user_file"
          ) {
            nextMap[k] = item;
          } else {
            excludedCount += 1;
          }
        }
        const selectedCount = Object.keys(nextMap).length;
        const closeModal = state.activeInspection?.volumeId === volumeId;
        return {
          inspectSeq: state.inspectSeq + 1,
          selectedByVolume: {
            ...state.selectedByVolume,
            [volumeId]: nextMap,
          },
          focusedFileByVolume:
            selectedCount > 0
              ? { ...state.focusedFileByVolume, [volumeId]: null }
              : state.focusedFileByVolume,
          confirmModalOpen: closeModal ? false : state.confirmModalOpen,
          isOpeningConfirm: closeModal ? false : state.isOpeningConfirm,
          activeInspection: closeModal ? null : state.activeInspection,
          mixedSelectionNotice:
            selectedCount > 0 && excludedCount > 0
              ? `Selected ${selectedCount} verified eligible user file(s). Skipped ${excludedCount} protected, temporary, or unverified item(s).`
              : null,
        };
      });
    },

    clearVolumeSelection: (volumeId) => {
      get().revokeBackendAuthorizations({ volumeId });
      set((state) => {
        const closeModal = state.activeInspection?.volumeId === volumeId;
        return {
          inspectSeq: state.inspectSeq + 1,
          selectedByVolume: {
            ...state.selectedByVolume,
            [volumeId]: {},
          },
          anchorPathKeyByVolume: {
            ...state.anchorPathKeyByVolume,
            [volumeId]: null,
          },
          confirmModalOpen: closeModal ? false : state.confirmModalOpen,
          isOpeningConfirm: closeModal ? false : state.isOpeningConfirm,
          activeInspection: closeModal ? null : state.activeInspection,
          mixedSelectionNotice: null,
        };
      });
    },

    openContextMenuForFile: async ({
      x,
      y,
      volumeId,
      clickedFile,
      explicitGroupFiles,
    }) => {
      if (get().readOnlyProtectedByVolume[volumeId]) {
        return;
      }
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
          // NEVER pre-select `clickedFile` into `selectedByVolume` before live inspection!
          targetFiles = [clickedFile];
        }
      }

      const seq = get().inspectSeq + 1;
      const profile = resolvePlatformProfile(
        useSettingsStore.getState().appInfo,
      );
      if (!profile.supportsVerifiedManualDelete) {
        set({
          inspectSeq: seq,
          contextMenu: {
            x,
            y,
            volumeId,
            targetFiles,
            isInspecting: false,
            inspection: null,
            error: null,
          },
        });
        return;
      }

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
          "recycle_bin",
        );
        if (
          get().inspectSeq !== seq ||
          get().readOnlyProtectedByVolume[volumeId]
        ) {
          if (inspection.sessionId) {
            get().revokeBackendAuthorizations({
              sessionId: inspection.sessionId,
              volumeId,
            });
          }
          return;
        }

        const excluded =
          inspection.excludedTargets ??
          inspection.targets.filter((t) => !t.canRemove);

        set((state) => {
          // Prune any newly discovered blocked files out of `selectedByVolume` immediately
          const nextSelected = { ...(state.selectedByVolume[volumeId] ?? {}) };
          for (const ex of excluded) {
            delete nextSelected[normalizeWinPathKey(ex.path)];
          }

          if (!state.contextMenu) {
            return {
              selectedByVolume: {
                ...state.selectedByVolume,
                [volumeId]: nextSelected,
              },
            };
          }
          return {
            selectedByVolume: {
              ...state.selectedByVolume,
              [volumeId]: nextSelected,
            },
            mixedSelectionNotice:
              inspection.removableCount > 0 && excluded.length > 0
                ? buildExcludedItemsNotice(excluded)
                : state.mixedSelectionNotice,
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
      const prevMenu = get().contextMenu;
      set((state) => ({
        inspectSeq: state.inspectSeq + 1,
        contextMenu: null,
      }));
      if (prevMenu) {
        get().revokeBackendAuthorizations({
          sessionId: prevMenu.inspection?.sessionId ?? null,
          volumeId: prevMenu.volumeId,
        });
      }
    },

    openConfirmationFromContextMenu: (mode = "recycle_bin") => {
      const menu = get().contextMenu;
      if (
        !menu ||
        get().readOnlyProtectedByVolume[menu.volumeId] ||
        !menu.inspection ||
        menu.inspection.removableCount === 0 ||
        !menu.inspection.sessionId
      ) {
        return;
      }
      if (
        menu.inspection.removalMode !== undefined &&
        mode !== menu.inspection.removalMode
      ) {
        const paths = menu.targetFiles.map((f) => f.path);
        const volumeId = menu.volumeId;
        const prevSessionId = menu.inspection.sessionId;
        set({ contextMenu: null });
        get().revokeBackendAuthorizations({
          sessionId: prevSessionId,
          volumeId,
        });
        void get().openConfirmationForPaths(volumeId, paths, mode);
        return;
      }
      const excluded =
        menu.inspection.excludedTargets ??
        menu.inspection.targets.filter((t) => !t.canRemove);
      set({
        contextMenu: null,
        confirmModalOpen: true,
        activeInspection: menu.inspection,
        mixedSelectionNotice: buildExcludedItemsNotice(excluded),
        error: null,
      });
    },

    openConfirmationForPaths: async (
      volumeId,
      paths,
      mode = "recycle_bin",
    ) => {
      if (
        get().readOnlyProtectedByVolume[volumeId] ||
        paths.length === 0 ||
        get().isOpeningConfirm ||
        get().isDeleting
      ) {
        return;
      }

      const seq = get().inspectSeq + 1;
      const profile = resolvePlatformProfile(
        useSettingsStore.getState().appInfo,
      );
      if (!profile.supportsVerifiedManualDelete) {
        return;
      }

      set({
        inspectSeq: seq,
        contextMenu: null,
        isOpeningConfirm: true,
        error: null,
      });

      try {
        const inspection = await api.inspectManualDeleteTargets(
          volumeId,
          paths,
          mode,
        );
        if (
          get().inspectSeq !== seq ||
          get().readOnlyProtectedByVolume[volumeId]
        ) {
          if (inspection.sessionId) {
            get().revokeBackendAuthorizations({
              sessionId: inspection.sessionId,
              volumeId,
            });
          }
          return;
        }

        const excluded =
          inspection.excludedTargets ??
          inspection.targets.filter((t) => !t.canRemove);

        if (inspection.removableCount === 0 || !inspection.sessionId) {
          const reasonMsg =
            excluded[0]?.blockMessage ??
            inspection.targets[0]?.blockMessage ??
            "None of the selected items are eligible for removal in GRAVITY.";
          set((state) => ({
            isOpeningConfirm: false,
            selectedByVolume: {
              ...state.selectedByVolume,
              [volumeId]: {},
            },
            error: {
              name: "GravityIpcError",
              code: "PERMISSION_OR_POLICY_BLOCKED",
              message: reasonMsg,
              recoverable: true,
              details: null,
            } as unknown as GravityIpcError,
          }));
          return;
        }

        // Remove any blocked/protected/unknown items from `selectedByVolume` and surface a fresh confirmation notice!
        set((state) => {
          const nextSelected = { ...(state.selectedByVolume[volumeId] ?? {}) };
          for (const ex of excluded) {
            delete nextSelected[normalizeWinPathKey(ex.path)];
          }
          const eligibleKeySet = new Set(
            (
              inspection.eligibleTargets ??
              inspection.targets.filter((t) => t.canRemove)
            ).map((t) => normalizeWinPathKey(t.path)),
          );
          if (excluded.length > 0) {
            for (const k of Object.keys(nextSelected)) {
              if (!eligibleKeySet.has(k)) {
                delete nextSelected[k];
              }
            }
          }

          return {
            isOpeningConfirm: false,
            confirmModalOpen: true,
            activeInspection: inspection,
            selectedByVolume: {
              ...state.selectedByVolume,
              [volumeId]: nextSelected,
            },
            mixedSelectionNotice: buildExcludedItemsNotice(excluded),
            error: null,
          };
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

    openConfirmationForSelectedFiles: async (
      volumeId,
      mode = "recycle_bin",
    ) => {
      const selectedMap = get().selectedByVolume[volumeId] ?? {};
      const selectedList = Object.values(selectedMap);
      if (selectedList.length === 0) {
        return;
      }
      await get().openConfirmationForPaths(
        volumeId,
        selectedList.map((f) => f.path),
        mode,
      );
    },

    cancelConfirmation: () => {
      if (get().isDeleting) {
        return;
      }
      const prevInspection = get().activeInspection;
      set((state) => ({
        inspectSeq: state.inspectSeq + 1,
        isOpeningConfirm: false,
        confirmModalOpen: false,
        activeInspection: null,
      }));
      get().revokeBackendAuthorizations({
        sessionId: prevInspection?.sessionId ?? null,
        volumeId: prevInspection?.volumeId ?? null,
      });
    },

    executeConfirmedDelete: async (options) => {
      const inspection = get().activeInspection;
      if (!inspection || !inspection.sessionId || get().isDeleting) {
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
          const nextSafetyMap = {
            ...(state.safetyByVolume[inspection.volumeId] ?? {}),
          };
          for (const k of deletedKeySet) {
            delete nextSelectedMap[k];
            delete nextSafetyMap[k];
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
            mixedSelectionNotice: null,
            lastReport: report,
            removalRescan: null,
            removalRescanSeq: state.removalRescanSeq + 1,
            safetyByVolume: {
              ...state.safetyByVolume,
              [inspection.volumeId]: nextSafetyMap,
            },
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

    beginPostRemovalRescan: async ({
      report,
      activeScan,
      isCleanupScanBusy,
      startScan,
      getScanSnapshot,
      readFreshVolume,
    }) => {
      if (report.deletedFilesCount === 0) {
        return;
      }
      const attemptSeq = get().removalRescanSeq + 1;
      const volumeId = report.volumeId;

      if (isCleanupScanBusy || activeScan !== null) {
        set({
          removalRescanSeq: attemptSeq,
          removalRescan: {
            deletionId: report.deletionId,
            volumeId,
            scanId: null,
            attemptSeq,
            status: "skipped",
            rescanWasPartial: false,
            freeBytesBefore: report.volumeFreeBytesBefore,
            freeBytesAfter: report.volumeFreeBytesAfter,
            freeSpaceDeltaBytes: report.volumeFreeDeltaBytes,
            note: "Automatic drive refresh skipped because another scan was already running. Click Scan drive to refresh folder sizes.",
          },
        });
        return;
      }

      const prevAttemptId =
        getScanSnapshot().lastAttemptByVolume[volumeId]?.scanId ?? null;

      set({
        removalRescanSeq: attemptSeq,
        removalRescan: {
          deletionId: report.deletionId,
          volumeId,
          scanId: null,
          attemptSeq,
          status: "rescanning",
          rescanWasPartial: false,
          freeBytesBefore: report.volumeFreeBytesBefore,
          freeBytesAfter: null,
          freeSpaceDeltaBytes: null,
          note: null,
        },
      });

      let returnedScanId: string | null | void;
      try {
        returnedScanId = await startScan(volumeId);
      } catch (err: unknown) {
        if (get().removalRescanSeq !== attemptSeq) {
          return;
        }
        set({
          removalRescan: {
            deletionId: report.deletionId,
            volumeId,
            scanId: null,
            attemptSeq,
            status: "failed",
            rescanWasPartial: false,
            freeBytesBefore: report.volumeFreeBytesBefore,
            freeBytesAfter: report.volumeFreeBytesAfter,
            freeSpaceDeltaBytes: report.volumeFreeDeltaBytes,
            note: normalizeIpcError(err, "INTERNAL_ERROR").message,
          },
        });
        return;
      }

      if (get().removalRescanSeq !== attemptSeq) {
        return;
      }

      const snap = getScanSnapshot();
      let startedScanId: string | null =
        typeof returnedScanId === "string" && returnedScanId.trim().length > 0
          ? returnedScanId.trim()
          : null;
      if (
        startedScanId === null &&
        snap.activeScan &&
        snap.activeScan.volumeId === volumeId &&
        snap.activeScan.scanId !== prevAttemptId
      ) {
        startedScanId = snap.activeScan.scanId;
      }
      if (startedScanId === null) {
        const latest = snap.lastAttemptByVolume[volumeId];
        if (
          latest &&
          latest.volumeId === volumeId &&
          latest.scanId !== prevAttemptId
        ) {
          startedScanId = latest.scanId;
        }
      }

      if (startedScanId === null) {
        set({
          removalRescan: {
            deletionId: report.deletionId,
            volumeId,
            scanId: null,
            attemptSeq,
            status: "failed",
            rescanWasPartial: false,
            freeBytesBefore: report.volumeFreeBytesBefore,
            freeBytesAfter: report.volumeFreeBytesAfter,
            freeSpaceDeltaBytes: report.volumeFreeDeltaBytes,
            note: "Could not confirm the refreshed drive scan ID. Click Scan drive to refresh folder sizes.",
          },
        });
        return;
      }

      set((state) =>
        state.removalRescan &&
        state.removalRescan.attemptSeq === attemptSeq &&
        state.removalRescan.status === "rescanning"
          ? {
              removalRescan: {
                ...state.removalRescan,
                scanId: startedScanId,
              },
            }
          : state,
      );

      // Handle fast scans that finished before startScan resolved — strictly matching startedScanId!
      const fastSummary =
        snap.finishedSummariesById?.[startedScanId] ??
        (snap.lastAttemptByVolume[volumeId]?.scanId === startedScanId
          ? snap.lastAttemptByVolume[volumeId]
          : null);
      if (
        fastSummary &&
        fastSummary.volumeId === volumeId &&
        fastSummary.scanId === startedScanId
      ) {
        await get().handleObservedRemovalScanResult(
          fastSummary,
          readFreshVolume,
        );
      }
    },

    handleObservedRemovalScanResult: async (summary, readFreshVolume) => {
      const wait = get().removalRescan;
      const report = get().lastReport;
      if (
        !wait ||
        !report ||
        wait.status !== "rescanning" ||
        wait.deletionId !== report.deletionId ||
        wait.volumeId !== summary.volumeId
      ) {
        return;
      }
      // Strictly reject any earlier/stale scan while scanId is null or mismatched!
      if (wait.scanId === null || wait.scanId !== summary.scanId) {
        return;
      }
      const expectedSeq = wait.attemptSeq;
      if (get().removalRescanSeq !== expectedSeq) {
        return;
      }

      if (summary.outcome !== "completed" && summary.outcome !== "partial") {
        set({
          removalRescan: {
            ...wait,
            status: "failed",
            rescanWasPartial: false,
            freeBytesAfter: report.volumeFreeBytesAfter,
            freeSpaceDeltaBytes: report.volumeFreeDeltaBytes,
            note:
              summary.outcome === "cancelled"
                ? "Drive rescan was cancelled before refreshing folder sizes."
                : (summary.failureReason ??
                  "Drive rescan did not complete cleanly."),
          },
        });
        return;
      }

      const freshVol = await readFreshVolume(wait.volumeId);
      if (get().removalRescanSeq !== expectedSeq) {
        return;
      }

      const stableBefore =
        report.isStableVolumeId !== false &&
        report.volumeFreeBytesBefore !== null;
      const stableAfter =
        freshVol !== null &&
        freshVol.isStableId &&
        freshVol.capacity !== null;
      const freeAfter = stableAfter
        ? freshVol.capacity!.freeBytes
        : report.volumeFreeBytesAfter;
      const freeDelta =
        stableBefore && stableAfter
          ? freshVol.capacity!.freeBytes - report.volumeFreeBytesBefore!
          : report.isStableVolumeId === false
            ? null
            : report.volumeFreeDeltaBytes;
      const note =
        summary.outcome === "partial"
          ? "Drive rescan completed partially (some protected folders were skipped). Free space reflects the refreshed Windows reading."
          : report.isStableVolumeId === false || !stableAfter
            ? "Drive rescan finished, but Windows did not report a stable volume identity for before-and-after free-space comparison."
            : null;

      set({
        removalRescan: {
          ...wait,
          status: "completed",
          rescanWasPartial: summary.outcome === "partial",
          freeBytesBefore: report.volumeFreeBytesBefore,
          freeBytesAfter: freeAfter,
          freeSpaceDeltaBytes: freeDelta,
          note,
        },
      });
    },

    dismissMixedSelectionNotice: () => set({ mixedSelectionNotice: null }),
    dismissReport: () =>
      set((state) => ({
        lastReport: null,
        removalRescan: null,
        removalRescanSeq: state.removalRescanSeq + 1,
      })),
    dismissError: () => set({ error: null }),
  }));
}

export const useManualDeleteStore = createManualDeleteStore();
