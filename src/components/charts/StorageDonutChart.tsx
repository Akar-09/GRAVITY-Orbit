import { useEffect, useMemo, useRef } from "react";
import * as echarts from "echarts/core";
import { PieChart, type PieSeriesOption } from "echarts/charts";
import { TooltipComponent, type TooltipComponentOption } from "echarts/components";
import { SVGRenderer } from "echarts/renderers";
import {
  formatBytes,
  formatExactBytes,
  formatPercent,
} from "../../services/format/bytes";
import type { VolumeCapacity } from "../../types/drive";
import type { UnitSystem } from "../../types/settings";

echarts.use([PieChart, TooltipComponent, SVGRenderer]);

type DonutOption = echarts.ComposeOption<PieSeriesOption | TooltipComponentOption>;

export interface StorageDonutChartProps {
  readonly driveLabel: string;
  readonly capacity: VolumeCapacity;
  readonly unitSystem: UnitSystem;
  readonly reducedMotion?: boolean;
}

export function StorageDonutChart({
  driveLabel,
  capacity,
  unitSystem,
  reducedMotion = false,
}: StorageDonutChartProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const chartRef = useRef<echarts.ECharts | null>(null);

  const usedColor = useMemo(() => {
    if (capacity.percentUsed >= 90) {
      return "#FF858D";
    }
    if (capacity.percentUsed >= 80) {
      return "#F5C469";
    }
    return "#A294FF";
  }, [capacity.percentUsed]);

  const option = useMemo<DonutOption>(() => {
    return {
      animation: !reducedMotion,
      animationDuration: reducedMotion ? 0 : 260,
      tooltip: {
        trigger: "item",
        backgroundColor: "#1F2738",
        borderColor: "#333F59",
        textStyle: {
          color: "#F1F0FF",
          fontSize: 12,
        },
        formatter: (params: unknown) => {
          const item = params as { name?: string; value?: number };
          const name = item.name ?? "";
          const rawVal = typeof item.value === "number" ? item.value : 0;
          return `<strong>${name}</strong><br/>${formatBytes(rawVal, unitSystem)}<br/><span style="color:#9299AD;font-size:11px">${formatExactBytes(rawVal)}</span>`;
        },
      },
      series: [
        {
          name: driveLabel,
          type: "pie",
          radius: ["68%", "86%"],
          center: ["50%", "50%"],
          avoidLabelOverlap: false,
          silent: false,
          label: { show: false },
          labelLine: { show: false },
          itemStyle: {
            borderColor: "#171D2A",
            borderWidth: 2,
          },
          emphasis: {
            scale: !reducedMotion,
            scaleSize: 3,
          },
          data: [
            {
              value: capacity.usedBytes,
              name: "Used Space (Volume)",
              itemStyle: { color: usedColor },
            },
            {
              value: capacity.freeBytes,
              name: "Free Space (Volume)",
              itemStyle: { color: "#364A6E" },
            },
          ],
        },
      ],
    };
  }, [capacity.freeBytes, capacity.usedBytes, driveLabel, reducedMotion, unitSystem, usedColor]);

  useEffect(() => {
    const el = containerRef.current;
    if (!el) {
      return;
    }

    const instance = echarts.init(el, undefined, {
      renderer: "svg",
      width: el.clientWidth || 204,
      height: el.clientHeight || 204,
    });
    chartRef.current = instance;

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
  }, []);

  useEffect(() => {
    chartRef.current?.setOption(option, true);
  }, [option]);

  const formattedTotal = formatBytes(capacity.totalBytes, unitSystem);
  const formattedUsed = formatBytes(capacity.usedBytes, unitSystem);
  const formattedFree = formatBytes(capacity.freeBytes, unitSystem);
  const formattedCallerAvail = formatBytes(capacity.availableFreeBytes, unitSystem);
  const formattedPct = formatPercent(capacity.percentUsed, 1);

  return (
    <div className="flex flex-col items-center gap-4 @[440px]:flex-row @[440px]:items-center @[440px]:justify-between">
      {/* Accessible live text summary for screen readers */}
      <p className="sr-only">
        {driveLabel}: {formattedPct} used. {formattedUsed} used out of {formattedTotal} total capacity, with {formattedFree} volume-wide free and {formattedCallerAvail} available to the current user.
      </p>

      {/* Circular ECharts donut with centered tabular readout */}
      <div className="relative flex h-[204px] w-[204px] shrink-0 items-center justify-center">
        <div
          ref={containerRef}
          aria-hidden="true"
          className="h-full w-full"
        />
        <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center text-center tabular-nums">
          <span className="text-[11px] font-medium tracking-wider text-[var(--color-text-secondary)] uppercase">
            Used
          </span>
          <span className="text-2xl font-bold text-[var(--color-text-primary)]">
            {formattedPct}
          </span>
          <span className="mt-0.5 text-[11px] text-[var(--color-text-secondary)]">
            of {formattedTotal}
          </span>
        </div>
      </div>

      {/* Volume-wide capacity breakdown + distinct caller-available free space */}
      <div className="grid w-full min-w-0 flex-1 grid-cols-1 gap-2 tabular-nums">
        <div
          title={formatExactBytes(capacity.totalBytes)}
          className="selectable flex items-center justify-between rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-1.5"
        >
          <span className="flex items-center gap-2 text-xs text-[var(--color-text-secondary)]">
            <span className="h-2 w-2 rounded-full bg-[#848CA3]" aria-hidden="true" />
            Total Capacity
          </span>
          <div className="text-right">
            <div className="text-xs font-semibold text-[var(--color-text-primary)]">
              {formattedTotal}
            </div>
            <div className="font-mono text-[10px] text-[var(--color-text-secondary)]">
              {formatExactBytes(capacity.totalBytes)}
            </div>
          </div>
        </div>

        <div
          title={formatExactBytes(capacity.usedBytes)}
          className="selectable flex items-center justify-between rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-1.5"
        >
          <span className="flex items-center gap-2 text-xs text-[var(--color-text-secondary)]">
            <span
              className="h-2 w-2 rounded-full"
              style={{ backgroundColor: usedColor }}
              aria-hidden="true"
            />
            Used Space
          </span>
          <div className="text-right">
            <div className="text-xs font-semibold text-[var(--color-text-primary)]">
              {formattedUsed}
            </div>
            <div className="font-mono text-[10px] text-[var(--color-text-secondary)]">
              {formatExactBytes(capacity.usedBytes)}
            </div>
          </div>
        </div>

        <div
          title={formatExactBytes(capacity.freeBytes)}
          className="selectable flex items-center justify-between rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-1.5"
        >
          <span className="flex items-center gap-2 text-xs text-[var(--color-text-secondary)]">
            <span
              className="h-2 w-2 rounded-full bg-[var(--color-positive)]"
              aria-hidden="true"
            />
            Free Space
          </span>
          <div className="text-right">
            <div className="text-xs font-semibold text-[var(--color-positive)]">
              {formattedFree}
            </div>
            <div className="font-mono text-[10px] text-[var(--color-text-secondary)]">
              {formatExactBytes(capacity.freeBytes)}
            </div>
          </div>
        </div>

        <div
          title={formatExactBytes(capacity.availableFreeBytes)}
          className={`selectable flex items-center justify-between rounded-[var(--radius-sm)] border px-3 py-1.5 ${
            capacity.hasQuotaRestriction
              ? "border-[#F5C469]/40 bg-[var(--color-warning-soft)]"
              : "border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)]"
          }`}
        >
          <span className="flex items-center gap-2 text-xs text-[var(--color-text-secondary)]">
            <span
              className={`h-2 w-2 rounded-full ${
                capacity.hasQuotaRestriction ? "bg-[var(--color-warning)]" : "bg-[#A294FF]"
              }`}
              aria-hidden="true"
            />
            <span>
              Available to User{capacity.hasQuotaRestriction ? " (Quota)" : ""}
            </span>
          </span>
          <div className="text-right">
            <div
              className={`text-xs font-semibold ${
                capacity.hasQuotaRestriction
                  ? "text-[var(--color-warning)]"
                  : "text-[var(--color-text-primary)]"
              }`}
            >
              {formattedCallerAvail}
            </div>
            <div className="font-mono text-[10px] text-[var(--color-text-secondary)]">
              {formatExactBytes(capacity.availableFreeBytes)}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
