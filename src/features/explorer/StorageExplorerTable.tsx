import { useEffect, useRef, useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  ArrowUpDown,
  CheckSquare,
  ChevronRight,
  FileText,
  Folder,
  Gamepad2,
  Layers,
  Loader2,
  Lock,
  RotateCcw,
  ShieldAlert,
  Trash2,
} from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import { Button } from "../../components/ui/Button";
import { EmptyState } from "../../components/ui/EmptyState";
import { formatBytes, formatExactBytes } from "../../services/format/bytes";
import type { FileSafetyInspectionItem } from "../../types/cleanup";
import {
  type ExplorerItemRow,
  type ExplorerSortField,
  FILE_CATEGORY_META,
  type SortDirection,
} from "../../types/explorer";
import type { SkipReason } from "../../types/scan";
import type { UnitSystem } from "../../types/settings";
import {
  type FocusedFileInspectionTarget,
  formatNonProtectedFileBadge,
  joinWinPath,
  type ManualFileSelectionItem,
  normalizeWinPathKey,
} from "../cleanup/manualDeleteStore";
import type { RevealRowRequest } from "./explorerStore";

export interface StorageExplorerTableProps {
  readonly currentDirId: number;
  readonly currentPath?: string | undefined;
  readonly windowOffset: number;
  readonly items: readonly ExplorerItemRow[];
  readonly totalMeasuredItems: number;
  readonly totalSkippedItems: number;
  readonly dirTotalAllocatedBytes: number;
  readonly parentDirId: number | null;
  readonly sortField: ExplorerSortField;
  readonly sortDirection: SortDirection;
  readonly highlightedKey: string | null;
  readonly revealRequest: RevealRowRequest | null;
  readonly isLoading: boolean;
  readonly isLoadingMore: boolean;
  readonly isLoadingEarlier: boolean;
  readonly unitSystem: UnitSystem;
  readonly isGameFolder?: boolean | undefined;
  readonly selectedFilesByKey?:
    | Readonly<Record<string, ManualFileSelectionItem>>
    | undefined;
  readonly liveSafetyByKey?:
    | Readonly<Record<string, FileSafetyInspectionItem>>
    | undefined;
  readonly checkingSafetyByKey?:
    | Readonly<Record<string, boolean>>
    | undefined;
  readonly focusedFilePathKey?: string | null | undefined;
  readonly onOpenDirectory: (dirId: number) => void;
  readonly onSortChange: (field: ExplorerSortField) => void;
  readonly onHighlightKey: (key: string | null) => void;
  readonly onLoadMore: () => void;
  readonly onLoadEarlier: () => void;
  readonly onFocusFile?:
    | ((target: FocusedFileInspectionTarget) => void)
    | undefined;
  readonly onToggleFileSelection?:
    | ((file: ManualFileSelectionItem) => void)
    | undefined;
  readonly onSelectFileRange?:
    | ((
        visibleFiles: readonly ManualFileSelectionItem[],
        targetFile: ManualFileSelectionItem,
      ) => void)
    | undefined;
  readonly onSelectAllEligibleFiles?:
    | ((visibleFiles: readonly ManualFileSelectionItem[]) => void)
    | undefined;
  readonly onClearFileSelection?: (() => void) | undefined;
  readonly onRequestRecycleSelectedFiles?: (() => void) | undefined;
  readonly onRequestDeleteSelectedFiles?: (() => void) | undefined;
  readonly onOpenFileContextMenu?:
    | ((x: number, y: number, file: ManualFileSelectionItem) => void)
    | undefined;
}

function formatSkipReasonBadge(reason: SkipReason | null): string {
  switch (reason) {
    case "access_denied":
      return "Access Denied";
    case "junction_or_mount_point":
      return "Junction (not followed)";
    case "symlink":
      return "Symlink (not followed)";
    case "other_reparse":
      return "Reparse (not followed)";
    case "io_error":
      return "Read / I/O Error";
    case null:
      return "Skipped";
  }
}

function ariaSortFor(
  column: ExplorerSortField,
  activeField: ExplorerSortField,
  direction: SortDirection,
): "ascending" | "descending" | "none" {
  if (column !== activeField) {
    return "none";
  }
  return direction === "asc" ? "ascending" : "descending";
}

function SortIcon({
  column,
  activeField,
  direction,
}: {
  readonly column: ExplorerSortField;
  readonly activeField: ExplorerSortField;
  readonly direction: SortDirection;
}) {
  if (column !== activeField) {
    return <ArrowUpDown className="h-3 w-3 opacity-50" aria-hidden="true" />;
  }
  return direction === "asc" ? (
    <ArrowUp className="h-3 w-3 text-[var(--color-accent)]" aria-hidden="true" />
  ) : (
    <ArrowDown className="h-3 w-3 text-[var(--color-accent)]" aria-hidden="true" />
  );
}

export function StorageExplorerTable({
  currentDirId,
  currentPath,
  windowOffset,
  items,
  totalMeasuredItems,
  totalSkippedItems,
  dirTotalAllocatedBytes,
  parentDirId,
  sortField,
  sortDirection,
  highlightedKey,
  revealRequest,
  isLoading,
  isLoadingMore,
  isLoadingEarlier,
  unitSystem,
  isGameFolder = false,
  selectedFilesByKey,
  liveSafetyByKey,
  checkingSafetyByKey,
  focusedFilePathKey,
  onOpenDirectory,
  onSortChange,
  onHighlightKey,
  onLoadMore,
  onLoadEarlier,
  onFocusFile,
  onToggleFileSelection,
  onSelectFileRange,
  onSelectAllEligibleFiles,
  onClearFileSelection,
  onRequestRecycleSelectedFiles,
  onRequestDeleteSelectedFiles,
  onOpenFileContextMenu,
}: StorageExplorerTableProps) {
  const tbodyRef = useRef<HTMLTableSectionElement | null>(null);
  const rowRefs = useRef<Array<HTMLElement | null>>([]);
  const pendingKeyboardFocusResetRef = useRef(false);
  const lastHandledRevealSeqRef = useRef<number>(0);
  const [focusedIndex, setFocusedIndex] = useState(0);

  rowRefs.current.length = items.length;

  const activeFocusedIndex =
    items.length === 0 ? 0 : Math.min(focusedIndex, items.length - 1);

  useEffect(() => {
    setFocusedIndex(0);
    if (pendingKeyboardFocusResetRef.current && items.length > 0) {
      pendingKeyboardFocusResetRef.current = false;
      rowRefs.current[0]?.focus();
    }
  }, [currentDirId, items.length]);

  useEffect(() => {
    if (!revealRequest || lastHandledRevealSeqRef.current === revealRequest.seq) {
      return;
    }
    const idx = items.findIndex((r) => r.key === revealRequest.key);
    if (idx < 0) {
      return;
    }
    lastHandledRevealSeqRef.current = revealRequest.seq;
    setFocusedIndex(idx);
    const targetEl = rowRefs.current[idx];
    targetEl?.scrollIntoView?.({ block: "nearest" });
    targetEl?.focus({ preventScroll: true });
  }, [items, revealRequest]);

  const totalAvailable = totalMeasuredItems + totalSkippedItems;
  const rangeStart = items.length > 0 ? windowOffset + 1 : 0;
  const rangeEnd = windowOffset + items.length;
  const remainingBelow = Math.max(0, totalAvailable - rangeEnd);

  const maxRowBytes = items.reduce((max, item) => {
    const val = item.allocatedBytes ?? 0;
    return val > max ? val : max;
  }, 0);

  if (items.length === 0) {
    return (
      <EmptyState
        icon={<Layers className="h-4 w-4" />}
        title="No matching items in this folder"
        description="Try clearing the file-type filter or navigating up to the parent directory."
      />
    );
  }

  const moveRowFocus = (nextIdx: number) => {
    const clamped = Math.max(0, Math.min(items.length - 1, nextIdx));
    setFocusedIndex(clamped);
    rowRefs.current[clamped]?.focus();
  };

  const anyPagingBusy = isLoading || isLoadingMore || isLoadingEarlier;

  const visibleSelectableItems: ManualFileSelectionItem[] = currentPath
    ? items
        .filter((r) => r.kind === "file" || r.kind === "directory")
        .map((r) => ({
          path: joinWinPath(currentPath, r.name),
          name: r.name,
          entryKind: r.kind === "directory" ? "directory" : "file",
          estimatedBytes: r.allocatedBytes ?? r.logicalBytes ?? 0,
          category: r.category,
          safetyHint: r.safetyHint ?? null,
        }))
    : [];

  const eligibleVisibleItems = visibleSelectableItems.filter((item) => {
    if (item.safetyHint?.safetyClass === "protected") {
      return false;
    }
    const key = normalizeWinPathKey(item.path);
    const live = key ? liveSafetyByKey?.[key] : undefined;
    return Boolean(
      live?.canManualDelete === true &&
        live.safetyClass === "ordinary_eligible_user_file",
    );
  });

  const selectedFilesList = selectedFilesByKey
    ? Object.values(selectedFilesByKey)
    : [];
  const selectedTotalBytes = selectedFilesList.reduce(
    (sum, f) => sum + f.estimatedBytes,
    0,
  );
  const selectedHasDirs = selectedFilesList.some(
    (f) => f.entryKind === "directory",
  );
  const selectedAllDirs =
    selectedFilesList.length > 0 &&
    selectedFilesList.every((f) => f.entryKind === "directory");
  const selectedNoun =
    selectedFilesList.length === 1
      ? selectedAllDirs
        ? "folder"
        : "user file"
      : selectedAllDirs
        ? "folders"
        : selectedHasDirs
          ? "items"
          : "user files";

  return (
    <div className="space-y-2.5">
      {selectedFilesList.length > 0 ? (
        <div
          role="region"
          aria-label="Selected items in Explorer"
          className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-accent)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs"
        >
          <div className="text-[var(--color-text-primary)]">
            Selected:{" "}
            <strong className="font-mono">{selectedFilesList.length}</strong>{" "}
            {selectedNoun} &middot;{" "}
            <strong className="font-mono tabular-nums">
              {formatBytes(selectedTotalBytes, unitSystem)}
            </strong>{" "}
            <span className="text-[11px] text-[var(--color-text-secondary)]">
              estimated
            </span>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {onSelectAllEligibleFiles &&
            eligibleVisibleItems.length > selectedFilesList.length ? (
              <Button
                variant="ghost"
                size="sm"
                onClick={() => onSelectAllEligibleFiles(visibleSelectableItems)}
                icon={<CheckSquare className="h-3.5 w-3.5" aria-hidden="true" />}
              >
                Select eligible in folder ({eligibleVisibleItems.length})
              </Button>
            ) : null}
            {onClearFileSelection ? (
              <Button variant="ghost" size="sm" onClick={onClearFileSelection}>
                Clear selection
              </Button>
            ) : null}
            {onRequestRecycleSelectedFiles ? (
              <Button
                variant="primary"
                size="sm"
                onClick={onRequestRecycleSelectedFiles}
                icon={<RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />}
              >
                Move to Recycle Bin…
              </Button>
            ) : null}
            {onRequestDeleteSelectedFiles ? (
              <Button
                variant={onRequestRecycleSelectedFiles ? "secondary" : "primary"}
                size="sm"
                onClick={onRequestDeleteSelectedFiles}
                icon={<Trash2 className="h-3.5 w-3.5" aria-hidden="true" />}
              >
                Delete permanently…
              </Button>
            ) : null}
          </div>
        </div>
      ) : onSelectAllEligibleFiles && eligibleVisibleItems.length > 1 ? (
        <div className="flex items-center justify-between gap-2 text-[11px] text-[var(--color-text-secondary)]">
          <span>
            {eligibleVisibleItems.length.toLocaleString()} verified items
            eligible for manual selection in this view
          </span>
          <button
            type="button"
            onClick={() => onSelectAllEligibleFiles(visibleSelectableItems)}
            className="inline-flex cursor-pointer items-center gap-1 font-medium text-[var(--color-accent-text)] hover:underline"
          >
            <CheckSquare className="h-3 w-3" aria-hidden="true" />
            <span>Select eligible items ({eligibleVisibleItems.length})</span>
          </button>
        </div>
      ) : null}

      <div className="max-h-[470px] overflow-auto rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)]">
        <table
          aria-label="Folder contents"
          className="w-full border-collapse text-left text-xs tabular-nums"
        >
          <thead className="sticky top-0 z-10 border-b border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] text-[11px] text-[var(--color-text-secondary)]">
            <tr>
              <th
                scope="col"
                aria-sort={ariaSortFor("name", sortField, sortDirection)}
                className="px-3 py-2 font-medium"
              >
                <button
                  type="button"
                  disabled={isLoading}
                  onClick={() => onSortChange("name")}
                  className="inline-flex items-center gap-1 hover:text-[var(--color-text-primary)] disabled:opacity-50"
                >
                  <span>Name</span>
                  <SortIcon
                    column="name"
                    activeField={sortField}
                    direction={sortDirection}
                  />
                </button>
              </th>
              <th
                scope="col"
                className="hidden px-2.5 py-2 font-medium sm:table-cell"
              >
                Safety / Type
              </th>
              <th
                scope="col"
                aria-sort={ariaSortFor("files_count", sortField, sortDirection)}
                className="hidden px-2.5 py-2 text-right font-medium md:table-cell"
              >
                <button
                  type="button"
                  disabled={isLoading}
                  onClick={() => onSortChange("files_count")}
                  className="inline-flex items-center justify-end gap-1 hover:text-[var(--color-text-primary)] disabled:opacity-50"
                >
                  <span>Items</span>
                  <SortIcon
                    column="files_count"
                    activeField={sortField}
                    direction={sortDirection}
                  />
                </button>
              </th>
              <th
                scope="col"
                aria-sort={ariaSortFor(
                  "estimated_bytes",
                  sortField,
                  sortDirection,
                )}
                className="px-3 py-2 text-right font-medium"
              >
                <button
                  type="button"
                  disabled={isLoading}
                  onClick={() => onSortChange("estimated_bytes")}
                  className="inline-flex items-center justify-end gap-1 hover:text-[var(--color-text-primary)] disabled:opacity-50"
                >
                  <span>Estimated on-disk size</span>
                  <SortIcon
                    column="estimated_bytes"
                    activeField={sortField}
                    direction={sortDirection}
                  />
                </button>
              </th>
              <th
                scope="col"
                aria-sort={ariaSortFor(
                  "logical_bytes",
                  sortField,
                  sortDirection,
                )}
                className="hidden px-3 py-2 text-right font-medium lg:table-cell"
              >
                <button
                  type="button"
                  disabled={isLoading}
                  onClick={() => onSortChange("logical_bytes")}
                  className="inline-flex items-center justify-end gap-1 hover:text-[var(--color-text-primary)] disabled:opacity-50"
                >
                  <span>Logical file size</span>
                  <SortIcon
                    column="logical_bytes"
                    activeField={sortField}
                    direction={sortDirection}
                  />
                </button>
              </th>
            </tr>
          </thead>

          <tbody
            ref={tbodyRef}
            onBlur={(ev) => {
              const nextTarget = ev.relatedTarget as Node | null;
              if (!nextTarget || !tbodyRef.current?.contains(nextTarget)) {
                onHighlightKey(null);
              }
            }}
            className="divide-y divide-[var(--color-border-subtle)]"
          >
            {items.map((row, index) => {
              const isHighlighted = highlightedKey === row.key;
              const isDirectory =
                row.kind === "directory" && row.dirId !== null;
              const isFile = row.kind === "file";
              const isSkipped = row.kind === "skipped_entry";
              const isRovingTabStop = index === activeFocusedIndex;
              const entryTarget: ManualFileSelectionItem | null =
                (isFile || isDirectory) && currentPath
                  ? {
                      path: joinWinPath(currentPath, row.name),
                      name: row.name,
                      entryKind: isDirectory ? "directory" : "file",
                      estimatedBytes:
                        row.allocatedBytes ?? row.logicalBytes ?? 0,
                      category: row.category,
                      safetyHint: row.safetyHint ?? null,
                    }
                  : null;
              const entryPathKey = entryTarget
                ? normalizeWinPathKey(entryTarget.path)
                : "";

              const isStructurallyProtected =
                row.safetyHint?.safetyClass === "protected";
              const liveSafety = entryPathKey
                ? liveSafetyByKey?.[entryPathKey]
                : undefined;
              const isLiveEligible =
                !isStructurallyProtected &&
                liveSafety?.canManualDelete === true;
              const isProtected =
                isStructurallyProtected ||
                liveSafety?.safetyClass === "protected";
              const isChecking =
                (isFile || isDirectory) &&
                !isProtected &&
                !liveSafety &&
                Boolean(entryPathKey && checkingSafetyByKey?.[entryPathKey]);

              const isEntrySelected = Boolean(
                isLiveEligible &&
                  entryPathKey &&
                  selectedFilesByKey?.[entryPathKey],
              );
              const isEntryFocused = Boolean(
                entryPathKey && focusedFilePathKey === entryPathKey,
              );

              const safetyStatusLabel = isProtected
                ? (liveSafety?.badgeLabel ??
                  row.safetyHint?.badgeLabel ??
                  "Protected")
                : formatNonProtectedFileBadge(
                    row.safetyHint,
                    liveSafety,
                    isChecking,
                  );

              const focusTarget: FocusedFileInspectionTarget | null =
                entryTarget
                  ? {
                      path: entryTarget.path,
                      name: row.name,
                      entryKind: entryTarget.entryKind,
                      allocatedBytes:
                        row.allocatedBytes ?? row.logicalBytes ?? 0,
                      logicalBytes:
                        row.logicalBytes ?? row.allocatedBytes ?? 0,
                      category: row.category,
                      safetyHint: row.safetyHint ?? null,
                    }
                  : null;

              const barPct =
                row.allocatedBytes !== null && maxRowBytes > 0
                  ? Math.min(100, (row.allocatedBytes / maxRowBytes) * 100)
                  : 0;
              const folderShareTitle =
                row.allocatedBytes !== null && dirTotalAllocatedBytes > 0
                  ? `Estimated on-disk size: ${formatExactBytes(row.allocatedBytes)}`
                  : undefined;

              const handleRowKeyDown = (
                ev: React.KeyboardEvent<HTMLElement>,
              ) => {
                if (ev.key === "ArrowDown") {
                  ev.preventDefault();
                  moveRowFocus(index + 1);
                } else if (ev.key === "ArrowUp" && !ev.altKey) {
                  ev.preventDefault();
                  moveRowFocus(index - 1);
                } else if (ev.key === "Home") {
                  ev.preventDefault();
                  moveRowFocus(0);
                } else if (ev.key === "End") {
                  ev.preventDefault();
                  moveRowFocus(items.length - 1);
                } else if (ev.key === " " && entryTarget !== null) {
                  ev.preventDefault();
                  if (isLiveEligible && onToggleFileSelection) {
                    onToggleFileSelection(entryTarget);
                  } else if (focusTarget && onFocusFile) {
                    onFocusFile(focusTarget);
                  }
                } else if (
                  ev.key === "Enter" &&
                  isFile &&
                  focusTarget &&
                  onFocusFile
                ) {
                  ev.preventDefault();
                  onFocusFile(focusTarget);
                } else if (
                  ev.key === "Delete" &&
                  selectedFilesList.length > 0
                ) {
                  ev.preventDefault();
                  if (ev.shiftKey && onRequestDeleteSelectedFiles) {
                    onRequestDeleteSelectedFiles();
                  } else if (onRequestRecycleSelectedFiles) {
                    onRequestRecycleSelectedFiles();
                  } else if (onRequestDeleteSelectedFiles) {
                    onRequestDeleteSelectedFiles();
                  }
                } else if (
                  (ev.key === "ContextMenu" ||
                    (ev.shiftKey && ev.key === "F10")) &&
                  entryTarget !== null &&
                  onOpenFileContextMenu
                ) {
                  ev.preventDefault();
                  const rect = ev.currentTarget.getBoundingClientRect();
                  onOpenFileContextMenu(
                    rect.left + 28,
                    rect.bottom + 4,
                    entryTarget,
                  );
                } else if (
                  (ev.key === "ArrowRight" || ev.key === "Enter") &&
                  isDirectory &&
                  row.dirId !== null &&
                  !isLoading
                ) {
                  ev.preventDefault();
                  ev.stopPropagation();
                  pendingKeyboardFocusResetRef.current = true;
                  onOpenDirectory(row.dirId);
                } else if (
                  ev.key === "Backspace" &&
                  parentDirId !== null &&
                  !isLoading
                ) {
                  ev.preventDefault();
                  ev.stopPropagation();
                  pendingKeyboardFocusResetRef.current = true;
                  onOpenDirectory(parentDirId);
                }
              };

              return (
                <tr
                  key={row.key}
                  data-highlighted={isHighlighted ? "true" : undefined}
                  data-selected={isEntrySelected ? "true" : undefined}
                  onMouseEnter={() => onHighlightKey(row.key)}
                  onMouseLeave={() => onHighlightKey(null)}
                  onClick={(ev) => {
                    if (!entryTarget) {
                      return;
                    }
                    if (
                      ev.shiftKey &&
                      isLiveEligible &&
                      onSelectFileRange
                    ) {
                      ev.preventDefault();
                      onSelectFileRange(visibleSelectableItems, entryTarget);
                    } else if (
                      (ev.ctrlKey || ev.metaKey) &&
                      isLiveEligible &&
                      onToggleFileSelection
                    ) {
                      ev.preventDefault();
                      onToggleFileSelection(entryTarget);
                    } else if (isFile && focusTarget && onFocusFile) {
                      onFocusFile(focusTarget);
                    }
                  }}
                  onContextMenu={(ev) => {
                    if (!entryTarget || !onOpenFileContextMenu) {
                      return;
                    }
                    ev.preventDefault();
                    onOpenFileContextMenu(ev.clientX, ev.clientY, entryTarget);
                  }}
                  className={`transition-colors ${
                    isEntrySelected || isEntryFocused
                      ? "bg-[var(--color-accent-soft)] ring-1 ring-inset ring-[var(--color-border-accent)]"
                      : isHighlighted
                        ? "bg-[var(--color-accent-soft)]/75 ring-1 ring-inset ring-[var(--color-border-accent)]"
                        : isFile
                          ? "cursor-pointer hover:bg-[var(--color-bg-elevated)]/70"
                          : "hover:bg-[var(--color-bg-elevated)]/70"
                  }`}
                >
                  {/* Name cell */}
                  <td className="max-w-[290px] px-3 py-2">
                    {isDirectory && row.dirId !== null ? (
                      <div className="flex min-w-0 items-center gap-2">
                        {isLiveEligible &&
                        entryTarget &&
                        onToggleFileSelection ? (
                          <input
                            type="checkbox"
                            checked={isEntrySelected}
                            onClick={(ev) => ev.stopPropagation()}
                            onChange={() => onToggleFileSelection(entryTarget)}
                            aria-label={`Select folder ${row.name} (${entryTarget.path})`}
                            className="h-3.5 w-3.5 shrink-0 cursor-pointer accent-[var(--color-accent)]"
                          />
                        ) : isProtected ? (
                          <span
                            title={safetyStatusLabel}
                            aria-label={safetyStatusLabel}
                            className="flex h-3.5 w-3.5 shrink-0 items-center justify-center text-[var(--color-text-muted)]"
                          >
                            <Lock className="h-3.5 w-3.5" aria-hidden="true" />
                          </span>
                        ) : (
                          <span className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                        )}

                        <button
                          ref={(el) => {
                            rowRefs.current[index] = el;
                          }}
                          type="button"
                          tabIndex={isRovingTabStop ? 0 : -1}
                          disabled={isLoading}
                          onFocus={() => {
                            setFocusedIndex(index);
                            onHighlightKey(row.key);
                          }}
                          onKeyDown={handleRowKeyDown}
                          onClick={(ev) => {
                            if (
                              (ev.ctrlKey || ev.metaKey || ev.shiftKey) &&
                              isLiveEligible
                            ) {
                              return;
                            }
                            onOpenDirectory(row.dirId!);
                          }}
                          className="group flex w-full min-w-0 items-center gap-2 rounded px-1 py-0.5 text-left font-medium text-[var(--color-text-primary)] hover:text-[var(--color-accent)] disabled:opacity-60"
                        >
                          <Folder
                            className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent)]"
                            aria-hidden="true"
                          />
                          <span className="truncate">{row.name}</span>
                          {row.skippedCount > 0 ? (
                            <Badge variant="warning">
                              {row.skippedCount.toLocaleString()} skipped
                            </Badge>
                          ) : null}
                          <ChevronRight
                            className="ml-auto h-3.5 w-3.5 shrink-0 opacity-60 group-hover:translate-x-0.5 group-hover:opacity-100"
                            aria-hidden="true"
                          />
                        </button>
                      </div>
                    ) : (
                      <div className="flex min-w-0 items-center gap-2">
                        {/* Leading slot: Checkbox ONLY after live backend verification; Lock/Spinner/Shield otherwise! */}
                        {isFile ? (
                          isLiveEligible &&
                          entryTarget &&
                          onToggleFileSelection ? (
                            <input
                              type="checkbox"
                              checked={isEntrySelected}
                              onClick={(ev) => ev.stopPropagation()}
                              onChange={() => onToggleFileSelection(entryTarget)}
                              aria-label={`Select ${row.name} (${entryTarget.path})`}
                              className="h-3.5 w-3.5 shrink-0 cursor-pointer accent-[var(--color-accent)]"
                            />
                          ) : isProtected ? (
                            <span
                              title={safetyStatusLabel}
                              aria-label={safetyStatusLabel}
                              className="flex h-3.5 w-3.5 shrink-0 items-center justify-center text-[var(--color-text-muted)]"
                            >
                              <Lock className="h-3.5 w-3.5" aria-hidden="true" />
                            </span>
                          ) : isChecking ? (
                            <span
                              title="Checking live file safety…"
                              aria-label="Checking live file safety"
                              className="flex h-3.5 w-3.5 shrink-0 items-center justify-center text-[var(--color-text-muted)]"
                            >
                              <Loader2
                                className="h-3.5 w-3.5 animate-spin"
                                aria-hidden="true"
                              />
                            </span>
                          ) : (
                            <span
                              title={safetyStatusLabel}
                              aria-label={safetyStatusLabel}
                              className="flex h-3.5 w-3.5 shrink-0 items-center justify-center text-[var(--color-warning)]"
                            >
                              <ShieldAlert
                                className="h-3.5 w-3.5"
                                aria-hidden="true"
                              />
                            </span>
                          )
                        ) : null}

                        <div
                          ref={(el) => {
                            rowRefs.current[index] = el;
                          }}
                          tabIndex={isRovingTabStop ? 0 : -1}
                          onFocus={() => {
                            setFocusedIndex(index);
                            onHighlightKey(row.key);
                          }}
                          onKeyDown={handleRowKeyDown}
                          className="selectable flex min-w-0 flex-1 items-center gap-2 rounded px-1 py-0.5 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-accent)]"
                        >
                          {isSkipped ? (
                            <ShieldAlert
                              className="h-3.5 w-3.5 shrink-0 text-[var(--color-warning)]"
                              aria-hidden="true"
                            />
                          ) : row.kind === "remaining_files_aggregate" ? (
                            <Layers
                              className="h-3.5 w-3.5 shrink-0 text-[var(--color-text-secondary)]"
                              aria-hidden="true"
                            />
                          ) : isGameFolder ||
                            row.safetyHint?.reasonCode ===
                              "managed_game_installation" ? (
                            <Gamepad2
                              className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent-text)]"
                              aria-hidden="true"
                            />
                          ) : (
                            <FileText
                              className="h-3.5 w-3.5 shrink-0"
                              style={{
                                color: row.category
                                  ? FILE_CATEGORY_META[row.category].color
                                  : "#9299AD",
                              }}
                              aria-hidden="true"
                            />
                          )}
                          <div className="min-w-0">
                            <span
                              className={`block truncate ${
                                isSkipped
                                  ? "text-[var(--color-text-secondary)]"
                                  : "font-medium text-[var(--color-text-primary)]"
                              }`}
                            >
                              {row.name}
                            </span>
                            {isFile ? (
                              <span className="block truncate text-[11px] text-[var(--color-text-secondary)]">
                                {isGameFolder && isProtected
                                  ? `Game file · ${safetyStatusLabel}`
                                  : safetyStatusLabel}
                              </span>
                            ) : null}
                          </div>
                        </div>
                      </div>
                    )}
                  </td>

                  {/* Safety / Type cell */}
                  <td className="hidden whitespace-nowrap px-2.5 py-2 text-[11px] text-[var(--color-text-secondary)] sm:table-cell">
                    {row.kind === "directory" ? (
                      <div className="flex flex-col items-start gap-0.5">
                        {isProtected ? (
                          <span className="inline-flex items-center gap-1 font-medium text-[var(--color-text-secondary)]">
                            <Lock className="h-3 w-3 shrink-0" aria-hidden="true" />
                            <span>Protected</span>
                          </span>
                        ) : isLiveEligible ? (
                          <span className="text-[var(--color-text-primary)]">
                            {liveSafety?.reasonCode === "standalone_portable_app"
                              ? "Standalone app"
                              : "User folder"}
                          </span>
                        ) : (
                          <span>Folder</span>
                        )}
                      </div>
                    ) : row.kind === "skipped_entry" ? (
                      <Badge variant="warning">
                        {formatSkipReasonBadge(row.skipReason)}
                      </Badge>
                    ) : row.kind === "remaining_files_aggregate" ? (
                      "Smaller files"
                    ) : (
                      <div className="flex flex-col items-start gap-0.5">
                        {isProtected ? (
                          <span className="inline-flex items-center gap-1 font-medium text-[var(--color-text-secondary)]">
                            <Lock className="h-3 w-3 shrink-0" aria-hidden="true" />
                            <span>Protected</span>
                          </span>
                        ) : isChecking ? (
                          <span className="text-[var(--color-text-muted)]">
                            Checking…
                          </span>
                        ) : isLiveEligible ? (
                          <span className="text-[var(--color-text-primary)]">
                            {liveSafety?.safetyClass ===
                            "recognized_temporary_file"
                              ? "Temporary file"
                              : "User file"}
                          </span>
                        ) : (
                          <span className="text-[var(--color-warning)]">
                            Check required
                          </span>
                        )}
                        {row.category ? (
                          <span className="text-[10px] text-[var(--color-text-muted)]">
                            {FILE_CATEGORY_META[row.category].shortLabel}
                            {row.extension ? ` (.${row.extension})` : ""}
                          </span>
                        ) : null}
                      </div>
                    )}
                  </td>

                  {/* Items cell */}
                  <td className="hidden whitespace-nowrap px-2.5 py-2 text-right text-[11px] text-[var(--color-text-secondary)] md:table-cell">
                    {row.kind === "directory"
                      ? `${row.filesCount.toLocaleString()} files · ${row.foldersCount.toLocaleString()} dirs`
                      : row.kind === "remaining_files_aggregate"
                        ? `${row.filesCount.toLocaleString()} files`
                        : row.kind === "file"
                          ? "1 file"
                          : "—"}
                  </td>

                  {/* Estimated on-disk size cell */}
                  <td
                    title={folderShareTitle}
                    className="selectable whitespace-nowrap px-3 py-2 text-right"
                  >
                    {row.allocatedBytes !== null ? (
                      <div className="inline-flex min-w-[96px] flex-col items-end gap-1">
                        <span className="font-semibold text-[var(--color-text-primary)]">
                          {formatBytes(row.allocatedBytes, unitSystem)}
                        </span>
                        <span className="h-1.5 w-20 overflow-hidden rounded-full bg-[var(--color-bg-elevated)]">
                          <span
                            className="block h-full rounded-full bg-[var(--color-accent)]"
                            style={{ width: `${Math.max(barPct, 2)}%` }}
                          />
                        </span>
                      </div>
                    ) : (
                      <span className="font-medium text-[var(--color-warning)]">
                        Not scanned
                      </span>
                    )}
                  </td>

                  {/* Logical file size cell */}
                  <td className="selectable hidden whitespace-nowrap px-3 py-2 text-right text-[11px] text-[var(--color-text-secondary)] lg:table-cell">
                    {row.logicalBytes !== null
                      ? formatBytes(row.logicalBytes, unitSystem)
                      : "—"}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-[var(--color-text-secondary)] tabular-nums">
        <span>
          Showing {rangeStart.toLocaleString()}–{rangeEnd.toLocaleString()} of{" "}
          {totalAvailable.toLocaleString()} items in this directory (Click file
          for details &middot; Right-click for actions &middot; Arrow keys
          navigate &middot; Enter opens folder &middot; Backspace goes up)
        </span>

        <div className="flex flex-wrap items-center gap-2">
          {windowOffset > 0 ? (
            <Button
              variant="secondary"
              size="sm"
              disabled={anyPagingBusy}
              onClick={onLoadEarlier}
            >
              {isLoadingEarlier
                ? "Loading…"
                : `Show earlier (${windowOffset.toLocaleString()} above)`}
            </Button>
          ) : null}

          {remainingBelow > 0 ? (
            <Button
              variant="secondary"
              size="sm"
              disabled={anyPagingBusy}
              onClick={onLoadMore}
            >
              {isLoadingMore
                ? "Loading…"
                : `Show more (${remainingBelow.toLocaleString()} remaining)`}
            </Button>
          ) : null}
        </div>
      </div>
    </div>
  );
}
