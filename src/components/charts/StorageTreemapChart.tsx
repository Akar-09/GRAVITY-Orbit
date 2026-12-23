import { useEffect, useMemo, useRef } from "react";
import * as echarts from "echarts/core";
import { TreemapChart, type TreemapSeriesOption } from "echarts/charts";
import { TooltipComponent, type TooltipComponentOption } from "echarts/components";
import { SVGRenderer } from "echarts/renderers";
import { Info, LayoutGrid } from "lucide-react";
import {
  formatBytes,
  formatExactBytes,
  formatPercent,
} from "../../services/format/bytes";
import { FILE_CATEGORY_META, type TreemapTile } from "../../types/explorer";
import type { UnitSystem } from "../../types/settings";
import {
  joinWinPath,
  type ManualFileSelectionItem,
} from "../../features/cleanup/manualDeleteStore";
import { EmptyState } from "../ui/EmptyState";

echarts.use([TreemapChart, TooltipComponent, SVGRenderer]);

type StorageTreemapOption = echarts.ComposeOption<
  TreemapSeriesOption | TooltipComponentOption
>;

const SERIES_ID = "gravity-storage-treemap";

const DIRECTORY_PALETTE = [
  "#6B5CE7",
  "#536DFE",
  "#3F7CAC",
  "#3A8E7F",
  "#7A5EA8",
  "#4B648A",
] as const;

interface TreemapDatum {
  readonly id: string;
  readonly tileKey: string;
  readonly name: string;
  readonly value: number;
  readonly cursor: "pointer" | "default";
  readonly itemStyle: {
    readonly color: string;
    readonly borderColor: string;
    readonly borderWidth: number;
  };
}

function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function chooseTileColor(tile: TreemapTile, index: number): string {
  if (tile.isMapOnlyAggregate || tile.kind === "remaining_files_aggregate") {
    return "#364A6E";
  }
  if (tile.category !== null) {
    return FILE_CATEGORY_META[tile.category].color;
  }
  if (tile.kind === "directory") {
    return DIRECTORY_PALETTE[index % DIRECTORY_PALETTE.length]!;
  }
  return "#5E6B87";
}

function buildSeriesData(
  tiles: readonly TreemapTile[],
  highlightedKey: string | null,
): TreemapDatum[] {
  return tiles.map((tile, idx) => {
    const isHighlighted =
      !tile.isMapOnlyAggregate && highlightedKey === tile.key;
    return {
      id: tile.key,
      tileKey: tile.key,
      name: tile.name,
      value: tile.allocatedBytes,
      cursor: tile.isMapOnlyAggregate ? "default" : "pointer",
      itemStyle: {
        color: chooseTileColor(tile, idx),
        borderColor: isHighlighted ? "#F1F0FF" : "#0D111A",
        borderWidth: isHighlighted ? 2.5 : 2,
      },
    };
  });
}

export interface StorageTreemapChartProps {
  readonly currentPath: string;
  readonly tiles: readonly TreemapTile[];
  readonly totalBytes: number;
  readonly highlightedKey: string | null;
  readonly mapNotice: string | null;
  readonly unitSystem: UnitSystem;
  readonly reducedMotion?: boolean;
  readonly onOpenDirectory: (dirId: number) => void;
  readonly onRevealItem: (key: string) => void;
  readonly onSelectMapAggregate: (tileName: string) => void;
  readonly onOpenFileContextMenu?:
    | ((x: number, y: number, file: ManualFileSelectionItem) => void)
    | undefined;
}

export function StorageTreemapChart({
  currentPath,
  tiles,
  totalBytes,
  highlightedKey,
  mapNotice,
  unitSystem,
  reducedMotion = false,
  onOpenDirectory,
  onRevealItem,
  onSelectMapAggregate,
  onOpenFileContextMenu,
}: StorageTreemapChartProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const chartRef = useRef<echarts.ECharts | null>(null);
  const tileMap = useMemo(() => {
    const map = new Map<string, TreemapTile>();
    for (const tile of tiles) {
      map.set(tile.key, tile);
    }
    return map;
  }, [tiles]);

  const tileMapRef = useRef<Map<string, TreemapTile>>(tileMap);
  const highlightedKeyRef = useRef<string | null>(highlightedKey);
  const currentPathRef = useRef<string>(currentPath);
  const callbacksRef = useRef({
    onOpenDirectory,
    onRevealItem,
    onSelectMapAggregate,
    onOpenFileContextMenu,
  });

  useEffect(() => {
    tileMapRef.current = tileMap;
  }, [tileMap]);

  useEffect(() => {
    highlightedKeyRef.current = highlightedKey;
  }, [highlightedKey]);

  useEffect(() => {
    currentPathRef.current = currentPath;
  }, [currentPath]);

  useEffect(() => {
    callbacksRef.current = {
      onOpenDirectory,
      onRevealItem,
      onSelectMapAggregate,
      onOpenFileContextMenu,
    };
  }, [
    onOpenDirectory,
    onRevealItem,
    onSelectMapAggregate,
    onOpenFileContextMenu,
  ]);

  const activateTile = (tile: TreemapTile) => {
    if (tile.isMapOnlyAggregate) {
      callbacksRef.current.onSelectMapAggregate(tile.name);
    } else if (tile.kind === "directory" && tile.dirId !== null) {
      callbacksRef.current.onOpenDirectory(tile.dirId);
    } else {
      callbacksRef.current.onRevealItem(tile.key);
    }
  };

  const hasTiles = tiles.length > 0;

  const baseOption = useMemo<StorageTreemapOption>(() => {
    return {
      animation: !reducedMotion,
      animationDuration: reducedMotion ? 0 : 220,
      animationDurationUpdate: reducedMotion ? 0 : 180,
      tooltip: {
        trigger: "item",
        confine: true,
        backgroundColor: "#1F2738",
        borderColor: "#333F59",
        textStyle: {
          color: "#F1F0FF",
          fontSize: 12,
        },
        formatter: (params: unknown) => {
          const p = params as { data?: { tileKey?: string } };
          const tileKey = p.data?.tileKey;
          const tile = tileKey ? tileMap.get(tileKey) : undefined;
          if (!tile) {
            return `<strong>${escapeHtml(currentPath)}</strong><br/>Estimated on-disk size: ${formatBytes(totalBytes, unitSystem)}`;
          }
          const share =
            totalBytes > 0 ? (tile.allocatedBytes / totalBytes) * 100 : 0;
          const kindLabel = tile.isMapOnlyAggregate
            ? `Map summary · ${tile.filesCount.toLocaleString()} files`
            : tile.kind === "directory"
              ? `Folder · ${tile.filesCount.toLocaleString()} files`
              : tile.kind === "file"
                ? `File${tile.category ? ` (${FILE_CATEGORY_META[tile.category].shortLabel})` : ""}`
                : `${tile.filesCount.toLocaleString()} files`;
          const skipNote =
            tile.skippedCount > 0
              ? `<br/><span style="color:#F5C469;font-size:11px">Contains ${tile.skippedCount.toLocaleString()} skipped path(s)</span>`
              : "";
          const clickHint = tile.isMapOnlyAggregate
            ? `<br/><span style="color:#9299AD;font-size:11px">Informational summary of smaller items</span>`
            : tile.kind === "directory"
              ? `<br/><span style="color:#A294FF;font-size:11px">Click to inspect inside folder</span>`
              : `<br/><span style="color:#A294FF;font-size:11px">Click to reveal in table</span>`;

          return [
            `<strong>${escapeHtml(tile.name)}</strong>`,
            `<span style="color:#9299AD;font-size:11px">${escapeHtml(kindLabel)}</span>`,
            `Estimated on-disk size: <strong>${formatBytes(tile.allocatedBytes, unitSystem)}</strong> (${formatPercent(share, 1)})`,
            `<span style="color:#9299AD;font-size:11px">${formatExactBytes(tile.allocatedBytes)} · Logical: ${formatBytes(tile.logicalBytes, unitSystem)}</span>`,
            skipNote,
            clickHint,
          ]
            .filter(Boolean)
            .join("<br/>");
        },
      },
      series: [
        {
          id: SERIES_ID,
          type: "treemap",
          width: "100%",
          height: "100%",
          roam: false,
          nodeClick: false,
          breadcrumb: { show: false },
          squareRatio: 0.5 * (1 + Math.sqrt(5)),
          visibleMin: 120,
          label: {
            show: true,
            position: "insideTopLeft",
            padding: [6, 8],
            color: "#F1F0FF",
            fontSize: 11,
            fontWeight: 600,
            overflow: "truncate",
            formatter: (params: unknown) => {
              const p = params as { name?: string; value?: number };
              const name = p.name ?? "";
              const val = typeof p.value === "number" ? p.value : 0;
              return `${name}\n${formatBytes(val, unitSystem)}`;
            },
          },
          itemStyle: {
            borderColor: "#0D111A",
            borderWidth: 2,
            gapWidth: 2,
          },
          emphasis: {
            itemStyle: {
              borderColor: "#F1F0FF",
              borderWidth: 2.5,
            },
          },
          data: buildSeriesData(tiles, highlightedKeyRef.current),
        },
      ],
    };
  }, [currentPath, reducedMotion, tileMap, tiles, totalBytes, unitSystem]);

  useEffect(() => {
    const el = containerRef.current;
    if (!el || !hasTiles) {
      return;
    }

    const instance = echarts.init(el, undefined, {
      renderer: "svg",
      width: el.clientWidth || 460,
      height: el.clientHeight || 360,
    });
    chartRef.current = instance;

    instance.on("click", (params: unknown) => {
      const p = params as { data?: { tileKey?: string } };
      const tileKey = p.data?.tileKey;
      const tile = tileKey ? tileMapRef.current.get(tileKey) : undefined;
      if (!tile) {
        return;
      }
      if (tile.isMapOnlyAggregate) {
        callbacksRef.current.onSelectMapAggregate(tile.name);
      } else if (tile.kind === "directory" && tile.dirId !== null) {
        callbacksRef.current.onOpenDirectory(tile.dirId);
      } else {
        callbacksRef.current.onRevealItem(tile.key);
      }
    });

    instance.on("contextmenu", (params: unknown) => {
      const p = params as {
        data?: { tileKey?: string };
        event?: { event?: MouseEvent };
      };
      const tileKey = p.data?.tileKey;
      const tile = tileKey ? tileMapRef.current.get(tileKey) : undefined;
      if (
        !tile ||
        tile.isMapOnlyAggregate ||
        (tile.kind !== "file" && tile.kind !== "directory") ||
        !callbacksRef.current.onOpenFileContextMenu
      ) {
        return;
      }
      const domEv = p.event?.event;
      domEv?.preventDefault?.();
      callbacksRef.current.onOpenFileContextMenu(
        domEv?.clientX ?? 160,
        domEv?.clientY ?? 160,
        {
          path: joinWinPath(currentPathRef.current, tile.name),
          name: tile.name,
          entryKind: tile.kind === "directory" ? "directory" : "file",
          estimatedBytes: tile.allocatedBytes,
        },
      );
    });

    let observer: ResizeObserver | undefined;
    if (typeof ResizeObserver !== "undefined") {
      observer = new ResizeObserver(() => {
        if (el.clientWidth > 0 && el.clientHeight > 0) {
          instance.resize({ width: el.clientWidth, height: el.clientHeight });
        }
      });
      observer.observe(el);
    }

    return () => {
      observer?.disconnect();
      instance.dispose();
      chartRef.current = null;
    };
  }, [hasTiles]);

  useEffect(() => {
    if (hasTiles) {
      chartRef.current?.setOption(baseOption, true);
    }
  }, [baseOption, hasTiles]);

  useEffect(() => {
    if (!hasTiles || !chartRef.current) {
      return;
    }
    chartRef.current.setOption({
      animation: false,
      series: [
        {
          id: SERIES_ID,
          data: buildSeriesData(tiles, highlightedKey),
        },
      ],
    });
  }, [hasTiles, highlightedKey, tiles]);

  if (!hasTiles) {
    return (
      <EmptyState
        icon={<LayoutGrid className="h-4 w-4" />}
        title="No non-zero items to map in this view"
        description="This folder contains only zero-byte files, skipped paths, or no files matching the active file-type filter."
      />
    );
  }

  const topSummary = tiles
    .slice(0, 3)
    .map((t) => `${t.name} (${formatBytes(t.allocatedBytes, unitSystem)})`)
    .join(", ");

  return (
    <div className="space-y-2">
      <p className="sr-only">
        Storage map for {currentPath}. Largest items by estimated on-disk size:{" "}
        {topSummary}.
      </p>
      {/* Assistive & programmatic tile controls sharing exact click behavior with SVG tiles */}
      <div role="group" aria-label="Storage map tiles" className="sr-only">
        {tiles.map((tile) => (
          <button
            key={tile.key}
            type="button"
            tabIndex={-1}
            onClick={() => activateTile(tile)}
          >
            Map tile: {tile.name} ({formatBytes(tile.allocatedBytes, unitSystem)})
          </button>
        ))}
      </div>

      <div
        ref={containerRef}
        aria-hidden="true"
        className="h-[340px] w-full overflow-hidden rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[#121729] xl:h-[410px]"
      />

      {mapNotice ? (
        <div
          role="status"
          className="flex items-center gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-2.5 py-1.5 text-[11px] text-[var(--color-text-secondary)]"
        >
          <Info className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent)]" aria-hidden="true" />
          <span>{mapNotice}</span>
        </div>
      ) : null}

      <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-[var(--color-text-secondary)]">
        <span>Click any folder block to drill inside · Right-click any eligible file or folder for actions</span>
        <span className="font-mono">Estimated on-disk size</span>
      </div>
    </div>
  );
}
