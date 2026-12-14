import { useEffect, useRef } from "react";
import {
  CheckCircle2,
  Eye,
  Lock,
  Send,
  ShieldCheck,
  TriangleAlert,
  X,
} from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import { Button } from "../../components/ui/Button";
import type { AiPayloadPreviewResponse } from "../../types/summary";

export interface AiPayloadApprovalModalProps {
  readonly preview: AiPayloadPreviewResponse;
  readonly isSending: boolean;
  readonly onCancel: () => void;
  readonly onApproveAndSend: () => void;
  readonly onOpenSettings?: (() => void) | undefined;
}

function formatProviderLabel(
  format: AiPayloadPreviewResponse["providerFormat"],
): string {
  switch (format) {
    case "openai_compatible":
      return "OpenAI-Compatible Chat Completions";
    case "google_gemini":
      return "Google Gemini generateContent";
    case "ollama_chat":
      return "Ollama Local /api/chat";
  }
}

export function AiPayloadApprovalModal({
  preview,
  isSending,
  onCancel,
  onApproveAndSend,
  onOpenSettings,
}: AiPayloadApprovalModalProps) {
  const cancelBtnRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    cancelBtnRef.current?.focus();
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !isSending) {
        event.preventDefault();
        onCancel();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [isSending, onCancel]);

  const missingExternalKey =
    preview.mode === "external_https" && !preview.hasSavedApiKey;

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-4"
      role="dialog"
      aria-modal="true"
      aria-labelledby="ai-approval-modal-title"
    >
      <div className="flex max-h-[90vh] w-full max-w-2xl flex-col overflow-hidden rounded-[var(--radius-lg)] border border-[var(--color-border-strong)] bg-[var(--color-bg-surface)] shadow-2xl">
        {/* Modal Header */}
        <div className="flex items-start justify-between gap-3 border-b border-[var(--color-border-subtle)] px-4 py-3">
          <div className="space-y-1">
            <div className="flex flex-wrap items-center gap-2">
              <Eye
                className="h-4 w-4 text-[var(--color-accent)]"
                aria-hidden="true"
              />
              <h2
                id="ai-approval-modal-title"
                className="text-sm font-semibold text-[var(--color-text-primary)]"
              >
                Inspect &amp; Approve Outbound AI Measurement Packet
              </h2>
              <Badge
                variant={
                  preview.mode === "local_loopback" ? "positive" : "warning"
                }
              >
                {preview.mode === "local_loopback"
                  ? "Local Loopback Only"
                  : "External HTTPS"}
              </Badge>
            </div>
            <p className="text-xs text-[var(--color-text-secondary)]">
              Nothing has been sent yet. Review the exact destination, read-only system instruction, and JSON measurements below before approving a single request.
            </p>
          </div>

          <button
            type="button"
            disabled={isSending}
            onClick={onCancel}
            aria-label="Cancel and keep offline summary"
            className="rounded p-1 text-[var(--color-text-secondary)] hover:bg-[var(--color-bg-elevated)] hover:text-[var(--color-text-primary)]"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>

        {/* Scrollable Inspection Body */}
        <div className="min-h-0 flex-1 space-y-3 overflow-y-auto p-4 text-xs">
          {/* Destination Metadata */}
          <dl className="grid grid-cols-1 gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3 sm:grid-cols-2">
            <div className="min-w-0">
              <dt className="text-[11px] text-[var(--color-text-secondary)]">
                Destination Endpoint
              </dt>
              <dd className="selectable break-all font-mono text-[11px] font-semibold text-[var(--color-text-primary)]">
                {preview.endpointUrl}
              </dd>
            </div>
            <div className="min-w-0">
              <dt className="text-[11px] text-[var(--color-text-secondary)]">
                Model &amp; Protocol
              </dt>
              <dd className="selectable break-all font-mono text-[11px] text-[var(--color-text-primary)]">
                {preview.modelName} · {formatProviderLabel(preview.providerFormat)}
              </dd>
            </div>
            <div>
              <dt className="text-[11px] text-[var(--color-text-secondary)]">
                Outbound Payload Size
              </dt>
              <dd className="font-mono text-[11px] tabular-nums text-[var(--color-text-primary)]">
                {preview.payloadBytes.toLocaleString()} bytes (JSON measurements only)
              </dd>
            </div>
            <div>
              <dt className="text-[11px] text-[var(--color-text-secondary)]">
                Capabilities &amp; Transport Guard
              </dt>
              <dd className="inline-flex items-center gap-1 font-semibold text-[var(--color-positive)]">
                <Lock className="h-3 w-3" aria-hidden="true" />
                Read-only · 0 tools · Auto-redirects disabled
              </dd>
            </div>
          </dl>

          {missingExternalKey ? (
            <div
              role="alert"
              className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-sm)] border border-[#F5C469]/45 bg-[var(--color-warning-soft)] p-3 text-xs text-[var(--color-text-primary)]"
            >
              <div className="flex items-start gap-2">
                <TriangleAlert
                  className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-warning)]"
                  aria-hidden="true"
                />
                <span>
                  External HTTPS mode requires a saved API key in Settings before sending.
                </span>
              </div>
              {onOpenSettings ? (
                <Button variant="secondary" size="sm" onClick={onOpenSettings}>
                  Open Settings
                </Button>
              ) : null}
            </div>
          ) : null}

          {/* Local-Only Exclusion Checklist */}
          <div className="rounded-[var(--radius-sm)] border border-[var(--color-positive)]/35 bg-[var(--color-positive-muted)] p-3">
            <div className="mb-1.5 flex items-center gap-1.5 font-semibold text-[var(--color-positive)]">
              <ShieldCheck className="h-3.5 w-3.5" aria-hidden="true" />
              <span>Verified Local-Only Exclusions (Kept on This PC)</span>
            </div>
            <ul className="grid grid-cols-1 gap-1 sm:grid-cols-2">
              {preview.exclusionGuarantees.map((item) => (
                <li
                  key={item}
                  className="flex items-start gap-1.5 text-[11px] text-[var(--color-text-primary)]"
                >
                  <CheckCircle2
                    className="mt-0.5 h-3 w-3 shrink-0 text-[var(--color-positive)]"
                    aria-hidden="true"
                  />
                  <span>{item}</span>
                </li>
              ))}
            </ul>
          </div>

          {/* System Prompt */}
          <div className="space-y-1">
            <div className="font-semibold text-[var(--color-text-secondary)]">
              Read-Only System Instruction
            </div>
            <div className="selectable rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] p-2.5 text-[11px] leading-relaxed text-[var(--color-text-secondary)]">
              {preview.systemPrompt}
            </div>
          </div>

          {/* Exact Outbound JSON */}
          <div className="space-y-1">
            <div className="flex items-center justify-between">
              <span className="font-semibold text-[var(--color-text-primary)]">
                Exact Outbound JSON Payload
              </span>
              <span className="font-mono text-[10px] text-[var(--color-text-secondary)]">
                Verified byte-for-byte before send
              </span>
            </div>
            <pre
              data-testid="ai-exact-payload-json"
              className="selectable max-h-[240px] overflow-auto whitespace-pre-wrap break-words rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[#0A0E16] p-3 font-mono text-[11px] leading-relaxed text-[#D8E1F0]"
            >
              {preview.exactPayloadJson}
            </pre>
          </div>
        </div>

        {/* Footer Actions */}
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-4 py-3">
          <span className="text-[11px] text-[var(--color-text-secondary)]">
            One-time approval bound to destination, format, model &amp; payload; repeated sends require fresh approval.
          </span>
          <div className="flex items-center gap-2">
            <button
              ref={cancelBtnRef}
              type="button"
              disabled={isSending}
              onClick={onCancel}
              className="inline-flex h-8 items-center rounded-[var(--radius-sm)] border border-[var(--color-border-strong)] bg-[var(--color-bg-elevated)] px-3 text-xs font-medium text-[var(--color-text-primary)] hover:bg-[var(--color-bg-hover)] disabled:opacity-50"
            >
              Cancel (Keep Offline Summary)
            </button>
            <Button
              variant="primary"
              size="sm"
              disabled={isSending || missingExternalKey}
              onClick={onApproveAndSend}
              icon={<Send className="h-3.5 w-3.5" aria-hidden="true" />}
            >
              {isSending ? "Sending Approved Packet…" : "Approve & Send Once"}
            </Button>
          </div>
        </div>
      </div>
    </div>
  );
}
