import { AlertTriangle, RefreshCw } from "lucide-react";
import { Button } from "./Button";

export interface ErrorBannerProps {
  readonly title: string;
  readonly message: string;
  readonly details?: string | null | undefined;
  readonly onRetry?: (() => void) | undefined;
}

export function ErrorBanner({
  title,
  message,
  details,
  onRetry,
}: ErrorBannerProps) {
  return (
    <div
      role="alert"
      className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--radius-md)] border border-[#FF858D]/40 bg-[var(--color-negative-soft)] px-4 py-3 text-xs"
    >
      <div className="flex items-start gap-2.5">
        <AlertTriangle
          className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-negative)]"
          aria-hidden="true"
        />
        <div className="space-y-0.5">
          <p className="font-semibold text-[var(--color-text-primary)]">{title}</p>
          <p className="selectable text-[var(--color-text-secondary)]">{message}</p>
          {details ? (
            <p className="selectable font-mono text-[11px] text-[#FF858D]/90">
              {details}
            </p>
          ) : null}
        </div>
      </div>
      {onRetry ? (
        <Button
          variant="secondary"
          size="sm"
          onClick={onRetry}
          icon={<RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />}
        >
          Retry
        </Button>
      ) : null}
    </div>
  );
}
