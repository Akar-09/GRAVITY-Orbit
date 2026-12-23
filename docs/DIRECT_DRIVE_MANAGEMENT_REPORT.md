# GRAVITY Orbit — Direct Drive Management on Windows Report

**Branch:** `feature/direct-drive-management` (branched locally from `35c56f8` on `feature/uninstall-apps-games`; not pushed or published)  
**Source Commits:**
- `7e70b2861b595bbd1db54864d22b8ed1e22ac0c5` (`7e70b28`) — Core direct drive management implementation (33 files: 15 Rust, 18 TypeScript/React).
- `033114d1d6b3e305f1003d52c832a7de7c99bd94` (`033114d`) — Serialized in-process `dwShareMode = 0` probes in `WindowsCleanupFs::query_handle_identity_and_share` plus bounded retry on transient `ERROR_SHARING_VIOLATION` / `ERROR_LOCK_VIOLATION`.
- `f1455e6a0b43cb6be61566c38edb1f34cd6096b2` (`f1455e6`) — Safety hardening pass: expanded driver/shared-runtime/critical-component uninstall protection and root `.sys` detection, 3-layer Recycle Bin pre-flight + `FOF_WANTNUKEWARNING` + `$Recycle.Bin` positive verification (closing the silent-disappearance bug), and disabled direct Xbox/Microsoft Store `PackageManager::RemovePackageAsync` removal to protect local saves and package AppData.

**Target Platform:** Windows 10/11 (`x64`), standard non-elevated user account  
**Linux & macOS Status:** Preserved read-only storage inspection and read-only cleanup behavior. Direct removal and Windows app/game uninstall stay disabled and fail closed.  
**Build Status:** Unsigned local test build only. Prior `dist-release/` installers (including public v1.3.0 artifacts and earlier `7e70b28` / `033114d` local test builds) are preserved untouched.

---

## 1. Local Windows Test Installers (Commit `f1455e6`)

All files live in `dist-release/v1.3.0-direct-management-local-test/` (untracked, local only).

| Artifact | Purpose | Size (bytes) | SHA-256 | Smoke Test Status |
| --- | --- | ---: | --- | --- |
| `GRAVITY_1.3.0_windows_x64-setup-LOCAL-TEST-f1455e6-UNSIGNED.exe` | Deliverable local test installer (`GRAVITY`, identifier `com.gravity.storagedetective`) | 6,185,757 | `77c9d3d8001e2d71e93f9f9fd1eb668516183a3c2c4ab70cc92af475cce5d5ab` | Pending (intentionally not installed over restored regular GRAVITY v1.3.0) |
| `GRAVITY_Test_1.3.0_windows_x64-setup-LOCAL-TEST-f1455e6-UNSIGNED.exe` | Isolated test installer (`GRAVITY Test`, identifier `com.gravity.storagedetective.localtest`) | 6,183,584 | `8fa71db7a93d9b991041f0898fe16c1a2f57c4a37eb0527459cc3cff4fe5f00a` | **PASS** — installed, exercised end-to-end with strict modal confirmation guards, uninstalled, and cleaned up (Section 5) |

Matching `.sha256` sidecar files are saved alongside both executables. Earlier local test builds (`7e70b28` and `033114d`) remain preserved in the same folder.

---

## 2. Supported Actions & Safety Hardening

### Personal Files, Personal Folders, and Standalone Portable Apps (Storage Explorer)
- **Where available:** Size-sorted folder table and interactive treemap in **Files** (checkboxes appear only after live Rust backend safety verification; protected and unverified items stay read-only with no checkbox or removal action).
- **Default action — Move to Recycle Bin (`ManualRemovalMode::RecycleBin`, hardened in `f1455e6`):**
  - **Layer 1 — Pre-flight availability, policy, and quota check (`preflight_verify_recycle_bin_available`):** Runs before creating `IFileOperation`. Verifies the target volume is a fixed local drive (`GetDriveTypeW == DRIVE_FIXED`), rejects `subst` / virtual DOS mappings (`QueryDosDeviceW` starting with `\??\`), enforces safe path length (`< 248` chars), reads `HKCU` / `HKLM\Software\Microsoft\Windows\CurrentVersion\Policies\Explorer` (`NoRecycleFiles`, `NukeOnDelete`), reads per-volume `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{<GUID>}` (`NukeOnDelete == 1`, `MaxCapacity == 0`, or verified item/subtree size `>= MaxCapacity * 1 MiB`), and confirms `SHQueryRecycleBinW` succeeds. Any refusal returns `RecycleBinUnavailable` before touching the item.
  - **Layer 2 — Safe `IFileOperation` flags & progress sink:** Uses `FOFX_RECYCLEONDELETE | FOF_ALLOWUNDO | FOF_SILENT | FOF_NOERRORUI | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_NORECURSEREPARSE | FOFX_EARLYFAILURE | FOFX_ADDUNDORECORD` (`FOF_WANTNUKEWARNING` overrides `FOF_NOCONFIRMATION` for nuke warnings so Windows cannot auto-confirm permanent deletion). In `PreDeleteItem`, any missing `TSF_DELETE_RECYCLE_IF_POSSIBLE` flag aborts immediately with `COPYENGINE_E_RECYCLE_FORCE_NUKE`.
  - **Layer 3 — Positive destination verification (`PostDeleteItem` + `verify_recycle_operation_outcome`):** Queries `IShellItem::GetDisplayName(SIGDN_FILESYSPATH)` on `psi_newly_created` (freed with `CoTaskMemFree`), verifies the path matches `<drive>:\$Recycle.Bin\<SID>\<item>` and physically exists on disk, and requires **all** of `pre_delete_called`, `post_delete_called`, `!aborted_non_recycle`, `effective_hr >= 0`, `!any_aborted`, `saw_recycled_item`, `verified_recycled_path_exists_in_bin`, and `!source_still_exists`. Unverified disappearance now returns `Err(CleanupFsError::Io(...))` instead of `Ok(())`, and the coordinator never falls back to permanent deletion without separate explicit user approval.
- **Deliberate secondary action — Delete permanently (`ManualRemovalMode::PermanentDelete`):**
  - Requires explicit confirmation showing exact selected items, full paths, estimated size, and mode.
  - Regular files use the verified exclusive handle-bound unlink path. Verified folders re-validate the entire subtree and unlink bottom-up via verified handles without traversing junctions, symlinks, or mount points.
- **Eligible targets:**
  - Ordinary personal files and subfolders inside verified current-user Known Folders (e.g., `Downloads`, `Documents`, `Desktop`) or explicitly verified personal data roots. Known Folder roots themselves remain protected.
  - Verified standalone/portable app folders on any drive (containing a direct regular user `.exe`, not matching any registered app, managed game, installer marker, or protected tree, and passing full bounded subtree verification).
- **Isolation from Temporary Cleanup:** Manual selections never enter **Cleanup** suggestions, which continue to enforce the strict, documented temporary-file rules (`>= 24h`, unlocked).

### Direct Installed App & Game Uninstall (No Generic Windows Settings Handoff)
- **Removed:** `WindowsSettingsApps` (`ms-settings:appsfeatures`) handoff stays removed from discovery, execution, and UI copy.
- **Direct execution & confirmation:** Clicking **Uninstall** (in **Files → Apps & games** or on a matched installed app folder in Explorer) opens a review modal naming the item, affected drive, install location, and verified route. GRAVITY invokes only a verified official `.exe` uninstaller, MSI prompt, or Steam uninstall dialog directly (no silent/unattended flags, no shell execution, no forced `"runas"` elevation, and no raw folder deletion).
- **Untrusted input hardening (`src-tauri/src/apps/discovery.rs`, `windows_installed_apps.rs`):**
  - `UninstallString` values are parsed without a shell. Control characters, shell metacharacters (`& | ; < > ^ % ! \``), unbalanced quotes, script hosts/shells/LOLBins, driver/OS maintenance binaries (`pnputil.exe`, `dpinst*.exe`, `devcon.exe`, `dism.exe`, `wusa.exe`, `pkgmgr.exe`, `sc.exe`, `net.exe`, `net1.exe`, `driverquery.exe`, `infdefaultinstall.exe`, `wevtutil.exe`, `bcdedit.exe`, `diskpart.exe`, `lodctr.exe`, `wsreset.exe`, `py.exe`, `pyw.exe`), silent or user-data-wipe flags (`/S`, `/qn`, `/quiet`, `--purge`, `--delete-user-data`, etc.), and disallowed paths (`System32`, `Temp`, `Downloads`, `Desktop`, drive roots, GRAVITY's own directories) are rejected.
  - Verified vendor `.exe` uninstallers must exist as regular non-reparse files on disk inside the app's verified `InstallLocation` (or Windows installer cache / standard app install root when `InstallLocation` is absent).
- **Strengthened Driver, Shared Runtime, and Critical Component Protection (`f1455e6`):**
  - Word-boundary `is_protected_or_system_app_name` blocks hardware/OEM driver suites (Intel Wireless Bluetooth, Intel Graphics Software, Intel Driver & Support Assistant, NVIDIA App/drivers, AMD software/chipset, Realtek, Qualcomm, Broadcom, MediaTek, Synaptics, ELAN, Killer, Dolby, Nahimic), database/network/input drivers (ODBC, OLE DB, Npcap, USBPcap, WinPcap, WinTun, ViGEmBus), shared runtimes (Visual C++, .NET, WebView2, DirectX, Vulkan, OpenCL, OpenGL, oneAPI Level Zero, Java 8 Update/JRE, Silverlight, Python Launcher), and critical system/OEM components (`VSS Writer`, `Browser for SQL Server`, `Application Compatibility Fix Database`, `vs_*` MSI sub-packages, `Xbox Service`, `Care Center Service`, `NitroSense`, OS/OEM `... service(s)`). Verified launcher games use a narrower filter so ordinary game titles containing generic words are not falsely hidden.
  - Bounded `directory_contains_root_driver_artifacts` checks depth-0 and immediate `driver`/`drivers`/`x64`/`amd64` subdirectories for `.sys`, `dpinst*.exe`, `pnputil.exe`, `devcon.exe`, or `.inf`+`.cat` pairs without over-blocking ordinary user apps (such as VPN clients) whose helper driver sits in a nested versioned folder.
  - **Raw-delete protection preserved for filtered items:** Even when a driver, runtime, or critical component is excluded from **Apps & games**, its verified `InstallLocation` is still recorded in `verified_install_dirs` so Storage Explorer keeps that directory protected from raw file/folder deletion.
  - **Coordinator defense-in-depth:** `AppUninstallCoordinator::start_uninstall_handoff` and `retry_uninstall_handoff` independently re-reject protected app names and `DirectUninstallPlan::AppxPackageRemoval` even if invoked directly over IPC.
- **Xbox & Microsoft Store Save-Preservation Fix (`f1455e6`):**
  - WinRT `Windows.Management.Deployment.PackageManager::RemovePackageAsync` permanently removes local package AppData (`%LOCALAPPDATA%\Packages\<PackageFamilyName>`, including Xbox/GDK local game saves under `LocalState` and `SystemAppData\wgs`), and `RemovalOptions::PreserveApplicationData` is restricted by Windows to `DevelopmentMode` packages (`E_INVALIDARG` on retail Store/Xbox apps and games).
  - Direct Xbox / Microsoft Store package removal has therefore been **removed and disabled** across discovery (`UninstallRouteKind::UnsupportedRoute`, `can_uninstall: false`), platform execution (`DisallowedRoute` error), coordinator re-checks, and `UninstallReviewModal.tsx`. Registry entries pointing into `\WindowsApps\`, `\ModifiableWindowsApps\`, or `\XboxGames\` are also disabled (`UnsupportedRoute`).
  - Xbox/Store game discovery (affected drive, install path, estimated size) and managed-folder raw-delete protection remain active and truthful.
- **Post-uninstall verification:** After an invoked uninstaller exits, GRAVITY re-reads local Windows/launcher records and reports `no_longer_detected`, `still_detected`, or `unverified` separately from the free-space measurement.

### System Protection, Changes & Recovered Space
- Enforced in Rust on every drive at inspection, modal preparation, and immediately before execution (including identity recheck, single hardlink, no reparse ancestors, and volume/mount binding).
- Preserves existing SQLite schema compatibility, **Changes** free-space history and scan comparison, **Temporary Cleanup**, and user settings.
- Reuses exact-`scanId` / stable-volume-identity rescan tracking (commit `0cf1006`) so an older completed scan can never supply **Free after**.

---

## 3. Verified vs. Unsupported Uninstall & Game Launcher Routes

| Provider / Route | `UninstallRouteKind` | Mechanism Invoked | Verification Level | Notes |
| --- | --- | --- | --- | --- |
| **Windows Installer (MSI)** | `msi_uninstall` | `msiexec.exe /X {GUID}` (interactive, no `/qn` or `runas`) | Unit-tested; live read-only discovery observed (`Windows Installer (MSI)`) | Requires validated 38-char product GUID, non-protected app name, and verified `System32\msiexec.exe`. |
| **Official vendor uninstaller (`.exe`)** | `verified_vendor_uninstaller` | Direct `CreateProcessW` on canonical regular `.exe` with validated interactive args (max 8) | **Live E2E verified** (disposable registered app compiled `.exe` uninstalled, registration & 128 MiB payload removed, zero `SystemSettings.exe` launched) + unit-tested | Rejects shells, driver/OS tools, metacharacters, silent/wipe flags, temp/system/WindowsApps paths, and unverified executables outside install dir / installer cache. |
| **Steam** | `steam_uninstall` | `steam://uninstall/<numeric_appid>` via verified regular `steam.exe` | Live read-only discovery observed (`Steam uninstall dialog` / **Uninstall through Steam** for an installed Steam manifest entry on `C:`) + unit-tested; not destructively invoked on a real game | Opens Steam's own confirmation dialog; user clicks **Done · Rescan and check space** afterward. |
| **GOG Galaxy** | `verified_vendor_uninstaller` | Direct execution of verified regular `unins000.exe` / `unins001.exe` inside the game's canonical install folder | Unit-tested; GOG Galaxy not installed on test host | Falls back to `unsupported_route` with explanation if no verified uninstaller exists inside the game folder. |
| **Xbox / Microsoft Store** | `unsupported_route` *(disabled in `f1455e6`)* | None (button disabled: **Uninstall unavailable**) | Unit-tested (including Call of Duty on `D:` with Xbox app on `C:`) + frontend integration test + backend `DisallowedRoute` execution rejection | Disabled because Windows `PackageManager::RemovePackageAsync` deletes local package AppData/saves (`PreserveApplicationData` only works for dev-mode packages). Drive/size discovery and managed-folder raw-delete protection remain active. |
| **Epic Games, Battle.net, EA app, Ubisoft Connect, Riot Client** | `unsupported_route` | None (button disabled: **Uninstall unavailable**) | Unit-tested + code-verified | No documented, verified direct per-game uninstall route that GRAVITY can invoke safely. Managed game folders remain protected from raw deletion. |
| **Drivers, shared runtimes, critical components, WinGet scripts, shell-delegating, missing, or out-of-tree uninstallers** | Filtered out or `unsupported_route` | None | **Live read-only verified** (`446` protected/filtered entries on host, up from `419`; zero drivers/runtimes/critical components actionable) + unit-tested | Fails closed without launching a shell or Windows Settings; install directories stay protected from raw file/folder deletion. |

---

## 4. Automated Quality Gates (Commit `f1455e6`)

| Gate | Command | Commit Verified | Result |
| --- | --- | --- | --- |
| Rust formatting | `cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check` | `f1455e6` | **PASS** (exit 0) |
| Rust strict Clippy | `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --offline -- -D warnings` | `f1455e6` | **PASS** (exit 0, 0 warnings) |
| Rust test suite | `cargo test --manifest-path src-tauri/Cargo.toml --offline` | `f1455e6` | **PASS** (**112 passed, 0 failed**; `perf_bench` ignored; `unix_native_smoke` is `#![cfg(unix)]`, 0 tests on Windows) |
| TypeScript check | `npm run typecheck` (`tsc --noEmit`) | `f1455e6` | **PASS** (exit 0) |
| ESLint | `npm run lint` | `f1455e6` | **PASS** (0 errors, 0 warnings) |
| Frontend Vitest suite | `npm run test -- --run` | `f1455e6` | **PASS** (**13/13 files, 67/67 tests passed**) |
| Frontend production build | `npm run build` | `f1455e6` | **PASS** (exit 0) |

Key regression tests added/updated in `f1455e6`:
- `apps::coordinator::tests::protects_drivers_shared_runtimes_critical_components_and_microsoft_store_packages` — verifies hardware/OEM drivers, ODBC/OLE DB/Npcap/USBPcap, directories with root `.sys` artifacts, shared runtimes (`oneAPI Level Zero`, `Java 8 Update`, `Microsoft Silverlight`, `Python Launcher`), critical components (`VSS Writer`, `Application Compatibility Fix Database`, `vs_CoreEditorFonts`, `Xbox Service`, `Care Center Service`), `pnputil.exe` wrappers, and `WindowsApps` shadow entries are all blocked while ordinary user apps remain actionable and filtered install dirs remain in `verified_installed_app_dirs()`.
- `platform::windows_installed_apps::tests::refuses_direct_appx_package_removal_and_detects_root_driver_artifacts` — verifies `DirectUninstallPlan::AppxPackageRemoval` unconditionally returns `DisallowedRoute` and root/driver-subfolder `.sys`/`.inf`+`.cat` detection excludes nested versioned folders.
- `apps::coordinator::tests::xbox_game_on_d_with_launcher_on_c_tracks_d_by_stable_volume_id_and_measures_reclaimed_space` — verifies Xbox `Call of Duty` on `D:` remains discovered (`18 GiB`, protected install dir) with `can_uninstall == false` / `UnsupportedRoute` and rejected handoff, while Steam cross-drive tracking measures `+18 GiB` reclaimed space accurately.
- `platform::windows_cleanup_fs::tests::recycle_bin_preflight_and_post_verification_never_allow_silent_permanent_delete` — verifies pre-flight `NoRecycleFiles`, `NukeOnDelete`, `MaxCapacity == 0`, over-quota, `subst`, non-fixed drives, `$Recycle.Bin\<SID>\<item>` path validation, and post-delete verification refusing unverified disappearance (`Err(Io)` instead of `Ok(())`).
- `cleanup::coordinator::tests::direct_management_recycles_deletes_folders_standalone_apps_and_blocks_junction_to_protected_target` — extended to verify that an unverified `CleanupFsError::Io` from `recycle_verified_target` reports `0` deleted, `1` skipped (`IoError`), and makes **zero** calls to permanent-deletion methods.
- `src/App.test.tsx` & `src/features/apps/installedAppsStore.test.ts` — verify Xbox entries render disabled **Uninstall unavailable** with save-preservation messaging while Steam/direct uninstall and stale-scan guards continue passing.

---

## 5. Live Installed-App E2E Verification (`GRAVITY Test`, Commit `f1455e6`)

Executed in a standard non-elevated Windows session on `2026-12-22T20:11:28Z` (run stamp `20261222_231128`, duration `3m 37s`, exit code `0`, **21/21 checks passed, 7/7 confirmation guards `VERIFIED_EXACT_MATCH`, 0 errors**) using the separately registered `GRAVITY Test` installer (`%LOCALAPPDATA%\GRAVITY Test`, `%LOCALAPPDATA%\com.gravity.storagedetective.localtest`, isolated WebView2 profile) and disposable fixtures on temporary `subst` drive `B:` plus `%USERPROFILE%\Downloads\00_gravity_direct_qa_20261222_231128`.

### Fail-Closed Confirmation Guards Verified Live
Before clicking **Start official uninstaller**, **Move to Recycle Bin**, **Delete permanently**, or **Cancel**, the harness isolated the enclosing UIA `dialog` element (`Assert-ConfirmationDialogMatches`) and required exact heading, exact disposable name(s), exact full path(s), and **zero** unexpected paths (cancelling and aborting on any mismatch):
1. `Step5c_FastViewer_RecycleCancel`: `Move 1 folder to Recycle Bin?` — `FastViewer` (`B:\PortableTools\FastViewer`) — **VERIFIED_EXACT_MATCH**
2. `Step5c_FastViewer_RecycleUnavailable`: `Move 1 folder to Recycle Bin?` — `FastViewer` (`B:\PortableTools\FastViewer`) — **VERIFIED_EXACT_MATCH**
3. `Step5c_FastViewer_PermanentDelete`: `Permanently delete 1 folder?` — `FastViewer` (`B:\PortableTools\FastViewer`) — **VERIFIED_EXACT_MATCH**
4. `Step6_DisposableApp_DirectUninstall`: `Uninstall Orbit Direct Uninstall Fixture (20261222_231128)?` — `Orbit Direct Uninstall Fixture (20261222_231128)` (`B:\Apps\OrbitDirectFixtureApp_20261222_231128`) — **VERIFIED_EXACT_MATCH**
5. `Step7b_CancelKeep_RecycleCancel`: `Move 1 file to Recycle Bin?` — `qa_cancel_keep.bin` (`%USERPROFILE%\Downloads\00_gravity_direct_qa_20261222_231128\qa_cancel_keep.bin`) — **VERIFIED_EXACT_MATCH**
6. `Step7c_PersonalFile_RealRecycleBin`: `Move 1 file to Recycle Bin?` — `qa_recycle_me.bin` (`%USERPROFILE%\Downloads\00_gravity_direct_qa_20261222_231128\qa_recycle_me.bin`) — **VERIFIED_EXACT_MATCH**
7. `Step7d_PersonalFileAndFolder_PermanentDelete`: `Permanently delete 2 items?` — `qa_perm_delete_me.bin` & `qa_personal_subfolder` (both exact full paths) — **VERIFIED_EXACT_MATCH**

### Live E2E Pass/Fail Table

| Check | Result | Observed Evidence |
| --- | --- | --- |
| Mandatory preflight & isolated `GRAVITY Test` install | **PASS** | Verified restored regular `gravity.exe` SHA-256 (`4d9fe2fd...`), `gravity.db` path, `GRAVITY` uninstall key, and permanent backup before installing `GRAVITY Test` silently into `%LOCALAPPDATA%\GRAVITY Test`. |
| Secondary-drive initial scan (`B:`) | **PASS** | Scan `scan-1797970301214-1` completed and persisted to the isolated test database. |
| Secondary-drive protected `B:\Windows` folder | **PASS** | No selection checkbox rendered. |
| Secondary-drive real NTFS junction (`B:\PortableTools\SneakyPortable\link_to_sys` -> `B:\Windows\System32`) | **PASS** | Created with `mklink /J`. No checkbox rendered; right-click menu displayed `Protected • Contains junction or link` with no removal actions. |
| Standalone portable app folder (`B:\PortableTools\FastViewer`) — Cancel | **PASS** | Live-verified as `Standalone app`; exact confirmation modal verified; clicking **Cancel** left folder untouched. |
| Hardened Recycle Bin unavailable safe fallback on `subst` drive `B:` | **PASS** | Pre-flight `QueryDosDeviceW` check detected `subst` drive before `IFileOperation`; left `FastViewer` untouched on disk and surfaced **Review for permanent deletion…** separately. |
| Standalone portable app folder — deliberate Permanent Delete + fresh rescan | **PASS** | Removed `FastViewer` (16 MiB) and ran fresh scan `scan-1797970301214-1` -> `scan-1797970316581-2`. |
| No legacy Windows Settings handoff | **PASS** | Zero `Uninstall in Windows Settings` / `Open Windows Settings` labels in **Apps & games**; zero new `SystemSettings.exe` processes launched. |
| Direct app uninstall (`Orbit Direct Uninstall Fixture (20261222_231128)` on `B:`) | **PASS** | Exact app name and install path verified in modal before clicking **Start official uninstaller**; removed 128 MiB payload, wrote marker, deleted HKCU `Uninstall` key. |
| Fresh rescan & single free-space result after uninstall | **PASS** | New scan `scan-1797970316581-2` -> `scan-1797970326736-3`. `Free space change` appeared **once** (`count=1`): **Free before** `15.18 GB`, **Free after** `15.30 GB`, **Free space change** `+127.84 MB (127.84 MB more free)`, **Scan folder estimate before** `128.01 MB`. |
| Removed app disappears from **Apps & games** | **PASS** | Banner showed `Uninstall verified (removed from Windows)` and searching the fixture returned `No verified installed apps or games matched`. |
| Hardened read-only catalog scan across all drives | **PASS** | Protected components were filtered and ordinary user applications remained actionable. No real app was uninstalled. |
| Primary-drive (`C:`) scan & Cancel on personal file | **PASS** | Scan `scan-1797970338543-4` completed; cancelling removal on `qa_cancel_keep.bin` (16 MiB) inside `Downloads` left it intact. |
| Hardened real Windows Recycle Bin on personal file (`qa_recycle_me.bin`) | **PASS** | Passed pre-flight fixed-drive/policy/quota check, `IFileOperation` with `FOF_WANTNUKEWARNING`, and `IShellItem::GetDisplayName(SIGDN_FILESYSPATH)` `$Recycle.Bin` positive existence check (`C:\$Recycle.Bin\<SID>\$R*.bin`). |
| Deliberate Permanent Delete of personal file + personal subfolder (`C:`) | **PASS** | Removed `qa_perm_delete_me.bin` (16.00 MB) and `qa_personal_subfolder` (8.00 MB) permanently (confirmed absent from Recycle Bin). Report displayed `2 deleted · 0 skipped`, `Estimated Size Deleted: 24.00 MB`, `Free before: 15.27 GB`, `Free after: 15.29 GB`, `Free space change: +24.00 MB`. |
| **Changes** view preserved | **PASS** | Rendered cleanly on `B:` showing `142 MB more free`, `Save starting scan`, `24h / 7d / 30d` range selector, and monitoring/comparison controls. |
| **Temporary Cleanup** preserved & excludes personal files | **PASS** | Ran read-only cleanup check on `B:`: reported `No qualifying disposable temporary files found`, `Space to review: 0 B`, `1 protected/skipped items`; zero personal/disposable files leaked. |
| All protected & cancelled survivors intact | **PASS** | `B:\Windows\System32\critical_driver.sys` (exact byte match), `B:\PortableTools\SneakyPortable` + `link_to_sys` junction, and `qa_cancel_keep.bin` all survived untouched. |
| **Mandatory regular GRAVITY preservation** | **PASS** | Verified post-cleanup (without opening regular `gravity.db`): `regularGravityExeMatchesExpected = True`, `regularGravityStateUnchanged = True`, `regularGravityDbPathExists = True`, `regularGravityUninstExists = True`, `backupExists = True`. |

### Post-Test Cleanup Verification
Confirmed after `GRAVITY Test` closed and uninstalled:
- `%LOCALAPPDATA%\GRAVITY Test`: absent (`testDirGone = true`)
- `%LOCALAPPDATA%\com.gravity.storagedetective.localtest`: absent (`testAppDataGone = true`)
- `HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\GRAVITY Test`: absent (`testRegGone = true`)
- `HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\OrbitDirectFixtureApp_*`: absent (`fixtureRegGone = true`)
- Temporary drive mapping `B:`: verified target and removed (`substRemoved = PASS`)
- `%LOCALAPPDATA%\GravityDirectQa_*` & `%USERPROFILE%\Downloads\00_gravity_direct_qa_*`: absent (`sessionRootGone = true`, `downloadsQaGone = true`)
- Disposable recycled test entry in Windows Recycle Bin: removed during cleanup (user Recycle Bin items untouched)

---

## 6. Regular GRAVITY Preservation Verification

The regular installation and database were backed up and verified locally before the isolated end-to-end test. The test confirmed the original executable, database, and backup remained available after cleanup. Private backup identifiers and workstation-specific recovery records are retained locally.

---

## 7. Known Limitations

1. **Unsigned local build:** Both `f1455e6` installers are unsigned and labeled `LOCAL-TEST-f1455e6-UNSIGNED.exe` for local review only; Windows SmartScreen may warn on other machines.
2. **Regular installer smoke test pending:** End-to-end verification ran against the isolated `GRAVITY Test` installer (`f1455e6`). Installing `GRAVITY_1.3.0_windows_x64-setup-LOCAL-TEST-f1455e6-UNSIGNED.exe` over the restored regular `%LOCALAPPDATA%\GRAVITY` slot was intentionally skipped to keep regular GRAVITY v1.3.0 untouched until reviewed.
3. **Xbox & Microsoft Store direct uninstall disabled by design:** Because `Windows.Management.Deployment.PackageManager::RemovePackageAsync` deletes local package AppData/saves and `PreserveApplicationData` is restricted to development-mode packages, GRAVITY disables direct removal (**Uninstall unavailable**) for Xbox and Microsoft Store packages while continuing to surface drive/size attribution and protect their install folders from raw deletion.
4. **Destructive Steam / MSI / GOG execution not run on real apps/games:** Verified via unit tests, live read-only discovery, and the live disposable compiled vendor `.exe` uninstaller. No real installed app or game was removed during testing.
5. **Unsupported game launchers:** Epic Games, Battle.net, EA app, Ubisoft Connect, and Riot Client remain disabled (**Uninstall unavailable**) with an explanation because they lack a documented, verified direct per-game uninstall route.
6. **Non-standard/script/out-of-tree uninstallers:** Apps whose registered `UninstallString` uses a shell/script host, driver/OS tool, metacharacters, WinGet wrappers, silent-only flags, or an uninstaller outside the verified install directory / Windows installer cache stay disabled with an explicit reason.
7. **Recycle Bin availability:** Drives without an active Windows Recycle Bin (such as `subst` drives, non-fixed volumes, volumes with `NukeOnDelete` / `NoRecycleFiles` policy, or items exceeding the volume's configured Recycle Bin `MaxCapacity`) cannot be recycled; GRAVITY leaves them untouched and requires choosing **Delete permanently** separately.
8. **Cross-platform scope:** Linux and macOS CI/native checks were not re-run for this Windows-focused milestone; Linux and macOS remain read-only for deletion and uninstall.
