# GRAVITY v1.4.0 — Final Cross-Platform Release Verification Report

**Release Candidate:** `v1.4.0-rc1`  
**Local Release Branch:** `release/v1.4.0` (branched from verified `feature/direct-drive-management` including commit `f1455e6a0b43cb6be61566c38edb1f34cd6096b2` and `b7bfdb4`; not pushed or published)  
**Candidate Source Commit:** `4664da89dc661a35c086a87bf9eb52a15954b991` (`4664da8`)  
**Existing Public Release:** `v1.3.0` preserved unchanged on GitHub; publishing remains paused pending owner approval.

---

## 1. Windows Upgrade Data Protection

The existing installation and database were backed up and integrity-checked locally. Standard-identity installer upgrade and lifecycle checks use synthetic SQLite fixtures on disposable CI runners.

---

## 2. Five-Platform Verification Status Matrix

| Target Platform & Package | Local Gates / Build | Native CI Package & Lifecycle Verification | Signing / Notarization Status | Current Status |
| --- | --- | --- | --- | --- |
| **Windows x64 (`.exe` NSIS + `.zip` portable)** | **PASS** — `112/112` Rust unit tests, `2/2` `windows_direct_mgmt_smoke`, `67/67` Vitest, `clippy -D warnings`, `rustfmt`, `tsc`, `eslint`, `vite build`, path-remapped NSIS + portable build (`0` binary privacy hits); prior isolated `GRAVITY Test` live UIA E2E on `f1455e6` **21/21 PASS** | **PENDING CI RUN** — `windows-x64` job in `.github/workflows/ci-build.yml` upgraded to test clean public `v1.3.0` install (SHA-256 verified), synthetic history/snapshots/settings seed, live upgrade to standard `v1.4.0` (including `hooks.nsh` shutdown), DB preservation, launch/shutdown, `windows_direct_mgmt_smoke` (Recycle Bin, permanent delete, junction/system/driver/runtime/Xbox protection, direct disposable app uninstall + rescan), uninstall preserving DB, and reinstall | **Unsigned** (no Authenticode certificate applied; Windows SmartScreen may warn) | **Local PASS · Standard CI Upgrade Pending Hosted Run** |
| **Linux Ubuntu 24.04 amd64 (`.deb`)** | **PASS (Audit & Frontend/Shared Rust)** — Cross-platform Unix portability audit completed (`4` Linux/macOS Rust issues in `apps/coordinator.rs` & `apps/discovery.rs` fixed in `4664da8`; `unix_native_smoke.rs` expanded to assert disabled app uninstall and manual removal) | **PENDING CI RUN** — `linux-deb-x64` job on `ubuntu-24.04` runs Clippy `-D warnings`, Rust unit + `unix_native_smoke` (real mounts, scan, listing/visualization, Changes diff across restart, fail-closed disabled deletion/uninstall), `.deb` build, `apt` install, `ldd`, `.desktop` check, Xvfb+D-Bus GUI launch (`v1.4.0`), `--shutdown-existing`, uninstall preserving `gravity.db`, and reinstall | **Unsigned** (local `.deb` candidate; no GPG repo signature) | **Pending Hosted CI Run** |
| **Linux Fedora 44 x86_64 (`.rpm`)** | **PASS (Audit & Frontend/Shared Rust)** — Same cross-platform audit & expanded `unix_native_smoke.rs` (preserves Fedora container `overlay` root exclusion while running full scan/Changes/fail-closed checks) | **PENDING CI RUN** — `linux-rpm-x64` job in `fedora:44` container runs Clippy `-D warnings`, Rust unit + `unix_native_smoke`, native `.rpm` build, `dnf` install, `ldd`, `.desktop` check, non-root `gravitytester` Xvfb+D-Bus GUI launch (`v1.4.0`), `--shutdown-existing`, uninstall preserving `gravity.db`, and reinstall | **Unsigned** (no RPM GPG signature) | **Pending Hosted CI Run** |
| **macOS 15 Apple Silicon (`arm64` `.dmg`)** | **PASS (Audit & Frontend/Shared Rust)** — Same cross-platform audit & expanded `unix_native_smoke.rs` (verifies unified `/` + `/System/Volumes/Data` APFS reporting, `pathconf(_PC_CASE_SENSITIVE)`, scan, Changes diff, and fail-closed read-only mode) | **PENDING CI RUN** — `macos` matrix on native `macos-15` (`arm64`) runs Clippy `-D warnings`, Rust unit + `unix_native_smoke`, `.app`/`.dmg` build, `hdiutil attach`, `ditto` install, `lipo -archs` (`arm64`), `codesign` & `spctl` reporting, native app launch (`v1.4.0`), `--shutdown-existing`, removal preserving `gravity.db`, and reinstall | **Unsigned / ad-hoc, NOT Apple-notarized** (controlled testing only; requires Developer ID Application certificate + `notarytool` stapling before public Gatekeeper-clean distribution) | **Pending Hosted CI Run** |
| **macOS 15 Intel (`x64` `.dmg`)** | **PASS (Audit & Frontend/Shared Rust)** — Same cross-platform audit & expanded `unix_native_smoke.rs` | **PENDING CI RUN** — `macos` matrix on native `macos-15-intel` (`x86_64`) runs identical native build, `lipo -archs` (`x86_64`), `codesign` & `spctl` reporting, DMG mount/install/launch/quit/remove/reinstall checks | **Unsigned / ad-hoc, NOT Apple-notarized** (requires Developer ID Application certificate + notarization before public release) | **Pending Hosted CI Run** |

---

## 3. Staged Candidate Artifacts & SHA-256 Checksums (`dist-release/v1.4.0-rc1/`)

All locally staged candidate files live in `dist-release/v1.4.0-rc1/` (untracked, local only). Prior `dist-release/` artifacts (including `v1.3.0`, `v1.3.0-rc2*`, `v1.3.0-direct-management-local-test`, and `v1.2.1*`) remain byte-identical.

| Artifact | Platform | Size (bytes) | SHA-256 | Notes |
| --- | --- | ---: | --- | --- |
| `GRAVITY_1.4.0_windows_x64-setup-UNSIGNED.exe` | Windows x64 | `6,184,286` | `5e2d3a5471bba30c6a7eddb355b61c0e8f6cb42f95e5b5d4ea56cec30a6ae9c4` | Built locally with `--remap-path-prefix`; binary privacy scan clean (`0` host path/username hits); not installed on owner's laptop |
| `GRAVITY_1.4.0_windows_x64-UNSIGNED.zip` | Windows x64 (Portable) | `8,298,671` | `6efa28d3e4294fba60b89de06b3087facc46d7e9a249415fecddeb869cc9e9b2` | Contains path-remapped `gravity.exe` (`8fcb72bef02d6417421e8f0dded372028dce0ed61ee70f9f84b287f01e2b3873`), `README.md`, `FILE_DELETION_SAFETY_REPORT.md`, `DIRECT_DRIVE_MANAGEMENT_REPORT.md` |
| `GRAVITY-Orbit-v1.4.0-rc1-public-source.zip` | Sanitized CI Source | Recorded in `artifact-manifest.json` & `.sha256` | Recorded in `.sha256` & `artifact-manifest.json` | Allowlisted source export (`0` privacy/credential/history hits, standalone `cargo check --all-targets` verified) for pushing to a clean GitHub Actions CI branch |
| `GRAVITY_1.4.0_linux_amd64-UNSIGNED.deb` | Ubuntu 24.04 x64 | Pending CI | Pending CI | Produced by `linux-deb-x64` workflow job |
| `GRAVITY_1.4.0_linux_x86_64-UNSIGNED.rpm` | Fedora 44 x64 | Pending CI | Pending CI | Produced by `linux-rpm-x64` workflow job |
| `GRAVITY_1.4.0_macos_arm64-UNSIGNED.dmg` | macOS 15 Apple Silicon | Pending CI | Pending CI | Produced by `macos` (`macos-15`) workflow job |
| `GRAVITY_1.4.0_macos_x64-UNSIGNED.dmg` | macOS 15 Intel | Pending CI | Pending CI | Produced by `macos` (`macos-15-intel`) workflow job |

---

## 4. Automated Quality Gates & Portability Audit (`4664da8`)

| Gate | Command | Result |
| --- | --- | --- |
| Rust formatting | `cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check` | **PASS** (exit 0) |
| Rust strict Clippy | `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --offline -- -D warnings` | **PASS** (exit 0, 0 warnings) |
| Rust unit tests | `cargo test --manifest-path src-tauri/Cargo.toml --offline` | **PASS** (**112 passed, 0 failed**; `perf_bench` ignored) |
| Windows direct-management integration suite | `cargo test --manifest-path src-tauri/Cargo.toml --offline --test windows_direct_mgmt_smoke -- --nocapture` | **PASS** (**2/2 passed**; host `subst`/`HKCU` portion runs mandatorily on `GITHUB_ACTIONS=true` and exercises real Recycle Bin, `subst` refusal, `mklink /J` junction block, and compiled disposable app direct uninstall + rescan) |
| TypeScript check | `npm run typecheck` (`tsc --noEmit`) | **PASS** (exit 0) |
| ESLint | `npm run lint` | **PASS** (0 errors, 0 warnings) |
| Frontend Vitest suite | `npm run test -- --run` | **PASS** (**13/13 files, 67/67 tests passed**) |
| Frontend production build | `npm run build` | **PASS** (exit 0) |
| CI helper scripts syntax & DB round-trip | PowerShell parser + Python compile + synthetic SQLite v10 seed/verify round-trip | **PASS** |

### Cross-Platform Fixes Completed Ahead of CI (`4664da8`)
1. **`src-tauri/src/lib.rs`**: Replaced hardcoded `"Initializing GRAVITY v1.3.0 backend"` startup log string with dynamic `env!("CARGO_PKG_VERSION")` so all five `v1.4.0` packaged launch smoke tests verify `Initializing GRAVITY v1.4.0 backend`.
2. **`src-tauri/src/apps/coordinator.rs`**: Gated Windows-only test import `verify_directory_eligible_as_personal_root` / `SafetyPolicyContext` behind `#[cfg(windows)]` (eliminating an `unused_imports` failure under `-D warnings` on Linux and macOS).
3. **`src-tauri/src/apps/discovery.rs`**: Fixed Windows path leaf extraction (`rsplit(['\\', '/'])`), parent extraction (`windows_parent_path_key`), and installer-cache path joining so Windows-path unit tests behave identically on Linux and macOS.
4. **`src-tauri/tests/unix_native_smoke.rs`**: Extended native Linux/macOS integration checks to verify `supports_windows_app_uninstall == false`, `AppUninstallCoordinator::list_installed_apps().supported == false`, `start_uninstall_handoff` refusal, and `inspect_manual_removal_targets` refusal for both `RecycleBin` and `PermanentDelete`.

---

## 5. Remaining Limitations & Next Step Before Public Release

1. **Hosted 5-target CI run pending:** Because this local Windows workstation has no Linux/macOS/WSL hosts, no `gh` CLI, and no git remote configured, native `.deb`, `.rpm`, `arm64 .dmg`, `x64 .dmg`, and standard-identity Windows `v1.3.0 -> v1.4.0` upgrade verification must execute on GitHub Actions using the staged sanitized export (`dist-release/v1.4.0-rc1/GRAVITY-Orbit-v1.4.0-rc1-public-source.zip`) pushed to a clean CI branch (for example `ci/v1.4.0-rc1-native`), leaving `main` and the existing public `v1.3.0` release untouched.
2. **Unsigned & un-notarized artifacts:** All five platform packages remain unsigned (`UNSIGNED`); macOS `.dmg` builds are not Developer ID signed or Apple-notarized (must not instruct users to disable Gatekeeper or SIP), and Windows installers are not Authenticode-signed.
3. **Xbox / Microsoft Store direct uninstall remains disabled by design:** `PackageManager::RemovePackageAsync` deletes local package AppData/saves (`PreserveApplicationData` is restricted to development-mode packages), so GRAVITY keeps Xbox/Store entries read-only (**Uninstall unavailable**) while preserving drive/size attribution and managed-folder raw-delete protection.
4. **Linux & macOS destructive actions remain disabled by design:** Both platforms remain strictly read-only for file deletion, Quarantine, and app uninstall, offering native reveal (**Show in File Manager** / **Reveal in Finder**) instead.
5. **Publishing paused:** Once the 5-target GitHub Actions run passes and all five downloaded installer checksums are recorded, wait for explicit owner approval before updating `main` or publishing the `v1.4.0` GitHub Release.
