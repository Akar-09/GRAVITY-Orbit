import {
  ArrowLeftRight,
  HardDrive,
  Layers,
  Scale,
  ShieldAlert,
  TrendingDown,
  TrendingUp,
} from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import {
  formatBytes,
  formatSignedBytes,
  formatSignedExactBytes,
} from "../../services/format/bytes";
import type { SnapshotComparisonOverview } from "../../types/detective";
import type { UnitSystem } from "../../types/settings";

export interface DetectiveReconciliationCardsProps {
  readonly comparison: SnapshotComparisonOverview;
  readonly unitSystem: UnitSystem;
}

function describeMeasurementDifference(
  comparison: SnapshotComparisonOverview,
  unitSystem: UnitSystem,
): {
  readonly headline: string;
  readonly detail: string;
  readonly exactTitle: string | undefined;
} {
  const raw = comparison.measurementGapBytes;
  const { coverageSummary, hasCoverageUncertainty } = comparison;

  if (comparison.measurementGapRelation === "windows_unavailable") {
    return {
      headline: "Comparison unavailable",
      detail:
        "Reliable volume-wide Windows capacity was unavailable at one or both snapshot times.",
      exactTitle: undefined,
    };
  }

  const absGap = Math.abs(raw ?? 0);

  if (hasCoverageUncertainty) {
    let uncertaintyDetail: string;
    if (coverageSummary.newlyUnreadableFoldersCount > 0) {
      uncertaintyDetail = `Uncertain due to scan coverage: ${coverageSummary.newlyUnreadableFoldersCount.toLocaleString()} previously readable folder(s) (${formatBytes(coverageSummary.newlyUnreadableBaselineBytes, unitSystem)} in baseline) became unreadable in the newer scan. This arithmetic gap reflects coverage uncertainty rather than extra usage elsewhere.`;
    } else if (coverageSummary.newlyReadableFoldersCount > 0) {
      uncertaintyDetail = `Uncertain due to scan coverage: ${coverageSummary.newlyReadableFoldersCount.toLocaleString()} previously unreadable folder(s) (${formatBytes(coverageSummary.newlyReadableTargetBytes, unitSystem)} in newer scan) became readable. This arithmetic gap reflects coverage uncertainty rather than extra usage elsewhere.`;
    } else {
      uncertaintyDetail = `Uncertain due to scan coverage: skipped path counts changed (${coverageSummary.fromSkippedTotal.toLocaleString()} → ${coverageSummary.toSkippedTotal.toLocaleString()}). This arithmetic gap reflects coverage uncertainty rather than extra usage elsewhere.`;
    }

    return {
      headline:
        absGap === 0
          ? "0 B difference"
          : `${formatBytes(absGap, unitSystem)} difference`,
      detail: uncertaintyDetail,
      exactTitle:
        raw !== null
          ? `Windows used Δ minus scanned estimate Δ: ${formatSignedExactBytes(raw)}`
          : undefined,
    };
  }

  switch (comparison.measurementGapRelation) {
    case "windows_higher_than_scanned":
      return {
        headline: `${formatBytes(absGap, unitSystem)} difference`,
        detail:
          "Windows’ used-space change is higher than the scanned estimate change. Shared hard links, skipped paths, cluster rounding, and filesystem metadata can cause the two measurements to differ.",
        exactTitle:
          raw !== null
            ? `Windows used Δ minus scanned estimate Δ: ${formatSignedExactBytes(raw)}`
            : undefined,
      };
    case "scanned_higher_than_windows":
      return {
        headline: `${formatBytes(absGap, unitSystem)} difference`,
        detail:
          "The scanned estimate change is higher than Windows’ used-space change. Shared hard links, skipped paths, cluster rounding, and filesystem metadata can cause the two measurements to differ.",
        exactTitle:
          raw !== null
            ? `Windows used Δ minus scanned estimate Δ: ${formatSignedExactBytes(raw)}`
            : undefined,
      };
    case "exact_match":
      return {
        headline: "0 B difference",
        detail:
          "Windows’ used-space change and the scanned estimate change match (0 B arithmetic difference).",
        exactTitle: "0 bytes",
      };
  }
}

export function DetectiveReconciliationCards({
  comparison,
  unitSystem,
}: DetectiveReconciliationCardsProps) {
  const { fromSnapshot, toSnapshot, coverageSummary, hasCoverageUncertainty } =
    comparison;
  const winFreeDelta = comparison.windowsFreeDeltaBytes;
  const winUsedDelta = comparison.windowsUsedDeltaBytes;
  const scanAllocDelta = comparison.scannedAllocatedDeltaBytes;
  const gapInfo = describeMeasurementDifference(comparison, unitSystem);

  const freeColorClass =
    winFreeDelta === null
      ? "text-[var(--color-text-secondary)]"
      : winFreeDelta < 0
        ? "text-[var(--color-negative)]"
        : winFreeDelta > 0
          ? "text-[var(--color-positive)]"
          : "text-[var(--color-text-primary)]";

  const scanColorClass = hasCoverageUncertainty
    ? "text-[var(--color-warning)]"
    : scanAllocDelta > 0
      ? "text-[var(--color-negative)]"
      : scanAllocDelta < 0
        ? "text-[var(--color-positive)]"
        : "text-[var(--color-text-primary)]";

  return (
    <div className="space-y-3">
      {comparison.mountPointChanged ? (
        <div
          role="status"
          className="flex flex-wrap items-center gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-accent)] bg-[var(--color-accent-soft)] px-3 py-2 text-xs text-[var(--color-text-primary)]"
        >
          <ArrowLeftRight
            className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent)]"
            aria-hidden="true"
          />
          <span>
            Matched by stable Volume ID (
            <code className="font-mono text-[11px]">{comparison.volumeId}</code>
            ) across drive-letter change{" "}
            <strong className="font-mono">
              {fromSnapshot.mountPointAtScan}
            </strong>{" "}
            →{" "}
            <strong className="font-mono">
              {toSnapshot.mountPointAtScan}
            </strong>
            .
          </span>
        </div>
      ) : null}

      {hasCoverageUncertainty ? (
        <div
          role="status"
          className="flex items-start gap-2 rounded-[var(--radius-sm)] border border-[#F5C469]/40 bg-[var(--color-warning-soft)] px-3 py-2 text-xs text-[var(--color-text-primary)]"
        >
          <ShieldAlert
            className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-warning)]"
            aria-hidden="true"
          />
          <span>
            {coverageSummary.newlyUnreadableFoldersCount > 0 ? (
              <>
                <strong>Scan coverage changed (uncertain comparison):</strong>{" "}
                {coverageSummary.newlyUnreadableFoldersCount.toLocaleString()}{" "}
                folder(s) totaling{" "}
                <strong>
                  {formatBytes(
                    coverageSummary.newlyUnreadableBaselineBytes,
                    unitSystem,
                  )}
                </strong>{" "}
                in the baseline could not be read in the newer scan. Measured Windows change remains shown below, and the arithmetic gap reflects coverage uncertainty.
              </>
            ) : coverageSummary.newlyReadableFoldersCount > 0 ? (
              <>
                <strong>Scan coverage changed (uncertain comparison):</strong>{" "}
                {coverageSummary.newlyReadableFoldersCount.toLocaleString()}{" "}
                previously unreadable folder(s) totaling{" "}
                <strong>
                  {formatBytes(
                    coverageSummary.newlyReadableTargetBytes,
                    unitSystem,
                  )}
                </strong>{" "}
                became readable in the newer scan. Measured Windows change remains shown below alongside this coverage uncertainty.
              </>
            ) : (
              <>
                <strong>Scan coverage changed (uncertain comparison):</strong>{" "}
                skipped paths changed from{" "}
                {coverageSummary.fromSkippedTotal.toLocaleString()} to{" "}
                {coverageSummary.toSkippedTotal.toLocaleString()} between snapshots.
              </>
            )}
          </span>
        </div>
      ) : null}

      {comparison.partitionTotalChanged &&
      comparison.windowsTotalDeltaBytes !== null ? (
        <div
          role="status"
          className="flex flex-wrap items-center gap-2 rounded-[var(--radius-sm)] border border-[#F5C469]/40 bg-[var(--color-warning-soft)] px-3 py-2 text-xs text-[var(--color-text-primary)]"
        >
          <ShieldAlert
            className="h-3.5 w-3.5 shrink-0 text-[var(--color-warning)]"
            aria-hidden="true"
          />
          <span>
            Partition total capacity changed by{" "}
            <strong>
              {formatSignedBytes(comparison.windowsTotalDeltaBytes, unitSystem)}
            </strong>{" "}
            between snapshots. Measurement difference compares Windows used-space change with scanned estimate change.
          </span>
        </div>
      ) : null}

      <div className="grid grid-cols-1 gap-3 tabular-nums md:grid-cols-2 xl:grid-cols-4">
        {/* 1. Measured Windows Free-Space Change (Always Visible) */}
        <div
          title={
            winFreeDelta !== null
              ? `Measured Windows free-space change: ${formatSignedExactBytes(winFreeDelta)}`
              : undefined
          }
          className="selectable rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3"
        >
          <div className="flex items-center justify-between gap-2 text-[11px] text-[var(--color-text-secondary)]">
            <span className="inline-flex items-center gap-1.5">
              <HardDrive
                className="h-3.5 w-3.5 text-[var(--color-accent)]"
                aria-hidden="true"
              />
              Measured Windows free-space change
            </span>
          </div>
          <div className={`mt-1 text-base font-semibold ${freeColorClass}`}>
            {winFreeDelta !== null
              ? formatSignedBytes(winFreeDelta, unitSystem)
              : "Unavailable"}
          </div>
          <div className="mt-1 text-[11px] text-[var(--color-text-secondary)]">
            {fromSnapshot.volumeFreeBytesAtScan !== null &&
            toSnapshot.volumeFreeBytesAtScan !== null ? (
              <>
                Free:{" "}
                {formatBytes(fromSnapshot.volumeFreeBytesAtScan, unitSystem)} →{" "}
                {formatBytes(toSnapshot.volumeFreeBytesAtScan, unitSystem)}
                {winUsedDelta !== null ? (
                  <span className="block font-mono text-[10px]">
                    Windows used: {formatSignedBytes(winUsedDelta, unitSystem)}
                  </span>
                ) : null}
              </>
            ) : (
              "Windows volume-wide free space unavailable at capture"
            )}
          </div>
        </div>

        {/* 2. Net Scanned Estimated On-Disk Change */}
        <div
          title={`Estimated on-disk change: ${formatSignedExactBytes(scanAllocDelta)}`}
          className="selectable rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3"
        >
          <div className="flex items-center justify-between gap-2 text-[11px] text-[var(--color-text-secondary)]">
            <span className="inline-flex items-center gap-1.5">
              {scanAllocDelta >= 0 ? (
                <TrendingUp
                  className="h-3.5 w-3.5 text-[var(--color-accent)]"
                  aria-hidden="true"
                />
              ) : (
                <TrendingDown
                  className="h-3.5 w-3.5 text-[var(--color-positive)]"
                  aria-hidden="true"
                />
              )}
              Estimated on-disk size change
            </span>
            {hasCoverageUncertainty ? (
              <Badge variant="warning">Coverage Changed</Badge>
            ) : null}
          </div>
          <div className={`mt-1 text-base font-semibold ${scanColorClass}`}>
            {formatSignedBytes(scanAllocDelta, unitSystem)}
          </div>
          <div className="mt-1 text-[11px] text-[var(--color-text-secondary)]">
            {formatBytes(fromSnapshot.scannedAllocatedBytes, unitSystem)} →{" "}
            {formatBytes(toSnapshot.scannedAllocatedBytes, unitSystem)}
            <span className="block font-mono text-[10px]">
              Files:{" "}
              {comparison.filesCountDelta >= 0
                ? `+${comparison.filesCountDelta.toLocaleString()}`
                : comparison.filesCountDelta.toLocaleString()}{" "}
              · Logical:{" "}
              {formatSignedBytes(comparison.scannedLogicalDeltaBytes, unitSystem)}
            </span>
          </div>
        </div>

        {/* 3. Difference Between Measurements (Neutral Arithmetic Gap) */}
        <div
          title={gapInfo.exactTitle}
          className="selectable rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3"
        >
          <div className="flex items-center justify-between gap-2 text-[11px] text-[var(--color-text-secondary)]">
            <span className="inline-flex items-center gap-1.5">
              <Scale
                className="h-3.5 w-3.5 text-[var(--color-accent)]"
                aria-hidden="true"
              />
              Difference between measurements
            </span>
            {hasCoverageUncertainty ? (
              <Badge variant="warning">Uncertain</Badge>
            ) : null}
          </div>
          <div className="mt-1 text-sm font-semibold text-[var(--color-text-primary)]">
            {gapInfo.headline}
          </div>
          <p className="mt-1 text-[11px] leading-relaxed text-[var(--color-text-secondary)]">
            {gapInfo.detail}
          </p>
        </div>

        {/* 4. Scan Coverage & Grouping Uncertainty */}
        <div className="selectable rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3">
          <div className="flex items-center justify-between gap-2 text-[11px] text-[var(--color-text-secondary)]">
            <span className="inline-flex items-center gap-1.5">
              <Layers
                className="h-3.5 w-3.5 text-[var(--color-accent)]"
                aria-hidden="true"
              />
              Coverage &amp; uncertainty
            </span>
            {hasCoverageUncertainty ? (
              <Badge variant="warning">Coverage Changed</Badge>
            ) : (
              <Badge variant="neutral">Consistent</Badge>
            )}
          </div>
          <div className="mt-1 text-xs font-semibold text-[var(--color-text-primary)]">
            Skipped paths: {coverageSummary.fromSkippedTotal.toLocaleString()} →{" "}
            {coverageSummary.toSkippedTotal.toLocaleString()}
          </div>
          <div className="mt-1 space-y-0.5 text-[11px] text-[var(--color-text-secondary)]">
            <div>
              Access-flipped folders:{" "}
              <strong className="text-[var(--color-text-primary)]">
                {coverageSummary.coverageFlippedFoldersCount.toLocaleString()}
              </strong>
            </div>
            <div>
              Folders with &gt;200 grouped files:{" "}
              <strong className="text-[var(--color-text-primary)]">
                {coverageSummary.groupedRemainderFoldersCount.toLocaleString()}
              </strong>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
