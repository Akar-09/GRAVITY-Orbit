import { AlertTriangle, Radar, X } from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import { Button } from "../../components/ui/Button";
import { formatBytes, formatExactBytes } from "../../services/format/bytes";
import {
  formatObservedDateTime,
  formatObservedTime,
  formatPeriodBrief,
} from "../../services/format/time";
import type { StorageDropAlert } from "../../types/monitoring";
import type { UnitSystem } from "../../types/settings";

export interface StorageDropAlertBannerProps {
  readonly alerts: readonly StorageDropAlert[];
  readonly unitSystem: UnitSystem;
  readonly isScanRunning: boolean;
  readonly onAnalyzeVolume: (volumeId: string, alertId: string) => void;
  readonly onDismissAlert: (alertId: string) => void;
  readonly onDismissAll?: (() => void) | undefined;
}

export function StorageDropAlertBanner({
  alerts,
  unitSystem,
  isScanRunning,
  onAnalyzeVolume,
  onDismissAlert,
  onDismissAll,
}: StorageDropAlertBannerProps) {
  const unacknowledged = alerts.filter((a) => !a.acknowledged);
  const primary = unacknowledged[0];
  if (!primary) {
    return null;
  }

  const extraCount = unacknowledged.length - 1;
  const lostFormatted = formatBytes(primary.droppedBytes, unitSystem);
  const prevFormatted = formatBytes(primary.previousFreeBytes, unitSystem);
  const currFormatted = formatBytes(primary.currentFreeBytes, unitSystem);
  const periodFormatted = formatPeriodBrief(primary.windowDurationSecs);

  return (
    <section
      role="region"
      aria-label="Sudden free-space drop alert"
      className="rounded-[var(--radius-md)] border border-[#FF858D]/45 bg-[var(--color-negative-soft)] p-3.5"
    >
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex items-start gap-2.5">
          <AlertTriangle
            className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-negative)]"
            aria-hidden="true"
          />
          <div className="space-y-1">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-xs font-semibold text-[var(--color-text-primary)]">
                Sudden Free-Space Drop on {primary.driveDisplayName}
              </span>
              <Badge variant="negative">
                Lost {lostFormatted} over {periodFormatted}
              </Badge>
              {extraCount > 0 ? (
                <Badge variant="neutral">+{extraCount} earlier alert(s)</Badge>
              ) : null}
            </div>

            <p className="selectable text-xs leading-relaxed text-[var(--color-text-primary)] tabular-nums">
              <strong>{primary.driveDisplayName}</strong> (
              <span className="font-mono">{primary.mountPointAtAlert}</span>)
              lost{" "}
              <strong
                title={formatExactBytes(primary.droppedBytes)}
                className="text-[var(--color-negative)]"
              >
                {lostFormatted}
              </strong>{" "}
              of free space over <strong>{periodFormatted}</strong> (
              {prevFormatted} → {currFormatted} free,{" "}
              {formatObservedDateTime(primary.windowStartedAt)} →{" "}
              {formatObservedTime(primary.detectedAt)}). Full folder scans stay
              manual—run a scan to inspect what grew.
            </p>
          </div>
        </div>

        <div className="flex shrink-0 flex-wrap items-center gap-2">
          <Button
            variant="primary"
            size="sm"
            disabled={isScanRunning}
            onClick={() => onAnalyzeVolume(primary.volumeId, primary.alertId)}
            icon={<Radar className="h-3.5 w-3.5" aria-hidden="true" />}
          >
            Analyze Storage Now
          </Button>
          {extraCount > 0 && onDismissAll ? (
            <Button variant="ghost" size="sm" onClick={onDismissAll}>
              Dismiss All ({unacknowledged.length})
            </Button>
          ) : null}
          <Button
            variant="secondary"
            size="sm"
            aria-label={`Dismiss alert for ${primary.driveDisplayName}`}
            onClick={() => onDismissAlert(primary.alertId)}
            icon={<X className="h-3.5 w-3.5" aria-hidden="true" />}
          >
            Dismiss
          </Button>
        </div>
      </div>
    </section>
  );
}
