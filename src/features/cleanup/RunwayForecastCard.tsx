import {
  Activity,
  AlertTriangle,
  ArrowUpRight,
  Clock,
  RefreshCw,
  ShieldCheck,
  TrendingDown,
  TrendingUp,
} from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import { Button } from "../../components/ui/Button";
import { Card } from "../../components/ui/Card";
import { formatBytes, formatSignedBytes } from "../../services/format/bytes";
import { formatObservedDateTime } from "../../services/format/time";
import type { RunwayConfidence, RunwayForecast } from "../../types/runway";
import type { UnitSystem } from "../../types/settings";

export interface RunwayForecastCardProps {
  readonly forecast: RunwayForecast | null;
  readonly unitSystem: UnitSystem;
  readonly compact?: boolean | undefined;
  readonly onOpenHistory?: (() => void) | undefined;
  readonly onOpenCleanup?: (() => void) | undefined;
}

function statusBadge(forecast: RunwayForecast): {
  readonly label: string;
  readonly variant: "positive" | "warning" | "negative" | "neutral" | "accent";
} {
  switch (forecast.status) {
    case "depleting":
      return {
        label:
          forecast.daysToFullDepletion !== null &&
          forecast.daysToFullDepletion <= 7
            ? "Depleting Soon"
            : "Depleting Trend",
        variant:
          forecast.daysToFullDepletion !== null &&
          forecast.daysToFullDepletion <= 7
            ? "negative"
            : "warning",
      };
    case "stable":
      return { label: "Free Space Stable", variant: "positive" };
    case "growing":
      return { label: "Free Space Increasing", variant: "positive" };
    case "insufficient_history":
      return { label: "Collecting History", variant: "neutral" };
    case "capacity_changed_reset":
      return { label: "Capacity Changed", variant: "warning" };
    case "volume_unavailable":
      return { label: "Capacity Unavailable", variant: "negative" };
  }
}

function confidenceBadge(conf: RunwayConfidence): {
  readonly label: string;
  readonly variant: "positive" | "warning" | "neutral";
} {
  switch (conf) {
    case "high":
      return { label: "High Confidence", variant: "positive" };
    case "moderate":
      return { label: "Moderate Confidence", variant: "neutral" };
    case "low":
      return { label: "Low Confidence", variant: "warning" };
  }
}

function formatSpanDaysOrHours(secs: number): string {
  if (secs <= 0) {
    return "0h";
  }
  if (secs < 86_400) {
    return `${(secs / 3600).toFixed(1)}h`;
  }
  return `${(secs / 86_400).toFixed(1)}d`;
}

export function RunwayForecastCard({
  forecast,
  unitSystem,
  compact = false,
  onOpenHistory,
  onOpenCleanup,
}: RunwayForecastCardProps) {
  if (!forecast) {
    return null;
  }

  const badge = statusBadge(forecast);
  const conf = forecast.confidence ? confidenceBadge(forecast.confidence) : null;

  return (
    <Card
      aria-label="Storage depletion runway forecast"
      className={compact ? "space-y-2.5" : "space-y-3.5"}
    >
      <div className="flex flex-wrap items-start justify-between gap-2.5">
        <div className="space-y-0.5">
          <div className="flex flex-wrap items-center gap-2">
            {forecast.status === "depleting" ? (
              <TrendingDown
                className="h-4 w-4 shrink-0 text-[var(--color-warning)]"
                aria-hidden="true"
              />
            ) : forecast.status === "growing" ? (
              <TrendingUp
                className="h-4 w-4 shrink-0 text-[var(--color-positive)]"
                aria-hidden="true"
              />
            ) : forecast.status === "capacity_changed_reset" ? (
              <RefreshCw
                className="h-4 w-4 shrink-0 text-[var(--color-warning)]"
                aria-hidden="true"
              />
            ) : (
              <ShieldCheck
                className="h-4 w-4 shrink-0 text-[var(--color-accent)]"
                aria-hidden="true"
              />
            )}
            <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
              Storage Runway Forecast
            </h2>
            <Badge variant={badge.variant}>{badge.label}</Badge>
            {conf ? <Badge variant={conf.variant}>{conf.label}</Badge> : null}
          </div>
          <p className="text-xs font-medium text-[var(--color-text-primary)]">
            {forecast.headline}
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {forecast.status === "insufficient_history" && onOpenHistory ? (
            <Button
              variant="secondary"
              size="sm"
              onClick={onOpenHistory}
              icon={<Activity className="h-3.5 w-3.5" aria-hidden="true" />}
            >
              Configure Monitoring
            </Button>
          ) : null}
          {compact && onOpenCleanup ? (
            <Button
              variant="ghost"
              size="sm"
              onClick={onOpenCleanup}
              icon={<ArrowUpRight className="h-3.5 w-3.5" aria-hidden="true" />}
            >
              Cleanup &amp; Runway
            </Button>
          ) : null}
        </div>
      </div>

      {!compact && forecast.currentFreeBytes !== null ? (
        <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
          <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs tabular-nums">
            <div className="text-[11px] text-[var(--color-text-secondary)]">
              Measured Windows Free Space
            </div>
            <div className="mt-0.5 font-semibold text-[var(--color-text-primary)]">
              {formatBytes(forecast.currentFreeBytes, unitSystem)}
            </div>
          </div>

          <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs tabular-nums">
            <div className="text-[11px] text-[var(--color-text-secondary)]">
              Net Free-Space Pace
            </div>
            <div className="mt-0.5 font-semibold text-[var(--color-text-primary)]">
              {forecast.netDailyFreeChangeBytes !== null
                ? `${formatSignedBytes(forecast.netDailyFreeChangeBytes, unitSystem)}/day`
                : "Need ≥ 24h history"}
            </div>
          </div>

          <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs tabular-nums">
            <div className="text-[11px] text-[var(--color-text-secondary)]">
              10% Free Warning (
              {forecast.lowSpaceWarningThresholdBytes !== null
                ? formatBytes(forecast.lowSpaceWarningThresholdBytes, unitSystem)
                : "—"}
              )
            </div>
            <div className="mt-0.5 font-semibold text-[var(--color-text-primary)]">
              {forecast.alreadyBelowLowSpaceWarning
                ? "Already below 10% free"
                : forecast.daysToLowSpaceWarning !== null
                  ? `~${forecast.daysToLowSpaceWarning.toFixed(1)} days`
                  : "Not projected"}
            </div>
            {forecast.estimatedLowSpaceAt ? (
              <div className="text-[10px] text-[var(--color-text-secondary)]">
                Around {formatObservedDateTime(forecast.estimatedLowSpaceAt)}
              </div>
            ) : null}
          </div>

          <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs tabular-nums">
            <div className="text-[11px] text-[var(--color-text-secondary)]">
              Full Depletion (0 B Free)
            </div>
            <div className="mt-0.5 font-semibold text-[var(--color-text-primary)]">
              {forecast.daysToFullDepletion !== null
                ? `~${forecast.daysToFullDepletion.toFixed(1)} days`
                : forecast.status === "stable" || forecast.status === "growing"
                  ? "No depletion projected"
                  : "Awaiting evidence"}
            </div>
            {forecast.estimatedDepletionAt ? (
              <div className="text-[10px] text-[var(--color-text-secondary)]">
                Around {formatObservedDateTime(forecast.estimatedDepletionAt)}
              </div>
            ) : null}
          </div>
        </div>
      ) : null}

      <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-[var(--color-text-secondary)]">
        <span>{forecast.explanation}</span>
        <span className="inline-flex items-center gap-1 font-mono text-[10px] tabular-nums">
          <Clock className="h-3 w-3" aria-hidden="true" />
          {forecast.populatedBucketsCount}/{forecast.requiredBucketsCount} 6h
          buckets · {formatSpanDaysOrHours(forecast.historySpanSecs)} span ·{" "}
          {forecast.observationsInEpochCount} sample(s)
        </span>
      </div>

      {forecast.hasLargeGap || forecast.isLatestObservationStale ? (
        <div className="flex items-center gap-2 rounded-[var(--radius-sm)] border border-[var(--color-warning)]/35 bg-[var(--color-warning-soft)] px-3 py-1.5 text-[11px] text-[var(--color-text-primary)]">
          <AlertTriangle
            className="h-3.5 w-3.5 shrink-0 text-[var(--color-warning)]"
            aria-hidden="true"
          />
          <span>
            {forecast.hasLargeGap
              ? `History includes a ${(forecast.maxGapSecs / 86_400).toFixed(1)}-day gap without readings; GRAVITY keeps real timestamps without interpolating synthetic points.`
              : "Latest recorded Windows capacity sample is older than 7 days."}
          </span>
        </div>
      ) : null}
    </Card>
  );
}
