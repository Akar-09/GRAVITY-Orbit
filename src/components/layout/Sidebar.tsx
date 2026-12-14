import type { ReactNode } from "react";
import {
  Clock,
  FolderTree,
  LayoutDashboard,
  PanelLeftClose,
  PanelLeftOpen,
  Radar,
  Settings,
  Sparkles,
} from "lucide-react";
import { NAV_ITEMS } from "../../features/navigation/navigationStore";
import type { PageId } from "../../types/navigation";
import type { AiSummaryMode } from "../../types/settings";

export interface SidebarProps {
  readonly activePage: PageId;
  readonly collapsed: boolean;
  readonly aiSummaryMode?: AiSummaryMode | undefined;
  readonly onSelectPage: (page: PageId) => void;
  readonly onToggleCollapse: () => void;
}

const PAGE_ICONS: Record<PageId, ReactNode> = {
  overview: <LayoutDashboard className="h-4 w-4 shrink-0" aria-hidden="true" />,
  explorer: <FolderTree className="h-4 w-4 shrink-0" aria-hidden="true" />,
  changes: <Radar className="h-4 w-4 shrink-0" aria-hidden="true" />,
  detective: <Radar className="h-4 w-4 shrink-0" aria-hidden="true" />,
  history: <Clock className="h-4 w-4 shrink-0" aria-hidden="true" />,
  cleanup: <Sparkles className="h-4 w-4 shrink-0" aria-hidden="true" />,
  settings: <Settings className="h-4 w-4 shrink-0" aria-hidden="true" />,
};

export function Sidebar({
  activePage,
  collapsed,
  aiSummaryMode = "off",
  onSelectPage,
  onToggleCollapse,
}: SidebarProps) {
  return (
    <aside
      aria-label="Primary navigation"
      style={{
        width: collapsed
          ? "var(--sidebar-width-collapsed)"
          : "var(--sidebar-width-expanded)",
      }}
      className="flex h-full shrink-0 flex-col justify-between border-r border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] transition-[width] duration-[var(--transition-normal)]"
    >
      <nav aria-label="Application sections" className="flex flex-col gap-1 p-2.5">
        {NAV_ITEMS.map((item) => {
          const isActive = activePage === item.id;

          return (
            <div key={item.id} className="group relative">
              <button
                type="button"
                onClick={() => onSelectPage(item.id)}
                aria-current={isActive ? "page" : undefined}
                aria-label={collapsed ? `${item.label} (${item.shortcutLabel})` : undefined}
                title={collapsed ? undefined : `${item.shortHint} (${item.shortcutLabel})`}
                className={`relative flex h-9 w-full items-center rounded-[var(--radius-sm)] px-2.5 text-xs font-medium transition-colors duration-[var(--transition-fast)] ${
                  collapsed ? "justify-center" : "justify-between"
                } ${
                  isActive
                    ? "bg-[var(--color-accent-soft)] text-[var(--color-text-primary)]"
                    : "text-[var(--color-text-secondary)] hover:bg-[var(--color-bg-elevated)] hover:text-[var(--color-text-primary)]"
                }`}
              >
                {isActive ? (
                  <span
                    aria-hidden="true"
                    className="absolute top-1.5 bottom-1.5 left-0 w-[3px] rounded-r bg-[var(--color-accent)]"
                  />
                ) : null}

                <span className="flex items-center gap-2.5 truncate">
                  <span
                    className={
                      isActive
                        ? "text-[var(--color-accent)]"
                        : "text-[var(--color-text-secondary)] group-hover:text-[var(--color-text-primary)]"
                    }
                  >
                    {PAGE_ICONS[item.id]}
                  </span>
                  {!collapsed ? <span className="truncate">{item.label}</span> : null}
                </span>

                {!collapsed && item.phaseBadge ? (
                  <span className="rounded bg-[var(--color-bg-elevated)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--color-text-secondary)]">
                    {item.phaseBadge}
                  </span>
                ) : null}
              </button>

              {/* Visual flyout label when sidebar is collapsed (button already exposes aria-label) */}
              {collapsed ? (
                <div
                  aria-hidden="true"
                  className="pointer-events-none invisible absolute top-1/2 left-full z-50 ml-2 -translate-y-1/2 whitespace-nowrap rounded-[var(--radius-sm)] border border-[var(--color-border-strong)] bg-[var(--color-bg-elevated)] px-2.5 py-1.5 text-xs font-medium text-[var(--color-text-primary)] opacity-0 shadow-lg transition-opacity duration-[var(--transition-fast)] group-focus-within:visible group-focus-within:opacity-100 group-hover:visible group-hover:opacity-100"
                >
                  <span>{item.label}</span>
                  <span className="ml-2 font-mono text-[10px] text-[var(--color-text-secondary)]">
                    {item.shortcutLabel}
                  </span>
                </div>
              ) : null}
            </div>
          );
        })}
      </nav>

      {/* Bottom status & collapse toggle */}
      <div className="border-t border-[var(--color-border-subtle)] p-2.5">
        {!collapsed ? (
          <div className="mb-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] px-2.5 py-2 text-[11px]">
            <div className="flex items-center justify-between">
              <span className="font-medium text-[var(--color-text-primary)]">
                Local-First Mode
              </span>
              {aiSummaryMode === "off" ? (
                <span className="inline-flex items-center gap-1 text-[10px] text-[var(--color-positive)]">
                  <span className="h-1.5 w-1.5 rounded-full bg-[var(--color-positive)]" />
                  Offline
                </span>
              ) : (
                <span className="inline-flex items-center gap-1 text-[10px] text-[#C4BCFF]">
                  <span className="h-1.5 w-1.5 rounded-full bg-[var(--color-accent)]" />
                  Opt-In AI
                </span>
              )}
            </div>
            <p className="mt-0.5 text-[10px] text-[var(--color-text-secondary)]">
              {aiSummaryMode === "off"
                ? "Read-only volume inspection · Telemetry off"
                : "Paths & trees stay local · Per-send approval"}
            </p>
          </div>
        ) : null}

        <button
          type="button"
          onClick={onToggleCollapse}
          aria-expanded={!collapsed}
          aria-label={collapsed ? "Expand sidebar" : "Collapse sidebar"}
          title={collapsed ? "Expand sidebar" : "Collapse sidebar"}
          className={`flex h-8 w-full items-center rounded-[var(--radius-sm)] px-2.5 text-xs font-medium text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--color-bg-elevated)] hover:text-[var(--color-text-primary)] ${
            collapsed ? "justify-center" : "justify-between"
          }`}
        >
          {collapsed ? (
            <PanelLeftOpen className="h-4 w-4" aria-hidden="true" />
          ) : (
            <>
              <span>Collapse sidebar</span>
              <PanelLeftClose className="h-4 w-4" aria-hidden="true" />
            </>
          )}
        </button>
      </div>
    </aside>
  );
}
