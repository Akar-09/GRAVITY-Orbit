import { useEffect, useRef, useState } from "react";
import {
  ArrowUp,
  ChevronRight,
  FileText,
  Folder,
  Info,
  Layers,
  ShieldAlert,
} from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import { Button } from "../../components/ui/Button";
import { EmptyState } from "../../components/ui/EmptyState";
import {
  formatBytes,
  formatSignedBytes,
  formatSignedExactBytes,
} from "../../services/format/bytes";
import type {
  DetectiveDiffRow,
  DetectiveDiffSortField,
  DetectiveFolderInspectorResponse,
  DiffChangeKind,
  DiffConfidence,
} from "../../types/detective";
import { FILE_CATEGORY_META } from "../../types/explorer";
import type { UnitSystem } from "../../types/settings";
import {
  joinWinPath,
  type ManualFileSelectionItem,
} from "../cleanup/manualDeleteStore";

export interface DetectiveDiffTableProps {
  readonly inspector: DetectiveFolderInspectorResponse;
  readonly mountPoint?: string | undefined;
  readonly items: readonly DetectiveDiffRow[];
  readonly windowOffset: number;
  readonly sortField: DetectiveDiffSortField;
  readonly isLoading: boolean;
  readonly isLoadingMore: boolean;
  readonly renamePolicyNote: string;
  readonly unitSystem: UnitSystem;
  readonly onNavigateFolder: (relativePath: string) => void;
  readonly onSortChange: (sortField: DetectiveDiffSortField) => void;
  readonly onLoadMore: () => void;
  readonly onOpenFileContextMenu?:
    | ((x: number, y: number, file: ManualFileSelectionItem) => void)
    | undefined;
}

const SORT_OPTIONS: readonly {
  readonly id: DetectiveDiffSortField;
  readonly label: string;
}[] = [
  { id: "abs_delta_desc", label: "Largest Change |Δ|" },
  { id: "growth_desc", label: "Largest Growth (+)" },
  { id: "shrinkage_asc", label: "Largest Shrinkage (-)" },
  { id: "name_asc", label: "Name A–Z" },
];

function describeRowStatus(
  changeKind: DiffChangeKind,
  confidence: DiffConfidence,
): {
  readonly label: string;
  readonly variant: "positive" | "negative" | "warning" | "accent" | "neutral";
} {
  if (confidence === "uncertain_coverage_changed") {
    return { label: "Uncertain · Coverage Changed", variant: "warning" };
  }
  if (changeKind === "uncertain_grouped_membership") {
    return { label: "Uncertain · Grouped Files", variant: "warning" };
  }
  if (changeKind === "grouped_remainder_changed") {
    return { label: "Grouped >200 Remainder", variant: "neutral" };
  }
  switch (changeKind) {
    case "added":
      return {
        label:
          confidence === "partial_coverage"
            ? "Added · Partial Coverage"
            : "Added",
        variant: "accent",
      };
    case "removed":
      return { label: "Removed", variant: "positive" };
    case "grew":
      return {
        label:
          confidence === "partial_coverage"
            ? "Grew · Partial Coverage"
            : "Grew",
        variant: "negative",
      };
    case "shrank":
      return {
        label:
          confidence === "partial_coverage"
            ? "Shrank · Partial Coverage"
            : "Shrank",
        variant: "positive",
      };
    case "coverage_changed":
      return { label: "Uncertain · Coverage Changed", variant: "warning" };
  }
}

export function DetectiveDiffTable({
  inspector,
  mountPoint,
  items,
  windowOffset,
  sortField,
  isLoading,
  isLoadingMore,
  renamePolicyNote,
  unitSystem,
  onNavigateFolder,
  onSortChange,
  onLoadMore,
  onOpenFileContextMenu,
}: DetectiveDiffTableProps) {
  const rowRefs = useRef<Array<HTMLElement | null>>([]);
  const pendingKeyboardFocusResetRef = useRef(false);
  const [focusedIndex, setFocusedIndex] = useState(0);

  rowRefs.current.length = items.length;

  useEffect(() => {
    setFocusedIndex(0);
    if (pendingKeyboardFocusResetRef.current && items.length > 0) {
      pendingKeyboardFocusResetRef.current = false;
      rowRefs.current[0]?.focus();
    }
  }, [inspector.currentRelativePath, items.length]);

  const activeFocusedIndex =
    items.length === 0 ? 0 : Math.min(focusedIndex, items.length - 1);

  const moveFocus = (next: number) => {
    const clamped = Math.max(0, Math.min(items.length - 1, next));
    setFocusedIndex(clamped);
    rowRefs.current[clamped]?.focus();
  };

  const rangeStart = items.length > 0 ? windowOffset + 1 : 0;
  const rangeEnd = windowOffset + items.length;
  const remaining = Math.max(0, inspector.totalChangedItems - rangeEnd);

  return (
    <div className="space-y-3">
      {/* Breadcrumb & Current Folder Bar */}
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs">
        <div className="flex flex-wrap items-center gap-2">
          <Button
            variant="secondary"
            size="sm"
            disabled={inspector.parentRelativePath === null || isLoading}
            onClick={() => {
              if (inspector.parentRelativePath !== null) {
                onNavigateFolder(inspector.parentRelativePath);
              }
            }}
            icon={<ArrowUp className="h-3.5 w-3.5" aria-hidden="true" />}
          >
            Up
          </Button>

          <nav aria-label="Diff folder breadcrumbs">
            <ol className="flex flex-wrap items-center gap-1">
              {inspector.breadcrumbs.map((seg, idx) => {
                const isLast = idx === inspector.breadcrumbs.length - 1;
                return (
                  <li
                    key={seg.relativePath || "__root__"}
                    className="inline-flex items-center gap-1"
                  >
                    {idx > 0 ? (
                      <ChevronRight
                        className="h-3 w-3 text-[var(--color-text-muted)]"
                        aria-hidden="true"
                      />
                    ) : null}
                    {isLast ? (
                      <span
                        aria-current="location"
                        className="rounded bg-[var(--color-accent-soft)] px-2 py-0.5 font-mono font-semibold text-[var(--color-text-primary)]"
                      >
                        {seg.label}
                      </span>
                    ) : (
                      <button
                        type="button"
                        disabled={isLoading}
                        onClick={() => onNavigateFolder(seg.relativePath)}
                        className="rounded px-1.5 py-0.5 font-mono text-[var(--color-text-secondary)] hover:bg-[var(--color-bg-hover)] hover:text-[var(--color-text-primary)]"
                      >
                        {seg.label}
                      </button>
                    )}
                  </li>
                );
              })}
            </ol>
          </nav>
        </div>

        <div className="flex flex-wrap items-center gap-2 tabular-nums text-[11px] text-[var(--color-text-secondary)]">
          <span>
            Folder delta:{" "}
            <strong className="text-[var(--color-text-primary)]">
              {formatSignedBytes(inspector.allocatedDeltaBytes, unitSystem)}
            </strong>
          </span>
          {inspector.folderConfidenceNote ? (
            <Badge variant="warning">
              {inspector.folderConfidence === "uncertain_grouped_files"
                ? "Top-200 File Cap Active"
                : "Coverage Notice"}
            </Badge>
          ) : null}
        </div>
      </div>

      {inspector.folderConfidenceNote ? (
        <div
          role="status"
          className="flex items-start gap-2 rounded-[var(--radius-sm)] border border-[#F5C469]/40 bg-[var(--color-warning-soft)] px-3 py-2 text-xs text-[var(--color-text-primary)]"
        >
          <Info
            className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-warning)]"
            aria-hidden="true"
          />
          <span>{inspector.folderConfidenceNote}</span>
        </div>
      ) : null}

      {/* Sort Controls */}
      <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
        <div
          role="group"
          aria-label="Sort changed entries"
          className="inline-flex flex-wrap gap-1 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] p-0.5"
        >
          {SORT_OPTIONS.map((opt) => {
            const active = sortField === opt.id;
            return (
              <button
                key={opt.id}
                type="button"
                aria-pressed={active}
                disabled={isLoading}
                onClick={() => onSortChange(opt.id)}
                className={`rounded px-2.5 py-1 text-[11px] font-medium transition-colors ${
                  active
                    ? "bg-[var(--color-accent)] font-semibold text-[var(--color-accent-ink)]"
                    : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                }`}
              >
                {opt.label}
              </button>
            );
          })}
        </div>

        <span className="tabular-nums text-[11px] text-[var(--color-text-secondary)]">
          {inspector.unchangedItemsHidden.toLocaleString()} unchanged item(s) hidden
        </span>
      </div>

      {/* Changed Rows Table */}
      {items.length === 0 ? (
        <EmptyState
          icon={<Layers className="h-4 w-4" />}
          title="No changed entries inside this folder"
          description="All scanned subfolders and direct files in this directory had identical sizes across both snapshots."
        />
      ) : (
        <div className="max-h-[420px] overflow-auto rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)]">
          <table
            aria-label="Snapshot folder and file differences"
            className="w-full border-collapse text-left text-xs tabular-nums"
          >
            <thead className="sticky top-0 z-10 border-b border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] text-[11px] text-[var(--color-text-secondary)]">
              <tr>
                <th scope="col" className="px-3 py-2 font-medium">
                  Entry ({inspector.displayPath})
                </th>
                <th scope="col" className="px-2.5 py-2 font-medium">
                  Evidence &amp; Claim
                </th>
                <th
                  scope="col"
                  className="hidden px-2.5 py-2 text-right font-medium md:table-cell"
                >
                  Baseline
                </th>
                <th
                  scope="col"
                  className="hidden px-2.5 py-2 text-right font-medium md:table-cell"
                >
                  Newer
                </th>
                <th scope="col" className="px-3 py-2 text-right font-medium">
                  Estimated on-disk Δ
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-[var(--color-border-subtle)]">
              {items.map((row, index) => {
                const status = describeRowStatus(row.changeKind, row.confidence);
                const canDrill =
                  row.kind === "directory" && row.relativePath !== null;
                const isTabStop = index === activeFocusedIndex;

                const onKeyDown = (ev: React.KeyboardEvent<HTMLElement>) => {
                  if (ev.key === "ArrowDown") {
                    ev.preventDefault();
                    moveFocus(index + 1);
                  } else if (ev.key === "ArrowUp" && !ev.altKey) {
                    ev.preventDefault();
                    moveFocus(index - 1);
                  } else if (ev.key === "Home") {
                    ev.preventDefault();
                    moveFocus(0);
                  } else if (ev.key === "End") {
                    ev.preventDefault();
                    moveFocus(items.length - 1);
                  } else if (
                    !isLoading &&
                    !ev.altKey &&
                    !ev.ctrlKey &&
                    !ev.metaKey &&
                    !ev.shiftKey &&
                    (ev.key === "Enter" || ev.key === " ") &&
                    canDrill &&
                    row.relativePath !== null
                  ) {
                    ev.preventDefault();
                    pendingKeyboardFocusResetRef.current = true;
                    onNavigateFolder(row.relativePath);
                  } else if (
                    !isLoading &&
                    !ev.altKey &&
                    !ev.ctrlKey &&
                    !ev.metaKey &&
                    !ev.shiftKey &&
                    ev.key === "ArrowRight" &&
                    canDrill &&
                    row.relativePath !== null
                  ) {
                    ev.preventDefault();
                    pendingKeyboardFocusResetRef.current = true;
                    onNavigateFolder(row.relativePath);
                  } else if (
                    !isLoading &&
                    !ev.ctrlKey &&
                    !ev.metaKey &&
                    !ev.shiftKey &&
                    ((ev.key === "Backspace" && !ev.altKey) ||
                      (ev.altKey && ev.key === "ArrowUp")) &&
                    inspector.parentRelativePath !== null
                  ) {
                    ev.preventDefault();
                    pendingKeyboardFocusResetRef.current = true;
                    onNavigateFolder(inspector.parentRelativePath);
                  }
                };

                const fileTarget: ManualFileSelectionItem | null =
                  row.kind === "file" &&
                  row.changeKind !== "removed" &&
                  row.relativePath !== null &&
                  mountPoint
                    ? {
                        path: joinWinPath(mountPoint, row.relativePath),
                        name: row.name,
                        estimatedBytes: row.toAllocatedBytes ?? 0,
                      }
                    : null;

                return (
                  <tr
                    key={row.key}
                    onContextMenu={(ev) => {
                      if (!fileTarget || !onOpenFileContextMenu) {
                        return;
                      }
                      ev.preventDefault();
                      onOpenFileContextMenu(ev.clientX, ev.clientY, fileTarget);
                    }}
                    className="hover:bg-[var(--color-bg-hover)]"
                  >
                    <td className="max-w-[300px] px-3 py-2">
                      {canDrill && row.relativePath !== null ? (
                        <button
                          ref={(el) => {
                            rowRefs.current[index] = el;
                          }}
                          type="button"
                          tabIndex={isTabStop ? 0 : -1}
                          disabled={isLoading}
                          onFocus={() => setFocusedIndex(index)}
                          onKeyDown={onKeyDown}
                          onClick={() => onNavigateFolder(row.relativePath!)}
                          className="group flex w-full min-w-0 items-center gap-2 rounded px-1 py-0.5 text-left font-medium text-[var(--color-text-primary)] hover:text-[var(--color-accent)]"
                        >
                          <Folder
                            className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent)]"
                            aria-hidden="true"
                          />
                          <span className="truncate">{row.name}</span>
                          <ChevronRight
                            className="ml-auto h-3.5 w-3.5 shrink-0 opacity-60 group-hover:translate-x-0.5 group-hover:opacity-100"
                            aria-hidden="true"
                          />
                        </button>
                      ) : (
                        <div
                          ref={(el) => {
                            rowRefs.current[index] = el;
                          }}
                          tabIndex={isTabStop ? 0 : -1}
                          onFocus={() => setFocusedIndex(index)}
                          onKeyDown={onKeyDown}
                          className="selectable flex min-w-0 items-center gap-2 rounded px-1 py-0.5 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--color-accent)]"
                        >
                          {row.confidence === "uncertain_coverage_changed" ? (
                            <ShieldAlert
                              className="h-3.5 w-3.5 shrink-0 text-[var(--color-warning)]"
                              aria-hidden="true"
                            />
                          ) : row.kind === "grouped_remainder" ? (
                            <Layers
                              className="h-3.5 w-3.5 shrink-0 text-[var(--color-text-secondary)]"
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
                          <span className="truncate text-[var(--color-text-primary)]">
                            {row.name}
                          </span>
                        </div>
                      )}
                      {row.evidenceNote ? (
                        <p className="mt-0.5 pl-6 text-[10px] leading-snug text-[var(--color-text-secondary)]">
                          {row.evidenceNote}
                        </p>
                      ) : null}
                    </td>

                    <td className="px-2.5 py-2 align-top">
                      <Badge variant={status.variant}>{status.label}</Badge>
                    </td>

                    <td className="hidden px-2.5 py-2 text-right align-top text-[var(--color-text-secondary)] md:table-cell">
                      {row.fromAllocatedBytes !== null
                        ? formatBytes(row.fromAllocatedBytes, unitSystem)
                        : "Uncertain / Not scanned"}
                    </td>

                    <td className="hidden px-2.5 py-2 text-right align-top text-[var(--color-text-secondary)] md:table-cell">
                      {row.toAllocatedBytes !== null
                        ? formatBytes(row.toAllocatedBytes, unitSystem)
                        : "Uncertain / Not scanned"}
                    </td>

                    <td
                      title={formatSignedExactBytes(row.allocatedDeltaBytes)}
                      className={`px-3 py-2 text-right align-top font-semibold ${
                        row.confidence !== "verified" &&
                        row.confidence !== "partial_coverage"
                          ? "text-[var(--color-warning)]"
                          : row.allocatedDeltaBytes > 0
                            ? "text-[var(--color-negative)]"
                            : row.allocatedDeltaBytes < 0
                              ? "text-[var(--color-positive)]"
                              : "text-[var(--color-text-secondary)]"
                      }`}
                    >
                      {formatSignedBytes(row.allocatedDeltaBytes, unitSystem)}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}

      {/* Paging + Rename Policy Disclosure */}
      <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-[var(--color-text-secondary)]">
        <span>
          {items.length > 0 ? (
            <>
              Showing <strong>{rangeStart}</strong>–<strong>{rangeEnd}</strong>{" "}
              of <strong>{inspector.totalChangedItems}</strong> changed item(s)
            </>
          ) : (
            "0 changed items"
          )}
        </span>

        {remaining > 0 ? (
          <Button
            variant="secondary"
            size="sm"
            disabled={isLoading || isLoadingMore}
            onClick={onLoadMore}
          >
            {isLoadingMore
              ? "Loading…"
              : `Show more (${remaining.toLocaleString()} remaining)`}
          </Button>
        ) : null}
      </div>

      <p className="selectable text-[11px] leading-relaxed text-[var(--color-text-muted)]">
        {renamePolicyNote}
      </p>
    </div>
  );
}
