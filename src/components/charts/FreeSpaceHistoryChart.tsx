import { useEffect, useMemo, useRef } from "react";
import * as echarts from "echarts/core";
import { LineChart, type LineSeriesOption } from "echarts/charts";
import {
  GridComponent,
  type GridComponentOption,
  TooltipComponent,
  type TooltipComponentOption,
} from "echarts/components";
import { SVGRenderer } from "echarts/renderers";
import { Clock } from "lucide-react";
import {
  formatBytes,
  formatExactBytes,
  formatSignedBytes,
} from "../../services/format/bytes";
import { formatObservedDateTime } from "../../services/format/time";
import type { HistoryRange, VolumeObservation } from "../../types/drive";
import type { UnitSystem } from "../../types/settings";
import { Skeleton } from "../ui/Skeleton";

echarts.use([LineChart, GridComponent, TooltipComponent, SVGRenderer]);

type HistoryChartOption = echarts.ComposeOption<
  LineSeriesOption | GridComponentOption | TooltipComponentOption
>;

export interface FreeSpaceHistoryChartProps {
  readonly driveDisplayName: string;
  readonly observations: readonly VolumeObservation[];
  readonly currentFreeBytes?: number | null;
  readonly range: HistoryRange;
  readonly onRangeChange: (nextRange: HistoryRange) => void;
  readonly unitSystem: UnitSystem;
  readonly isLoading?: boolean;
  readonly reducedMotion?: boolean;
}

const RANGE_OPTIONS: readonly { id: HistoryRange; label: string; ariaLabel: string }[] = [
  { id: "24h", label: "24h", ariaLabel: "24-hour range" },
  { id: "7d", label: "7d", ariaLabel: "7-day range" },
  { id: "30d", label: "30d", ariaLabel: "30-day range" },
  { id: "all", label: "All", ariaLabel: "All-time range" },
];

const MAX_RENDERED_CHART_POINTS = 360;

/**
 * Preserves exact peaks, troughs, and endpoints when rendering dense 30-day series
 * (e.g. 2,880–8,640 observations) so SVG rendering remains fast without losing spikes/drops.
 */
export function downsampleObservationsForChart(
  observations: readonly VolumeObservation[],
  maxPoints: number = MAX_RENDERED_CHART_POINTS,
): readonly VolumeObservation[] {
  if (observations.length <= maxPoints || maxPoints < 4) {
    return observations;
  }

  const first = observations[0]!;
  const last = observations[observations.length - 1]!;
  const middle = observations.slice(1, observations.length - 1);
  const bucketCount = Math.max(1, Math.floor((maxPoints - 2) / 2));
  const bucketSize = middle.length / bucketCount;

  const sampled: VolumeObservation[] = [first];
  for (let b = 0; b < bucketCount; b += 1) {
    const start = Math.floor(b * bucketSize);
    const end = Math.min(middle.length, Math.floor((b + 1) * bucketSize));
    if (start >= end) {
      continue;
    }
    let minObs = middle[start]!;
    let minIdx = start;
    let maxObs = middle[start]!;
    let maxIdx = start;
    for (let i = start + 1; i < end; i += 1) {
      const candidate = middle[i]!;
      if (candidate.freeBytes < minObs.freeBytes) {
        minObs = candidate;
        minIdx = i;
      }
      if (candidate.freeBytes > maxObs.freeBytes) {
        maxObs = candidate;
        maxIdx = i;
      }
    }
    if (minIdx === maxIdx) {
      sampled.push(minObs);
    } else if (minIdx < maxIdx) {
      sampled.push(minObs, maxObs);
    } else {
      sampled.push(maxObs, minObs);
    }
  }
  sampled.push(last);
  return sampled;
}

export function FreeSpaceHistoryChart({
  driveDisplayName,
  observations,
  currentFreeBytes = null,
  range,
  onRangeChange,
  unitSystem,
  isLoading = false,
  reducedMotion = false,
}: FreeSpaceHistoryChartProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const chartRef = useRef<echarts.ECharts | null>(null);

  const hasEnoughSeriesData = observations.length >= 2;
  const chartObservations = useMemo(
    () => downsampleObservationsForChart(observations),
    [observations],
  );

  const option = useMemo<HistoryChartOption>(() => {
    const xLabels = chartObservations.map((o) =>
      formatObservedDateTime(o.observedAt),
    );
    const yValues = chartObservations.map((o) => o.freeBytes);
    const showPointSymbols = chartObservations.length <= 48;

    return {
      animation: !reducedMotion,
      grid: {
        top: 16,
        right: 16,
        bottom: 28,
        left: 68,
      },
      tooltip: {
        trigger: "axis",
        backgroundColor: "#1F2738",
        borderColor: "#333F59",
        textStyle: {
          color: "#F1F0FF",
          fontSize: 12,
        },
        formatter: (params: unknown) => {
          const list = Array.isArray(params) ? params : [params];
          const first = list[0] as { axisValueLabel?: string; data?: number } | undefined;
          const rawVal = typeof first?.data === "number" ? first.data : 0;
          return `<strong>${first?.axisValueLabel ?? ""}</strong><br/>Free: ${formatBytes(rawVal, unitSystem)}<br/><span style="color:#9299AD;font-size:11px">${formatExactBytes(rawVal)}</span>`;
        },
      },
      xAxis: {
        type: "category",
        data: xLabels,
        axisLine: { lineStyle: { color: "#263044" } },
        axisLabel: { color: "#9299AD", fontSize: 11 },
      },
      yAxis: {
        type: "value",
        splitLine: { lineStyle: { color: "#1E2637" } },
        axisLabel: {
          color: "#9299AD",
          fontSize: 11,
          formatter: (val: number) => formatBytes(val, unitSystem, 1),
        },
      },
      series: [
        {
          name: "Free Space",
          type: "line",
          smooth: chartObservations.length <= 120,
          showSymbol: showPointSymbols,
          symbol: "circle",
          symbolSize: showPointSymbols ? 6 : 4,
          data: yValues,
          lineStyle: { color: "#3DD9A0", width: 2 },
          itemStyle: { color: "#3DD9A0" },
          areaStyle: {
            color: "rgba(61, 217, 160, 0.12)",
          },
        },
      ],
    };
  }, [chartObservations, reducedMotion, unitSystem]);

  useEffect(() => {
    if (!hasEnoughSeriesData || isLoading) {
      chartRef.current?.dispose();
      chartRef.current = null;
      return;
    }

    const el = containerRef.current;
    if (!el) {
      return;
    }

    const instance = echarts.init(el, undefined, {
      renderer: "svg",
      width: el.clientWidth || 480,
      height: el.clientHeight || 204,
    });
    chartRef.current = instance;
    instance.setOption(option, true);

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
  }, [hasEnoughSeriesData, isLoading, option]);

  return (
    <div className="flex h-full flex-col justify-between gap-3">
      {/* Header + Range Selector */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
            Free-Space History
          </h2>
          <p className="text-xs text-[var(--color-text-secondary)]">
            Measured free capacity over time for {driveDisplayName}
          </p>
        </div>

        <div
          role="group"
          aria-label="Free-space history time range"
          className="inline-flex rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] p-0.5"
        >
          {RANGE_OPTIONS.map((opt) => {
            const selected = range === opt.id;
            return (
              <button
                key={opt.id}
                type="button"
                aria-pressed={selected}
                aria-label={opt.ariaLabel}
                onClick={() => onRangeChange(opt.id)}
                className={`rounded px-2.5 py-1 text-xs font-medium transition-colors duration-[var(--transition-fast)] ${
                  selected
                    ? "bg-[var(--color-accent)] text-[var(--color-accent-ink)] font-semibold"
                    : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                }`}
              >
                {opt.label}
              </button>
            );
          })}
        </div>
      </div>

      {/* Chart body or truthful empty state */}
      {isLoading ? (
        <Skeleton className="h-[204px] w-full" />
      ) : hasEnoughSeriesData ? (
        <div
          ref={containerRef}
          role="img"
          aria-label={`Free-space history chart for ${driveDisplayName} across ${range} range with ${observations.length} observations`}
          className="h-[204px] w-full"
        />
      ) : observations.length === 1 ? (
        (() => {
          const single = observations[0]!;
          const liveDelta =
            currentFreeBytes !== null && currentFreeBytes !== undefined
              ? currentFreeBytes - single.freeBytes
              : null;
          return (
            <div className="flex min-h-[204px] flex-col justify-between gap-3 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-4 tabular-nums">
              <div className="space-y-1">
                <p className="text-xs font-semibold text-[var(--color-text-primary)]">
                  1 baseline observation recorded in {range.toUpperCase()} window
                </p>
                <p className="text-xs text-[var(--color-text-secondary)]">
                  Captured {formatObservedDateTime(single.observedAt)} · Enable background monitoring on History (or run another scan) to plot a multi-point curve.
                </p>
              </div>

              <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
                <div className="rounded bg-[var(--color-bg-canvas)] px-2.5 py-2 text-xs">
                  <div className="text-[11px] text-[var(--color-text-secondary)]">
                    Recorded free space
                  </div>
                  <div className="mt-0.5 font-semibold text-[var(--color-text-primary)]">
                    {formatBytes(single.freeBytes, unitSystem)}
                  </div>
                </div>

                <div className="rounded bg-[var(--color-bg-canvas)] px-2.5 py-2 text-xs">
                  <div className="text-[11px] text-[var(--color-text-secondary)]">
                    Recorded used space
                  </div>
                  <div className="mt-0.5 font-semibold text-[var(--color-text-primary)]">
                    {formatBytes(single.usedBytes, unitSystem)}
                  </div>
                </div>

                <div className="rounded bg-[var(--color-bg-canvas)] px-2.5 py-2 text-xs">
                  <div className="text-[11px] text-[var(--color-text-secondary)]">
                    Live free-space drift today
                  </div>
                  <div
                    className={`mt-0.5 font-semibold ${
                      liveDelta === null
                        ? "text-[var(--color-text-secondary)]"
                        : liveDelta < 0
                          ? "text-[var(--color-negative)]"
                          : liveDelta > 0
                            ? "text-[var(--color-positive)]"
                            : "text-[var(--color-text-primary)]"
                    }`}
                  >
                    {liveDelta !== null
                      ? formatSignedBytes(liveDelta, unitSystem)
                      : "Unavailable"}
                  </div>
                </div>
              </div>
            </div>
          );
        })()
      ) : (
        <div className="flex min-h-[204px] flex-col items-center justify-center rounded-[var(--radius-sm)] border border-dashed border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-6 py-5 text-center">
          <div
            className="mb-2.5 flex h-9 w-9 items-center justify-center rounded-lg border border-[var(--color-border-accent)] bg-[var(--color-accent-soft)] text-[var(--color-accent)]"
            aria-hidden="true"
          >
            <Clock className="h-4 w-4" />
          </div>
          <p className="text-xs font-semibold text-[var(--color-text-primary)]">
            No historical observations recorded yet ({range.toUpperCase()} window)
          </p>
          <p className="selectable mt-1 max-w-md text-xs leading-relaxed text-[var(--color-text-secondary)]">
            GRAVITY only plots real, measured volume observations—never synthetic curves. Opt in to background capacity monitoring on History or run a manual storage scan to record observations.
          </p>
        </div>
      )}
    </div>
  );
}
