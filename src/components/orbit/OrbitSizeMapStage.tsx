import { useEffect, useMemo, useRef } from "react";
import * as echarts from "echarts/core";
import { TreemapChart, type TreemapSeriesOption } from "echarts/charts";
import {
  TooltipComponent,
  type TooltipComponentOption,
} from "echarts/components";
import { SVGRenderer } from "echarts/renderers";
import { formatBytes, formatBytesCompact } from "../../services/format/bytes";
import type { RootEntrySummary } from "../../types/scan";
import type { UnitSystem } from "../../types/settings";
import { getOrbitPaletteByRank } from "./OrbitVisuals";

echarts.use([TreemapChart, TooltipComponent, SVGRenderer]);

type OrbitTreemapOption = echarts.ComposeOption<
  TreemapSeriesOption | TooltipComponentOption
>;

const ORBIT_TREEMAP_SERIES_ID = "gravity-orbit-hero-sizemap";

const TILE_FILLS = [
  "#4E4688",
  "#345E86",
  "#26635E",
  "#6E513B",
  "#683E59",
  "#3E4B8E",
];

function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

export interface OrbitSizeMapStageProps {
  readonly entries: readonly RootEntrySummary[];
  readonly scannedAllocatedBytes: number;
  readonly windowsUsedBytes: number | null;
  readonly windowsFreeBytes: number | null;
  readonly skippedTotalCount: number;
  readonly unitSystem: UnitSystem;
  readonly reducedMotion: boolean;
  readonly hoveredEntryName: string | null;
  readonly onHoverEntry: (name: string | null) => void;
  readonly onActivateEntry: (entry: RootEntrySummary) => void;
}

export function OrbitSizeMapStage({
  entries,
  scannedAllocatedBytes,
  windowsUsedBytes,
  windowsFreeBytes,
  skippedTotalCount,
  unitSystem,
  reducedMotion,
  hoveredEntryName,
  onHoverEntry,
  onActivateEntry,
}: OrbitSizeMapStageProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const chartRef = useRef<echarts.ECharts | null>(null);

  const nonZeroEntries = useMemo(
    () => entries.filter((e) => e.allocatedBytes > 0).slice(0, 18),
    [entries],
  );

  const entryMap = useMemo(() => {
    const m = new Map<string, RootEntrySummary>();
    for (const e of nonZeroEntries) {
      m.set(e.name, e);
    }
    return m;
  }, [nonZeroEntries]);

  const entryMapRef = useRef(entryMap);
  const callbacksRef = useRef({ onHoverEntry, onActivateEntry });

  useEffect(() => {
    entryMapRef.current = entryMap;
  }, [entryMap]);

  useEffect(() => {
    callbacksRef.current = { onHoverEntry, onActivateEntry };
  }, [onHoverEntry, onActivateEntry]);

  const topSum = useMemo(
    () => nonZeroEntries.reduce((acc, e) => acc + e.allocatedBytes, 0),
    [nonZeroEntries],
  );
  const otherScannedBytes = Math.max(0, scannedAllocatedBytes - topSum);

  const buildData = useMemo(() => {
    const items = nonZeroEntries.map((entry, idx) => {
      const palette = getOrbitPaletteByRank(idx);
      const isHovered = hoveredEntryName === entry.name;
      const fill = TILE_FILLS[idx % TILE_FILLS.length] ?? "#3E4B8E";
      return {
        id: `entry:${entry.name}`,
        entryName: entry.name,
        name: entry.name,
        value: entry.allocatedBytes,
        cursor: "pointer" as const,
        itemStyle: {
          color: fill,
          borderColor: isHovered ? "#F6F5FF" : palette.dot,
          borderWidth: isHovered ? 2 : 1,
          borderRadius: 10,
        },
      };
    });

    if (otherScannedBytes > 0) {
      items.push({
        id: "entry:__other__",
        entryName: "__other__",
        name: "Other scanned items",
        value: otherScannedBytes,
        cursor: "pointer" as const,
        itemStyle: {
          color: "#4B3858",
          borderColor: "rgba(211, 124, 169, 0.45)",
          borderWidth: 1,
          borderRadius: 10,
        },
      });
    }
    return items;
  }, [hoveredEntryName, nonZeroEntries, otherScannedBytes]);

  const option = useMemo<OrbitTreemapOption>(() => {
    return {
      animation: !reducedMotion,
      animationDuration: reducedMotion ? 0 : 180,
      animationDurationUpdate: reducedMotion ? 0 : 140,
      tooltip: {
        trigger: "item",
        confine: true,
        backgroundColor: "#141A2A",
        borderColor: "#2F3B57",
        textStyle: {
          color: "#F2F1FF",
          fontSize: 12,
        },
        formatter: (params: unknown) => {
          const p = params as {
            data?: { entryName?: string; name?: string; value?: number };
          };
          const eName = p.data?.entryName;
          if (eName === "__other__") {
            return `<strong>Other scanned items</strong><br/>Estimated size: ${formatBytes(otherScannedBytes, unitSystem)}<br/><span style="color:#B4A7FF;font-size:11px">Click to view all in Files</span>`;
          }
          const entry = eName ? entryMap.get(eName) : undefined;
          if (!entry) {
            return "";
          }
          const kindLabel =
            entry.kind === "directory"
              ? `Folder · ${entry.filesCount.toLocaleString()} files`
              : "File at drive root";
          return [
            `<strong>${escapeHtml(entry.name)}</strong>`,
            `<span style="color:#9DA6BE;font-size:11px">${kindLabel}</span>`,
            `Estimated size: <strong>${formatBytes(entry.allocatedBytes, unitSystem)}</strong>`,
            entry.skippedCount > 0
              ? `<span style="color:#F5C469;font-size:11px">${entry.skippedCount.toLocaleString()} skipped path(s) inside</span>`
              : "",
            `<span style="color:#B4A7FF;font-size:11px">Click to open in Files</span>`,
          ]
            .filter(Boolean)
            .join("<br/>");
        },
      },
      series: [
        {
          id: ORBIT_TREEMAP_SERIES_ID,
          type: "treemap",
          left: 0,
          top: 0,
          right: 0,
          bottom: 0,
          width: "100%",
          height: "100%",
          roam: false,
          nodeClick: false,
          breadcrumb: { show: false },
          squareRatio: 0.5 * (1 + Math.sqrt(5)),
          visibleMin: 180,
          label: {
            show: true,
            position: "inside",
            align: "left",
            verticalAlign: "middle",
            padding: [10, 14],
            color: "#F6F5FF",
            fontSize: 13,
            fontWeight: 600,
            lineHeight: 20,
            overflow: "truncate",
            formatter: (params: unknown) => {
              const p = params as { name?: string; value?: number };
              const nm = p.name ?? "";
              const val = typeof p.value === "number" ? p.value : 0;
              return `${nm}\n${formatBytesCompact(val, unitSystem)}`;
            },
          },
          labelLayout: (params: { rect: { width: number; height: number } }) => {
            if (params.rect.width < 96 || params.rect.height < 46) {
              return { opacity: 0 };
            }
            return { hideOverlap: true };
          },
          itemStyle: {
            borderColor: "#0A0E18",
            borderWidth: 0,
            gapWidth: 6,
            borderRadius: 10,
          },
          emphasis: {
            itemStyle: {
              borderColor: "#F6F5FF",
              borderWidth: 2,
            },
          },
          data: buildData,
        },
      ],
    };
  }, [buildData, entryMap, otherScannedBytes, reducedMotion, unitSystem]);

  const hasTiles = nonZeroEntries.length > 0;

  useEffect(() => {
    const el = containerRef.current;
    if (!el || !hasTiles) {
      return;
    }

    const instance = echarts.init(el, undefined, {
      renderer: "svg",
      width: el.clientWidth || 560,
      height: el.clientHeight || 270,
    });
    chartRef.current = instance;

    instance.on("click", (params: unknown) => {
      const p = params as { data?: { entryName?: string } };
      const eName = p.data?.entryName;
      if (!eName) return;
      if (eName === "__other__") {
        const first = nonZeroEntries[0];
        if (first) {
          callbacksRef.current.onActivateEntry({
            ...first,
            name: "",
            kind: "directory",
          });
        }
        return;
      }
      const entry = entryMapRef.current.get(eName);
      if (entry) {
        callbacksRef.current.onActivateEntry(entry);
      }
    });

    instance.on("mouseover", (params: unknown) => {
      const p = params as { data?: { entryName?: string } };
      const eName = p.data?.entryName;
      if (eName && eName !== "__other__") {
        callbacksRef.current.onHoverEntry(eName);
      }
    });

    instance.on("mouseout", () => {
      callbacksRef.current.onHoverEntry(null);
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
  }, [hasTiles, nonZeroEntries]);

  useEffect(() => {
    if (hasTiles && chartRef.current) {
      chartRef.current.setOption(option, true);
    }
  }, [hasTiles, option]);

  if (!hasTiles) {
    return (
      <div className="flex h-[260px] w-full flex-col items-center justify-center rounded-2xl border border-[#222B42] bg-[#101524]/80 px-6 text-center text-xs text-[#9DA6BE]">
        <p className="font-medium text-[#E5E8F5]">
          Scan this drive to view its proportional size map
        </p>
        <p className="mt-1 text-[#8E97B0]">
          Size map compares scanned folder estimates without altering or
          rescanning files.
        </p>
      </div>
    );
  }

  // Truthful unclassified / unmeasured gap between Windows used space and scanned estimate
  const unclassifiedGapBytes =
    windowsUsedBytes !== null && windowsUsedBytes > scannedAllocatedBytes
      ? windowsUsedBytes - scannedAllocatedBytes
      : 0;

  // Small regions (< 5% of scanned total) get explicit accessible keyboard pill equivalents
  const smallEntries = nonZeroEntries.filter(
    (e) =>
      scannedAllocatedBytes > 0 &&
      e.allocatedBytes / scannedAllocatedBytes < 0.06,
  );

  return (
    <div className="flex w-full flex-col gap-2">
      {/* Screen-reader & keyboard accessible equivalents for all map tiles */}
      <div
        role="group"
        aria-label="Size map folder shortcuts"
        className="sr-only focus-within:not-sr-only focus-within:flex focus-within:flex-wrap focus-within:gap-1.5 focus-within:pb-1"
      >
        {nonZeroEntries.map((entry) => (
          <button
            key={entry.name}
            type="button"
            onFocus={() => onHoverEntry(entry.name)}
            onBlur={() => onHoverEntry(null)}
            onClick={() => onActivateEntry(entry)}
            className="rounded-lg border border-[#3B4666] bg-[#161D30] px-2.5 py-1 text-xs text-[#F2F1FF]"
          >
            {entry.name} ({formatBytesCompact(entry.allocatedBytes, unitSystem)})
          </button>
        ))}
      </div>

      <div
        ref={containerRef}
        aria-hidden="true"
        className="h-[250px] w-full overflow-hidden rounded-2xl sm:h-[276px]"
      />

      {/* Visible keyboard-accessible pills for small regions & truthful Windows accounting */}
      <div className="flex flex-wrap items-center justify-between gap-2 px-1 text-[11px] text-[#98A2BC]">
        <div className="flex flex-wrap items-center gap-1.5">
          {smallEntries.slice(0, 3).map((entry) => (
            <button
              key={entry.name}
              type="button"
              onMouseEnter={() => onHoverEntry(entry.name)}
              onMouseLeave={() => onHoverEntry(null)}
              onFocus={() => onHoverEntry(entry.name)}
              onBlur={() => onHoverEntry(null)}
              onClick={() => onActivateEntry(entry)}
              title={`Open ${entry.name} (${formatBytes(entry.allocatedBytes, unitSystem)} estimated)`}
              className="cursor-pointer rounded-md border border-[#26314B] bg-[#13192B] px-2 py-0.5 text-[11px] text-[#D7DCF0] hover:border-[#B4A7FF]/60 hover:text-white"
            >
              <span className="inline-block max-w-[110px] truncate align-bottom">
                {entry.name}
              </span>{" "}
              · {formatBytesCompact(entry.allocatedBytes, unitSystem)}
            </button>
          ))}
        </div>

        <div className="flex flex-wrap items-center gap-2.5 tabular-nums">
          {windowsFreeBytes !== null ? (
            <span>
              Free: {formatBytesCompact(windowsFreeBytes, unitSystem)}
            </span>
          ) : null}
          {unclassifiedGapBytes > 64 * 1024 * 1024 ? (
            <span title="System/protected paths or filesystem metadata counted in Windows used space outside scanned folders">
              Unclassified Windows usage:{" "}
              {formatBytesCompact(unclassifiedGapBytes, unitSystem)}
            </span>
          ) : null}
          {skippedTotalCount > 0 ? (
            <span>{skippedTotalCount.toLocaleString()} excluded/skipped</span>
          ) : null}
        </div>
      </div>
    </div>
  );
}
