# AGENTS.md — Engineering Rules & Context for GRAVITY

**Product**: GRAVITY — Intelligent Storage Detective  
**Tagline**: *Every gigabyte has a story.*  
**Platform**: Local-first Windows 10 & Windows 11 desktop application (Tauri v2 + Rust + React + Strict TypeScript)

---

## 1. Core Product Principles

1. **Truthful Local Measurement**: Never fabricate scan results, file trees, or historical trend lines in the running application. Mock fixtures belong strictly inside unit/component tests (`*.test.ts`, `*.test.tsx`, `#[cfg(test)]`). When historical or scan data does not exist yet, render clear, honest empty states explaining why and which capability enables it.
2. **Read-Only Safety First**: Phase 01–05 storage operations are strictly read-only on user volumes. All persistent writes are confined to GRAVITY's own application local data directory (`app_local_data_dir`, e.g., `%LOCALAPPDATA%\com.gravity.storagedetective`). Never delete, move, or alter user files without explicit future cleanup-phase safeguards and user confirmation.
3. **Standard Windows Privileges**: Volume discovery and metrics must run cleanly under a standard non-elevated Windows user account. Always guard Win32 volume probes with `SetThreadErrorMode(SEM_FAILCRITICALERRORS, ...)` so empty removable drives never trigger modal OS dialogs, and map Win32 error codes (`ERROR_NOT_READY`, `ERROR_ACCESS_DENIED`, BitLocker locked volumes) to structured `UnavailableVolume` states rather than panics or whole-list failures.
4. **Offline & Private by Default**: Zero required accounts, zero cloud dependencies, zero API keys in core flows, and telemetry off (`false`) by default. Maintain narrow Tauri capabilities in `src-tauri/capabilities/default.json`.

---

## 2. Architecture & Module Boundaries

### Frontend (`src/`)
- `src/pages/`: Top-level route views (`OverviewPage`, `StorageExplorerPage`, `StorageDetectivePage`, `HistoryPage`, `CleanupPage`, `SettingsPage`). Pages compose feature hooks and reusable UI components; they never call `invoke()` directly.
- `src/components/layout/`: Desktop window chrome (`Titlebar`, `Sidebar`, `AppShell`).
- `src/components/charts/`: Reusable ECharts wrappers (`StorageDonutChart`, `FreeSpaceHistoryChart`) using modular ECharts imports and accessible screen-reader summaries.
- `src/components/ui/`: Shared primitive components (`Card`, `Button`, `Badge`, `EmptyState`, `ErrorBanner`, `Tooltip`, `DisabledFeatureAction`, `Skeleton`).
- `src/features/`: Zustand state stores (`drives/`, `settings/`, `navigation/`). Windows IPC calls live in store actions or explicit effects—never inside React render functions. Drive selection must preserve out-of-order response safety via a monotonic request sequence counter.
- `src/services/`: Typed Tauri IPC client (`ipc/`) and pure formatting utilities (`format/bytes.ts`, `format/time.ts`).
- `src/types/`: Strict shared TypeScript domain and IPC contracts mirroring Rust `serde` structs 1:1.

### Rust Backend (`src-tauri/src/`)
- `domain/`: Pure data structures (`drive.rs`, `scan.rs`, `settings.rs`, `error.rs`) and deterministic byte-capacity / cluster-alignment math.
- `platform/`: `DriveProvider` & `FsEntryReader` traits (`provider.rs`, `fs_reader.rs`) and Win32 implementations (`windows_drives.rs`, `windows_fs.rs`). Keep OS-specific `unsafe` FFI confined exclusively to `platform/` with clear safety invariants documented on every call.
- `scanner/`: `#![forbid(unsafe_code)]` bounded-concurrency directory walk (`worker.rs`) and lifecycle/cancellation manager (`coordinator.rs`). Never follow directory junctions or symlinks, and never open cloud-placeholder data handles (`FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`).
- `db/`: SQLite connection management (`connection.rs`), versioned forward migrations (`migrations.rs`), and repositories (`settings_repo.rs`, `volumes_repo.rs`, `observations_repo.rs`, `scans_repo.rs`). **Every SQL query must use parameterized bindings (`params![...]`)**—string-interpolated SQL is forbidden.
- `commands/`: Thin async Tauri command handlers (`drives.rs`, `scans.rs`, `settings.rs`, `system.rs`) that delegate blocking OS/SQLite operations to `tokio::task::spawn_blocking` or dedicated scanner threads.
- `logging.rs`: Size-bounded rolling log writer under `<app_local_data_dir>/logs/` so GRAVITY never causes unbounded disk growth.

---

## 3. Data & Byte-Unit Rules

- Store and transmit all storage capacities as non-negative integer byte counts (`u64` in Rust, safe integer `number` in TypeScript, `INTEGER` in SQLite).
- Query `GetDiskSpaceInformationW` (`DISK_SPACE_INFORMATION`) so `total_bytes` (`ActualTotalAllocationUnits * unit_bytes`), `free_bytes` (`ActualAvailableAllocationUnits * unit_bytes`), and `used_bytes = total_bytes - free_bytes` are strictly consistent **volume-wide** measurements, while `available_free_bytes` (`CallerAvailableAllocationUnits * unit_bytes`) is kept as a distinct per-user value. Never combine `GetDiskFreeSpaceExW`'s quota-limited `lpTotalNumberOfBytes` with volume-wide `lpTotalNumberOfFreeBytes`; if Windows cannot provide a reliable volume-wide total under standard user privileges, mark volume-wide capacity `Unavailable` (`UnreliableVolumeTotal`).
- Format byte values exclusively through `src/services/format/bytes.ts` respecting the active `unitSystem` setting (`windows_binary`, `iec_binary`, or `si_decimal`) with explicit unit labels.

---

## 4. Design System Guardrails

Always reference the shared tokens in `src/styles/tokens.css`:
- Main background: `#0D111A`
- Secondary surface: `#171D2A`
- Primary accent: `#A294FF` (use dark `#0D111A` text on solid `#A294FF` fills to maintain WCAG AAA contrast)
- Positive status: `#3DD9A0`
- Negative status: `#FF858D`
- Primary text: `#F1F0FF`
- Secondary text: `#9299AD`

Ensure every interactive control is keyboard-focusable (`:focus-visible`), exposes accessible names/ARIA attributes, and respects `prefers-reduced-motion` as well as the in-app motion setting.

---

## 5. Verification Checklist Before Any Commit / Phase Handoff

1. `npm run typecheck` (zero TypeScript errors under strict mode)
2. `npm run lint` (zero ESLint errors)
3. `npm run test -- --run` (all Vitest frontend suites green)
4. `npm run build` (clean production frontend bundle)
5. `cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check`
6. `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`
7. `cargo test --manifest-path src-tauri/Cargo.toml`
8. `npm run tauri build -- --no-bundle` (native Windows binary compiles cleanly)
