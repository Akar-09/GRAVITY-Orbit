import { type FormEvent, useState } from "react";
import {
  Bot,
  FolderSearch,
  HelpCircle,
  Loader2,
  Radar,
  ShieldCheck,
  Sparkles,
  TriangleAlert,
} from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import { Button } from "../../components/ui/Button";
import { Card } from "../../components/ui/Card";
import { ErrorBanner } from "../../components/ui/ErrorBanner";
import { Skeleton } from "../../components/ui/Skeleton";
import { formatSignedBytes } from "../../services/format/bytes";
import { formatObservedDateTime } from "../../services/format/time";
import type { VolumeInfo } from "../../types/drive";
import type { UserSettings } from "../../types/settings";
import type {
  StorageSummaryRequest,
  SummaryQuestionIntent,
} from "../../types/summary";
import { AiPayloadApprovalModal } from "./AiPayloadApprovalModal";
import type { VolumeSummaryView } from "./summaryStore";

export interface StorageSummaryPanelProps {
  readonly volume: VolumeInfo;
  readonly summaryView: VolumeSummaryView | undefined;
  readonly settings: UserSettings;
  readonly fromSnapshotId?: string | null | undefined;
  readonly toSnapshotId?: string | null | undefined;
  readonly hasActiveSnapshotPair?: boolean | undefined;
  readonly compact?: boolean | undefined;
  readonly onAskQuestion: (request: StorageSummaryRequest) => void;
  readonly onRequestAiPreview: (request: StorageSummaryRequest) => void;
  readonly onCancelAiPreview: () => void;
  readonly onApproveAiSend: () => void;
  readonly onDismissAiError: () => void;
  readonly onInspectLocalFolder?:
    | ((relativePath: string) => void)
    | undefined;
  readonly onOpenDetective?: (() => void) | undefined;
  readonly onOpenSettings?: (() => void) | undefined;
}

const QUESTION_PRESETS: readonly {
  intent: SummaryQuestionIntent;
  label: string;
  requiresPair?: boolean;
}[] = [
  { intent: "since_baseline", label: "What changed since baseline?" },
  {
    intent: "selected_comparison",
    label: "Explain active comparison",
    requiresPair: true,
  },
  { intent: "recent_drops", label: "Recent drops & alerts" },
  { intent: "runway_outlook", label: "Runway outlook" },
];

export function StorageSummaryPanel({
  volume,
  summaryView,
  settings,
  fromSnapshotId = null,
  toSnapshotId = null,
  hasActiveSnapshotPair = false,
  compact = false,
  onAskQuestion,
  onRequestAiPreview,
  onCancelAiPreview,
  onApproveAiSend,
  onDismissAiError,
  onInspectLocalFolder,
  onOpenDetective,
  onOpenSettings,
}: StorageSummaryPanelProps) {
  const [questionDraft, setQuestionDraft] = useState("");

  const report = summaryView?.report ?? null;
  const summary = report?.builtInSummary ?? null;
  const isLoading = summaryView?.isLoadingSummary ?? false;
  const summaryError = summaryView?.summaryError ?? null;
  const pendingPreview = summaryView?.pendingPreview ?? null;
  const isBuildingPreview = summaryView?.isBuildingPreview ?? false;
  const isSendingAi = summaryView?.isSendingAi ?? false;
  const aiExplanation = summaryView?.aiExplanation ?? null;
  const aiError = summaryView?.aiError ?? null;

  const buildRequest = (
    intent?: SummaryQuestionIntent,
    customQuestion?: string,
  ): StorageSummaryRequest => {
    const req: StorageSummaryRequest = {
      volumeId: volume.volumeId,
      ...(intent !== undefined ? { questionIntent: intent } : {}),
      ...(customQuestion !== undefined && customQuestion.trim().length > 0
        ? { userQuestion: customQuestion.trim() }
        : {}),
      ...(fromSnapshotId ? { fromSnapshotId } : {}),
      ...(toSnapshotId ? { toSnapshotId } : {}),
    };
    return req;
  };

  const handleSubmitQuestion = (event: FormEvent) => {
    event.preventDefault();
    const trimmed = questionDraft.trim();
    if (!trimmed) {
      onAskQuestion(buildRequest(summary?.resolvedIntent ?? "since_baseline"));
      return;
    }
    onAskQuestion(buildRequest(undefined, trimmed));
  };

  const handleSelectPreset = (intent: SummaryQuestionIntent) => {
    setQuestionDraft("");
    onAskQuestion(buildRequest(intent));
  };

  return (
    <Card className="space-y-3">
      {/* Header & Provenance Badges */}
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="space-y-0.5">
          <div className="flex flex-wrap items-center gap-2">
            <HelpCircle
              className="h-4 w-4 text-[var(--color-accent)]"
              aria-hidden="true"
            />
            <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
              {compact
                ? "Evidence-Backed Storage Summary"
                : "Ask Storage Detective"}
            </h2>
            <Badge variant="positive">Built-In Offline Summary</Badge>
            {summary && summary.uncertainties.length > 0 ? (
              <Badge variant="warning">
                {summary.uncertainties.length} Uncertainty Note
                {summary.uncertainties.length === 1 ? "" : "s"}
              </Badge>
            ) : null}
          </div>
          <p className="text-xs text-[var(--color-text-secondary)]">
            Grounded in recorded Windows capacity readings, saved snapshot comparisons, alerts, and runway forecasts on{" "}
            <strong className="text-[var(--color-text-primary)]">
              {volume.displayName}
            </strong>
            .
          </p>
        </div>

        {compact && onOpenDetective ? (
          <Button
            variant="secondary"
            size="sm"
            onClick={onOpenDetective}
            icon={<Radar className="h-3.5 w-3.5" aria-hidden="true" />}
          >
            Ask in Detective
          </Button>
        ) : null}
      </div>

      {/* Preset Question Chips + Question Input (Full Mode) */}
      {!compact ? (
        <div className="space-y-2">
          <div
            role="group"
            aria-label="Preset storage questions"
            className="flex flex-wrap items-center gap-1.5"
          >
            {QUESTION_PRESETS.map((preset) => {
              const disabled =
                isLoading ||
                (Boolean(preset.requiresPair) && !hasActiveSnapshotPair);
              const isCurrent =
                summary?.resolvedIntent === preset.intent &&
                !summaryView?.lastRequest.userQuestion;
              return (
                <button
                  key={preset.intent}
                  type="button"
                  disabled={disabled}
                  onClick={() => handleSelectPreset(preset.intent)}
                  className={`rounded-full border px-2.5 py-1 text-[11px] font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-45 ${
                    isCurrent
                      ? "border-[var(--color-accent)] bg-[var(--color-accent-soft)] text-[var(--color-text-primary)]"
                      : "border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                  }`}
                >
                  {preset.label}
                </button>
              );
            })}
          </div>

          <form
            onSubmit={handleSubmitQuestion}
            className="flex flex-wrap items-center gap-2"
          >
            <label htmlFor="detective-summary-question" className="sr-only">
              Ask a storage question about this drive
            </label>
            <input
              id="detective-summary-question"
              type="text"
              maxLength={200}
              value={questionDraft}
              onChange={(e) => setQuestionDraft(e.target.value)}
              placeholder={`Ask e.g. "What changed on ${volume.driveLetter ? `${volume.driveLetter}:` : volume.displayName} since my baseline?"`}
              className="h-8 min-w-[240px] flex-1 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] px-2.5 text-xs text-[var(--color-text-primary)] placeholder:text-[var(--color-text-muted)]"
            />
            <Button
              type="submit"
              variant="secondary"
              size="sm"
              disabled={isLoading}
              icon={
                isLoading ? (
                  <Loader2
                    className="h-3.5 w-3.5 animate-spin"
                    aria-hidden="true"
                  />
                ) : (
                  <Radar className="h-3.5 w-3.5" aria-hidden="true" />
                )
              }
            >
              Ask Detective
            </Button>
          </form>
        </div>
      ) : null}

      {summaryError ? (
        <ErrorBanner
          title="Could not build storage summary"
          message={summaryError.message}
          details={summaryError.details}
          onRetry={() =>
            onAskQuestion(
              summaryView?.lastRequest ?? buildRequest("since_baseline"),
            )
          }
        />
      ) : null}

      {isLoading && !summary ? (
        <Skeleton className="h-[130px] w-full" />
      ) : summary ? (
        <div className="space-y-3">
          {/* Date & Drive Provenance Strip */}
          <div className="selectable flex flex-wrap items-center gap-x-3 gap-y-1 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-[11px] text-[var(--color-text-secondary)]">
            <span>
              Drive:{" "}
              <strong className="text-[var(--color-text-primary)]">
                {summary.driveDisplayName} ({summary.mountPoint})
              </strong>
            </span>
            {summary.fromTimestamp ? (
              <span>
                From:{" "}
                <strong className="text-[var(--color-text-primary)]">
                  {summary.fromLabel ?? "Baseline"} ·{" "}
                  {formatObservedDateTime(summary.fromTimestamp)}
                </strong>
              </span>
            ) : null}
            {summary.toTimestamp ? (
              <span>
                To:{" "}
                <strong className="text-[var(--color-text-primary)]">
                  {summary.toLabel ?? "Latest"} ·{" "}
                  {formatObservedDateTime(summary.toTimestamp)}
                </strong>
              </span>
            ) : null}
            <span>
              Live Reading:{" "}
              <strong className="text-[var(--color-text-primary)]">
                {formatObservedDateTime(summary.liveMeasuredAt)}
              </strong>
            </span>
          </div>

          {/* Built-In Narrative */}
          <div className="selectable space-y-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] p-3 text-xs">
            <div className="text-[11px] font-medium text-[var(--color-accent)]">
              Question: {summary.interpretedQuestion}
            </div>
            <h3 className="text-xs font-semibold text-[var(--color-text-primary)]">
              {summary.headline}
            </h3>
            <div className="space-y-1.5 leading-relaxed text-[var(--color-text-secondary)]">
              {(compact
                ? summary.answerParagraphs.slice(0, 2)
                : summary.answerParagraphs
              ).map((para, idx) => (
                <p key={idx}>{para}</p>
              ))}
            </div>
          </div>

          {/* Supporting Evidence Grid (Full Mode) */}
          {!compact && summary.evidenceFacts.length > 0 ? (
            <div className="grid grid-cols-1 gap-2 md:grid-cols-2 xl:grid-cols-3">
              {summary.evidenceFacts.map((fact) => (
                <div
                  key={fact.label}
                  className="selectable min-w-0 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-2.5 text-xs"
                >
                  <div className="text-[11px] text-[var(--color-text-secondary)]">
                    {fact.label}
                  </div>
                  <div className="mt-0.5 break-words font-semibold tabular-nums text-[var(--color-text-primary)]">
                    {fact.value}
                  </div>
                  <div className="mt-0.5 break-words text-[10px] text-[var(--color-text-muted)]">
                    {fact.sourceNote}
                  </div>
                </div>
              ))}
            </div>
          ) : null}

          {/* Local-Only Clickable Folder Hotspots */}
          {!compact &&
          summary.localHotspots.length > 0 &&
          onInspectLocalFolder ? (
            <div className="space-y-1.5">
              <div className="flex items-center justify-between text-[11px] text-[var(--color-text-secondary)]">
                <span>
                  Local Changed Folders (Paths stay strictly on this PC — select to inspect diff)
                </span>
              </div>
              <div className="flex flex-wrap gap-1.5">
                {summary.localHotspots.map((hotspot) => (
                  <button
                    key={hotspot.relativePath}
                    type="button"
                    onClick={() => onInspectLocalFolder(hotspot.relativePath)}
                    className="inline-flex max-w-full items-center gap-1.5 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-2.5 py-1 text-[11px] hover:border-[var(--color-accent)] hover:bg-[var(--color-bg-elevated)]"
                  >
                    <FolderSearch
                      className="h-3 w-3 shrink-0 text-[var(--color-accent)]"
                      aria-hidden="true"
                    />
                    <span className="truncate font-mono text-[var(--color-text-primary)]">
                      {hotspot.displayPath}
                    </span>
                    <span
                      className={`shrink-0 font-mono font-semibold tabular-nums ${
                        hotspot.allocatedDeltaBytes > 0
                          ? "text-[var(--color-warning)]"
                          : hotspot.allocatedDeltaBytes < 0
                            ? "text-[var(--color-positive)]"
                            : "text-[var(--color-text-secondary)]"
                      }`}
                    >
                      {formatSignedBytes(
                        hotspot.allocatedDeltaBytes,
                        settings.unitSystem,
                      )}
                    </span>
                    {hotspot.confidence !== "verified" ? (
                      <span className="shrink-0 rounded bg-[var(--color-warning-soft)] px-1 py-0.5 text-[9px] font-semibold text-[var(--color-warning)]">
                        Uncertain
                      </span>
                    ) : null}
                  </button>
                ))}
              </div>
            </div>
          ) : null}

          {/* Uncertainty & Coverage Disclosures */}
          {summary.uncertainties.length > 0 ? (
            <div className="space-y-1.5">
              {(compact
                ? summary.uncertainties.slice(0, 2)
                : summary.uncertainties
              ).map((u, idx) => (
                <div
                  key={`${u.kind}-${idx}`}
                  className="selectable flex items-start gap-2 rounded-[var(--radius-sm)] border border-[#F5C469]/35 bg-[var(--color-warning-soft)] px-3 py-2 text-xs text-[var(--color-text-primary)]"
                >
                  <TriangleAlert
                    className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-warning)]"
                    aria-hidden="true"
                  />
                  <div className="min-w-0 space-y-0.5">
                    <div className="font-semibold text-[var(--color-warning)]">
                      {u.title}
                    </div>
                    <p className="break-words text-[11px] leading-relaxed text-[var(--color-text-primary)]">
                      {u.detail}
                    </p>
                  </div>
                </div>
              ))}
            </div>
          ) : null}

          {/* Optional AI Mode Section (Full Mode) */}
          {!compact ? (
            <div className="space-y-2 border-t border-[var(--color-border-subtle)] pt-2.5">
              {settings.aiSummaryMode === "off" ? (
                <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-[var(--color-text-secondary)]">
                  <span className="inline-flex items-center gap-1.5">
                    <ShieldCheck
                      className="h-3.5 w-3.5 text-[var(--color-positive)]"
                      aria-hidden="true"
                    />
                    Optional AI mode is Off by default (100% offline). File contents, paths, and directory trees always stay local.
                  </span>
                  {onOpenSettings ? (
                    <button
                      type="button"
                      onClick={onOpenSettings}
                      className="font-medium text-[var(--color-accent)] hover:underline"
                    >
                      Configure Optional AI in Settings
                    </button>
                  ) : null}
                </div>
              ) : (
                <div className="space-y-2.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2 text-xs">
                      <Sparkles
                        className="h-3.5 w-3.5 text-[var(--color-accent)]"
                        aria-hidden="true"
                      />
                      <span className="font-medium text-[var(--color-text-primary)]">
                        Optional AI Explanation ({settings.aiSummaryMode === "local_loopback" ? "Local Loopback" : "External HTTPS"})
                      </span>
                      <span className="text-[11px] text-[var(--color-text-secondary)]">
                        Read-only · Paths &amp; trees excluded · Per-request approval
                      </span>
                    </div>

                    <Button
                      variant="secondary"
                      size="sm"
                      disabled={isBuildingPreview || isSendingAi}
                      onClick={() =>
                        onRequestAiPreview(
                          summaryView?.lastRequest ??
                            buildRequest(summary.resolvedIntent),
                        )
                      }
                      icon={
                        isBuildingPreview || isSendingAi ? (
                          <Loader2
                            className="h-3.5 w-3.5 animate-spin"
                            aria-hidden="true"
                          />
                        ) : (
                          <Bot className="h-3.5 w-3.5" aria-hidden="true" />
                        )
                      }
                    >
                      {isSendingAi
                        ? "Sending Approved Packet…"
                        : isBuildingPreview
                          ? "Preparing Sanitized Preview…"
                          : "Generate Optional AI Explanation…"}
                    </Button>
                  </div>

                  {aiError ? (
                    <ErrorBanner
                      title="Optional AI explanation unavailable — Built-In Offline Summary preserved"
                      message={aiError.message}
                      details={aiError.details}
                      onRetry={() => {
                        onDismissAiError();
                        onRequestAiPreview(
                          summaryView?.lastRequest ??
                            buildRequest(summary.resolvedIntent),
                        );
                      }}
                    />
                  ) : null}

                  {aiExplanation ? (
                    <div className="selectable space-y-2 rounded-[var(--radius-sm)] border border-[var(--color-border-accent)] bg-[var(--color-accent-soft)] p-3 text-xs">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex items-center gap-1.5 font-semibold text-[var(--color-accent)]">
                          <Bot className="h-3.5 w-3.5" aria-hidden="true" />
                          <span>
                            Optional AI Explanation (Based Only on Approved Measurements)
                          </span>
                        </div>
                        <span className="font-mono text-[10px] text-[var(--color-text-secondary)]">
                          {aiExplanation.endpointOrigin} · {aiExplanation.modelName} ·{" "}
                          {aiExplanation.payloadBytes} B sent
                        </span>
                      </div>
                      <div className="space-y-1.5 leading-relaxed text-[var(--color-text-primary)]">
                        {aiExplanation.explanationParagraphs.map((p, idx) => (
                          <p key={idx}>{p}</p>
                        ))}
                      </div>
                    </div>
                  ) : null}
                </div>
              )}
            </div>
          ) : null}
        </div>
      ) : null}

      {pendingPreview ? (
        <AiPayloadApprovalModal
          preview={pendingPreview}
          isSending={isSendingAi}
          onCancel={onCancelAiPreview}
          onApproveAndSend={onApproveAiSend}
          onOpenSettings={onOpenSettings}
        />
      ) : null}
    </Card>
  );
}
