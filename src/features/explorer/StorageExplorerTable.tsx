import { useEffect, useRef, useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  ArrowUpDown,
  ChevronRight,
  FileText,
  Folder,
  Gamepad2,
  Layers,
  ShieldAlert,
  Trash2,
} from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import { Button } from "../../components/ui/Button";
import { EmptyState } from "../../components/ui/EmptyState";
import { formatBytes, formatExactBytes } from "../../services/format/bytes";
import {
  type ExplorerItemRow,
  type ExplorerSortField,
  FILE_CATEGORY_META,
  type SortDirection,
} from "../../types/explorer";
import type { SkipReason } from "../../types/scan";
import type { UnitSystem } from "../../types/settings";
import {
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
  readonly onOpenDirectory: (dirId: number) => void;
  readonly onSortChange: (field: ExplorerSortField) => void;
  readonly onHighlightKey: (key: string | null) => void;
  readonly onLoadMore: () => void;
  readonly onLoadEarlier: () => void;
  readonly onToggleFileSelection?:
    | ((file: ManualFileSelectionItem) => void)
    | undefined;
  readonly onSelectFileRange?:
    | ((
        visibleFiles: readonly ManualFileSelectionItem[],
        targetFile: ManualFileSelectionItem,
      ) => void)
    | undefined;
  readonly onClearFileSelection?: (() => void) | undefined;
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
  onOpenDirectory,
  onSortChange,
  onHighlightKey,
  onLoadMore,
  onLoadEarlier,
  onToggleFileSelection,
  onSelectFileRange,
  onClearFileSelection,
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

  // Restore keyboard focus to the first row when keyboard folder navigation loads a new directory
  useEffect(() => {
    setFocusedIndex(0);
    if (pendingKeyboardFocusResetRef.current && items.length > 0) {
      pendingKeyboardFocusResetRef.current = false;
      rowRefs.current[0]?.focus();
    }
  }, [currentDirId, items.length]);

  // Scroll and focus a specific table row once per treemap file-tile click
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

  const canSelectFiles = Boolean(
    currentPath && (onToggleFileSelection || onOpenFileContextMenu),
  );
  const visibleFileItems: ManualFileSelectionItem[] = currentPath
    ? items
        .filter((r) => r.kind === "file")
        .map((r) => ({
          path: joinWinPath(currentPath, r.name),
          name: r.name,
          estimatedBytes: r.allocatedBytes ?? r.logicalBytes ?? 0,
        }))
    : [];

  const selectedFilesList = selectedFilesByKey
    ? Object.values(selectedFilesByKey)
    : [];
  const selectedTotalBytes = selectedFilesList.reduce(
    (sum, f) => sum + f.estimatedBytes,
    0,
  );

  return (
    <div className="space-y-2.5">
      {selectedFilesList.length > 0 ? (
        <div
          role="region"
          aria-label="Selected files in Explorer"
          className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-accent)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs"
        >
          <div className="text-[var(--color-text-primary)]">
            Selected:{" "}
            <strong className="font-mono">{selectedFilesList.length}</strong>{" "}
            {selectedFilesList.length === 1 ? "file" : "files"} ·{" "}
            <strong className="font-mono tabular-nums">
              {formatBytes(selectedTotalBytes, unitSystem)}
            </strong>{" "}
            <span className="text-[11px] text-[var(--color-text-secondary)]">
              estimated (right-click any selected file for menu)
            </span>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {onClearFileSelection ? (
              <Button
                variant="ghost"
                size="sm"
                onClick={onClearFileSelection}
              >
                Clear selection
              </Button>
            ) : null}
            {onRequestDeleteSelectedFiles ? (
              <Button
                variant="primary"
                size="sm"
                onClick={onRequestDeleteSelectedFiles}
                icon={<Trash2 className="h-3.5 w-3.5" aria-hidden="true" />}
              >
                Delete permanently…
              </Button>
            ) : null}
          </div>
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
              <th scope="col" className="hidden px-2.5 py-2 font-medium sm:table-cell">
                Type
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
                aria-sort={ariaSortFor("estimated_bytes", sortField, sortDirection)}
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
                aria-sort={ariaSortFor("logical_bytes", sortField, sortDirection)}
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
              const fileTarget: ManualFileSelectionItem | null =
                isFile && currentPath
                  ? {
                      path: joinWinPath(currentPath, row.name),
                      name: row.name,
                      estimatedBytes:
                        row.allocatedBytes ?? row.logicalBytes ?? 0,
                    }
                  : null;
              const filePathKey = fileTarget
                ? normalizeWinPathKey(fileTarget.path)
                : "";
              const isFileSelected = Boolean(
                filePathKey && selectedFilesByKey?.[filePathKey],
              );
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
                } else if (
                  ev.key === " " &&
                  fileTarget !== null &&
                  onToggleFileSelection
                ) {
                  ev.preventDefault();
                  onToggleFileSelection(fileTarget);
                } else if (
                  ev.key === "Delete" &&
                  onRequestDeleteSelectedFiles &&
                  selectedFilesList.length > 0
                ) {
                  ev.preventDefault();
                  onRequestDeleteSelectedFiles();
                } else if (
                  (ev.key === "ContextMenu" ||
                    (ev.shiftKey && ev.key === "F10")) &&
                  fileTarget !== null &&
                  onOpenFileContextMenu
                ) {
                  ev.preventDefault();
                  const rect = ev.currentTarget.getBoundingClientRect();
                  onOpenFileContextMenu(
                    rect.left + 28,
                    rect.bottom + 4,
                    fileTarget,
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
                  data-selected={isFileSelected ? "true" : undefined}
                  onMouseEnter={() => onHighlightKey(row.key)}
                  onMouseLeave={() => onHighlightKey(null)}
                  onClick={(ev) => {
                    if (!fileTarget) {
                      return;
                    }
                    if (ev.shiftKey && onSelectFileRange) {
                      ev.preventDefault();
                      onSelectFileRange(visibleFileItems, fileTarget);
                    } else if (
                      (ev.ctrlKey || ev.metaKey) &&
                      onToggleFileSelection
                    ) {
                      ev.preventDefault();
                      onToggleFileSelection(fileTarget);
                    }
                  }}
                  onContextMenu={(ev) => {
                    if (!fileTarget || !onOpenFileContextMenu) {
                      return;
                    }
                    ev.preventDefault();
                    onOpenFileContextMenu(ev.clientX, ev.clientY, fileTarget);
                  }}
                  className={`transition-colors ${
                    isFileSelected
                      ? "bg-[var(--color-accent-soft)] ring-1 ring-inset ring-[var(--color-border-accent)]"
                      : isHighlighted
                        ? "bg-[var(--color-accent-soft)]/75 ring-1 ring-inset ring-[var(--color-border-accent)]"
                        : "hover:bg-[var(--color-bg-elevated)]/70"
                  }`}
                >
                  {/* Name cell */}
                  <td className="max-w-[280px] px-3 py-2">
                    {isDirectory && row.dirId !== null ? (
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
                        onClick={() => onOpenDirectory(row.dirId!)}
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
                    ) : (
                      <div className="flex min-w-0 items-center gap-2">
                        {canSelectFiles && fileTarget && onToggleFileSelection ? (
                          <input
                            type="checkbox"
                            checked={isFileSelected}
                            onClick={(ev) => ev.stopPropagation()}
                            onChange={() => onToggleFileSelection(fileTarget)}
                            aria-label={`Select ${row.name} (${fileTarget.path})`}
                            className="h-3.5 w-3.5 shrink-0 cursor-pointer accent-[var(--color-accent)]"
                          />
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
                          ) : isGameFolder ? (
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
                            {isGameFolder && isFile ? (
                              <span className="block text-[11px] text-[var(--color-text-secondary)]">
                                Game file
                              </span>
                            ) : null}
                          </div>
                        </div>
                      </div>
                    )}
                  </td>

                  {/* Type cell */}
                  <td className="hidden whitespace-nowrap px-2.5 py-2 text-[11px] text-[var(--color-text-secondary)] sm:table-cell">
                    {row.kind === "directory" ? (
                      "Folder"
                    ) : row.kind === "skipped_entry" ? (
                      <Badge variant="warning">
                        {formatSkipReasonBadge(row.skipReason)}
                      </Badge>
                    ) : row.kind === "remaining_files_aggregate" ? (
                      "Smaller files"
                    ) : row.category ? (
                      <span>
                        {FILE_CATEGORY_META[row.category].shortLabel}
                        {row.extension ? ` (.${row.extension})` : ""}
                      </span>
                    ) : (
                      "File"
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
          {totalAvailable.toLocaleString()} items in this directory (Right-click file for actions · Arrow keys navigate · Enter opens folder · Backspace goes up)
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
