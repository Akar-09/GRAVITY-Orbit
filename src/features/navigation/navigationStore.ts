import { create } from "zustand";
import type { NavItemConfig, PageId } from "../../types/navigation";

export const NAV_ITEMS: readonly NavItemConfig[] = [
  {
    id: "overview",
    label: "My drive",
    shortHint: "Drive free space, Orbit folders, Size map, and quick review",
    shortcutLabel: "Alt+1",
  },
  {
    id: "explorer",
    label: "Files",
    shortHint: "Browse folders, filter files, inspect sizes, and remove unneeded files",
    shortcutLabel: "Alt+2",
  },
  {
    id: "cleanup",
    label: "Cleanup",
    shortHint: "Review verified temporary files and Quarantine Vault",
    shortcutLabel: "Alt+3",
  },
  {
    id: "changes",
    label: "Changes",
    shortHint: "Discover what changed on your drive, saved scans, and monitoring",
    shortcutLabel: "Alt+4",
  },
  {
    id: "settings",
    label: "Settings",
    shortHint: "Theme, storage units, monitoring intervals, and optional AI settings",
    shortcutLabel: "Alt+5",
  },
] as const;

export function normalizeOrbitPage(page: PageId): PageId {
  if (page === "detective" || page === "history") {
    return "changes";
  }
  return page;
}

export interface NavigationState {
  activePage: PageId;
  changesSubView: "overview" | "detective" | "history";
  setActivePage: (page: PageId) => void;
  setChangesSubView: (sub: "overview" | "detective" | "history") => void;
}

export const useNavigationStore = create<NavigationState>((set) => ({
  activePage: "overview",
  changesSubView: "overview",
  setActivePage: (page) =>
    set((prev) => {
      if (page === "detective") {
        return { activePage: "changes", changesSubView: "detective" };
      }
      if (page === "history") {
        return { activePage: "changes", changesSubView: "history" };
      }
      return {
        activePage: page,
        changesSubView: page === "changes" ? "overview" : prev.changesSubView,
      };
    }),
  setChangesSubView: (sub) => set({ changesSubView: sub }),
}));
