# GRAVITY Orbit · App & Game Uninstall Handoff and Space Measurement Report

**Branch:** `feature/uninstall-apps-games` (branched from local v1.3.0 checkpoint `8d21dce` on `feature/v1.3.0-cross-platform`, preserving all v1.3.0 release assets and tags)  
**Target Platform:** Windows 10/11 (`x64`)  
**Linux & macOS Status:** Preserved read-only storage inspection and read-only cleanup behavior; Windows app/game uninstall and permanent deletion controls remain unavailable and fail closed (`PlatformCapabilities::supports_windows_app_uninstall = false`, backend returns `PlatformUnsupported`).

---

## 1. Change Summary (Including Review Fixes)

### Review Fix 1 — Stable Drive Identity Required for Before-and-After Space Results
- **[`src-tauri/src/domain/installed_apps.rs`](../src-tauri/src/domain/installed_apps.rs)**: Added `MeasurementIssueKind::UnstableVolumeIdentity`, `UninstallBaselineSnapshot::is_stable_volume_id`, and `UninstallBaselineSnapshot::baseline_unavailable_reason`.
- **[`src-tauri/src/apps/coordinator.rs`](../src-tauri/src/apps/coordinator.rs)**:
  - `has_stable_volume_identity(vol)` enforces `vol.is_stable_id && vol.stable_id_kind != StableIdKind::MountFallback` (accepting `VolumeGuid` / `VolumeSerial`, strictly rejecting `mount:<letter>:` fallbacks).
  - `capture_fresh_baseline_for_entry` keeps the uninstall handoff available when an app is verified, but records `is_stable_volume_id = false`, `free_bytes_before = None`, and an explicit `baseline_unavailable_reason` whenever Windows only provides a mount fallback.
  - `complete_uninstall_measurement` requires `baseline.is_stable_volume_id == true` AND matches the post-rescan volume strictly against `has_stable_volume_identity(v) && v.volume_id == baseline.volume_id` (never comparing free bytes by drive letter, mount path, or label).
- **[`src/features/apps/installedAppsStore.ts`](../src/features/apps/installedAppsStore.ts)** & **[`src/features/apps/UninstallTrackingBanner.tsx`](../src/features/apps/UninstallTrackingBanner.tsx)**: Displays `Free before: Unavailable` and the unstable-identity notice on mount-fallback baselines; choosing **Done · Rescan and check space** records `unstable_volume_identity` without starting a futile rescan or fabricating a delta.

### Review Fix 2 — Measurement Authoritatively Bound to an Actual Rescan of the Tracked Volume
- **[`src-tauri/src/db/scans_repo.rs`](../src-tauri/src/db/scans_repo.rs)**: Added parameterized `get_scan_summary_by_id(conn, scan_id)` returning any persisted scan summary (including `Completed`, `Partial`, `Cancelled`, and `Failed`).
- **[`src-tauri/src/domain/installed_apps.rs`](../src-tauri/src/domain/installed_apps.rs)**, **[`src-tauri/src/commands/installed_apps.rs`](../src-tauri/src/commands/installed_apps.rs)**, **[`src-tauri/src/lib.rs`](../src-tauri/src/lib.rs)**: Added `BindUninstallRescanRequest` (`bind_uninstall_rescan` IPC command) and `rescan_was_partial` / `rescan_coverage_note` fields on `UninstallSpaceMeasurement`.
- **[`src-tauri/src/apps/coordinator.rs`](../src-tauri/src/apps/coordinator.rs)**:
  - `bind_uninstall_rescan(session_id, scan_id)` verifies that `scan_id` matches either the active `ScanCoordinator` snapshot or a persisted SQLite `scan_summaries` row for the exact tracked `baseline.volume_id` whose `finished_at >= session.started_at`, then binds `tracked_rescan_scan_id` to the active session.
  - `complete_uninstall_measurement` strictly requires a previously bound `tracked_rescan_scan_id` (rejecting absent, unbound, mismatched, invented, wrong-drive, earlier same-drive, and still-running scan IDs) and enforces the real SQLite `ScanOutcome` regardless of any client-supplied outcome hint (`Cancelled` / `Failed` return honest retryable `MeasurementIncomplete` preserving the original baseline; `Partial` computes fresh OS free-space delta while disclosing `rescan_was_partial = true` and `rescan_coverage_note`).
- **[`src/services/ipc/installedAppsApi.ts`](../src/services/ipc/installedAppsApi.ts)**, **[`src/features/apps/installedAppsStore.ts`](../src/features/apps/installedAppsStore.ts)**, **[`src/features/apps/UninstallTrackingBanner.tsx`](../src/features/apps/UninstallTrackingBanner.tsx)**: Calls `bindUninstallRescan` (deduplicated per `(sessionId, scanId)`) when joining or starting a rescan for **Done · Rescan and check space**, and renders a dedicated **`Partial scan`** badge plus coverage note whenever a partial scan is measured.

### Review Fix 3 — Atomic Session Transitions Preventing Retry Resurrection After Cancel or Replacement
- **[`src-tauri/src/apps/coordinator.rs`](../src-tauri/src/apps/coordinator.rs)**:
  - Consolidated session tracking under a single `Mutex<SessionRegistryState>` with monotonic `transition_epoch`, `active_session_id`, and `sessions` map (no lock held across discovery I/O or launcher activation).
  - `retry_uninstall_handoff` allows only the currently active, non-cancelled session to retry, rechecks active identity + `transition_epoch` immediately before launcher invocation (incrementing `transition_epoch` to serialize concurrent retries and aborting before opening a launcher if cancel or replacement won during discovery), and rechecks again before committing post-launch state (so cancellation during launch keeps tracking stopped).
  - Preserves the original valid stable baseline across retries of the same session, and captures a missing valid baseline before a retry handoff if capacity was previously unavailable and is now ready.

### Review Fix 4 — Done Rescan Timing Race & Failure Recovery (`0cf1006`)
- **Problem on `f4c415e`**: On a drive with an earlier completed scan in `lastAttemptByVolume`, clicking **Done · Rescan and check space** initialized `rescanWait` with `scanId: null` while `startScan` awaited IPC. `src/App.tsx` forwarded the earlier finished `lastAttemptByVolume` immediately and `handleObservedScanResult` accepted it while `scanId === null`, sending the old scan ID to `bindUninstallRescan`, clearing `rescanWait`, and leaving `activeSession.status` stuck on `"rescanning"` without recovery when bind failed.
- **[`src/features/scanner/scanStore.ts`](../src/features/scanner/scanStore.ts)**:
  - `startScan(volumeId)` now returns `Promise<string | null>` (the exact `initialEvent.scanId` from `start_volume_scan`, preserving compatibility with callers ignoring the return value via `Promise<string | null | void>`).
  - Retains a bounded `finishedSummariesById` map (up to 32 recent finished scans) so a fast scan that finishes before `start_volume_scan` resolves can be looked up by exact `scanId` without relying on `lastAttemptByVolume` alone.
- **[`src/features/apps/installedAppsStore.ts`](../src/features/apps/installedAppsStore.ts)**:
  - `handleObservedScanResult` strictly requires `wait.scanId !== null && wait.scanId === summary.scanId` and exact `wait.volumeId === summary.volumeId`; earlier or unrelated completed scans are completely ignored while a new scan ID is pending or while waiting on a known scan ID.
  - Added monotonic `rescanAttemptSeq` alongside `sessionSeq` so cancelled, replaced, or superseded attempts ignore late responses and failures.
  - Once `startScan` establishes the exact `startedScanId`, `beginDoneRescan` locks `rescanWait.scanId = startedScanId`, immediately checks `finishedSummariesById` / `lastAttemptByVolume` for that exact ID so fast-finishing scans are handled **once**, and otherwise binds `startedScanId` while running (checking again after bind in case completion raced with bind).
  - Unified all start, bind, unknown-ID, and measurement-recording catch paths through `transitionToRetryableRescanFailure`, which clears `rescanWait` and `isCompletingMeasurement`, exits `"rescanning"` into `"measurement_incomplete"` (`retryable: true`), and preserves the original `baseline` (**Free before**).
- **[`src/App.tsx`](../src/App.tsx)** & **[`src/features/apps/UninstallTrackingBanner.tsx`](../src/features/apps/UninstallTrackingBanner.tsx)**:
  - `App.tsx` waits until `uninstallRescanWait.scanId !== null` and resolves the finished summary strictly by exact `(volumeId, scanId)` before calling `handleObservedUninstallScan`.
  - `UninstallTrackingBanner.tsx` avoids duplicating identical error text between `issueMessage` and `sessionError`, announces `measurement_incomplete` messages with `role="alert"`, and exposes **Retry rescan** with preserved **Free before**.
- **Rust Backend (`src-tauri/`)**: Unchanged in `0cf1006`; all persisted scan/outcome checks, stable volume identity checks, cancellation/retry epoch guards, system-file protections, and personal-file **Delete permanently…** safeguards from `f4c415e` remain intact.

### Protocol Handler Target Resolution & Core Implementation
- **[`src-tauri/Cargo.toml`](../src-tauri/Cargo.toml)**: Uses `Win32_System_Registry` (`KEY_READ` only) and `COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE` (per Microsoft's `ShellExecuteW` documentation).
- **[`src-tauri/src/platform/windows_installed_apps.rs`](../src-tauri/src/platform/windows_installed_apps.rs)**:
  - Upgraded protocol checks from scheme-existence probes to target-resolving verification (applied both at discovery and immediately before `ShellExecuteW`):
    - **`ms-settings:`**: Verifies no `HKCU\Software\Classes\ms-settings\shell\open\command` override, checks `UserChoice` if present, verifies `HKCR\ms-settings\Application\AppUserModelId` starts with `windows.immersivecontrolpanel_`, verifies no conflicting default shell command, and verifies `DelegateExecute` equals `{4ed3a719-cea8-4bd9-910d-e252f997afc2}`.
    - **`msxbox:`**: Verifies no `HKCU`/`HKLM` classic `shell\open\command` override, verifies `Microsoft.GamingApp_*` is installed, checks `UserChoice\ProgId` if present, and verifies registered `AppModel\PackageRepository\Extensions\windows.protocol\msxbox` ProgIds resolve unambiguously to `Microsoft.GamingApp_8wekyb3d8bbwe!` (failing closed to `GuidedInstructions` if unverifiable or ambiguous).
    - **`steam:`**: Parses the effective `shell\open\command` with `extract_command_executable_path` (rejecting shell/script interpreters such as `cmd.exe`, `powershell.exe`, `pwsh.exe`, `mshta.exe`, `wscript.exe`, `rundll32.exe`, relative paths, env-var expansions, and control characters), confirms the executable leaf is `steam.exe` on disk as a regular non-reparse file, and checks it matches the registered Steam root when known.
    - **`com.epicgames.launcher:`**: Same strict command parsing confirming an existing regular non-reparse `EpicGamesLauncher.exe` on disk (stale empty registry keys fall back cleanly to `GuidedInstructions`).
  - Zero registry `UninstallString` execution, zero shell invocation, zero silent uninstall flags, zero elevation, and zero coupling to `CleanupFsOps` or file-deletion/Quarantine commands.
- **[`src-tauri/src/apps/discovery.rs`](../src-tauri/src/apps/discovery.rs)**, **[`src-tauri/src/scanner/tree_index.rs`](../src-tauri/src/scanner/tree_index.rs)**, **[`src-tauri/src/domain/platform.rs`](../src-tauri/src/domain/platform.rs)**, **[`src/features/apps/`](../src/features/apps/)**, **[`src/pages/StorageExplorerPage.tsx`](../src/pages/StorageExplorerPage.tsx)**, **[`src/App.tsx`](../src/App.tsx)**: Preserve all exclusion rules, `Apps & games` UI, lookalike-folder read-only boundaries, verified personal file **Delete permanently…**, and read-only Linux/macOS behavior.

---

## 2. Supported vs. Unsupported Launcher Routes

| Surface / Launcher | Route Kind | URI Invoked | Target Resolution Verification | Direct Game-Details Link? |
| --- | --- | --- | --- | --- |
| **Windows Settings** (eligible registered apps) | `windows_settings_apps` (or `guided_instructions` if unverifiable) | `ms-settings:appsfeatures` | Verified `windows.immersivecontrolpanel_*` AUMID + `DelegateExecute` CLSID + no HKCU shell override. | No (opens OS **Apps > Installed apps**; GRAVITY shows the exact app name to find). |
| **Xbox** (verified `MicrosoftGame.config` / `appxmanifest.xml` games) | `xbox_app` (or `guided_instructions` if unverifiable) | `msxbox:` | Verified `Microsoft.GamingApp_8wekyb3d8bbwe!` AppX protocol registration + installed package + no shell command hijack. | No (opens Microsoft Xbox app with exact title + **My Library → More options (…) → Uninstall game** steps). |
| **Steam** (verified `appmanifest_<appid>.acf` games) | `steam_game_details` (or `guided_instructions` if unverifiable) | `steam://nav/games/details/<appid>` | Verified existing regular `steam.exe` matching Steam install root + strictly numeric `appid > 0`. Never invokes `steam://uninstall/<appid>`. | Yes (strictly numeric `<appid>`). |
| **Epic Games** (verified `Manifests\*.item` games) | `epic_library` (or `guided_instructions` if unverifiable) | `com.epicgames.launcher://apps` | Verified existing regular `EpicGamesLauncher.exe` in effective `shell\open\command`. | No (opens Library when verified; falls back to `guided_instructions` on stale/missing handlers). |
| **GOG Galaxy** | `guided_instructions` | None | Local registry discovery when verified on disk; no direct URI relied on. | Unsupported. |
| **EA app, Ubisoft Connect, Battle.net, Riot Client** | `guided_instructions` | None | No documented stable per-game uninstall URI; files stay protected from raw deletion. | Unsupported. |

---

## 3. Quality Gates & Test Evidence (Live vs. Mocked)

### Automated Quality Gates Executed

| Check | Command | Result |
| --- | --- | --- |
| Rust formatting | `cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check` | **PASS** (0 diffs; verified at `f4c415e`, no Rust changes in `0cf1006`) |
| Rust strict Clippy | `cargo clippy --manifest-path src-tauri/Cargo.toml --offline --all-targets -- -D warnings` | **PASS** (0 warnings; MSRV `1.77.2` preserved; verified at `f4c415e`, no Rust changes in `0cf1006`) |
| Rust unit & integration suite | `cargo test --manifest-path src-tauri/Cargo.toml --offline` | **PASS** (`105/105` lib tests passed, `1` ignored `perf_bench`, `0` on Windows for `#![cfg(unix)]` `unix_native_smoke`; verified at `f4c415e`, no Rust changes in `0cf1006`) |
| TypeScript strict check | `npm run typecheck` | **PASS** (0 errors; re-verified at `0cf1006`) |
| ESLint | `npm run lint` | **PASS** (0 errors, 0 warnings; re-verified at `0cf1006`) |
| Frontend Vitest suite | `npm run test -- --run` | **PASS** (`65/65` tests across `13/13` test files; re-verified at `0cf1006`) |
| Frontend production bundle | `npm run build` | **PASS** (`vite build` succeeded; re-verified at `0cf1006`) |
| Windows native release binary | `cargo build --manifest-path src-tauri/Cargo.toml --release --offline --features tauri/custom-protocol` | **PASS** (`src-tauri/target/release/gravity.exe`, verified at `f4c415e`) |

### New Review-Fix Regression Tests Added
- **Finding 1 (Stable drive identity)**:
  - Rust: `apps::coordinator::tests::mount_fallback_volume_allows_handoff_but_refuses_before_and_after_delta` — proves two mocked observations reusing `mount:D:` (`StableIdKind::MountFallback`, `is_stable_id = false`) with `40 GiB` vs `58 GiB` free keep the handoff available but refuse both `bind_uninstall_rescan` and any before/after delta (`MeasurementIssueKind::UnstableVolumeIdentity`).
  - Frontend: `src/features/apps/installedAppsStore.test.ts` — verifies mount-fallback session reports `unstable_volume_identity` without starting a rescan or fabricating a delta.
- **Finding 2 (Bound rescan verification & partial-scan disclosure)**:
  - Rust: `apps::coordinator::tests::complete_measurement_rejects_absent_invented_wrong_drive_and_stale_scans_and_discloses_partial` — proves rejection of absent scan ID, invented scan ID (`scan-invented-999`), real scan from another drive (`scan-c-wrong-vol`), earlier scan on the same drive (`scan-d-earlier`), unbound scan (`scan-d-unbound`), and enforcement of persisted SQLite `Cancelled` outcome even when client passes `"completed"`; verifies valid bound `Partial` scan computes fresh OS free space (`+12 GiB`) and sets `rescan_was_partial = true` + coverage disclosure.
  - Frontend: `src/features/apps/installedAppsStore.test.ts` & `src/App.test.tsx` — verify `bindUninstallRescan` is called with the tracked volume's scan ID and that `Partial scan` badge + coverage note render on partial measurements.
- **Finding 3 (Retry/Cancel/Replace concurrency)**:
  - Rust: `apps::coordinator::tests::concurrent_retry_never_restores_cancelled_or_replaced_tracking_session` — uses a `BlockingDiscoveryProvider` with `std::sync::Barrier` synchronization across threads to prove:
    1. **Retry A → Cancel A during discovery** aborts before launch (`launched_uris` empty), leaves active session `None`, and rejects stale completion;
    2. **Retry A → Start B during discovery** aborts before launching A's launcher and keeps active session bound to B;
    3. **Retry B → Cancel B during launch** rejects post-launch commit and leaves tracking cancelled (`None`);
    4. **Retry baseline handling** captures a previously missing valid stable baseline when the drive becomes ready, while preserving an existing valid `40 GiB` baseline on subsequent retries even if live free space shifts.
- **Protocol target resolution**:
  - Rust: `platform::windows_installed_apps::tests::command_executable_extractor_accepts_legit_launchers_and_rejects_shell_hijacks` — validates Steam/Epic command extraction and rejects `cmd.exe`, `powershell.exe`, `%COMSPEC%`, `.bat`, relative paths, and NUL-byte injection.
- **Finding 4 (Done rescan race & failure recovery — commit `0cf1006`)**:
  - **Reproduced baseline failure on `f4c415e`** (`npm run test -- --run src/features/apps/installedAppsStore.test.ts`, `1 failed | 4 passed`):
    - `Codex review: existing completed scan before Done rescan > ignores the old scan event until the new scan ID is known` failed with:
      - Expected: `{ bindCalls: [], stillWaiting: true, status: "rescanning", error: null }`
      - Received: `{ bindCalls: [["uninstall-1", "scan-existing-before-done"]], error: "This scan finished before the uninstall session started.", status: "rescanning", stillWaiting: false }`
  - **Verified passing after fix (`0cf1006`)**:
    - `src/features/apps/installedAppsStore.test.ts` (`8/8` passed):
      1. Exact Codex review test (`ignores the old scan event until the new scan ID is known`) now passes and cleanly exits `"rescanning"` into retryable `measurement_incomplete` preserving `40 GiB` **Free before** when `startScan` resolves without a new scan ID.
      2. `handles a fast scan that finishes before startScan resolves exactly once and ignores old, wrong-drive, and wrong-ID results` — exercises real `createScanStore` + `createInstalledAppsStore` with pre-existing `scan-old-before-done`, terminal progress event arriving before `startVolumeScan` resolves, wrong-drive/wrong-ID events ignored, and duplicate delivery deduplicated (`bindMock` called 1x, `completeMock` called 1x, `onAfterMeasure` called 1x).
      3. `ignores wrong-drive and wrong-scan-ID results while waiting on a known scan ID` — proves unrelated scans leave `rescanWait` and `"rescanning"` intact for the tracked scan.
      4. `exits rescanning into a retryable failure preserving Free before on bind or measurement failure, and succeeds on retry` — proves joining a running same-drive scan does not duplicate `startScan`, exits `"rescanning"` on bind error preserving `40 GiB` **Free before**, and succeeds on retry.
    - `src/App.test.tsx` (`25/25` passed, `65/65` total across `13/13` files):
      - Added `ignores an existing finished scan on Done rescan, exits spinner with Retry rescan on bind failure, and measures once on retry` — verifies live React `App.tsx` `useEffect` + `UninstallTrackingBanner` + `useScanStore` wiring end-to-end.

### Live vs. Mocked Verification Matrix

| Scenario | Live Native Windows (`gravity.exe`) Verification | Mocked / Synthetic Automated Verification |
| --- | --- | --- |
| **Live `Uninstall through Xbox` (`msxbox:`) + E2E disposable fixture removal & rescan** | **PASS (Live)**: Launched isolated `gravity.exe` with disposable `subst B:` containing a verified synthetic `B:\XboxGames\Call of Duty\Content\MicrosoftGame.config` (64 MB non-sparse fixture) + unverified `LookalikeFolder`. Verified `Uninstall through Xbox` resolved live `Microsoft.GamingApp_8wekyb3d8bbwe!` and opened the real Microsoft Xbox app (`XboxPcApp` + `"Xbox"` window, stopped immediately without touching any real game). After deleting only the disposable 64 MB temp fixture and choosing **Done · Rescan and check space**, GRAVITY bound and ran a real rescan of `B:` and displayed `Space check after Call of Duty (Test Fixture)`, `Uninstall status unverified`, `"is no longer listed in local Windows/launcher records"`, and `+63.77 MB (63.77 MB more free)`. | Rust `xbox_game_on_d_...`, `mount_fallback_volume_...`, `complete_measurement_rejects_...`, `installedAppsStore.test.ts`, `App.test.tsx`. |
| **Live `Uninstall in Windows Settings` (`ms-settings:appsfeatures`)** | **PASS (Live)**: Selected an ordinary verified Windows app under **All drives**, clicked **Uninstall in Windows Settings → Open Windows Settings**, confirmed `verify_windows_settings_handler()` passed and a fresh `SystemSettings.exe` window opened directly on **`Apps > Installed apps`** (verified via unobstructed header strip, then closed immediately without modifying any real app; temporary header image deleted immediately). Returned to GRAVITY and verified **Cancel tracking** revoked tracking cleanly. | Rust `ordinary_windows_app_...`, `App.test.tsx`. |
| **Mount fallback (`mount:D:`) refusal, volume swap, disconnect, negative/zero delta, retry/cancel & Done-rescan races** | Not triggered live on physical hardware (real host drives return `VolumeGuid` / `VolumeSerial`). | Fully tested via deterministic mocked `DriveProvider`, `BlockingDiscoveryProvider` barriers, and `createScanStore` + `App.tsx` timing fixtures in Rust (`105/105`) and Vitest (`65/65`). |
| **Steam & Epic URI launch handoffs** | Protocol target verifier executed read-only during live discovery (on this host, stale empty `HKCR\com.epicgames.launcher` key accurately failed closed to `GuidedInstructions`). Live Steam/Epic app launch was not triggered because no disposable Steam/Epic game install was present. | Fully tested via `MockInstalledAppProvider` allowlist checks and `command_executable_extractor_*` unit tests. |
| **Protected system/game files & personal-file `Delete permanently…`** | **PASS (Live + Disposable)**: Verified `LookalikeFolder` excluded live and managed game folder view shows zero `Delete permanently…` button; existing native disposable-fixture manual deletion tests (`v121_safety_matrix_*`, `v121_followup_positive_evidence_*`, `verified_game_or_system_folder_cannot_be_approved_as_personal_folder`) all pass. | Rust `105/105` + Vitest `60/60`. |
| **Linux & macOS read-only behavior** | **Unverified natively on Linux/macOS CI in this Windows session.** | Unit/component verified: `UnsupportedInstalledAppProvider`, `PlatformCapabilities::for_host`, and `App.test.tsx` verify Windows uninstall and permanent deletion remain hidden/refused on Linux & macOS. |

---

## 4. Remaining Limitations

1. **Linux & macOS native CI confirmation pending:** Shared changes have been checked on Windows (`cargo clippy --all-targets -- -D warnings`, `105/105` Rust tests, `65/65` Vitest tests), while native Linux/macOS compilation and smoke runs remain to be executed on native CI runners before any cross-platform release update.
2. **Steam / Epic live process activation:** Target resolution verification and allowlist checks are unit-tested and run live during discovery, while live launch of Steam (`steam://nav/games/details/<appid>`) and Epic (`com.epicgames.launcher://apps`) was not executed against a live Steam/Epic game on this host.
3. **Unstable mount-fallback volumes:** Volumes for which Windows supplies neither a `VolumeGuid` nor a non-zero `VolumeSerial` intentionally keep the uninstall handoff available while disabling before-and-after free-space deltas rather than comparing by drive letter.
4. **Launcher uninstall completion signal:** Windows Settings, Xbox, Steam, and Epic do not provide a reliable third-party uninstall completion callback; GRAVITY therefore labels all measured space checks **`Uninstall status unverified`** and reports local record presence separately from OS free-space deltas.

---

## 5. UI Verification Screenshots (Synthetic Test Fixtures Only)

All screenshots were captured from the compiled production Orbit frontend bundle (`dist/`) using synthetic test-drive fixtures only (zero real host apps, usernames, emails, or personal paths):

- **Apps & games list (Dark):** [`docs/screenshots/app-uninstall/app_uninstall_01_apps_games_list_dark.png`](screenshots/app-uninstall/app_uninstall_01_apps_games_list_dark.png)
- **Uninstall review modal (Dark):** [`docs/screenshots/app-uninstall/app_uninstall_02_review_modal_dark.png`](screenshots/app-uninstall/app_uninstall_02_review_modal_dark.png)
- **Measured reclaimed-space result (Dark):** [`docs/screenshots/app-uninstall/app_uninstall_03_reclaimed_space_dark.png`](screenshots/app-uninstall/app_uninstall_03_reclaimed_space_dark.png)
- **Apps & games list (Light):** [`docs/screenshots/app-uninstall/app_uninstall_04_apps_games_list_light.png`](screenshots/app-uninstall/app_uninstall_04_apps_games_list_light.png)
