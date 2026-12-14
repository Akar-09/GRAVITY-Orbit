export interface SkeletonProps {
  readonly className?: string;
}

export function Skeleton({ className = "" }: SkeletonProps) {
  return (
    <div
      aria-hidden="true"
      className={`animate-pulse rounded-[var(--radius-sm)] bg-[var(--color-bg-hover)] ${className}`}
    />
  );
}
