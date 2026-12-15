# GRAVITY v1.2.1 — Windows File-Deletion & Quarantine Safety Report (`rc3`)

**Release Candidate**: `GRAVITY Orbit v1.2.1-rc3` (`x86_64` Windows 10 / Windows 11 Safety Hotfix)  
**Date**: 2026-12-15  
**Public Repository Target**: https://github.com/Akar-09/GRAVITY-Orbit *(staged locally; automatic upload paused for owner review)*  
**Cross-Platform Port Status**: Paused until owner review of `v1.2.1` is complete  
**Release Recommendation**: **Ready for owner review (`0` unresolved safety or privacy blockers; hold public upload until owner sign-off)**

---

## 1. Incident Context & Scope

Following public sharing of `GRAVITY Orbit v1.2.0`, feedback indicated that a user saw a large system file listed under **Largest files** and feared permanently deleting it. **No file deletion or system damage was confirmed.** Because the exact filename and UI steps were not captured, all reproduction and verification in `v1.2.1` (`rc1`, `rc2`, and `rc3`) were conducted strictly against disposable synthetic fixtures while treating any misleading selection affordance, unverified eligibility decision, unrevoked confirmation authorization, path-based or post-rename Quarantine race, or optimistic recoverable-space estimate as a high-priority safety defect.

### Privacy-Safe Diagnostic Request Template (If Follow-Up Detail Is Needed)

If optional context is requested from the user who reported the concern **without** exposing personal folders or private filenames:

> 1. **Exact filename only** (for example, `pagefile.sys`, `hiberfil.sys`, or `<app>.dll` — omit personal document names).
> 2. **Redacted folder pattern** replacing your Windows username and personal folder names with placeholders (for example, `C:\<root>\filename.sys` or `D:\<GamesFolder>\<Game>\package.pak`).
> 3. **Where it appeared** (`My drive -> Largest files` or `Files`) and whether a checkbox or `After deletion (estimated)` bar was visible.
> 4. **Windows version** (`Settings -> System -> About`, e.g., Windows 11 `23H2` or Windows 10 `22H2`).
> 5. *(Optional)* A screenshot cropped strictly to the single row or detail card with any personal folder names masked out.

---

## 2. Confirmed `v1.2.0`, `v1.2.1-rc1`, and `v1.2.1-rc2` Findings Closed

### 2.1 Initial `v1.2.0` Audit Findings Closed

1. **Unfiltered `Largest files` Default Without Protection Badges**: `get_largest_files` previously returned system, application, and game files alongside personal files by default without a `Protected` lock badge.
2. **Pre-Inspection Auto-Selection on Click**: Opening a large file card previously selected its checkbox and displayed an estimated free-space gain before live backend safety inspection ran.
3. **Pre-Inspection Table Checkboxes**: Explorer rows previously rendered checkboxes before live backend eligibility was established.
4. **Locking & Multi-Hardlink Inconsistency**: `probe_delete_permission` previously treated `ERROR_SHARING_VIOLATION` as permitted, and manual deletion constructed `VerifiedRegularFileTarget` with `require_single_hardlink: false`.
5. **Installed Software & Managed Games Not Structurally `Protected`**: Installed applications (`Program Files*`, `ProgramData`, `WindowsApps`, `AppData` packages/runtimes) and managed games (`XboxGames`, `Steam`, `Epic Games`, etc.) could previously be manually selected instead of enforcing read-only guidance to Windows Settings or the game launcher.

### 2.2 Five `v1.2.1-rc2` Follow-Up Review Findings Closed

| Follow-Up Finding | Root Cause in Reviewed `9b64795` (`rc1`) | Verified Fix in `v1.2.1-rc2` & Preserved in `v1.2.1-rc3` |
| --- | --- | --- |
| **1. Require positive evidence before allowing manual deletion** | `evaluate_live_file_safety` could reach `OrdinaryEligibleUserFile` (`ApprovedUserLocation`) by exclusion on an arbitrary writable path without checking `current_user_approved_known_dirs`; custom installation markers checked executable extensions first. | `WindowsSafetyEnvProvider` resolves personal Known Folders via `SHGetKnownFolderPath(guid, 0)` (including redirected Known Folders on other volumes), paired with persisted user-verified personal directories (`verified_personal_roots` validated via `verify_directory_eligible_as_personal_root`). `verify_live_positive_personal_location` requires positive containment inside an approved personal root at inspection, preparation, and execution; unverified writable folders stay read-only (`UnknownOrUnverified` / `UnverifiedPersonalLocation`). Custom install marker checks (`unins000.exe`, `uninstall.exe`, `AppxManifest.xml`, game markers) protect **non-binary data files** too and fail closed (`UnknownOrUnverified`) if ancestor metadata inspection fails. |
| **2. Bind Quarantine and Restore to the verified file handle** | `execute_move` and `restore_item` verified identity and wrote bookkeeping before calling path-based `MoveFileExW`, leaving a path-replacement window and overstating handle binding. | Removed `MoveFileExW` (`atomic_move_same_volume`) completely. Implemented `move_verified_entry_same_volume` in `windows_cleanup_fs.rs`: opens the source entry exclusively (`dwShareMode = 0`, `FILE_FLAG_OPEN_REPARSE_POINT`), verifies NTFS `file_id`, size, creation/modification timestamps, `nNumberOfLinks == 1` (for files), attributes, canonical `GetFinalPathNameByHandleW` containment, and central safety policy on that handle, opens and pins the verified same-volume destination parent directory handle (`FILE_SHARE_READ \| FILE_SHARE_WRITE`, omitting `FILE_SHARE_DELETE`), and renames via `SetFileInformationByHandle(src_handle, FileRenameInfo, ...)` (`FILE_RENAME_INFO.RootDirectory = NULL`, `ReplaceIfExists = FALSE`, and canonical extended-length absolute destination path derived from `GetFinalPathNameByHandleW(dst_parent_handle)`). Source replacements, changed parents, and destination collisions fail without overwriting or falling back to path moves/deletion. |
| **3. Make `System & protected` genuinely read-only** | `v121_02_readonly_detail_dark.png` in `rc1` showed two temporary `.tmp` rows and `"Select eligible user files (2)"` in `System & protected` because `can_manual_delete: false` was shared by temporary and protected scan hints. | Introduced `ScannedFileGroup::{PersonalCandidate, TemporaryCandidate, Protected, CheckRequired}` so `SystemAndProtected` matches **only** `ScannedFileGroup::Protected` (`0` temporary candidates). Independently enforced `readOnlyProtectedByVolume` / `isReadOnlyProtectedView` across the entire `System & protected` view: entering clears selections and revokes pending Rust sessions, and suppresses checkboxes, `Select eligible user files`, context menus, keyboard shortcuts, and late inspection responses. Uninspected rows render `"Checking…"` or `"Check required"`, showing `"User file"` only after live `ordinary_eligible_user_file` approval. |
| **4. Revoke cancelled manual confirmations in Rust** | Cancelling manual file-deletion confirmation cleared frontend modal state while leaving the Rust manual session valid until TTL expiry or scan start. | Added `revoke_manual_delete_sessions` backed by mutex-coupled authorization epochs so cancelled, switched, or invalidated manual deletion sessions are immediately revoked in Rust with `0` filesystem mutations. *(Extended to the separate Cleanup flow in `rc3`; see Section 2.3.)* |
| **5. Rebuild the public source export privately** | `GRAVITY-Orbit-v1.2.1-public-snapshot.zip` included historical local phase reports containing redacted-audit host/test-account identifiers and an outdated Phase 03 `README.md` header. | Updated `README.md` for `v1.2.1`, preserved all historical phase reports locally outside the public export, rebuilt `GRAVITY-Orbit-v1.2.1-public-source.zip` from an explicit file/extension allowlist, visually reviewed and metadata-verified all 14 PNGs (`[IHDR,sRGB,gAMA,pHYs,IDAT,IEND]` only), verified the extracted archive compiles, and confirmed `0` personal-data matches across the source archive, `gravity.exe`, NSIS installer, and portable `.zip`. |

### 2.3 Two Targeted `v1.2.1-rc3` Code-Review Findings Closed

| Targeted `rc2` Review Finding | Root Cause in Reviewed `v1.2.1-rc2` | Verified Fix in `v1.2.1-rc3` |
| --- | --- | --- |
| **1. Connect Cleanup cancellation & transitions to atomic Rust authorization** | `CleanupPage.tsx` closed `CleanupApprovalModal` and `PermanentDeleteModal` via local state only; `cleanupStore.ts` switched drives and changed/cleared selections without revoking Rust authorization; `revokeCleanupPreviewSession` had no production callers; and `coordinator.rs` checked `preview_auth_epoch` *before* taking the preview lock (leaving a check-then-lock publication race). | Separated read-only scan/preview caches (`PreviewRegistry`) from short-lived, single-use confirmation sessions (`CleanupConfirmRegistry` via `prepare_cleanup_confirmation` → `confirmation_id`) bound to the exact `(preview_id, volume_id, operation, approved_candidate_ids)`. Both `execute_cleanup_move` and `execute_cleanup_delete` now require a valid, single-use `confirmation_id`. Coupled `epoch: u64` inside each `Mutex` (`PreviewRegistry`, `CleanupConfirmRegistry`, `ManualSessionRegistry`) so publication and revocation are strictly atomic (`publish_preview_session_atomically` and `prepare_cleanup_confirmation` drop late completions if `epoch` changed). Wired Cancel, X close, Escape (capture phase + initial Cancel focus in both modals), selection edits/clear, drive switches (keeping cached read-only previews browsable), scope/vault mutations, page leave, and Cleanup/general scan starts to `revoke_cleanup_confirmations` / `revoke_cleanup_preview_session`. |
| **2. Preserve recovery records after committed handle renames & accurately document `FILE_RENAME_INFO`** | `WindowsCleanupFs::move_verified_entry_same_volume` could return `Err(...)` if `GetFinalPathNameByHandleW` failed or diverged *after* `SetFileInformationByHandle` had already committed the rename; `execute_move` treated any `Err` as `AbortedSourceIntact` (prunable), `restore_item` reverted DB state to `Quarantined` claiming the payload remained in the vault, `cleanup_empty_quarantine_slot` treated failed probes as absence, `read_small_text_prefix` capped reads at `512` bytes (truncating longer `manifest.json` files during startup reconciliation), and the `rc2` report misstated `FILE_RENAME_INFO.RootDirectory` as `dst_parent_handle`. | Introduced `VerifiedMoveOutcome::{CommittedVerified, CommittedNeedsReconciliation { warning }}`. `Err(CleanupFsError)` is now returned **only** before `SetFileInformationByHandle` commits; any post-rename path-query error or unexpected path returns `Ok(CommittedNeedsReconciliation)`. On `CommittedNeedsReconciliation`, `execute_move` and `restore_item` preserve `manifest.json` (which records `expected_file_id: Option<(u32, u64)>` durably before the rename) and mark the item `QuarantineItemState::NeedsRecovery` (never `AbortedSourceIntact`, never reverting to `Quarantined`, never claiming source intact or payload in vault, and never pruning). Unified `cleanup_empty_quarantine_slot` and `recover_interrupted_items_on_startup` (`ProbePresence::{Present, Absent, Uncertain}`) so failed probes are treated as uncertain and preserve `manifest.json`; raised `read_small_text_prefix` cap to `64 KiB` so startup reconciliation verifies NTFS `file_id`, byte size, and `manifest.json` cleanly on reopen. Corrected all documentation of `FILE_RENAME_INFO` (Section 3.1). |

---

## 3. Precise Per-Route Safety Guarantees (`v1.2.1-rc3`)

| Route / Operation | Enforced Backend & UI Guarantees |
| --- | --- |
| **1. Volume Scan & Largest-File Accounting (`start_volume_scan`, `get_largest_files`)** | Strictly read-only `FindFirstFileExW` + non-hydrating `GetCompressedFileSizeW` walk; never follows junctions/symlinks or triggers cloud hydration. Starting a volume scan revokes any pending manual-delete or Cleanup confirmations in Rust. Classifies entries into `PersonalCandidate`, `TemporaryCandidate`, `Protected`, and `CheckRequired` so full disk usage remains truthful while defaulting **My drive** and **Files** to **Large user files** (`PersonalCandidate`). |
| **2. `System & protected` View (`Files` & `My drive`)** | Displays **only** `ScannedFileGroup::Protected` entries (zero temporary candidates). Entering clears prior selections and revokes active Rust confirmation sessions. Checkboxes, `Select eligible user files`, destructive context menus, keyboard `Delete`, and late inspection callbacks are unconditionally disabled while preserving browsing, detail properties (`"This file can't be deleted in GRAVITY."`), `Show in Explorer`, and `Copy path`. |
| **3. Live Row & Batch Safety Inspection (`inspect_files_safety`)** | Bounded (`<= 250` paths/batch), non-blocking live metadata and canonical-handle check (`GetFinalPathNameByHandleW` / `FindFirstFileExW`). Uninspected items show `"Checking…"` / `"Check required"` with zero destructive controls. Grants `OrdinaryEligibleUserFile` (`can_manual_delete: true`) **only** when positive personal-location proof (`SHGetKnownFolderPath(guid, 0)` or `verified_personal_roots`), regular-file status, `nNumberOfLinks == 1`, unlocked `dwShareMode = 0` + `DELETE` access, stable non-zero NTFS `file_id`, and absence of OS/app/game/install markers are all positively verified. |
| **4. Manual Permanent Deletion (`inspect_manual_delete_targets` → `execute_manual_delete`)** | Strips any non-eligible item from mixed selections with a plain-language reason (`excluded_targets`), focuses **Cancel** initially, and binds a single-use, 10-minute `session_id` inside mutex-coupled `ManualSessionRegistry` (`epoch` + `sessions`). Revoked atomically in Rust on Cancel/Escape (including late prepare after cancel), selection change, scope/view/drive switch, or rescan. At execution, re-runs `evaluate_live_file_safety`, opens the target with `dwShareMode = 0` + `FILE_FLAG_OPEN_REPARSE_POINT`, verifies canonical containment, `file_id`, size, timestamps, attributes, and `nNumberOfLinks == 1` on **that exact handle**, sets `FileDispositionInfo`, refreshes Windows free space, and reports estimated bytes separately from measured Windows free-space change. |
| **5. Automatic Temporary-File Cleanup (`scan_drive_cleanup_candidates` → `prepare_cleanup_confirmation` → `execute_cleanup_delete`)** | Suggests **only** files matching one of the 6 documented `(filename + known temp location)` rules that are `>= 24 hours` old, unlocked, single-hardlink regular files outside protected/GRAVITY/other-user trees. Always starts unchecked. Opening `PermanentDeleteModal` prepares a short-lived (`5 min`), single-use `confirmation_id` in mutex-coupled `CleanupConfirmRegistry` bound to `(preview_id, volume_id, PermanentDelete, approved_candidate_ids)`, focusing **Cancel** initially and revoking immediately in Rust on Cancel, Escape, late prepare after cancel, selection edits, drive switch, scope change, page leave, or rescan while keeping cached read-only scan results browsable across drive switches. Execution consumes `confirmation_id` once and re-verifies every file on an exclusive handle (`dwShareMode = 0`, `require_single_hardlink: true`). |
| **6. Same-Drive Quarantine Move & Restore (`run_cleanup_preview` → `prepare_cleanup_confirmation` → `execute_cleanup_move` → `restore_quarantine_item`)** | Validates scope roots, vault roots, move sources, vault payload containment, manifest IDs, and restore destinations through `cleanup::safety_policy`. Quarantine moves require a valid, single-use `QuarantineMove` `confirmation_id` from `CleanupConfirmRegistry` (revoked on Cancel/Escape/transitions identically to Permanent Delete). Durable `manifest.json` (storing `expected_file_id`) is written before `SetFileInformationByHandle`. Distinguishes pre-mutation failures (`Err`, leaving source/vault intact) from post-rename verification uncertainties (`CommittedNeedsReconciliation`, preserving `manifest.json` and marking `NeedsRecovery` without pruning or false status claims), reconciling `NeedsRecovery → Quarantined` or `NeedsRecovery → Restored` on reopen when NTFS `file_id`, byte size, and path probes positively confirm completion. |

### 3.1 Exact Win32 `FILE_RENAME_INFO` Method, Verified Guarantees & Limitations

Per Microsoft's [`FILE_RENAME_INFO` specification](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_rename_info) (`RootDirectory` must be `NULL` when supplying a full destination pathname via Win32 `SetFileInformationByHandle(..., FileRenameInfo)`), `WindowsCleanupFs::move_verified_entry_same_volume` enforces destination containment and stability as follows:

1. **Pre-Rename Handle Pinning & Canonical Validation**:
   - Validates single-component `dst_leaf` hygiene (rejecting `.`, `..`, `\`, `/`, `:`, and trailing dots/spaces) and strict containment of `src`, `dst_parent`, and `dst` inside `expected.mount_root`.
   - Opens `src_handle` exclusively (`dwShareMode = 0`, `WIN32_DELETE_ACCESS | WIN32_FILE_READ_ATTRIBUTES | WIN32_SYNCHRONIZE`, `FILE_FLAG_OPEN_REPARSE_POINT`) and verifies NTFS `(volume_serial, file_index)`, byte size, creation/modification timestamps, attributes, `nNumberOfLinks == 1` (for files), and canonical `GetFinalPathNameByHandleW(src_handle)` path on that handle.
   - Opens and pins `dst_parent_handle` (`WIN32_FILE_READ_DATA | WIN32_FILE_READ_ATTRIBUTES`, `FILE_SHARE_READ | FILE_SHARE_WRITE`, **omitting `FILE_SHARE_DELETE`**, `FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT`), verifies `dwVolumeSerialNumber == src_info.dwVolumeSerialNumber`, directory attribute, non-reparse attribute, canonical `GetFinalPathNameByHandleW(dst_parent_handle)` match, and re-runs `verify_no_reparse_ancestors` on the canonical destination chain **while `dst_parent_handle` is already pinned**.
2. **Kernel Handle Rename & Three-Outcome Post-Check**:
   - Constructs `FILE_RENAME_INFO` with `RootDirectory = NULL`, `ReplaceIfExists = FALSE` (`0`), and the extended-length canonical absolute destination path (`\\?\<canonical_dst_parent>\<dst_leaf>`) derived directly from `GetFinalPathNameByHandleW(dst_parent_handle)`, then calls `SetFileInformationByHandle(src_handle, FileRenameInfo, ...)` while **both** `src_handle` and `dst_parent_handle` remain open.
   - Queries `GetFinalPathNameByHandleW(src_handle)` afterward: returns `Ok(CommittedVerified)` on exact canonical match, or `Ok(CommittedNeedsReconciliation)` if `SetFileInformationByHandle` succeeded before a post-rename path-query error or mismatch.
3. **Empirically Verified NTFS Guarantees & Documented Limitations**:
   - Native Win32 tests (`platform::windows_cleanup_fs::tests::win32_handle_rename_verifies_destination_containment_parent_pinning_and_post_rename_fault_outcomes`) verify that omitting `FILE_SHARE_DELETE` on `dst_parent_handle` causes the Windows NTFS kernel to block `RemoveDirectoryW` on `dst_parent`, rename of `dst_parent`, rename of any ancestor directory above `dst_parent`, and any `CreateFileW(..., DELETE, ...)` open (`ERROR_SHARING_VIOLATION`), while `ReplaceIfExists = FALSE` prevents overwriting an existing destination entry.
   - **Limitation**: Windows NTFS requires `FILE_SHARE_WRITE` on `dst_parent_handle` for `SetFileInformationByHandle(..., FileRenameInfo)` itself to insert the new directory entry (omitting `FILE_SHARE_WRITE` causes `SetFileInformationByHandle` to fail with `ERROR_SHARING_VIOLATION`). Because Win32 `SetFileInformationByHandle` uses `RootDirectory = NULL` with a canonical path rather than a kernel directory handle in `RootDirectory`, Quarantine moves write `manifest.json` into `slot_dir` *before* renaming (making `slot_dir` non-empty so `FSCTL_SET_REPARSE_POINT` cannot convert `slot_dir` into a junction), and post-rename `GetFinalPathNameByHandleW(src_handle)` detects any unexpected final path and transitions the record into `NeedsRecovery` without data loss.

---

## 4. Before vs. After — Synthetic Test-Drive Visual Evidence

All screenshots were captured exclusively against a disposable synthetic `subst` volume (`Local Disk (B:)`) using isolated `GRAVITY_APP_DATA_DIR`, `WEBVIEW2_USER_DATA_FOLDER`, and `GRAVITY_INSTANCE_KEY`. Every PNG was visually reviewed and verified to contain only pure image chunks (`[IHDR,sRGB,gAMA,pHYs,IDAT,IEND]`, `0` ancillary text/EXIF chunks) and `0` host identifiers.

### 4.1 Baseline (`v1.2.0` Synthetic Test Drive)

| `v1.2.0` `Largest files` (unfiltered, no protection badge) | `v1.2.0` `Files` (managed game file selectable with green gain estimate) |
| --- | --- |
| ![v1.2.0 Largest files without protection badge](screenshots/v1.2.1/v120_before_largest_unbadged_dark.png) | ![v1.2.0 Game file checkbox and green After deletion estimate](screenshots/v1.2.1/v120_before_game_preselected_dark.png) |

### 4.2 Verified `v1.2.1` Synthetic Test Drive (Dark & Light Themes)

| Safety View | Dark Theme (`v1.2.1`) | Light Theme (`v1.2.1`) |
| --- | --- | --- |
| **1. `System & protected` Accounting** (`pagefile.sys`, `base_content.xpak`, `ntoskrnl.exe` with lock badges; zero temporary `.tmp` leaks, zero checkboxes, zero `Select eligible user files`) | ![Dark — System and protected list](screenshots/v1.2.1/v121_01_protected_largest_dark.png) | ![Light — System and protected list](screenshots/v1.2.1/v121_01_protected_largest_light.png) |
| **2. Genuinely Read-Only Detail Pane** (`pagefile.sys` showing `"This file can't be deleted in GRAVITY."`, Windows System Settings guidance, zero selection or deletion controls anywhere in view) | ![Dark — Read-only detail pane](screenshots/v1.2.1/v121_02_readonly_detail_dark.png) | ![Light — Read-only detail pane](screenshots/v1.2.1/v121_02_readonly_detail_light.png) |
| **3. Positive Personal-Folder Verification & Eligible User File** (`B:\Videos\studio_walkthrough_master.mp4` stays unselectable until `B:\Videos` is verified as a personal folder; neutral lilac projection afterward) | ![Dark — Verified personal folder and user file](screenshots/v1.2.1/v121_03_eligible_user_file_dark.png) | ![Light — Verified personal folder and user file](screenshots/v1.2.1/v121_03_eligible_user_file_light.png) |
| **4. High-Confidence Temporary Cleanup** (only aged documented `MSI8F42.tmp` & `~DF4B10.tmp`, starting unchecked; recent `< 24h` `MSI9999.tmp` excluded) | ![Dark — High-confidence cleanup](screenshots/v1.2.1/v121_04_high_confidence_cleanup_dark.png) | ![Light — High-confidence cleanup](screenshots/v1.2.1/v121_04_high_confidence_cleanup_light.png) |
| **5. Default `Large user files` Empty State** (when only protected system/game files exist on the drive, default view stays empty and links to read-only inspection) | ![Dark — Empty state when only protected files exist](screenshots/v1.2.1/v121_05_empty_state_dark.png) | ![Light — Empty state when only protected files exist](screenshots/v1.2.1/v121_05_empty_state_light.png) |
| **6. Mixed Selection Pruning & Fresh Confirmation** (newly locked `mutable_render_session.mkv` stripped from pending action & byte total, banner explains why, **Cancel** focused) | ![Dark — Mixed selection pruned confirmation](screenshots/v1.2.1/v121_06_mixed_selection_dark.png) | ![Light — Mixed selection pruned confirmation](screenshots/v1.2.1/v121_06_mixed_selection_light.png) |

---

## 5. Regression Test Matrix & Executed Quality Gates (`v1.2.1-rc3`)

### 5.1 Targeted `rc3`, Follow-Up `rc2`, and Core Safety Regression Coverage

| Regression Area | Executed Test Names & Suites | Result |
| --- | --- | --- |
| **RC3 Fix 1 — Cleanup modal cancellation, Escape, selection edits, drive/scope switch, atomic preview & confirmation publication, stale ID replay, and fresh confirmation** | `cleanup::coordinator::tests::v121_rc3_cleanup_confirmations_enforce_single_use_revocation_and_atomic_preview_publication`, `src/features/cleanup/cleanupStore.test.ts` (`revokes backend Cleanup confirmations on cancel, selection edits, drive switches, scope changes, scan invalidation, and late prepare responses while keeping cached previews browsable`), `src/App.test.tsx` (`v1.2.1-rc3: connects both Cleanup modals, Escape, selection edits, scope changes, and drive switches to real backend confirmation revocation while preserving cached previews and allowing fresh confirmation`) | **Passed** (`0` mutations after Cancel, Escape, stale ID replay, operation/selection mismatch, drive/scope switch, or cancellation during preview registration / confirmation preparation; cached previews stay browsable; fresh confirmation executes once) |
| **RC3 Fix 2 — Deterministic post-rename fault injection after actual Win32 `SetFileInformationByHandle` rename (Quarantine move & restore), uncertain-probe manifest protection, reopen reconciliation, and `FILE_RENAME_INFO` parent handle pinning** | `cleanup::coordinator::tests::v121_rc3_post_rename_faults_preserve_recovery_records_and_reconcile_on_reopen`, `platform::windows_cleanup_fs::tests::win32_handle_rename_verifies_destination_containment_parent_pinning_and_post_rename_fault_outcomes` | **Passed** (Post-rename `PathQueryError` and `UnexpectedResolvedPath` preserve exact NTFS `file_id`, bytes, and `manifest.json` under `NeedsRecovery`, never claim source intact or payload in vault, survive uncertain probe failures in `cleanup_empty_quarantine_slot`, and reconcile cleanly to `Quarantined` / `Restored` on reopen; pre-mutation failures leave source and vault untouched) |
| **RC2 — Positive personal-location proof, redirected Known Folders, unverified writable folders, non-binary custom-install data files, failed metadata access, and post-inspection changes** | `cleanup::coordinator::tests::v121_followup_positive_personal_location_redirected_folders_custom_install_data_and_failed_metadata` | **Passed** (`0` delete attempts on unverified writable paths, custom-install data files, failed-metadata paths, and post-inspection mutations) |
| **RC2 — Handle-bound Quarantine move & restore: source replacement, changed parent, destination collision, pre-mutation failure after bookkeeping, and normal round trip** | `cleanup::coordinator::tests::v121_followup_handle_bound_quarantine_and_restore_prevent_replacement_collision_and_bookkeeping_loss`, `cleanup::coordinator::tests::v121_quarantine_move_and_restore_enforce_central_safety_policy_and_zero_move_attempts_for_prohibited_targets` | **Passed** (Replacement file untouched; existing destination never overwritten; vault payload/manifest preserved; clean round trip succeeds) |
| **RC2 — `System & protected` separation from temporary candidates, independent read-only lock, and manual confirmation revocation** | `scanner::tree_index::tests::v121_followup_largest_files_separates_protected_temporary_personal_and_unverified_groups`, `cleanup::coordinator::tests::v121_followup_revokes_cancelled_and_stale_confirmations_in_rust_across_all_transitions`, `src/features/cleanup/manualDeleteStore.test.ts`, `src/App.test.tsx` | **Passed** (`0` temp files, `0` checkboxes, and `0` `Select eligible user files` controls in `System & protected`; cancelled manual sessions rejected in Rust) |
| **Core 11-row Windows OS, virtual-memory (`pagefile.sys`/`hiberfil.sys`/`swapfile.sys`), `FILE_ATTRIBUTE_SYSTEM`, multi-hardlink (`require_single_hardlink: true`), reparse-ancestor TOCTOU, and single-use session matrix** | `cleanup::safety_policy::tests::*`, `cleanup::coordinator::tests::v121_safety_matrix_live_inspection_and_manual_delete_enforce_system_attr_missing_id_hardlinks_aliases_and_toctou`, `cleanup::preview::tests::*` | **Passed** (`0` destructive filesystem calls for all prohibited targets) |

### 5.2 Executed Commands, Counts & Environment Boundaries

| Command / Verification Gate | Recorded Result |
| --- | --- |
| `npm run typecheck` (`tsc --noEmit`) | **Passed** (`Exit 0`, `0` errors) |
| `npm run lint` (`eslint .`) | **Passed** (`Exit 0`, `0` errors, `0` warnings) |
| `npm run test -- --run` (Vitest) | **Passed** (`11` test files, `45` passed, `0` failed, `0` skipped) |
| `npm run build` (`vite build`) | **Passed** (`Exit 0`) |
| `cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check` | **Passed** (`Exit 0`) |
| `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings` | **Passed** (`Exit 0`, `0` warnings) |
| `cargo test --manifest-path src-tauri/Cargo.toml` | **Passed** (`80` passed, `0` failed, `0` ignored in `gravity_lib`; `1` ignored explicit Phase 08 throughput benchmark `bench_phase08_scanner_throughput` in `tests/perf_bench.rs`) |
| Native Windows `x64` Tauri Release & NSIS Build (`CARGO_ENCODED_RUSTFLAGS` `--remap-path-prefix` + `npx tauri build --bundles nsis`) | **Passed** (`Exit 0`) |
| Extracted Public Source Archive Build Verification (`npm run typecheck`, `npm run test -- --run`, `npm run build`, `cargo check --manifest-path src-tauri/Cargo.toml --all-targets --offline`) | **Passed** (`Exit 0` across all 4 checks on extracted `GRAVITY-Orbit-v1.2.1-public-source.zip`) |

**Environment Limits & Unverified Live-OS Scenarios (By Safety Design)**:
- All tests were executed under a standard non-elevated Windows account against disposable synthetic fixtures and isolated temporary SQLite/WebView2 directories.
- Destructive operations against a real live Windows boot partition, real installed games, or a switched secondary local Windows user session were intentionally **not** executed (`unverified against live host OS files by safety policy; verified deterministically via synthetic Windows/EFI/paging/other-profile fixtures and native Win32 handle tests`).

---

## 6. `v1.2.1-rc3` Candidate Deliverables, Checksums & Redacted Privacy Audit

### 6.1 Fresh Unsigned Candidate Artifacts (`dist-release/v1.2.1-rc3/`)

*(Earlier `dist-release/v1.2.1-rc2/`, `dist-release/v1.2.1/`, `v1.2.0-orbit`, `v1.1.0`, and `v1.0.0` artifacts remain untouched.)*

| Artifact | Relative Path | Size (Bytes) | SHA-256 |
| --- | --- | ---: | --- |
| **Windows `x64` NSIS Installer (`UNSIGNED`)** | `dist-release/v1.2.1-rc3/GRAVITY_1.2.1_x64-setup-UNSIGNED.exe` | `5,958,558` | `7c5655c31abb1dc3cbb8847c9bc9d4a6e6ce55f8a24b2b2a4322c05a7f6ece8c` |
| **Installer SHA-256 Checksum** | `dist-release/v1.2.1-rc3/GRAVITY_1.2.1_x64-setup-UNSIGNED.exe.sha256` | `102` | Matches NSIS installer digest above |
| **Portable Windows `x64` Archive (`UNSIGNED`)** | `dist-release/v1.2.1-rc3/GRAVITY_1.2.1_Windows_x64-UNSIGNED.zip` | `8,045,681` | `c4e51a99dc8cbce80c9e9a8a350d2b8698dab37725e551b8592606f45eeafd5f` |
| **Portable Archive SHA-256 Checksum** | `dist-release/v1.2.1-rc3/GRAVITY_1.2.1_Windows_x64-UNSIGNED.zip.sha256` | `103` | Matches portable archive digest above |
| **Allowlisted Public Source Export** | `dist-release/v1.2.1-rc3/GRAVITY-Orbit-v1.2.1-public-source.zip` | See `.sha256` | Detached SHA-256 stored at `GRAVITY-Orbit-v1.2.1-public-source.zip.sha256` |

### 6.2 Redacted Privacy & Personal-Data Audit (`v1.2.1-rc3`)

| Audited Target | Checked Categories (ASCII/UTF-8, UTF-16LE, Filenames & PNG Chunks) | Redacted Findings |
| --- | --- | --- |
| `dist-release/v1.2.1-rc3/GRAVITY-Orbit-v1.2.1-public-source.zip` (all extracted files, filenames & 14 PNGs) | `<REDACTED_HOST_USERNAME>`, `<REDACTED_HOST_SHORT_PROFILE>`, `<REDACTED_COMPUTERNAME>`, `<REDACTED_WINDOWS_SID>`, `<REDACTED_TEST_ACCOUNT>`, `<REDACTED_PERSONAL_PATH>`, `<REDACTED_EMAIL_IN_SOURCE_OR_DOCS>`, `<REDACTED_SECRET_TOKEN>`, PNG `tEXt`/`zTXt`/`iTXt`/`eXIf`/`tIME` chunks, excluded private phase reports | **`0` matches** (`0` ancillary PNG metadata chunks; private phase/dev logs excluded from export and preserved locally) |
| `src-tauri/target/release/gravity.exe` | `<REDACTED_HOST_USERNAME>`, `<REDACTED_HOST_SHORT_PROFILE>`, `<REDACTED_COMPUTERNAME>`, `<REDACTED_WINDOWS_SID>`, `<REDACTED_TEST_ACCOUNT>` (ASCII/UTF-8 & UTF-16LE) | **`0` matches** (`CARGO_ENCODED_RUSTFLAGS` `--remap-path-prefix` active) |
| `dist-release/v1.2.1-rc3/GRAVITY_1.2.1_x64-setup-UNSIGNED.exe` | Same host, SID, short-profile & test-account byte scan (ASCII/UTF-8 & UTF-16LE) | **`0` matches** |
| `dist-release/v1.2.1-rc3/GRAVITY_1.2.1_Windows_x64-UNSIGNED.zip` | Same host, SID, short-profile & test-account byte scan (ASCII/UTF-8 & UTF-16LE) | **`0` matches** |

### 6.3 Remaining Architectural Limitations

1. **Same-Volume Handle-Bound Quarantine Moves Only**: `SetFileInformationByHandle(..., FileRenameInfo)` guarantees atomic handle-bound relocation only within the same Windows volume. Cross-volume Quarantine moves and restores are explicitly refused rather than falling back to non-atomic copy-and-delete.
2. **Win32 `FILE_RENAME_INFO` `RootDirectory = NULL` & `FILE_SHARE_WRITE` Requirement**: As detailed in Section 3.1, Win32 `SetFileInformationByHandle` requires `RootDirectory = NULL` with a full canonical pathname and NTFS requires `FILE_SHARE_WRITE` on the pinned destination-parent handle. Omitting `FILE_SHARE_DELETE` prevents deleting or renaming the destination parent or its ancestors during the rename, pre-writing `manifest.json` keeps Quarantine slots non-empty against junction conversion, and post-rename handle-path verification routes any discrepancy into `NeedsRecovery` rather than silent data loss.
3. **User-Placed Unmarked Files Inside Verified Personal Folders**: Files unpacked manually inside a Known Personal Folder or a user-verified personal directory *without* standard installer or game markers (`unins000.exe`, `uninstall.exe`, `AppxManifest.xml`, `MicrosoftGame.config`, `gamelaunchhelper.exe`, `.egstore`, `.build.info`, `UnityPlayer.dll`, Unreal `Engine\Binaries`) reside in verified personal space and can be manually selected by the user; however, GRAVITY never suggests them for cleanup and always requires explicit confirmation.
4. **Stable File-ID & Single-Hardlink Requirement**: Filesystems or virtualized mounts that do not report a stable non-zero file identifier fail closed as `UnknownOrUnverified` (`MissingFileIdentity`) for destructive actions.
5. **Unsigned Candidate Distribution**: Candidate binaries are explicitly labeled `UNSIGNED`; Windows Defender SmartScreen may warn until Authenticode code signing is applied.

---

## 7. User-Facing Safety Note & Draft `v1.2.0` GitHub Release Advisory

### 7.1 User-Facing Safety Note (For `v1.2.1` Release Description)

> **File Safety in GRAVITY Orbit (`v1.2.1`)**  
> GRAVITY is read-only by default and never deletes or moves files automatically. Automatic **Cleanup** suggestions are limited strictly to high-confidence stale temporary files (`>= 24 hours` old) matching documented Windows/application temp rules and always start unchecked. On **My drive** and **Files**, largest-file lists default to **Large user files**, require positive personal-folder verification before manual selection, and keep Windows OS files (`pagefile.sys`, `hiberfil.sys`, `System32`, `WinSxS`), installed applications, and managed games (`XboxGames`, `Steam`, `Epic Games`, etc.) strictly read-only (`"This file can't be deleted in GRAVITY."`).

### 7.2 Draft Advisory for `v1.2.0` Release Page (`https://github.com/Akar-09/GRAVITY-Orbit`)

```markdown
### Important Safety Update — Please Upgrade to GRAVITY Orbit v1.2.1

We recommend all **v1.2.0** users upgrade to **v1.2.1**.

- **Why we are issuing v1.2.1**: In `v1.2.0`, the **Largest files** view listed large Windows system, application, and game files alongside personal files without an explicit `Protected` lock badge, and clicking a file row could pre-select its checkbox and display an estimated free-space gain before backend safety checks ran on confirmation. No accidental system-file deletion or OS damage has been reported, and `v1.2.0` already blocked critical Windows OS files in its backend deletion guard, but the UI could make essential files look removable.
- **What changed in v1.2.1**:
  1. **Large user files by default & genuinely read-only `System & protected` view**: **My drive** and **Files** default to **Large user files**, while **System & protected** provides strictly read-only disk accounting with zero checkboxes, zero temporary-file rows, and zero bulk-selection controls.
  2. **Positive personal-location proof & live handle verification**: Manual deletion requires a verified personal folder for the current user (`Documents`, `Downloads`, `Desktop`, `Videos`, `Pictures`, `Music`, including redirected Known Folders, or an explicitly verified personal data folder), single hard-link verification, and an unlocked exclusive file handle.
  3. **Handle-bound Quarantine, post-rename recovery reconciliation & atomic confirmation revocation**: Same-drive Quarantine moves and restores bind directly to the verified Win32 file handle (`SetFileInformationByHandle` without overwrite, preserving `manifest.json` and `NeedsRecovery` reconciliation across any post-rename uncertainty), and cancelled or stale confirmations in both Files and Cleanup are immediately revoked in the Rust backend.

Verify the `v1.2.1` installer SHA-256 before installing:
`7c5655c31abb1dc3cbb8847c9bc9d4a6e6ce55f8a24b2b2a4322c05a7f6ece8c` (`GRAVITY_1.2.1_x64-setup-UNSIGNED.exe`)
```
