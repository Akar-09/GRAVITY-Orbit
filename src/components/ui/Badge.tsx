import type { ReactNode } from "react";

export type BadgeVariant = "neutral" | "accent" | "positive" | "negative" | "warning";

export interface BadgeProps {
  readonly children: ReactNode;
  readonly variant?: BadgeVariant;
  readonly className?: string;
}

const VARIANT_CLASSES: Record<BadgeVariant, string> = {
  neutral:
    "bg-[var(--color-bg-elevated)] text-[var(--color-text-secondary)] border-[var(--color-border-subtle)]",
  accent:
    "bg-[var(--color-accent-soft)] text-[var(--color-accent-text)] border-[var(--color-border-accent)]",
  positive:
    "bg-[var(--color-positive-soft)] text-[var(--color-positive)] border-[var(--color-positive)]/30",
  negative:
    "bg-[var(--color-negative-soft)] text-[var(--color-negative)] border-[var(--color-negative)]/30",
  warning:
    "bg-[var(--color-warning-soft)] text-[var(--color-warning)] border-[var(--color-warning)]/35",
};

export function Badge({
  children,
  variant = "neutral",
  className = "",
}: BadgeProps) {
  return (
    <span
      className={`inline-flex items-center gap-1 rounded-full border px-2.5 py-0.5 text-[11px] font-medium tracking-wide ${VARIANT_CLASSES[variant]} ${className}`}
    >
      {children}
    </span>
  );
}
