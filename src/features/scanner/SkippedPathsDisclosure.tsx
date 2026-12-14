import { useId, useState } from "react";
import { ChevronDown, ChevronRight, ShieldAlert } from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import type { ScanSummary, SkipReason } from "../../types/scan";

export interface SkippedPathsDisclosureProps {
  readonly summary: ScanSummary;
}

function formatSkipReasonLabel(reason: SkipReason): string {
  switch (reason) {
    case "access_denied":
      return "Access Denied";
    case "junction_or_mount_point":
      return "Junction / Mount";
    case "symlink":
      return "Symbolic Link";
    case "other_reparse":
      return "Reparse Point";
    case "io_error":
      return "Read / I/O Error";
  }
}

export function SkippedPathsDisclosure({ summary }: SkippedPathsDisclosureProps) {
  const [expanded, setExpanded] = useState(false);
  const panelId = useId();

  const totalSkippedOrTransient =
    summary.skippedAccessDeniedCount +
    summary.skippedReparseCount +
    summary.skippedIoErrorCount +
    summary.vanishedDuringScanCount;

  if (totalSkippedOrTransient === 0) {
    return (
      <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs text-[var(--color-text-secondary)]">
        Zero inaccessible folders, reparse loops, or read errors encountered during this scan.
      </div>
    );
  }

  return (
    <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)]">
      <div className="flex flex-wrap items-center justify-between gap-2 px-3 py-2.5">
        <div className="flex flex-wrap items-center gap-2 text-xs">
          <ShieldAlert
            className="h-3.5 w-3.5 shrink-0 text-[var(--color-warning)]"
            aria-hidden="true"
          />
          <span className="font-semibold text-[var(--color-text-primary)]">
            Skipped &amp; Boundary Summary
          </span>
          {summary.skippedAccessDeniedCount > 0 ? (
            <Badge variant="warning">
              {summary.skippedAccessDeniedCount.toLocaleString()} permission-restricted
            </Badge>
          ) : null}
          {summary.skippedReparseCount > 0 ? (
            <Badge variant="neutral">
              {summary.skippedReparseCount.toLocaleString()} junctions/symlinks not followed
            </Badge>
          ) : null}
          {summary.skippedIoErrorCount > 0 ? (
            <Badge variant="negative">
              {summary.skippedIoErrorCount.toLocaleString()} I/O errors
            </Badge>
          ) : null}
          {summary.vanishedDuringScanCount > 0 ? (
            <Badge variant="neutral">
              {summary.vanishedDuringScanCount.toLocaleString()} vanished mid-scan
            </Badge>
          ) : null}
        </div>

        {summary.skippedSamples.length > 0 ? (
          <button
            type="button"
            aria-expanded={expanded}
            aria-controls={panelId}
            onClick={() => setExpanded((prev) => !prev)}
            className="inline-flex items-center gap-1 rounded px-2 py-1 text-xs font-medium text-[var(--color-accent)] hover:bg-[var(--color-bg-elevated)]"
          >
            {expanded ? (
              <>
                <ChevronDown className="h-3.5 w-3.5" aria-hidden="true" />
                <span>Hide sample paths</span>
              </>
            ) : (
              <>
                <ChevronRight className="h-3.5 w-3.5" aria-hidden="true" />
                <span>View sample paths ({summary.skippedSamples.length})</span>
              </>
            )}
          </button>
        ) : null}
      </div>

      {expanded && summary.skippedSamples.length > 0 ? (
        <div
          id={panelId}
          className="border-t border-[var(--color-border-subtle)] px-3 py-2.5"
        >
          <p className="mb-2 text-[11px] text-[var(--color-text-secondary)]">
            GRAVITY runs strictly read-only under standard user privileges and never follows directory junctions or symbolic links to prevent infinite loops and cross-volume double-counting.
          </p>
          <ul
            role="region"
            aria-label="Sample skipped paths"
            tabIndex={0}
            className="selectable max-h-44 space-y-1 overflow-y-auto rounded font-mono text-[11px]"
          >
            {summary.skippedSamples.map((sample, idx) => (
              <li
                key={`${sample.path}-${idx}`}
                className="flex items-center justify-between gap-3 rounded bg-[var(--color-bg-canvas)] px-2.5 py-1"
              >
                <span className="truncate text-[var(--color-text-primary)]">
                  {sample.path}
                </span>
                <span className="shrink-0 text-[10px] text-[var(--color-text-secondary)]">
                  {formatSkipReasonLabel(sample.reason)}
                  {sample.detail ? ` (${sample.detail})` : ""}
                </span>
              </li>
            ))}
          </ul>
        </div>
      ) : null}
    </div>
  );
}
