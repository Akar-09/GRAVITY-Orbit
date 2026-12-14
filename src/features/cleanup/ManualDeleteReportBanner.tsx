import { CheckCircle2, TriangleAlert, X } from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import { Card } from "../../components/ui/Card";
import { ErrorBanner } from "../../components/ui/ErrorBanner";
import { formatBytes, formatSignedBytes } from "../../services/format/bytes";
import type { PermanentDeleteReport } from "../../types/cleanup";
import type { GravityIpcError } from "../../types/ipc";
import type { UnitSystem } from "../../types/settings";
import { formatDeleteSkipReasonBadge } from "./manualDeleteStore";

export interface ManualDeleteReportBannerProps {
  readonly report: PermanentDeleteReport | null;
  readonly error: GravityIpcError | null;
  readonly unitSystem: UnitSystem;
  readonly onDismissReport: () => void;
  readonly onDismissError: () => void;
}

export function ManualDeleteReportBanner({
  report,
  error,
  unitSystem,
  onDismissReport,
  onDismissError,
}: ManualDeleteReportBannerProps) {
  if (!report && !error) {
    return null;
  }

  return (
    <div className="space-y-2.5">
      {error ? (
        <div className="relative">
          <ErrorBanner
            title="Permanent deletion could not proceed"
            message={error.message}
            details={error.details}
          />
          <button
            type="button"
            onClick={onDismissError}
            aria-label="Dismiss permanent deletion error"
            className="absolute top-2.5 right-2.5 rounded p-1 text-[var(--color-text-secondary)] hover:bg-[var(--color-bg-elevated)] hover:text-[var(--color-text-primary)]"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>
      ) : null}

      {report ? (
        <Card
          aria-label="Manual permanent deletion report"
          className="space-y-3 border-[var(--color-border-strong)]"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2">
              {report.skippedFilesCount > 0 ? (
                <TriangleAlert
                  className="h-4 w-4 text-[var(--color-warning)]"
                  aria-hidden="true"
                />
              ) : (
                <CheckCircle2
                  className="h-4 w-4 text-[var(--color-positive)]"
                  aria-hidden="true"
                />
              )}
              <h2 className="text-xs font-semibold text-[var(--color-text-primary)]">
                Permanent Deletion Report — {report.driveDisplayName}
              </h2>
              <Badge
                variant={
                  report.skippedFilesCount === 0
                    ? "positive"
                    : report.deletedFilesCount > 0
                      ? "warning"
                      : "negative"
                }
              >
                {report.deletedFilesCount} deleted · {report.skippedFilesCount}{" "}
                skipped
              </Badge>
            </div>

            <button
              type="button"
              onClick={onDismissReport}
              aria-label="Dismiss deletion report"
              className="rounded p-1 text-[var(--color-text-secondary)] hover:bg-[var(--color-bg-elevated)] hover:text-[var(--color-text-primary)]"
            >
              <X className="h-4 w-4" aria-hidden="true" />
            </button>
          </div>

          <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs tabular-nums">
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                Estimated Size of Deleted Files
              </div>
              <div className="mt-0.5 font-mono font-semibold text-[var(--color-text-primary)]">
                {formatBytes(report.deletedAllocatedBytes, unitSystem)}
              </div>
              <div className="text-[10px] text-[var(--color-text-secondary)]">
                {report.deletedFilesCount} file(s) ·{" "}
                {formatBytes(report.deletedLogicalBytes, unitSystem)} logical
              </div>
            </div>

            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs tabular-nums">
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                Measured Change in Windows Free Space
              </div>
              <div className="mt-0.5 font-mono font-semibold text-[var(--color-positive)]">
                {report.volumeFreeDeltaBytes !== null
                  ? formatSignedBytes(report.volumeFreeDeltaBytes, unitSystem)
                  : "Unavailable"}
              </div>
              <div className="text-[10px] text-[var(--color-text-secondary)]">
                Measured directly via Windows volume query
              </div>
            </div>

            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs tabular-nums">
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                Refreshed Windows Free Space
              </div>
              <div className="mt-0.5 font-mono font-semibold text-[var(--color-text-primary)]">
                {report.volumeFreeBytesAfter !== null
                  ? formatBytes(report.volumeFreeBytesAfter, unitSystem)
                  : "Unavailable"}
              </div>
              {report.volumeFreeBytesBefore !== null &&
              report.volumeFreeBytesAfter !== null ? (
                <div className="text-[10px] text-[var(--color-text-secondary)]">
                  Before: {formatBytes(report.volumeFreeBytesBefore, unitSystem)}{" "}
                  → After: {formatBytes(report.volumeFreeBytesAfter, unitSystem)}
                </div>
              ) : null}
            </div>
          </div>

          <p className="text-[11px] text-[var(--color-text-secondary)]">
            {report.freeSpaceExplanation}
          </p>

          <div className="max-h-44 overflow-y-auto divide-y divide-[var(--color-border-subtle)] rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] text-[11px]">
            {report.itemOutcomes.map((outcome) => (
              <div
                key={`${outcome.candidateId}-${outcome.path}`}
                className="flex flex-wrap items-start justify-between gap-2 px-3 py-1.5"
              >
                <div className="min-w-0">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-semibold text-[var(--color-text-primary)]">
                      {outcome.name}
                    </span>
                    <Badge variant={outcome.deleted ? "positive" : "warning"}>
                      {outcome.deleted
                        ? "Deleted"
                        : formatDeleteSkipReasonBadge(outcome.skipReason)}
                    </Badge>
                  </div>
                  <div className="selectable break-all font-mono text-[var(--color-text-secondary)]">
                    {outcome.path}
                  </div>
                  {!outcome.deleted ? (
                    <div className="text-[var(--color-warning)]">
                      {outcome.message}
                    </div>
                  ) : null}
                </div>
                {outcome.deleted ? (
                  <span className="shrink-0 font-mono text-[var(--color-text-primary)] tabular-nums">
                    {formatBytes(outcome.allocatedBytes, unitSystem)}
                  </span>
                ) : null}
              </div>
            ))}
          </div>
        </Card>
      ) : null}
    </div>
  );
}
