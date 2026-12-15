import { type ReactNode, useEffect } from "react";
import {
  NAV_ITEMS,
  normalizeOrbitPage,
} from "../../features/navigation/navigationStore";
import { useSettingsStore } from "../../features/settings/settingsStore";
import { resolvePlatformProfile } from "../../services/platform/platform";
import type { VolumeInfo } from "../../types/drive";
import type { PageId } from "../../types/navigation";
import type { UserSettings } from "../../types/settings";
import { Titlebar } from "./Titlebar";

export interface AppShellProps {
  readonly activePage: PageId;
  readonly settings: UserSettings;
  readonly selectedVolume: VolumeInfo | null;
  readonly willHideToTray?: boolean | undefined;
  readonly willMinimizeFallback?: boolean | undefined;
  readonly alertBanner?: ReactNode;
  readonly onSelectPage: (page: PageId) => void;
  readonly onEscapeCancelActiveWork?: (() => boolean) | undefined;
  readonly children: ReactNode;
}

export function AppShell({
  activePage,
  settings,
  selectedVolume,
  willHideToTray = false,
  willMinimizeFallback = false,
  alertBanner,
  onSelectPage,
  onEscapeCancelActiveWork,
  children,
}: AppShellProps) {
  const normalizedActive = normalizeOrbitPage(activePage);
  const appInfo = useSettingsStore((s) => s.appInfo);
  const platformProfile = resolvePlatformProfile(appInfo);

  // Sync theme attribute onto <html> so modals/scrollbars reflect Dark vs Light immediately
  useEffect(() => {
    if (typeof document !== "undefined") {
      document.documentElement.dataset.theme = settings.appearance;
    }
  }, [settings.appearance]);

  // Support Alt+1 .. Alt+5 keyboard shortcuts and Escape scan cancellation
  useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented) {
        return;
      }
      if (
        event.key === "Escape" &&
        !event.altKey &&
        !event.ctrlKey &&
        !event.metaKey &&
        !event.shiftKey
      ) {
        // Only cancel background scan if no dialog or popup menu is currently open
        const openOverlay =
          typeof document !== "undefined"
            ? document.querySelector('[role="dialog"], [role="menu"]')
            : null;
        if (!openOverlay && onEscapeCancelActiveWork?.()) {
          event.preventDefault();
          return;
        }
      }

      const isAltCombo =
        event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey;
      const isMacCmdCombo =
        platformProfile.osFamily === "macos" &&
        event.metaKey &&
        !event.altKey &&
        !event.ctrlKey &&
        !event.shiftKey;
      if (!isAltCombo && !isMacCmdCombo) {
        return;
      }
      const index = Number.parseInt(event.key, 10) - 1;
      if (index >= 0 && index < NAV_ITEMS.length) {
        const target = NAV_ITEMS[index];
        if (target) {
          event.preventDefault();
          onSelectPage(target.id);
        }
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [onSelectPage, onEscapeCancelActiveWork, platformProfile.osFamily]);

  const isMyDrivePage = normalizedActive === "overview";

  return (
    <div
      data-theme={settings.appearance}
      data-density={settings.uiDensity}
      data-motion={settings.motionPreference}
      className="flex h-screen w-screen flex-col overflow-hidden bg-[var(--color-bg-canvas)] text-[var(--color-text-primary)]"
    >
      {/* Accessible skip link for keyboard users */}
      <a
        href="#gravity-main-content"
        className="sr-only focus:not-sr-only focus:absolute focus:top-2 focus:left-2 focus:z-50 focus:rounded focus:bg-[var(--color-accent)] focus:px-3 focus:py-1.5 focus:text-xs focus:font-semibold focus:text-[var(--color-accent-ink)]"
      >
        Skip to main content
      </a>

      <Titlebar
        activePage={normalizedActive}
        selectedVolume={selectedVolume}
        unitSystem={settings.unitSystem}
        showDriveSummary={settings.showHeaderDriveSummary}
        willHideToTray={willHideToTray}
        willMinimizeFallback={willMinimizeFallback}
        onSelectPage={onSelectPage}
      />

      <main
        id="gravity-main-content"
        tabIndex={-1}
        className="min-h-0 min-w-0 flex-1 overflow-y-auto focus:outline-none"
      >
        {isMyDrivePage ? (
          <div className="flex min-h-full flex-col">
            {alertBanner ? (
              <div className="bg-[var(--color-bg-hero)] px-6 pt-3 sm:px-8">
                <div className="mx-auto w-full max-w-[1380px]">
                  {alertBanner}
                </div>
              </div>
            ) : null}
            {children}
          </div>
        ) : (
          <div className="mx-auto flex w-full max-w-[1380px] flex-col gap-[var(--section-gap,16px)] px-6 py-5 sm:px-8 sm:py-6">
            {alertBanner}
            {children}
          </div>
        )}
      </main>
    </div>
  );
}
