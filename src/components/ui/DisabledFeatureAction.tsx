import type { ReactNode } from "react";
import { Lock } from "lucide-react";

export interface DisabledFeatureActionProps {
  readonly label: string;
  readonly reason: string;
  readonly phaseTag: string;
  readonly icon?: ReactNode;
}

export function DisabledFeatureAction({
  label,
  reason,
  phaseTag,
  icon,
}: DisabledFeatureActionProps) {
  return (
    <div className="flex flex-col gap-1 rounded-[var(--radius-sm)] border border-dashed border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-2.5">
      <div className="flex items-center justify-between gap-2">
        <button
          type="button"
          disabled
          aria-disabled="true"
          title={`${label} — ${reason}`}
          className="inline-flex h-8 cursor-not-allowed items-center gap-1.5 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-elevated)] px-3 text-xs font-medium text-[var(--color-text-secondary)] opacity-65"
        >
          {icon ?? <Lock className="h-3.5 w-3.5 text-[var(--color-accent)]" aria-hidden="true" />}
          <span>{label}</span>
        </button>
        <span className="rounded bg-[var(--color-accent-soft)] px-1.5 py-0.5 font-mono text-[10px] font-medium text-[var(--color-accent)]">
          {phaseTag}
        </span>
      </div>
      <p className="text-[11px] leading-snug text-[var(--color-text-secondary)]">
        {reason}
      </p>
    </div>
  );
}
