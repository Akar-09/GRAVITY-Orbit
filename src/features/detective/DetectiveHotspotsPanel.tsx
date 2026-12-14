import { useRef, useState } from "react";
import {
  ChevronRight,
  Folder,
  Layers,
  ShieldAlert,
  TrendingDown,
  TrendingUp,
} from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import { EmptyState } from "../../components/ui/EmptyState";
import {
  formatBytes,
  formatSignedBytes,
  formatSignedExactBytes,
} from "../../services/format/bytes";
import type {
  DiffConfidence,
  FolderHotspotItem,
  SnapshotComparisonOverview,
} from "../../types/detective";
import { FILE_CATEGORY_META } from "../../types/explorer";
import type { UnitSystem } from "../../types/settings";

type HotspotTabId = "growth" | "shrinkage" | "coverage" | "categories";

export interface DetectiveHotspotsPanelProps {
  readonly comparison: SnapshotComparisonOverview;
  readonly unitSystem: UnitSystem;
  readonly onInspectFolder: (relativePath: string) => void;
}

function renderConfidenceBadge(confidence: DiffConfidence) {
  switch (confidence) {
    case "verified":
      return <Badge variant="positive">Verified</Badge>;
    case "partial_coverage":
      return <Badge variant="warning">Partial Coverage</Badge>;
    case "uncertain_grouped_files":
      return <Badge variant="warning">Grouped Files</Badge>;
    case "uncertain_coverage_changed":
      return <Badge variant="warning">Coverage Changed · Uncertain</Badge>;
  }
}

export function DetectiveHotspotsPanel({
  comparison,
  unitSystem,
  onInspectFolder,
}: DetectiveHotspotsPanelProps) {
  const tabRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const [activeTab, setActiveTab] = useState<HotspotTabId>(() => {
    if (comparison.topGrowthFolders.length > 0) {
      return "growth";
    }
    if (comparison.topShrinkageFolders.length > 0) {
      return "shrinkage";
    }
    if (comparison.coverageChangedFolders.length > 0) {
      return "coverage";
    }
    return "growth";
  });

  const tabs: readonly {
    readonly id: HotspotTabId;
    readonly label: string;
    readonly count: number;
  }[] = [
    {
      id: "growth",
      label: "Folders That Grew",
      count: comparison.topGrowthFolders.length,
    },
    {
      id: "shrinkage",
      label: "Folders That Shrank",
      count: comparison.topShrinkageFolders.length,
    },
    {
      id: "coverage",
      label: "Coverage / Uncertain",
      count: comparison.coverageChangedFolders.length,
    },
    {
      id: "categories",
      label: "By File Type",
      count: comparison.categoryDeltas.filter((c) => c.allocatedDeltaBytes !== 0)
        .length,
    },
  ];

  const activeFolders: readonly FolderHotspotItem[] =
    activeTab === "growth"
      ? comparison.topGrowthFolders
      : activeTab === "shrinkage"
        ? comparison.topShrinkageFolders
        : activeTab === "coverage"
          ? comparison.coverageChangedFolders
          : [];

  const maxAbsDelta = activeFolders.reduce((max, item) => {
    const abs = Math.abs(item.allocatedDeltaBytes);
    return abs > max ? abs : max;
  }, 0);

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div
          role="tablist"
          aria-label="Ranked storage change views"
          className="inline-flex flex-wrap gap-1 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] p-1"
        >
          {tabs.map((tab, index) => {
            const selected = activeTab === tab.id;
            const activateAndFocus = (nextIdx: number) => {
              const wrapped = (nextIdx + tabs.length) % tabs.length;
              const nextTab = tabs[wrapped]!;
              setActiveTab(nextTab.id);
              tabRefs.current[wrapped]?.focus();
            };
            return (
              <button
                key={tab.id}
                ref={(el) => {
                  tabRefs.current[index] = el;
                }}
                id={`detective-tab-${tab.id}`}
                type="button"
                role="tab"
                tabIndex={selected ? 0 : -1}
                aria-selected={selected}
                aria-controls={`detective-tabpanel-${tab.id}`}
                onClick={() => setActiveTab(tab.id)}
                onKeyDown={(ev) => {
                  if (ev.key === "ArrowRight") {
                    ev.preventDefault();
                    activateAndFocus(index + 1);
                  } else if (ev.key === "ArrowLeft") {
                    ev.preventDefault();
                    activateAndFocus(index - 1);
                  } else if (ev.key === "Home") {
                    ev.preventDefault();
                    activateAndFocus(0);
                  } else if (ev.key === "End") {
                    ev.preventDefault();
                    activateAndFocus(tabs.length - 1);
                  }
                }}
                className={`inline-flex items-center gap-1.5 rounded px-2.5 py-1 text-xs font-medium transition-colors ${
                  selected
                    ? "bg-[var(--color-accent)] font-semibold text-[var(--color-accent-ink)]"
                    : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                }`}
              >
                <span>{tab.label}</span>
                <span
                  className={`rounded px-1.5 py-0.2 font-mono text-[10px] ${
                    selected
                      ? "bg-[var(--color-accent-ink)]/15 text-[var(--color-accent-ink)]"
                      : "bg-[var(--color-bg-elevated)] text-[var(--color-text-secondary)]"
                  }`}
                >
                  {tab.count}
                </span>
              </button>
            );
          })}
        </div>

        <span className="text-[11px] text-[var(--color-text-secondary)]">
          Ranked by <strong>Estimated on-disk size</strong> · Click a folder to inspect files below
        </span>
      </div>

      <div
        role="tabpanel"
        id={`detective-tabpanel-${activeTab}`}
        aria-labelledby={`detective-tab-${activeTab}`}
      >
      {activeTab === "categories" ? (
        comparison.categoryDeltas.length === 0 ? (
          <EmptyState
            icon={<Layers className="h-4 w-4" />}
            title="No file-type changes detected"
            description="All scanned file categories matched between the two snapshots."
          />
        ) : (
          <div className="grid grid-cols-1 gap-2 tabular-nums md:grid-cols-2">
            {comparison.categoryDeltas.map((cat) => {
              const meta = FILE_CATEGORY_META[cat.category];
              const delta = cat.allocatedDeltaBytes;
              return (
                <div
                  key={cat.category}
                  className="selectable flex items-center justify-between gap-3 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] px-3 py-2 text-xs"
                >
                  <div className="flex min-w-0 items-center gap-2">
                    <span
                      className="h-2.5 w-2.5 shrink-0 rounded-full"
                      style={{ backgroundColor: meta.color }}
                      aria-hidden="true"
                    />
                    <div className="min-w-0">
                      <div className="truncate font-medium text-[var(--color-text-primary)]">
                        {meta.label}
                      </div>
                      <div className="text-[10px] text-[var(--color-text-secondary)]">
                        {formatBytes(cat.fromAllocatedBytes, unitSystem)} →{" "}
                        {formatBytes(cat.toAllocatedBytes, unitSystem)} (
                        {cat.filesCountDelta >= 0
                          ? `+${cat.filesCountDelta.toLocaleString()}`
                          : cat.filesCountDelta.toLocaleString()}{" "}
                        files)
                      </div>
                    </div>
                  </div>
                  <div
                    title={formatSignedExactBytes(delta)}
                    className={`shrink-0 font-semibold ${
                      delta > 0
                        ? "text-[var(--color-negative)]"
                        : delta < 0
                          ? "text-[var(--color-positive)]"
                          : "text-[var(--color-text-secondary)]"
                    }`}
                  >
                    {formatSignedBytes(delta, unitSystem)}
                  </div>
                </div>
              );
            })}
          </div>
        )
      ) : activeFolders.length === 0 ? (
        <EmptyState
          icon={
            activeTab === "growth" ? (
              <TrendingUp className="h-4 w-4" />
            ) : activeTab === "shrinkage" ? (
              <TrendingDown className="h-4 w-4" />
            ) : (
              <ShieldAlert className="h-4 w-4" />
            )
          }
          title={
            activeTab === "growth"
              ? "No scanned folders grew between these snapshots"
              : activeTab === "shrinkage"
                ? "No scanned folders shrank between these snapshots"
                : "No folders changed scan readability between these snapshots"
          }
          description={
            activeTab === "coverage"
              ? "Every directory had consistent scan readability across both snapshots."
              : "Check the other tabs or Difference between measurements above to see how Windows’ figure and the scanned estimate compare."
          }
        />
      ) : (
        <ul className="space-y-2 tabular-nums">
          {activeFolders.map((folder) => {
            const absDelta = Math.abs(folder.allocatedDeltaBytes);
            const barWidthPct =
              maxAbsDelta > 0
                ? Math.min(100, (absDelta / maxAbsDelta) * 100)
                : 0;
            const barColor =
              folder.confidence === "uncertain_coverage_changed"
                ? "bg-[var(--color-warning)]"
                : folder.allocatedDeltaBytes >= 0
                  ? "bg-[var(--color-negative)]"
                  : "bg-[var(--color-positive)]";

            return (
              <li
                key={`${activeTab}:${folder.relativePath}`}
                className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] px-3 py-2"
              >
                <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                  <button
                    type="button"
                    onClick={() => onInspectFolder(folder.relativePath)}
                    className="group flex min-w-0 items-center gap-2 rounded text-left hover:text-[var(--color-accent)]"
                  >
                    {folder.confidence === "uncertain_coverage_changed" ? (
                      <ShieldAlert
                        className="h-3.5 w-3.5 shrink-0 text-[var(--color-warning)]"
                        aria-hidden="true"
                      />
                    ) : (
                      <Folder
                        className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent)]"
                        aria-hidden="true"
                      />
                    )}
                    <span className="truncate font-mono font-medium text-[var(--color-text-primary)] group-hover:text-[var(--color-accent)]">
                      {folder.displayPath}
                    </span>
                    {folder.collapsedFromPath ? (
                      <span className="shrink-0 rounded bg-[var(--color-bg-elevated)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--color-text-secondary)]">
                        via {folder.collapsedFromPath}
                      </span>
                    ) : null}
                    <ChevronRight
                      className="h-3.5 w-3.5 shrink-0 opacity-60 group-hover:translate-x-0.5 group-hover:opacity-100"
                      aria-hidden="true"
                    />
                  </button>

                  <div className="flex flex-wrap items-center gap-2">
                    {renderConfidenceBadge(folder.confidence)}
                    <span
                      title={formatSignedExactBytes(folder.allocatedDeltaBytes)}
                      className={`font-semibold ${
                        folder.confidence === "uncertain_coverage_changed"
                          ? "text-[var(--color-warning)]"
                          : folder.allocatedDeltaBytes > 0
                            ? "text-[var(--color-negative)]"
                            : "text-[var(--color-positive)]"
                      }`}
                    >
                      {formatSignedBytes(folder.allocatedDeltaBytes, unitSystem)}
                    </span>
                  </div>
                </div>

                <div className="mt-1 flex flex-wrap items-center justify-between gap-2 text-[11px] text-[var(--color-text-secondary)]">
                  <span>
                    Estimated on-disk:{" "}
                    {folder.fromAllocatedBytes !== null
                      ? formatBytes(folder.fromAllocatedBytes, unitSystem)
                      : "Not scanned"}{" "}
                    →{" "}
                    {folder.toAllocatedBytes !== null
                      ? formatBytes(folder.toAllocatedBytes, unitSystem)
                      : "Not scanned"}
                  </span>
                  {folder.confidenceNote ? (
                    <span className="text-[var(--color-warning)]">
                      {folder.confidenceNote}
                    </span>
                  ) : (
                    <span>
                      Files:{" "}
                      {folder.filesCountDelta >= 0
                        ? `+${folder.filesCountDelta.toLocaleString()}`
                        : folder.filesCountDelta.toLocaleString()}
                    </span>
                  )}
                </div>

                <div className="mt-1.5 h-1 w-full overflow-hidden rounded-full bg-[var(--color-bg-subtle)]">
                  <div
                    className={`h-full rounded-full ${barColor}`}
                    style={{ width: `${Math.max(barWidthPct, 1)}%` }}
                  />
                </div>
              </li>
            );
          })}
        </ul>
      )}
      </div>
    </div>
  );
}
