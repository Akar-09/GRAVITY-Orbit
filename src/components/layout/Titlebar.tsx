import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import {
  Copy,
  Folder,
  Globe,
  HardDrive,
  History,
  Minus,
  Settings,
  Sparkles,
  Square,
  X,
} from "lucide-react";
import {
  NAV_ITEMS,
  normalizeOrbitPage,
} from "../../features/navigation/navigationStore";
import { useSettingsStore } from "../../features/settings/settingsStore";
import { formatBytesCompact } from "../../services/format/bytes";
import { isTauriRuntime } from "../../services/ipc/client";
import { resolvePlatformProfile } from "../../services/platform/platform";
import type { VolumeInfo } from "../../types/drive";
import type { PageId } from "../../types/navigation";
import type { UnitSystem } from "../../types/settings";
import { GravityMark } from "./GravityMark";

export interface TitlebarProps {
  readonly activePage: PageId;
  readonly selectedVolume: VolumeInfo | null;
  readonly unitSystem: UnitSystem;
  readonly showDriveSummary: boolean;
  readonly willHideToTray?: boolean | undefined;
  readonly willMinimizeFallback?: boolean | undefined;
  readonly onSelectPage: (page: PageId) => void;
}

const PRIMARY_TABS: readonly {
  readonly id: PageId;
  readonly label: string;
  readonly indexNum: number;
}[] = [
  { id: "overview", label: "My drive", indexNum: 1 },
  { id: "explorer", label: "Files", indexNum: 2 },
  { id: "cleanup", label: "Cleanup", indexNum: 3 },
  { id: "changes", label: "Changes", indexNum: 4 },
];

function NavTabIcon({ id }: { readonly id: PageId }) {
  switch (id) {
    case "overview":
      return <Globe className="h-4 w-4 shrink-0" aria-hidden="true" />;
    case "explorer":
      return <Folder className="h-4 w-4 shrink-0" aria-hidden="true" />;
    case "cleanup":
      return <Sparkles className="h-4 w-4 shrink-0" aria-hidden="true" />;
    case "changes":
    case "detective":
    case "history":
      return <History className="h-4 w-4 shrink-0" aria-hidden="true" />;
    default:
      return null;
  }
}

export function Titlebar({
  activePage,
  selectedVolume,
  unitSystem,
  showDriveSummary,
  willHideToTray = false,
  willMinimizeFallback = false,
  onSelectPage,
}: TitlebarProps) {
  const [isMaximized, setIsMaximized] = useState(false);
  const tabRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const normalizedActive = normalizeOrbitPage(activePage);
  const appInfo = useSettingsStore((s) => s.appInfo);
  const platformProfile = resolvePlatformProfile(appInfo);

  useEffect(() => {
    if (!isTauriRuntime()) {
      return;
    }

    let unlisten: (() => void) | undefined;
    let active = true;

    void (async () => {
      try {
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        const win = getCurrentWindow();
        const initialMax = await win.isMaximized();
        if (active) {
          setIsMaximized(initialMax);
        }
        unlisten = await win.onResized(async () => {
          const maximized = await win.isMaximized();
          if (active) {
            setIsMaximized(maximized);
          }
        });
      } catch {
        // Non-fatal outside desktop window context
      }
    })();

    return () => {
      active = false;
      if (unlisten) {
        unlisten();
      }
    };
  }, []);

  const handleMinimize = async () => {
    if (!isTauriRuntime()) return;
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().minimize();
  };

  const handleToggleMaximize = async () => {
    if (!isTauriRuntime()) return;
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    const win = getCurrentWindow();
    await win.toggleMaximize();
    setIsMaximized(await win.isMaximized());
  };

  const handleClose = async () => {
    if (!isTauriRuntime()) return;
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().close();
  };

  const handleNavKeyDown = (ev: KeyboardEvent<HTMLElement>, idx: number) => {
    if (ev.key === "ArrowRight") {
      ev.preventDefault();
      const next = (idx + 1) % PRIMARY_TABS.length;
      tabRefs.current[next]?.focus();
    } else if (ev.key === "ArrowLeft") {
      ev.preventDefault();
      const prev = (idx - 1 + PRIMARY_TABS.length) % PRIMARY_TABS.length;
      tabRefs.current[prev]?.focus();
    }
  };

  const cap = selectedVolume?.capacity ?? null;
  const settingsItem = NAV_ITEMS.find((n) => n.id === "settings");
  const isSettingsActive = normalizedActive === "settings";

  return (
    <header
      data-tauri-drag-region
      onDoubleClick={(event) => {
        const target = event.target as HTMLElement | null;
        if (target?.closest(".titlebar-no-drag, button, nav")) {
          return;
        }
        void handleToggleMaximize();
      }}
      className={`titlebar-drag relative flex h-[var(--titlebar-height)] shrink-0 items-center justify-between border-b border-[#1A2133] bg-[var(--color-bg-header)] text-[#F2F1FF] select-none ${
        platformProfile.usesMacosWindowChrome
          ? "pr-5 pl-20 sm:pr-6 sm:pl-24"
          : "pl-6 sm:pl-8"
      }`}
    >
      {/* Left: GRAVITY Brand Wordmark */}
      <div data-tauri-drag-region className="flex items-center gap-3">
        <button
          type="button"
          onClick={() => onSelectPage("overview")}
          aria-label="GRAVITY home — My drive"
          className="titlebar-no-drag flex cursor-pointer items-center gap-2.5 rounded-md py-1 pr-2 text-left transition-opacity hover:opacity-90 focus-visible:outline-2 focus-visible:outline-[#B3A6FF]"
        >
          <GravityMark className="h-5 w-5 shrink-0" />
          <span className="text-[13px] font-bold tracking-[0.22em] text-[#F5F4FF]">
            GRAVITY
          </span>
        </button>
      </div>

      {/* Center: Primary Orbit Navigation */}
      <nav
        aria-label="Primary navigation"
        className="titlebar-no-drag flex h-full items-stretch gap-1 sm:gap-5"
      >
        {PRIMARY_TABS.map((tab, idx) => {
          const isActive = normalizedActive === tab.id;
          return (
            <button
              key={tab.id}
              ref={(el) => {
                tabRefs.current[idx] = el;
              }}
              type="button"
              onClick={() => onSelectPage(tab.id)}
              onKeyDown={(ev) => handleNavKeyDown(ev, idx)}
              aria-current={isActive ? "page" : undefined}
              title={`${tab.label} (${platformProfile.navShortcutPrefix}${tab.indexNum})`}
              className={`relative flex h-full cursor-pointer items-center gap-2 px-2.5 text-[13px] transition-colors sm:px-3 ${
                isActive
                  ? "font-semibold text-[#F7F6FF]"
                  : "font-medium text-[#9DA6BE] hover:text-[#ECEBFF]"
              }`}
            >
              <NavTabIcon id={tab.id} />
              <span>{tab.label}</span>
              {isActive ? (
                <span
                  aria-hidden="true"
                  className=" absolute right-1 bottom-0 left-1 h-[2.5px] rounded-t-full bg-[#B4A7FF] shadow-[0_0_12px_rgba(180,167,255,0.6)]"
                />
              ) : null}
            </button>
          );
        })}
      </nav>

      {/* Right: Optional subtle drive pill, Settings gear, and native window controls */}
      <div className="titlebar-no-drag flex h-full shrink-0 items-center gap-1">
        {showDriveSummary &&
        selectedVolume &&
        normalizedActive === "settings" ? (
          <div
            aria-label="Selected drive summary"
            className="mr-1.5 hidden items-center gap-1.5 rounded-full border border-[#242E46] bg-[#121726] px-2.5 py-1 text-[11px] text-[#C8D0E5] tabular-nums lg:flex"
          >
            <HardDrive
              className="h-3.5 w-3.5 text-[#B4A7FF]"
              aria-hidden="true"
            />
            <span className="font-semibold text-white">
              {selectedVolume.displayName}
            </span>
            {selectedVolume.status === "ready" && cap ? (
              <span className="text-[#9AA3BC]">
                · {formatBytesCompact(cap.freeBytes, unitSystem)} free
              </span>
            ) : null}
          </div>
        ) : null}

        <button
          type="button"
          onClick={() => onSelectPage("settings")}
          aria-label="Settings"
          aria-current={isSettingsActive ? "page" : undefined}
          title={
            settingsItem
              ? `${settingsItem.label} (${platformProfile.navShortcutPrefix}5)`
              : "Settings"
          }
          className={`relative flex h-full w-10 cursor-pointer items-center justify-center transition-colors ${
            isSettingsActive
              ? "text-[#F7F6FF]"
              : "text-[#9DA6BE] hover:bg-[#171E30] hover:text-[#F2F1FF]"
          }`}
        >
          <Settings className="h-4 w-4" aria-hidden="true" />
          {isSettingsActive ? (
            <span
              aria-hidden="true"
              className="absolute right-2 bottom-0 left-2 h-[2.5px] rounded-t-full bg-[#B4A7FF]"
            />
          ) : null}
        </button>

        {!platformProfile.usesMacosWindowChrome ? (
          <div className="ml-1 flex h-full items-stretch border-l border-[#1A2133]">
            <button
              type="button"
              onClick={() => void handleMinimize()}
              aria-label="Minimize window"
              title="Minimize"
              className="flex w-11 items-center justify-center text-[#9DA6BE] transition-colors hover:bg-[#192136] hover:text-white"
            >
              <Minus className="h-3.5 w-3.5" aria-hidden="true" />
            </button>
            <button
              type="button"
              onClick={() => void handleToggleMaximize()}
              aria-label={isMaximized ? "Restore window" : "Maximize window"}
              title={isMaximized ? "Restore Down" : "Maximize"}
              className="flex w-11 items-center justify-center text-[#9DA6BE] transition-colors hover:bg-[#192136] hover:text-white"
            >
              {isMaximized ? (
                <Copy className="h-3.5 w-3.5" aria-hidden="true" />
              ) : (
                <Square className="h-3 w-3" aria-hidden="true" />
              )}
            </button>
            <button
              type="button"
              onClick={() => void handleClose()}
              aria-label="Close window"
              title={
                willHideToTray
                  ? "Hide to system tray (background monitoring active)"
                  : willMinimizeFallback
                    ? "Minimize to taskbar (system tray unavailable)"
                    : "Close"
              }
              className="flex w-11 items-center justify-center text-[#9DA6BE] transition-colors hover:bg-[#C42B1C] hover:text-white"
            >
              <X className="h-4 w-4" aria-hidden="true" />
            </button>
          </div>
        ) : null}
      </div>
    </header>
  );
}
