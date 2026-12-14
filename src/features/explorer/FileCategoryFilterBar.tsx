import { Filter, X } from "lucide-react";
import { formatBytes } from "../../services/format/bytes";
import {
  type CategoryBreakdownItem,
  FILE_CATEGORY_META,
  type FileCategory,
} from "../../types/explorer";
import type { UnitSystem } from "../../types/settings";

export interface FileCategoryFilterBarProps {
  readonly categories: readonly CategoryBreakdownItem[];
  readonly activeCategory: FileCategory | null;
  readonly totalFilesCount: number;
  readonly filteredAllocatedBytes: number;
  readonly filteredFilesCount: number;
  readonly isLoading: boolean;
  readonly unitSystem: UnitSystem;
  readonly onSelectCategory: (category: FileCategory | null) => void;
}

export function FileCategoryFilterBar({
  categories,
  activeCategory,
  totalFilesCount,
  filteredAllocatedBytes,
  filteredFilesCount,
  isLoading,
  unitSystem,
  onSelectCategory,
}: FileCategoryFilterBarProps) {
  return (
    <div className="space-y-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2.5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-1.5 text-xs font-medium text-[var(--color-text-secondary)]">
          <Filter className="h-3.5 w-3.5 text-[var(--color-accent)]" aria-hidden="true" />
          <span>File-Type Filter</span>
        </div>

        {activeCategory !== null ? (
          <div className="flex items-center gap-2 text-xs tabular-nums">
            <span className="text-[var(--color-text-secondary)]">
              Showing{" "}
              <strong className="text-[var(--color-text-primary)]">
                {FILE_CATEGORY_META[activeCategory].label}
              </strong>
              :{" "}
              <strong className="text-[var(--color-text-primary)]">
                {formatBytes(filteredAllocatedBytes, unitSystem)}
              </strong>{" "}
              estimated on-disk size ({filteredFilesCount.toLocaleString()} files)
            </span>
            <button
              type="button"
              onClick={() => onSelectCategory(null)}
              className="inline-flex items-center gap-1 rounded border border-[var(--color-border-strong)] bg-[var(--color-bg-elevated)] px-2 py-0.5 text-[11px] font-medium text-[var(--color-text-primary)] hover:border-[var(--color-accent)]"
            >
              <X className="h-3 w-3" aria-hidden="true" />
              Clear filter
            </button>
          </div>
        ) : (
          <span className="text-[11px] text-[var(--color-text-secondary)]">
            Filter both the Storage Map and Explorer Table by file category
          </span>
        )}
      </div>

      <div
        role="group"
        aria-label="Filter items by file category"
        className="flex flex-wrap items-center gap-1.5 tabular-nums"
      >
        <button
          type="button"
          disabled={isLoading}
          aria-pressed={activeCategory === null}
          onClick={() => {
            if (activeCategory !== null) {
              onSelectCategory(null);
            }
          }}
          className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-[11px] font-medium transition-colors ${
            activeCategory === null
              ? "border-[var(--color-accent)] bg-[var(--color-accent)] text-[var(--color-accent-ink)]"
              : "border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] text-[var(--color-text-secondary)] hover:border-[var(--color-border-strong)] hover:text-[var(--color-text-primary)]"
          }`}
        >
          <span>All Types</span>
          <span className="opacity-80">({totalFilesCount.toLocaleString()})</span>
        </button>

        {categories.map((item) => {
          const meta = FILE_CATEGORY_META[item.category];
          const isSelected = activeCategory === item.category;

          return (
            <button
              key={item.category}
              type="button"
              disabled={isLoading}
              aria-pressed={isSelected}
              onClick={() =>
                onSelectCategory(isSelected ? null : item.category)
              }
              className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-[11px] font-medium transition-colors ${
                isSelected
                  ? "border-[var(--color-accent)] bg-[var(--color-accent)] text-[var(--color-accent-ink)]"
                  : "border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] text-[var(--color-text-secondary)] hover:border-[var(--color-border-strong)] hover:text-[var(--color-text-primary)]"
              }`}
            >
              <span
                aria-hidden="true"
                className="h-2 w-2 rounded-full"
                style={{
                  backgroundColor: isSelected ? "#0D111A" : meta.color,
                }}
              />
              <span>{meta.label}</span>
              <span className="opacity-85">
                {formatBytes(item.allocatedBytes, unitSystem)}
              </span>
            </button>
          );
        })}
      </div>
    </div>
  );
}
