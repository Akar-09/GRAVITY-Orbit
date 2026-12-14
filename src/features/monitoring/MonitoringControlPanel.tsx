import {
  Activity,
  Bell,
  HardDrive,
  Info,
  Pause,
  Play,
  Power,
  RefreshCw,
} from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import { Button } from "../../components/ui/Button";
import { Card } from "../../components/ui/Card";
import { ErrorBanner } from "../../components/ui/ErrorBanner";
import { formatBytes } from "../../services/format/bytes";
import {
  formatObservedDateTime,
  formatObservedTime,
  formatPeriodBrief,
} from "../../services/format/time";
import type { GravityIpcError } from "../../types/ipc";
import type {
  MonitoredDriveStatus,
  MonitoringStatusSnapshot,
} from "../../types/monitoring";
import type { UnitSystem } from "../../types/settings";

export interface MonitoringControlPanelProps {
  readonly status: MonitoringStatusSnapshot | null;
  readonly unitSystem: UnitSystem;
  readonly isMutating: boolean;
  readonly isSamplingNow: boolean;
  readonly error: GravityIpcError | null;
  readonly statusBanner: string | null;
  readonly onToggleVolume: (volumeId: string, enabled: boolean) => void;
  readonly onSetPaused: (paused: boolean) => void;
  readonly onSampleNow: () => void;
  readonly onQuitApp?: (() => void) | undefined;
}

function statusBadgeForDrive(status: MonitoredDriveStatus): {
  readonly label: string;
  readonly variant: "positive" | "warning" | "negative" | "neutral" | "accent";
} {
  switch (status) {
    case "active":
      return { label: "Monitoring Active", variant: "positive" };
    case "paused":
      return { label: "Paused", variant: "warning" };
    case "disconnected":
      return { label: "Disconnected", variant: "warning" };
    case "unavailable":
      return { label: "Unavailable", variant: "negative" };
    case "disabled":
      return { label: "Not Monitored", variant: "neutral" };
  }
}

export function MonitoringControlPanel({
  status,
  unitSystem,
  isMutating,
  isSamplingNow,
  error,
  statusBanner,
  onToggleVolume,
  onSetPaused,
  onSampleNow,
  onQuitApp,
}: MonitoringControlPanelProps) {
  const volumes = status?.monitoredVolumes ?? [];
  const anyEnabled = status?.anyEnabled ?? false;
  const enabledCount = status?.enabledCount ?? 0;
  const isPaused = status?.monitoringPaused ?? false;
  const intervalSecs = status?.intervalSecs ?? 900;
  const thresholdBytes =
    status?.suddenDropThresholdBytes ?? 5 * 1024 * 1024 * 1024;
  const cooldownSecs = status?.alertCooldownSecs ?? 3600;
  const closeToTray = status?.closeToTrayWhenMonitoring ?? true;
  const trayAvailable = status?.trayAvailable ?? true;

  const cDriveCandidate =
    volumes.find(
      (v) => v.driveLetter?.toUpperCase() === "C" && !v.enabled,
    ) ?? null;

  return (
    <Card className="space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
              Background Free-Space Monitoring &amp; Alerts
            </h2>
            {!anyEnabled ? (
              <Badge variant="neutral">Opt-In · Off</Badge>
            ) : isPaused ? (
              <Badge variant="warning">Paused ({enabledCount} drive(s))</Badge>
            ) : (
              <Badge variant="positive">
                Active · {enabledCount}{" "}
                {enabledCount === 1 ? "drive" : "drives"}
              </Badge>
            )}
          </div>
          <p className="mt-0.5 text-xs text-[var(--color-text-secondary)]">
            Lightweight Windows capacity checks every{" "}
            <strong className="text-[var(--color-text-primary)]">
              {formatPeriodBrief(intervalSecs)}
            </strong>{" "}
            · Alerts on drops &ge;{" "}
            <strong className="text-[var(--color-text-primary)]">
              {formatBytes(thresholdBytes, unitSystem)}
            </strong>{" "}
            within{" "}
            {formatPeriodBrief(status?.dropWindowSecs ?? 3600)} (cooldown{" "}
            {formatPeriodBrief(cooldownSecs)}). Full folder scans stay manual.
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {anyEnabled ? (
            <>
              <Button
                variant="secondary"
                size="sm"
                disabled={isSamplingNow || isMutating}
                onClick={onSampleNow}
                icon={
                  <RefreshCw
                    className={`h-3.5 w-3.5 ${isSamplingNow ? "animate-spin" : ""}`}
                    aria-hidden="true"
                  />
                }
              >
                {isSamplingNow ? "Checking…" : "Check Now"}
              </Button>
              <Button
                variant={isPaused ? "primary" : "secondary"}
                size="sm"
                disabled={isMutating}
                onClick={() => onSetPaused(!isPaused)}
                icon={
                  isPaused ? (
                    <Play className="h-3.5 w-3.5" aria-hidden="true" />
                  ) : (
                    <Pause className="h-3.5 w-3.5" aria-hidden="true" />
                  )
                }
              >
                {isPaused ? "Resume Monitoring" : "Pause Monitoring"}
              </Button>
            </>
          ) : null}
        </div>
      </div>

      {error ? (
        <ErrorBanner
          title="Background monitoring error"
          message={error.message}
          details={error.details}
        />
      ) : null}

      {statusBanner ? (
        <div
          role="status"
          aria-live="polite"
          className="rounded-[var(--radius-sm)] border border-[#3DD9A0]/35 bg-[var(--color-positive-soft)] px-3 py-2 text-xs text-[var(--color-positive)]"
        >
          {statusBanner}
        </div>
      ) : null}

      {/* Quick Opt-In Callout for C: when 0 drives are monitored */}
      {!anyEnabled && cDriveCandidate ? (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--radius-sm)] border border-[var(--color-border-accent)] bg-[var(--color-accent-soft)] p-3.5">
          <div className="flex items-start gap-2.5">
            <Activity
              className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-accent)]"
              aria-hidden="true"
            />
            <div className="space-y-0.5">
              <div className="text-xs font-semibold text-[var(--color-text-primary)]">
                Start with {cDriveCandidate.displayName}
              </div>
              <p className="text-xs text-[var(--color-text-secondary)]">
                Opt in to record lightweight free-space readings automatically
                for the 24h / 7d / 30d chart and receive a notification if{" "}
                {cDriveCandidate.displayName} suddenly loses{" "}
                {formatBytes(thresholdBytes, unitSystem)} or more.
              </p>
            </div>
          </div>
          <Button
            variant="primary"
            size="sm"
            disabled={isMutating}
            onClick={() => onToggleVolume(cDriveCandidate.volumeId, true)}
            icon={<Bell className="h-3.5 w-3.5" aria-hidden="true" />}
          >
            Monitor {cDriveCandidate.displayName}
          </Button>
        </div>
      ) : null}

      {/* Per-Drive Monitoring List */}
      {volumes.length > 0 ? (
        <div className="divide-y divide-[var(--color-border-subtle)] rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)]">
          {volumes.map((vol) => {
            const badge = statusBadgeForDrive(vol.status);
            return (
              <div
                key={vol.volumeId}
                className="flex flex-wrap items-center justify-between gap-3 px-3.5 py-2.5 text-xs"
              >
                <div className="min-w-0 space-y-0.5">
                  <div className="flex flex-wrap items-center gap-2">
                    <HardDrive
                      className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent)]"
                      aria-hidden="true"
                    />
                    <span className="font-semibold text-[var(--color-text-primary)]">
                      {vol.displayName}
                    </span>
                    <span className="font-mono text-[11px] text-[var(--color-text-secondary)]">
                      {vol.mountPoint}
                    </span>
                    <Badge variant={badge.variant}>{badge.label}</Badge>
                    {!vol.isStableId ? (
                      <Badge variant="warning">Mount-Letter ID</Badge>
                    ) : null}
                  </div>

                  <div className="selectable flex flex-wrap items-center gap-x-3 gap-y-0.5 text-[11px] text-[var(--color-text-secondary)] tabular-nums">
                    <span>
                      Last checked:{" "}
                      <strong className="font-medium text-[var(--color-text-primary)]">
                        {vol.lastCheckedAt
                          ? formatObservedDateTime(vol.lastCheckedAt)
                          : "Not checked yet"}
                      </strong>
                    </span>
                    {vol.lastFreeBytes !== null ? (
                      <span>
                        Free:{" "}
                        <strong className="font-medium text-[var(--color-text-primary)]">
                          {formatBytes(vol.lastFreeBytes, unitSystem)}
                        </strong>
                      </span>
                    ) : null}
                    {vol.enabled &&
                    !isPaused &&
                    status?.nextCheckAt &&
                    vol.status === "active" ? (
                      <span>
                        Next check: {formatObservedTime(status.nextCheckAt)}
                      </span>
                    ) : null}
                    {vol.lastError && vol.enabled ? (
                      <span className="text-[var(--color-warning)]">
                        {vol.lastError}
                      </span>
                    ) : null}
                  </div>
                </div>

                <button
                  type="button"
                  role="switch"
                  aria-checked={vol.enabled}
                  aria-label={`Monitor ${vol.displayName}`}
                  disabled={isMutating}
                  onClick={() => onToggleVolume(vol.volumeId, !vol.enabled)}
                  className={`inline-flex h-6 w-11 shrink-0 cursor-pointer items-center rounded-full border transition-colors disabled:cursor-not-allowed disabled:opacity-50 ${
                    vol.enabled
                      ? "border-[var(--color-accent)] bg-[var(--color-accent)]"
                      : "border-[#566380] bg-[var(--color-bg-canvas)]"
                  }`}
                >
                  <span
                    aria-hidden="true"
                    className={`inline-block h-4 w-4 transform rounded-full transition-transform ${
                      vol.enabled
                        ? "translate-x-5 bg-[var(--color-accent-ink)]"
                        : "translate-x-1 bg-[var(--color-text-secondary)]"
                    }`}
                  />
                </button>
              </div>
            );
          })}
        </div>
      ) : null}

      {/* System Tray & Window-Close Guide */}
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] px-3.5 py-2.5 text-[11px] text-[var(--color-text-secondary)]">
        <div className="flex items-start gap-2">
          <Info
            className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-accent)]"
            aria-hidden="true"
          />
          <span>
            <strong className="text-[var(--color-text-primary)]">
              System Tray Controls:
            </strong>{" "}
            {!trayAvailable ? (
              <>
                Windows system tray icon could not be registered — closing the
                window (&times;) keeps GRAVITY accessible in the taskbar instead
                of hiding it. Use <strong>Quit GRAVITY</strong> (or turn off
                Close-to-Tray in Settings) to exit completely.
              </>
            ) : (
              <>
                {anyEnabled && closeToTray
                  ? "Closing the window (×) keeps lightweight monitoring active in the Windows system tray."
                  : "When no drives are monitored (or Close-to-Tray is turned off in Settings), closing the window exits GRAVITY completely."}{" "}
                Right-click the GRAVITY tray icon anytime to view last-checked
                status, <strong>Pause / Resume Monitoring</strong>, or{" "}
                <strong>Quit GRAVITY</strong>.
              </>
            )}
          </span>
        </div>

        {onQuitApp ? (
          <Button
            variant="ghost"
            size="sm"
            onClick={onQuitApp}
            icon={<Power className="h-3.5 w-3.5" aria-hidden="true" />}
          >
            Quit GRAVITY
          </Button>
        ) : null}
      </div>
    </Card>
  );
}
