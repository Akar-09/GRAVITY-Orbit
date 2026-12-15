import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { Bot, CheckCircle2, KeyRound, RotateCcw, Shield, Trash2 } from "lucide-react";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { Card } from "../components/ui/Card";
import { ErrorBanner } from "../components/ui/ErrorBanner";
import { formatBytes, unitSystemDescription } from "../services/format/bytes";
import { formatObservedDateTime } from "../services/format/time";
import { resolvePlatformProfile } from "../services/platform/platform";
import type { GravityIpcError } from "../types/ipc";
import type {
  AiProviderFormat,
  AiSummaryMode,
  AppearanceMode,
  AppInfo,
  MotionPreference,
  UiDensity,
  UnitSystem,
  UserSettings,
} from "../types/settings";
import type { AiProviderStatusSnapshot } from "../types/summary";

export interface SettingsPageProps {
  readonly settings: UserSettings;
  readonly appInfo: AppInfo | null;
  readonly isSaving: boolean;
  readonly error: GravityIpcError | null;
  readonly statusBanner: string | null;
  readonly aiProviderStatus?: AiProviderStatusSnapshot | null | undefined;
  readonly isUpdatingAiKey?: boolean | undefined;
  readonly aiKeyStatusMessage?: string | null | undefined;
  readonly aiKeyError?: GravityIpcError | null | undefined;
  readonly onUpdatePatch: (patch: Partial<UserSettings>) => void;
  readonly onRestoreDefaults: () => void;
  readonly onSaveAiApiKey?: ((rawKey: string) => Promise<boolean>) | undefined;
  readonly onClearAiApiKey?: (() => void) | undefined;
}

const SAMPLE_PREVIEW_BYTES = 255_250_657_280;

const UNIT_OPTIONS: readonly { id: UnitSystem; title: string }[] = [
  { id: "windows_binary", title: "Windows Binary (GB / TB · Base 1024)" },
  { id: "iec_binary", title: "IEC Technical Binary (GiB / TiB · Base 1024)" },
  { id: "si_decimal", title: "SI Decimal (GB / TB · Base 1000)" },
];

const APPEARANCE_OPTIONS: readonly {
  id: AppearanceMode;
  label: string;
  hint: string;
}[] = [
  {
    id: "dark",
    label: "Dark (Default)",
    hint: "Cool navy surfaces paired with the dark Orbit sky.",
  },
  {
    id: "light",
    label: "Light",
    hint: "Crisp light cards below a dark Orbit sky.",
  },
];

const DENSITY_OPTIONS: readonly { id: UiDensity; label: string; hint: string }[] = [
  {
    id: "compact",
    label: "Compact",
    hint: "High-density desktop spacing optimized for 1440 × 900.",
  },
  {
    id: "comfortable",
    label: "Comfortable",
    hint: "Generous card padding and breathing room.",
  },
];

const MOTION_OPTIONS: readonly {
  id: MotionPreference;
  label: string;
  hint: string;
}[] = [
  {
    id: "system",
    label: "Follow Windows System",
    hint: "Automatically honors Windows prefers-reduced-motion.",
  },
  {
    id: "reduced",
    label: "Reduced Motion",
    hint: "Disables chart and sidebar transitions immediately.",
  },
  {
    id: "full",
    label: "Lightweight Motion",
    hint: "Subtle 140–200ms desktop transitions.",
  },
];

const INTERVAL_OPTIONS: readonly { secs: number; label: string }[] = [
  { secs: 300, label: "5m" },
  { secs: 900, label: "15m (Default)" },
  { secs: 1800, label: "30m" },
  { secs: 3600, label: "60m" },
];

const DROP_THRESHOLD_GIB_OPTIONS: readonly { bytes: number; isDefault?: boolean }[] = [
  { bytes: 1 * 1024 * 1024 * 1024 },
  { bytes: 2 * 1024 * 1024 * 1024 },
  { bytes: 5 * 1024 * 1024 * 1024, isDefault: true },
  { bytes: 10 * 1024 * 1024 * 1024 },
  { bytes: 20 * 1024 * 1024 * 1024 },
];

const COOLDOWN_OPTIONS: readonly { secs: number; label: string }[] = [
  { secs: 1800, label: "30m" },
  { secs: 3600, label: "1h (Default)" },
  { secs: 10800, label: "3h" },
  { secs: 21600, label: "6h" },
];

const AI_MODE_OPTIONS: readonly {
  id: AiSummaryMode;
  label: string;
  hint: string;
}[] = [
  {
    id: "off",
    label: "Off (Default · 100% Offline)",
    hint: "Built-in deterministic storage summaries only. Zero outbound AI connections.",
  },
  {
    id: "local_loopback",
    label: "Local Loopback Only",
    hint: "Restricts optional read-only AI explanations strictly to 127.0.0.1 / localhost.",
  },
  {
    id: "external_https",
    label: "External HTTPS Provider",
    hint: "Requires TLS (https://) and shows the exact path-free JSON packet for your approval before every send.",
  },
];

const AI_FORMAT_OPTIONS: readonly {
  id: AiProviderFormat;
  label: string;
}[] = [
  { id: "openai_compatible", label: "OpenAI-Compatible (/v1/chat/completions)" },
  { id: "google_gemini", label: "Google Gemini (:generateContent)" },
  { id: "ollama_chat", label: "Ollama Local (/api/chat)" },
];

function handleRadioKeyNavigation<T extends string>(
  event: KeyboardEvent<HTMLElement>,
  options: readonly { id: T }[],
  currentValue: T,
  buttonRefs: readonly (HTMLButtonElement | null)[],
  onSelect: (next: T) => void,
): void {
  const currentIndex = options.findIndex((o) => o.id === currentValue);
  if (currentIndex === -1 || options.length === 0) {
    return;
  }

  let nextIndex: number | null = null;
  switch (event.key) {
    case "ArrowDown":
    case "ArrowRight":
      nextIndex = (currentIndex + 1) % options.length;
      break;
    case "ArrowUp":
    case "ArrowLeft":
      nextIndex = (currentIndex - 1 + options.length) % options.length;
      break;
    case "Home":
      nextIndex = 0;
      break;
    case "End":
      nextIndex = options.length - 1;
      break;
    default:
      return;
  }

  const nextOption = options[nextIndex];
  if (!nextOption) {
    return;
  }
  event.preventDefault();
  onSelect(nextOption.id);
  buttonRefs[nextIndex]?.focus();
}

export function SettingsPage({
  settings,
  appInfo,
  isSaving,
  error,
  statusBanner,
  aiProviderStatus = null,
  isUpdatingAiKey = false,
  aiKeyStatusMessage = null,
  aiKeyError = null,
  onUpdatePatch,
  onRestoreDefaults,
  onSaveAiApiKey,
  onClearAiApiKey,
}: SettingsPageProps) {
  const appearanceRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const unitRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const densityRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const motionRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const [endpointDraft, setEndpointDraft] = useState(settings.aiEndpointUrl);
  const [modelDraft, setModelDraft] = useState(settings.aiModelName);
  const [apiKeyDraft, setApiKeyDraft] = useState("");
  const platformProfile = resolvePlatformProfile(appInfo);

  useEffect(() => {
    setEndpointDraft(settings.aiEndpointUrl);
    setModelDraft(settings.aiModelName);
  }, [settings.aiEndpointUrl, settings.aiModelName]);

  const handleSelectAiMode = (mode: AiSummaryMode) => {
    if (mode === "off") {
      onUpdatePatch({ aiSummaryMode: "off" });
      return;
    }
    if (mode === "local_loopback") {
      const nextUrl =
        settings.aiEndpointUrl.trim().length > 0 &&
        (settings.aiEndpointUrl.includes("127.0.0.1") ||
          settings.aiEndpointUrl.includes("localhost"))
          ? settings.aiEndpointUrl
          : "http://127.0.0.1:11434/api/chat";
      const nextModel = settings.aiModelName.trim() || "llama3.2";
      onUpdatePatch({
        aiSummaryMode: "local_loopback",
        aiProviderFormat: "ollama_chat",
        aiEndpointUrl: nextUrl,
        aiModelName: nextModel,
      });
      return;
    }
    const nextUrl =
      settings.aiEndpointUrl.trim().startsWith("https://") &&
      !settings.aiEndpointUrl.includes("127.0.0.1") &&
      !settings.aiEndpointUrl.includes("localhost")
        ? settings.aiEndpointUrl
        : "https://api.openai.com/v1/chat/completions";
    const nextModel = settings.aiModelName.trim() || "gpt-4o-mini";
    onUpdatePatch({
      aiSummaryMode: "external_https",
      aiProviderFormat:
        settings.aiProviderFormat === "ollama_chat"
          ? "openai_compatible"
          : settings.aiProviderFormat,
      aiEndpointUrl: nextUrl,
      aiModelName: nextModel,
    });
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold tracking-tight text-[var(--color-text-primary)]">
            Settings
          </h1>
          <p className="text-xs text-[var(--color-text-secondary)]">
            Preferences are stored locally in SQLite and preserved across restarts.
          </p>
        </div>

        <Button
          variant="secondary"
          size="sm"
          disabled={isSaving}
          onClick={onRestoreDefaults}
          icon={<RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />}
        >
          Restore Defaults
        </Button>
      </div>

      {error ? (
        <ErrorBanner
          title="Could not save preferences"
          message={error.message}
          details={error.details}
        />
      ) : null}

      {statusBanner ? (
        <div
          role="status"
          aria-live="polite"
          className="flex items-center gap-2 rounded-[var(--radius-md)] border border-[#3DD9A0]/35 bg-[var(--color-positive-soft)] px-3.5 py-2 text-xs text-[var(--color-positive)]"
        >
          <CheckCircle2 className="h-4 w-4 shrink-0" aria-hidden="true" />
          <span>{statusBanner}</span>
        </div>
      ) : null}

      <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
        {/* Storage Units */}
        <Card className="space-y-3 lg:col-span-7">
          <div className="flex items-center justify-between">
            <div>
              <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                Storage Capacity Units
              </h2>
              <p className="text-xs text-[var(--color-text-secondary)]">
                Choose how raw integer byte counts are formatted across drives and charts.
              </p>
            </div>
            <Badge variant="accent">
              Preview: {formatBytes(SAMPLE_PREVIEW_BYTES, settings.unitSystem)}
            </Badge>
          </div>

          <div
            role="radiogroup"
            aria-label="Storage capacity unit convention"
            onKeyDown={(event) => {
              if (isSaving) return;
              handleRadioKeyNavigation(
                event,
                UNIT_OPTIONS,
                settings.unitSystem,
                unitRefs.current,
                (unitSystem) => onUpdatePatch({ unitSystem }),
              );
            }}
            className="space-y-2"
          >
            {UNIT_OPTIONS.map((opt, idx) => {
              const checked = settings.unitSystem === opt.id;
              return (
                <button
                  key={opt.id}
                  ref={(el) => {
                    unitRefs.current[idx] = el;
                  }}
                  type="button"
                  role="radio"
                  aria-checked={checked}
                  tabIndex={checked ? 0 : -1}
                  disabled={isSaving}
                  onClick={() => onUpdatePatch({ unitSystem: opt.id })}
                  className={`flex w-full items-start justify-between gap-3 rounded-[var(--radius-sm)] border p-3 text-left transition-colors ${
                    checked
                      ? "border-[var(--color-accent)] bg-[var(--color-accent-soft)]"
                      : "border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] hover:bg-[var(--color-bg-elevated)]"
                  }`}
                >
                  <div className="space-y-0.5">
                    <div className="text-xs font-semibold text-[var(--color-text-primary)]">
                      {opt.title}
                    </div>
                    <div className="text-[11px] text-[var(--color-text-secondary)]">
                      {unitSystemDescription(opt.id)}
                    </div>
                  </div>
                  <span className="shrink-0 font-mono text-xs font-semibold text-[var(--color-accent-text)] tabular-nums">
                    {formatBytes(SAMPLE_PREVIEW_BYTES, opt.id)}
                  </span>
                </button>
              );
            })}
          </div>
        </Card>

        {/* Sidebar & Chrome Preferences */}
        <Card className="space-y-3 lg:col-span-5">
          <div>
            <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
              Navigation &amp; Window Chrome
            </h2>
            <p className="text-xs text-[var(--color-text-secondary)]">
              Control sidebar layout and titlebar readouts.
            </p>
          </div>

          <div className="space-y-2.5">
            <label className="flex cursor-pointer items-center justify-between gap-3 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3">
              <div>
                <div className="text-xs font-semibold text-[var(--color-text-primary)]">
                  Compact Collapsed Sidebar
                </div>
                <div className="text-[11px] text-[var(--color-text-secondary)]">
                  Collapse navigation labels to icon-only rail with accessible tooltips.
                </div>
              </div>
              <input
                type="checkbox"
                checked={settings.sidebarCollapsed}
                disabled={isSaving}
                onChange={(e) =>
                  onUpdatePatch({ sidebarCollapsed: e.target.checked })
                }
                className="h-4 w-4 accent-[#A294FF]"
              />
            </label>

            <label className="flex cursor-pointer items-center justify-between gap-3 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3">
              <div>
                <div className="text-xs font-semibold text-[var(--color-text-primary)]">
                  Show Selected Drive in Titlebar
                </div>
                <div className="text-[11px] text-[var(--color-text-secondary)]">
                  Keep free and total space for the active drive visible across every page.
                </div>
              </div>
              <input
                type="checkbox"
                checked={settings.showHeaderDriveSummary}
                disabled={isSaving}
                onChange={(e) =>
                  onUpdatePatch({ showHeaderDriveSummary: e.target.checked })
                }
                className="h-4 w-4 accent-[#A294FF]"
              />
            </label>
          </div>
        </Card>

        {/* Appearance, Density & Motion */}
        <Card className="space-y-3 lg:col-span-6">
          <div>
            <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
              Appearance, Density &amp; Motion
            </h2>
            <p className="text-xs text-[var(--color-text-secondary)]">
              Dark-first high-contrast palette (`#0D111A` / `#171D2A` / `#A294FF`).
            </p>
          </div>

          <div className="space-y-3">
            <div>
              <span className="mb-1.5 block text-xs font-medium text-[var(--color-text-secondary)]">
                Color Theme
              </span>
              <div
                role="radiogroup"
                aria-label="Color theme"
                onKeyDown={(event) => {
                  if (isSaving) return;
                  handleRadioKeyNavigation(
                    event,
                    APPEARANCE_OPTIONS,
                    settings.appearance,
                    appearanceRefs.current,
                    (appearance) => onUpdatePatch({ appearance }),
                  );
                }}
                className="grid grid-cols-1 gap-2 @[380px]:grid-cols-2"
              >
                {APPEARANCE_OPTIONS.map((opt, idx) => {
                  const active = settings.appearance === opt.id;
                  return (
                    <button
                      key={opt.id}
                      ref={(el) => {
                        appearanceRefs.current[idx] = el;
                      }}
                      type="button"
                      role="radio"
                      aria-checked={active}
                      tabIndex={active ? 0 : -1}
                      disabled={isSaving}
                      onClick={() => onUpdatePatch({ appearance: opt.id })}
                      className={`cursor-pointer rounded-[var(--radius-sm)] border p-2.5 text-left transition-colors ${
                        active
                          ? "border-[var(--color-accent)] bg-[var(--color-accent-soft)]"
                          : "border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] hover:bg-[var(--color-bg-elevated)]"
                      }`}
                    >
                      <div className="text-xs font-semibold text-[var(--color-text-primary)]">
                        {opt.label}
                      </div>
                      <div className="mt-0.5 text-[11px] text-[var(--color-text-secondary)]">
                        {opt.hint}
                      </div>
                    </button>
                  );
                })}
              </div>
            </div>

            <div>
              <span className="mb-1.5 block text-xs font-medium text-[var(--color-text-secondary)]">
                Layout Density
              </span>
              <div
                role="radiogroup"
                aria-label="Layout density"
                onKeyDown={(event) => {
                  if (isSaving) return;
                  handleRadioKeyNavigation(
                    event,
                    DENSITY_OPTIONS,
                    settings.uiDensity,
                    densityRefs.current,
                    (uiDensity) => onUpdatePatch({ uiDensity }),
                  );
                }}
                className="grid grid-cols-1 gap-2 @[380px]:grid-cols-2"
              >
                {DENSITY_OPTIONS.map((opt, idx) => {
                  const active = settings.uiDensity === opt.id;
                  return (
                    <button
                      key={opt.id}
                      ref={(el) => {
                        densityRefs.current[idx] = el;
                      }}
                      type="button"
                      role="radio"
                      aria-checked={active}
                      tabIndex={active ? 0 : -1}
                      disabled={isSaving}
                      onClick={() => onUpdatePatch({ uiDensity: opt.id })}
                      className={`rounded-[var(--radius-sm)] border p-2.5 text-left ${
                        active
                          ? "border-[var(--color-accent)] bg-[var(--color-accent-soft)]"
                          : "border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] hover:bg-[var(--color-bg-elevated)]"
                      }`}
                    >
                      <div className="text-xs font-semibold text-[var(--color-text-primary)]">
                        {opt.label}
                      </div>
                      <div className="mt-0.5 text-[11px] text-[var(--color-text-secondary)]">
                        {opt.hint}
                      </div>
                    </button>
                  );
                })}
              </div>
            </div>

            <div>
              <span className="mb-1.5 block text-xs font-medium text-[var(--color-text-secondary)]">
                Motion Preference
              </span>
              <div
                role="radiogroup"
                aria-label="Motion preference"
                onKeyDown={(event) => {
                  if (isSaving) return;
                  handleRadioKeyNavigation(
                    event,
                    MOTION_OPTIONS,
                    settings.motionPreference,
                    motionRefs.current,
                    (motionPreference) => onUpdatePatch({ motionPreference }),
                  );
                }}
                className="grid grid-cols-1 gap-2 @[460px]:grid-cols-3"
              >
                {MOTION_OPTIONS.map((opt, idx) => {
                  const active = settings.motionPreference === opt.id;
                  return (
                    <button
                      key={opt.id}
                      ref={(el) => {
                        motionRefs.current[idx] = el;
                      }}
                      type="button"
                      role="radio"
                      aria-checked={active}
                      tabIndex={active ? 0 : -1}
                      disabled={isSaving}
                      onClick={() => onUpdatePatch({ motionPreference: opt.id })}
                      className={`rounded-[var(--radius-sm)] border p-2.5 text-left ${
                        active
                          ? "border-[var(--color-accent)] bg-[var(--color-accent-soft)]"
                          : "border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] hover:bg-[var(--color-bg-elevated)]"
                      }`}
                    >
                      <div className="text-xs font-semibold text-[var(--color-text-primary)]">
                        {opt.label}
                      </div>
                      <div className="mt-0.5 text-[11px] text-[var(--color-text-secondary)]">
                        {opt.hint}
                      </div>
                    </button>
                  );
                })}
              </div>
            </div>
          </div>
        </Card>

        {/* Background Monitoring, Alerts & System Tray */}
        <Card className="space-y-3 lg:col-span-12">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                Background Monitoring, Sudden-Drop Alerts &amp; System Tray
              </h2>
              <p className="text-xs text-[var(--color-text-secondary)]">
                Configure sampling cadence, sudden free-space drop sensitivity, alert cooldown, and close-to-tray behavior. Choose monitored drives on History or Overview.
              </p>
            </div>
            <Badge variant="accent">Phase 05 Active</Badge>
          </div>

          <div className="grid grid-cols-1 gap-4 lg:grid-cols-3">
            {/* Sampling Interval */}
            <div className="space-y-1.5">
              <span className="block text-xs font-medium text-[var(--color-text-secondary)]">
                Capacity Sampling Interval
              </span>
              <div
                role="group"
                aria-label="Capacity sampling interval"
                className="grid grid-cols-2 gap-2"
              >
                {INTERVAL_OPTIONS.map((opt) => {
                  const active = settings.monitoringIntervalSecs === opt.secs;
                  return (
                    <button
                      key={opt.secs}
                      type="button"
                      aria-pressed={active}
                      disabled={isSaving}
                      onClick={() =>
                        onUpdatePatch({ monitoringIntervalSecs: opt.secs })
                      }
                      className={`rounded-[var(--radius-sm)] border px-2.5 py-2 text-xs font-semibold transition-colors ${
                        active
                          ? "border-[var(--color-accent)] bg-[var(--color-accent-soft)] text-[var(--color-text-primary)]"
                          : "border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                      }`}
                    >
                      {opt.label}
                    </button>
                  );
                })}
              </div>
            </div>

            {/* Sudden-Drop Threshold */}
            <div className="space-y-1.5">
              <span className="block text-xs font-medium text-[var(--color-text-secondary)]">
                Sudden-Drop Alert Threshold
              </span>
              <div
                role="group"
                aria-label="Sudden-drop alert threshold"
                className="flex flex-wrap gap-1.5"
              >
                {DROP_THRESHOLD_GIB_OPTIONS.map((opt) => {
                  const active =
                    settings.suddenDropThresholdBytes === opt.bytes;
                  return (
                    <button
                      key={opt.bytes}
                      type="button"
                      aria-pressed={active}
                      disabled={isSaving}
                      onClick={() =>
                        onUpdatePatch({ suddenDropThresholdBytes: opt.bytes })
                      }
                      className={`rounded-[var(--radius-sm)] border px-2.5 py-2 text-xs font-semibold tabular-nums transition-colors ${
                        active
                          ? "border-[var(--color-accent)] bg-[var(--color-accent-soft)] text-[var(--color-text-primary)]"
                          : "border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                      }`}
                    >
                      {formatBytes(
                        opt.bytes,
                        settings.unitSystem,
                        settings.unitSystem === "si_decimal" ? 2 : 0,
                      )}
                      {opt.isDefault ? " (Default)" : ""}
                    </button>
                  );
                })}
              </div>
            </div>

            {/* Alert Cooldown */}
            <div className="space-y-1.5">
              <span className="block text-xs font-medium text-[var(--color-text-secondary)]">
                Alert Cooldown Window
              </span>
              <div
                role="group"
                aria-label="Alert cooldown window"
                className="grid grid-cols-2 gap-2"
              >
                {COOLDOWN_OPTIONS.map((opt) => {
                  const active = settings.alertCooldownSecs === opt.secs;
                  return (
                    <button
                      key={opt.secs}
                      type="button"
                      aria-pressed={active}
                      disabled={isSaving}
                      onClick={() =>
                        onUpdatePatch({ alertCooldownSecs: opt.secs })
                      }
                      className={`rounded-[var(--radius-sm)] border px-2.5 py-2 text-xs font-semibold transition-colors ${
                        active
                          ? "border-[var(--color-accent)] bg-[var(--color-accent-soft)] text-[var(--color-text-primary)]"
                          : "border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                      }`}
                    >
                      {opt.label}
                    </button>
                  );
                })}
              </div>
            </div>
          </div>

          <div className="grid grid-cols-1 gap-2.5 md:grid-cols-2">
            <label className="flex cursor-pointer items-center justify-between gap-3 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3">
              <div>
                <div className="text-xs font-semibold text-[var(--color-text-primary)]">
                  Windows Desktop Notifications for Sudden Drops
                </div>
                <div className="text-[11px] text-[var(--color-text-secondary)]">
                  Show a non-intrusive Windows notification identifying the drive, space lost, and period.
                </div>
              </div>
              <input
                type="checkbox"
                checked={settings.desktopNotificationsEnabled}
                disabled={isSaving}
                onChange={(e) =>
                  onUpdatePatch({
                    desktopNotificationsEnabled: e.target.checked,
                  })
                }
                className="h-4 w-4 accent-[#A294FF]"
              />
            </label>

            <label className="flex cursor-pointer items-center justify-between gap-3 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3">
              <div>
                <div className="text-xs font-semibold text-[var(--color-text-primary)]">
                  Keep Monitoring in System Tray on Window Close
                </div>
                <div className="text-[11px] text-[var(--color-text-secondary)]">
                  Hide to the system tray when closing the window while at least one drive is monitored.
                </div>
              </div>
              <input
                type="checkbox"
                checked={settings.closeToTrayWhenMonitoring}
                disabled={isSaving}
                onChange={(e) =>
                  onUpdatePatch({
                    closeToTrayWhenMonitoring: e.target.checked,
                  })
                }
                className="h-4 w-4 accent-[#A294FF]"
              />
            </label>
          </div>
        </Card>

        {/* Optional AI Storage Summaries */}
        <Card className="space-y-3 lg:col-span-12">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <div className="flex items-center gap-2">
                <Bot
                  className="h-4 w-4 text-[var(--color-accent)]"
                  aria-hidden="true"
                />
                <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                  Optional AI Storage Summaries (Read-Only · Off by Default)
                </h2>
              </div>
              <p className="text-xs text-[var(--color-text-secondary)]">
                GRAVITY always builds a deterministic offline summary first. If enabled, optional AI receives only approved numeric measurements — never file contents, paths, or directory trees — and has zero file or shell access.
              </p>
            </div>
            <Badge
              variant={
                settings.aiSummaryMode === "off" ? "positive" : "accent"
              }
            >
              {settings.aiSummaryMode === "off"
                ? "AI Mode Off · 100% Offline"
                : settings.aiSummaryMode === "local_loopback"
                  ? "Local Loopback Only"
                  : "External HTTPS · Per-Send Approval"}
            </Badge>
          </div>

          <div
            role="group"
            aria-label="Optional AI summary mode"
            className="grid grid-cols-1 gap-2 md:grid-cols-3"
          >
            {AI_MODE_OPTIONS.map((opt) => {
              const active = settings.aiSummaryMode === opt.id;
              return (
                <button
                  key={opt.id}
                  type="button"
                  aria-pressed={active}
                  disabled={isSaving}
                  onClick={() => handleSelectAiMode(opt.id)}
                  className={`rounded-[var(--radius-sm)] border p-3 text-left transition-colors ${
                    active
                      ? "border-[var(--color-accent)] bg-[var(--color-accent-soft)]"
                      : "border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] hover:bg-[var(--color-bg-elevated)]"
                  }`}
                >
                  <div className="text-xs font-semibold text-[var(--color-text-primary)]">
                    {opt.label}
                  </div>
                  <div className="mt-1 text-[11px] leading-relaxed text-[var(--color-text-secondary)]">
                    {opt.hint}
                  </div>
                </button>
              );
            })}
          </div>

          {settings.aiSummaryMode !== "off" ? (
            <div className="grid grid-cols-1 gap-3 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3 lg:grid-cols-12">
              <div className="space-y-2.5 lg:col-span-7">
                <div>
                  <label
                    htmlFor="ai-provider-format"
                    className="mb-1 block text-xs font-medium text-[var(--color-text-secondary)]"
                  >
                    API Request Format
                  </label>
                  <select
                    id="ai-provider-format"
                    value={settings.aiProviderFormat}
                    disabled={isSaving}
                    onChange={(e) =>
                      onUpdatePatch({
                        aiProviderFormat: e.target.value as AiProviderFormat,
                      })
                    }
                    className="h-8 w-full rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] px-2.5 text-xs text-[var(--color-text-primary)]"
                  >
                    {AI_FORMAT_OPTIONS.map((fmt) => (
                      <option key={fmt.id} value={fmt.id}>
                        {fmt.label}
                      </option>
                    ))}
                  </select>
                </div>

                <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
                  <div className="sm:col-span-2">
                    <label
                      htmlFor="ai-endpoint-url"
                      className="mb-1 block text-xs font-medium text-[var(--color-text-secondary)]"
                    >
                      Endpoint URL ({settings.aiSummaryMode === "local_loopback" ? "127.0.0.1 / localhost" : "https://"})
                    </label>
                    <input
                      id="ai-endpoint-url"
                      type="text"
                      value={endpointDraft}
                      disabled={isSaving}
                      onChange={(e) => setEndpointDraft(e.target.value)}
                      placeholder={
                        settings.aiSummaryMode === "local_loopback"
                          ? "http://127.0.0.1:11434/api/chat"
                          : "https://api.openai.com/v1/chat/completions"
                      }
                      className="h-8 w-full rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] px-2.5 font-mono text-xs text-[var(--color-text-primary)]"
                    />
                  </div>
                  <div>
                    <label
                      htmlFor="ai-model-name"
                      className="mb-1 block text-xs font-medium text-[var(--color-text-secondary)]"
                    >
                      Model Name
                    </label>
                    <input
                      id="ai-model-name"
                      type="text"
                      value={modelDraft}
                      disabled={isSaving}
                      onChange={(e) => setModelDraft(e.target.value)}
                      placeholder="gpt-4o-mini"
                      className="h-8 w-full rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] px-2.5 font-mono text-xs text-[var(--color-text-primary)]"
                    />
                  </div>
                </div>

                <div className="flex items-center justify-end">
                  <Button
                    variant="secondary"
                    size="sm"
                    disabled={
                      isSaving ||
                      (endpointDraft.trim() === settings.aiEndpointUrl &&
                        modelDraft.trim() === settings.aiModelName)
                    }
                    onClick={() =>
                      onUpdatePatch({
                        aiEndpointUrl: endpointDraft.trim(),
                        aiModelName: modelDraft.trim(),
                      })
                    }
                  >
                    Save Endpoint &amp; Model
                  </Button>
                </div>
              </div>

              {/* Encrypted DPAPI API Key Box */}
              <div className="space-y-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] p-3 lg:col-span-5">
                <div className="flex items-center justify-between gap-2">
                  <span className="inline-flex items-center gap-1.5 text-xs font-semibold text-[var(--color-text-primary)]">
                    <KeyRound
                      className="h-3.5 w-3.5 text-[var(--color-accent)]"
                      aria-hidden="true"
                    />
                    {platformProfile.secretStoreTitle}
                  </span>
                  {!platformProfile.supportsSecureAiKeyStore ? (
                    <Badge variant="warning">Keyring Unavailable</Badge>
                  ) : aiProviderStatus?.hasSavedApiKey ? (
                    <Badge variant="positive">
                      Saved ({aiProviderStatus.maskedKeyHint ?? "Encrypted"})
                    </Badge>
                  ) : (
                    <Badge variant="neutral">None Saved</Badge>
                  )}
                </div>
                <p className="text-[11px] text-[var(--color-text-secondary)]">
                  {platformProfile.secretStoreSubtitle}
                </p>

                {aiKeyError ? (
                  <p className="text-[11px] text-[var(--color-negative)]">
                    {aiKeyError.message}
                  </p>
                ) : null}
                {aiKeyStatusMessage ? (
                  <p className="text-[11px] text-[var(--color-positive)]">
                    {aiKeyStatusMessage}
                  </p>
                ) : null}

                <div className="flex flex-wrap items-center gap-2">
                  <label htmlFor="ai-api-key-input" className="sr-only">
                    Optional AI provider API key
                  </label>
                  <input
                    id="ai-api-key-input"
                    type="password"
                    autoComplete="off"
                    value={apiKeyDraft}
                    disabled={
                      isUpdatingAiKey ||
                      !platformProfile.supportsSecureAiKeyStore
                    }
                    onChange={(e) => setApiKeyDraft(e.target.value)}
                    placeholder={
                      !platformProfile.supportsSecureAiKeyStore
                        ? "Unavailable without OS keyring"
                        : settings.aiSummaryMode === "local_loopback"
                          ? "Optional for local loopback"
                          : "Enter API key…"
                    }
                    className="h-8 min-w-[160px] flex-1 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-2.5 font-mono text-xs text-[var(--color-text-primary)] disabled:opacity-60"
                  />
                  {onSaveAiApiKey ? (
                    <Button
                      variant="secondary"
                      size="sm"
                      disabled={
                        isUpdatingAiKey ||
                        !platformProfile.supportsSecureAiKeyStore ||
                        apiKeyDraft.trim().length === 0
                      }
                      onClick={() => {
                        void onSaveAiApiKey(apiKeyDraft).then((ok) => {
                          if (ok) {
                            setApiKeyDraft("");
                          }
                        });
                      }}
                    >
                      Save Key
                    </Button>
                  ) : null}
                  {aiProviderStatus?.hasSavedApiKey && onClearAiApiKey ? (
                    <Button
                      variant="secondary"
                      size="sm"
                      disabled={isUpdatingAiKey}
                      onClick={onClearAiApiKey}
                      icon={<Trash2 className="h-3 w-3" aria-hidden="true" />}
                    >
                      Clear
                    </Button>
                  ) : null}
                </div>
              </div>
            </div>
          ) : null}

          {/* Outbound Request Audit Counter */}
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] px-3 py-2 text-[11px] text-[var(--color-text-secondary)]">
            <span>
              Approved Outbound AI Requests Recorded:{" "}
              <strong className="font-mono tabular-nums text-[var(--color-text-primary)]">
                {aiProviderStatus?.totalRecordedRequests ?? 0}
              </strong>
            </span>
            {aiProviderStatus && aiProviderStatus.recentAuditEntries.length > 0 ? (
              <span className="selectable break-all font-mono text-[10px]">
                Latest: {aiProviderStatus.recentAuditEntries[0]!.endpointOrigin} ·{" "}
                {aiProviderStatus.recentAuditEntries[0]!.payloadBytes} B ·{" "}
                {aiProviderStatus.recentAuditEntries[0]!.succeeded
                  ? `HTTP ${aiProviderStatus.recentAuditEntries[0]!.httpStatus ?? 200}`
                  : `Failed (${aiProviderStatus.recentAuditEntries[0]!.errorCode ?? "error"})`}{" "}
                at{" "}
                {formatObservedDateTime(
                  aiProviderStatus.recentAuditEntries[0]!.createdAt,
                )}
              </span>
            ) : (
              <span>Zero external AI requests have been sent.</span>
            )}
          </div>
        </Card>

        {/* Application Info & Privacy */}
        <Card className="space-y-3 lg:col-span-6">
          <div className="flex items-center justify-between">
            <div>
              <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                Application &amp; Local Storage Info
              </h2>
              <p className="text-xs text-[var(--color-text-secondary)]">
                {appInfo?.tagline ?? "Every gigabyte has a story."}
              </p>
            </div>
            <Badge variant="positive">
              <Shield className="h-3 w-3" aria-hidden="true" />
              Telemetry Off
            </Badge>
          </div>

          <dl className="selectable divide-y divide-[var(--color-border-subtle)] rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] text-xs">
            <div className="flex items-center justify-between gap-4 px-3 py-2">
              <dt className="text-[var(--color-text-secondary)]">Application</dt>
              <dd className="font-semibold text-[var(--color-text-primary)]">
                {appInfo?.appName ?? "GRAVITY — Intelligent Storage Detective"}
              </dd>
            </div>
            <div className="flex items-center justify-between gap-4 px-3 py-2">
              <dt className="text-[var(--color-text-secondary)]">Version &amp; Phase</dt>
              <dd className="font-mono text-[var(--color-text-primary)]">
                v{appInfo?.version ?? "1.0.0"} · Schema v{appInfo?.schemaVersion ?? 9}
              </dd>
            </div>
            <div className="flex flex-col gap-0.5 px-3 py-2">
              <dt className="text-[var(--color-text-secondary)]">SQLite Database Path</dt>
              <dd className="break-all font-mono text-[11px] text-[var(--color-text-primary)]">
                {appInfo?.databasePath ?? platformProfile.defaultDbPathExample}
              </dd>
            </div>
            <div className="flex flex-col gap-0.5 px-3 py-2">
              <dt className="text-[var(--color-text-secondary)]">Bounded Log Directory</dt>
              <dd className="break-all font-mono text-[11px] text-[var(--color-text-primary)]">
                {appInfo?.logDirectory ?? platformProfile.defaultLogDirExample}
              </dd>
            </div>
            <div className="flex items-center justify-between gap-4 px-3 py-2">
              <dt className="text-[var(--color-text-secondary)]">Privacy &amp; Network</dt>
              <dd className="text-[var(--color-positive)]">
                {settings.aiSummaryMode === "off"
                  ? "100% Local · Optional AI Off · No API key required"
                  : "Local-First · Paths & Trees Local · Per-Send AI Approval"}
              </dd>
            </div>
          </dl>
        </Card>
      </div>
    </div>
  );
}
