# AGENTS.md — Engineering Rules & Context for GRAVITY

**Product**: GRAVITY — Intelligent Storage Detective  
**Tagline**: *Every gigabyte has a story.*  
**Platforms**: Local-first native desktop application for **Windows 10/11 (`x64`)**, **Linux (`amd64` `.deb` / `x86_64` `.rpm`)**, and **macOS (`arm64` Apple Silicon / `x86_64` Intel `.dmg`)** (Tauri v2 + Rust + React 19 + Strict TypeScript + SQLite)

---

## 1. Core Product Principles

1. **Truthful Local Measurement**: Never fabricate scan results, file trees, or historical trend lines in the running application. Mock fixtures belong strictly inside unit/component tests (`*.test.ts`, `*.test.tsx`, `#[cfg(test)]`). Never ship placeholder `Unsupported*` providers on supported desktop platforms. When historical or scan data does not exist yet, render clear, honest empty states explaining why and which capability enables it.
2. **Read-Only Default & Fail-Closed Cross-Platform File Safety**: Volume discovery, scanning, size maps, temporary-file inspection, and snapshot comparisons are strictly read-only on user volumes. All persistent metadata writes are confined to GRAVITY's own platform local data directory (`app_local_data_dir`: `%LOCALAPPDATA%\com.gravity.storagedetective` on Windows, `$XDG_DATA_HOME/com.gravity.storagedetective` / `~/.local/share/com.gravity.storagedetective` on Linux, `~/Library/Application Support/com.gravity.storagedetective` on macOS). Any file deletion or Quarantine move/restore must pass GRAVITY's central authoritative Rust file-safety guard (Section 2A), platform capability verification, and explicit per-batch user confirmation.
3. **Standard Non-Elevated User Privileges Across Every OS**: Volume discovery, scanning, and cleanup checks must run cleanly under a standard non-elevated user account on Windows, Linux, and macOS. Never elevate GRAVITY (`sudo`, UAC, `pkexec`), never disable SIP/Gatekeeper/TCC, never request Full Disk Access automatically, never invoke `rm`/`chmod`/`chown` or interpolated shell strings, and never take ownership, modify ACLs, clear protective file attributes/flags, or terminate processes/services to unlock files.
4. **Offline, Private & Sanitized by Default**: Zero required accounts, zero cloud dependencies, zero API keys in core flows, and telemetry off (`false`) by default. Optional AI explanations require explicit user opt-in, per-send approval of the path-free JSON packet, and native OS secret storage (Windows DPAPI, macOS Keychain, or Linux `libsecret` Secret Service — failing closed with key saving disabled if unavailable rather than storing plaintext keys). Keep machine-specific host paths, personal filenames, credentials, and real-drive screenshots out of public documentation, tests, and release binaries.

---

## 2. Architecture & Module Boundaries

### Frontend (`src/`)
- `src/pages/`: Top-level Orbit route views (`OverviewPage` / **My drive**, `StorageExplorerPage` / **Files**, `CleanupPage` / **Cleanup**, `ChangesPage` / **Changes**, `SettingsPage`). Pages compose feature hooks and reusable UI components; they never call `invoke()` directly.
- `src/components/layout/`: Desktop window chrome (`Titlebar`, `AppShell`, `OrbitDrivePicker`), adapting window controls, shortcuts (`Alt+1..5` / `Alt+Up` on Windows & Linux; `⌘1..5` / `⌘↑` + traffic-light overlay gutter on macOS), and native reveal labels (**Show in Explorer** / **Show in File Manager** / **Reveal in Finder**).
- `src/components/charts/`: Reusable ECharts and SVG visualizations (`StorageTreemapChart`, `FreeSpaceHistoryChart`) with accessible keyboard/screen-reader equivalents.
- `src/components/ui/`: Shared primitive components (`Card`, `Button`, `Badge`, `EmptyState`, `ErrorBanner`, `Tooltip`, `DisabledFeatureAction`, `Skeleton`).
- `src/features/`: Zustand state stores (`drives/`, `scanner/`, `explorer/`, `cleanup/`, `detective/`, `monitoring/`, `summary/`, `settings/`, `navigation/`). Async IPC queries must guard against out-of-order late responses via monotonic sequence counters and invalidate across volume switches, rescans, mutations, and window focus/tray resume.
- `src/services/`: Typed Tauri IPC client (`ipc/`), cross-platform path/capability helpers (`platform/platform.ts`, preserving case sensitivity on Linux and `/` root paths on Unix), and pure byte/time formatters (`format/`).
- `src/types/`: Strict shared TypeScript domain and IPC contracts mirroring Rust `serde` structs 1:1.

### Rust Backend (`src-tauri/src/`)
- `domain/`: Pure data structures (`drive.rs`, `scan.rs`, `explorer.rs`, `cleanup.rs`, `detective.rs`, `monitoring.rs`, `summary.rs`, `settings.rs`, `platform.rs`, `error.rs`), `PlatformCapabilities`, OS-aware path key normalization, and deterministic capacity / block-allocation math.
- `platform/`: Traits and OS-specific implementations:
  - **Windows (`#[cfg(windows)]`)**: `windows_drives.rs`, `windows_fs.rs`, `windows_cleanup_fs.rs`, `windows_safety_env.rs`, `windows_instance.rs`, `windows_tray.rs`, `windows_ai_provider.rs`.
  - **Linux (`#[cfg(target_os = "linux")]`)**: `linux_drives.rs` (`/proc/self/mountinfo` + `statvfs` + `/dev/disk/by-uuid` + bind/Btrfs deduplication) plus shared Unix modules.
  - **macOS (`#[cfg(target_os = "macos")]`)**: `macos_drives.rs` (`getfsstat` + `getattrlist` volume UUID/name + `pathconf(_PC_CASE_SENSITIVE)` + APFS `/` + `/System/Volumes/Data` container unification) plus shared Unix modules.
  - **Shared Unix (`#[cfg(unix)]`)**: `unix_fs.rs` (anchored component-by-component `openat(O_NOFOLLOW | O_DIRECTORY | O_CLOEXEC)` from scan root + scan-start mount snapshot catching same-device bind/Btrfs mounts + `(st_dev, st_ino)` cycle guard + `fstatat(AT_SYMLINK_NOFOLLOW)` + `st_blocks * 512` + macOS `SF_DATALESS` + collision-free non-UTF-8 hex encoding), `unix_safety_env.rs`, `unix_cleanup_fs.rs`, `unix_instance.rs` (`flock` + `0600` Unix domain socket), `unix_tray.rs` (Tauri v2 `TrayIconBuilder`), `unix_ai_provider.rs` (macOS `Security.framework` Keychain / Linux `secret-tool` stdin + zero-redirect transport).
  - Keep OS-specific `unsafe` FFI confined exclusively inside `platform/` with `#![forbid(unsafe_code)]` enforced on all non-platform modules and documented safety invariants on every FFI call.
- `cleanup/`: `#![forbid(unsafe_code)]` central cross-platform file-safety policy engine (`safety_policy.rs`), documented temporary-file preview (`preview.rs`), manual permanent-deletion inspection (`manual_delete.rs`), and capability-gated execution/quarantine coordinator (`coordinator.rs`).
- `scanner/`: `#![forbid(unsafe_code)]` bounded-concurrency directory walk (`worker.rs`), compact tree index (`tree_index.rs`), and lifecycle/cancellation manager (`coordinator.rs`). Never follow directory junctions, symlinks, magic links, or nested cross-device mounts, and never open cloud-placeholder data handles (`FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS` on Windows; `SF_DATALESS` on macOS).
- `db/`: SQLite connection management (`connection.rs`), versioned forward migrations (`migrations.rs`, `v1..v10`), and repositories. **Every SQL query must use parameterized bindings (`params![...]`)**—string-interpolated SQL is forbidden.
- `commands/`: Thin async Tauri command handlers delegating blocking OS/SQLite work to `tokio::task::spawn_blocking` or dedicated worker threads.
- `logging.rs`: Size-bounded rolling log writer under `<app_local_data_dir>/logs/`.

---

## 2A. Mandatory Cross-Platform File-Deletion & Quarantine Safety Guard (`v1.2.1+` / `v1.3.0`)

Every feature touching file eligibility, reclaimable-space estimation, permanent deletion, or Quarantine move/restore **must** obey all of the following invariants:

1. **One Authoritative Rust Safety Engine (`cleanup::safety_policy`) & Capability Gate (`PlatformCapabilities`)**:
   - All scan-result safety hints, live inspections, permanent deletions, and Quarantine scopes/vaults/moves/restores must delegate to `cleanup::safety_policy`.
   - **Truthful Fail-Closed Destructive Gate on Linux & macOS**: Enable in-app destructive deletion or Quarantine on a non-Windows target **only** when native OS primitives and executed concurrent-replacement tests prove object-identity binding, containment, no-overwrite, and post-commit recovery equivalent to GRAVITY's Win32 handle-bound contract. Until verified on native hosts, `PlatformCapabilities::for_host` sets `supports_verified_manual_delete = false`, `supports_verified_cleanup_delete = false`, and `supports_verified_quarantine = false` on Linux and macOS: `CleanupCoordinator::ensure_destructive_supported()` declines destructive commands in Rust before any filesystem mutation, and the Orbit UI suppresses destructive checkboxes, buttons, menus, and reclaim projections while offering native reveal (**Show in File Manager** / **Reveal in Finder**) and OS uninstall guidance.
   - Frontend category, file size, extension, pathname text, apparent write permission, or user confirmation are **never** sufficient on their own to permit deletion or movement. No developer mode or confirmation override may bypass `Protected`, `UnknownOrUnverified`, or a disabled platform capability.

2. **Four-State Fail-Closed Classification Across Windows, Linux & macOS**:
   - `RecognizedTemporaryFile`: Matches a narrowly documented `(filename + known temp location)` rule (`>= 24 hours` old, regular single-hardlink unlocked file). Starts unchecked; read-only on Linux/macOS (`can_permanent_delete = false`) and confirm-gated on Windows.
   - `OrdinaryEligibleUserFile`: Verified regular single-hardlink unlocked file carrying **positive personal-location proof** for the current user (resolved Windows Known Personal Folders, XDG user dirs on Linux with case-sensitive path matching, `dirs` personal folders on macOS, or an explicitly verified personal root) outside any detected OS, package, app-bundle, or game installation.
   - `Protected`: Strictly read-only (`0` removable bytes). Protects:
     - **Windows**: OS/System32/SysWOW64/WinSxS/servicing/drivers, Boot/EFI/Recovery, `pagefile.sys`/`hiberfil.sys`/`swapfile.sys` on any volume, system volume metadata, registry hives & crypto/credential stores, `Program Files*`/`ProgramData`/`WindowsApps`/AppData packages & runtimes, managed/custom games, other users' profiles, system/read-only/locked/multi-hardlink/reparse/cloud-placeholder files, and GRAVITY's own executable/data/vault.
     - **Linux**: `/boot`, `/efi`, `/etc`, `/usr`, `/bin`, `/sbin`, `/lib*`, `/var/lib`, `/var/cache`, `/opt`, `/snap`, `/proc`, `/sys`, `/dev`, `/run`, `/swapfile`, `lost+found`, Flatpak/Snap trees (`~/.var`, `~/snap`), credentials/config (`~/.ssh`, `~/.gnupg`, `~/.config`, `~/.local/share`), other users' homes (`/root`, `/home/<other>`), files not owned by `geteuid()`, immutable/append-only files, multi-hardlink/symlink/special nodes, and GRAVITY's own binary/data.
     - **macOS**: `/System`, `/Library`, `/Applications`, `/usr`, `/bin`, `/sbin`, `/cores`, `/dev`, `/private/{etc,var/db,var/vm}`, `sleepimage`/swapfiles, any `*.app` / `*.framework` / `*.kext` / `*.plugin` / `*.prefPane` bundle anywhere on disk, `~/Library` (including `Keychains`, `Application Support`, `Caches`, `Containers`), Time Machine (`Backups.backupdb`, `*.backupbundle`, `.MobileBackups`), Spotlight/APFS metadata, `/Users/Shared` and `/Users/<other>`, files not owned by `geteuid()`, `UF_IMMUTABLE | SF_IMMUTABLE`, `SF_DATALESS` cloud placeholders, symlinks/multi-hardlinks, and GRAVITY's own `.app`/data.
   - `UnknownOrUnverified`: Fails closed as read-only whenever metadata inspection, canonical path containment, stable `(device_or_serial, inode_or_file_index)` `file_id`, ownership, installation markers, or positive personal-location proof cannot be verified.

3. **Handle-Bound Mutation, Three-Outcome Move Reconciliation & Atomic Session Revocation (Windows)**:
   - Permanent deletion verifies NTFS `file_id`, size, timestamps, canonical path, attributes, `DELETE` access, and `nNumberOfLinks == 1` on the **same exclusive Win32 handle (`dwShareMode = 0`)** used for `FileDispositionInfo`.
   - Same-drive Quarantine moves and restores use handle-bound `SetFileInformationByHandle(..., FileRenameInfo)` (`RootDirectory = NULL`, `ReplaceIfExists = FALSE`, canonical path derived from pinned `dst_parent_handle`), distinguishing pre-mutation errors from post-rename verification uncertainties (`CommittedNeedsReconciliation` -> `NeedsRecovery` with preserved `manifest.json` and NTFS `file_id` reconciliation on reopen).
   - Separate read-only Cleanup previews from short-lived, single-use Rust confirmation authorizations (`cleanup_confirm_registry`, `manual_session_registry`) with mutex-coupled epochs so publication and revocation are atomic across Cancel, Escape, late prepare responses, selection/scope/drive transitions, and rescans.

---

## 3. Data & Byte-Unit Rules

- Store and transmit all storage capacities as non-negative integer byte counts (`u64` in Rust, safe integer `number` in TypeScript, `INTEGER` in SQLite).
- Keep volume-wide `total_bytes`, `free_bytes`, and `used_bytes = total_bytes - free_bytes` distinct from `caller_available_free_bytes` (`GetDiskSpaceInformationW` on Windows, `statvfs` `f_bfree` vs `f_bavail` on Linux, `getfsstat` / unified APFS Data container `f_bavail` on macOS). Never double-count shared APFS container volumes or duplicate Linux bind/Btrfs subvolume mounts.
- Always distinguish **Estimated on-disk bytes** from **Measured OS free-space change**, and never count protected, unknown, locked, or multi-hardlink files toward recoverable space.

---

## 4. Verification & Release Hygiene Checklist

1. `npm run typecheck` (zero TypeScript errors under strict mode)
2. `npm run lint` (zero ESLint errors or warnings)
3. `npm run test -- --run` (all Vitest frontend & cross-platform suites green)
4. `npm run build` (clean production frontend bundle)
5. `cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check`
6. `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`
7. `cargo test --manifest-path src-tauri/Cargo.toml` (including Windows, Linux, and macOS safety-policy, mount-parser, migration, and negative spy tests)
8. Native Tauri release & installer builds (`.github/workflows/ci-build.yml` across Windows, Linux, and macOS) with `--remap-path-prefix` and binary/archive privacy scans confirming zero personal host paths or credentials
