import type { ReactNode } from "react";

export interface EmptyStateProps {
  readonly icon: ReactNode;
  readonly title: string;
  readonly description: string;
  readonly badge?: string;
  readonly footer?: ReactNode;
}

export function EmptyState({
  icon,
  title,
  description,
  badge,
  footer,
}: EmptyStateProps) {
  return (
    <div className="flex flex-col items-start justify-between gap-3 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-4">
      <div className="flex w-full items-start justify-between gap-3">
        <div className="flex items-start gap-3">
          <div
            className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border border-[var(--color-border-accent)] bg-[var(--color-accent-soft)] text-[var(--color-accent)]"
            aria-hidden="true"
          >
            {icon}
          </div>
          <div className="space-y-1">
            <h3 className="text-sm font-semibold text-[var(--color-text-primary)]">
              {title}
            </h3>
            <p className="selectable max-w-xl text-xs leading-relaxed text-[var(--color-text-secondary)]">
              {description}
            </p>
          </div>
        </div>
        {badge ? (
          <span className="shrink-0 rounded-full border border-[var(--color-border-accent)] bg-[var(--color-accent-soft)] px-2.5 py-0.5 text-[11px] font-medium text-[#C4BCFF]">
            {badge}
          </span>
        ) : null}
      </div>
      {footer ? <div className="w-full pt-1">{footer}</div> : null}
    </div>
  );
}
