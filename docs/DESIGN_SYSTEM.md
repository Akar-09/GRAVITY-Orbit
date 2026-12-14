# GRAVITY — Design System

## 1. Visual Direction

GRAVITY uses a **dark-first, high-contrast desktop instrument aesthetic** engineered for `1440 × 900` Windows 10/11 displays while scaling cleanly down to `960 × 640`. Purple accents are used with restraint to guide focus toward active navigation, selected volumes, and primary metrics without visual fatigue.

## 2. Color Tokens & Contrast Ratios

| Token | CSS Variable | Hex | Contrast on `#0D111A` | Role |
| :--- | :--- | :--- | :--- | :--- |
| Main Background | `--color-bg-canvas` | `#0D111A` | — | Primary window canvas |
| Secondary Surface | `--color-bg-surface` | `#171D2A` | — | Cards, sidebar, titlebar, chart containers |
| Elevated Surface | `--color-bg-elevated` | `#1F2738` | — | Hover cards, segmented tabs, tooltips |
| Subtle Border | `--color-border-subtle` | `#263044` | — | Hairline structural dividers |
| Primary Accent | `--color-accent` | `#A294FF` | `7.7:1` (AAA) | Active nav indicator, primary chart arc, focus ring |
| Positive Status | `--color-positive` | `#3DD9A0` | `10.8:1` (AAA) | Healthy free space, ready volume status |
| Negative Status | `--color-negative` | `#FF858D` | `7.9:1` (AAA) | Critical capacity (≥90%), unavailable/error state |
| Warning Status | `--color-warning` | `#F5C469` | `11.5:1` (AAA) | Elevated disk usage (80–89%) |
| Primary Text | `--color-text-primary` | `#F1F0FF` | `16.6:1` (AAA) | Headings, values, active labels |
| Secondary Text | `--color-text-secondary` | `#9299AD` | `6.6:1` (AA) | Descriptions, timestamps, axis labels |

**Button Contrast Rule**: Whenever `--color-accent` (`#A294FF`) is used as a solid button background, pair it with dark ink (`#0D111A`, contrast `7.7:1`) rather than light text.

## 3. Typography & Numeric Precision

- **UI Sans**: `"Segoe UI Variable Text", "Segoe UI", system-ui, -apple-system, sans-serif` — native to Windows 11/10 with zero external font network requests.
- **Tabular Monospace / Figures**: `font-variant-numeric: tabular-nums` on all capacities, percentages, drive letters, and timestamps so byte figures never jitter when switching drives.

## 4. Spacing, Density & Motion

- **Compact Desktop Grid**: 4px base unit (`4, 8, 12, 16, 20, 24px`), supporting both **Compact** and **Comfortable** density modes in Settings.
- **Motion**: Lightweight `150ms cubic-bezier(0.2, 0, 0, 1)` transitions for sidebar collapse, tab selection, and hover elevation. Automatically disabled when `prefers-reduced-motion: reduce` is active or when Motion is set to **Reduced** in Settings.

## 5. Accessibility & States

- **Keyboard Navigation**: Skip-to-main-content link, visible `2px solid #A294FF` `:focus-visible` outlines, full `Tab`/`Enter`/`Space` operability across custom drive cards and range selectors, plus `Alt+1`..`Alt+6` quick page shortcuts.
- **Collapsed Sidebar Labels**: Every collapsed sidebar item provides both `aria-label` and an accessible hover/focus tooltip.
- **Truthful States**: Explicit loading skeletons, structured unavailable-drive banners, empty states explaining uncollected historical/scan data, and visibly disabled future phase actions with inline explanations.
