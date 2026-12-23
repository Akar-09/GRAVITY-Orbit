import { CheckCircle2, Loader2, Trash2, TriangleAlert, X } from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import { Button } from "../../components/ui/Button";
import { Card } from "../../components/ui/Card";
import { ErrorBanner } from "../../components/ui/ErrorBanner";
import { formatBytes, formatSignedBytes } from "../../services/format/bytes";
import type { PermanentDeleteReport } from "../../types/cleanup";
import type { GravityIpcError } from "../../types/ipc";
import type { UnitSystem } from "../../types/settings";
import {
  formatDeleteSkipReasonBadge,
  type ManualRemovalRescanState,
} from "./manualDeleteStore";

export interface ManualDeleteReportBannerProps {
  readonly report: PermanentDeleteReport | null;
  readonly removalRescan?: ManualRemovalRescanState | null | undefined;
  readonly error: GravityIpcError | null;
  readonly unitSystem: UnitSystem;
  readonly onReviewPermanentDelete?:
    | ((volumeId: string, paths: readonly string[]) => void)
    | undefined;
  readonly onDismissReport: () => void;
  readonly onDismissError: () => void;
}

export function ManualDeleteReportBanner({
  report,
  removalRescan = null,
  error,
  unitSystem,
  onReviewPermanentDelete,
  onDismissReport,
  onDismissError,
}: ManualDeleteReportBannerProps) {
  if (!report && !error) {
    return null;
  }

  const isRecycleBin = report?.removalMode === "recycle_bin";
  const matchingRescan =
    report && removalRescan?.deletionId === report.deletionId
      ? removalRescan
      : null;

  const displayFreeBefore =
    matchingRescan?.freeBytesBefore ?? report?.volumeFreeBytesBefore ?? null;
  const displayFreeAfter =
    matchingRescan?.status === "completed"
      ? matchingRescan.freeBytesAfter
      : matchingRescan?.status === "rescanning"
        ? null
        : (report?.volumeFreeBytesAfter ?? null);
  const displayFreeDelta =
    matchingRescan?.status === "completed"
      ? matchingRescan.freeSpaceDeltaBytes
      : matchingRescan?.status === "rescanning"
        ? null
        : (report?.volumeFreeDeltaBytes ?? null);

  const unavailablePaths = report?.recycleBinUnavailablePaths ?? [];

  return (
    <div className="space-y-2.5">
      {error ? (
        <div className="relative">
          <ErrorBanner
            title="Removal could not proceed"
            message={error.message}
            details={error.details}
          />
          <button
            type="button"
            onClick={onDismissError}
            aria-label="Dismiss removal error"
            className="absolute top-2.5 right-2.5 rounded p-1 text-[var(--color-text-secondary)] hover:bg-[var(--color-bg-elevated)] hover:text-[var(--color-text-primary)]"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>
      ) : null}

      {report ? (
        <Card
          aria-label={
            isRecycleBin
              ? "Manual Recycle Bin report"
              : "Manual permanent deletion report"
          }
          data-testid="manual-removal-report-banner"
          className="space-y-3 border-[var(--color-border-strong)]"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2">
              {matchingRescan?.status === "rescanning" ? (
                <Loader2
                  className="h-4 w-4 animate-spin text-[var(--color-accent-text)]"
                  aria-hidden="true"
                />
              ) : report.skippedFilesCount > 0 ? (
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
                {isRecycleBin
                  ? `Recycle Bin Report — ${report.driveDisplayName}`
                  : `Permanent Deletion Report — ${report.driveDisplayName}`}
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
                {report.deletedFilesCount}{" "}
                {isRecycleBin ? "recycled" : "deleted"} &middot;{" "}
                {report.skippedFilesCount} skipped
              </Badge>
              {matchingRescan?.status === "rescanning" ? (
                <Badge variant="neutral">Refreshing drive scan…</Badge>
              ) : matchingRescan?.rescanWasPartial ? (
                <Badge variant="warning">Partial rescan</Badge>
              ) : null}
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

          <div className="grid grid-cols-1 gap-2 sm:grid-cols-4">
            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs tabular-nums">
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                {isRecycleBin
                  ? "Estimated Size Recycled"
                  : "Estimated Size Deleted"}
              </div>
              <div className="mt-0.5 font-mono font-semibold text-[var(--color-text-primary)]">
                {formatBytes(report.deletedAllocatedBytes, unitSystem)}
              </div>
              <div className="text-[10px] text-[var(--color-text-secondary)]">
                {report.deletedFilesCount} item(s) &middot;{" "}
                {formatBytes(report.deletedLogicalBytes, unitSystem)} logical
              </div>
            </div>

            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs tabular-nums">
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                Free before
              </div>
              <div
                data-testid="manual-removal-free-before"
                className="mt-0.5 font-mono font-semibold text-[var(--color-text-primary)]"
              >
                {displayFreeBefore !== null
                  ? formatBytes(displayFreeBefore, unitSystem)
                  : "Unavailable"}
              </div>
            </div>

            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs tabular-nums">
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                Free after
              </div>
              <div
                data-testid="manual-removal-free-after"
                className="mt-0.5 font-mono font-semibold text-[var(--color-text-primary)]"
              >
                {matchingRescan?.status === "rescanning"
                  ? "Rescanning…"
                  : displayFreeAfter !== null
                    ? formatBytes(displayFreeAfter, unitSystem)
                    : "Unavailable"}
              </div>
            </div>

            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs tabular-nums">
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                Free space change
              </div>
              <div
                data-testid="manual-removal-free-delta"
                className={`mt-0.5 font-mono font-semibold ${
                  displayFreeDelta !== null && displayFreeDelta > 0
                    ? "text-[var(--color-positive)]"
                    : displayFreeDelta !== null && displayFreeDelta < 0
                      ? "text-[var(--color-warning)]"
                      : "text-[var(--color-text-primary)]"
                }`}
              >
                {matchingRescan?.status === "rescanning"
                  ? "Checking…"
                  : displayFreeDelta !== null
                    ? formatSignedBytes(displayFreeDelta, unitSystem)
                    : "Unavailable"}
              </div>
              <div className="text-[10px] text-[var(--color-text-secondary)]">
                Measured directly by Windows
              </div>
            </div>
          </div>

          <p className="text-[11px] text-[var(--color-text-secondary)]">
            {report.freeSpaceExplanation}
            {matchingRescan?.note ? ` ${matchingRescan.note}` : ""}
          </p>

          {unavailablePaths.length > 0 ? (
            <div
              role="alert"
              data-testid="recycle-bin-unavailable-fallback-banner"
              className="flex flex-wrap items-center justify-between gap-2.5 rounded-[var(--radius-sm)] border border-[var(--color-warning-banner-border)] bg-[var(--color-warning-banner-bg)] px-3 py-2.5 text-xs"
            >
              <div className="space-y-0.5">
                <div className="font-semibold text-[var(--color-warning)]">
                  Recycle Bin was unavailable for{" "}
                  {unavailablePaths.length === 1
                    ? "1 item"
                    : `${unavailablePaths.length.toLocaleString()} items`}
                </div>
                <p className="text-[11px] text-[var(--color-text-secondary)]">
                  GRAVITY left{" "}
                  {unavailablePaths.length === 1 ? "that item" : "those items"}{" "}
                  untouched. You can choose permanent deletion separately if you
                  want to delete without the Recycle Bin.
                </p>
              </div>
              {onReviewPermanentDelete ? (
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() =>
                    onReviewPermanentDelete(report.volumeId, unavailablePaths)
                  }
                  icon={<Trash2 className="h-3.5 w-3.5" aria-hidden="true" />}
                >
                  Review for permanent deletion…
                </Button>
              ) : null}
            </div>
          ) : null}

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
                        ? isRecycleBin
                          ? "Moved to Recycle Bin"
                          : "Deleted"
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
