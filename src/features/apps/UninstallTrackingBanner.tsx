import {
  CheckCircle2,
  ExternalLink,
  HardDrive,
  Info,
  Loader2,
  RefreshCw,
  TriangleAlert,
  X,
} from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import { Button } from "../../components/ui/Button";
import { formatBytes } from "../../services/format/bytes";
import { formatObservedDateTime } from "../../services/format/time";
import type { UninstallTrackingSession } from "../../types/installedApps";
import type { GravityIpcError } from "../../types/ipc";
import type { UnitSystem } from "../../types/settings";

export interface UninstallTrackingBannerProps {
  readonly session: UninstallTrackingSession | null;
  readonly isRetryingHandoff: boolean;
  readonly isCompletingMeasurement: boolean;
  readonly sessionError: GravityIpcError | null;
  readonly currentSelectedVolumeId: string | null;
  readonly unitSystem: UnitSystem;
  readonly onDoneRescan: () => void;
  readonly onRetryHandoff: () => void;
  readonly onCancelTracking: () => void;
  readonly onDismissMeasured: () => void;
}

function formatSignedDelta(deltaBytes: number, unitSystem: UnitSystem): string {
  if (deltaBytes === 0) {
    return "0 B (No change)";
  }
  const absText = formatBytes(Math.abs(deltaBytes), unitSystem);
  if (deltaBytes > 0) {
    return `+${absText} (${absText} more free)`;
  }
  return `-${absText} (${absText} less free)`;
}

export function UninstallTrackingBanner({
  session,
  isRetryingHandoff,
  isCompletingMeasurement,
  sessionError,
  currentSelectedVolumeId,
  unitSystem,
  onDoneRescan,
  onRetryHandoff,
  onCancelTracking,
  onDismissMeasured,
}: UninstallTrackingBannerProps) {
  if (!session || session.status === "cancelled") {
    return null;
  }

  const baseline = session.baseline;
  const measurement = session.measurement;
  const viewingDifferentDrive =
    baseline !== null &&
    currentSelectedVolumeId !== null &&
    currentSelectedVolumeId !== baseline.volumeId;

  const isBusy =
    session.status === "running_uninstaller" ||
    session.status === "rescanning" ||
    isCompletingMeasurement ||
    isRetryingHandoff;

  const isVerifiedRemoved =
    measurement?.completionVerification === "no_longer_detected";

  return (
    <section
      role="region"
      aria-label="Uninstall space tracking"
      data-testid="uninstall-tracking-banner"
      className="rounded-[var(--radius-md)] border border-[var(--color-border-strong)] bg-[var(--color-bg-surface)] p-4 text-xs shadow-sm"
    >
      {/* Top Row */}
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex min-w-0 items-start gap-2.5">
          {session.status === "measured" ? (
            <CheckCircle2
              className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-accent-text)]"
              aria-hidden="true"
            />
          ) : session.status === "running_uninstaller" ||
            session.status === "rescanning" ||
            isCompletingMeasurement ? (
            <Loader2
              className="mt-0.5 h-4 w-4 shrink-0 animate-spin text-[var(--color-accent-text)]"
              aria-hidden="true"
            />
          ) : session.status === "handoff_failed" ||
            session.status === "measurement_incomplete" ? (
            <TriangleAlert
              className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-warning)]"
              aria-hidden="true"
            />
          ) : (
            <HardDrive
              className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-accent-text)]"
              aria-hidden="true"
            />
          )}

          <div className="min-w-0 space-y-1">
            <div className="flex flex-wrap items-center gap-2">
              <span className="font-semibold text-[var(--color-text-primary)]">
                {session.status === "measured"
                  ? `Space check after ${session.displayName}`
                  : session.status === "running_uninstaller"
                    ? `Running official uninstaller for ${session.displayName}…`
                    : session.status === "rescanning"
                      ? `Rescanning ${baseline?.driveLabel ?? "tracked drive"} for ${session.displayName}…`
                      : session.status === "handoff_failed"
                        ? `Could not start uninstall for ${session.displayName}`
                        : session.status === "measurement_incomplete"
                          ? `Could not finish checking space for ${session.displayName}`
                          : `Waiting for uninstall of ${session.displayName}`}
              </span>

              {baseline ? (
                <Badge variant="neutral">Tracked: {baseline.driveLabel}</Badge>
              ) : (
                <Badge variant="warning">Location unknown</Badge>
              )}

              {measurement ? (
                <span data-testid="uninstall-status-unverified-badge">
                  <Badge variant={isVerifiedRemoved ? "positive" : "warning"}>
                    {measurement.verificationLabel}
                  </Badge>
                </span>
              ) : null}

              {measurement?.rescanWasPartial ? (
                <span data-testid="uninstall-partial-scan-badge">
                  <Badge variant="warning">Partial scan</Badge>
                </span>
              ) : null}
            </div>

            {session.status === "awaiting_return" ? (
              <p className="leading-relaxed text-[var(--color-text-secondary)]">
                {session.verificationMessage
                  ? session.verificationMessage
                  : session.handoffInstructions}
              </p>
            ) : null}

            {session.status === "handoff_failed" && session.handoffError ? (
              <p className="leading-relaxed text-[var(--color-warning)]">
                {session.handoffError}
              </p>
            ) : null}

            {session.status === "measurement_incomplete" &&
            session.issueMessage ? (
              <p
                role="alert"
                className="leading-relaxed text-[var(--color-warning)]"
              >
                {session.issueMessage}
              </p>
            ) : null}

            {viewingDifferentDrive && baseline ? (
              <p className="text-[11px] text-[var(--color-text-muted)]">
                You are currently viewing another drive — space tracking remains
                bound to{" "}
                <strong className="text-[var(--color-text-primary)]">
                  {baseline.driveLabel}
                </strong>
                .
              </p>
            ) : null}
          </div>
        </div>

        {/* Actions */}
        <div className="flex flex-wrap items-center gap-2">
          {session.status === "awaiting_return" ? (
            <>
              <Button
                variant="primary"
                size="sm"
                disabled={isBusy}
                onClick={onDoneRescan}
                icon={<RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />}
              >
                Done &middot; Rescan and check space
              </Button>
              {session.routeKind !== "unsupported_route" ? (
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={isBusy}
                  onClick={onRetryHandoff}
                  icon={
                    <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" />
                  }
                >
                  Run uninstaller again
                </Button>
              ) : null}
              <Button
                variant="secondary"
                size="sm"
                disabled={isRetryingHandoff}
                onClick={onCancelTracking}
                icon={<X className="h-3.5 w-3.5" aria-hidden="true" />}
              >
                Cancel tracking
              </Button>
            </>
          ) : session.status === "handoff_failed" ? (
            <>
              <Button
                variant="primary"
                size="sm"
                disabled={isBusy}
                onClick={onRetryHandoff}
                icon={
                  <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" />
                }
              >
                Retry uninstall
              </Button>
              {baseline ? (
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={isBusy}
                  onClick={onDoneRescan}
                  icon={
                    <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
                  }
                >
                  Done &middot; Rescan and check space
                </Button>
              ) : null}
              <Button
                variant="secondary"
                size="sm"
                onClick={onCancelTracking}
                icon={<X className="h-3.5 w-3.5" aria-hidden="true" />}
              >
                Cancel tracking
              </Button>
            </>
          ) : session.status === "rescanning" ||
            session.status === "running_uninstaller" ? (
            <Button
              variant="secondary"
              size="sm"
              onClick={onCancelTracking}
              icon={<X className="h-3.5 w-3.5" aria-hidden="true" />}
            >
              Cancel tracking
            </Button>
          ) : session.status === "measurement_incomplete" ? (
            <>
              {session.retryable ? (
                <Button
                  variant="primary"
                  size="sm"
                  disabled={isBusy}
                  onClick={onDoneRescan}
                  icon={
                    <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
                  }
                >
                  Retry rescan
                </Button>
              ) : null}
              <Button
                variant="secondary"
                size="sm"
                onClick={onCancelTracking}
                icon={<X className="h-3.5 w-3.5" aria-hidden="true" />}
              >
                Cancel tracking
              </Button>
            </>
          ) : session.status === "measured" ? (
            <>
              <Button
                variant="secondary"
                size="sm"
                disabled={isBusy}
                onClick={onDoneRescan}
                icon={<RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />}
              >
                Check again
              </Button>
              <Button
                variant="secondary"
                size="sm"
                onClick={onDismissMeasured}
                icon={<X className="h-3.5 w-3.5" aria-hidden="true" />}
              >
                Dismiss
              </Button>
            </>
          ) : null}
        </div>
      </div>

      {/* Baseline summary while waiting or retrying */}
      {session.status !== "measured" && baseline ? (
        <div className="mt-3 flex flex-wrap items-center gap-x-5 gap-y-1 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-[11px] tabular-nums">
          <span>
            <span className="text-[var(--color-text-muted)]">Free before: </span>
            <strong className="text-[var(--color-text-primary)]">
              {baseline.isStableVolumeId && baseline.freeBytesBefore !== null
                ? formatBytes(baseline.freeBytesBefore, unitSystem)
                : "Unavailable"}
            </strong>
          </span>
          <span className="text-[var(--color-text-muted)]">
            Captured {formatObservedDateTime(baseline.capturedAt)}
          </span>
          {baseline.appEstimatedOnDiskBytes !== null ? (
            <span className="text-[var(--color-text-secondary)]">
              Pre-uninstall folder estimate:{" "}
              {formatBytes(baseline.appEstimatedOnDiskBytes, unitSystem)}
            </span>
          ) : null}
          {!baseline.isStableVolumeId && baseline.baselineUnavailableReason ? (
            <span
              data-testid="uninstall-unstable-baseline-note"
              className="w-full text-[var(--color-warning)]"
            >
              {baseline.baselineUnavailableReason}
            </span>
          ) : null}
        </div>
      ) : null}

      {/* Measured Before / After / Signed Delta Panel */}
      {session.status === "measured" && measurement ? (
        <div className="mt-3 space-y-2.5" data-testid="uninstall-measured-panel">
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2.5 tabular-nums">
              <div className="text-[11px] text-[var(--color-text-muted)]">
                Free before
              </div>
              <div
                data-testid="uninstall-free-before"
                className="mt-0.5 text-base font-semibold text-[var(--color-text-primary)]"
              >
                {formatBytes(measurement.freeBytesBefore, unitSystem)}
              </div>
            </div>

            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2.5 tabular-nums">
              <div className="text-[11px] text-[var(--color-text-muted)]">
                Free after
              </div>
              <div
                data-testid="uninstall-free-after"
                className="mt-0.5 text-base font-semibold text-[var(--color-text-primary)]"
              >
                {formatBytes(measurement.freeBytesAfter, unitSystem)}
              </div>
            </div>

            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2.5 tabular-nums">
              <div className="text-[11px] text-[var(--color-text-muted)]">
                Free space change
              </div>
              <div
                data-testid="uninstall-free-delta"
                className={`mt-0.5 text-base font-semibold ${
                  measurement.freeSpaceDeltaBytes > 0
                    ? "text-[var(--color-positive)]"
                    : measurement.freeSpaceDeltaBytes < 0
                      ? "text-[var(--color-warning)]"
                      : "text-[var(--color-text-primary)]"
                }`}
              >
                {formatSignedDelta(
                  measurement.freeSpaceDeltaBytes,
                  unitSystem,
                )}
              </div>
            </div>
          </div>

          <div className="flex flex-wrap items-start justify-between gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-[11px] text-[var(--color-text-secondary)]">
            <div className="flex items-start gap-2">
              <Info
                className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-accent-text)]"
                aria-hidden="true"
              />
              <div className="space-y-0.5">
                <div>{measurement.localPresenceNote}</div>
                {measurement.rescanWasPartial &&
                measurement.rescanCoverageNote ? (
                  <div
                    data-testid="uninstall-partial-scan-note"
                    className="text-[var(--color-warning)]"
                  >
                    {measurement.rescanCoverageNote}
                  </div>
                ) : null}
                <div className="text-[var(--color-text-muted)]">
                  {measurement.otherActivityNote}
                </div>
              </div>
            </div>

            {baseline?.appEstimatedOnDiskBytes !== null &&
            baseline?.appEstimatedOnDiskBytes !== undefined ? (
              <div className="shrink-0 text-[11px] text-[var(--color-text-muted)] tabular-nums">
                Scan folder estimate before:{" "}
                {formatBytes(baseline.appEstimatedOnDiskBytes, unitSystem)}
              </div>
            ) : null}
          </div>
        </div>
      ) : null}

      {sessionError &&
      (!session.issueMessage ||
        !session.issueMessage.includes(sessionError.message)) ? (
        <div
          role="alert"
          className="mt-2.5 rounded-[var(--radius-sm)] border border-[var(--color-warning-banner-border)] bg-[var(--color-warning-banner-bg)] px-3 py-2 text-[11px] text-[var(--color-warning)]"
        >
          {sessionError.message}
        </div>
      ) : null}
    </section>
  );
}
